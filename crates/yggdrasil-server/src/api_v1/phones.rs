//! Telefoni, catalogo dei modelli e modelli dei tasti (`Phones`) nella v1
//! (Fase 4, pezzo 8a, spec §8 e §9). Le rotte stanno in [`ROUTES`], montate da
//! [`super::all_routes`]; ogni rotta ha la guardia [`super::v1_permission`], la
//! sua `PermissionDeclaration` (con `declare!`) e il suo `#[utoipa::path]` in
//! [`Doc`], unito da [`super::openapi`].
//!
//! Il MAC del percorso è in qualunque forma di `Mac::parse`; uno non valido è
//! 404 come un telefono che non c'è. Le scritture passano dai servizi di
//! `services::phones`, che scrivono l'audit con l'attore della richiesta. Il
//! `PATCH` sostituisce il `PUT` di oggi (`services::phones::patch`).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::phones::{
    self as service, ExpansionRow, FetchView, FileTemplateKind, FirmwareDetail, KeysInput,
    KeysMode, KeysSource, LineView, ModelRow, PhoneDetail, PhoneKeysView, PhonePatch, PhoneRow,
    PhoneWarning, RefusedView, TemplateRow, TemplateView,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::provisioning::{
    DeviceKind, EffectiveSettings, ExtraLine, FirmwareWarning, Key, KeyWarning, PhoneInput,
    PhoneOverrides, Transport, Vendor, template_id,
};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/phones",
        handler: || get(list).route_layer(v1_permission(Module::Phones, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/phones",
        handler: || post(create).route_layer(v1_permission(Module::Phones, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/phones/{mac}",
        handler: || get(get_one).route_layer(v1_permission(Module::Phones, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/phones/{mac}",
        handler: || patch(patch_one).route_layer(v1_permission(Module::Phones, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/phones/{mac}",
        handler: || delete(delete_one).route_layer(v1_permission(Module::Phones, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/phones/{mac}/preview",
        handler: || get(preview).route_layer(v1_permission(Module::Phones, Level::Lettura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/phones/{mac}/keys",
        handler: || get(get_keys).route_layer(v1_permission(Module::Phones, Level::Lettura)),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/phones/{mac}/keys",
        handler: || put(put_keys).route_layer(v1_permission(Module::Phones, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/phone-models",
        handler: || get(list_models).route_layer(v1_permission(Module::Phones, Level::Elenco)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/phone-templates",
        handler: || get(list_templates).route_layer(v1_permission(Module::Phones, Level::Lettura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/phone-templates/{vendor}/{model}",
        handler: || get(get_template).route_layer(v1_permission(Module::Phones, Level::Lettura)),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/phone-templates/{vendor}/{model}",
        handler: || put(put_template).route_layer(v1_permission(Module::Phones, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/phone-templates/{vendor}/{model}",
        handler: || {
            delete(delete_template).route_layer(v1_permission(Module::Phones, Level::Scrittura))
        },
    },
];

declare!(Phones, Elenco, "api_v1.phones.list", "GET /api/v1/phones");
declare!(
    Phones,
    Scrittura,
    "api_v1.phones.create",
    "POST /api/v1/phones"
);
declare!(
    Phones,
    Lettura,
    "api_v1.phones.read",
    "GET /api/v1/phones/{mac}"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.phones.update",
    "PATCH /api/v1/phones/{mac}"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.phones.delete",
    "DELETE /api/v1/phones/{mac}"
);
declare!(
    Phones,
    Lettura,
    "api_v1.phones.preview",
    "GET /api/v1/phones/{mac}/preview"
);
declare!(
    Phones,
    Lettura,
    "api_v1.phones.keys.read",
    "GET /api/v1/phones/{mac}/keys"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.phones.keys.update",
    "PUT /api/v1/phones/{mac}/keys"
);
declare!(
    Phones,
    Elenco,
    "api_v1.phone_models.list",
    "GET /api/v1/phone-models"
);
declare!(
    Phones,
    Lettura,
    "api_v1.phone_templates.list",
    "GET /api/v1/phone-templates"
);
declare!(
    Phones,
    Lettura,
    "api_v1.phone_templates.read",
    "GET /api/v1/phone-templates/{vendor}/{model}"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.phone_templates.update",
    "PUT /api/v1/phone-templates/{vendor}/{model}"
);
declare!(
    Phones,
    Scrittura,
    "api_v1.phone_templates.delete",
    "DELETE /api/v1/phone-templates/{vendor}/{model}"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        list,
        create,
        get_one,
        patch_one,
        delete_one,
        preview,
        get_keys,
        put_keys,
        list_models,
        list_templates,
        get_template,
        put_template,
        delete_template
    ),
    components(schemas(
        PhoneView,
        PhoneRow,
        PhoneWarningSchema,
        FixedWarning,
        PhoneCreateBody,
        PhonePatchBody,
        KeysBody,
        TemplateBody,
        PhoneKeysView,
        ModelRow,
        ExpansionRow,
        TemplateRow,
        TemplateView
    ))
)]
pub struct Doc;

// --- Risorsa, corpi e query ---

/// Telefono con il suo dettaglio: i campi della riga dell'elenco e quelli del
/// dettaglio allo stesso livello.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PhoneView {
    #[serde(flatten)]
    pub row: PhoneRow,
    pub transport: Transport,
    pub last_fetch: Option<FetchView>,
    pub last_refused: Option<RefusedView>,
    /// Avvisi: stringhe o oggetti con `type` (tasti, firmware).
    #[schema(value_type = Vec<PhoneWarningSchema>)]
    pub warnings: Vec<PhoneWarning>,
    /// Linee con un interno, la linea 1 per prima, con trasporto, porta e
    /// SRTP effettivi.
    pub lines: Vec<LineView>,
    pub extra_lines: Vec<ExtraLine>,
    pub expansion_modules: u8,
    pub overrides: PhoneOverrides,
    /// Impostazioni che il file scrive: override, poi tenant, poi predefinito.
    pub effective: EffectiveSettings,
    pub keys_source: KeysSource,
    /// File personalizzato del modello (`none`, `extra`, `replace`).
    pub file_template: FileTemplateKind,
    pub firmware: FirmwareDetail,
    pub last_directory: Option<service::DirectoryFetchView>,
    /// Formati della directory serviti al telefono; assente con la directory
    /// spenta.
    pub directory: Option<service::PhoneDirectoryView>,
}

/// Schema di [`PhoneWarning`] com'è nel JSON: una stringa fissa oppure
/// l'oggetto di un avviso dei tasti o del firmware. Il derive del tipo del
/// servizio non sa rendere le varianti `untagged` dentro un'enumerazione con
/// nomi rinominati (le mostra come `{"Key": …}`): lo schema pubblicato è
/// questo, che esiste solo per la documentazione.
#[derive(ToSchema)]
#[schema(as = PhoneWarning)]
#[serde(untagged)]
#[allow(dead_code)]
pub enum PhoneWarningSchema {
    /// Avviso della pagina del telefono.
    Fixed(FixedWarning),
    /// Un tasto saltato (o un codice di coda senza code).
    Key(KeyWarning),
    /// La versione desiderata del firmware non è nella libreria.
    Firmware(FirmwareWarning),
}

/// Gli avvisi che il JSON scrive come stringa.
#[derive(ToSchema)]
#[allow(dead_code)]
pub enum FixedWarning {
    /// La piattaforma non ha configurato il provisioning (o manca l'host SIP).
    #[serde(rename = "provisioning_spento")]
    ProvisioningOff,
    /// L'ultimo scaricamento è arrivato in HTTP in chiaro.
    #[serde(rename = "scaricato_in_http")]
    FetchedOverHttp,
    /// L'ultimo scaricamento viene da un IP fuori dalle «Reti ammesse».
    #[serde(rename = "fuori_reti_ammesse")]
    OutsideAllowedNetworks,
    /// Il telefono non ha ancora scaricato la configurazione.
    #[serde(rename = "mai_scaricato")]
    NeverFetched,
    /// Il file personalizzato del modello non funziona per questo telefono.
    #[serde(rename = "file_personalizzato_non_valido")]
    TemplateInvalid,
    /// Il file cifrato è stato rifiutato in HTTP in chiaro.
    #[serde(rename = "cifrato_rifiutato_in_chiaro")]
    SecureConfigRefused,
    /// Nessun SAN del certificato attivo copre l'host SIP di una linea `tls`.
    #[serde(rename = "certificato_non_copre_host")]
    CertificateHostMismatch,
    /// L'ultimo scaricamento della directory era tagliato dal limite.
    #[serde(rename = "rubrica_tagliata")]
    DirectoryTruncated,
    /// Directory accesa, ma mai scaricata.
    #[serde(rename = "rubrica_mai_scaricata")]
    DirectoryNeverFetched,
}

impl From<PhoneDetail> for PhoneView {
    fn from(detail: PhoneDetail) -> Self {
        Self {
            row: detail.phone,
            transport: detail.transport,
            last_fetch: detail.last_fetch,
            last_refused: detail.last_refused,
            warnings: detail.warnings,
            lines: detail.lines,
            extra_lines: detail.extra_lines,
            expansion_modules: detail.expansion_modules,
            overrides: detail.overrides,
            effective: detail.effective,
            keys_source: detail.keys_source,
            file_template: detail.file_template,
            firmware: detail.firmware,
            last_directory: detail.last_directory,
            directory: detail.directory,
        }
    }
}

/// Nuovo telefono: obbligatori `mac`, `vendor` e `model`; il trasporto è
/// `udp` se manca.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PhoneCreateBody {
    /// MAC in qualunque forma (`805ec0aa1601`, `80:5e:c0:aa:16:01`, …).
    pub mac: String,
    pub vendor: Vendor,
    /// Modello del catalogo (`T54W`).
    pub model: String,
    pub extension: Option<String>,
    #[serde(default)]
    pub transport: Transport,
    pub label: Option<String>,
    pub extra_lines: Option<Vec<ExtraLine>>,
    pub expansion_modules: Option<u8>,
    pub overrides: Option<PhoneOverrides>,
}

/// Corpo del `PATCH`: almeno un campo; assente resta; `null` toglie
/// `extension` ed `label`; `extra_lines` e `overrides` sostituiscono interi.
/// Il MAC non cambia: nel corpo è un errore.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PhonePatchBody {
    pub vendor: Option<Vendor>,
    pub model: Option<String>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub extension: Option<Option<String>>,
    pub transport: Option<Transport>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub label: Option<Option<String>>,
    pub extra_lines: Option<Vec<ExtraLine>>,
    pub expansion_modules: Option<u8>,
    pub overrides: Option<PhoneOverrides>,
}

/// Corpo del `PUT` dei tasti: `{"mode": "inherit"}` o `{"mode": "custom",
/// "keys": [...]}`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct KeysBody {
    pub mode: KeysMode,
    pub keys: Option<Vec<Key>>,
}

/// Corpo del `PUT` del modello dei tasti.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TemplateBody {
    pub keys: Vec<Key>,
}

/// Query dell'elenco dei telefoni.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PhoneListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del MAC o dell'etichetta, senza distinguere maiuscole.
    pub q: Option<String>,
    /// `yealink`, `snom`, `grandstream`, `fanvil`, `poly` o `gigaset`.
    pub vendor: Option<String>,
    /// Modello del catalogo, per esempio `T54W`.
    pub model: Option<String>,
    /// Numero dell'interno assegnato.
    pub extension: Option<String>,
}

/// Query dell'elenco del catalogo.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ModelListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// `yealink`, `snom`, `grandstream`, `fanvil`, `poly` o `gigaset`.
    pub vendor: Option<String>,
    /// `desk` o `dect_base`.
    pub kind: Option<String>,
}

/// Query dell'elenco dei modelli dei tasti.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TemplateListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// `yealink`, `snom`, `grandstream`, `fanvil`, `poly` o `gigaset`.
    pub vendor: Option<String>,
}

/// `NotFound` del servizio con il messaggio del telefono.
fn phone_not_found(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => ApiError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "Il telefono non esiste.",
        ),
        error => error.into(),
    }
}

/// Errore 404 del modello dei tasti.
fn template_not_found() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        "Il modello dei tasti non esiste.",
    )
}

/// Valore di un filtro che è un'enumerazione del dominio: uno sconosciuto è
/// 422 sul campo (come un valore sbagliato nel corpo), non 400.
pub(super) fn filter<T: serde::de::DeserializeOwned>(
    field: &'static str,
    value: Option<&str>,
) -> Result<Option<T>, ApiError> {
    value
        .map(|value| {
            serde_json::from_value(serde_json::Value::String(value.to_string())).map_err(|_| {
                ApiError::invalid_field(field, format!("Il valore di «{field}» non è valido."))
            })
        })
        .transpose()
}

/// Risposta con `Cache-Control: no-store`.
fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

// --- Telefoni ---

/// Telefoni del tenant, per MAC.
#[utoipa::path(
    get, path = "/api/v1/phones", tag = "phones",
    params(PhoneListQuery),
    responses(
        (status = 200, body = ListResponse<PhoneRow>),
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
    V1Query(query): V1Query<PhoneListQuery>,
) -> Result<Json<ListResponse<PhoneRow>>, ApiError> {
    let vendor: Option<Vendor> = filter("vendor", query.vendor.as_deref())?;
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut items: Vec<PhoneRow> = service::list(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|row| {
            needle.as_deref().is_none_or(|needle| {
                row.mac.to_lowercase().contains(needle)
                    || row
                        .label
                        .as_deref()
                        .is_some_and(|label| label.to_lowercase().contains(needle))
            }) && vendor.is_none_or(|vendor| row.vendor == vendor)
                && query
                    .model
                    .as_deref()
                    .is_none_or(|model| row.model == model)
                && query
                    .extension
                    .as_deref()
                    .is_none_or(|number| row.extension.as_deref() == Some(number))
        })
        .collect();
    items.sort_by(|a, b| a.mac.cmp(&b.mac));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.mac.clone(), page)?))
}

