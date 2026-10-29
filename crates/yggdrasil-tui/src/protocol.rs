//! Protocollo del canale locale: un messaggio JSON per riga (`\n` finale).

use std::fmt;
use std::io;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use yggdrasil_ui::server::{
    ExtensionInput, InboundRouteInput, OutboundRouteInput, PlatformTrunkTarget, QueueInput,
    TrunkInput,
};
pub use yggdrasil_ui::server::{ManageError, Permissions};

/// Versione del protocollo, scambiata nel primo messaggio.
pub const PROTOCOL_VERSION: u32 = 1;
/// Lunghezza massima di un messaggio (senza il `\n` finale).
pub const MAX_FRAME: usize = 1024 * 1024;

/// Percorsi dei file di log mostrati dalla TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogPaths {
    pub yggdrasil: PathBuf,
    pub asterisk: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("messaggio oltre il limite di {MAX_FRAME} byte")]
    TooLong,
    /// JSON non valido o non conforme al protocollo. Nessun dettaglio di
    /// serde: il testo del suo errore può riportare i valori ricevuti (per
    /// esempio una password).
    #[error("messaggio malformato")]
    Malformed,
    #[error("errore di I/O: {0}")]
    Io(#[from] io::Error),
}

/// Legge un messaggio; `None` a fine flusso. Dopo `TooLong` il flusso non è
/// più allineato: chi chiama deve chiudere la connessione.
pub async fn read_frame<R, T>(r: &mut R) -> Result<Option<T>, FrameError>
where
    R: AsyncBufRead + Unpin,
    T: DeserializeOwned,
{
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let available = r.fill_buf().await?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        match available.iter().position(|b| *b == b'\n') {
            Some(pos) => {
                if buf.len() + pos > MAX_FRAME {
                    return Err(FrameError::TooLong);
                }
                buf.extend_from_slice(&available[..pos]);
                r.consume(pos + 1);
                break;
            }
            None => {
                let len = available.len();
                if buf.len() + len > MAX_FRAME {
                    return Err(FrameError::TooLong);
                }
                buf.extend_from_slice(available);
                r.consume(len);
            }
        }
    }
    serde_json::from_slice(&buf)
        .map(Some)
        .map_err(|_| FrameError::Malformed)
}

