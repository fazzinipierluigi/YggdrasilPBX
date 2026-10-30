//! Scrittore del registro chiamate: collega il collettore
//! ([`Collector`]) all'archivio MongoDB del tenant.
//!
//! [`run_cdr`] legge gli eventi ARI, li passa al collettore e manda le
//! chiamate concluse a un task scrittore (canale da 1024) che le trasforma in
//! record ([`to_record`]) e le salva nel database del tenant. Non restituisce
//! mai errori e non va in panico: un errore di scrittura è un `error!` senza
//! numeri né nomi (solo slug e `linkedid`) e il record si perde.
//!
//! Allo spegnimento il collettore chiude le chiamate aperte come
//! interrotte e lo scrittore svuota la coda entro [`DRAIN_TIMEOUT`].

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use mongodb::bson::DateTime;
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tracing::{debug, error};
use yggdrasil_ari::{CallEvent, tenant_of};
use yggdrasil_db::{MongoContext, TenantSlug, list_tenant_slugs};
use yggdrasil_telephony::cdr::number::{NormalizedNumber, normalize};
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, Party, PartyKind, Step};
use yggdrasil_telephony::cdr::store::insert_record;
use yggdrasil_telephony::extension::list_extensions;
use yggdrasil_telephony::settings::get_settings;

use super::collector::{Collector, CompletedCall, RawStep};

/// Capienza della coda fra collettore e scrittore.
const WRITER_QUEUE: usize = 1024;
/// Tempo massimo per svuotare la coda allo spegnimento.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// Esegue collettore e scrittore finché `shutdown` non si completa o il
/// canale degli eventi si chiude; poi chiude le chiamate aperte e svuota la
/// coda di scrittura.
pub async fn run_cdr(
    mongo: Arc<MongoContext>,
    mut events: UnboundedReceiver<CallEvent>,
    shutdown: impl Future<Output = ()>,
) {
    let (calls_tx, calls_rx) = mpsc::channel::<CompletedCall>(WRITER_QUEUE);
    let mut writer = tokio::spawn(write_calls(mongo, calls_rx));
    let mut collector = Collector::new();
    tokio::pin!(shutdown);

    let mut writer_alive = true;
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            received = events.recv() => {
                let Some(event) = received else { break };
                for call in collector.apply(event) {
                    if calls_tx.send(call).await.is_err() {
                        writer_alive = false;
                    }
                }
                if !writer_alive {
                    break;
                }
            }
        }
    }

    // Eventi già in coda quando arriva lo spegnimento.
    while let Ok(event) = events.try_recv() {
        for call in collector.apply(event) {
            let _ = calls_tx.send(call).await;
        }
    }
    for call in collector.shutdown() {
        let _ = calls_tx.send(call).await;
    }
    drop(calls_tx);

    if tokio::time::timeout(DRAIN_TIMEOUT, &mut writer)
        .await
        .is_err()
    {
        error!("registro chiamate: coda di scrittura non svuotata in tempo, record persi");
        writer.abort();
    }
}

/// Task scrittore: un record alla volta, finché il canale non si chiude.
async fn write_calls(mongo: Arc<MongoContext>, mut calls: mpsc::Receiver<CompletedCall>) {
    while let Some(call) = calls.recv().await {
        let linkedid = call.linkedid.clone();
        let slugs = match list_tenant_slugs(&mongo).await {
            Ok(slugs) => slugs,
            Err(_) => {
                error!(
                    linkedid,
                    "registro chiamate: elenco dei tenant non letto, record perso"
                );
                continue;
            }
        };
        let Some((slug, record)) = to_record(&mongo, &slugs, call).await else {
            continue;
        };
        if insert_record(&mongo.tenant(&slug), &record).await.is_err() {
            error!(
                tenant = slug.as_str(),
                linkedid, "registro chiamate: scrittura del record fallita, record perso"
            );
        }
    }
}

