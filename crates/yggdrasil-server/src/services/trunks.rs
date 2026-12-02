//! Trunk: elenco, lettura, creazione, modifica e cancellazione, con il
//! controllo dell'host condiviso sulla piattaforma; listino e limite di
//! chiamate contemporanee.

use super::{ServiceError, delete_unless_in_use, non_empty, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::Serialize;
use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::route::routes_using_trunk;
use yggdrasil_telephony::trunk::{
    self as domain, HostScope, TariffLine, Trunk, TrunkApproval, TrunkAuthMode, TrunkOptions,
    ensure_host_available, host_unavailable_message, validate_trunk_host,
};
use yggdrasil_telephony::validation::{
    validate_caller_id, validate_config_value, validate_identifier, validate_name,
};

/// Trunk come appare in elenco e in dettaglio: mai la password.
/// `approval` e `rejection_reason` sono della piattaforma (vedi
/// `services::platform_trunks`): in sola lettura per il tenant, `None` per i
/// trunk con registrazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrunkInfo {
    pub name: String,
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_mode: TrunkAuthMode,
    pub caller_id: Option<String>,
    pub approval: Option<TrunkApproval>,
    pub rejection_reason: Option<String>,
    /// Listino (vuoto: nessuno, costo 0).
    pub tariff: Vec<TariffLine>,
    /// Limite di chiamate contemporanee, in entrata e in uscita insieme.
    pub max_channels: Option<u32>,
    /// Il trunk accetta in uscita numeri che non sono suoi.
    pub accepts_foreign_cli: bool,
}

impl From<Trunk> for TrunkInfo {
    fn from(trunk: Trunk) -> Self {
        Self {
            name: trunk.name,
            display_name: trunk.display_name,
            host: trunk.host,
            port: trunk.port,
            username: trunk.username,
            auth_mode: trunk.auth_mode,
            caller_id: trunk.caller_id,
            approval: trunk.approval,
            rejection_reason: trunk.rejection_reason,
            tariff: trunk.tariff,
            max_channels: trunk.max_channels,
            accepts_foreign_cli: trunk.accepts_foreign_cli,
        }
    }
}

/// Nuovo trunk. Senza `auth_mode` è con registrazione come in Fase 0, e
/// allora `username` e `password` sono obbligatori; con `Ip` sono ignorati.
/// `caller_id` vuoto equivale ad assente. `Debug` oscura la password.
#[derive(Clone, PartialEq, Eq)]
pub struct NewTrunk {
    pub name: String,
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub auth_mode: Option<TrunkAuthMode>,
    pub caller_id: Option<String>,
}

/// Modifica di un trunk: `auth_mode` e `caller_id` assenti lasciano i valori
/// memorizzati, `caller_id` vuoto toglie il CallerID; credenziali come in
/// [`NewTrunk`], secondo la modalità risultante. `Debug` oscura la
/// password.
#[derive(Clone, PartialEq, Eq)]
pub struct TrunkChanges {
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub auth_mode: Option<TrunkAuthMode>,
    pub caller_id: Option<String>,
}

/// Al posto della password in `Debug`: dice solo se c'è.
pub(crate) fn hidden_password(password: &Option<String>) -> &'static str {
    match password {
        Some(_) => "<oscurata>",
        None => "<assente>",
    }
}

impl std::fmt::Debug for NewTrunk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewTrunk")
            .field("name", &self.name)
            .field("display_name", &self.display_name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &hidden_password(&self.password))
            .field("auth_mode", &self.auth_mode)
            .field("caller_id", &self.caller_id)
            .finish()
    }
}

impl std::fmt::Debug for TrunkChanges {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrunkChanges")
            .field("display_name", &self.display_name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &hidden_password(&self.password))
            .field("auth_mode", &self.auth_mode)
            .field("caller_id", &self.caller_id)
            .finish()
    }
}

/// Credenziali da passare al dominio: con registrazione devono esserci
/// entrambe (422), con `Ip` non contano.
fn credentials(
    auth_mode: TrunkAuthMode,
    username: Option<String>,
    password: Option<String>,
) -> Result<(String, String), ServiceError> {
    let missing = |field| ServiceError::Invalid {
        field,
        message: "username e password sono obbligatori per un trunk con registrazione".to_string(),
    };
    match (auth_mode, username, password) {
        (TrunkAuthMode::Ip, _, _) => Ok((String::new(), String::new())),
        (TrunkAuthMode::Registration, Some(username), Some(password)) => Ok((username, password)),
        (TrunkAuthMode::Registration, None, _) => Err(missing("username")),
        (TrunkAuthMode::Registration, Some(_), None) => Err(missing("password")),
    }
}

