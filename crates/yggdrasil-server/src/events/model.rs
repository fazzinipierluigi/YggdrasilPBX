//! Busta e dati degli eventi. La busta è anche il corpo dei webhook del
//! pezzo 9; sul WebSocket viaggia dentro `{"type": "event", "event": …}`.
//! I dati delle chiamate riusano le viste dello storico ([`PartyView`],
//! [`StepView`]): stessi campi e stessi mascheramenti.

use serde::Serialize;
use utoipa::ToSchema;
use yggdrasil_telephony::cdr::record::{Direction, OutcomeKind};
use yggdrasil_telephony::presence::{PresenceSource, PresenceStatus};

use crate::api_v1::cdr::{PartyView, StepView};

/// Un evento: `{"id", "type", "at", "tenant", "data"}`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EventEnvelope {
    /// Opaco per il client, crescente nel processo (`<boot>-<seq>`).
    pub id: String,
    /// Tipo del catalogo (`call.ringing`, `extension.state`, ...).
    #[serde(rename = "type")]
    pub kind: String,
    /// Istante dell'evento, RFC 3339 in UTC.
    pub at: String,
    /// Slug del tenant.
    pub tenant: String,
    /// Dati del tipo: [`CallEventData`] per `call.*`,
    /// [`ExtensionStateData`] per `extension.state`,
    /// [`PresenceChangedData`] per `presence.changed`.
    #[schema(value_type = Object)]
    pub data: serde_json::Value,
}

/// La chiamata come la vede lo storico in quell'istante.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CallEventView {
    /// `linkedid`: l'`id` del record dello storico alla fine.
    pub id: String,
    /// `inbound`, `outbound` o `internal` (stima dello storico in
    /// quell'istante).
    #[schema(value_type = String)]
    pub direction: Direction,
    /// RFC 3339.
    pub started_at: String,
    /// RFC 3339; `null` finché nessuno risponde.
    pub answered_at: Option<String>,
    pub caller: PartyView,
    pub callee: PartyView,
    /// Interno che ha risposto.
    pub answered_by: Option<String>,
    /// Interni che hanno lasciato la chiamata trasferendola e non ci sono
    /// tornati (nessun trasferimento o squillo successivo verso di loro).
    /// `caller`, `callee` e `answered_by` restano quelli dello storico: chi
    /// è in questo elenco non è più una parte della chiamata in corso.
    pub transferred_out: Vec<String>,
    /// Interni che hanno ricevuto la chiamata da un trasferimento (cieco o
    /// con consultazione) e non l'hanno trasferita a loro volta: sono parti
    /// della chiamata in corso anche se non sono `caller`, `callee` o
    /// `answered_by`.
    pub transferred_in: Vec<String>,
    /// RFC 3339; solo in `call.ended`, prima `null`.
    pub ended_at: Option<String>,
    /// Solo in `call.ended`, prima `null`.
    pub total_ms: Option<i64>,
    /// Solo in `call.ended`, prima `null`.
    pub talk_ms: Option<i64>,
    /// Solo in `call.ended`, prima `null`.
    #[schema(value_type = Option<String>)]
    pub outcome: Option<OutcomeKind>,
    /// Solo in `call.ended`, prima `null`.
    pub incomplete: Option<bool>,
}

/// `data` degli eventi `call.*`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CallEventData {
    pub call: CallEventView,
    /// Il passo nuovo: `ring` in `call.ringing`, `transfer` in
    /// `call.transferred`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<StepView>,
    /// `blind` o `attended`, in `call.transferred`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transfer: Option<String>,
    /// La parte in attesa o ripresa, in `call.held` e `call.resumed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub party: Option<PartyView>,
}

/// Attività di un interno.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionStatus {
    Offline,
    Idle,
    Ringing,
    Busy,
}

/// Dispositivi registrati di un interno (spec 12 §10.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct ExtensionDevices {
    /// Il telefono dell'interno (endpoint `{slug}-{n}`) o la postazione
    /// condivisa che occupa è `online` per Asterisk.
    pub phone: bool,
    /// Il telefono nel browser (endpoint `{slug}-{n}.web`) è `online`.
    pub browser: bool,
}

