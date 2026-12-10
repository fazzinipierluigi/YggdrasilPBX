//! Risoluzione di un segnale dell'inseguitore nell'evento del tenant, con le
//! due viste dei dati. La chiamata passa da [`to_record`] (la stessa del
//! registro chiamate) e da [`censor`] (la stessa dello storico) con
//! `numbers_visible` vero e falso: campi e mascheramenti sono quelli dello
//! storico per costruzione. Passo e parte in attesa vengono dalla stessa
//! vista censurata.
//!
//! I log hanno solo slug e `linkedid`.

use serde_json::Value;
use tracing::error;
use yggdrasil_ari::endpoint_identifier;
use yggdrasil_db::MongoContext;
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, PartyKind};
use yggdrasil_telephony::extension::list_extensions;
use yggdrasil_telephony::settings::get_settings;

use super::bus::{SnapshotChange, TenantEvent};
use super::calls::{CallSignal, SignalKind, is_party_number};
use super::model::{CallEventData, CallEventView};
use crate::api_v1::cdr::{PartyView, StepView};
use crate::cdr::writer::to_record;
use crate::services::cdr::censor;

/// Evento risolto di una chiamata.
#[derive(Debug, Clone)]
pub struct ResolvedCall {
    /// Slug del tenant.
    pub tenant: String,
    /// `linkedid`.
    pub call_id: String,
    /// Segnale `Ended`: la chiamata esce dall'istantanea.
    pub ended: bool,
    pub event: TenantEvent,
    /// `data.call` con i numeri, per l'istantanea.
    pub open_full: Value,
    /// `data.call` mascherato, per l'istantanea.
    pub open_masked: Value,
}

/// Tipo del catalogo di un segnale.
fn type_name(kind: &SignalKind) -> &'static str {
    match kind {
        SignalKind::Started => "call.started",
        SignalKind::Ringing { .. } => "call.ringing",
        SignalKind::Answered => "call.answered",
        SignalKind::Held { .. } => "call.held",
        SignalKind::Resumed { .. } => "call.resumed",
        SignalKind::Transferred { .. } => "call.transferred",
        SignalKind::Ended => "call.ended",
    }
}

fn rfc3339(date: mongodb::bson::DateTime) -> String {
    date.try_to_rfc3339_string().unwrap_or_default()
}

/// Dati dell'evento da una vista censurata del record. `extension` è la
/// parte interna in attesa (`Held`/`Resumed` sul canale di un interno).
fn data(
    record: CdrRecord,
    kind: &SignalKind,
    ended: bool,
    extension: Option<&PartyView>,
) -> CallEventData {
    let step = match kind {
        SignalKind::Ringing { step } | SignalKind::Transferred { step, .. } => {
            record.steps.get(*step).cloned().map(StepView::from)
        }
        _ => None,
    };
    let transfer = match kind {
        SignalKind::Transferred { attended, .. } => {
            Some(if *attended { "attended" } else { "blind" }.to_string())
        }
        _ => None,
    };
    let caller = PartyView::from(record.caller);
    let callee = PartyView::from(record.callee);
    let party = match kind {
        SignalKind::Held { .. } | SignalKind::Resumed { .. } => Some(match extension {
            Some(extension) => extension.clone(),
            None => match record.direction {
                Direction::Inbound => caller.clone(),
                Direction::Outbound => callee.clone(),
                // Nessun lato esterno per direzione: quello che non è un
                // interno, altrimenti il chiamato.
                Direction::Internal => {
                    if caller.kind != PartyKind::Extension && callee.kind == PartyKind::Extension {
                        caller.clone()
                    } else {
                        callee.clone()
                    }
                }
            },
        }),
        _ => None,
    };
    let call = CallEventView {
        id: record.id,
        direction: record.direction,
        started_at: rfc3339(record.started_at),
        answered_at: record.answered_at.map(rfc3339),
        caller,
        callee,
        answered_by: record.answered_by,
        ended_at: ended.then(|| rfc3339(record.ended_at)),
        total_ms: ended.then_some(record.total_ms),
        talk_ms: ended.then_some(record.talk_ms),
        outcome: ended.then_some(record.outcome),
        incomplete: ended.then_some(record.incomplete),
    };
    CallEventData {
        call,
        step,
        transfer,
        party,
    }
}

