//! Backend delle server function delle registrazioni
//! (`yggdrasil_ui::server::recordings`, Fase 2, pezzo 6): controllo
//! d'accesso sul tenant dell'argomento, poi i servizi delle API REST
//! (`services::recordings`, `services::routes`, `services::queues`,
//! `services::extensions`). Qui si traducono solo i moduli e gli errori.
//!
//! L'audio non passa da qui: il lettore e il download del pannello usano le
//! rotte REST (`/{tenant}/recordings/{id}/audio` e `…/download`), che
//! controllano `CallRecordings: Lettura` e scrivono l'audit con l'utente
//! della sessione. Le opzioni «Registra» di rotte, code, interni e sale si
//! cambiano con il permesso dell'oggetto, non con quello delle registrazioni:
//! decidere di registrare non dà accesso ai file.

use crate::services::conferences::{self, RoomInput};
use crate::services::extensions::{self, ExtensionOptions};
use crate::services::recordings::{self as service, RecordingView};
use crate::services::{ServiceError, queues, routes, sounds};
use crate::tenant::{AppState, TenantContext};
use crate::ui_call_apps::{SOUNDS_ELENCO, parse_payload};
use crate::ui_cdr::{PERSONAL_DATA_LETTURA, day_start};
use crate::ui_extensions::{EXTENSIONS_LETTURA, EXTENSIONS_SCRITTURA};
use crate::ui_manage::{
    Entity, TenantGuard, fail, redirect_to, rejected_field, tenant_guard, with_status,
};
use crate::ui_queues::{QUEUES_LETTURA, QUEUES_SCRITTURA};
use crate::ui_routes::{ROUTES_LETTURA, ROUTES_SCRITTURA};
use crate::ui_voicemail::{CONFERENCES_ELENCO, CONFERENCES_SCRITTURA};
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::conference::find_room;
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::queue::find_queue;
use yggdrasil_telephony::recording::{
    self, ExtensionRecordMode, RecordOption, RecordingOriginKind, RecordingQuery,
};
use yggdrasil_ui::recordings::{origin_text, retention_error};
use yggdrasil_ui::server::{
    self as ui, CdrRecordingRef, ManageError, ManageFuture, RecordOptionForm, RecordOptionView,
    RecordingRow, RecordingSettingsView, RecordingsBackend, RecordingsQuery, RecordingsView,
};

const fn permission(module: Module, level: Level) -> RequiredPermission {
    RequiredPermission { module, level }
}

pub const CALL_RECORDINGS_LETTURA: RequiredPermission =
    permission(Module::CallRecordings, Level::Lettura);
pub const CALL_RECORDINGS_SCRITTURA: RequiredPermission =
    permission(Module::CallRecordings, Level::Scrittura);

pub const BACKEND: RecordingsBackend = RecordingsBackend {
    recordings_list,
    recording_delete,
    recording_settings_get,
    recording_retention_preview,
    recording_settings_save,
    cdr_call_recordings,
    record_route_get,
    record_route_save,
    record_queue_get,
    record_queue_save,
    record_extension_get,
    record_extension_save,
    record_room_get,
    record_room_save,
};

/// Tipi di origine ammessi dal filtro.
const ORIGINS: [RecordingOriginKind; 6] = [
    RecordingOriginKind::InboundRoute,
    RecordingOriginKind::OutboundRoute,
    RecordingOriginKind::Queue,
    RecordingOriginKind::Extension,
    RecordingOriginKind::OnDemand,
    RecordingOriginKind::Conference,
];

/// Errore di un servizio delle registrazioni: i giorni di conservazione
/// fuori intervallo hanno il loro testo, il resto la traduzione comune.
fn service_error(error: ServiceError, entity: Entity) -> ManageError {
    match &error {
        ServiceError::Invalid {
            field: "retention_days",
            ..
        } => with_status(
            error.status(),
            ManageError::at("retention_days", ui::INVALID_RECORDING_RETENTION),
        ),
        _ => fail(error, entity),
    }
}

