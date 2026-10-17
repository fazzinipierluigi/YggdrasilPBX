//! Rotte CRUD `Trunks`, protette da RBAC (§4.4 kickoff, vedi
//! `crates/yggdrasil-acl`). Simmetrico a `extensions.rs` (Task 10): ogni
//! handler dichiara esplicitamente `(Module, Level)` richiesti tramite
//! `PermissionDeclaration` raccolte via `inventory` e verificate a runtime
//! dall'estrattore [`yggdrasil_acl::Authorized`]. Le mutazioni (create/
//! update/delete) rigenerano la configurazione Asterisk e notificano il
//! reload (vedi `yggdrasil_telephony::config_gen::generate_config` e
//! `AppState::asterisk_reload`).

use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::trunk::{
    TrunkAuthMode, TrunkOptions, create_trunk_with_options, delete_trunk, ensure_host_available,
    find_trunk, list_trunks, update_trunk_with_options, validate_trunk,
};

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Elenco, operation: "trunks.list", route: "GET /{tenant}/trunks" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Lettura, operation: "trunks.read", route: "GET /{tenant}/trunks/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.create", route: "POST /{tenant}/trunks" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.update", route: "PUT /{tenant}/trunks/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.delete", route: "DELETE /{tenant}/trunks/{name}" }
}

#[derive(Debug, Serialize)]
struct TrunkView {
    name: String,
    display_name: String,
    host: String,
    port: u16,
    username: String,
    auth_mode: TrunkAuthMode,
    caller_id: Option<String>,
}

impl From<yggdrasil_telephony::trunk::Trunk> for TrunkView {
    fn from(trunk: yggdrasil_telephony::trunk::Trunk) -> Self {
        Self {
            name: trunk.name,
            display_name: trunk.display_name,
            host: trunk.host,
            port: trunk.port,
            username: trunk.username,
            auth_mode: trunk.auth_mode,
            caller_id: trunk.caller_id,
        }
    }
}

