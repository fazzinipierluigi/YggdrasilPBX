//! Approvazioni degli `exec` degli script nella v1 della piattaforma (Fase 5,
//! pezzo 4b, spec §22): `GET /api/v1/platform/script-approvals` (per stato, a
//! cursore), il dettaglio con il codice completo e i controlli sul file, e
//! `approve`, `refuse`, `revoke`. Come le altre della piattaforma vogliono la
//! sola sessione ([`V1Platform`]): nessun token né sessione di un tenant le
//! raggiunge, e nessuna rotta del tenant cambia uno stato. La scrittura
//! costruisce il `PlatformCtx` con l'IP del client (senza `ClientAddr`: 403).
//!
//! Regole, conflitti e audit sono di [`crate::services::script_approvals`];
//! qui si traducono i corpi (con `deny_unknown_fields`) e le date in RFC 3339.
//!
//! Qui anche le rotte 13 e 14 del pezzo 6 (spec dei database §14, §25): la
//! lista della piattaforma degli indirizzi non pubblici ammessi per i
//! database degli script, letta e sostituita per intero; regole e audit sono
//! di [`crate::services::script_db_networks`].

use super::error::ErrorBody;
use super::extract::{V1Json, V1Platform, V1Query};
use super::page::{Cursor, ListQuery, ListResponse};
use super::scripts::ScriptLanguageBody;
use super::{ApiError, V1Route};
use crate::ClientAddr;
use crate::services::script_approvals as service;
use crate::services::script_db_networks as db_networks;
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Extension, Path, State};
use axum::routing::{get, post, put};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_wire::Timestamp;
use yggdrasil_wire::scripts::{ApprovalStatus, ExecApprovalDetail, ExecApprovalView, Language};
use yggdrasil_wire::security::ScriptDbNetworkRow;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/platform/script-approvals",
        handler: || get(list),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/script-approvals/{id}",
        handler: || get(get_one),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/script-approvals/{id}/approve",
        handler: || post(approve),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/script-approvals/{id}/refuse",
        handler: || post(refuse),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/script-approvals/{id}/revoke",
        handler: || post(revoke),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/script-db-networks",
        handler: || get(get_db_networks),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/platform/script-db-networks",
        handler: || put(put_db_networks),
    },
];

platform!("GET /api/v1/platform/script-approvals");
platform!("GET /api/v1/platform/script-approvals/{id}");
platform!("POST /api/v1/platform/script-approvals/{id}/approve");
platform!("POST /api/v1/platform/script-approvals/{id}/refuse");
platform!("POST /api/v1/platform/script-approvals/{id}/revoke");
platform!("GET /api/v1/platform/script-db-networks");
platform!("PUT /api/v1/platform/script-db-networks");

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        list,
        get_one,
        approve,
        refuse,
        revoke,
        get_db_networks,
        put_db_networks
    ),
    components(schemas(
        ApprovalBody,
        ApprovalDetailBody,
        DecisionBody,
        ScriptLanguageBody,
        ScriptDbNetworksBody,
        ScriptDbNetworkBody
    ))
)]
pub struct Doc;

fn rfc3339(date: Timestamp) -> Option<String> {
    date.to_rfc3339()
}

fn json_of<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn status_text(status: ApprovalStatus) -> String {
    json_of(&status).as_str().unwrap_or_default().to_string()
}

/// Un'approvazione, senza il codice dello script.
#[derive(Debug, Serialize, ToSchema)]
pub struct ApprovalBody {
    pub id: String,
    /// Slug del tenant.
    pub tenant: String,
    pub script_id: String,
    pub script_name: String,
    /// Nome della richiesta nello script.
    pub exec_name: String,
    /// Revisione dello script alla richiesta.
    pub revision: u32,
    /// SHA-256 esadecimale del codice per cui vale la richiesta.
    pub code_sha256: String,
    /// SHA-256 esadecimale della richiesta (percorso, regole, `read_paths`).
    pub request_sha256: String,
    /// La richiesta: `name`, `path`, `args` (`{"literal": …}` o
    /// `{"pattern": …}`), `read_paths`, `reason`.
    #[schema(value_type = Object)]
    pub request: Value,
    /// `pending`, `approved`, `refused`, `revoked`, `superseded` o
    /// `withdrawn`.
    pub status: String,
    /// Il programma com'era all'approvazione, con le impronte (solo
    /// informative): `canonical_path`, `sha256_at_approval`, `size`,
    /// `owner_uid`, `mode`, `interpreter`, `loader`.
    #[schema(value_type = Option<Object>)]
    pub program: Option<Value>,
    /// RFC 3339.
    pub requested_at: Option<String>,
    pub requested_by: String,
    /// RFC 3339.
    pub decided_at: Option<String>,
    pub decided_by: Option<String>,
    pub note: Option<String>,
}

