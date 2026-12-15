//! Backend delle server function di audio, IVR, ring group, operatori delle
//! code e follow-me (`yggdrasil_ui::server::call_apps`): controllo d'accesso
//! sul tenant dell'argomento, poi lo strato di servizio delle API REST.

use crate::services::queues::{self as queue_service, QueueSettings};
use crate::services::{
    ServiceError, cdr, classes, conferences, extensions as extension_service, follow_me, ivrs,
    queue_agents, ring_groups, sounds, trunks, voicemail,
};
use crate::tenant::{AppState, TenantContext};
use crate::ui_extensions::{EXTENSIONS_ELENCO, EXTENSIONS_SCRITTURA};
use crate::ui_manage::{
    Entity, TenantGuard, fail, non_empty, redirect_to, rejected_field, tenant_guard, with_status,
};
use crate::ui_queues::{QUEUES_ELENCO, QUEUES_LETTURA, QUEUES_SCRITTURA};
use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::config_gen::refused_exits_for_number;
use yggdrasil_telephony::follow_me::FollowMeStep;
use yggdrasil_telephony::queue::MusicOnHold;
use yggdrasil_telephony::ring_group::{RingMember, RingStrategy};
use yggdrasil_telephony::route::{Destination, DestinationKind};
use yggdrasil_telephony::settings::SystemLanguage;
use yggdrasil_telephony::sound::SoundOrigin;
use yggdrasil_telephony::voicemail::Greeting;
use yggdrasil_ui::call_apps::{
    MAX_SOUND_FILE, SOUND_IMPORT_DIR, SOUND_IMPORT_UNAVAILABLE, SOUND_INVALID, SOUND_TOO_LARGE,
    in_use_label, sound_file_error, sound_import_name_ok,
};
use yggdrasil_ui::server::{
    self as ui, CallAppRow, CallAppsBackend, DestinationChoices, DestinationOption, FollowMeForm,
    FollowMeStepForm, FollowMeView, IvrDetail, IvrForm, IvrOptionForm, ManageError, ManageFuture,
    QueueAgentRow, QueueAppForm, QueueLiveView, RefusedExit, RingGroupDetail, RingGroupForm,
    RingMemberForm, RuleDestination, SoundRow, SoundState,
};

const fn permission(module: Module, level: Level) -> RequiredPermission {
    RequiredPermission { module, level }
}

pub const SOUNDS_ELENCO: RequiredPermission = permission(Module::Sounds, Level::Elenco);
pub const SOUNDS_SCRITTURA: RequiredPermission = permission(Module::Sounds, Level::Scrittura);
pub const IVR_ELENCO: RequiredPermission = permission(Module::Ivr, Level::Elenco);
pub const IVR_SCRITTURA: RequiredPermission = permission(Module::Ivr, Level::Scrittura);
pub const RING_GROUPS_ELENCO: RequiredPermission = permission(Module::RingGroups, Level::Elenco);
pub const RING_GROUPS_SCRITTURA: RequiredPermission =
    permission(Module::RingGroups, Level::Scrittura);
pub const TRUNKS_SCRITTURA: RequiredPermission = permission(Module::Trunks, Level::Scrittura);
pub const CDR_LETTURA: RequiredPermission = permission(Module::Cdr, Level::Lettura);
pub const CDR_SCRITTURA: RequiredPermission = permission(Module::Cdr, Level::Scrittura);

pub const BACKEND: CallAppsBackend = CallAppsBackend {
    sounds_list,
    sound_get,
    sound_create,
    sound_update,
    sound_delete,
    ivrs_list,
    ivr_get,
    ivr_options,
    ivr_save,
    ivr_delete,
    ring_groups_list,
    ring_group_get,
    ring_group_options,
    ring_group_save,
    ring_group_delete,
    queue_app_get,
    queue_app_options,
    queue_app_save,
    queue_live,
    queue_agent_action,
    follow_me_get,
    follow_me_options,
    follow_me_save,
    follow_me_clear,
    follow_me_set_active,
    trunk_foreign_cli_set,
    tenant_language_get,
    tenant_language_set,
    inbound_route_refused,
};

/// Errore di scrittura sul campo giusto: un giro chiuso va sull'uscita
/// automatica `cycle_field` (Ruling 4), mai il testo del dominio.
pub(crate) fn app_error(error: ServiceError, cycle_field: &'static str) -> ManageError {
    let status = error.status();
    let mapped = match &error {
        ServiceError::Invalid { field, message } | ServiceError::Malformed { field, message } => {
            if message.starts_with("giro chiuso") {
                ManageError::at(cycle_field, ui::DESTINATION_CYCLE)
            } else if *field == "external_class" {
                ManageError::at(field, ui::EXTERNAL_CLASS_REQUIRED)
            } else {
                ManageError::at(field, ui::INVALID_CALL_APP)
            }
        }
        ServiceError::ExternalClassRequired { field } if *field == "external_class" => {
            ManageError::at(field, ui::EXTERNAL_CLASS_REQUIRED)
        }
        ServiceError::ExternalClassRequired { field } => {
            ManageError::at(field, ui::INVALID_CALL_APP)
        }
        ServiceError::ReferenceMissing { field, .. } => {
            ManageError::at(field, ui::MISSING_APP_REFERENCE)
        }
        ServiceError::Duplicate { field } => ManageError::at(field, ui::DUPLICATE_CALL_APP),
        ServiceError::InUse { .. } => ManageError::general(ui::ELEMENT_IN_USE),
        _ => return fail(error, Entity::Settings),
    };
    with_status(status, mapped)
}

pub(crate) fn parse_payload<T: serde::de::DeserializeOwned>(
    payload: &str,
) -> Result<T, ManageError> {
    serde_json::from_str(payload).map_err(|_| rejected_field("payload", ui::INVALID_CALL_APP))
}

fn kind_value(kind: DestinationKind) -> &'static str {
    match kind {
        DestinationKind::Extension => "extension",
        DestinationKind::Queue => "queue",
        DestinationKind::Ivr => "ivr",
        DestinationKind::RingGroup => "ring_group",
        DestinationKind::Sound => "sound",
        DestinationKind::Hangup => "hangup",
        DestinationKind::External => "external",
        DestinationKind::Voicemail => "voicemail",
        DestinationKind::VoicemailMain => "voicemail_main",
        DestinationKind::Conference => "conference",
    }
}

