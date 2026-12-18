//! Backend delle server function delle pagine di gestione
//! (`yggdrasil_ui::server::ManageBackend`) e traduzione degli esiti dello
//! strato di servizio ([`crate::services::ServiceError`]) negli errori
//! mostrati dalla UI ([`ManageError`]).
//!
//! Verso il browser vanno solo i messaggi dell'elenco chiuso
//! (`yggdrasil_ui::server::MANAGE_MESSAGES`): il messaggio del dominio di
//! `Invalid`/`Malformed` può contenere il valore inserito (per la password
//! di un trunk, la password) e non esce mai, né verso il browser né nel log.
//! Parametri solo identificatori e numeri già validati (nomi delle rotte,
//! `tenant/trunk`, il massimo di caratteri del motivo).

use crate::auth::TenantPrincipal;
use crate::services::ServiceError;
use crate::services::actor::Actor;
use crate::services::platform_trunks::MAX_REASON_CHARS;
use crate::tenant::{AppState, TenantContext};
use axum::http::{StatusCode, header};
use leptos::prelude::{ServerFnError, use_context};
use yggdrasil_acl::{RequiredPermission, check_permission};
use yggdrasil_ui::server::{self as ui, ManageBackend, ManageError};

/// Implementazione delle server function di gestione di `yggdrasil_ui`.
/// Le operazioni si aggiungono con le pagine che le usano.
pub const MANAGE_BACKEND: ManageBackend = ManageBackend {
    extensions_list: crate::ui_extensions::extensions_list,
    extension_get: crate::ui_extensions::extension_get,
    extension_blockers: crate::ui_extensions::extension_blockers,
    extension_create: crate::ui_extensions::extension_create,
    extension_update: crate::ui_extensions::extension_update,
    extension_delete: crate::ui_extensions::extension_delete,
    extension_regenerate_password: crate::ui_extensions::extension_regenerate_password,
    extension_form_options: crate::ui_extensions::extension_form_options,
    extension_save: crate::ui_extensions::extension_save,
    extension_set_pin: crate::ui_extensions::extension_set_pin,
    extension_clear_pin: crate::ui_extensions::extension_clear_pin,
    desk_login: crate::ui_extensions::desk_login,
    desk_logout: crate::ui_extensions::desk_logout,
    extension_linkable_users: crate::ui_extensions::extension_linkable_users,
    extension_link_set: crate::ui_extensions::extension_link_set,
    classes_list: crate::ui_classes::classes_list,
    class_get: crate::ui_classes::class_get,
    class_route_options: crate::ui_classes::class_route_options,
    class_create: crate::ui_classes::class_create,
    class_update: crate::ui_classes::class_update,
    class_delete: crate::ui_classes::class_delete,
    queues_list: crate::ui_queues::queues_list,
    queue_get: crate::ui_queues::queue_get,
    queue_blockers: crate::ui_queues::queue_blockers,
    queue_member_options: crate::ui_queues::queue_member_options,
    queue_create: crate::ui_queues::queue_create,
    queue_update: crate::ui_queues::queue_update,
    queue_delete: crate::ui_queues::queue_delete,
    security: crate::ui_security::BACKEND,
    backup: crate::ui_backup::BACKEND,
    phones: crate::ui_phones::BACKEND,
    contacts: crate::ui_contacts::BACKEND,
    personal: crate::ui_personal_contacts::BACKEND,
    presence: crate::ui_presence::BACKEND,
    cti: crate::ui_cti::BACKEND,
    users: crate::ui_users::BACKEND,
    applications: crate::ui_applications::BACKEND,
    personal_tokens: crate::ui_personal_tokens::BACKEND,
    webhooks: crate::ui_webhooks::BACKEND,
    vault: crate::ui_vault::BACKEND,
    actuators: crate::ui_actuators::BACKEND,
    dynamic_routes: crate::ui_dynamic_routes::BACKEND,
    scripts: crate::ui_scripts::BACKEND,
    platform_scripts: crate::ui_platform_scripts::BACKEND,
    firmware: crate::ui_firmware::BACKEND,
    sip_tls: crate::ui_sip_tls::BACKEND,
    call_apps: crate::ui_call_apps::BACKEND,
    call_services: crate::ui_call_services::BACKEND,
    voicemail: crate::ui_voicemail::BACKEND,
    recordings: crate::ui_recordings::BACKEND,
    trunks_list: crate::ui_trunks::trunks_list,
    trunk_form_options: crate::ui_trunks::trunk_form_options,
    trunk_get: crate::ui_trunks::trunk_get,
    trunk_blockers: crate::ui_trunks::trunk_blockers,
    trunk_create: crate::ui_trunks::trunk_create,
    trunk_update: crate::ui_trunks::trunk_update,
    trunk_delete: crate::ui_trunks::trunk_delete,
    trunk_request_approval: crate::ui_trunks::trunk_request_approval,
    trunk_pricing: crate::ui_trunks::trunk_pricing,
    trunk_tariff_set: crate::ui_trunks::trunk_tariff_set,
    trunk_limit_set: crate::ui_trunks::trunk_limit_set,
    schedules_list: crate::ui_schedules::schedules_list,
    schedule_get: crate::ui_schedules::schedule_get,
    schedule_preview: crate::ui_schedules::schedule_preview,
    schedule_create: crate::ui_schedules::schedule_create,
    schedule_update: crate::ui_schedules::schedule_update,
    schedule_delete: crate::ui_schedules::schedule_delete,
    schedule_create_holidays: crate::ui_schedules::schedule_create_holidays,
    outbound_routes_list: crate::ui_routes::outbound_routes_list,
    outbound_route_get: crate::ui_routes::outbound_route_get,
    outbound_route_options: crate::ui_routes::outbound_route_options,
    outbound_route_create: crate::ui_routes::outbound_route_create,
    outbound_route_update: crate::ui_routes::outbound_route_update,
    outbound_route_delete: crate::ui_routes::outbound_route_delete,
    outbound_route_move: crate::ui_routes::outbound_route_move,
    inbound_routes_list: crate::ui_routes::inbound_routes_list,
    inbound_route_get: crate::ui_routes::inbound_route_get,
    inbound_route_options: crate::ui_routes::inbound_route_options,
    inbound_route_create: crate::ui_routes::inbound_route_create,
    inbound_route_update: crate::ui_routes::inbound_route_update,
    inbound_route_delete: crate::ui_routes::inbound_route_delete,
    inbound_route_rules: crate::ui_rules::inbound_route_rules,
    inbound_rules_set: crate::ui_rules::inbound_rules_set,
    inbound_rules_reorder: crate::ui_rules::inbound_rules_reorder,
    outbound_route_rules: crate::ui_rules::outbound_route_rules,
    outbound_rules_set: crate::ui_rules::outbound_rules_set,
    outbound_rules_reorder: crate::ui_rules::outbound_rules_reorder,
    outbound_fallback_set: crate::ui_rules::outbound_fallback_set,
    active_calls_list: crate::ui_calls::active_calls_list,
    platform_active_calls: crate::ui_calls::platform_active_calls,
    tenant_dashboard_counts: crate::ui_dashboard::tenant_dashboard_counts,
    platform_dashboard_counts: crate::ui_dashboard::platform_dashboard_counts,
    platform_ip_trunks: crate::ui_platform::platform_ip_trunks,
    platform_trunk_approve: crate::ui_platform::platform_trunk_approve,
    platform_trunk_reject: crate::ui_platform::platform_trunk_reject,
    platform_trunk_revoke: crate::ui_platform::platform_trunk_revoke,
    cdr_search: crate::ui_cdr::cdr_search,
    cdr_set_view: crate::ui_cdr::cdr_set_view,
    cdr_clear_view: crate::ui_cdr::cdr_clear_view,
    cdr_view_settings: crate::ui_cdr::cdr_view_settings,
    cdr_set_default_view: crate::ui_cdr::cdr_set_default_view,
    tenant_settings_get: crate::ui_cdr::tenant_settings_get,
    tenant_settings_update: crate::ui_cdr::tenant_settings_update,
    tenant_timezone_get: crate::ui_cdr::tenant_timezone_get,
    tenant_timezone_set: crate::ui_cdr::tenant_timezone_set,
};

