//! Test del lanciatore `muspell exec` con il binario vero (Task 4).
//!
//! Il test fa da server: costruisce l'`ExecSpec` come il server (percorsi
//! canonici con `dev`/`ino` di `stat`, `argv[0]` come scritto, caricatore
//! dal `PT_INTERP`, P5) e legge `ready` e poi i byte grezzi del programma. I
//! programmi sono quelli di sistema: di root, in cartelle di root.

use std::os::unix::fs::{MetadataExt, PermissionsExt};

use yggdrasil_sandbox::proto::{
    ChildMsg, ErrorKind, ExecSpec, Init, InterpreterRef, Mode, PathRef, ServerMsg,
};

use crate::{Exit, assert_ready, init, run_init, show, spawn};

/// Ambiente del programma come lo passa il server (Valori del piano).
const ENV: [(&str, &str); 4] = [
    ("PATH", "/usr/bin:/bin"),
    ("LANG", "C.UTF-8"),
    ("HOME", "/nonexistent"),
    ("TZ", "Europe/Rome"),
];

/// Percorso canonico con `dev` e `ino`, come dal controllo del server.
fn path_ref(path: &str) -> PathRef {
    let canonical = std::fs::canonicalize(path).expect("percorso esistente");
    let meta = std::fs::metadata(&canonical).expect("stat");
    PathRef {
        path: canonical.to_string_lossy().into_owned(),
        dev: meta.dev(),
        ino: meta.ino(),
    }
}

/// `PT_INTERP` di un ELF a 64 bit little-endian; `None` se statico o non ELF.
fn pt_interp(path: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.get(..4)? != b"\x7fELF" {
        return None;
    }
    let u16_at = |o: usize| Some(u16::from_le_bytes(bytes.get(o..o + 2)?.try_into().ok()?));
    let u32_at = |o: usize| Some(u32::from_le_bytes(bytes.get(o..o + 4)?.try_into().ok()?));
    let u64_at = |o: usize| {
        let v = u64::from_le_bytes(bytes.get(o..o + 8)?.try_into().ok()?);
        usize::try_from(v).ok()
    };
    let phoff = u64_at(0x20)?;
    let phentsize = usize::from(u16_at(0x36)?);
    for i in 0..usize::from(u16_at(0x38)?) {
        let ph = phoff + i * phentsize;
        if u32_at(ph)? == libc::PT_INTERP {
            let (off, size) = (u64_at(ph + 8)?, u64_at(ph + 0x20)?);
            let raw = bytes.get(off..off + size)?;
            let text = raw.split(|b| *b == 0).next()?;
            return String::from_utf8(text.to_vec()).ok();
        }
    }
    None
}

/// `ExecSpec` per `program` (come scritto) con `args`. Per uno script `#!`:
/// `exec` è l'interprete ELF, `interpreter` lo stesso file con l'argomento,
/// `script` il programma, `argv0` il percorso della riga `#!` come scritto.
fn spec(program: &str, args: &[&str]) -> ExecSpec {
    let text = std::fs::read(program).expect("programma leggibile");
    let env = ENV.map(|(k, v)| (k.to_owned(), v.to_owned())).to_vec();
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let loader = |elf: &str| pt_interp(elf).map(|l| path_ref(&l));
    if let Some(rest) = text.strip_prefix(b"#!") {
        let line = rest.split(|b| *b == b'\n').next().unwrap_or_default();
        let line = String::from_utf8_lossy(line).trim().to_owned();
        let (interp, arg) = match line.split_once([' ', '\t']) {
            Some((i, a)) => (i.to_owned(), Some(a.trim().to_owned())),
            None => (line, None),
        };
        let file = path_ref(&interp);
        return ExecSpec {
            argv0: interp.clone(),
            exec: file.clone(),
            interpreter: Some(InterpreterRef {
                file,
                arg: arg.filter(|a| !a.is_empty()),
            }),
            script: Some(path_ref(program)),
            loader: loader(&interp),
            args,
            env,
            stdin: String::new(),
            read_paths: Vec::new(),
        };
    }
    ExecSpec {
        argv0: program.to_owned(),
        exec: path_ref(program),
        interpreter: None,
        script: None,
        loader: loader(program),
        args,
        env,
        stdin: String::new(),
        read_paths: Vec::new(),
    }
}

fn exec_init(spec: ExecSpec) -> Init {
    let mut init = init(Mode::Exec, "");
    init.exec = Some(spec);
    init
}

