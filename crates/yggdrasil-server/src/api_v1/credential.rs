//! Credenziale corrente (spec Fase 4, pezzo 2, §9.6; pezzo 10, §11.4): chi
//! sta chiamando, sessione, applicazione o token personale, con il livello
//! effettivo per ogni modulo. È la prima chiamata di un integratore per
//! verificare il token.

use super::error::ErrorBody;
use super::extract::{V1Caller, V1Tenant};
use super::me::name_of;
use super::users::rfc3339;
use crate::api_v1::ApiError;
use crate::services::users;
use crate::tenant::AppState;
use axum::Json;
use axum::extract::State;
use serde::Serialize;
use std::collections::BTreeMap;
use utoipa::ToSchema;
use yggdrasil_acl::Module;

/// Applicazione della credenziale.
#[derive(Debug, Serialize, ToSchema)]
pub struct CredentialApplication {
    pub id: String,
    pub name: String,
}

/// Token della credenziale: mai il segreto.
#[derive(Debug, Serialize, ToSchema)]
pub struct CredentialToken {
    pub id: String,
    /// `yggt_<slug>_<id>` (applicazione) o `yggp_<slug>_<id>` (token
    /// personale).
    pub prefix: String,
    /// RFC 3339; `null` se il token non scade (un token personale scade
    /// sempre).
    pub expires_at: Option<String>,
}

/// Chi chiama e con quali permessi.
#[derive(Debug, Serialize, ToSchema)]
pub struct CredentialBody {
    /// `session`, `application` o `personal`.
    pub kind: String,
    /// Per la sessione e il token personale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    /// Per la sessione e il token personale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Solo per un'applicazione.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application: Option<CredentialApplication>,
    /// Per un'applicazione e il token personale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<CredentialToken>,
    /// Solo per il token personale: entra nelle rotte dei dati dell'utente.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub me_access: Option<bool>,
    /// Solo per il token personale: il proprio interno, `null` senza
    /// legame.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub extension: Option<Option<String>>,
    /// Livello effettivo per ogni modulo (per la sessione breakglass
    /// compreso; per il token personale le sue voci entro i livelli propri
    /// dell'utente, senza breakglass).
    pub permissions: BTreeMap<String, String>,
}

/// Credenziale corrente: sessione, applicazione o token personale, con i
/// permessi effettivi.
#[utoipa::path(
    get, path = "/api/v1/credential", tag = "credential",
    responses(
        (status = 200, body = CredentialBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_credential(
    State(state): State<AppState>,
    caller: V1Tenant,
) -> Result<Json<CredentialBody>, ApiError> {
    credential_body(&state, &caller).await.map(Json)
}

/// La credenziale di `caller` senza segreti: corpo di `GET
/// /api/v1/credential` e del messaggio `authenticated` del WebSocket degli
/// eventi.
pub(crate) async fn credential_body(
    state: &AppState,
    caller: &V1Tenant,
) -> Result<CredentialBody, ApiError> {
    let permissions = Module::ALL
        .into_iter()
        .map(|module| (name_of(&module), name_of(&caller.caller.level(module))))
        .collect();
    let body = match &caller.caller {
        V1Caller::Session { principal, .. } => {
            let user = users::get_user(state, &caller.ctx, &principal.user_id).await?;
            CredentialBody {
                kind: "session".to_string(),
                user_id: Some(user.id),
                username: Some(user.username),
                application: None,
                token: None,
                me_access: None,
                extension: None,
                permissions,
            }
        }
        V1Caller::Application(app) => CredentialBody {
            kind: "application".to_string(),
            user_id: None,
            username: None,
            application: Some(CredentialApplication {
                id: app.app_id.clone(),
                name: app.app_name.clone(),
            }),
            token: Some(CredentialToken {
                id: app.token_id.clone(),
                prefix: app.prefix.clone(),
                expires_at: app.expires_at.map(rfc3339),
            }),
            me_access: None,
            extension: None,
            permissions,
        },
        V1Caller::Personal(personal) => CredentialBody {
            kind: "personal".to_string(),
            user_id: Some(personal.user_id.clone()),
            username: Some(personal.username.clone()),
            application: None,
            token: Some(CredentialToken {
                id: personal.token_id.clone(),
                prefix: personal.prefix.clone(),
                expires_at: Some(rfc3339(personal.expires_at)),
            }),
            me_access: Some(personal.me_access),
            extension: Some(personal.extension.clone()),
            permissions,
        },
    };
    Ok(body)
}

inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /api/v1/credential",
        reason: "qualunque credenziale del tenant: descrive sé stessa",
    }
}
