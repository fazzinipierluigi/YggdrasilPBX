//! Profili seccomp come dati (§10.3 della spec, Ruling P4 e 5).
//!
//! [`RUN_SYSCALLS`] è la lista ammessa dei modi `run`, `check` e `probe`:
//! ogni chiamata assente uccide il processo (`SECCOMP_RET_KILL_PROCESS`), e
//! `apply::seccomp_run` controlla anche l'architettura (`AUDIT_ARCH_X86_64`;
//! i numeri x32, con il bit `__X32_SYSCALL_BIT`, non sono nella lista e quindi
//! uccidono). La lista nasce dal §10.3 ed è stata verificata con `strace` nel
//! Task 1 (docs/progress/tasks/2026-12-17-prova-muspell.md): sotto il filtro
//! `muspell` chiama solo `mmap`, `munmap`, `mremap`, `write(1)` ed
//! `exit_group`; le altre voci sono motivate una per una nel campo `why`.
//!
//! Nessuna voce apre file (`open`, `openat`, `openat2`: musl su x86_64 usa
//! `open`), socket o processi, né porta memoria eseguibile.
//!
//! `newfstatat` e `statx` **non** sono ammesse, nemmeno su un descrittore
//! 0-2 con `AT_EMPTY_PATH`: seccomp legge solo i registri, non il percorso,
//! e con un percorso assoluto il descrittore è ignorato; Landlock non media
//! `stat`, quindi chi uscisse da QuickJS leggerebbe i metadati di qualunque
//! file (per esempio `master.key`). Su x86_64 `fstat` di musl usa
//! direttamente `SYS_fstat` (ammessa solo sui descrittori 0-2), e lo `strace`
//! del Task 1 non ha mai visto né `newfstatat` né `statx`.

/// Condizione sugli argomenti di una chiamata ammessa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgCond {
    /// Nessuna condizione.
    Any,
    /// Primo argomento (descrittore) minore o uguale al valore.
    FdAtMost(u32),
    /// Terzo argomento (`prot`) senza `PROT_EXEC`.
    NoProtExec,
    /// Primo argomento uguale al pid del processo, costante nel filtro
    /// (`muspell` ha un solo thread: il tid coincide con il pid).
    OwnPid,
    /// `ioctl(fd ≤ 2, TCGETS)`.
    IoctlTcgets,
}

/// Una chiamata ammessa, con il motivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyscallRule {
    pub name: &'static str,
    pub nr: i64,
    pub cond: ArgCond,
    pub why: &'static str,
}

const fn rule(name: &'static str, nr: i64, cond: ArgCond, why: &'static str) -> SyscallRule {
    SyscallRule {
        name,
        nr,
        cond,
        why,
    }
}

