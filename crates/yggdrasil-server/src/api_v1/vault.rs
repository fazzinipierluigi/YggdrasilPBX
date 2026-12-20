//! Portafoglio credenziali nella v1 (Fase 5, pezzo 1, spec §11): le sei rotte
//! del tenant stanno in [`ROUTES`], montate da [`super::all_routes`]; il `Doc`
//! è unito da [`super::openapi`]. Gli handler sono sottili sopra
//! [`crate::services::vault`], che non controlla il modulo `Vault`: lo fanno
//! le guardie di rotta.
//!
//! Il valore di un segreto entra solo da [`NewVaultSecretBody`] e
//! [`VaultSecretValueBody`] (`writeOnly`, `Debug` a mano che lo nasconde) e
//! non esce mai: le risposte portano `value_set`, `value_hint` e
//! `value_updated_at`. `Vault` si concede anche ad applicazioni e token
//! personali, quindi si usa [`V1Tenant`] e l'attore dell'audit è quello del
//! chiamante (`applicazione:<id>`, `personale:<utente>:<token>`).

use super::error::ErrorBody;
use super::extract::{V1Json, V1Query, V1Tenant};
use super::page::{Cursor, ListQuery, ListResponse};
use super::users::{double_option, rfc3339};
use super::{ApiError, V1Route, v1_permission};
use crate::services::actor::Actor;
use crate::services::vault::{
    self as service, NewVaultSecret, VaultSecretDetail, VaultSecretPatch, VaultSecretView,
};
use crate::tenant::AppState;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::{IntoParams, OpenApi, ToSchema};
use yggdrasil_acl::{Level, Module};
use yggdrasil_vault::{Reference, SecretKind};
use zeroize::Zeroizing;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[
    V1Route {
        method: "GET",
        path: "/api/v1/vault/secrets",
        handler: || get(list).route_layer(v1_permission(Module::Vault, Level::Elenco)),
    },
    V1Route {
        method: "POST",
        path: "/api/v1/vault/secrets",
        handler: || post(create).route_layer(v1_permission(Module::Vault, Level::Scrittura)),
    },
    V1Route {
        method: "GET",
        path: "/api/v1/vault/secrets/{id}",
        handler: || get(get_one).route_layer(v1_permission(Module::Vault, Level::Lettura)),
    },
    V1Route {
        method: "PATCH",
        path: "/api/v1/vault/secrets/{id}",
        handler: || patch(update).route_layer(v1_permission(Module::Vault, Level::Scrittura)),
    },
    V1Route {
        method: "PUT",
        path: "/api/v1/vault/secrets/{id}/value",
        handler: || put(set_value).route_layer(v1_permission(Module::Vault, Level::Scrittura)),
    },
    V1Route {
        method: "DELETE",
        path: "/api/v1/vault/secrets/{id}",
        handler: || delete(delete_one).route_layer(v1_permission(Module::Vault, Level::Scrittura)),
    },
];

declare!(
    Vault,
    Elenco,
    "api_v1.vault.secrets.list",
    "GET /api/v1/vault/secrets"
);
declare!(
    Vault,
    Scrittura,
    "api_v1.vault.secrets.create",
    "POST /api/v1/vault/secrets"
);
declare!(
    Vault,
    Lettura,
    "api_v1.vault.secrets.read",
    "GET /api/v1/vault/secrets/{id}"
);
declare!(
    Vault,
    Scrittura,
    "api_v1.vault.secrets.update",
    "PATCH /api/v1/vault/secrets/{id}"
);
declare!(
    Vault,
    Scrittura,
    "api_v1.vault.secrets.value",
    "PUT /api/v1/vault/secrets/{id}/value"
);
declare!(
    Vault,
    Scrittura,
    "api_v1.vault.secrets.delete",
    "DELETE /api/v1/vault/secrets/{id}"
);

