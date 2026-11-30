//! Esportazione CSV del registro chiamate (Fase 2, pezzo 6, spec
//! `2026-11-30-phase2-recordings-design.md`, §8): campi, intestazione e
//! righe. Funzioni pure: il filtro, la censura e il flusso stanno nel
//! servizio del server.
//!
//! Formato: UTF-8 con BOM, separatore `;`, fine riga CRLF, virgolette
//! secondo RFC 4180 solo dove servono. Un campo che inizia con `=`, `+`, `-`,
//! `@`, tabulazione o ritorno a capo riceve un apostrofo davanti, così
//! un foglio di calcolo non lo esegue come formula.

use super::record::{CdrRecord, PartyKind, Step};
use jiff::tz::TimeZone;
use mongodb::bson::DateTime;

/// Separatore dei campi: così Excel in italiano apre il file con un doppio
/// clic.
const SEPARATOR: char = ';';
const LINE_END: &str = "\r\n";
const BOM: char = '\u{feff}';
const ARROW: &str = " → ";

/// Intestazioni delle colonne, nell'ordine di [`csv_row`].
const COLUMNS: [&str; 13] = [
    "Data e ora",
    "Chiamante",
    "Nome chiamante",
    "Chiamato",
    "Nome chiamato",
    "Direzione",
    "Esito",
    "Durata (s)",
    "Attesa (s)",
    "Trunk",
    "Interno",
    "Percorso",
    "Registrata",
];

/// Come l'utente vede il registro. I record arrivano a [`csv_row`] già
/// censurati dal servizio (numeri, nomi, destinazioni dei passi, secondo i
/// permessi effettivi); qui restano le etichette italiane di direzione ed
/// esito, le stesse del pannello.
#[derive(Debug, Clone, Copy)]
pub struct Masking {
    /// Etichetta di un valore salvato di direzione (`inbound`, …).
    pub direction_label: fn(&str) -> String,
    /// Etichetta di un valore salvato di esito (`answered`, …).
    pub outcome_label: fn(&str) -> String,
}

/// Un campo del CSV: la formula è neutralizzata con un apostrofo, poi il
/// valore va fra virgolette (con le virgolette interne raddoppiate) se
/// contiene `;`, virgolette o a capo.
pub fn csv_field(value: &str) -> String {
    let mut text = String::with_capacity(value.len() + 2);
    if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        text.push('\'');
    }
    text.push_str(value);
    if text.contains([SEPARATOR, '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

/// Riga delle intestazioni, preceduta dal BOM.
pub fn csv_header() -> String {
    let columns = COLUMNS.map(csv_field).join(&SEPARATOR.to_string());
    format!("{BOM}{columns}{LINE_END}")
}

/// Data e ora `AAAA-MM-GG hh:mm:ss` nel fuso dato.
fn local_time(at: DateTime, timezone: &TimeZone) -> String {
    match jiff::Timestamp::from_millisecond(at.timestamp_millis()) {
        Ok(timestamp) => timestamp
            .to_zoned(timezone.clone())
            .strftime("%Y-%m-%d %H:%M:%S")
            .to_string(),
        Err(_) => String::new(),
    }
}

/// Primo trunk del percorso (`inbound_trunk` o `outbound_trunk`).
fn trunk(record: &CdrRecord) -> &str {
    record
        .steps
        .iter()
        .find(|step| matches!(step.kind.as_str(), "inbound_trunk" | "outbound_trunk"))
        .map_or("", |step| step.subject.as_str())
}

/// L'interno della chiamata: chi ha risposto, altrimenti l'interno che
/// compare come parte.
fn extension(record: &CdrRecord) -> &str {
    if let Some(answered_by) = record.answered_by.as_deref() {
        return answered_by;
    }
    [&record.caller, &record.callee]
        .into_iter()
        .find(|party| party.kind == PartyKind::Extension)
        .map_or("", |party| party.number.as_str())
}

/// La chiamata ha almeno un passo `recording`.
fn recorded(record: &CdrRecord) -> bool {
    record.steps.iter().any(|step| step.kind == "recording")
}

/// Secondi interi di `ms` (negativi come 0).
fn seconds(ms: i64) -> i64 {
    ms.max(0) / 1000
}

/// Una riga per chiamata, con la fine riga. Colonne: data e ora (fuso del
/// tenant), chiamante e nome, chiamato e nome, direzione, esito, durata di
/// conversazione in secondi, attesa prima della risposta in secondi,
/// trunk, interno, percorso riassunto, registrata (`sì`/`no`). Il record è
/// già censurato.
pub fn csv_row(record: &CdrRecord, masking: &Masking, timezone: &TimeZone) -> String {
    let wait = record
        .answered_at
        .map(|answered| {
            seconds(answered.timestamp_millis() - record.started_at.timestamp_millis()).to_string()
        })
        .unwrap_or_default();
    let fields = [
        local_time(record.started_at, timezone),
        record.caller.number.clone(),
        record.caller.name.clone().unwrap_or_default(),
        record.callee.number.clone(),
        record.callee.name.clone().unwrap_or_default(),
        (masking.direction_label)(record.direction.as_storage_str()),
        (masking.outcome_label)(record.outcome.as_storage_str()),
        seconds(record.talk_ms).to_string(),
        wait,
        trunk(record).to_string(),
        extension(record).to_string(),
        path_summary(record),
        if recorded(record) { "sì" } else { "no" }.to_string(),
    ];
    let line = fields
        .iter()
        .map(|field| csv_field(field))
        .collect::<Vec<_>>()
        .join(&SEPARATOR.to_string());
    format!("{line}{LINE_END}")
}

/// Voce del percorso per un passo, se ne ha una. I numeri esterni nei
/// passi sono già censurati dal servizio.
fn step_label(step: &Step) -> Option<String> {
    let name = || step.name.as_deref().unwrap_or(&step.subject);
    match step.kind.as_str() {
        "ivr" => Some(format!("IVR {}", step.subject)),
        "ring_group" => Some(format!("gruppo {}", step.subject)),
        "queue_enter" => Some(format!("coda {}", name())),
        "parked" => Some(format!("parcheggio {}", step.subject)),
        "transfer" => Some("trasferimento".to_string()),
        _ => None,
    }
}

/// Percorso riassunto: «IVR Principale → coda Vendite → interno 201».
/// Contiene gli oggetti del tenant attraversati (IVR, gruppi, code,
/// parcheggi, trasferimenti) e, in fondo, l'interno che ha risposto. Voci
/// uguali di seguito si fondono.
pub fn path_summary(record: &CdrRecord) -> String {
    let mut parts: Vec<String> = Vec::new();
    let labels = record.steps.iter().filter_map(step_label).chain(
        record
            .answered_by
            .as_deref()
            .map(|extension| format!("interno {extension}")),
    );
    for label in labels {
        if parts.last() != Some(&label) {
            parts.push(label);
        }
    }
    parts.join(ARROW)
}
