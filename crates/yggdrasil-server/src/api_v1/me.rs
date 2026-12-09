//! Profilo e password dell'utente della sessione (spec Fase 4 §10.2, §7.3):
//! `TenantSelf`, senza permesso di modulo. Sono le sole rotte v1 aperte a una
//! sessione limitata dall'obbligo di cambio password.

use super::error::ErrorBody;
use super::extract::{V1Json, V1User};
use super::users::UserBody;
use crate::api_v1::ApiError;
use crate::services::users;
use crate::tenant::AppState;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// Nome JSON di un modulo o di un livello (come nei corpi dei ruoli).
pub(super) fn name_of<T: Serialize + std::fmt::Debug>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => name,
        _ => format!("{value:?}"),
    }
}

/// Utente della sessione con i permessi effettivi.
#[derive(Debug, Serialize, ToSchema)]
pub struct MeBody {
    #[serde(flatten)]
    pub user: UserBody,
    /// Livello effettivo per ogni modulo (breakglass compreso).
    pub permissions: BTreeMap<String, String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangePasswordBody {
    pub current_password: String,
    pub new_password: String,
}

/// Senza le password.
impl std::fmt::Debug for ChangePasswordBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChangePasswordBody").finish_non_exhaustive()
    }
}

/// Utente corrente, ruoli, permessi effettivi e obbligo di cambio password.
#[utoipa::path(
    get, path = "/api/v1/me", tag = "me",
    responses(
        (status = 200, body = MeBody),
        (status = 401, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn get_me(
    State(state): State<AppState>,
    session: V1User,
) -> Result<Json<MeBody>, ApiError> {
    let me = users::me(&state, &session.ctx, &session.principal.user_id).await?;
    Ok(Json(MeBody {
        user: me.user.into(),
        permissions: me
            .permissions
            .iter()
            .map(|(module, level)| (name_of(module), name_of(level)))
            .collect(),
    }))
}

/// Cambia la propria password; le altre sessioni si chiudono.
#[utoipa::path(
    post, path = "/api/v1/me/password", tag = "me",
    request_body = ChangePasswordBody,
    responses(
        (status = 204, description = "Password cambiata"),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn change_password(
    State(state): State<AppState>,
    session: V1User,
    V1Json(body): V1Json<ChangePasswordBody>,
) -> Result<StatusCode, ApiError> {
    users::change_own_password(
        &state,
        &session.ctx,
        &session.principal.user_id,
        &body.current_password,
        &body.new_password,
        &session.token,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /api/v1/me",
        reason: "profilo dell'utente della sessione, nessun permesso di modulo",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "POST /api/v1/me/password",
        reason: "cambio della propria password, nessun permesso di modulo",
    }
}
