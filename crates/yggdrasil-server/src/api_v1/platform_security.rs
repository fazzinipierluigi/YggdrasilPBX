//! Sicurezza della piattaforma (reti, accesso ai servizi, blocchi, eventi del
//! rilevamento, regole e controllo) nella v1 (Fase 4, pezzo 8b, spec §8).
//! Le rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; il `Doc`
//! è unito da [`super::openapi`].
//!
//! Tutte le rotte vogliono la sola sessione della piattaforma ([`V1Platform`],
//! nessun 429: niente Bearer). Le scritture costruiscono il `PlatformCtx` con
//! l'IP del client (`V1Platform::ctx_for_write`): senza `ClientAddr` sono 403;
//! l'IP serve al controllo anti-chiusura fuori e all'audit. Regole, controllo
//! anti-chiusura e audit sono del servizio di oggi
//! ([`crate::services::security`]); qui si traducono nomi e date (tipi v1
//! propri: il servizio ha nomi italiani e date in secondi) e gli errori che
//! il servizio distingue per campo interno ([`security_error`]).
//!
//! I valori del dominio (`fidata`, `solo_fidate`, `tutti`, `sip`, …) si
//! leggono come stringa nei corpi e nei filtri: un valore sconosciuto è 422
//! `validation` sul campo con un testo nostro. La rete nel percorso è un CIDR
//! con il `/` scritto `%2F` (illeggibile: 404); il blocco ha l'id esadecimale
//! di oggi (illeggibile: 404).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Platform, V1Query};
use super::page::{Cursor, ListQuery, ListResponse, paginate};
use super::users::rfc3339;
use super::{ApiError, V1Route};
use crate::ClientAddr;
use crate::security::EventRow;
use crate::security::check::{CheckLevel, CheckResult};
use crate::services::ServiceError;
use crate::services::security::{
    self as service, AccessPatch, BAN_TRUSTED_FIELD, DUPLICATE_NETWORK_FIELD,
    NETWORK_LIST_FULL_FIELD, RulesInput, RulesPatch,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use mongodb::bson::DateTime;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use std::net::IpAddr;
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_telephony::security::{
    Access, Ban, BanRule, BanScope, Cidr, MAX_NETWORKS, NetworkEntry, RuleId, RuleSettings,
    ServiceAccess, Zone, canonical_ip,
};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/platform/security/networks",
        handler: || get(list_networks),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/security/networks",
        handler: || post(create_network),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/security/networks/{network}",
        handler: || get(get_network),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/platform/security/networks/{network}",
        handler: || delete(delete_network),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/security/access",
        handler: || get(get_access),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/platform/security/access",
        handler: || patch(patch_access),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/security/bans",
        handler: || get(list_bans),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/platform/security/bans",
        handler: || post(create_ban),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/security/bans/{id}",
        handler: || get(get_ban),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/platform/security/bans/{id}",
        handler: || delete(delete_ban),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/security/events",
        handler: || get(list_events),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/security/rules",
        handler: || get(get_rules),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/platform/security/rules",
        handler: || patch(patch_rules),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/platform/security/check",
        handler: || get(run_check),
    },
];

platform!("GET /api/v1/platform/security/networks");
platform!("POST /api/v1/platform/security/networks");
platform!("GET /api/v1/platform/security/networks/{network}");
platform!("DELETE /api/v1/platform/security/networks/{network}");
platform!("GET /api/v1/platform/security/access");
platform!("PATCH /api/v1/platform/security/access");
platform!("GET /api/v1/platform/security/bans");
platform!("POST /api/v1/platform/security/bans");
platform!("GET /api/v1/platform/security/bans/{id}");
platform!("DELETE /api/v1/platform/security/bans/{id}");
platform!("GET /api/v1/platform/security/events");
platform!("GET /api/v1/platform/security/rules");
platform!("PATCH /api/v1/platform/security/rules");
platform!("GET /api/v1/platform/security/check");

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    paths(
        list_networks,
        create_network,
        get_network,
        delete_network,
        get_access,
        patch_access,
        list_bans,
        create_ban,
        get_ban,
        delete_ban,
        list_events,
        get_rules,
        patch_rules,
        run_check
    ),
    components(schemas(
        NetworkView,
        NetworkCreateBody,
        AccessView,
        AccessPatchBody,
        BanView,
        BanCreateBody,
        SecurityEventView,
        RulesView,
        RulesPatchBody,
        CheckReport,
        CheckResult,
        CheckLevel,
        RuleSettings,
        Zone,
        Access,
        BanScope,
        BanRule,
        RuleId
    ))
)]
pub struct Doc;

