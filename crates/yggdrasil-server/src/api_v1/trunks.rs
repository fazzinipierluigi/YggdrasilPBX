//! Trunk nella v1 (Fase 4, pezzo 7a, spec §9). Le rotte stanno in [`ROUTES`],
//! montate da [`super::all_routes`]; ogni rotta ha la guardia
//! [`super::v1_permission`], la sua `PermissionDeclaration` (con `declare!`,
//! definita in `api_v1/mod.rs` prima dei moduli) e il suo `#[utoipa::path]`
//! in [`Doc`], unito da [`super::openapi`].
//!
//! Elenchi: `super::page::paginate` per `name`.
//!
//! Handler sottili sopra `services::trunks`: ogni scrittura riuscita lascia
//! la sua voce d'audit (`services::config_audit`, soggetto il nome del
//! trunk). La password del trunk entra solo nei corpi (`writeOnly`
//! nell'OpenAPI, oscurata nel `Debug`) e non esce mai: la risorsa
//! [`Trunk`] non ha il campo, e nessun handler scrive nel log.

use super::V1Route;
use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use crate::api_v1::ApiError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::trunks::{
    self as service, NewTrunk, TrunkInfo, TrunkPatch, TrunkTls, hidden_password,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post, put};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::sip_tls::{Encryption, TrunkTransport};
use yggdrasil_telephony::trunk::{TariffLine, TrunkApproval, TrunkAuthMode};

declare!(Trunks, Elenco, "api_v1.trunks.list", "GET /api/v1/trunks");
declare!(
    Trunks,
    Scrittura,
    "api_v1.trunks.create",
    "POST /api/v1/trunks"
);
declare!(
    Trunks,
    Lettura,
    "api_v1.trunks.read",
    "GET /api/v1/trunks/{name}"
);
declare!(
    Trunks,
    Scrittura,
    "api_v1.trunks.update",
    "PATCH /api/v1/trunks/{name}"
);
declare!(
    Trunks,
    Scrittura,
    "api_v1.trunks.delete",
    "DELETE /api/v1/trunks/{name}"
);
declare!(
    Trunks,
    Scrittura,
    "api_v1.trunks.tariff.set",
    "PUT /api/v1/trunks/{name}/tariff"
);

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/trunks",
        handler: || get(list).route_layer(super::v1_permission(Module::Trunks, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/trunks",
        handler: || {
            post(create).route_layer(super::v1_permission(Module::Trunks, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/trunks/{name}",
        handler: || get(read).route_layer(super::v1_permission(Module::Trunks, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/trunks/{name}",
        handler: || {
            patch(update).route_layer(super::v1_permission(Module::Trunks, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/trunks/{name}",
        handler: || {
            delete(remove).route_layer(super::v1_permission(Module::Trunks, Level::Scrittura))
        },
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/trunks/{name}/tariff",
        handler: || {
            put(set_tariff).route_layer(super::v1_permission(Module::Trunks, Level::Scrittura))
        },
    },
];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(list, create, read, update, remove, set_tariff),
    components(schemas(
        Trunk,
        CreateTrunkBody,
        PatchTrunkBody,
        TrunkTariffBody,
        TariffLine,
        TrunkAuthMode,
        TrunkApproval,
        TrunkTransport,
        Encryption,
    ))
)]
pub struct Doc;

// --- Risorsa ---

/// Trunk verso un operatore: mai la password.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Trunk {
    /// Identificatore: non cambia più.
    pub name: String,
    pub display_name: String,
    pub host: String,
    pub port: u16,
    /// Vuoto per un trunk `ip`.
    pub username: String,
    pub auth_mode: TrunkAuthMode,
    pub caller_id: Option<String>,
    /// Approvazione della piattaforma, solo per i trunk `ip` (sola lettura).
    pub approval: Option<TrunkApproval>,
    /// Motivo del rifiuto della piattaforma (sola lettura).
    pub rejection_reason: Option<String>,
    /// Listino (vuoto: nessuno, costo 0); importi in decimillesimi.
    pub tariff: Vec<TariffLine>,
    /// Limite di chiamate contemporanee, in entrata e in uscita insieme
    /// (`null`: nessun limite).
    pub max_channels: Option<u32>,
    /// Il trunk accetta in uscita numeri che non sono suoi.
    pub accepts_foreign_cli: bool,
    pub transport: TrunkTransport,
    pub encryption: Encryption,
}

impl From<TrunkInfo> for Trunk {
    fn from(info: TrunkInfo) -> Self {
        Self {
            name: info.name,
            display_name: info.display_name,
            host: info.host,
            port: info.port,
            username: info.username,
            auth_mode: info.auth_mode,
            caller_id: info.caller_id,
            approval: info.approval,
            rejection_reason: info.rejection_reason,
            tariff: info.tariff,
            max_channels: info.max_channels,
            accepts_foreign_cli: info.accepts_foreign_cli,
            transport: info.transport,
            encryption: info.encryption,
        }
    }
}

// --- Corpi e query ---

/// Nuovo trunk. Senza `auth_mode` è con registrazione, e allora `username`
/// e `password` sono obbligatori; con `ip` sono ignorati. `Debug` oscura la
/// password.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateTrunkBody {
    /// Identificatore del trunk: non cambia più.
    pub name: String,
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    /// Solo in scrittura: non compare mai in una risposta.
    #[schema(write_only)]
    pub password: Option<String>,
    /// Predefinito `registration`.
    pub auth_mode: Option<TrunkAuthMode>,
    /// Assente o vuoto: nessuno.
    pub caller_id: Option<String>,
    /// Predefinito `udp`.
    pub transport: Option<TrunkTransport>,
    /// Predefinito `nessuna`; `preferita` e `obbligatoria` solo con `tls`.
    pub encryption: Option<Encryption>,
}

impl std::fmt::Debug for CreateTrunkBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreateTrunkBody")
            .field("name", &self.name)
            .field("display_name", &self.display_name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &hidden_password(&self.password))
            .field("auth_mode", &self.auth_mode)
            .field("caller_id", &self.caller_id)
            .field("transport", &self.transport)
            .field("encryption", &self.encryption)
            .finish()
    }
}

/// Modifica parziale di un trunk: almeno un campo. `password` assente tiene
/// quella salvata (chiesta solo se il trunk passa da `ip` a registrazione).
/// Un trunk `ip` a cui cambiano host, porta o modo torna in attesa
/// d'approvazione. `Debug` oscura la password.
#[derive(Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchTrunkBody {
    pub display_name: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub auth_mode: Option<TrunkAuthMode>,
    pub username: Option<String>,
    /// Solo in scrittura: non compare mai in una risposta.
    #[schema(write_only)]
    pub password: Option<String>,
    /// `null` toglie il CallerID.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub caller_id: Option<Option<String>>,
    pub transport: Option<TrunkTransport>,
    pub encryption: Option<Encryption>,
    /// 1-1000; `null` toglie il limite.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<u32>)]
    pub max_channels: Option<Option<u32>>,
    pub accepts_foreign_cli: Option<bool>,
}

impl std::fmt::Debug for PatchTrunkBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PatchTrunkBody")
            .field("display_name", &self.display_name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("auth_mode", &self.auth_mode)
            .field("username", &self.username)
            .field("password", &hidden_password(&self.password))
            .field("caller_id", &self.caller_id)
            .field("transport", &self.transport)
            .field("encryption", &self.encryption)
            .field("max_channels", &self.max_channels)
            .field("accepts_foreign_cli", &self.accepts_foreign_cli)
            .finish()
    }
}

