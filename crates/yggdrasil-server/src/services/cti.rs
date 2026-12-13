//! Tipi della Web CTI, la pagina «Il mio telefono» dell'utente (Fase 4,
//! pezzo 11, spec §9.1): quello che il servizio sottile `services::cti`
//! restituisce a server function e rotte interne. Qui solo i tipi e le
//! costanti, nessuna funzione asincrona: le funzioni (`own_extension`,
//! `overview`, `history`, `voicemail_*`, …) le scrive il Task 2 nello stesso
//! file, senza cambiare questi contratti.
//!
//! L'interno non è mai un argomento delle funzioni: viene dal legame
//! utente-interno, letto in ogni richiesta.

use crate::events::model::ExtensionStateData;
use crate::services::presence::PresenceView;
use mongodb::bson::DateTime;
use yggdrasil_telephony::cdr::record::{Direction, OutcomeKind};
use yggdrasil_telephony::contacts::Contact;

/// Connessioni WebSocket aperte al più per utente (chiave `cti:<user_id>`
/// nel contatore del bus).
pub const MAX_WS_PER_USER: usize = 5;
/// Chiamate per pagina dello storico.
pub const HISTORY_LIMIT: u64 = 25;
/// Contatti per pagina.
pub const CONTACTS_LIMIT: u64 = 50;
/// Caratteri al più della ricerca (storico e contatti).
pub const MAX_SEARCH: usize = 40;

/// L'interno legato all'utente della sessione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnExtension {
    pub number: String,
    pub name: String,
    /// Quando l'interno è stato legato all'utente: lo storico personale parte
    /// da qui.
    pub linked_at: Option<DateTime>,
}

/// Verso di una chiamata rispetto al proprio interno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtiDirection {
    In,
    Out,
}

/// Stato di una chiamata in corso, per il proprio interno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtiCallState {
    Ringing,
    Talking,
    Held,
    Consulting,
    Transferring,
}

/// L'altra parte di una chiamata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiParty {
    /// `extension`, `external` o `tenant_number`.
    pub kind: String,
    pub number: Option<String>,
    pub name: Option<String>,
}

/// Consultazione aperta dal proprio interno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiConsultation {
    pub to: String,
    pub answered: bool,
}

/// Una chiamata in corso del proprio interno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiCall {
    pub id: String,
    pub direction: CtiDirection,
    pub other: CtiParty,
    pub state: CtiCallState,
    /// L'attesa è stata messa dal proprio interno.
    pub held_by_me: bool,
    pub consultation: Option<CtiConsultation>,
    pub started_at: DateTime,
    pub answered_at: Option<DateTime>,
    /// La chiamata passa dal controllo del centralino e si può comandare.
    pub controllable: bool,
}

/// Panoramica della pagina (spec §9.1).
#[derive(Debug, Clone, PartialEq)]
pub struct CtiOverview {
    pub extension: Option<OwnExtension>,
    /// Stato dal bus degli eventi.
    pub state: Option<ExtensionStateData>,
    /// Il bus è raggiungibile e lo stato è aggiornato.
    pub available: bool,
    pub presence: Option<PresenceView>,
    pub calls: Vec<CtiCall>,
    /// Messaggi nuovi in segreteria; 0 senza casella.
    pub voicemail_new: u32,
}

/// Argomento di un avviso `changed` del WebSocket (§10.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Topic {
    Calls,
    Extension,
    Presence,
}

impl Topic {
    /// Nome nel messaggio `changed`.
    pub fn as_str(self) -> &'static str {
        match self {
            Topic::Calls => "calls",
            Topic::Extension => "extension",
            Topic::Presence => "presence",
        }
    }
}

/// Periodo dello storico.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Days7,
    Days30,
    Days90,
    All,
}

impl Period {
    /// `7d`, `30d`, `90d` o `all`; altro: `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "7d" => Some(Period::Days7),
            "30d" => Some(Period::Days30),
            "90d" => Some(Period::Days90),
            "all" => Some(Period::All),
            _ => None,
        }
    }
}

/// Fonte dei contatti.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactSource {
    /// Rubrica aziendale.
    Shared,
    /// Contatti personali dell'utente.
    Personal,
}

impl ContactSource {
    /// `shared` o `personal`; altro: `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "shared" => Some(ContactSource::Shared),
            "personal" => Some(ContactSource::Personal),
            _ => None,
        }
    }
}

/// Filtri dello storico personale, già convalidati.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryQuery {
    pub period: Period,
    pub direction: Option<Direction>,
    pub outcome: Option<OutcomeKind>,
    pub search: String,
    /// Cursore opaco di `search_page`.
    pub after: Option<String>,
}

/// Una chiamata dello storico personale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiHistoryRow {
    pub id: String,
    pub started_at: DateTime,
    pub direction_for_me: CtiDirection,
    pub other: CtiParty,
    pub outcome: OutcomeKind,
    pub talk_s: u32,
    /// Il numero per «Richiama»; `None`: non componibile.
    pub dialable: Option<String>,
}

/// Un messaggio della propria segreteria.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiMessage {
    pub id: String,
    pub new: bool,
    pub caller: Option<CtiParty>,
    /// Ricevuto (millisecondi Unix).
    pub received_ms: i64,
    pub duration_s: u32,
    pub dialable: Option<String>,
}

/// La propria segreteria.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtiVoicemail {
    /// Casella assente o spenta: `false`, senza errore.
    pub enabled: bool,
    pub messages: Vec<CtiMessage>,
}

/// Una pagina di contatti.
#[derive(Debug, Clone, PartialEq)]
pub struct CtiContacts {
    /// `false`: la rubrica aziendale non è pubblicata sui telefoni.
    pub available: bool,
    pub items: Vec<Contact>,
    pub next_after: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_have_wire_names() {
        assert_eq!(Topic::Calls.as_str(), "calls");
        assert_eq!(Topic::Extension.as_str(), "extension");
        assert_eq!(Topic::Presence.as_str(), "presence");
    }

    #[test]
    fn period_and_source_parse_only_known_values() {
        assert_eq!(Period::parse("7d"), Some(Period::Days7));
        assert_eq!(Period::parse("30d"), Some(Period::Days30));
        assert_eq!(Period::parse("90d"), Some(Period::Days90));
        assert_eq!(Period::parse("all"), Some(Period::All));
        assert_eq!(Period::parse(""), None);
        assert_eq!(Period::parse("1y"), None);
        assert_eq!(ContactSource::parse("shared"), Some(ContactSource::Shared));
        assert_eq!(
            ContactSource::parse("personal"),
            Some(ContactSource::Personal)
        );
        assert_eq!(ContactSource::parse("Shared"), None);
        assert_eq!(ContactSource::parse(""), None);
    }
}
