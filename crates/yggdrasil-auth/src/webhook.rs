//! Webhook delle applicazioni (spec Fase 4, pezzo 9, §18): documenti salvati
//! nel DB del tenant, nomi delle collezioni e degli indici. Le regole (limiti,
//! permessi, rotazione del segreto) stanno nel servizio del server.
//!
//! Il segreto e il corpo di una consegna non compaiono mai in un `Debug`; dell'URL
//! si mostra la sola origine (la query o il percorso possono portare un
//! token).

use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};

/// Collezione dei webhook nel DB del tenant (`_id` = id del webhook).
pub const WEBHOOKS_COLLECTION: &str = "webhooks";
/// Collezione delle consegne nel DB del tenant (`_id` = id della consegna).
pub const WEBHOOK_DELIVERIES_COLLECTION: &str = "webhook_deliveries";

/// Indice dei webhook per applicazione.
pub const WEBHOOK_APP_INDEX: &str = "app_id_1";
/// Indice del registro delle consegne: per webhook, dalla più recente.
pub const DELIVERY_REGISTRY_INDEX: &str = "webhook_id_1_created_at_-1__id_-1";
/// Indice della ripresa all'avvio: consegne per stato e prossimo tentativo.
pub const DELIVERY_PENDING_INDEX: &str = "status_1_next_attempt_at_1";
/// Indice del conteggio delle consegne in attesa per webhook.
pub const DELIVERY_WEBHOOK_STATUS_INDEX: &str = "webhook_id_1_status_1";
/// Indice TTL sulla data di creazione delle consegne.
pub const DELIVERY_TTL_INDEX: &str = "created_at_1";
/// Conservazione delle consegne: 7 giorni dalla creazione.
pub const DELIVERY_TTL_SECONDS: i64 = 604_800;

/// Origine (`schema://host[:porta]`) di un URL, senza credenziali, percorso,
/// query né frammento. Per i `Debug`: un testo che non è un URL assoluto
/// diventa `<non valido>`.
fn origin_of(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return "<non valido>".to_string();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    format!("{scheme}://{host}")
}

/// Webhook di un'applicazione.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct WebhookDoc {
    /// Uuid v4 come stringa.
    #[serde(rename = "_id")]
    pub id: String,
    pub app_id: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Tipi di evento (anche `call.*`), 1-20 senza doppioni.
    pub events: Vec<String>,
    pub enabled: bool,
    /// `whsec_<base64>`, mostrato una sola volta alla creazione e alla
    /// rotazione.
    pub secret: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_secret_expires_at: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspended_at: Option<DateTime>,
    #[serde(default)]
    pub consecutive_failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_success_at: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_failure_at: Option<DateTime>,
    pub created_at: DateTime,
    /// Nome d'attore di chi l'ha creato.
    pub created_by: String,
    pub updated_at: DateTime,
}

/// Senza i segreti e con la sola origine dell'URL.
impl std::fmt::Debug for WebhookDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookDoc")
            .field("id", &self.id)
            .field("app_id", &self.app_id)
            .field("origin", &origin_of(&self.url))
            .field("description", &self.description)
            .field("events", &self.events)
            .field("enabled", &self.enabled)
            .field("secret", &"***")
            .field(
                "previous_secret",
                &self.previous_secret.as_ref().map(|_| "***"),
            )
            .field(
                "previous_secret_expires_at",
                &self.previous_secret_expires_at,
            )
            .field("suspended_at", &self.suspended_at)
            .field("consecutive_failures", &self.consecutive_failures)
            .field("last_success_at", &self.last_success_at)
            .field("last_failure_at", &self.last_failure_at)
            .field("created_at", &self.created_at)
            .field("created_by", &self.created_by)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

/// Origine della consegna.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryKind {
    /// Evento del bus.
    Event,
    /// Prova (`webhook.ping`).
    Ping,
}

impl DeliveryKind {
    /// Valore salvato, uguale alla rappresentazione serde.
    pub fn as_str(self) -> &'static str {
        match self {
            DeliveryKind::Event => "event",
            DeliveryKind::Ping => "ping",
        }
    }

    /// Inverso di [`DeliveryKind::as_str`]; `None` per un nome sconosciuto.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "event" => Some(DeliveryKind::Event),
            "ping" => Some(DeliveryKind::Ping),
            _ => None,
        }
    }
}

/// Vista della busta dell'evento: con o senza i numeri esterni.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvelopeView {
    Full,
    Masked,
}

impl EnvelopeView {
    /// Valore salvato, uguale alla rappresentazione serde.
    pub fn as_str(self) -> &'static str {
        match self {
            EnvelopeView::Full => "full",
            EnvelopeView::Masked => "masked",
        }
    }

    /// Inverso di [`EnvelopeView::as_str`]; `None` per un nome sconosciuto.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "full" => Some(EnvelopeView::Full),
            "masked" => Some(EnvelopeView::Masked),
            _ => None,
        }
    }
}

/// Stato di una consegna.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    Pending,
    Delivered,
    Failed,
    Dropped,
    Cancelled,
}

impl DeliveryStatus {
    /// Valore salvato, uguale alla rappresentazione serde.
    pub fn as_str(self) -> &'static str {
        match self {
            DeliveryStatus::Pending => "pending",
            DeliveryStatus::Delivered => "delivered",
            DeliveryStatus::Failed => "failed",
            DeliveryStatus::Dropped => "dropped",
            DeliveryStatus::Cancelled => "cancelled",
        }
    }

    /// Inverso di [`DeliveryStatus::as_str`]; `None` per un nome sconosciuto.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "pending" => Some(DeliveryStatus::Pending),
            "delivered" => Some(DeliveryStatus::Delivered),
            "failed" => Some(DeliveryStatus::Failed),
            "dropped" => Some(DeliveryStatus::Dropped),
            "cancelled" => Some(DeliveryStatus::Cancelled),
            _ => None,
        }
    }
}