pub(crate) fn to_form(destination: &Destination) -> RuleDestination {
    RuleDestination {
        kind: kind_value(destination.kind).to_string(),
        number: destination.number.clone(),
        priority: destination.priority,
        greeting: destination
            .greeting
            .map(|greeting| greeting_value(greeting).to_string()),
    }
}

/// Valore del saluto nel modulo.
fn greeting_value(greeting: Greeting) -> &'static str {
    match greeting {
        Greeting::Unavailable => "unavailable",
        Greeting::Busy => "busy",
        Greeting::None => "none",
    }
}

pub(crate) fn from_form(form: &RuleDestination, field: &str) -> Result<Destination, ManageError> {
    let kind = match form.kind.as_str() {
        "extension" => DestinationKind::Extension,
        "queue" => DestinationKind::Queue,
        "ivr" => DestinationKind::Ivr,
        "ring_group" => DestinationKind::RingGroup,
        "sound" => DestinationKind::Sound,
        "hangup" => DestinationKind::Hangup,
        "external" => DestinationKind::External,
        "voicemail" => DestinationKind::Voicemail,
        "voicemail_main" => DestinationKind::VoicemailMain,
        "conference" => DestinationKind::Conference,
        _ => return Err(rejected_field(field, ui::INVALID_CALL_APP)),
    };
    let greeting = if kind == DestinationKind::Voicemail {
        match form.greeting.as_deref() {
            None => None,
            Some("unavailable") => Some(Greeting::Unavailable),
            Some("busy") => Some(Greeting::Busy),
            Some("none") => Some(Greeting::None),
            Some(_) => return Err(rejected_field(field, ui::INVALID_CALL_APP)),
        }
    } else {
        None
    };
    let number = if kind == DestinationKind::VoicemailMain {
        String::new()
    } else {
        form.number.trim().to_string()
    };
    Ok(Destination {
        kind,
        number,
        priority: form.priority.filter(|_| kind == DestinationKind::Queue),
        greeting,
    })
}

/// Scelte per l'editor della destinazione: ogni elenco solo a chi vede il
/// modulo.
pub(crate) async fn choices(guard: &TenantGuard) -> Result<DestinationChoices, ManageError> {
    let (state, context) = (&guard.state, &guard.ctx);
    let bad = |error| fail(error, Entity::Settings);
    let option = |number: String, display_name: String| DestinationOption {
        number,
        display_name,
    };
    let extensions = if guard.allowed(EXTENSIONS_ELENCO) {
        let rows = extension_service::list_extensions(state, context)
            .await
            .map_err(bad)?;
        Some(
            rows.into_iter()
                .map(|row| option(row.number, row.display_name))
                .collect(),
        )
    } else {
        None
    };
    let queues = if guard.allowed(QUEUES_ELENCO) {
        let rows = queue_service::list_queues(state, context)
            .await
            .map_err(bad)?;
        Some(
            rows.into_iter()
                .map(|row| option(row.number, row.display_name))
                .collect(),
        )
    } else {
        None
    };
    let ivr_rows = if guard.allowed(IVR_ELENCO) {
        let rows = ivrs::list(state, context).await.map_err(bad)?;
        Some(
            rows.into_iter()
                .map(|row| option(row.name, String::new()))
                .collect(),
        )
    } else {
        None
    };
    let groups = if guard.allowed(RING_GROUPS_ELENCO) {
        let rows = ring_groups::list(state, context).await.map_err(bad)?;
        Some(
            rows.into_iter()
                .map(|row| option(row.name, String::new()))
                .collect(),
        )
    } else {
        None
    };
    let sound_rows = if guard.allowed(SOUNDS_ELENCO) {
        let rows = sounds::list(state, context).await.map_err(bad)?;
        Some(
            rows.into_iter()
                .map(|row| option(row.name, row.description.unwrap_or_default()))
                .collect(),
        )
    } else {
        None
    };
    // Solo le caselle attive: una destinazione verso una casella spenta è
    // rifiutata.
    let boxes = if guard.allowed(crate::ui_voicemail::VOICEMAIL_ELENCO) {
        let rows = voicemail::list_boxes(state, context).await.map_err(bad)?;
        Some(
            rows.into_iter()
                .filter(|row| row.enabled)
                .map(|row| option(row.extension, String::new()))
                .collect(),
        )
    } else {
        None
    };
    let rooms = if guard.allowed(crate::ui_voicemail::CONFERENCES_ELENCO) {
        let rows = conferences::list(state, context).await.map_err(bad)?;
        Some(
            rows.into_iter()
                .map(|row| option(row.number, row.name))
                .collect(),
        )
    } else {
        None
    };
    let classes = classes::list(state, context)
        .await
        .map_err(bad)?
        .into_iter()
        .map(|class| class.name)
        .collect();
    Ok(DestinationChoices {
        extensions,
        queues,
        ivrs: ivr_rows,
        ring_groups: groups,
        sounds: sound_rows,
        voicemail: boxes,
        conferences: rooms,
        classes,
    })
}

/// Gli elenchi per le rotte in entrata.
pub async fn destination_lists(guard: &TenantGuard) -> Result<DestinationChoices, ManageError> {
    choices(guard).await
}

/// Errore di una rotta in entrata: classe e giri sul campo giusto, il resto
/// come sempre.
pub fn route_error(error: ServiceError) -> ManageError {
    match &error {
        ServiceError::Invalid { field, message }
            if *field == "external_class" || message.starts_with("giro chiuso") =>
        {
            app_error(error, "destinations")
        }
        ServiceError::ReferenceMissing { field, .. }
        | ServiceError::ExternalClassRequired { field }
            if *field == "external_class" =>
        {
            app_error(error, "external_class")
        }
        _ => fail(error, Entity::InboundRoute),
    }
}

/// Chi blocca un'eliminazione, separato: le rotte in entrata (nomi nudi,
/// con `Routes: Elenco`) e gli altri elementi (`"ivr menu"`), ognuno
/// visibile col permesso del suo modulo.
pub struct Blockers {
    pub routes: Vec<String>,
    pub hidden_routes: u32,
    pub apps: Vec<String>,
    pub hidden_apps: u32,
}

