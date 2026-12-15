//! Server function del registro chiamate (`/{t}/admin/cdr`) e delle
//! impostazioni del tenant (`/{t}/admin/settings`), con le frasi e le
//! colonne del percorso condivise fra la web e la TUI.
//!
//! I dati arrivano già censurati dal server (`yggdrasil_server::services::cdr`):
//! senza `PersonalData: Lettura` i numeri esterni sono mascherati e, con
//! l'impostazione del tenant accesa, i nomi esterni sono `•••`. Questo
//! modulo non vede mai il dato completo di chi non lo può vedere.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Vista del percorso del registro (come `yggdrasil_auth::PathView`, che non
/// si compila per il browser).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PathViewChoice {
    /// Linea del tempo: una frase per passaggio (predefinita).
    #[default]
    Timeline,
    /// Tabella dei passaggi.
    Table,
}

impl PathViewChoice {
    /// Nome della vista nella UI.
    pub fn label(self) -> &'static str {
        match self {
            Self::Timeline => "Linea del tempo",
            Self::Table => "Tabella",
        }
    }
}

/// Filtri della ricerca. Stringa vuota: nessun filtro. Date `AAAA-MM-GG`,
/// giorni interi nel fuso del server, `to` compreso. `direction` e
/// `outcome` sono i valori di [`DIRECTIONS`] e [`OUTCOMES`]. `page` parte
/// da 0.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CdrQuery {
    pub number: String,
    pub from: String,
    pub to: String,
    pub direction: String,
    pub outcome: String,
    pub page: u32,
}

/// Chi chiama o chi riceve. `number` è già nella forma che l'utente può
/// vedere (censurata senza `PersonalData: Lettura`); `name` è `•••` se
/// censurato.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct CdrPartyRow {
    pub number: String,
    pub name: Option<String>,
    /// Numero esterno (né interno né numero del tenant).
    pub external: bool,
    /// Id del contatto della rubrica; il server lo mette solo a chi ha
    /// `Contacts: Lettura` (e mai con nome censurato o numero nascosto).
    #[serde(default)]
    pub contact: Option<String>,
}

/// Passaggio del percorso. `kind` è aperto (vedi [`step_sentence`]);
/// `subject` è già censurato se è un numero esterno (`external`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct CdrStepRow {
    /// Tempo dall'inizio della chiamata.
    pub offset_ms: i64,
    pub kind: String,
    pub subject: String,
    /// `subject` è un numero esterno.
    pub external: bool,
    pub outcome: Option<String>,
    pub duration_ms: Option<i64>,
    pub detail: Option<String>,
    /// Solo per `transfer`: l'interno che ha trasferito.
    pub from: Option<String>,
    /// Nome della coda o passo del follow-me (`passo 2`).
    #[serde(default)]
    pub name: Option<String>,
}

/// Una chiamata del registro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct CdrRow {
    /// Identificatore della chiamata (`linkedid` di Asterisk).
    pub id: String,
    /// Inizio nell'ora locale del server, `AAAA-MM-GG hh:mm:ss`.
    pub started: String,
    pub caller: CdrPartyRow,
    pub callee: CdrPartyRow,
    /// Paese del numero esterno: codice ISO 3166-1 alpha-2 e nome italiano.
    pub country: Option<(String, String)>,
    /// Durata di conversazione.
    pub talk_ms: i64,
    pub total_ms: i64,
    /// Etichetta di [`DIRECTIONS`] ("Entrata", "Uscita", "Interna").
    pub direction: String,
    /// Etichetta di [`OUTCOMES`] ("Risposta", "Non risposta", …).
    pub outcome: String,
    /// Interno che ha risposto.
    pub answered_by: Option<String>,
    /// Il servizio ha perso parte degli eventi: il percorso non è completo.
    pub incomplete: bool,
    pub steps: Vec<CdrStepRow>,
}

/// Una pagina del registro, dal più recente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CdrPage {
    pub rows: Vec<CdrRow>,
    pub page: u32,
    pub has_more: bool,
    /// Vista del percorso effettiva, calcolata dal server: la scelta
    /// dell'utente se c'è, altrimenti il default del tenant.
    pub view: PathViewChoice,
    /// L'utente ha `PersonalData: Lettura`: numeri completi e ricerca anche
    /// per numero esterno.
    pub numbers_visible: bool,
}

