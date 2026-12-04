//! REST della sicurezza di piattaforma, in JSON, sotto `/platform/security/`.
//! Solo con una sessione di piattaforma (`authenticate_platform_admin`); l'IP
//! della richiesta è il `ClientAddr` e serve al controllo anti-chiusura fuori
//! e all'audit.
//!
//! - `GET /networks` → `{entries: [{network, zone, note}], implicit: [{network, reason}]}`;
//!   `POST /networks` `{network, zone: "fidata"|"bloccata", note?}` → 201;
//!   `DELETE /networks/{network}` (il `/` del CIDR come `%2F`) → 204;
//! - `GET` e `PUT /access` `{sip, web_tenant, web_piattaforma, provisioning}`
//!   con `"tutti"` o `"solo_fidate"` (`provisioning` assente nel `PUT`: resta
//!   il valore salvato);
//! - `GET /bans?history=true` → `[{id, ip, rule, scope, start, end, recidive,
//!   by}]` (`start` e `end` in secondi Unix); `POST /bans` `{ip, duration_s,
//!   scope?: "sip"|"web"|"tutti"}` → 201 (predefinito `tutti`);
//!   `DELETE /bans/{id}` → 204;
//! - `GET /events` → `[{at, source, rule, ip, outcome, detail}]` (mai AccountID);
//! - `GET` e `PUT /settings` `{sip_password, sip_scan, web_login, prov_scan:
//!   {enabled, threshold, window_min}, ban_base_s, ban_max_s, recidive_s}`
//!   (`prov_scan` assente nel `PUT`: resta il valore salvato);
//! - `GET /check` → `[{id, level, title, remedy}]`.
//!
//! Errori: 401 senza sessione di piattaforma, 404 per rete o blocco che non
//! c'è, 409 con il testo anti-chiusura fuori, 422 con il messaggio del dominio.

use super::detector::{EventRow, Outcome};
use crate::ClientAddr;
use crate::platform_auth::PlatformAdminId;
use crate::services::ServiceError;
use crate::services::security::{self as service, PlatformCtx, RulesInput};
use crate::tenant::AppState;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use yggdrasil_telephony::security::{
    Access, Ban, BanRule, BanScope, Cidr, NetworkEntry, RuleSettings, ServiceAccess, Zone,
};

#[derive(Debug, Deserialize)]
struct NewNetwork {
    network: String,
    zone: Zone,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Debug, Deserialize)]
struct NewBan {
    ip: String,
    duration_s: u64,
    #[serde(default = "default_scope")]
    scope: BanScope,
}

fn default_scope() -> BanScope {
    BanScope::All
}

#[derive(Debug, Deserialize)]
struct BansQuery {
    #[serde(default)]
    history: bool,
}

/// Blocco come lo vede la REST: id in esadecimale, date in secondi Unix.
#[derive(Debug, Serialize)]
struct BanView {
    id: String,
    ip: String,
    rule: BanRule,
    scope: BanScope,
    start: i64,
    end: i64,
    recidive: u32,
    by: Option<String>,
}

impl From<Ban> for BanView {
    fn from(ban: Ban) -> Self {
        Self {
            id: ban.id.to_hex(),
            ip: ban.ip,
            rule: ban.rule,
            scope: ban.scope,
            start: ban.start.timestamp_millis().div_euclid(1000),
            end: ban.end.timestamp_millis().div_euclid(1000),
            recidive: ban.recidive,
            by: ban.by,
        }
    }
}

/// Evento del rilevamento: ora, fonte, regola, IP ed esito.
#[derive(Debug, Serialize)]
struct EventView {
    at: i64,
    source: &'static str,
    rule: Option<yggdrasil_telephony::security::RuleId>,
    ip: String,
    outcome: &'static str,
    detail: Option<String>,
}

pub(crate) fn outcome_name(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Counted => "contato",
        Outcome::IgnoredTrusted => "ignorato_fidato",
        Outcome::IgnoredDisabled => "ignorato_spento",
        Outcome::IgnoredGlobalAcl => "ignorato_acl",
        Outcome::Remembered => "ricordato",
        Outcome::Ban { .. } => "blocco",
    }
}

impl From<EventRow> for EventView {
    fn from(row: EventRow) -> Self {
        Self {
            at: row.at.as_second(),
            source: row.source,
            rule: row.rule,
            ip: row.ip.to_string(),
            outcome: outcome_name(row.outcome),
            detail: row.detail,
        }
    }
}

/// Amministratore e IP della richiesta.
fn ctx(admin: PlatformAdminId, client: Extension<ClientAddr>) -> PlatformCtx {
    PlatformCtx {
        admin,
        ip: Some(client.0.0),
    }
}

