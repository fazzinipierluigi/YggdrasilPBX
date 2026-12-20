//! Strato di servizio condiviso fra gli handler REST (la v1 in `api_v1/`,
//! le rotte interne del pannello in `panel_files.rs`) e i backend delle server
//! function della UI: validazione con il campo responsabile, integrità dei
//! riferimenti, unicità dell'host dei trunk, rigenerazione della
//! configurazione e reload passano da qui, una volta sola. Vedi
//! `docs/superpowers/specs/2026-10-18-phase1-ui-pages-design.md`.
//!
//! Ogni funzione riceve lo stato dell'applicazione e il tenant già
//! risolto (e autorizzato) dal chiamante; ogni scrittura riuscita rigenera
//! la configurazione di Asterisk e notifica il reload. Gli errori sono
//! [`ServiceError`]: il chiamante REST li traduce con
//! [`ServiceError::into_response`], la UI con i propri messaggi.

pub mod active_calls;
pub mod actor;
pub mod actuators;
pub mod api_limits;
pub mod applications;
pub mod astdb;
pub mod audit;
pub mod backup;
pub mod call_control;
pub mod cdr;
pub mod classes;
pub mod conferences;
pub mod config_audit;
pub mod contacts;
pub(crate) mod contacts_common;
pub mod cti;
pub mod dynamic_routes;
mod error;
pub mod events;
pub mod extensions;
pub mod firmware;
pub mod follow_me;
pub mod hotdesk;
pub mod ivrs;
pub mod page;
pub mod paging;
pub mod parking;
pub mod personal_contacts;
pub mod personal_tokens;
pub mod phones;
pub mod platform_audit;
pub mod platform_trunks;
pub mod presence;
pub mod queue_agents;
pub mod queues;
pub mod recordings;
pub mod registration;
pub mod ring_groups;
pub mod roles;
pub mod routes;
pub mod schedules;
pub mod script_approvals;
pub mod script_db_networks;
pub mod scripts;
pub mod secretary;
pub mod security;
pub mod settings;
pub mod sip_tls;
pub mod sounds;
pub mod tftp;
pub(crate) mod tokens_common;
pub mod trunks;
pub mod users;
pub mod vault;
pub mod voicemail;
pub mod webhooks;

pub use error::{
    PASSWORD_UNCHANGED, ServiceError, chain_too_long_message, secret_in_use_message,
    secret_in_use_users,
};

use crate::tenant::AppState;
use futures::future::BoxFuture;
use mongodb::Database;
use mongodb::bson::DateTime;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_vault::{Reference, SecretReferences, VaultError};
use yggdrasil_wire::Timestamp;

/// Chi usa un segreto fra i flussi del tenant (spec §13 del pezzo 3):
/// attuatori (`Reference { kind: "actuator", id, name: "<numero> <nome>" }`),
/// instradamenti dinamici (`Reference { kind: "dynamic_route", id, name:
/// "<nome>" }`) e script con una credenziale o un permesso di database che
/// lo cita (`Reference { kind: "script", id, name: "<nome>" }`). È il registro dei riferimenti dello stato
/// dell'applicazione: la cancellazione di un segreto in uso è rifiutata.
pub struct FlowSecretReferences;

/// Errore di telephony come errore del portafoglio, senza perdere il tipo
/// dell'errore del database.
fn vault_error(error: TelephonyError) -> VaultError {
    match error {
        TelephonyError::Db(error) => VaultError::Db(error.into()),
        TelephonyError::Migration(error) => VaultError::Db(error),
        other => VaultError::Io(std::io::Error::other(other.to_string())),
    }
}

