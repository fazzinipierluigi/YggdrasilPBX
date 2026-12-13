//! Conferenze (`Conferences`) nella v1 (Fase 4, pezzo 7b, spec §12). Le
//! rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; ogni rotta
//! ha la guardia [`super::v1_permission`], la sua `PermissionDeclaration`
//! (con `declare!`) e il suo `#[utoipa::path]` in [`Doc`], unito da
//! [`super::openapi`].
//!
//! Elenco: `super::page::paginate` per `number`. La risorsa è
//! `ConferenceRoomView` del dominio: mai i PIN, solo `*_pin_set`. In
//! scrittura i PIN sono stringhe (`null` li toglie, assenti restano) e il
//! `Debug` dei corpi li oscura.
//!
//! I sei comandi sono percorsi distinti, senza corpo, con risposta 204; non
//! rigenerano la configurazione. Senza applicazione ARI collegata, o con
//! Asterisk che non risponde, 503 `unavailable` con un testo nostro: il
//! testo di ARI va solo nel log.

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{ListQuery, ListResponse, paginate};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::ServiceError;
use crate::services::conferences::{
    self as service, ConferenceLive, LiveParticipant, ParticipantCommand, RoomCommand, RoomInput,
    RoomPatch,
};
use crate::services::config_audit::{self, ConfigAction};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use serde::Deserialize;
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_telephony::conference::{ConferenceRoomView, Role};
use yggdrasil_telephony::voicemail::SecretInput;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/conference-rooms",
        handler: || get(list).route_layer(v1_permission(Module::Conferences, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/conference-rooms",
        handler: || post(create).route_layer(v1_permission(Module::Conferences, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/conference-rooms/{number}",
        handler: || get(get_one).route_layer(v1_permission(Module::Conferences, Level::Elenco)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/conference-rooms/{number}/live",
        handler: || get(live).route_layer(v1_permission(Module::Conferences, Level::Elenco)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/conference-rooms/{number}",
        handler: || {
            patch(patch_one).route_layer(v1_permission(Module::Conferences, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/conference-rooms/{number}",
        handler: || {
            delete(delete_one).route_layer(v1_permission(Module::Conferences, Level::Scrittura))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/conference-rooms/{number}/participants/{channel}/mute",
        handler: || post(mute).route_layer(v1_permission(Module::Conferences, Level::Scrittura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/conference-rooms/{number}/participants/{channel}/unmute",
        handler: || post(unmute).route_layer(v1_permission(Module::Conferences, Level::Scrittura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/conference-rooms/{number}/participants/{channel}/kick",
        handler: || post(kick).route_layer(v1_permission(Module::Conferences, Level::Scrittura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/conference-rooms/{number}/lock",
        handler: || post(lock).route_layer(v1_permission(Module::Conferences, Level::Scrittura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/conference-rooms/{number}/unlock",
        handler: || post(unlock).route_layer(v1_permission(Module::Conferences, Level::Scrittura)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/conference-rooms/{number}/end",
        handler: || post(end).route_layer(v1_permission(Module::Conferences, Level::Scrittura)),
    },
];

declare!(
    Conferences,
    Elenco,
    "api_v1.conference_rooms.list",
    "GET /api/v1/conference-rooms"
);
declare!(
    Conferences,
    Scrittura,
    "api_v1.conference_rooms.create",
    "POST /api/v1/conference-rooms"
);
declare!(
    Conferences,
    Elenco,
    "api_v1.conference_rooms.read",
    "GET /api/v1/conference-rooms/{number}"
);
declare!(
    Conferences,
    Elenco,
    "api_v1.conference_rooms.live",
    "GET /api/v1/conference-rooms/{number}/live"
);
declare!(
    Conferences,
    Scrittura,
    "api_v1.conference_rooms.update",
    "PATCH /api/v1/conference-rooms/{number}"
);
declare!(
    Conferences,
    Scrittura,
    "api_v1.conference_rooms.delete",
    "DELETE /api/v1/conference-rooms/{number}"
);
declare!(
    Conferences,
    Scrittura,
    "api_v1.conference_rooms.mute",
    "POST /api/v1/conference-rooms/{number}/participants/{channel}/mute"
);
declare!(
    Conferences,
    Scrittura,
    "api_v1.conference_rooms.unmute",
    "POST /api/v1/conference-rooms/{number}/participants/{channel}/unmute"
);
declare!(
    Conferences,
    Scrittura,
    "api_v1.conference_rooms.kick",
    "POST /api/v1/conference-rooms/{number}/participants/{channel}/kick"
);
declare!(
    Conferences,
    Scrittura,
    "api_v1.conference_rooms.lock",
    "POST /api/v1/conference-rooms/{number}/lock"
);
declare!(
    Conferences,
    Scrittura,
    "api_v1.conference_rooms.unlock",
    "POST /api/v1/conference-rooms/{number}/unlock"
);
declare!(
    Conferences,
    Scrittura,
    "api_v1.conference_rooms.end",
    "POST /api/v1/conference-rooms/{number}/end"
);

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        list, create, get_one, live, patch_one, delete_one, mute, unmute, kick, lock, unlock, end,
    ),
    components(schemas(
        ConferenceRoomView,
        NewRoomBody,
        RoomPatchBody,
        ConferenceLive,
        LiveParticipant,
        Role,
    ))
)]
pub struct Doc;

/// Testo del 503 dei comandi: mai quello della libreria di ARI.
const ASTERISK_UNAVAILABLE: &str = "Asterisk non raggiungibile: riprova fra poco.";

// --- Corpi e query ---

/// Nuova sala: `number` e `name` obbligatori, gli altri facoltativi con i
/// predefiniti. I PIN (4-10 cifre) non tornano mai in una risposta; `Debug`
/// li oscura.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewRoomBody {
    pub number: String,
    pub name: String,
    /// PIN dei partecipanti; obbligatorio con `trunk_reachable`.
    #[schema(write_only)]
    pub user_pin: Option<String>,
    /// PIN dei moderatori.
    #[schema(write_only)]
    pub admin_pin: Option<String>,
    /// Da 2 a 200; predefinito 50.
    pub max_members: Option<u32>,
    #[serde(default)]
    pub wait_for_admin: bool,
    #[serde(default)]
    pub end_on_admin_leave: bool,
    #[serde(default)]
    pub muted_on_join: bool,
    /// Predefinito vero.
    pub announce_count: Option<bool>,
    #[serde(default)]
    pub join_leave_sound: bool,
    pub music_class: Option<String>,
    #[serde(default)]
    pub trunk_reachable: bool,
    pub record: Option<bool>,
    /// Audio dell'avviso di registrazione; assente: quello predefinito.
    pub record_announce_sound: Option<String>,
}

impl std::fmt::Debug for NewRoomBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewRoomBody")
            .field("number", &self.number)
            .field("name", &self.name)
            .field("user_pin", &self.user_pin.as_ref().map(|_| "***"))
            .field("admin_pin", &self.admin_pin.as_ref().map(|_| "***"))
            .field("max_members", &self.max_members)
            .field("wait_for_admin", &self.wait_for_admin)
            .field("end_on_admin_leave", &self.end_on_admin_leave)
            .field("muted_on_join", &self.muted_on_join)
            .field("announce_count", &self.announce_count)
            .field("join_leave_sound", &self.join_leave_sound)
            .field("music_class", &self.music_class)
            .field("trunk_reachable", &self.trunk_reachable)
            .field("record", &self.record)
            .field("record_announce_sound", &self.record_announce_sound)
            .finish()
    }
}

/// Corpo del `PATCH`: almeno un campo; assente resta, `null` toglie. Un PIN
/// stringa è il valore nuovo, `null` lo toglie. `Debug` oscura i PIN.
#[derive(Clone, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RoomPatchBody {
    pub name: Option<String>,
    /// `null` toglie il PIN dei partecipanti.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>, write_only)]
    pub user_pin: Option<Option<String>>,
    /// `null` toglie il PIN dei moderatori.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>, write_only)]
    pub admin_pin: Option<Option<String>>,
    pub max_members: Option<u32>,
    pub wait_for_admin: Option<bool>,
    pub end_on_admin_leave: Option<bool>,
    pub muted_on_join: Option<bool>,
    pub announce_count: Option<bool>,
    pub join_leave_sound: Option<bool>,
    /// `null` toglie la classe di musica d'attesa.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub music_class: Option<Option<String>>,
    pub trunk_reachable: Option<bool>,
    pub record: Option<bool>,
    /// `null` torna all'avviso predefinito.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub record_announce_sound: Option<Option<String>>,
}

impl From<RoomPatchBody> for RoomPatch {
    fn from(body: RoomPatchBody) -> Self {
        Self {
            name: body.name,
            user_pin: body.user_pin,
            admin_pin: body.admin_pin,
            max_members: body.max_members,
            wait_for_admin: body.wait_for_admin,
            end_on_admin_leave: body.end_on_admin_leave,
            muted_on_join: body.muted_on_join,
            announce_count: body.announce_count,
            join_leave_sound: body.join_leave_sound,
            music_class: body.music_class,
            trunk_reachable: body.trunk_reachable,
            record: body.record,
            record_announce_sound: body.record_announce_sound,
        }
    }
}

impl std::fmt::Debug for RoomPatchBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Il `Debug` di `RoomPatch` oscura già i PIN.
        write!(f, "RoomPatchBody({:?})", RoomPatch::from(self.clone()))
    }
}

/// Query dell'elenco delle sale.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RoomListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// Sottostringa del nome o del numero, senza distinguere maiuscole.
    pub q: Option<String>,
}

// --- Errori ---

/// `NotFound` del servizio con il messaggio della sala; la sala
/// raggiungibile da trunk senza PIN dei partecipanti è un errore su
/// `trunk_reachable` (il servizio del pannello lo dà su `user_pin`).
fn room_error(error: ServiceError) -> ApiError {
    match error {
        ServiceError::NotFound => ApiError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "La sala di conferenza non esiste.",
        ),
        ServiceError::Invalid {
            field: "user_pin",
            message,
        } if message.contains("raggiungibile da trunk") => ServiceError::Invalid {
            field: "trunk_reachable",
            message,
        }
        .into(),
        error => error.into(),
    }
}

/// Errore di una scrittura della sala: come [`room_error`], con il campo
/// giusto per gli errori che il servizio del pannello mette sul campo di
/// ripiego (`number` in creazione, `name` in modifica): il numero della
/// sala (`numero della sala …` o il valore citato) e la classe di musica
/// (il valore citato, `'valore': …`).
fn room_write_error(
    error: ServiceError,
    number: Option<&str>,
    music_class: Option<&str>,
) -> ApiError {
    let quotes = |value: Option<&str>, message: &str| {
        value.is_some_and(|value| message.starts_with(&format!("'{value}'")))
    };
    match error {
        ServiceError::Invalid {
            field: field @ ("number" | "name"),
            message,
        } => {
            let field = if message.starts_with("numero della sala") || quotes(number, &message) {
                "number"
            } else if quotes(music_class, &message) {
                "music_class"
            } else {
                field
            };
            room_error(ServiceError::Invalid { field, message })
        }
        error => room_error(error),
    }
}

/// Errore di un comando: `not_found` con il suo messaggio, `unavailable`
/// col testo nostro (quello di ARI nel log).
fn command_error(error: ServiceError, not_found: &str) -> ApiError {
    match error {
        ServiceError::NotFound => ApiError::new(StatusCode::NOT_FOUND, "not_found", not_found),
        ServiceError::Unavailable { message } => {
            tracing::warn!("v1: comando di conferenza non eseguito: {message}");
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                ASTERISK_UNAVAILABLE,
            )
        }
        error => error.into(),
    }
}

const PARTICIPANT_NOT_FOUND: &str = "La sala non esiste o il canale non è in questa sala.";
const ROOM_NOT_OPEN: &str = "La sala non esiste o non è aperta.";

// --- Handler ---

/// Sale del tenant, per numero, senza PIN.
#[utoipa::path(
    get, path = "/api/v1/conference-rooms", tag = "conferences",
    params(RoomListQuery),
    responses(
        (status = 200, body = ListResponse<ConferenceRoomView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<RoomListQuery>,
) -> Result<Json<ListResponse<ConferenceRoomView>>, ApiError> {
    let needle = query.q.as_deref().map(str::to_lowercase);
    let mut items: Vec<ConferenceRoomView> = service::list(&state, &session.ctx)
        .await?
        .into_iter()
        .filter(|room| {
            needle.as_deref().is_none_or(|needle| {
                room.name.to_lowercase().contains(needle) || room.number.contains(needle)
            })
        })
        .collect();
    items.sort_by(|a, b| a.number.cmp(&b.number));
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    Ok(Json(paginate(items, |item| item.number.clone(), page)?))
}

/// Crea una sala: 201 con la sala, senza PIN.
#[utoipa::path(
    post, path = "/api/v1/conference-rooms", tag = "conferences",
    request_body = NewRoomBody,
    responses(
        (status = 201, body = ConferenceRoomView),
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
    V1Json(body): V1Json<NewRoomBody>,
) -> Result<(StatusCode, Json<ConferenceRoomView>), ApiError> {
    let music_class = body.music_class.clone();
    let input = RoomInput {
        name: body.name,
        user_pin: body.user_pin.map(SecretInput::Set),
        admin_pin: body.admin_pin.map(SecretInput::Set),
        max_members: body.max_members,
        wait_for_admin: body.wait_for_admin,
        end_on_admin_leave: body.end_on_admin_leave,
        muted_on_join: body.muted_on_join,
        announce_count: body.announce_count,
        join_leave_sound: body.join_leave_sound,
        music_class: body.music_class,
        trunk_reachable: body.trunk_reachable,
        record: body.record,
        record_announce_sound: body.record_announce_sound,
    };
    let created = service::create(&state, &session.ctx, &body.number, input)
        .await
        .map_err(|error| room_write_error(error, Some(&body.number), music_class.as_deref()))?;
    record(
        &session,
        ConfigAction::ConferenceRoomCreate,
        &created.number,
    )
    .await;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Dettaglio della sala, senza PIN.
#[utoipa::path(
    get, path = "/api/v1/conference-rooms/{number}", tag = "conferences",
    params(("number" = String, Path, description = "Numero della sala")),
    responses(
        (status = 200, body = ConferenceRoomView),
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
) -> Result<Json<ConferenceRoomView>, ApiError> {
    Ok(Json(
        service::get(&state, &session.ctx, &number)
            .await
            .map_err(room_error)?,
    ))
}

/// Sala dal vivo: blocco e partecipanti. `caller` completo solo con
/// `PersonalData: Lettura`, censurato senza; un interno resta com'è.
#[utoipa::path(
    get, path = "/api/v1/conference-rooms/{number}/live", tag = "conferences",
    params(("number" = String, Path, description = "Numero della sala")),
    responses(
        (status = 200, body = ConferenceLive),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn live(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<Json<ConferenceLive>, ApiError> {
    let numbers_visible = session.caller.permits(Module::PersonalData, Level::Lettura);
    Ok(Json(
        service::live(&state, &session.ctx, &number, numbers_visible)
            .await
            .map_err(room_error)?,
    ))
}

/// Modifica la sala: solo i campi presenti, validati prima di scrivere, una
/// rigenerazione.
#[utoipa::path(
    patch, path = "/api/v1/conference-rooms/{number}", tag = "conferences",
    params(("number" = String, Path, description = "Numero della sala")),
    request_body = RoomPatchBody,
    responses(
        (status = 200, body = ConferenceRoomView),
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
    Path(number): Path<String>,
    V1Json(body): V1Json<RoomPatchBody>,
) -> Result<Json<ConferenceRoomView>, ApiError> {
    let music_class = body.music_class.clone().flatten();
    let changes = RoomPatch::from(body);
    if changes.is_empty() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let room = service::patch(&state, &session.ctx, &number, changes)
        .await
        .map_err(|error| room_write_error(error, None, music_class.as_deref()))?;
    record(&session, ConfigAction::ConferenceRoomUpdate, &number).await;
    Ok(Json(room))
}

/// Cancella la sala; 409 `in_use` con chi la usa.
#[utoipa::path(
    delete, path = "/api/v1/conference-rooms/{number}", tag = "conferences",
    params(("number" = String, Path, description = "Numero della sala")),
    responses(
        (status = 204, description = "Sala cancellata"),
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
    service::delete(&state, &session.ctx, &number)
        .await
        .map_err(room_error)?;
    record(&session, ConfigAction::ConferenceRoomDelete, &number).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Esegue il comando sul partecipante e scrive l'audit (`<sala> ← <canale>`).
async fn participant(
    state: &AppState,
    session: &V1Tenant,
    number: &str,
    channel: &str,
    command: ParticipantCommand,
    action: ConfigAction,
) -> Result<StatusCode, ApiError> {
    service::participant_command(state, &session.ctx, number, channel, command)
        .await
        .map_err(|error| command_error(error, PARTICIPANT_NOT_FOUND))?;
    record(session, action, &format!("{number} ← {channel}")).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Esegue il comando sulla sala e scrive l'audit (numero della sala).
async fn room(
    state: &AppState,
    session: &V1Tenant,
    number: &str,
    command: RoomCommand,
    action: ConfigAction,
) -> Result<StatusCode, ApiError> {
    service::room_command(state, &session.ctx, number, command)
        .await
        .map_err(|error| command_error(error, ROOM_NOT_OPEN))?;
    record(session, action, number).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Silenzia il partecipante: 204.
#[utoipa::path(
    post, path = "/api/v1/conference-rooms/{number}/participants/{channel}/mute",
    tag = "conferences",
    params(
        ("number" = String, Path, description = "Numero della sala"),
        ("channel" = String, Path, description = "Canale del partecipante (da `…/live`)"),
    ),
    responses(
        (status = 204, description = "Partecipante silenziato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn mute(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((number, channel)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    participant(
        &state,
        &session,
        &number,
        &channel,
        ParticipantCommand::Mute,
        ConfigAction::ConferenceRoomMute,
    )
    .await
}

/// Riattiva l'audio del partecipante: 204.
#[utoipa::path(
    post, path = "/api/v1/conference-rooms/{number}/participants/{channel}/unmute",
    tag = "conferences",
    params(
        ("number" = String, Path, description = "Numero della sala"),
        ("channel" = String, Path, description = "Canale del partecipante (da `…/live`)"),
    ),
    responses(
        (status = 204, description = "Partecipante riattivato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn unmute(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((number, channel)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    participant(
        &state,
        &session,
        &number,
        &channel,
        ParticipantCommand::Unmute,
        ConfigAction::ConferenceRoomUnmute,
    )
    .await
}

/// Espelle il partecipante (chiude il suo canale): 204.
#[utoipa::path(
    post, path = "/api/v1/conference-rooms/{number}/participants/{channel}/kick",
    tag = "conferences",
    params(
        ("number" = String, Path, description = "Numero della sala"),
        ("channel" = String, Path, description = "Canale del partecipante (da `…/live`)"),
    ),
    responses(
        (status = 204, description = "Partecipante espulso"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn kick(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((number, channel)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    participant(
        &state,
        &session,
        &number,
        &channel,
        ParticipantCommand::Kick,
        ConfigAction::ConferenceRoomKick,
    )
    .await
}

/// Blocca la sala aperta (nessuno entra più): 204; 404 se non è aperta.
#[utoipa::path(
    post, path = "/api/v1/conference-rooms/{number}/lock", tag = "conferences",
    params(("number" = String, Path, description = "Numero della sala")),
    responses(
        (status = 204, description = "Sala bloccata"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn lock(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<StatusCode, ApiError> {
    room(
        &state,
        &session,
        &number,
        RoomCommand::Lock,
        ConfigAction::ConferenceRoomLock,
    )
    .await
}

/// Sblocca la sala aperta: 204; 404 se non è aperta.
#[utoipa::path(
    post, path = "/api/v1/conference-rooms/{number}/unlock", tag = "conferences",
    params(("number" = String, Path, description = "Numero della sala")),
    responses(
        (status = 204, description = "Sala sbloccata"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn unlock(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<StatusCode, ApiError> {
    room(
        &state,
        &session,
        &number,
        RoomCommand::Unlock,
        ConfigAction::ConferenceRoomUnlock,
    )
    .await
}

/// Chiude la sala: tutti i canali chiusi, 204; 404 se è vuota.
#[utoipa::path(
    post, path = "/api/v1/conference-rooms/{number}/end", tag = "conferences",
    params(("number" = String, Path, description = "Numero della sala")),
    responses(
        (status = 204, description = "Sala chiusa"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn end(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(number): Path<String>,
) -> Result<StatusCode, ApiError> {
    room(
        &state,
        &session,
        &number,
        RoomCommand::End,
        ConfigAction::ConferenceRoomEnd,
    )
    .await
}

async fn record(session: &V1Tenant, action: ConfigAction, subject: &str) {
    config_audit::record(&session.ctx, &session.caller.audit_name(), action, subject).await;
}