/// Descrizione del modello, sul tag `vault`.
const MODEL: &str = "Il portafoglio custodisce le credenziali che attuatori, instradamenti \
dinamici e script usano senza riportarle nelle loro impostazioni. Ogni segreto ha un nome unico \
nel tenant (maiuscole ignorate), un tipo non modificabile dopo la creazione (`token`, `basic` con \
`username` visibile e password come valore, `database` con l'URI di connessione) e un valore di \
1-8192 byte. Il valore entra solo nella creazione (`value`) e nella sostituzione \
(`PUT …/value`) e **non esce mai**: nessuna risposta lo riporta. Le risposte dicono `value_set`, \
`value_updated_at` e un `value_hint` (gli ultimi 4 caratteri se il valore ne ha almeno 16, \
altrimenti vuoto; per `database` solo schema e primo host, come `postgres://…@db.example`, mai \
utente, password, porta, database né opzioni). Il valore è cifrato a riposo con XChaCha20-Poly1305, con una chiave per tenant \
derivata dalla chiave maestra del server, che sta nel file `vault/master.key` della cartella dati \
e va nel backup: senza quel file i segreti non si decifrano e le rotte che cifrano rispondono 503 \
`vault_unavailable`. Il dettaglio dice anche se il valore si decifra con la chiave corrente \
(`decryptable`: sostituirlo con `PUT …/value` lo ripara) e chi usa il segreto (`used_by`); un \
segreto in uso non si cancella (409 `in_use`). Al più 500 segreti per tenant (409 \
`limit_reached`).";

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(
    tags((name = "vault", description = MODEL)),
    paths(list, create, get_one, update, set_value, delete_one),
    components(schemas(
        VaultSecretBody,
        VaultSecretDetailBody,
        VaultReferenceBody,
        NewVaultSecretBody,
        VaultSecretPatchBody,
        VaultSecretValueBody
    ))
)]
pub struct Doc;

// --- Risorse e corpi ---

/// Segreto come lo vede l'API: mai il valore.
#[derive(Serialize, ToSchema)]
pub struct VaultSecretBody {
    pub id: String,
    pub name: String,
    pub description: String,
    /// `token`, `basic` o `database`.
    pub kind: String,
    /// Solo per `basic`; visibile, non segreto.
    pub username: Option<String>,
    /// Sempre `true` dopo la creazione.
    pub value_set: bool,
    /// Ultimi 4 caratteri del valore se ne ha almeno 16, altrimenti vuoto.
    pub value_hint: String,
    /// RFC 3339.
    pub value_updated_at: String,
    /// RFC 3339.
    pub created_at: String,
    pub updated_at: String,
}

impl From<VaultSecretView> for VaultSecretBody {
    fn from(view: VaultSecretView) -> Self {
        Self {
            id: view.id,
            name: view.name,
            description: view.description,
            kind: view.kind.as_str().to_string(),
            username: view.username,
            value_set: view.value_set,
            value_hint: view.value_hint,
            value_updated_at: rfc3339(view.value_updated_at),
            created_at: rfc3339(view.created_at),
            updated_at: rfc3339(view.updated_at),
        }
    }
}

/// Chi usa un segreto.
#[derive(Serialize, ToSchema)]
pub struct VaultReferenceBody {
    /// Tipo di risorsa che usa il segreto.
    pub kind: String,
    pub id: String,
    pub name: String,
}

impl From<Reference> for VaultReferenceBody {
    fn from(reference: Reference) -> Self {
        Self {
            kind: reference.kind.to_string(),
            id: reference.id,
            name: reference.name,
        }
    }
}

/// Dettaglio di un segreto: la risorsa più `decryptable` e `used_by`.
#[derive(Serialize, ToSchema)]
pub struct VaultSecretDetailBody {
    #[serde(flatten)]
    pub secret: VaultSecretBody,
    /// Il valore si decifra con la chiave maestra corrente.
    pub decryptable: bool,
    /// Risorse che usano il segreto; vuoto se nessuna.
    pub used_by: Vec<VaultReferenceBody>,
}