/// Quali moduli vede l'utente, letti una volta per richiesta.
struct Visibility {
    routes: bool,
    ivrs: bool,
    ring_groups: bool,
    queues: bool,
    sounds: bool,
    extensions: bool,
}

impl Visibility {
    fn of(guard: &TenantGuard) -> Self {
        Self {
            routes: guard.allowed(crate::ui_routes::ROUTES_ELENCO),
            ivrs: guard.allowed(IVR_ELENCO),
            ring_groups: guard.allowed(RING_GROUPS_ELENCO),
            queues: guard.allowed(QUEUES_ELENCO),
            sounds: guard.allowed(SOUNDS_ELENCO),
            extensions: guard.allowed(EXTENSIONS_ELENCO),
        }
    }

    /// `raw` è `"{tipo} {nome}"`: il tipo decide il modulo. Un tipo che non
    /// si riconosce non si mostra.
    fn sees(&self, raw: &str) -> bool {
        match raw.split_once(' ').map(|(kind, _)| kind) {
            Some("ivr") => self.ivrs,
            Some("ring_group") => self.ring_groups,
            Some("queue") => self.queues,
            Some("sound") => self.sounds,
            Some("extension") => self.extensions,
            Some("inbound_route" | "outbound_route") => self.routes,
            _ => false,
        }
    }

    /// Chi usa un elemento, in italiano; chi non si può vedere è solo
    /// contato. Un nome senza tipo è una rotta in entrata.
    fn labels(&self, by: &[String]) -> Vec<String> {
        let mut shown = Vec::new();
        let mut hidden = 0usize;
        for name in by {
            let raw = if name.contains(' ') {
                name.clone()
            } else {
                format!("inbound_route {name}")
            };
            if self.sees(&raw) {
                shown.push(in_use_label(&raw));
            } else {
                hidden += 1;
            }
        }
        match hidden {
            0 => {}
            1 => shown.push("Un elemento che non puoi vedere".to_string()),
            count => shown.push(format!("{count} elementi che non puoi vedere")),
        }
        shown
    }
}

/// Divide `by` secondo i permessi dell'utente.
pub fn split_blockers(guard: &TenantGuard, by: Vec<String>) -> Blockers {
    let visibility = Visibility::of(guard);
    let (apps_raw, routes): (Vec<String>, Vec<String>) =
        by.into_iter().partition(|name| name.contains(' '));
    let (routes, hidden_routes) = crate::ui_manage::names_or_count(routes, visibility.routes);
    let mut apps = Vec::new();
    let mut hidden_apps = 0u32;
    for raw in apps_raw {
        if visibility.sees(&raw) {
            apps.push(in_use_label(&raw));
        } else {
            hidden_apps += 1;
        }
    }
    Blockers {
        routes,
        hidden_routes,
        apps,
        hidden_apps,
    }
}

/// Uscite esterne rifiutate (Ruling 7) fra `exits` (`(passo, numero)`), con
/// le rotte permesse dalla classe `class`; `None` come classe: tutte.
async fn refused(
    guard: &TenantGuard,
    class: Option<&str>,
    exits: Vec<(String, String)>,
) -> Result<Vec<RefusedExit>, ManageError> {
    if exits.is_empty() {
        return Ok(Vec::new());
    }
    let context = &guard.ctx;
    let bad = |error| fail(ServiceError::internal(error), Entity::Settings);
    let routes = yggdrasil_telephony::route::list_outbound_routes(&context.db)
        .await
        .map_err(bad)?;
    let trunk_rows = yggdrasil_telephony::trunk::list_trunks(&context.db)
        .await
        .map_err(bad)?;
    let allowed = match class {
        Some(class) => Some(
            yggdrasil_telephony::class_of_service::list_classes_of_service(&context.db)
                .await
                .map_err(bad)?
                .into_iter()
                .find(|known| known.name == class)
                .map(|known| known.allowed_routes)
                .unwrap_or_default(),
        ),
        None => None,
    };
    let routes_visible = guard.allowed(crate::ui_routes::ROUTES_ELENCO);
    let trunks_visible = guard.allowed(crate::ui_trunks::TRUNKS_ELENCO);
    let mut found: Vec<RefusedExit> = Vec::new();
    for (step, number) in exits {
        for (route, trunk) in
            refused_exits_for_number(&number, allowed.as_deref(), &routes, &trunk_rows)
        {
            let exit = RefusedExit {
                step: step.clone(),
                number: number.clone(),
                route: routes_visible.then_some(route),
                trunk: trunks_visible.then_some(trunk),
            };
            // Con i nomi nascosti due rotte darebbero la stessa riga.
            if !found.contains(&exit) {
                found.push(exit);
            }
        }
    }
    Ok(found)
}

fn external_exit(step: &str, destination: &Destination) -> Option<(String, String)> {
    (destination.kind == DestinationKind::External)
        .then(|| (step.to_string(), destination.number.clone()))
}

/// Chi usa l'elemento `target`, già in italiano.
async fn used_by(
    guard: &TenantGuard,
    kind: DestinationKind,
    name: &str,
) -> Result<Vec<String>, ManageError> {
    let by = crate::services::destination_blockers(&guard.ctx.db, kind, name)
        .await
        .map_err(|error| fail(ServiceError::internal(error), Entity::Settings))?;
    Ok(Visibility::of(guard).labels(&by))
}

/// Errore delle regole di una rotta: la classe mancante con il suo
/// messaggio, sul campo delle regole; il resto come sempre.
pub fn rules_error(error: ServiceError) -> ManageError {
    match &error {
        ServiceError::ExternalClassRequired { .. } => with_status(
            error.status(),
            ManageError::at("rules", ui::EXTERNAL_CLASS_REQUIRED),
        ),
        _ => fail(error, Entity::InboundRoute),
    }
}

