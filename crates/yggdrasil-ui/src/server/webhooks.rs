//! Tipi e server function dei webhook delle applicazioni del tenant (Fase 4,
//! pezzo 9): sezione «Webhook» della scheda dell'applicazione e pagina
//! `/{t}/admin/applications/{id}/webhooks/{webhook_id}`, e operazioni della
//! TUI (che passano dalle stesse funzioni di [`WebhooksBackend`]).
//!
//! Le regole (spec §8-§12) stanno tutte in `services::webhooks` del server:
//! qui e nel backend solo la guardia di rotta, la conversione dei campi e le
//! viste. Quello che chi guarda può fare ([`WebhookDetail::can_act`],
//! [`WebhooksView::can_act`], [`DeliveryDetailView::can_retry`],
//! [`EventChoice::allowed`]) lo calcola il servizio, così la pagina mostra
//! solo ciò che il servizio accetterebbe.
//!
//! Il segreto esce una volta sola, in [`CreatedSecretView::secret`] della
//! creazione e della rotazione, e non compare mai nel `Debug`; il corpo di
//! una consegna solo in [`DeliveryDetailView::payload`] e solo se chi legge
//! può vederlo. Nessun argomento delle server function porta segreti.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Un webhook come lo mostrano elenco e TUI: mai il segreto né l'URL intero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct WebhookRow {
    pub id: String,
    /// Origine e percorso accorciato ([`crate::webhooks::url_display`]).
    pub url_display: String,
    /// Tipi del catalogo che il webhook riceve adesso (indicati da `events`
    /// e permessi all'applicazione).
    pub events_count: u32,
    /// Gruppi di quei tipi (`call`, `extension`, …), senza doppioni.
    pub groups: Vec<String>,
    /// `active`, `disabled` o `suspended`.
    pub status: String,
    /// Ultima consegna riuscita o fallita (secondi Unix; le prove escluse).
    pub last_delivery_at: Option<i64>,
    pub last_delivery_ok: Option<bool>,
}

/// Un tipo di evento del catalogo, con quello che l'applicazione può avere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventChoice {
    pub name: String,
    /// I permessi dell'applicazione concedono il tipo.
    pub allowed: bool,
    /// Perché non è permesso (per la `FieldDescription`).
    pub reason: Option<String>,
}

/// Sezione «Webhook» della scheda dell'applicazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhooksView {
    pub webhooks: Vec<WebhookRow>,
    /// Tutti i tipi del catalogo, nell'ordine del catalogo.
    pub choices: Vec<EventChoice>,
    /// Chi guarda può creare, modificare ed eliminare i webhook
    /// dell'applicazione (stessa regola dei token).
    pub can_act: bool,
}

/// Il webhook con tutto quello che serve a modificarlo.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookDetail {
    pub row: WebhookRow,
    pub application_name: String,
    /// L'URL com'è salvato: serve a modificarlo (la lista non lo mostra
    /// intero).
    pub url: String,
    pub description: Option<String>,
    /// I nomi come salvati (`*`, `call.*`, tipi esatti).
    pub events: Vec<String>,
    pub enabled: bool,
    /// Istante della sospensione automatica (secondi Unix).
    pub suspended_at: Option<i64>,
    /// Fine del periodo in cui vale anche il segreto precedente.
    pub previous_secret_expires_at: Option<i64>,
    pub choices: Vec<EventChoice>,
    pub can_act: bool,
}

/// Dati di un webhook nuovo.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookInput {
    pub url: String,
    /// Vuota: nessuna descrizione.
    pub description: String,
    pub events: Vec<String>,
}

/// Dati di un webhook come si vogliono dopo la modifica. `enabled`: solo se
/// l'interruttore cambia, o `Some(true)` con «Riattiva» (che toglie anche la
/// sospensione); `None` lascia lo stato com'è.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookUpdateInput {
    pub url: String,
    /// Vuota: nessuna descrizione.
    pub description: String,
    pub events: Vec<String>,
    pub enabled: Option<bool>,
}

// `Debug` a mano: l'URL intero può portare query e credenziali, quindi
// nel `Debug` c'è solo la forma breve (schema, host e percorso).
impl std::fmt::Debug for WebhookDetail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookDetail")
            .field("row", &self.row)
            .field("application_name", &self.application_name)
            .field("url", &crate::webhooks::url_display(&self.url))
            .field("description", &self.description)
            .field("events", &self.events)
            .field("enabled", &self.enabled)
            .field("suspended_at", &self.suspended_at)
            .field(
                "previous_secret_expires_at",
                &self.previous_secret_expires_at,
            )
            .field("choices", &self.choices)
            .field("can_act", &self.can_act)
            .finish()
    }
}