/// Impostazioni del tenant. `countries`: i Paesi ammessi come Paese
/// predefinito (codice, nome), ordinati per nome; ignorato in modifica.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TenantSettingsForm {
    pub retention_months: u8,
    pub mask_external_names: bool,
    pub default_country: String,
    pub countries: Vec<(String, String)>,
}

/// Vista del percorso: default del tenant (Impostazioni) e scelta personale
/// dell'utente (`None`: segue il tenant).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CdrViewSettings {
    pub tenant_default: PathViewChoice,
    pub user_choice: Option<PathViewChoice>,
}

impl CdrViewSettings {
    /// La vista che l'utente vede: la sua scelta o il default del tenant.
    pub fn effective(self) -> PathViewChoice {
        self.user_choice.unwrap_or(self.tenant_default)
    }
}

/// Direzioni della ricerca: valore del filtro (quello salvato nei record) ed
/// etichetta.
pub const DIRECTIONS: [(&str, &str); 3] = [
    ("inbound", "Entrata"),
    ("outbound", "Uscita"),
    ("internal", "Interna"),
];

/// Esiti della ricerca: valore del filtro (quello salvato nei record) ed
/// etichetta.
pub const OUTCOMES: [(&str, &str); 6] = [
    ("answered", "Risposta"),
    ("no_answer", "Non risposta"),
    ("busy", "Occupato"),
    ("lost_in_queue", "Persa in coda"),
    ("failed", "Fallita"),
    ("interrupted", "Interrotta"),
];

/// Etichetta di una direzione di [`DIRECTIONS`]; il valore stesso se
/// sconosciuto.
pub fn direction_label(value: &str) -> String {
    label(&DIRECTIONS, value)
}

/// Etichetta di un esito di [`OUTCOMES`]; il valore stesso se sconosciuto.
pub fn outcome_label(value: &str) -> String {
    label(&OUTCOMES, value)
}

fn label(table: &[(&str, &str)], value: &str) -> String {
    table
        .iter()
        .find(|(known, _)| *known == value)
        .map_or(value, |(_, label)| label)
        .to_string()
}

// --- Percorso -------------------------------------------------------------

/// Secondi interi di `ms` (negativi come 0).
fn whole_seconds(ms: i64) -> i64 {
    ms.max(0) / 1000
}

/// `m:ss`, oppure `h:mm:ss` da un'ora in su.
fn clock(seconds: i64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Durata breve: `20s` sotto il minuto, altrimenti come [`format_duration`].
fn short(ms: i64) -> String {
    let seconds = whole_seconds(ms);
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        clock(seconds)
    }
}

/// Tempo dall'inizio della chiamata: `+0s`, `+29s`, `+4:32`, `+1:02:03`.
pub fn format_offset(ms: i64) -> String {
    format!("+{}", short(ms))
}

/// Durata: `0:00`, `3:41`, `1:02:03`.
pub fn format_duration(ms: i64) -> String {
    clock(whole_seconds(ms))
}

/// Causa di chiusura `"16 Normal Clearing"` → `causa 16 "Normal Clearing"`.
fn cause(detail: &str) -> String {
    match detail.split_once(' ') {
        Some((code, text)) if !text.trim().is_empty() => {
            format!("causa {code} \"{}\"", text.trim())
        }
        _ => format!("causa {}", detail.trim()),
    }
}

/// Il trasferimento non è riuscito (Asterisk risponde `Success` se è
/// riuscito).
fn transfer_failed(step: &CdrStepRow) -> bool {
    step.outcome
        .as_deref()
        .is_some_and(|outcome| outcome != "Success")
}

/// Lo squillo è verso il cellulare di un interno (`detail` = `cellulare`).
fn is_mobile_ring(step: &CdrStepRow) -> bool {
    step.external && step.detail.as_deref() == Some("cellulare")
}

/// Chi ha squillato: `interno 201`, `il numero …` o `il cellulare …`.
fn ring_target(step: &CdrStepRow) -> String {
    if is_mobile_ring(step) {
        format!("il cellulare {}", step.subject)
    } else if step.external {
        format!("il numero {}", step.subject)
    } else {
        format!("interno {}", step.subject)
    }
}