impl From<ExecApprovalView> for ApprovalBody {
    fn from(view: ExecApprovalView) -> Self {
        Self {
            id: view.id,
            tenant: view.tenant,
            script_id: view.script_id,
            script_name: view.script_name,
            exec_name: view.exec_name,
            revision: view.revision,
            code_sha256: view.code_sha256,
            request_sha256: view.request_sha256,
            request: json_of(&view.request),
            status: status_text(view.status),
            program: view.program.as_ref().map(json_of),
            requested_at: rfc3339(view.requested_at),
            requested_by: view.requested_by,
            decided_at: view.decided_at.and_then(rfc3339),
            decided_by: view.decided_by,
            note: view.note,
        }
    }
}

/// Dettaglio: l'approvazione con il codice completo dello script, se è
/// ancora quello della richiesta, e i controlli sul file.
#[derive(Debug, Serialize, ToSchema)]
pub struct ApprovalDetailBody {
    pub approval: ApprovalBody,
    /// Il codice completo dello script; `null` se è cambiato dopo la
    /// richiesta (`code_current: false`, e un `pending` passa a
    /// `superseded`).
    pub code: Option<String>,
    pub code_current: bool,
    /// Il linguaggio dello script (`javascript` o `python`), con il codice:
    /// `null` se il codice non è più quello della richiesta (§14.1).
    #[schema(value_type = Option<ScriptLanguageBody>)]
    pub language: Option<Language>,
    /// I nove controlli sul file, nell'ordine `allowed_dir`, `regular_file`,
    /// `owner_root`, `not_writable`, `ancestors`, `format`, `interpreter`,
    /// `loader`, `read_paths`; ognuno `{name, ok, detail}`.
    #[schema(value_type = Vec<Object>)]
    pub checks: Vec<Value>,
    /// Il file com'è adesso, accanto alle impronte dell'approvazione:
    /// `canonical_path`, `sha256`, `size`, `interpreter_sha256`,
    /// `loader_sha256`. `null` se un controllo non passa. L'impronta non
    /// blocca nulla: la decide chi approva.
    #[schema(value_type = Option<Object>)]
    pub current: Option<Value>,
}

impl From<ExecApprovalDetail> for ApprovalDetailBody {
    fn from(detail: ExecApprovalDetail) -> Self {
        Self {
            approval: detail.approval.into(),
            code: detail.code,
            code_current: detail.code_current,
            language: detail.language,
            checks: detail.checks.iter().map(json_of).collect(),
            current: detail.current.as_ref().map(json_of),
        }
    }
}

/// Corpo di `approve`, `refuse` e `revoke`. `refuse` vuole la nota (1-500
/// caratteri); le altre due la accettano.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DecisionBody {
    #[serde(default)]
    pub note: Option<String>,
}

/// Query dell'elenco.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ApprovalListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// `pending` (predefinito), `approved`, `refused`, `revoked`,
    /// `superseded` o `withdrawn`.
    pub status: Option<String>,
}

fn parse_status(text: Option<&str>) -> Result<ApprovalStatus, ApiError> {
    match text {
        None | Some("pending") => Ok(ApprovalStatus::Pending),
        Some("approved") => Ok(ApprovalStatus::Approved),
        Some("refused") => Ok(ApprovalStatus::Refused),
        Some("revoked") => Ok(ApprovalStatus::Revoked),
        Some("superseded") => Ok(ApprovalStatus::Superseded),
        Some("withdrawn") => Ok(ApprovalStatus::Withdrawn),
        Some(_) => Err(ApiError::validation(
            "status",
            "Lo stato non è valido: pending, approved, refused, revoked, superseded o withdrawn.",
        )),
    }
}

/// Le approvazioni nello stato richiesto (predefinito `pending`), per
/// richiesta più vecchia prima.
#[utoipa::path(
    get, path = "/api/v1/platform/script-approvals", tag = "platform",
    params(ApprovalListQuery),
    responses(
        (status = 200, body = ListResponse<ApprovalBody>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    _platform: V1Platform,
    V1Query(query): V1Query<ApprovalListQuery>,
) -> Result<Json<ListResponse<ApprovalBody>>, ApiError> {
    let status = parse_status(query.status.as_deref())?;
    let page = ListQuery::page(query.limit, query.cursor)?;
    let page = service::list(&state, status, page).await?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(ApprovalBody::from).collect(),
        next_cursor: page.next_after.as_deref().map(Cursor::encode),
    }))
}