/// Errore di formato del campo `field` (400 come in Fase 0).
fn at(field: &'static str) -> impl Fn(TelephonyError) -> ServiceError {
    move |error| ServiceError::from_validation(error, field, true)
}

/// Valida i campi nello stesso ordine del dominio (nome, poi
/// `checked_credentials` in `yggdrasil-telephony/src/trunk.rs`: host,
/// CallerID, username, password), con il campo responsabile.
fn check_fields(
    name: &str,
    host: &str,
    username: &str,
    password: &str,
    options: &TrunkOptions,
) -> Result<(), ServiceError> {
    validate_identifier(name).map_err(at("name"))?;
    validate_trunk_host(host, options.auth_mode).map_err(at("host"))?;
    if let Some(caller_id) = &options.caller_id {
        validate_caller_id(caller_id).map_err(at("caller_id"))?;
    }
    if options.auth_mode == TrunkAuthMode::Registration {
        validate_config_value(username).map_err(at("username"))?;
        validate_config_value(password).map_err(at("password"))?;
    }
    Ok(())
}

/// Trunk che occupano `host` per il trunk `name` del tenant `tenant`,
/// secondo `scope` (vedi `ensure_host_available`). Usato anche
/// all'approvazione (`services::platform_trunks`).
pub(crate) async fn host_holders(
    state: &AppState,
    tenant: &TenantSlug,
    name: &str,
    host: &str,
    auth_mode: TrunkAuthMode,
    scope: HostScope,
) -> Result<Vec<domain::HostHolder>, ServiceError> {
    ensure_host_available(&state.mongo, tenant, name, host, auth_mode, scope)
        .await
        .map_err(ServiceError::internal)
}

/// `HostUnavailable` se l'host è occupato per una scrittura del tenant. Il
/// messaggio non nomina né il tenant né il trunk che usano l'host.
async fn check_host(
    state: &AppState,
    tenant: &TenantSlug,
    name: &str,
    host: &str,
    auth_mode: TrunkAuthMode,
) -> Result<(), ServiceError> {
    let holders =
        host_holders(state, tenant, name, host, auth_mode, HostScope::TenantWrite).await?;
    if holders.is_empty() {
        Ok(())
    } else {
        Err(ServiceError::HostUnavailable {
            message: host_unavailable_message(host),
        })
    }
}

/// Errore di scrittura del dominio dopo i controlli: `AlreadyExists` è il
/// nome già usato; un valore non valido qui non dovrebbe arrivare (i campi
/// sono già validati) e resta attribuito al nome.
fn write_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate { field: "name" },
        TelephonyError::Modified => ServiceError::Modified,
        error => ServiceError::from_validation(error, "name", true),
    }
}