impl std::fmt::Debug for WebhookInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookInput")
            .field("url", &crate::webhooks::url_display(&self.url))
            .field("description", &self.description)
            .field("events", &self.events)
            .finish()
    }
}

impl std::fmt::Debug for WebhookUpdateInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookUpdateInput")
            .field("url", &crate::webhooks::url_display(&self.url))
            .field("description", &self.description)
            .field("events", &self.events)
            .field("enabled", &self.enabled)
            .finish()
    }
}

/// Webhook con il segreto appena creato o ruotato: esce solo in questa
/// risposta.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedSecretView {
    pub webhook: WebhookRow,
    pub secret: String,
}

/// Senza il segreto.
impl std::fmt::Debug for CreatedSecretView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedSecretView")
            .field("webhook", &self.webhook)
            .field("secret", &"<nascosto>")
            .finish()
    }
}

/// Una consegna nel registro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct DeliveryRow {
    pub id: String,
    /// `event` o `ping`.
    pub kind: String,
    /// Tipo dell'evento, o `webhook.ping`.
    pub event_type: String,
    /// `pending`, `delivered`, `failed`, `dropped` o `cancelled`.
    pub status: String,
    pub created_at: i64,
    pub next_attempt_at: Option<i64>,
    pub attempts_count: u32,
    /// Ultimo tentativo: codice HTTP e codice d'errore (spec §9.4).
    pub last_status_code: Option<u16>,
    pub last_error: Option<String>,
}

/// Un tentativo di una consegna.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptView {
    pub at: i64,
    pub duration_ms: u64,
    pub status_code: Option<u16>,
    pub error: Option<String>,
}

/// Dettaglio di una consegna.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryDetailView {
    pub row: DeliveryRow,
    pub attempts: Vec<AttemptView>,
    /// Motivo della chiusura (`webhook_disabled`, `forbidden`, …).
    pub error: Option<String>,
    /// La busta in JSON a capo: solo se chi legge può vederla.
    pub payload: Option<String>,
    pub payload_hidden: bool,
    /// Si può ritentare: consegna fallita, scartata o annullata e chi
    /// guarda può agire sull'applicazione.
    pub can_retry: bool,
}

/// Senza la busta, che può portare numeri.
impl std::fmt::Debug for DeliveryDetailView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeliveryDetailView")
            .field("row", &self.row)
            .field("attempts", &self.attempts)
            .field("error", &self.error)
            .field("payload", &self.payload.as_ref().map(|_| "<omesso>"))
            .field("payload_hidden", &self.payload_hidden)
            .field("can_retry", &self.can_retry)
            .finish()
    }
}

/// Una pagina del registro delle consegne, dalla più recente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveriesPage {
    pub items: Vec<DeliveryRow>,
    /// Cursore della pagina successiva (`after` di [`ui_webhooks_deliveries`]).
    pub next_after: Option<String>,
}

/// I nomi degli eventi come il campo delle server function: separati da
/// virgola, senza voci vuote.
pub fn events_field(events: &[String]) -> String {
    events.join(",")
}

