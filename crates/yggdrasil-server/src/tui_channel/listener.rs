//! Socket del canale locale: creazione (con la sostituzione di un socket
//! orfano), permessi, controllo del peer, limite di connessioni e rimozione
//! allo shutdown.

use super::MAX_CONNECTIONS;
use super::session::{self, Shared};
use crate::tenant::AppState;
use std::future::Future;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::BufReader;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use yggdrasil_tui::{
    ClientMsg, LogPaths, PEER_DENIED, ServerMsg, ServiceMode, read_frame, write_frame,
};

/// Permessi del socket: proprietario e gruppo del servizio.
const SOCKET_MODE: u32 = 0o660;
/// Attesa massima, allo shutdown, delle connessioni che chiudono (e
/// cancellano la loro sessione).
const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);
/// Attesa massima per rispondere a un peer non ammesso.
const REFUSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Serve il canale locale su `path` finché `shutdown` non si completa.
///
/// Se `path` è un socket a cui nessuno risponde lo sostituisce; se qualcuno
/// risponde, o se non è un socket, rinuncia (errore nel log) e ritorna
/// subito: il resto del servizio continua senza la TUI. Allo shutdown chiude
/// le connessioni e rimuove il socket.
pub async fn serve_local_channel(
    path: PathBuf,
    state: AppState,
    mode: ServiceMode,
    logs: LogPaths,
    shutdown: impl Future<Output = ()>,
) {
    let (listener, guard) = match bind(&path).await {
        Ok(bound) => bound,
        Err(message) => {
            tracing::error!(
                "canale locale della TUI non avviato ({}): {message}",
                path.display()
            );
            return;
        }
    };
    tracing::info!("canale locale della TUI su {}", path.display());

    let shared = Arc::new(Shared { state, mode, logs });
    let cancel = CancellationToken::new();
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let euid = rustix::process::geteuid().as_raw();
    let mut connections = JoinSet::new();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    if !peer_allowed(&stream, euid) {
                        connections.spawn(refuse(stream));
                        continue;
                    }
                    let Ok(permit) = slots.clone().try_acquire_owned() else {
                        tracing::warn!(
                            "canale locale della TUI: oltre {MAX_CONNECTIONS} connessioni, chiusa"
                        );
                        continue;
                    };
                    let shared = shared.clone();
                    let cancel = cancel.clone();
                    connections.spawn(async move {
                        session::run(stream, shared, cancel).await;
                        drop(permit);
                    });
                }
                Err(error) => {
                    tracing::warn!("canale locale della TUI: accept fallito: {error}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
    drop(listener);
    drop(guard);
    cancel.cancel();
    let drained = tokio::time::timeout(DRAIN_TIMEOUT, async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    if drained.is_err() {
        tracing::warn!("canale locale della TUI: connessioni non chiuse entro il timeout");
        connections.abort_all();
    }
}

/// Rimuove il socket quando cade (shutdown, o futuro abbandonato), solo se
/// è ancora quello creato qui (stesso inode).
struct SocketGuard {
    path: PathBuf,
    ino: u64,
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        let ours = std::fs::symlink_metadata(&self.path)
            .is_ok_and(|meta| meta.file_type().is_socket() && meta.ino() == self.ino);
        if ours && let Err(error) = std::fs::remove_file(&self.path) {
            tracing::warn!(
                "rimozione del socket della TUI ({}) fallita: {error}",
                self.path.display()
            );
        }
    }
}

async fn bind(path: &Path) -> Result<(UnixListener, SocketGuard), String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => match UnixStream::connect(path).await {
            Ok(_) => return Err("un altro processo risponde già sul socket".to_string()),
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                std::fs::remove_file(path)
                    .map_err(|error| format!("rimozione del socket orfano: {error}"))?;
                tracing::info!("socket orfano della TUI sostituito ({})", path.display());
            }
            Err(error) => return Err(format!("verifica del socket esistente: {error}")),
        },
        Ok(_) => return Err("il percorso esiste e non è un socket".to_string()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("verifica del percorso: {error}")),
    }
    let listener = UnixListener::bind(path).map_err(|error| format!("bind: {error}"))?;
    let ino = std::fs::symlink_metadata(path)
        .map_err(|error| format!("verifica del socket creato: {error}"))?
        .ino();
    let guard = SocketGuard {
        path: path.to_path_buf(),
        ino,
    };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(SOCKET_MODE))
        .map_err(|error| format!("permessi del socket: {error}"))?;
    Ok((listener, guard))
}

/// Peer root o con lo stesso utente effettivo del servizio.
fn uid_allowed(uid: u32, euid: u32) -> bool {
    uid == 0 || uid == euid
}

/// Connessione di un peer non ammesso: aspetta il suo `Hello` (così la
/// chiusura non trova dati non letti, che il client vedrebbe come un
/// reset), risponde `Bye` con [`PEER_DENIED`] e chiude. Al massimo
/// [`REFUSE_TIMEOUT`].
async fn refuse(stream: UnixStream) {
    let (read, mut write) = stream.into_split();
    let _ = tokio::time::timeout(REFUSE_TIMEOUT, async move {
        let mut reader = BufReader::new(read);
        let _ = read_frame::<_, ClientMsg>(&mut reader).await;
        let bye = ServerMsg::Bye {
            message: PEER_DENIED.to_string(),
        };
        let _ = write_frame(&mut write, &bye).await;
    })
    .await;
}

/// Peer root o con lo stesso utente effettivo del servizio.
fn peer_allowed(stream: &UnixStream, euid: u32) -> bool {
    match stream.peer_cred() {
        Ok(cred) if uid_allowed(cred.uid(), euid) => true,
        Ok(cred) => {
            tracing::warn!(
                "canale locale della TUI: connessione dell'utente {} rifiutata",
                cred.uid()
            );
            false
        }
        Err(error) => {
            tracing::warn!("canale locale della TUI: credenziali del peer illeggibili: {error}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_tui::PROTOCOL_VERSION;

    #[test]
    fn only_root_and_the_service_user_are_allowed() {
        assert!(uid_allowed(0, 990));
        assert!(uid_allowed(990, 990));
        assert!(!uid_allowed(1000, 990));
        // un membro del gruppo del servizio ha un altro UID
        assert!(!uid_allowed(991, 990));
    }

    /// Il peer rifiutato riceve, dopo il suo `Hello`, `Bye` con
    /// [`PEER_DENIED`] e poi la chiusura.
    #[tokio::test]
    async fn refused_peer_gets_bye_with_the_reason() {
        let (server, client) = UnixStream::pair().unwrap();
        let refusal = tokio::spawn(refuse(server));
        let (r, mut w) = client.into_split();
        let mut r = BufReader::new(r);
        write_frame(
            &mut w,
            &ClientMsg::Hello {
                version: PROTOCOL_VERSION,
            },
        )
        .await
        .unwrap();
        let answer: Option<ServerMsg> = read_frame(&mut r).await.unwrap();
        assert_eq!(
            answer,
            Some(ServerMsg::Bye {
                message: PEER_DENIED.to_string()
            })
        );
        let end: Option<ServerMsg> = read_frame(&mut r).await.unwrap();
        assert_eq!(end, None);
        refusal.await.unwrap();
    }
}