impl SecretReferences for FlowSecretReferences {
    fn used_by<'a>(
        &'a self,
        db: &'a Database,
        secret_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Reference>, VaultError>> {
        Box::pin(async move {
            let uses = |steps: &[yggdrasil_wire::flow::Step]| {
                actuators::secret_uses(steps)
                    .iter()
                    .any(|(_, auth)| auth.secret_id == secret_id)
            };
            let mut found: Vec<Reference> = yggdrasil_telephony::actuator::list_actuators(db)
                .await
                .map_err(vault_error)?
                .into_iter()
                .filter(|actuator| uses(&actuator.steps))
                .map(|actuator| Reference {
                    kind: actuators::FLOW_KIND,
                    id: actuator.id.to_hex(),
                    name: format!("{} {}", actuator.number, actuator.name),
                })
                .collect();
            found.extend(
                yggdrasil_telephony::dynamic_route::list_dynamic_routes(db)
                    .await
                    .map_err(vault_error)?
                    .into_iter()
                    .filter(|route| uses(&route.steps))
                    .map(|route| Reference {
                        kind: yggdrasil_heimdall::runs::FlowKind::DynamicRoute.as_str(),
                        id: route.id.to_hex(),
                        name: route.name,
                    }),
            );
            // Gli script: una credenziale (spec degli script §14.2) o un
            // permesso di database (§24 della spec dei database) che cita il
            // segreto.
            found.extend(
                yggdrasil_heimdall::scripts::list_script_heads(
                    db,
                    mongodb::bson::doc! { "$or": [
                        { "credentials.secret_id": secret_id },
                        { "databases.secret_id": secret_id },
                    ] },
                )
                .await
                .map_err(VaultError::Db)?
                .into_iter()
                .map(|script| Reference {
                    kind: scripts::REFERENCE_KIND,
                    id: script.id.to_hex(),
                    name: script.name,
                }),
            );
            Ok(found)
        })
    }
}

/// Data di MongoDB come [`Timestamp`] delle viste di `yggdrasil-wire`:
/// `None` dove `try_to_rfc3339_string` non sa scriverla (fuori dagli anni
/// 0-9999), così il JSON resta `null` come con l'helper `date` di prima.
pub fn timestamp(at: DateTime) -> Option<Timestamp> {
    at.try_to_rfc3339_string()
        .is_ok()
        .then(|| Timestamp(at.timestamp_millis()))
}

/// Rigenera la configurazione di Asterisk per tutti i tenant e notifica il
/// reload, solo se un file è cambiato. Un errore resta nel log: verso il
/// chiamante è `Internal`.
///
/// Le richieste si accorpano (single-flight): se una generazione è in corso,
/// chi arriva aspetta la successiva, che parte una volta sola per tutti
/// quelli in attesa. Ogni chiamante riceve l'esito di una generazione
/// partita dopo la sua richiesta, quindi dopo le sue scritture; se quella
/// generazione fallisce, l'errore va a tutti quelli che la aspettavano. Le
/// generazioni girano in un compito a sé: un chiamante che smette di
/// aspettare non ferma gli altri.
pub(crate) async fn regenerate_and_reload(state: &AppState) -> Result<(), ServiceError> {
    let key = FlightKey::of(state);
    let (done, outcome) = tokio::sync::oneshot::channel();
    let lead = {
        let mut flights = lock_flights();
        let flight = flights.entry(key.clone()).or_default();
        flight.waiting.push(done);
        !std::mem::replace(&mut flight.running, true)
    };
    if lead {
        tokio::spawn(lead_generations(state.clone(), key));
    }
    outcome.await.unwrap_or(Err(ServiceError::Internal))
}

/// Chi condivide le generazioni: lo stesso database (lo stesso
/// `MongoContext`, per indirizzo) e le stesse cartelle di Asterisk. Un
/// indirizzo riusato dopo la fine di un contesto non crea confusione: un
/// contesto vivo è tenuto da ogni generazione in corso.
#[derive(Clone, PartialEq, Eq, Hash)]
struct FlightKey {
    mongo: usize,
    config_dir: std::path::PathBuf,
    data_dir: std::path::PathBuf,
}

impl FlightKey {
    fn of(state: &AppState) -> Self {
        Self {
            mongo: std::sync::Arc::as_ptr(&state.mongo).addr(),
            config_dir: state.asterisk_config_dir.clone(),
            data_dir: state.asterisk_data_dir.clone(),
        }
    }
}

/// Esito di una generazione per chi la aspetta.
type Waiter = tokio::sync::oneshot::Sender<Result<(), ServiceError>>;

/// Stato dell'accorpamento per una [`FlightKey`]: c'è un compito che
/// genera (`running`) e chi aspetta la prossima generazione.
#[derive(Default)]
struct Flight {
    running: bool,
    waiting: Vec<Waiter>,
}

