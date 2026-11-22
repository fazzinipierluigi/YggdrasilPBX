//! Client del canale locale: connessione, login, chiamate e log seguiti.

use std::fmt;
use std::io;
use std::path::Path;
use std::time::Duration;

use serde::de::DeserializeOwned;
use tokio::io::BufReader;
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout, timeout_at};

use yggdrasil_ui::server::SERVICE_UNAVAILABLE;

use crate::protocol::{
    ClientMsg, FrameError, Identity, LogKind, ManageError, Op, PEER_DENIED, PROTOCOL_VERSION,
    ServerMsg, ServiceMode, read_frame, write_frame,
};

/// Attesa massima di ogni chiamata, dell'handshake e di ogni scrittura.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// Esito del tentativo di connessione.
#[derive(Debug)]
pub enum Connect {
    Connected(Client, ServiceMode),
    /// Socket assente o senza nessuno in ascolto.
    ServiceDown,
    /// Il socket esiste ma l'utente non può aprirlo, o il servizio lo ha
    /// rifiutato (`Bye` con [`PEER_DENIED`]).
    PermissionDenied,
    /// Versione del protocollo diversa o handshake non valido.
    Incompatible(String),
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Errore di dominio riportato dal servizio.
    #[error("{}", .0.message)]
    Manage(ManageError),
    /// Connessione persa o chiusa dal servizio (anche una scrittura che
    /// non parte entro 10 s).
    #[error("connessione al servizio persa")]
    Disconnected,
    /// Nessuna risposta entro 10 s (per esempio MongoDB che non risponde):
    /// la connessione resta, la risposta tardiva verrà scartata.
    #[error("{}", SERVICE_UNAVAILABLE)]
    Timeout,
}

/// Esito negativo di [`Client::login`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginFailure {
    /// Login rifiutato dal servizio, con il messaggio da mostrare.
    Rejected(String),
    /// Connessione persa.
    Disconnected,
    /// Nessuna risposta entro 10 s. A differenza di una chiamata, la
    /// connessione va chiusa: una risposta tardiva porterebbe un'identità
    /// (o una sessione) che chi ha chiesto non aspetta più.
    Timeout,
}

/// Connessione al canale locale dopo l'handshake. Una chiamata alla volta.
pub struct Client {
    writer: OwnedWriteHalf,
    /// Risposte (`LoginOk`, `LoginFailed`, `Reply`, `Bye`).
    responses: mpsc::UnboundedReceiver<ServerMsg>,
    /// Eventi non legati a una richiesta: `LogLines` e `Bye`. Il canale si
    /// chiude quando la connessione cade.
    pub events: mpsc::UnboundedReceiver<ServerMsg>,
    next_id: u64,
    reader: JoinHandle<()>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("next_id", &self.next_id)
            .finish_non_exhaustive()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

/// Apre il socket e fa l'handshake.
pub async fn connect(path: &Path) -> Connect {
    let stream = match timeout(CALL_TIMEOUT, UnixStream::connect(path)).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) if error.kind() == io::ErrorKind::PermissionDenied => {
            return Connect::PermissionDenied;
        }
        Ok(Err(_)) | Err(_) => return Connect::ServiceDown,
    };
    let (read, mut writer) = stream.into_split();
    let mut reader = BufReader::new(read);
    let hello = ClientMsg::Hello {
        version: PROTOCOL_VERSION,
    };
    if !matches!(
        timeout(CALL_TIMEOUT, write_frame(&mut writer, &hello)).await,
        Ok(Ok(()))
    ) {
        return Connect::ServiceDown;
    }
    let answer = timeout(CALL_TIMEOUT, read_frame::<_, ServerMsg>(&mut reader)).await;
    match answer {
        Ok(Ok(Some(ServerMsg::Hello { version, mode }))) if version == PROTOCOL_VERSION => {
            let (response_tx, responses) = mpsc::unbounded_channel();
            let (event_tx, events) = mpsc::unbounded_channel();
            let reader = tokio::spawn(read_loop(reader, response_tx, event_tx));
            Connect::Connected(
                Client {
                    writer,
                    responses,
                    events,
                    next_id: 1,
                    reader,
                },
                mode,
            )
        }
        Ok(Ok(Some(ServerMsg::Hello { version, .. }))) => Connect::Incompatible(format!(
            "Versione del protocollo del servizio: {version}, attesa: {PROTOCOL_VERSION}"
        )),
        // Utente rifiutato dal servizio (credenziali del peer).
        Ok(Ok(Some(ServerMsg::Bye { message }))) if message == PEER_DENIED => {
            Connect::PermissionDenied
        }
        Ok(Ok(Some(ServerMsg::Bye { message }))) => Connect::Incompatible(message),
        Ok(Ok(Some(_))) | Ok(Err(FrameError::Malformed | FrameError::TooLong)) => {
            Connect::Incompatible("Risposta del servizio non riconosciuta".to_string())
        }
        Ok(Ok(None)) | Ok(Err(FrameError::Io(_))) | Err(_) => Connect::ServiceDown,
    }
}

