//! Rotte CRUD `Extensions`, protette da RBAC (§4.4 kickoff, vedi
//! `crates/yggdrasil-acl`). Prima rotta di dominio reale del progetto:
//! ogni handler dichiara esplicitamente `(Module, Level)` richiesti tramite
//! `PermissionDeclaration` raccolte via `inventory` e verificate a runtime
//! dall'estrattore [`yggdrasil_acl::Authorized`]. Le mutazioni (create/
//! update/delete) rigenerano la configurazione Asterisk e notificano il
//! reload (vedi `yggdrasil_telephony::config_gen::generate_config` e
//! `AppState::asterisk_reload`).

use crate::auth::TenantUser;
use crate::services::ServiceError;
use crate::services::extensions::{
    self as service, ExtensionChanges, ExtensionOptions, NewExtension,
};
use crate::services::{follow_me, hotdesk, secretary};
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use yggdrasil_acl::{
    Authorized, EffectiveRoles, Elevated, Level, Module, PermissionDeclaration, RequiredPermission,
    check_permission,
};
use yggdrasil_telephony::extension::{MobileForward, MobileMode};
use yggdrasil_telephony::recording::ExtensionRecordMode;
use yggdrasil_telephony::sip_tls::Encryption;

/// Numeri esterni completi: lo stesso permesso del registro chiamate.
const PERSONAL_DATA_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::PersonalData,
    level: Level::Lettura,
};

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Elenco, operation: "extensions.secretary_filter.read", route: "GET /{tenant}/extensions/{number}/secretary-filter" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.secretary_filter.update", route: "PUT /{tenant}/extensions/{number}/secretary-filter" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.secretary_filter.delete", route: "DELETE /{tenant}/extensions/{number}/secretary-filter" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.secretary_filter.active.update", route: "PUT /{tenant}/extensions/{number}/secretary-filter/active" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.linkable_users", route: "GET /{tenant}/extensions/linkable-users" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.user_link", route: "PUT /{tenant}/extensions/{number}/user" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Elenco, operation: "extensions.list", route: "GET /{tenant}/extensions" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Lettura, operation: "extensions.read", route: "GET /{tenant}/extensions/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.create", route: "POST /{tenant}/extensions" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.update", route: "PUT /{tenant}/extensions/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.delete", route: "DELETE /{tenant}/extensions/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.options.update", route: "PUT /{tenant}/extensions/{number}/options" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.pin.update", route: "PUT /{tenant}/extensions/{number}/pin" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.pin.delete", route: "DELETE /{tenant}/extensions/{number}/pin" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Elenco, operation: "hot_desks.list", route: "GET /{tenant}/hot-desks" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "hot_desks.login", route: "PUT /{tenant}/hot-desks/{desk}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "hot_desks.logout", route: "DELETE /{tenant}/hot-desks/{desk}" }
}

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Elenco, operation: "extensions.follow_me.read", route: "GET /{tenant}/extensions/{number}/follow-me" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.follow_me.update", route: "PUT /{tenant}/extensions/{number}/follow-me" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.follow_me.delete", route: "DELETE /{tenant}/extensions/{number}/follow-me" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Elenco, operation: "extensions.follow_me.active.read", route: "GET /{tenant}/extensions/{number}/follow-me/active" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.follow_me.active.update", route: "PUT /{tenant}/extensions/{number}/follow-me/active" }
}

// Nota: la password SIP esce dal server SOLO nella risposta di creazione
// (`CreatedExtension`), mai in `ExtensionInfo` (usata da list/get). È
// l'unica occasione in cui l'API restituisce il segreto necessario a
// configurare un telefono; dopo la creazione va letto da `pjsip.conf` sul
// server o rigenerato (vedi `services::extensions::regenerate_sip_password`).
//
// Gli handler sono adattatori sottili su `services::extensions`: estraggono
// il form e traducono l'esito; regole, codici e corpi sono dello strato di
// servizio (`ServiceError` implementa `IntoResponse`).

async fn list_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    let extensions = service::list_extensions(&state, &tenant_ctx).await?;
    Ok(Json(extensions).into_response())
}

// Nota: non si può estrarre `Path<String>` qui — la rotta è montata sotto
// `/{tenant}/extensions/{number}` (vedi `mount_with_tenant_prefix`), quindi
// ci sono SEMPRE 2 parametri di path catturati (`tenant` e `number`).
// `Path<String>` richiede esattamente 1 parametro e fallisce a runtime con
// 500 ("Wrong number of path arguments"); un piccolo struct con solo il
// campo che serve funziona invece con qualunque numero di parametri extra
// (verificato contro `axum::extract::path::de`, che delega
// `deserialize_struct` a `deserialize_map`, ignorando le chiavi non usate).
#[derive(Debug, Deserialize)]
struct NumberPath {
    number: String,
}

