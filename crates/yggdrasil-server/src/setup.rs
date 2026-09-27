//! Setup mode: quando la piattaforma non è ancora bootstrapped
//! (`yggdrasil_auth::bootstrap::is_platform_bootstrapped` ritorna `Ok(false)`),
//! `main.rs` monta solo un router minimale con questo middleware, che
//! reindirizza ogni richiesta non diretta a [`SETUP_PATH_PREFIX`] verso il
//! wizard di primo avvio. Le rotte reali del wizard arrivano nei task
//! successivi di questo piano; qui c'è solo l'infrastruttura di redirect.

use crate::tenant::AppState;
use axum::Form;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use yggdrasil_db::{MigrationSet, TenantSlug};

pub const SETUP_PATH_PREFIX: &str = "/setup";

pub async fn setup_mode_redirect(request: Request, next: Next) -> Result<Response, StatusCode> {
    if request.uri().path().starts_with(SETUP_PATH_PREFIX) {
        return Ok(next.run(request).await);
    }
    Ok(Redirect::temporary(SETUP_PATH_PREFIX).into_response())
}

/// Ricalcola lo step corrente del wizard a ogni GET, ispezionando lo stato
/// reale su MongoDB (nessuno stato di sessione/wizard dedicato): finché non
/// esiste un platform admin si resta allo step 1, poi finché non esiste
/// almeno un tenant attivo si resta allo step 2, altrimenti si passa allo
/// step di configurazione (non ancora implementato in questo task).
async fn current_step(state: &AppState) -> &'static str {
    let admin_count = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>(
            yggdrasil_auth::platform_admin::PLATFORM_ADMINS_COLLECTION,
        )
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap_or(0);
    if admin_count == 0 {
        return "/setup/platform-admin";
    }

    let active_tenants = yggdrasil_db::list_active_tenants(&state.mongo)
        .await
        .unwrap_or_default();
    if active_tenants.is_empty() {
        return "/setup/tenant";
    }

    "/setup/config"
}

async fn setup_status(State(state): State<AppState>) -> impl IntoResponse {
    let step = current_step(&state).await;
    Html(format!(
        "<html><body><p>Prossimo step del wizard: <a href=\"{step}\">{step}</a></p></body></html>"
    ))
}

#[derive(Debug, Deserialize)]
struct PlatformAdminStepForm {
    display_name: String,
    username: String,
    password: String,
}

async fn platform_admin_step(
    State(state): State<AppState>,
    Form(form): Form<PlatformAdminStepForm>,
) -> Response {
    if yggdrasil_db::apply_pending(
        &state.mongo.control(),
        &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS,
    )
    .await
    .is_err()
    {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    match yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        &form.display_name,
        &form.username,
        None,
        &form.password,
    )
    .await
    {
        Ok(_) => (StatusCode::OK, Html("platform admin creato")).into_response(),
        Err(yggdrasil_auth::AuthError::UsernameTaken) => {
            (StatusCode::BAD_REQUEST, Html("username già in uso")).into_response()
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct TenantStepForm {
    tenant_slug: String,
    tenant_name: String,
    display_name: String,
    username: String,
    password: String,
}

const EMPTY_CONTROL_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-server-setup-control",
    steps: &[],
};

async fn tenant_step(State(state): State<AppState>, Form(form): Form<TenantStepForm>) -> Response {
    let slug = match TenantSlug::parse(&form.tenant_slug) {
        Ok(slug) => slug,
        Err(_) => return (StatusCode::BAD_REQUEST, Html("slug tenant non valido")).into_response(),
    };

    if yggdrasil_db::provision_tenant(
        &state.mongo,
        slug.clone(),
        &form.tenant_name,
        &EMPTY_CONTROL_MIGRATIONS,
        &yggdrasil_acl::SEED_MIGRATIONS,
    )
    .await
    .is_err()
    {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let tenant_db = state.mongo.tenant(&slug);
    if yggdrasil_db::apply_pending(&tenant_db, &yggdrasil_auth::user::USER_MIGRATIONS)
        .await
        .is_err()
    {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let user = match yggdrasil_auth::user::create_user(
        &tenant_db,
        &form.display_name,
        &form.username,
        None,
        &form.password,
    )
    .await
    {
        Ok(user) => user,
        Err(yggdrasil_auth::AuthError::UsernameTaken) => {
            return (StatusCode::BAD_REQUEST, Html("username già in uso")).into_response();
        }
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };

    if yggdrasil_acl::assign_roles(
        &state.mongo,
        &slug,
        &user.user_id,
        vec!["tenant-admin".to_string()],
    )
    .await
    .is_err()
    {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    (StatusCode::OK, Html("tenant e amministratore creati")).into_response()
}

pub fn wizard_router(state: AppState) -> Router {
    Router::new()
        .route("/setup", get(setup_status))
        .route("/setup/platform-admin", post(platform_admin_step))
        .route("/setup/tenant", post(tenant_step))
        .with_state(state)
}