/// Entità dell'operazione: sceglie il messaggio dei duplicati, delle
/// cancellazioni bloccate e dello stato di approvazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entity {
    Extension,
    Queue,
    Trunk,
    OutboundRoute,
    InboundRoute,
    /// Trunk `ip` visto dalla piattaforma (approvazione, rifiuto, revoca).
    PlatformTrunk,
    /// Registro chiamate e impostazioni del tenant.
    Settings,
    /// Classe di servizio.
    Class,
    /// Orario (Fase 2, pezzo 2).
    Schedule,
}

/// Stato HTTP e [`ManageError`] di un esito dello strato di servizio.
pub fn manage_error(error: ServiceError, entity: Entity) -> (StatusCode, ManageError) {
    let status = error.status();
    let error = match error {
        // Le regole del SIP cifrato hanno testi fissi (il MAC del telefono è
        // l'unico parametro): il messaggio del dominio non esce.
        ServiceError::Invalid { field, message } => match secure_sip_error(field, &message) {
            Some(shared) => shared,
            None => {
                tracing::info!("valore non valido nel campo {field}");
                invalid(field, entity)
            }
        },
        ServiceError::ExternalClassRequired { field } => {
            tracing::info!("valore non valido nel campo {field}");
            invalid(field, entity)
        }
        ServiceError::PasswordUnchanged => {
            tracing::info!("valore non valido nel campo new_password");
            invalid("new_password", entity)
        }
        ServiceError::Malformed { field, .. } => {
            // Il messaggio del dominio può contenere il valore: solo il campo
            // nel log.
            tracing::info!("valore non valido nel campo {field}");
            invalid(field, entity)
        }
        ServiceError::NotFound => ManageError::general(ui::NOT_FOUND),
        ServiceError::ReferenceMissing { field, .. } => match field {
            "trunk" => ManageError::at(field, ui::MISSING_TRUNK),
            "destination_number" => ManageError::at(field, ui::MISSING_DESTINATION),
            "allowed_routes" => ManageError::at(field, ui::MISSING_ROUTE),
            "rules" if entity == Entity::Schedule => {
                ManageError::at(field, ui::MISSING_SCHEDULE_REF)
            }
            "rules" => ManageError::at(field, ui::MISSING_RULE_REFERENCE),
            "fallback" => ManageError::at(field, ui::MISSING_TRUNK),
            "class_of_service" => ManageError::at(field, ui::MISSING_CLASS),
            "user" => ManageError::at(field, ui::MISSING_DESK_USER),
            _ => ManageError::at(field, ui::INVALID_VALUE),
        },
        ServiceError::Duplicate { field } => ManageError::at(field, duplicate(field, entity)),
        ServiceError::InUse { by } => {
            let template = match entity {
                Entity::Extension => ui::IN_USE_BY_EXTENSION,
                Entity::Queue => ui::IN_USE_BY_QUEUE,
                Entity::Trunk | Entity::PlatformTrunk => ui::IN_USE_BY_TRUNK,
                Entity::Class => ui::IN_USE_BY_CLASS,
                Entity::Schedule => ui::IN_USE_BY_SCHEDULE,
                Entity::OutboundRoute | Entity::InboundRoute | Entity::Settings => ui::IN_USE,
            };
            // Chi usa l'elemento può essere un IVR o un ring group («ivr
            // menu»): con uno spazio non è un parametro ammesso.
            if by.iter().any(|name| name.contains(' ')) {
                ManageError::general(ui::ELEMENT_IN_USE)
            } else {
                let names: Vec<&str> = by.iter().map(String::as_str).collect();
                ManageError::with_params(None, template, &names)
            }
        }
        ServiceError::HostUnavailable { .. } => ManageError::at("host", ui::HOST_UNAVAILABLE),
        // Solo dei tasti dei telefoni: gli errori per posizione li mostra
        // l'editor dei tasti (Task 13); qui il campo.
        ServiceError::KeyErrors(_) => ManageError::at("keys", ui::INVALID_VALUE),
        // Solo dei file personalizzati: gli errori per riga li mostra
        // l'editor (Task 8); qui il campo.
        ServiceError::TemplateErrors(_) => ManageError::at("source", ui::INVALID_VALUE),
        // Solo dei telefoni: interno pieno o MAC già nell'inventario.
        ServiceError::Conflict { field, .. } => {
            ManageError::at(field, yggdrasil_ui::phones::conflict_message(field))
        }
        // I trunk che occupano l'host (anche di altri tenant) solo verso la
        // piattaforma.
        ServiceError::HostHeld { by } if entity == Entity::PlatformTrunk => {
            let holders: Vec<String> = by
                .iter()
                .map(|holder| format!("{}/{}", holder.tenant, holder.name))
                .collect();
            let holders: Vec<&str> = holders.iter().map(String::as_str).collect();
            ManageError::with_params(Some("host"), ui::HOST_HELD, &holders)
        }
        ServiceError::HostHeld { .. } => ManageError::at("host", ui::HOST_UNAVAILABLE),
        // Verso la piattaforma: il trunk è cambiato per mano del tenant dopo
        // che la pagina l'ha mostrato.
        ServiceError::Modified if entity == Entity::PlatformTrunk => {
            ManageError::general(ui::TRUNK_MODIFIED)
        }
        ServiceError::Modified => ManageError::general(ui::MODIFIED),
        // Sicurezza di piattaforma: il testo dice all'amministratore cosa fare.
        ServiceError::LockOut { ip } => ManageError::with_params(
            None,
            yggdrasil_ui::security::LOCKOUT_TEMPLATE,
            &[ip.as_str()],
        ),
        // Solo le postazioni (AstDB) restituiscono `Unavailable`.
        ServiceError::Unavailable { .. } => ManageError::general(ui::ASTERISK_DOWN),
        // Solo dei file personalizzati: rendering occupato, si riprova.
        ServiceError::RenderBusy => ManageError::general(yggdrasil_ui::phones::RENDER_BUSY),
        // Solo dei backup: il lucchetto preso e le operazioni non riuscite,
        // con i testi condivisi (`yggdrasil_ui::backup`), mai quello del
        // dominio; il nome del backup di sicurezza è l'unico parametro.
        ServiceError::Busy { .. } => ManageError::general(yggdrasil_ui::backup::BUSY),
        ServiceError::Failed { message } => match yggdrasil_ui::backup::failure_message(&message) {
            (template, Some(file)) => ManageError::with_params(None, template, &[&file]),
            (template, None) => ManageError::general(template),
        },
        // Solo il caricamento degli audio, che il pannello limita prima di
        // inviare (Task 9). `TooMany` è solo dell'esportazione REST.
        // Utenti e ruoli (Fase 4): i testi condivisi con la TUI
        // (`yggdrasil_ui::users`); le loro pagine passano da
        // `crate::ui_users`, che distingue anche il blocco occupato.
        ServiceError::Forbidden => ManageError::general(yggdrasil_ui::users::FORBIDDEN),
        ServiceError::PasswordChangeRequired => {
            ManageError::general(yggdrasil_ui::users::PASSWORD_CHANGE_REQUIRED)
        }
        ServiceError::LastUserManager => {
            ManageError::general(yggdrasil_ui::users::LAST_USER_MANAGER)
        }
        ServiceError::UnsupportedAuthSource => {
            ManageError::general(yggdrasil_ui::users::UNSUPPORTED_AUTH_SOURCE)
        }
        // `LimitReached` è solo delle applicazioni: le loro pagine
        // (`crate::ui_applications`) dicono quale limite; qui il testo
        // condiviso senza contesto.
        ServiceError::LimitReached { .. } | ServiceError::TokenLimit { .. } => {
            ManageError::general(yggdrasil_ui::applications::LIMIT_REACHED)
        }
        ServiceError::TooLarge { .. }
        | ServiceError::NoSpace { .. }
        | ServiceError::TooMany { .. }
        | ServiceError::FileMissing { .. }
        | ServiceError::CallRefused { .. }
        | ServiceError::Internal => ManageError::general(ui::SERVICE_UNAVAILABLE),
        // Portafoglio credenziali (Fase 5): i testi condivisi con la TUI.
        ServiceError::VaultUnavailable => {
            ManageError::general(yggdrasil_ui::vault::VAULT_UNAVAILABLE)
        }
        ServiceError::SecretInUse { references } => crate::ui_vault::in_use_error(&references),
        // Passi di un attuatore non validi: il messaggio generico sul campo
        // `steps`; le righe col percorso di ogni errore («Passo 3 → Allora →
        // passo 1: …») le mostra l'editor, che le riceve come dati da
        // `crate::ui_actuators`.
        ServiceError::StepsInvalid { .. } => {
            ManageError::at("steps", yggdrasil_ui::actuators::INVALID_STEPS)
        }
        // Catena di instradamenti dinamici troppo lunga (pezzo 3 §11),
        // anche da IVR, rotte e altri scrittori: il testo condiviso con la
        // TUI; il percorso resta nella risposta della v1.
        ServiceError::ChainTooLong { .. } => {
            ManageError::general(yggdrasil_ui::dynamic_routes::CHAIN_TOO_LONG)
        }
        // Solo degli script (permessi di rete e di credenziale): il campo
        // della lista; le righe restano nella risposta della v1.
        ServiceError::FieldRows { field, .. } => ManageError::at(field, ui::INVALID_VALUE),
        // Solo degli script: isolamento non disponibile.
        ServiceError::SandboxUnavailable { .. } => ManageError::general(ui::SERVICE_UNAVAILABLE),
    };
    (status, error)
}

