//! Token personali del tenant nella v1 (Fase 4, pezzo 10, spec §12): le tre
//! rotte dell'amministratore stanno in [`ROUTES`], montate da
//! [`super::all_routes`]; il `Doc` è unito da [`super::openapi`]. Qui stanno
//! anche i corpi condivisi con [`super::me_tokens`]. Gli handler sono sottili
//! sopra [`crate::services::personal_tokens`].
//!
//! Le letture usano [`V1Tenant`] (un Bearer arriva comunque alla guardia, che
//! chiede `Users`, mai concesso né alle applicazioni né ai token personali:
//! 403); la revoca usa [`V1User`]. Il valore di un token esce solo dal `201`
//! della creazione ([`PersonalTokenCreated`]): mai da queste rotte.

use super::error::ErrorBody;
use super::extract::{V1Query, V1Tenant, V1User};
use super::me::name_of;
use super::page::{Cursor, ListQuery, ListResponse};
use super::users::{rfc3339, tenant_actor};
use super::{ApiError, V1Route, v1_permission};
use crate::services::page::{Page, PageRequest};
use crate::services::personal_tokens::{
    self as service, CreatedPersonalToken, PersonalTokenDetail, PersonalTokenView,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{GrantEntry, Level, Module};

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/personal-tokens",
        handler: || get(list).route_layer(v1_permission(Module::Users, Level::Elenco)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/personal-tokens/{id}",
        handler: || get(get_one).route_layer(v1_permission(Module::Users, Level::Lettura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/personal-tokens/{id}",
        handler: || delete(revoke).route_layer(v1_permission(Module::Users, Level::Scrittura)),
    },
];

declare!(
    Elenco,
    "api_v1.personal_tokens.list",
    "GET /api/v1/personal-tokens"
);
declare!(
    Lettura,
    "api_v1.personal_tokens.read",
    "GET /api/v1/personal-tokens/{id}"
);
declare!(
    Scrittura,
    "api_v1.personal_tokens.revoke",
    "DELETE /api/v1/personal-tokens/{id}"
);

/// Descrizione del modello, sul tag `personal-tokens`.
const MODEL: &str = "Un token personale (`yggp_<tenant>_<id>_<segreto>`) permette a un utente di \
usare l'API con i propri permessi senza la password; quello delle applicazioni (`yggt_…`) ha \
permessi propri e non è di nessuno. Un utente con `PersonalTokens: Scrittura` (da un suo ruolo, mai \
dal breakglass) crea i propri token con `POST /api/v1/me/tokens`: la scadenza è obbligatoria (al \
più 366 giorni), i permessi sono «tutti i miei» (`grants: null`) o una lista di moduli e livelli, \
`me_access` apre i dati personali (`/api/v1/me`, contatti, scelte). Il livello effettivo di un \
token è `min(voce, livello proprio dell'utente adesso)`: se i ruoli dell'utente cambiano, il \
token segue. `Users`, `Applications` e `PersonalTokens` non si concedono mai a un token personale, \
e la gestione dei token e della password richiede sempre la sessione (403 `session_required` con \
un token). Il valore del token si vede solo nella risposta di creazione. Disattivare l'utente \
sospende i suoi token (`usable: false`, `user_disabled`); reimpostare la sua password li revoca \
tutti; cancellarlo li cancella; cambiare la propria password li lascia com'erano. Le chiamate e \
la presenza di un token personale valgono solo per il proprio interno (`extension_required` senza \
interno legato). Il modulo `WebCti` (solo `Scrittura` ha effetto) basta a un token \
personale per le sole rotte delle chiamate e il `PATCH` della presenza, e solo sul proprio \
interno, anche senza `CallControl` o `Presence`. L'amministratore con `Users: Elenco` vede i token del tenant, con `Users: \
Lettura` il dettaglio, con `Users: Scrittura` propria li revoca se i livelli dell'utente \
proprietario sono entro i suoi; non crea token per altri e non vede mai un valore.";

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    tags((name = "personal-tokens", description = MODEL)),
    paths(list, get_one, revoke),
    components(schemas(
        PersonalTokenBody,
        PersonalTokenDetailBody,
        PersonalTokenCreated,
        NewPersonalTokenBody,
        PersonalGrantBody,
        PersonalTokenUserBody,
    ))
)]
pub struct Doc;

