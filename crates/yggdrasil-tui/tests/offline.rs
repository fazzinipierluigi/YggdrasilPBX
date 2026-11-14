//! `--logs` e `--raw`.

use std::process::ExitCode;

use tokio::io::BufReader;
use tokio::net::UnixListener;
use yggdrasil_tui::offline::{run_logs, run_raw};

const SUDO: &str = "sudo /var/lib/yggdrasil/current/yggdrasil tui";
use yggdrasil_tui::{
    ClientMsg, LogKind, LogPaths, Op, PROTOCOL_VERSION, ServerMsg, ServiceMode, read_frame,
    write_frame,
};

fn paths(dir: &std::path::Path) -> LogPaths {
    LogPaths {
        yggdrasil: dir.join("yggdrasil.log"),
        asterisk: dir.join("asterisk.log"),
    }
}

#[test]
fn logs_prints_the_last_lines() {
    let dir = tempfile::tempdir().unwrap();
    let logs = paths(dir.path());
    std::fs::write(&logs.asterisk, "a\nb\nc\nd\n").unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_logs(&logs, LogKind::Asterisk, 2, &mut out, &mut err);
    assert_eq!(code, ExitCode::SUCCESS);
    assert_eq!(String::from_utf8(out).unwrap(), "c\nd\n");
    assert!(err.is_empty());
}

#[test]
fn logs_picks_the_requested_file() {
    let dir = tempfile::tempdir().unwrap();
    let logs = paths(dir.path());
    std::fs::write(&logs.yggdrasil, "ygg\n").unwrap();
    std::fs::write(&logs.asterisk, "ast\n").unwrap();
    let mut out = Vec::new();
    let code = run_logs(&logs, LogKind::Yggdrasil, 10, &mut out, &mut Vec::new());
    assert_eq!(code, ExitCode::SUCCESS);
    assert_eq!(String::from_utf8(out).unwrap(), "ygg\n");
}

#[test]
fn logs_missing_file_is_exit_1() {
    let dir = tempfile::tempdir().unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_logs(
        &paths(dir.path()),
        LogKind::Yggdrasil,
        5,
        &mut out,
        &mut err,
    );
    assert_eq!(code, ExitCode::from(1));
    assert!(out.is_empty());
    assert!(
        String::from_utf8(err)
            .unwrap()
            .contains("Log non ancora presente")
    );
}

#[tokio::test]
async fn raw_missing_socket_is_exit_2() {
    let dir = tempfile::tempdir().unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_raw(
        &dir.path().join("assente.sock"),
        &b""[..],
        &mut out,
        &mut err,
        SUDO,
    )
    .await;
    assert_eq!(code, ExitCode::from(2));
    assert!(!err.is_empty());
}

/// Server che risponde a ogni `Call` con `Reply{id, Ok(id)}`.
fn echo_server(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("tui.sock");
    let listener = UnixListener::bind(&path).unwrap();
    tokio::spawn(async move {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        let (r, mut w) = stream.into_split();
        let mut r = BufReader::new(r);
        let _: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
        write_frame(
            &mut w,
            &ServerMsg::Hello {
                version: PROTOCOL_VERSION,
                mode: ServiceMode::Normal,
            },
        )
        .await
        .unwrap();
        while let Ok(Some(msg)) = read_frame::<_, ClientMsg>(&mut r).await {
            if let ClientMsg::Login { .. } = msg {
                write_frame(
                    &mut w,
                    &ServerMsg::LoginFailed {
                        message: "Credenziali non valide".into(),
                    },
                )
                .await
                .unwrap();
            } else if let ClientMsg::Call { id, .. } = msg {
                write_frame(
                    &mut w,
                    &ServerMsg::Reply {
                        id,
                        result: Ok(serde_json::json!(id)),
                    },
                )
                .await
                .unwrap();
            }
        }
    });
    path
}