/// Ora locale `AAAA-MM-GG hh:mm:ss` di un istante in millisecondi, nel fuso
/// di sistema come il registro chiamate.
pub(crate) fn local_time(ms: i64) -> String {
    match jiff::Timestamp::from_millisecond(ms) {
        Ok(timestamp) => timestamp
            .to_zoned(jiff::tz::TimeZone::system())
            .strftime("%Y-%m-%d %H:%M:%S")
            .to_string(),
        Err(_) => String::new(),
    }
}

/// Gli audio della libreria, solo a chi ha `Sounds: Elenco`.
async fn library_sounds(guard: &TenantGuard) -> Result<Option<Vec<String>>, ManageError> {
    if !guard.allowed(SOUNDS_ELENCO) {
        return Ok(None);
    }
    let list = sounds::list(&guard.state, &guard.ctx)
        .await
        .map_err(|error| fail(error, Entity::Settings))?;
    Ok(Some(list.into_iter().map(|sound| sound.name).collect()))
}

async fn settings_view(guard: &TenantGuard) -> Result<RecordingSettingsView, ManageError> {
    let settings = service::settings_get(&guard.state, &guard.ctx)
        .await
        .map_err(|error| fail(error, Entity::Settings))?;
    Ok(RecordingSettingsView {
        retention_days: u32::from(settings.retention_days),
        announce_sound: settings.announce_sound.unwrap_or_default(),
        sounds: library_sounds(guard).await?,
    })
}

/// Filtro del servizio dai campi della pagina. Il Paese predefinito e il
/// permesso sui numeri esterni li mette lo strato di servizio.
fn recording_query(query: &RecordingsQuery) -> Result<RecordingQuery, ManageError> {
    let number = query.number.trim();
    let extension = query.extension.trim();
    let from =
        day_start(&query.from, false).map_err(|()| rejected_field("from", ui::INVALID_DATE))?;
    let to = day_start(&query.to, true).map_err(|()| rejected_field("to", ui::INVALID_DATE))?;
    let origin = match query.origin.trim() {
        "" => None,
        value => Some(
            ORIGINS
                .iter()
                .copied()
                .find(|kind| kind.as_storage_str() == value)
                .ok_or_else(|| rejected_field("origin", ui::INVALID_VALUE))?,
        ),
    };
    Ok(RecordingQuery {
        from,
        to,
        number: (!number.is_empty()).then(|| number.to_string()),
        numbers_allowed: false,
        default_country: String::new(),
        extension: (!extension.is_empty()).then(|| extension.to_string()),
        origin,
    })
}

fn row(view: RecordingView) -> RecordingRow {
    RecordingRow {
        origin: origin_text(view.origin.kind().as_storage_str(), view.origin.subject()),
        started: local_time(view.started_ms),
        id: view.id,
        linkedid: view.linkedid,
        duration_s: view.duration_s,
        size_bytes: view.size_bytes,
        caller: view.caller,
        called: view.called,
        missing: view.missing,
    }
}

fn recordings_list(tenant: String, query: RecordingsQuery) -> ManageFuture<RecordingsView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CALL_RECORDINGS_LETTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let numbers_visible = guard.allowed(PERSONAL_DATA_LETTURA);
        let filter = recording_query(&query)?;
        let page = service::list(state, context, filter, query.page, numbers_visible)
            .await
            .map_err(|error| fail(error, Entity::Settings))?;
        Ok(RecordingsView {
            rows: page.recordings.into_iter().map(row).collect(),
            page: query.page,
            has_more: page.has_more,
            used_bytes: page.used_bytes,
            numbers_visible,
            settings: settings_view(&guard).await?,
        })
    })
}

fn recording_delete(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CALL_RECORDINGS_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        service::delete(&state, &context, &id, &user)
            .await
            .map_err(|error| fail(error, Entity::Settings))?;
        redirect_to(&format!(
            "/{}/admin/recordings?eliminata=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn recording_settings_get(tenant: String) -> ManageFuture<RecordingSettingsView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CALL_RECORDINGS_LETTURA)).await?;
        settings_view(&guard).await
    })
}