/// Lista ammessa del profilo `run` (anche `check` e `probe`).
pub const RUN_SYSCALLS: &[SyscallRule] = &[
    rule(
        "read",
        libc::SYS_read,
        ArgCond::FdAtMost(2),
        "cornici del server su stdin (http_reply, exec_reply)",
    ),
    rule(
        "write",
        libc::SYS_write,
        ArgCond::FdAtMost(2),
        "cornici verso il server su stdout, messaggi di panico su stderr",
    ),
    rule(
        "close",
        libc::SYS_close,
        ArgCond::Any,
        "chiusura dei descrittori ereditati dalla libreria standard",
    ),
    rule("exit", libc::SYS_exit, ArgCond::Any, "fine del thread"),
    rule(
        "exit_group",
        libc::SYS_exit_group,
        ArgCond::Any,
        "fine del processo (osservata nel Task 1)",
    ),
    rule(
        "brk",
        libc::SYS_brk,
        ArgCond::Any,
        "allocatore di musl per i blocchi piccoli",
    ),
    rule(
        "mmap",
        libc::SYS_mmap,
        ArgCond::NoProtExec,
        "allocatore di QuickJS (osservata nel Task 1), mai memoria eseguibile",
    ),
    rule(
        "mprotect",
        libc::SYS_mprotect,
        ArgCond::NoProtExec,
        "pagine di guardia dell'allocatore, mai memoria eseguibile",
    ),
    rule(
        "munmap",
        libc::SYS_munmap,
        ArgCond::Any,
        "rilascio della memoria (osservata nel Task 1)",
    ),
    rule(
        "mremap",
        libc::SYS_mremap,
        ArgCond::Any,
        "crescita di array e stringhe di QuickJS (osservata nel Task 1)",
    ),
    rule(
        "madvise",
        libc::SYS_madvise,
        ArgCond::Any,
        "restituzione delle pagine libere da parte dell'allocatore",
    ),
    rule(
        "rt_sigreturn",
        libc::SYS_rt_sigreturn,
        ArgCond::Any,
        "ritorno da un gestore di segnale",
    ),
    rule(
        "rt_sigprocmask",
        libc::SYS_rt_sigprocmask,
        ArgCond::Any,
        "maschera dei segnali usata da `abort` della libreria standard",
    ),
    rule(
        "rt_sigaction",
        libc::SYS_rt_sigaction,
        ArgCond::Any,
        "`abort` ripristina il gestore predefinito di SIGABRT",
    ),
    rule(
        "sigaltstack",
        libc::SYS_sigaltstack,
        ArgCond::Any,
        "pila alternativa del gestore di overflow della pila di Rust",
    ),
    rule(
        "futex",
        libc::SYS_futex,
        ArgCond::Any,
        "lock interni della libreria standard (un solo thread: mai conteso)",
    ),
    rule(
        "clock_gettime",
        libc::SYS_clock_gettime,
        ArgCond::Any,
        "orologio della scadenza e di `Date` quando il vDSO non basta",
    ),
    rule(
        "clock_nanosleep",
        libc::SYS_clock_nanosleep,
        ArgCond::Any,
        "attese brevi della libreria standard",
    ),
    rule(
        "gettimeofday",
        libc::SYS_gettimeofday,
        ArgCond::Any,
        "`Date.now` di QuickJS quando il vDSO non basta",
    ),
    rule(
        "getrandom",
        libc::SYS_getrandom,
        ArgCond::Any,
        "semi casuali (`Math.random`, tabelle hash)",
    ),
    rule(
        "getpid",
        libc::SYS_getpid,
        ArgCond::Any,
        "`abort` legge il proprio pid prima di `tgkill`",
    ),
    rule(
        "gettid",
        libc::SYS_gettid,
        ArgCond::Any,
        "`abort` legge il proprio tid prima di `tgkill`",
    ),
    rule(
        "tgkill",
        libc::SYS_tgkill,
        ArgCond::OwnPid,
        "`abort` di glibc (panico): solo verso il proprio pid, costante nel filtro",
    ),
    rule(
        "tkill",
        libc::SYS_tkill,
        ArgCond::OwnPid,
        "`abort`/`raise` di musl (panico → SIGABRT, non SIGSYS): solo verso il proprio tid, costante nel filtro",
    ),
    rule(
        "fstat",
        libc::SYS_fstat,
        ArgCond::FdAtMost(2),
        "controlli della libreria standard sui descrittori 0-2 (`fstat` di musl su x86_64)",
    ),
    rule(
        "lseek",
        libc::SYS_lseek,
        ArgCond::Any,
        "posizione dei flussi standard (sulle pipe fallisce con ESPIPE)",
    ),
    rule(
        "ioctl",
        libc::SYS_ioctl,
        ArgCond::IoctlTcgets,
        "`isatty` della libreria standard sui descrittori 0-2",
    ),
    rule(
        "poll",
        libc::SYS_poll,
        ArgCond::Any,
        "controllo dei descrittori standard all'avvio della libreria",
    ),
    rule(
        "ppoll",
        libc::SYS_ppoll,
        ArgCond::Any,
        "come `poll`, variante usata da alcune versioni di musl",
    ),
];

