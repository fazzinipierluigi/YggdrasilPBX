//! Profili seccomp come dati (§10.3 della spec, Ruling P4 e 5).
//!
//! Il profilo `exec` del pezzo 4b ([`EXEC_DENIED`], [`EXEC_ENOSYS`],
//! [`exec_landlock_rules`]) è in fondo al file: lista **negata** con azione
//! predefinita ammessa (P12), per il programma lanciato da `muspell exec`.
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

use crate::proto::{ExecSpec, PathRef};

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

// --- Profilo `exec` (pezzo 4b, P12 e P13) ---------------------------------

/// Condizione di una chiamata **negata** dal profilo `exec` (P12): la
/// chiamata riceve `EPERM` solo se la condizione è vera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyCond {
    /// Sempre.
    Always,
    /// `socketpair`: dominio (arg 0) diverso da `AF_UNIX`, oppure tipo
    /// (arg 1, `type & 0xf`) fuori da [`SOCKETPAIR_TYPES`] (una regola
    /// `MaskedEq` per ogni tipo negato).
    NotUnixStream,
    /// Primo argomento (flag di `clone`) con uno dei [`CLONE_DENIED_FLAGS`]
    /// (una regola `MaskedEq` per flag).
    CloneDeniedFlags,
    /// `kill`: pid diverso dal proprio, da `0` e da `-proprio`.
    PidNotSelfOrZero,
    /// `tkill`: tid diverso dal proprio.
    TidNotSelf,
    /// `tgkill`, `rt_sigqueueinfo`, `rt_tgsigqueueinfo`: tgid diverso dal
    /// proprio.
    TgidNotSelf,
    /// L'argomento indicato (pid) diverso da `0` (cioè sé stesso).
    PidNotZero(u8),
    /// `setpriority`, `ioprio_set`: primo argomento (`which`) diverso dal
    /// valore «processo» indicato, oppure secondo (`who`) diverso da `0`.
    /// Con `which` utente o gruppo, `who` 0 vuol dire «il mio utente» o «il
    /// mio gruppo», server compreso: si ammette solo il proprio processo.
    NotOwnProcess(u32),
    /// `ioctl`, `fcntl`: secondo argomento (richiesta o comando, `unsigned
    /// int` nel kernel) uguale a uno dei valori (una regola `Eq` per valore).
    CmdIn(&'static [u32]),
    /// `open`, `openat`: l'argomento dei flag indicato apre in sola lettura
    /// o con il modo 3 («nessun accesso», per cui Landlock sotto l'ABI 3 non
    /// chiede diritti) insieme a `O_TRUNC` (`flags & (O_ACCMODE | O_TRUNC)`
    /// uguale a `O_TRUNC` o a `O_ACCMODE | O_TRUNC`). Il kernel
    /// tronca chiedendo solo il permesso DAC di scrittura, che l'uid del
    /// servizio ha sui propri file, mentre Landlock sotto l'ABI 3 controlla
    /// solo `ReadFile`. Le aperture in scrittura le decide Landlock
    /// (`/dev/null` soltanto, dove `O_TRUNC` non ha effetto).
    ReadOnlyTrunc(u8),
}

/// Una chiamata negata dal profilo `exec`, con il motivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DenyRule {
    pub name: &'static str,
    pub nr: i64,
    pub cond: DenyCond,
    pub why: &'static str,
}

const fn deny(name: &'static str, nr: i64, cond: DenyCond, why: &'static str) -> DenyRule {
    DenyRule {
        name,
        nr,
        cond,
        why,
    }
}

/// Richieste `ioctl` che cambiano i metadati di un file aperto in sola
/// lettura (controllo del proprietario, non del modo di apertura) e che
/// Landlock non media sui file normali: `FS_IOC_SETFLAGS` (anche la forma a
/// 32 bit), `FS_IOC_FSSETXATTR`, `FS_IOC_SETVERSION`, `FS_IOC_ENABLE_VERITY`
/// (rende il file immutabile per sempre), `FS_IOC_SET_ENCRYPTION_POLICY`;
/// poi `FIOSETOWN` e `SIOCSPGRP`, proprietario di SIGIO come in
/// [`EXEC_FCNTL_DENIED`]; `EXT4_IOC_SETVERSION`.
pub const EXEC_IOCTL_DENIED: &[u32] = &[
    FS_IOC_SETFLAGS,
    FS_IOC32_SETFLAGS,
    FS_IOC_FSSETXATTR,
    FS_IOC_SETVERSION,
    FS_IOC_ENABLE_VERITY,
    FS_IOC_SET_ENCRYPTION_POLICY,
    FIOSETOWN,
    SIOCSPGRP,
    EXT4_IOC_SETVERSION,
];

/// Comandi `fcntl` negati: proprietario e segnale di SIGIO (`F_SETOWN`,
/// `F_SETOWN_EX`, `F_SETSIG`). Con un proprietario, il kernel manda a quel
/// pid o gruppo il segnale scelto (anche SIGKILL o SIGSTOP) quando il
/// descrittore è pronto; il permesso è quello dell'uid di chi l'ha impostato,
/// lo stesso del server, e le regole di `kill` non lo vedono. Landlock lo
/// media solo dall'ABI 6 (`LANDLOCK_SCOPE_SIGNAL`). Restano ammessi
/// `F_SETLEASE` e `F_NOTIFY`: segnalano solo chi li ha chiesti.
pub const EXEC_FCNTL_DENIED: &[u32] = &[F_SETOWN, F_SETOWN_EX, F_SETSIG];

