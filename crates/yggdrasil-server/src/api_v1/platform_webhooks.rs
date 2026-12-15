//! Reti interne dei webhook della piattaforma nella v1 (Fase 4, pezzo 9, spec
//! §13): le due rotte stanno in [`ROUTES`], montate da [`super::all_routes`];
//! il `Doc` è unito da [`super::openapi`]. Come le altre della piattaforma
//! vogliono la sola sessione ([`V1Platform`]); la scrittura costruisce il
//! `PlatformCtx` con l'IP del client (senza `ClientAddr`: 403).
//!
//! Regole e audit sono del servizio ([`crate::services::webhooks`]): qui si
//! traducono i corpi, con `deny_unknown_fields` e `networks` obbligatorio.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Platform};
use super::{ApiError, V1Route};
use crate::ClientAddr;
use crate::services::webhooks::{self as service, WebhookNetworkRow};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Extension, State};
use axum::routing::{get, put};
use serde::{Deserialize, Serialize};
use utoipa::{OpenApi, ToSchema};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/platform/webhook-networks",
        handler: || get(get_networks),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/platform/webhook-networks",
        handler: || put(put_networks),
    },
];

platform!("GET /api/v1/platform/webhook-networks");
platform!("PUT /api/v1/platform/webhook-networks");

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(get_networks, put_networks),
    components(schemas(WebhookNetworksBody, WebhookNetworkBody))
)]
pub struct Doc;

/// Una rete interna aperta ai webhook.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookNetworkBody {
    /// Rete CIDR, tutta nella classe interna (privata, CGNAT, documentazione),
    /// per esempio `192.168.10.0/24`; i bit dell'host si azzerano.
    pub network: String,
    /// Slug dei tenant che possono usarla; `null` per tutti. Un elenco non
    /// vuoto di tenant esistenti.
    #[serde(default)]
    pub tenants: Option<Vec<String>>,
}

/// L'elenco intero delle reti interne aperte (al più 50).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookNetworksBody {
    pub networks: Vec<WebhookNetworkBody>,
}

impl From<WebhookNetworkRow> for WebhookNetworkBody {
    fn from(network: WebhookNetworkRow) -> Self {
        Self {
            network: network.network,
            tenants: network.tenants,
        }
    }
}

fn body_of(networks: Vec<WebhookNetworkRow>) -> WebhookNetworksBody {
    WebhookNetworksBody {
        networks: networks.into_iter().map(WebhookNetworkBody::from).collect(),
    }
}

/// Le reti interne aperte ai webhook (predefinito: nessuna).
#[utoipa::path(
    get, path = "/api/v1/platform/webhook-networks", tag = "platform",
    responses(
        (status = 200, body = WebhookNetworksBody),
        (status = 401, body = ErrorBody),
        (status = 500, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_networks(
    State(state): State<AppState>,
    _platform: V1Platform,
) -> Result<Json<WebhookNetworksBody>, ApiError> {
    Ok(Json(body_of(service::webhook_networks(&state).await?)))
}

/// Sostituisce l'elenco intero; vale dalla connessione successiva. Un elenco
/// vuoto chiude tutte le reti interne. 200 con l'elenco riletto.
#[utoipa::path(
    put, path = "/api/v1/platform/webhook-networks", tag = "platform",
    request_body = WebhookNetworksBody,
    responses(
        (status = 200, body = WebhookNetworksBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 500, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn put_networks(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    V1Json(body): V1Json<WebhookNetworksBody>,
) -> Result<Json<WebhookNetworksBody>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|Extension(client)| client))?;
    let networks = body
        .networks
        .into_iter()
        .map(|entry| WebhookNetworkRow {
            network: entry.network,
            tenants: entry.tenants,
        })
        .collect();
    let saved = service::set_webhook_networks(&state, &ctx, networks).await?;
    Ok(Json(body_of(saved)))
}