async fn get_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    let extension = service::get_extension(&state, &tenant_ctx, &number).await?;
    let user = service::linked_user(&state, &tenant_ctx, &number).await?;
    let mut value = serde_json::to_value(extension).map_err(ServiceError::internal)?;
    value["user"] = serde_json::to_value(user).map_err(ServiceError::internal)?;
    Ok(Json(value).into_response())
}

#[derive(Debug, Deserialize)]
struct CreateExtensionForm {
    number: String,
    display_name: String,
    /// Facoltativo; vuoto equivale ad assente.
    outbound_caller_id: Option<String>,
    /// `nessuna`, `preferita` o `obbligatoria`; assente: `nessuna`. 422 se
    /// la regola della spec §9.4 non è rispettata.
    encryption: Option<Encryption>,
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<CreateExtensionForm>,
) -> Result<Response, ServiceError> {
    let input = NewExtension {
        number: form.number,
        display_name: form.display_name,
        outbound_caller_id: form.outbound_caller_id,
    };
    let created =
        service::create_extension_with_encryption(&state, &tenant_ctx, input, form.encryption)
            .await?;
    Ok((StatusCode::CREATED, Json(created)).into_response())
}

// Nota: `sip_username` non è indipendentemente modificabile via PUT — deriva
// sempre da `number` (l'identificatore immutabile della risorsa). L'unico
// campo mutabile diverso da `sip_password` (esclusa per decisione di spec) è
// `display_name`, quindi il body di PUT contiene solo quello.
#[derive(Debug, Deserialize)]
struct UpdateExtensionForm {
    display_name: String,
    /// Assente: invariato; vuoto: tolto; altrimenti sostituito.
    outbound_caller_id: Option<String>,
    /// Assente: tiene il valore salvato (Review Focus 5).
    encryption: Option<Encryption>,
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Form(form): Form<UpdateExtensionForm>,
) -> Result<Response, ServiceError> {
    let changes = ExtensionChanges {
        display_name: form.display_name,
        outbound_caller_id: form.outbound_caller_id,
    };
    service::update_extension_with_encryption(
        &state,
        &tenant_ctx,
        &number,
        changes,
        form.encryption,
    )
    .await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    service::delete_extension(&state, &tenant_ctx, &number).await?;
    Ok(StatusCode::OK.into_response())
}

// --- Campi avanzati e PIN ---

/// Form di `PUT /{tenant}/extensions/{number}/options`: sostituisce tutti i
/// campi avanzati. Tutti testo, letti qui per dare messaggi in italiano:
/// - `class_of_service`: vuoto o assente = nessuna classe (tutte le rotte);
/// - `max_devices`: 1-5, assente = 1;
/// - `mobile_number`: vuoto o assente = nessun cellulare;
/// - `mobile_delay`: vuoto, assente o `0` = insieme ai telefoni; un ritardo
///   è rifiutato (422): il «dopo» è un follow-me dalla migrazione 8;
/// - `hot_desk`: `true` o `false`, assente = `false`;
/// - `can_record_sounds`: `true` o `false`, assente = resta com'è;
/// - `record_mode`: `none`, `inbound`, `outbound` o `all` (quali chiamate
///   dell'interno si registrano), assente o vuoto = resta com'è;
/// - `record_on_demand`: `true` o `false` (può registrare con `*1`), assente
///   = resta com'è;
/// - `allowed_networks`: CIDR separati da virgola, spazio o riga (al massimo
///   20; un IP singolo vale `/32` o `/128`), assente = resta com'è, vuoto =
///   da qualsiasi indirizzo.
#[derive(Debug, Deserialize)]
struct OptionsForm {
    class_of_service: Option<String>,
    max_devices: Option<String>,
    mobile_number: Option<String>,
    mobile_delay: Option<String>,
    hot_desk: Option<String>,
    can_record_sounds: Option<String>,
    record_mode: Option<String>,
    record_on_demand: Option<String>,
    allowed_networks: Option<String>,
}

fn malformed(field: &'static str, message: &str) -> ServiceError {
    ServiceError::Malformed {
        field,
        message: message.to_string(),
    }
}

