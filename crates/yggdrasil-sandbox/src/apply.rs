//! Isolamento del processo corrente (§10.2 della spec), per `muspell`.
//!
//! Ordine del modo `run` (lo stesso per `check` e `probe`):
//! [`prepare_process`] → lettura di `init` → [`set_run_rlimits`] →
//! [`landlock_deny_all`] → runtime QuickJS → [`seccomp_run`] → `ready`.
//! Ogni funzione fallisce chiusa: un errore vuol dire «niente script».
//!
//! Il modo `exec` (pezzo 4b, il lanciatore) usa [`set_exec_rlimits`],
//! [`open_pinned_rules`] (file con `PathRef`, P5), [`open_exec_rules`] (voci
//! fisse di sistema) e [`landlock_exec`] (regole di
//! [`crate::profile::exec_landlock_rules`]) e infine [`seccomp_exec`] (lista
//! negata di P12), nell'ordine del piano.

use std::collections::BTreeMap;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};

use landlock::{
    ABI, Access, AccessFs, AccessNet, BitFlags, CompatLevel, Compatible, LandlockStatus,
    PathBeneath, Ruleset, RulesetAttr, RulesetCreated, RulesetCreatedAttr, RulesetStatus, Scope,
};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, TargetArch, sock_filter,
};

use crate::profile::{
    ArgCond, CLONE_DENIED_FLAGS, DenyCond, DenyRule, EXEC_DENIED, EXEC_ENOSYS, ExecAccess,
    LandlockRule, RUN_SYSCALLS, SOCK_TYPE_MASK, SOCKETPAIR_TYPES, SyscallRule, TCGETS,
};
use crate::proto::PathRef;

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
    #[error("apertura di un percorso delle regole Landlock non riuscita (errno {0})")]
    LandlockPath(i32),
    /// Un file del programma non è più quello controllato dal server (P5):
    /// il lanciatore lo manda come `error` di tipo `exec_missing`.
    #[error("file del programma diverso da quello controllato")]
    ExecMissing,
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
    set_rlimits(&run_rlimits(timeout_s))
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
    enforced_abi(status)
}

