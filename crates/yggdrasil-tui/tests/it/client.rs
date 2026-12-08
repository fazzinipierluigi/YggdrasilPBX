//! Client del canale locale contro un server di prova sul protocollo.

use std::future::Future;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::BufReader;
use tokio::net::{UnixListener, UnixStream};
use yggdrasil_tui::{
    Client, ClientError, ClientMsg, Connect, Identity, LogKind, LoginFailure, ManageError, Op,
    PROTOCOL_VERSION, ServerMsg, ServiceMode, connect, read_frame, write_frame,
};

/// Server di prova: per ogni connessione esegue `script`.
fn fake_server<F, Fut>(dir: &Path, script: F) -> PathBuf
where
    F: Fn(UnixStream) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let path = dir.join("tui.sock");
    let listener = UnixListener::bind(&path).unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(script(stream));
        }
    });
    path
}

/// Legge `Hello` e risponde con la versione corrente.
async fn greet(
    stream: UnixStream,
) -> (
    BufReader<tokio::net::unix::OwnedReadHalf>,
    tokio::net::unix::OwnedWriteHalf,
) {
    let (r, mut w) = stream.into_split();
    let mut r = BufReader::new(r);
    let hello: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
    assert_eq!(
        hello,
        Some(ClientMsg::Hello {
            version: PROTOCOL_VERSION
        })
    );
    write_frame(
        &mut w,
        &ServerMsg::Hello {
            version: PROTOCOL_VERSION,
            mode: ServiceMode::Normal,
        },
    )
    .await
    .unwrap();
    (r, w)
}

async fn connected(path: &Path) -> Client {
    match connect(path).await {
        Connect::Connected(client, ServiceMode::Normal) => client,
        other => panic!("attesa Connected, ottenuto {other:?}"),
    }
}

#[tokio::test]
async fn missing_socket_is_service_down() {
    let dir = tempfile::tempdir().unwrap();
    let result = connect(&dir.path().join("assente.sock")).await;
    assert!(matches!(result, Connect::ServiceDown), "{result:?}");
}

#[tokio::test]
async fn stale_socket_file_is_service_down() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tui.sock");
    drop(UnixListener::bind(&path).unwrap());
    let result = connect(&path).await;
    assert!(matches!(result, Connect::ServiceDown), "{result:?}");
}

#[tokio::test]
async fn unreadable_socket_is_permission_denied() {
    if rustix::process::geteuid().is_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |_| async {});
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let result = connect(&path).await;
    assert!(matches!(result, Connect::PermissionDenied), "{result:?}");
}

#[tokio::test]
async fn different_version_is_incompatible() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (r, mut w) = stream.into_split();
        let mut r = BufReader::new(r);
        let _: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
        write_frame(
            &mut w,
            &ServerMsg::Hello {
                version: PROTOCOL_VERSION + 1,
                mode: ServiceMode::Normal,
            },
        )
        .await
        .unwrap();
    });
    let result = connect(&path).await;
    assert!(matches!(result, Connect::Incompatible(_)), "{result:?}");
}

#[tokio::test]
async fn bye_at_handshake_is_incompatible_with_its_message() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (r, mut w) = stream.into_split();
        let mut r = BufReader::new(r);
        let _: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
        write_frame(
            &mut w,
            &ServerMsg::Bye {
                message: "Versione del protocollo non supportata".into(),
            },
        )
        .await
        .unwrap();
    });
    match connect(&path).await {
        Connect::Incompatible(message) => {
            assert_eq!(message, "Versione del protocollo non supportata");
        }
        other => panic!("{other:?}"),
    }
}

/// Utente rifiutato dal servizio (credenziali del peer: per esempio un
/// membro del gruppo `yggdrasil` che non è l'utente `yggdrasil`): come un
/// socket non accessibile, non come un servizio fermo o incompatibile.
#[tokio::test]
async fn peer_refused_by_the_service_is_permission_denied() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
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
    let result = connect(&path).await;
    assert!(matches!(result, Connect::PermissionDenied), "{result:?}");
}