/// Accorpamenti in corso; una voce esiste solo mentre il suo compito gira.
static FLIGHTS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<FlightKey, Flight>>,
> = std::sync::LazyLock::new(Default::default);

/// Il lucchetto di [`FLIGHTS`], tenuto sempre senza `await`.
fn lock_flights() -> std::sync::MutexGuard<'static, std::collections::HashMap<FlightKey, Flight>> {
    crate::util::lock_unpoisoned(&FLIGHTS)
}

/// Il compito delle generazioni di `key`: finché qualcuno aspetta, prende
/// tutti quelli in attesa, genera una volta e dà a ciascuno l'esito. Senza
/// più attese toglie la voce e finisce.
async fn lead_generations(state: AppState, key: FlightKey) {
    let mut leader = Leader {
        key: Some(key.clone()),
    };
    loop {
        let waiting = {
            let mut flights = lock_flights();
            let Some(flight) = flights.get_mut(&key) else {
                leader.key = None;
                return;
            };
            if flight.waiting.is_empty() {
                flights.remove(&key);
                leader.key = None;
                return;
            }
            std::mem::take(&mut flight.waiting)
        };
        // In un compito a sé: un panico della generazione è un errore per
        // chi aspetta, non la fine dell'accorpamento.
        let outcome = tokio::spawn(generate_once(state.clone()))
            .await
            .unwrap_or_else(|error| {
                tracing::error!("rigenerazione della configurazione interrotta: {error}");
                Err(ServiceError::Internal)
            });
        let pending = state.regeneration.begin(&outcome);
        for waiter in waiting {
            let _ = waiter.send(outcome.clone().map(|_| ()));
        }
        // L'esito per lo stato del sistema aspetta il reload senza fermare
        // né i chiamanti né la generazione seguente.
        tokio::spawn(settle_regeneration(state.clone(), pending));
    }
}

/// Toglie la voce di [`FLIGHTS`] se il compito delle generazioni finisce
/// senza averlo fatto (compito annullato): chi aspettava riceve un errore e
/// la richiesta seguente avvia un compito nuovo.
struct Leader {
    key: Option<FlightKey>,
}

impl Drop for Leader {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            lock_flights().remove(&key);
        }
    }
}

/// Una generazione: reload se un file è cambiato, poi l'allineamento di
/// AstDB. `Ok(true)`: un file è cambiato e il reload è stato chiesto.
async fn generate_once(state: AppState) -> Result<bool, ServiceError> {
    let changed = match yggdrasil_telephony::config_gen::generate_config(
        &state.mongo,
        &state.asterisk_config_dir,
        &state.asterisk_data_dir,
    )
    .await
    {
        Ok(changed) => changed,
        Err(error) => {
            tracing::error!("errore rigenerazione configurazione telefonia: {error}");
            return Err(ServiceError::Internal);
        }
    };
    if changed {
        // I file sono scritti: li carica al più tardi il reload che inizia
        // dopo questo punto. Il conteggio va letto prima della notifica.
        let started = state.asterisk_status.borrow().reloads_started;
        state.regeneration.expect_reload(started.saturating_add(1));
        state.asterisk_reload.notify_one();
    }
    // Follow-me e operatori: la semina di AstDB segue ogni generazione.
    state.hotdesk.state_sync.notify_one();
    Ok(changed)
}

pub use yggdrasil_wire::status::RegenerationOutcome;

/// Rigenerazioni della configurazione: l'esito dell'ultima generazione
/// iniziata (registrato quando il suo eventuale reload è concluso, nessuno
/// finché non lo è) e il reload atteso. Lo stesso valore è condiviso da tutti i cloni di
/// `AppState`.
#[derive(Debug, Default)]
pub struct RegenerationShared {
    inner: std::sync::Mutex<RegenerationInner>,
}

#[derive(Debug, Default)]
struct RegenerationInner {
    /// Esito dell'ultima generazione iniziata quando fu registrato, con il
    /// suo numero.
    last: Option<(u64, RegenerationOutcome)>,
    /// Numero dell'ultima generazione iniziata.
    started: u64,
    /// Valore di `reloads` del supervisore che conclude il reload atteso,
    /// `None` se nessun reload è in sospeso.
    reload_target: Option<u32>,
}