/// Lancia `spec`, controlla che la prima cornice sia `ready` e restituisce
/// i byte grezzi di stdout e l'esito.
fn launch(spec: ExecSpec) -> (Vec<u8>, Exit) {
    let mut child = spawn(&["exec"]);
    child.send(&ServerMsg::Init(exec_init(spec)));
    assert_ready(child.recv().as_ref());
    let out = child.read_raw();
    (out, child.finish())
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Lancia `spec` e si aspetta solo un `error` `exec_missing`: nessun
/// `ready`, nessun byte del programma, uscita 3.
fn assert_exec_missing(spec: ExecSpec) {
    let mut child = spawn(&["exec"]);
    child.send(&ServerMsg::Init(exec_init(spec)));
    let first = child.recv();
    assert!(
        matches!(
            first,
            Some(ChildMsg::Error {
                kind: ErrorKind::ExecMissing,
                ..
            })
        ),
        "{}",
        show(first.as_slice())
    );
    let rest = child.read_raw();
    assert!(rest.is_empty(), "uscita del programma: {}", text(&rest));
    let exit = child.finish();
    assert_eq!(exit.code, Some(3), "{exit:?}");
}

/// File temporaneo con contenuto e modo dati; percorso canonico.
fn temp_file(name: &str, content: &[u8], mode: u32) -> String {
    let path = std::env::temp_dir().join(format!(
        "muspell-exec-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::write(&path, content).expect("file temporaneo");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("chmod");
    std::fs::canonicalize(&path)
        .expect("canonico")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn echo_prints_args() {
    let (out, exit) = launch(spec("/usr/bin/echo", &["a", "b"]));
    assert_eq!(text(&out), "a b\n");
    assert_eq!((exit.code, exit.signal), (Some(0), None), "{exit:?}");
}

#[test]
fn stdin_reaches_program() {
    let input = "0123456789abcdef".repeat(1024);
    let mut spec = spec("/usr/bin/cat", &[]);
    spec.stdin = input.clone();
    let (out, exit) = launch(spec);
    assert_eq!(out.len(), 16 * 1024);
    assert!(text(&out) == input, "stdin diverso");
    assert_eq!(exit.code, Some(0), "{exit:?}");
}

#[test]
fn read_paths_only() {
    let a = temp_file("a", b"contenuto A\n", 0o644);
    let b = temp_file("b", b"contenuto B\n", 0o644);
    let mut spec = spec("/usr/bin/cat", &[&a, &b]);
    spec.read_paths = vec![path_ref(&a)];
    let (out, exit) = launch(spec);
    assert_eq!(text(&out), "contenuto A\n");
    assert!(exit.stderr.contains("Permission denied"), "{exit:?}");
    assert_ne!(exit.code, Some(0), "{exit:?}");
}

#[test]
fn read_path_swapped_is_skipped() {
    let a = temp_file("a", b"contenuto A\n", 0o644);
    let b = temp_file("b", b"contenuto B\n", 0o644);
    let mut swapped = path_ref(&a);
    swapped.ino = path_ref(&b).ino;
    let mut spec = spec("/usr/bin/cat", &[&a]);
    spec.read_paths = vec![swapped];
    let mut child = spawn(&["exec"]);
    child.send(&ServerMsg::Init(exec_init(spec)));
    // Il conteggio dei `read_paths` saltati arriva prima di `ready`, per il
    // `debug` del server.
    match child.recv() {
        Some(ChildMsg::Log { text, .. }) => assert_eq!(text, "read_paths saltati: 1"),
        other => panic!("atteso log: {}", show(other.as_slice())),
    }
    assert_ready(child.recv().as_ref());
    let out = child.read_raw();
    let exit = child.finish();
    assert!(out.is_empty(), "{}", text(&out));
    assert!(exit.stderr.contains("Permission denied"), "{exit:?}");
}

#[test]
fn no_exec_of_other_programs() {
    let (_, exit) = launch(spec("/bin/sh", &["-c", "/usr/bin/true"]));
    assert!(exit.stderr.contains("Permission denied"), "{exit:?}");
    assert_ne!(exit.code, Some(0), "{exit:?}");
}

/// bash ha `/dev/tcp` (→ `socket` con `EPERM`), dash no (→ «No such file»
/// o «Directory nonexistent», secondo la versione):
/// la rete negata è provata in unità da `exec_denies_socket_ptrace_pidfd`.
#[test]
fn no_network() {
    let (_, exit) = launch(spec("/bin/sh", &["-c", "exec 3<>/dev/tcp/127.0.0.1/9"]));
    assert!(
        [
            "Permission denied",
            "Operation not permitted",
            "No such file",
            "Directory nonexistent"
        ]
        .iter()
        .any(|m| exit.stderr.contains(m)),
        "{exit:?}"
    );
    assert_ne!(exit.code, Some(0), "{exit:?}");
}

#[test]
fn kill_other_pid_denied() {
    let script = format!("kill -0 {}; echo $?", std::process::id());
    let (out, exit) = launch(spec("/bin/sh", &["-c", &script]));
    let status = text(&out);
    assert!(
        !status.trim().is_empty() && status.trim() != "0",
        "{status:?} {exit:?}"
    );
}

#[test]
fn no_proc() {
    let (_, exit) = launch(spec("/bin/sh", &["-c", ": < /proc/self/status"]));
    assert!(exit.stderr.contains("Permission denied"), "{exit:?}");
    assert_ne!(exit.code, Some(0), "{exit:?}");
}

#[test]
fn shebang_script_runs_through_interpreter() {
    let spec = spec("/usr/bin/ldd", &["--help"]);
    assert_eq!(spec.argv0, "/bin/bash");
    assert_eq!(spec.exec, path_ref("/bin/bash"));
    assert_eq!(spec.script, Some(path_ref("/usr/bin/ldd")));
    assert!(spec.loader.is_some(), "bash dinamico senza caricatore");
    let (out, exit) = launch(spec);
    assert!(text(&out).contains("Usage: ldd"), "{} {exit:?}", text(&out));
    assert_eq!(exit.code, Some(0), "{exit:?}");
}

#[test]
fn swapped_inode_is_exec_missing() {
    let mut spec = spec("/usr/bin/echo", &["sostituito"]);
    spec.exec.ino = path_ref("/usr/bin/true").ino;
    assert_exec_missing(spec);
}

#[test]
fn non_root_file_is_exec_missing() {
    // SAFETY: geteuid non fallisce.
    assert_ne!(unsafe { libc::geteuid() }, 0, "i test non girano da root");
    let echo = std::fs::read("/usr/bin/echo").expect("echo");
    let mine = temp_file("echo", &echo, 0o755);
    let mut program = spec("/usr/bin/echo", &["mio"]);
    program.exec = path_ref(&mine);
    program.argv0 = mine.clone();
    assert_exec_missing(program);
    // Script dell'utente con interprete di root: lo script non passa.
    let script = temp_file("script", b"#!/bin/sh\necho mio\n", 0o755);
    let spec = spec(&script, &[]);
    assert_eq!(spec.script, Some(path_ref(&script)));
    assert_exec_missing(spec);
}

#[test]
fn env_is_exactly_the_documented_one() {
    let (out, exit) = launch(spec("/usr/bin/env", &[]));
    assert_eq!(
        text(&out),
        "PATH=/usr/bin:/bin\nLANG=C.UTF-8\nHOME=/nonexistent\nTZ=Europe/Rome\n"
    );
    assert_eq!(exit.code, Some(0), "{exit:?}");
}

#[test]
fn exec_mode_requires_spec_and_empty_code() {
    let with_code = {
        let mut init = exec_init(spec("/usr/bin/echo", &["x"]));
        init.code = "x".to_owned();
        init
    };
    let run_with_spec = {
        let mut init = init(Mode::Run, "function main() {}");
        init.exec = Some(spec("/usr/bin/echo", &["x"]));
        init
    };
    for init in [init(Mode::Exec, ""), with_code, run_with_spec] {
        let (msgs, exit) = run_init(init);
        assert_eq!(exit.code, Some(4), "{exit:?} {}", show(&msgs));
        assert!(
            !msgs.iter().any(|m| matches!(m, ChildMsg::Ready { .. })),
            "{}",
            show(&msgs)
        );
    }
}

#[test]
fn stdout_after_ready_is_raw() {
    // Byte che sembrano una cornice: dopo `ready` nessuno li interpreta.
    let (out, exit) = launch(spec("/usr/bin/printf", &["\\000\\000\\000\\002{}"]));
    assert_eq!(out, [0, 0, 0, 2, b'{', b'}']);
    assert_eq!(exit.code, Some(0), "{exit:?}");
}

#[test]
fn failed_execveat_exits_127() {
    // File di root non eseguibile: i controlli passano, `execveat` no.
    let mut spec = spec("/usr/bin/echo", &[]);
    spec.exec = path_ref("/etc/passwd");
    spec.argv0 = "/etc/passwd".to_owned();
    spec.loader = None;
    let (out, exit) = launch(spec);
    assert!(out.is_empty(), "{}", text(&out));
    assert_eq!((exit.code, exit.signal), (Some(127), None), "{exit:?}");
}