fn inbound_route_refused(tenant: String, name: String) -> ManageFuture<Vec<RefusedExit>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(crate::ui_routes::ROUTES_LETTURA)).await?;
        let context = &guard.ctx;
        let Some(route) = yggdrasil_telephony::route::find_inbound_route(&context.db, &name)
            .await
            .map_err(|error| fail(ServiceError::internal(error), Entity::InboundRoute))?
        else {
            return Ok(Vec::new());
        };
        let mut exits: Vec<(String, String)> = external_exit("destinazione", &route.destination)
            .into_iter()
            .collect();
        for (index, rule) in route.rules.iter().enumerate() {
            let step = format!("regola {} ({})", index + 1, rule.schedule);
            exits.extend(external_exit(&step, &rule.destination));
        }
        refused(&guard, route.external_class.as_deref(), exits).await
    })
}

// --- Audio -----------------------------------------------------------------

fn sound_row(info: sounds::SoundInfo, visibility: &Visibility) -> SoundRow {
    SoundRow {
        state: match info.origin {
            SoundOrigin::Uploaded => SoundState::Uploaded,
            SoundOrigin::Recorded => SoundState::Recorded,
            SoundOrigin::Pending => SoundState::Pending,
        },
        used_by: visibility.labels(&info.used_by),
        name: info.name,
        description: info.description.unwrap_or_default(),
        duration_ms: info.duration_ms,
        phone_code: info.phone_code.unwrap_or_default(),
    }
}

fn sounds_list(tenant: String) -> ManageFuture<Vec<SoundRow>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(SOUNDS_ELENCO)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let rows = sounds::list(state, context)
            .await
            .map_err(|error| app_error(error, "name"))?;
        let visibility = Visibility::of(&guard);
        Ok(rows
            .into_iter()
            .map(|row| sound_row(row, &visibility))
            .collect())
    })
}

fn sound_get(tenant: String, name: String) -> ManageFuture<Option<SoundRow>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(SOUNDS_ELENCO)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        match sounds::get(state, context, &name).await {
            Ok(info) => {
                let visibility = Visibility::of(&guard);
                Ok(Some(sound_row(info, &visibility)))
            }
            Err(ServiceError::NotFound) => Ok(None),
            Err(error) => Err(app_error(error, "name")),
        }
    })
}

fn sound_create(
    tenant: String,
    name: String,
    description: String,
    phone_code: String,
) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(SOUNDS_SCRITTURA)).await?;
        let created = sounds::create_pending(
            &state,
            &context,
            sounds::NewSound {
                name,
                description: non_empty(&description),
                phone_code: non_empty(&phone_code),
            },
        )
        .await
        .map_err(|error| app_error(error, "name"))?;
        redirect_to(&format!(
            "/{}/admin/sounds/{}?creato=1",
            context.slug.as_str(),
            created.name
        ));
        Ok(())
    })
}

fn sound_update(
    tenant: String,
    name: String,
    description: String,
    phone_code: String,
) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(SOUNDS_SCRITTURA)).await?;
        sounds::update(
            &state,
            &context,
            &name,
            sounds::SoundChanges {
                description: non_empty(&description),
                phone_code: non_empty(&phone_code),
            },
        )
        .await
        .map_err(|error| app_error(error, "name"))
    })
}

fn sound_delete(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(SOUNDS_SCRITTURA)).await?;
        sounds::delete(&state, &context, &name)
            .await
            .map_err(|error| app_error(error, "name"))?;
        redirect_to(&format!(
            "/{}/admin/sounds?eliminato={name}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

/// Legge il file `file` dalla cartella di importazione del tenant `slug`
/// sotto `base`. Il servizio legge con i suoi diritti: solo un nome singolo
/// dentro la cartella del tenant, mai un collegamento né una FIFO, e un unico
/// errore per mancante, illeggibile, non normale o riservato, così da qui non
/// si scopre che cosa esiste sul server.
pub fn read_import_file(
    base: &Path,
    data_dir: &Path,
    slug: &str,
    file: &str,
) -> Result<Vec<u8>, &'static str> {
    if !sound_import_name_ok(file) {
        return Err(SOUND_IMPORT_UNAVAILABLE);
    }
    if let Some(problem) = sound_file_error(file, 0) {
        return Err(problem);
    }
    read_import_bytes(base, data_dir, slug, file, MAX_SOUND_FILE, SOUND_TOO_LARGE)
}

/// La cartella di importazione del tenant `slug` sotto `base`: una cartella
/// vera (mai un collegamento) fuori dai dati del servizio.
pub fn import_dir(base: &Path, data_dir: &Path, slug: &str) -> Result<PathBuf, &'static str> {
    let dir = base.join(slug);
    let is_dir = std::fs::symlink_metadata(&dir).is_ok_and(|meta| meta.file_type().is_dir());
    if !is_dir {
        return Err(SOUND_IMPORT_UNAVAILABLE);
    }
    let real = std::fs::canonicalize(&dir).map_err(|_| SOUND_IMPORT_UNAVAILABLE)?;
    let reserved = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    if real.starts_with(&reserved) {
        return Err(SOUND_IMPORT_UNAVAILABLE);
    }
    Ok(real)
}

/// Legge `file` (solo un nome, senza controllo del tipo) dalla cartella di
/// importazione del tenant, con gli stessi controlli di
/// [`read_import_file`]; oltre `max` byte è `too_large`.
pub fn read_import_bytes(
    base: &Path,
    data_dir: &Path,
    slug: &str,
    file: &str,
    max: u64,
    too_large: &'static str,
) -> Result<Vec<u8>, &'static str> {
    if !sound_import_name_ok(file) {
        return Err(SOUND_IMPORT_UNAVAILABLE);
    }
    let real = import_dir(base, data_dir, slug)?;
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(real.join(file))
        .map_err(|_| SOUND_IMPORT_UNAVAILABLE)?;
    let meta = opened.metadata().map_err(|_| SOUND_IMPORT_UNAVAILABLE)?;
    if !meta.is_file() {
        return Err(SOUND_IMPORT_UNAVAILABLE);
    }
    if meta.len() > max {
        return Err(too_large);
    }
    let mut bytes = Vec::new();
    opened
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| SOUND_IMPORT_UNAVAILABLE)?;
    if bytes.len() as u64 > max {
        return Err(too_large);
    }
    Ok(bytes)
}