// --- Risorse, corpi e query ---

/// Una rete: salvata nell'elenco (`implicit: false`) o zona implicita in
/// sola lettura (`implicit: true`, sempre `fidata`, col motivo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct NetworkView {
    /// Rete CIDR normalizzata, per esempio `192.0.2.0/24`.
    pub network: String,
    pub zone: Zone,
    pub note: Option<String>,
    /// Zona implicita (loopback, host di un trunk approvato): non si toglie.
    pub implicit: bool,
    /// Perché la zona implicita è fidata; `null` per le reti salvate.
    pub reason: Option<String>,
}

impl From<NetworkEntry> for NetworkView {
    fn from(entry: NetworkEntry) -> Self {
        Self {
            network: entry.network.to_string(),
            zone: entry.zone,
            note: entry.note,
            implicit: false,
            reason: None,
        }
    }
}

/// Corpo della creazione di una rete. Una nota vuota vale assente.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NetworkCreateBody {
    /// Indirizzo IP o rete CIDR.
    pub network: String,
    /// `fidata` o `bloccata`.
    pub zone: String,
    /// Al massimo 200 caratteri.
    #[serde(default)]
    pub note: Option<String>,
}

/// Query dell'elenco delle reti.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct NetworkListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// `fidata` o `bloccata`.
    pub zone: Option<String>,
    /// `true`: solo le zone implicite; `false`: solo le reti salvate.
    pub implicit: Option<String>,
}

/// Chi può usare ciascun servizio: `tutti` o `solo_fidate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
pub struct AccessView {
    pub sip: Access,
    pub web_tenant: Access,
    /// Pannello e API della piattaforma.
    pub web_platform: Access,
    pub provisioning: Access,
}

impl From<ServiceAccess> for AccessView {
    fn from(access: ServiceAccess) -> Self {
        Self {
            sip: access.sip,
            web_tenant: access.web_tenant,
            web_platform: access.web_platform,
            provisioning: access.provisioning,
        }
    }
}

/// Un campo presente: `null` non è ammesso (è 422 sul campo, non «assente»).
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Corpo del `PATCH` dell'accesso: almeno un campo, `tutti` o
/// `solo_fidate`; un campo assente resta com'è.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AccessPatchBody {
    #[serde(default, deserialize_with = "present")]
    pub sip: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub web_tenant: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub web_platform: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub provisioning: Option<String>,
}

/// Un blocco di un IP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct BanView {
    /// Identificativo esadecimale.
    pub id: String,
    pub ip: String,
    pub rule: BanRule,
    pub scope: BanScope,
    /// Inizio (RFC 3339).
    #[schema(format = DateTime)]
    pub started_at: String,
    /// Fine (RFC 3339).
    #[schema(format = DateTime)]
    pub ends_at: String,
    /// Quante volte l'IP è stato ribloccato entro la memoria delle recidive.
    pub repeat_count: u32,
    /// Amministratore di un blocco manuale; `null` per il rilevamento.
    pub created_by: Option<String>,
    /// La fine è nel futuro.
    pub active: bool,
}

impl BanView {
    fn of(ban: Ban, now: DateTime) -> Self {
        Self {
            id: ban.id.to_hex(),
            ip: ban.ip,
            rule: ban.rule,
            scope: ban.scope,
            started_at: rfc3339(ban.start),
            ends_at: rfc3339(ban.end),
            repeat_count: ban.recidive,
            created_by: ban.by,
            active: ban.end > now,
        }
    }
}

/// Corpo del blocco manuale.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BanCreateBody {
    /// IPv4 o IPv6.
    pub ip: String,
    /// Durata in secondi, da 60 a 2592000 (30 giorni).
    pub duration_s: u64,
    /// `sip`, `web` o `tutti` (predefinito).
    #[serde(default, deserialize_with = "present")]
    pub scope: Option<String>,
}