/// Il dettaglio di un'approvazione: il codice completo dello script (solo se
/// è ancora quello della richiesta), i nove controlli sul file e il file
/// com'è adesso accanto alle impronte dell'approvazione.
#[utoipa::path(
    get, path = "/api/v1/platform/script-approvals/{id}", tag = "platform",
    params(("id" = String, Path, description = "Id dell'approvazione.")),
    responses(
        (status = 200, body = ApprovalDetailBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_one(
    State(state): State<AppState>,
    _platform: V1Platform,
    Path(id): Path<String>,
) -> Result<Json<ApprovalDetailBody>, ApiError> {
    Ok(Json(service::get(&state, &id).await?.into()))
}

/// Concede l'approvazione. Il record deve essere `pending` (409
/// `not_pending`), il codice dello script e la richiesta quelli di adesso
/// (409 `superseded`) e il file deve passare i nove controlli (409
/// `program_invalid`, con i nomi dei controlli falliti nel messaggio). Il
/// corpo è `{}` o `{ "note": … }`.
#[utoipa::path(
    post, path = "/api/v1/platform/script-approvals/{id}/approve", tag = "platform",
    params(("id" = String, Path, description = "Id dell'approvazione.")),
    request_body = DecisionBody,
    responses(
        (status = 200, body = ApprovalBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn approve(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    Path(id): Path<String>,
    V1Json(body): V1Json<DecisionBody>,
) -> Result<Json<ApprovalBody>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|Extension(client)| client))?;
    Ok(Json(
        service::approve(&state, &ctx, &id, body.note).await?.into(),
    ))
}

/// Rifiuta un'approvazione `pending`: la nota è obbligatoria (1-500
/// caratteri, 422 `note`) e il tenant la vede nel dettaglio dello script.
#[utoipa::path(
    post, path = "/api/v1/platform/script-approvals/{id}/refuse", tag = "platform",
    params(("id" = String, Path, description = "Id dell'approvazione.")),
    request_body = DecisionBody,
    responses(
        (status = 200, body = ApprovalBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn refuse(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    Path(id): Path<String>,
    V1Json(body): V1Json<DecisionBody>,
) -> Result<Json<ApprovalBody>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|Extension(client)| client))?;
    let note = body.note.unwrap_or_default();
    Ok(Json(service::refuse(&state, &ctx, &id, note).await?.into()))
}

/// Revoca un'approvazione concessa (409 `not_pending` se non lo è): da quel
/// momento `exec.run` risponde `revoked`. La nota è facoltativa.
#[utoipa::path(
    post, path = "/api/v1/platform/script-approvals/{id}/revoke", tag = "platform",
    params(("id" = String, Path, description = "Id dell'approvazione.")),
    request_body = DecisionBody,
    responses(
        (status = 200, body = ApprovalBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn revoke(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    Path(id): Path<String>,
    V1Json(body): V1Json<DecisionBody>,
) -> Result<Json<ApprovalBody>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|Extension(client)| client))?;
    Ok(Json(
        service::revoke(&state, &ctx, &id, body.note).await?.into(),
    ))
}

/// Una voce della lista della piattaforma per i database degli script.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ScriptDbNetworkBody {
    /// Rete CIDR tutta interna (privata, CGNAT, documentazione), tutta nel
    /// loopback (`127.0.0.0/8`, `::1`) o tutta nel link-local
    /// (`169.254.0.0/16`, `fe80::/10`); mai pubblica né negli altri
    /// indirizzi vietati. I bit dell'host si azzerano.
    pub network: String,
    /// Da 1 a 10 porte, obbligatorie: l'ammissione vale solo per queste.
    pub ports: Vec<u16>,
    /// Slug dei tenant che possono usarla; `null` per tutti. Un elenco non
    /// vuoto di tenant esistenti.
    #[serde(default)]
    pub tenants: Option<Vec<String>>,
}

/// La lista intera (al più 50 voci). Vale solo per i database degli script:
/// le reti aperte ai webhook valgono già anche per i database; una voce che
/// comprende il MongoDB del centralino si rifiuta.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ScriptDbNetworksBody {
    pub networks: Vec<ScriptDbNetworkBody>,
}

fn db_networks_body(rows: Vec<ScriptDbNetworkRow>) -> ScriptDbNetworksBody {
    ScriptDbNetworksBody {
        networks: rows
            .into_iter()
            .map(|row| ScriptDbNetworkBody {
                network: row.network,
                ports: row.ports,
                tenants: row.tenants,
            })
            .collect(),
    }
}

/// Gli indirizzi non pubblici ammessi per i database degli script
/// (predefinito: nessuno).
#[utoipa::path(
    get, path = "/api/v1/platform/script-db-networks", tag = "platform",
    responses(
        (status = 200, body = ScriptDbNetworksBody),
        (status = 401, body = ErrorBody),
        (status = 500, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_db_networks(
    State(state): State<AppState>,
    _platform: V1Platform,
) -> Result<Json<ScriptDbNetworksBody>, ApiError> {
    Ok(Json(db_networks_body(
        db_networks::script_db_networks(&state).await?,
    )))
}

/// Sostituisce la lista intera; vale dalla connessione successiva. Un
/// elenco vuoto toglie ogni ammissione. 200 con la lista riletta; 422 per
/// una voce non valida, anche «comprende il MongoDB del centralino».
#[utoipa::path(
    put, path = "/api/v1/platform/script-db-networks", tag = "platform",
    request_body = ScriptDbNetworksBody,
    responses(
        (status = 200, body = ScriptDbNetworksBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 500, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn put_db_networks(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    V1Json(body): V1Json<ScriptDbNetworksBody>,
) -> Result<Json<ScriptDbNetworksBody>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|Extension(client)| client))?;
    let rows = body
        .networks
        .into_iter()
        .map(|entry| ScriptDbNetworkRow {
            network: entry.network,
            ports: entry.ports,
            tenants: entry.tenants,
        })
        .collect();
    let saved = db_networks::set_script_db_networks(&state, &ctx, rows).await?;
    Ok(Json(db_networks_body(saved)))
}