/// [`manage_error`] con lo stato HTTP impostato sulla risposta della server
/// function. Chiamata durante il rendering di una pagina (i dati che la
/// pagina carica sul server) non tocca lo stato: la pagina risponde e
/// mostra l'errore al suo posto.
pub fn fail(error: ServiceError, entity: Entity) -> ManageError {
    let (status, error) = manage_error(error, entity);
    with_status(status, error)
}

/// `error` con lo stato HTTP `status` sulla risposta, solo nelle chiamate
/// `/api/…` (vedi [`fail`]).
pub fn with_status(status: StatusCode, error: ManageError) -> ManageError {
    if !serving_server_fn() {
        return error;
    }
    match use_context::<leptos_axum::ResponseOptions>() {
        Some(options) => options.set_status(status),
        None => tracing::error!("ResponseOptions assente dal contesto della server function"),
    }
    error
}

/// [`fail`] per l'eliminazione di un interno, una coda o un trunk: se la
/// bloccano delle rotte (`InUse`) e l'utente non ha `Routes: Elenco`, il
/// messaggio dice quante sono, non quali (come [`names_or_count`] nei
/// blocchi mostrati prima della conferma).
pub fn fail_delete(guard: &TenantGuard, error: ServiceError, entity: Entity) -> ManageError {
    let ServiceError::InUse { by } = &error else {
        return fail(error, entity);
    };
    // Con IVR o ring group fra chi lo usa il conteggio non sarebbe di rotte.
    if by.iter().any(|name| name.contains(' ')) {
        return fail(error, entity);
    }
    let (one, many) = match entity {
        Entity::Extension => (
            ui::IN_USE_BY_EXTENSION_HIDDEN_ONE,
            ui::IN_USE_BY_EXTENSION_HIDDEN,
        ),
        Entity::Queue => (ui::IN_USE_BY_QUEUE_HIDDEN_ONE, ui::IN_USE_BY_QUEUE_HIDDEN),
        Entity::Trunk => (ui::IN_USE_BY_TRUNK_HIDDEN_ONE, ui::IN_USE_BY_TRUNK_HIDDEN),
        _ => return fail(error, entity),
    };
    if guard.allowed(crate::ui_routes::ROUTES_ELENCO) {
        return fail(error, entity);
    }
    let count = by.len();
    let hidden = if count == 1 {
        ManageError::general(one)
    } else {
        ManageError::with_params(None, many, &[&count.to_string()])
    };
    with_status(error.status(), hidden)
}

