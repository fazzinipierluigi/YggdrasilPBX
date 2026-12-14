//! Registrazioni e opzioni «Registra» del canale locale.
//!
//! Chiamano direttamente i servizi (`services::recordings`, rotte, code,
//! interni, sale), gli stessi delle API REST: nessuna seconda logica. I
//! permessi sono quelli delle rotte REST, controllati sulla sessione del
//! canale:
//!
//! - elenco e dettaglio delle registrazioni: `CallRecordings: Lettura`;
//! - cancellazione: `CallRecordings: Scrittura`;
//! - opzioni di un oggetto: il permesso dell'oggetto (`Lettura` per
//!   leggerle, `Scrittura` per cambiarle); decidere di registrare non dà
//!   accesso ai file.
//!
//! I numeri esterni sono completi solo con `PersonalData: Lettura`; il
//! mascheramento lo fa il servizio. Nessun audio passa di qui.

use crate::services::{
    ServiceError, conferences, extensions, queues, recordings as service, regenerate_and_reload,
    routes,
};
use crate::tenant::TenantContext;
use crate::ui_cdr::PERSONAL_DATA_LETTURA;
use crate::ui_manage::{TenantGuard, tenant_guard};
use serde::Serialize;
use serde_json::Value;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::conference as conference_domain;
use yggdrasil_telephony::extension::set_extension_record;
use yggdrasil_telephony::queue as queue_domain;
use yggdrasil_telephony::recording::{ExtensionRecordMode, RecordOption, RecordingQuery};
use yggdrasil_tui::{
    ManageError, Op, RecordOptions, RecordOptionsView, RecordTarget, RecordingsOverview,
};
use yggdrasil_ui::server::{ACCESS_DENIED, NOT_FOUND, SERVICE_UNAVAILABLE};

const fn permission(module: Module, level: Level) -> RequiredPermission {
    RequiredPermission { module, level }
}

pub const RECORDINGS_LETTURA: RequiredPermission =
    permission(Module::CallRecordings, Level::Lettura);
pub const RECORDINGS_SCRITTURA: RequiredPermission =
    permission(Module::CallRecordings, Level::Scrittura);

/// Permesso dell'oggetto per leggere (`write` falso) o cambiare le sue
/// opzioni di registrazione: lo stesso delle rotte REST dell'oggetto.
fn object_permission(target: RecordTarget, write: bool) -> RequiredPermission {
    let module = match target {
        RecordTarget::InboundRoute | RecordTarget::OutboundRoute => Module::Routes,
        RecordTarget::Queue => Module::Queues,
        RecordTarget::Extension => Module::Extensions,
        RecordTarget::Room => Module::Conferences,
    };
    let read = match target {
        RecordTarget::Room => Level::Elenco,
        _ => Level::Lettura,
    };
    permission(module, if write { Level::Scrittura } else { read })
}

/// Messaggio mostrato per un errore del servizio.
fn service_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::NotFound => ManageError::general(NOT_FOUND),
        ServiceError::FileMissing { message } | ServiceError::Unavailable { message } => {
            ManageError::general(&message)
        }
        ServiceError::Invalid { message, .. } => ManageError::general(&message),
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

fn json<T: Serialize>(result: Result<T, ServiceError>) -> Result<Value, ManageError> {
    let value = result.map_err(service_error)?;
    serde_json::to_value(value).map_err(|_| ManageError::general(SERVICE_UNAVAILABLE))
}

/// Opzione di una rotta o di una coda dalle opzioni della TUI.
fn record_option(options: &RecordOptions) -> RecordOption {
    let sound = options.announce_sound.trim();
    RecordOption {
        enabled: options.enabled,
        announce: options.announce,
        announce_sound: (!sound.is_empty()).then(|| sound.to_string()),
    }
}

fn mode(value: &str) -> Result<ExtensionRecordMode, ManageError> {
    match value {
        "none" => Ok(ExtensionRecordMode::None),
        "inbound" => Ok(ExtensionRecordMode::Inbound),
        "outbound" => Ok(ExtensionRecordMode::Outbound),
        "all" => Ok(ExtensionRecordMode::All),
        _ => Err(ManageError::at("record_mode", "Valore non valido")),
    }
}

