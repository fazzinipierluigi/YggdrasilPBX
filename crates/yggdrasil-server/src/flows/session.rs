//! La sessione di un attuatore (spec §7.2, §11, §14, Ruling P4, P7, P8):
//!
//! 1. `CONTEXT` del canale (via ARI), poi argomenti `actuator,{slug},{id}`,
//!    tenant attivo, attuatore esistente e canale nel context di quel suo
//!    attuatore; altrimenti `err` (senza context noto: il `continue` alla
//!    priorità successiva di `Stasis()`, che con `YGG_FLOW_HANDLED` vuoto va
//!    a `err`). Se il canale è già caduto durante queste letture, la
//!    sessione esce senza toccarlo;
//! 2. attuatore spento: `err`, nessun documento;
//! 3. permesso di concorrenza, tenuto fino alla fine della sessione;
//!    altrimenti documento `rejected` ed `err`;
//! 4. rete di sicurezza `TIMEOUT(absolute)` = `total_s` + 15, poi `ring` se
//!    il canale non ha risposto;
//! 5. variabili predefinite dal canale, documento `running`, motore;
//! 6. fine: `hangup`, `continue` verso `g…` o verso `err`; registro e riga
//!    `info`.

use super::ari_port::{AriCallPort, Inbox};
use super::http_port::{ServerHttp, VaultSecrets};
use super::{FlowsContext, Sessions};
use crate::call_services::ServicesAri;
use crate::contacts::lookup::lookup_name_in;
use jiff::Zoned;
use jiff::tz::TimeZone;
use mongodb::Database;
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use yggdrasil_ari::StasisEvent;
use yggdrasil_db::{MongoContext, TenantSlug, TenantStatus};
use yggdrasil_heimdall::compile::{Mode, compile};
use yggdrasil_heimdall::engine::{RunEnd, RunInput, run};
use yggdrasil_heimdall::error::StepErrorCode;
use yggdrasil_heimdall::exten::goto_exten;
use yggdrasil_heimdall::limits::SAFETY_MARGIN_S;
use yggdrasil_heimdall::runs::{FlowKind, FlowRef, FlowRun, RunOutcome, finish_run, start_run};
use yggdrasil_heimdall::vars::Predefined;
use yggdrasil_telephony::actuator::{Actuator, find_actuator};
use yggdrasil_telephony::config_gen_actuators::{
    ACTUATOR_ARG, ENTRY_TIMEOUT_S, ERR_EXTEN, FLOW_HANDLED_VAR, actuator_context,
};
use yggdrasil_telephony::settings::{DEFAULT_TIMEZONE, get_settings};

const TIMEOUT_VAR: &str = "TIMEOUT(absolute)";
/// Oltre questo tempo la lettura di tenant e attuatore è vicina alla
/// scadenza di `s` ([`ENTRY_TIMEOUT_S`]): un `warn`.
const SLOW_ADMIT: Duration = Duration::from_secs(2);
/// Tipo di flusso nel registro e nella variabile `flow.kind`.
const FLOW_KIND: &str = "actuator";

/// Esegue la sessione del canale `channel` entrato con `args`.
pub(crate) async fn run_session(
    ari: Arc<dyn ServicesAri>,
    context: FlowsContext,
    sessions: Sessions,
    sender: UnboundedSender<StasisEvent>,
    channel: String,
    args: Vec<String>,
    inbox: Arc<Inbox>,
) {
    session(&ari, &context, &channel, &args, &inbox).await;
    sessions.release(&sender);
}

