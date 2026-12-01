//! Rigenerazione dell'ACL SIP dovuta ai blocchi: le richieste ravvicinate si
//! accorpano e fra un reload e il successivo passano almeno 5 secondi.

use crate::services::regenerate_and_reload;
use crate::tenant::AppState;
use futures::FutureExt;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Distanza minima fra due reload dovuti ai blocchi.
pub const MIN_GAP: Duration = Duration::from_secs(5);

/// Richiede la rigenerazione; l'esecuzione sta in [`AclRefresher::run`].
#[derive(Debug, Clone, Default)]
pub struct AclRefresher {
    wake: Arc<Notify>,
}

impl AclRefresher {
    pub fn new() -> Self {
        Self::default()
    }

    /// Chiede una rigenerazione. Non attende: più richieste prima del
    /// prossimo reload valgono una sola.
    pub fn request(&self) {
        self.wake.notify_one();
    }

    /// Esegue `reload` a ogni richiesta, accorpate, con almeno `min_gap` fra
    /// la fine di un reload e l'inizio del successivo. Si ferma con `cancel`.
    pub async fn run<Reload, Reloading>(
        &self,
        cancel: CancellationToken,
        min_gap: Duration,
        reload: Reload,
    ) where
        Reload: Fn() -> Reloading,
        Reloading: Future<Output = ()>,
    {
        let mut last: Option<Instant> = None;
        loop {
            tokio::select! {
                () = cancel.cancelled() => return,
                () = self.wake.notified() => {}
            }
            if let Some(last) = last {
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = tokio::time::sleep_until(last + min_gap) => {}
                }
            }
            // Le richieste arrivate durante l'attesa sono già servite da
            // questo reload.
            let _ = self.wake.notified().now_or_never();
            reload().await;
            last = Some(Instant::now());
        }
    }
}

/// Il reload vero: rigenera la configurazione e aggiorna `acl_truncated`.
pub async fn run_acl_refresh(state: AppState, cancel: CancellationToken) {
    let refresher = state.security.acl_refresh.clone();
    refresher
        .run(cancel, MIN_GAP, || async {
            if let Err(error) = regenerate_and_reload(&state).await {
                tracing::error!("rigenerazione dell'ACL SIP non riuscita: {error:?}");
            } else {
                let truncated = yggdrasil_telephony::config_gen::last_acl_bans_dropped() > 0;
                state
                    .security
                    .update_runtime(|runtime| runtime.acl_truncated = truncated);
            }
        })
        .await;
}
