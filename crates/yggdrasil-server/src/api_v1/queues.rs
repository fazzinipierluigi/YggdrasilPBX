//! Code (`Queues`) nella v1 (Fase 4, pezzo 7b, spec §15). Le rotte stanno in
//! [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la guardia
//! [`super::v1_permission`], la sua `PermissionDeclaration` (con `declare!`) e
//! il suo `#[utoipa::path]` in [`Doc`], unito da [`super::openapi`].
//!
//! Elenco: `super::page::paginate` per `number`. Gli handler sono sottili:
//! controlli del dominio, uscita degli operatori tolti e rigenerazione sono
//! del servizio del pannello (`services::queues`, `services::queue_agents`);
//! qui si leggono corpi e query, si scrive l'audit della v1 dopo il servizio
//! (`services::config_audit`) e si dà la risorsa v1 ([`QueueView`], senza
//! l'`_id` né le date d'archivio). Un AstDB che non risponde è 503 col testo
//! nostro; il dettaglio resta nel log.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::config_audit::{self, ConfigAction};
use crate::services::queues::{
    self as service, AgentLive, NewQueue, QueueLive, QueuePatch, QueueSettings,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::queue::{MusicOnHold, QueueStrategy};
use yggdrasil_telephony::recording::RecordOption;
use yggdrasil_telephony::route::Destination;
use yggdrasil_telephony::validation::validate_identifier;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/queues",
        handler: || get(list).route_layer(v1_permission(Module::Queues, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/queues",
        handler: || post(create).route_layer(v1_permission(Module::Queues, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/queues/{number}",
        handler: || get(get_one).route_layer(v1_permission(Module::Queues, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/queues/{number}",
        handler: || patch(patch_one).route_layer(v1_permission(Module::Queues, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/queues/{number}",
        handler: || delete(delete_one).route_layer(v1_permission(Module::Queues, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/queues/{number}/live",
        handler: || get(live).route_layer(v1_permission(Module::Queues, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/queues/{number}/agents/{extension}/login",
        handler: || post(agent_login).route_layer(v1_permission(Module::Queues, Level::Scrittura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/queues/{number}/agents/{extension}/logout",
        handler: || post(agent_logout).route_layer(v1_permission(Module::Queues, Level::Scrittura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/queues/{number}/agents/{extension}/pause",
        handler: || post(agent_pause).route_layer(v1_permission(Module::Queues, Level::Scrittura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/queues/{number}/agents/{extension}/resume",
        handler: || post(agent_resume).route_layer(v1_permission(Module::Queues, Level::Scrittura)),
    },
];

declare!(Queues, Elenco, "api_v1.queues.list", "GET /api/v1/queues");
declare!(
    Queues,
    Scrittura,
    "api_v1.queues.create",
    "POST /api/v1/queues"
);
declare!(
    Queues,
    Lettura,
    "api_v1.queues.read",
    "GET /api/v1/queues/{number}"
);
declare!(
    Queues,
    Scrittura,
    "api_v1.queues.update",
    "PATCH /api/v1/queues/{number}"
);
declare!(
    Queues,
    Scrittura,
    "api_v1.queues.delete",
    "DELETE /api/v1/queues/{number}"
);
declare!(
    Queues,
    Elenco,
    "api_v1.queues.live",
    "GET /api/v1/queues/{number}/live"
);
declare!(
    Queues,
    Scrittura,
    "api_v1.queues.agent_login",
    "POST /api/v1/queues/{number}/agents/{extension}/login"
);
declare!(
    Queues,
    Scrittura,
    "api_v1.queues.agent_logout",
    "POST /api/v1/queues/{number}/agents/{extension}/logout"
);
declare!(
    Queues,
    Scrittura,
    "api_v1.queues.agent_pause",
    "POST /api/v1/queues/{number}/agents/{extension}/pause"
);
declare!(
    Queues,
    Scrittura,
    "api_v1.queues.agent_resume",
    "POST /api/v1/queues/{number}/agents/{extension}/resume"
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
        live,
        agent_login,
        agent_logout,
        agent_pause,
        agent_resume
    ),
    components(schemas(
        QueueView,
        NewQueueBody,
        QueuePatchBody,
        QueueLive,
        AgentLive,
        QueueStrategy,
        MusicOnHold,
        RecordOption,
    ))
)]
pub struct Doc;

/// Testo dell'errore 503: quello di AstDB resta nel log.
const ASTERISK_UNAVAILABLE: &str = "Asterisk non raggiungibile: riprova fra poco.";

// --- Corpi, query e risposte ---

/// Coda della v1: il numero e tutta la configurazione, mai l'`_id` né le
/// date d'archivio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct QueueView {
    pub number: String,
    pub display_name: String,
    pub strategy: QueueStrategy,
    /// Operatori fissi (interni), sempre in coda.
    pub members: Vec<String>,
    /// Musica d'attesa: `{"kind":"system"}` o gli audio della libreria.
    pub moh: MusicOnHold,
    /// Audio della libreria all'ingresso in coda.
    pub join_sound: Option<String>,
    /// Secondi fra due annunci di posizione e attesa; 0 = spenti.
    pub announce_every_s: u16,
    pub announce_position: bool,
    pub announce_holdtime: bool,
    /// Audio della libreria ripetuto ogni `announce_every_s`.
    pub periodic_sound: Option<String>,
    /// Attesa massima; `null` = senza limite.
    pub max_wait_s: Option<u32>,
    /// Uscita a tempo scaduto (solo con `max_wait_s`); `null`: riaggancio.
    pub on_timeout: Option<Destination>,
    /// Chiamate in attesa al massimo; `null` = senza limite.
    pub max_len: Option<u16>,
    /// Uscita a coda piena (solo con `max_len`); `null`: riaggancio.
    pub on_full: Option<Destination>,
    /// Uscita se nessun operatore è disponibile; `null`: si attende.
    pub on_no_agents: Option<Destination>,
    pub agent_ring_s: u8,
    pub retry_s: u8,
    pub wrapup_s: u16,
    /// Interni autorizzati a entrare e uscire.
    pub dynamic_agents: Vec<String>,
    /// Registrazione della conversazione con l'operatore.
    pub record: RecordOption,
}

impl QueueView {
    fn new(number: String, settings: QueueSettings) -> Self {
        Self {
            number,
            display_name: settings.display_name,
            strategy: settings.strategy,
            members: settings.members,
            moh: settings.moh,
            join_sound: settings.join_sound,
            announce_every_s: settings.announce_every_s,
            announce_position: settings.announce_position,
            announce_holdtime: settings.announce_holdtime,
            periodic_sound: settings.periodic_sound,
            max_wait_s: settings.max_wait_s,
            on_timeout: settings.on_timeout,
            max_len: settings.max_len,
            on_full: settings.on_full,
            on_no_agents: settings.on_no_agents,
            agent_ring_s: settings.agent_ring_s,
            retry_s: settings.retry_s,
            wrapup_s: settings.wrapup_s,
            dynamic_agents: settings.dynamic_agents,
            record: settings.record.unwrap_or_default(),
        }
    }
}

/// Nuova coda: numero, nome, strategia e membri; il resto prende i
/// predefiniti e si cambia con il `PATCH`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewQueueBody {
    pub number: String,
    pub display_name: String,
    pub strategy: QueueStrategy,
    /// Operatori fissi (interni); assente = nessuno.
    #[serde(default)]
    pub members: Vec<String>,
}

/// Corpo del `PATCH`: almeno un campo; assente resta, `null` toglie (solo i
/// campi facoltativi). Le liste si sostituiscono intere.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct QueuePatchBody {
    pub display_name: Option<String>,
    pub strategy: Option<QueueStrategy>,
    pub members: Option<Vec<String>>,
    pub moh: Option<MusicOnHold>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub join_sound: Option<Option<String>>,
    pub announce_every_s: Option<u16>,
    pub announce_position: Option<bool>,
    pub announce_holdtime: Option<bool>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub periodic_sound: Option<Option<String>>,
    /// `null` toglie il limite (e va tolta anche `on_timeout`).
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<u32>)]
    pub max_wait_s: Option<Option<u32>>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<Destination>)]
    pub on_timeout: Option<Option<Destination>>,
    /// `null` toglie il limite (e va tolta anche `on_full`).
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<u16>)]
    pub max_len: Option<Option<u16>>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<Destination>)]
    pub on_full: Option<Option<Destination>>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<Destination>)]
    pub on_no_agents: Option<Option<Destination>>,
    pub agent_ring_s: Option<u8>,
    pub retry_s: Option<u8>,
    pub wrapup_s: Option<u16>,
    /// Gli autorizzati tolti escono subito dalla coda.
    pub dynamic_agents: Option<Vec<String>>,
    pub record: Option<RecordOption>,
}

impl From<QueuePatchBody> for QueuePatch {
    fn from(body: QueuePatchBody) -> Self {
        Self {
            display_name: body.display_name,
            strategy: body.strategy,
            members: body.members,
            moh: body.moh,
            join_sound: body.join_sound,
            announce_every_s: body.announce_every_s,
            announce_position: body.announce_position,
            announce_holdtime: body.announce_holdtime,
            periodic_sound: body.periodic_sound,
            max_wait_s: body.max_wait_s,
            on_timeout: body.on_timeout,
            max_len: body.max_len,
            on_full: body.on_full,
            on_no_agents: body.on_no_agents,
            agent_ring_s: body.agent_ring_s,
            retry_s: body.retry_s,
            wrapup_s: body.wrapup_s,
            dynamic_agents: body.dynamic_agents,
            record: body.record,
        }
    }
}

/// Query dell'elenco delle code.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct QueueListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del numero o del nome, senza distinguere maiuscole.
    pub q: Option<String>,
    /// Interno fra gli operatori fissi o autorizzati.
    pub member: Option<String>,
}

/// `NotFound` del servizio con il messaggio della coda; `Unavailable` col
/// testo nostro (quello di AstDB è già nel log del servizio).
fn queue_error(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => {
            ApiError::new(StatusCode::NOT_FOUND, "not_found", "La coda non esiste.")
        }
        ServiceError::Unavailable { message } => {
            tracing::warn!("v1: operazione sulla coda non eseguita: {message}");
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                ASTERISK_UNAVAILABLE,
            )
        }
        error => error.into(),
    }
}

