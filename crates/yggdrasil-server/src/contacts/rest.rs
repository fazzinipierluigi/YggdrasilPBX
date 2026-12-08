//! Rotte REST della rubrica (spec §12). Errori di validazione: 422 con il
//! messaggio; id non valido o sconosciuto: 404; importazione oltre 5 MiB: 413.
//! `Elenco` vede nomi, azienda e numeri; email e note solo da `Lettura`.

use crate::auth::TenantUser;
use crate::services::ServiceError;
use crate::services::contacts::{self as service, ImportReport};
use crate::tenant::{AppState, TenantContext};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Extension, Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router, middleware};
use mongodb::bson::DateTime;
use serde::Deserialize;
use serde_json::{Value, json};
use yggdrasil_acl::{
    Authorized, EffectiveRoles, Elevated, Level, Module, PermissionDeclaration, RequiredPermission,
    effective_level,
};
use yggdrasil_telephony::contacts::{
    Contact, ContactFields, ContactMatch, ContactPatch, ContactsSettings, ImportMode,
    MAX_IMPORT_BYTES,
};

inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Elenco, operation: "contacts.list", route: "GET /{tenant}/contacts" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Lettura, operation: "contacts.get", route: "GET /{tenant}/contacts/{id}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.create", route: "POST /{tenant}/contacts" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.update", route: "PUT /{tenant}/contacts/{id}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.delete", route: "DELETE /{tenant}/contacts/{id}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.delete_many", route: "POST /{tenant}/contacts/delete" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Elenco, operation: "contacts.lookup", route: "GET /{tenant}/contacts/lookup" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Lettura, operation: "contacts.export", route: "GET /{tenant}/contacts/export" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.import", route: "POST /{tenant}/contacts/import" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Lettura, operation: "contacts.settings.read", route: "GET /{tenant}/contacts/settings" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Contacts, level: Level::Scrittura, operation: "contacts.settings.update", route: "PUT /{tenant}/contacts/settings" }
}

/// Errore del servizio: i 422 portano `field` e `message` in JSON.
pub(crate) struct ContactError(pub(crate) ServiceError);

impl From<ServiceError> for ContactError {
    fn from(error: ServiceError) -> Self {
        Self(error)
    }
}

impl IntoResponse for ContactError {
    fn into_response(self) -> Response {
        match self.0 {
            ServiceError::Invalid { field, message } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "field": field, "message": message })),
            )
                .into_response(),
            other => other.into_response(),
        }
    }
}

/// Livello effettivo di chi chiede sul modulo `Contacts` (un grant
/// breakglass attivo vale `Scrittura`, come in `Authorized`).
fn level_of(roles: &EffectiveRoles, elevated: Option<Extension<Elevated>>) -> Level {
    if elevated.is_some_and(|Extension(Elevated(value))| value) {
        Level::Scrittura
    } else {
        effective_level(&roles.0, Module::Contacts)
    }
}

fn at(date: DateTime) -> String {
    date.try_to_rfc3339_string().unwrap_or_default()
}