/// Una generazione finita il cui esito aspetta l'eventuale reload.
#[derive(Debug, Clone, Copy)]
struct PendingRegeneration {
    seq: u64,
    files_ok: bool,
    reloaded: bool,
    reload_target: Option<u32>,
}

/// Attesa massima del reload prima di registrare la rigenerazione come
/// non applicata.
const RELOAD_SETTLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

impl RegenerationShared {
    /// L'esito dell'ultima generazione iniziata, `None` prima della prima
    /// rigenerazione e mentre l'ultima aspetta ancora il suo esito (il
    /// reload): un esito più vecchio, magari dello stesso secondo, farebbe
    /// credere applicata una configurazione che Asterisk non ha ancora.
    pub fn last(&self) -> Option<RegenerationOutcome> {
        let inner = self.lock();
        inner
            .last
            .filter(|(seq, _)| *seq == inner.started)
            .map(|(_, outcome)| outcome)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RegenerationInner> {
        crate::util::lock_unpoisoned(&self.inner)
    }

    fn expect_reload(&self, target: u32) {
        let mut inner = self.lock();
        inner.reload_target = Some(inner.reload_target.map_or(target, |old| old.max(target)));
    }

    fn begin(&self, outcome: &Result<bool, ServiceError>) -> PendingRegeneration {
        let mut inner = self.lock();
        inner.started += 1;
        PendingRegeneration {
            seq: inner.started,
            files_ok: outcome.is_ok(),
            reloaded: matches!(outcome, Ok(true)),
            reload_target: inner.reload_target,
        }
    }

    fn finish(&self, pending: PendingRegeneration, outcome: RegenerationOutcome) {
        let mut inner = self.lock();
        if pending.reload_target.is_some() && inner.reload_target == pending.reload_target {
            inner.reload_target = None;
        }
        // Solo la generazione più recente: un esito più vecchio che arriva
        // dopo direbbe «applicata» mentre una più nuova aspetta il reload.
        if pending.seq == inner.started {
            inner.last = Some((pending.seq, outcome));
        }
    }
}

/// Registra l'esito di una generazione: con un reload atteso, dopo che il
/// supervisore lo ha concluso (o ha smesso di girare, o dopo
/// [`RELOAD_SETTLE_TIMEOUT`]).
async fn settle_regeneration(state: AppState, pending: PendingRegeneration) {
    let ok = match (pending.files_ok, pending.reload_target) {
        (false, _) => false,
        (true, None) => true,
        (true, Some(target)) => reload_reached(&state, target).await,
    };
    let at_unix = crate::ui_calls::now_unix();
    state.regeneration.finish(
        pending,
        RegenerationOutcome {
            at_unix,
            ok,
            reloaded: pending.reloaded,
        },
    );
}

/// Il supervisore ha contato `target` reload e l'ultimo è riuscito. Il
/// reload arriva solo con il processo vivo (`Starting`, prima del primo
/// health check, o `Running`): negli altri stati `false` subito.
async fn reload_reached(state: &AppState, target: u32) -> bool {
    use yggdrasil_asterisk_supervisor::AsteriskState;
    let mut status = state.asterisk_status.clone();
    let settled = tokio::time::timeout(
        RELOAD_SETTLE_TIMEOUT,
        status.wait_for(|current| {
            current.reloads >= target
                || !matches!(
                    current.state,
                    AsteriskState::Starting | AsteriskState::Running
                )
        }),
    )
    .await;
    match settled {
        Ok(Ok(current)) => {
            current.reloads >= target && current.last_reload.as_ref().is_some_and(|last| last.ok)
        }
        _ => false,
    }
}

/// `None` per un campo facoltativo vuoto.
pub(crate) fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

/// Chi blocca la cancellazione dell'interno o della coda perché lo ha come
/// destinazione: i nomi delle rotte in entrata, poi IVR e ring group come
/// testo del dominio (`"ivr menu"`). I membri di un ring group non bloccano,
/// come i membri di una coda.
pub(crate) async fn destination_blockers(
    db: &mongodb::Database,
    kind: yggdrasil_telephony::route::DestinationKind,
    number: &str,
) -> Result<Vec<String>, TelephonyError> {
    let mut by = yggdrasil_telephony::route::routes_with_destination(db, kind, number).await?;
    if let Some(target) = yggdrasil_telephony::references::target_of(
        &yggdrasil_telephony::route::Destination::new(kind, number),
    ) {
        by.extend(yggdrasil_telephony::references::destination_users(db, &target).await?);
    }
    Ok(by)
}

/// Cancellazione che il dominio può rifiutare con `Conflict` perché l'entità
/// è usata da rotte: in quel caso `InUse` con i nomi letti da `references`.
/// Se le rotte sono sparite fra il rifiuto e la lettura (`by` vuoto) la
/// cancellazione si riprova una volta; un secondo rifiuto senza nomi è
/// `Internal`. `Ok(false)`: l'entità non esiste.
pub(crate) async fn delete_unless_in_use<Delete, Deleting, References, Reading>(
    delete: Delete,
    references: References,
) -> Result<bool, ServiceError>
where
    Delete: Fn() -> Deleting,
    Deleting: Future<Output = Result<bool, TelephonyError>>,
    References: Fn() -> Reading,
    Reading: Future<Output = Result<Vec<String>, TelephonyError>>,
{
    for _ in 0..2 {
        match delete().await {
            Ok(deleted) => return Ok(deleted),
            Err(TelephonyError::Conflict(_)) => {
                let by = references().await.map_err(ServiceError::internal)?;
                if !by.is_empty() {
                    return Err(ServiceError::InUse { by });
                }
            }
            Err(TelephonyError::InUse(by)) => return Err(ServiceError::InUse { by }),
            Err(error) => return Err(ServiceError::internal(error)),
        }
    }
    Err(ServiceError::internal(
        "cancellazione rifiutata due volte senza rotte che la bloccano",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn conflict() -> TelephonyError {
        TelephonyError::Conflict("in uso".to_string())
    }

    #[tokio::test]
    async fn delete_in_use_lists_the_blocking_routes() {
        let result = delete_unless_in_use(
            || async { Err(conflict()) },
            || async { Ok(vec!["entrata".to_string()]) },
        )
        .await;
        assert_eq!(
            result,
            Err(ServiceError::InUse {
                by: vec!["entrata".to_string()]
            })
        );
    }

    #[tokio::test]
    async fn delete_retries_once_when_the_references_vanished() {
        let attempts = AtomicUsize::new(0);
        let result = delete_unless_in_use(
            || async {
                if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    Err(conflict())
                } else {
                    Ok(true)
                }
            },
            || async { Ok(vec![]) },
        )
        .await;
        assert_eq!(result, Ok(true));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn delete_refused_twice_without_references_is_internal() {
        let attempts = AtomicUsize::new(0);
        let result = delete_unless_in_use(
            || async {
                attempts.fetch_add(1, Ordering::SeqCst);
                Err(conflict())
            },
            || async { Ok(vec![]) },
        )
        .await;
        assert_eq!(result, Err(ServiceError::Internal));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }
}

#[cfg(test)]
mod regeneration_tests {
    use super::{RegenerationOutcome, RegenerationShared};

    fn outcome(at_unix: i64) -> RegenerationOutcome {
        RegenerationOutcome {
            at_unix,
            ok: true,
            reloaded: false,
        }
    }

    #[test]
    fn last_is_none_while_the_newest_generation_is_pending() {
        let shared = RegenerationShared::default();
        assert_eq!(shared.last(), None);
        let first = shared.begin(&Ok(false));
        assert_eq!(shared.last(), None);
        shared.finish(first, outcome(10));
        assert_eq!(shared.last(), Some(outcome(10)));
        // Una generazione nuova nasconde l'esito vecchio finché non ha il suo.
        let second = shared.begin(&Ok(true));
        assert_eq!(shared.last(), None);
        shared.finish(second, outcome(11));
        assert_eq!(shared.last(), Some(outcome(11)));
    }

    #[test]
    fn an_older_outcome_settling_late_is_not_reported() {
        let shared = RegenerationShared::default();
        let older = shared.begin(&Ok(true));
        let newer = shared.begin(&Ok(false));
        shared.finish(older, outcome(10));
        assert_eq!(shared.last(), None);
        shared.finish(newer, outcome(11));
        assert_eq!(shared.last(), Some(outcome(11)));
    }
}
