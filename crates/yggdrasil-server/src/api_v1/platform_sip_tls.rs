//! SIP su TLS della piattaforma nella v1 (Fase 4, pezzo 8b, spec §10). Le
//! rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; il `Doc` è
//! unito da [`super::openapi`].
//!
//! Tutte le rotte vogliono la sola sessione della piattaforma ([`V1Platform`],
//! nessun 429); le scritture l'IP del client (`V1Platform::ctx_for_write`,
//! 403 senza `ClientAddr`). La risorsa è `SipTlsStatus` di
//! `services::sip_tls`, mai la chiave né il PEM; comportamento e audit sono
//! quelli del servizio. Gli errori passano da [`sip_tls_error`] (tabella del
//! §10).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Platform};
use super::{ApiError, V1Route};
use crate::ClientAddr;
use crate::services::sip_tls::{
    self as service, IN_USE, NO_SOURCE, RESTART_REQUIRED, RESTART_UNCONFIRMED, SipTlsServiceError,
    SipTlsStatus,
};
use crate::tenant::AppState;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use serde::{Deserialize, Deserializer};
use utoipa::{OpenApi, ToSchema};
use yggdrasil_telephony::sip_tls::{CertSource, TenantTlsUse};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/platform/sip-tls",
        handler: || get(get_sip_tls),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/platform/sip-tls",
        handler: || patch(patch_sip_tls),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/sip-tls/reload",
        handler: || post(reload_sip_tls),
    },
];

platform!("GET /api/v1/platform/sip-tls");
platform!("PATCH /api/v1/platform/sip-tls");
platform!("POST /api/v1/platform/sip-tls/reload");

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(get_sip_tls, patch_sip_tls, reload_sip_tls),
    components(schemas(
        SipTlsStatus,
        crate::services::sip_tls::ActiveCertView,
        crate::services::sip_tls::LastErrorView,
        CertSource,
        TenantTlsUse,
        SipTlsPatchBody
    ))
)]
pub struct Doc;

/// Un valore presente: `null` è un errore sul campo, non un campo assente.
fn non_null<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// Corpo del `PATCH`: `enabled` è il solo campo della risorsa che si cambia,
/// quindi obbligatorio.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SipTlsPatchBody {
    /// Accende o spegne il SIP cifrato.
    pub enabled: bool,
    /// Conferma del riavvio di Asterisk che lo spegnimento chiede (le
    /// chiamate in corso cadono). Non è un campo della risorsa: senza, lo
    /// spegnimento è 409 `restart_required`.
    #[serde(default, deserialize_with = "non_null")]
    pub confirm_restart: Option<bool>,
}

/// Errore del servizio del SIP cifrato nella v1 (spec 8b §10): nessuna
/// fonte e coppia non valida 422, tenant che usano il TLS 409 `in_use` con
/// chi e quanto, riavvio da confermare 409 `restart_required`, riavvio non
/// confermato 503, rigenerazione o installazione non riuscita 500
/// `operation_failed`; i messaggi sono testi fissi del dominio (le coppie
/// senza percorsi né contenuto dei file).
fn sip_tls_error(error: SipTlsServiceError) -> ApiError {
    match error {
        SipTlsServiceError::NoSource => {
            ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "validation", NO_SOURCE)
        }
        SipTlsServiceError::Pair(pair) => {
            ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "validation", pair.0)
        }
        SipTlsServiceError::InUse(references) => {
            let mut api = ApiError::new(StatusCode::CONFLICT, "in_use", IN_USE);
            api.users = Some(references.iter().map(|row| row.tenant.clone()).collect());
            api.rows = Some(
                references
                    .iter()
                    .map(|row| serde_json::to_value(row).unwrap_or(serde_json::Value::Null))
                    .collect(),
            );
            api
        }
        SipTlsServiceError::RestartRequired => {
            ApiError::restart_required("confirm_restart", RESTART_REQUIRED)
        }
        SipTlsServiceError::RestartUnconfirmed => ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            RESTART_UNCONFIRMED,
        ),
        SipTlsServiceError::Apply(message) => ApiError::operation_failed(message),
        SipTlsServiceError::Service(error) => error.into(),
    }
}

/// Stato del SIP cifrato: certificato attivo, ultimo errore, tenant che lo
/// usano.
#[utoipa::path(
    get, path = "/api/v1/platform/sip-tls", tag = "platform",
    responses(
        (status = 200, body = SipTlsStatus),
        (status = 401, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_sip_tls(
    State(state): State<AppState>,
    _platform: V1Platform,
) -> Result<Json<SipTlsStatus>, ApiError> {
    Ok(Json(service::status(&state).await?))
}

/// Accende o spegne il SIP cifrato. Lo spegnimento vuole `confirm_restart:
/// true` (riavvio di Asterisk) e nessun tenant che usi il TLS. Audit
/// `sip_tls.enable` o `sip_tls.disable`.
#[utoipa::path(
    patch, path = "/api/v1/platform/sip-tls", tag = "platform",
    request_body = SipTlsPatchBody,
    responses(
        (status = 200, body = SipTlsStatus),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "`in_use` o `restart_required`"),
        (status = 422, body = ErrorBody),
        (status = 500, body = ErrorBody, description = "Rigenerazione non riuscita (`operation_failed`)"),
        (status = 503, body = ErrorBody, description = "Riavvio di Asterisk non confermato"),
    ),
    security(("platform_session" = []))
)]
pub async fn patch_sip_tls(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    V1Json(body): V1Json<SipTlsPatchBody>,
) -> Result<Json<SipTlsStatus>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    let restart = body.confirm_restart.unwrap_or(false);
    service::set_enabled(&state, &ctx, body.enabled, restart)
        .await
        .map(Json)
        .map_err(|error| match error {
            // Senza fonte non si accende: l'errore è sul campo `enabled`.
            SipTlsServiceError::NoSource => sip_tls_error(error).with_field("enabled"),
            other => sip_tls_error(other),
        })
}

/// «Ricarica ora», senza corpo: controllo forzato della coppia; una coppia
/// nuova si installa e si applica. Audit `sip_tls.reload` solo se riesce.
#[utoipa::path(
    post, path = "/api/v1/platform/sip-tls/reload", tag = "platform",
    responses(
        (status = 200, body = SipTlsStatus),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 500, body = ErrorBody, description = "Installazione o ricarica non riuscita (`operation_failed`)"),
    ),
    security(("platform_session" = []))
)]
pub async fn reload_sip_tls(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    body: Bytes,
) -> Result<Json<SipTlsStatus>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    if !body.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Questa operazione non vuole un corpo.",
        ));
    }
    service::reload(&state, &ctx)
        .await
        .map(Json)
        .map_err(sip_tls_error)
}
