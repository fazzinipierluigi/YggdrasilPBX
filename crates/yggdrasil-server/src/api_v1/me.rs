//! Profilo e password dell'utente della sessione (spec Fase 4 §10.2, §7.3):
//! `TenantSelf`, senza permesso di modulo. Sono le sole rotte v1 aperte a una
//! sessione limitata dall'obbligo di cambio password. Il profilo si legge
//! anche con un token personale con `me_access` ([`V1Me`], pezzo 10 §11.1);
//! la password si cambia solo con la sessione ([`V1User`]).

use super::error::ErrorBody;
use super::extract::{V1Caller, V1Json, V1Me, V1User};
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
use yggdrasil_acl::Module;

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
    /// Livello effettivo per ogni modulo (per la sessione breakglass
    /// compreso; per un token personale i livelli del token, senza
    /// breakglass).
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
/// Con un token personale (con `me_access`) i permessi sono quelli del
/// token.
#[utoipa::path(
    get, path = "/api/v1/me", tag = "me",
    responses(
        (status = 200, body = MeBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_me(State(state): State<AppState>, me: V1Me) -> Result<Json<MeBody>, ApiError> {
    let view = users::me(&state, &me.ctx, &me.user_id).await?;
    let permissions = match &me.caller {
        V1Caller::Personal(_) => Module::ALL
            .into_iter()
            .map(|module| (name_of(&module), name_of(&me.caller.level(module))))
            .collect(),
        V1Caller::Session { .. } | V1Caller::Application(_) => view
            .permissions
            .iter()
            .map(|(module, level)| (name_of(module), name_of(level)))
            .collect(),
    };
    Ok(Json(MeBody {
        user: view.user.into(),
        permissions,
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
        (status = 403, body = ErrorBody),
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
        reason: "profilo dell'utente della sessione o del suo token personale, nessun permesso di modulo",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "POST /api/v1/me/password",
        reason: "cambio della propria password, nessun permesso di modulo",
    }
}