/// I nomi (o numeri) di `names` se l'utente vede il modulo (`visible`),
/// altrimenti nessun nome e quanti sono.
pub fn names_or_count(names: Vec<String>, visible: bool) -> (Vec<String>, u32) {
    if visible {
        (names, 0)
    } else {
        (Vec::new(), u32::try_from(names.len()).unwrap_or(u32::MAX))
    }
}

/// Errore di un campo del modulo che il backend rifiuta prima dello strato
/// di servizio (per esempio una porta che non è un numero): 400, come un
/// valore malformato delle API REST, solo nelle chiamate `/api/…`.
pub fn rejected_field(field: &str, message: &str) -> ManageError {
    if serving_server_fn() {
        match use_context::<leptos_axum::ResponseOptions>() {
            Some(options) => options.set_status(StatusCode::BAD_REQUEST),
            None => tracing::error!("ResponseOptions assente dal contesto della server function"),
        }
    }
    ManageError::at(field, message)
}

/// La richiesta in corso è la chiamata di una server function (`/api/…`),
/// non il rendering di una pagina.
fn serving_server_fn() -> bool {
    use_context::<axum::http::request::Parts>()
        .is_some_and(|parts| parts.uri.path().starts_with("/api/"))
}

/// Chi chiama una server function del tenant, autenticato una volta per
/// richiesta da [`tenant_guard`]: lo stato dell'app, il database del tenant
/// (l'unico che la funzione tocca) e il principale della sessione (ruoli
/// effettivi e breakglass). I permessi in più che la funzione guarda per
/// mostrare parti dei dati si leggono qui ([`TenantGuard::allowed`]), senza
/// rileggere la sessione.
pub struct TenantGuard {
    pub state: AppState,
    pub ctx: TenantContext,
    pub principal: TenantPrincipal,
}