/// I giorni di conservazione, rifiutati con il loro testo se fuori da 1-3650.
fn checked_days(days: u32) -> Result<(), ManageError> {
    match retention_error(&days.to_string()) {
        Some(message) => Err(rejected_field("retention_days", message)),
        None => Ok(()),
    }
}

fn recording_retention_preview(tenant: String, days: u32) -> ManageFuture<u64> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CALL_RECORDINGS_SCRITTURA)).await?;
        checked_days(days)?;
        service::retention_preview(&state, &context, days)
            .await
            .map_err(|error| service_error(error, Entity::Settings))
    })
}

/// L'audio `name` esiste nella libreria del tenant (vuoto: nessun audio).
async fn check_sound(
    state: &AppState,
    context: &TenantContext,
    name: &str,
) -> Result<Option<String>, ManageError> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(None);
    }
    match sounds::get(state, context, name).await {
        Ok(_) => Ok(Some(name.to_string())),
        Err(ServiceError::NotFound) => {
            Err(rejected_field("announce_sound", ui::MISSING_ANNOUNCE_SOUND))
        }
        Err(error) => Err(fail(error, Entity::Settings)),
    }
}

fn recording_settings_save(tenant: String, days: u32, announce_sound: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CALL_RECORDINGS_SCRITTURA)).await?;
        checked_days(days)?;
        let sound = check_sound(&state, &context, &announce_sound).await?;
        service::update_settings(&state, &context, days, Some(sound.unwrap_or_default()))
            .await
            .map_err(|error| service_error(error, Entity::Settings))?;
        Ok(())
    })
}

fn cdr_call_recordings(tenant: String, call_id: String) -> ManageFuture<Vec<CdrRecordingRef>> {
    Box::pin(async move {
        let TenantGuard { ctx: context, .. } =
            tenant_guard(&tenant, Some(CALL_RECORDINGS_LETTURA)).await?;
        let list = recording::recordings_of_call(&context.db, &call_id)
            .await
            .map_err(|error| fail(ServiceError::internal(error), Entity::Settings))?;
        Ok(list
            .into_iter()
            .map(|meta| CdrRecordingRef {
                origin: origin_text(meta.origin.kind().as_storage_str(), meta.origin.subject()),
                id: meta.id,
                duration_s: meta.duration_s,
                missing: meta.missing,
            })
            .collect())
    })
}

// --- Opzione «Registra» -----------------------------------------------------

/// Il modulo di una rotta o di una coda dall'opzione salvata.
fn form_from(record: &RecordOption) -> RecordOptionForm {
    RecordOptionForm {
        enabled: record.enabled,
        announce: record.announce,
        announce_sound: record.announce_sound.clone().unwrap_or_default(),
        ..RecordOptionForm::default()
    }
}

/// L'opzione dal modulo, con l'audio controllato nella libreria.
async fn record_from(
    state: &AppState,
    context: &TenantContext,
    form: &RecordOptionForm,
) -> Result<RecordOption, ManageError> {
    Ok(RecordOption {
        enabled: form.enabled,
        announce: form.announce,
        announce_sound: check_sound(state, context, &form.announce_sound).await?,
    })
}

/// Vista della scheda: il modulo, se il tenant ha scelto l'audio
/// dell'avviso e gli audio della libreria.
async fn option_view(
    guard: &TenantGuard,
    form: RecordOptionForm,
) -> Result<RecordOptionView, ManageError> {
    let settings = service::settings_get(&guard.state, &guard.ctx)
        .await
        .map_err(|error| fail(error, Entity::Settings))?;
    Ok(RecordOptionView {
        form,
        tenant_sound_set: settings.announce_sound.is_some(),
        sounds: library_sounds(guard).await?,
    })
}

fn mode_value(mode: ExtensionRecordMode) -> &'static str {
    match mode {
        ExtensionRecordMode::None => "none",
        ExtensionRecordMode::Inbound => "inbound",
        ExtensionRecordMode::Outbound => "outbound",
        ExtensionRecordMode::All => "all",
    }
}

