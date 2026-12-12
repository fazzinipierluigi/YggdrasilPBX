//! Code: elenco, lettura, creazione, modifica e cancellazione.

use super::{ServiceError, delete_unless_in_use, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::{Deserialize, Serialize};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::queue::{self as domain, MusicOnHold, Queue, QueueStrategy};
use yggdrasil_telephony::recording::RecordOption;
use yggdrasil_telephony::route::{Destination, DestinationKind, validate_destination};
use yggdrasil_telephony::validation::{validate_identifier, validate_name};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueInfo {
    pub number: String,
    pub display_name: String,
    pub strategy: QueueStrategy,
    pub members: Vec<String>,
    /// Registrazione della conversazione con l'operatore.
    pub record: RecordOption,
}

impl From<Queue> for QueueInfo {
    fn from(queue: Queue) -> Self {
        Self {
            number: queue.number,
            display_name: queue.display_name,
            strategy: queue.strategy,
            members: queue.members,
            record: queue.record,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewQueue {
    pub number: String,
    pub display_name: String,
    pub strategy: QueueStrategy,
    /// Numeri degli interni membri.
    pub members: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueChanges {
    pub display_name: String,
    pub strategy: QueueStrategy,
    pub members: Vec<String>,
}

pub use super::queue_agents::{
    AgentLive, QueueLive, live, login as agent_login, logout as agent_logout, pause as agent_pause,
    resume as agent_resume,
};

/// Tutti i campi modificabili di una coda (`PUT …/settings`, in JSON perché
/// musica e uscite sono annidate). Il numero non cambia.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueSettings {
    pub display_name: String,
    pub strategy: QueueStrategy,
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub moh: MusicOnHold,
    #[serde(default)]
    pub join_sound: Option<String>,
    pub announce_every_s: u16,
    #[serde(default)]
    pub announce_position: bool,
    #[serde(default)]
    pub announce_holdtime: bool,
    #[serde(default)]
    pub periodic_sound: Option<String>,
    #[serde(default)]
    pub max_wait_s: Option<u32>,
    #[serde(default)]
    pub on_timeout: Option<Destination>,
    #[serde(default)]
    pub max_len: Option<u16>,
    #[serde(default)]
    pub on_full: Option<Destination>,
    #[serde(default)]
    pub on_no_agents: Option<Destination>,
    pub agent_ring_s: u8,
    pub retry_s: u8,
    #[serde(default)]
    pub wrapup_s: u16,
    #[serde(default)]
    pub dynamic_agents: Vec<String>,
    /// Registrazione della conversazione con l'operatore; assente: resta
    /// quella salvata (un salvataggio che non la manda non la spegne).
    #[serde(default)]
    pub record: Option<RecordOption>,
}

impl From<Queue> for QueueSettings {
    fn from(queue: Queue) -> Self {
        Self {
            display_name: queue.display_name,
            strategy: queue.strategy,
            members: queue.members,
            moh: queue.moh,
            join_sound: queue.join_sound,
            announce_every_s: queue.announce_every_s,
            announce_position: queue.announce_position,
            announce_holdtime: queue.announce_holdtime,
            periodic_sound: queue.periodic_sound,
            max_wait_s: queue.max_wait_s,
            on_timeout: queue.on_timeout,
            max_len: queue.max_len,
            on_full: queue.on_full,
            on_no_agents: queue.on_no_agents,
            agent_ring_s: queue.agent_ring_s,
            retry_s: queue.retry_s,
            wrapup_s: queue.wrapup_s,
            dynamic_agents: queue.dynamic_agents,
            record: Some(queue.record),
        }
    }
}

/// Tutti i campi della coda, con i controlli del dominio. Gli operatori
/// tolti dagli autorizzati escono subito dalla coda.
pub async fn update_queue_settings(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    settings: QueueSettings,
) -> Result<(), ServiceError> {
    let current = domain::find_queue(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let queue = Queue {
        number: current.number.clone(),
        display_name: settings.display_name,
        strategy: settings.strategy,
        members: settings.members,
        moh: settings.moh,
        join_sound: settings.join_sound,
        announce_every_s: settings.announce_every_s,
        announce_position: settings.announce_position,
        announce_holdtime: settings.announce_holdtime,
        periodic_sound: settings.periodic_sound,
        max_wait_s: settings.max_wait_s,
        on_timeout: settings.on_timeout,
        max_len: settings.max_len,
        on_full: settings.on_full,
        on_no_agents: settings.on_no_agents,
        agent_ring_s: settings.agent_ring_s,
        retry_s: settings.retry_s,
        wrapup_s: settings.wrapup_s,
        dynamic_agents: settings.dynamic_agents,
        record: settings.record.unwrap_or_else(|| current.record.clone()),
        created_at: current.created_at,
    };
    let updated = domain::replace_queue(&tenant.db, &queue)
        .await
        .map_err(|error| match error {
            TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
                field: "settings",
                message,
            },
            error => ServiceError::from_validation(error, "settings", false),
        })?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    super::queue_agents::remove_revoked(state, tenant, &current, &queue).await;
    regenerate_and_reload(state).await
}

/// Tutti i campi di una coda, per numero (elenco della v1).
pub async fn list_queue_settings(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<(String, QueueSettings)>, ServiceError> {
    let queues = domain::list_queues(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(queues
        .into_iter()
        .map(|queue| (queue.number.clone(), QueueSettings::from(queue)))
        .collect())
}

/// Tutti i campi della coda (dettaglio della v1).
pub async fn get_queue_settings(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<QueueSettings, ServiceError> {
    domain::find_queue(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .map(QueueSettings::from)
        .ok_or(ServiceError::NotFound)
}

/// Modifica parziale della v1 (spec 7b §15): un campo assente resta com'è;
/// per i campi facoltativi `Some(None)` toglie il valore. Le liste si
/// sostituiscono intere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueuePatch {
    pub display_name: Option<String>,
    pub strategy: Option<QueueStrategy>,
    pub members: Option<Vec<String>>,
    pub moh: Option<MusicOnHold>,
    pub join_sound: Option<Option<String>>,
    pub announce_every_s: Option<u16>,
    pub announce_position: Option<bool>,
    pub announce_holdtime: Option<bool>,
    pub periodic_sound: Option<Option<String>>,
    pub max_wait_s: Option<Option<u32>>,
    pub on_timeout: Option<Option<Destination>>,
    pub max_len: Option<Option<u16>>,
    pub on_full: Option<Option<Destination>>,
    pub on_no_agents: Option<Option<Destination>>,
    pub agent_ring_s: Option<u8>,
    pub retry_s: Option<u8>,
    pub wrapup_s: Option<u16>,
    pub dynamic_agents: Option<Vec<String>>,
    pub record: Option<RecordOption>,
}

impl QueuePatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `settings` con i campi presenti cambiati.
    fn apply(&self, settings: &mut QueueSettings) {
        let patch = self.clone();
        if let Some(value) = patch.display_name {
            settings.display_name = value;
        }
        if let Some(value) = patch.strategy {
            settings.strategy = value;
        }
        if let Some(value) = patch.members {
            settings.members = value;
        }
        if let Some(value) = patch.moh {
            settings.moh = value;
        }
        if let Some(value) = patch.join_sound {
            settings.join_sound = value;
        }
        if let Some(value) = patch.announce_every_s {
            settings.announce_every_s = value;
        }
        if let Some(value) = patch.announce_position {
            settings.announce_position = value;
        }
        if let Some(value) = patch.announce_holdtime {
            settings.announce_holdtime = value;
        }
        if let Some(value) = patch.periodic_sound {
            settings.periodic_sound = value;
        }
        if let Some(value) = patch.max_wait_s {
            settings.max_wait_s = value;
        }
        if let Some(value) = patch.on_timeout {
            settings.on_timeout = value;
        }
        if let Some(value) = patch.max_len {
            settings.max_len = value;
        }
        if let Some(value) = patch.on_full {
            settings.on_full = value;
        }
        if let Some(value) = patch.on_no_agents {
            settings.on_no_agents = value;
        }
        if let Some(value) = patch.agent_ring_s {
            settings.agent_ring_s = value;
        }
        if let Some(value) = patch.retry_s {
            settings.retry_s = value;
        }
        if let Some(value) = patch.wrapup_s {
            settings.wrapup_s = value;
        }
        if let Some(value) = patch.dynamic_agents {
            settings.dynamic_agents = value;
        }
        if let Some(value) = patch.record {
            settings.record = Some(value);
        }
    }
}

/// Modifica parziale (v1): la coda salvata con i campi presenti cambiati,
/// poi [`update_queue_settings`], che fa tutti i controlli del dominio prima
/// di scrivere, fa uscire gli operatori tolti e rigenera una volta. Un
/// valore non ammesso è attribuito al campo che lo porta
/// ([`patch_field`]), non al ripiego `settings` del pannello.
pub async fn patch(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    changes: QueuePatch,
) -> Result<QueueSettings, ServiceError> {
    let mut settings = get_queue_settings(state, tenant, number).await?;
    changes.apply(&mut settings);
    update_queue_settings(state, tenant, number, settings.clone())
        .await
        .map_err(|error| match error {
            ServiceError::Invalid {
                field: "settings",
                message,
            } => ServiceError::Invalid {
                field: patch_field(&message, &settings, &changes),
                message,
            },
            ServiceError::ReferenceMissing {
                field: "settings",
                message,
            } => ServiceError::ReferenceMissing {
                field: patch_field(&message, &settings, &changes),
                message,
            },
            error => error,
        })?;
    Ok(settings)
}

/// Il campo di un errore del dominio sulla coda `settings` (già unita alla
/// modifica `changes`). Prima i messaggi che nominano il campo (intervalli,
/// musica, operatori ripetuti, uscite senza il loro limite); poi il valore
/// citato fra apici (`'valore'`) nei campi che possono portarlo, prima fra
/// quelli presenti nella modifica; infine l'uscita che il dominio rifiuta
/// per forma (numero esterno, riaggancio con numero) o che il messaggio
/// nomina (giro, sala esposta). Il ripiego è la prima uscita della modifica.
fn patch_field(message: &str, settings: &QueueSettings, changes: &QueuePatch) -> &'static str {
    const BY_PREFIX: [(&str, &str); 7] = [
        ("musica d'attesa con", "moh"),
        ("annunci ogni", "announce_every_s"),
        ("attesa massima di secondi", "max_wait_s"),
        ("lunghezza massima", "max_len"),
        ("squillo per operatore", "agent_ring_s"),
        ("pausa fra i tentativi", "retry_s"),
        ("riordino", "wrapup_s"),
    ];
    if let Some((_, field)) = BY_PREFIX
        .iter()
        .find(|(prefix, _)| message.starts_with(prefix))
    {
        return field;
    }
    if message.ends_with("ripetuto fra gli operatori autorizzati") {
        return "dynamic_agents";
    }
    if message.ends_with("ripetuto nella musica d'attesa") {
        return "moh";
    }
    // Un'uscita senza il suo limite: il campo mandato dei due.
    if message.starts_with("l'uscita a tempo scaduto richiede") {
        return if changes.on_timeout.is_some() {
            "on_timeout"
        } else {
            "max_wait_s"
        };
    }
    if message.starts_with("l'uscita a coda piena richiede") {
        return if changes.on_full.is_some() {
            "on_full"
        } else {
            "max_len"
        };
    }

    let exits: [(&'static str, Option<&Destination>, bool); 3] = [
        (
            "on_timeout",
            settings.on_timeout.as_ref(),
            changes.on_timeout.is_some(),
        ),
        (
            "on_full",
            settings.on_full.as_ref(),
            changes.on_full.is_some(),
        ),
        (
            "on_no_agents",
            settings.on_no_agents.as_ref(),
            changes.on_no_agents.is_some(),
        ),
    ];
    let moh: &[String] = match &settings.moh {
        MusicOnHold::System => &[],
        MusicOnHold::Sounds { names, .. } => names,
    };
    let one = |value: &Option<String>| value.iter().cloned().collect::<Vec<_>>();
    // Campi che possono portare il valore citato, nell'ordine in cui
    // cercarlo: formato di un identificatore (`'valore': …`), audio o
    // interno che non esiste, poi le uscite.
    let mut candidates: Vec<(&'static str, Vec<String>, bool)> = Vec::new();
    if message.starts_with('\'') {
        candidates.push((
            "members",
            settings.members.clone(),
            changes.members.is_some(),
        ));
    }
    if message.starts_with('\'') || message.starts_with("l'interno '") {
        candidates.push((
            "dynamic_agents",
            settings.dynamic_agents.clone(),
            changes.dynamic_agents.is_some(),
        ));
    }
    if message.starts_with('\'') || message.starts_with("l'audio '") {
        candidates.push((
            "join_sound",
            one(&settings.join_sound),
            changes.join_sound.is_some(),
        ));
        candidates.push((
            "periodic_sound",
            one(&settings.periodic_sound),
            changes.periodic_sound.is_some(),
        ));
        candidates.push(("moh", moh.to_vec(), changes.moh.is_some()));
    }
    for (field, exit, changed) in exits {
        let number = exit.map(|exit| exit.number.clone());
        candidates.push((field, one(&number), changed));
    }
    let quotes = |values: &[String]| {
        values
            .iter()
            .any(|value| !value.is_empty() && message.contains(&format!("'{value}'")))
    };
    for changed_only in [true, false] {
        if let Some((field, ..)) = candidates
            .iter()
            .filter(|(_, _, changed)| *changed || !changed_only)
            .find(|(_, values, _)| quotes(values))
        {
            return field;
        }
    }

    // Uscite: quella che il dominio rifiuta per forma, poi quella il cui
    // numero compare nel messaggio (giro, sala esposta).
    let present = || {
        exits
            .iter()
            .filter_map(|(field, exit, changed)| exit.map(|exit| (*field, exit, *changed)))
    };
    let malformed = |exit: &Destination| {
        exit.kind == DestinationKind::External || validate_destination(exit).is_err()
    };
    let named =
        |exit: &Destination| !exit.number.is_empty() && message.contains(exit.number.as_str());
    let tests: [&dyn Fn(&Destination) -> bool; 2] = [&malformed, &named];
    for test in tests {
        for changed_only in [true, false] {
            if let Some((field, ..)) = present()
                .filter(|(_, _, changed)| *changed || !changed_only)
                .find(|(_, exit, _)| test(exit))
            {
                return field;
            }
        }
    }
    exits
        .iter()
        .find(|(_, _, changed)| *changed)
        .or_else(|| exits.iter().find(|(_, exit, _)| exit.is_some()))
        .map_or("body", |(field, ..)| field)
}

/// Membri validi come identificatori (400 come oggi, campo `members`).
fn check_members(members: &[String]) -> Result<(), ServiceError> {
    for member in members {
        validate_identifier(member)
            .map_err(|error| ServiceError::from_validation(error, "members", true))?;
    }
    Ok(())
}

pub async fn list_queues(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<QueueInfo>, ServiceError> {
    let queues = domain::list_queues(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(queues.into_iter().map(QueueInfo::from).collect())
}

pub async fn get_queue(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<QueueInfo, ServiceError> {
    domain::find_queue(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .map(QueueInfo::from)
        .ok_or(ServiceError::NotFound)
}

pub async fn create_queue(
    state: &AppState,
    tenant: &TenantContext,
    input: NewQueue,
) -> Result<QueueInfo, ServiceError> {
    // Stesso ordine del dominio: prima il numero (`new` riservato), poi i
    // membri.
    validate_name(&input.number)
        .map_err(|error| ServiceError::from_validation(error, "number", true))?;
    check_members(&input.members)?;
    let queue = domain::create_queue(
        &tenant.db,
        &input.number,
        &input.display_name,
        input.strategy,
        input.members,
    )
    .await
    .map_err(|error| match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate { field: "number" },
        error => ServiceError::from_validation(error, "number", true),
    })?;
    regenerate_and_reload(state).await?;
    Ok(QueueInfo::from(queue))
}

pub async fn update_queue(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
    changes: QueueChanges,
) -> Result<(), ServiceError> {
    check_members(&changes.members)?;
    let updated = domain::update_queue(
        &tenant.db,
        number,
        &changes.display_name,
        changes.strategy,
        changes.members,
    )
    .await
    .map_err(|error| ServiceError::from_validation(error, "members", true))?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// Nomi delle rotte in entrata, poi IVR e ring group, che hanno la coda
/// come destinazione (e ne bloccano la cancellazione), per la conferma
/// della UI.
pub async fn queue_references(
    _state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<Vec<String>, ServiceError> {
    super::destination_blockers(&tenant.db, DestinationKind::Queue, number)
        .await
        .map_err(ServiceError::internal)
}

/// Numeri delle code di cui l'interno `member` è membro (avviso, non
/// blocco, dell'eliminazione dell'interno).
pub async fn queues_with_member(
    state: &AppState,
    tenant: &TenantContext,
    member: &str,
) -> Result<Vec<String>, ServiceError> {
    Ok(list_queues(state, tenant)
        .await?
        .into_iter()
        .filter(|queue| queue.members.iter().any(|known| known == member))
        .map(|queue| queue.number)
        .collect())
}

/// `InUse` con le rotte in entrata, gli IVR e i ring group che hanno la
/// coda come destinazione ([`super::destination_blockers`]).
pub async fn delete_queue(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<(), ServiceError> {
    let known = domain::find_queue(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?;
    let deleted = delete_unless_in_use(
        || domain::delete_queue(&tenant.db, number),
        || super::destination_blockers(&tenant.db, DestinationKind::Queue, number),
    )
    .await?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    // Prima della rigenerazione: Asterisk ha ancora la coda caricata.
    if let (Some(queue), Some(astdb)) = (&known, state.hotdesk.backend.as_deref()) {
        super::queue_agents::forget_queue(astdb, tenant.slug.as_str(), queue).await;
    }
    regenerate_and_reload(state).await
}
