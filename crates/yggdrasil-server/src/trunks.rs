//! Rotte CRUD `Trunks`, protette da RBAC (§4.4 kickoff, vedi
//! `crates/yggdrasil-acl`). Simmetrico a `extensions.rs` (Task 10): ogni
//! handler dichiara esplicitamente `(Module, Level)` richiesti tramite
//! `PermissionDeclaration` raccolte via `inventory` e verificate a runtime
//! dall'estrattore [`yggdrasil_acl::Authorized`]. Le mutazioni (create/
//! update/delete) rigenerano la configurazione Asterisk e notificano il
//! reload (vedi `yggdrasil_telephony::config_gen::generate_config` e
//! `AppState::asterisk_reload`).

use crate::services::ServiceError;
use crate::services::trunks::{self as service, NewTrunk, TrunkChanges, TrunkTls};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::sip_tls::{Encryption, TrunkTransport};
use yggdrasil_telephony::trunk::{TariffLine, TrunkAuthMode};

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Elenco, operation: "trunks.list", route: "GET /{tenant}/trunks" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Lettura, operation: "trunks.read", route: "GET /{tenant}/trunks/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.create", route: "POST /{tenant}/trunks" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.update", route: "PUT /{tenant}/trunks/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.delete", route: "DELETE /{tenant}/trunks/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.tariff.set", route: "PUT /{tenant}/trunks/{name}/tariff" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.limit.set", route: "PUT /{tenant}/trunks/{name}/limit" }
}

// Gli handler sono adattatori sottili su `services::trunks` (vedi la nota
// in `extensions.rs`): credenziali obbligatorie con registrazione, ordine
// dei controlli (formato prima dell'host condiviso) e codici sono dello
// strato di servizio.
//
// `approval` e `rejection_reason` dei trunk `ip` compaiono in lettura
// (`TrunkInfo`) ma non sono campi dei form: li decide la piattaforma
// (`services::platform_trunks`), e un trunk `ip` creato o con host, porta o
// modo cambiati torna in attesa.

async fn list_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    let trunks = service::list_trunks(&state, &tenant_ctx).await?;
    Ok(Json(trunks).into_response())
}

// Nota: non si può estrarre `Path<String>` qui — la rotta è montata sotto
// `/{tenant}/trunks/{name}` (vedi `mount_with_tenant_prefix`), quindi ci sono
// SEMPRE 2 parametri di path catturati (`tenant` e `name`). `Path<String>`
// richiede esattamente 1 parametro e fallisce a runtime con 500 ("Wrong
// number of path arguments"); un piccolo struct con solo il campo che serve
// funziona invece con qualunque numero di parametri extra (verificato contro
// `axum::extract::path::de`, che delega `deserialize_struct` a
// `deserialize_map`, ignorando le chiavi non usate).
#[derive(Debug, Deserialize)]
struct NamePath {
    name: String,
}

async fn get_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    let trunk = service::get_trunk(&state, &tenant_ctx, &name).await?;
    Ok(Json(trunk).into_response())
}

// Campi di Fase 1 facoltativi: senza `auth_mode` il trunk è con
// registrazione come in Fase 0, e allora `username` e `password` sono
// obbligatori (422 se mancano, come quando erano campi obbligatori del
// form); con `auth_mode=ip` non servono e sono ignorati. `caller_id` vuoto
// equivale ad assente.
/// Modulo REST di un trunk. `Debug` oscura la password.
#[derive(Deserialize)]
struct TrunkForm {
    name: String,
    display_name: String,
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
    auth_mode: Option<TrunkAuthMode>,
    caller_id: Option<String>,
    /// `udp` o `tls`; assente: tiene il valore salvato (`udp` per un trunk
    /// nuovo).
    transport: Option<TrunkTransport>,
    /// `nessuna`, `preferita` o `obbligatoria` (le ultime due solo con
    /// `tls`); assente: tiene il valore salvato.
    encryption: Option<Encryption>,
}

impl std::fmt::Debug for TrunkForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrunkForm")
            .field("name", &self.name)
            .field("display_name", &self.display_name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field(
                "password",
                &crate::services::trunks::hidden_password(&self.password),
            )
            .field("auth_mode", &self.auth_mode)
            .field("caller_id", &self.caller_id)
            .field("transport", &self.transport)
            .field("encryption", &self.encryption)
            .finish()
    }
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<TrunkForm>,
) -> Result<Response, ServiceError> {
    let input = NewTrunk {
        name: form.name,
        display_name: form.display_name,
        host: form.host,
        port: form.port,
        username: form.username,
        password: form.password,
        auth_mode: form.auth_mode,
        caller_id: form.caller_id,
    };
    let tls = TrunkTls {
        transport: form.transport,
        encryption: form.encryption,
    };
    let trunk = service::create_trunk_with_tls(&state, &tenant_ctx, input, tls).await?;
    Ok((StatusCode::CREATED, Json(trunk)).into_response())
}

// PUT: `auth_mode` e `caller_id` assenti lasciano i valori memorizzati
// (un client di Fase 0 non li conosce e non deve cancellarli); `caller_id`
// vuoto toglie il CallerID. Credenziali come in `TrunkForm`, secondo la
// modalità risultante. `Debug` oscura la password.
#[derive(Deserialize)]
struct UpdateTrunkForm {
    display_name: String,
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
    auth_mode: Option<TrunkAuthMode>,
    caller_id: Option<String>,
    /// `udp` o `tls`; assente: tiene il valore salvato (`udp` per un trunk
    /// nuovo).
    transport: Option<TrunkTransport>,
    /// `nessuna`, `preferita` o `obbligatoria` (le ultime due solo con
    /// `tls`); assente: tiene il valore salvato.
    encryption: Option<Encryption>,
}