fn mode_name(mode: ExtensionRecordMode) -> &'static str {
    match mode {
        ExtensionRecordMode::None => "none",
        ExtensionRecordMode::Inbound => "inbound",
        ExtensionRecordMode::Outbound => "outbound",
        ExtensionRecordMode::All => "all",
    }
}

fn from_record(record: &RecordOption) -> RecordOptions {
    RecordOptions {
        enabled: record.enabled,
        announce: record.announce,
        announce_sound: record.announce_sound.clone().unwrap_or_default(),
        ..RecordOptions::default()
    }
}

/// Esegue un'operazione di registrazioni per il tenant `t`.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    match op {
        Op::RecordingsList => {
            let guard = tenant_guard(&t, Some(RECORDINGS_LETTURA)).await?;
            let (state, tenant) = (&guard.state, &guard.ctx);
            let visible = guard.allowed(PERSONAL_DATA_LETTURA);
            let page = service::list(state, tenant, RecordingQuery::default(), 0, visible)
                .await
                .map_err(service_error)?;
            let settings = service::settings_get(state, tenant)
                .await
                .map_err(service_error)?;
            let overview = serde_json::json!({
                "recordings": page.recordings,
                "has_more": page.has_more,
                "used_bytes": page.used_bytes,
                "retention_days": settings.retention_days,
                "announce_sound": settings.announce_sound,
            });
            // La forma è quella che la TUI legge.
            debug_assert!(serde_json::from_value::<RecordingsOverview>(overview.clone()).is_ok());
            Ok(overview)
        }
        Op::RecordingGet { id } => {
            let guard = tenant_guard(&t, Some(RECORDINGS_LETTURA)).await?;
            let (state, tenant) = (&guard.state, &guard.ctx);
            let visible = guard.allowed(PERSONAL_DATA_LETTURA);
            json(service::get(state, tenant, &id, visible).await)
        }
        Op::RecordingDelete { id } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(RECORDINGS_SCRITTURA)).await?;
            json(service::delete(&state, &tenant, &id, &user.user_id).await)
        }
        Op::RecordOptionsGet { target, key } => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(object_permission(target, false))).await?;
            json(options_get(&state, &tenant, target, &key).await)
        }
        Op::RecordOptionsSet {
            target,
            key,
            options,
        } => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(object_permission(target, true))).await?;
            json(options_set(&state, &tenant, target, &key, &options).await)
        }
        Op::RecordedSave {
            save,
            target,
            key,
            options,
        } => {
            // Solo un salvataggio del tenant, mai un altro `RecordedSave`.
            if save.is_platform() || matches!(*save, Op::RecordedSave { .. }) {
                return Err(ManageError::general(ACCESS_DENIED));
            }
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(object_permission(target, true))).await?;
            // Prima i controlli: un errore delle opzioni non deve arrivare
            // dopo un salvataggio riuscito.
            validate(&tenant, target, &key, &options).await?;
            let saved = Box::pin(super::dispatch::run(*save, t)).await?;
            options_set(&state, &tenant, target, &key, &options)
                .await
                .map_err(|_| ManageError::general(SAVED_WITHOUT_OPTIONS))?;
            Ok(saved)
        }
        // Le altre operazioni non passano da qui.
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}

/// Il salvataggio è riuscito e le opzioni no (per esempio l'oggetto è sparito
/// nel frattempo): l'utente riprova.
const SAVED_WITHOUT_OPTIONS: &str =
    "Salvato, ma le opzioni di registrazione no: riprova a salvare.";
const INVALID_SOUND: &str =
    "Nome dell'audio dell'avviso non valido: al massimo 64 caratteri, senza caratteri di controllo";