fn mode_from(value: &str) -> Result<ExtensionRecordMode, ManageError> {
    match value {
        "none" => Ok(ExtensionRecordMode::None),
        "inbound" => Ok(ExtensionRecordMode::Inbound),
        "outbound" => Ok(ExtensionRecordMode::Outbound),
        "all" => Ok(ExtensionRecordMode::All),
        _ => Err(rejected_field("mode", ui::INVALID_RECORD_MODE)),
    }
}

fn record_route_get(
    tenant: String,
    direction: String,
    name: String,
) -> ManageFuture<RecordOptionView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ROUTES_LETTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let record = match direction.as_str() {
            "inbound" => routes::get_inbound_route(state, context, &name)
                .await
                .map(|route| route.record)
                .map_err(|error| fail(error, Entity::InboundRoute))?,
            "outbound" => routes::get_outbound_route(state, context, &name)
                .await
                .map(|route| route.record)
                .map_err(|error| fail(error, Entity::OutboundRoute))?,
            _ => return Err(rejected_field("direction", ui::INVALID_DIRECTION)),
        };
        option_view(&guard, form_from(&record)).await
    })
}

fn record_route_save(
    tenant: String,
    direction: String,
    name: String,
    payload: String,
) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(ROUTES_SCRITTURA)).await?;
        let form: RecordOptionForm = parse_payload(&payload)?;
        let record = record_from(&state, &context, &form).await?;
        match direction.as_str() {
            "inbound" => routes::set_inbound_record(&state, &context, &name, record)
                .await
                .map_err(|error| fail(error, Entity::InboundRoute)),
            "outbound" => routes::set_outbound_record(&state, &context, &name, record)
                .await
                .map_err(|error| fail(error, Entity::OutboundRoute)),
            _ => Err(rejected_field("direction", ui::INVALID_DIRECTION)),
        }
    })
}

fn record_queue_get(tenant: String, number: String) -> ManageFuture<RecordOptionView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(QUEUES_LETTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let queue = queues::get_queue(state, context, &number)
            .await
            .map_err(|error| fail(error, Entity::Queue))?;
        option_view(&guard, form_from(&queue.record)).await
    })
}

fn record_queue_save(tenant: String, number: String, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(QUEUES_SCRITTURA)).await?;
        let form: RecordOptionForm = parse_payload(&payload)?;
        let record = record_from(&state, &context, &form).await?;
        let current = find_queue(&context.db, &number)
            .await
            .map_err(|error| fail(ServiceError::internal(error), Entity::Queue))?
            .ok_or_else(|| fail(ServiceError::NotFound, Entity::Queue))?;
        // Tutti gli altri campi restano quelli salvati.
        let mut settings = queues::QueueSettings::from(current);
        settings.record = Some(record);
        queues::update_queue_settings(&state, &context, &number, settings)
            .await
            .map_err(|error| fail(error, Entity::Queue))
    })
}

fn record_extension_get(tenant: String, number: String) -> ManageFuture<RecordOptionView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(EXTENSIONS_LETTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let extension = crate::services::extensions::get_extension(state, context, &number)
            .await
            .map_err(|error| fail(error, Entity::Extension))?;
        let form = RecordOptionForm {
            mode: mode_value(extension.record_mode).to_string(),
            on_demand: extension.record_on_demand,
            ..RecordOptionForm::default()
        };
        option_view(&guard, form).await
    })
}

fn record_extension_save(tenant: String, number: String, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        let form: RecordOptionForm = parse_payload(&payload)?;
        let mode = mode_from(&form.mode)?;
        let current = find_extension(&context.db, &number)
            .await
            .map_err(|error| fail(ServiceError::internal(error), Entity::Extension))?
            .ok_or_else(|| fail(ServiceError::NotFound, Entity::Extension))?;
        // Tutti gli altri campi restano quelli salvati; il servizio valida,
        // scrive e rigenera la configurazione.
        let options = ExtensionOptions {
            class_of_service: current.class_of_service,
            max_devices: current.max_devices,
            mobile: current.mobile,
            hot_desk: current.hot_desk,
            can_record_sounds: None,
            record_mode: Some(mode),
            record_on_demand: Some(form.on_demand),
            allowed_networks: None,
        };
        extensions::set_options(&state, &context, &number, options)
            .await
            .map_err(|error| fail(error, Entity::Extension))
    })
}

