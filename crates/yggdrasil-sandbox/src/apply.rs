//! Isolamento del processo corrente (§10.2 della spec), per `muspell`.
//!
//! Ordine del modo `run` (lo stesso per `check` e `probe`):
//! [`prepare_process`] → lettura di `init` → [`set_run_rlimits`] →
//! [`landlock_deny_all`] → runtime QuickJS → [`seccomp_run`] → `ready`.
//! Ogni funzione fallisce chiusa: un errore vuol dire «niente script».

use std::collections::BTreeMap;

use landlock::{
    ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, LandlockStatus, Ruleset,
    RulesetAttr, RulesetStatus, Scope,
};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, TargetArch,
};

use crate::profile::{ArgCond, RUN_SYSCALLS, SyscallRule, TCGETS};

const MIB: u64 = 1024 * 1024;
/// `RLIMIT_AS` del modo `run`: 256 MiB.
pub const RUN_AS_BYTES: u64 = 256 * MIB;
/// `RLIMIT_NOFILE` del modo `run`.
pub const RUN_NOFILE: u64 = 8;
/// ABI di Landlock più recente nota al crate `landlock`: i diritti fino a
/// questa si chiedono in `BestEffort`.
const LANDLOCK_LATEST: ABI = ABI::V10;

/// Errore dell'isolamento. Il testo è nostro; `muspell` lo manda al server
/// in un `error` di tipo `sandbox`, che il server scrive solo a `debug`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApplyError {
    #[error("prctl {0} non riuscita (errno {1})")]
    Prctl(&'static str, i32),
    #[error("processo padre terminato prima dell'avvio")]
    ParentGone,
    #[error("chiusura dei descrittori non riuscita (errno {0})")]
    CloseRange(i32),
    #[error("setrlimit {0} non riuscita (errno {1})")]
    Rlimit(&'static str, i32),
    #[error("Landlock non disponibile: {0}")]
    Landlock(String),
    #[error("Landlock non applicato")]
    LandlockNotEnforced,
    #[error("filtro seccomp non costruito: {0}")]
    SeccompBuild(String),
    #[error("filtro seccomp non caricato: {0}")]
    SeccompLoad(String),
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn prctl(name: &'static str, option: libc::c_int, arg: libc::c_ulong) -> Result<(), ApplyError> {
    // SAFETY: le opzioni usate qui prendono solo interi, nessun puntatore.
    let rc = unsafe { libc::prctl(option, arg, 0 as libc::c_ulong, 0 as libc::c_ulong, 0) };
    if rc != 0 {
        return Err(ApplyError::Prctl(name, errno()));
    }
    Ok(())
}

/// Primo passo di `muspell` (§9.1, §10.2 punto 1): `PR_SET_PDEATHSIG`
/// (SIGKILL) con il controllo che il padre non sia già morto,
/// `PR_SET_DUMPABLE 0`, `PR_SET_NO_NEW_PRIVS`, chiusura dei descrittori
/// oltre il 2.
pub fn prepare_process() -> Result<(), ApplyError> {
    // Limite noto: se il server muore fra la `fork` e questa prima
    // `getppid`, il padre letto qui è già `init` (o un subreaper) e il
    // controllo sotto non se ne accorge. Lo copre la guardia del server:
    // ogni sua via d'uscita uccide il gruppo del processo (`kill(-pgid)`,
    // `kill_on_drop`), quindi nessun `muspell` orfano sopravvive.
    // SAFETY: getppid non fallisce e non tocca memoria.
    let parent = unsafe { libc::getppid() };
    prctl(
        "PR_SET_PDEATHSIG",
        libc::PR_SET_PDEATHSIG,
        libc::SIGKILL as libc::c_ulong,
    )?;
    // Il padre è morto fra l'avvio e il `prctl`: il segnale non arriverà più.
    // SAFETY: come sopra.
    if unsafe { libc::getppid() } != parent {
        return Err(ApplyError::ParentGone);
    }
    prctl("PR_SET_DUMPABLE", libc::PR_SET_DUMPABLE, 0)?;
    prctl("PR_SET_NO_NEW_PRIVS", libc::PR_SET_NO_NEW_PRIVS, 1)?;
    // close_range(3, ~0, 0): Landlock richiede comunque Linux ≥ 5.13, che ha
    // close_range (5.9).
    // SAFETY: chiamata senza puntatori.
    let rc = unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) };
    if rc != 0 {
        return Err(ApplyError::CloseRange(errno()));
    }
    Ok(())
}