/// Importa `file` nell'audio `name`, che deve esistere nel tenant. Ogni
/// problema del file va sul campo `path`.
pub async fn import_sound(
    state: &AppState,
    context: &TenantContext,
    base: &Path,
    name: &str,
    file: &str,
) -> Result<(), ManageError> {
    sounds::get(state, context, name)
        .await
        .map_err(|error| app_error(error, "name"))?;
    let (base, data_dir) = (base.to_path_buf(), state.asterisk_data_dir.clone());
    let (slug, owned) = (context.slug.as_str().to_string(), file.to_string());
    let bytes =
        tokio::task::spawn_blocking(move || read_import_file(&base, &data_dir, &slug, &owned))
            .await
            .map_err(|error| fail(ServiceError::internal(error), Entity::Settings))?
            .map_err(|message| rejected_field("path", message))?;
    match sounds::upload(state, context, name, bytes).await {
        Ok(_) => Ok(()),
        Err(ServiceError::Invalid { field: "file", .. }) => {
            Err(rejected_field("path", SOUND_INVALID))
        }
        Err(ServiceError::TooLarge { .. }) => Err(rejected_field("path", SOUND_TOO_LARGE)),
        Err(error) => Err(app_error(error, "name")),
    }
}

/// Importazione dalla cartella del tenant, solo dalla TUI (il file non passa
/// dal canale). `Sounds: Scrittura`.
pub async fn sound_upload_path(
    tenant: String,
    name: String,
    file: String,
) -> Result<(), ManageError> {
    let TenantGuard {
        state,
        ctx: context,
        ..
    } = tenant_guard(&tenant, Some(SOUNDS_SCRITTURA)).await?;
    import_sound(&state, &context, Path::new(SOUND_IMPORT_DIR), &name, &file).await
}

// --- IVR -------------------------------------------------------------------

fn ivr_form(info: &ivrs::IvrInfo) -> IvrForm {
    IvrForm {
        name: info.name.clone(),
        number: info.number.clone().unwrap_or_default(),
        greeting: info.greeting.clone(),
        options: info
            .options
            .iter()
            .map(|(key, destination)| IvrOptionForm {
                key: key.clone(),
                destination: to_form(destination),
            })
            .collect(),
        timeout_s: info.timeout_s,
        timeout_repeats: info.timeout_repeats,
        no_input: to_form(&info.no_input),
        invalid_sound: info.invalid_sound.clone().unwrap_or_default(),
        invalid_attempts: info.invalid_attempts,
        invalid: to_form(&info.invalid),
        direct_dial: info.direct_dial,
        external_class: info.external_class.clone().unwrap_or_default(),
    }
}

fn ivrs_list(tenant: String) -> ManageFuture<Vec<CallAppRow>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(IVR_ELENCO)).await?;
        let rows = ivrs::list(&state, &context)
            .await
            .map_err(|error| app_error(error, "name"))?;
        Ok(rows
            .into_iter()
            .map(|ivr| CallAppRow {
                summary: format!(
                    "Audio {} · {}",
                    ivr.greeting,
                    yggdrasil_ui::call_apps::count_label(ivr.options.len(), "opzione", "opzioni")
                ),
                number: ivr.number.unwrap_or_default(),
                name: ivr.name,
            })
            .collect())
    })
}

fn ivr_get(tenant: String, name: String) -> ManageFuture<Option<IvrDetail>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(IVR_ELENCO)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let info = match ivrs::get(state, context, &name).await {
            Ok(info) => info,
            Err(ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(app_error(error, "name")),
        };
        let mut exits: Vec<(String, String)> = info
            .options
            .iter()
            .filter_map(|(key, destination)| external_exit(&format!("opzione {key}"), destination))
            .collect();
        exits.extend(external_exit("nessuna scelta", &info.no_input));
        exits.extend(external_exit("opzione non valida", &info.invalid));
        let refused = refused(&guard, info.external_class.as_deref(), exits).await?;
        Ok(Some(IvrDetail {
            form: ivr_form(&info),
            used_by: used_by(&guard, DestinationKind::Ivr, &name).await?,
            refused,
        }))
    })
}

fn ivr_options(tenant: String) -> ManageFuture<DestinationChoices> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(IVR_SCRITTURA)).await?;
        choices(&guard).await
    })
}

fn ivr_input(form: IvrForm) -> Result<(String, ivrs::IvrInput), ManageError> {
    let keys: Vec<String> = form
        .options
        .iter()
        .map(|option| option.key.clone())
        .collect();
    if !yggdrasil_ui::call_apps::ivr_duplicate_keys(&keys).is_empty() {
        return Err(rejected_field("options", ui::DUPLICATE_IVR_KEY));
    }
    let mut options = BTreeMap::new();
    for option in &form.options {
        options.insert(
            option.key.clone(),
            from_form(&option.destination, "options")?,
        );
    }
    let input = ivrs::IvrInput {
        number: non_empty(&form.number),
        greeting: form.greeting,
        options,
        timeout_s: Some(form.timeout_s),
        timeout_repeats: Some(form.timeout_repeats),
        no_input: from_form(&form.no_input, "no_input")?,
        invalid_sound: non_empty(&form.invalid_sound),
        invalid_attempts: Some(form.invalid_attempts),
        invalid: from_form(&form.invalid, "invalid")?,
        direct_dial: form.direct_dial,
        external_class: non_empty(&form.external_class),
    };
    Ok((form.name, input))
}