/// `F_SETOWN` (x86_64).
const F_SETOWN: u32 = 8;
/// `F_SETOWN_EX` (x86_64), assente da `libc` 0.2.189.
const F_SETOWN_EX: u32 = 15;
/// `F_SETSIG` (x86_64), assente da `libc` 0.2.189.
const F_SETSIG: u32 = 10;
/// `FIOSETOWN`: come `F_SETOWN` per `ioctl`.
const FIOSETOWN: u32 = 0x8901;
/// `SIOCSPGRP`: come `F_SETOWN` per `ioctl` sui socket.
const SIOCSPGRP: u32 = 0x8902;

/// `_IOW('f', 2, long)`.
const FS_IOC_SETFLAGS: u32 = 0x4008_6602;
/// `_IOW('f', 2, int)`.
const FS_IOC32_SETFLAGS: u32 = 0x4004_6602;
/// `_IOW('X', 32, struct fsxattr)` (28 byte).
const FS_IOC_FSSETXATTR: u32 = 0x401c_5820;
/// `_IOW('f', 4, long)`: come `FS_IOC_SETVERSION`, numero proprio di ext4.
const EXT4_IOC_SETVERSION: u32 = 0x4008_6604;
/// `_IOW('v', 2, long)`.
const FS_IOC_SETVERSION: u32 = 0x4008_7602;
/// `_IOW('f', 133, struct fsverity_enable_arg)` (128 byte).
const FS_IOC_ENABLE_VERITY: u32 = 0x4080_6685;
/// `_IOR('f', 19, struct fscrypt_policy_v1)` (12 byte).
const FS_IOC_SET_ENCRYPTION_POLICY: u32 = 0x800c_6613;

/// `setxattrat` e `removexattrat` (Linux 6.13): numeri x86_64 del kernel,
/// assenti da `libc` 0.2.189.
pub const SYS_SETXATTRAT: i64 = 463;
pub const SYS_REMOVEXATTRAT: i64 = 466;

/// `PRIO_PROCESS` di `setpriority` (`which`).
pub const PRIO_PROCESS: u32 = 0;
/// `IOPRIO_WHO_PROCESS` di `ioprio_set` (`which`).
pub const IOPRIO_WHO_PROCESS: u32 = 1;

/// Maschera del tipo di socket (`SOCK_TYPE_MASK` del kernel): i bit alti
/// sono `SOCK_NONBLOCK` e `SOCK_CLOEXEC`.
pub const SOCK_TYPE_MASK: i32 = 0xf;

/// Tipi ammessi a `socketpair(AF_UNIX, …)`. `SOCK_DGRAM` no: `sendto` con un
/// indirizzo su un socket datagramma ignora il pari e raggiunge qualunque
/// socket nominato (`/dev/log`, il giornale di systemd), che Landlock media
/// solo da ABI 9. `SOCK_STREAM` rifiuta l'indirizzo, `SOCK_SEQPACKET` lo
/// ignora.
pub const SOCKETPAIR_TYPES: &[i32] = &[libc::SOCK_STREAM, libc::SOCK_SEQPACKET];

/// Flag negati a `clone`: `CLONE_PARENT` (il figlio sarebbe del server, che
/// non lo raccoglie: zombie) e i `CLONE_NEW*` che `clone` accetta.
/// `CLONE_NEWTIME` (0x80) manca di proposito: in `clone` il byte basso è il
/// segnale di terminazione e il kernel lo accetta solo da `clone3` (negata
/// con `ENOSYS`) e `unshare` (negata sempre).
pub const CLONE_DENIED_FLAGS: &[i32] = &[
    libc::CLONE_PARENT,
    libc::CLONE_NEWNS,
    libc::CLONE_NEWCGROUP,
    libc::CLONE_NEWUTS,
    libc::CLONE_NEWIPC,
    libc::CLONE_NEWUSER,
    libc::CLONE_NEWPID,
    libc::CLONE_NEWNET,
];