/// Un tentativo di consegna.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptDoc {
    pub at: DateTime,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    /// Codice dell'errore (`timeout`, `connect`, `http_status`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Consegna di un evento (o di una prova) a un webhook.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct DeliveryDoc {
    /// Uuid v4 come stringa; è anche l'intestazione `webhook-id`.
    #[serde(rename = "_id")]
    pub id: String,
    pub webhook_id: String,
    pub app_id: String,
    pub kind: DeliveryKind,
    /// Id dell'evento del bus; assente per una prova.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    /// Tipo dell'evento (`call.started`, `webhook.ping`, …).
    #[serde(rename = "type")]
    pub event_type: String,
    pub view: EnvelopeView,
    /// Busta JSON già serializzata, quella che si firma.
    pub body: String,
    pub status: DeliveryStatus,
    /// Codice dell'errore di chiusura (`webhook_missing`, `forbidden`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Al più 20 tentativi conservati.
    #[serde(default)]
    pub attempts: Vec<AttemptDoc>,
    #[serde(default)]
    pub schedule_step: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_attempt_at: Option<DateTime>,
    pub created_at: DateTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<DateTime>,
}

/// Senza il corpo, che porta i dati dell'evento.
impl std::fmt::Debug for DeliveryDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeliveryDoc")
            .field("id", &self.id)
            .field("webhook_id", &self.webhook_id)
            .field("app_id", &self.app_id)
            .field("kind", &self.kind)
            .field("event_id", &self.event_id)
            .field("type", &self.event_type)
            .field("view", &self.view)
            .field("body", &"<omesso>")
            .field("status", &self.status)
            .field("error", &self.error)
            .field("attempts", &self.attempts)
            .field("schedule_step", &self.schedule_step)
            .field("next_attempt_at", &self.next_attempt_at)
            .field("created_at", &self.created_at)
            .field("completed_at", &self.completed_at)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn webhook() -> WebhookDoc {
        let now = mongodb::bson::DateTime::now();
        WebhookDoc {
            id: "w1".to_string(),
            app_id: "a1".to_string(),
            url: "https://u:p@crm.example.com:8443/hook/seg?k=f4kquery#frag".to_string(),
            description: None,
            events: vec!["call.*".to_string()],
            enabled: true,
            secret: "whsec_SEGRETO-CORRENTE".to_string(),
            previous_secret: Some("whsec_SEGRETO-VECCHIO".to_string()),
            previous_secret_expires_at: Some(now),
            suspended_at: None,
            consecutive_failures: 0,
            last_success_at: None,
            last_failure_at: None,
            created_at: now,
            created_by: "u1".to_string(),
            updated_at: now,
        }
    }

    #[test]
    fn debug_hides_secrets_and_body() {
        let text = format!("{:?}", webhook());
        for hidden in [
            "SEGRETO-CORRENTE",
            "SEGRETO-VECCHIO",
            "f4kquery",
            "seg",
            "u:p",
            "frag",
        ] {
            assert!(!text.contains(hidden), "{hidden} in {text}");
        }
        assert!(text.contains("https://crm.example.com:8443"), "{text}");
        assert!(text.contains("***"), "{text}");

        let now = mongodb::bson::DateTime::now();
        let delivery = DeliveryDoc {
            id: "d1".to_string(),
            webhook_id: "w1".to_string(),
            app_id: "a1".to_string(),
            kind: DeliveryKind::Event,
            event_id: Some("e1".to_string()),
            event_type: "call.started".to_string(),
            view: EnvelopeView::Full,
            body: "{\"numero\":\"+393331234567\"}".to_string(),
            status: DeliveryStatus::Pending,
            error: None,
            attempts: Vec::new(),
            schedule_step: 0,
            next_attempt_at: Some(now),
            created_at: now,
            completed_at: None,
        };
        let text = format!("{delivery:?}");
        assert!(!text.contains("393331234567"), "{text}");
        assert!(text.contains("call.started"), "{text}");
    }

    #[test]
    fn statuses_round_trip() {
        for status in [
            DeliveryStatus::Pending,
            DeliveryStatus::Delivered,
            DeliveryStatus::Failed,
            DeliveryStatus::Dropped,
            DeliveryStatus::Cancelled,
        ] {
            assert_eq!(DeliveryStatus::parse(status.as_str()), Some(status));
            let bson = mongodb::bson::to_bson(&status).unwrap();
            assert_eq!(bson, mongodb::bson::Bson::String(status.as_str().into()));
            let back: DeliveryStatus = mongodb::bson::from_bson(bson).unwrap();
            assert_eq!(back, status);
        }
        assert_eq!(DeliveryStatus::parse("sconosciuto"), None);
        assert_eq!(DeliveryStatus::parse("Pending"), None);
        for kind in [DeliveryKind::Event, DeliveryKind::Ping] {
            assert_eq!(DeliveryKind::parse(kind.as_str()), Some(kind));
        }
        for view in [EnvelopeView::Full, EnvelopeView::Masked] {
            assert_eq!(EnvelopeView::parse(view.as_str()), Some(view));
        }
        assert_eq!(DeliveryKind::parse("x"), None);
        assert_eq!(EnvelopeView::parse("x"), None);
    }

    #[test]
    fn documents_round_trip_through_bson() {
        let doc = webhook();
        let bson = mongodb::bson::to_document(&doc).unwrap();
        assert_eq!(bson.get_str("_id").unwrap(), "w1");
        let back: WebhookDoc = mongodb::bson::from_document(bson).unwrap();
        assert_eq!(back.secret, doc.secret);
        assert_eq!(back.events, doc.events);
    }
}
