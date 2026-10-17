//! Rotte CRUD `Extensions`, protette da RBAC (§4.4 kickoff, vedi
//! `crates/yggdrasil-acl`). Prima rotta di dominio reale del progetto:
//! ogni handler dichiara esplicitamente `(Module, Level)` richiesti tramite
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
use yggdrasil_telephony::extension::{
    create_extension_with_caller_id, delete_extension, find_extension, list_extensions,
    set_outbound_caller_id, update_extension,
};

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Elenco, operation: "extensions.list", route: "GET /{tenant}/extensions" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Lettura, operation: "extensions.read", route: "GET /{tenant}/extensions/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.create", route: "POST /{tenant}/extensions" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.update", route: "PUT /{tenant}/extensions/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.delete", route: "DELETE /{tenant}/extensions/{number}" }
}

#[derive(Debug, Serialize)]
struct ExtensionView {
    number: String,
    display_name: String,
    sip_username: String,
    outbound_caller_id: Option<String>,
}

impl From<yggdrasil_telephony::extension::Extension> for ExtensionView {
    fn from(extension: yggdrasil_telephony::extension::Extension) -> Self {
        Self {
            number: extension.number,
            display_name: extension.display_name,
            sip_username: extension.sip_username,
            outbound_caller_id: extension.outbound_caller_id,
        }
    }
}

// Nota: la password SIP viene esposta SOLO qui, nella risposta di creazione —
// mai in `ExtensionView` (usata da list/get). È l'unica occasione in cui
// l'API restituisce il segreto necessario a configurare un telefono; dopo la
// creazione va letto da `pjsip.conf` sul server o rigenerato.
#[derive(Debug, Serialize)]
struct CreatedExtensionView {
    number: String,
    display_name: String,
    sip_username: String,
    sip_password: String,
    outbound_caller_id: Option<String>,
}

impl From<yggdrasil_telephony::extension::Extension> for CreatedExtensionView {
    fn from(extension: yggdrasil_telephony::extension::Extension) -> Self {
        Self {
            number: extension.number,
            display_name: extension.display_name,
            sip_username: extension.sip_username,
            sip_password: extension.sip_password,
            outbound_caller_id: extension.outbound_caller_id,
        }
    }
}

async fn regenerate_and_reload(state: &AppState) -> Result<(), StatusCode> {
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
    let extensions = list_extensions(&tenant_ctx.db).await.map_err(|error| {
        tracing::error!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let views: Vec<ExtensionView> = extensions.into_iter().map(ExtensionView::from).collect();
    Ok(Json(views).into_response())
}

// Nota: non si può estrarre `Path<String>` qui — la rotta è montata sotto
// `/{tenant}/extensions/{number}` (vedi `mount_with_tenant_prefix`), quindi
// ci sono SEMPRE 2 parametri di path catturati (`tenant` e `number`).
// `Path<String>` richiede esattamente 1 parametro e fallisce a runtime con
// 500 ("Wrong number of path arguments"); un piccolo struct con solo il
// campo che serve funziona invece con qualunque numero di parametri extra
// (verificato contro `axum::extract::path::de`, che delega
// `deserialize_struct` a `deserialize_map`, ignorando le chiavi non usate).
#[derive(Debug, Deserialize)]
struct NumberPath {
    number: String,
}

async fn get_handler(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, StatusCode> {
    let extension = find_extension(&tenant_ctx.db, &number)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(ExtensionView::from(extension)).into_response())
}

#[derive(Debug, Deserialize)]
struct CreateExtensionForm {
    number: String,
    display_name: String,
    /// Facoltativo; vuoto equivale ad assente.
    outbound_caller_id: Option<String>,
}

// `Response` (`axum::http::Response<axum::body::Body>`) è un tipo grande
// (>128 byte): usarlo come variante `Err` fa scattare
// `clippy::result_large_err`. È comunque la scelta corretta qui — l'handler
// deve poter restituire risposte HTTP diverse (400/409/500) a seconda
// dell'errore di dominio — quindi si sopprime il lint invece di introdurre
// un `Box` che complicherebbe ogni chiamata a `IntoResponse`.
#[allow(clippy::result_large_err)]
async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<CreateExtensionForm>,
) -> Result<Response, Response> {
    let extension = match create_extension_with_caller_id(
        &tenant_ctx.db,
        &form.number,
        &form.display_name,
        tenant_ctx.slug.as_str(),
        form.outbound_caller_id
            .as_deref()
            .filter(|value| !value.is_empty()),
    )
    .await
    {
        Ok(extension) => extension,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists) => {
            return Err(StatusCode::CONFLICT.into_response());
        }
        Err(TelephonyError::InvalidIdentifier(message)) => {
            return Err((StatusCode::BAD_REQUEST, message).into_response());
        }
        Err(TelephonyError::InvalidValue(message)) => {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, message).into_response());
        }
        Err(error) => {
            tracing::error!("errore interno: {error}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    };
    regenerate_and_reload(&state)
        .await
        .map_err(|status| status.into_response())?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedExtensionView::from(extension)),
    )
        .into_response())
}

// Nota: `sip_username` non è indipendentemente modificabile via PUT — deriva
// sempre da `number` (l'identificatore immutabile della risorsa). L'unico
// campo mutabile diverso da `sip_password` (esclusa per decisione di spec) è
// `display_name`, quindi il body di PUT contiene solo quello.
#[derive(Debug, Deserialize)]
struct UpdateExtensionForm {
    display_name: String,
    /// Assente: invariato; vuoto: tolto; altrimenti sostituito.
    outbound_caller_id: Option<String>,
}

#[allow(clippy::result_large_err)]
async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Form(form): Form<UpdateExtensionForm>,
) -> Result<Response, Response> {
    // Il CallerID si scrive per primo: se non è valido (422) o l'interno
    // non esiste (404) il nome resta com'era.
    if let Some(caller_id) = &form.outbound_caller_id {
        let caller_id = Some(caller_id.as_str()).filter(|value| !value.is_empty());
        match set_outbound_caller_id(&tenant_ctx.db, &number, caller_id).await {
            Ok(true) => {}
            Ok(false) => return Err(StatusCode::NOT_FOUND.into_response()),
            Err(TelephonyError::InvalidValue(message)) => {
                return Err((StatusCode::UNPROCESSABLE_ENTITY, message).into_response());
            }
            Err(error) => {
                tracing::error!("errore interno: {error}");
                return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
            }
        }
    }
    let updated = update_extension(&tenant_ctx.db, &number, &form.display_name)
        .await
        .map_err(|error| {
            tracing::error!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })?;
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
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, StatusCode> {
    let deleted = delete_extension(&tenant_ctx.db, &number)
        .await
        .map_err(crate::trunks::delete_error_status)?;
    if !deleted {
        return Err(StatusCode::NOT_FOUND);
    }
    regenerate_and_reload(&state).await?;
    Ok(StatusCode::OK.into_response())
}

pub fn router(state: AppState) -> Router {
    let list = Router::new()
        .route("/extensions", get(list_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Extensions,
            level: Level::Elenco,
        }));
    let read = Router::new()
        .route("/extensions/{number}", get(get_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Extensions,
            level: Level::Lettura,
        }));
    let write = Router::new()
        .route("/extensions", axum::routing::post(create_handler))
        .route(
            "/extensions/{number}",
            axum::routing::put(update_handler).delete(delete_handler),
        )
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Extensions,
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