/// La regola oraria ha deciso la destinazione (`outcome` = `sì`).
fn schedule_matched(step: &CdrStepRow) -> bool {
    step.outcome.as_deref() == Some("sì")
}

/// Esito di un tentativo sul trunk, con il trunk provato dopo se c'è:
/// `non disponibile → trunk B`.
fn trunk_try_result(step: &CdrStepRow) -> String {
    let outcome = step.outcome.clone().unwrap_or_default();
    match &step.detail {
        Some(next) => format!("{outcome} → trunk {next}"),
        None => outcome,
    }
}

/// Attesa nella frase della coda: `45 s` sotto il minuto, poi `m:ss`.
fn spaced_wait(ms: i64) -> String {
    let seconds = whole_seconds(ms);
    if seconds < 60 {
        format!("{seconds} s")
    } else {
        clock(seconds)
    }
}

/// `esito → destinazione`, o il solo esito.
fn outcome_to(step: &CdrStepRow) -> String {
    let outcome = step.outcome.as_deref().unwrap_or_default();
    match &step.detail {
        Some(detail) => format!("{outcome} → {detail}"),
        None => outcome.to_string(),
    }
}

/// Esito del ring group: `risposto da interno 101` o `nessuna risposta → …`.
fn ring_group_result(step: &CdrStepRow) -> String {
    match (step.outcome.as_deref(), &step.detail) {
        (Some("risposto"), Some(who)) => format!("risposto da {who}"),
        _ => outcome_to(step),
    }
}

/// L'uscita dalla coda ha il formato nuovo: nome, chi ha risposto o la
/// destinazione, o un motivo d'uscita. I record precedenti hanno solo
/// `risposta` o `persa`.
pub fn queue_leave_detailed(step: &CdrStepRow) -> bool {
    step.name.is_some()
        || step.detail.is_some()
        || !matches!(step.outcome.as_deref(), None | Some("risposta" | "persa"))
}

/// Coda nella frase: il nome, o il numero se manca.
fn queue_title(step: &CdrStepRow) -> &str {
    step.name.as_deref().unwrap_or(&step.subject)
}

/// Esito dell'uscita da una coda nel formato nuovo.
fn queue_exit_result(step: &CdrStepRow) -> String {
    match (step.outcome.as_deref(), &step.detail) {
        (Some("risposta"), Some(who)) => format!("risposto da {who}"),
        _ => outcome_to(step),
    }
}

/// Destinazione di un passo del follow-me: un numero esterno è il cellulare.
fn follow_me_target(detail: &str) -> &str {
    if detail.starts_with("numero ") {
        "cellulare"
    } else {
        detail
    }
}

/// `passo 2 (cellulare)`, se il passaggio è un passo del follow-me.
fn follow_me_step(step: &CdrStepRow) -> Option<String> {
    let position = step.name.as_deref()?;
    Some(match step.detail.as_deref() {
        Some(detail) => format!("{position} ({})", follow_me_target(detail)),
        None => position.to_string(),
    })
}

/// Elemento fermato dal limite di salti: `coda Vendite`.
fn hop_element(step: &CdrStepRow) -> String {
    let element = match step.detail.as_deref() {
        Some("ivr") => "IVR",
        Some("ring_group") => "ring group",
        Some("queue") => "coda",
        Some("follow_me") => "follow-me di",
        Some(other) => other,
        None => return step.subject.clone(),
    };
    format!("{element} {}", step.subject)
}

/// Lotto di parcheggio nella frase: ` (lotto auto)`, vuoto se manca.
fn park_lot(step: &CdrStepRow) -> String {
    step.name
        .as_deref()
        .map(|lot| format!(" (lotto {lot})"))
        .unwrap_or_default()
}

/// Classe dell'uscita rifiutata: `classe base`.
fn refused_class(step: &CdrStepRow) -> String {
    step.detail
        .as_deref()
        .map(|class| format!("classe {class}"))
        .unwrap_or_default()
}