#[tokio::test]
async fn setup_mode_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (r, mut w) = stream.into_split();
        let mut r = BufReader::new(r);
        let _: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
        write_frame(
            &mut w,
            &ServerMsg::Hello {
                version: PROTOCOL_VERSION,
                mode: ServiceMode::Setup,
            },
        )
        .await
        .unwrap();
        let _: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
    });
    assert!(matches!(
        connect(&path).await,
        Connect::Connected(_, ServiceMode::Setup)
    ));
}

#[tokio::test]
async fn login_success_and_failure() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (mut r, mut w) = greet(stream).await;
        while let Some(ClientMsg::Login { username, .. }) = read_frame(&mut r).await.unwrap() {
            let reply = if username == "admin" {
                ServerMsg::LoginOk {
                    identity: Identity::Platform { username },
                }
            } else {
                ServerMsg::LoginFailed {
                    message: "Credenziali non valide".into(),
                }
            };
            write_frame(&mut w, &reply).await.unwrap();
        }
    });
    let mut client = connected(&path).await;
    let bad = client.login(None, "x".into(), "p".into()).await;
    assert_eq!(
        bad,
        Err(LoginFailure::Rejected("Credenziali non valide".to_string()))
    );
    let ok = client.login(None, "admin".into(), "p".into()).await;
    assert_eq!(
        ok,
        Ok(Identity::Platform {
            username: "admin".into()
        })
    );
}

#[tokio::test]
async fn call_returns_the_typed_value() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (mut r, mut w) = greet(stream).await;
        while let Some(ClientMsg::Call { id, op }) = read_frame(&mut r).await.unwrap() {
            assert_eq!(op, Op::ExtensionsList);
            write_frame(
                &mut w,
                &ServerMsg::Reply {
                    id,
                    result: Ok(serde_json::json!(["100", "101"])),
                },
            )
            .await
            .unwrap();
        }
    });
    let mut client = connected(&path).await;
    let first: Vec<String> = client.call(Op::ExtensionsList).await.unwrap();
    let second: Vec<String> = client.call(Op::ExtensionsList).await.unwrap();
    assert_eq!(first, vec!["100", "101"]);
    assert_eq!(second, first);
}

#[tokio::test]
async fn call_with_error_reply_is_manage() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (mut r, mut w) = greet(stream).await;
        while let Some(ClientMsg::Call { id, .. }) = read_frame(&mut r).await.unwrap() {
            write_frame(
                &mut w,
                &ServerMsg::Reply {
                    id,
                    result: Err(ManageError::general("Sessione scaduta")),
                },
            )
            .await
            .unwrap();
        }
    });
    let mut client = connected(&path).await;
    let result: Result<serde_json::Value, ClientError> = client.call(Op::QueuesList).await;
    match result {
        Err(ClientError::Manage(error)) => assert_eq!(error.message, "Sessione scaduta"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn call_ignores_a_stale_reply_with_another_id() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (mut r, mut w) = greet(stream).await;
        while let Some(ClientMsg::Call { id, .. }) = read_frame(&mut r).await.unwrap() {
            for rid in [id + 100, id] {
                write_frame(
                    &mut w,
                    &ServerMsg::Reply {
                        id: rid,
                        result: Ok(serde_json::json!(rid)),
                    },
                )
                .await
                .unwrap();
            }
        }
    });
    let mut client = connected(&path).await;
    let value: u64 = client.call(Op::QueuesList).await.unwrap();
    assert!(value < 100);
}

#[tokio::test]
async fn closing_server_is_disconnected() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (mut r, w) = greet(stream).await;
        let _: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
        drop(w);
    });
    let mut client = connected(&path).await;
    let started = std::time::Instant::now();
    let result: Result<serde_json::Value, ClientError> = client.call(Op::QueuesList).await;
    assert!(
        matches!(result, Err(ClientError::Disconnected)),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test(start_paused = true)]