fn ivr_save(tenant: String, creating: bool, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(IVR_SCRITTURA)).await?;
        let (name, input) = ivr_input(parse_payload(&payload)?)?;
        if creating {
            ivrs::create(&state, &context, &name, input)
                .await
                .map_err(|error| app_error(error, "no_input"))?;
        } else {
            ivrs::update(&state, &context, &name, input)
                .await
                .map_err(|error| app_error(error, "no_input"))?;
        }
        redirect_to(&format!(
            "/{}/admin/ivrs/{name}?salvato=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn ivr_delete(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(IVR_SCRITTURA)).await?;
        ivrs::delete(&state, &context, &name)
            .await
            .map_err(|error| app_error(error, "name"))?;
        redirect_to(&format!(
            "/{}/admin/ivrs?eliminato={name}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

// --- Ring group ------------------------------------------------------------

fn strategy_value(strategy: RingStrategy) -> &'static str {
    match strategy {
        RingStrategy::All => "all",
        RingStrategy::Ordered => "ordered",
        RingStrategy::Memory => "memory",
    }
}

fn group_form(info: &ring_groups::RingGroupInfo) -> RingGroupForm {
    RingGroupForm {
        name: info.name.clone(),
        number: info.number.clone().unwrap_or_default(),
        strategy: strategy_value(info.strategy).to_string(),
        members: info
            .members
            .iter()
            .map(|member| match member {
                RingMember::Extension(number) => RingMemberForm {
                    external: false,
                    number: number.clone(),
                },
                RingMember::External(number) => RingMemberForm {
                    external: true,
                    number: number.clone(),
                },
            })
            .collect(),
        ring_s: info.ring_s,
        no_answer: to_form(&info.no_answer),
        cid_prefix: info.cid_prefix.clone().unwrap_or_default(),
        confirm_external: info.confirm_external,
        external_class: info.external_class.clone().unwrap_or_default(),
    }
}

fn ring_groups_list(tenant: String) -> ManageFuture<Vec<CallAppRow>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(RING_GROUPS_ELENCO)).await?;
        let rows = ring_groups::list(&state, &context)
            .await
            .map_err(|error| app_error(error, "name"))?;
        Ok(rows
            .into_iter()
            .map(|group| CallAppRow {
                summary: format!(
                    "{} · {}",
                    yggdrasil_ui::call_apps::ring_strategy_label(strategy_value(group.strategy)),
                    yggdrasil_ui::call_apps::count_label(group.members.len(), "membro", "membri")
                ),
                number: group.number.unwrap_or_default(),
                name: group.name,
            })
            .collect())
    })
}

fn ring_group_get(tenant: String, name: String) -> ManageFuture<Option<RingGroupDetail>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(RING_GROUPS_ELENCO)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let info = match ring_groups::get(state, context, &name).await {
            Ok(info) => info,
            Err(ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(app_error(error, "name")),
        };
        let mut exits: Vec<(String, String)> = info
            .members
            .iter()
            .filter_map(|member| match member {
                RingMember::External(number) => Some((format!("membro {number}"), number.clone())),
                RingMember::Extension(_) => None,
            })
            .collect();
        exits.extend(external_exit("nessuna risposta", &info.no_answer));
        let refused = refused(&guard, info.external_class.as_deref(), exits).await?;
        Ok(Some(RingGroupDetail {
            form: group_form(&info),
            used_by: used_by(&guard, DestinationKind::RingGroup, &name).await?,
            refused,
        }))
    })
}

fn ring_group_options(tenant: String) -> ManageFuture<DestinationChoices> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(RING_GROUPS_SCRITTURA)).await?;
        choices(&guard).await
    })
}

fn group_input(form: RingGroupForm) -> Result<(String, ring_groups::RingGroupInput), ManageError> {
    let strategy = match form.strategy.as_str() {
        "all" => RingStrategy::All,
        "ordered" => RingStrategy::Ordered,
        "memory" => RingStrategy::Memory,
        _ => return Err(rejected_field("strategy", ui::INVALID_CALL_APP)),
    };
    let members = form
        .members
        .iter()
        .map(|member| {
            let number = member.number.trim().to_string();
            if member.external {
                RingMember::External(number)
            } else {
                RingMember::Extension(number)
            }
        })
        .collect();
    let input = ring_groups::RingGroupInput {
        number: non_empty(&form.number),
        strategy,
        members,
        ring_s: Some(form.ring_s),
        no_answer: from_form(&form.no_answer, "no_answer")?,
        cid_prefix: non_empty(&form.cid_prefix),
        confirm_external: form.confirm_external,
        external_class: non_empty(&form.external_class),
    };
    Ok((form.name, input))
}

fn ring_group_save(tenant: String, creating: bool, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(RING_GROUPS_SCRITTURA)).await?;
        let (name, input) = group_input(parse_payload(&payload)?)?;
        if creating {
            ring_groups::create(&state, &context, &name, input)
                .await
                .map_err(|error| app_error(error, "no_answer"))?;
        } else {
            ring_groups::update(&state, &context, &name, input)
                .await
                .map_err(|error| app_error(error, "no_answer"))?;
        }
        redirect_to(&format!(
            "/{}/admin/ring-groups/{name}?salvato=1",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn ring_group_delete(tenant: String, name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(RING_GROUPS_SCRITTURA)).await?;
        ring_groups::delete(&state, &context, &name)
            .await
            .map_err(|error| app_error(error, "name"))?;
        redirect_to(&format!(
            "/{}/admin/ring-groups?eliminato={name}",
            context.slug.as_str()
        ));
        Ok(())
    })
}

// --- Code ------------------------------------------------------------------

fn queue_form(queue: &yggdrasil_telephony::queue::Queue) -> QueueAppForm {
    let (moh_sounds, moh_random) = match &queue.moh {
        MusicOnHold::System => (Vec::new(), false),
        MusicOnHold::Sounds { names, random } => (names.clone(), *random),
    };
    QueueAppForm {
        moh_sounds,
        moh_random,
        join_sound: queue.join_sound.clone().unwrap_or_default(),
        announce_every_s: queue.announce_every_s,
        announce_position: queue.announce_position,
        announce_holdtime: queue.announce_holdtime,
        periodic_sound: queue.periodic_sound.clone().unwrap_or_default(),
        max_wait_s: queue.max_wait_s.map(|s| s.to_string()).unwrap_or_default(),
        on_timeout: queue.on_timeout.as_ref().map(to_form),
        max_len: queue.max_len.map(|n| n.to_string()).unwrap_or_default(),
        on_full: queue.on_full.as_ref().map(to_form),
        on_no_agents: queue.on_no_agents.as_ref().map(to_form),
        agent_ring_s: queue.agent_ring_s,
        retry_s: queue.retry_s,
        wrapup_s: queue.wrapup_s,
        dynamic_agents: queue.dynamic_agents.clone(),
    }
}

fn queue_app_get(tenant: String, number: String) -> ManageFuture<Option<QueueAppForm>> {
    Box::pin(async move {
        let TenantGuard { ctx: context, .. } = tenant_guard(&tenant, Some(QUEUES_LETTURA)).await?;
        let queue = yggdrasil_telephony::queue::find_queue(&context.db, &number)
            .await
            .map_err(|error| fail(ServiceError::internal(error), Entity::Queue))?;
        Ok(queue.as_ref().map(queue_form))
    })
}