/// Scrive un messaggio seguito da `\n` e svuota il buffer.
pub async fn write_frame<W, T>(w: &mut W, msg: &T) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut data = serde_json::to_vec(msg).map_err(|_| FrameError::Malformed)?;
    if data.len() > MAX_FRAME {
        return Err(FrameError::TooLong);
    }
    data.push(b'\n');
    w.write_all(&data).await?;
    w.flush().await?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceMode {
    Normal,
    Setup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LogKind {
    Yggdrasil,
    Asterisk,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Identity {
    Platform {
        username: String,
    },
    Tenant {
        tenant: String,
        username: String,
        permissions: Permissions,
    },
}

/// Operazione richiesta dalla TUI. Le varianti del tenant non portano il
/// tenant: lo mette il server dalla sessione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    TenantSystemStatus,
    PlatformSystemStatus,
    AsteriskStart,
    AsteriskStop,
    ExtensionsList,
    ExtensionGet {
        number: String,
    },
    ExtensionBlockers {
        number: String,
    },
    ExtensionCreate {
        input: ExtensionInput,
    },
    ExtensionUpdate {
        input: ExtensionInput,
    },
    ExtensionDelete {
        number: String,
    },
    ExtensionRegeneratePassword {
        number: String,
    },
    QueuesList,
    QueueGet {
        number: String,
    },
    QueueBlockers {
        number: String,
    },
    QueueMemberOptions,
    QueueCreate {
        input: QueueInput,
    },
    QueueUpdate {
        input: QueueInput,
    },
    QueueDelete {
        number: String,
    },
    TrunksList,
    TrunkGet {
        name: String,
    },
    TrunkBlockers {
        name: String,
    },
    TrunkCreate {
        input: TrunkInput,
    },
    TrunkUpdate {
        input: TrunkInput,
    },
    TrunkDelete {
        name: String,
    },
    TrunkRequestApproval {
        name: String,
    },
    OutboundRoutesList,
    OutboundRouteGet {
        name: String,
    },
    OutboundRouteOptions,
    OutboundRouteCreate {
        input: OutboundRouteInput,
    },
    OutboundRouteUpdate {
        input: OutboundRouteInput,
    },
    OutboundRouteDelete {
        name: String,
    },
    OutboundRouteMove {
        name: String,
        direction: String,
    },
    InboundRoutesList,
    InboundRouteGet {
        name: String,
    },
    InboundRouteOptions,
    InboundRouteCreate {
        input: InboundRouteInput,
    },
    InboundRouteUpdate {
        input: InboundRouteInput,
    },
    InboundRouteDelete {
        name: String,
    },
    ActiveCallsList,
    PlatformActiveCalls,
    TenantDashboardCounts,
    PlatformDashboardCounts,
    PlatformIpTrunks,
    PlatformTrunkApprove {
        target: PlatformTrunkTarget,
    },
    PlatformTrunkReject {
        target: PlatformTrunkTarget,
        reason: String,
    },
    PlatformTrunkRevoke {
        target: PlatformTrunkTarget,
        reason: String,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello {
        version: u32,
    },
    Login {
        tenant: Option<String>,
        username: String,
        password: String,
    },
    Logout,
    Call {
        id: u64,
        op: Op,
    },
    SubscribeLog {
        kind: LogKind,
    },
    UnsubscribeLog {
        kind: LogKind,
    },
}

impl fmt::Debug for ClientMsg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hello { version } => f.debug_struct("Hello").field("version", version).finish(),
            Self::Login {
                tenant, username, ..
            } => f
                .debug_struct("Login")
                .field("tenant", tenant)
                .field("username", username)
                .field("password", &"<oscurata>")
                .finish(),
            Self::Logout => f.write_str("Logout"),
            Self::Call { id, op } => f
                .debug_struct("Call")
                .field("id", id)
                .field("op", op)
                .finish(),
            Self::SubscribeLog { kind } => {
                f.debug_struct("SubscribeLog").field("kind", kind).finish()
            }
            Self::UnsubscribeLog { kind } => f
                .debug_struct("UnsubscribeLog")
                .field("kind", kind)
                .finish(),
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    Hello {
        version: u32,
        mode: ServiceMode,
    },
    LoginOk {
        identity: Identity,
    },
    LoginFailed {
        message: String,
    },
    Reply {
        id: u64,
        result: Result<serde_json::Value, ManageError>,
    },
    LogLines {
        kind: LogKind,
        lines: Vec<String>,
        reset: bool,
    },
    Bye {
        message: String,
    },
}

/// Senza il contenuto di `Reply.result` (può contenere una password SIP) né
/// le righe dei log: solo quante sono.
impl fmt::Debug for ServerMsg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hello { version, mode } => f
                .debug_struct("Hello")
                .field("version", version)
                .field("mode", mode)
                .finish(),
            Self::LoginOk { identity } => f
                .debug_struct("LoginOk")
                .field("identity", identity)
                .finish(),
            Self::LoginFailed { message } => f
                .debug_struct("LoginFailed")
                .field("message", message)
                .finish(),
            Self::Reply { id, result } => {
                let result: Result<&str, &ManageError> = match result {
                    Ok(_) => Ok("<value>"),
                    Err(error) => Err(error),
                };
                f.debug_struct("Reply")
                    .field("id", id)
                    .field("result", &result)
                    .finish()
            }
            Self::LogLines { kind, lines, reset } => f
                .debug_struct("LogLines")
                .field("kind", kind)
                .field("lines", &lines.len())
                .field("reset", reset)
                .finish(),
            Self::Bye { message } => f.debug_struct("Bye").field("message", message).finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    fn ext() -> ExtensionInput {
        ExtensionInput {
            number: "101".into(),
            display_name: "Anna".into(),
            outbound_caller_id: String::new(),
        }
    }

    fn target() -> PlatformTrunkTarget {
        PlatformTrunkTarget {
            tenant: "acme".into(),
            name: "t1".into(),
            host: "sip.example.com".into(),
            port: "5060".into(),
        }
    }

    fn client_samples() -> Vec<ClientMsg> {
        vec![
            ClientMsg::Hello { version: 1 },
            ClientMsg::Login {
                tenant: Some("acme".into()),
                username: "admin".into(),
                password: "segreto".into(),
            },
            ClientMsg::Login {
                tenant: None,
                username: "root".into(),
                password: "x".into(),
            },
            ClientMsg::Logout,
            ClientMsg::Call {
                id: 7,
                op: Op::ExtensionCreate { input: ext() },
            },
            ClientMsg::Call {
                id: 8,
                op: Op::ExtensionsList,
            },
            ClientMsg::Call {
                id: 9,
                op: Op::OutboundRouteMove {
                    name: "r".into(),
                    direction: "up".into(),
                },
            },
            ClientMsg::Call {
                id: 10,
                op: Op::PlatformTrunkReject {
                    target: target(),
                    reason: "no".into(),
                },
            },
            ClientMsg::Call {
                id: 11,
                op: Op::TrunkCreate {
                    input: TrunkInput {
                        name: "t".into(),
                        display_name: "T".into(),
                        host: "h".into(),
                        port: "5060".into(),
                        auth_mode: "registration".into(),
                        username: "u".into(),
                        password: "p".into(),
                        caller_id: String::new(),
                    },
                },
            },
            ClientMsg::Call {
                id: 12,
                op: Op::AsteriskStart,
            },
            ClientMsg::SubscribeLog {
                kind: LogKind::Asterisk,
            },
            ClientMsg::UnsubscribeLog {
                kind: LogKind::Yggdrasil,
            },
        ]
    }

    fn server_samples() -> Vec<ServerMsg> {
        vec![
            ServerMsg::Hello {
                version: 1,
                mode: ServiceMode::Setup,
            },
            ServerMsg::LoginOk {
                identity: Identity::Platform {
                    username: "root".into(),
                },
            },
            ServerMsg::LoginOk {
                identity: Identity::Tenant {
                    tenant: "acme".into(),
                    username: "admin".into(),
                    permissions: Permissions::default(),
                },
            },
            ServerMsg::LoginFailed {
                message: "no".into(),
            },
            ServerMsg::Reply {
                id: 1,
                result: Ok(serde_json::json!({"a": [1, 2]})),
            },
            ServerMsg::Reply {
                id: 2,
                result: Err(ManageError::general("errore")),
            },
            ServerMsg::LogLines {
                kind: LogKind::Yggdrasil,
                lines: vec!["a".into(), "b".into()],
                reset: true,
            },
            ServerMsg::Bye {
                message: "ciao".into(),
            },
        ]
    }

    #[tokio::test]
    async fn round_trip_client_msgs() {
        let mut wire = Vec::new();
        for m in client_samples() {
            write_frame(&mut wire, &m).await.unwrap();
        }
        let mut r = BufReader::new(wire.as_slice());
        for m in client_samples() {
            let got: ClientMsg = read_frame(&mut r).await.unwrap().unwrap();
            assert_eq!(got, m);
        }
        assert!(read_frame::<_, ClientMsg>(&mut r).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn round_trip_server_msgs() {
        let mut wire = Vec::new();
        for m in server_samples() {
            write_frame(&mut wire, &m).await.unwrap();
        }
        assert_eq!(wire.iter().filter(|b| **b == b'\n').count(), 8);
        let mut r = BufReader::new(wire.as_slice());
        for m in server_samples() {
            let got: ServerMsg = read_frame(&mut r).await.unwrap().unwrap();
            assert_eq!(got, m);
        }
    }

    #[test]
    fn op_wire_format() {
        let v = serde_json::to_value(Op::ExtensionGet { number: "1".into() }).unwrap();
        assert_eq!(v, serde_json::json!({"op": "extension_get", "number": "1"}));
        let v = serde_json::to_value(Op::AsteriskStop).unwrap();
        assert_eq!(v, serde_json::json!({"op": "asterisk_stop"}));
    }

    #[test]
    fn debug_hides_password() {
        let m = ClientMsg::Login {
            tenant: None,
            username: "admin".into(),
            password: "segretissimo".into(),
        };
        let s = format!("{m:?}");
        assert!(!s.contains("segretissimo"), "{s}");
        assert!(s.contains("admin"));
        let c = ClientMsg::Call {
            id: 1,
            op: Op::TrunkUpdate {
                input: TrunkInput {
                    name: "t".into(),
                    display_name: "T".into(),
                    host: "h".into(),
                    port: "1".into(),
                    auth_mode: "a".into(),
                    username: "u".into(),
                    password: "segretissimo".into(),
                    caller_id: String::new(),
                },
            },
        };
        assert!(!format!("{c:?}").contains("segretissimo"));
    }

    #[test]
    fn debug_hides_reply_values() {
        let m = ServerMsg::Reply {
            id: 3,
            result: Ok(serde_json::json!({"sip_password": "segretissimo"})),
        };
        let s = format!("{m:?}");
        assert!(!s.contains("segretissimo"), "{s}");
        assert!(s.contains("<value>"), "{s}");
        let e = ServerMsg::Reply {
            id: 4,
            result: Err(ManageError::general("Accesso negato")),
        };
        assert!(format!("{e:?}").contains("Accesso negato"));
        let l = ServerMsg::LogLines {
            kind: LogKind::Asterisk,
            lines: vec!["password=segretissimo".into()],
            reset: false,
        };
        assert!(!format!("{l:?}").contains("segretissimo"));
    }

    #[tokio::test]
    async fn malformed_error_does_not_echo_input() {
        // serde riporterebbe la stringa ricevuta al posto del numero
        let wire = b"{\"Hello\":{\"version\":\"segretissimo\"}}\n";
        let mut r = BufReader::new(&wire[..]);
        let err = read_frame::<_, ClientMsg>(&mut r).await.unwrap_err();
        assert!(!err.to_string().contains("segretissimo"), "{err}");
        assert!(!format!("{err:?}").contains("segretissimo"), "{err:?}");
    }

    #[tokio::test]
    async fn too_long_frame_is_rejected() {
        let mut wire = vec![b'a'; MAX_FRAME + 1];
        wire.push(b'\n');
        let mut r = BufReader::new(wire.as_slice());
        let err = read_frame::<_, ClientMsg>(&mut r).await.unwrap_err();
        assert!(matches!(err, FrameError::TooLong), "{err:?}");

        // senza newline, flusso che continua oltre il limite
        let wire = vec![b'a'; MAX_FRAME + 10];
        let mut r = BufReader::new(wire.as_slice());
        let err = read_frame::<_, ClientMsg>(&mut r).await.unwrap_err();
        assert!(matches!(err, FrameError::TooLong), "{err:?}");
    }

    #[tokio::test]
    async fn write_rejects_oversized() {
        let msg = ServerMsg::Bye {
            message: "x".repeat(MAX_FRAME),
        };
        let mut wire = Vec::new();
        let err = write_frame(&mut wire, &msg).await.unwrap_err();
        assert!(matches!(err, FrameError::TooLong), "{err:?}");
        assert!(wire.is_empty());
    }

    #[tokio::test]
    async fn frame_at_limit_is_accepted_by_framing() {
        // MAX_FRAME esatti: non è TooLong (poi è JSON rotto)
        let mut wire = vec![b'a'; MAX_FRAME];
        wire.push(b'\n');
        let mut r = BufReader::new(wire.as_slice());
        let err = read_frame::<_, ClientMsg>(&mut r).await.unwrap_err();
        assert!(matches!(err, FrameError::Malformed), "{err:?}");
    }

    #[tokio::test]
    async fn malformed_json() {
        for wire in [
            &b"{rotto\n"[..],
            &b"\n"[..],
            &b"{\"Logout\":1}\n"[..],
            &b"\"Logout\""[..],
        ] {
            let mut r = BufReader::new(wire);
            let res = read_frame::<_, ClientMsg>(&mut r).await;
            if wire == b"\"Logout\"" {
                // ultima riga senza newline ma valida
                assert_eq!(res.unwrap(), Some(ClientMsg::Logout));
            } else {
                assert!(matches!(res, Err(FrameError::Malformed)), "{res:?}");
            }
        }
    }
}
