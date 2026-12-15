//! Registrazioni delle chiamate: l'origine, le righe dell'elenco con lo
//! spazio usato e le impostazioni, come le manda il servizio al pannello e
//! alla TUI.
//!
//! `RecordingOrigin` è anche nei corpi della REST; le altre viste no (la v1
//! ha la sua `RecordingView`, con le date in RFC 3339).

use serde::{Deserialize, Serialize};

/// Cosa ha avviato la registrazione: una regola (con id e nome dell'oggetto)
/// o il tasto in chiamata (con l'interno).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecordingOrigin {
    InboundRoute { id: String, name: String },
    OutboundRoute { id: String, name: String },
    Queue { id: String, name: String },
    Extension { number: String },
    OnDemand { extension: String },
    Conference { id: String, name: String },
}

/// Tipo di origine, per il filtro dell'elenco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingOriginKind {
    InboundRoute,
    OutboundRoute,
    Queue,
    Extension,
    OnDemand,
    Conference,
}

impl RecordingOriginKind {
    /// Valore salvato nel database, identico a quello di serde.
    pub fn as_storage_str(self) -> &'static str {
        match self {
            Self::InboundRoute => "inbound_route",
            Self::OutboundRoute => "outbound_route",
            Self::Queue => "queue",
            Self::Extension => "extension",
            Self::OnDemand => "on_demand",
            Self::Conference => "conference",
        }
    }
}

impl RecordingOrigin {
    pub fn kind(&self) -> RecordingOriginKind {
        match self {
            Self::InboundRoute { .. } => RecordingOriginKind::InboundRoute,
            Self::OutboundRoute { .. } => RecordingOriginKind::OutboundRoute,
            Self::Queue { .. } => RecordingOriginKind::Queue,
            Self::Extension { .. } => RecordingOriginKind::Extension,
            Self::OnDemand { .. } => RecordingOriginKind::OnDemand,
            Self::Conference { .. } => RecordingOriginKind::Conference,
        }
    }

    /// Nome dell'oggetto che ha avviato la registrazione, o il numero
    /// dell'interno.
    pub fn subject(&self) -> &str {
        match self {
            Self::InboundRoute { name, .. }
            | Self::OutboundRoute { name, .. }
            | Self::Queue { name, .. }
            | Self::Conference { name, .. } => name,
            Self::Extension { number } => number,
            Self::OnDemand { extension } => extension,
        }
    }

    /// `true` se l'ha avviata il tasto in chiamata.
    pub fn is_on_demand(&self) -> bool {
        matches!(self, Self::OnDemand { .. })
    }
}

/// Una registrazione come la vede chi ha il permesso: senza percorso del
/// file, con i numeri esterni completi o censurati.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingView {
    pub id: String,
    /// Chiamata del registro a cui appartiene.
    pub linkedid: String,
    pub origin: RecordingOrigin,
    pub started_ms: i64,
    pub ended_ms: i64,
    pub duration_s: u32,
    pub size_bytes: u64,
    pub caller: String,
    pub called: String,
    /// Interni coinvolti.
    pub extensions: Vec<String>,
    /// Il file non c'è più sul disco: resta nell'elenco finché scade.
    pub missing: bool,
}

/// Una pagina dell'elenco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingsPage {
    pub recordings: Vec<RecordingView>,
    pub has_more: bool,
    /// Spazio occupato da tutte le registrazioni del tenant (somma delle
    /// dimensioni nei metadati), non solo da questa pagina.
    pub used_bytes: u64,
}

/// Impostazioni delle registrazioni del tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingSettings {
    pub retention_days: u16,
    /// Audio dell'avviso dalla libreria; assente: un bip.
    pub announce_sound: Option<String>,
}

/// Risposta di `RecordingsList` sul canale della TUI: la prima pagina delle
/// registrazioni, lo spazio usato e le impostazioni.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RecordingsOverview {
    pub recordings: Vec<RecordingView>,
    /// Ce ne sono altre oltre la pagina.
    pub has_more: bool,
    pub used_bytes: u64,
    pub retention_days: u16,
    /// Audio dell'avviso del tenant; assente: un bip.
    pub announce_sound: Option<String>,
}

impl RecordingsOverview {
    /// La pagina e le impostazioni insieme, nell'ordine dei campi di oggi.
    pub fn new(page: RecordingsPage, settings: RecordingSettings) -> Self {
        Self {
            recordings: page.recordings,
            has_more: page.has_more,
            used_bytes: page.used_bytes,
            retention_days: settings.retention_days,
            announce_sound: settings.announce_sound,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `as_storage_str` è il nome serde di ogni tipo, e `kind` lo dà giusto.
    #[test]
    fn storage_str_matches_serde() -> Result<(), serde_json::Error> {
        let origins = [
            RecordingOrigin::InboundRoute {
                id: "i".into(),
                name: "n".into(),
            },
            RecordingOrigin::OutboundRoute {
                id: "i".into(),
                name: "n".into(),
            },
            RecordingOrigin::Queue {
                id: "i".into(),
                name: "n".into(),
            },
            RecordingOrigin::Extension { number: "n".into() },
            RecordingOrigin::OnDemand {
                extension: "n".into(),
            },
            RecordingOrigin::Conference {
                id: "i".into(),
                name: "n".into(),
            },
        ];
        for origin in origins {
            let kind = origin.kind();
            assert_eq!(
                serde_json::to_value(kind)?,
                serde_json::Value::from(kind.as_storage_str())
            );
            assert_eq!(
                serde_json::to_value(&origin)?["kind"],
                kind.as_storage_str()
            );
            assert_eq!(origin.subject(), "n");
        }
        Ok(())
    }
}