fn numbers_view(contact: &Contact, detail: bool) -> Vec<Value> {
    contact
        .numbers
        .iter()
        .map(|n| {
            let mut value = json!({ "type": n.r#type, "number": n.number });
            if detail {
                value["e164"] = if n.key.starts_with('+') {
                    json!(n.key)
                } else {
                    Value::Null
                };
            }
            value
        })
        .collect()
}

/// Voce dell'elenco: senza email né note.
fn summary(contact: &Contact) -> Value {
    json!({
        "id": contact.id.to_hex(),
        "label": yggdrasil_telephony::contacts::contact_label(&contact.fields()),
        "first_name": contact.first_name,
        "last_name": contact.last_name,
        "company": contact.company,
        "numbers": numbers_view(contact, false),
    })
}

pub(crate) fn detail(contact: &Contact) -> Value {
    json!({
        "id": contact.id.to_hex(),
        "first_name": contact.first_name,
        "last_name": contact.last_name,
        "company": contact.company,
        "email": contact.email,
        "notes": contact.notes,
        "numbers": numbers_view(contact, true),
        "created_at": at(contact.created_at),
        "updated_at": at(contact.updated_at),
    })
}

/// I duplicati con il numero in comune (`{id, label, number}`).
async fn duplicates_view(
    state: &AppState,
    tenant: &TenantContext,
    saved: &Contact,
    duplicates: &[ContactMatch],
) -> Vec<Value> {
    let mut out = Vec::new();
    for duplicate in duplicates {
        let number = match service::get(state, tenant, Level::Elenco, &duplicate.id.to_hex()).await
        {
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

async fn saved_view(state: &AppState, tenant: &TenantContext, saved: service::Saved) -> Value {
    let mut value = detail(&saved.contact);
    value["duplicates"] =
        Value::Array(duplicates_view(state, tenant, &saved.contact, &saved.duplicates).await);
    value
}

/// Il segmento `{id}`: il prefisso del tenant ha un suo parametro, quindi
/// serve una struct e non una stringa.
#[derive(Debug, Deserialize)]
struct IdPath {
    id: String,
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    page: u64,
}

async fn list_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(roles): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
    Query(query): Query<ListQuery>,
) -> Result<Response, ContactError> {
    let level = level_of(&roles, elevated);
    let page = service::list(&state, &tenant, level, &query.q, query.page).await?;
    Ok(Json(json!({
        "items": page.items.iter().map(summary).collect::<Vec<_>>(),
        "total": page.total,
        "page": page.page,
        "page_size": page.page_size,
    }))
    .into_response())
}

async fn get_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(roles): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
    Path(IdPath { id }): Path<IdPath>,
) -> Result<Response, ContactError> {
    let level = level_of(&roles, elevated);
    let contact = service::get(&state, &tenant, level, &id).await?;
    Ok(Json(detail(&contact)).into_response())
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Json(fields): Json<ContactFields>,
) -> Result<Response, ContactError> {
    let saved = service::create(&state, &tenant, &user, fields).await?;
    Ok((
        StatusCode::CREATED,
        Json(saved_view(&state, &tenant, saved).await),
    )
        .into_response())
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Path(IdPath { id }): Path<IdPath>,
    Json(patch): Json<ContactPatch>,
) -> Result<Response, ContactError> {
    let saved = service::update(&state, &tenant, &user, &id, patch).await?;
    Ok(Json(saved_view(&state, &tenant, saved).await).into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Path(IdPath { id }): Path<IdPath>,
) -> Result<Response, ContactError> {
    service::delete(&state, &tenant, &user, &id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Debug, Deserialize)]
struct DeleteBody {
    ids: Vec<String>,
}

async fn delete_many_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Json(body): Json<DeleteBody>,
) -> Result<Response, ContactError> {
    let deleted = service::delete_many(&state, &tenant, &user, &body.ids).await?;
    Ok(Json(json!({ "deleted": deleted })).into_response())
}

#[derive(Debug, Deserialize)]
struct LookupQuery {
    #[serde(default)]
    number: String,
}

async fn lookup_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Query(query): Query<LookupQuery>,
) -> Result<Response, ContactError> {
    let result = service::lookup(&state, &tenant, &query.number).await?;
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
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Query(query): Query<ExportQuery>,
) -> Result<Response, ContactError> {
    let bytes = service::export_csv(&state, &tenant, &user, &query.q).await?;
    let date = jiff::Zoned::now().strftime("%Y%m%d");
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!(
                    "attachment; filename=\"rubrica-{}-{date}.csv\"",
                    tenant.slug.as_str()
                ),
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
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Query(query): Query<ImportQuery>,
    body: Bytes,
) -> Result<Response, ContactError> {
    let report: ImportReport =
        service::import_csv(&state, &tenant, &user, &body, query.mode, query.dry_run).await?;
    let status = if !query.dry_run && !report.errors.is_empty() {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    Ok((status, Json(report)).into_response())
}

async fn settings_get_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
) -> Result<Response, ContactError> {
    Ok(Json(service::settings_get(&state, &tenant).await?).into_response())
}

async fn settings_put_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant): Extension<TenantContext>,
    Extension(TenantUser(user)): Extension<TenantUser>,
    Json(settings): Json<ContactsSettings>,
) -> Result<Response, ContactError> {
    Ok(Json(service::settings_set(&state, &tenant, &user, settings).await?).into_response())
}

fn with_permission(router: Router<AppState>, level: Level) -> Router<AppState> {
    router.route_layer(axum::Extension(RequiredPermission {
        module: Module::Contacts,
        level,
    }))
}

pub fn router(state: AppState) -> Router {
    let list = with_permission(
        Router::new()
            .route("/contacts", get(list_handler))
            .route("/contacts/lookup", get(lookup_handler)),
        Level::Elenco,
    );
    let read = with_permission(
        Router::new()
            .route("/contacts/export", get(export_handler))
            .route("/contacts/settings", get(settings_get_handler))
            .route("/contacts/{id}", get(get_handler)),
        Level::Lettura,
    );
    let write = with_permission(
        Router::new()
            .route("/contacts", post(create_handler))
            .route("/contacts/delete", post(delete_many_handler))
            .route(
                "/contacts/import",
                post(import_handler).layer(DefaultBodyLimit::max(MAX_IMPORT_BYTES)),
            )
            .route("/contacts/settings", put(settings_put_handler))
            .route("/contacts/{id}", put(update_handler).delete(delete_handler)),
        Level::Scrittura,
    );

    crate::mount_with_tenant_prefix(list.merge(read).merge(write))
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