fn queue_app_options(tenant: String) -> ManageFuture<DestinationChoices> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(QUEUES_SCRITTURA)).await?;
        choices(&guard).await
    })
}

fn optional_exit(form: &Option<RuleDestination>) -> Result<Option<Destination>, ManageError> {
    form.as_ref()
        .map(|destination| from_form(destination, "queue_exits"))
        .transpose()
}

fn queue_app_save(tenant: String, number: String, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(QUEUES_SCRITTURA)).await?;
        let form: QueueAppForm = parse_payload(&payload)?;
        let current = yggdrasil_telephony::queue::find_queue(&context.db, &number)
            .await
            .map_err(|error| fail(ServiceError::internal(error), Entity::Queue))?
            .ok_or_else(|| fail(ServiceError::NotFound, Entity::Queue))?;
        let max_wait_s = match non_empty(&form.max_wait_s) {
            Some(value) => Some(
                value
                    .parse()
                    .map_err(|_| rejected_field("queue_exits", ui::INVALID_CALL_APP))?,
            ),
            None => None,
        };
        let max_len = match non_empty(&form.max_len) {
            Some(value) => Some(
                value
                    .parse()
                    .map_err(|_| rejected_field("queue_exits", ui::INVALID_CALL_APP))?,
            ),
            None => None,
        };
        let settings = QueueSettings {
            display_name: current.display_name.clone(),
            strategy: current.strategy,
            members: current.members.clone(),
            moh: if form.moh_sounds.is_empty() {
                MusicOnHold::System
            } else {
                MusicOnHold::Sounds {
                    names: form.moh_sounds.clone(),
                    random: form.moh_random,
                }
            },
            join_sound: non_empty(&form.join_sound),
            announce_every_s: form.announce_every_s,
            announce_position: form.announce_position,
            announce_holdtime: form.announce_holdtime,
            periodic_sound: non_empty(&form.periodic_sound),
            max_wait_s,
            on_timeout: optional_exit(&form.on_timeout)?.filter(|_| max_wait_s.is_some()),
            max_len,
            on_full: optional_exit(&form.on_full)?.filter(|_| max_len.is_some()),
            on_no_agents: optional_exit(&form.on_no_agents)?,
            agent_ring_s: form.agent_ring_s,
            retry_s: form.retry_s,
            wrapup_s: form.wrapup_s,
            dynamic_agents: form.dynamic_agents.clone(),
            // Il pannello delle code non manda ancora la registrazione: resta
            // quella salvata.
            record: None,
        };
        queue_service::update_queue_settings(&state, &context, &number, settings)
            .await
            .map_err(|error| app_error(error, "queue_exits"))
    })
}

fn queue_live(tenant: String, number: String) -> ManageFuture<QueueLiveView> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(QUEUES_ELENCO)).await?;
        let live = queue_agents::live(&state, &context, &number)
            .await
            .map_err(|error| fail(error, Entity::Queue))?;
        Ok(QueueLiveView {
            agents: live
                .agents
                .into_iter()
                .map(|agent| QueueAgentRow {
                    extension: agent.extension,
                    logged_in: agent.logged_in,
                    paused: agent.paused,
                    in_call: agent.in_call,
                    static_member: agent.static_member,
                })
                .collect(),
            waiting: live.waiting,
        })
    })
}

fn queue_agent_action(
    tenant: String,
    number: String,
    extension: String,
    action: String,
) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(QUEUES_SCRITTURA)).await?;
        let outcome = match action.as_str() {
            "login" => queue_agents::login(&state, &context, &number, &extension).await,
            "logout" => queue_agents::logout(&state, &context, &number, &extension).await,
            "pause" => queue_agents::pause(&state, &context, &number, &extension).await,
            "resume" => queue_agents::resume(&state, &context, &number, &extension).await,
            _ => return Err(rejected_field("payload", ui::INVALID_CALL_APP)),
        };
        outcome.map_err(|error| fail(error, Entity::Queue))
    })
}

// --- Follow-me -------------------------------------------------------------

fn follow_me_get(tenant: String, number: String) -> ManageFuture<FollowMeView> {
    Box::pin(async move {
        // Ruling 9: leggibile con `Extensions: Elenco`.
        let guard = tenant_guard(&tenant, Some(EXTENSIONS_ELENCO)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let bad = |error| fail(error, Entity::Extension);
        let Some(current) = follow_me::get(state, context, &number).await.map_err(bad)? else {
            return Ok(FollowMeView::default());
        };
        let active = follow_me::active(state, context, &number)
            .await
            .map_err(bad)?;
        let extension = extension_service::get_extension(state, context, &number)
            .await
            .map_err(bad)?;
        let exits = current
            .steps
            .iter()
            .enumerate()
            .filter_map(|(index, step)| {
                external_exit(&format!("passo {}", index + 1), &step.destination)
            })
            .collect();
        let refused = refused(&guard, extension.class_of_service.as_deref(), exits).await?;
        Ok(FollowMeView {
            form: Some(FollowMeForm {
                initial_ring_s: current.initial_ring_s,
                steps: current
                    .steps
                    .iter()
                    .map(|step| FollowMeStepForm {
                        destination: to_form(&step.destination),
                        ring_s: step.ring_s,
                    })
                    .collect(),
                confirm_external: current.confirm_external,
            }),
            active,
            refused,
        })
    })
}

fn follow_me_options(tenant: String) -> ManageFuture<DestinationChoices> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        choices(&guard).await
    })
}