/// Codice HTTP di un errore di cancellazione: un riferimento ancora in uso
/// (rotta che usa l'entità) è un 409, il resto un 500 con i dettagli solo
/// nel log.
pub(crate) fn delete_error_status(error: yggdrasil_telephony::TelephonyError) -> StatusCode {
    match error {
        yggdrasil_telephony::TelephonyError::Conflict(message) => {
            tracing::info!("cancellazione rifiutata: {message}");
            StatusCode::CONFLICT
        }
        error => {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

pub(crate) async fn regenerate_and_reload(state: &AppState) -> Result<(), StatusCode> {
    if let Err(error) =
        yggdrasil_telephony::config_gen::generate_config(&state.mongo, &state.asterisk_config_dir)
            .await
    {
        tracing::error!("errore rigenerazione configurazione telefonia: {error}");
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    state.asterisk_reload.notify_one();
    Ok(())
}

async fn list_handler(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, StatusCode> {
    let trunks = list_trunks(&tenant_ctx.db).await.map_err(|error| {
        tracing::error!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let views: Vec<TrunkView> = trunks.into_iter().map(TrunkView::from).collect();
    Ok(Json(views).into_response())
}

// Nota: non si può estrarre `Path<String>` qui — la rotta è montata sotto
// `/{tenant}/trunks/{name}` (vedi `mount_with_tenant_prefix`), quindi ci sono
// SEMPRE 2 parametri di path catturati (`tenant` e `name`). `Path<String>`
// richiede esattamente 1 parametro e fallisce a runtime con 500 ("Wrong
// number of path arguments"); un piccolo struct con solo il campo che serve
// funziona invece con qualunque numero di parametri extra (verificato contro
// `axum::extract::path::de`, che delega `deserialize_struct` a
// `deserialize_map`, ignorando le chiavi non usate).
#[derive(Debug, Deserialize)]
struct NamePath {
    name: String,
}

async fn get_handler(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, StatusCode> {
    let trunk = find_trunk(&tenant_ctx.db, &name)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(TrunkView::from(trunk)).into_response())
}

// Campi di Fase 1 facoltativi: senza `auth_mode` il trunk è con
// registrazione come in Fase 0, e allora `username` e `password` sono
// obbligatori (422 se mancano, come quando erano campi obbligatori del
// form); con `auth_mode=ip` non servono e sono ignorati. `caller_id` vuoto
// equivale ad assente.
#[derive(Debug, Deserialize)]
struct TrunkForm {
    name: String,
    display_name: String,
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
    auth_mode: Option<TrunkAuthMode>,
    caller_id: Option<String>,
}

/// Credenziali da passare al dominio: con registrazione devono esserci
/// entrambe (altrimenti 422), con `Ip` non contano.
#[allow(clippy::result_large_err)]
fn credentials(
    auth_mode: TrunkAuthMode,
    username: Option<String>,
    password: Option<String>,
) -> Result<(String, String), Response> {
    match (auth_mode, username, password) {
        (TrunkAuthMode::Ip, _, _) => Ok((String::new(), String::new())),
        (TrunkAuthMode::Registration, Some(username), Some(password)) => Ok((username, password)),
        (TrunkAuthMode::Registration, _, _) => Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "username e password sono obbligatori per un trunk con registrazione",
        )
            .into_response()),
    }
}

/// `None` per un campo facoltativo vuoto.
fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

/// Risposta per un errore di dominio di creazione o modifica di un trunk.
/// `InvalidIdentifier` resta 400 come in Fase 0; i valori di Fase 1
/// (`InvalidValue`, il CallerID) sono 422; un host già usato è 409.
fn trunk_error_response(error: TelephonyError) -> Response {
    match error {
        TelephonyError::AlreadyExists => StatusCode::CONFLICT.into_response(),
        TelephonyError::Conflict(message) => (StatusCode::CONFLICT, message).into_response(),
        TelephonyError::InvalidIdentifier(message) => {
            (StatusCode::BAD_REQUEST, message).into_response()
        }
        TelephonyError::InvalidValue(message) => {
            (StatusCode::UNPROCESSABLE_ENTITY, message).into_response()
        }
        error => {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

// Vedi nota analoga in `extensions.rs`: `Response` come variante `Err` fa
// scattare `clippy::result_large_err`, soppresso deliberatamente.
#[allow(clippy::result_large_err)]
async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<TrunkForm>,
) -> Result<Response, Response> {
    let options = TrunkOptions {
        auth_mode: form.auth_mode.unwrap_or_default(),
        caller_id: non_empty(form.caller_id),
    };
    let (username, password) = credentials(options.auth_mode, form.username, form.password)?;
    validate_trunk(&form.name, &form.host, &username, &password, &options)
        .map_err(trunk_error_response)?;
    ensure_host_available(
        &state.mongo,
        &tenant_ctx.slug,
        &form.name,
        &form.host,
        options.auth_mode,
    )
    .await
    .map_err(trunk_error_response)?;
    let trunk = create_trunk_with_options(
        &tenant_ctx.db,
        &form.name,
        &form.display_name,
        &form.host,
        form.port,
        &username,
        &password,
        &options,
    )
    .await
    .map_err(trunk_error_response)?;
    regenerate_and_reload(&state)
        .await
        .map_err(|status| status.into_response())?;
    Ok((StatusCode::CREATED, Json(TrunkView::from(trunk))).into_response())
}

// PUT: `auth_mode` e `caller_id` assenti lasciano i valori memorizzati
// (un client di Fase 0 non li conosce e non deve cancellarli); `caller_id`
// vuoto toglie il CallerID. Credenziali come in `TrunkForm`, secondo la
// modalità risultante.
#[derive(Debug, Deserialize)]
struct UpdateTrunkForm {
    display_name: String,
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
    auth_mode: Option<TrunkAuthMode>,
    caller_id: Option<String>,
}

#[allow(clippy::result_large_err)]
async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Form(form): Form<UpdateTrunkForm>,
) -> Result<Response, Response> {
    let current = find_trunk(&tenant_ctx.db, &name)
        .await
        .map_err(trunk_error_response)?
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())?;
    let options = TrunkOptions {
        auth_mode: form.auth_mode.unwrap_or(current.auth_mode),
        caller_id: match form.caller_id {
            Some(caller_id) => non_empty(Some(caller_id)),
            None => current.caller_id,
        },
    };
    let (username, password) = credentials(options.auth_mode, form.username, form.password)?;
    validate_trunk(&name, &form.host, &username, &password, &options)
        .map_err(trunk_error_response)?;
    ensure_host_available(
        &state.mongo,
        &tenant_ctx.slug,
        &name,
        &form.host,
        options.auth_mode,
    )
    .await
    .map_err(trunk_error_response)?;
    let updated = update_trunk_with_options(
        &tenant_ctx.db,
        &name,
        &form.display_name,
        &form.host,
        form.port,
        &username,
        &password,
        &options,
    )
    .await
    .map_err(trunk_error_response)?;
    if !updated {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    regenerate_and_reload(&state)
        .await
        .map_err(|status| status.into_response())?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, StatusCode> {
    let deleted = delete_trunk(&tenant_ctx.db, &name)
        .await
        .map_err(delete_error_status)?;
    if !deleted {
        return Err(StatusCode::NOT_FOUND);
    }
    regenerate_and_reload(&state).await?;
    Ok(StatusCode::OK.into_response())
}

pub fn router(state: AppState) -> Router {
    let list = Router::new()
        .route("/trunks", get(list_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Trunks,
            level: Level::Elenco,
        }));
    let read = Router::new()
        .route("/trunks/{name}", get(get_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Trunks,
            level: Level::Lettura,
        }));
    let write = Router::new()
        .route("/trunks", axum::routing::post(create_handler))
        .route(
            "/trunks/{name}",
            axum::routing::put(update_handler).delete(delete_handler),
        )
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Trunks,
            level: Level::Scrittura,
        }));

    let routes = list.merge(read).merge(write);
    crate::mount_with_tenant_prefix(routes)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::authenticate_tenant_user,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::resolve_tenant,
        ))
        .with_state(state)
}