/// Inverso di [`events_field`].
pub fn events_of(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// Il campo `enabled` di una modifica: vuoto (invariato), `true` o `false`.
pub fn enabled_field(enabled: Option<bool>) -> String {
    match enabled {
        None => String::new(),
        Some(true) => "true".to_string(),
        Some(false) => "false".to_string(),
    }
}

/// Inverso di [`enabled_field`]; un altro testo è l'errore del campo.
#[cfg(any(feature = "ssr", test))]
fn enabled_of(text: &str) -> Result<Option<bool>, ManageError> {
    match text.trim() {
        "" => Ok(None),
        "true" => Ok(Some(true)),
        "false" => Ok(Some(false)),
        _ => Err(ManageError::at("enabled", super::manage::INVALID_VALUE)),
    }
}

// ------------------------------------------------------------ backend ----

#[cfg(feature = "ssr")]
pub use backend::WebhooksBackend;

#[cfg(feature = "ssr")]
mod backend {
    use super::*;
    use crate::server::manage::ManageFuture;

    /// Implementazione lato server, nel [`crate::server::ManageBackend`]:
    /// una funzione per server function, con lo stesso nome; il primo
    /// argomento è il tenant, il secondo l'id dell'applicazione.
    #[derive(Debug, Clone, Copy)]
    pub struct WebhooksBackend {
        pub ui_webhooks_list: fn(String, String) -> ManageFuture<WebhooksView>,
        /// Tenant, applicazione e webhook.
        pub ui_webhooks_get: fn(String, String, String) -> ManageFuture<WebhookDetail>,
        pub ui_webhooks_create: fn(String, String, WebhookInput) -> ManageFuture<CreatedSecretView>,
        pub ui_webhooks_update:
            fn(String, String, String, WebhookUpdateInput) -> ManageFuture<WebhookDetail>,
        pub ui_webhooks_delete: fn(String, String, String) -> ManageFuture<()>,
        /// Tenant, applicazione, webhook e `keep_previous`.
        pub ui_webhooks_rotate_secret:
            fn(String, String, String, bool) -> ManageFuture<CreatedSecretView>,
        pub ui_webhooks_ping: fn(String, String, String) -> ManageFuture<DeliveryDetailView>,
        /// Tenant, applicazione, webhook, filtro `status` (vuoto: tutti) e
        /// cursore `after` (vuoto: la prima pagina).
        pub ui_webhooks_deliveries:
            fn(String, String, String, String, String) -> ManageFuture<DeliveriesPage>,
        /// Tenant, applicazione, webhook e consegna.
        pub ui_webhooks_delivery:
            fn(String, String, String, String) -> ManageFuture<DeliveryDetailView>,
        pub ui_webhooks_delivery_retry:
            fn(String, String, String, String) -> ManageFuture<DeliveryDetailView>,
    }
}

#[cfg(feature = "ssr")]
fn backend() -> Result<WebhooksBackend, ManageError> {
    Ok(super::manage::manage_backend()?.webhooks)
}

// --------------------------------------------------- server function ----

/// Webhook dell'applicazione `app_id`, con i tipi di evento scelti e quello
/// che chi guarda può fare. `Applications: Lettura`.
#[server(prefix = "/api", endpoint = "ui_webhooks_list")]
pub async fn ui_webhooks_list(tenant: String, app_id: String) -> Result<WebhooksView, ManageError> {
    (backend()?.ui_webhooks_list)(tenant, app_id).await
}

/// Un webhook (mai il segreto). `Applications: Lettura`.
#[server(prefix = "/api", endpoint = "ui_webhooks_get")]
pub async fn ui_webhooks_get(
    tenant: String,
    app_id: String,
    webhook_id: String,
) -> Result<WebhookDetail, ManageError> {
    (backend()?.ui_webhooks_get)(tenant, app_id, webhook_id).await
}

/// Webhook nuovo; `events` come `call.*,extension.state`. L'unica risposta,
/// con la rotazione, che porta il segreto. `Applications: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_webhooks_create")]
pub async fn ui_webhooks_create(
    tenant: String,
    app_id: String,
    url: String,
    #[server(default)] description: String,
    events: String,
) -> Result<CreatedSecretView, ManageError> {
    let input = WebhookInput {
        url,
        description,
        events: events_of(&events),
    };
    (backend()?.ui_webhooks_create)(tenant, app_id, input).await
}

/// Indirizzo, descrizione, eventi e, se cambia, lo stato (`true`, `false` o
/// vuoto per lasciarlo). `Applications: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_webhooks_update")]
pub async fn ui_webhooks_update(
    tenant: String,
    app_id: String,
    webhook_id: String,
    url: String,
    #[server(default)] description: String,
    events: String,
    #[server(default)] enabled: String,
) -> Result<WebhookDetail, ManageError> {
    let input = WebhookUpdateInput {
        url,
        description,
        events: events_of(&events),
        enabled: enabled_of(&enabled)?,
    };
    (backend()?.ui_webhooks_update)(tenant, app_id, webhook_id, input).await
}

/// Elimina il webhook e le sue consegne. `Applications: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_webhooks_delete")]
pub async fn ui_webhooks_delete(
    tenant: String,
    app_id: String,
    webhook_id: String,
) -> Result<(), ManageError> {
    (backend()?.ui_webhooks_delete)(tenant, app_id, webhook_id).await
}

/// Ruota il segreto; con `keep_previous` il vecchio vale ancora 24 ore.
/// `Applications: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_webhooks_rotate_secret")]
pub async fn ui_webhooks_rotate_secret(
    tenant: String,
    app_id: String,
    webhook_id: String,
    keep_previous: bool,
) -> Result<CreatedSecretView, ManageError> {
    (backend()?.ui_webhooks_rotate_secret)(tenant, app_id, webhook_id, keep_previous).await
}

/// Prova: un tentativo sincrono con la busta `webhook.ping`.
/// `Applications: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_webhooks_ping")]
pub async fn ui_webhooks_ping(
    tenant: String,
    app_id: String,
    webhook_id: String,
) -> Result<DeliveryDetailView, ManageError> {
    (backend()?.ui_webhooks_ping)(tenant, app_id, webhook_id).await
}

/// Registro delle consegne, dalla più recente: `status` filtra (vuoto:
/// tutte), `after` è il cursore (vuoto: la prima pagina).
/// `Applications: Lettura`.
#[server(prefix = "/api", endpoint = "ui_webhooks_deliveries")]
pub async fn ui_webhooks_deliveries(
    tenant: String,
    app_id: String,
    webhook_id: String,
    #[server(default)] status: String,
    #[server(default)] after: String,
) -> Result<DeliveriesPage, ManageError> {
    (backend()?.ui_webhooks_deliveries)(tenant, app_id, webhook_id, status, after).await
}

/// Dettaglio di una consegna; il corpo solo con `Dati personali` o se è la
/// busta mascherata. `Applications: Lettura`.
#[server(prefix = "/api", endpoint = "ui_webhooks_delivery")]
pub async fn ui_webhooks_delivery(
    tenant: String,
    app_id: String,
    webhook_id: String,
    delivery_id: String,
) -> Result<DeliveryDetailView, ManageError> {
    (backend()?.ui_webhooks_delivery)(tenant, app_id, webhook_id, delivery_id).await
}

/// Rimette in coda una consegna fallita, scartata o annullata.
/// `Applications: Scrittura`.
#[server(prefix = "/api", endpoint = "ui_webhooks_delivery_retry")]
pub async fn ui_webhooks_delivery_retry(
    tenant: String,
    app_id: String,
    webhook_id: String,
    delivery_id: String,
) -> Result<DeliveryDetailView, ManageError> {
    (backend()?.ui_webhooks_delivery_retry)(tenant, app_id, webhook_id, delivery_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> WebhookRow {
        WebhookRow {
            id: "w1".to_string(),
            url_display: "https://crm.example.com/hook".to_string(),
            events_count: 3,
            groups: vec!["call".to_string()],
            status: "active".to_string(),
            last_delivery_at: None,
            last_delivery_ok: None,
        }
    }

    #[test]
    fn url_carrying_types_debug_without_query_or_credentials() {
        let url = "https://utente:password@crm.example.com/hook?token=querysegreta".to_string();
        let detail = WebhookDetail {
            row: row(),
            application_name: "crm".to_string(),
            url: url.clone(),
            description: None,
            events: vec!["*".to_string()],
            enabled: true,
            suspended_at: None,
            previous_secret_expires_at: None,
            choices: Vec::new(),
            can_act: true,
        };
        let input = WebhookInput {
            url: url.clone(),
            ..WebhookInput::default()
        };
        let update = WebhookUpdateInput {
            url,
            ..WebhookUpdateInput::default()
        };
        for debug in [
            format!("{detail:?}"),
            format!("{input:?}"),
            format!("{update:?}"),
        ] {
            for forbidden in ["querysegreta", "token=", "password", "utente"] {
                assert!(!debug.contains(forbidden), "{forbidden} in {debug}");
            }
            assert!(debug.contains("crm.example.com"), "{debug}");
        }
    }

    #[test]
    fn created_secret_debug_hides_secret() {
        let created = CreatedSecretView {
            webhook: row(),
            secret: "whsec_segretissimo".to_string(),
        };
        let debug = format!("{created:?}");
        assert!(!debug.contains("segretissimo"), "{debug}");
        assert!(debug.contains("<nascosto>"), "{debug}");
    }

    #[test]
    fn delivery_debug_hides_the_payload() {
        let detail = DeliveryDetailView {
            row: DeliveryRow {
                id: "d1".to_string(),
                kind: "event".to_string(),
                event_type: "call.started".to_string(),
                status: "failed".to_string(),
                created_at: 0,
                next_attempt_at: None,
                attempts_count: 1,
                last_status_code: Some(500),
                last_error: Some("http_status".to_string()),
            },
            attempts: Vec::new(),
            error: None,
            payload: Some("{\"numero\":\"+39021234567\"}".to_string()),
            payload_hidden: false,
            can_retry: true,
        };
        let debug = format!("{detail:?}");
        assert!(!debug.contains("39021234567"), "{debug}");
    }

    #[test]
    fn form_fields_round_trip() {
        let events = vec!["call.*".to_string(), "extension.state".to_string()];
        assert_eq!(events_of(&events_field(&events)), events);
        assert_eq!(events_of(" , ,"), Vec::<String>::new());
        for enabled in [None, Some(true), Some(false)] {
            assert_eq!(enabled_of(&enabled_field(enabled)).unwrap(), enabled);
        }
        assert_eq!(
            enabled_of("forse").unwrap_err().field.as_deref(),
            Some("enabled")
        );
    }
}
