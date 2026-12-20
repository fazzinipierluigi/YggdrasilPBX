//! La sessione di un flusso, attuatore o instradamento dinamico (spec degli
//! attuatori §7.2, §11, §14, Ruling P4, P7, P8; spec del pezzo 3 §10, Ruling
//! P6):
//!
//! 1. argomenti `actuator,{slug},{id}` o `route,{slug},{id}`, tenant attivo,
//!    flusso esistente e canale nel context di quel flusso, letto dallo
//!    `StasisStart` (nessuna lettura ARI); altrimenti `err` del context del
//!    canale se è di un tenant e ce l'ha, o il `continue` alla priorità
//!    successiva di `Stasis()`, che con `YGG_FLOW_HANDLED` vuoto va a `err`.
//!    Se il canale è già caduto durante l'ammissione, la sessione esce senza
//!    toccarlo;
//! 2. flusso spento: `err`, nessun documento;
//! 3. permesso di concorrenza per tipo, tenuto fino alla fine della
//!    sessione; altrimenti documento `rejected` ed `err`;
//! 4. rete di sicurezza `TIMEOUT(absolute)` = `total_s` + 15, poi `ring` se
//!    lo `StasisStart` dice che il canale non ha risposto;
//! 5. variabili predefinite dal canale, documento `running`, motore;
//! 6. fine ([`leave`]): `hangup`, `continue` verso `g…` o verso `err`; per un
//!    instradamento anche la fine senza `goto` va a `err` (il ripiego), e
//!    ogni uscita da `err` è registrata con `fallback: true`; registro e riga
//!    `info`.

use super::ari_port::{AriCallPort, Inbox};
use super::http_port::{ServerHttp, VaultSecrets};
use super::script_port::{ServerScripts, TenantScripts};
use super::{FlowsContext, Sessions};
use crate::call_services::ServicesAri;
use crate::contacts::lookup::lookup_name_in;
use crate::scripts::db::audit::TenantDbAudit;
use crate::scripts::exec::ControlApprovals;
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
use yggdrasil_heimdall::ports::{ScriptFailure, ScriptOutcome, ScriptPort, ScriptRun};
use yggdrasil_heimdall::runs::{
    FlowKind, FlowRef, FlowRun, RunOutcome, ScriptErrorRecord, ScriptRecord, finish_run, start_run,
};
use yggdrasil_heimdall::vars::Predefined;
use yggdrasil_telephony::actuator::find_actuator;
use yggdrasil_telephony::config_gen_actuators::{
    ENTRY_TIMEOUT_S, ERR_EXTEN, FLOW_HANDLED_VAR, actuator_context,
};
use yggdrasil_telephony::config_gen_dynamic_routes::dynamic_route_context;
use yggdrasil_telephony::dynamic_route::find_dynamic_route;
use yggdrasil_telephony::settings::{DEFAULT_TIMEZONE, get_settings};
use yggdrasil_wire::destination::Destination;
use yggdrasil_wire::flow::Step;

const TIMEOUT_VAR: &str = "TIMEOUT(absolute)";

/// Porta degli script quando la sonda non ha confermato l'isolamento
/// (fail closed, spec degli script §10.6): ogni passo `script` fallisce
/// subito con `sandbox`, senza avviare processi. `ServerScripts` ricontrolla
/// lo stato a ogni passo.
struct UnavailableScripts;

impl ScriptPort for UnavailableScripts {
    fn run(
        &self,
        request: ScriptRun,
        _timeout: Duration,
    ) -> futures::future::BoxFuture<'_, Result<ScriptOutcome, ScriptFailure>> {
        Box::pin(async move {
            Err(ScriptFailure {
                code: StepErrorCode::Sandbox,
                record: ScriptRecord {
                    id: request.script_id,
                    name: String::new(),
                    revision: 0,
                    // Segnaposto: nessuno script letto, nessun linguaggio da riportare.
                    language: yggdrasil_wire::scripts::Language::Javascript,
                    sha: String::new(),
                    http: Vec::new(),
                    exec: Vec::new(),
                    logs: Vec::new(),
                    db: Vec::new(),
                    error: Some(ScriptErrorRecord {
                        kind: "sandbox".to_string(),
                        message: None,
                        line: None,
                    }),
                },
            })
        })
    }
}