/// Frase della linea del tempo per un passaggio (senza il tempo, che si
/// mostra con [`format_offset`]). Un `kind` sconosciuto (aggiunto da una
/// versione successiva) diventa `"{kind}: {subject}"`.
pub fn step_sentence(step: &CdrStepRow) -> String {
    let subject = &step.subject;
    match step.kind.as_str() {
        "inbound_trunk" => match &step.detail {
            Some(did) => format!("Entrata dal trunk {subject}, DID {did}"),
            None => format!("Entrata dal trunk {subject}"),
        },
        "inbound_route" => format!("Rotta in entrata {subject}"),
        "hotdesk" => match &step.detail {
            Some(user) => format!("Dalla postazione {subject}, occupata da {user}"),
            None => format!("Dalla postazione {subject}"),
        },
        "schedule" => {
            let destination = step.detail.as_deref().unwrap_or_default();
            if subject.is_empty() {
                format!("Altrimenti → {destination}")
            } else if schedule_matched(step) {
                format!("Orario {subject}: sì → {destination}")
            } else {
                format!("Orario {subject}: no")
            }
        }
        "outbound_route" => format!("Rotta in uscita {subject}"),
        "outbound_trunk" => format!("Uscita dal trunk {subject}"),
        "trunk_try" => format!("Trunk {subject} {}", trunk_try_result(step)),
        "trunk_full" => format!("Trunk {subject} pieno: rifiutata come occupato"),
        "queue_enter" => match &step.name {
            Some(name) => format!("Coda {name}: in attesa"),
            None => format!("Coda {subject}: in attesa"),
        },
        "queue_leave" if queue_leave_detailed(step) => {
            let name = queue_title(step);
            let result = queue_exit_result(step);
            match (step.outcome.as_deref(), step.duration_ms) {
                (Some("risposta" | "persa"), Some(wait)) => {
                    format!("Coda {name}: attesa {} → {result}", spaced_wait(wait))
                }
                _ => format!("Coda {name}: {result}"),
            }
        }
        "ivr" => match step.outcome {
            Some(_) => format!("IVR {subject}: {}", outcome_to(step)),
            None => format!("IVR {subject}"),
        },
        "ring_group" => match step.outcome {
            Some(_) => format!("Ring group {subject}: {}", ring_group_result(step)),
            None => format!("Ring group {subject}"),
        },
        "follow_me" => match (follow_me_step(step), step.outcome.as_deref()) {
            (Some(position), Some(outcome)) => {
                format!("Follow-me di {subject}: {position} → {outcome}")
            }
            (Some(position), None) => format!("Follow-me di {subject}: {position}"),
            (None, Some(outcome)) => format!("Follow-me di {subject}: {outcome}"),
            (None, None) => format!("Follow-me di {subject}"),
        },
        "sound" => format!("Audio {subject} e riaggancio"),
        "external_refused" => match &step.detail {
            Some(class) => format!("Uscita esterna verso {subject} rifiutata (classe {class})"),
            None => format!("Uscita esterna verso {subject} rifiutata"),
        },
        "hop_limit" => format!("Limite di salti raggiunto: {}", hop_element(step)),
        "parked" => format!("Parcheggiata nello slot {subject}{}", park_lot(step)),
        "retrieved" => match &step.from {
            Some(from) => format!("Ripresa dallo slot {subject} da {from}"),
            None => format!("Ripresa dallo slot {subject}"),
        },
        "park_timeout" => format!("Timeout parcheggio: slot {subject}{}", park_lot(step)),
        "paging" if subject.is_empty() => "Paging".to_string(),
        "paging" => format!("Paging {subject}"),
        "voicemail" => match (&step.outcome, step.duration_ms) {
            (Some(outcome), Some(duration)) => {
                format!(
                    "Casella vocale {subject} → {outcome} ({})",
                    format_duration(duration)
                )
            }
            (Some(outcome), None) => format!("Casella vocale {subject} → {outcome}"),
            (None, _) => format!("Casella vocale {subject}"),
        },
        "voicemail_access" if subject.is_empty() => "Accesso alla casella".to_string(),
        "voicemail_access" => format!("Accesso alla casella {subject}"),
        "conference" => format!("Conferenza nella sala {subject}"),
        "screened" => format!("Filtrata: filtro segretaria dell'interno {subject}"),
        "passed_by_secretary" => match &step.from {
            Some(from) => format!("Passata dalla segretaria {from} all'interno {subject}"),
            None => format!("Passata dalla segretaria all'interno {subject}"),
        },
        "queue_leave" => {
            let start = match step.outcome.as_deref() {
                Some("persa") => "Uscita dalla coda senza risposta",
                _ => "Uscita dalla coda",
            };
            match step.duration_ms {
                Some(wait) => format!("{start}: attesa totale {}", short(wait)),
                None => start.to_string(),
            }
        }
        "ring" => {
            let target = ring_target(step);
            match (step.outcome.as_deref(), step.duration_ms) {
                (Some("risposto"), _) => format!("Squilla {target} → risposto"),
                (Some(outcome), Some(after)) => {
                    format!("Squilla {target} → {outcome} dopo {}", short(after))
                }
                (Some(outcome), None) => format!("Squilla {target} → {outcome}"),
                (None, _) => format!("Squilla {target}"),
            }
        }
        "dnd" => format!("L'interno {subject} era in non disturbare"),
        "click_to_call" => {
            let start = format!("Click-to-call dall'interno {subject}");
            match (step.outcome.as_deref(), step.duration_ms) {
                (Some("risposto"), _) => format!("{start} → risposto"),
                (Some(outcome), Some(after)) => {
                    format!("{start} → {outcome} dopo {}", short(after))
                }
                (Some(outcome), None) => format!("{start} → {outcome}"),
                (None, _) => start,
            }
        }
        "transfer" => {
            let mut sentence = match &step.from {
                Some(from) => format!("Trasferita da {from} a {subject}"),
                None => format!("Trasferita a {subject}"),
            };
            if let Some(mode) = &step.detail {
                sentence.push_str(&format!(" ({mode})"));
            }
            if transfer_failed(step) {
                sentence.push_str(" → non riuscito");
            }
            sentence
        }
        "hangup" => {
            let by = match subject.as_str() {
                "chiamante" => "Chiusa dal chiamante".to_string(),
                "chiamato" => "Chiusa dal chiamato".to_string(),
                other => format!("Chiusa da {other}"),
            };
            match &step.detail {
                Some(detail) => format!("{by} · {}", cause(detail)),
                None => by,
            }
        }
        "recording" => match step.detail.as_deref() {
            Some("tasto") => format!("Registrazione avviata dal tasto *1 dell'interno {subject}"),
            _ => format!("Registrazione per regola: {}", recording_origin(step)),
        },
        kind => format!("{kind}: {subject}"),
    }
}