impl std::fmt::Debug for UpdateTrunkForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateTrunkForm")
            .field("display_name", &self.display_name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field(
                "password",
                &crate::services::trunks::hidden_password(&self.password),
            )
            .field("auth_mode", &self.auth_mode)
            .field("caller_id", &self.caller_id)
            .field("transport", &self.transport)
            .field("encryption", &self.encryption)
            .finish()
    }
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Form(form): Form<UpdateTrunkForm>,
) -> Result<Response, ServiceError> {
    let changes = TrunkChanges {
        display_name: form.display_name,
        host: form.host,
        port: form.port,
        username: form.username,
        password: form.password,
        auth_mode: form.auth_mode,
        caller_id: form.caller_id,
    };
    let tls = TrunkTls {
        transport: form.transport,
        encryption: form.encryption,
    };
    service::update_trunk_with_tls(&state, &tenant_ctx, &name, changes, tls).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
) -> Result<Response, ServiceError> {
    service::delete_trunk(&state, &tenant_ctx, &name).await?;
    Ok(StatusCode::OK.into_response())
}

// --- Listino e limite di canali ---
//
// Si vedono nel dettaglio del trunk (`TrunkInfo`); il listino è in JSON
// (`{"tariff": [{"prefix", "per_minute", "setup"}]}`, importi interi in
// decimillesimi), il limite in un form (`max_channels`, vuoto o assente:
// nessun limite). Valori non validi → 422 con il messaggio di dominio.

#[derive(Debug, Deserialize)]
struct TariffBody {
    tariff: Vec<TariffLine>,
}

async fn set_tariff_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Json(body): Json<TariffBody>,
) -> Result<Response, ServiceError> {
    service::set_tariff(&state, &tenant_ctx, &name, &body.tariff).await?;
    Ok(StatusCode::OK.into_response())
}

#[derive(Debug, Deserialize)]
struct LimitForm {
    max_channels: Option<String>,
}

async fn set_limit_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Form(form): Form<LimitForm>,
) -> Result<Response, ServiceError> {
    let limit = match form.max_channels.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(value) => Some(value.parse::<u32>().map_err(|_| ServiceError::Invalid {
            field: "max_channels",
            message: format!("limite di canali non valido: '{value}' (un numero intero)"),
        })?),
    };
    service::set_limit(&state, &tenant_ctx, &name, limit).await?;
    Ok(StatusCode::OK.into_response())
}

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.foreign_cli.set", route: "PUT /{tenant}/trunks/{name}/foreign-cli" }
}

#[derive(Debug, Deserialize)]
struct ForeignCliForm {
    accepts_foreign_cli: bool,
}

async fn set_foreign_cli_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NamePath { name }): Path<NamePath>,
    Form(form): Form<ForeignCliForm>,
) -> Result<Response, ServiceError> {
    service::set_foreign_cli(&state, &tenant_ctx, &name, form.accepts_foreign_cli).await?;
    Ok(StatusCode::OK.into_response())
}

pub fn router(state: AppState) -> Router {
    let list = Router::new()
        .route("/trunks", get(list_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Trunks,
            level: Level::Elenco,
        }));
    let read = Router::new()
        .route("/trunks/{name}", get(get_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Trunks,
            level: Level::Lettura,
        }));
    let write = Router::new()
        .route("/trunks", axum::routing::post(create_handler))
        .route(
            "/trunks/{name}",
            axum::routing::put(update_handler).delete(delete_handler),
        )
        .route(
            "/trunks/{name}/tariff",
            axum::routing::put(set_tariff_handler),
        )
        .route(
            "/trunks/{name}/limit",
            axum::routing::put(set_limit_handler),
        )
        .route(
            "/trunks/{name}/foreign-cli",
            axum::routing::put(set_foreign_cli_handler),
        )
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Trunks,
            level: Level::Scrittura,
        }));

    let routes = list.merge(read).merge(write);
    crate::mount_with_tenant_prefix(routes)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::auth::authenticate_tenant_user,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::resolve_tenant,
        ))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_of_the_rest_form_is_hidden_in_debug() {
        let form = TrunkForm {
            name: "sede".to_string(),
            display_name: "Sede".to_string(),
            host: "sip.example.it".to_string(),
            port: 5060,
            username: Some("utente".to_string()),
            password: Some("SegretoTrunk42".to_string()),
            auth_mode: None,
            caller_id: None,
            transport: None,
            encryption: None,
        };
        let debug = format!("{form:?}");
        assert!(!debug.contains("SegretoTrunk42"), "{debug}");
        assert!(debug.contains("utente"), "{debug}");
        let form = UpdateTrunkForm {
            display_name: "Sede".to_string(),
            host: "sip.example.it".to_string(),
            port: 5060,
            username: Some("utente".to_string()),
            password: Some("SegretoTrunk42".to_string()),
            auth_mode: None,
            caller_id: None,
            transport: None,
            encryption: None,
        };
        let debug = format!("{form:?}");
        assert!(!debug.contains("SegretoTrunk42"), "{debug}");
        assert!(debug.contains("utente"), "{debug}");
    }
}