/// Oltre questo tempo la lettura di tenant e flusso è vicina alla scadenza
/// di `s` ([`ENTRY_TIMEOUT_S`]): un `warn`.
const SLOW_ADMIT: Duration = Duration::from_secs(2);

/// Il canale entrato in `Stasis()`: id, argomenti e quello che ne dice lo
/// `StasisStart` (spec del pezzo 3, §10.1).
pub(crate) struct Entry {
    pub channel: String,
    pub args: Vec<String>,
    /// `channel.dialplan.context`: dove il canale esegue `Stasis()`.
    pub context: Option<String>,
    /// `channel.state` (`Up`, `Ring`, …).
    pub state: Option<String>,
}

/// Esegue la sessione del canale entrato con `entry`.
pub(crate) async fn run_session(
    ari: Arc<dyn ServicesAri>,
    context: FlowsContext,
    sessions: Sessions,
    sender: UnboundedSender<StasisEvent>,
    entry: Entry,
    inbox: Arc<Inbox>,
) {
    session(&ari, &context, &entry, &inbox).await;
    sessions.release(&sender);
}

/// Un flusso ammesso: i soli dati comuni ai due tipi (spec del pezzo 3,
/// §10.2).
struct Admitted {
    slug: TenantSlug,
    db: Database,
    flow: FlowRef,
    /// Il context atteso del canale: quello del flusso.
    context: String,
    enabled: bool,
    steps: Vec<Step>,
    mode: Mode,
    total_s: u32,
    kind: FlowKind,
    /// Il ripiego di un instradamento, copiato nel registro quando la
    /// chiamata esce da `err`; `None` per un attuatore.
    fallback: Option<Destination>,
}

