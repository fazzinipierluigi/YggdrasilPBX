//! Rotte REST dei contatti personali (spec §10). Ogni rotta è dichiarata
//! come [`yggdrasil_acl::SelfRoute`]. Tutte dietro
//! [`crate::auth::authenticate_tenant_user`], senza `RequiredPermission`: il
//! proprietario è sempre l'utente della sessione (`TenantUser`), mai un
//! parametro, un campo del corpo o una colonna del CSV. Un id non proprio,
//! inesistente o malformato dà lo stesso 404 con lo stesso corpo. Errori di
//! validazione: 422 con `field` e `message`; importazione oltre 1 MiB: 413.

use crate::auth::TenantUser;
use crate::contacts::rest::{ContactError, detail};
use crate::services::ServiceError;
use crate::services::personal_contacts as service;
use crate::tenant::{AppState, TenantContext};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Extension, Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router, middleware};
use serde::Deserialize;
use serde_json::{Value, json};
use yggdrasil_telephony::contacts::{
    Contact, ContactFields, ContactMatch, ContactPatch, ImportMode, MAX_PERSONAL_IMPORT_BYTES,
    PersonalSettings, contact_label,
};

inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /{tenant}/me",
        reason: "utente autenticato del tenant, solo sui propri dati: legge il proprio profilo, il proprio interno e le proprie scelte",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "PUT /{tenant}/me/settings",
        reason: "utente autenticato del tenant, solo sui propri dati: cambia le proprie scelte",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /{tenant}/me/contacts",
        reason: "utente autenticato del tenant, solo sui propri dati: elenca i propri contatti",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "POST /{tenant}/me/contacts",
        reason: "utente autenticato del tenant, solo sui propri dati: crea un proprio contatto",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /{tenant}/me/contacts/{id}",
        reason: "utente autenticato del tenant, solo sui propri dati: legge un proprio contatto",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "PUT /{tenant}/me/contacts/{id}",
        reason: "utente autenticato del tenant, solo sui propri dati: modifica un proprio contatto",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "DELETE /{tenant}/me/contacts/{id}",
        reason: "utente autenticato del tenant, solo sui propri dati: cancella un proprio contatto",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "POST /{tenant}/me/contacts/delete",
        reason: "utente autenticato del tenant, solo sui propri dati: cancella più propri contatti",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "POST /{tenant}/me/contacts/delete-all",
        reason: "utente autenticato del tenant, solo sui propri dati: cancella tutti i propri contatti",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /{tenant}/me/contacts/lookup",
        reason: "utente autenticato del tenant, solo sui propri dati: cerca un numero fra i propri contatti",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "GET /{tenant}/me/contacts/export",
        reason: "utente autenticato del tenant, solo sui propri dati: esporta i propri contatti in CSV",
    }
}
inventory::submit! {
    yggdrasil_acl::SelfRoute {
        route: "POST /{tenant}/me/contacts/import",
        reason: "utente autenticato del tenant, solo sui propri dati: importa propri contatti da CSV",
    }
}

/// Voce dell'elenco: tutti i campi (sono dati propri) e l'etichetta.
fn item(contact: &Contact) -> Value {
    let mut value = detail(contact);
    value["label"] = json!(contact_label(&contact.fields()));
    value
}

/// I duplicati con il numero in comune (`{id, label, number}`), solo fra i
/// contatti dello stesso proprietario.
async fn duplicates_view(
    state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    saved: &Contact,
    duplicates: &[ContactMatch],
) -> Vec<Value> {
    let mut out = Vec::new();
    for duplicate in duplicates {
        let number = match service::get(state, tenant, owner, &duplicate.id.to_hex()).await {
            Ok(other) => other
                .numbers
                .iter()
                .find(|n| saved.numbers.iter().any(|s| s.key == n.key))
                .map(|n| n.number.clone()),
            Err(_) => None,
        };
        out.push(json!({
            "id": duplicate.id.to_hex(),
            "label": duplicate.label,
            "number": number,
        }));
    }
    out
}

async fn saved_view(
    state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    saved: crate::services::contacts::Saved,
) -> Value {
    let mut value = detail(&saved.contact);
    value["duplicates"] = Value::Array(
        duplicates_view(state, tenant, owner, &saved.contact, &saved.duplicates).await,
    );
    value
}

#[derive(Debug, Deserialize)]
struct IdPath {
    id: String,
}

async fn me_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
) -> Result<Response, ContactError> {
    Ok(Json(service::me(&state, &tenant, &owner).await?).into_response())
}

async fn settings_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Json(settings): Json<PersonalSettings>,
) -> Result<Response, ContactError> {
    Ok(Json(service::settings_set(&state, &tenant, &owner, settings).await?).into_response())
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    page: u64,
}