/// Query dell'elenco dei blocchi.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BanListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// `true`: anche i blocchi finiti degli ultimi 30 giorni.
    pub history: Option<String>,
    /// `sip`, `web` o `tutti`.
    pub scope: Option<String>,
}

/// Un evento del rilevamento. Mai un AccountID né un token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SecurityEventView {
    /// Numero crescente dell'evento (riparte con il processo).
    pub seq: u64,
    /// Quando (RFC 3339).
    #[schema(format = DateTime)]
    pub at: String,
    /// `sip`, `web`, `api` o `provisioning`.
    pub source: String,
    pub rule: Option<RuleId>,
    pub ip: String,
    /// `contato`, `ignorato_fidato`, `ignorato_spento`, `ignorato_acl`,
    /// `ricordato` o `blocco`.
    pub outcome: String,
    /// Dettaglio della scansione del provisioning.
    pub detail: Option<String>,
}

impl From<EventRow> for SecurityEventView {
    fn from(row: EventRow) -> Self {
        Self {
            seq: row.seq,
            at: row.at.to_string(),
            source: row.source.to_string(),
            rule: row.rule,
            ip: row.ip.to_string(),
            outcome: row.outcome.name().to_string(),
            detail: row.detail,
        }
    }
}

/// Query dell'elenco degli eventi: il cursore è il `seq` dell'ultimo evento
/// della pagina.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct EventListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente (`next_cursor`).
    pub cursor: Option<String>,
    /// `sip`, `web`, `api` o `provisioning`.
    pub source: Option<String>,
    /// Esito, per esempio `contato` o `ignorato_fidato`.
    pub outcome: Option<String>,
    /// IP dell'evento.
    pub ip: Option<String>,
}

/// Regole e durate del rilevamento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RulesView {
    pub sip_password: RuleSettings,
    pub sip_scan: RuleSettings,
    pub web_login: RuleSettings,
    pub prov_scan: RuleSettings,
    /// Durata del primo blocco, in secondi.
    pub ban_base_s: u64,
    /// Durata massima di un blocco con recidive, in secondi.
    pub ban_max_s: u64,
    /// Memoria delle recidive, in secondi.
    pub repeat_memory_s: u64,
}

impl From<RulesInput> for RulesView {
    fn from(rules: RulesInput) -> Self {
        Self {
            sip_password: rules.sip_password,
            sip_scan: rules.sip_scan,
            web_login: rules.web_login,
            prov_scan: rules.prov_scan,
            ban_base_s: rules.ban_base_s,
            ban_max_s: rules.ban_max_s,
            repeat_memory_s: rules.recidive_s,
        }
    }
}

/// Corpo del `PATCH` delle regole: almeno un campo; una regola si
/// sostituisce intera; un campo assente resta com'è.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RulesPatchBody {
    #[serde(default, deserialize_with = "present")]
    pub sip_password: Option<RuleSettings>,
    #[serde(default, deserialize_with = "present")]
    pub sip_scan: Option<RuleSettings>,
    #[serde(default, deserialize_with = "present")]
    pub web_login: Option<RuleSettings>,
    #[serde(default, deserialize_with = "present")]
    pub prov_scan: Option<RuleSettings>,
    #[serde(default, deserialize_with = "present")]
    pub ban_base_s: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    pub ban_max_s: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    pub repeat_memory_s: Option<u64>,
}

/// Esito dei controlli dell'hardening, nell'ordine di oggi.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CheckReport {
    pub checks: Vec<CheckResult>,
}

// --- Aiuti ---

/// Un valore del dominio letto come stringa (`fidata`, `tutti`, …).
fn domain<T: DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(text.to_string())).ok()
}

/// Un valore del dominio del campo `field`, o 422 sul campo con `allowed`.
fn domain_field<T: DeserializeOwned>(
    field: &'static str,
    text: &str,
    allowed: &str,
) -> Result<T, ApiError> {
    domain(text).ok_or_else(|| {
        ApiError::invalid_field(
            field,
            format!("Il valore di «{field}» non è valido: usa {allowed}."),
        )
    })
}

/// `true` o `false`, altrimenti 422 sul campo.
fn flag(field: &'static str, text: &str) -> Result<bool, ApiError> {
    match text {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(ApiError::invalid_field(
            field,
            format!("Il valore di «{field}» non è valido: usa «true» o «false»."),
        )),
    }
}