async fn session(
    ari: &Arc<dyn ServicesAri>,
    context: &FlowsContext,
    entry: &Entry,
    inbox: &Arc<Inbox>,
) {
    let channel = entry.channel.as_str();
    let channel_context = entry.context.as_deref();
    let reading = std::time::Instant::now();
    let admitted = admit(&context.mongo, &entry.args).await;
    let elapsed = reading.elapsed();
    if elapsed > SLOW_ADMIT {
        tracing::warn!(
            elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
            "flussi: lettura lenta di tenant e flusso, vicina alla scadenza di {ENTRY_TIMEOUT_S} s del dialplan"
        );
    }
    // Il chiamante è già andato via (per esempio `T` è scattato dopo una
    // lettura lenta): il canale non è più in Stasis. Niente rete di
    // sicurezza, niente `continue`, niente riaggancio (taglierebbe l'audio
    // d'errore del dialplan) e nessun documento.
    if inbox.is_hung_up() {
        tracing::info!("flussi: canale chiuso durante l'ammissione; nessuna esecuzione");
        return;
    }
    let Some(admitted) = admitted else {
        // Il testo resta quello che la f5b cerca nel giornale.
        tracing::warn!(
            "flussi: argomenti non validi o attuatore inesistente o instradamento dinamico inesistente; ramo d'errore"
        );
        leave_in_place(ari.as_ref(), channel, channel_context).await;
        return;
    };
    let Admitted {
        slug,
        db,
        flow,
        context: err_context,
        enabled,
        steps,
        mode,
        total_s,
        kind,
        fallback,
    } = admitted;
    // Difesa in profondità: gli argomenti devono venire dal context del loro
    // flusso. Ogni canale del dialplan generato entra in `Stasis()` dall'exten
    // `s` di quel context, anche il `;2` di una consultazione (che ci arriva con
    // il `Goto` dell'exten del numero); i canali entrati con un trasferimento
    // non hanno argomenti e non passano di qui (`Transfer` nel dispatcher).
    // Uno `StasisStart` senza context non passa.
    if channel_context != Some(err_context.as_str()) {
        tracing::warn!(
            tenant = slug.as_str(),
            kind = %kind.as_str(),
            id = %flow.id.to_hex(),
            "flussi: canale fuori dal context dell'{}; ramo d'errore",
            kind_label(kind)
        );
        leave_in_place(ari.as_ref(), channel, channel_context).await;
        return;
    }
    if !enabled {
        tracing::info!(
            tenant = slug.as_str(),
            kind = %kind.as_str(),
            id = %flow.id.to_hex(),
            "flussi: flusso spento, ramo d'errore"
        );
        to_err(ari.as_ref(), channel, &err_context).await;
        return;
    }
    // Il permesso resta fino all'uscita da questa funzione (anche su panic).
    let Some(_permit) = context.limiter.try_acquire(slug.as_str(), kind) else {
        reject(
            ari.as_ref(),
            &db,
            slug.as_str(),
            channel,
            flow,
            &err_context,
            kind,
            fallback.as_ref(),
        )
        .await;
        return;
    };

    let safety = (u64::from(total_s) + u64::from(SAFETY_MARGIN_S)).to_string();
    if let Err(error) = ari.set_variable(channel, TIMEOUT_VAR, &safety).await {
        tracing::debug!(
            "flussi: rete di sicurezza non scritta: {}",
            error.without_url()
        );
    }
    // Stato ignoto: nessuno squillo (potrebbe aver già risposto); il motore
    // risponde comunque al primo audio.
    let answered = match entry.state.as_deref() {
        Some("Up") => true,
        Some(_) => {
            if let Err(error) = ari.ring(channel).await {
                tracing::debug!("flussi: squillo non inviato: {}", error.without_url());
            }
            false
        }
        None => {
            tracing::debug!("flussi: stato del canale ignoto, nessuno squillo");
            false
        }
    };
    let predefined = predefined(ari.as_ref(), context, &db, &slug, channel, &flow).await;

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
            "flussi: registro dell'esecuzione non scritto: {error}"
        );
    }

    let (end, records) = match compile(&steps, mode) {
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
                run_id,
                compiled,
                total: Duration::from_secs(u64::from(total_s)),
                predefined,
                needs_answer: !answered,
            };
            let scripts: Box<dyn ScriptPort> = if context.scripts().sandbox.status().available {
                Box::new(ServerScripts {
                    tenant: slug.as_str().to_string(),
                    scripts: context.scripts().clone(),
                    source: Arc::new(TenantScripts { db: db.clone() }),
                    secrets: Arc::new(VaultSecrets {
                        vault: context.vault.clone(),
                        db: db.clone(),
                        slug: slug.as_str().to_string(),
                    }),
                    webhooks: context.webhooks.clone(),
                    approvals: Arc::new(ControlApprovals {
                        control: context.mongo.control(),
                    }),
                    timezone: tenant_zone_name(&db, &slug).await,
                    audit: Arc::new(TenantDbAudit { db: db.clone() }),
                })
            } else {
                Box::new(UnavailableScripts)
            };
            run(input, &call, &http, &secrets, scripts.as_ref()).await
        }
    };

    let (end, fell_back) = leave(ari.as_ref(), channel, &err_context, kind, end).await;
    let step_count = records.len();
    let fallback = if fell_back { fallback.as_ref() } else { None };
    if let Err(error) = finish_run(&db, run_id, &end, records, DateTime::now(), fallback).await {
        tracing::warn!(
            tenant = slug.as_str(),
            "flussi: fine dell'esecuzione non scritta nel registro: {error}"
        );
    }
    log_end(
        slug.as_str(),
        &flow,
        kind,
        &end,
        fell_back,
        started.elapsed(),
        step_count,
    );
}