pub async fn list_trunks(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<TrunkInfo>, ServiceError> {
    let trunks = domain::list_trunks(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(trunks.into_iter().map(TrunkInfo::from).collect())
}

pub async fn get_trunk(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<TrunkInfo, ServiceError> {
    domain::find_trunk(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .map(TrunkInfo::from)
        .ok_or(ServiceError::NotFound)
}

pub async fn create_trunk(
    state: &AppState,
    tenant: &TenantContext,
    input: NewTrunk,
) -> Result<TrunkInfo, ServiceError> {
    let options = TrunkOptions {
        auth_mode: input.auth_mode.unwrap_or_default(),
        caller_id: non_empty(input.caller_id),
    };
    let (username, password) = credentials(options.auth_mode, input.username, input.password)?;
    // `new` è riservato (pagina di creazione della UI): solo in creazione,
    // il nome non cambia. Prima degli altri campi, come il nome in
    // `check_fields`.
    validate_name(&input.name).map_err(at("name"))?;
    // Un input non valido risponde senza scandire i trunk della piattaforma.
    check_fields(&input.name, &input.host, &username, &password, &options)?;
    check_host(
        state,
        &tenant.slug,
        &input.name,
        &input.host,
        options.auth_mode,
    )
    .await?;
    let trunk = domain::create_trunk_with_options(
        &tenant.db,
        &input.name,
        &input.display_name,
        &input.host,
        input.port,
        &username,
        &password,
        &options,
    )
    .await
    .map_err(write_error)?;
    crate::security::trunk_dns::resolve_before_generation(state).await;
    regenerate_and_reload(state).await?;
    Ok(TrunkInfo::from(trunk))
}

pub async fn update_trunk(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    changes: TrunkChanges,
) -> Result<(), ServiceError> {
    let current = domain::find_trunk(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let options = TrunkOptions {
        auth_mode: changes.auth_mode.unwrap_or(current.auth_mode),
        caller_id: match changes.caller_id {
            Some(caller_id) => non_empty(Some(caller_id)),
            None => current.caller_id.clone(),
        },
    };
    let (username, password) = credentials(options.auth_mode, changes.username, changes.password)?;
    check_fields(name, &changes.host, &username, &password, &options)?;
    check_host(state, &tenant.slug, name, &changes.host, options.auth_mode).await?;
    // Scrittura condizionata al trunk letto sopra: se host, porta o modo
    // sono cambiati nel frattempo (o il trunk è sparito), `Modified`.
    domain::update_trunk_with_options_from(
        &tenant.db,
        &current,
        &changes.display_name,
        &changes.host,
        changes.port,
        &username,
        &password,
        &options,
    )
    .await
    .map_err(write_error)?;
    crate::security::trunk_dns::resolve_before_generation(state).await;
    regenerate_and_reload(state).await
}

/// Il tenant chiede di nuovo l'approvazione di un trunk `ip` rifiutato:
/// torna in attesa, motivo tolto. `NotFound` se il trunk non esiste,
/// `Invalid` sul campo `approval` se non è un trunk `ip` rifiutato.
pub async fn request_approval(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<(), ServiceError> {
    let requested = domain::request_trunk_approval(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?;
    if !requested {
        domain::find_trunk(&tenant.db, name)
            .await
            .map_err(ServiceError::internal)?
            .ok_or(ServiceError::NotFound)?;
        return Err(ServiceError::Invalid {
            field: "approval",
            message: "solo un trunk per IP rifiutato può chiedere di nuovo l'approvazione"
                .to_string(),
        });
    }
    regenerate_and_reload(state).await
}

/// `InUse` con i nomi delle rotte (in uscita e in entrata) che usano il
/// trunk.
pub async fn delete_trunk(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<(), ServiceError> {
    let deleted = delete_unless_in_use(
        || domain::delete_trunk(&tenant.db, name),
        || routes_using_trunk(&tenant.db, name),
    )
    .await?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    // L'host del trunk cancellato esce subito dalle zone implicite fidate.
    crate::security::trunk_dns::resolve_before_generation(state).await;
    regenerate_and_reload(state).await
}

/// Sostituisce il listino del trunk (vuoto: nessun listino). Prefisso non
/// valido o ripetuto, importo oltre il massimo: `Invalid` sul campo
/// `tariff` (422, come per i campi nuovi di rotte e orari).
pub async fn set_tariff(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    tariff: &[TariffLine],
) -> Result<(), ServiceError> {
    let updated = domain::set_trunk_tariff(&tenant.db, name, tariff)
        .await
        .map_err(|error| ServiceError::from_validation(error, "tariff", false))?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Imposta (1–1000) o toglie (`None`) il limite di chiamate contemporanee
/// del trunk. Fuori intervallo: `Invalid` sul campo `max_channels` (422).
pub async fn set_limit(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    limit: Option<u32>,
) -> Result<(), ServiceError> {
    let updated = domain::set_trunk_limit(&tenant.db, name, limit)
        .await
        .map_err(|error| ServiceError::from_validation(error, "max_channels", false))?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Imposta l'opzione «accetta numeri non miei»: decide con quale numero
/// escono le chiamate rinviate fuori.
pub async fn set_foreign_cli(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    accepts: bool,
) -> Result<(), ServiceError> {
    let updated = domain::set_trunk_foreign_cli(&tenant.db, name, accepts)
        .await
        .map_err(ServiceError::internal)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}