impl TenantGuard {
    /// L'utente ha anche `required`: un controllo senza effetti sulla
    /// risposta (stato, redirect), per mostrare o no una parte dei dati (per
    /// esempio le chiamate in corso nella pagina degli interni).
    pub fn allowed(&self, required: RequiredPermission) -> bool {
        check_permission(&self.principal.roles, self.principal.elevated, required).is_ok()
    }

    /// Chi agisce, con i ruoli assegnati e senza il breakglass.
    pub fn actor(&self) -> Actor {
        Actor::tenant(&self.principal.user_id, &self.principal.roles)
    }

    /// Id dell'utente della sessione (l'attore dell'audit, il proprietario
    /// dei dati personali).
    pub fn user_id(&self) -> &str {
        &self.principal.user_id
    }
}

/// Controllo d'accesso di una server function del tenant: la sessione deve
/// essere di `tenant` (l'argomento della funzione) e, con `required`, avere
/// quel permesso; senza, basta un utente autenticato del tenant (accessi
/// `TenantSession` e `TenantSelf`). In caso di rifiuto lo stato HTTP della
/// risposta è già impostato (401, 403, 503).
pub async fn tenant_guard(
    tenant: &str,
    required: Option<RequiredPermission>,
) -> Result<TenantGuard, ServerFnError> {
    let (state, _jar, ctx, principal) = crate::ui_auth::tenant_request(tenant, required).await?;
    Ok(TenantGuard {
        state,
        ctx,
        principal,
    })
}

/// Lo stato dell'app dal contesto di Leptos.
pub fn app_state() -> Result<AppState, ManageError> {
    use_context::<AppState>().ok_or_else(|| {
        tracing::error!("AppState assente dal contesto della server function");
        ManageError::general(ui::SERVICE_UNAVAILABLE)
    })
}

/// Istante BSON → secondi Unix (arrotondati verso il basso anche prima del
/// 1970), come li mostrano le viste della UI e della TUI.
pub fn unix_seconds(at: mongodb::bson::DateTime) -> i64 {
    at.timestamp_millis().div_euclid(1000)
}

/// [`unix_seconds`] per le date delle viste di `yggdrasil-wire`.
pub fn timestamp_seconds(at: yggdrasil_wire::Timestamp) -> i64 {
    at.0.div_euclid(1000)
}

/// Il valore di un campo del modulo senza spazi ai bordi; `None` se resta
/// vuoto.
pub fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Il primo dei rifiuti di un modulo controllato prima dello strato di
/// servizio (campo e messaggio), come [`rejected_field`]; nessuno: `Ok`.
pub fn first_rejected(errors: Vec<(&'static str, &'static str)>) -> Result<(), ManageError> {
    match errors.first() {
        Some((field, message)) => Err(rejected_field(field, message)),
        None => Ok(()),
    }
}

/// Un esito dello strato di servizio tradotto da `map` nel messaggio del
/// modulo, con lo stato HTTP dell'esito sulla risposta (vedi
/// [`with_status`]).
pub fn fail_as(error: ServiceError, map: impl FnOnce(ServiceError) -> ManageError) -> ManageError {
    let status = error.status();
    with_status(status, map(error))
}

