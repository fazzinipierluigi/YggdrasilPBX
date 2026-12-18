//! Applicazione Stasis `yggdrasil-heimdall` ([`FLOWS_APP`]): la sessione di
//! un attuatore o di un instradamento dinamico (ADR-0007, spec
//! `2026-12-17-phase5-engine-actuators-design.md` §7 e
//! `2026-12-17-phase5-dynamic-routes-design.md` §10). Riceve le chiamate dal
//! dialplan generato (`Stasis(yggdrasil-heimdall,actuator,{slug},{id})` o
//! `Stasis(yggdrasil-heimdall,route,{slug},{id})`), esegue i passi con il
//! motore di `yggdrasil-heimdall` e rimette il canale nel dialplan con
//! `continue`.
//!
//! Il **dispatcher** ([`run_flows_with`]) segue lo stile di
//! `call_services`: `Start` apre una sessione ([`session::run_session`]),
//! legata al canale nel registro prima di avviare il task; gli altri eventi
//! del canale (`End`, cifre, fine delle riproduzioni) vanno alla sua coda;
//! `Connected` riconcilia ([`reconcile`]) in un task a parte, con attese
//! crescenti finché non riesce. All'avvio, prima del primo evento, un task
//! segna `interrupted` le esecuzioni rimaste `running` di un processo
//! precedente.
//!
//! Il tenant viene solo dagli argomenti di `Stasis()`. Ogni `continue` è
//! preceduto dall'azzeramento di `TIMEOUT(absolute)`; quello verso un exten
//! `g…` anche da `YGG_FLOW_HANDLED=1` e dal controllo `DIALPLAN_EXISTS`
//! (prova del Task 1: il `204` del `continue` non prova nulla). Nessun log
//! riporta numeri di telefono, valori di variabili, corpi o segreti (§21).

pub mod ari_port;
pub mod http_port;
pub mod reconcile;
pub mod script_port;
pub mod session;

use crate::call_services::ServicesAri;
use crate::calls_common::{SessionRegistry, retry_with_backoff};
use crate::scripts::ScriptsShared;
use crate::util::lock_unpoisoned;
use crate::webhooks::WebhooksShared;
use ari_port::Inbox;
use mongodb::bson::oid::ObjectId;
use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use yggdrasil_ari::{AriClient, StasisEvent, StasisMessage};
use yggdrasil_db::MongoContext;
use yggdrasil_heimdall::concurrency::ConcurrencyLimiter;
use yggdrasil_heimdall::limits::{
    MAX_ROUTE_RUNS_PER_TENANT, MAX_RUNS_PER_TENANT, MAX_RUNS_PLATFORM,
};
use yggdrasil_telephony::config_gen_actuators::FLOWS_APP;
use yggdrasil_vault::Vault;

/// Registro canale → coda della sessione che lo possiede.
pub type Sessions = SessionRegistry<StasisEvent>;

/// Esecuzioni in corso in questo processo: la riconciliazione non le segna
/// `interrupted`. Una sessione mette qui l'id **prima** di scrivere il
/// documento `running`, così nessuna istantanea lo perde.
#[derive(Clone, Default)]
pub(crate) struct LiveRuns(Arc<Mutex<HashSet<ObjectId>>>);

impl LiveRuns {
    pub(crate) fn snapshot(&self) -> HashSet<ObjectId> {
        lock_unpoisoned(&self.0).clone()
    }

    /// Segna `id` come in corso fino alla caduta del guard (anche su panic).
    pub(crate) fn hold(&self, id: ObjectId) -> LiveRunGuard {
        lock_unpoisoned(&self.0).insert(id);
        LiveRunGuard {
            runs: self.clone(),
            id,
        }
    }
}

pub(crate) struct LiveRunGuard {
    runs: LiveRuns,
    id: ObjectId,
}

impl Drop for LiveRunGuard {
    fn drop(&mut self) {
        lock_unpoisoned(&self.runs.0).remove(&self.id);
    }
}

/// Quello che serve alle sessioni oltre ad ARI.
#[derive(Clone)]
pub struct FlowsContext {
    pub mongo: Arc<MongoContext>,
    /// Rete in uscita: client per tenant, reti aperte e politica dei webhook.
    pub webhooks: WebhooksShared,
    pub vault: Vault,
    /// Per tenant 20 esecuzioni di attuatori e 50 di instradamenti, 200 per
    /// la piattaforma in comune (§11, spec del pezzo 3 §12).
    pub limiter: ConcurrencyLimiter,
    /// Cartella dei dati: gli audio della libreria. Senza, ogni `play` dà
    /// `sound_missing`.
    data_dir: Option<PathBuf>,
    live: LiveRuns,
    /// Isolamento e limitatore degli script: senza una sonda riuscita ogni
    /// passo `script` fallisce con `sandbox`.
    scripts: ScriptsShared,
}