/// `data` di `extension.state`.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct ExtensionStateData {
    /// Numero dell'interno.
    pub extension: String,
    /// Nome visualizzato dell'interno.
    pub name: String,
    /// Almeno un dispositivo dell'interno è `online` per Asterisk:
    /// `devices.phone || devices.browser`.
    pub registered: bool,
    /// Quali dispositivi sono registrati.
    pub devices: ExtensionDevices,
    pub status: ExtensionStatus,
    /// Un canale dell'interno squilla (anche mentre è occupato).
    pub ringing: bool,
    /// Non disturbare attivo (la copia in MongoDB). Non cambia `status`:
    /// un interno libero in non disturbare è `idle`.
    pub dnd: bool,
    /// Postazione condivisa occupata dall'interno, `null` senza: i suoi
    /// canali e la sua registrazione contano per l'interno.
    pub desk: Option<String>,
}

/// Presenza di un interno nell'istantanea della sottoscrizione a
/// `presence.changed`: la forma di [`PresenceChangedData`] senza `changed`
/// e `source`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PresenceStateData {
    /// Numero dell'interno.
    pub extension: String,
    /// Nome visualizzato dell'interno.
    pub name: String,
    /// Non disturbare attivo.
    pub dnd: bool,
    /// Stato manuale: `available`, `away`, `meeting`, `break`,
    /// `out_of_office`.
    #[schema(value_type = String)]
    pub status: PresenceStatus,
}

/// `data` di `presence.changed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PresenceChangedData {
    /// Numero dell'interno.
    pub extension: String,
    /// Nome visualizzato dell'interno.
    pub name: String,
    /// Non disturbare attuale.
    pub dnd: bool,
    /// Stato manuale attuale.
    #[schema(value_type = String)]
    pub status: PresenceStatus,
    /// Cosa è cambiato: `dnd`, `status` o tutti e due.
    pub changed: Vec<String>,
    /// Origine del cambio: `phone`, `api`, `panel`, `tui`, `sync`.
    #[schema(value_type = String)]
    pub source: PresenceSource,
}

impl PresenceChangedData {
    /// La presenza attuale, senza `changed` e `source`.
    pub fn state(&self) -> PresenceStateData {
        PresenceStateData {
            extension: self.extension.clone(),
            name: self.name.clone(),
            dnd: self.dnd,
            status: self.status,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use yggdrasil_telephony::cdr::record::PartyKind;

    use super::*;

    fn party(number: &str) -> PartyView {
        PartyView {
            kind: PartyKind::Extension,
            number: number.to_string(),
            name: None,
            e164: None,
            country: None,
            contact: None,
        }
    }

    #[test]
    fn open_call_has_null_end_fields_and_omits_absent_extras() {
        let data = CallEventData {
            call: CallEventView {
                id: "1.1".to_string(),
                direction: Direction::Internal,
                started_at: "2026-12-10T09:15:00Z".to_string(),
                answered_at: None,
                caller: party("100"),
                callee: party("101"),
                answered_by: None,
                transferred_out: Vec::new(),
                transferred_in: Vec::new(),
                ended_at: None,
                total_ms: None,
                talk_ms: None,
                outcome: None,
                incomplete: None,
            },
            step: None,
            transfer: None,
            party: None,
        };
        let v = serde_json::to_value(&data).unwrap();
        assert_eq!(v.as_object().unwrap().len(), 1);
        let call = &v["call"];
        for key in [
            "answered_at",
            "answered_by",
            "ended_at",
            "total_ms",
            "talk_ms",
            "outcome",
            "incomplete",
        ] {
            assert_eq!(call[key], json!(null), "{key}");
        }
        assert_eq!(call["direction"], "internal");
    }

    #[test]
    fn envelope_and_extension_state_shapes() {
        let state = ExtensionStateData {
            extension: "101".to_string(),
            name: "Anna".to_string(),
            registered: true,
            devices: ExtensionDevices {
                phone: true,
                browser: false,
            },
            status: ExtensionStatus::Busy,
            ringing: true,
            dnd: true,
            desk: Some("190".to_string()),
        };
        let envelope = EventEnvelope {
            id: "18c-1".to_string(),
            kind: "extension.state".to_string(),
            at: "2026-12-10T09:15:00Z".to_string(),
            tenant: "acme".to_string(),
            data: serde_json::to_value(&state).unwrap(),
        };
        assert_eq!(
            serde_json::to_value(&envelope).unwrap(),
            json!({
                "id": "18c-1", "type": "extension.state", "at": "2026-12-10T09:15:00Z",
                "tenant": "acme",
                "data": {"extension": "101", "name": "Anna", "registered": true,
                    "devices": {"phone": true, "browser": false},
                    "status": "busy", "ringing": true, "dnd": true, "desk": "190"}
            })
        );
    }
}
