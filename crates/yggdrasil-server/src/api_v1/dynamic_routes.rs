//! Instradamenti dinamici nella v1 (Fase 5, pezzo 3, spec §16): le sette
//! rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; ogni rotta
//! ha la guardia [`super::v1_permission`] sul modulo `DynamicRoutes`, la sua
//! `PermissionDeclaration` (con `declare!`) e il suo `#[utoipa::path]` in
//! [`Doc`], unito da [`super::openapi`]. Gli handler sono sottili sopra
//! [`crate::services::dynamic_routes`]. `Vault: Scrittura` (per i passi con
//! una credenziale) e `PersonalData: Lettura` (per numeri, URL, corpi e
//! valori del registro) li legge l'handler dai permessi del chiamante, come
//! per gli attuatori.
//!
//! `{id}` è l'`ObjectId` (Ruling 3 della spec); il nome resta l'identità
//! delle destinazioni e non si cambia. Il registro riusa `FlowRunBody` e
//! `FlowRunDetailBody` degli attuatori.

use super::actuators::{FlowRunBody, FlowRunDetailBody};
use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{Cursor, ListQuery, ListResponse};
use super::users::double_option;
use super::{ApiError, V1Route, v1_permission};
use crate::services::actor::Actor;
use crate::services::actuators::parse_outcome;
use crate::services::dynamic_routes::{
    self as service, DynamicRouteDetail, DynamicRouteInput, DynamicRoutePatchInput,
    DynamicRouteSummary, FlowLimits,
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
use yggdrasil_wire::destination::Destination;
use yggdrasil_wire::flow::Step;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/dynamic-routes",
        handler: || get(list).route_layer(v1_permission(Module::DynamicRoutes, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/dynamic-routes",
        handler: || {
            post(create).route_layer(v1_permission(Module::DynamicRoutes, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/dynamic-routes/{id}",
        handler: || get(get_one).route_layer(v1_permission(Module::DynamicRoutes, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/dynamic-routes/{id}",
        handler: || {
            patch(update).route_layer(v1_permission(Module::DynamicRoutes, Level::Scrittura))
        },
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/dynamic-routes/{id}",
        handler: || {
            delete(delete_one).route_layer(v1_permission(Module::DynamicRoutes, Level::Scrittura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/dynamic-routes/{id}/runs",
        handler: || {
            get(runs_list).route_layer(v1_permission(Module::DynamicRoutes, Level::Lettura))
        },
    },
    V1Route {
        method: "GET",
        path: "/api/v1/dynamic-routes/{id}/runs/{run_id}",
        handler: || get(run_one).route_layer(v1_permission(Module::DynamicRoutes, Level::Lettura)),
    },
];

declare!(
    DynamicRoutes,
    Elenco,
    "api_v1.dynamic_routes.list",
    "GET /api/v1/dynamic-routes"
);
declare!(
    DynamicRoutes,
    Scrittura,
    "api_v1.dynamic_routes.create",
    "POST /api/v1/dynamic-routes"
);
declare!(
    DynamicRoutes,
    Lettura,
    "api_v1.dynamic_routes.read",
    "GET /api/v1/dynamic-routes/{id}"
);
declare!(
    DynamicRoutes,
    Scrittura,
    "api_v1.dynamic_routes.update",
    "PATCH /api/v1/dynamic-routes/{id}"
);
declare!(
    DynamicRoutes,
    Scrittura,
    "api_v1.dynamic_routes.delete",
    "DELETE /api/v1/dynamic-routes/{id}"
);
declare!(
    DynamicRoutes,
    Lettura,
    "api_v1.dynamic_routes.runs.list",
    "GET /api/v1/dynamic-routes/{id}/runs"
);
declare!(
    DynamicRoutes,
    Lettura,
    "api_v1.dynamic_routes.runs.read",
    "GET /api/v1/dynamic-routes/{id}/runs/{run_id}"
);

/// Descrizione del dominio sul tag `dynamic-routes` (spec §16), con il testo
/// dell'avviso del §17.1.
const MODEL: &str = "Un instradamento dinamico è una **destinazione** che decide dove va la \
chiamata con una sequenza di passi: chiamate HTTP, condizioni, audio, cifre. Si sceglie come le \
altre destinazioni (tipo `dynamic_route`, `number` = nome) da rotte in entrata, regole orarie, \
IVR, ring group, code e dagli altri instradamenti. Ha un `name` (identificatore: lettere ASCII, \
cifre e `_`, 1-64, non `new`; unico nel tenant; **non si cambia**: un `name` nel `PATCH` è 422), \
una `description`, `enabled` (spento: la chiamata va subito al ripiego), un `fallback` \
**obbligatorio** (la destinazione di ripiego), `external_class` (serve se un `goto` o il ripiego \
portano a un numero esterno) e `limits.total_s` (10-900 secondi, predefinito 120).\n\n\
### Solo per decidere dove va la chiamata\n\n\
Un instradamento dinamico sceglie una destinazione: i suoi passi devono **leggere**, non cambiare \
niente nei sistemi esterni. Per aprire un cancello, creare una pratica o mandare una notifica usa \
un attuatore. Il centralino non lo impedisce: una richiesta `POST` che serve solo a cercare va \
bene, ma ricorda che parte **a ogni chiamata in arrivo**, anche da numeri sconosciuti. Ogni ramo \
deve finire con «Vai a destinazione»; un ramo che finisce senza manda la chiamata alla \
destinazione di ripiego, come un errore o un servizio esterno che non risponde.\n\n\
**Passi**: gli stessi degli attuatori (tipi, campi, variabili, modelli, condizioni, rete, \
segreti e limiti: vedi il tag `actuators`); `goto` e `hangup` chiudono la sequenza. Scrivere un \
`auth` richiede anche `Vault: Scrittura` (403 senza); un `PATCH` senza `steps` non chiede nulla \
del portafoglio.\n\n\
**Ripiego e rami aperti**: ogni fine anomala (sequenza finita senza `goto`, errore, tempo \
scaduto, troppe esecuzioni insieme, servizio fermo, riaggancio dal motore) porta la chiamata al \
`fallback`. Una sequenza con rami che finiscono senza `goto` né `hangup` si salva: `open_ends` \
(nel dettaglio e nelle risposte di `POST` e `PATCH`) elenca i percorsi di quei rami (`\"\"` per la \
lista principale, `\"0.else\"` per un ramo).\n\n\
**Giri e catene**: un giro di destinazioni automatiche è 409 `cycle`; più di 3 instradamenti \
dinamici in fila (con passi `goto` o ripieghi) sono 409 `chain_too_long`, con la catena in \
`users`. Un instradamento citato da altri non si cancella (409 `in_use` con `users`).\n\n\
**Errori**: 422 `validation` con `field: \"steps\"` e `rows` (`path`, `message`) per i passi; \
`field: \"fallback\"` per un ripiego non valido o inesistente. Nell'elenco il numero di un \
ripiego esterno è mascherato senza `PersonalData: Lettura`. Nome già usato: 409 `conflict`. \
Al più 200 instradamenti per tenant (409 `limit_reached`) e 50 esecuzioni insieme per tenant.\n\n\
**Registro**: come gli attuatori (7 giorni, esiti, passi, richieste e variabili; numeri, URL, \
corpi e valori completi solo con `PersonalData: Lettura`), con `fallback: true` quando la \
chiamata è uscita dal ripiego e, nel dettaglio, la `destination` del ripiego. Filtri `outcome`, \
`since` e `fallback`.";

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    tags((name = "dynamic-routes", description = MODEL)),
    paths(list, create, get_one, update, delete_one, runs_list, run_one),
    components(schemas(
        DynamicRouteBody,
        DynamicRouteDetailBody,
        NewDynamicRouteBody,
        DynamicRoutePatchBody,
        FlowRunBody,
        FlowRunDetailBody,
    ))
)]
pub struct Doc;

// --- Risorse e corpi ---

/// Una riga dell'elenco: senza passi, segnalazioni né rami aperti.
#[derive(Serialize, ToSchema)]
pub struct DynamicRouteBody {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    /// Destinazione di ripiego.
    pub fallback: Destination,
    /// Passi di primo livello.
    pub step_count: u32,
    /// Esito dell'ultima esecuzione registrata.
    pub last_outcome: Option<String>,
}

impl From<DynamicRouteSummary> for DynamicRouteBody {
    fn from(summary: DynamicRouteSummary) -> Self {
        Self {
            id: summary.id,
            name: summary.name,
            description: summary.description,
            enabled: summary.enabled,
            fallback: summary.fallback,
            step_count: summary.step_count,
            last_outcome: summary.last_outcome,
        }
    }
}

/// Un instradamento dinamico per intero.
#[derive(Serialize, ToSchema)]
pub struct DynamicRouteDetailBody {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub fallback: Destination,
    pub external_class: Option<String>,
    pub limits: FlowLimits,
    pub steps: Vec<Step>,
    /// Credenziali citate che mancano o non si decifrano: testo senza valori.
    pub problems: Vec<String>,
    /// Percorsi dei rami che finiscono senza `goto` né `hangup` (vanno al
    /// ripiego): `""` la lista principale, `"0.else"` un ramo.
    pub open_ends: Vec<String>,
    /// RFC 3339.
    pub created_at: Option<String>,
    /// RFC 3339.
    pub updated_at: Option<String>,
}

fn rfc3339(date: Option<yggdrasil_wire::Timestamp>) -> Option<String> {
    date.and_then(yggdrasil_wire::Timestamp::to_rfc3339)
}

impl From<DynamicRouteDetail> for DynamicRouteDetailBody {
    fn from(detail: DynamicRouteDetail) -> Self {
        Self {
            id: detail.id,
            name: detail.name,
            description: detail.description,
            enabled: detail.enabled,
            fallback: detail.fallback,
            external_class: detail.external_class,
            limits: detail.limits,
            steps: detail.steps,
            problems: detail.problems,
            open_ends: detail.open_ends,
            created_at: rfc3339(detail.created_at),
            updated_at: rfc3339(detail.updated_at),
        }
    }
}

/// Corpo della creazione.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewDynamicRouteBody {
    /// Identificatore (ASCII, cifre, `_`, 1-64, non `new`), unico nel
    /// tenant; non si cambia dopo.
    pub name: String,
    /// Al più 500 caratteri.
    pub description: Option<String>,
    /// Predefinito vero.
    pub enabled: Option<bool>,
    /// Destinazione di ripiego, obbligatoria.
    pub fallback: Destination,
    pub external_class: Option<String>,
    /// Predefinito 120 secondi.
    pub limits: Option<FlowLimits>,
    /// 1-100 passi.
    pub steps: Vec<Step>,
}

impl From<NewDynamicRouteBody> for DynamicRouteInput {
    fn from(body: NewDynamicRouteBody) -> Self {
        Self {
            name: body.name,
            description: body.description.unwrap_or_default(),
            enabled: body.enabled.unwrap_or(true),
            fallback: body.fallback,
            external_class: body.external_class,
            limits: body.limits,
            steps: body.steps,
        }
    }
}

/// Corpo della modifica: almeno un campo; assente resta, `null` toglie
/// `external_class`. `steps` è la lista intera.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DynamicRoutePatchBody {
    /// Non ammesso: il nome non si cambia (422).
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub name: Option<Option<String>>,
    pub description: Option<String>,
    pub enabled: Option<bool>,
    pub fallback: Option<Destination>,
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub external_class: Option<Option<String>>,
    pub limits: Option<FlowLimits>,
    pub steps: Option<Vec<Step>>,
}

impl From<DynamicRoutePatchBody> for DynamicRoutePatchInput {
    fn from(body: DynamicRoutePatchBody) -> Self {
        Self {
            description: body.description,
            enabled: body.enabled,
            fallback: body.fallback,
            external_class: body.external_class,
            limits: body.limits,
            steps: body.steps,
        }
    }
}

/// Parametri dell'elenco.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DynamicRouteListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// Testo contenuto nel nome o nella descrizione, maiuscole ignorate.
    pub q: Option<String>,
    /// Solo instradamenti accesi o spenti.
    pub enabled: Option<bool>,
}

/// Parametri del registro: quelli degli attuatori più `fallback` (Ruling
/// P7). Niente `serde(flatten)`: con la query dell'URL perderebbe i tipi.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RouteRunListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// Solo questo esito.
    pub outcome: Option<String>,
    /// Solo le esecuzioni iniziate da questo istante (RFC 3339).
    pub since: Option<String>,
    /// Solo le esecuzioni uscite (`true`) o non uscite (`false`) dal
    /// ripiego.
    pub fallback: Option<bool>,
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

const NOT_FOUND: &str = "L'instradamento dinamico non esiste.";
const RUN_NOT_FOUND: &str = "L'esecuzione non esiste.";

// --- Handler ---

/// Instradamenti dinamici del tenant, per nome, a cursore. Senza passi,
/// segnalazioni né rami aperti; il numero di un ripiego esterno è
/// mascherato senza `PersonalData: Lettura`.
#[utoipa::path(
    get, path = "/api/v1/dynamic-routes", tag = "dynamic-routes",
    params(DynamicRouteListQuery),
    responses(
        (status = 200, body = ListResponse<DynamicRouteBody>),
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
    V1Query(query): V1Query<DynamicRouteListQuery>,
) -> Result<Json<ListResponse<DynamicRouteBody>>, ApiError> {
    let page = ListQuery::page(query.limit, query.cursor)?;
    let personal_data = session.caller.permits(Module::PersonalData, Level::Lettura);
    let page = service::list(
        &state,
        &session.ctx,
        page,
        query.q,
        query.enabled,
        personal_data,
    )
    .await?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(DynamicRouteBody::from).collect(),
        next_cursor: page.next_after.as_deref().map(Cursor::encode),
    }))
}

/// Crea un instradamento dinamico: 201 con il dettaglio (e `open_ends`) e
/// `Location`.
#[utoipa::path(
    post, path = "/api/v1/dynamic-routes", tag = "dynamic-routes",
    request_body = NewDynamicRouteBody,
    responses(
        (status = 201, body = DynamicRouteDetailBody,
            headers(("Location" = String, description = "Percorso dell'instradamento"))),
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
    V1Json(body): V1Json<NewDynamicRouteBody>,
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
    let location = format!("/api/v1/dynamic-routes/{}", detail.id);
    let mut response = (
        StatusCode::CREATED,
        Json(DynamicRouteDetailBody::from(detail)),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    Ok(response)
}

/// Dettaglio di un instradamento, con i passi, `problems` e `open_ends`.
#[utoipa::path(
    get, path = "/api/v1/dynamic-routes/{id}", tag = "dynamic-routes",
    params(("id" = String, Path, description = "Id dell'instradamento")),
    responses(
        (status = 200, body = DynamicRouteDetailBody),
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
) -> Result<Json<DynamicRouteDetailBody>, ApiError> {
    let detail = service::get(&state, &session.ctx, &id)
        .await
        .map_err(|error| ApiError::or_not_found(error, NOT_FOUND))?;
    Ok(Json(detail.into()))
}

/// Modifica l'instradamento: solo i campi presenti; `steps` è la lista
/// intera. Il nome non si cambia (422 su `name`).
#[utoipa::path(
    patch, path = "/api/v1/dynamic-routes/{id}", tag = "dynamic-routes",
    params(("id" = String, Path, description = "Id dell'instradamento")),
    request_body = DynamicRoutePatchBody,
    responses(
        (status = 200, body = DynamicRouteDetailBody),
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
    V1Json(body): V1Json<DynamicRoutePatchBody>,
) -> Result<Json<DynamicRouteDetailBody>, ApiError> {
    if body.name.is_some() {
        return Err(ApiError::invalid_field(
            "name",
            "Il nome dell'instradamento dinamico non si modifica.",
        ));
    }
    let patch = DynamicRoutePatchInput::from(body);
    if patch == DynamicRoutePatchInput::default() {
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

/// Cancella l'instradamento; 409 `in_use` con chi lo cita.
#[utoipa::path(
    delete, path = "/api/v1/dynamic-routes/{id}", tag = "dynamic-routes",
    params(("id" = String, Path, description = "Id dell'instradamento")),
    responses(
        (status = 204, description = "Instradamento cancellato"),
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

/// Registro delle esecuzioni, dalla più recente, a cursore, senza passi;
/// filtri `outcome`, `since` e `fallback`.
#[utoipa::path(
    get, path = "/api/v1/dynamic-routes/{id}/runs", tag = "dynamic-routes",
    params(
        ("id" = String, Path, description = "Id dell'instradamento"),
        RouteRunListQuery,
    ),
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
    V1Query(query): V1Query<RouteRunListQuery>,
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
        query.fallback,
        personal_data,
    )
    .await
    .map_err(|error| ApiError::or_not_found(error, NOT_FOUND))?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(FlowRunBody::from).collect(),
        next_cursor: page.next_after.as_deref().map(Cursor::encode),
    }))
}

/// Un'esecuzione con i passi e, se è uscita dal ripiego, la sua
/// destinazione. URL, corpi e valori delle variabili solo con
/// `PersonalData: Lettura`.
#[utoipa::path(
    get, path = "/api/v1/dynamic-routes/{id}/runs/{run_id}", tag = "dynamic-routes",
    params(
        ("id" = String, Path, description = "Id dell'instradamento"),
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
