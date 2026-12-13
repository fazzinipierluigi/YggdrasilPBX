//! Rubrica condivisa nella v1 (spec Fase 4 §11.1): handler sottili sopra
//! `services::contacts`, con la guardia `Contacts` di [`super::V1_ROUTES`].
//! Il livello del chiamante (sessione o applicazione) decide la vista:
//! sotto `Lettura` email e note non escono. L'attore dell'audit è
//! [`super::V1Caller::audit_name`].
//!
//! Le viste del contatto (voce dell'elenco, dettaglio, duplicati, rapporto
//! d'importazione) servono anche ai contatti personali ([`super::personal`]).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse};
use crate::api_v1::ApiError;
use crate::services::contacts::{self as service, ImportReport, LookupResult, SettingsView};
use crate::services::users::Page;
use crate::tenant::{AppState, TenantContext};
use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::contacts::{
    CallerNameMode, Contact, ContactFields, ContactMatch, ContactNumber, ContactPatch,
    ContactsSettings, ImportMode, NumberType, RowError, contact_label,
};

fn rfc3339(date: DateTime) -> String {
    date.try_to_rfc3339_string().unwrap_or_default()
}

/// Numero di un contatto nell'elenco.
#[derive(Debug, Serialize, ToSchema)]
pub struct NumberSummary {
    /// `ufficio`, `cellulare`, `casa`, `fax` o `altro`.
    #[schema(value_type = String)]
    pub r#type: NumberType,
    /// Come è stato scritto.
    pub number: String,
}

/// Numero di un contatto nel dettaglio: in più la forma E.164, se il numero
/// ne ha una.
#[derive(Debug, Serialize, ToSchema)]
pub struct NumberDetail {
    #[schema(value_type = String)]
    pub r#type: NumberType,
    pub number: String,
    pub e164: Option<String>,
}

fn e164_of(key: &str) -> Option<String> {
    key.starts_with('+').then(|| key.to_string())
}

/// Voce dell'elenco della rubrica: senza email né note.
#[derive(Debug, Serialize, ToSchema)]
pub struct ContactSummary {
    pub id: String,
    /// Nome da mostrare (nome e cognome, o l'azienda).
    pub label: String,
    pub first_name: String,
    pub last_name: String,
    pub company: String,
    pub numbers: Vec<NumberSummary>,
}

impl From<Contact> for ContactSummary {
    fn from(contact: Contact) -> Self {
        Self {
            id: contact.id.to_hex(),
            label: contact_label(&contact.fields()),
            numbers: contact
                .numbers
                .into_iter()
                .map(|n| NumberSummary {
                    r#type: n.r#type,
                    number: n.number,
                })
                .collect(),
            first_name: contact.first_name,
            last_name: contact.last_name,
            company: contact.company,
        }
    }
}

/// Dettaglio di un contatto.
#[derive(Debug, Serialize, ToSchema)]
pub struct ContactDetail {
    pub id: String,
    pub first_name: String,
    pub last_name: String,
    pub company: String,
    /// Vuota sotto `Contacts: Lettura`.
    pub email: String,
    /// Vuote sotto `Contacts: Lettura`.
    pub notes: String,
    pub numbers: Vec<NumberDetail>,
    /// RFC 3339.
    pub created_at: String,
    /// RFC 3339.
    pub updated_at: String,
}

impl From<Contact> for ContactDetail {
    fn from(contact: Contact) -> Self {
        Self {
            id: contact.id.to_hex(),
            first_name: contact.first_name,
            last_name: contact.last_name,
            company: contact.company,
            email: contact.email,
            notes: contact.notes,
            numbers: contact
                .numbers
                .into_iter()
                .map(|n| NumberDetail {
                    e164: e164_of(&n.key),
                    r#type: n.r#type,
                    number: n.number,
                })
                .collect(),
            created_at: rfc3339(contact.created_at),
            updated_at: rfc3339(contact.updated_at),
        }
    }
}

/// Un altro contatto con un numero in comune.
#[derive(Debug, Serialize, ToSchema)]
pub struct DuplicateBody {
    pub id: String,
    pub label: String,
    /// Il numero in comune, come è scritto nell'altro contatto.
    pub number: Option<String>,
}

/// Contatto appena creato o modificato, con i duplicati.
#[derive(Debug, Serialize, ToSchema)]
pub struct SavedContactBody {
    #[serde(flatten)]
    pub contact: ContactDetail,
    pub duplicates: Vec<DuplicateBody>,
}

