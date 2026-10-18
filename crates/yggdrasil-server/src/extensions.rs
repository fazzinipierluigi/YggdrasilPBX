//! Rotte CRUD `Extensions`, protette da RBAC (§4.4 kickoff, vedi
//! `crates/yggdrasil-acl`). Prima rotta di dominio reale del progetto:
//! ogni handler dichiara esplicitamente `(Module, Level)` richiesti tramite
//! `PermissionDeclaration` raccolte via `inventory` e verificate a runtime
//! dall'estrattore [`yggdrasil_acl::Authorized`]. Le mutazioni (create/
//! update/delete) rigenerano la configurazione Asterisk e notificano il
//! reload (vedi `yggdrasil_telephony::config_gen::generate_config` e
//! `AppState::asterisk_reload`).

use crate::services::ServiceError;
use crate::services::extensions::{self as service, ExtensionChanges, NewExtension};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};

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

// Nota: la password SIP esce dal server SOLO nella risposta di creazione
// (`CreatedExtension`), mai in `ExtensionInfo` (usata da list/get). È
// l'unica occasione in cui l'API restituisce il segreto necessario a
// configurare un telefono; dopo la creazione va letto da `pjsip.conf` sul
// server o rigenerato (vedi `services::extensions::regenerate_sip_password`).
//
// Gli handler sono adattatori sottili su `services::extensions`: estraggono
// il form e traducono l'esito; regole, codici e corpi sono dello strato di
// servizio (`ServiceError` implementa `IntoResponse`).

async fn list_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    let extensions = service::list_extensions(&state, &tenant_ctx).await?;
    Ok(Json(extensions).into_response())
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
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    let extension = service::get_extension(&state, &tenant_ctx, &number).await?;
    Ok(Json(extension).into_response())
}

#[derive(Debug, Deserialize)]
struct CreateExtensionForm {
    number: String,
    display_name: String,
    /// Facoltativo; vuoto equivale ad assente.
    outbound_caller_id: Option<String>,
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<CreateExtensionForm>,
) -> Result<Response, ServiceError> {
    let input = NewExtension {
        number: form.number,
        display_name: form.display_name,
        outbound_caller_id: form.outbound_caller_id,
    };
    let created = service::create_extension(&state, &tenant_ctx, input).await?;
    Ok((StatusCode::CREATED, Json(created)).into_response())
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

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Form(form): Form<UpdateExtensionForm>,
) -> Result<Response, ServiceError> {
    let changes = ExtensionChanges {
        display_name: form.display_name,
        outbound_caller_id: form.outbound_caller_id,
    };
    service::update_extension(&state, &tenant_ctx, &number, changes).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    service::delete_extension(&state, &tenant_ctx, &number).await?;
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
