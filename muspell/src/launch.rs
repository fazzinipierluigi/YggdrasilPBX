//! Modo `exec`: lanciatore isolato dei programmi approvati (pezzo 4b, §16.5,
//! P5, P11).
//!
//! Ordine (Invarianti del piano): `prepare_process` → lettura di `init` →
//! pipe di `stdin` su fd 0 → apertura `O_PATH|O_NOFOLLOW|O_CLOEXEC` dei file
//! con controllo `dev`/`ino`, proprietario e modo → `rlimit` → Landlock
//! `restrict_self` → `argv`/`envp` preparati → filtro seccomp `exec` →
//! `ready` → `execveat`.
//!
//! - Programma, interprete, script e caricatore: un file diverso da quello
//!   controllato dal server (altro `dev`/`ino`, collegamento, sparito), non
//!   regolare, non di root o scrivibile da gruppo o altri → `error` di tipo
//!   `exec_missing` prima di `ready`, uscita 3, nessun `execve`.
//! - `read_paths` diversi o spariti: saltati; il loro numero arriva al
//!   server prima di `ready` in un `log` (`read_paths saltati: N`), che il
//!   server scrive solo a `debug`.
//! - Per uno script `#!` il server passa in `exec` l'interprete ELF (lo
//!   stesso file di `interpreter`): `argv` è `[argv0, arg?, script, args…]`,
//!   con `argv0` il percorso della riga `#!` come scritto; per un ELF
//!   `[argv0, args…]`, con `argv0` il percorso della richiesta come scritto.
//! - Dopo `ready` lo stdout è l'uscita grezza del programma: nessun'altra
//!   cornice. Se `execveat` fallisce l'uscita è 127, in silenzio (come una
//!   shell che non trova il comando).

use std::ffi::CString;
use std::os::fd::{AsRawFd, OwnedFd};

use yggdrasil_sandbox::apply::{self, ApplyError};
use yggdrasil_sandbox::profile::{self, LandlockRule};
use yggdrasil_sandbox::proto::{ChildMsg, ErrorKind, ExecSpec, LogLevel, Mode};

use crate::{EXIT_PROTOCOL, EXIT_SANDBOX, error, fail_sandbox, io, read_init, timeout_s};

/// Uscita del lanciatore se `execveat` fallisce dopo `ready` (P11).
pub const EXIT_EXEC_FAILED: i32 = 127;

/// `stdin` al più 16 KiB (`heimdall::limits::MAX_EXEC_STDIN`): sta nel
/// buffer della pipe, scritta prima dell'esecuzione.
pub const MAX_STDIN: usize = 16 * 1024;

/// File del programma da ricontrollare: i primi `1 + interprete + script +
/// caricatore` descrittori di [`profile::exec_landlock_rules`].
fn program_files(spec: &ExecSpec) -> usize {
    1 + usize::from(spec.interpreter.is_some())
        + usize::from(spec.script.is_some())
        + usize::from(spec.loader.is_some())
}