/// I duplicati di `saved` con il numero in comune: `other` legge l'altro
/// contatto (rubrica o contatti personali dello stesso proprietario).
pub(super) async fn duplicates_with<F, Fut>(
    saved: &Contact,
    duplicates: &[ContactMatch],
    other: F,
) -> Vec<DuplicateBody>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Option<Contact>>,
{
    let mut out = Vec::with_capacity(duplicates.len());
    for duplicate in duplicates {
        let number = other(duplicate.id.to_hex()).await.and_then(|other| {
            other
                .numbers
                .iter()
                .find(|n| saved.numbers.iter().any(|s| s.key == n.key))
                .map(|n| n.number.clone())
        });
        out.push(DuplicateBody {
            id: duplicate.id.to_hex(),
            label: duplicate.label.clone(),
            number,
        });
    }
    out
}

/// Numero come arriva nel corpo.
#[derive(Debug, Deserialize, ToSchema)]
pub struct NumberInput {
    /// `ufficio`, `cellulare`, `casa`, `fax` o `altro`.
    #[schema(value_type = String)]
    pub r#type: NumberType,
    pub number: String,
}

impl From<NumberInput> for ContactNumber {
    fn from(input: NumberInput) -> Self {
        Self {
            r#type: input.r#type,
            number: input.number,
        }
    }
}

/// Campi di un contatto nuovo: serve un nome, un cognome o un'azienda.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct ContactInput {
    #[serde(default)]
    pub first_name: String,
    #[serde(default)]
    pub last_name: String,
    #[serde(default)]
    pub company: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub numbers: Vec<NumberInput>,
}

impl From<ContactInput> for ContactFields {
    fn from(input: ContactInput) -> Self {
        Self {
            first_name: input.first_name,
            last_name: input.last_name,
            company: input.company,
            email: input.email,
            notes: input.notes,
            numbers: input.numbers.into_iter().map(Into::into).collect(),
        }
    }
}

/// Modifica: i campi assenti restano; un testo o un elenco vuoto svuota.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct ContactPatchInput {
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub company: Option<String>,
    pub email: Option<String>,
    pub notes: Option<String>,
    pub numbers: Option<Vec<NumberInput>>,
}

impl From<ContactPatchInput> for ContactPatch {
    fn from(input: ContactPatchInput) -> Self {
        Self {
            first_name: input.first_name,
            last_name: input.last_name,
            company: input.company,
            email: input.email,
            notes: input.notes,
            numbers: input
                .numbers
                .map(|numbers| numbers.into_iter().map(Into::into).collect()),
        }
    }
}

/// Elenco della rubrica: ricerca e cursore.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ContactListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// Testo cercato in nome, cognome, azienda, email e numeri (al massimo
    /// 100 caratteri).
    #[serde(default)]
    pub q: String,
}

impl ContactListQuery {
    pub(super) fn page(&self) -> ListQuery {
        ListQuery {
            limit: self.limit,
            cursor: self.cursor.clone(),
        }
    }
}

/// Pagina di contatti nella vista `view`.
pub(super) fn page_of<T>(page: Page<Contact>, view: fn(Contact) -> T) -> ListResponse<T> {
    ListResponse::from_page(Page {
        items: page.items.into_iter().map(view).collect(),
        next_after: page.next_after,
    })
}

/// Cancellazione di più contatti (al massimo 1000).
#[derive(Debug, Deserialize, ToSchema)]
pub struct BulkDeleteBody {
    pub ids: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DeletedBody {
    pub deleted: u64,
}

/// Numero cercato.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LookupQuery {
    #[serde(default)]
    pub number: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MatchBody {
    pub id: String,
    pub label: String,
}

/// Che nome avrebbe un numero.
#[derive(Debug, Serialize, ToSchema)]
pub struct LookupBody {
    /// Il contatto trovato, se c'è.
    #[serde(rename = "match")]
    pub matched: Option<MatchBody>,
    /// Il nome che il centralino mostrerebbe.
    pub name: Option<String>,
}

impl From<LookupResult> for LookupBody {
    fn from(result: LookupResult) -> Self {
        Self {
            matched: result.matched.map(|m| MatchBody {
                id: m.id.to_hex(),
                label: m.label,
            }),
            name: result.name,
        }
    }
}

/// Filtro dell'esportazione.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ExportQuery {
    #[serde(default)]
    pub q: String,
}

/// Modo dell'importazione e anteprima.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ImportQuery {
    /// `aggiungi` o `sostituisci`.
    #[param(value_type = String)]
    pub mode: ImportMode,
    /// Vero: solo il rapporto, nessuna scrittura.
    #[serde(default)]
    pub dry_run: bool,
}

/// Riga rifiutata di un file importato.
#[derive(Debug, Serialize, ToSchema)]
pub struct RowErrorBody {
    /// Dalla riga 1 del file (l'intestazione).
    pub row: usize,
    pub column: String,
    pub message: String,
}

impl From<RowError> for RowErrorBody {
    fn from(error: RowError) -> Self {
        Self {
            row: error.row,
            column: error.column,
            message: error.message,
        }
    }
}

