//! Contatti e scelte personali nella v1 (spec Fase 4 §11.2): handler sottili
//! sopra `services::personal_contacts`. Ogni rotta è una `SelfRoute` con
//! [`V1Me`] (pezzo 10, spec §11.1): la sessione o un token personale con
//! `me_access`. Il proprietario è sempre l'utente della credenziale, mai un
//! parametro, un campo del corpo o una colonna del CSV; un id non proprio,
//! inesistente o malformato dà lo stesso 404. Un'applicazione riceve 403
//! `user_required`, un token personale senza `me_access` 403 `forbidden`.
//! L'attore dell'audit è quello della credenziale
//! ([`super::V1Caller::audit_name`]): `personale:<user_id>:<token_id>` per
//! un token personale (spec §15).

use super::contacts::{
    BulkDeleteBody, ContactDetail, ContactInput, ContactListQuery, ContactPatchInput, DeletedBody,
    ExportQuery, ImportQuery, ImportReportBody, LookupBody, LookupQuery, SavedContactBody,
    csv_body, csv_download, duplicates_with, import_result, page_of,
};
use super::error::ErrorBody;
use super::extract::{V1Json, V1Me, V1Query};
use super::page::ListResponse;
use crate::api_v1::ApiError;
use crate::services::ServiceError;
use crate::services::personal_contacts::{self as service, Me, PersonalSettingsPatch};
use crate::tenant::AppState;
use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use yggdrasil_telephony::contacts::{Contact, contact_label};

macro_rules! self_route {
    ($route:literal, $reason:literal) => {
        inventory::submit! {
            yggdrasil_acl::SelfRoute {
                route: $route,
                reason: concat!(
                    "utente della sessione o del suo token personale, solo sui propri dati: ",
                    $reason
                ),
            }
        }
    };
}

self_route!("GET /api/v1/me/contacts", "elenca i propri contatti");
self_route!("POST /api/v1/me/contacts", "crea un proprio contatto");
self_route!("GET /api/v1/me/contacts/{id}", "legge un proprio contatto");
self_route!(
    "PATCH /api/v1/me/contacts/{id}",
    "modifica un proprio contatto"
);
self_route!(
    "DELETE /api/v1/me/contacts/{id}",
    "cancella un proprio contatto"
);
self_route!(
    "POST /api/v1/me/contacts/bulk-delete",
    "cancella più propri contatti"
);
self_route!(
    "POST /api/v1/me/contacts/delete-all",
    "cancella tutti i propri contatti"
);
self_route!(
    "GET /api/v1/me/contacts/lookup",
    "cerca un numero fra i propri contatti"
);
self_route!(
    "GET /api/v1/me/contacts/export",
    "esporta i propri contatti in CSV"
);
self_route!(
    "POST /api/v1/me/contacts/import",
    "importa propri contatti da CSV"
);
self_route!("GET /api/v1/me/settings", "legge le proprie scelte");
self_route!("PATCH /api/v1/me/settings", "cambia le proprie scelte");

/// Voce dell'elenco dei contatti personali: tutti i campi (sono dati
/// propri) e l'etichetta.
#[derive(Debug, Serialize, ToSchema)]
pub struct PersonalContactItem {
    #[serde(flatten)]
    pub contact: ContactDetail,
    pub label: String,
}

impl From<Contact> for PersonalContactItem {
    fn from(contact: Contact) -> Self {
        Self {
            label: contact_label(&contact.fields()),
            contact: contact.into(),
        }
    }
}

/// Conferma della cancellazione di tutti i propri contatti.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct DeleteAllBody {
    /// Deve essere `true`.
    #[serde(default)]
    pub confirm: bool,
}

/// Quando e da dove un telefono ha scaricato i propri contatti.
#[derive(Debug, Serialize, ToSchema)]
pub struct PhoneDirectoryLastBody {
    /// RFC 3339.
    pub at: String,
    pub ip: String,
}

/// Le scelte personali dell'utente della sessione.
#[derive(Debug, Serialize, ToSchema)]
pub struct PersonalSettingsBody {
    /// Usa i propri contatti per il nome del chiamante.
    pub caller_name: bool,
    /// Mostra i propri contatti sui telefoni del proprio interno.
    pub phone_directory: bool,
    /// Ultimo scaricamento dei propri contatti da un telefono; `null` se mai.
    pub phone_directory_last: Option<PhoneDirectoryLastBody>,
}