/// Tenant attivo e flusso degli argomenti `actuator,{slug},{id}` o
/// `route,{slug},{id}` (spec del pezzo 3, §10.2).
async fn admit(mongo: &MongoContext, args: &[String]) -> Option<Admitted> {
    let [arg, slug, id] = args else {
        return None;
    };
    let kind = FlowKind::from_stasis_arg(arg)?;
    let slug = TenantSlug::parse(slug).ok()?;
    let id = ObjectId::parse_str(id).ok()?;
    match yggdrasil_db::get_tenant(mongo, &slug).await {
        Ok(Some(tenant)) if tenant.status == TenantStatus::Active => {}
        Ok(_) => return None,
        Err(error) => {
            tracing::warn!("flussi: tenant {} non letto: {error}", slug.as_str());
            return None;
        }
    }
    let db = mongo.tenant(&slug);
    match kind {
        FlowKind::Actuator => {
            let actuator = match find_actuator(&db, &id).await {
                Ok(found) => found?,
                Err(error) => {
                    tracing::warn!("flussi: attuatore non letto: {error}");
                    return None;
                }
            };
            Some(Admitted {
                context: actuator_context(slug.as_str(), &actuator.number),
                flow: FlowRef {
                    kind: kind.as_str().to_string(),
                    id: actuator.id,
                    number: actuator.number,
                    name: actuator.name,
                },
                enabled: actuator.enabled,
                steps: actuator.steps,
                mode: Mode::Actuator,
                total_s: actuator.limits.total_s,
                kind,
                fallback: None,
                slug,
                db,
            })
        }
        FlowKind::DynamicRoute => {
            let route = match find_dynamic_route(&db, &id).await {
                Ok(found) => found?,
                Err(error) => {
                    tracing::warn!("flussi: instradamento dinamico non letto: {error}");
                    return None;
                }
            };
            Some(Admitted {
                context: dynamic_route_context(slug.as_str(), &route.name),
                // Spec del pezzo 3, §8.4: `flow.number` vuoto.
                flow: FlowRef {
                    kind: kind.as_str().to_string(),
                    id: route.id,
                    number: String::new(),
                    name: route.name,
                },
                enabled: route.enabled,
                steps: route.steps,
                mode: Mode::DynamicRoute,
                total_s: route.limits.total_s,
                kind,
                fallback: Some(route.fallback),
                slug,
                db,
            })
        }
    }
}

/// Oltre il limite di concorrenza: documento `rejected` senza passi ed
/// `err` (spec degli attuatori §11, Ruling P8); per un instradamento
/// `fallback: true` con il ripiego (spec del pezzo 3, §10.2-§10.3).
#[allow(clippy::too_many_arguments)]
async fn reject(
    ari: &dyn ServicesAri,
    db: &Database,
    slug: &str,
    channel: &str,
    flow: FlowRef,
    err_context: &str,
    kind: FlowKind,
    fallback: Option<&Destination>,
) {
    let now = DateTime::now();
    let flow_id = flow.id;
    let caller_number = read_var(ari, channel, "CALLERID(num)").await;
    let dialed = read_var(ari, channel, "CALLERID(dnid)").await;
    // Il ripiego conta solo se il canale arriva davvero a `err`.
    let fallback = if to_err(ari, channel, err_context).await {
        fallback
    } else {
        None
    };
    let document = FlowRun {
        id: ObjectId::new(),
        flow,
        call_id: channel.to_string(),
        caller_number,
        dialed,
        started_at: now,
        ended_at: Some(now),
        duration_ms: Some(0),
        outcome: RunOutcome::Rejected,
        destination: fallback.cloned(),
        error: None,
        steps: Vec::new(),
        fallback: fallback.is_some(),
    };
    if let Err(error) = start_run(db, &document).await {
        tracing::warn!(
            tenant = slug,
            "flussi: rifiuto non scritto nel registro: {error}"
        );
    }
    tracing::info!(
        tenant = slug,
        kind = %kind.as_str(),
        id = %flow_id.to_hex(),
        outcome = "rejected",
        fallback = fallback.is_some(),
        "flussi: esecuzione rifiutata, limite di concorrenza"
    );
}