async fn silent_server_is_a_timeout_after_10_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (mut r, _w) = greet(stream).await;
        let _: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
        tokio::time::sleep(Duration::from_secs(3600)).await;
    });
    let mut client = connected(&path).await;
    let started = tokio::time::Instant::now();
    let result: Result<serde_json::Value, ClientError> = client.call(Op::QueuesList).await;
    assert!(matches!(result, Err(ClientError::Timeout)), "{result:?}");
    assert_eq!(started.elapsed(), Duration::from_secs(10));
}

/// Un servizio lento (MongoDB che non risponde) non chiude la connessione:
/// la risposta tardiva si scarta e la chiamata successiva funziona.
#[tokio::test(start_paused = true)]
async fn after_a_timeout_the_same_client_keeps_working() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (mut r, mut w) = greet(stream).await;
        // La prima chiamata riceve risposta solo quando arriva la seconda:
        // dopo il timeout del client, e prima della risposta alla seconda.
        let mut late: Option<u64> = None;
        while let Some(ClientMsg::Call { id, .. }) = read_frame(&mut r).await.unwrap() {
            let Some(first) = late.take() else {
                late = Some(id);
                continue;
            };
            for rid in [first, id] {
                write_frame(
                    &mut w,
                    &ServerMsg::Reply {
                        id: rid,
                        result: Ok(serde_json::json!(rid)),
                    },
                )
                .await
                .unwrap();
            }
        }
    });
    let mut client = connected(&path).await;
    let slow: Result<u64, ClientError> = client.call(Op::QueuesList).await;
    assert!(matches!(slow, Err(ClientError::Timeout)), "{slow:?}");
    let next: u64 = client.call(Op::QueuesList).await.unwrap();
    assert_eq!(next, 2, "la risposta tardiva alla chiamata 1 va scartata");
}

/// Login senza risposta entro 10 s: `Timeout`, che la TUI tratta come
/// connessione persa (la risposta tardiva non va mai letta).
#[tokio::test(start_paused = true)]
async fn login_timeout_is_reported_as_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (mut r, _w) = greet(stream).await;
        let _: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
        tokio::time::sleep(Duration::from_secs(3600)).await;
    });
    let mut client = connected(&path).await;
    let result = client.login(None, "admin".into(), "pw".into()).await;
    assert_eq!(result, Err(LoginFailure::Timeout));
}

#[tokio::test]
async fn log_lines_arrive_on_the_events_channel() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (mut r, mut w) = greet(stream).await;
        if let Some(ClientMsg::SubscribeLog { kind }) = read_frame(&mut r).await.unwrap() {
            write_frame(
                &mut w,
                &ServerMsg::LogLines {
                    kind,
                    lines: vec!["uno".into(), "due".into()],
                    reset: true,
                },
            )
            .await
            .unwrap();
        }
        let _: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
    });
    let mut client = connected(&path).await;
    client.subscribe_log(LogKind::Asterisk).await.unwrap();
    match client.events.recv().await {
        Some(ServerMsg::LogLines { kind, lines, reset }) => {
            assert_eq!(kind, LogKind::Asterisk);
            assert_eq!(lines, vec!["uno", "due"]);
            assert!(reset);
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn events_channel_closes_when_the_server_goes_away() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (_r, _w) = greet(stream).await;
    });
    let mut client = connected(&path).await;
    assert!(client.events.recv().await.is_none());
}

#[tokio::test]
async fn logout_does_not_wait_for_a_reply() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_server(dir.path(), |stream| async move {
        let (mut r, _w) = greet(stream).await;
        let msg: Option<ClientMsg> = read_frame(&mut r).await.unwrap();
        assert_eq!(msg, Some(ClientMsg::Logout));
        tokio::time::sleep(Duration::from_secs(60)).await;
    });
    let mut client = connected(&path).await;
    tokio::time::timeout(Duration::from_secs(2), client.logout())
        .await
        .unwrap()
        .unwrap();
}