/// `PR_GET_NO_NEW_PRIVS`: vero se il processo non può più acquisire
/// privilegi (campo `no_new_privs` di `ready`).
pub fn no_new_privs() -> bool {
    // SAFETY: PR_GET_NO_NEW_PRIVS non prende argomenti.
    let rc = unsafe {
        libc::prctl(
            libc::PR_GET_NO_NEW_PRIVS,
            0 as libc::c_ulong,
            0 as libc::c_ulong,
            0 as libc::c_ulong,
            0 as libc::c_ulong,
        )
    };
    rc == 1
}

/// Una riga della tabella del §10.4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rlimit {
    pub name: &'static str,
    pub resource: i32,
    pub soft: u64,
    pub hard: u64,
}

/// `rlimit` del modo `run` (§10.4): `AS` 256 MiB, `CPU` `timeout_s` + 1 s
/// morbido e + 2 s rigido, `NOFILE` 8, `FSIZE` 0, `CORE` 0, `MEMLOCK` 0.
/// Niente `NPROC` (Ruling 6: conta tutti i processi dell'utente).
pub fn run_rlimits(timeout_s: u32) -> [Rlimit; 6] {
    let row = |name, resource: i32, soft, hard| Rlimit {
        name,
        resource,
        soft,
        hard,
    };
    let cpu = u64::from(timeout_s);
    // Il tipo della risorsa è `u32` in glibc e `i32` in musl.
    #[allow(clippy::unnecessary_cast)]
    [
        row("AS", libc::RLIMIT_AS as i32, RUN_AS_BYTES, RUN_AS_BYTES),
        row("CPU", libc::RLIMIT_CPU as i32, cpu + 1, cpu + 2),
        row("NOFILE", libc::RLIMIT_NOFILE as i32, RUN_NOFILE, RUN_NOFILE),
        row("FSIZE", libc::RLIMIT_FSIZE as i32, 0, 0),
        row("CORE", libc::RLIMIT_CORE as i32, 0, 0),
        row("MEMLOCK", libc::RLIMIT_MEMLOCK as i32, 0, 0),
    ]
}

/// Applica [`run_rlimits`].
pub fn set_run_rlimits(timeout_s: u32) -> Result<(), ApplyError> {
    for limit in run_rlimits(timeout_s) {
        let value = libc::rlimit {
            rlim_cur: limit.soft,
            rlim_max: limit.hard,
        };
        // SAFETY: `value` vive per tutta la chiamata; il cast della risorsa
        // copre la differenza di tipo fra glibc e musl.
        let rc = unsafe { libc::setrlimit(limit.resource as _, &value) };
        if rc != 0 {
            return Err(ApplyError::Rlimit(limit.name, errno()));
        }
    }
    Ok(())
}

/// Landlock con tutti i diritti sul file system gestiti e **nessuna regola**
/// (§10.1): niente lettura, scrittura, esecuzione né elenco. ABI 1 come
/// requisito (`HardRequirement`); diritti delle ABI successive, rete (ABI ≥ 4)
/// e ambiti (ABI ≥ 6) dove il kernel li offre (`BestEffort`). Restituisce l'ABI
/// del kernel (campo `landlock_abi` di `ready`, almeno 1).
pub fn landlock_deny_all() -> Result<u8, ApplyError> {
    let status = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI::V1))
        .and_then(|r| {
            r.set_compatibility(CompatLevel::BestEffort)
                .handle_access(AccessFs::from_all(LANDLOCK_LATEST))
        })
        .and_then(|r| r.handle_access(AccessNet::from_all(LANDLOCK_LATEST)))
        .and_then(|r| r.scope(Scope::from_all(LANDLOCK_LATEST)))
        .and_then(|r| r.create())
        .and_then(|r| r.restrict_self())
        .map_err(|e| ApplyError::Landlock(e.to_string()))?;
    if status.ruleset == RulesetStatus::NotEnforced {
        return Err(ApplyError::LandlockNotEnforced);
    }
    let abi = match status.landlock {
        LandlockStatus::Available {
            effective_abi,
            kernel_abi,
        } => kernel_abi.unwrap_or(effective_abi as i32),
        _ => 0,
    };
    match u8::try_from(abi) {
        Ok(0) => Err(ApplyError::LandlockNotEnforced),
        Ok(abi) => Ok(abi),
        Err(_) if abi > 0 => Ok(u8::MAX),
        Err(_) => Err(ApplyError::LandlockNotEnforced),
    }
}