/// Rapporto di un'importazione (anche in anteprima).
#[derive(Debug, Serialize, ToSchema)]
pub struct ImportReportBody {
    pub created: u64,
    pub updated: u64,
    pub deleted: u64,
    pub warnings: Vec<String>,
    /// Solo in anteprima: senza `dry_run` un file con errori è 422
    /// `import_rejected`.
    pub errors: Vec<RowErrorBody>,
    /// Errori oltre i primi elencati.
    pub more: u64,
}

/// Il rapporto come risposta: con errori e senza anteprima nulla è stato
/// scritto e la risposta è 422 `import_rejected` con le righe in
/// `error.rows` (le altre oltre le elencate nel messaggio).
/// Un'importazione non scritta perché ha errori: solo fuori dall'anteprima.
/// La regola è la stessa per la v1 e per il pannello.
pub(crate) fn import_rejected(report: &ImportReport, dry_run: bool) -> bool {
    !dry_run && !report.errors.is_empty()
}

pub(super) fn import_result(
    report: ImportReport,
    dry_run: bool,
) -> Result<Json<ImportReportBody>, ApiError> {
    if import_rejected(&report, dry_run) {
        let rows = report
            .errors
            .into_iter()
            .map(|error| serde_json::to_value(RowErrorBody::from(error)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| {
                tracing::error!("errore interno: {error}");
                ApiError::internal()
            })?;
        let mut error = ApiError::import_rejected(rows);
        if report.more > 0 {
            error.message = format!(
                "Importazione rifiutata: correggi le righe indicate (e altre {} righe con errori).",
                report.more
            );
        }
        return Err(error);
    }
    Ok(Json(ImportReportBody {
        created: report.created,
        updated: report.updated,
        deleted: report.deleted,
        warnings: report.warnings,
        errors: report.errors.into_iter().map(Into::into).collect(),
        more: report.more,
    }))
}

/// Il corpo CSV di un'importazione: oltre il limite della rotta 413
/// `validation` su `file`, col corpo unico.
pub(super) fn csv_body(
    body: Result<Bytes, BytesRejection>,
    too_large: &str,
) -> Result<Bytes, ApiError> {
    body.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "validation", too_large).with_field("file")
        } else {
            ApiError::validation("file", "Il file non si può leggere.")
        }
    })
}

/// File CSV scaricato con il nome `filename` (anche dal pannello).
pub(crate) fn csv_download(filename: String, bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
        ],
        bytes,
    )
        .into_response()
}

/// Contatori del servizio di ricerca del nome.
#[derive(Debug, Serialize, ToSchema)]
pub struct LookupStatsBody {
    pub active: bool,
    pub hits: u64,
    pub misses: u64,
    pub refused: u64,
    pub errors: u64,
    /// RFC 3339.
    pub last_hit: Option<String>,
}

/// Impostazioni del nome del chiamante e stato del servizio di ricerca.
#[derive(Debug, Serialize, ToSchema)]
pub struct ContactsSettingsBody {
    /// `sempre`, `se_manca` o `mai`.
    #[schema(value_type = String)]
    pub caller_name: CallerNameMode,
    pub lookup: LookupStatsBody,
}

impl From<SettingsView> for ContactsSettingsBody {
    fn from(view: SettingsView) -> Self {
        Self {
            caller_name: view.caller_name,
            lookup: LookupStatsBody {
                active: view.lookup.active,
                hits: view.lookup.hits,
                misses: view.lookup.misses,
                refused: view.lookup.refused,
                errors: view.lookup.errors,
                last_hit: view.lookup.last_hit,
            },
        }
    }
}

/// Nuove impostazioni del nome del chiamante.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct ContactsSettingsInput {
    /// `sempre` (predefinito), `se_manca` o `mai`.
    #[schema(value_type = String)]
    pub caller_name: CallerNameMode,
}

/// Livello del chiamante sulla rubrica.
fn level(session: &V1Tenant) -> Level {
    session.caller.level(Module::Contacts)
}

async fn saved_body(
    state: &AppState,
    tenant: &TenantContext,
    saved: service::Saved,
) -> SavedContactBody {
    let duplicates = duplicates_with(&saved.contact, &saved.duplicates, |id| async move {
        service::get(state, tenant, Level::Elenco, &id).await.ok()
    })
    .await;
    SavedContactBody {
        contact: saved.contact.into(),
        duplicates,
    }
}

/// Rubrica: voci senza email né note, ordinate per cognome, nome e azienda.
#[utoipa::path(
    get, path = "/api/v1/contacts", tag = "contacts",
    params(ContactListQuery),
    responses(
        (status = 200, body = ListResponse<ContactSummary>),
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
    session: V1Tenant,
    V1Query(query): V1Query<ContactListQuery>,
) -> Result<Json<ListResponse<ContactSummary>>, ApiError> {
    let page = query.page().to_page_request()?;
    let found = service::list_page(&state, &session.ctx, level(&session), &query.q, page).await?;
    Ok(Json(page_of(found, ContactSummary::from)))
}