fn record_room_get(tenant: String, number: String) -> ManageFuture<RecordOptionView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(CONFERENCES_ELENCO)).await?;
        let context = &guard.ctx;
        let room = find_room(&context.db, &number)
            .await
            .map_err(|error| fail(ServiceError::internal(error), Entity::Settings))?
            .ok_or_else(|| fail(ServiceError::NotFound, Entity::Settings))?;
        let form = RecordOptionForm {
            enabled: room.record,
            announce_sound: room.record_announce_sound.unwrap_or_default(),
            ..RecordOptionForm::default()
        };
        option_view(&guard, form).await
    })
}

fn record_room_save(tenant: String, number: String, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CONFERENCES_SCRITTURA)).await?;
        let form: RecordOptionForm = parse_payload(&payload)?;
        let sound = check_sound(&state, &context, &form.announce_sound).await?;
        let room = find_room(&context.db, &number)
            .await
            .map_err(|error| fail(ServiceError::internal(error), Entity::Settings))?
            .ok_or_else(|| fail(ServiceError::NotFound, Entity::Settings))?;
        // `RoomInput` riparte dai predefiniti per ogni campo che non porta:
        // li porta tutti, uguali a quelli salvati (i PIN assenti restano).
        let input = RoomInput {
            name: room.name,
            user_pin: None,
            admin_pin: None,
            max_members: Some(room.max_members),
            wait_for_admin: room.wait_for_admin,
            end_on_admin_leave: room.end_on_admin_leave,
            muted_on_join: room.muted_on_join,
            announce_count: Some(room.announce_count),
            join_leave_sound: room.join_leave_sound,
            music_class: room.music_class,
            trunk_reachable: room.trunk_reachable,
            record: Some(form.enabled),
            record_announce_sound: Some(sound.unwrap_or_default()),
        };
        conferences::update(&state, &context, &number, input)
            .await
            .map(|_| ())
            .map_err(|error| fail(error, Entity::Settings))
    })
}

// Accessi dichiarati della pagina e delle server function qui sopra.
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::CallRecordings, level: Level::Lettura, operation: "ui.recordings", route: "GET /{tenant}/admin/recordings" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::CallRecordings, level: Level::Lettura, operation: "ui.manage.recordings_list", route: "POST /api/recordings_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::CallRecordings, level: Level::Scrittura, operation: "ui.manage.recording_delete", route: "POST /api/recording_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::CallRecordings, level: Level::Lettura, operation: "ui.manage.recording_settings_get", route: "POST /api/recording_settings_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::CallRecordings, level: Level::Scrittura, operation: "ui.manage.recording_retention_preview", route: "POST /api/recording_retention_preview" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::CallRecordings, level: Level::Scrittura, operation: "ui.manage.recording_settings_save", route: "POST /api/recording_settings_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::CallRecordings, level: Level::Lettura, operation: "ui.manage.cdr_call_recordings", route: "POST /api/cdr_call_recordings" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Routes, level: Level::Lettura, operation: "ui.manage.record_route_get", route: "POST /api/record_route_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Routes, level: Level::Scrittura, operation: "ui.manage.record_route_save", route: "POST /api/record_route_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Queues, level: Level::Lettura, operation: "ui.manage.record_queue_get", route: "POST /api/record_queue_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "ui.manage.record_queue_save", route: "POST /api/record_queue_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Lettura, operation: "ui.manage.record_extension_get", route: "POST /api/record_extension_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.record_extension_save", route: "POST /api/record_extension_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Elenco, operation: "ui.manage.record_room_get", route: "POST /api/record_room_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Conferences, level: Level::Scrittura, operation: "ui.manage.record_room_save", route: "POST /api/record_room_save" }
}