/// Host con cui il browser ha raggiunto il server (intestazione `Host`
/// senza porta), da proporre come server SIP ai telefoni; `None` se manca o
/// non è un nome o un indirizzo valido.
pub fn request_host() -> Option<String> {
    let parts = use_context::<axum::http::request::Parts>()?;
    let host = parts.headers.get(header::HOST)?.to_str().ok()?;
    host_without_port(host)
}

/// `host[:porta]` o `[ipv6][:porta]` → l'host, se valido.
pub fn host_without_port(value: &str) -> Option<String> {
    let host = if let Some(rest) = value.strip_prefix('[') {
        let (address, _) = rest.split_once(']')?;
        address
    } else {
        match value.rsplit_once(':') {
            Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) => host,
            Some(_) => return None,
            None => value,
        }
    };
    yggdrasil_telephony::validation::validate_host(host).ok()?;
    // Un indirizzo IPv6 va fra parentesi quadre in un URI SIP.
    if host.parse::<std::net::Ipv6Addr>().is_ok() {
        return Some(format!("[{host}]"));
    }
    Some(host.to_string())
}

/// Dopo una server function riuscita, porta il browser a `path` (vedi
/// [`crate::ui_auth::redirect_after`]).
pub fn redirect_to(path: &str) {
    crate::ui_auth::redirect_after(path);
}

/// [`crate::ui_auth::require_platform`] per le server function di gestione.
pub async fn require_platform() -> Result<crate::platform_auth::PlatformAdminId, ManageError> {
    crate::ui_auth::require_platform()
        .await
        .map_err(ManageError::from)
}

/// Rifiuto del dominio sulla cifratura o sul trasporto (spec §9.4, §10.1,
/// §12) nei testi condivisi; `None` se non è uno di quelli.
pub fn secure_sip_error(field: &str, message: &str) -> Option<ManageError> {
    use yggdrasil_ui::security as text;
    if !matches!(field, "encryption" | "transport") {
        return None;
    }
    if let Some(shared) = text::secure_sip_message(message) {
        return Some(ManageError::at(field, shared));
    }
    let mac = text::phone_no_secure_sip_mac(message)?;
    Some(ManageError::with_params(
        Some(field),
        text::PHONE_NO_SECURE_SIP,
        &[mac],
    ))
}

fn invalid(field: &'static str, entity: Entity) -> ManageError {
    let message = match field {
        "number" => ui::INVALID_NUMBER,
        "name" => ui::INVALID_NAME,
        "outbound_caller_id" | "caller_id" => ui::INVALID_CALLER_ID,
        "pattern" => ui::INVALID_PATTERN,
        "strip" => ui::INVALID_STRIP,
        "prepend" => ui::INVALID_PREPEND,
        "did" => ui::INVALID_DID,
        "destination_number" => ui::INVALID_DESTINATION,
        "host" => ui::INVALID_HOST,
        "username" => ui::INVALID_USERNAME,
        "password" => ui::INVALID_PASSWORD,
        "members" => ui::INVALID_MEMBERS,
        "retention_months" => ui::INVALID_RETENTION,
        "default_country" => ui::INVALID_COUNTRY,
        "from" | "to" => ui::INVALID_DATE,
        "allowed_routes" => ui::INVALID_ROUTES,
        "class_of_service" => ui::INVALID_CLASS,
        "max_devices" => ui::INVALID_MAX_DEVICES,
        "mobile_number" => ui::INVALID_MOBILE,
        "mobile_delay" => ui::INVALID_MOBILE_DELAY,
        "mobile_mode" => ui::INVALID_MOBILE_MODE,
        "hot_desk" => ui::INVALID_HOT_DESK,
        "webrtc" => ui::INVALID_WEBRTC,
        "can_record_sounds" => ui::INVALID_CAN_RECORD,
        "pin" => ui::INVALID_PIN,
        "user" => ui::INVALID_DESK_USER,
        "desk" => ui::NOT_A_DESK,
        "rules" if entity == Entity::Schedule => ui::INVALID_SCHEDULE_RULES,
        "rules" => ui::INVALID_ROUTE_RULES,
        "fallback" => ui::INVALID_FALLBACK,
        "tariff" => ui::INVALID_TARIFF,
        "max_channels" => ui::INVALID_MAX_CHANNELS,
        "timezone" => ui::INVALID_TIMEZONE,
        "encryption" => yggdrasil_ui::security::INVALID_ENCRYPTION,
        "transport" => yggdrasil_ui::security::INVALID_TRUNK_TRANSPORT,
        "reason" => {
            return ManageError::with_params(
                Some(field),
                ui::REASON_TOO_LONG,
                &[&MAX_REASON_CHARS.to_string()],
            );
        }
        "approval" if entity == Entity::PlatformTrunk => ui::APPROVAL_STATE,
        "approval" => ui::APPROVAL_NOT_REJECTED,
        _ => ui::INVALID_VALUE,
    };
    ManageError::at(field, message)
}