/// ABI di Landlock da un `restrict_self` riuscito; errore se le regole non
/// sono applicate.
fn enforced_abi(status: landlock::RestrictionStatus) -> Result<u8, ApplyError> {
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

/// `RLIMIT_AS` del modo `exec`: 1 GiB.
pub const EXEC_AS_BYTES: u64 = 1024 * MIB;
/// `RLIMIT_NOFILE` del modo `exec`.
pub const EXEC_NOFILE: u64 = 64;

/// `rlimit` del modo `exec` (Valori del piano): `AS` 1 GiB, `CPU` `cpu_s`
/// + 1 s morbido e + 2 s rigido, `NOFILE` 64, `FSIZE` 0, `CORE` 0.
pub fn exec_rlimits(cpu_s: u32) -> [Rlimit; 5] {
    let row = |name, resource: i32, soft, hard| Rlimit {
        name,
        resource,
        soft,
        hard,
    };
    let cpu = u64::from(cpu_s);
    // Il tipo della risorsa è `u32` in glibc e `i32` in musl.
    #[allow(clippy::unnecessary_cast)]
    [
        row("AS", libc::RLIMIT_AS as i32, EXEC_AS_BYTES, EXEC_AS_BYTES),
        row("CPU", libc::RLIMIT_CPU as i32, cpu + 1, cpu + 2),
        row(
            "NOFILE",
            libc::RLIMIT_NOFILE as i32,
            EXEC_NOFILE,
            EXEC_NOFILE,
        ),
        row("FSIZE", libc::RLIMIT_FSIZE as i32, 0, 0),
        row("CORE", libc::RLIMIT_CORE as i32, 0, 0),
    ]
}

fn set_rlimits(limits: &[Rlimit]) -> Result<(), ApplyError> {
    for limit in limits {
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

/// Applica [`exec_rlimits`].
pub fn set_exec_rlimits(cpu_s: u32) -> Result<(), ApplyError> {
    set_rlimits(&exec_rlimits(cpu_s))
}

/// Apre **solo le voci fisse di sistema** (`pinned: None`) con
/// `O_PATH|O_CLOEXEC`: i collegamenti di sistema come `/lib64` o
/// `/etc/localtime` si seguono. Un percorso `optional` che manca (`ENOENT`,
/// `ENOTDIR`) si salta, ogni altro errore è un errore. Una regola con
/// `PathRef` (programma, interprete, script, caricatore, `read_paths`) è
/// rifiutata: va aperta con [`open_pinned_rules`] (P5, P6), perché seguire
/// un collegamento la porterebbe fuori dal controllo del server.
pub fn open_exec_rules(rules: &[LandlockRule]) -> Result<Vec<(OwnedFd, ExecAccess)>, ApplyError> {
    let mut opened = Vec::with_capacity(rules.len());
    for rule in rules {
        if rule.pinned.is_some() {
            return Err(ApplyError::LandlockPath(libc::EINVAL));
        }
        let path = std::ffi::CString::new(rule.path.as_bytes())
            .map_err(|_| ApplyError::LandlockPath(libc::EINVAL))?;
        // SAFETY: `path` è una stringa C valida per tutta la chiamata.
        let fd = unsafe { libc::open(path.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
        if fd < 0 {
            let err = errno();
            if rule.optional && (err == libc::ENOENT || err == libc::ENOTDIR) {
                continue;
            }
            return Err(ApplyError::LandlockPath(err));
        }
        // SAFETY: `fd` è appena stato aperto e nessun altro lo possiede.
        opened.push((unsafe { OwnedFd::from_raw_fd(fd) }, rule.access));
    }
    Ok(opened)
}

/// Descrittori delle regole con `PathRef` e numero dei `read_paths` saltati
/// (il lanciatore lo scrive a `debug`: questo crate non ha log).
#[derive(Debug)]
pub struct PinnedFds {
    pub fds: Vec<(OwnedFd, ExecAccess)>,
    pub skipped: usize,
}

/// `dev` e `ino` di un descrittore.
fn fd_dev_ino(fd: &OwnedFd) -> Option<(u64, u64)> {
    // SAFETY: `st` vive per tutta la chiamata; `fstat` su un descrittore
    // `O_PATH` è ammessa (Linux ≥ 3.6).
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: come sopra.
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return None;
    }
    Some((st.st_dev, st.st_ino))
}

/// Apre il file di un `PathRef` con `O_PATH|O_NOFOLLOW|O_CLOEXEC` e
/// controlla che `dev`/`ino` siano quelli del server. `None`: sparito,
/// collegamento o altro file.
fn open_pinned(file: &PathRef) -> Option<OwnedFd> {
    let path = std::ffi::CString::new(file.path.as_bytes()).ok()?;
    // SAFETY: `path` è una stringa C valida per tutta la chiamata.
    let fd = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: `fd` è appena stato aperto e nessun altro lo possiede.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    (fd_dev_ino(&fd)? == (file.dev, file.ino)).then_some(fd)
}

/// Apre le regole con `PathRef` (P5): `O_PATH|O_NOFOLLOW|O_CLOEXEC` (con
/// `O_PATH` un collegamento finale apre il collegamento stesso, che ha un
/// altro `ino`) e confronto di `dev`/`ino` con `fstat`. Un file diverso,
/// collegato o sparito: `read_path` (`optional`) saltato e contato in
/// `skipped`; programma, interprete, script o caricatore →
/// [`ApplyError::ExecMissing`]. Proprietario e modo dei file del programma
/// li ricontrolla il lanciatore sugli stessi descrittori. Una regola senza
/// `PathRef` è rifiutata (va a [`open_exec_rules`]).
pub fn open_pinned_rules(rules: &[LandlockRule]) -> Result<PinnedFds, ApplyError> {
    let mut opened = PinnedFds {
        fds: Vec::with_capacity(rules.len()),
        skipped: 0,
    };
    for rule in rules {
        let Some(file) = rule.pinned.as_ref() else {
            return Err(ApplyError::LandlockPath(libc::EINVAL));
        };
        match open_pinned(file) {
            Some(fd) => opened.fds.push((fd, rule.access)),
            None if rule.optional => opened.skipped += 1,
            None => return Err(ApplyError::ExecMissing),
        }
    }
    Ok(opened)
}

fn is_dir(fd: &OwnedFd) -> Result<bool, ApplyError> {
    // SAFETY: `st` vive per tutta la chiamata; `fstat` su un descrittore
    // `O_PATH` è ammessa (Linux ≥ 3.6).
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: come sopra.
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return Err(ApplyError::LandlockPath(errno()));
    }
    Ok(st.st_mode & libc::S_IFMT == libc::S_IFDIR)
}

/// Diritti Landlock di una regola `exec`; su un file solo quelli dei file
/// (P13).
fn exec_access(access: ExecAccess, dir: bool) -> BitFlags<AccessFs> {
    let wanted = match access {
        ExecAccess::ExecuteRead => AccessFs::Execute | AccessFs::ReadFile,
        ExecAccess::ReadFile => AccessFs::ReadFile.into(),
        ExecAccess::ReadDir => AccessFs::ReadFile | AccessFs::ReadDir,
        ExecAccess::ReadWrite => AccessFs::ReadFile | AccessFs::WriteFile,
    };
    if dir {
        wanted
    } else {
        wanted & AccessFs::from_file(ABI::V1)
    }
}

/// Landlock del modo `exec`: tutti i diritti sul file system gestiti come
/// in [`landlock_deny_all`] (ABI 1 come requisito, il resto `BestEffort`,
/// rete negata con ABI ≥ 4, ambiti con ABI ≥ 6) e una regola per ogni
/// descrittore. Restituisce l'ABI del kernel.
pub fn landlock_exec(fds: &[(OwnedFd, ExecAccess)]) -> Result<u8, ApplyError> {
    let mut accesses = Vec::with_capacity(fds.len());
    for (fd, access) in fds {
        accesses.push(exec_access(*access, is_dir(fd)?));
    }
    let created: RulesetCreated = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI::V1))
        .and_then(|r| {
            r.set_compatibility(CompatLevel::BestEffort)
                .handle_access(AccessFs::from_all(LANDLOCK_LATEST))
        })
        .and_then(|r| r.handle_access(AccessNet::from_all(LANDLOCK_LATEST)))
        .and_then(|r| r.scope(Scope::from_all(LANDLOCK_LATEST)))
        .and_then(|r| r.create())
        .map_err(|e| ApplyError::Landlock(e.to_string()))?;
    let status = fds
        .iter()
        .zip(accesses)
        .try_fold(created, |ruleset, ((fd, _), access)| {
            ruleset.add_rule(PathBeneath::new(fd.as_fd(), access))
        })
        .and_then(|r| r.restrict_self())
        .map_err(|e| ApplyError::Landlock(e.to_string()))?;
    enforced_abi(status)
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
    let own_pid = own_pid_u64(own_pid)?;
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

/// Bit delle chiamate x32 (`__X32_SYSCALL_BIT`): hanno la stessa
/// architettura `AUDIT_ARCH_X86_64` e numeri diversi, quindi sfuggirebbero
/// a una lista negata per numero.
pub const X32_SYSCALL_BIT: i64 = 0x4000_0000;
/// `AUDIT_ARCH_X86_64` (`EM_X86_64 | __AUDIT_ARCH_64BIT | __AUDIT_ARCH_LE`).
const AUDIT_ARCH_X86_64: u32 = 62 | 0x8000_0000 | 0x4000_0000;

fn own_pid_u64(own_pid: i32) -> Result<u64, ApplyError> {
    u64::try_from(own_pid)
        .ok()
        .filter(|pid| *pid > 0)
        .ok_or_else(|| ApplyError::SeccompBuild("pid non valido".to_owned()))
}

fn seccomp_rule(conds: Vec<SeccompCondition>) -> Result<SeccompRule, ApplyError> {
    SeccompRule::new(conds).map_err(|e| ApplyError::SeccompBuild(e.to_string()))
}

/// Regole BPF di una voce negata: la chiamata riceve `EPERM` se una delle
/// regole corrisponde (condizioni di una regola in «e»). Vettore vuoto:
/// sempre. Argomenti confrontati sui 32 bit bassi (pid, tid, dominio e
/// `who` sono `int` nel kernel; i flag `CLONE_NEW*` stanno nei 32 bit bassi).
fn deny_matchers(rule: &DenyRule, own_pid: u64) -> Result<Vec<SeccompRule>, ApplyError> {
    // `-pid` come `int` del kernel, sui 32 bit bassi.
    let neg_own = u64::from((own_pid as u32).wrapping_neg());
    Ok(match rule.cond {
        DenyCond::Always => Vec::new(),
        DenyCond::NotUnixStream => {
            let mask = SOCK_TYPE_MASK as u32;
            let mut matchers = vec![seccomp_rule(vec![cond(
                0,
                SeccompCmpOp::Ne,
                u64::from(libc::AF_UNIX as u32),
            )?])?];
            for kind in (0..=mask).filter(|k| !SOCKETPAIR_TYPES.contains(&(*k as i32))) {
                matchers.push(seccomp_rule(vec![cond(
                    1,
                    SeccompCmpOp::MaskedEq(u64::from(mask)),
                    u64::from(kind),
                )?])?);
            }
            matchers
        }
        DenyCond::CloneDeniedFlags => CLONE_DENIED_FLAGS
            .iter()
            .map(|flag| {
                let flag = u64::from(*flag as u32);
                seccomp_rule(vec![cond(0, SeccompCmpOp::MaskedEq(flag), flag)?])
            })
            .collect::<Result<_, _>>()?,
        DenyCond::PidNotSelfOrZero => vec![seccomp_rule(vec![
            cond(0, SeccompCmpOp::Ne, own_pid)?,
            cond(0, SeccompCmpOp::Ne, 0)?,
            cond(0, SeccompCmpOp::Ne, neg_own)?,
        ])?],
        DenyCond::TidNotSelf | DenyCond::TgidNotSelf => {
            vec![seccomp_rule(vec![cond(0, SeccompCmpOp::Ne, own_pid)?])?]
        }
        DenyCond::PidNotZero(arg) => vec![seccomp_rule(vec![cond(arg, SeccompCmpOp::Ne, 0)?])?],
        // Due regole in «o»: `which` diverso dal processo, oppure `who` ≠ 0.
        DenyCond::CmdIn(cmds) => cmds
            .iter()
            .map(|cmd| seccomp_rule(vec![cond(1, SeccompCmpOp::Eq, u64::from(*cmd))?]))
            .collect::<Result<_, _>>()?,
        // Due regole in «o»: modo 0 (sola lettura) e modo 3 («nessun
        // accesso», per cui Landlock sotto l'ABI 3 non chiede diritti), sempre
        // con `O_TRUNC`.
        DenyCond::ReadOnlyTrunc(arg) => {
            let mask = u64::from((libc::O_ACCMODE | libc::O_TRUNC) as u32);
            [libc::O_TRUNC, libc::O_ACCMODE | libc::O_TRUNC]
                .into_iter()
                .map(|value| {
                    seccomp_rule(vec![cond(
                        arg,
                        SeccompCmpOp::MaskedEq(mask),
                        u64::from(value as u32),
                    )?])
                })
                .collect::<Result<_, _>>()?
        }
        DenyCond::NotOwnProcess(which) => vec![
            seccomp_rule(vec![cond(0, SeccompCmpOp::Ne, u64::from(which))?])?,
            seccomp_rule(vec![cond(1, SeccompCmpOp::Ne, 0)?])?,
        ],
    })
}

/// Primo filtro del profilo `exec` per il processo `own_pid`: azione
/// predefinita `Allow`, `Errno(EPERM)` sulle voci di [`EXEC_DENIED`],
/// architettura x86_64 controllata (un'altra uccide).
pub fn exec_deny_filter(own_pid: i32) -> Result<BpfProgram, ApplyError> {
    let own_pid = own_pid_u64(own_pid)?;
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    for rule in EXEC_DENIED {
        rules.insert(rule.nr, deny_matchers(rule, own_pid)?);
    }
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EPERM as u32),
        TargetArch::x86_64,
    )
    .map_err(|e| ApplyError::SeccompBuild(e.to_string()))?;
    filter
        .try_into()
        .map_err(|e: seccompiler::BackendError| ApplyError::SeccompBuild(e.to_string()))
}