impl PatchTrunkBody {
    fn is_empty(&self) -> bool {
        self.display_name.is_none()
            && self.host.is_none()
            && self.port.is_none()
            && self.auth_mode.is_none()
            && self.username.is_none()
            && self.password.is_none()
            && self.caller_id.is_none()
            && self.transport.is_none()
            && self.encryption.is_none()
            && self.max_channels.is_none()
            && self.accepts_foreign_cli.is_none()
    }
}

/// Listino del trunk, sostituito intero (vuoto: nessun listino).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TrunkTariffBody {
    pub tariff: Vec<TariffLine>,
}

/// Query dell'elenco dei trunk.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TrunkListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del nome o del nome visualizzato, senza distinguere le
    /// maiuscole.
    pub q: Option<String>,
    /// `registration` o `ip`.
    pub auth_mode: Option<String>,
}

/// Filtro `auth_mode`: `registration` o `ip`, altrimenti 422 sul campo.
fn auth_mode_filter(value: Option<&str>) -> Result<Option<TrunkAuthMode>, ApiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    [TrunkAuthMode::Registration, TrunkAuthMode::Ip]
        .into_iter()
        .find(|mode| mode.as_storage_str() == value)
        .map(Some)
        .ok_or_else(|| {
            ApiError::invalid_field(
                "auth_mode",
                "Il filtro «auth_mode» vale `registration` o `ip`.",
            )
        })
}

// --- Handler ---

/// Trunk per `name`, a cursore.
#[utoipa::path(
    get, path = "/api/v1/trunks", tag = "trunks",
    params(TrunkListQuery),
    responses(
        (status = 200, body = ListResponse<Trunk>),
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
    V1Query(query): V1Query<TrunkListQuery>,
) -> Result<Json<ListResponse<Trunk>>, ApiError> {
    let auth_mode = auth_mode_filter(query.auth_mode.as_deref())?;
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut trunks: Vec<Trunk> = service::list_trunks(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|trunk| auth_mode.is_none_or(|mode| trunk.auth_mode == mode))
        .filter(|trunk| {
            needle.as_ref().is_none_or(|needle| {
                trunk.name.to_lowercase().contains(needle)
                    || trunk.display_name.to_lowercase().contains(needle)
            })
        })
        .map(Trunk::from)
        .collect();
    trunks.sort_by(|a, b| a.name.cmp(&b.name));
    let page = paginate(
        trunks,
        |trunk| trunk.name.clone(),
        ListQuery {
            limit: query.limit,
            cursor: query.cursor,
        },
    )?;
    Ok(Json(page))
}