const ZONES: &str = "«fidata» o «bloccata»";
const ACCESS_VALUES: &str = "«tutti» o «solo_fidate»";
const SCOPES: &str = "«sip», «web» o «tutti»";
const SOURCES: [&str; 4] = ["sip", "web", "api", "provisioning"];
const OUTCOMES: [&str; 6] = [
    "contato",
    "ignorato_fidato",
    "ignorato_spento",
    "ignorato_acl",
    "ricordato",
    "blocco",
];

fn body_empty() -> ApiError {
    ApiError::invalid_field("body", "Indica almeno un campo da cambiare.")
}

/// Errori del servizio della sicurezza che il servizio distingue con un
/// campo interno (le pagine scelgono il testo da lì): rete già in elenco 409
/// `duplicate` su `network`, elenco pieno 409 `limit_reached`, IP fidato in
/// un blocco manuale 422 su `ip`. Il resto (anche `LockOut`, con l'IP) è
/// della mappatura comune.
fn security_error(error: ServiceError) -> ApiError {
    match error {
        ServiceError::Invalid {
            field: DUPLICATE_NETWORK_FIELD,
            ..
        } => ApiError::new(
            StatusCode::CONFLICT,
            "duplicate",
            "La rete è già nell'elenco.",
        )
        .with_field("network"),
        ServiceError::Invalid {
            field: NETWORK_LIST_FULL_FIELD,
            ..
        } => ApiError::new(
            StatusCode::CONFLICT,
            "limit_reached",
            format!("L'elenco delle reti è pieno: al massimo {MAX_NETWORKS} reti."),
        ),
        ServiceError::Invalid {
            field: BAN_TRUSTED_FIELD,
            ..
        } => ApiError::invalid_field(
            "ip",
            "L'IP è fidato (rete fidata o zona implicita): non si può bloccare.",
        ),
        other => other.into(),
    }
}

/// Le reti salvate, nell'ordine d'inserimento, poi le zone implicite.
async fn all_networks(state: &AppState) -> Result<Vec<NetworkView>, ApiError> {
    let view = service::networks(state).await?;
    let saved = view.entries.into_iter().map(NetworkView::from);
    let implicit = view.implicit.into_iter().map(|zone| NetworkView {
        network: zone.network,
        zone: Zone::Trusted,
        note: None,
        implicit: true,
        reason: Some(zone.reason),
    });
    Ok(saved.chain(implicit).collect())
}

fn network_not_found() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        "La rete non è nell'elenco.",
    )
}

fn ban_not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "Il blocco non esiste.")
}

/// Chiave dell'elenco dei blocchi: dal più recente (inizio decrescente),
/// a parità l'id.
fn ban_key(ban: &Ban) -> String {
    let newest_first = i128::from(i64::MAX) - i128::from(ban.start.timestamp_millis());
    format!("{newest_first:020}\0{}", ban.id.to_hex())
}

// --- Reti ---

/// Reti salvate e zone implicite: prima le salvate nell'ordine
/// d'inserimento, poi le implicite.
#[utoipa::path(
    get, path = "/api/v1/platform/security/networks", tag = "platform",
    params(NetworkListQuery),
    responses(
        (status = 200, body = ListResponse<NetworkView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn list_networks(
    State(state): State<AppState>,
    _platform: V1Platform,
    V1Query(query): V1Query<NetworkListQuery>,
) -> Result<Json<ListResponse<NetworkView>>, ApiError> {
    let zone = query
        .zone
        .as_deref()
        .map(|text| domain_field::<Zone>("zone", text, ZONES))
        .transpose()?;
    let implicit = query
        .implicit
        .as_deref()
        .map(|text| flag("implicit", text))
        .transpose()?;
    // La chiave è la posizione nell'elenco intero: l'ordine non è quello
    // lessicale della rete.
    let rows: Vec<(String, NetworkView)> = all_networks(&state)
        .await?
        .into_iter()
        .enumerate()
        .map(|(index, view)| (format!("{index:06}"), view))
        .filter(|(_, view)| {
            zone.is_none_or(|zone| view.zone == zone)
                && implicit.is_none_or(|implicit| view.implicit == implicit)
        })
        .collect();
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    let page = paginate(rows, |(key, _)| key.clone(), page)?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(|(_, view)| view).collect(),
        next_cursor: page.next_cursor,
    }))
}