/// Crea un contatto; la risposta segnala i contatti con un numero in comune.
#[utoipa::path(
    post, path = "/api/v1/contacts", tag = "contacts",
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
    session: V1Tenant,
    V1Json(body): V1Json<ContactInput>,
) -> Result<(StatusCode, Json<SavedContactBody>), ApiError> {
    let saved = service::create(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        body.into(),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(saved_body(&state, &session.ctx, saved).await),
    ))
}

/// Dettaglio di un contatto (email, note, numeri in forma E.164).
#[utoipa::path(
    get, path = "/api/v1/contacts/{id}", tag = "contacts",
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
    session: V1Tenant,
    Path(id): Path<String>,
) -> Result<Json<ContactDetail>, ApiError> {
    let contact = service::get(&state, &session.ctx, level(&session), &id).await?;
    Ok(Json(contact.into()))
}

/// Modifica i campi presenti; la risposta segnala i duplicati.
#[utoipa::path(
    patch, path = "/api/v1/contacts/{id}", tag = "contacts",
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
    session: V1Tenant,
    Path(id): Path<String>,
    V1Json(body): V1Json<ContactPatchInput>,
) -> Result<Json<SavedContactBody>, ApiError> {
    let saved = service::update(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &id,
        body.into(),
    )
    .await?;
    Ok(Json(saved_body(&state, &session.ctx, saved).await))
}

/// Cancella un contatto.
#[utoipa::path(
    delete, path = "/api/v1/contacts/{id}", tag = "contacts",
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
    session: V1Tenant,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete(&state, &session.ctx, &session.caller.audit_name(), &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Cancella più contatti (al massimo 1000 id).
#[utoipa::path(
    post, path = "/api/v1/contacts/bulk-delete", tag = "contacts",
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
    session: V1Tenant,
    V1Json(body): V1Json<BulkDeleteBody>,
) -> Result<Json<DeletedBody>, ApiError> {
    let deleted = service::delete_many(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &body.ids,
    )
    .await?;
    Ok(Json(DeletedBody { deleted }))
}

/// Che nome avrebbe un numero nella rubrica.
#[utoipa::path(
    get, path = "/api/v1/contacts/lookup", tag = "contacts",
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
    session: V1Tenant,
    V1Query(query): V1Query<LookupQuery>,
) -> Result<Json<LookupBody>, ApiError> {
    let result = service::lookup(&state, &session.ctx, &query.number).await?;
    Ok(Json(result.into()))
}

/// CSV della rubrica (con `q` come filtro); voce d'audit `contacts.export`.
#[utoipa::path(
    get, path = "/api/v1/contacts/export", tag = "contacts",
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
    session: V1Tenant,
    V1Query(query): V1Query<ExportQuery>,
) -> Result<Response, ApiError> {
    let bytes =
        service::export_csv(&state, &session.ctx, &session.caller.audit_name(), &query.q).await?;
    Ok(csv_download(
        crate::panel_files::shared_export_filename(&session.ctx),
        bytes,
    ))
}

/// Importa un CSV (al massimo 5 MiB) in modo `aggiungi` o `sostituisci`;
/// con errori non si applica nulla (422 `import_rejected`).
#[utoipa::path(
    post, path = "/api/v1/contacts/import", tag = "contacts",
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
    session: V1Tenant,
    V1Query(query): V1Query<ImportQuery>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Json<ImportReportBody>, ApiError> {
    let body = csv_body(body, "Il file supera i 5 MiB.")?;
    let report = service::import_csv(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &body,
        query.mode,
        query.dry_run,
    )
    .await?;
    import_result(report, query.dry_run)
}

/// Impostazioni del nome del chiamante e stato del servizio di ricerca.
#[utoipa::path(
    get, path = "/api/v1/contacts/settings", tag = "contacts",
    responses(
        (status = 200, body = ContactsSettingsBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn settings_get(
    State(state): State<AppState>,
    session: V1Tenant,
) -> Result<Json<ContactsSettingsBody>, ApiError> {
    Ok(Json(
        service::settings_get(&state, &session.ctx).await?.into(),
    ))
}

/// Sostituisce le impostazioni del nome del chiamante.
#[utoipa::path(
    put, path = "/api/v1/contacts/settings", tag = "contacts",
    request_body = ContactsSettingsInput,
    responses(
        (status = 200, body = ContactsSettingsBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn settings_put(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<ContactsSettingsInput>,
) -> Result<Json<ContactsSettingsBody>, ApiError> {
    let saved = service::settings_set(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        ContactsSettings {
            caller_name: body.caller_name,
        },
    )
    .await?;
    Ok(Json(saved.into()))
}