/// Controlli sulle opzioni, con le regole del servizio (il dominio per la
/// sala, il valore della regola per l'interno), prima di salvare altro.
async fn validate(
    tenant: &TenantContext,
    target: RecordTarget,
    key: &str,
    options: &RecordOptions,
) -> Result<(), ManageError> {
    let sound = options.announce_sound.trim();
    if sound.chars().count() > 64 || sound.chars().any(char::is_control) {
        return Err(ManageError::at("record_announce_sound", INVALID_SOUND));
    }
    match target {
        RecordTarget::Extension => mode(&options.mode).map(|_| ()),
        RecordTarget::Room => {
            let room = conference_domain::find_room(&tenant.db, key)
                .await
                .map_err(|_| ManageError::general(SERVICE_UNAVAILABLE))?
                .ok_or_else(|| ManageError::general(NOT_FOUND))?;
            conference_domain::room_validation(&room)
                .map_err(|error| ManageError::general(&error.to_string()))
        }
        _ => Ok(()),
    }
}

async fn options_get(
    state: &crate::tenant::AppState,
    tenant: &TenantContext,
    target: RecordTarget,
    key: &str,
) -> Result<RecordOptionsView, ServiceError> {
    let options = match target {
        RecordTarget::InboundRoute => {
            from_record(&routes::get_inbound_route(state, tenant, key).await?.record)
        }
        RecordTarget::OutboundRoute => {
            from_record(&routes::get_outbound_route(state, tenant, key).await?.record)
        }
        RecordTarget::Queue => from_record(&queues::get_queue(state, tenant, key).await?.record),
        RecordTarget::Extension => {
            let extension = extensions::get_extension(state, tenant, key).await?;
            RecordOptions {
                mode: mode_name(extension.record_mode).to_string(),
                on_demand: extension.record_on_demand,
                ..RecordOptions::default()
            }
        }
        RecordTarget::Room => {
            let room = conferences::get(state, tenant, key).await?;
            RecordOptions {
                enabled: room.record,
                announce_sound: room.record_announce_sound.unwrap_or_default(),
                ..RecordOptions::default()
            }
        }
    };
    let settings = service::settings_get(state, tenant).await?;
    Ok(RecordOptionsView {
        options,
        announce_missing: settings.announce_sound.as_deref().is_none_or(str::is_empty),
    })
}

async fn options_set(
    state: &crate::tenant::AppState,
    tenant: &TenantContext,
    target: RecordTarget,
    key: &str,
    options: &RecordOptions,
) -> Result<(), ServiceError> {
    match target {
        RecordTarget::InboundRoute => {
            routes::set_inbound_record(state, tenant, key, record_option(options)).await
        }
        RecordTarget::OutboundRoute => {
            routes::set_outbound_record(state, tenant, key, record_option(options)).await
        }
        RecordTarget::Queue => {
            let queue = queue_domain::find_queue(&tenant.db, key)
                .await
                .map_err(ServiceError::internal)?
                .ok_or(ServiceError::NotFound)?;
            let mut settings = queues::QueueSettings::from(queue);
            settings.record = Some(record_option(options));
            queues::update_queue_settings(state, tenant, key, settings).await
        }
        RecordTarget::Extension => {
            let mode = mode(&options.mode).map_err(|_| ServiceError::Invalid {
                field: "record_mode",
                message: "Valore non valido".to_string(),
            })?;
            if !set_extension_record(&tenant.db, key, Some(mode), Some(options.on_demand))
                .await
                .map_err(ServiceError::internal)?
            {
                return Err(ServiceError::NotFound);
            }
            regenerate_and_reload(state).await
        }
        RecordTarget::Room => {
            let mut room = conference_domain::find_room(&tenant.db, key)
                .await
                .map_err(ServiceError::internal)?
                .ok_or(ServiceError::NotFound)?;
            let sound = options.announce_sound.trim();
            room.record = options.enabled;
            room.record_announce_sound = (!sound.is_empty()).then(|| sound.to_string());
            if !conference_domain::update_room(&tenant.db, &room)
                .await
                .map_err(ServiceError::internal)?
            {
                return Err(ServiceError::NotFound);
            }
            regenerate_and_reload(state).await
        }
    }
}