/// Il valore di una variabile (o funzione) del canale; vuoto se non c'è o se
/// ARI non risponde.
async fn read_var(ari: &dyn ServicesAri, channel: &str, name: &str) -> String {
    match ari.get_variable(channel, name).await {
        Ok(value) => value.unwrap_or_default(),
        Err(error) => {
            tracing::debug!(
                "flussi: variabile di canale non letta: {}",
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
    flow: &FlowRef,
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
        flow_kind: flow.kind.clone(),
        flow_name: flow.name.clone(),
        flow_number: flow.number.clone(),
        tenant_slug: slug.as_str().to_string(),
        now: Zoned::now().with_time_zone(tenant_zone(db, slug).await),
    }
}

/// Fuso del tenant; uno non valido o illeggibile vale [`DEFAULT_TIMEZONE`].
async fn tenant_zone(db: &Database, slug: &TenantSlug) -> TimeZone {
    TimeZone::get(&tenant_zone_name(db, slug).await).unwrap_or(TimeZone::UTC)
}

/// Nome IANA del fuso del tenant se `TimeZone::get` lo accetta, altrimenti
/// [`DEFAULT_TIMEZONE`] (P18: `TZ` dei programmi `exec`).
async fn tenant_zone_name(db: &Database, slug: &TenantSlug) -> String {
    let name = match get_settings(db).await {
        Ok(settings) => settings.timezone,
        Err(error) => {
            tracing::warn!(
                "flussi: impostazioni del tenant {} non lette: {error}",
                slug.as_str()
            );
            DEFAULT_TIMEZONE.to_string()
        }
    };
    if TimeZone::get(&name).is_ok() {
        name
    } else {
        DEFAULT_TIMEZONE.to_string()
    }
}

/// Azzera la rete di sicurezza e manda il canale a `err` del suo context;
/// se il `continue` non riesce (per esempio il chiamante ha appena
/// riagganciato), lo chiude. Dice se il canale è arrivato a `err`.
async fn to_err(ari: &dyn ServicesAri, channel: &str, err_context: &str) -> bool {
    reset_timeout(ari, channel).await;
    match ari
        .continue_in_dialplan(channel, err_context, ERR_EXTEN, 1)
        .await
    {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(
                "flussi: ramo d'errore non raggiunto ({}); canale chiuso",
                error.without_url()
            );
            hangup(ari, channel).await;
            false
        }
    }
}

/// Il canale va a `err` senza un flusso noto: se il suo context
/// (`context`) è di un tenant e ha l'exten `err`, `continue` lì (con
/// l'azzeramento); altrimenti `continue` alla priorità dopo `Stasis()`
/// (context, exten e priorità vuoti), che con `YGG_FLOW_HANDLED` vuoto va a
/// `err`. In quel caso `TIMEOUT(absolute)` non si azzera: se il `continue`
/// finisse altrove, la scadenza di 3 s di `s` resta la rete di sicurezza.
///
/// Dice se il canale è arrivato con certezza a `err` (il primo caso, col
/// `continue` riuscito).
pub(crate) async fn leave_in_place(
    ari: &dyn ServicesAri,
    channel: &str,
    context: Option<&str>,
) -> bool {
    if let Some(context) = context.filter(|context| context.starts_with("tenant-")) {
        let probe = format!("DIALPLAN_EXISTS({context},{ERR_EXTEN},1)");
        if read_var(ari, channel, &probe).await == "1" {
            return to_err(ari, channel, context).await;
        }
    }
    if let Err(error) = ari.continue_in_dialplan(channel, "", "", 0).await {
        tracing::warn!(
            "flussi: canale non rimesso nel dialplan ({}); chiuso",
            error.without_url()
        );
        hangup(ari, channel).await;
    }
    false
}

/// [`leave_in_place`] con il context letto dal canale.
pub(crate) async fn leave_from_channel(ari: &dyn ServicesAri, channel: &str) {
    let context = ari.get_variable(channel, "CONTEXT").await.ok().flatten();
    leave_in_place(ari, channel, context.as_deref()).await;
}

async fn reset_timeout(ari: &dyn ServicesAri, channel: &str) {
    if let Err(error) = ari.set_variable(channel, TIMEOUT_VAR, "0").await {
        tracing::debug!(
            "flussi: rete di sicurezza non azzerata: {}",
            error.without_url()
        );
    }
}

async fn hangup(ari: &dyn ServicesAri, channel: &str) {
    if let Err(error) = ari.hangup(channel).await {
        tracing::debug!("flussi: riaggancio: {}", error.without_url());
    }
}

/// Rimette il canale dove l'esecuzione dice (spec degli attuatori §7.2,
/// spec del pezzo 3 §10.2, Ruling P6) e dice se la chiamata è uscita dal
/// ripiego. Un `goto` la cui destinazione manca nel dialplan, o il cui
/// `continue` Asterisk rifiuta, finisce a `err` ed è registrato come
/// `failed` con codice `call` sul percorso del passo `goto`. Per un
/// instradamento `err` è il ripiego: ci va anche la fine senza `goto`, e
/// ogni uscita da lì è `fallback`, purché il `continue` verso `err` riesca.
async fn leave(
    ari: &dyn ServicesAri,
    channel: &str,
    err_context: &str,
    kind: FlowKind,
    end: RunEnd,
) -> (RunEnd, bool) {
    let route = kind == FlowKind::DynamicRoute;
    match end {
        RunEnd::Completed if route => {
            let reached = to_err(ari, channel, err_context).await;
            (end, reached)
        }
        RunEnd::Completed | RunEnd::Hangup | RunEnd::CallerHangup => {
            hangup(ari, channel).await;
            (end, false)
        }
        RunEnd::Goto { destination, path } => {
            let exten = goto_exten(&destination);
            let probe = format!("DIALPLAN_EXISTS({err_context},{exten},1)");
            if read_var(ari, channel, &probe).await == "1" {
                if let Err(error) = ari.set_variable(channel, FLOW_HANDLED_VAR, "1").await {
                    tracing::debug!(
                        "flussi: {FLOW_HANDLED_VAR} non scritta: {}",
                        error.without_url()
                    );
                }
                reset_timeout(ari, channel).await;
                match ari
                    .continue_in_dialplan(channel, err_context, &exten, 1)
                    .await
                {
                    Ok(()) => return (RunEnd::Goto { destination, path }, false),
                    Err(error) => tracing::warn!(
                        "flussi: destinazione {exten} non raggiunta ({}); ramo d'errore",
                        error.without_url()
                    ),
                }
            } else {
                tracing::warn!(
                    "flussi: destinazione {exten} assente dal dialplan di {err_context}; ramo d'errore"
                );
            }
            let reached = to_err(ari, channel, err_context).await;
            (
                RunEnd::Failed {
                    code: StepErrorCode::Call,
                    path,
                },
                route && reached,
            )
        }
        RunEnd::Failed { .. } | RunEnd::TimedOut => {
            let reached = to_err(ari, channel, err_context).await;
            (end, route && reached)
        }
    }
}

/// Il tipo di flusso nei messaggi del log.
fn kind_label(kind: FlowKind) -> &'static str {
    match kind {
        FlowKind::Actuator => "attuatore",
        FlowKind::DynamicRoute => "instradamento dinamico",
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

/// La riga `info` di fine esecuzione (spec degli attuatori §21, spec del
/// pezzo 3 §19): tenant, tipo, id, esito, `fallback`, durata, passi; per un
/// errore codice e percorso. Mai numeri né valori.
fn log_end(
    slug: &str,
    flow: &FlowRef,
    kind: FlowKind,
    end: &RunEnd,
    fallback: bool,
    elapsed: Duration,
    steps: usize,
) {
    let duration_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
    let outcome = outcome_name(end);
    match end {
        RunEnd::Failed { code, path } => tracing::info!(
            tenant = slug,
            kind = %kind.as_str(),
            id = %flow.id.to_hex(),
            outcome,
            fallback,
            duration_ms,
            steps,
            error_code = code.as_str(),
            step = %path,
            "flussi: esecuzione finita"
        ),
        _ => tracing::info!(
            tenant = slug,
            kind = %kind.as_str(),
            id = %flow.id.to_hex(),
            outcome,
            fallback,
            duration_ms,
            steps,
            "flussi: esecuzione finita"
        ),
    }
}