/// Le modifiche (tutto tranne `GET`) senza `ClientAddr` sono rifiutate con
/// 403: senza l'IP il controllo anti-chiusura fuori non si può fare, e `None`
/// vale solo per la TUI.
pub(crate) async fn require_client_addr(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if request.method() != axum::http::Method::GET
        && request.extensions().get::<ClientAddr>().is_none()
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

async fn list_networks(State(state): State<AppState>) -> Result<Response, ServiceError> {
    Ok(Json(service::networks(&state).await?).into_response())
}

async fn add_network(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Extension<ClientAddr>,
    Json(input): Json<NewNetwork>,
) -> Result<Response, ServiceError> {
    let network = Cidr::parse(input.network.trim()).map_err(|error| ServiceError::Invalid {
        field: "network",
        message: error.to_string(),
    })?;
    let entry = NetworkEntry {
        network,
        zone: input.zone,
        note: input.note.filter(|note| !note.is_empty()),
    };
    service::add_network(&state, &ctx(admin, client), entry.clone()).await?;
    Ok((StatusCode::CREATED, Json(entry)).into_response())
}

async fn remove_network(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Extension<ClientAddr>,
    Path(network): Path<String>,
) -> Result<Response, ServiceError> {
    service::remove_network(&state, &ctx(admin, client), &network).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn get_access(State(state): State<AppState>) -> Result<Response, ServiceError> {
    Ok(Json(service::access(&state).await?).into_response())
}

/// Corpo di `PUT /access`. `provisioning` può mancare (script scritti prima
/// della Fase 3) e allora resta il valore salvato invece di tornare a
/// «tutti»: un servizio ristretto non si riapre in silenzio.
#[derive(Debug, Deserialize)]
struct AccessBody {
    #[serde(default)]
    sip: Access,
    #[serde(default)]
    web_tenant: Access,
    #[serde(default, rename = "web_piattaforma")]
    web_platform: Access,
    #[serde(default)]
    provisioning: Option<Access>,
}

async fn put_access(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Extension<ClientAddr>,
    Json(body): Json<AccessBody>,
) -> Result<Response, ServiceError> {
    let provisioning = match body.provisioning {
        Some(access) => access,
        None => service::access(&state).await?.provisioning,
    };
    let access = ServiceAccess {
        sip: body.sip,
        web_tenant: body.web_tenant,
        web_platform: body.web_platform,
        provisioning,
    };
    service::set_access(&state, &ctx(admin, client), access).await?;
    Ok(Json(service::access(&state).await?).into_response())
}

async fn list_bans(
    State(state): State<AppState>,
    Query(query): Query<BansQuery>,
) -> Result<Response, ServiceError> {
    let bans: Vec<BanView> = service::bans(&state, query.history)
        .await?
        .into_iter()
        .map(BanView::from)
        .collect();
    Ok(Json(bans).into_response())
}

async fn add_ban(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Extension<ClientAddr>,
    Json(input): Json<NewBan>,
) -> Result<Response, ServiceError> {
    let ban = service::add_ban(
        &state,
        &ctx(admin, client),
        &input.ip,
        input.duration_s,
        input.scope,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(BanView::from(ban))).into_response())
}

async fn remove_ban(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Extension<ClientAddr>,
    Path(id): Path<String>,
) -> Result<Response, ServiceError> {
    service::remove_ban(&state, &ctx(admin, client), &id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn list_events(State(state): State<AppState>) -> Response {
    let rows: Vec<EventView> = service::events(&state)
        .into_iter()
        .map(EventView::from)
        .collect();
    Json(rows).into_response()
}

async fn get_settings(State(state): State<AppState>) -> Result<Response, ServiceError> {
    Ok(Json(service::settings(&state).await?).into_response())
}

/// Corpo del `PUT /settings`: `prov_scan` può mancare (client scritti prima
/// della regola) e allora resta il valore salvato, come nelle pagine e nella
/// TUI, invece di tornare al predefinito.
#[derive(Debug, Deserialize)]
struct RulesBody {
    sip_password: RuleSettings,
    sip_scan: RuleSettings,
    web_login: RuleSettings,
    #[serde(default)]
    prov_scan: Option<RuleSettings>,
    ban_base_s: u64,
    ban_max_s: u64,
    recidive_s: u64,
}

async fn put_settings(
    State(state): State<AppState>,
    Extension(admin): Extension<PlatformAdminId>,
    client: Extension<ClientAddr>,
    Json(body): Json<RulesBody>,
) -> Result<Response, ServiceError> {
    let prov_scan = match body.prov_scan {
        Some(rule) => rule,
        None => service::settings(&state).await?.prov_scan,
    };
    let rules = RulesInput {
        sip_password: body.sip_password,
        sip_scan: body.sip_scan,
        web_login: body.web_login,
        prov_scan,
        ban_base_s: body.ban_base_s,
        ban_max_s: body.ban_max_s,
        recidive_s: body.recidive_s,
    };
    service::set_settings(&state, &ctx(admin, client), rules).await?;
    Ok(Json(service::settings(&state).await?).into_response())
}

async fn run_check(State(state): State<AppState>) -> Result<Response, ServiceError> {
    Ok(Json(service::check(&state).await?).into_response())
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route(
            "/platform/security/networks",
            get(list_networks).post(add_network),
        )
        .route(
            "/platform/security/networks/{network}",
            delete(remove_network),
        )
        .route("/platform/security/access", get(get_access).put(put_access))
        .route("/platform/security/bans", get(list_bans).post(add_ban))
        .route("/platform/security/bans/{id}", delete(remove_ban))
        .route("/platform/security/events", get(list_events))
        .route(
            "/platform/security/settings",
            get(get_settings).put(put_settings),
        )
        .route("/platform/security/check", get(run_check))
        .layer(axum::middleware::from_fn(require_client_addr))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::platform_auth::authenticate_platform_admin,
        ))
        .with_state(state)
}