// --- Risorse e corpi ---

/// Proprietario del token.
#[derive(Debug, Serialize, ToSchema)]
pub struct PersonalTokenUserBody {
    pub id: String,
    pub username: String,
    pub display_name: String,
}

/// Voce di permesso di un token: modulo e livello come stringhe (nomi di
/// `GET /api/v1/permissions/modules`).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PersonalGrantBody {
    /// Nome del modulo (`Cdr`, `Contacts`, ...).
    pub module: String,
    /// `Nessuno`, `Elenco`, `Lettura` o `Scrittura`.
    pub level: String,
}

impl From<GrantEntry> for PersonalGrantBody {
    fn from(entry: GrantEntry) -> Self {
        Self {
            module: name_of(&entry.module),
            level: name_of(&entry.level),
        }
    }
}

/// Token come lo vede l'API: mai il valore né l'hash.
#[derive(Debug, Serialize, ToSchema)]
pub struct PersonalTokenBody {
    pub id: String,
    pub label: Option<String>,
    /// Parte pubblica del token, `yggp_<tenant>_<id>`.
    pub prefix: String,
    pub user: PersonalTokenUserBody,
    /// `null`: tutti i permessi dell'utente; altrimenti le voci sopra
    /// `Nessuno`, nell'ordine dei moduli.
    pub grants: Option<Vec<PersonalGrantBody>>,
    /// Il token apre i dati personali dell'utente.
    pub me_access: bool,
    /// RFC 3339.
    pub created_at: String,
    pub expires_at: String,
    pub last_used_at: Option<String>,
    pub revoked_at: Option<String>,
    /// Chi l'ha revocato, come nome d'attore: l'id dell'utente o
    /// `piattaforma:<id>` (reimpostazione della password dalla piattaforma).
    pub revoked_by: Option<String>,
    /// `active`, `expired` o `revoked`.
    #[schema(value_type = String)]
    pub status: crate::services::applications::TokenStatus,
}

impl From<PersonalTokenView> for PersonalTokenBody {
    fn from(view: PersonalTokenView) -> Self {
        Self {
            id: view.id,
            label: view.label,
            prefix: view.prefix,
            user: PersonalTokenUserBody {
                id: view.user.id,
                username: view.user.username,
                display_name: view.user.display_name,
            },
            grants: view
                .grants
                .map(|grants| grants.into_iter().map(PersonalGrantBody::from).collect()),
            me_access: view.me_access,
            created_at: rfc3339(view.created_at),
            expires_at: rfc3339(view.expires_at),
            last_used_at: view.last_used_at.map(rfc3339),
            revoked_at: view.revoked_at.map(rfc3339),
            revoked_by: view.revoked_by,
            status: view.status,
        }
    }
}

/// Dettaglio: il token più se funzionerebbe adesso e i livelli effettivi.
#[derive(Debug, Serialize, ToSchema)]
pub struct PersonalTokenDetailBody {
    #[serde(flatten)]
    pub token: PersonalTokenBody,
    /// Il token funzionerebbe adesso.
    pub usable: bool,
    /// `expired`, `revoked`, `user_disabled`, `not_allowed`,
    /// `password_change_required` o `null`.
    pub unusable_reason: Option<String>,
    /// Livello effettivo di ogni modulo adesso (come in
    /// `GET /api/v1/credential`).
    pub permissions: BTreeMap<String, String>,
}

impl From<PersonalTokenDetail> for PersonalTokenDetailBody {
    fn from(detail: PersonalTokenDetail) -> Self {
        Self {
            token: detail.token.into(),
            usable: detail.usable,
            unusable_reason: detail
                .unusable_reason
                .map(|reason| reason.as_str().to_string()),
            permissions: detail
                .permissions
                .into_iter()
                .map(|(module, level)| (name_of(&module), name_of(&level)))
                .collect(),
        }
    }
}