impl FlowsContext {
    pub fn new(mongo: Arc<MongoContext>, webhooks: WebhooksShared, vault: Vault) -> Self {
        Self {
            mongo,
            webhooks,
            vault,
            limiter: ConcurrencyLimiter::new(
                MAX_RUNS_PER_TENANT,
                MAX_ROUTE_RUNS_PER_TENANT,
                MAX_RUNS_PLATFORM,
            ),
            data_dir: None,
            live: LiveRuns::default(),
            scripts: ScriptsShared::default(),
        }
    }

    /// Lo stesso contesto con lo stato degli script del servizio.
    pub fn with_scripts(mut self, scripts: ScriptsShared) -> Self {
        self.scripts = scripts;
        self
    }

    pub(crate) fn scripts(&self) -> &ScriptsShared {
        &self.scripts
    }

    /// Lo stesso contesto con la cartella dei dati `data_dir`.
    pub fn with_data_dir(mut self, data_dir: &Path) -> Self {
        self.data_dir = Some(data_dir.to_path_buf());
        self
    }

    pub(crate) fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }

    pub(crate) fn live(&self) -> &LiveRuns {
        &self.live
    }
}

/// Il dispatcher: consegna gli eventi alle sessioni finché `events` non si
/// chiude (vedi il commento del modulo).
pub async fn run_flows_with(
    ari: Arc<dyn ServicesAri>,
    context: FlowsContext,
    mut events: UnboundedReceiver<StasisMessage>,
) {
    let sessions = Sessions::default();
    // Le esecuzioni `running` di un processo precedente: nessuna sessione le
    // tiene. Le sessioni nuove sono già in `LiveRuns` prima del documento.
    let startup = tokio::spawn(reconcile::interrupt_until_done(context.clone()));
    let mut reconciling: Option<tokio::task::JoinHandle<()>> = None;
    while let Some(StasisMessage { channel, event }) = events.recv().await {
        match event {
            StasisEvent::Connected => {
                if let Some(previous) = reconciling.take() {
                    previous.abort();
                }
                reconciling = Some(tokio::spawn(reconcile_until_done(
                    context.clone(),
                    ari.clone(),
                    sessions.clone(),
                )));
            }
            StasisEvent::Start {
                args,
                context: dialplan_context,
                state,
                ..
            } => {
                let (sender, receiver) = unbounded_channel();
                sessions.bind(&channel, &sender);
                let inbox = Inbox::start(receiver);
                let entry = session::Entry {
                    channel,
                    args,
                    context: dialplan_context,
                    state,
                };
                tokio::spawn(session::run_session(
                    ari.clone(),
                    context.clone(),
                    sessions.clone(),
                    sender,
                    entry,
                    inbox,
                ));
            }
            StasisEvent::Transfer {
                channel: entered, ..
            } => {
                // Un canale entrato al posto di un altro non ha argomenti:
                // senza tenant né flusso va al ramo d'errore del dialplan.
                tracing::warn!("flussi: canale entrato con un trasferimento; ramo d'errore");
                let ari = ari.clone();
                tokio::spawn(
                    async move { session::leave_from_channel(ari.as_ref(), &entered).await },
                );
            }
            StasisEvent::End { .. } => {
                sessions.send(&channel, event);
                sessions.unbind(&channel);
            }
            event => {
                sessions.send(&channel, event);
            }
        }
    }
    startup.abort();
    if let Some(running) = reconciling {
        running.abort();
    }
}

const RECONCILE_RETRY_START: Duration = Duration::from_secs(1);
const RECONCILE_RETRY_MAX: Duration = Duration::from_secs(30);

async fn reconcile_until_done(
    context: FlowsContext,
    ari: Arc<dyn ServicesAri>,
    sessions: Sessions,
) {
    let (live_context, live_ari, live_sessions) = (&context, &ari, &sessions);
    let report = retry_with_backoff(RECONCILE_RETRY_START, RECONCILE_RETRY_MAX, || async move {
        match reconcile::reconcile(live_context, live_ari.as_ref(), live_sessions).await {
            Ok(report) => Some(report),
            Err(error) => {
                tracing::warn!("flussi: riconciliazione non riuscita ({error}); nuovo tentativo");
                None
            }
        }
    })
    .await;
    tracing::info!(?report, "flussi riconciliati");
}

/// Tiene connessa l'applicazione [`FLOWS_APP`] e consegna i suoi eventi al
/// dispatcher, fino a `shutdown`.
pub async fn run_flows(
    ari: AriClient,
    ws_url: String,
    context: FlowsContext,
    shutdown: impl Future<Output = ()> + Send + 'static,
) {
    let (sender, receiver) = unbounded_channel::<StasisMessage>();
    let stasis =
        yggdrasil_ari::run_stasis_app(ari.clone(), ws_url, FLOWS_APP.to_string(), sender, shutdown);
    let flows: Arc<dyn ServicesAri> = Arc::new(ari);
    // Finita l'applicazione (spegnimento) il mittente cade e il dispatcher
    // esce.
    tokio::join!(stasis, run_flows_with(flows, context, receiver));
}
