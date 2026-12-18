//! Attuatori nella v1 (Fase 5, pezzo 2, spec §17): le sette rotte stanno in
//! [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la guardia
//! [`super::v1_permission`], la sua `PermissionDeclaration` (con
//! `declare!`) e il suo `#[utoipa::path]` in [`Doc`], unito da
//! [`super::openapi`]. Gli handler sono sottili sopra
//! [`crate::services::actuators`], che non controlla il modulo `Actuators`:
//! lo fanno le guardie di rotta. `Vault: Scrittura` (per i passi con una
//! credenziale) e `PersonalData: Lettura` (per numeri, corpi e valori del
//! registro) li legge l'handler dai permessi del chiamante.
//!
//! `Actuators` si concede anche ad applicazioni e token personali, quindi
//! si usa [`V1Tenant`] e l'attore dell'audit è quello del chiamante
//! (`applicazione:<id>`, `personale:<utente>:<token>`).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{Cursor, ListQuery, ListResponse};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::actor::Actor;
use crate::services::actuators::{
    self as service, ActuatorDetail, ActuatorInput, ActuatorLimits, ActuatorPatchInput,
    ActuatorSummary, FlowRunDetail, FlowRunSummary, parse_outcome,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_wire::actuators::{FlowRunError, RunStepRow};
use yggdrasil_wire::destination::Destination;
use yggdrasil_wire::flow::{ScriptStep, Step};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/actuators",
        handler: || get(list).route_layer(v1_permission(Module::Actuators, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/actuators",
        handler: || post(create).route_layer(v1_permission(Module::Actuators, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/actuators/{id}",
        handler: || get(get_one).route_layer(v1_permission(Module::Actuators, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/actuators/{id}",
        handler: || patch(update).route_layer(v1_permission(Module::Actuators, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/actuators/{id}",
        handler: || {
            delete(delete_one).route_layer(v1_permission(Module::Actuators, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/actuators/{id}/runs",
        handler: || get(runs_list).route_layer(v1_permission(Module::Actuators, Level::Lettura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/actuators/{id}/runs/{run_id}",
        handler: || get(run_one).route_layer(v1_permission(Module::Actuators, Level::Lettura)),
    },
];

declare!(
    Actuators,
    Elenco,
    "api_v1.actuators.list",
    "GET /api/v1/actuators"
);
declare!(
    Actuators,
    Scrittura,
    "api_v1.actuators.create",
    "POST /api/v1/actuators"
);
declare!(
    Actuators,
    Lettura,
    "api_v1.actuators.read",
    "GET /api/v1/actuators/{id}"
);
declare!(
    Actuators,
    Scrittura,
    "api_v1.actuators.update",
    "PATCH /api/v1/actuators/{id}"
);
declare!(
    Actuators,
    Scrittura,
    "api_v1.actuators.delete",
    "DELETE /api/v1/actuators/{id}"
);
declare!(
    Actuators,
    Lettura,
    "api_v1.actuators.runs.list",
    "GET /api/v1/actuators/{id}/runs"
);
declare!(
    Actuators,
    Lettura,
    "api_v1.actuators.runs.read",
    "GET /api/v1/actuators/{id}/runs/{run_id}"
);

/// Descrizione del modello, sul tag `actuators`.
const MODEL: &str = "Un attuatore è un interno che, chiamato, esegue una sequenza di passi: \
richieste HTTP, audio, cifre digitate, scelte e destinazioni. Ha un `number` (non si cambia dopo \
la creazione; vale la numerazione degli altri interni), un `name` unico nel tenant (maiuscole \
ignorate) e un tempo complessivo `limits.total_s` (10-900 secondi, predefinito 120). Spento \
(`enabled: false`) manda chi chiama all'audio d'errore senza eseguire nulla. `allowed_extensions` \
(vuota = tutti) limita la chiamata diretta al numero. `external_class` serve se un passo \
`goto` porta a un numero esterno; `error_sound` è l'audio d'errore (predefinito `ss-noservice`).\n\n\
**Passi** (`steps`, 1-100, `type`): `http`, `if`, `set`, `wait`, `play`, `read_digits`, `goto`, \
`hangup`, `script` (uno script del tenant, schema `ScriptStep`, tag `scripts`). Un campo o \
un tipo sconosciuto è 422. Profondità massima 5; `on_error` si scrive sui passi `http` e \
`script`. In fondo alla sequenza la chiamata si chiude.\n\n\
**Variabili e modelli**: `{{nome}}` nei campi `url` (solo dopo l'host), `headers`, `body`, \
`set.value` e nelle condizioni. Le variabili predefinite descrivono la chiamata (`caller.number`, \
`caller.name`, `call.dialed`, `call.id`, `agent`); le tue hanno la forma `[a-z][a-z0-9_]{0,31}`, \
al più 64 da 4 KiB. Ogni campo ha il suo escaping (URL, JSON, intestazioni).\n\n\
**Condizioni** (`if`): `match` `all` o `any`, al più 10 condizioni `var`, `op` (`eq`, `ne`, \
`contains`, `gt`, `ge`, `lt`, `le`, `exists`, `regex`), `value`.\n\n\
**Limiti**: URL 2048 caratteri, corpo 16 KiB, risposta 256 KiB, 20 intestazioni, `timeout_s` \
1-30, `wait` 1-60, `read_digits` 1-32 cifre; al più 200 attuatori per tenant (409 \
`limit_reached`) e 20 esecuzioni insieme per tenant.\n\n\
**Rete**: HTTPS verso indirizzi pubblici e verso le reti interne aperte dalla piattaforma; mai \
indirizzi vietati; i reindirizzamenti non si seguono.\n\n\
**Segreti**: un passo `http` può citare una credenziale del portafoglio con `auth` (`secret_id` e \
`mode`: `bearer`, `basic`, `header`, `query`). `basic` vuole una credenziale `basic`, gli altri \
modi una `token`; `database` mai. Il valore non entra in nessuna variabile né risposta. Scrivere \
un `auth` richiede anche `Vault: Scrittura` (403 senza): chi lo scrive può mandare il valore a un \
host scelto da lui. Una credenziale in uso non si cancella \
(409 `in_use` sulla credenziale).\n\n\
**Errori dei passi**: 422 `validation` con `field: \"steps\"` e `rows` (`path`, `message`) per \
ogni errore trovato. Un giro fra destinazioni è 409 `cycle`; l'elemento citato da altri 409 \
`in_use`.\n\n\
**Registro**: ogni esecuzione è un documento con esito (`running`, `completed`, `hangup`, `goto`, \
`caller_hangup`, `failed`, `timed_out`, `rejected`, `interrupted`), passi, richieste e variabili, \
conservato 7 giorni. Numeri, URL dei passi `http`, corpi e valori delle variabili sono completi \
solo con `PersonalData: Lettura`: senza, i numeri sono mascherati e URL, corpi e valori sono \
`null`. L'URL registrato non ha mai query né frammento. Se il passo usa una credenziale il corpo \
della richiesta non si registra.";

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    tags((name = "actuators", description = MODEL)),
    paths(list, create, get_one, update, delete_one, runs_list, run_one),
    components(schemas(
        Step,
        ScriptStep,
        ActuatorBody,
        ActuatorDetailBody,
        NewActuatorBody,
        ActuatorPatchBody,
        FlowRunBody,
        FlowRunDetailBody,
    ))
)]
pub struct Doc;

// --- Risorse e corpi ---

/// Una riga dell'elenco: senza passi né segnalazioni.
#[derive(Serialize, ToSchema)]
pub struct ActuatorBody {
    pub id: String,
    pub number: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    /// Passi di primo livello.
    pub steps_count: u32,
    /// Esito dell'ultima esecuzione registrata.
    pub last_outcome: Option<String>,
}

impl From<ActuatorSummary> for ActuatorBody {
    fn from(summary: ActuatorSummary) -> Self {
        Self {
            id: summary.id,
            number: summary.number,
            name: summary.name,
            description: summary.description,
            enabled: summary.enabled,
            steps_count: summary.steps_count,
            last_outcome: summary.last_outcome,
        }
    }
}

/// Un attuatore per intero.
#[derive(Serialize, ToSchema)]
pub struct ActuatorDetailBody {
    pub id: String,
    pub number: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub allowed_extensions: Vec<String>,
    pub external_class: Option<String>,
    pub error_sound: Option<String>,
    pub limits: ActuatorLimits,
    pub steps: Vec<Step>,
    /// Credenziali citate che mancano o non si decifrano: testo senza valori.
    pub problems: Vec<String>,
    /// RFC 3339.
    pub created_at: Option<String>,
    /// RFC 3339.
    pub updated_at: Option<String>,
}

fn rfc3339(date: Option<yggdrasil_wire::Timestamp>) -> Option<String> {
    date.and_then(yggdrasil_wire::Timestamp::to_rfc3339)
}

impl From<ActuatorDetail> for ActuatorDetailBody {
    fn from(detail: ActuatorDetail) -> Self {
        Self {
            id: detail.id,
            number: detail.number,
            name: detail.name,
            description: detail.description,
            enabled: detail.enabled,
            allowed_extensions: detail.allowed_extensions,
            external_class: detail.external_class,
            error_sound: detail.error_sound,
            limits: detail.limits,
            steps: detail.steps,
            problems: detail.problems,
            created_at: rfc3339(detail.created_at),
            updated_at: rfc3339(detail.updated_at),
        }
    }
}

/// Corpo della creazione.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewActuatorBody {
    /// Numero interno; non si cambia dopo.
    pub number: String,
    /// 1-64 caratteri, unico nel tenant (maiuscole ignorate).
    pub name: String,
    /// Al più 500 caratteri.
    pub description: Option<String>,
    /// Predefinito vero.
    pub enabled: Option<bool>,
    /// Vuota: ogni interno.
    #[serde(default)]
    pub allowed_extensions: Vec<String>,
    pub external_class: Option<String>,
    pub error_sound: Option<String>,
    /// Predefinito 120 secondi.
    pub limits: Option<ActuatorLimits>,
    /// 1-100 passi.
    pub steps: Vec<Step>,
}

impl From<NewActuatorBody> for ActuatorInput {
    fn from(body: NewActuatorBody) -> Self {
        Self {
            number: body.number,
            name: body.name,
            description: body.description.unwrap_or_default(),
            enabled: body.enabled.unwrap_or(true),
            allowed_extensions: body.allowed_extensions,
            external_class: body.external_class,
            error_sound: body.error_sound,
            limits: body.limits,
            steps: body.steps,
        }
    }
}

/// Corpo della modifica: almeno un campo; assente resta, `null` toglie
/// `external_class` ed `error_sound`. `steps` è la lista intera.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ActuatorPatchBody {
    /// Non ammesso: il numero non si cambia (422).
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub number: Option<Option<String>>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub enabled: Option<bool>,
    pub allowed_extensions: Option<Vec<String>>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub external_class: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub error_sound: Option<Option<String>>,
    pub limits: Option<ActuatorLimits>,
    pub steps: Option<Vec<Step>>,
}

impl From<ActuatorPatchBody> for ActuatorPatchInput {
    fn from(body: ActuatorPatchBody) -> Self {
        Self {
            name: body.name,
            description: body.description,
            enabled: body.enabled,
            allowed_extensions: body.allowed_extensions,
            external_class: body.external_class,
            error_sound: body.error_sound,
            limits: body.limits,
            steps: body.steps,
        }
    }
}

/// Una riga del registro, senza i passi.
#[derive(Serialize, ToSchema)]
pub struct FlowRunBody {
    pub id: String,
    /// RFC 3339.
    pub started_at: Option<String>,
    pub duration_ms: Option<i64>,
    /// `running`, `completed`, `hangup`, `goto`, `caller_hangup`, `failed`,
    /// `timed_out`, `rejected`, `interrupted`.
    pub outcome: String,
    /// Mascherato senza `PersonalData: Lettura`.
    pub caller_number: Option<String>,
    /// Mascherato senza `PersonalData: Lettura`.
    pub dialed: Option<String>,
    /// Solo per gli instradamenti dinamici: la chiamata è uscita dal ripiego
    /// (sempre `false` per gli attuatori).
    pub fallback: bool,
}

impl From<FlowRunSummary> for FlowRunBody {
    fn from(run: FlowRunSummary) -> Self {
        Self {
            id: run.id,
            started_at: rfc3339(run.started_at),
            duration_ms: run.duration_ms,
            outcome: run.outcome,
            caller_number: run.caller_number,
            dialed: run.dialed,
            fallback: run.fallback,
        }
    }
}

/// Un'esecuzione per intero, con i passi.
#[derive(Serialize, ToSchema)]
pub struct FlowRunDetailBody {
    #[serde(flatten)]
    pub run: FlowRunBody,
    pub call_id: String,
    /// RFC 3339.
    pub ended_at: Option<String>,
    /// La destinazione dell'esito `goto` o, con `fallback`, quella del
    /// ripiego di un instradamento dinamico.
    pub destination: Option<Destination>,
    /// Solo per l'esito `failed`.
    pub error: Option<FlowRunError>,
    /// Corpi e valori delle variabili `null` senza `PersonalData: Lettura`.
    pub steps: Vec<RunStepRow>,
}

impl From<FlowRunDetail> for FlowRunDetailBody {
    fn from(run: FlowRunDetail) -> Self {
        Self {
            run: run.summary.into(),
            call_id: run.call_id,
            ended_at: rfc3339(run.ended_at),
            destination: run.destination,
            error: run.error,
            steps: run.steps,
        }
    }
}

/// Parametri dell'elenco.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ActuatorListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// Testo contenuto nel numero o nel nome, maiuscole ignorate.
    pub q: Option<String>,
    /// Solo attuatori accesi o spenti.
    pub enabled: Option<bool>,
}

/// Parametri del registro.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RunListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// Solo questo esito.
    pub outcome: Option<String>,
    /// Solo le esecuzioni iniziate da questo istante (RFC 3339).
    pub since: Option<String>,
}

// --- Aiuti ---

/// Chi agisce, per l'audit: il nome del chiamante.
fn actor_of(caller: &V1Tenant) -> Actor {
    Actor::Tenant {
        user_id: caller.caller.audit_name(),
        own: BTreeMap::new(),
        priority: 0,
    }
}

const NOT_FOUND: &str = "L'attuatore non esiste.";
const RUN_NOT_FOUND: &str = "L'esecuzione non esiste.";

// --- Handler ---

/// Attuatori del tenant, per numero, a cursore. Senza passi né segnalazioni.
#[utoipa::path(
    get, path = "/api/v1/actuators", tag = "actuators",
    params(ActuatorListQuery),
    responses(
        (status = 200, body = ListResponse<ActuatorBody>),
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
    V1Query(query): V1Query<ActuatorListQuery>,
) -> Result<Json<ListResponse<ActuatorBody>>, ApiError> {
    let page = ListQuery::page(query.limit, query.cursor)?;
    let page = service::list(&state, &session.ctx, page, query.q, query.enabled).await?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(ActuatorBody::from).collect(),
        next_cursor: page.next_after.as_deref().map(Cursor::encode),
    }))
}

/// Crea un attuatore: 201 con il dettaglio e `Location`.
#[utoipa::path(
    post, path = "/api/v1/actuators", tag = "actuators",
    request_body = NewActuatorBody,
    responses(
        (status = 201, body = ActuatorDetailBody,
            headers(("Location" = String, description = "Percorso dell'attuatore"))),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 413, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn create(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<NewActuatorBody>,
) -> Result<Response, ApiError> {
    let may_use_secrets = session.caller.permits(Module::Vault, Level::Scrittura);
    let detail = service::create(
        &state,
        &session.ctx,
        &actor_of(&session),
        body.into(),
        may_use_secrets,
    )
    .await?;
    let location = format!("/api/v1/actuators/{}", detail.id);
    let mut response =
        (StatusCode::CREATED, Json(ActuatorDetailBody::from(detail))).into_response();
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    Ok(response)
}

/// Dettaglio di un attuatore, con i passi e `problems`.
#[utoipa::path(
    get, path = "/api/v1/actuators/{id}", tag = "actuators",
    params(("id" = String, Path, description = "Id dell'attuatore")),
    responses(
        (status = 200, body = ActuatorDetailBody),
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
) -> Result<Json<ActuatorDetailBody>, ApiError> {
    let detail = service::get(&state, &session.ctx, &id)
        .await
        .map_err(|error| ApiError::or_not_found(error, NOT_FOUND))?;
    Ok(Json(detail.into()))
}

/// Modifica l'attuatore: solo i campi presenti; `steps` è la lista intera.
/// Il numero non si cambia (422 su `number`).
#[utoipa::path(
    patch, path = "/api/v1/actuators/{id}", tag = "actuators",
    params(("id" = String, Path, description = "Id dell'attuatore")),
    request_body = ActuatorPatchBody,
    responses(
        (status = 200, body = ActuatorDetailBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 413, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn update(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
    V1Json(body): V1Json<ActuatorPatchBody>,
) -> Result<Json<ActuatorDetailBody>, ApiError> {
    if body.number.is_some() {
        return Err(ApiError::invalid_field(
            "number",
            "Il numero dell'attuatore non si modifica.",
        ));
    }
    let patch = ActuatorPatchInput::from(body);
    if patch == ActuatorPatchInput::default() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let may_use_secrets = session.caller.permits(Module::Vault, Level::Scrittura);
    let detail = service::update(
        &state,
        &session.ctx,
        &actor_of(&session),
        &id,
        patch,
        may_use_secrets,
    )
    .await
    .map_err(|error| ApiError::or_not_found(error, NOT_FOUND))?;
    Ok(Json(detail.into()))
}

/// Cancella l'attuatore; 409 `in_use` con chi lo cita.
#[utoipa::path(
    delete, path = "/api/v1/actuators/{id}", tag = "actuators",
    params(("id" = String, Path, description = "Id dell'attuatore")),
    responses(
        (status = 204, description = "Attuatore cancellato"),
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
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete(&state, &session.ctx, &actor_of(&session), &id)
        .await
        .map_err(|error| ApiError::or_not_found(error, NOT_FOUND))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Registro delle esecuzioni, dalla più recente, a cursore, senza passi.
#[utoipa::path(
    get, path = "/api/v1/actuators/{id}/runs", tag = "actuators",
    params(("id" = String, Path, description = "Id dell'attuatore"), RunListQuery),
    responses(
        (status = 200, body = ListResponse<FlowRunBody>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn runs_list(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
    V1Query(query): V1Query<RunListQuery>,
) -> Result<Json<ListResponse<FlowRunBody>>, ApiError> {
    let page = ListQuery::page(query.limit, query.cursor)?;
    let outcome = query
        .outcome
        .as_deref()
        .map(|code| {
            parse_outcome(code).ok_or_else(|| {
                ApiError::invalid_field("outcome", "L'esito non è fra quelli del registro.")
            })
        })
        .transpose()?;
    let since = query
        .since
        .as_deref()
        .map(|text| {
            DateTime::parse_rfc3339_str(text).map_err(|_| {
                ApiError::invalid_field("since", "La data va scritta in formato RFC 3339.")
            })
        })
        .transpose()?;
    let personal_data = session.caller.permits(Module::PersonalData, Level::Lettura);
    let page = service::runs(
        &state,
        &session.ctx,
        &id,
        page,
        outcome,
        since,
        personal_data,
    )
    .await
    .map_err(|error| ApiError::or_not_found(error, NOT_FOUND))?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(FlowRunBody::from).collect(),
        next_cursor: page.next_after.as_deref().map(Cursor::encode),
    }))
}

/// Un'esecuzione con i passi. Corpi e valori delle variabili solo con
/// `PersonalData: Lettura`.
#[utoipa::path(
    get, path = "/api/v1/actuators/{id}/runs/{run_id}", tag = "actuators",
    params(
        ("id" = String, Path, description = "Id dell'attuatore"),
        ("run_id" = String, Path, description = "Id dell'esecuzione"),
    ),
    responses(
        (status = 200, body = FlowRunDetailBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn run_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path((id, run_id)): Path<(String, String)>,
) -> Result<Json<FlowRunDetailBody>, ApiError> {
    let personal_data = session.caller.permits(Module::PersonalData, Level::Lettura);
    let run = service::run(&state, &session.ctx, &id, &run_id, personal_data)
        .await
        .map_err(|error| ApiError::or_not_found(error, RUN_NOT_FOUND))?;
    Ok(Json(run.into()))
}