/// Origine di un passo `recording` per regola: `Coda Vendite`, `Rotta in
/// entrata Ufficio`, `Interno 201`.
fn recording_origin(step: &CdrStepRow) -> String {
    crate::recordings::origin_text(step.name.as_deref().unwrap_or_default(), &step.subject)
}

/// Coda nella tabella: `Vendite (600)`, o il numero nei record precedenti.
fn queue_object(step: &CdrStepRow) -> String {
    match &step.name {
        Some(name) => format!("{name} ({})", step.subject),
        None => step.subject.clone(),
    }
}

/// Colonne della tabella dei passaggi: Tempo, Passaggio, Oggetto, Esito,
/// Durata (vuote se non pertinenti). Un `kind` sconosciuto mostra il suo
/// nome come passaggio.
pub fn step_columns(step: &CdrStepRow) -> [String; 5] {
    let subject = step.subject.clone();
    let outcome = step.outcome.clone().unwrap_or_default();
    let (kind, object, result) = match step.kind.as_str() {
        "inbound_trunk" => (
            "Entrata dal trunk",
            match &step.detail {
                Some(did) => format!("{subject}, DID {did}"),
                None => subject,
            },
            outcome,
        ),
        "inbound_route" => ("Rotta in entrata", subject, outcome),
        "hotdesk" => (
            "Postazione condivisa",
            match &step.detail {
                Some(user) => format!("postazione {subject}, occupata da {user}"),
                None => format!("postazione {subject}"),
            },
            outcome,
        ),
        "schedule" => {
            let destination = step.detail.clone().unwrap_or_default();
            if subject.is_empty() {
                (
                    "Orario",
                    "altrimenti".to_string(),
                    format!("→ {destination}"),
                )
            } else if schedule_matched(step) {
                ("Orario", subject, format!("sì → {destination}"))
            } else {
                ("Orario", subject, outcome)
            }
        }
        "outbound_route" => ("Rotta in uscita", subject, outcome),
        "outbound_trunk" => ("Uscita dal trunk", subject, outcome),
        "trunk_try" => ("Tentativo sul trunk", subject, trunk_try_result(step)),
        "trunk_full" => (
            "Trunk pieno",
            subject,
            "rifiutata come occupato".to_string(),
        ),
        "queue_enter" => ("Ingresso in coda", queue_object(step), outcome),
        "queue_leave" if queue_leave_detailed(step) => (
            "Uscita dalla coda",
            queue_object(step),
            queue_exit_result(step),
        ),
        "queue_leave" => ("Uscita dalla coda", subject, outcome),
        "ivr" => ("IVR", subject, outcome_to(step)),
        "ring_group" => ("Ring group", subject, ring_group_result(step)),
        "follow_me" => (
            "Follow-me",
            match follow_me_step(step) {
                Some(position) => format!("{subject}, {position}"),
                None => subject,
            },
            outcome,
        ),
        "sound" => ("Audio", subject, "riaggancio".to_string()),
        "external_refused" => ("Uscita esterna rifiutata", subject, refused_class(step)),
        "hop_limit" => ("Limite di salti", hop_element(step), outcome),
        "parked" => (
            "Parcheggiata",
            format!("slot {subject}{}", park_lot(step)),
            outcome,
        ),
        "retrieved" => (
            "Ripresa",
            format!("slot {subject}{}", park_lot(step)),
            step.from
                .as_deref()
                .map(|from| format!("da {from}"))
                .unwrap_or(outcome),
        ),
        "park_timeout" => (
            "Timeout parcheggio",
            format!("slot {subject}{}", park_lot(step)),
            outcome,
        ),
        "paging" => ("Paging", subject, outcome),
        "voicemail" => ("Casella vocale", format!("casella {subject}"), outcome),
        "voicemail_access" if subject.is_empty() => {
            ("Accesso alla casella", String::new(), outcome)
        }
        "voicemail_access" => (
            "Accesso alla casella",
            format!("casella {subject}"),
            outcome,
        ),
        "conference" => ("Conferenza", format!("sala {subject}"), outcome),
        "screened" => ("Filtrata", format!("interno {subject}"), outcome),
        "passed_by_secretary" => (
            "Passata dalla segretaria",
            format!("interno {subject}"),
            step.from
                .as_deref()
                .map(|from| format!("da {from}"))
                .unwrap_or(outcome),
        ),
        "ring" => (
            "Squillo",
            if is_mobile_ring(step) {
                format!("cellulare {subject}")
            } else if step.external {
                subject
            } else {
                format!("interno {subject}")
            },
            outcome,
        ),
        "click_to_call" => ("Click-to-call", format!("interno {subject}"), outcome),
        // L'esito è sempre `Success`: la frase dice già tutto.
        "dnd" => (
            "Non disturbare",
            format!("interno {subject}"),
            String::new(),
        ),
        "transfer" => {
            let mut result = step.detail.clone().unwrap_or_default();
            if transfer_failed(step) {
                result = if result.is_empty() {
                    "non riuscito".to_string()
                } else {
                    format!("{result}, non riuscito")
                };
            }
            let object = match &step.from {
                Some(from) => format!("da {from} a {subject}"),
                None => format!("a {subject}"),
            };
            ("Trasferimento", object, result)
        }
        "hangup" => (
            "Chiusura",
            subject,
            step.detail.as_deref().map(cause).unwrap_or_default(),
        ),
        "recording" => (
            "Registrazione",
            match step.detail.as_deref() {
                Some("tasto") => format!("interno {subject}"),
                _ => recording_origin(step),
            },
            step.detail.clone().unwrap_or_default(),
        ),
        kind => (kind, subject, outcome),
    };
    [
        format_offset(step.offset_ms),
        kind.to_string(),
        object,
        result,
        step.duration_ms.map(format_duration).unwrap_or_default(),
    ]
}