pub fn run() -> i32 {
    if let Err(e) = apply::prepare_process() {
        return fail_sandbox(&e.to_string());
    }
    let init = match read_init(Mode::Exec) {
        Ok(init) => init,
        Err(code) => return code,
    };
    let Some(spec) = init.exec else {
        return EXIT_PROTOCOL;
    };
    if spec.stdin.len() > MAX_STDIN {
        let _ = io::send(&error(ErrorKind::Sandbox, "stdin oltre 16 KiB"));
        return EXIT_PROTOCOL;
    }
    if let Err(e) = stdin_pipe(spec.stdin.as_bytes()) {
        return fail_sandbox(&e);
    }
    let rules = profile::exec_landlock_rules(&spec);
    let (pinned, system): (Vec<LandlockRule>, Vec<LandlockRule>) =
        rules.into_iter().partition(|r| r.pinned.is_some());
    let mut fds = match apply::open_pinned_rules(&pinned) {
        Ok(opened) => {
            if opened.skipped > 0 {
                let note = ChildMsg::Log {
                    level: LogLevel::Info,
                    text: format!("read_paths saltati: {}", opened.skipped),
                };
                if io::send(&note).is_err() {
                    return EXIT_PROTOCOL;
                }
            }
            opened.fds
        }
        Err(ApplyError::ExecMissing) => return exec_missing(),
        Err(e) => return fail_sandbox(&e.to_string()),
    };
    if !fds
        .iter()
        .take(program_files(&spec))
        .all(|(fd, _)| trusted_file(fd))
    {
        return exec_missing();
    }
    let Some(program) = fds.first().and_then(|(fd, _)| fd.try_clone().ok()) else {
        return fail_sandbox("descrittore del programma non duplicato");
    };
    match apply::open_exec_rules(&system) {
        Ok(opened) => fds.extend(opened),
        Err(e) => return fail_sandbox(&e.to_string()),
    }
    if let Err(e) = apply::set_exec_rlimits(timeout_s(init.deadline_ms)) {
        return fail_sandbox(&e.to_string());
    }
    let abi = match apply::landlock_exec(&fds) {
        Ok(abi) => abi,
        Err(e) => return fail_sandbox(&e.to_string()),
    };
    drop(fds);
    let Some(argv) = argv(&spec) else {
        let _ = io::send(&error(ErrorKind::Sandbox, "argomenti non validi"));
        return EXIT_PROTOCOL;
    };
    let Some(envp) = envp(&spec.env) else {
        let _ = io::send(&error(ErrorKind::Sandbox, "ambiente non valido"));
        return EXIT_PROTOCOL;
    };
    let no_new_privs = apply::no_new_privs();
    // SAFETY: getpid non fallisce e non tocca memoria.
    let pid = unsafe { libc::getpid() };
    if let Err(e) = apply::seccomp_exec(pid) {
        return fail_sandbox(&e.to_string());
    }
    let ready = ChildMsg::Ready {
        landlock_abi: abi,
        seccomp: true,
        no_new_privs,
        probe: None,
    };
    if io::send(&ready).is_err() {
        return EXIT_PROTOCOL;
    }
    execute(&program, &argv, &envp)
}

/// `error` di tipo `exec_missing` e uscita 3: il programma non parte.
fn exec_missing() -> i32 {
    let _ = io::send(&error(
        ErrorKind::ExecMissing,
        "file del programma diverso da quello controllato",
    ));
    EXIT_SANDBOX
}

/// Pipe con `input` già scritto (e chiusa in scrittura) messa su fd 0. La
/// scrittura non blocca: se il buffer della pipe non basta è un errore.
fn stdin_pipe(input: &[u8]) -> Result<(), String> {
    let mut ends = [0; 2];
    // SAFETY: `ends` ha spazio per i due descrittori.
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(format!("pipe di stdin non creata (errno {})", errno()));
    }
    // SAFETY: descrittori appena creati, di nessun altro.
    let (read_end, write_end) = unsafe {
        use std::os::fd::FromRawFd;
        (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1]))
    };
    let mut written = 0;
    while written < input.len() {
        let rest = &input[written..];
        // SAFETY: `rest` vive per tutta la chiamata.
        let n = unsafe { libc::write(write_end.as_raw_fd(), rest.as_ptr().cast(), rest.len()) };
        match usize::try_from(n) {
            Ok(n) if n > 0 => written += n,
            _ if errno() == libc::EINTR => {}
            _ => {
                return Err(format!(
                    "scrittura di stdin non riuscita (errno {})",
                    errno()
                ));
            }
        }
    }
    drop(write_end);
    // Il descrittore letto dal programma resta bloccante.
    // SAFETY: `read_end` è aperto; F_SETFL con soli flag.
    if unsafe { libc::fcntl(read_end.as_raw_fd(), libc::F_SETFL, 0) } != 0 {
        return Err(format!("pipe di stdin non bloccante (errno {})", errno()));
    }
    // dup2 toglie O_CLOEXEC dal nuovo fd 0; la copia originale si chiude.
    // SAFETY: entrambi i descrittori sono validi.
    if unsafe { libc::dup2(read_end.as_raw_fd(), 0) } != 0 {
        return Err(format!("stdin non sostituito (errno {})", errno()));
    }
    Ok(())
}

/// File regolare di root, non scrivibile da gruppo o altri (P5).
fn trusted_file(fd: &OwnedFd) -> bool {
    // SAFETY: `st` vive per tutta la chiamata; `fstat` su un descrittore
    // `O_PATH` è ammessa.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: come sopra.
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return false;
    }
    st.st_mode & libc::S_IFMT == libc::S_IFREG
        && st.st_uid == 0
        && st.st_mode & (libc::S_IWGRP | libc::S_IWOTH) == 0
}

