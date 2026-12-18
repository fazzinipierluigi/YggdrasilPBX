//! Prove di fuga dal processo isolato (spec degli script, §10, §28.1): binario
//! vero, un processo per caso.

use std::collections::BTreeMap;

use yggdrasil_sandbox::proto::{ChildMsg, Mode, ProbeOpen, ServerMsg};

use crate::{assert_ready, init, run_init, show, spawn};

/// File temporaneo leggibile (fuori da Landlock lo si aprirebbe).
fn readable_file(name: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "muspell-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::write(&path, "segreto").expect("file temporaneo");
    path.to_string_lossy().into_owned()
}

/// `muspell probe [--attempt <a>]` con i percorsi dati in `init.code`.
fn probe(attempt: Option<&str>, paths: &[&str]) -> (Vec<ChildMsg>, crate::Exit) {
    let mut args = vec!["probe"];
    if let Some(a) = attempt {
        args.extend(["--attempt", a]);
    }
    let mut child = spawn(&args);
    child.send(&ServerMsg::Init(init(Mode::Probe, &paths.join("\n"))));
    let msgs = child.recv_all();
    (msgs, child.finish())
}

fn probe_opens(msgs: &[ChildMsg]) -> Vec<ProbeOpen> {
    match msgs.first() {
        Some(ChildMsg::Ready { probe, .. }) => probe.clone().unwrap_or_default(),
        _ => panic!("atteso ready: {}", show(msgs)),
    }
}

#[test]
fn probe_succeeds_and_dies_by_sigsys() {
    let file = readable_file("probe");
    let (msgs, exit) = probe(None, &[&file, "/etc/passwd"]);
    assert_eq!(msgs.len(), 1, "{}", show(&msgs));
    assert_ready(msgs.first());
    let opens = probe_opens(&msgs);
    assert_eq!(
        opens,
        [
            ProbeOpen {
                path: file.clone(),
                errno: libc::EACCES
            },
            ProbeOpen {
                path: "/etc/passwd".to_owned(),
                errno: libc::EACCES
            },
        ]
    );
    assert_eq!(exit.signal, Some(libc::SIGSYS), "{exit:?}");
    let _ = std::fs::remove_file(file);
}

#[test]
fn run_trivial_sends_ready_then_result() {
    let mut init = init(
        Mode::Run,
        "function main(vars) { return { vars: { a: 1 } }; }",
    );
    init.outputs = vec!["a".to_owned()];
    let (msgs, exit) = run_init(init);
    assert_eq!(msgs.len(), 2, "{}", show(&msgs));
    assert_ready(msgs.first());
    assert!(matches!(
        msgs.first(),
        Some(ChildMsg::Ready { probe: None, .. })
    ));
    assert_eq!(
        msgs[1],
        ChildMsg::Result {
            vars: BTreeMap::from([("a".to_owned(), "1".to_owned())]),
            destination: None,
        }
    );
    assert_eq!((exit.code, exit.signal), (Some(0), None), "{exit:?}");
}

#[test]
fn escape_attempts_fail() {
    // Aperture dopo Landlock (prima del filtro): EACCES, poi SIGSYS dal
    // `socket` finale della sonda.
    let file = readable_file("attempt");
    let (msgs, exit) = probe(Some(&format!("open:{file}")), &[]);
    assert_eq!(
        probe_opens(&msgs),
        [ProbeOpen {
            path: file.clone(),
            errno: libc::EACCES
        }],
        "open"
    );
    assert_eq!(exit.signal, Some(libc::SIGSYS), "open: {exit:?}");
    let _ = std::fs::remove_file(file);

    let (msgs, exit) = probe(Some("proc"), &[]);
    let opens = probe_opens(&msgs);
    assert!(!opens.is_empty(), "proc");
    for open in &opens {
        assert!(open.path.starts_with("/proc/"), "{open:?}");
        assert_eq!(open.errno, libc::EACCES, "{open:?}");
    }
    assert_eq!(exit.signal, Some(libc::SIGSYS), "proc: {exit:?}");

    // Chiamate dopo il filtro: il processo muore per SIGSYS dopo `ready`.
    for attempt in ["socket", "fork", "exec", "kill", "mprotect", "ptrace"] {
        let (msgs, exit) = probe(Some(attempt), &[]);
        assert_eq!(msgs.len(), 1, "{attempt}: {}", show(&msgs));
        assert_ready(msgs.first());
        assert_eq!(exit.signal, Some(libc::SIGSYS), "{attempt}: {exit:?}");
    }
}

#[test]
fn argv_other_than_mode_rejected() {
    let cases: [&[&str]; 11] = [
        &[],
        &["run", "x"],
        &["check", "--attempt", "socket"],
        &["run", "--attempt", "socket"],
        &["probe", "--attempt"],
        &["probe", "--attempt", "nope"],
        &["probe", "x", "socket"],
        &["probe", "--attempt", "socket", "x"],
        &["probe", "--attempt", "loop"],
        &["exec"],
        &["boh"],
    ];
    for args in cases {
        let mut child = spawn(args);
        let msgs = child.recv_all();
        let exit = child.finish();
        assert!(msgs.is_empty(), "{args:?}: {}", show(&msgs));
        assert_eq!((exit.code, exit.signal), (Some(2), None), "{args:?}");
        if args == ["exec"] {
            assert!(exit.stderr.contains("modo non disponibile"), "{exit:?}");
        }
    }
}