async fn session(
    ari: &Arc<dyn ServicesAri>,
    context: &FlowsContext,
    channel: &str,
    args: &[String],
    inbox: &Arc<Inbox>,
) {
    // Il context in cui il canale esegue `Stasis()`: quello dell'attuatore,
    // se il canale viene dal dialplan generato.
    let channel_context = match ari.get_variable(channel, "CONTEXT").await {
        Ok(context) => context,
        Err(error) => {
            tracing::debug!(
                "attuatori: context del canale non letto: {}",
                error.without_url()
            );
            None
        }
    };
    let reading = std::time::Instant::now();
    let admitted = admit(&context.mongo, args).await;
    let elapsed = reading.elapsed();
    if elapsed > SLOW_ADMIT {
        tracing::warn!(
            elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
            "attuatori: lettura lenta di tenant e attuatore, vicina alla scadenza di {ENTRY_TIMEOUT_S} s del dialplan"
        );
    }
    // Il chiamante è già andato via (per esempio `T` è scattato dopo una
    // lettura lenta): il canale non è più in Stasis. Niente rete di
    // sicurezza, niente `continue`, niente riaggancio (taglierebbe l'audio
    // d'errore del dialplan) e nessun documento.
    if inbox.is_hung_up() {
        tracing::info!("attuatori: canale chiuso durante l'ammissione; nessuna esecuzione");
        return;
    }
    let Some((slug, db, actuator)) = admitted else {
        tracing::warn!("attuatori: argomenti non validi o attuatore inesistente; ramo d'errore");
        leave_in_place(ari.as_ref(), channel, channel_context.as_deref()).await;
        return;
    };
    let err_context = actuator_context(slug.as_str(), &actuator.number);
    // Difesa in profondità: gli argomenti devono venire dal context del loro
    // attuatore. Ogni canale del dialplan generato entra in `Stasis()` dall'exten
    // `s` di quel context, anche il `;2` di una consultazione (che ci arriva con
    // il `Goto` dell'exten del numero); i canali entrati con un trasferimento
    // non hanno argomenti e non passano di qui (`Transfer` nel dispatcher).
    if channel_context.as_deref() != Some(err_context.as_str()) {
        tracing::warn!(
            tenant = slug.as_str(),
            actuator = %actuator.id.to_hex(),
            "attuatori: canale fuori dal context dell'attuatore; ramo d'errore"
        );
        leave_in_place(ari.as_ref(), channel, channel_context.as_deref()).await;
        return;
    }
    let flow = FlowRef {
        kind: FLOW_KIND.to_string(),
        id: actuator.id,
        number: actuator.number.clone(),
        name: actuator.name.clone(),
    };
    if !actuator.enabled {
        tracing::info!(
            tenant = slug.as_str(),
            actuator = %actuator.id.to_hex(),
            "attuatore spento: ramo d'errore"
        );
        to_err(ari.as_ref(), channel, &err_context).await;
        return;
    }
    // Il permesso resta fino all'uscita da questa funzione (anche su panic).
    let Some(_permit) = context
        .limiter
        .try_acquire(slug.as_str(), FlowKind::Actuator)
    else {
        reject(
            ari.as_ref(),
            &db,
            slug.as_str(),
            channel,
            flow,
            &err_context,
        )
        .await;
        return;
    };

    let total_s = actuator.limits.total_s;
    let safety = (u64::from(total_s) + u64::from(SAFETY_MARGIN_S)).to_string();
    if let Err(error) = ari.set_variable(channel, TIMEOUT_VAR, &safety).await {
        tracing::debug!(
            "attuatori: rete di sicurezza non scritta: {}",
            error.without_url()
        );
    }
    // Stato illeggibile: nessuno squillo (potrebbe aver già risposto); il
    // motore risponde comunque al primo audio.
    let answered = match ari.get_variable(channel, "CHANNEL(state)").await {
        Ok(state) => {
            let up = state.as_deref() == Some("Up");
            if !up && let Err(error) = ari.ring(channel).await {
                tracing::debug!("attuatori: squillo non inviato: {}", error.without_url());
            }
            up
        }
        Err(error) => {
            tracing::debug!(
                "attuatori: stato del canale non letto, nessuno squillo: {}",
                error.without_url()
            );
            false
        }
    };
    let predefined = predefined(ari.as_ref(), context, &db, &slug, channel, &actuator).await;

    let run_id = ObjectId::new();
    let _live = context.live().hold(run_id);
    let started = std::time::Instant::now();
    let document = FlowRun {
        id: run_id,
        flow: flow.clone(),
        call_id: channel.to_string(),
        caller_number: predefined.caller_number.clone(),
        dialed: predefined.dialed.clone(),
        started_at: DateTime::now(),
        ended_at: None,
        duration_ms: None,
        outcome: RunOutcome::Running,
        destination: None,
        error: None,
        steps: Vec::new(),
        fallback: false,
    };
    if let Err(error) = start_run(&db, &document).await {
        tracing::warn!(
            tenant = slug.as_str(),
            "attuatori: registro dell'esecuzione non scritto: {error}"
        );
    }

    let (end, steps) = match compile(&actuator.steps, Mode::Actuator) {
        // Ruling P4: nessuna chiamata esegue passi non validati.
        Err(_) => (
            RunEnd::Failed {
                code: StepErrorCode::InvalidFlow,
                path: String::new(),
            },
            Vec::new(),
        ),
        Ok(compiled) => {
            let call = AriCallPort {
                ari: ari.clone(),
                channel: channel.to_string(),
                inbox: inbox.clone(),
                db: db.clone(),
                slug: slug.as_str().to_string(),
                data_dir: context.data_dir().map(std::path::Path::to_path_buf),
            };
            let http = ServerHttp {
                shared: context.webhooks.clone(),
                tenant: slug.as_str().to_string(),
            };
            let secrets = VaultSecrets {
                vault: context.vault.clone(),
                db: db.clone(),
                slug: slug.as_str().to_string(),
            };
            let input = RunInput {
                flow: flow.clone(),
                compiled,
                total: Duration::from_secs(u64::from(total_s)),
                predefined,
                needs_answer: !answered,
            };
            run(input, &call, &http, &secrets).await
        }
    };

    let end = leave(ari.as_ref(), channel, &err_context, end).await;
    let step_count = steps.len();
    if let Err(error) = finish_run(&db, run_id, &end, steps, DateTime::now()).await {
        tracing::warn!(
            tenant = slug.as_str(),
            "attuatori: fine dell'esecuzione non scritta nel registro: {error}"
        );
    }
    log_end(
        slug.as_str(),
        &actuator,
        &end,
        started.elapsed(),
        step_count,
    );
}