impl From<Me> for PersonalSettingsBody {
    fn from(me: Me) -> Self {
        Self {
            caller_name: me.settings.caller_name,
            phone_directory: me.settings.phone_directory,
            phone_directory_last: me.phone_directory_last.map(|last| PhoneDirectoryLastBody {
                at: last.at,
                ip: last.ip,
            }),
        }
    }
}

/// Scelte da cambiare: un campo assente resta com'è.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct PersonalSettingsInput {
    pub caller_name: Option<bool>,
    pub phone_directory: Option<bool>,
}

async fn saved_body(
    state: &AppState,
    me: &V1Me,
    saved: crate::services::contacts::Saved,
) -> SavedContactBody {
    let owner = me.user_id.as_str();
    let duplicates = duplicates_with(&saved.contact, &saved.duplicates, |id| async move {
        service::get(state, &me.ctx, owner, &id).await.ok()
    })
    .await;
    SavedContactBody {
        contact: saved.contact.into(),
        duplicates,
    }
}

/// I propri contatti, ordinati per cognome, nome e azienda.
#[utoipa::path(
    get, path = "/api/v1/me/contacts", tag = "me",
    params(ContactListQuery),
    responses(
        (status = 200, body = ListResponse<PersonalContactItem>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    me: V1Me,
    V1Query(query): V1Query<ContactListQuery>,
) -> Result<Json<ListResponse<PersonalContactItem>>, ApiError> {
    let page = query.page().to_page_request()?;
    let found = service::list_page(&state, &me.ctx, &me.user_id, &query.q, page).await?;
    Ok(Json(page_of(found, PersonalContactItem::from)))
}

/// Crea un proprio contatto; la risposta segnala i propri duplicati.
#[utoipa::path(
    post, path = "/api/v1/me/contacts", tag = "me",
    request_body = ContactInput,
    responses(
        (status = 201, body = SavedContactBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn create(
    State(state): State<AppState>,
    me: V1Me,
    V1Json(body): V1Json<ContactInput>,
) -> Result<(StatusCode, Json<SavedContactBody>), ApiError> {
    let saved = service::create(
        &state,
        &me.ctx,
        &me.user_id,
        &me.caller.audit_name(),
        body.into(),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(saved_body(&state, &me, saved).await),
    ))
}

/// Un proprio contatto.
#[utoipa::path(
    get, path = "/api/v1/me/contacts/{id}", tag = "me",
    params(("id" = String, Path)),
    responses(
        (status = 200, body = ContactDetail),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_one(
    State(state): State<AppState>,
    me: V1Me,
    Path(id): Path<String>,
) -> Result<Json<ContactDetail>, ApiError> {
    let contact = service::get(&state, &me.ctx, &me.user_id, &id).await?;
    Ok(Json(contact.into()))
}

/// Modifica i campi presenti di un proprio contatto.
#[utoipa::path(
    patch, path = "/api/v1/me/contacts/{id}", tag = "me",
    params(("id" = String, Path)),
    request_body = ContactPatchInput,
    responses(
        (status = 200, body = SavedContactBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch(
    State(state): State<AppState>,
    me: V1Me,
    Path(id): Path<String>,
    V1Json(body): V1Json<ContactPatchInput>,
) -> Result<Json<SavedContactBody>, ApiError> {
    let saved = service::update(
        &state,
        &me.ctx,
        &me.user_id,
        &me.caller.audit_name(),
        &id,
        body.into(),
    )
    .await?;
    Ok(Json(saved_body(&state, &me, saved).await))
}

/// Cancella un proprio contatto.
#[utoipa::path(
    delete, path = "/api/v1/me/contacts/{id}", tag = "me",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Contatto cancellato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_one(
    State(state): State<AppState>,
    me: V1Me,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete(&state, &me.ctx, &me.user_id, &me.caller.audit_name(), &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Cancella più propri contatti (al massimo 1000 id); gli id altrui non
/// contano.
#[utoipa::path(
    post, path = "/api/v1/me/contacts/bulk-delete", tag = "me",
    request_body = BulkDeleteBody,
    responses(
        (status = 200, body = DeletedBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn bulk_delete(
    State(state): State<AppState>,
    me: V1Me,
    V1Json(body): V1Json<BulkDeleteBody>,
) -> Result<Json<DeletedBody>, ApiError> {
    let deleted = service::delete_many(
        &state,
        &me.ctx,
        &me.user_id,
        &me.caller.audit_name(),
        &body.ids,
    )
    .await?;
    Ok(Json(DeletedBody { deleted }))
}

/// Cancella tutti i propri contatti; serve `{"confirm": true}`.
#[utoipa::path(
    post, path = "/api/v1/me/contacts/delete-all", tag = "me",
    request_body = DeleteAllBody,
    responses(
        (status = 200, body = DeletedBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_all(
    State(state): State<AppState>,
    me: V1Me,
    V1Json(body): V1Json<DeleteAllBody>,
) -> Result<Json<DeletedBody>, ApiError> {
    if !body.confirm {
        return Err(ServiceError::Invalid {
            field: "confirm",
            message: "Serve la conferma per cancellare tutti i contatti".to_string(),
        }
        .into());
    }
    let deleted =
        service::delete_all(&state, &me.ctx, &me.user_id, &me.caller.audit_name()).await?;
    Ok(Json(DeletedBody { deleted }))
}

/// Cerca un numero fra i propri contatti.
#[utoipa::path(
    get, path = "/api/v1/me/contacts/lookup", tag = "me",
    params(LookupQuery),
    responses(
        (status = 200, body = LookupBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn lookup(
    State(state): State<AppState>,
    me: V1Me,
    V1Query(query): V1Query<LookupQuery>,
) -> Result<Json<LookupBody>, ApiError> {
    let result = service::lookup(&state, &me.ctx, &me.user_id, &query.number).await?;
    Ok(Json(result.into()))
}

/// CSV dei propri contatti (con `q` come filtro).
#[utoipa::path(
    get, path = "/api/v1/me/contacts/export", tag = "me",
    params(ExportQuery),
    responses(
        (status = 200, description = "File CSV", content_type = "text/csv", body = String),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn export(
    State(state): State<AppState>,
    me: V1Me,
    V1Query(query): V1Query<ExportQuery>,
) -> Result<Response, ApiError> {
    let bytes = service::export_csv(
        &state,
        &me.ctx,
        &me.user_id,
        &me.caller.audit_name(),
        &query.q,
    )
    .await?;
    Ok(csv_download(
        crate::panel_files::personal_export_filename(),
        bytes,
    ))
}

/// Importa propri contatti da un CSV (al massimo 1 MiB e 2000 righe).
#[utoipa::path(
    post, path = "/api/v1/me/contacts/import", tag = "me",
    params(ImportQuery),
    request_body(content = String, content_type = "text/csv"),
    responses(
        (status = 200, body = ImportReportBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 413, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn import(
    State(state): State<AppState>,
    me: V1Me,
    V1Query(query): V1Query<ImportQuery>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Json<ImportReportBody>, ApiError> {
    let body = csv_body(body, "Il file supera 1 MiB.")?;
    let report = service::import_csv(
        &state,
        &me.ctx,
        &me.user_id,
        &me.caller.audit_name(),
        &body,
        query.mode,
        query.dry_run,
    )
    .await?;
    import_result(report, query.dry_run)
}

/// Le proprie scelte e l'ultimo scaricamento dei propri contatti.
#[utoipa::path(
    get, path = "/api/v1/me/settings", tag = "me",
    responses(
        (status = 200, body = PersonalSettingsBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn settings_get(
    State(state): State<AppState>,
    me: V1Me,
) -> Result<Json<PersonalSettingsBody>, ApiError> {
    let me = service::me(&state, &me.ctx, &me.user_id).await?;
    Ok(Json(me.into()))
}

/// Cambia le scelte presenti nel corpo.
#[utoipa::path(
    patch, path = "/api/v1/me/settings", tag = "me",
    request_body = PersonalSettingsInput,
    responses(
        (status = 200, body = PersonalSettingsBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn settings_patch(
    State(state): State<AppState>,
    me: V1Me,
    V1Json(body): V1Json<PersonalSettingsInput>,
) -> Result<Json<PersonalSettingsBody>, ApiError> {
    let owner = &me.user_id;
    service::settings_set(
        &state,
        &me.ctx,
        owner,
        &me.caller.audit_name(),
        PersonalSettingsPatch {
            caller_name: body.caller_name,
            phone_directory: body.phone_directory,
        },
    )
    .await?;
    let me = service::me(&state, &me.ctx, owner).await?;
    Ok(Json(me.into()))
}