fn cond(arg: u8, op: SeccompCmpOp, value: u64) -> Result<SeccompCondition, ApplyError> {
    SeccompCondition::new(arg, SeccompCmpArgLen::Dword, op, value)
        .map_err(|e| ApplyError::SeccompBuild(e.to_string()))
}

/// Condizioni BPF di una voce del profilo (argomenti confrontati sui 32 bit
/// bassi: descrittori, `prot`, pid e richieste `ioctl` sono `int` nel kernel).
fn conditions(rule: &SyscallRule, own_pid: u64) -> Result<Vec<SeccompCondition>, ApplyError> {
    let fd_at_most = |n: u32| cond(0, SeccompCmpOp::Le, u64::from(n));
    Ok(match rule.cond {
        ArgCond::Any => Vec::new(),
        ArgCond::FdAtMost(n) => vec![fd_at_most(n)?],
        ArgCond::NoProtExec => vec![cond(2, SeccompCmpOp::MaskedEq(libc::PROT_EXEC as u64), 0)?],
        ArgCond::OwnPid => vec![cond(0, SeccompCmpOp::Eq, own_pid)?],
        ArgCond::IoctlTcgets => vec![fd_at_most(2)?, cond(1, SeccompCmpOp::Eq, TCGETS)?],
    })
}

/// Programma BPF del profilo `run` per il processo `own_pid`: lista ammessa
/// di [`RUN_SYSCALLS`], azione predefinita `KillProcess`, architettura
/// x86_64 controllata.
pub fn run_filter(own_pid: i32) -> Result<BpfProgram, ApplyError> {
    let own_pid = u64::try_from(own_pid)
        .ok()
        .filter(|pid| *pid > 0)
        .ok_or_else(|| ApplyError::SeccompBuild("pid non valido".to_owned()))?;
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    for rule in RUN_SYSCALLS {
        let conds = conditions(rule, own_pid)?;
        let matchers = if conds.is_empty() {
            // Vettore vuoto: chiamata ammessa senza condizioni.
            Vec::new()
        } else {
            vec![SeccompRule::new(conds).map_err(|e| ApplyError::SeccompBuild(e.to_string()))?]
        };
        rules.insert(rule.nr, matchers);
    }
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::KillProcess,
        SeccompAction::Allow,
        TargetArch::x86_64,
    )
    .map_err(|e| ApplyError::SeccompBuild(e.to_string()))?;
    filter
        .try_into()
        .map_err(|e: seccompiler::BackendError| ApplyError::SeccompBuild(e.to_string()))
}