/// Tenant attivo e attuatore degli argomenti `actuator,{slug},{id}`.
async fn admit(mongo: &MongoContext, args: &[String]) -> Option<(TenantSlug, Database, Actuator)> {
    let [kind, slug, id] = args else {
        return None;
    };
    if kind != ACTUATOR_ARG {
        return None;
    }
    let slug = TenantSlug::parse(slug).ok()?;
    let id = ObjectId::parse_str(id).ok()?;
    match yggdrasil_db::get_tenant(mongo, &slug).await {
        Ok(Some(tenant)) if tenant.status == TenantStatus::Active => {}
        Ok(_) => return None,
        Err(error) => {
            tracing::warn!("attuatori: tenant {} non letto: {error}", slug.as_str());
            return None;
        }
    }
    let db = mongo.tenant(&slug);
    match find_actuator(&db, &id).await {
        Ok(Some(actuator)) => Some((slug, db, actuator)),
        Ok(None) => None,
        Err(error) => {
            tracing::warn!("attuatori: attuatore non letto: {error}");
            None
        }
    }
}

/// Oltre il limite di concorrenza: documento `rejected` senza passi ed
/// `err` (spec §11, Ruling P8).
async fn reject(
    ari: &dyn ServicesAri,
    db: &Database,
    slug: &str,
    channel: &str,
    flow: FlowRef,
    err_context: &str,
) {
    let now = DateTime::now();
    let actuator_id = flow.id;
    let document = FlowRun {
        id: ObjectId::new(),
        flow,
        call_id: channel.to_string(),
        caller_number: read_var(ari, channel, "CALLERID(num)").await,
        dialed: read_var(ari, channel, "CALLERID(dnid)").await,
        started_at: now,
        ended_at: Some(now),
        duration_ms: Some(0),
        outcome: RunOutcome::Rejected,
        destination: None,
        error: None,
        steps: Vec::new(),
        fallback: false,
    };
    to_err(ari, channel, err_context).await;
    if let Err(error) = start_run(db, &document).await {
        tracing::warn!(
            tenant = slug,
            "attuatori: rifiuto non scritto nel registro: {error}"
        );
    }
    tracing::info!(
        tenant = slug,
        actuator = %actuator_id.to_hex(),
        outcome = "rejected",
        "attuatore: esecuzione rifiutata, limite di concorrenza"
    );
}