/// Trasforma una chiamata conclusa nel record da salvare. `None` se la
/// chiamata non è di un tenant noto o se il database del tenant non si legge
/// (errore registrato senza dati personali).
pub async fn to_record(
    mongo: &MongoContext,
    slugs: &[String],
    call: CompletedCall,
) -> Option<(TenantSlug, CdrRecord)> {
    let Some(slug_text) = call
        .channels
        .iter()
        .find_map(|channel| tenant_of(&channel.name, slugs))
    else {
        debug!(linkedid = call.linkedid, "chiamata senza tenant: scartata");
        return None;
    };
    let slug = TenantSlug::parse(&slug_text).ok()?;
    let db = mongo.tenant(&slug);
    let (extensions, settings) = match tokio::try_join!(list_extensions(&db), get_settings(&db)) {
        Ok(read) => read,
        Err(_) => {
            error!(
                tenant = slug.as_str(),
                linkedid = call.linkedid,
                "registro chiamate: interni o impostazioni non letti, record perso"
            );
            return None;
        }
    };
    let names: std::collections::HashMap<&str, &str> = extensions
        .iter()
        .map(|e| (e.number.as_str(), e.display_name.as_str()))
        .collect();
    let country = settings.default_country.as_str();

    let non_empty = |text: &str| (!text.is_empty()).then(|| text.to_string());
    let external = |number: &str, name: &str| {
        let normalized = normalize(number, country);
        party_external(normalized, non_empty(name))
    };
    let extension = |number: &str| Party {
        kind: PartyKind::Extension,
        number: number.to_string(),
        name: names.get(number).map(|name| name.to_string()),
        e164: None,
        country: None,
    };
    let tenant_number = |number: &str, name: &str| Party {
        kind: PartyKind::TenantNumber,
        number: number.to_string(),
        name: non_empty(name),
        e164: None,
        country: None,
    };

    let (caller, callee) = match call.direction {
        Direction::Inbound => (
            external(&call.caller_number, &call.caller_name),
            tenant_number(&call.callee_number, &call.callee_name),
        ),
        Direction::Outbound => (
            extension(&call.caller_number),
            external(&call.callee_number, &call.callee_name),
        ),
        Direction::Internal => (
            extension(&call.caller_number),
            if names.contains_key(call.callee_number.as_str()) {
                extension(&call.callee_number)
            } else {
                tenant_number(&call.callee_number, &call.callee_name)
            },
        ),
    };

    let steps: Vec<Step> = call
        .steps
        .iter()
        .map(|step| to_step(step, call.started_ms, &names))
        .collect();

    let mut search_numbers = Vec::new();
    for party in [&caller, &callee] {
        if party.kind == PartyKind::External {
            push_unique(&mut search_numbers, &party.number);
            if let Some(e164) = &party.e164 {
                push_unique(&mut search_numbers, e164);
            }
        }
    }
    let mut search_extensions = Vec::new();
    for party in [&caller, &callee] {
        if party.kind == PartyKind::Extension {
            push_unique(&mut search_extensions, &party.number);
        }
    }
    if let Some(answered_by) = &call.answered_by {
        push_unique(&mut search_extensions, answered_by);
    }
    for step in &steps {
        if step.subject_kind == PartyKind::Extension {
            push_unique(&mut search_extensions, &step.subject);
        }
        if let Some(from) = &step.from {
            push_unique(&mut search_extensions, from);
        }
    }

    let record = CdrRecord {
        id: call.linkedid,
        started_at: DateTime::from_millis(call.started_ms),
        answered_at: call.answered_ms.map(DateTime::from_millis),
        ended_at: DateTime::from_millis(call.ended_ms),
        total_ms: (call.ended_ms - call.started_ms).max(0),
        talk_ms: call
            .answered_ms
            .map_or(0, |answered| (call.ended_ms - answered).max(0)),
        direction: call.direction,
        caller,
        callee,
        outcome: call.outcome,
        answered_by: call.answered_by,
        incomplete: call.incomplete,
        steps,
        search_numbers,
        search_extensions,
    };
    Some((slug, record))
}

fn party_external(number: NormalizedNumber, name: Option<String>) -> Party {
    Party {
        kind: PartyKind::External,
        number: number.raw,
        name,
        e164: number.e164,
        country: number.country,
    }
}

fn push_unique(list: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !list.iter().any(|existing| existing == value) {
        list.push(value.to_string());
    }
}

/// Un soggetto è un numero se ha solo cifre (con un `+` iniziale ammesso).
fn is_numeric(subject: &str) -> bool {
    let digits = subject.strip_prefix('+').unwrap_or(subject);
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

/// Passaggio del record. Per i `transfer` la stima `subject_external` del
/// collettore si corregge con gli interni del tenant: un interno non è
/// esterno, ogni altro numero sì.
fn to_step(step: &RawStep, started_ms: i64, names: &std::collections::HashMap<&str, &str>) -> Step {
    let is_extension = names.contains_key(step.subject.as_str());
    let external = if step.kind == "transfer" {
        !is_extension && is_numeric(&step.subject)
    } else {
        step.subject_external
    };
    let subject_kind = if external {
        PartyKind::External
    } else if is_extension {
        PartyKind::Extension
    } else {
        PartyKind::TenantNumber
    };
    Step {
        offset_ms: step.at_ms - started_ms,
        kind: step.kind.clone(),
        subject: step.subject.clone(),
        subject_kind,
        outcome: step.outcome.clone(),
        duration_ms: step.duration_ms,
        detail: step.detail.clone(),
        from: step.from.clone(),
    }
}
