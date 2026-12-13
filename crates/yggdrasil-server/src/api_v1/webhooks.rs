//! Webhook delle applicazioni nella v1 (Fase 4, pezzo 9, spec §12): le dieci
//! rotte del tenant stanno in [`ROUTES`], montate da [`super::all_routes`]; il
//! `Doc` è unito da [`super::openapi`]. Gli handler sono sottili sopra
//! [`crate::services::webhooks`].
//!
//! Le letture usano [`V1Tenant`] (un Bearer arriva comunque alla guardia, che
//! chiede `Applications`, non concedibile a un'applicazione: 403); le scritture
//! usano [`V1User`]. Il segreto esce solo dal `201` della creazione e dal `200`
//! della rotazione ([`WebhookCreated`]); la busta di una consegna solo secondo
//! `PersonalData` (spec §12.7). I valori del dominio dei filtri (`status`,
//! `type`) si leggono come stringa e li giudica il servizio: sconosciuti, 422
//! sul campo.

use super::error::ErrorBody;
use super::extract::{V1Caller, V1Json, V1Query, V1Tenant, V1User};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::{double_option, rfc3339, tenant_actor};
use super::{ApiError, V1Route, v1_permission};
use crate::services::events::numbers_visible;
use crate::services::page::{Page, join_key};
use crate::services::webhooks::{
    self as service, CreatedWebhook, DeliveryDetail, DeliverySummary, NewWebhook, WebhookPatch,
    WebhookView,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_auth::webhook::AttemptDoc;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/applications/{id}/webhooks",
        handler: || get(list).route_layer(v1_permission(Module::Applications, Level::Lettura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/applications/{id}/webhooks",
        handler: || post(create).route_layer(v1_permission(Module::Applications, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/applications/{id}/webhooks/{webhook_id}",
        handler: || get(get_one).route_layer(v1_permission(Module::Applications, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/applications/{id}/webhooks/{webhook_id}",
        handler: || {
            patch(update).route_layer(v1_permission(Module::Applications, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/applications/{id}/webhooks/{webhook_id}",
        handler: || {
            delete(delete_one).route_layer(v1_permission(Module::Applications, Level::Scrittura))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/applications/{id}/webhooks/{webhook_id}/secret",
        handler: || {
            post(rotate_secret).route_layer(v1_permission(Module::Applications, Level::Scrittura))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/applications/{id}/webhooks/{webhook_id}/ping",
        handler: || post(ping).route_layer(v1_permission(Module::Applications, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries",
        handler: || {
            get(deliveries).route_layer(v1_permission(Module::Applications, Level::Lettura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}",
        handler: || get(delivery).route_layer(v1_permission(Module::Applications, Level::Lettura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}/retry",
        handler: || post(retry).route_layer(v1_permission(Module::Applications, Level::Scrittura)),
    },
];

declare!(
    Applications,
    Lettura,
    "api_v1.webhooks.list",
    "GET /api/v1/applications/{id}/webhooks"
);
declare!(
    Applications,
    Scrittura,
    "api_v1.webhooks.create",
    "POST /api/v1/applications/{id}/webhooks"
);
declare!(
    Applications,
    Lettura,
    "api_v1.webhooks.read",
    "GET /api/v1/applications/{id}/webhooks/{webhook_id}"
);
declare!(
    Applications,
    Scrittura,
    "api_v1.webhooks.update",
    "PATCH /api/v1/applications/{id}/webhooks/{webhook_id}"
);
declare!(
    Applications,
    Scrittura,
    "api_v1.webhooks.delete",
    "DELETE /api/v1/applications/{id}/webhooks/{webhook_id}"
);
declare!(
    Applications,
    Scrittura,
    "api_v1.webhooks.rotate_secret",
    "POST /api/v1/applications/{id}/webhooks/{webhook_id}/secret"
);
declare!(
    Applications,
    Scrittura,
    "api_v1.webhooks.ping",
    "POST /api/v1/applications/{id}/webhooks/{webhook_id}/ping"
);
declare!(
    Applications,
    Lettura,
    "api_v1.webhooks.deliveries",
    "GET /api/v1/applications/{id}/webhooks/{webhook_id}/deliveries"
);
declare!(
    Applications,
    Lettura,
    "api_v1.webhooks.delivery",
    "GET /api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}"
);
declare!(
    Applications,
    Scrittura,
    "api_v1.webhooks.retry",
    "POST /api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}/retry"
);

/// Descrizione del protocollo, sul tag `webhooks`.
const PROTOCOL: &str = "Un webhook riceve gli eventi dell'applicazione con una richiesta `POST` \
all'URL registrato. Il corpo è la busta dell'evento (`EventEnvelope`: `id`, `type`, `at`, \
`tenant`, `data`), `Content-Type: application/json`. Intestazioni: `webhook-id` (id della \
consegna, uguale in ogni tentativo: chiave di deduplicazione), `webhook-timestamp` (secondi Unix \
dell'invio di questo tentativo), `webhook-signature`, `user-agent: Yggdrasil-Webhooks/<versione>`, \
`yggdrasil-event` (il tipo della busta) e `yggdrasil-attempt` (da 1). La firma segue Standard \
Webhooks: `v1,<base64(HMAC-SHA256(chiave, \"<webhook-id>.<webhook-timestamp>.<corpo>\"))>`, con la \
chiave dei 32 byte decodificati dal segreto `whsec_<base64>`; nelle 24 ore dopo una rotazione che \
tiene il segreto precedente la intestazione porta due firme separate da uno spazio, la nuova per \
prima. Si risponde con uno stato 2xx entro 10 secondi; ogni altro esito (anche 3xx: i redirect non \
si seguono) è ritentato dopo 10 secondi, 1, 5 e 30 minuti, 2, 6 e 12 ore, per 8 tentativi in \
tutto, con una variazione di ±10%; `Retry-After` (secondi, su 429 e 503) allunga l'attesa fino a \
un'ora. Dieci consegne fallite di fila sospendono il webhook (`status: suspended`) finché non si \
riattiva con `PATCH` `enabled: true`. La consegna è almeno una volta: lo stesso `webhook-id` può \
arrivare più di una volta e il destinatario deve deduplicare. Si consiglia di rifiutare una \
`webhook-timestamp` che si discosta di più di 5 minuti e di confrontare le firme a tempo \
costante. Il segreto esce solo nella risposta di creazione e in quella di rotazione.";

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    tags((name = "webhooks", description = PROTOCOL)),
    paths(
        list,
        create,
        get_one,
        update,
        delete_one,
        rotate_secret,
        ping,
        deliveries,
        delivery,
        retry
    ),
    components(schemas(
        WebhookBody,
        WebhookCreated,
        NewWebhookBody,
        WebhookPatchBody,
        RotateSecretBody,
        DeliveryBody,
        DeliveryDetailBody,
        AttemptBody,
        WebhookPingData
    ))
)]
pub struct Doc;

// --- Risorse e corpi ---

/// Webhook come lo vede l'API: mai il segreto.
#[derive(Debug, Serialize, ToSchema)]
pub struct WebhookBody {
    pub id: String,
    pub application_id: String,
    pub url: String,
    pub description: Option<String>,
    /// Nomi sottoscritti, come scritti: tipo esatto, `<gruppo>.*` o `*`.
    pub events: Vec<String>,
    /// I tipi del catalogo che `events` indica e che i permessi attuali
    /// dell'applicazione concedono, nell'ordine del catalogo.
    pub effective_events: Vec<String>,
    pub enabled: bool,
    /// `active`, `disabled` o `suspended`.
    pub status: String,
    /// RFC 3339; istante della sospensione automatica.
    pub suspended_at: Option<String>,
    pub consecutive_failures: u32,
    pub last_success_at: Option<String>,
    pub last_failure_at: Option<String>,
    /// Consegne `pending` di questo webhook.
    pub pending: u64,
    /// Fine del periodo in cui vale anche il segreto precedente.
    pub previous_secret_expires_at: Option<String>,
    /// RFC 3339.
    pub created_at: String,
    pub updated_at: String,
    pub created_by: String,
}

impl From<WebhookView> for WebhookBody {
    fn from(view: WebhookView) -> Self {
        Self {
            id: view.id,
            application_id: view.application_id,
            url: view.url,
            description: view.description,
            events: view.events,
            effective_events: view
                .effective_events
                .into_iter()
                .map(str::to_string)
                .collect(),
            enabled: view.enabled,
            status: match view.status {
                service::WebhookStatus::Active => "active",
                service::WebhookStatus::Disabled => "disabled",
                service::WebhookStatus::Suspended => "suspended",
            }
            .to_string(),
            suspended_at: view.suspended_at.map(rfc3339),
            consecutive_failures: view.consecutive_failures,
            last_success_at: view.last_success_at.map(rfc3339),
            last_failure_at: view.last_failure_at.map(rfc3339),
            pending: view.pending,
            previous_secret_expires_at: view.previous_secret_expires_at.map(rfc3339),
            created_at: rfc3339(view.created_at),
            updated_at: rfc3339(view.updated_at),
            created_by: view.created_by,
        }
    }
}

/// Webhook appena creato o con il segreto ruotato: la risorsa più `secret`,
/// presente solo in queste due risposte.
#[derive(Serialize, ToSchema)]
pub struct WebhookCreated {
    #[serde(flatten)]
    pub webhook: WebhookBody,
    /// `whsec_` più base64 di 32 byte: non sarà più visibile.
    pub secret: String,
}

/// Senza il segreto.
impl std::fmt::Debug for WebhookCreated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookCreated")
            .field("webhook", &self.webhook)
            .field("secret", &"<omesso>")
            .finish()
    }
}

impl From<CreatedWebhook> for WebhookCreated {
    fn from(created: CreatedWebhook) -> Self {
        Self {
            webhook: created.webhook.into(),
            secret: created.secret,
        }
    }
}

/// Corpo della creazione.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewWebhookBody {
    /// `https://…`, o `http://` verso una rete interna aperta; al più 2048
    /// caratteri, senza credenziali né frammento.
    pub url: String,
    /// Al più 200 caratteri; vuota vale assente.
    pub description: Option<String>,
    /// Da 1 a 20 nomi: tipo esatto, `<gruppo>.*` o `*`, senza doppioni.
    pub events: Vec<String>,
    /// Predefinito `true`.
    pub enabled: Option<bool>,
}

/// Corpo della modifica: almeno un campo; `null` solo su `description`
/// (la toglie).
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookPatchBody {
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = String, required = false)]
    pub url: Option<Option<String>>,
    /// `null` toglie la descrizione.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub description: Option<Option<String>>,
    /// Sostituisce l'elenco intero.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Vec<String>, required = false)]
    pub events: Option<Option<Vec<String>>>,
    /// `true` riaccende e toglie la sospensione, anche se era già acceso.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = bool, required = false)]
    pub enabled: Option<Option<bool>>,
}

/// Corpo facoltativo della rotazione del segreto.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RotateSecretBody {
    /// Predefinito `true`: il segreto di prima vale ancora 24 ore.
    pub keep_previous: Option<bool>,
}

/// Un tentativo di consegna.
#[derive(Debug, Serialize, ToSchema)]
pub struct AttemptBody {
    /// RFC 3339.
    pub at: String,
    pub duration_ms: u64,
    pub status_code: Option<u16>,
    /// `timeout`, `connect`, `dns`, `tls`, `redirect`, `http_status`,
    /// `blocked_address`, `insecure_url` o `internal`; `null` se riuscito.
    pub error: Option<String>,
}

impl From<AttemptDoc> for AttemptBody {
    fn from(attempt: AttemptDoc) -> Self {
        Self {
            at: rfc3339(attempt.at),
            duration_ms: attempt.duration_ms,
            status_code: attempt.status_code,
            error: attempt.error,
        }
    }
}

/// Voce del registro delle consegne.
#[derive(Debug, Serialize, ToSchema)]
pub struct DeliveryBody {
    pub id: String,
    pub webhook_id: String,
    /// `event` o `ping`.
    pub kind: String,
    /// Tipo della busta, o `webhook.ping`.
    #[serde(rename = "type")]
    pub event_type: String,
    /// `id` della busta; `null` per una prova.
    pub event_id: Option<String>,
    /// `pending`, `delivered`, `failed`, `dropped` o `cancelled`.
    pub status: String,
    /// `full` o `masked`.
    pub view: String,
    /// RFC 3339.
    pub created_at: String,
    pub next_attempt_at: Option<String>,
    pub completed_at: Option<String>,
    pub attempts_count: u32,
    pub last_attempt: Option<AttemptBody>,
}

impl From<DeliverySummary> for DeliveryBody {
    fn from(summary: DeliverySummary) -> Self {
        Self {
            id: summary.id,
            webhook_id: summary.webhook_id,
            kind: summary.kind.as_str().to_string(),
            event_type: summary.event_type,
            event_id: summary.event_id,
            status: summary.status.as_str().to_string(),
            view: summary.view.as_str().to_string(),
            created_at: rfc3339(summary.created_at),
            next_attempt_at: summary.next_attempt_at.map(rfc3339),
            completed_at: summary.completed_at.map(rfc3339),
            attempts_count: summary.attempts_count,
            last_attempt: summary.last_attempt.map(AttemptBody::from),
        }
    }
}

/// Dettaglio di una consegna: la voce, i tentativi (al più 20), l'errore di
/// chiusura e la busta. Mai intestazioni, firma né risposta del destinatario.
#[derive(Debug, Serialize, ToSchema)]
pub struct DeliveryDetailBody {
    #[serde(flatten)]
    pub delivery: DeliveryBody,
    pub attempts: Vec<AttemptBody>,
    /// `webhook_missing`, `webhook_disabled`, `webhook_suspended`,
    /// `application_disabled`, `forbidden`, …; `null` se non chiusa così.
    pub error: Option<String>,
    /// La busta come oggetto JSON: solo se la consegna è `masked` o se chi
    /// legge ha `PersonalData: Lettura`.
    #[schema(value_type = Option<Object>)]
    pub payload: Option<serde_json::Value>,
    /// `true` se la busta c'è ma chi legge non può vederla.
    pub payload_hidden: bool,
}

impl From<DeliveryDetail> for DeliveryDetailBody {
    fn from(detail: DeliveryDetail) -> Self {
        Self {
            delivery: detail.summary.into(),
            attempts: detail.attempts.into_iter().map(AttemptBody::from).collect(),
            error: detail.error,
            payload: detail.payload,
            payload_hidden: detail.payload_hidden,
        }
    }
}

/// `data` della busta `webhook.ping` (non è nel catalogo: non si sottoscrive).
#[derive(Debug, Serialize, ToSchema)]
pub struct WebhookPingData {
    pub webhook_id: String,
    pub application_id: String,
}

/// Parametri del registro delle consegne.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeliveryListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// `pending`, `delivered`, `failed`, `dropped` o `cancelled`.
    pub status: Option<String>,
    /// Un tipo del catalogo o `webhook.ping`.
    #[serde(rename = "type")]
    #[param(rename = "type")]
    pub event_type: Option<String>,
}

// --- Aiuti ---

/// Chiave di paginazione dei webhook: data di creazione (a larghezza fissa)
/// e id, nell'ordine in cui li dà il servizio.
fn webhook_key(webhook: &WebhookBody) -> String {
    let millis = DateTime::parse_rfc3339_str(&webhook.created_at)
        .map(DateTime::timestamp_millis)
        .unwrap_or_default();
    join_key(&format!("{millis:020}"), &webhook.id)
}

/// `Some(valore)` se presente; `null` su un campo che non lo ammette è 422.
fn not_null<T>(field: &'static str, value: Option<Option<T>>) -> Result<Option<T>, ApiError> {
    match value {
        None => Ok(None),
        Some(Some(value)) => Ok(Some(value)),
        Some(None) => Err(ApiError::invalid_field(
            field,
            format!("Il campo «{field}» non può essere null."),
        )),
    }
}

/// Corpo della rotazione, che può mancare del tutto. Come `V1Json`: JSON
/// sintatticamente rotto 400, dati sbagliati 422 (campo sconosciuto compreso).
fn rotate_body_of(body: &[u8]) -> Result<RotateSecretBody, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(RotateSecretBody::default());
    }
    serde_json::from_slice::<RotateSecretBody>(body).map_err(|error| {
        let (status, field) = if error.is_data() {
            (StatusCode::UNPROCESSABLE_ENTITY, "keep_previous")
        } else {
            (StatusCode::BAD_REQUEST, "body")
        };
        ApiError::new(
            status,
            "validation",
            "Il corpo della richiesta non è valido: solo «keep_previous» (vero o falso).",
        )
        .with_field(field)
    })
}

/// Visibilità dei numeri di chi scrive con la sessione.
fn numbers_visible_to(session: &V1User) -> bool {
    numbers_visible(&V1Caller::Session {
        principal: session.principal.clone(),
        token: String::new(),
    })
}

// --- Handler ---

/// Elenco dei webhook dell'applicazione, dal più vecchio (al più 5).
#[utoipa::path(
    get, path = "/api/v1/applications/{id}/webhooks", tag = "webhooks",
    params(
        ("id" = String, Path, description = "Id dell'applicazione"),
        ListQuery
    ),
    responses(
        (status = 200, body = ListResponse<WebhookBody>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
    V1Query(query): V1Query<ListQuery>,
) -> Result<Json<ListResponse<WebhookBody>>, ApiError> {
    let views = service::list_webhooks(&state, &session.ctx, &id).await?;
    let items: Vec<WebhookBody> = views.into_iter().map(WebhookBody::from).collect();
    Ok(Json(paginate(items, webhook_key, query)?))
}

/// Crea un webhook: il segreto esce solo in questa risposta.
#[utoipa::path(
    post, path = "/api/v1/applications/{id}/webhooks", tag = "webhooks",
    params(("id" = String, Path, description = "Id dell'applicazione")),
    request_body = NewWebhookBody,
    responses(
        (status = 201, body = WebhookCreated,
            headers(("Location" = String, description = "Percorso del webhook"))),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn create(
    State(state): State<AppState>,
    session: V1User,
    Path(id): Path<String>,
    V1Json(body): V1Json<NewWebhookBody>,
) -> Result<Response, ApiError> {
    let new = NewWebhook {
        url: body.url,
        description: body.description,
        events: body.events,
        enabled: body.enabled,
    };
    let created =
        service::create_webhook(&state, &session.ctx, &tenant_actor(&session), &id, new).await?;
    let location = format!("/api/v1/applications/{id}/webhooks/{}", created.webhook.id);
    let mut response = (StatusCode::CREATED, Json(WebhookCreated::from(created))).into_response();
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    Ok(response)
}

/// Dettaglio di un webhook (mai il segreto).
#[utoipa::path(
    get, path = "/api/v1/applications/{id}/webhooks/{webhook_id}", tag = "webhooks",
    params(
        ("id" = String, Path, description = "Id dell'applicazione"),
        ("webhook_id" = String, Path, description = "Id del webhook"),
    ),
    responses(
        (status = 200, body = WebhookBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((id, webhook_id)): Path<(String, String)>,
) -> Result<Json<WebhookBody>, ApiError> {
    let view = service::get_webhook(&state, &session.ctx, &id, &webhook_id).await?;
    Ok(Json(view.into()))
}

/// Modifica URL, descrizione, eventi e stato.
#[utoipa::path(
    patch, path = "/api/v1/applications/{id}/webhooks/{webhook_id}", tag = "webhooks",
    params(
        ("id" = String, Path, description = "Id dell'applicazione"),
        ("webhook_id" = String, Path, description = "Id del webhook"),
    ),
    request_body = WebhookPatchBody,
    responses(
        (status = 200, body = WebhookBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn update(
    State(state): State<AppState>,
    session: V1User,
    Path((id, webhook_id)): Path<(String, String)>,
    V1Json(body): V1Json<WebhookPatchBody>,
) -> Result<Json<WebhookBody>, ApiError> {
    let patch = WebhookPatch {
        url: not_null("url", body.url)?,
        description: body.description,
        events: not_null("events", body.events)?,
        enabled: not_null("enabled", body.enabled)?,
    };
    if patch == WebhookPatch::default() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let view = service::update_webhook(
        &state,
        &session.ctx,
        &tenant_actor(&session),
        &id,
        &webhook_id,
        patch,
    )
    .await?;
    Ok(Json(view.into()))
}

/// Cancella il webhook e il suo registro, anche le consegne `pending`.
#[utoipa::path(
    delete, path = "/api/v1/applications/{id}/webhooks/{webhook_id}", tag = "webhooks",
    params(
        ("id" = String, Path, description = "Id dell'applicazione"),
        ("webhook_id" = String, Path, description = "Id del webhook"),
    ),
    responses(
        (status = 204, description = "Cancellato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn delete_one(
    State(state): State<AppState>,
    session: V1User,
    Path((id, webhook_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    service::delete_webhook(
        &state,
        &session.ctx,
        &tenant_actor(&session),
        &id,
        &webhook_id,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Ruota il segreto: il nuovo esce solo in questa risposta.
#[utoipa::path(
    post, path = "/api/v1/applications/{id}/webhooks/{webhook_id}/secret", tag = "webhooks",
    params(
        ("id" = String, Path, description = "Id dell'applicazione"),
        ("webhook_id" = String, Path, description = "Id del webhook"),
    ),
    request_body(content = RotateSecretBody, description = "Corpo facoltativo"),
    responses(
        (status = 200, body = WebhookCreated),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn rotate_secret(
    State(state): State<AppState>,
    session: V1User,
    Path((id, webhook_id)): Path<(String, String)>,
    body: axum::body::Bytes,
) -> Result<Json<WebhookCreated>, ApiError> {
    let body = rotate_body_of(&body)?;
    let rotated = service::rotate_secret(
        &state,
        &session.ctx,
        &tenant_actor(&session),
        &id,
        &webhook_id,
        body.keep_previous.unwrap_or(true),
    )
    .await?;
    Ok(Json(rotated.into()))
}

/// Manda subito una prova (`webhook.ping`) e risponde dopo il tentativo,
/// riuscito o no, con la consegna. Una prova alla volta per webhook (409).
#[utoipa::path(
    post, path = "/api/v1/applications/{id}/webhooks/{webhook_id}/ping", tag = "webhooks",
    params(
        ("id" = String, Path, description = "Id dell'applicazione"),
        ("webhook_id" = String, Path, description = "Id del webhook"),
    ),
    responses(
        (status = 200, body = DeliveryDetailBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn ping(
    State(state): State<AppState>,
    session: V1User,
    Path((id, webhook_id)): Path<(String, String)>,
) -> Result<Json<DeliveryDetailBody>, ApiError> {
    let detail = service::ping_webhook(
        &state,
        &session.ctx,
        &tenant_actor(&session),
        &id,
        &webhook_id,
    )
    .await?;
    Ok(Json(detail.into()))
}

/// Registro delle consegne, dalla più recente, a cursore.
#[utoipa::path(
    get, path = "/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries", tag = "webhooks",
    params(
        ("id" = String, Path, description = "Id dell'applicazione"),
        ("webhook_id" = String, Path, description = "Id del webhook"),
        DeliveryListQuery
    ),
    responses(
        (status = 200, body = ListResponse<DeliveryBody>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn deliveries(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((id, webhook_id)): Path<(String, String)>,
    V1Query(query): V1Query<DeliveryListQuery>,
) -> Result<Json<ListResponse<DeliveryBody>>, ApiError> {
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    }
    .to_page_request()?;
    let page = service::list_deliveries(
        &state,
        &session.ctx,
        &id,
        &webhook_id,
        query.status,
        query.event_type,
        page,
    )
    .await?;
    Ok(Json(ListResponse::from_page(Page {
        items: page.items.into_iter().map(DeliveryBody::from).collect(),
        next_after: page.next_after,
    })))
}

/// Dettaglio di una consegna: tentativi e busta (la busta con i numeri solo
/// a chi ha `PersonalData: Lettura`).
#[utoipa::path(
    get,
    path = "/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}",
    tag = "webhooks",
    params(
        ("id" = String, Path, description = "Id dell'applicazione"),
        ("webhook_id" = String, Path, description = "Id del webhook"),
        ("delivery_id" = String, Path, description = "Id della consegna"),
    ),
    responses(
        (status = 200, body = DeliveryDetailBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delivery(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((id, webhook_id, delivery_id)): Path<(String, String, String)>,
) -> Result<Json<DeliveryDetailBody>, ApiError> {
    let detail = service::get_delivery(
        &state,
        &session.ctx,
        numbers_visible(&session.caller),
        &id,
        &webhook_id,
        &delivery_id,
    )
    .await?;
    Ok(Json(detail.into()))
}

/// Rimette in coda una consegna `failed`, `dropped` o `cancelled` (anche una
/// prova): `pending` dal primo gradino, tentativi conservati.
#[utoipa::path(
    post,
    path = "/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}/retry",
    tag = "webhooks",
    params(
        ("id" = String, Path, description = "Id dell'applicazione"),
        ("webhook_id" = String, Path, description = "Id del webhook"),
        ("delivery_id" = String, Path, description = "Id della consegna"),
    ),
    responses(
        (status = 202, body = DeliveryDetailBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn retry(
    State(state): State<AppState>,
    session: V1User,
    Path((id, webhook_id, delivery_id)): Path<(String, String, String)>,
) -> Result<(StatusCode, Json<DeliveryDetailBody>), ApiError> {
    let detail = service::retry_delivery(
        &state,
        &session.ctx,
        &tenant_actor(&session),
        numbers_visible_to(&session),
        &id,
        &webhook_id,
        &delivery_id,
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(detail.into())))
}