/// Il valore di una variabile (o funzione) del canale; vuoto se non c'è o se
/// ARI non risponde.
async fn read_var(ari: &dyn ServicesAri, channel: &str, name: &str) -> String {
    match ari.get_variable(channel, name).await {
        Ok(value) => value.unwrap_or_default(),
        Err(error) => {
            tracing::debug!(
                "attuatori: variabile di canale non letta: {}",
                error.without_url()
            );
            String::new()
        }
    }
}

/// Le variabili predefinite (§9.1, Ruling P7).
async fn predefined(
    ari: &dyn ServicesAri,
    context: &FlowsContext,
    db: &Database,
    slug: &TenantSlug,
    channel: &str,
    actuator: &Actuator,
) -> Predefined {
    let number = read_var(ari, channel, "CALLERID(num)").await;
    let provider_name = read_var(ari, channel, "CALLERID(name)").await;
    let dialed = read_var(ari, channel, "CALLERID(dnid)").await;
    let agent = read_var(ari, channel, "YGG_AGENT").await;
    let caller_name =
        match lookup_name_in(&context.mongo, slug.as_str(), &number, &provider_name, "").await {
            Some(name) => name,
            None => provider_name,
        };
    Predefined {
        caller_number: number,
        caller_name,
        caller_extension: agent,
        dialed,
        call_id: channel.to_string(),
        flow_kind: FLOW_KIND.to_string(),
        flow_name: actuator.name.clone(),
        flow_number: actuator.number.clone(),
        tenant_slug: slug.as_str().to_string(),
        now: Zoned::now().with_time_zone(tenant_zone(db, slug).await),
    }
}

/// Fuso del tenant; uno non valido o illeggibile vale [`DEFAULT_TIMEZONE`].
async fn tenant_zone(db: &Database, slug: &TenantSlug) -> TimeZone {
    let name = match get_settings(db).await {
        Ok(settings) => settings.timezone,
        Err(error) => {
            tracing::warn!(
                "attuatori: impostazioni del tenant {} non lette: {error}",
                slug.as_str()
            );
            DEFAULT_TIMEZONE.to_string()
        }
    };
    TimeZone::get(&name)
        .or_else(|_| TimeZone::get(DEFAULT_TIMEZONE))
        .unwrap_or(TimeZone::UTC)
}

/// Azzera la rete di sicurezza e manda il canale a `err` del suo context;
/// se il `continue` non riesce, lo chiude.
async fn to_err(ari: &dyn ServicesAri, channel: &str, err_context: &str) {
    reset_timeout(ari, channel).await;
    if let Err(error) = ari
        .continue_in_dialplan(channel, err_context, ERR_EXTEN, 1)
        .await
    {
        tracing::warn!(
            "attuatori: ramo d'errore non raggiunto ({}); canale chiuso",
            error.without_url()
        );
        hangup(ari, channel).await;
    }
}

/// Il canale va a `err` senza un attuatore noto: se il suo context
/// (`context`) è di un tenant e ha l'exten `err`, `continue` lì (con
/// l'azzeramento); altrimenti `continue` alla priorità dopo `Stasis()`
/// (context, exten e priorità vuoti), che con `YGG_FLOW_HANDLED` vuoto va a
/// `err`. In quel caso `TIMEOUT(absolute)` non si azzera: se il `continue`
/// finisse altrove, la scadenza di 3 s di `s` resta la rete di sicurezza.
pub(crate) async fn leave_in_place(ari: &dyn ServicesAri, channel: &str, context: Option<&str>) {
    if let Some(context) = context.filter(|context| context.starts_with("tenant-")) {
        let probe = format!("DIALPLAN_EXISTS({context},{ERR_EXTEN},1)");
        if read_var(ari, channel, &probe).await == "1" {
            to_err(ari, channel, context).await;
            return;
        }
    }
    if let Err(error) = ari.continue_in_dialplan(channel, "", "", 0).await {
        tracing::warn!(
            "attuatori: canale non rimesso nel dialplan ({}); chiuso",
            error.without_url()
        );
        hangup(ari, channel).await;
    }
}

