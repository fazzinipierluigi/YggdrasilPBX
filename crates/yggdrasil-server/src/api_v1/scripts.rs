//! Script nella v1 (Fase 5, pezzo 4a, spec
//! `2026-12-17-phase5-muspell-js-design.md` §22): le sette rotte del tenant
//! stanno in [`ROUTES`], montate da [`super::all_routes`]; ogni rotta ha la
//! guardia [`super::v1_permission`], la sua `PermissionDeclaration` (con
//! `declare!`) e il suo `#[utoipa::path]` in [`Doc`]. Gli handler sono
//! sottili sopra [`crate::services::scripts`]; `Vault: Scrittura` (per le
//! credenziali, Ruling P8) lo legge l'handler dai permessi del chiamante.
//!
//! Nessuna rotta esegue uno script: la sola via è il passo `script`;
//! `check` compila senza eseguire.
//!
//! Pezzo 5 (spec `2026-12-19-phase5-python-design.md` §22): `language`
//! `javascript` | `python` nell'OpenAPI come enum ([`ScriptLanguageBody`]);
//! un altro valore è 422 `field: "language"`, `PATCH` con `language` è 422
//! col messaggio dedicato (nel servizio).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{Cursor, ListQuery, ListResponse};
use super::{ApiError, V1Route, v1_permission};
use crate::services::actor::Actor;
use crate::services::scripts::{
    self as service, ExecGrantView, Language, SandboxView, ScriptDetail, ScriptLimitsView,
    ScriptPatchInput, ScriptSummary,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use utoipa::{IntoParams, Modify, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_heimdall::limits::PYTHON_VERSION;
use yggdrasil_wire::scripts::{CredentialGrant, NetworkGrant};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/scripts",
        handler: || get(list).route_layer(v1_permission(Module::Scripts, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/scripts",
        handler: || post(create).route_layer(v1_permission(Module::Scripts, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/scripts/{id}",
        handler: || get(get_one).route_layer(v1_permission(Module::Scripts, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/scripts/{id}",
        handler: || patch(update).route_layer(v1_permission(Module::Scripts, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/scripts/{id}",
        handler: || {
            delete(delete_one).route_layer(v1_permission(Module::Scripts, Level::Scrittura))
        },
    },
    V1Route {
        method: "POST",
        path: "/api/v1/scripts/check",
        handler: || post(check).route_layer(v1_permission(Module::Scripts, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/scripts/sandbox",
        handler: || get(sandbox).route_layer(v1_permission(Module::Scripts, Level::Elenco)),
    },
];

declare!(
    Scripts,
    Elenco,
    "api_v1.scripts.list",
    "GET /api/v1/scripts"
);
declare!(
    Scripts,
    Scrittura,
    "api_v1.scripts.create",
    "POST /api/v1/scripts"
);
declare!(
    Scripts,
    Lettura,
    "api_v1.scripts.read",
    "GET /api/v1/scripts/{id}"
);
declare!(
    Scripts,
    Scrittura,
    "api_v1.scripts.update",
    "PATCH /api/v1/scripts/{id}"
);
declare!(
    Scripts,
    Scrittura,
    "api_v1.scripts.delete",
    "DELETE /api/v1/scripts/{id}"
);
declare!(
    Scripts,
    Scrittura,
    "api_v1.scripts.check",
    "POST /api/v1/scripts/check"
);
declare!(
    Scripts,
    Elenco,
    "api_v1.scripts.sandbox",
    "GET /api/v1/scripts/sandbox"
);

/// Descrizione del modello, sul tag `scripts`.
const MODEL: &str = "Uno script è codice JavaScript o Python del tenant eseguito dai passi \
`script` di \
attuatori e instradamenti dinamici (schema `ScriptStep` nel tag `actuators`). Nessuna rotta lo \
esegue: la sola via è il passo; `POST /api/v1/scripts/check` compila senza eseguire.\n\n\
**Isolamento**: ogni passo avvia un processo `muspell` a sé, con Landlock (nessun file \
leggibile né scrivibile), seccomp (nessun socket, processo o file nuovo: una chiamata vietata \
uccide il processo), `no_new_privs`, limiti di memoria (64 MiB; pila 512 KiB per JavaScript) e di \
tempo. Il processo non ha rete: ogni richiesta passa dal server. Al più 32 processi sulla \
piattaforma e 8 per tenant; oltre, il passo attende un posto dentro il proprio tempo.\n\n\
**Senza un kernel adatto** (Landlock fra gli LSM attivi, kernel ≥ 5.13, e seccomp) gli \
script non girano: ogni passo `script` fallisce con `sandbox`, `GET /api/v1/scripts/sandbox` \
dice perché, la verifica della sintassi risponde 503 `sandbox_unavailable` e un salvataggio \
riesce senza verifica (`problems: [\"sandbox_unavailable\"]`). Nessuna opzione esegue gli \
script senza isolamento.\n\n\
**Libreria**: lo script definisce una funzione globale `main(vars)`; `vars` è un oggetto \
congelato con le variabili della sequenza (`vars[\"caller.number\"]`, valori testo). Il ritorno \
è `undefined`/`null` oppure `{ vars, destination }`: `vars` con le sole chiavi degli `outputs` \
del passo (al più 4 KiB per valore), `destination` una delle chiavi delle `destinations` del \
passo. Oggetti globali: `log.info(text)` e `log.warn(text)` (50 righe da 500 caratteri nel \
registro); `http.request({ method, url, headers, body, credential, timeout_ms })`, sincrona, \
con risposta `{ status, headers, body, json() }` per ogni stato, al più 10 richieste per corsa, \
corpo 16 KiB, risposta 256 KiB; gli errori sono eccezioni `HttpError` con `code` \
(`not_granted`, `invalid_request`, `limit`, `timeout`, `network`, `blocked`, `insecure`, \
`tls`, `too_large`, `secret_unavailable`). `exec.run(nome, args, { stdin })` lancia un \
programma già approvato dalla piattaforma (permesso `exec`). Niente `fetch`, \
`require`, `process`, `console`: un `console.log` è un `ReferenceError` (usa `log.info`).\n\n\
**Linguaggio**: `language` è `javascript` (predefinito) o `python`; un altro valore è 422 \
`field: \"language\"`. Si sceglie alla creazione e non si cambia: `PATCH` con `language` è 422 \
«Il linguaggio di uno script non si cambia: crea un nuovo script». La verifica della sintassi \
(`POST /api/v1/scripts/check` con `language`) usa il linguaggio dello script.\n\n\
**Python**: Python {python_version}, un processo isolato per passo, con la stessa \
libreria: lo script definisce `def main(vars):` (anche `async def`, eseguita fino alla fine \
senza ciclo di eventi); `vars` è un dizionario di sola lettura; il ritorno è `None` oppure un \
`dict` con `\"vars\"` e `\"destination\"` (valori convertiti in testo: `bool` → \
`true`/`false`, `None` → vuoto, numeri in decimale, `dict`/`list` in JSON compatto). \
Nei globali: `log.info(text)`, `log.warn(text)`, `http.request(url, *, method=\"GET\", \
headers=None, body=None, credential=None, timeout_ms=None)` con risposta `status`, `headers`, \
`body`, `json()`, `exec.run(name, args, *, stdin=\"\")`, e le eccezioni `HttpError` ed \
`ExecError` con `.code` (gli stessi codici di JavaScript). `exec` copre il builtin di Python. \
Moduli ammessi agli `import`: `json`, `re`, `datetime`, `time`, `math`, `base64`, `binascii`, \
`hashlib`, `string`, `struct`, `collections`, `functools`, `itertools`, `operator`; ogni \
altro `import` lancia `ImportError` «modulo non ammesso negli script: <nome>» quando lo \
script gira, non alla verifica (che compila soltanto). Niente `print`, `open`, `input` (usa \
`log.info`), niente estensioni C né `pip`, niente file, rete diretta, thread, processi, \
`time.sleep`; l'ora è in UTC (le variabili `now.*` danno quella del tenant). Memoria 64 MiB \
(oltre: errore `memory`), ricorsione fino a 1000 livelli, tempo quello del passo. L'elenco \
dei moduli è in `GET /api/v1/scripts/sandbox` (`limits.python_modules`, \
`limits.python_version`).\n\n\
**Permessi** (nessuno per default): `network` (al più 10) con `host` (nome DNS in minuscolo \
senza punto finale, o IP non in una classe vietata; niente caratteri jolly), `scheme` \
(`https`, `http` solo verso le reti interne aperte al tenant) e `port`, a corrispondenza esatta; \
`credentials` (al più 10) con `name`, `secret_id` del portafoglio, `mode` (`bearer`, `basic`, \
`header` con `header_name`, `query` con `param`) e `hosts` (1-10, ognuno fra quelli di \
`network`): il valore entra solo nelle richieste verso quegli host e lo script non lo legge mai \
(`mode: read` è 422). Ogni eco del valore nelle risposte è mascherata. `exec` (al più 4 \
richieste: `name`, `path` sotto una cartella dei programmi, `args` come regole `literal` o \
`pattern`, `read_paths`, `reason`) non dà nulla finché la piattaforma non approva: nel \
dettaglio ogni richiesta ha `status` (`pending`, `approved`, `refused`, `revoked`) e la `note` \
della piattaforma; un codice o una richiesta cambiati chiedono una nuova approvazione. \
`pbx_api` e `fs` sono 422.\n\n\
**Chi cambia cosa**: `Scripts: Scrittura` per nome, descrizione, codice e `network`. Cambiare \
`credentials` (o togliere un host citato da una credenziale) richiede anche `Vault: Scrittura` \
(403 senza); cambiare il solo codice no.\n\n\
**Salvataggio**: codice da 1 B a 64 KiB, UTF-8, senza NUL; al più 200 script per tenant (409 \
`limit_reached`); nome unico (409 `conflict`). La sintassi si verifica con `muspell check` \
(2 secondi): un errore è 422 `field: \"code\"` con «riga R, colonna C». Con i processi tutti \
occupati per 2 secondi lo script si salva con `problems: [\"not_checked\"]`. La revisione sale a \
ogni modifica del codice; l'audit registra «codice, revisione N», mai il contenuto. Uno script \
usato da un passo non si cancella (409 `in_use` con `users`).";

/// Segnaposto della versione di Python nella descrizione del tag.
const PYTHON_VERSION_MARK: &str = "{python_version}";

/// Mette [`PYTHON_VERSION`] nella descrizione del tag `scripts` (un
/// attributo di `utoipa` non accetta una `const` composta).
struct PythonVersion;

impl Modify for PythonVersion {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        for tag in openapi.tags.iter_mut().flatten() {
            if let Some(description) = tag.description.as_mut() {
                *description = description.replace(PYTHON_VERSION_MARK, PYTHON_VERSION);
            }
        }
    }
}

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    tags((name = "scripts", description = MODEL)),
    modifiers(&PythonVersion),
    paths(list, create, get_one, update, delete_one, check, sandbox),
    components(schemas(
        ScriptBody,
        ScriptDetailBody,
        NewScriptBody,
        ScriptPatchBody,
        ScriptCheckBody,
        CheckOkBody,
        SandboxBody,
        NetworkGrantBody,
        CredentialGrantBody,
        ExecGrantBody,
        ScriptLanguageBody,
    ))
)]
pub struct Doc;

// --- Risorse e corpi ---

/// Linguaggio di uno script: si sceglie alla creazione e non si cambia.
#[derive(ToSchema)]
#[schema(rename_all = "snake_case")]
#[allow(dead_code)]
pub enum ScriptLanguageBody {
    Javascript,
    Python,
}

/// Una riga dell'elenco: senza codice.
#[derive(Serialize, ToSchema)]
pub struct ScriptBody {
    pub id: String,
    pub name: String,
    pub description: String,
    #[schema(value_type = ScriptLanguageBody)]
    pub language: Language,
    pub revision: u32,
    pub network_count: u32,
    pub credential_count: u32,
    pub exec_count: u32,
    /// Lo stato peggiore fra le richieste `exec` (pezzo 4b), se ce ne sono.
    pub exec_status: Option<String>,
    /// Attuatori e instradamenti che lo usano.
    pub used_by_count: u32,
    /// RFC 3339.
    pub updated_at: Option<String>,
}

fn rfc3339(date: Option<yggdrasil_wire::Timestamp>) -> Option<String> {
    date.and_then(yggdrasil_wire::Timestamp::to_rfc3339)
}

impl From<ScriptSummary> for ScriptBody {
    fn from(summary: ScriptSummary) -> Self {
        Self {
            id: summary.id,
            name: summary.name,
            description: summary.description,
            language: summary.language,
            revision: summary.revision,
            network_count: summary.network_count,
            credential_count: summary.credential_count,
            exec_count: summary.exec_count,
            exec_status: summary
                .exec_status
                .and_then(|status| serde_json::to_value(status).ok())
                .and_then(|value| value.as_str().map(str::to_string)),
            used_by_count: summary.used_by_count,
            updated_at: rfc3339(summary.updated_at),
        }
    }
}

/// Permesso di rete: corrispondenza esatta di schema, host e porta.
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct NetworkGrantBody {
    /// Nome DNS in minuscolo senza punto finale, o IP letterale.
    pub host: String,
    /// `https` o `http`.
    pub scheme: String,
    /// Assente: 443 per `https`, 80 per `http`.
    pub port: Option<u16>,
}

/// Permesso di credenziale: il valore del segreto si inserisce solo nelle
/// richieste verso `hosts`.
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct CredentialGrantBody {
    /// Nome con cui lo script la cita (`credential` di `http.request`).
    pub name: String,
    /// Id di una credenziale del portafoglio.
    pub secret_id: String,
    /// `bearer`, `basic`, `header` o `query`.
    pub mode: String,
    /// Solo con `mode: header`.
    pub header_name: Option<String>,
    /// Solo con `mode: query`.
    pub param: Option<String>,
    /// 1-10 host, ognuno presente in `network`.
    pub hosts: Vec<String>,
}

/// Richiesta di lanciare un programma: pezzo 4b (oggi 422).
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct ExecGrantBody {
    pub name: String,
    pub path: String,
    #[schema(value_type = Vec<Object>)]
    pub args: Vec<Value>,
    pub read_paths: Vec<String>,
    pub reason: String,
    /// Solo nel dettaglio: `pending`, `approved`, `refused`, `revoked`.
    pub status: Option<String>,
    pub note: Option<String>,
}

/// Uno script per intero.
#[derive(Serialize, ToSchema)]
pub struct ScriptDetailBody {
    pub id: String,
    pub name: String,
    pub description: String,
    #[schema(value_type = ScriptLanguageBody)]
    pub language: Language,
    pub code: String,
    /// SHA-256 esadecimale dei byte esatti di `code`.
    pub code_sha256: String,
    /// +1 a ogni modifica del codice.
    pub revision: u32,
    #[schema(value_type = Vec<NetworkGrantBody>)]
    pub network: Vec<NetworkGrant>,
    #[schema(value_type = Vec<CredentialGrantBody>)]
    pub credentials: Vec<CredentialGrant>,
    #[schema(value_type = Vec<ExecGrantBody>)]
    pub exec: Vec<ExecGrantView>,
    /// `actuator <numero> <nome>`, `dynamic_route <nome>`.
    pub used_by: Vec<String>,
    /// `sandbox_unavailable`, `not_checked`, `secret_missing:<nome>`,
    /// `host_without_network:<nome>`.
    pub problems: Vec<String>,
    /// RFC 3339.
    pub created_at: Option<String>,
    /// RFC 3339.
    pub updated_at: Option<String>,
    pub updated_by: Option<String>,
}

impl From<ScriptDetail> for ScriptDetailBody {
    fn from(detail: ScriptDetail) -> Self {
        Self {
            id: detail.id,
            name: detail.name,
            description: detail.description,
            language: detail.language,
            code: detail.code,
            code_sha256: detail.code_sha256,
            revision: detail.revision,
            network: detail.network,
            credentials: detail.credentials,
            exec: detail.exec,
            used_by: detail.used_by,
            problems: detail.problems,
            created_at: rfc3339(detail.created_at),
            updated_at: rfc3339(detail.updated_at),
            updated_by: detail.updated_by,
        }
    }
}

/// Corpo della creazione. `pbx_api`, `fs` e `mode: read` sono 422 con un
/// messaggio dedicato.
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct NewScriptBody {
    /// 1-64 caratteri fra lettere ASCII, cifre e `_`, unico nel tenant.
    pub name: String,
    /// Al più 500 caratteri.
    pub description: Option<String>,
    /// `javascript` (predefinito) o `python`; non si cambia dopo.
    pub language: Option<ScriptLanguageBody>,
    /// 1 B - 64 KiB, senza NUL.
    pub code: String,
    pub network: Option<Vec<NetworkGrantBody>>,
    /// Richiede anche `Vault: Scrittura`.
    pub credentials: Option<Vec<CredentialGrantBody>>,
    /// Vuota (pezzo 4b).
    pub exec: Option<Vec<ExecGrantBody>>,
}

/// Corpo della modifica: almeno un campo; le liste sono intere. Senza
/// `language`: il linguaggio non si cambia (422 col messaggio dedicato).
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct ScriptPatchBody {
    pub name: Option<String>,
    pub description: Option<String>,
    pub code: Option<String>,
    pub network: Option<Vec<NetworkGrantBody>>,
    /// Cambiarle richiede anche `Vault: Scrittura`.
    pub credentials: Option<Vec<CredentialGrantBody>>,
    pub exec: Option<Vec<ExecGrantBody>>,
}

/// Corpo della verifica della sintassi.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ScriptCheckBody {
    /// `javascript` (predefinito) o `python`.
    #[serde(default)]
    #[schema(value_type = Option<ScriptLanguageBody>)]
    pub language: Language,
    pub code: String,
}

/// Esito di una verifica riuscita.
#[derive(Serialize, ToSchema)]
pub struct CheckOkBody {
    pub ok: bool,
}

/// Stato dell'isolamento e limiti degli script.
#[derive(Serialize, ToSchema)]
pub struct SandboxBody {
    /// Vero solo dopo una sonda riuscita (Landlock, seccomp, `no_new_privs`).
    pub available: bool,
    pub landlock_abi: Option<u8>,
    /// Perché gli script non possono girare.
    pub reason: Option<String>,
    /// RFC 3339: fine dell'ultima sonda.
    pub checked_at: Option<String>,
    /// Limiti degli script (§18 della spec).
    #[schema(value_type = Object)]
    pub limits: ScriptLimitsView,
}

impl From<SandboxView> for SandboxBody {
    fn from(view: SandboxView) -> Self {
        Self {
            available: view.available,
            landlock_abi: view.landlock_abi,
            reason: view.reason,
            checked_at: rfc3339(view.checked_at),
            limits: view.limits,
        }
    }
}

/// Parametri dell'elenco.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ScriptListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// Testo contenuto nel nome o nella descrizione, maiuscole ignorate.
    pub q: Option<String>,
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

const NOT_FOUND: &str = "Lo script non esiste.";

// --- Handler ---

/// Script del tenant, per nome, a cursore. Senza codice.
#[utoipa::path(
    get, path = "/api/v1/scripts", tag = "scripts",
    params(ScriptListQuery),
    responses(
        (status = 200, body = ListResponse<ScriptBody>),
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
    V1Query(query): V1Query<ScriptListQuery>,
) -> Result<Json<ListResponse<ScriptBody>>, ApiError> {
    let page = ListQuery::page(query.limit, query.cursor)?;
    let page = service::list(&state, &session.ctx, page, query.q).await?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(ScriptBody::from).collect(),
        next_cursor: page.next_after.as_deref().map(Cursor::encode),
    }))
}

/// Crea uno script: 201 con il dettaglio e `Location`. Il codice si
/// verifica prima del salvataggio (senza eseguirlo).
#[utoipa::path(
    post, path = "/api/v1/scripts", tag = "scripts",
    request_body = NewScriptBody,
    responses(
        (status = 201, body = ScriptDetailBody,
            headers(("Location" = String, description = "Percorso dello script"))),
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
    V1Json(body): V1Json<Value>,
) -> Result<Response, ApiError> {
    let input = service::parse_input(body)?;
    let may_use_secrets = session.caller.permits(Module::Vault, Level::Scrittura);
    let detail = service::create(
        &state,
        &session.ctx,
        &actor_of(&session),
        input,
        may_use_secrets,
    )
    .await?;
    let location = format!("/api/v1/scripts/{}", detail.id);
    let mut response = (StatusCode::CREATED, Json(ScriptDetailBody::from(detail))).into_response();
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    Ok(response)
}

/// Dettaglio di uno script: codice, permessi, `used_by` e `problems`.
#[utoipa::path(
    get, path = "/api/v1/scripts/{id}", tag = "scripts",
    params(("id" = String, Path, description = "Id dello script")),
    responses(
        (status = 200, body = ScriptDetailBody),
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
) -> Result<Json<ScriptDetailBody>, ApiError> {
    let detail = service::get(&state, &session.ctx, &id)
        .await
        .map_err(|error| ApiError::or_not_found(error, NOT_FOUND))?;
    Ok(Json(detail.into()))
}

/// Modifica lo script: solo i campi presenti; le liste sono intere.
#[utoipa::path(
    patch, path = "/api/v1/scripts/{id}", tag = "scripts",
    params(("id" = String, Path, description = "Id dello script")),
    request_body = ScriptPatchBody,
    responses(
        (status = 200, body = ScriptDetailBody),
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
    V1Json(body): V1Json<Value>,
) -> Result<Json<ScriptDetailBody>, ApiError> {
    let patch = service::parse_patch(body)?;
    if patch == ScriptPatchInput::default() {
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

/// Cancella lo script; 409 `in_use` con i passi che lo usano.
#[utoipa::path(
    delete, path = "/api/v1/scripts/{id}", tag = "scripts",
    params(("id" = String, Path, description = "Id dello script")),
    responses(
        (status = 204, description = "Script cancellato"),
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

/// Verifica la sintassi di un codice non salvato: compila senza eseguire.
/// 422 su `code` con «riga R, colonna C»; 503 `sandbox_unavailable` senza
/// isolamento.
#[utoipa::path(
    post, path = "/api/v1/scripts/check", tag = "scripts",
    request_body = ScriptCheckBody,
    responses(
        (status = 200, body = CheckOkBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 413, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn check(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<ScriptCheckBody>,
) -> Result<Json<CheckOkBody>, ApiError> {
    service::check(&state, &session.ctx, body.language, &body.code).await?;
    Ok(Json(CheckOkBody { ok: true }))
}

/// Stato dell'isolamento (esito dell'ultima sonda) e limiti degli script.
#[utoipa::path(
    get, path = "/api/v1/scripts/sandbox", tag = "scripts",
    responses(
        (status = 200, body = SandboxBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn sandbox(State(state): State<AppState>, _session: V1Tenant) -> Json<SandboxBody> {
    Json(service::sandbox(&state).into())
}