/// Crea un trunk: credenziali obbligatorie con la registrazione, host
/// condiviso con un trunk `ip` 409 `conflict`, TLS secondo la piattaforma.
/// Un trunk `ip` nasce in attesa d'approvazione.
#[utoipa::path(
    post, path = "/api/v1/trunks", tag = "trunks",
    request_body = CreateTrunkBody,
    responses(
        (status = 201, body = Trunk),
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
    V1Json(body): V1Json<CreateTrunkBody>,
) -> Result<(StatusCode, Json<Trunk>), ApiError> {
    let input = NewTrunk {
        name: body.name,
        display_name: body.display_name,
        host: body.host,
        port: body.port,
        username: body.username,
        password: body.password,
        auth_mode: body.auth_mode,
        caller_id: body.caller_id,
    };
    let tls = TrunkTls {
        transport: body.transport,
        encryption: body.encryption,
    };
    let trunk = service::create_trunk_with_tls(&state, &session.ctx, input, tls).await?;
    audit(&session, ConfigAction::TrunkCreate, &trunk.name).await;
    Ok((StatusCode::CREATED, Json(trunk.into())))
}

/// Dettaglio di un trunk.
#[utoipa::path(
    get, path = "/api/v1/trunks/{name}", tag = "trunks",
    params(("name" = String, Path, description = "Nome del trunk")),
    responses(
        (status = 200, body = Trunk),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn read(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<Json<Trunk>, ApiError> {
    Ok(Json(
        service::get_trunk(&state, &session.ctx, &name)
            .await?
            .into(),
    ))
}

/// Modifica parziale, limite di canali e CLI estraneo compresi: tutto è
/// controllato prima della prima scrittura, poi una sola rigenerazione. Un
/// campo assente resta; `null` toglie CallerID e limite.
#[utoipa::path(
    patch, path = "/api/v1/trunks/{name}", tag = "trunks",
    params(("name" = String, Path, description = "Nome del trunk")),
    request_body = PatchTrunkBody,
    responses(
        (status = 200, body = Trunk),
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
pub async fn update(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<PatchTrunkBody>,
) -> Result<Json<Trunk>, ApiError> {
    if body.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let patch = TrunkPatch {
        display_name: body.display_name,
        host: body.host,
        port: body.port,
        auth_mode: body.auth_mode,
        username: body.username,
        password: body.password,
        caller_id: body.caller_id,
        transport: body.transport,
        encryption: body.encryption,
        max_channels: body.max_channels,
        accepts_foreign_cli: body.accepts_foreign_cli,
    };
    let trunk = service::patch(&state, &session.ctx, &name, patch).await?;
    audit(&session, ConfigAction::TrunkUpdate, &name).await;
    Ok(Json(trunk.into()))
}

/// Cancella un trunk; usato da una rotta: 409 `in_use` con le rotte.
#[utoipa::path(
    delete, path = "/api/v1/trunks/{name}", tag = "trunks",
    params(("name" = String, Path, description = "Nome del trunk")),
    responses(
        (status = 204, description = "Cancellato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn remove(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete_trunk(&state, &session.ctx, &name).await?;
    audit(&session, ConfigAction::TrunkDelete, &name).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Sostituisce il listino: prefisso non valido o ripetuto, importo oltre il
/// massimo 422 su `tariff`. Risponde con il trunk.
#[utoipa::path(
    put, path = "/api/v1/trunks/{name}/tariff", tag = "trunks",
    params(("name" = String, Path, description = "Nome del trunk")),
    request_body = TrunkTariffBody,
    responses(
        (status = 200, body = Trunk),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn set_tariff(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(name): Path<String>,
    V1Json(body): V1Json<TrunkTariffBody>,
) -> Result<Json<Trunk>, ApiError> {
    service::set_tariff(&state, &session.ctx, &name, &body.tariff).await?;
    audit(&session, ConfigAction::TrunkTariff, &name).await;
    Ok(Json(
        service::get_trunk(&state, &session.ctx, &name)
            .await?
            .into(),
    ))
}

/// Voce d'audit di una scrittura riuscita, soggetto il nome del trunk (mai
/// la password).
async fn audit(session: &V1Tenant, action: ConfigAction, name: &str) {
    config_audit::record(&session.ctx, &session.caller.audit_name(), action, name).await;
}