/// Lista negata del profilo `exec` (primo filtro: azione predefinita
/// `Allow`, `Errno(EPERM)` sulle voci). `sendto`, `sendmsg`, `recvfrom` e
/// `recvmsg` restano ammesse: senza `socket` i soli socket possibili sono
/// quelli di `socketpair(AF_UNIX)`. Dopo P12 (revisione finale): ogni
/// chiamata che cambia modo, proprietario, attributi estesi, tempi o
/// lunghezza di un file per percorso o da un descrittore in sola lettura,
/// che Landlock sotto l'ABI 3 non media e che l'uid del servizio supererebbe
/// sui propri file (`master.key`, i binari).
pub const EXEC_DENIED: &[DenyRule] = &[
    deny(
        "socket",
        libc::SYS_socket,
        DenyCond::Always,
        "niente rete né socket locali verso altri servizi",
    ),
    deny(
        "socketpair",
        libc::SYS_socketpair,
        DenyCond::NotUnixStream,
        "coppie di socket solo locali, a flusso o a pacchetti: un datagramma con indirizzo raggiunge /dev/log",
    ),
    deny(
        "connect",
        libc::SYS_connect,
        DenyCond::Always,
        "niente connessioni, nemmeno da un socket ereditato",
    ),
    deny(
        "bind",
        libc::SYS_bind,
        DenyCond::Always,
        "niente indirizzi in ascolto",
    ),
    deny(
        "listen",
        libc::SYS_listen,
        DenyCond::Always,
        "niente servizi in ascolto",
    ),
    deny(
        "accept",
        libc::SYS_accept,
        DenyCond::Always,
        "niente connessioni in ingresso",
    ),
    deny(
        "accept4",
        libc::SYS_accept4,
        DenyCond::Always,
        "niente connessioni in ingresso (variante con flag)",
    ),
    deny(
        "ptrace",
        libc::SYS_ptrace,
        DenyCond::Always,
        "nessun controllo di altri processi dello stesso utente (il server)",
    ),
    deny(
        "process_vm_readv",
        libc::SYS_process_vm_readv,
        DenyCond::Always,
        "nessuna lettura della memoria del server",
    ),
    deny(
        "process_vm_writev",
        libc::SYS_process_vm_writev,
        DenyCond::Always,
        "nessuna scrittura nella memoria del server",
    ),
    deny(
        "process_madvise",
        libc::SYS_process_madvise,
        DenyCond::Always,
        "nessun effetto sulla memoria di altri processi",
    ),
    deny(
        "kcmp",
        libc::SYS_kcmp,
        DenyCond::Always,
        "nessuna ispezione dei descrittori di altri processi",
    ),
    deny(
        "pidfd_open",
        libc::SYS_pidfd_open,
        DenyCond::Always,
        "nessun riferimento al processo del server",
    ),
    deny(
        "pidfd_getfd",
        libc::SYS_pidfd_getfd,
        DenyCond::Always,
        "nessun furto dei descrittori del server (MongoDB, master.key)",
    ),
    deny(
        "pidfd_send_signal",
        libc::SYS_pidfd_send_signal,
        DenyCond::Always,
        "segnali solo con le regole di kill, mai per pidfd",
    ),
    deny(
        "bpf",
        libc::SYS_bpf,
        DenyCond::Always,
        "niente programmi BPF nel kernel",
    ),
    deny(
        "perf_event_open",
        libc::SYS_perf_event_open,
        DenyCond::Always,
        "niente contatori sugli altri processi né canali laterali",
    ),
    deny(
        "keyctl",
        libc::SYS_keyctl,
        DenyCond::Always,
        "nessun accesso ai portachiavi del kernel dell'utente",
    ),
    deny(
        "add_key",
        libc::SYS_add_key,
        DenyCond::Always,
        "nessuna chiave nei portachiavi del kernel",
    ),
    deny(
        "request_key",
        libc::SYS_request_key,
        DenyCond::Always,
        "nessuna richiesta di chiavi del kernel",
    ),
    deny(
        "mount",
        libc::SYS_mount,
        DenyCond::Always,
        "niente montaggi (anche in uno spazio utente nuovo)",
    ),
    deny(
        "umount2",
        libc::SYS_umount2,
        DenyCond::Always,
        "niente smontaggi",
    ),
    deny(
        "pivot_root",
        libc::SYS_pivot_root,
        DenyCond::Always,
        "nessun cambio della radice",
    ),
    deny(
        "chroot",
        libc::SYS_chroot,
        DenyCond::Always,
        "nessun cambio della radice",
    ),
    deny(
        "unshare",
        libc::SYS_unshare,
        DenyCond::Always,
        "nessuno spazio dei nomi nuovo (utente, rete, montaggi)",
    ),
    deny(
        "setns",
        libc::SYS_setns,
        DenyCond::Always,
        "nessun ingresso in spazi dei nomi altrui",
    ),
    deny(
        "name_to_handle_at",
        libc::SYS_name_to_handle_at,
        DenyCond::Always,
        "niente maniglie di file che aggirano i percorsi",
    ),
    deny(
        "open_by_handle_at",
        libc::SYS_open_by_handle_at,
        DenyCond::Always,
        "niente aperture per maniglia, fuori da Landlock",
    ),
    deny(
        "clone",
        libc::SYS_clone,
        DenyCond::CloneDeniedFlags,
        "fork ammessa, ma senza spazi dei nomi nuovi né figli del server (CLONE_PARENT)",
    ),
    deny(
        "io_uring_setup",
        libc::SYS_io_uring_setup,
        DenyCond::Always,
        "io_uring aggira seccomp sulle operazioni",
    ),
    deny(
        "io_uring_enter",
        libc::SYS_io_uring_enter,
        DenyCond::Always,
        "io_uring aggira seccomp sulle operazioni",
    ),
    deny(
        "io_uring_register",
        libc::SYS_io_uring_register,
        DenyCond::Always,
        "io_uring aggira seccomp sulle operazioni",
    ),
    deny(
        "userfaultfd",
        libc::SYS_userfaultfd,
        DenyCond::Always,
        "strumento classico per vincere le corse nel kernel",
    ),
    deny(
        "kexec_load",
        libc::SYS_kexec_load,
        DenyCond::Always,
        "nessun caricamento di un kernel",
    ),
    deny(
        "kexec_file_load",
        libc::SYS_kexec_file_load,
        DenyCond::Always,
        "nessun caricamento di un kernel",
    ),
    deny(
        "init_module",
        libc::SYS_init_module,
        DenyCond::Always,
        "nessun modulo del kernel",
    ),
    deny(
        "finit_module",
        libc::SYS_finit_module,
        DenyCond::Always,
        "nessun modulo del kernel",
    ),
    deny(
        "delete_module",
        libc::SYS_delete_module,
        DenyCond::Always,
        "nessuna rimozione di moduli del kernel",
    ),
    deny(
        "setsid",
        libc::SYS_setsid,
        DenyCond::Always,
        "il programma resta nel gruppo che il server uccide",
    ),
    deny(
        "setpgid",
        libc::SYS_setpgid,
        DenyCond::Always,
        "il programma resta nel gruppo che il server uccide",
    ),
    deny(
        "migrate_pages",
        libc::SYS_migrate_pages,
        DenyCond::Always,
        "nessun effetto sulla memoria di altri processi",
    ),
    deny(
        "move_pages",
        libc::SYS_move_pages,
        DenyCond::Always,
        "nessun effetto sulla memoria di altri processi",
    ),
    deny(
        "kill",
        libc::SYS_kill,
        DenyCond::PidNotSelfOrZero,
        "segnali solo a sé stesso e al proprio gruppo, mai al server (Ruling 15)",
    ),
    deny(
        "tkill",
        libc::SYS_tkill,
        DenyCond::TidNotSelf,
        "segnali a thread solo verso sé stesso (abort)",
    ),
    deny(
        "tgkill",
        libc::SYS_tgkill,
        DenyCond::TgidNotSelf,
        "segnali a thread solo dentro il proprio processo",
    ),
    deny(
        "rt_sigqueueinfo",
        libc::SYS_rt_sigqueueinfo,
        DenyCond::TgidNotSelf,
        "segnali con dati solo verso sé stesso",
    ),
    deny(
        "rt_tgsigqueueinfo",
        libc::SYS_rt_tgsigqueueinfo,
        DenyCond::TgidNotSelf,
        "segnali con dati solo dentro il proprio processo",
    ),
    deny(
        "prlimit64",
        libc::SYS_prlimit64,
        DenyCond::PidNotZero(0),
        "limiti solo propri, mai quelli del server",
    ),
    deny(
        "sched_setaffinity",
        libc::SYS_sched_setaffinity,
        DenyCond::PidNotZero(0),
        "pianificazione solo propria",
    ),
    deny(
        "sched_setparam",
        libc::SYS_sched_setparam,
        DenyCond::PidNotZero(0),
        "pianificazione solo propria",
    ),
    deny(
        "sched_setscheduler",
        libc::SYS_sched_setscheduler,
        DenyCond::PidNotZero(0),
        "pianificazione solo propria",
    ),
    deny(
        "sched_setattr",
        libc::SYS_sched_setattr,
        DenyCond::PidNotZero(0),
        "pianificazione solo propria",
    ),
    deny(
        "setpriority",
        libc::SYS_setpriority,
        DenyCond::NotOwnProcess(PRIO_PROCESS),
        "priorità solo del proprio processo (`PRIO_PROCESS`, `who` 0), mai dell'utente o del gruppo",
    ),
    deny(
        "ioprio_set",
        libc::SYS_ioprio_set,
        DenyCond::NotOwnProcess(IOPRIO_WHO_PROCESS),
        "priorità dell'I/O solo del proprio processo (`IOPRIO_WHO_PROCESS`, `who` 0)",
    ),
    deny(
        "chmod",
        libc::SYS_chmod,
        DenyCond::Always,
        "modo dei file invariato: il programma ha l'uid del servizio, che possiede master.key e i binari (Landlock non media chmod)",
    ),
    deny(
        "fchmod",
        libc::SYS_fchmod,
        DenyCond::Always,
        "come chmod, su un descrittore anche in sola lettura",
    ),
    deny(
        "fchmodat",
        libc::SYS_fchmodat,
        DenyCond::Always,
        "come chmod, relativo a una cartella",
    ),
    deny(
        "fchmodat2",
        libc::SYS_fchmodat2,
        DenyCond::Always,
        "come fchmodat, con i flag (Linux 6.6)",
    ),
    deny(
        "chown",
        libc::SYS_chown,
        DenyCond::Always,
        "proprietario dei file invariato (Landlock non media chown)",
    ),
    deny(
        "fchown",
        libc::SYS_fchown,
        DenyCond::Always,
        "come chown, su un descrittore anche in sola lettura",
    ),
    deny(
        "lchown",
        libc::SYS_lchown,
        DenyCond::Always,
        "come chown, su un collegamento",
    ),
    deny(
        "fchownat",
        libc::SYS_fchownat,
        DenyCond::Always,
        "come chown, relativo a una cartella",
    ),
    deny(
        "setxattr",
        libc::SYS_setxattr,
        DenyCond::Always,
        "attributi estesi invariati (capacità dei file, ACL: Landlock non li media)",
    ),
    deny(
        "lsetxattr",
        libc::SYS_lsetxattr,
        DenyCond::Always,
        "come setxattr, su un collegamento",
    ),
    deny(
        "fsetxattr",
        libc::SYS_fsetxattr,
        DenyCond::Always,
        "come setxattr, su un descrittore anche in sola lettura",
    ),
    deny(
        "removexattr",
        libc::SYS_removexattr,
        DenyCond::Always,
        "attributi estesi invariati (togliere un'ACL cambia i permessi)",
    ),
    deny(
        "lremovexattr",
        libc::SYS_lremovexattr,
        DenyCond::Always,
        "come removexattr, su un collegamento",
    ),
    deny(
        "fremovexattr",
        libc::SYS_fremovexattr,
        DenyCond::Always,
        "come removexattr, su un descrittore anche in sola lettura",
    ),
    deny(
        "setxattrat",
        SYS_SETXATTRAT,
        DenyCond::Always,
        "come setxattr, relativo a una cartella (Linux 6.13)",
    ),
    deny(
        "removexattrat",
        SYS_REMOVEXATTRAT,
        DenyCond::Always,
        "come removexattr, relativo a una cartella (Linux 6.13)",
    ),
    deny(
        "utime",
        libc::SYS_utime,
        DenyCond::Always,
        "tempi dei file invariati: nascondono le modifiche ai controlli (Landlock non li media)",
    ),
    deny(
        "utimes",
        libc::SYS_utimes,
        DenyCond::Always,
        "come utime, in microsecondi",
    ),
    deny(
        "futimesat",
        libc::SYS_futimesat,
        DenyCond::Always,
        "come utime, relativo a una cartella",
    ),
    deny(
        "utimensat",
        libc::SYS_utimensat,
        DenyCond::Always,
        "come utime, in nanosecondi e su un descrittore",
    ),
    deny(
        "truncate",
        libc::SYS_truncate,
        DenyCond::Always,
        "nessun troncamento per percorso: Landlock lo media solo dall'ABI 3 (Linux 6.2)",
    ),
    deny(
        "ftruncate",
        libc::SYS_ftruncate,
        DenyCond::Always,
        "gli unici descrittori scrivibili sono /dev/null e le pipe: nessun uso legittimo",
    ),
    deny(
        "ioctl",
        libc::SYS_ioctl,
        DenyCond::CmdIn(EXEC_IOCTL_DENIED),
        "nessun cambio dei flag o degli attributi di un file aperto in lettura (chattr), nessun proprietario SIGIO",
    ),
    deny(
        "fcntl",
        libc::SYS_fcntl,
        DenyCond::CmdIn(EXEC_FCNTL_DENIED),
        "nessun proprietario né segnale SIGIO: aggirerebbe le regole di kill verso il server",
    ),
    deny(
        "open",
        libc::SYS_open,
        DenyCond::ReadOnlyTrunc(1),
        "nessun troncamento da un'apertura in lettura: Landlock sotto l'ABI 3 vede solo ReadFile",
    ),
    deny(
        "openat",
        libc::SYS_openat,
        DenyCond::ReadOnlyTrunc(2),
        "nessun troncamento da un'apertura in lettura: Landlock sotto l'ABI 3 vede solo ReadFile",
    ),
];

