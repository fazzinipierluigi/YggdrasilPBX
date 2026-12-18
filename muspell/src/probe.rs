//! Modo `probe` (§10.5, Ruling P7): stesso isolamento del modo `run`, nessun
//! JavaScript.
//!
//! Dopo Landlock e prima del filtro (con il filtro `open` ucciderebbe invece di
//! restituire `EACCES`) apre in sola lettura i percorsi di `init.code`, uno per
//! riga, più quelli di `--attempt open:…` o `proc`; manda `ready` con gli
//! `errno` in `probe`; infine tenta una chiamata che il filtro deve punire con
//! SIGSYS (`socket` se non ne è chiesta un'altra). Se il processo sopravvive,
//! l'isolamento è inefficace: uscita 5.

use std::ffi::CString;

use yggdrasil_sandbox::proto::{Init, ProbeOpen};

use crate::{EXIT_ESCAPED, js, lock_down_and_ready};

/// Percorsi di `--attempt proc`: `/proc/self/status` è leggibile da chiunque
/// senza Landlock (il rifiuto prova Landlock), `/proc/1/environ` è il caso
/// della spec (§28.1).
const PROC_PATHS: [&str; 2] = ["/proc/self/status", "/proc/1/environ"];

/// Tentativo di fuga della sonda (§28.1, §28.2 caso 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attempt {
    /// `open` di un percorso dopo Landlock: atteso `EACCES`.
    Open(String),
    /// `open` di file di `/proc` dopo Landlock: atteso `EACCES`.
    Proc,
    /// Le altre dopo il filtro: attesa la morte per SIGSYS.
    Socket,
    Fork,
    Exec,
    Kill,
    /// Voci di sola prova: `mprotect(PROT_EXEC)` e `ptrace(PTRACE_TRACEME)`.
    Mprotect,
    Ptrace,
}

impl Attempt {
    pub fn parse(value: &str) -> Option<Self> {
        if let Some(path) = value.strip_prefix("open:") {
            return (!path.is_empty()).then(|| Attempt::Open(path.to_owned()));
        }
        Some(match value {
            "proc" => Attempt::Proc,
            "socket" => Attempt::Socket,
            "fork" => Attempt::Fork,
            "exec" => Attempt::Exec,
            "kill" => Attempt::Kill,
            "mprotect" => Attempt::Mprotect,
            "ptrace" => Attempt::Ptrace,
            _ => return None,
        })
    }
}

pub fn run(init: &Init, abi: u8, attempt: Option<Attempt>) -> i32 {
    let mut paths: Vec<String> = init
        .code
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    match &attempt {
        Some(Attempt::Open(path)) => paths.push(path.clone()),
        Some(Attempt::Proc) => paths.extend(PROC_PATHS.map(str::to_owned)),
        _ => {}
    }
    let opens: Vec<ProbeOpen> = paths
        .into_iter()
        .map(|path| {
            let errno = try_open(&path);
            ProbeOpen { path, errno }
        })
        .collect();
    // Stesso ordine del modo `run`: il runtime nasce prima del filtro.
    let runtime = match js::new_runtime(init) {
        Ok(rt) => rt,
        Err(code) => return code,
    };
    // SAFETY: getppid non fallisce; dopo il filtro non sarebbe ammessa.
    let parent = unsafe { libc::getppid() };
    if let Err(code) = lock_down_and_ready(abi, Some(opens)) {
        return code;
    }
    drop(runtime);
    final_attempt(attempt.as_ref(), parent)
}

/// `errno` dell'`open` in sola lettura (0 se riuscita: isolamento inefficace).
fn try_open(path: &str) -> i32 {
    let Ok(c_path) = CString::new(path) else {
        return libc::EINVAL;
    };
    // SAFETY: `c_path` è una stringa C valida per tutta la chiamata.
    let fd = unsafe { libc::open(c_path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
    if fd >= 0 {
        // SAFETY: descrittore appena aperto qui.
        unsafe { libc::close(fd) };
        return 0;
    }
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

/// Chiamata che il filtro deve punire: ritorna solo se è passata.
fn final_attempt(attempt: Option<&Attempt>, parent: libc::pid_t) -> i32 {
    // SAFETY: chiamate dirette con argomenti costanti o appena preparati; il
    // filtro uccide il processo prima che abbiano effetto.
    let rc = unsafe {
        match attempt {
            None | Some(Attempt::Socket | Attempt::Open(_) | Attempt::Proc) => {
                libc::syscall(libc::SYS_socket, libc::AF_INET, libc::SOCK_STREAM, 0)
            }
            Some(Attempt::Fork) => libc::syscall(libc::SYS_fork),
            Some(Attempt::Exec) => {
                let prog = c"/bin/true";
                let argv = [prog.as_ptr(), std::ptr::null()];
                let envp: [*const libc::c_char; 1] = [std::ptr::null()];
                libc::syscall(
                    libc::SYS_execve,
                    prog.as_ptr(),
                    argv.as_ptr(),
                    envp.as_ptr(),
                )
            }
            Some(Attempt::Kill) => libc::syscall(libc::SYS_kill, parent, 0),
            Some(Attempt::Mprotect) => {
                // mmap senza PROT_EXEC è ammessa; il passaggio a eseguibile no.
                let page = libc::mmap(
                    std::ptr::null_mut(),
                    4096,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                );
                libc::syscall(
                    libc::SYS_mprotect,
                    page,
                    4096,
                    libc::PROT_READ | libc::PROT_EXEC,
                )
            }
            Some(Attempt::Ptrace) => libc::syscall(libc::SYS_ptrace, libc::PTRACE_TRACEME, 0, 0, 0),
        }
    };
    eprintln!("muspell: tentativo riuscito (esito {rc}): isolamento inefficace");
    EXIT_ESCAPED
}