// --- Handler ---

/// Code del tenant, per numero, con tutta la configurazione.
#[utoipa::path(
    get, path = "/api/v1/queues", tag = "queues",
    params(QueueListQuery),
    responses(
        (status = 200, body = ListResponse<QueueView>),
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
    V1Query(query): V1Query<QueueListQuery>,
) -> Result<Json<ListResponse<QueueView>>, ApiError> {
    if let Some(member) = &query.member
        && let Err(error) = validate_identifier(member)
    {
        return Err(ApiError::invalid_field("member", error.to_string()));
    }
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut items: Vec<QueueView> = service::list_queue_settings(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|(number, settings)| {
            needle.as_deref().is_none_or(|needle| {
                number.to_lowercase().contains(needle)
                    || settings.display_name.to_lowercase().contains(needle)
            })
        })
        .filter(|(_, settings)| {
            query.member.as_deref().is_none_or(|member| {
                settings.members.iter().any(|known| known == member)
                    || settings.dynamic_agents.iter().any(|known| known == member)
            })
        })
        .map(|(number, settings)| QueueView::new(number, settings))
        .collect();
    items.sort_by(|a, b| a.number.cmp(&b.number));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.number.clone(), page)?))
}

/// Crea una coda: 201 con la coda.
#[utoipa::path(
    post, path = "/api/v1/queues", tag = "queues",
    request_body = NewQueueBody,
    responses(
        (status = 201, body = QueueView),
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
    V1Json(body): V1Json<NewQueueBody>,
) -> Result<(StatusCode, Json<QueueView>), ApiError> {
    let input = NewQueue {
        number: body.number,
        display_name: body.display_name,
        strategy: body.strategy,
        members: body.members,
    };
    let created = service::create_queue(&state, &session.ctx, input).await?;
    record(&session, ConfigAction::QueueCreate, &created.number).await;
    let settings = service::get_queue_settings(&state, &session.ctx, &created.number)
        .await
        .map_err(queue_error)?;
    Ok((
        StatusCode::CREATED,
        Json(QueueView::new(created.number, settings)),
    ))
}