/// Secondo filtro del profilo `exec`: chiamate che ricevono `ENOSYS`, così
/// la libc ripiega sulla variante controllata (`clone3` → `clone`, i cui
/// flag il filtro sa leggere; quelli di `clone3` stanno in memoria;
/// `openat2` → `openat`, per lo stesso motivo con `O_TRUNC`).
pub const EXEC_ENOSYS: &[(&str, i64)] =
    &[("clone3", libc::SYS_clone3), ("openat2", libc::SYS_openat2)];

/// Diritti di una regola Landlock del profilo `exec`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecAccess {
    /// `Execute` + `ReadFile`.
    ExecuteRead,
    /// `ReadFile` (su una cartella: i file sotto).
    ReadFile,
    /// `ReadFile` + `ReadDir`; su un file chi applica lo riduce ai diritti
    /// dei file (P13).
    ReadDir,
    /// `ReadFile` + `WriteFile`.
    ReadWrite,
}

/// Una regola Landlock del profilo `exec`. `optional`: se il percorso manca
/// (o, con `pinned`, è un altro file) si salta, altrimenti è un errore.
/// `pinned`: il `PathRef` del controllo del server per programma, interprete,
/// script, caricatore e `read_paths` (P5); `None` per le voci fisse di
/// sistema. Le prime si aprono con `apply::open_pinned_rules`, le seconde con
/// `apply::open_exec_rules`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandlockRule {
    pub path: String,
    pub access: ExecAccess,
    pub optional: bool,
    pub pinned: Option<PathRef>,
}