/// `argv` del programma (vedi l'intestazione del modulo); `None` con un NUL.
fn argv(spec: &ExecSpec) -> Option<Vec<CString>> {
    let mut out = vec![CString::new(spec.argv0.as_str()).ok()?];
    if let Some(script) = &spec.script {
        if let Some(arg) = spec.interpreter.as_ref().and_then(|i| i.arg.as_ref()) {
            out.push(CString::new(arg.as_str()).ok()?);
        }
        out.push(CString::new(script.path.as_str()).ok()?);
    }
    for arg in &spec.args {
        out.push(CString::new(arg.as_str()).ok()?);
    }
    Some(out)
}

/// `envp` come `NOME=valore`; `None` con un NUL o un nome vuoto o con `=`.
fn envp(env: &[(String, String)]) -> Option<Vec<CString>> {
    env.iter()
        .map(|(name, value)| {
            if name.is_empty() || name.contains('=') {
                return None;
            }
            CString::new(format!("{name}={value}")).ok()
        })
        .collect()
}

/// `execveat(fd, "", argv, envp, AT_EMPTY_PATH)`; ritorna solo se fallisce.
fn execute(program: &OwnedFd, argv: &[CString], envp: &[CString]) -> i32 {
    let mut argv_ptrs: Vec<*const libc::c_char> = argv.iter().map(|a| a.as_ptr()).collect();
    argv_ptrs.push(std::ptr::null());
    let mut envp_ptrs: Vec<*const libc::c_char> = envp.iter().map(|e| e.as_ptr()).collect();
    envp_ptrs.push(std::ptr::null());
    // Rust ignora SIGPIPE all'avvio e l'ignorato passa attraverso `execve`:
    // il programma deve averlo predefinito.
    // SAFETY: SIG_DFL su un segnale valido, nessun gestore.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    // SAFETY: `argv`, `envp` e le stringhe vivono per tutta la chiamata;
    // le liste finiscono con NULL; il descrittore è aperto.
    unsafe {
        libc::syscall(
            libc::SYS_execveat,
            program.as_raw_fd(),
            c"".as_ptr(),
            argv_ptrs.as_ptr(),
            envp_ptrs.as_ptr(),
            libc::AT_EMPTY_PATH,
        )
    };
    EXIT_EXEC_FAILED
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_sandbox::proto::{InterpreterRef, PathRef};

    fn file(path: &str) -> PathRef {
        PathRef {
            path: path.to_owned(),
            dev: 1,
            ino: 2,
        }
    }

    fn spec() -> ExecSpec {
        ExecSpec {
            argv0: "/usr/bin/echo".to_owned(),
            exec: file("/usr/bin/echo"),
            interpreter: None,
            script: None,
            loader: None,
            args: vec!["a".to_owned(), "b".to_owned()],
            env: vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())],
            stdin: String::new(),
            read_paths: Vec::new(),
        }
    }

    fn texts(list: &[CString]) -> Vec<&str> {
        list.iter().map(|c| c.to_str().unwrap()).collect()
    }

    #[test]
    fn argv_of_elf_and_script() {
        assert_eq!(texts(&argv(&spec()).unwrap()), ["/usr/bin/echo", "a", "b"]);
        let mut script = spec();
        script.argv0 = "/bin/sh".to_owned();
        script.exec = file("/usr/bin/bash");
        script.interpreter = Some(InterpreterRef {
            file: file("/usr/bin/bash"),
            arg: Some("-e".to_owned()),
        });
        script.script = Some(file("/usr/local/bin/prog"));
        assert_eq!(
            texts(&argv(&script).unwrap()),
            ["/bin/sh", "-e", "/usr/local/bin/prog", "a", "b"]
        );
        script.interpreter = Some(InterpreterRef {
            file: file("/usr/bin/bash"),
            arg: None,
        });
        assert_eq!(
            texts(&argv(&script).unwrap()),
            ["/bin/sh", "/usr/local/bin/prog", "a", "b"]
        );
        assert_eq!(program_files(&script), 3);
        let mut bad = spec();
        bad.args.push("a\0b".to_owned());
        assert!(argv(&bad).is_none());
    }

    #[test]
    fn envp_rejects_bad_names() {
        let env = |n: &str, v: &str| vec![(n.to_owned(), v.to_owned())];
        assert_eq!(
            texts(&envp(&env("TZ", "Europe/Rome")).unwrap()),
            ["TZ=Europe/Rome"]
        );
        assert!(envp(&env("", "x")).is_none());
        assert!(envp(&env("A=B", "x")).is_none());
        assert!(envp(&env("A", "x\0y")).is_none());
    }
}