/// Dati in JSON. Con stringhe, numeri e `Option` non fallisce; se
/// succedesse l'evento si perde con un `error!` (solo slug e `linkedid`)
/// invece di uscire con dati vuoti.
fn json_value(value: &impl serde::Serialize, tenant: &str, linkedid: &str) -> Option<Value> {
    match serde_json::to_value(value) {
        Ok(value) => Some(value),
        Err(_) => {
            error!(
                tenant,
                linkedid, "eventi delle chiamate: dati non serializzati, evento perso"
            );
            None
        }
    }
}

/// Risolve un segnale nell'evento del suo tenant. `None` se la chiamata non
/// è di un tenant noto o se il database del tenant non si legge (errore nel
/// log con slug e `linkedid`).
pub async fn resolve(
    mongo: &MongoContext,
    slugs: &[String],
    signal: CallSignal,
) -> Option<ResolvedCall> {
    let CallSignal { kind, at_ms, call } = signal;
    let linkedid = call.linkedid.clone();
    let ended = kind == SignalKind::Ended;
    let (slug, record) = to_record(mongo, slugs, call).await?;
    let db = mongo.tenant(&slug);
    let Ok(settings) = get_settings(&db).await else {
        error!(
            tenant = slug.as_str(),
            linkedid, "eventi delle chiamate: impostazioni del tenant non lette, evento perso"
        );
        return None;
    };

    // Parte interna in attesa: l'endpoint del canale è un interno del
    // tenant.
    let mut extension = None;
    // Il marcatore del server porta il solo numero: lo slug è quello del
    // record.
    if let SignalKind::Held { endpoint } | SignalKind::Resumed { endpoint } = &kind
        && let Some(number) = endpoint_identifier(endpoint, slug.as_str())
            .or_else(|| is_party_number(endpoint).then_some(endpoint.as_str()))
    {
        let Ok(extensions) = list_extensions(&db).await else {
            error!(
                tenant = slug.as_str(),
                linkedid, "eventi delle chiamate: interni del tenant non letti, evento perso"
            );
            return None;
        };
        extension = extensions
            .into_iter()
            .find(|e| e.number == number)
            .map(|e| PartyView {
                kind: PartyKind::Extension,
                number: e.number,
                name: Some(e.display_name),
                e164: None,
                country: None,
                contact: None,
            });
    }

    let full = data(
        censor(record.clone(), &settings, true),
        &kind,
        ended,
        extension.as_ref(),
    );
    let masked = data(
        censor(record, &settings, false),
        &kind,
        ended,
        extension.as_ref(),
    );
    let tenant = slug.as_str().to_string();
    let open_full = json_value(&full.call, &tenant, &linkedid)?;
    let open_masked = json_value(&masked.call, &tenant, &linkedid)?;
    let event_full = json_value(&full, &tenant, &linkedid)?;
    let event_masked = json_value(&masked, &tenant, &linkedid)?;
    let call_id = full.call.id.clone();
    let snapshot = if ended {
        SnapshotChange::EndCall {
            id: call_id.clone(),
        }
    } else {
        SnapshotChange::OpenCall {
            id: call_id.clone(),
            full: open_full.clone(),
            masked: open_masked.clone(),
        }
    };
    Some(ResolvedCall {
        tenant: tenant.clone(),
        call_id,
        ended,
        event: TenantEvent {
            tenant,
            kind: type_name(&kind),
            at_ms,
            full: event_full,
            masked: event_masked,
            snapshot,
        },
        open_full,
        open_masked,
    })
}