/// Valore di `TCGETS` per il filtro (`u64` in glibc, `i32` in musl).
#[allow(clippy::unnecessary_cast)]
pub const TCGETS: u64 = libc::TCGETS as u64;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_profile_is_the_documented_one() {
        use ArgCond::*;
        let expected: &[(&str, i64, ArgCond)] = &[
            ("read", libc::SYS_read, FdAtMost(2)),
            ("write", libc::SYS_write, FdAtMost(2)),
            ("close", libc::SYS_close, Any),
            ("exit", libc::SYS_exit, Any),
            ("exit_group", libc::SYS_exit_group, Any),
            ("brk", libc::SYS_brk, Any),
            ("mmap", libc::SYS_mmap, NoProtExec),
            ("mprotect", libc::SYS_mprotect, NoProtExec),
            ("munmap", libc::SYS_munmap, Any),
            ("mremap", libc::SYS_mremap, Any),
            ("madvise", libc::SYS_madvise, Any),
            ("rt_sigreturn", libc::SYS_rt_sigreturn, Any),
            ("rt_sigprocmask", libc::SYS_rt_sigprocmask, Any),
            ("rt_sigaction", libc::SYS_rt_sigaction, Any),
            ("sigaltstack", libc::SYS_sigaltstack, Any),
            ("futex", libc::SYS_futex, Any),
            ("clock_gettime", libc::SYS_clock_gettime, Any),
            ("clock_nanosleep", libc::SYS_clock_nanosleep, Any),
            ("gettimeofday", libc::SYS_gettimeofday, Any),
            ("getrandom", libc::SYS_getrandom, Any),
            ("getpid", libc::SYS_getpid, Any),
            ("gettid", libc::SYS_gettid, Any),
            ("tgkill", libc::SYS_tgkill, OwnPid),
            ("tkill", libc::SYS_tkill, OwnPid),
            ("fstat", libc::SYS_fstat, FdAtMost(2)),
            ("lseek", libc::SYS_lseek, Any),
            ("ioctl", libc::SYS_ioctl, IoctlTcgets),
            ("poll", libc::SYS_poll, Any),
            ("ppoll", libc::SYS_ppoll, Any),
        ];
        let actual: Vec<(&str, i64, ArgCond)> = RUN_SYSCALLS
            .iter()
            .map(|r| (r.name, r.nr, r.cond))
            .collect();
        assert_eq!(actual, expected);
        for r in RUN_SYSCALLS {
            assert!(r.why.len() > 10, "{} senza motivo", r.name);
        }
        let mut nrs: Vec<i64> = RUN_SYSCALLS.iter().map(|r| r.nr).collect();
        nrs.sort_unstable();
        nrs.dedup();
        assert_eq!(nrs.len(), RUN_SYSCALLS.len(), "chiamata ripetuta");
    }

    #[test]
    fn run_profile_never_allows_open_socket_or_process() {
        let forbidden = [
            ("open", libc::SYS_open),
            ("openat", libc::SYS_openat),
            ("openat2", libc::SYS_openat2),
            ("creat", libc::SYS_creat),
            ("open_by_handle_at", libc::SYS_open_by_handle_at),
            ("socket", libc::SYS_socket),
            ("socketpair", libc::SYS_socketpair),
            ("connect", libc::SYS_connect),
            ("bind", libc::SYS_bind),
            ("sendto", libc::SYS_sendto),
            ("sendmsg", libc::SYS_sendmsg),
            ("fork", libc::SYS_fork),
            ("vfork", libc::SYS_vfork),
            ("clone", libc::SYS_clone),
            ("clone3", libc::SYS_clone3),
            ("execve", libc::SYS_execve),
            ("execveat", libc::SYS_execveat),
            ("ptrace", libc::SYS_ptrace),
            ("kill", libc::SYS_kill),
            ("newfstatat", libc::SYS_newfstatat),
            ("statx", libc::SYS_statx),
            ("stat", libc::SYS_stat),
            ("lstat", libc::SYS_lstat),
            ("access", libc::SYS_access),
            ("faccessat", libc::SYS_faccessat),
            ("readlink", libc::SYS_readlink),
            ("process_vm_readv", libc::SYS_process_vm_readv),
            ("process_vm_writev", libc::SYS_process_vm_writev),
            ("pkey_mprotect", libc::SYS_pkey_mprotect),
            ("memfd_create", libc::SYS_memfd_create),
            ("prctl", libc::SYS_prctl),
            ("seccomp", libc::SYS_seccomp),
        ];
        for (name, nr) in forbidden {
            assert!(
                !RUN_SYSCALLS.iter().any(|r| r.nr == nr || r.name == name),
                "{name} ammessa"
            );
        }
        for r in RUN_SYSCALLS {
            assert!(
                !r.name.starts_with("open")
                    && !r.name.starts_with("socket")
                    && !r.name.starts_with("clone")
                    && !r.name.starts_with("exec")
                    && !r.name.starts_with("process_vm"),
                "{} ammessa",
                r.name
            );
        }
        // Ogni chiamata che mappa o protegge memoria esclude `PROT_EXEC`.
        for r in RUN_SYSCALLS
            .iter()
            .filter(|r| r.nr == libc::SYS_mmap || r.nr == libc::SYS_mprotect)
        {
            assert_eq!(r.cond, ArgCond::NoProtExec, "{}", r.name);
        }
        // Segnali solo verso sé stesso.
        for name in ["tgkill", "tkill"] {
            let rule = RUN_SYSCALLS.iter().find(|r| r.name == name);
            assert_eq!(rule.map(|r| r.cond), Some(ArgCond::OwnPid), "{name}");
        }
    }
}