fn duplicate(field: &str, entity: Entity) -> &'static str {
    match (field, entity) {
        ("number", Entity::Extension) => ui::DUPLICATE_EXTENSION,
        ("number", Entity::Queue) => ui::DUPLICATE_QUEUE,
        ("name", Entity::Trunk | Entity::PlatformTrunk) => ui::DUPLICATE_TRUNK,
        ("name", Entity::OutboundRoute | Entity::InboundRoute) => ui::DUPLICATE_ROUTE,
        ("name", Entity::Class) => ui::DUPLICATE_CLASS,
        ("name", Entity::Schedule) => ui::DUPLICATE_SCHEDULE,
        ("priority", _) => ui::DUPLICATE_PRIORITY,
        ("did", _) => ui::DUPLICATE_DID,
        _ => ui::DUPLICATE_VALUE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sip_server_is_the_request_host_without_port() {
        assert_eq!(
            host_without_port("pbx.example.it:8443").as_deref(),
            Some("pbx.example.it")
        );
        assert_eq!(host_without_port("10.0.0.1").as_deref(), Some("10.0.0.1"));
        // IPv6 fra parentesi quadre, come va scritto in un URI SIP.
        assert_eq!(
            host_without_port("[fd00::1]:8443").as_deref(),
            Some("[fd00::1]")
        );
        assert_eq!(host_without_port("[fd00::1]").as_deref(), Some("[fd00::1]"));
        assert_eq!(host_without_port("pbx;x=1"), None);
        assert_eq!(host_without_port("a:b"), None);
    }
    use yggdrasil_telephony::trunk::{HostHolder, TrunkAuthMode};

    fn error(error: ServiceError, entity: Entity) -> ManageError {
        manage_error(error, entity).1
    }

    /// Ogni errore prodotto è già nell'elenco chiuso: la UI lo mostra così
    /// com'è.
    fn assert_sanitized(error: &ManageError) {
        assert_eq!(&error.sanitized(), error, "{error:?}");
    }

    /// Il messaggio del dominio della password di un trunk contiene la
    /// password: non arriva mai al browser.
    #[test]
    fn the_domain_message_never_reaches_the_browser() {
        let secret = "segreta=1";
        let domain = format!("'{secret}': non può contenere newline, '[', ']', ';' o '='");
        for service in [
            ServiceError::Malformed {
                field: "password",
                message: domain.clone(),
            },
            ServiceError::Invalid {
                field: "password",
                message: domain,
            },
        ] {
            let (status, error) = manage_error(service, Entity::Trunk);
            assert!(status.is_client_error(), "{status}");
            assert!(!error.message.contains(secret), "{error:?}");
            assert_eq!(error, ManageError::at("password", ui::INVALID_PASSWORD));
            assert_sanitized(&error);
        }
    }

    #[test]
    fn every_field_has_its_fixed_message() {
        for (field, message) in [
            ("number", ui::INVALID_NUMBER),
            ("name", ui::INVALID_NAME),
            ("outbound_caller_id", ui::INVALID_CALLER_ID),
            ("caller_id", ui::INVALID_CALLER_ID),
            ("pattern", ui::INVALID_PATTERN),
            ("strip", ui::INVALID_STRIP),
            ("prepend", ui::INVALID_PREPEND),
            ("did", ui::INVALID_DID),
            ("destination_number", ui::INVALID_DESTINATION),
            ("host", ui::INVALID_HOST),
            ("username", ui::INVALID_USERNAME),
            ("password", ui::INVALID_PASSWORD),
            ("members", ui::INVALID_MEMBERS),
            ("retention_months", ui::INVALID_RETENTION),
            ("default_country", ui::INVALID_COUNTRY),
            ("from", ui::INVALID_DATE),
            ("to", ui::INVALID_DATE),
            ("approval", ui::APPROVAL_NOT_REJECTED),
        ] {
            let produced = error(
                ServiceError::Invalid {
                    field,
                    message: "valore 'x y'".to_string(),
                },
                Entity::Trunk,
            );
            assert_eq!(produced, ManageError::at(field, message), "{field}");
            assert_sanitized(&produced);
        }
        let reason = error(
            ServiceError::Invalid {
                field: "reason",
                message: "troppo lungo".to_string(),
            },
            Entity::PlatformTrunk,
        );
        assert_eq!(reason.message, "Il motivo supera i 500 caratteri");
        assert_sanitized(&reason);
        let approval = error(
            ServiceError::Invalid {
                field: "approval",
                message: "il trunk non è approvato".to_string(),
            },
            Entity::PlatformTrunk,
        );
        assert_eq!(approval.message, ui::APPROVAL_STATE);
    }

    /// Campi delle classi di servizio, dei dispositivi e delle postazioni
    /// (Fase 2): un messaggio fisso ciascuno, mai il valore (il PIN).
    #[test]
    fn phase_two_outcomes_have_fixed_messages() {
        for (field, message) in [
            ("allowed_routes", ui::INVALID_ROUTES),
            ("class_of_service", ui::INVALID_CLASS),
            ("max_devices", ui::INVALID_MAX_DEVICES),
            ("mobile_number", ui::INVALID_MOBILE),
            ("mobile_delay", ui::INVALID_MOBILE_DELAY),
            ("mobile_mode", ui::INVALID_MOBILE_MODE),
            ("hot_desk", ui::INVALID_HOT_DESK),
            ("can_record_sounds", ui::INVALID_CAN_RECORD),
            ("pin", ui::INVALID_PIN),
            ("user", ui::INVALID_DESK_USER),
            ("desk", ui::NOT_A_DESK),
        ] {
            let produced = error(
                ServiceError::Malformed {
                    field,
                    message: "PIN '1234' non valido".to_string(),
                },
                Entity::Extension,
            );
            assert_eq!(produced, ManageError::at(field, message), "{field}");
            assert!(!produced.message.contains("1234"), "{produced:?}");
            assert_sanitized(&produced);
        }
        for (field, message) in [
            ("allowed_routes", ui::MISSING_ROUTE),
            ("class_of_service", ui::MISSING_CLASS),
            ("user", ui::MISSING_DESK_USER),
        ] {
            let produced = error(
                ServiceError::ReferenceMissing {
                    field,
                    message: "inesistente".to_string(),
                },
                Entity::Extension,
            );
            assert_eq!(produced, ManageError::at(field, message), "{field}");
        }
        let (status, produced) = manage_error(
            ServiceError::Unavailable {
                message: "Asterisk non raggiungibile".to_string(),
            },
            Entity::Extension,
        );
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(produced, ManageError::general(ui::ASTERISK_DOWN));
        let produced = error(
            ServiceError::InUse {
                by: vec!["100".to_string(), "101".to_string()],
            },
            Entity::Class,
        );
        assert_eq!(
            produced.message,
            "La classe è usata dagli interni: 100, 101"
        );
        assert_sanitized(&produced);
        let produced = error(ServiceError::Duplicate { field: "name" }, Entity::Class);
        assert_eq!(produced, ManageError::at("name", ui::DUPLICATE_CLASS));
    }

    #[test]
    fn duplicates_name_the_entity() {
        for (field, entity, message) in [
            ("number", Entity::Extension, ui::DUPLICATE_EXTENSION),
            ("number", Entity::Queue, ui::DUPLICATE_QUEUE),
            ("name", Entity::Trunk, ui::DUPLICATE_TRUNK),
            ("name", Entity::OutboundRoute, ui::DUPLICATE_ROUTE),
            ("name", Entity::InboundRoute, ui::DUPLICATE_ROUTE),
            ("priority", Entity::OutboundRoute, ui::DUPLICATE_PRIORITY),
            ("did", Entity::InboundRoute, ui::DUPLICATE_DID),
        ] {
            let (status, produced) = manage_error(ServiceError::Duplicate { field }, entity);
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(produced, ManageError::at(field, message));
            assert_sanitized(&produced);
        }
    }

    #[test]
    fn blocked_deletion_lists_the_routes() {
        let by = vec!["uscita_mobile".to_string(), "entrata_sede".to_string()];
        let produced = error(ServiceError::InUse { by }, Entity::Trunk);
        assert_eq!(
            produced.message,
            "Il trunk è usato dalle rotte: uscita_mobile, entrata_sede"
        );
        assert_sanitized(&produced);
        let produced = error(
            ServiceError::InUse {
                by: vec!["r1".to_string()],
            },
            Entity::Extension,
        );
        assert_eq!(produced.message, "L'interno è usato dalle rotte: r1");
    }

    #[test]
    fn other_tenants_holding_the_host_are_named_only_to_the_platform() {
        let by = vec![HostHolder {
            tenant: "beta".to_string(),
            name: "sede".to_string(),
            auth_mode: TrunkAuthMode::Ip,
        }];
        let platform = error(
            ServiceError::HostHeld { by: by.clone() },
            Entity::PlatformTrunk,
        );
        assert_eq!(platform.message, "L'host è già usato dai trunk: beta/sede");
        assert_sanitized(&platform);
        let tenant = error(ServiceError::HostHeld { by }, Entity::Trunk);
        assert_eq!(tenant, ManageError::at("host", ui::HOST_UNAVAILABLE));
        let tenant = error(
            ServiceError::HostUnavailable {
                message: "host '10.0.0.1' già usato".to_string(),
            },
            Entity::Trunk,
        );
        assert_eq!(tenant, ManageError::at("host", ui::HOST_UNAVAILABLE));
    }

    #[test]
    fn references_and_generic_outcomes() {
        for (service, expected) in [
            (
                ServiceError::ReferenceMissing {
                    field: "trunk",
                    message: "trunk 'x' inesistente".to_string(),
                },
                ManageError::at("trunk", ui::MISSING_TRUNK),
            ),
            (
                ServiceError::ReferenceMissing {
                    field: "destination_number",
                    message: "interno '1' inesistente".to_string(),
                },
                ManageError::at("destination_number", ui::MISSING_DESTINATION),
            ),
            (ServiceError::NotFound, ManageError::general(ui::NOT_FOUND)),
            (ServiceError::Modified, ManageError::general(ui::MODIFIED)),
            (
                ServiceError::Internal,
                ManageError::general(ui::SERVICE_UNAVAILABLE),
            ),
        ] {
            let produced = error(service, Entity::OutboundRoute);
            assert_eq!(produced, expected);
            assert_sanitized(&produced);
        }
    }
}