impl OptionsForm {
    fn into_options(self) -> Result<ExtensionOptions, ServiceError> {
        let max_devices = match self.max_devices.as_deref().map(str::trim) {
            None | Some("") => 1,
            Some(raw) => raw
                .parse::<u8>()
                .map_err(|_| malformed("max_devices", "dispositivi: un numero da 1 a 5"))?,
        };
        let mobile = match self.mobile_number.filter(|number| !number.is_empty()) {
            None => None,
            Some(number) => {
                let mode = match self.mobile_delay.as_deref().map(str::trim) {
                    None | Some("") | Some("0") => MobileMode::Together,
                    Some(raw) => MobileMode::After {
                        seconds: raw.parse::<u8>().map_err(|_| {
                            malformed(
                                "mobile_delay",
                                "ritardo del cellulare: vuoto o 0 (insieme ai telefoni); per un ritardo usa il follow-me",
                            )
                        })?,
                    },
                };
                Some(MobileForward { number, mode })
            }
        };
        let hot_desk = match self.hot_desk.as_deref() {
            None | Some("") | Some("false") => false,
            Some("true") => true,
            Some(_) => {
                return Err(malformed(
                    "hot_desk",
                    "postazione condivisa: 'true' o 'false'",
                ));
            }
        };
        let can_record_sounds = match self.can_record_sounds.as_deref() {
            None | Some("") => None,
            Some("true") => Some(true),
            Some("false") => Some(false),
            Some(_) => {
                return Err(malformed(
                    "can_record_sounds",
                    "registrazione degli audio: 'true' o 'false'",
                ));
            }
        };
        let record_mode = match self.record_mode.as_deref().map(str::trim) {
            None | Some("") => None,
            Some("none") => Some(ExtensionRecordMode::None),
            Some("inbound") => Some(ExtensionRecordMode::Inbound),
            Some("outbound") => Some(ExtensionRecordMode::Outbound),
            Some("all") => Some(ExtensionRecordMode::All),
            Some(_) => {
                return Err(malformed(
                    "record_mode",
                    "registrazione: 'none', 'inbound', 'outbound' o 'all'",
                ));
            }
        };
        let record_on_demand = match self.record_on_demand.as_deref() {
            None | Some("") => None,
            Some("true") => Some(true),
            Some("false") => Some(false),
            Some(_) => {
                return Err(malformed(
                    "record_on_demand",
                    "registrazione a richiesta: 'true' o 'false'",
                ));
            }
        };
        let allowed_networks = self.allowed_networks.map(|text| {
            text.split(|c: char| c == ',' || c.is_whitespace())
                .filter(|part| !part.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        });
        Ok(ExtensionOptions {
            class_of_service: self.class_of_service,
            max_devices,
            mobile,
            hot_desk,
            can_record_sounds,
            record_mode,
            record_on_demand,
            allowed_networks,
        })
    }
}

async fn options_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Form(form): Form<OptionsForm>,
) -> Result<Response, ServiceError> {
    service::set_options(&state, &tenant_ctx, &number, form.into_options()?).await?;
    Ok(StatusCode::OK.into_response())
}

/// Il PIN arriva solo qui e non torna mai indietro: la risposta è vuota.
/// `Debug` lo oscura, così non finisce nei log per sbaglio.
#[derive(Deserialize)]
struct PinForm {
    pin: String,
}

impl std::fmt::Debug for PinForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinForm")
            .field("pin", &"<oscurato>")
            .finish()
    }
}

async fn set_pin_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Form(form): Form<PinForm>,
) -> Result<Response, ServiceError> {
    service::set_pin(&state, &tenant_ctx, &number, &form.pin).await?;
    Ok(StatusCode::OK.into_response())
}

async fn clear_pin_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    service::clear_pin(&state, &tenant_ctx, &number).await?;
    Ok(StatusCode::OK.into_response())
}

// --- Legame utente-interno ---

async fn linkable_users_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(service::linkable_users(&state, &tenant_ctx).await?).into_response())
}

#[derive(Debug, Deserialize)]
struct UserLinkBody {
    /// `null` (o assente) scollega.
    #[serde(default)]
    user_id: Option<String>,
}

async fn user_link_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(TenantUser(actor)): Extension<TenantUser>,
    Path(NumberPath { number }): Path<NumberPath>,
    Json(body): Json<UserLinkBody>,
) -> Result<Response, ServiceError> {
    service::set_user_link(
        &state,
        &tenant_ctx,
        &actor,
        &number,
        body.user_id.as_deref(),
    )
    .await?;
    let user = service::linked_user(&state, &tenant_ctx, &number).await?;
    Ok(Json(serde_json::json!({ "number": number, "user": user })).into_response())
}

// --- Postazioni condivise ---

#[derive(Debug, Deserialize)]
struct DeskPath {
    desk: String,
}

#[derive(Debug, Deserialize)]
struct LoginForm {
    user: String,
}

async fn desks_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, ServiceError> {
    Ok(Json(hotdesk::status(&state, &tenant_ctx).await?).into_response())
}