// --- Server function ------------------------------------------------------

/// Pagina del registro con i filtri dati. Accesso dichiarato: `Cdr: Lettura`
/// (numeri completi e ricerca per numero esterno solo con anche
/// `PersonalData: Lettura`).
#[server(prefix = "/api", endpoint = "cdr_search")]
pub async fn cdr_search(
    tenant: String,
    number: String,
    from: String,
    to: String,
    direction: String,
    outcome: String,
    page: u32,
) -> Result<CdrPage, ManageError> {
    (super::manage::manage_backend()?.cdr_search)(
        tenant,
        CdrQuery {
            number,
            from,
            to,
            direction,
            outcome,
            page,
        },
    )
    .await
}

/// Salva la vista del percorso dell'utente. Accesso dichiarato:
/// `Cdr: Lettura`.
#[server(prefix = "/api", endpoint = "cdr_set_view")]
pub async fn cdr_set_view(tenant: String, view: PathViewChoice) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.cdr_set_view)(tenant, view).await
}

/// Toglie la scelta della vista dell'utente: torna a seguire il default del
/// tenant. Accesso dichiarato: `Cdr: Lettura`.
#[server(prefix = "/api", endpoint = "cdr_clear_view")]
pub async fn cdr_clear_view(tenant: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.cdr_clear_view)(tenant).await
}