async fn read_loop(
    mut reader: BufReader<OwnedReadHalf>,
    responses: mpsc::UnboundedSender<ServerMsg>,
    events: mpsc::UnboundedSender<ServerMsg>,
) {
    while let Ok(Some(msg)) = read_frame::<_, ServerMsg>(&mut reader).await {
        let delivered = match msg {
            ServerMsg::LogLines { .. } => events.send(msg).is_ok(),
            ServerMsg::Bye { .. } => {
                let _ = events.send(msg.clone());
                responses.send(msg).is_ok()
            }
            ServerMsg::Hello { .. } => true,
            ServerMsg::LoginOk { .. } | ServerMsg::LoginFailed { .. } | ServerMsg::Reply { .. } => {
                responses.send(msg).is_ok()
            }
        };
        if !delivered {
            return;
        }
    }
}

impl Client {
    async fn send(&mut self, msg: &ClientMsg) -> Result<(), ClientError> {
        match timeout(CALL_TIMEOUT, write_frame(&mut self.writer, msg)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) | Err(_) => Err(ClientError::Disconnected),
        }
    }

    /// Accede con le credenziali.
    pub async fn login(
        &mut self,
        tenant: Option<String>,
        username: String,
        password: String,
    ) -> Result<Identity, LoginFailure> {
        let msg = ClientMsg::Login {
            tenant,
            username,
            password,
        };
        self.send(&msg)
            .await
            .map_err(|_| LoginFailure::Disconnected)?;
        let deadline = Instant::now() + CALL_TIMEOUT;
        loop {
            match timeout_at(deadline, self.responses.recv()).await {
                Ok(Some(ServerMsg::LoginOk { identity })) => return Ok(identity),
                Ok(Some(ServerMsg::LoginFailed { message })) => {
                    return Err(LoginFailure::Rejected(message));
                }
                Ok(Some(ServerMsg::Bye { message })) => {
                    return Err(LoginFailure::Rejected(message));
                }
                Ok(Some(_)) => {}
                Ok(None) => return Err(LoginFailure::Disconnected),
                Err(_) => return Err(LoginFailure::Timeout),
            }
        }
    }

    /// Chiude la sessione. Il servizio non risponde: non si aspetta nulla.
    pub async fn logout(&mut self) -> Result<(), ClientError> {
        self.send(&ClientMsg::Logout).await
    }

    /// Esegue un'operazione e attende la sua risposta (al massimo 10 s, di
    /// più per un caricamento: [`Op::long_timeout`]).
    pub async fn call<T: DeserializeOwned>(&mut self, op: Op) -> Result<T, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let wait = op.long_timeout().unwrap_or(CALL_TIMEOUT);
        self.send(&ClientMsg::Call { id, op }).await?;
        let deadline = Instant::now() + wait;
        loop {
            match timeout_at(deadline, self.responses.recv()).await {
                Ok(Some(ServerMsg::Reply {
                    id: reply_id,
                    result,
                })) if reply_id == id => {
                    return match result {
                        Ok(value) => serde_json::from_value(value).map_err(|_| {
                            ClientError::Manage(ManageError::general(
                                "Risposta del servizio non valida",
                            ))
                        }),
                        Err(error) => Err(ClientError::Manage(error)),
                    };
                }
                Ok(Some(ServerMsg::Bye { .. })) | Ok(None) => {
                    return Err(ClientError::Disconnected);
                }
                Err(_) => return Err(ClientError::Timeout),
                // Risposta tardiva di una chiamata precedente.
                Ok(Some(_)) => {}
            }
        }
    }

    /// Chiede le righe di un log; arrivano su [`Client::events`]. Il servizio
    /// non risponde a un rifiuto.
    pub async fn subscribe_log(&mut self, kind: LogKind) -> Result<(), ClientError> {
        self.send(&ClientMsg::SubscribeLog { kind }).await
    }

    pub async fn unsubscribe_log(&mut self, kind: LogKind) -> Result<(), ClientError> {
        self.send(&ClientMsg::UnsubscribeLog { kind }).await
    }
}