/// Carica il filtro `run` sul thread corrente (`muspell` ha un solo thread,
/// `TSYNC` non serve). Da questo punto ogni chiamata fuori lista uccide.
pub fn seccomp_run(own_pid: i32) -> Result<(), ApplyError> {
    let program = run_filter(own_pid)?;
    seccompiler::apply_filter(&program).map_err(|e| ApplyError::SeccompLoad(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Esegue `f` in un processo figlio (`fork`) e ne restituisce l'esito:
    /// codice d'uscita o segnale. Il figlio termina con `_exit`.
    fn in_child(f: impl FnOnce() -> i32) -> (Option<i32>, Option<i32>) {
        // SAFETY: il figlio esegue solo `f` e poi `_exit`; nextest esegue
        // ogni test in un processo proprio.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork non riuscita");
        if pid == 0 {
            let code = f();
            // SAFETY: uscita immediata del figlio, senza distruttori.
            unsafe { libc::_exit(code) };
        }
        let mut status = 0;
        // SAFETY: `status` vive per tutta la chiamata.
        let rc = unsafe { libc::waitpid(pid, &mut status, 0) };
        assert_eq!(rc, pid);
        if libc::WIFEXITED(status) {
            (Some(libc::WEXITSTATUS(status)), None)
        } else if libc::WIFSIGNALED(status) {
            (None, Some(libc::WTERMSIG(status)))
        } else {
            (None, None)
        }
    }

    fn raw_open(nr: i64) -> (i64, i32) {
        let path = c"/etc/passwd";
        // SAFETY: percorso C valido; `how` vive per tutta la chiamata.
        let rc = unsafe {
            match nr {
                libc::SYS_open => libc::syscall(libc::SYS_open, path.as_ptr(), libc::O_RDONLY),
                libc::SYS_openat => libc::syscall(
                    libc::SYS_openat,
                    libc::AT_FDCWD,
                    path.as_ptr(),
                    libc::O_RDONLY,
                ),
                _ => {
                    /// `struct open_how` del kernel (in `libc` non costruibile).
                    #[repr(C)]
                    struct OpenHow {
                        flags: u64,
                        mode: u64,
                        resolve: u64,
                    }
                    let how = OpenHow {
                        flags: libc::O_RDONLY as u64,
                        mode: 0,
                        resolve: 0,
                    };
                    libc::syscall(
                        libc::SYS_openat2,
                        libc::AT_FDCWD,
                        path.as_ptr(),
                        &how as *const OpenHow,
                        std::mem::size_of::<OpenHow>(),
                    )
                }
            }
        };
        (rc, errno())
    }

    #[test]
    fn rlimits_are_the_documented_ones() {
        let limits = run_rlimits(5);
        let rows: Vec<(&str, i32, u64, u64)> = limits
            .iter()
            .map(|l| (l.name, l.resource, l.soft, l.hard))
            .collect();
        assert_eq!(
            rows,
            [
                ("AS", libc::RLIMIT_AS as i32, 256 * MIB, 256 * MIB),
                ("CPU", libc::RLIMIT_CPU as i32, 6, 7),
                ("NOFILE", libc::RLIMIT_NOFILE as i32, 8, 8),
                ("FSIZE", libc::RLIMIT_FSIZE as i32, 0, 0),
                ("CORE", libc::RLIMIT_CORE as i32, 0, 0),
                ("MEMLOCK", libc::RLIMIT_MEMLOCK as i32, 0, 0),
            ]
        );
        assert!(
            !limits
                .iter()
                .any(|l| l.resource == libc::RLIMIT_NPROC as i32)
        );
        let cpu = run_rlimits(30)[1];
        assert_eq!((cpu.soft, cpu.hard), (31, 32));
    }

    #[test]
    fn set_run_rlimits_applies_in_child() {
        let outcome = in_child(|| {
            if set_run_rlimits(5).is_err() {
                return 10;
            }
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            // SAFETY: `limit` vive per tutta la chiamata.
            if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
                return 11;
            }
            if (limit.rlim_cur, limit.rlim_max) != (8, 8) {
                return 12;
            }
            0
        });
        assert_eq!(outcome, (Some(0), None));
    }

    #[test]
    fn prepare_process_sets_the_flags_in_child() {
        let outcome = in_child(|| {
            if prepare_process().is_err() {
                return 10;
            }
            if !no_new_privs() {
                return 11;
            }
            // SAFETY: PR_GET_DUMPABLE non prende argomenti.
            if unsafe { libc::prctl(libc::PR_GET_DUMPABLE) } != 0 {
                return 12;
            }
            let mut sig: libc::c_int = 0;
            // SAFETY: `sig` vive per tutta la chiamata.
            if unsafe { libc::prctl(libc::PR_GET_PDEATHSIG, &mut sig as *mut libc::c_int) } != 0
                || sig != libc::SIGKILL
            {
                return 13;
            }
            // I descrittori oltre il 2 sono chiusi.
            // SAFETY: F_GETFD su un descrittore qualunque non tocca memoria.
            if (3..64).any(|fd| unsafe { libc::fcntl(fd, libc::F_GETFD) } != -1) {
                return 14;
            }
            0
        });
        assert_eq!(outcome, (Some(0), None));
    }

    /// Landlock da solo (senza seccomp): `open`, `openat` e `openat2` di un
    /// file leggibile falliscono con `EACCES`.
    #[test]
    fn landlock_denies_open_openat_and_openat2_in_child() {
        let outcome = in_child(|| {
            match landlock_deny_all() {
                Ok(abi) if abi >= 1 => {}
                _ => return 10,
            }
            for (i, nr) in [libc::SYS_open, libc::SYS_openat, libc::SYS_openat2]
                .into_iter()
                .enumerate()
            {
                let (rc, err) = raw_open(nr);
                if rc != -1 || err != libc::EACCES {
                    return 20 + i as i32;
                }
            }
            0
        });
        assert_eq!(outcome, (Some(0), None));
    }

    #[test]
    fn run_filter_needs_a_real_pid() {
        assert!(run_filter(0).is_err());
        assert!(run_filter(-1).is_err());
        // SAFETY: getpid non fallisce.
        assert!(run_filter(unsafe { libc::getpid() }).is_ok());
    }

    /// Esito di `call` sotto il filtro `run` in un figlio appena creato.
    fn under_filter(call: impl FnOnce() -> i64) -> (Option<i32>, Option<i32>) {
        in_child(|| {
            // SAFETY: getpid non fallisce.
            let pid = unsafe { libc::getpid() };
            if seccomp_run(pid).is_err() {
                return 10;
            }
            call();
            0
        })
    }

    #[test]
    fn seccomp_allows_the_run_calls_in_child() {
        let outcome = under_filter(|| {
            // SAFETY: chiamate senza effetti fuori dal processo; la memoria
            // mappata si libera subito.
            unsafe {
                libc::syscall(libc::SYS_write, 2, c"".as_ptr(), 0);
                libc::syscall(libc::SYS_getpid);
                let p = libc::mmap(
                    std::ptr::null_mut(),
                    4096,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                );
                libc::mprotect(p, 4096, libc::PROT_READ);
                libc::munmap(p, 4096);
                let mut st: libc::stat = std::mem::zeroed();
                libc::syscall(libc::SYS_fstat, 0, &mut st as *mut libc::stat);
            }
            0
        });
        assert_eq!(outcome, (Some(0), None));
    }

    /// `newfstatat` e `statx` non sono nella lista: con un percorso assoluto
    /// il descrittore è ignorato e Landlock non media `stat`, quindi anche
    /// la forma «innocua» (fd 0, `AT_EMPTY_PATH`) deve uccidere.
    #[test]
    fn seccomp_kills_newfstatat_and_statx_in_child() {
        let sigsys = Some(libc::SIGSYS);
        // SAFETY: il filtro uccide il figlio prima che la chiamata abbia effetto.
        let newfstatat = under_filter(|| unsafe {
            let mut st: libc::stat = std::mem::zeroed();
            libc::syscall(
                libc::SYS_newfstatat,
                0,
                c"/etc/passwd".as_ptr(),
                &mut st as *mut libc::stat,
                libc::AT_EMPTY_PATH,
            )
        });
        assert_eq!(newfstatat.1, sigsys, "newfstatat");
        // SAFETY: come sopra; `buf` è abbastanza grande per `struct statx`.
        let statx = under_filter(|| unsafe {
            let mut buf = [0u8; 512];
            libc::syscall(
                libc::SYS_statx,
                0,
                c"/etc/passwd".as_ptr(),
                libc::AT_EMPTY_PATH,
                libc::STATX_ALL,
                buf.as_mut_ptr(),
            )
        });
        assert_eq!(statx.1, sigsys, "statx");
    }

    /// Un panico (`abort`) finisce con SIGABRT, non con SIGSYS: `tgkill`
    /// (glibc) e `tkill` (musl) verso sé stessi sono ammessi; `tkill` verso
    /// un altro processo uccide.
    #[test]
    fn abort_under_filter_dies_by_sigabrt() {
        let sigabrt = Some(libc::SIGABRT);
        // SAFETY: `abort` termina il figlio.
        assert_eq!(
            under_filter(|| unsafe { libc::abort() }).1,
            sigabrt,
            "abort"
        );
        // SAFETY: segnale al solo figlio stesso (un thread: tid = pid).
        let own = under_filter(|| unsafe {
            libc::syscall(libc::SYS_tkill, libc::getpid(), libc::SIGABRT)
        });
        assert_eq!(own.1, sigabrt, "tkill proprio");
        // SAFETY: il filtro uccide il figlio prima che il segnale parta.
        let other = under_filter(|| unsafe { libc::syscall(libc::SYS_tkill, libc::getppid(), 0) });
        assert_eq!(other.1, Some(libc::SIGSYS), "tkill altrui");
    }

    type Attempt = Box<dyn FnOnce() -> i64>;

    #[test]
    fn seccomp_kills_file_socket_and_process_calls_in_child() {
        let sigsys = Some(libc::SIGSYS);
        for nr in [libc::SYS_open, libc::SYS_openat, libc::SYS_openat2] {
            assert_eq!(under_filter(|| raw_open(nr).0).1, sigsys, "nr {nr}");
        }
        // SAFETY (per tutti i blocchi sotto): il filtro uccide il figlio prima
        // che la chiamata abbia effetto.
        let attempts: [(&str, Attempt); 10] = [
            (
                "socket",
                Box::new(|| unsafe {
                    libc::syscall(libc::SYS_socket, libc::AF_INET, libc::SOCK_STREAM, 0)
                }),
            ),
            (
                "fork",
                Box::new(|| unsafe { libc::syscall(libc::SYS_fork) }),
            ),
            (
                "execve",
                Box::new(|| unsafe {
                    libc::syscall(
                        libc::SYS_execve,
                        c"/bin/true".as_ptr(),
                        std::ptr::null::<*const libc::c_char>(),
                        std::ptr::null::<*const libc::c_char>(),
                    )
                }),
            ),
            (
                "kill",
                Box::new(|| unsafe { libc::syscall(libc::SYS_kill, libc::getppid(), 0) }),
            ),
            (
                "tgkill altrui",
                Box::new(|| unsafe {
                    libc::syscall(libc::SYS_tgkill, libc::getppid(), libc::getppid(), 0)
                }),
            ),
            (
                "ptrace",
                Box::new(|| unsafe {
                    libc::syscall(libc::SYS_ptrace, libc::PTRACE_TRACEME, 0, 0, 0)
                }),
            ),
            (
                "mmap PROT_EXEC",
                Box::new(|| unsafe {
                    libc::syscall(
                        libc::SYS_mmap,
                        0,
                        4096,
                        libc::PROT_READ | libc::PROT_EXEC,
                        libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                        -1,
                        0,
                    )
                }),
            ),
            (
                "mprotect PROT_EXEC",
                Box::new(|| unsafe {
                    libc::syscall(
                        libc::SYS_mprotect,
                        0,
                        4096,
                        libc::PROT_READ | libc::PROT_EXEC,
                    )
                }),
            ),
            (
                "write fd 3",
                Box::new(|| unsafe { libc::syscall(libc::SYS_write, 3, c"x".as_ptr(), 1) }),
            ),
            (
                "newfstatat AT_FDCWD",
                Box::new(|| unsafe {
                    let mut st: libc::stat = std::mem::zeroed();
                    libc::syscall(
                        libc::SYS_newfstatat,
                        libc::AT_FDCWD,
                        c"/etc/passwd".as_ptr(),
                        &mut st as *mut libc::stat,
                        0,
                    )
                }),
            ),
        ];
        for (name, call) in attempts {
            assert_eq!(under_filter(call).1, sigsys, "{name}");
        }
    }
}