/// Aggiunge una rete all'elenco; 409 se è già in elenco, se l'elenco è pieno
/// o se chiuderebbe fuori l'IP della richiesta.
#[utoipa::path(
    post, path = "/api/v1/platform/security/networks", tag = "platform",
    request_body = NetworkCreateBody,
    responses(
        (status = 201, body = NetworkView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn create_network(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    V1Json(body): V1Json<NetworkCreateBody>,
) -> Result<(StatusCode, Json<NetworkView>), ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    let network = Cidr::parse(body.network.trim()).map_err(|_| {
        ApiError::invalid_field(
            "network",
            "La rete non è valida: usa un indirizzo IP o una rete CIDR, per esempio 192.0.2.0/24.",
        )
    })?;
    let zone = domain_field::<Zone>("zone", &body.zone, ZONES)?;
    let entry = NetworkEntry {
        network,
        zone,
        note: body.note.filter(|note| !note.is_empty()),
    };
    service::add_network(&state, &ctx, entry.clone())
        .await
        .map_err(security_error)?;
    Ok((StatusCode::CREATED, Json(entry.into())))
}

/// Una rete, salvata o zona implicita.
#[utoipa::path(
    get, path = "/api/v1/platform/security/networks/{network}", tag = "platform",
    params(("network" = String, Path, description = "Rete CIDR, con il `/` scritto `%2F`")),
    responses(
        (status = 200, body = NetworkView),
        (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_network(
    State(state): State<AppState>,
    _platform: V1Platform,
    Path(network): Path<String>,
) -> Result<Json<NetworkView>, ApiError> {
    let wanted = Cidr::parse(network.trim()).map_err(|_| network_not_found())?;
    all_networks(&state)
        .await?
        .into_iter()
        .find(|view| Cidr::parse(&view.network).is_ok_and(|cidr| cidr == wanted))
        .map(Json)
        .ok_or_else(network_not_found)
}

/// Toglie una rete salvata (le zone implicite non si tolgono: 404); 409 se
/// chiuderebbe fuori l'IP della richiesta.
#[utoipa::path(
    delete, path = "/api/v1/platform/security/networks/{network}", tag = "platform",
    params(("network" = String, Path, description = "Rete CIDR, con il `/` scritto `%2F`")),
    responses(
        (status = 204, description = "Rete tolta"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn delete_network(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    Path(network): Path<String>,
) -> Result<StatusCode, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    match service::remove_network(&state, &ctx, &network).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(ServiceError::NotFound) => Err(network_not_found()),
        Err(other) => Err(security_error(other)),
    }
}

// --- Accesso ai servizi ---

/// Chi può usare ciascun servizio.
#[utoipa::path(
    get, path = "/api/v1/platform/security/access", tag = "platform",
    responses(
        (status = 200, body = AccessView),
        (status = 401, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_access(
    State(state): State<AppState>,
    _platform: V1Platform,
) -> Result<Json<AccessView>, ApiError> {
    Ok(Json(service::access(&state).await?.into()))
}

/// Cambia l'accesso dei servizi presenti; gli assenti restano. 409 se
/// `solo_fidate` sul web della piattaforma chiuderebbe fuori l'IP della
/// richiesta.
#[utoipa::path(
    patch, path = "/api/v1/platform/security/access", tag = "platform",
    request_body = AccessPatchBody,
    responses(
        (status = 200, body = AccessView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn patch_access(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    V1Json(body): V1Json<AccessPatchBody>,
) -> Result<Json<AccessView>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    let field = |field: &'static str, value: Option<String>| {
        value
            .map(|text| domain_field::<Access>(field, &text, ACCESS_VALUES))
            .transpose()
    };
    let changes = AccessPatch {
        sip: field("sip", body.sip)?,
        web_tenant: field("web_tenant", body.web_tenant)?,
        web_platform: field("web_platform", body.web_platform)?,
        provisioning: field("provisioning", body.provisioning)?,
    };
    if changes == AccessPatch::default() {
        return Err(body_empty());
    }
    service::patch_access(&state, &ctx, changes)
        .await
        .map_err(security_error)?;
    Ok(Json(service::access(&state).await?.into()))
}

// --- Blocchi ---

/// Blocchi attivi (o, con `history=true`, anche quelli finiti degli ultimi
/// 30 giorni), dal più recente.
#[utoipa::path(
    get, path = "/api/v1/platform/security/bans", tag = "platform",
    params(BanListQuery),
    responses(
        (status = 200, body = ListResponse<BanView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn list_bans(
    State(state): State<AppState>,
    _platform: V1Platform,
    V1Query(query): V1Query<BanListQuery>,
) -> Result<Json<ListResponse<BanView>>, ApiError> {
    let history = query
        .history
        .as_deref()
        .map(|text| flag("history", text))
        .transpose()?
        .unwrap_or(false);
    let scope = query
        .scope
        .as_deref()
        .map(|text| domain_field::<BanScope>("scope", text, SCOPES))
        .transpose()?;
    let mut bans: Vec<Ban> = service::bans(&state, history)
        .await?
        .into_iter()
        .filter(|ban| scope.is_none_or(|scope| ban.scope == scope))
        .collect();
    bans.sort_by_key(ban_key);
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    };
    let page = paginate(bans, ban_key, page)?;
    let now = DateTime::now();
    Ok(Json(ListResponse {
        items: page
            .items
            .into_iter()
            .map(|ban| BanView::of(ban, now))
            .collect(),
        next_cursor: page.next_cursor,
    }))
}

/// Blocco manuale di un IP; 422 per un IP fidato, 409 se chiuderebbe fuori
/// l'IP della richiesta.
#[utoipa::path(
    post, path = "/api/v1/platform/security/bans", tag = "platform",
    request_body = BanCreateBody,
    responses(
        (status = 201, body = BanView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn create_ban(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    V1Json(body): V1Json<BanCreateBody>,
) -> Result<(StatusCode, Json<BanView>), ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    let scope = body
        .scope
        .as_deref()
        .map(|text| domain_field::<BanScope>("scope", text, SCOPES))
        .transpose()?
        .unwrap_or(BanScope::All);
    let ban = service::add_ban(&state, &ctx, &body.ip, body.duration_s, scope)
        .await
        .map_err(security_error)?;
    Ok((StatusCode::CREATED, Json(BanView::of(ban, DateTime::now()))))
}

/// Un blocco, attivo o finito negli ultimi 30 giorni.
#[utoipa::path(
    get, path = "/api/v1/platform/security/bans/{id}", tag = "platform",
    params(("id" = String, Path, description = "Identificativo esadecimale del blocco")),
    responses(
        (status = 200, body = BanView),
        (status = 401, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_ban(
    State(state): State<AppState>,
    _platform: V1Platform,
    Path(id): Path<String>,
) -> Result<Json<BanView>, ApiError> {
    match service::ban(&state, &id).await {
        Ok(ban) => Ok(Json(BanView::of(ban, DateTime::now()))),
        Err(ServiceError::NotFound) => Err(ban_not_found()),
        Err(other) => Err(other.into()),
    }
}

/// Toglie un blocco attivo; 404 se non c'è o è già finito.
#[utoipa::path(
    delete, path = "/api/v1/platform/security/bans/{id}", tag = "platform",
    params(("id" = String, Path, description = "Identificativo esadecimale del blocco")),
    responses(
        (status = 204, description = "Blocco tolto"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn delete_ban(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    match service::remove_ban(&state, &ctx, &id).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(ServiceError::NotFound) => Err(ban_not_found()),
        Err(other) => Err(security_error(other)),
    }
}

// --- Eventi ---

/// Ultimi eventi del rilevamento (al più 500, in memoria), dal più recente.
/// Il cursore è il `seq` dell'ultimo evento della pagina: la pagina dopo ha
/// gli eventi con `seq` minore; un `seq` uscito dall'anello dà la pagina
/// vuota.
#[utoipa::path(
    get, path = "/api/v1/platform/security/events", tag = "platform",
    params(EventListQuery),
    responses(
        (status = 200, body = ListResponse<SecurityEventView>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn list_events(
    State(state): State<AppState>,
    _platform: V1Platform,
    V1Query(query): V1Query<EventListQuery>,
) -> Result<Json<ListResponse<SecurityEventView>>, ApiError> {
    let page = ListQuery {
        limit: query.limit,
        cursor: query.cursor,
    }
    .to_page_request()?;
    let before = page
        .after
        .as_deref()
        .map(|text| {
            text.parse::<u64>()
                .map_err(|_| ApiError::validation("cursor", "Il cursore non è valido."))
        })
        .transpose()?;
    if let Some(source) = query.source.as_deref()
        && !SOURCES.contains(&source)
    {
        return Err(ApiError::invalid_field(
            "source",
            "Il valore di «source» non è valido: usa «sip», «web», «api» o «provisioning».",
        ));
    }
    if let Some(outcome) = query.outcome.as_deref()
        && !OUTCOMES.contains(&outcome)
    {
        return Err(ApiError::invalid_field(
            "outcome",
            "Il valore di «outcome» non è valido: usa un esito del rilevamento, per esempio «contato».",
        ));
    }
    let ip = query
        .ip
        .as_deref()
        .map(|text| {
            text.trim()
                .parse::<IpAddr>()
                .map(canonical_ip)
                .map_err(|_| ApiError::invalid_field("ip", "L'indirizzo IP non è valido."))
        })
        .transpose()?;
    let limit = page.limit as usize;
    let mut rest = service::events(&state).into_iter().filter(|row| {
        before.is_none_or(|before| row.seq < before)
            && query
                .source
                .as_deref()
                .is_none_or(|source| row.source == source)
            && query
                .outcome
                .as_deref()
                .is_none_or(|outcome| row.outcome.name() == outcome)
            && ip.is_none_or(|ip| canonical_ip(row.ip) == ip)
    });
    let items: Vec<EventRow> = rest.by_ref().take(limit).collect();
    let next_cursor = match (rest.next(), items.last()) {
        (Some(_), Some(last)) => Some(Cursor::encode(&last.seq.to_string())),
        _ => None,
    };
    Ok(Json(ListResponse {
        items: items.into_iter().map(Into::into).collect(),
        next_cursor,
    }))
}

// --- Regole ---

/// Regole e durate del rilevamento.
#[utoipa::path(
    get, path = "/api/v1/platform/security/rules", tag = "platform",
    responses(
        (status = 200, body = RulesView),
        (status = 401, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn get_rules(
    State(state): State<AppState>,
    _platform: V1Platform,
) -> Result<Json<RulesView>, ApiError> {
    Ok(Json(service::settings(&state).await?.into()))
}

/// Cambia le regole e le durate presenti; le assenti restano, una regola si
/// sostituisce intera. Un valore fuori limite è 422 sul campo che lo causa
/// (`<regola>.threshold`, `<regola>.window_min`, `ban_base_s`, …).
#[utoipa::path(
    patch, path = "/api/v1/platform/security/rules", tag = "platform",
    request_body = RulesPatchBody,
    responses(
        (status = 200, body = RulesView),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn patch_rules(
    State(state): State<AppState>,
    platform: V1Platform,
    client: Option<Extension<ClientAddr>>,
    V1Json(body): V1Json<RulesPatchBody>,
) -> Result<Json<RulesView>, ApiError> {
    let ctx = platform.ctx_for_write(client.as_ref().map(|client| &client.0))?;
    let changes = RulesPatch {
        sip_password: body.sip_password,
        sip_scan: body.sip_scan,
        web_login: body.web_login,
        prov_scan: body.prov_scan,
        ban_base_s: body.ban_base_s,
        ban_max_s: body.ban_max_s,
        recidive_s: body.repeat_memory_s,
    };
    if changes == RulesPatch::default() {
        return Err(body_empty());
    }
    let rules = service::patch_settings(&state, &ctx, changes)
        .await
        .map_err(security_error)?;
    Ok(Json(rules.into()))
}

// --- Controllo ---

/// Controlli dell'hardening sullo stato del processo, nell'ordine di oggi;
/// 503 se la configurazione del servizio non è disponibile.
#[utoipa::path(
    get, path = "/api/v1/platform/security/check", tag = "platform",
    responses(
        (status = 200, body = CheckReport),
        (status = 401, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("platform_session" = []))
)]
pub async fn run_check(
    State(state): State<AppState>,
    _platform: V1Platform,
) -> Result<Json<CheckReport>, ApiError> {
    Ok(Json(CheckReport {
        checks: service::check(&state).await?,
    }))
}