#[tokio::test]
async fn raw_prints_hello_then_waits_for_every_reply() {
    let dir = tempfile::tempdir().unwrap();
    let path = echo_server(dir.path());
    let call = |id| {
        let msg = ClientMsg::Call {
            id,
            op: Op::ExtensionsList,
        };
        format!("{}\n", serde_json::to_string(&msg).unwrap())
    };
    let input = format!("{}\n{}{}", call(1), call(2), call(3));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_raw(
        &path,
        std::io::Cursor::new(input.into_bytes()),
        &mut out,
        &mut err,
        SUDO,
    )
    .await;
    assert_eq!(code, ExitCode::SUCCESS, "{}", String::from_utf8_lossy(&err));
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4, "{text}");
    assert_eq!(lines[0], r#"{"Hello":{"version":1,"mode":"Normal"}}"#);
    let mut ids: Vec<u64> = lines[1..]
        .iter()
        .map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            v["Reply"]["id"].as_u64().unwrap()
        })
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, [1, 2, 3]);
}

#[tokio::test]
async fn raw_with_empty_stdin_ends_after_the_handshake() {
    let dir = tempfile::tempdir().unwrap();
    let path = echo_server(dir.path());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_raw(&path, &b""[..], &mut out, &mut err, SUDO).await;
    assert_eq!(code, ExitCode::SUCCESS);
    assert_eq!(out.iter().filter(|b| **b == b'\n').count(), 1);
}

#[tokio::test]
async fn raw_waits_for_the_login_reply() {
    let dir = tempfile::tempdir().unwrap();
    let path = echo_server(dir.path());
    let login = ClientMsg::Login {
        tenant: None,
        username: "x".into(),
        password: "p".into(),
    };
    let input = format!("{}\n", serde_json::to_string(&login).unwrap());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_raw(
        &path,
        std::io::Cursor::new(input.into_bytes()),
        &mut out,
        &mut err,
        SUDO,
    )
    .await;
    assert_eq!(code, ExitCode::SUCCESS, "{}", String::from_utf8_lossy(&err));
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.contains("LoginFailed"), "{text}");
}

/// Socket in una directory senza permessi: `connect` dà EACCES (non da root,
/// che i permessi non li vede).
#[tokio::test]
async fn raw_permission_denied_is_exit_3_and_suggests_the_invocation() {
    use std::os::unix::fs::PermissionsExt;
    if yggdrasil_tui::is_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("chiusa");
    std::fs::create_dir(&locked).unwrap();
    let path = locked.join("tui.sock");
    let _listener = UnixListener::bind(&path).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_raw(&path, &b""[..], &mut out, &mut err, SUDO).await;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(code, ExitCode::from(3));
    let err = String::from_utf8(err).unwrap();
    assert!(err.contains("Permesso negato sul socket"), "{err}");
    assert!(
        err.contains(
            "serve root o l'utente yggdrasil: sudo /var/lib/yggdrasil/current/yggdrasil tui"
        ),
        "{err}"
    );
    assert!(out.is_empty());
}

/// Il servizio rifiuta l'utente (credenziali del peer) con `Bye`
/// [`PEER_DENIED`](yggdrasil_tui::PEER_DENIED) dopo l'`Hello`: stesso codice
/// 3 e stesso invito a `sudo` del socket non accessibile, niente su stdout.
#[tokio::test]
async fn raw_peer_refused_by_the_service_is_exit_3() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tui.sock");
    let listener = UnixListener::bind(&path).unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (r, mut w) = stream.into_split();
        let mut r = BufReader::new(r);
        let _: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
        write_frame(
            &mut w,
            &ServerMsg::Bye {
                message: yggdrasil_tui::PEER_DENIED.into(),
            },
        )
        .await
        .unwrap();
    });
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_raw(&path, &b""[..], &mut out, &mut err, SUDO).await;
    let err = String::from_utf8(err).unwrap();
    assert_eq!(code, ExitCode::from(3), "{err}");
    assert_eq!(
        err.trim_end(),
        format!(
            "Permesso negato sul socket {}: serve root o l'utente yggdrasil: {SUDO}",
            path.display()
        )
    );
    assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
}