/// Aggiunge un telefono: 201 con il dettaglio.
#[utoipa::path(
    post, path = "/api/v1/phones", tag = "phones",
    request_body = PhoneCreateBody,
    responses(
        (status = 201, body = PhoneView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn create(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<PhoneCreateBody>,
) -> Result<(StatusCode, Json<PhoneView>), ApiError> {
    let input = PhoneInput {
        mac: body.mac,
        vendor: body.vendor,
        model: body.model,
        extension: body.extension,
        transport: body.transport,
        label: body.label,
        extra_lines: body.extra_lines,
        expansion_modules: body.expansion_modules,
        overrides: body.overrides,
    };
    let created =
        service::create(&state, &session.ctx, &session.caller.audit_name(), input).await?;
    Ok((StatusCode::CREATED, Json(created.into())))
}

/// Dettaglio del telefono.
#[utoipa::path(
    get, path = "/api/v1/phones/{mac}", tag = "phones",
    params(("mac" = String, Path, description = "MAC del telefono, in qualunque forma")),
    responses(
        (status = 200, body = PhoneView),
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
    Path(mac): Path<String>,
) -> Result<Json<PhoneView>, ApiError> {
    let detail = service::get(&state, &session.ctx, &mac)
        .await
        .map_err(phone_not_found)?;
    Ok(Json(detail.into()))
}

/// Modifica il telefono: solo i campi presenti, validati prima di scrivere.
#[utoipa::path(
    patch, path = "/api/v1/phones/{mac}", tag = "phones",
    params(("mac" = String, Path, description = "MAC del telefono, in qualunque forma")),
    request_body = PhonePatchBody,
    responses(
        (status = 200, body = PhoneView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(mac): Path<String>,
    V1Json(body): V1Json<PhonePatchBody>,
) -> Result<Json<PhoneView>, ApiError> {
    let changes = PhonePatch {
        vendor: body.vendor,
        model: body.model,
        extension: body.extension,
        transport: body.transport,
        label: body.label,
        extra_lines: body.extra_lines,
        expansion_modules: body.expansion_modules,
        overrides: body.overrides,
    };
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let detail = service::patch(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &mac,
        changes,
    )
    .await
    .map_err(phone_not_found)?;
    Ok(Json(detail.into()))
}

/// Toglie il telefono dall'inventario.
#[utoipa::path(
    delete, path = "/api/v1/phones/{mac}", tag = "phones",
    params(("mac" = String, Path, description = "MAC del telefono, in qualunque forma")),
    responses(
        (status = 204, description = "Telefono tolto"),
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
    Path(mac): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete(&state, &session.ctx, &session.caller.audit_name(), &mac)
        .await
        .map_err(phone_not_found)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Anteprima del file del telefono, con password e token mascherati. Il file
/// personalizzato del modello entra solo con `Phones: Scrittura`.
#[utoipa::path(
    get, path = "/api/v1/phones/{mac}/preview", tag = "phones",
    params(("mac" = String, Path, description = "MAC del telefono, in qualunque forma")),
    responses(
        (status = 200, description = "File del telefono", content_type = "text/plain; charset=utf-8", body = String),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn preview(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(mac): Path<String>,
) -> Result<Response, ApiError> {
    let can_write = session.caller.permits(Module::Phones, Level::Scrittura);
    let text = service::preview(&state, &session.ctx, &mac, can_write)
        .await
        .map_err(phone_not_found)?;
    let mut response = text.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    Ok(no_store(response))
}

// --- Tasti del telefono ---

/// Tasti del telefono: salvati, effettivi e avvisi.
#[utoipa::path(
    get, path = "/api/v1/phones/{mac}/keys", tag = "phones",
    params(("mac" = String, Path, description = "MAC del telefono, in qualunque forma")),
    responses(
        (status = 200, body = PhoneKeysView),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_keys(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(mac): Path<String>,
) -> Result<Json<PhoneKeysView>, ApiError> {
    let view = service::keys(&state, &session.ctx, &mac)
        .await
        .map_err(phone_not_found)?;
    Ok(Json(view))
}

/// Imposta i tasti: `inherit` torna al modello del tenant, `custom` salva i
/// tasti dati. 422 `validation` con `rows` per i tasti non validi.
#[utoipa::path(
    put, path = "/api/v1/phones/{mac}/keys", tag = "phones",
    params(("mac" = String, Path, description = "MAC del telefono, in qualunque forma")),
    request_body = KeysBody,
    responses(
        (status = 200, body = PhoneKeysView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn put_keys(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(mac): Path<String>,
    V1Json(body): V1Json<KeysBody>,
) -> Result<Json<PhoneKeysView>, ApiError> {
    let input = KeysInput {
        mode: body.mode,
        keys: body.keys,
    };
    let view = service::set_keys(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &mac,
        input,
    )
    .await
    .map_err(phone_not_found)?;
    Ok(Json(view))
}

// --- Catalogo e modelli dei tasti ---

/// Catalogo dei modelli, nell'ordine del catalogo.
#[utoipa::path(
    get, path = "/api/v1/phone-models", tag = "phones",
    params(ModelListQuery),
    responses(
        (status = 200, body = ListResponse<ModelRow>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list_models(
    _session: V1Tenant,
    V1Query(query): V1Query<ModelListQuery>,
) -> Result<Json<ListResponse<ModelRow>>, ApiError> {
    let vendor: Option<Vendor> = filter("vendor", query.vendor.as_deref())?;
    let kind: Option<DeviceKind> = filter("kind", query.kind.as_deref())?;
    // La chiave è la posizione nel catalogo (stesso ordine lessicale).
    let items: Vec<(String, ModelRow)> = service::models()
        .into_iter()
        .enumerate()
        .filter(|(_, row)| {
            vendor.is_none_or(|vendor| row.vendor == vendor)
                && kind.is_none_or(|kind| row.kind == kind)
        })
        .map(|(index, row)| (format!("{index:06}"), row))
        .collect();
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    let page = paginate(items, |(key, _)| key.clone(), page)?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(|(_, row)| row).collect(),
        next_cursor: page.next_cursor,
    }))
}

/// Modelli dei tasti del tenant, per `vendor/model`.
#[utoipa::path(
    get, path = "/api/v1/phone-templates", tag = "phones",
    params(TemplateListQuery),
    responses(
        (status = 200, body = ListResponse<TemplateRow>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list_templates(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<TemplateListQuery>,
) -> Result<Json<ListResponse<TemplateRow>>, ApiError> {
    let vendor: Option<Vendor> = filter("vendor", query.vendor.as_deref())?;
    let mut items: Vec<TemplateRow> = service::templates(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|row| vendor.is_none_or(|vendor| row.vendor == vendor))
        .collect();
    let key = |row: &TemplateRow| template_id(row.vendor, &row.model);
    items.sort_by_key(key);
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, key, page)?))
}

/// Modello dei tasti di `vendor/model`; 404 se il tenant non ne ha uno o il
/// modello non è nel catalogo.
#[utoipa::path(
    get, path = "/api/v1/phone-templates/{vendor}/{model}", tag = "phones",
    params(
        ("vendor" = String, Path, description = "Produttore (`yealink`)"),
        ("model" = String, Path, description = "Modello (`T54W`)"),
    ),
    responses(
        (status = 200, body = TemplateView),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn get_template(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((vendor, model)): Path<(String, String)>,
) -> Result<Json<TemplateView>, ApiError> {
    service::template(&state, &session.ctx, &vendor, &model)
        .await?
        .map(Json)
        .ok_or_else(template_not_found)
}

/// Crea o sostituisce il modello dei tasti: sempre 200 con il modello.
#[utoipa::path(
    put, path = "/api/v1/phone-templates/{vendor}/{model}", tag = "phones",
    params(
        ("vendor" = String, Path, description = "Produttore (`yealink`)"),
        ("model" = String, Path, description = "Modello (`T54W`)"),
    ),
    request_body = TemplateBody,
    responses(
        (status = 200, body = TemplateView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn put_template(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((vendor, model)): Path<(String, String)>,
    V1Json(body): V1Json<TemplateBody>,
) -> Result<Json<TemplateView>, ApiError> {
    let saved = service::put_template(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &vendor,
        &model,
        body.keys,
    )
    .await?;
    Ok(Json(saved))
}

/// Cancella il modello dei tasti: 404 se non c'è.
#[utoipa::path(
    delete, path = "/api/v1/phone-templates/{vendor}/{model}", tag = "phones",
    params(
        ("vendor" = String, Path, description = "Produttore (`yealink`)"),
        ("model" = String, Path, description = "Modello (`T54W`)"),
    ),
    responses(
        (status = 204, description = "Modello cancellato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_template(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((vendor, model)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    service::delete_template(
        &state,
        &session.ctx,
        &session.caller.audit_name(),
        &vendor,
        &model,
    )
    .await
    .map_err(|error| match error {
        ServiceError::NotFound => template_not_found(),
        error => error.into(),
    })?;
    Ok(StatusCode::NO_CONTENT)
}