async fn desk_login_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(DeskPath { desk }): Path<DeskPath>,
    Form(form): Form<LoginForm>,
) -> Result<Response, ServiceError> {
    hotdesk::login(&state, &tenant_ctx, &desk, &form.user).await?;
    Ok(StatusCode::OK.into_response())
}

async fn desk_logout_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(DeskPath { desk }): Path<DeskPath>,
) -> Result<Response, ServiceError> {
    hotdesk::logout(&state, &tenant_ctx, &desk).await?;
    Ok(StatusCode::OK.into_response())
}

async fn get_follow_me(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    let follow_me = follow_me::get(&state, &tenant_ctx, &number).await?;
    Ok(Json(follow_me).into_response())
}

async fn put_follow_me(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Json(input): Json<follow_me::FollowMeInput>,
) -> Result<Response, ServiceError> {
    follow_me::set(&state, &tenant_ctx, &number, Some(input)).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_follow_me(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    follow_me::set(&state, &tenant_ctx, &number, None).await?;
    Ok(StatusCode::OK.into_response())
}

/// Corpo della lettura e campo del form della modifica (follow-me e filtro
/// segretaria).
#[derive(Debug, Serialize, Deserialize)]
struct FollowMeActive {
    active: bool,
}

async fn get_follow_me_active(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    let active = follow_me::active(&state, &tenant_ctx, &number).await?;
    Ok(Json(FollowMeActive { active }).into_response())
}

async fn put_follow_me_active(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Form(form): Form<FollowMeActive>,
) -> Result<Response, ServiceError> {
    follow_me::set_active(&state, &tenant_ctx, &number, form.active).await?;
    Ok(StatusCode::OK.into_response())
}

async fn get_secretary_filter(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>,
    elevated: Option<Extension<Elevated>>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    let elevated = elevated.is_some_and(|Extension(Elevated(value))| value);
    let numbers_visible = check_permission(&roles, elevated, PERSONAL_DATA_LETTURA).is_ok();
    let filter = secretary::get_for_viewer(&state, &tenant_ctx, &number, numbers_visible).await?;
    Ok(Json(filter).into_response())
}

async fn put_secretary_filter(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Json(input): Json<secretary::SecretaryFilterInput>,
) -> Result<Response, ServiceError> {
    let filter = input.into_filter(&number);
    secretary::set(&state, &tenant_ctx, &number, Some(filter)).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_secretary_filter(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
) -> Result<Response, ServiceError> {
    secretary::set(&state, &tenant_ctx, &number, None).await?;
    Ok(StatusCode::OK.into_response())
}

async fn put_secretary_filter_active(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(NumberPath { number }): Path<NumberPath>,
    Form(form): Form<FollowMeActive>,
) -> Result<Response, ServiceError> {
    secretary::toggle(&state, &tenant_ctx, &number, form.active).await?;
    Ok(StatusCode::OK.into_response())
}

pub fn router(state: AppState) -> Router {
    let list = Router::new()
        .route("/extensions", get(list_handler))
        .route("/hot-desks", get(desks_handler))
        .route(
            "/extensions/{number}/secretary-filter",
            get(get_secretary_filter),
        )
        .route("/extensions/{number}/follow-me", get(get_follow_me))
        .route(
            "/extensions/{number}/follow-me/active",
            get(get_follow_me_active),
        )
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Extensions,
            level: Level::Elenco,
        }));
    let read = Router::new()
        .route("/extensions/{number}", get(get_handler))
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Extensions,
            level: Level::Lettura,
        }));
    let write = Router::new()
        .route("/extensions", axum::routing::post(create_handler))
        .route(
            "/extensions/{number}",
            axum::routing::put(update_handler).delete(delete_handler),
        )
        .route(
            "/extensions/{number}/options",
            axum::routing::put(options_handler),
        )
        .route(
            "/extensions/{number}/pin",
            axum::routing::put(set_pin_handler).delete(clear_pin_handler),
        )
        .route(
            "/extensions/{number}/follow-me",
            axum::routing::put(put_follow_me).delete(delete_follow_me),
        )
        .route(
            "/extensions/{number}/follow-me/active",
            axum::routing::put(put_follow_me_active),
        )
        .route(
            "/extensions/{number}/secretary-filter",
            axum::routing::put(put_secretary_filter).delete(delete_secretary_filter),
        )
        .route(
            "/extensions/{number}/secretary-filter/active",
            axum::routing::put(put_secretary_filter_active),
        )
        .route("/extensions/linkable-users", get(linkable_users_handler))
        .route(
            "/extensions/{number}/user",
            axum::routing::put(user_link_handler),
        )
        .route(
            "/hot-desks/{desk}",
            axum::routing::put(desk_login_handler).delete(desk_logout_handler),
        )
        .route_layer(axum::Extension(RequiredPermission {
            module: Module::Extensions,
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