/// Token appena creato: la risorsa più `value`, il token intero, presente
/// solo in questa risposta.
#[derive(Serialize, ToSchema)]
pub struct PersonalTokenCreated {
    #[serde(flatten)]
    pub token: PersonalTokenBody,
    /// Il token da usare come `Authorization: Bearer`: non sarà più
    /// visibile.
    pub value: String,
}

/// Senza il valore.
impl std::fmt::Debug for PersonalTokenCreated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersonalTokenCreated")
            .field("token", &self.token)
            .field("value", &"<omesso>")
            .finish()
    }
}

impl From<CreatedPersonalToken> for PersonalTokenCreated {
    fn from(created: CreatedPersonalToken) -> Self {
        Self {
            token: created.token.into(),
            value: created.value,
        }
    }
}

/// Corpo della creazione di un token personale.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewPersonalTokenBody {
    /// 1-60 caratteri dopo il `trim`; facoltativa.
    pub label: Option<String>,
    /// RFC 3339, nel futuro e al più 366 giorni da adesso.
    pub expires_at: String,
    /// Assente o `null`: tutti i permessi dell'utente; altrimenti le voci
    /// del token (moduli concedibili, livelli entro i propri).
    pub grants: Option<Vec<PersonalGrantBody>>,
    /// Apre i dati personali (`/api/v1/me`, contatti, scelte); predefinito
    /// `true`.
    pub me_access: Option<bool>,
}

/// Parametri dell'elenco dei token del tenant.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PersonalTokenListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// Solo i token di questo utente (un id sconosciuto dà un elenco vuoto).
    pub user_id: Option<String>,
    /// `active`, `expired` o `revoked`.
    pub status: Option<String>,
}

/// Pagina di token: il cursore è la chiave dell'ultima voce.
pub(super) fn list_response(page: Page<PersonalTokenView>) -> ListResponse<PersonalTokenBody> {
    ListResponse {
        items: page
            .items
            .into_iter()
            .map(PersonalTokenBody::from)
            .collect(),
        next_cursor: page.next_after.as_deref().map(Cursor::encode),
    }
}

/// Richiesta di pagina da `limit` e `cursor` (1-200, 400 sul cursore).
pub(super) fn page_of(limit: Option<u32>, cursor: Option<String>) -> Result<PageRequest, ApiError> {
    ListQuery { limit, cursor }.to_page_request()
}

// --- Rotte ---

/// Token personali del tenant, dal più recente.
#[utoipa::path(
    get, path = "/api/v1/personal-tokens", tag = "personal-tokens",
    params(PersonalTokenListQuery),
    responses(
        (status = 200, body = ListResponse<PersonalTokenBody>),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn list(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Query(query): V1Query<PersonalTokenListQuery>,
) -> Result<Json<ListResponse<PersonalTokenBody>>, ApiError> {
    let page = page_of(query.limit, query.cursor)?;
    let page =
        service::list_tenant(&state, &session.ctx, query.user_id, query.status, page).await?;
    Ok(Json(list_response(page)))
}

/// Dettaglio di un token: se funzionerebbe adesso e i permessi effettivi.
#[utoipa::path(
    get, path = "/api/v1/personal-tokens/{id}", tag = "personal-tokens",
    params(("id" = String, Path, description = "Id del token")),
    responses(
        (status = 200, body = PersonalTokenDetailBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn get_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
) -> Result<Json<PersonalTokenDetailBody>, ApiError> {
    let detail = service::get_any(&state, &session.ctx, &id).await?;
    Ok(Json(detail.into()))
}

/// Revoca un token di un utente con livelli entro i propri; un token già
/// revocato resta com'è.
#[utoipa::path(
    delete, path = "/api/v1/personal-tokens/{id}", tag = "personal-tokens",
    params(("id" = String, Path, description = "Id del token")),
    responses(
        (status = 204, description = "Revocato"),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 429, body = ErrorBody),
    ),
    security(("session" = []))
)]
pub async fn revoke(
    State(state): State<AppState>,
    session: V1User,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::revoke_as_admin(&state, &session.ctx, &tenant_actor(&session), &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