async fn list_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Query(query): Query<ListQuery>,
) -> Result<Response, ContactError> {
    let page = service::list(&state, &tenant, &owner, &query.q, query.page).await?;
    Ok(Json(json!({
        "items": page.items.iter().map(item).collect::<Vec<_>>(),
        "total": page.total,
        "page": page.page,
        "page_size": page.page_size,
    }))
    .into_response())
}

async fn get_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Path(IdPath { id }): Path<IdPath>,
) -> Result<Response, ContactError> {
    let contact = service::get(&state, &tenant, &owner, &id).await?;
    Ok(Json(detail(&contact)).into_response())
}

async fn create_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Json(fields): Json<ContactFields>,
) -> Result<Response, ContactError> {
    let saved = service::create(&state, &tenant, &owner, fields).await?;
    Ok((
        StatusCode::CREATED,
        Json(saved_view(&state, &tenant, &owner, saved).await),
    )
        .into_response())
}

async fn update_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Path(IdPath { id }): Path<IdPath>,
    Json(patch): Json<ContactPatch>,
) -> Result<Response, ContactError> {
    let saved = service::update(&state, &tenant, &owner, &id, patch).await?;
    Ok(Json(saved_view(&state, &tenant, &owner, saved).await).into_response())
}

async fn delete_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Path(IdPath { id }): Path<IdPath>,
) -> Result<Response, ContactError> {
    service::delete(&state, &tenant, &owner, &id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Debug, Deserialize)]
struct DeleteBody {
    ids: Vec<String>,
}

async fn delete_many_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Json(body): Json<DeleteBody>,
) -> Result<Response, ContactError> {
    let deleted = service::delete_many(&state, &tenant, &owner, &body.ids).await?;
    Ok(Json(json!({ "deleted": deleted })).into_response())
}

#[derive(Debug, Deserialize)]
struct DeleteAllBody {
    #[serde(default)]
    confirm: bool,
}

async fn delete_all_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Json(body): Json<DeleteAllBody>,
) -> Result<Response, ContactError> {
    if !body.confirm {
        return Err(ServiceError::Invalid {
            field: "confirm",
            message: "Serve la conferma per cancellare tutti i contatti".to_string(),
        }
        .into());
    }
    let deleted = service::delete_all(&state, &tenant, &owner).await?;
    Ok(Json(json!({ "deleted": deleted })).into_response())
}

#[derive(Debug, Deserialize)]
struct LookupQuery {
    #[serde(default)]
    number: String,
}

async fn lookup_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Query(query): Query<LookupQuery>,
) -> Result<Response, ContactError> {
    let result = service::lookup(&state, &tenant, &owner, &query.number).await?;
    Ok(Json(json!({
        "keys": result.keys,
        "match": result.matched.map(|m| json!({ "id": m.id.to_hex(), "label": m.label })),
        "name": result.name,
    }))
    .into_response())
}

#[derive(Debug, Deserialize)]
struct ExportQuery {
    #[serde(default)]
    q: String,
}

async fn export_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Query(query): Query<ExportQuery>,
) -> Result<Response, ContactError> {
    let bytes = service::export_csv(&state, &tenant, &owner, &query.q).await?;
    let date = jiff::Zoned::now().strftime("%Y%m%d");
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"contatti-personali-{date}.csv\""),
            ),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
struct ImportQuery {
    mode: ImportMode,
    #[serde(default)]
    dry_run: bool,
}

async fn import_handler(
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(owner)): Extension<TenantUser>,
    Query(query): Query<ImportQuery>,
    body: Bytes,
) -> Result<Response, ContactError> {
    let report =
        service::import_csv(&state, &tenant, &owner, &body, query.mode, query.dry_run).await?;
    let status = if !query.dry_run && !report.errors.is_empty() {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    Ok((status, Json(report)).into_response())
}

pub fn router(state: AppState) -> Router {
    let routes = Router::new()
        .route("/me", get(me_handler))
        .route("/me/settings", put(settings_handler))
        .route("/me/contacts", get(list_handler).post(create_handler))
        .route(
            "/me/contacts/{id}",
            get(get_handler).put(update_handler).delete(delete_handler),
        )
        .route("/me/contacts/delete", post(delete_many_handler))
        .route("/me/contacts/delete-all", post(delete_all_handler))
        .route("/me/contacts/lookup", get(lookup_handler))
        .route("/me/contacts/export", get(export_handler))
        .route(
            "/me/contacts/import",
            post(import_handler).layer(DefaultBodyLimit::max(MAX_PERSONAL_IMPORT_BYTES)),
        );
    crate::mount_with_tenant_prefix(routes)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::auth::authenticate_tenant_user,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            crate::resolve_tenant,
        ))
        .with_state(state)
}