impl From<VaultSecretDetail> for VaultSecretDetailBody {
    fn from(detail: VaultSecretDetail) -> Self {
        Self {
            secret: detail.view.into(),
            decryptable: detail.decryptable,
            used_by: detail
                .used_by
                .into_iter()
                .map(VaultReferenceBody::from)
                .collect(),
        }
    }
}

/// Corpo della creazione.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewVaultSecretBody {
    /// 1-64 caratteri, unico nel tenant (maiuscole ignorate): lettere, cifre,
    /// spazio, `-`, `_` e `.`.
    pub name: String,
    /// Al più 500 caratteri.
    pub description: Option<String>,
    /// `token`, `basic` o `database`; non si cambia dopo.
    pub kind: String,
    /// Solo per `basic`, al più 256 caratteri.
    pub username: Option<String>,
    /// 1-8192 byte; non esce mai da nessuna risposta.
    #[schema(write_only)]
    pub value: String,
}

/// Senza il valore.
impl std::fmt::Debug for NewVaultSecretBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewVaultSecretBody")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("value", &"***")
            .finish_non_exhaustive()
    }
}

/// Corpo della modifica: almeno un campo. Il tipo e il valore non si
/// cambiano da qui (422).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct VaultSecretPatchBody {
    pub name: Option<String>,
    pub description: Option<String>,
    /// Vuoto toglie l'utente.
    #[serde(default, deserialize_with = "double_option")]
    #[schema(value_type = Option<String>)]
    pub username: Option<Option<String>>,
}

/// Corpo della sostituzione del valore.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct VaultSecretValueBody {
    /// 1-8192 byte; non esce mai da nessuna risposta.
    #[schema(write_only)]
    pub value: String,
}

/// Senza il valore.
impl std::fmt::Debug for VaultSecretValueBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultSecretValueBody")
            .field("value", &"***")
            .finish()
    }
}

/// Parametri dell'elenco.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct VaultListQuery {
    /// Voci per pagina: da 1 a 200, predefinito 50.
    pub limit: Option<u32>,
    /// Cursore della pagina precedente.
    pub cursor: Option<String>,
    /// `token`, `basic` o `database`.
    pub kind: Option<String>,
    /// Testo contenuto nel nome o nella descrizione, maiuscole ignorate.
    pub q: Option<String>,
}

// --- Aiuti ---

/// Chi agisce, per l'audit: il nome del chiamante (`audit_name`: utente,
/// `applicazione:<id>` o `personale:<utente>:<token>`). Il servizio del
/// portafoglio non guarda i livelli propri, solo il nome.
fn actor_of(caller: &V1Tenant) -> Actor {
    Actor::Tenant {
        user_id: caller.caller.audit_name(),
        own: BTreeMap::new(),
        priority: 0,
    }
}

/// Il tipo con questo codice; sconosciuto è 422 su `kind` con testo nostro.
fn parse_kind(code: &str) -> Result<SecretKind, ApiError> {
    SecretKind::parse(code).ok_or_else(|| {
        ApiError::invalid_field(
            "kind",
            "Il tipo della credenziale è «token», «basic» o «database».",
        )
    })
}

// --- Handler ---

/// Elenco dei segreti, dal più recente, a cursore. Senza `decryptable` e
/// `used_by`.
#[utoipa::path(
    get, path = "/api/v1/vault/secrets", tag = "vault",
    params(VaultListQuery),
    responses(
        (status = 200, body = ListResponse<VaultSecretBody>),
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
    V1Query(query): V1Query<VaultListQuery>,
) -> Result<Json<ListResponse<VaultSecretBody>>, ApiError> {
    let page = ListQuery::page(query.limit, query.cursor)?;
    let kind = query.kind.as_deref().map(parse_kind).transpose()?;
    let page = service::list(&state, &session.ctx, page, kind, query.q).await?;
    Ok(Json(ListResponse {
        items: page.items.into_iter().map(VaultSecretBody::from).collect(),
        next_cursor: page.next_after.as_deref().map(Cursor::encode),
    }))
}

