//! Record di una chiamata archiviata nel registro (una per `linkedid`).

use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};

/// Collezione del tenant con i record delle chiamate concluse.
pub const CDR_COLLECTION: &str = "cdr";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Inbound,
    Outbound,
    Internal,
}

impl Direction {
    /// Valore salvato nel database, identico a quello di serde.
    pub fn as_storage_str(self) -> &'static str {
        match self {
            Direction::Inbound => "inbound",
            Direction::Outbound => "outbound",
            Direction::Internal => "internal",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeKind {
    Answered,
    NoAnswer,
    Busy,
    LostInQueue,
    Failed,
    Interrupted,
}

impl OutcomeKind {
    /// Valore salvato nel database, identico a quello di serde.
    pub fn as_storage_str(self) -> &'static str {
        match self {
            OutcomeKind::Answered => "answered",
            OutcomeKind::NoAnswer => "no_answer",
            OutcomeKind::Busy => "busy",
            OutcomeKind::LostInQueue => "lost_in_queue",
            OutcomeKind::Failed => "failed",
            OutcomeKind::Interrupted => "interrupted",
        }
    }
}

/// Natura di una parte della chiamata. `TenantNumber` è un DID o un
/// CallerID del tenant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartyKind {
    Extension,
    External,
    TenantNumber,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Party {
    pub kind: PartyKind,
    pub number: String,
    pub name: Option<String>,
    pub e164: Option<String>,
    pub country: Option<String>,
}

/// Passaggio del percorso della chiamata. `kind` è aperto: in questo pezzo
/// vale `inbound_trunk`, `inbound_route`, `outbound_route`, `outbound_trunk`,
/// `queue_enter`, `queue_leave`, `ring`, `transfer`, `hangup`; dalla Fase 2
/// anche `hotdesk` (postazione in `subject`, occupante in `detail`) e il
/// `ring` verso il cellulare (numero esterno, `detail` = `cellulare`); con
/// l'instradamento `schedule` (orario in `subject`, vuoto per «altrimenti»;
/// `outcome` `sì`/`no`; destinazione in `detail`, come `coda 600`),
/// `trunk_try` (trunk che non ha portato la chiamata in `subject`, `outcome`
/// `non disponibile`/`congestionato`/`pieno`, trunk provato dopo in
/// `detail`) e `trunk_full` (trunk pieno in entrata: rifiutata come
/// occupato).
/// `subject_kind` dice se `subject` è un numero esterno da censurare.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub offset_ms: i64,
    pub kind: String,
    pub subject: String,
    pub subject_kind: PartyKind,
    pub outcome: Option<String>,
    pub duration_ms: Option<i64>,
    pub detail: Option<String>,
    /// Solo per `transfer`: l'interno che ha trasferito. Assente nei record
    /// precedenti.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CdrRecord {
    /// `linkedid` di Asterisk.
    #[serde(rename = "_id")]
    pub id: String,
    pub started_at: DateTime,
    pub answered_at: Option<DateTime>,
    pub ended_at: DateTime,
    pub total_ms: i64,
    pub talk_ms: i64,
    pub direction: Direction,
    pub caller: Party,
    pub callee: Party,
    pub outcome: OutcomeKind,
    pub answered_by: Option<String>,
    pub incomplete: bool,
    pub steps: Vec<Step>,
    /// E.164 e numero grezzo delle parti esterne.
    pub search_numbers: Vec<String>,
    /// Numeri degli interni coinvolti.
    pub search_extensions: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{Bson, to_bson};

    /// I filtri per direzione ed esito confrontano `as_storage_str` con il
    /// valore salvato da serde: se divergessero, i filtri non troverebbero
    /// nulla senza errori.
    #[test]
    fn storage_strings_match_the_serde_values() {
        for direction in [Direction::Inbound, Direction::Outbound, Direction::Internal] {
            assert_eq!(
                to_bson(&direction).unwrap(),
                Bson::String(direction.as_storage_str().to_string())
            );
        }
        for outcome in [
            OutcomeKind::Answered,
            OutcomeKind::NoAnswer,
            OutcomeKind::Busy,
            OutcomeKind::LostInQueue,
            OutcomeKind::Failed,
            OutcomeKind::Interrupted,
        ] {
            assert_eq!(
                to_bson(&outcome).unwrap(),
                Bson::String(outcome.as_storage_str().to_string())
            );
        }
    }
}