/// Default del tenant e scelta dell'utente per la vista del percorso.
/// Accesso dichiarato: `Cdr: Lettura`. La struttura della server function si
/// chiama `CdrViewSettingsGet`: `CdrViewSettings` è il tipo della risposta.
#[server(name = CdrViewSettingsGet, prefix = "/api", endpoint = "cdr_view_settings")]
pub async fn cdr_view_settings(tenant: String) -> Result<CdrViewSettings, ManageError> {
    (super::manage::manage_backend()?.cdr_view_settings)(tenant).await
}

/// Cambia la vista del percorso predefinita del tenant (salvata con le altre
/// impostazioni del registro, fuori da [`TenantSettingsForm`]). Accesso
/// dichiarato: `Cdr: Scrittura`.
#[server(prefix = "/api", endpoint = "cdr_set_default_view")]
pub async fn cdr_set_default_view(tenant: String, view: PathViewChoice) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.cdr_set_default_view)(tenant, view).await
}

/// Impostazioni del tenant. Accesso dichiarato: `Cdr: Lettura`.
#[server(prefix = "/api", endpoint = "tenant_settings_get")]
pub async fn tenant_settings_get(tenant: String) -> Result<TenantSettingsForm, ManageError> {
    (super::manage::manage_backend()?.tenant_settings_get)(tenant).await
}

/// Modifica le impostazioni del tenant. `mask_external_names` è una casella
/// del modulo: presente (`on`, `true`) se spuntata, assente altrimenti. Un
/// numero di mesi che non è un numero vale come fuori intervallo. Accesso
/// dichiarato: `Cdr: Scrittura`.
#[server(prefix = "/api", endpoint = "tenant_settings_update")]
pub async fn tenant_settings_update(
    tenant: String,
    retention_months: String,
    mask_external_names: Option<String>,
    default_country: String,
) -> Result<(), ManageError> {
    let form = TenantSettingsForm {
        // 0 è fuori dall'intervallo ammesso: lo rifiuta il server con il
        // messaggio del campo.
        retention_months: retention_months.trim().parse().unwrap_or(0),
        mask_external_names: matches!(mask_external_names.as_deref(), Some("on" | "true")),
        default_country,
        countries: Vec::new(),
    };
    (super::manage::manage_backend()?.tenant_settings_update)(tenant, form).await
}

/// Fuso orario IANA del tenant, in cui si valutano gli orari (fuori da
/// [`TenantSettingsForm`], che usa anche la TUI). Accesso dichiarato:
/// `Cdr: Lettura`, come le altre impostazioni.
#[server(prefix = "/api", endpoint = "tenant_timezone_get")]
pub async fn tenant_timezone_get(tenant: String) -> Result<String, ManageError> {
    (super::manage::manage_backend()?.tenant_timezone_get)(tenant).await
}

/// Cambia solo il fuso orario del tenant; un fuso sconosciuto è l'errore
/// del campo `timezone`. Accesso dichiarato: `Cdr: Scrittura`.
#[server(prefix = "/api", endpoint = "tenant_timezone_set")]
pub async fn tenant_timezone_set(tenant: String, timezone: String) -> Result<(), ManageError> {
    (super::manage::manage_backend()?.tenant_timezone_set)(tenant, timezone).await
}