/// Crea un segreto: il valore non esce da questa risposta né da altre.
#[utoipa::path(
    post, path = "/api/v1/vault/secrets", tag = "vault",
    request_body = NewVaultSecretBody,
    responses(
        (status = 201, body = VaultSecretBody,
            headers(("Location" = String, description = "Percorso del segreto"))),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody),
        (status = 413, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn create(
    State(state): State<AppState>,
    session: V1Tenant,
    V1Json(body): V1Json<NewVaultSecretBody>,
) -> Result<Response, ApiError> {
    let kind = parse_kind(&body.kind)?;
    let new = NewVaultSecret {
        name: body.name,
        description: body.description.unwrap_or_default(),
        kind,
        username: body.username,
        value: Zeroizing::new(body.value),
    };
    let view = service::create(&state, &session.ctx, &actor_of(&session), new).await?;
    let location = format!("/api/v1/vault/secrets/{}", view.id);
    let mut response = (StatusCode::CREATED, Json(VaultSecretBody::from(view))).into_response();
    if let Ok(value) = HeaderValue::from_str(&location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    Ok(response)
}

/// Dettaglio di un segreto, con `decryptable` e `used_by`.
#[utoipa::path(
    get, path = "/api/v1/vault/secrets/{id}", tag = "vault",
    params(("id" = String, Path, description = "Id del segreto")),
    responses(
        (status = 200, body = VaultSecretDetailBody),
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
) -> Result<Json<VaultSecretDetailBody>, ApiError> {
    let detail = service::get(&state, &session.ctx, &id).await?;
    Ok(Json(detail.into()))
}

/// Modifica nome, descrizione e utente; mai il tipo né il valore.
#[utoipa::path(
    patch, path = "/api/v1/vault/secrets/{id}", tag = "vault",
    params(("id" = String, Path, description = "Id del segreto")),
    request_body = VaultSecretPatchBody,
    responses(
        (status = 200, body = VaultSecretBody),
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
    V1Json(body): V1Json<VaultSecretPatchBody>,
) -> Result<Json<VaultSecretBody>, ApiError> {
    let patch = VaultSecretPatch {
        name: body.name,
        description: body.description,
        username: body.username.map(Option::unwrap_or_default),
    };
    if patch == VaultSecretPatch::default() {
        return Err(ApiError::invalid_field(
            "body",
            "Indica almeno un campo da cambiare.",
        ));
    }
    let view = service::update(&state, &session.ctx, &actor_of(&session), &id, patch).await?;
    Ok(Json(view.into()))
}

/// Sostituisce il valore; ripara anche un segreto non decifrabile.
#[utoipa::path(
    put, path = "/api/v1/vault/secrets/{id}/value", tag = "vault",
    params(("id" = String, Path, description = "Id del segreto")),
    request_body = VaultSecretValueBody,
    responses(
        (status = 200, body = VaultSecretBody),
        (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 413, body = ErrorBody),
        (status = 422, body = ErrorBody),
        (status = 429, body = ErrorBody),
        (status = 503, body = ErrorBody),
    ),
    security(("bearer" = []), ("session" = []))
)]
pub async fn set_value(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
    V1Json(body): V1Json<VaultSecretValueBody>,
) -> Result<Json<VaultSecretBody>, ApiError> {
    let view = service::set_value(
        &state,
        &session.ctx,
        &actor_of(&session),
        &id,
        Zeroizing::new(body.value),
    )
    .await?;
    Ok(Json(view.into()))
}

/// Cancella il segreto, salvo che sia in uso (409 `in_use`).
#[utoipa::path(
    delete, path = "/api/v1/vault/secrets/{id}", tag = "vault",
    params(("id" = String, Path, description = "Id del segreto")),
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
pub async fn delete_one(
    State(state): State<AppState>,
    session: V1Tenant,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    service::delete(&state, &session.ctx, &actor_of(&session), &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