/// Cartelle delle librerie, se esistono.
const EXEC_LIB_DIRS: &[&str] = &["/usr/lib", "/lib", "/lib64", "/usr/lib64"];

/// File di sistema letti dal caricatore e dalla libc, se esistono.
const EXEC_SYSTEM_FILES: &[&str] = &[
    "/etc/ld.so.cache",
    "/etc/ld-musl-x86_64.path",
    "/etc/localtime",
    "/etc/passwd",
    "/etc/group",
    "/etc/nsswitch.conf",
    "/usr/share/zoneinfo",
];

/// Regole Landlock del profilo `exec` per `spec` (P13, Valori del piano):
/// esecuzione e lettura di programma, interprete, script e caricatore;
/// lettura delle librerie e dei file di sistema che esistono; lettura dei
/// `read_paths` (che mancano: saltati, P5); `/dev/null` in lettura e
/// scrittura, `/dev/urandom` in lettura. Nient'altro: niente `/proc`,
/// `/var/lib/yggdrasil`, `/etc/yggdrasil`. Funzione pura.
pub fn exec_landlock_rules(spec: &ExecSpec) -> Vec<LandlockRule> {
    let rule = |path: &str, access, optional| LandlockRule {
        path: path.to_owned(),
        access,
        optional,
        pinned: None,
    };
    let pinned = |file: &PathRef, access, optional| LandlockRule {
        path: file.path.clone(),
        access,
        optional,
        pinned: Some(file.clone()),
    };
    let mut rules = vec![pinned(&spec.exec, ExecAccess::ExecuteRead, false)];
    let program_files = spec
        .interpreter
        .as_ref()
        .map(|i| &i.file)
        .into_iter()
        .chain(spec.script.as_ref())
        .chain(spec.loader.as_ref());
    for file in program_files {
        rules.push(pinned(file, ExecAccess::ExecuteRead, false));
    }
    for dir in EXEC_LIB_DIRS {
        rules.push(rule(dir, ExecAccess::ReadDir, true));
    }
    for file in EXEC_SYSTEM_FILES {
        rules.push(rule(file, ExecAccess::ReadFile, true));
    }
    for path in &spec.read_paths {
        rules.push(pinned(path, ExecAccess::ReadDir, true));
    }
    rules.push(rule("/dev/null", ExecAccess::ReadWrite, false));
    rules.push(rule("/dev/urandom", ExecAccess::ReadFile, false));
    rules
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::InterpreterRef;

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

    fn exec_spec() -> ExecSpec {
        let file = |path: &str, ino| PathRef {
            path: path.to_owned(),
            dev: 2049,
            ino,
        };
        ExecSpec {
            argv0: "/usr/local/bin/apri-varco".to_owned(),
            exec: file("/usr/local/bin/apri-varco", 10),
            interpreter: Some(InterpreterRef {
                file: file("/usr/bin/dash", 11),
                arg: None,
            }),
            script: None,
            loader: Some(file("/usr/lib/ld-linux-x86-64.so.2", 12)),
            args: Vec::new(),
            env: Vec::new(),
            stdin: String::new(),
            read_paths: vec![
                file("/etc/apri-varco.conf", 13),
                file("/opt/apri-varco/dati", 14),
            ],
        }
    }

    #[test]
    fn exec_profile_denies_the_documented_calls() {
        use DenyCond::*;
        let expected: &[(&str, i64, DenyCond)] = &[
            ("socket", libc::SYS_socket, Always),
            ("socketpair", libc::SYS_socketpair, NotUnixStream),
            ("connect", libc::SYS_connect, Always),
            ("bind", libc::SYS_bind, Always),
            ("listen", libc::SYS_listen, Always),
            ("accept", libc::SYS_accept, Always),
            ("accept4", libc::SYS_accept4, Always),
            ("ptrace", libc::SYS_ptrace, Always),
            ("process_vm_readv", libc::SYS_process_vm_readv, Always),
            ("process_vm_writev", libc::SYS_process_vm_writev, Always),
            ("process_madvise", libc::SYS_process_madvise, Always),
            ("kcmp", libc::SYS_kcmp, Always),
            ("pidfd_open", libc::SYS_pidfd_open, Always),
            ("pidfd_getfd", libc::SYS_pidfd_getfd, Always),
            ("pidfd_send_signal", libc::SYS_pidfd_send_signal, Always),
            ("bpf", libc::SYS_bpf, Always),
            ("perf_event_open", libc::SYS_perf_event_open, Always),
            ("keyctl", libc::SYS_keyctl, Always),
            ("add_key", libc::SYS_add_key, Always),
            ("request_key", libc::SYS_request_key, Always),
            ("mount", libc::SYS_mount, Always),
            ("umount2", libc::SYS_umount2, Always),
            ("pivot_root", libc::SYS_pivot_root, Always),
            ("chroot", libc::SYS_chroot, Always),
            ("unshare", libc::SYS_unshare, Always),
            ("setns", libc::SYS_setns, Always),
            ("name_to_handle_at", libc::SYS_name_to_handle_at, Always),
            ("open_by_handle_at", libc::SYS_open_by_handle_at, Always),
            ("clone", libc::SYS_clone, CloneDeniedFlags),
            ("io_uring_setup", libc::SYS_io_uring_setup, Always),
            ("io_uring_enter", libc::SYS_io_uring_enter, Always),
            ("io_uring_register", libc::SYS_io_uring_register, Always),
            ("userfaultfd", libc::SYS_userfaultfd, Always),
            ("kexec_load", libc::SYS_kexec_load, Always),
            ("kexec_file_load", libc::SYS_kexec_file_load, Always),
            ("init_module", libc::SYS_init_module, Always),
            ("finit_module", libc::SYS_finit_module, Always),
            ("delete_module", libc::SYS_delete_module, Always),
            ("setsid", libc::SYS_setsid, Always),
            ("setpgid", libc::SYS_setpgid, Always),
            ("migrate_pages", libc::SYS_migrate_pages, Always),
            ("move_pages", libc::SYS_move_pages, Always),
            ("kill", libc::SYS_kill, PidNotSelfOrZero),
            ("tkill", libc::SYS_tkill, TidNotSelf),
            ("tgkill", libc::SYS_tgkill, TgidNotSelf),
            ("rt_sigqueueinfo", libc::SYS_rt_sigqueueinfo, TgidNotSelf),
            (
                "rt_tgsigqueueinfo",
                libc::SYS_rt_tgsigqueueinfo,
                TgidNotSelf,
            ),
            ("prlimit64", libc::SYS_prlimit64, PidNotZero(0)),
            (
                "sched_setaffinity",
                libc::SYS_sched_setaffinity,
                PidNotZero(0),
            ),
            ("sched_setparam", libc::SYS_sched_setparam, PidNotZero(0)),
            (
                "sched_setscheduler",
                libc::SYS_sched_setscheduler,
                PidNotZero(0),
            ),
            ("sched_setattr", libc::SYS_sched_setattr, PidNotZero(0)),
            ("setpriority", libc::SYS_setpriority, NotOwnProcess(0)),
            ("ioprio_set", libc::SYS_ioprio_set, NotOwnProcess(1)),
            ("chmod", libc::SYS_chmod, Always),
            ("fchmod", libc::SYS_fchmod, Always),
            ("fchmodat", libc::SYS_fchmodat, Always),
            ("fchmodat2", libc::SYS_fchmodat2, Always),
            ("chown", libc::SYS_chown, Always),
            ("fchown", libc::SYS_fchown, Always),
            ("lchown", libc::SYS_lchown, Always),
            ("fchownat", libc::SYS_fchownat, Always),
            ("setxattr", libc::SYS_setxattr, Always),
            ("lsetxattr", libc::SYS_lsetxattr, Always),
            ("fsetxattr", libc::SYS_fsetxattr, Always),
            ("removexattr", libc::SYS_removexattr, Always),
            ("lremovexattr", libc::SYS_lremovexattr, Always),
            ("fremovexattr", libc::SYS_fremovexattr, Always),
            ("setxattrat", 463, Always),
            ("removexattrat", 466, Always),
            ("utime", libc::SYS_utime, Always),
            ("utimes", libc::SYS_utimes, Always),
            ("futimesat", libc::SYS_futimesat, Always),
            ("utimensat", libc::SYS_utimensat, Always),
            ("truncate", libc::SYS_truncate, Always),
            ("ftruncate", libc::SYS_ftruncate, Always),
            ("ioctl", libc::SYS_ioctl, CmdIn(EXEC_IOCTL_DENIED)),
            ("fcntl", libc::SYS_fcntl, CmdIn(EXEC_FCNTL_DENIED)),
            ("open", libc::SYS_open, ReadOnlyTrunc(1)),
            ("openat", libc::SYS_openat, ReadOnlyTrunc(2)),
        ];
        // Segnali via SIGIO: proprietario e segnale di un descrittore.
        assert_eq!(EXEC_FCNTL_DENIED, &[libc::F_SETOWN as u32, 15, 10]);
        // Le richieste `ioctl` negate sono quelle del kernel per x86_64.
        #[allow(clippy::unnecessary_cast)]
        let setflags = libc::FS_IOC_SETFLAGS as u32;
        #[allow(clippy::unnecessary_cast)]
        let setflags32 = libc::FS_IOC32_SETFLAGS as u32;
        assert_eq!(
            EXEC_IOCTL_DENIED,
            &[
                setflags,
                setflags32,
                0x401c_5820,
                0x4008_7602,
                0x4080_6685,
                0x800c_6613,
                0x8901,
                0x8902,
                0x4008_6604
            ]
        );
        let actual: Vec<(&str, i64, DenyCond)> =
            EXEC_DENIED.iter().map(|r| (r.name, r.nr, r.cond)).collect();
        assert_eq!(actual, expected);
        for r in EXEC_DENIED {
            assert!(r.why.len() > 10, "{} senza motivo", r.name);
        }
        let mut nrs: Vec<i64> = EXEC_DENIED.iter().map(|r| r.nr).collect();
        nrs.sort_unstable();
        nrs.dedup();
        assert_eq!(nrs.len(), EXEC_DENIED.len(), "chiamata ripetuta");
        assert_eq!(
            EXEC_ENOSYS,
            &[("clone3", libc::SYS_clone3), ("openat2", libc::SYS_openat2)]
        );
        // `clone3` non è nel primo filtro: lì `EPERM` vincerebbe su `ENOSYS`
        // e la libc non ripiegherebbe su `clone`.
        assert!(!EXEC_DENIED.iter().any(|r| r.nr == libc::SYS_clone3));
        // `CLONE_NEWTIME` non passa da `clone` (il byte basso è il segnale):
        // le regole sono per i soli flag che `clone` accetta; `CLONE_PARENT`
        // farebbe nascere figli (zombie) del server.
        assert_eq!(
            CLONE_DENIED_FLAGS,
            &[
                libc::CLONE_PARENT,
                libc::CLONE_NEWNS,
                libc::CLONE_NEWCGROUP,
                libc::CLONE_NEWUTS,
                libc::CLONE_NEWIPC,
                libc::CLONE_NEWUSER,
                libc::CLONE_NEWPID,
                libc::CLONE_NEWNET,
            ]
        );
    }

    #[test]
    fn exec_profile_never_denies_execve_or_basic_io() {
        let allowed = [
            ("execve", libc::SYS_execve),
            ("execveat", libc::SYS_execveat),
            ("read", libc::SYS_read),
            ("write", libc::SYS_write),
            ("wait4", libc::SYS_wait4),
            ("sendto", libc::SYS_sendto),
            ("recvfrom", libc::SYS_recvfrom),
        ];
        for (name, nr) in allowed {
            assert!(
                !EXEC_DENIED.iter().any(|r| r.nr == nr || r.name == name),
                "{name} negata"
            );
            assert!(!EXEC_ENOSYS.iter().any(|(_, n)| *n == nr), "{name} ENOSYS");
        }
        // `open` e `openat` negate solo in sola lettura con `O_TRUNC`.
        for nr in [libc::SYS_open, libc::SYS_openat] {
            let rule = EXEC_DENIED.iter().find(|r| r.nr == nr);
            assert!(
                matches!(rule.map(|r| r.cond), Some(DenyCond::ReadOnlyTrunc(_))),
                "{nr}"
            );
        }
        // `clone` senza flag `CLONE_NEW*` (fork della shell) resta ammessa.
        let clone = EXEC_DENIED.iter().find(|r| r.nr == libc::SYS_clone);
        assert_eq!(clone.map(|r| r.cond), Some(DenyCond::CloneDeniedFlags));
        // `socketpair` ammessa solo `AF_UNIX` a flusso o a pacchetti in
        // sequenza: un datagramma con indirizzo raggiunge `/dev/log`.
        assert_eq!(SOCKETPAIR_TYPES, &[libc::SOCK_STREAM, libc::SOCK_SEQPACKET]);
    }

    #[test]
    fn exec_landlock_paths_are_the_documented_ones() {
        use ExecAccess::*;
        let rule = |path: &str, access, optional| LandlockRule {
            path: path.to_owned(),
            access,
            optional,
            pinned: None,
        };
        // Programma, interprete, script, caricatore e `read_paths` portano
        // il `PathRef` del server (P5): si aprono senza seguire collegamenti
        // e si confrontano `dev`/`ino`.
        let pinned = |path: &str, ino, access, optional| LandlockRule {
            path: path.to_owned(),
            access,
            optional,
            pinned: Some(PathRef {
                path: path.to_owned(),
                dev: 2049,
                ino,
            }),
        };
        let expected = vec![
            pinned("/usr/local/bin/apri-varco", 10, ExecuteRead, false),
            pinned("/usr/bin/dash", 11, ExecuteRead, false),
            pinned("/usr/lib/ld-linux-x86-64.so.2", 12, ExecuteRead, false),
            rule("/usr/lib", ReadDir, true),
            rule("/lib", ReadDir, true),
            rule("/lib64", ReadDir, true),
            rule("/usr/lib64", ReadDir, true),
            rule("/etc/ld.so.cache", ReadFile, true),
            rule("/etc/ld-musl-x86_64.path", ReadFile, true),
            rule("/etc/localtime", ReadFile, true),
            rule("/etc/passwd", ReadFile, true),
            rule("/etc/group", ReadFile, true),
            rule("/etc/nsswitch.conf", ReadFile, true),
            rule("/usr/share/zoneinfo", ReadFile, true),
            pinned("/etc/apri-varco.conf", 13, ReadDir, true),
            pinned("/opt/apri-varco/dati", 14, ReadDir, true),
            rule("/dev/null", ReadWrite, false),
            rule("/dev/urandom", ReadFile, false),
        ];
        let rules = exec_landlock_rules(&exec_spec());
        assert_eq!(rules, expected);
        for forbidden in ["/proc", "/var/lib/yggdrasil", "/etc/yggdrasil"] {
            let below = format!("{forbidden}/");
            assert!(
                !rules
                    .iter()
                    .any(|r| r.path == forbidden || r.path.starts_with(&below)),
                "{forbidden}"
            );
        }
        assert!(!rules.iter().any(|r| r.path == "/"), "radice");
        // Lo script di un interprete si legge e si esegue come il programma.
        let mut spec = exec_spec();
        spec.loader = None;
        spec.script = Some(PathRef {
            path: "/opt/apri-varco/run.sh".to_owned(),
            dev: 1,
            ino: 2,
        });
        let rules = exec_landlock_rules(&spec);
        assert_eq!(rules[2].path, "/opt/apri-varco/run.sh");
        assert_eq!(rules[2].access, ExecuteRead);
        assert_eq!(
            rules[2].pinned.as_ref().map(|p| (p.dev, p.ino)),
            Some((1, 2))
        );
        assert_eq!(rules[3], rule("/usr/lib", ReadDir, true));
    }
}