fn follow_me_save(tenant: String, number: String, payload: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        let form: FollowMeForm = parse_payload(&payload)?;
        let steps = form
            .steps
            .iter()
            .map(|step| {
                Ok(FollowMeStep {
                    destination: from_form(&step.destination, "steps")?,
                    ring_s: step.ring_s,
                })
            })
            .collect::<Result<Vec<_>, ManageError>>()?;
        follow_me::set(
            &state,
            &context,
            &number,
            Some(follow_me::FollowMeInput {
                initial_ring_s: Some(form.initial_ring_s),
                steps,
                confirm_external: Some(form.confirm_external),
            }),
        )
        .await
        .map_err(|error| app_error(error, "steps"))?;
        // La pagina si ricarica: l'avviso delle uscite rifiutate è ricalcolato.
        redirect_to(&format!(
            "/{}/admin/extensions/{number}?follow_me=salvato#follow-me",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn follow_me_clear(tenant: String, number: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        follow_me::set(&state, &context, &number, None)
            .await
            .map_err(|error| app_error(error, "steps"))?;
        redirect_to(&format!(
            "/{}/admin/extensions/{number}?follow_me=tolto#follow-me",
            context.slug.as_str()
        ));
        Ok(())
    })
}

fn follow_me_set_active(tenant: String, number: String, active: bool) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(EXTENSIONS_SCRITTURA)).await?;
        follow_me::set_active(&state, &context, &number, active)
            .await
            .map_err(|error| app_error(error, "active"))
    })
}

// --- Trunk e impostazioni --------------------------------------------------

fn trunk_foreign_cli_set(tenant: String, name: String, accepts: bool) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(TRUNKS_SCRITTURA)).await?;
        trunks::set_foreign_cli(&state, &context, &name, accepts)
            .await
            .map_err(|error| fail(error, Entity::Trunk))
    })
}

fn tenant_language_get(tenant: String) -> ManageFuture<String> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_LETTURA)).await?;
        let settings = cdr::settings_get(&state, &context)
            .await
            .map_err(|error| fail(error, Entity::Settings))?;
        Ok(match settings.language {
            SystemLanguage::It => "it",
            SystemLanguage::En => "en",
        }
        .to_string())
    })
}

fn tenant_language_set(tenant: String, language: String) -> ManageFuture<()> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(CDR_SCRITTURA)).await?;
        let language = match language.as_str() {
            "it" => SystemLanguage::It,
            "en" => SystemLanguage::En,
            _ => return Err(rejected_field("language", ui::INVALID_CALL_APP)),
        };
        cdr::set_language(&state, &context, language)
            .await
            .map_err(|error| fail(error, Entity::Settings))
    })
}

// Accessi dichiarati delle pagine e delle server function qui sopra.
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Sounds, level: Level::Elenco, operation: "ui.sounds_list", route: "GET /{tenant}/admin/sounds" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Sounds, level: Level::Scrittura, operation: "ui.sound_new", route: "GET /{tenant}/admin/sounds/new" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Sounds, level: Level::Elenco, operation: "ui.sound_detail", route: "GET /{tenant}/admin/sounds/{name}" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Ivr, level: Level::Elenco, operation: "ui.ivrs_list", route: "GET /{tenant}/admin/ivrs" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Ivr, level: Level::Scrittura, operation: "ui.ivr_new", route: "GET /{tenant}/admin/ivrs/new" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Ivr, level: Level::Elenco, operation: "ui.ivr_detail", route: "GET /{tenant}/admin/ivrs/{name}" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::RingGroups, level: Level::Elenco, operation: "ui.ring_groups_list", route: "GET /{tenant}/admin/ring-groups" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::RingGroups, level: Level::Scrittura, operation: "ui.ring_group_new", route: "GET /{tenant}/admin/ring-groups/new" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::RingGroups, level: Level::Elenco, operation: "ui.ring_group_detail", route: "GET /{tenant}/admin/ring-groups/{name}" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Sounds, level: Level::Elenco, operation: "ui.manage.sounds_list", route: "POST /api/sounds_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Sounds, level: Level::Elenco, operation: "ui.manage.sound_get", route: "POST /api/sound_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Sounds, level: Level::Scrittura, operation: "ui.manage.sound_create", route: "POST /api/sound_create" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Sounds, level: Level::Scrittura, operation: "ui.manage.sound_update", route: "POST /api/sound_update" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Sounds, level: Level::Scrittura, operation: "ui.manage.sound_delete", route: "POST /api/sound_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Ivr, level: Level::Elenco, operation: "ui.manage.ivrs_list", route: "POST /api/ivrs_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Ivr, level: Level::Elenco, operation: "ui.manage.ivr_get", route: "POST /api/ivr_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Ivr, level: Level::Scrittura, operation: "ui.manage.ivr_options", route: "POST /api/ivr_options" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Ivr, level: Level::Scrittura, operation: "ui.manage.ivr_save", route: "POST /api/ivr_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Ivr, level: Level::Scrittura, operation: "ui.manage.ivr_delete", route: "POST /api/ivr_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::RingGroups, level: Level::Elenco, operation: "ui.manage.ring_groups_list", route: "POST /api/ring_groups_list" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::RingGroups, level: Level::Elenco, operation: "ui.manage.ring_group_get", route: "POST /api/ring_group_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::RingGroups, level: Level::Scrittura, operation: "ui.manage.ring_group_options", route: "POST /api/ring_group_options" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::RingGroups, level: Level::Scrittura, operation: "ui.manage.ring_group_save", route: "POST /api/ring_group_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::RingGroups, level: Level::Scrittura, operation: "ui.manage.ring_group_delete", route: "POST /api/ring_group_delete" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Queues, level: Level::Lettura, operation: "ui.manage.queue_app_get", route: "POST /api/queue_app_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "ui.manage.queue_app_options", route: "POST /api/queue_app_options" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "ui.manage.queue_app_save", route: "POST /api/queue_app_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Queues, level: Level::Elenco, operation: "ui.manage.queue_live", route: "POST /api/queue_live" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "ui.manage.queue_agent_action", route: "POST /api/queue_agent_action" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Elenco, operation: "ui.manage.follow_me_get", route: "POST /api/follow_me_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.follow_me_options", route: "POST /api/follow_me_options" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.follow_me_save", route: "POST /api/follow_me_save" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.follow_me_clear", route: "POST /api/follow_me_clear" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "ui.manage.follow_me_set_active", route: "POST /api/follow_me_set_active" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "ui.manage.trunk_foreign_cli_set", route: "POST /api/trunk_foreign_cli_set" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Cdr, level: Level::Lettura, operation: "ui.manage.tenant_language_get", route: "POST /api/tenant_language_get" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Cdr, level: Level::Scrittura, operation: "ui.manage.tenant_language_set", route: "POST /api/tenant_language_set" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Routes, level: Level::Lettura, operation: "ui.manage.inbound_route_refused", route: "POST /api/inbound_route_refused" }
}