/// Dettaglio della coda.
#[utoipa::path(
    get, path = "/api/v1/queues/{number}", tag = "queues",
    params(("number" = String, Path, description = "Numero della coda")),
    responses(
        (status = 200, body = QueueView),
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
    Path(number): Path<String>,
) -> Result<Json<QueueView>, ApiError> {
    let settings = service::get_queue_settings(&state, &session.ctx, &number)
        .await
        .map_err(queue_error)?;
    Ok(Json(QueueView::new(number, settings)))
}

/// Modifica la coda: solo i campi presenti, validati tutti prima di
/// scrivere, una rigenerazione. Gli operatori tolti dagli autorizzati
/// escono dalla coda nella stessa richiesta.
#[utoipa::path(
    patch, path = "/api/v1/queues/{number}", tag = "queues",
    params(("number" = String, Path, description = "Numero della coda")),
    request_body = QueuePatchBody,
    responses(
        (status = 200, body = QueueView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn patch_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
    V1Json(body): V1Json<QueuePatchBody>,
) -> Result<Json<QueueView>, ApiError> {
    let changes = QueuePatch::from(body);
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let settings = service::patch(&state, &session.ctx, &number, changes)
        .await
        .map_err(queue_error)?;
    record(&session, ConfigAction::QueueUpdate, &number).await;
    Ok(Json(QueueView::new(number, settings)))
}

/// Cancella la coda; usata da rotte in entrata, IVR, ring group o altre
/// code: 409 `in_use` con `users`.
#[utoipa::path(
    delete, path = "/api/v1/queues/{number}", tag = "queues",
    params(("number" = String, Path, description = "Numero della coda")),
    responses(
        (status = 204, description = "Coda cancellata"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn delete_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete_queue(&state, &session.ctx, &number)
        .await
        .map_err(queue_error)?;
    record(&session, ConfigAction::QueueDelete, &number).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Operatori (prima i fissi, poi gli autorizzati, poi chi è in coda senza
/// esserlo più in configurazione) e chiamate in attesa, da Asterisk: un
/// oggetto, non una collezione a pagine.
#[utoipa::path(
    get, path = "/api/v1/queues/{number}/live", tag = "queues",
    params(("number" = String, Path, description = "Numero della coda")),
    responses(
        (status = 200, body = QueueLive),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn live(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<Json<QueueLive>, ApiError> {
    Ok(Json(
        service::live(&state, &session.ctx, &number)
            .await
            .map_err(queue_error)?,
    ))
}

/// Comando d'operatore.
#[derive(Debug, Clone, Copy)]
enum AgentCommand {
    Login,
    Logout,
    Pause,
    Resume,
}

/// Esegue il comando e scrive l'audit (`<coda> ← <interno>`): 204.
async fn agent(
    state: &AppState,
    session: &V1Tenant,
    number: &str,
    extension: &str,
    command: AgentCommand,
) -> Result<StatusCode, ApiError> {
    let ctx = &session.ctx;
    let (result, action) = match command {
        AgentCommand::Login => (
            service::agent_login(state, ctx, number, extension).await,
            ConfigAction::QueueAgentLogin,
        ),
        AgentCommand::Logout => (
            service::agent_logout(state, ctx, number, extension).await,
            ConfigAction::QueueAgentLogout,
        ),
        AgentCommand::Pause => (
            service::agent_pause(state, ctx, number, extension).await,
            ConfigAction::QueueAgentPause,
        ),
        AgentCommand::Resume => (
            service::agent_resume(state, ctx, number, extension).await,
            ConfigAction::QueueAgentResume,
        ),
    };
    result.map_err(queue_error)?;
    record(session, action, &format!("{number} ← {extension}")).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Fa entrare un operatore autorizzato (già dentro: nessun cambiamento):
/// 204. Interno non autorizzato: 422 su `extension`.
#[utoipa::path(
    post, path = "/api/v1/queues/{number}/agents/{extension}/login", tag = "queues",
    params(
        ("number" = String, Path, description = "Numero della coda"),
        ("extension" = String, Path, description = "Interno dell'operatore"),
    ),
    responses(
        (status = 204, description = "Operatore entrato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn agent_login(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((number, extension)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    agent(&state, &session, &number, &extension, AgentCommand::Login).await
}

/// Fa uscire un operatore: 204. Un operatore fisso non esce (422 su
/// `extension`): va tolto dai `members`.
#[utoipa::path(
    post, path = "/api/v1/queues/{number}/agents/{extension}/logout", tag = "queues",
    params(
        ("number" = String, Path, description = "Numero della coda"),
        ("extension" = String, Path, description = "Interno dell'operatore"),
    ),
    responses(
        (status = 204, description = "Operatore uscito"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn agent_logout(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((number, extension)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    agent(&state, &session, &number, &extension, AgentCommand::Logout).await
}

/// Mette in pausa un operatore entrato: 204. Interno che non è operatore
/// della coda o non è entrato: 422 su `extension`.
#[utoipa::path(
    post, path = "/api/v1/queues/{number}/agents/{extension}/pause", tag = "queues",
    params(
        ("number" = String, Path, description = "Numero della coda"),
        ("extension" = String, Path, description = "Interno dell'operatore"),
    ),
    responses(
        (status = 204, description = "Operatore in pausa"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn agent_pause(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((number, extension)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    agent(&state, &session, &number, &extension, AgentCommand::Pause).await
}

/// Toglie la pausa a un operatore entrato: 204. Interno che non è operatore
/// della coda o non è entrato: 422 su `extension`.
#[utoipa::path(
    post, path = "/api/v1/queues/{number}/agents/{extension}/resume", tag = "queues",
    params(
        ("number" = String, Path, description = "Numero della coda"),
        ("extension" = String, Path, description = "Interno dell'operatore"),
    ),
    responses(
        (status = 204, description = "Operatore di nuovo disponibile"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn agent_resume(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((number, extension)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    agent(&state, &session, &number, &extension, AgentCommand::Resume).await
}

async fn record(session: &V1Tenant, action: ConfigAction, subject: &str) {
    config_audit::record(&session.ctx, &session.caller.audit_name(), action, subject).await;
}