/// [`leave_in_place`] con il context letto dal canale.
pub(crate) async fn leave_from_channel(ari: &dyn ServicesAri, channel: &str) {
    let context = ari.get_variable(channel, "CONTEXT").await.ok().flatten();
    leave_in_place(ari, channel, context.as_deref()).await;
}

async fn reset_timeout(ari: &dyn ServicesAri, channel: &str) {
    if let Err(error) = ari.set_variable(channel, TIMEOUT_VAR, "0").await {
        tracing::debug!(
            "attuatori: rete di sicurezza non azzerata: {}",
            error.without_url()
        );
    }
}

async fn hangup(ari: &dyn ServicesAri, channel: &str) {
    if let Err(error) = ari.hangup(channel).await {
        tracing::debug!("attuatori: riaggancio: {}", error.without_url());
    }
}

/// Rimette il canale dove l'esecuzione dice (§7.2). Un `goto` la cui
/// destinazione manca nel dialplan, o il cui `continue` Asterisk rifiuta,
/// finisce a `err` ed è registrato come `failed` con codice `call` sul
/// percorso del passo `goto`.
async fn leave(ari: &dyn ServicesAri, channel: &str, err_context: &str, end: RunEnd) -> RunEnd {
    match end {
        RunEnd::Completed | RunEnd::Hangup | RunEnd::CallerHangup => {
            hangup(ari, channel).await;
            end
        }
        RunEnd::Goto { destination, path } => {
            let exten = goto_exten(&destination);
            let probe = format!("DIALPLAN_EXISTS({err_context},{exten},1)");
            if read_var(ari, channel, &probe).await == "1" {
                if let Err(error) = ari.set_variable(channel, FLOW_HANDLED_VAR, "1").await {
                    tracing::debug!(
                        "attuatori: {FLOW_HANDLED_VAR} non scritta: {}",
                        error.without_url()
                    );
                }
                reset_timeout(ari, channel).await;
                match ari
                    .continue_in_dialplan(channel, err_context, &exten, 1)
                    .await
                {
                    Ok(()) => return RunEnd::Goto { destination, path },
                    Err(error) => tracing::warn!(
                        "attuatori: destinazione {exten} non raggiunta ({}); ramo d'errore",
                        error.without_url()
                    ),
                }
            } else {
                tracing::warn!(
                    "attuatori: destinazione {exten} assente dal dialplan di {err_context}; ramo d'errore"
                );
            }
            to_err(ari, channel, err_context).await;
            RunEnd::Failed {
                code: StepErrorCode::Call,
                path,
            }
        }
        RunEnd::Failed { .. } | RunEnd::TimedOut => {
            to_err(ari, channel, err_context).await;
            end
        }
    }
}

fn outcome_name(end: &RunEnd) -> &'static str {
    match end {
        RunEnd::Completed => "completed",
        RunEnd::Hangup => "hangup",
        RunEnd::Goto { .. } => "goto",
        RunEnd::CallerHangup => "caller_hangup",
        RunEnd::Failed { .. } => "failed",
        RunEnd::TimedOut => "timed_out",
    }
}

/// La riga `info` di fine esecuzione (§21): tenant, attuatore, esito,
/// durata, passi; per un errore codice e percorso. Mai numeri né valori.
fn log_end(slug: &str, actuator: &Actuator, end: &RunEnd, elapsed: Duration, steps: usize) {
    let duration_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
    let outcome = outcome_name(end);
    match end {
        RunEnd::Failed { code, path } => tracing::info!(
            tenant = slug,
            actuator = %actuator.id.to_hex(),
            outcome,
            duration_ms,
            steps,
            error_code = code.as_str(),
            step = %path,
            "attuatore: esecuzione finita"
        ),
        _ => tracing::info!(
            tenant = slug,
            actuator = %actuator.id.to_hex(),
            outcome,
            duration_ms,
            steps,
            "attuatore: esecuzione finita"
        ),
    }
}
