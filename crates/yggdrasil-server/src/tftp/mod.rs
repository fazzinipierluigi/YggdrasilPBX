//! TFTP integrato (Fase 3, pezzo 5): stato condiviso nello `AppState` e
//! task del listener. Il documento `_id: "tftp"` di `platform_config`
//! decide se e su quale porta si ascolta (spec §8.1, §9.1); documento
//! assente = spento, nessun socket aperto. Non si avvia in modalità setup.
//!
//! - [`proto`]: pacchetti; [`server`]: ascolto e trasferimenti (Task 3).
//!
//! La REST di piattaforma del TFTP è nella v1 (`api_v1::platform_provisioning`).

pub mod proto;
pub mod server;

use crate::tenant::AppState;
use mongodb::bson::DateTime;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;
use yggdrasil_telephony::provisioning::tftp::{TftpConfig, load_tftp};

/// Trasferimenti insieme, al massimo (spec §8.2).
pub const MAX_TRANSFERS: usize = 64;
/// Attesa fra due tentativi di bind (spec §8.1).
pub const RETRY: Duration = Duration::from_secs(60);

/// Stato osservato del listener (mai nel database).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListenerStatus {
    pub listening: bool,
    /// Errore dell'ultimo bind o dell'ultimo ascolto caduto.
    pub error: Option<String>,
    /// Da quando ascolta o da quando l'errore dura.
    pub since: Option<DateTime>,
    /// Porta configurata.
    pub port: u16,
}

/// Stato condiviso del TFTP, dentro `AppState`.
pub struct TftpShared {
    /// Configurazione corrente; chi la cambia (REST, ripristino) la
    /// pubblica qui con `send_replace` e il listener la segue.
    pub config: watch::Sender<TftpConfig>,
    /// Stato del listener: un `std::sync::Mutex` tenuto senza `await`.
    pub status: Mutex<ListenerStatus>,
    /// Datagrammi scartati perché da un IP non fidato.
    pub refused_untrusted: AtomicU64,
    /// Trasferimenti in corso ([`MAX_TRANSFERS`] permessi).
    pub transfers: Arc<Semaphore>,
    /// Indirizzo su cui si ascolta (`0.0.0.0`; nei test `127.0.0.1`).
    pub bind_addr: IpAddr,
    /// Attesa fra i tentativi di bind (nei test più breve).
    pub retry: Duration,
}

impl Default for TftpShared {
    fn default() -> Self {
        Self {
            config: watch::channel(TftpConfig::default()).0,
            status: Mutex::new(ListenerStatus::default()),
            refused_untrusted: AtomicU64::new(0),
            transfers: Arc::new(Semaphore::new(MAX_TRANSFERS)),
            bind_addr: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            retry: RETRY,
        }
    }
}

impl TftpShared {
    /// Aggiorna lo stato; un mutex avvelenato si riprende comunque.
    pub fn set_status(&self, status: ListenerStatus) {
        *self
            .status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = status;
    }

    /// Copia dello stato.
    pub fn status(&self) -> ListenerStatus {
        self.status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// Porta su cui ascoltare, o `None` se il servizio è spento.
fn wanted_port(config: &TftpConfig) -> Option<u16> {
    config.enabled.then_some(config.port)
}

/// Aspetta una modifica della configurazione, `delay` (se c'è) o lo
/// spegnimento. `false` se si deve uscire.
async fn wait(
    rx: &mut watch::Receiver<TftpConfig>,
    shutdown: &CancellationToken,
    delay: Option<Duration>,
) -> bool {
    tokio::select! {
        () = shutdown.cancelled() => false,
        changed = rx.changed() => changed.is_ok(),
        () = async {
            match delay {
                Some(delay) => tokio::time::sleep(delay).await,
                None => std::future::pending().await,
            }
        } => true,
    }
}

/// Task del listener: carica il documento, segue le modifiche e tiene
/// aperto [`server::serve`] sulla porta configurata; con un errore riprova
/// dopo `TftpShared::retry`. Finisce con `shutdown`.
pub async fn run(state: AppState, shutdown: CancellationToken) {
    let shared = state.tftp.clone();
    let mut rx = shared.config.subscribe();
    loop {
        match load_tftp(&state.mongo.control()).await {
            Ok(config) => {
                shared.config.send_replace(config);
                break;
            }
            Err(error) => {
                tracing::error!("documento del TFTP non leggibile: {error}");
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    () = tokio::time::sleep(shared.retry) => {}
                }
            }
        }
    }
    loop {
        let config = rx.borrow_and_update().clone();
        let Some(port) = wanted_port(&config) else {
            shared.set_status(ListenerStatus {
                port: config.port,
                ..ListenerStatus::default()
            });
            if !wait(&mut rx, &shutdown, None).await {
                return;
            }
            continue;
        };
        let cancel = shutdown.child_token();
        let serving = server::serve(state.clone(), port, cancel.clone());
        tokio::pin!(serving);
        let delay = tokio::select! {
            result = &mut serving => match result {
                Ok(()) => None,
                Err(error) => {
                    tracing::warn!("TFTP: ascolto sulla porta {port} non riuscito: {error}");
                    shared.set_status(ListenerStatus {
                        listening: false,
                        error: Some(error.to_string()),
                        since: Some(DateTime::now()),
                        port,
                    });
                    Some(shared.retry)
                }
            },
            changed = rx.changed() => {
                cancel.cancel();
                let _ = (&mut serving).await;
                if changed.is_err() {
                    return;
                }
                continue;
            }
            () = shutdown.cancelled() => {
                cancel.cancel();
                let _ = (&mut serving).await;
                return;
            }
        };
        if !wait(&mut rx, &shutdown, delay).await {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_config_opens_no_socket() {
        assert_eq!(wanted_port(&TftpConfig::default()), None);
        let on = TftpConfig {
            enabled: true,
            ..TftpConfig::default()
        };
        assert_eq!(wanted_port(&on), Some(6969));
    }

    #[test]
    fn shared_default_and_status() {
        let shared = TftpShared::default();
        assert_eq!(shared.bind_addr, IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        assert_eq!(shared.retry, Duration::from_secs(60));
        assert_eq!(shared.transfers.available_permits(), MAX_TRANSFERS);
        assert!(!shared.config.borrow().enabled);
        assert_eq!(shared.status(), ListenerStatus::default());
        shared.set_status(ListenerStatus {
            listening: true,
            port: 6969,
            ..ListenerStatus::default()
        });
        assert!(shared.status().listening);
    }

    #[tokio::test]
    async fn wait_returns_on_change_delay_and_shutdown() {
        let shared = TftpShared::default();
        let mut rx = shared.config.subscribe();
        let shutdown = CancellationToken::new();
        assert!(wait(&mut rx, &shutdown, Some(Duration::from_millis(5))).await);
        shared.config.send_replace(TftpConfig {
            enabled: true,
            ..TftpConfig::default()
        });
        assert!(wait(&mut rx, &shutdown, None).await);
        shutdown.cancel();
        assert!(!wait(&mut rx, &shutdown, None).await);
    }
}
