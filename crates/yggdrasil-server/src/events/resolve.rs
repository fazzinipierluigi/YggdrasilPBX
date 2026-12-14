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
use yggdrasil_ari::{device_of, endpoint_identifier};
use yggdrasil_db::MongoContext;
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, PartyKind, Step};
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
    let transferred_out = transferred_out(&record.steps);
    let transferred_in = transferred_in(&record.steps);
    let call = CallEventView {
        id: record.id,
        direction: record.direction,
        started_at: rfc3339(record.started_at),
        answered_at: record.answered_at.map(rfc3339),
        caller,
        callee,
        answered_by: record.answered_by,
        transferred_out,
        transferred_in,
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

/// Esito di un trasferimento riuscito: quello di Asterisk nei
/// `BridgeBlindTransfer`/`BridgeAttendedTransfer` e quello che il collettore
/// scrive per il marcatore `api_transfer`.
const TRANSFER_SUCCESS: &str = "Success";

/// Passo `transfer` riuscito: un trasferimento con esito `Fail`, `Invalid`,
/// `Not Permitted` (o senza esito) non cambia le parti della chiamata.
fn successful_transfer(step: &Step) -> bool {
    step.kind == "transfer" && step.outcome.as_deref() == Some(TRANSFER_SUCCESS)
}

/// Interni che hanno lasciato la chiamata trasferendola (`from` di un passo
/// `transfer` riuscito, cieco o con consultazione, dal telefono o dall'API),
/// nell'ordine dei passi. Un passo `transfer` o `ring` successivo con l'interno come
/// soggetto ce lo riporta (la chiamata gli torna indietro). Un `from` che non
/// è un numero (mascherato nella vista censurata) non conta.
fn transferred_out(steps: &[Step]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for step in steps {
        let transfer = successful_transfer(step);
        if !transfer && step.kind != "ring" {
            continue;
        }
        if step.subject_kind == PartyKind::Extension {
            out.retain(|number| *number != step.subject);
        }
        if transfer
            && let Some(from) = &step.from
            && is_party_number(from)
            && !out.contains(from)
        {
            out.push(from.clone());
        }
    }
    out
}

/// Interni che hanno ricevuto la chiamata da un trasferimento: il soggetto
/// interno di un passo `transfer` riuscito entra (una coda, un gruppo o un numero
/// esterno no), e ne esce se la trasferisce a sua volta (`from` di un passo
/// `transfer` riuscito successivo).
fn transferred_in(steps: &[Step]) -> Vec<String> {
    let mut joined: Vec<String> = Vec::new();
    for step in steps.iter().filter(|step| successful_transfer(step)) {
        if let Some(from) = &step.from {
            joined.retain(|number| number != from);
        }
        if step.subject_kind == PartyKind::Extension && !joined.contains(&step.subject) {
            joined.push(step.subject.clone());
        }
    }
    joined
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

/// Numero dell'interno della parte di un `Held`/`Resumed`: l'endpoint del
/// canale (`acme-166` o il browser `acme-166.web` → `166`) se è del tenant,
/// altrimenti il numero del marcatore del server.
fn held_number<'a>(endpoint: &'a str, slug: &str) -> Option<&'a str> {
    endpoint_identifier(endpoint, slug)
        .map(|identifier| device_of(identifier).0)
        .or_else(|| is_party_number(endpoint).then_some(endpoint))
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
        && let Some(number) = held_number(endpoint, slug.as_str())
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Un passo; i `transfer` riusciti come li scrive il collettore.
    fn step(kind: &str, subject: &str, from: Option<&str>) -> Step {
        Step {
            offset_ms: 0,
            kind: kind.to_string(),
            subject: subject.to_string(),
            subject_kind: PartyKind::Extension,
            outcome: (kind == "transfer").then(|| "Success".to_string()),
            duration_ms: None,
            detail: None,
            from: from.map(str::to_string),
            name: None,
        }
    }

    /// La parte in attesa dal browser è l'interno, come dal telefono.
    #[test]
    fn held_party_browser_number() {
        assert_eq!(held_number("acme-166", "acme"), Some("166"));
        assert_eq!(held_number("acme-166.web", "acme"), Some("166"));
        assert_eq!(held_number("166", "acme"), Some("166"));
        assert_eq!(held_number("beta-166.web", "acme"), None);
    }

    #[test]
    fn transferer_leaves_until_the_call_comes_back() {
        assert!(transferred_out(&[step("ring", "213", None)]).is_empty());
        // 212 trasferisce a 214: esce.
        let blind = [
            step("ring", "213", None),
            step("transfer", "214", Some("212")),
            step("ring", "214", None),
        ];
        assert_eq!(transferred_out(&blind), ["212"]);
        // 213 la ritrasferisce a 212: 212 torna, 213 esce.
        let back = [blind.to_vec(), vec![step("transfer", "212", Some("213"))]].concat();
        assert_eq!(transferred_out(&back), ["213"]);
        // Uno squillo verso chi era uscito lo riporta; gli altri passi no.
        let rung = [
            blind.to_vec(),
            vec![
                step("screened", "212", None),
                step("recording", "212", None),
            ],
        ]
        .concat();
        assert_eq!(transferred_out(&rung), ["212"]);
        let rung = [blind.to_vec(), vec![step("ring", "212", None)]].concat();
        assert!(transferred_out(&rung).is_empty());
        // `from` mascherato o assente (record precedenti): nessuno esce.
        assert!(transferred_out(&[step("transfer", "214", Some("21•"))]).is_empty());
        assert!(transferred_out(&[step("transfer", "214", None)]).is_empty());
    }

    /// Un trasferimento non riuscito (esito `Fail`, `Invalid`,
    /// `Not Permitted` di Asterisk, o assente) non cambia le parti: chi
    /// trasferisce resta, la destinazione non entra.
    #[test]
    fn failed_transfer_changes_no_party() {
        for outcome in [Some("Fail"), Some("Invalid"), Some("Not Permitted"), None] {
            let mut failed = step("transfer", "214", Some("212"));
            failed.outcome = outcome.map(str::to_string);
            let steps = [step("ring", "213", None), failed];
            assert!(transferred_out(&steps).is_empty(), "{outcome:?}");
            assert!(transferred_in(&steps).is_empty(), "{outcome:?}");
            // Uno fallito dopo uno riuscito non annulla il primo.
            let mut later = step("transfer", "212", Some("214"));
            later.outcome = outcome.map(str::to_string);
            let steps = [step("transfer", "214", Some("212")), later];
            assert_eq!(transferred_out(&steps), ["212"], "{outcome:?}");
            assert_eq!(transferred_in(&steps), ["214"], "{outcome:?}");
        }
    }

    #[test]
    fn transfer_destination_joins_until_it_transfers() {
        assert!(transferred_in(&[step("ring", "213", None)]).is_empty());
        let blind = [
            step("ring", "213", None),
            step("transfer", "214", Some("212")),
            step("ring", "214", None),
        ];
        assert_eq!(transferred_in(&blind), ["214"]);
        // 214 la passa a 215: entra 215, 214 esce.
        let again = [blind.to_vec(), vec![step("transfer", "215", Some("214"))]].concat();
        assert_eq!(transferred_in(&again), ["215"]);
        assert_eq!(transferred_out(&again), ["212", "214"]);
        // Una destinazione che non è un interno (coda, numero esterno) no.
        let mut queue = step("transfer", "600", Some("212"));
        queue.subject_kind = PartyKind::TenantNumber;
        assert!(transferred_in(&[queue]).is_empty());
        let mut external = step("transfer", "0612345678", Some("212"));
        external.subject_kind = PartyKind::External;
        assert!(transferred_in(&[external]).is_empty());
    }
}