fn bpf_stmt(code: u16, k: u32) -> sock_filter {
    sock_filter {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}

fn bpf_jeq(k: u32, jt: u8, jf: u8) -> sock_filter {
    sock_filter {
        code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
        jt,
        jf,
        k,
    }
}

/// Secondo filtro del profilo `exec`, scritto a mano (`seccompiler` non
/// confronta intervalli di numeri): architettura x86_64 (un'altra uccide),
/// chiamate x32 → `EPERM`, voci di [`EXEC_ENOSYS`] → `ENOSYS`, il resto
/// ammesso.
pub fn exec_enosys_filter() -> BpfProgram {
    let ld_abs = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
    let ret = (libc::BPF_RET | libc::BPF_K) as u16;
    let errno_ret = |e: i32| {
        bpf_stmt(
            ret,
            libc::SECCOMP_RET_ERRNO | (e as u32 & libc::SECCOMP_RET_DATA),
        )
    };
    let mut program = vec![
        // Architettura (offset 4 di `seccomp_data`).
        bpf_stmt(ld_abs, 4),
        bpf_jeq(AUDIT_ARCH_X86_64, 1, 0),
        bpf_stmt(ret, libc::SECCOMP_RET_KILL_PROCESS),
        // Numero della chiamata (offset 0).
        bpf_stmt(ld_abs, 0),
        sock_filter {
            code: (libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K) as u16,
            jt: 0,
            jf: 1,
            k: X32_SYSCALL_BIT as u32,
        },
        errno_ret(libc::EPERM),
    ];
    for (_, nr) in EXEC_ENOSYS {
        program.push(bpf_jeq(*nr as u32, 0, 1));
        program.push(errno_ret(libc::ENOSYS));
    }
    program.push(bpf_stmt(ret, libc::SECCOMP_RET_ALLOW));
    program
}

/// Carica i due filtri del profilo `exec` sul thread corrente (il
/// lanciatore ha un solo thread). Da qui le voci di P12 ricevono `EPERM` e
/// `clone3` `ENOSYS`; tutto il resto, `execve` compresa, è ammesso.
pub fn seccomp_exec(own_pid: i32) -> Result<(), ApplyError> {
    let deny = exec_deny_filter(own_pid)?;
    let enosys = exec_enosys_filter();
    seccompiler::apply_filter(&deny).map_err(|e| ApplyError::SeccompLoad(e.to_string()))?;
    seccompiler::apply_filter(&enosys).map_err(|e| ApplyError::SeccompLoad(e.to_string()))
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

    #[test]
    fn exec_rlimits_are_the_documented_ones() {
        let rows: Vec<(&str, i32, u64, u64)> = exec_rlimits(5)
            .iter()
            .map(|l| (l.name, l.resource, l.soft, l.hard))
            .collect();
        assert_eq!(
            rows,
            [
                ("AS", libc::RLIMIT_AS as i32, 1024 * MIB, 1024 * MIB),
                ("CPU", libc::RLIMIT_CPU as i32, 6, 7),
                ("NOFILE", libc::RLIMIT_NOFILE as i32, 64, 64),
                ("FSIZE", libc::RLIMIT_FSIZE as i32, 0, 0),
                ("CORE", libc::RLIMIT_CORE as i32, 0, 0),
            ]
        );
        let cpu = exec_rlimits(30)[1];
        assert_eq!((cpu.soft, cpu.hard), (31, 32));
    }

    #[test]
    fn set_exec_rlimits_applies_in_child() {
        let outcome = in_child(|| {
            if set_exec_rlimits(5).is_err() {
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
            if (limit.rlim_cur, limit.rlim_max) != (64, 64) {
                return 12;
            }
            0
        });
        assert_eq!(outcome, (Some(0), None));
    }

    /// Esito (`rc`, `errno`) di `call` sotto il profilo `exec`, nel figlio,
    /// codificato come uscita: 0 se coincide con `expected`, altrimenti 1.
    /// `prepare` gira prima del filtro (per esempio `setpgid`).
    fn exec_outcome(
        prepare: fn(),
        call: impl FnOnce() -> (i64, i32),
        expected: (i64, i32),
    ) -> bool {
        in_child(|| {
            prepare();
            // SAFETY: getpid non fallisce.
            let pid = unsafe { libc::getpid() };
            if seccomp_exec(pid).is_err() {
                return 10;
            }
            let (rc, err) = call();
            let got = (rc, if rc == -1 { err } else { 0 });
            if got == expected { 0 } else { 1 }
        }) == (Some(0), None)
    }

    fn sys(f: impl FnOnce() -> i64) -> impl FnOnce() -> (i64, i32) {
        move || {
            let rc = f();
            (rc, errno())
        }
    }

    fn own_group() {
        // SAFETY: il figlio diventa capo del proprio gruppo, prima del filtro.
        unsafe { libc::setpgid(0, 0) };
    }

    fn nothing() {}

    /// Chiamata con nome, per gli elenchi dei test.
    type Named = (&'static str, fn() -> i64);
    /// Chiamata con nome ed esito atteso (`rc`, `errno`).
    type Case = (&'static str, fn() -> i64, (i64, i32));

    const OK: (i64, i32) = (0, 0);
    const EPERM: (i64, i32) = (-1, libc::EPERM);

    #[test]
    fn exec_kill_rules() {
        // SAFETY (per tutti i blocchi sotto): segnale 0, nessun effetto oltre
        // al controllo dei permessi.
        let denied: [Named; 3] = [
            ("kill(getppid)", || unsafe {
                libc::syscall(libc::SYS_kill, libc::getppid(), 0)
            }),
            ("kill(-1)", || unsafe {
                libc::syscall(libc::SYS_kill, -1, 0)
            }),
            ("kill(-getppid)", || unsafe {
                libc::syscall(libc::SYS_kill, -libc::getppid(), 0)
            }),
        ];
        for (name, call) in denied {
            assert!(exec_outcome(own_group, sys(call), EPERM), "{name}");
        }
        let allowed: [Named; 3] = [
            ("kill(0)", || unsafe { libc::syscall(libc::SYS_kill, 0, 0) }),
            ("kill(getpid)", || unsafe {
                libc::syscall(libc::SYS_kill, libc::getpid(), 0)
            }),
            ("kill(-getpid)", || unsafe {
                libc::syscall(libc::SYS_kill, -libc::getpid(), 0)
            }),
        ];
        for (name, call) in allowed {
            assert!(exec_outcome(own_group, sys(call), OK), "{name}");
        }
        // Segnali a thread: solo verso il proprio tid/tgid.
        let tgkill_other: fn() -> i64 =
            || unsafe { libc::syscall(libc::SYS_tgkill, libc::getppid(), libc::getppid(), 0) };
        assert!(
            exec_outcome(nothing, sys(tgkill_other), EPERM),
            "tgkill altrui"
        );
        let tkill_other: fn() -> i64 =
            || unsafe { libc::syscall(libc::SYS_tkill, libc::getppid(), 0) };
        assert!(
            exec_outcome(nothing, sys(tkill_other), EPERM),
            "tkill altrui"
        );
        let tgkill_own: fn() -> i64 =
            || unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), libc::getpid(), 0) };
        assert!(exec_outcome(nothing, sys(tgkill_own), OK), "tgkill proprio");
    }

    #[test]
    fn exec_denies_socket_ptrace_pidfd() {
        // SAFETY (per tutti i blocchi sotto): le chiamate negate non hanno
        // effetto; quelle ammesse creano descrittori del solo figlio.
        let cases: [Case; 12] = [
            (
                "socketpair(AF_UNIX, SOCK_DGRAM)",
                || unsafe {
                    let mut fds = [0i32; 2];
                    libc::syscall(
                        libc::SYS_socketpair,
                        libc::AF_UNIX,
                        libc::SOCK_DGRAM,
                        0,
                        fds.as_mut_ptr(),
                    )
                },
                EPERM,
            ),
            (
                "socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC)",
                || unsafe {
                    let mut fds = [0i32; 2];
                    libc::syscall(
                        libc::SYS_socketpair,
                        libc::AF_UNIX,
                        libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
                        0,
                        fds.as_mut_ptr(),
                    )
                },
                OK,
            ),
            (
                "clone(CLONE_PARENT)",
                || unsafe {
                    libc::syscall(
                        libc::SYS_clone,
                        libc::CLONE_PARENT | libc::SIGCHLD,
                        0,
                        0,
                        0,
                        0,
                    )
                },
                EPERM,
            ),
            (
                "socket",
                || unsafe { libc::syscall(libc::SYS_socket, libc::AF_UNIX, libc::SOCK_STREAM, 0) },
                EPERM,
            ),
            (
                "socketpair(AF_INET)",
                || unsafe {
                    let mut fds = [0i32; 2];
                    libc::syscall(
                        libc::SYS_socketpair,
                        libc::AF_INET,
                        libc::SOCK_STREAM,
                        0,
                        fds.as_mut_ptr(),
                    )
                },
                EPERM,
            ),
            (
                "socketpair(AF_UNIX)",
                || unsafe {
                    let mut fds = [0i32; 2];
                    libc::syscall(
                        libc::SYS_socketpair,
                        libc::AF_UNIX,
                        libc::SOCK_STREAM,
                        0,
                        fds.as_mut_ptr(),
                    )
                },
                OK,
            ),
            (
                "ptrace",
                || unsafe { libc::syscall(libc::SYS_ptrace, libc::PTRACE_TRACEME, 0, 0, 0) },
                EPERM,
            ),
            (
                "pidfd_open(getppid)",
                || unsafe { libc::syscall(libc::SYS_pidfd_open, libc::getppid(), 0) },
                EPERM,
            ),
            (
                "unshare(CLONE_NEWUSER)",
                || unsafe { libc::syscall(libc::SYS_unshare, libc::CLONE_NEWUSER) },
                EPERM,
            ),
            (
                "clone(CLONE_NEWNET)",
                || unsafe {
                    libc::syscall(
                        libc::SYS_clone,
                        libc::CLONE_NEWNET | libc::SIGCHLD,
                        0,
                        0,
                        0,
                        0,
                    )
                },
                EPERM,
            ),
            (
                "clone3",
                || unsafe { libc::syscall(libc::SYS_clone3, std::ptr::null::<u8>(), 0) },
                (-1, libc::ENOSYS),
            ),
            (
                "socket x32",
                || unsafe {
                    libc::syscall(
                        libc::SYS_socket | X32_SYSCALL_BIT,
                        libc::AF_INET,
                        libc::SOCK_STREAM,
                        0,
                    )
                },
                EPERM,
            ),
        ];
        for (name, call, expected) in cases {
            assert!(exec_outcome(nothing, sys(call), expected), "{name}");
        }
    }

    /// Priorità solo del proprio processo: con `PRIO_USER`/`PRIO_PGRP` (o
    /// `IOPRIO_WHO_USER`/`IOPRIO_WHO_PGRP`) `who` 0 vuol dire «il mio utente»
    /// o «il mio gruppo», server compreso.
    #[test]
    fn exec_priority_only_own_process() {
        // Il caso ammesso usa nice 19: un valore più basso di quello corrente
        // (i test possono girare già a 19) chiederebbe privilegi (EACCES) e
        // non proverebbe nulla sul filtro.
        // SAFETY (per tutti i blocchi sotto): le chiamate negate non hanno
        // effetto; quelle ammesse abbassano la priorità del solo figlio.
        let cases: [Case; 6] = [
            (
                "setpriority(PRIO_USER)",
                || unsafe { libc::syscall(libc::SYS_setpriority, PRIO_USER, 0, 19) },
                EPERM,
            ),
            (
                "setpriority(PRIO_PGRP)",
                || unsafe { libc::syscall(libc::SYS_setpriority, PRIO_PGRP, 0, 19) },
                EPERM,
            ),
            (
                "setpriority(PRIO_PROCESS)",
                || unsafe { libc::syscall(libc::SYS_setpriority, PRIO_PROCESS, 0, 19) },
                OK,
            ),
            (
                "ioprio_set(IOPRIO_WHO_USER)",
                || unsafe { libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_USER, 0, IOPRIO_BE_7) },
                EPERM,
            ),
            (
                "ioprio_set(IOPRIO_WHO_PGRP)",
                || unsafe { libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PGRP, 0, IOPRIO_BE_7) },
                EPERM,
            ),
            (
                "ioprio_set(IOPRIO_WHO_PROCESS)",
                || unsafe {
                    libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0, IOPRIO_BE_7)
                },
                OK,
            ),
        ];
        for (name, call, expected) in cases {
            assert!(exec_outcome(own_group, sys(call), expected), "{name}");
        }
    }

    const PRIO_PROCESS: i32 = 0;
    const PRIO_PGRP: i32 = 1;
    const PRIO_USER: i32 = 2;
    const IOPRIO_WHO_PROCESS: i32 = 1;
    const IOPRIO_WHO_PGRP: i32 = 2;
    const IOPRIO_WHO_USER: i32 = 3;
    /// `IOPRIO_PRIO_VALUE(IOPRIO_CLASS_BE, 7)`: la priorità più bassa della
    /// classe ordinaria, ammessa senza privilegi.
    const IOPRIO_BE_7: i32 = (2 << 13) | 7;

    /// C1: nessun cambio di modo, proprietario, attributi estesi, tempi o
    /// lunghezza di un file, nemmeno di uno dell'utente del servizio (Landlock
    /// sotto l'ABI 3 non li media). Il file è del test: senza il filtro ogni
    /// chiamata riuscirebbe (o darebbe un altro errore).
    #[test]
    fn exec_denies_file_metadata_changes() {
        let base = std::env::temp_dir().join(format!("exec-meta-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("bersaglio");
        std::fs::write(&file, b"contenuto").unwrap();
        let path = std::ffi::CString::new(file.to_string_lossy().into_owned()).unwrap();
        let p = path.as_ptr();
        let name = c"user.yggdrasil".as_ptr();
        let value = b"v".as_ptr();
        // Descrittore in sola lettura aperto prima del filtro.
        let ro = || {
            // SAFETY: `p` è una stringa C valida per tutto il test.
            unsafe { libc::open(p, libc::O_RDONLY | libc::O_CLOEXEC) }
        };
        type Boxed<'a> = Box<dyn FnOnce() -> i64 + 'a>;
        // SAFETY (per tutti i blocchi sotto): puntatori validi per tutto il
        // test; le chiamate negate non hanno effetto.
        let cases: Vec<(&str, Boxed)> = vec![
            (
                "chmod",
                Box::new(|| unsafe { libc::syscall(libc::SYS_chmod, p, 0o777) }),
            ),
            (
                "fchmod",
                Box::new(|| unsafe { libc::syscall(libc::SYS_fchmod, ro(), 0o777) }),
            ),
            (
                "fchmodat",
                Box::new(|| unsafe { libc::syscall(libc::SYS_fchmodat, libc::AT_FDCWD, p, 0o777) }),
            ),
            (
                "fchmodat2",
                Box::new(|| unsafe {
                    libc::syscall(libc::SYS_fchmodat2, libc::AT_FDCWD, p, 0o777, 0)
                }),
            ),
            (
                "chown",
                Box::new(|| unsafe { libc::syscall(libc::SYS_chown, p, -1, -1) }),
            ),
            (
                "lchown",
                Box::new(|| unsafe { libc::syscall(libc::SYS_lchown, p, -1, -1) }),
            ),
            (
                "fchown",
                Box::new(|| unsafe { libc::syscall(libc::SYS_fchown, ro(), -1, -1) }),
            ),
            (
                "fchownat",
                Box::new(|| unsafe {
                    libc::syscall(libc::SYS_fchownat, libc::AT_FDCWD, p, -1, -1, 0)
                }),
            ),
            (
                "setxattr",
                Box::new(|| unsafe { libc::syscall(libc::SYS_setxattr, p, name, value, 1, 0) }),
            ),
            (
                "lsetxattr",
                Box::new(|| unsafe { libc::syscall(libc::SYS_lsetxattr, p, name, value, 1, 0) }),
            ),
            (
                "fsetxattr",
                Box::new(|| unsafe { libc::syscall(libc::SYS_fsetxattr, ro(), name, value, 1, 0) }),
            ),
            (
                "removexattr",
                Box::new(|| unsafe { libc::syscall(libc::SYS_removexattr, p, name) }),
            ),
            (
                "lremovexattr",
                Box::new(|| unsafe { libc::syscall(libc::SYS_lremovexattr, p, name) }),
            ),
            (
                "fremovexattr",
                Box::new(|| unsafe { libc::syscall(libc::SYS_fremovexattr, ro(), name) }),
            ),
            (
                "setxattrat",
                Box::new(|| unsafe { libc::syscall(463, libc::AT_FDCWD, p, 0, 0, 0) }),
            ),
            (
                "removexattrat",
                Box::new(|| unsafe { libc::syscall(466, libc::AT_FDCWD, p, 0, name) }),
            ),
            (
                "utime",
                Box::new(|| unsafe { libc::syscall(libc::SYS_utime, p, std::ptr::null::<u8>()) }),
            ),
            (
                "utimes",
                Box::new(|| unsafe { libc::syscall(libc::SYS_utimes, p, std::ptr::null::<u8>()) }),
            ),
            (
                "futimesat",
                Box::new(|| unsafe {
                    libc::syscall(
                        libc::SYS_futimesat,
                        libc::AT_FDCWD,
                        p,
                        std::ptr::null::<u8>(),
                    )
                }),
            ),
            (
                "utimensat",
                Box::new(|| unsafe {
                    libc::syscall(
                        libc::SYS_utimensat,
                        libc::AT_FDCWD,
                        p,
                        std::ptr::null::<u8>(),
                        0,
                    )
                }),
            ),
            (
                "truncate",
                Box::new(|| unsafe { libc::syscall(libc::SYS_truncate, p, 0) }),
            ),
            (
                "ftruncate",
                Box::new(|| unsafe { libc::syscall(libc::SYS_ftruncate, ro(), 0) }),
            ),
            (
                "ioctl(FS_IOC_SETFLAGS)",
                Box::new(|| unsafe {
                    let flags: libc::c_long = 0;
                    libc::syscall(
                        libc::SYS_ioctl,
                        ro(),
                        libc::FS_IOC_SETFLAGS,
                        &flags as *const libc::c_long,
                    )
                }),
            ),
        ];
        let mut failed = Vec::new();
        for (name, call) in cases {
            if !exec_outcome(nothing, sys(call), EPERM) {
                failed.push(name);
            }
        }
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(&file).unwrap();
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(failed, Vec::<&str>::new());
        assert_ne!(meta.permissions().mode() & 0o777, 0o777, "modo cambiato");
        assert_eq!(meta.len(), 9, "file troncato");
    }

    /// I1: nessun proprietario SIGIO su un descrittore (il kernel manderebbe
    /// il segnale scelto con `F_SETSIG`, anche SIGKILL, al server). Landlock lo
    /// media solo dall'ABI 6.
    #[test]
    fn exec_denies_sigio_owner() {
        // SAFETY (per tutti i blocchi sotto): la pipe è del solo figlio; le
        // chiamate negate non hanno effetto.
        fn pipe_fd() -> i32 {
            let mut fds = [0i32; 2];
            unsafe { libc::pipe(fds.as_mut_ptr()) };
            fds[0]
        }
        let cases: [Case; 6] = [
            (
                "fcntl(F_SETOWN, getppid)",
                || unsafe {
                    libc::syscall(libc::SYS_fcntl, pipe_fd(), libc::F_SETOWN, libc::getppid())
                },
                EPERM,
            ),
            (
                "fcntl(F_SETOWN_EX, getppid)",
                || unsafe {
                    let owner = [1i32, libc::getppid()];
                    libc::syscall(libc::SYS_fcntl, pipe_fd(), 15, owner.as_ptr())
                },
                EPERM,
            ),
            (
                "fcntl(F_SETSIG, SIGKILL)",
                || unsafe { libc::syscall(libc::SYS_fcntl, pipe_fd(), 10, libc::SIGKILL) },
                EPERM,
            ),
            (
                "ioctl(FIOSETOWN, getppid)",
                || unsafe {
                    let pid = libc::getppid();
                    libc::syscall(libc::SYS_ioctl, pipe_fd(), 0x8901, &pid as *const i32)
                },
                EPERM,
            ),
            (
                "ioctl(SIOCSPGRP, getppid)",
                || unsafe {
                    let pid = libc::getppid();
                    libc::syscall(libc::SYS_ioctl, pipe_fd(), 0x8902, &pid as *const i32)
                },
                EPERM,
            ),
            (
                "fcntl(F_GETFL)",
                || unsafe {
                    let rc = libc::syscall(libc::SYS_fcntl, pipe_fd(), libc::F_GETFL);
                    if rc >= 0 { 0 } else { rc }
                },
                OK,
            ),
        ];
        for (name, call, expected) in cases {
            assert!(exec_outcome(nothing, sys(call), expected), "{name}");
        }
    }

    /// Secondo giro: `O_RDONLY|O_TRUNC` tronca un file che l'uid può
    /// scrivere, e Landlock sotto l'ABI 3 controlla solo `ReadFile`.
    /// `openat2` (flag in memoria) dà `ENOSYS` e la libc ripiega su `openat`.
    #[test]
    fn exec_denies_read_only_truncating_open() {
        let base = std::env::temp_dir().join(format!("exec-trunc-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("bersaglio");
        std::fs::write(&file, b"contenuto").unwrap();
        let path = std::ffi::CString::new(file.to_string_lossy().into_owned()).unwrap();
        let p = path.as_ptr();
        let ok_fd = |rc: i64| if rc >= 0 { 0 } else { rc };
        type Boxed<'a> = Box<dyn FnOnce() -> i64 + 'a>;
        // SAFETY (per tutti i blocchi sotto): puntatori validi per tutto il
        // test; le chiamate negate non hanno effetto.
        let cases: Vec<(&str, Boxed, (i64, i32))> = vec![
            (
                "open(O_RDONLY|O_TRUNC)",
                Box::new(|| unsafe {
                    libc::syscall(libc::SYS_open, p, libc::O_RDONLY | libc::O_TRUNC)
                }),
                EPERM,
            ),
            (
                "openat(O_RDONLY|O_TRUNC|O_CLOEXEC)",
                Box::new(|| unsafe {
                    libc::syscall(
                        libc::SYS_openat,
                        libc::AT_FDCWD,
                        p,
                        libc::O_RDONLY | libc::O_TRUNC | libc::O_CLOEXEC,
                    )
                }),
                EPERM,
            ),
            // Modo d'accesso 3 («nessun accesso», solo ioctl): Landlock
            // sotto l'ABI 3 non chiede alcun diritto, il DAC passa per il
            // proprietario e il kernel tronca.
            (
                "open(3|O_TRUNC)",
                Box::new(|| unsafe { libc::syscall(libc::SYS_open, p, 3 | libc::O_TRUNC) }),
                EPERM,
            ),
            (
                "openat(3|O_TRUNC)",
                Box::new(|| unsafe {
                    libc::syscall(libc::SYS_openat, libc::AT_FDCWD, p, 3 | libc::O_TRUNC)
                }),
                EPERM,
            ),
            (
                "openat2",
                Box::new(|| unsafe {
                    let how = [0u64; 3];
                    libc::syscall(libc::SYS_openat2, libc::AT_FDCWD, p, how.as_ptr(), 24)
                }),
                (-1, libc::ENOSYS),
            ),
            (
                "open(O_RDONLY)",
                Box::new(move || {
                    ok_fd(unsafe { libc::syscall(libc::SYS_open, p, libc::O_RDONLY) })
                }),
                OK,
            ),
            (
                "openat(O_RDONLY)",
                Box::new(move || {
                    ok_fd(unsafe {
                        libc::syscall(libc::SYS_openat, libc::AT_FDCWD, p, libc::O_RDONLY)
                    })
                }),
                OK,
            ),
            // `2>/dev/null` delle shell: O_WRONLY|O_CREAT|O_TRUNC resta
            // ammessa (la scrittura la decide Landlock).
            (
                "openat(/dev/null, O_WRONLY|O_CREAT|O_TRUNC)",
                Box::new(move || {
                    ok_fd(unsafe {
                        libc::syscall(
                            libc::SYS_openat,
                            libc::AT_FDCWD,
                            c"/dev/null".as_ptr(),
                            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                            0o666,
                        )
                    })
                }),
                OK,
            ),
        ];
        let mut failed = Vec::new();
        for (name, call, expected) in cases {
            if !exec_outcome(nothing, sys(call), expected) {
                failed.push(name);
            }
        }
        let len = std::fs::metadata(&file).unwrap().len();
        let _ = std::fs::remove_dir_all(&base);
        // Insieme: nel rosso si vede anche se il file è stato troncato.
        assert_eq!((failed, len), (Vec::<&str>::new(), 9));
    }

    /// `fork` e `wait4` (una shell che lancia un comando) restano ammesse.
    #[test]
    fn exec_allows_fork_and_wait() {
        let fork_and_wait: fn() -> i64 = || {
            // SAFETY: il nipote esce subito con `_exit`; il figlio lo raccoglie.
            unsafe {
                let pid = libc::fork();
                if pid == 0 {
                    libc::_exit(7);
                }
                if pid < 0 {
                    return -1;
                }
                let mut status = 0;
                if libc::waitpid(pid, &mut status, 0) != pid {
                    return -1;
                }
                if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 7 {
                    0
                } else {
                    -2
                }
            }
        };
        assert!(exec_outcome(nothing, sys(fork_and_wait), OK));
    }

    fn open_path(path: &std::path::Path) -> OwnedFd {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH)
            .open(path)
            .unwrap();
        OwnedFd::from(file)
    }

    fn read_ok(path: &std::path::Path) -> Result<(), i32> {
        std::fs::read(path)
            .map(|_| ())
            .map_err(|e| e.raw_os_error().unwrap_or(0))
    }

    #[test]
    fn landlock_exec_reads_only_the_rules() {
        let base = std::env::temp_dir().join(format!("landlock-exec-{}", std::process::id()));
        let sub = base.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let inside = base.join("dentro.txt");
        let outside = base.join("fuori.txt");
        let in_sub = sub.join("elenco.txt");
        for path in [&inside, &outside, &in_sub] {
            std::fs::write(path, b"x").unwrap();
        }
        // `ReadDir` su un file si riduce ai diritti dei file (P13).
        let rules = vec![
            (open_path(&inside), ExecAccess::ReadDir),
            (open_path(&sub), ExecAccess::ReadDir),
        ];
        let outcome = in_child(|| {
            match landlock_exec(&rules) {
                Ok(abi) if abi >= 1 => {}
                _ => return 10,
            }
            if read_ok(&inside).is_err() {
                return 11;
            }
            if read_ok(&in_sub).is_err() {
                return 12;
            }
            if std::fs::read_dir(&sub).is_err() {
                return 13;
            }
            if read_ok(&outside) != Err(libc::EACCES) {
                return 14;
            }
            // SAFETY: argv e envp vuoti terminati da NULL.
            let rc = unsafe {
                let argv = [std::ptr::null::<libc::c_char>()];
                libc::execve(c"/usr/bin/true".as_ptr(), argv.as_ptr(), argv.as_ptr())
            };
            if rc != -1 || errno() != libc::EACCES {
                return 15;
            }
            0
        });
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(outcome, (Some(0), None));
    }

    fn pinned_rule(path: &std::path::Path, dev: u64, ino: u64, optional: bool) -> LandlockRule {
        let text = path.to_string_lossy().into_owned();
        LandlockRule {
            path: text.clone(),
            access: ExecAccess::ReadDir,
            optional,
            pinned: Some(PathRef {
                path: text,
                dev,
                ino,
            }),
        }
    }

    fn dev_ino(path: &std::path::Path) -> (u64, u64) {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.dev(), meta.ino())
    }

    /// P5: i file con `PathRef` si aprono senza seguire l'ultimo
    /// collegamento e con `dev`/`ino` uguali a quelli del server; un
    /// `read_path` diverso si salta, un file del programma diverso è
    /// `ExecMissing`.
    #[test]
    fn open_pinned_rules_checks_dev_ino_and_symlinks() {
        let base = std::env::temp_dir().join(format!("pinned-exec-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let file = base.join("dati.conf");
        let other = base.join("altro.conf");
        let link = base.join("collegamento.conf");
        std::fs::write(&file, b"x").unwrap();
        std::fs::write(&other, b"y").unwrap();
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let (dev, ino) = dev_ino(&file);
        let (_, other_ino) = dev_ino(&other);

        // Giusto: aperto.
        let opened = open_pinned_rules(&[pinned_rule(&file, dev, ino, true)]).unwrap();
        assert_eq!((opened.fds.len(), opened.skipped), (1, 0));
        // `ino` diverso su un `read_path`: saltato.
        let opened = open_pinned_rules(&[pinned_rule(&file, dev, other_ino, true)]).unwrap();
        assert_eq!((opened.fds.len(), opened.skipped), (0, 1));
        // Collegamento con `dev`/`ino` del bersaglio: non seguito, saltato.
        let opened = open_pinned_rules(&[pinned_rule(&link, dev, ino, true)]).unwrap();
        assert_eq!((opened.fds.len(), opened.skipped), (0, 1));
        // Sparito: saltato.
        let gone = base.join("sparito.conf");
        let opened = open_pinned_rules(&[pinned_rule(&gone, dev, ino, true)]).unwrap();
        assert_eq!((opened.fds.len(), opened.skipped), (0, 1));
        // File del programma (non facoltativo) diverso, collegato o sparito:
        // `ExecMissing`.
        for rule in [
            pinned_rule(&file, dev, other_ino, false),
            pinned_rule(&link, dev, ino, false),
            pinned_rule(&gone, dev, ino, false),
        ] {
            assert!(matches!(
                open_pinned_rules(&[rule]),
                Err(ApplyError::ExecMissing)
            ));
        }
        // Le due funzioni non si scambiano le regole.
        let system = LandlockRule {
            path: "/dev/null".to_owned(),
            access: ExecAccess::ReadFile,
            optional: false,
            pinned: None,
        };
        assert!(open_pinned_rules(std::slice::from_ref(&system)).is_err());
        assert!(open_exec_rules(&[pinned_rule(&file, dev, ino, true)]).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn open_exec_rules_skips_only_optional_missing() {
        let rule = |path: &str, optional| LandlockRule {
            path: path.to_owned(),
            access: ExecAccess::ReadFile,
            optional,
            pinned: None,
        };
        let opened = open_exec_rules(&[
            rule("/dev/null", false),
            rule("/percorso/che/non/esiste", true),
        ])
        .unwrap();
        assert_eq!(opened.len(), 1);
        assert!(matches!(
            open_exec_rules(&[rule("/percorso/che/non/esiste", false)]),
            Err(ApplyError::LandlockPath(libc::ENOENT))
        ));
    }
}
