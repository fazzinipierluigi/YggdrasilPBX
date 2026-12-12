//! Code del tenant: strategia, operatori fissi e autorizzati a entrare,
//! musica d'attesa, annunci e uscite (tempo massimo, coda piena, nessun
//! operatore). Vedi
//! `docs/superpowers/specs/2026-11-16-phase2-call-apps-design.md`, §5.
//!
//! I documenti del pezzo 1 (solo strategia e membri) si leggono con i
//! valori predefiniti, che lasciano la coda com'era: musica di sistema,
//! nessun annuncio né uscita. Le uscite sono passi automatici del percorso
//! di una chiamata ([`crate::references::StepKind::Automatic`]): un giro
//! chiuso che le attraversa è rifiutato in scrittura.

use crate::error::TelephonyError;
use crate::recording::RecordOption;
use crate::references::{CallStep, Ref, StepKind, reject_cycle};
use crate::route::{Destination, DestinationKind, check_destinations, validate_destination};
use crate::validation::{validate_identifier, validate_name};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use yggdrasil_db::is_duplicate_key_error;

pub const QUEUES_COLLECTION: &str = "queues";
/// Copia in MongoDB degli operatori entrati in coda (lo stato che decide è
/// in AstDB): un documento per coda e interno, indice unico dalla
/// migrazione 8.
pub const QUEUE_AGENTS_COLLECTION: &str = "queue_agents";

/// Secondi fra due annunci di posizione e attesa (0 = spenti).
pub const ANNOUNCE_EVERY_RANGE: RangeInclusive<u16> = 0..=3600;
/// Annunci più fitti di così coprirebbero la musica: sotto, solo 0.
pub const MIN_ANNOUNCE_EVERY_S: u16 = 15;
/// Secondi massimi d'attesa prima dell'uscita «tempo scaduto».
pub const MAX_WAIT_RANGE: RangeInclusive<u32> = 10..=86_400;
/// Chiamate in attesa oltre le quali la coda è piena.
pub const MAX_LEN_RANGE: RangeInclusive<u16> = 1..=500;
/// Secondi di squillo di un operatore.
pub const AGENT_RING_RANGE: RangeInclusive<u8> = 5..=120;
/// Secondi di pausa prima di riprovare gli operatori.
pub const RETRY_RANGE: RangeInclusive<u8> = 1..=60;
/// Secondi di riordino dopo una chiamata.
pub const WRAPUP_RANGE: RangeInclusive<u16> = 0..=3600;
/// Audio al massimo nella musica d'attesa della coda.
pub const MAX_MOH_SOUNDS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum QueueStrategy {
    RingAll,
    LeastRecent,
    Random,
    /// A turno, ripartendo dal successivo dell'ultimo che ha risposto.
    RrMemory,
    /// Uno alla volta, nell'ordine dei membri.
    Linear,
    /// Chi ha preso meno chiamate.
    FewestCalls,
    /// Casuale, pesato sulla penalità.
    WRandom,
}

impl QueueStrategy {
    pub fn as_asterisk_str(self) -> &'static str {
        match self {
            QueueStrategy::RingAll => "ringall",
            QueueStrategy::LeastRecent => "leastrecent",
            QueueStrategy::Random => "random",
            QueueStrategy::RrMemory => "rrmemory",
            QueueStrategy::Linear => "linear",
            QueueStrategy::FewestCalls => "fewestcalls",
            QueueStrategy::WRandom => "wrandom",
        }
    }

    /// Rappresentazione testuale usata per lo storage Mongo, identica a
    /// quella che `#[serde(rename_all = "snake_case")]` produce/consuma —
    /// scritta a mano per evitare una (de)serializzazione fallibile
    /// dell'enum in un singolo campo `$set` di un `update_one` (mongodb::bson::to_bson
    /// ritorna un Result che andrebbe comunque propagato, questa via lo evita).
    pub fn as_storage_str(self) -> &'static str {
        match self {
            QueueStrategy::RingAll => "ring_all",
            QueueStrategy::LeastRecent => "least_recent",
            QueueStrategy::Random => "random",
            QueueStrategy::RrMemory => "rr_memory",
            QueueStrategy::Linear => "linear",
            QueueStrategy::FewestCalls => "fewest_calls",
            QueueStrategy::WRandom => "w_random",
        }
    }
}

/// Musica d'attesa della coda. Serializzata con il tag `kind`:
/// `{"kind":"system"}` o `{"kind":"sounds","names":[…],"random":true}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MusicOnHold {
    /// La classe predefinita di sistema.
    #[default]
    System,
    /// Audio della libreria, in ordine casuale o in quello dato.
    Sounds { names: Vec<String>, random: bool },
}

fn default_announce_every_s() -> u16 {
    60
}

fn default_agent_ring_s() -> u8 {
    15
}

fn default_retry_s() -> u8 {
    5
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queue {
    #[serde(rename = "_id")]
    pub number: String,
    pub display_name: String,
    pub strategy: QueueStrategy,
    /// Operatori fissi (interni), sempre in coda.
    pub members: Vec<String>,
    #[serde(default)]
    pub moh: MusicOnHold,
    /// Audio della libreria all'ingresso in coda.
    #[serde(default)]
    pub join_sound: Option<String>,
    /// Secondi fra due annunci di posizione e attesa; 0 = spenti.
    #[serde(default = "default_announce_every_s")]
    pub announce_every_s: u16,
    /// Annuncia la posizione in coda (suoni di sistema).
    #[serde(default)]
    pub announce_position: bool,
    /// Annuncia il tempo d'attesa stimato (suoni di sistema).
    #[serde(default)]
    pub announce_holdtime: bool,
    /// Audio della libreria ripetuto ogni `announce_every_s`.
    #[serde(default)]
    pub periodic_sound: Option<String>,
    /// Attesa massima; assente = senza limite.
    #[serde(default)]
    pub max_wait_s: Option<u32>,
    /// Uscita a tempo scaduto; solo con `max_wait_s`. Assente: riaggancio.
    #[serde(default)]
    pub on_timeout: Option<Destination>,
    /// Chiamate in attesa al massimo; assente = senza limite.
    #[serde(default)]
    pub max_len: Option<u16>,
    /// Uscita a coda piena; solo con `max_len`. Assente: riaggancio.
    #[serde(default)]
    pub on_full: Option<Destination>,
    /// Uscita subito se nessun operatore è disponibile (nessuno entrato o
    /// tutti in pausa); assente = si attende.
    #[serde(default)]
    pub on_no_agents: Option<Destination>,
    #[serde(default = "default_agent_ring_s")]
    pub agent_ring_s: u8,
    #[serde(default = "default_retry_s")]
    pub retry_s: u8,
    #[serde(default)]
    pub wrapup_s: u16,
    /// Interni autorizzati a entrare e uscire (`*45`).
    #[serde(default)]
    pub dynamic_agents: Vec<String>,
    /// Registrazione della conversazione con l'operatore. Assente nei
    /// documenti precedenti: spenta.
    #[serde(default)]
    pub record: RecordOption,
    pub created_at: DateTime,
}

impl Queue {
    /// Coda con i valori predefiniti: come una coda del pezzo 1.
    pub fn new(
        number: &str,
        display_name: &str,
        strategy: QueueStrategy,
        members: Vec<String>,
    ) -> Self {
        Self {
            number: number.to_string(),
            display_name: display_name.to_string(),
            strategy,
            members,
            moh: MusicOnHold::System,
            join_sound: None,
            announce_every_s: default_announce_every_s(),
            announce_position: false,
            announce_holdtime: false,
            periodic_sound: None,
            max_wait_s: None,
            on_timeout: None,
            max_len: None,
            on_full: None,
            on_no_agents: None,
            agent_ring_s: default_agent_ring_s(),
            retry_s: default_retry_s(),
            wrapup_s: 0,
            dynamic_agents: Vec::new(),
            record: RecordOption::default(),
            created_at: DateTime::now(),
        }
    }

    /// Uscite presenti, in ordine: tempo scaduto, coda piena, nessun
    /// operatore.
    pub fn exits(&self) -> impl Iterator<Item = &Destination> {
        [&self.on_timeout, &self.on_full, &self.on_no_agents]
            .into_iter()
            .flatten()
    }

    /// Passi verso le uscite: tutti automatici.
    pub fn steps(&self) -> impl Iterator<Item = CallStep<'_>> {
        self.exits()
            .map(|destination| (StepKind::Automatic, destination))
    }

    /// Audio della libreria usati: musica, ingresso, periodico.
    pub fn sounds(&self) -> impl Iterator<Item = &str> {
        let moh: &[String] = match &self.moh {
            MusicOnHold::System => &[],
            MusicOnHold::Sounds { names, .. } => names,
        };
        moh.iter()
            .chain(&self.join_sound)
            .chain(&self.periodic_sound)
            .map(String::as_str)
    }

    /// Elementi citati che ne bloccano la cancellazione: audio e uscite. Gli
    /// operatori (fissi e autorizzati) no: si cancellano e la generazione li
    /// salta.
    pub fn references(&self) -> Vec<Ref> {
        self.sounds()
            .map(|name| Ref::Sound(name.to_string()))
            .chain(self.exits().filter_map(Destination::target))
            .collect()
    }
}

fn check_range<T: PartialOrd + std::fmt::Display>(
    value: T,
    range: &RangeInclusive<T>,
    what: &str,
) -> Result<(), TelephonyError> {
    if range.contains(&value) {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "{what} {value}: da {} a {}",
            range.start(),
            range.end()
        )))
    }
}

/// Formati della coda, senza guardare il database.
fn validate_queue(queue: &Queue) -> Result<(), TelephonyError> {
    validate_name(&queue.number)?;
    for member in &queue.members {
        validate_identifier(member)?;
    }
    for (index, agent) in queue.dynamic_agents.iter().enumerate() {
        validate_identifier(agent)?;
        if queue.dynamic_agents[..index].contains(agent) {
            return Err(TelephonyError::InvalidValue(format!(
                "l'interno '{agent}' è ripetuto fra gli operatori autorizzati"
            )));
        }
    }
    if let MusicOnHold::Sounds { names, .. } = &queue.moh {
        if names.is_empty() || names.len() > MAX_MOH_SOUNDS {
            return Err(TelephonyError::InvalidValue(format!(
                "musica d'attesa con {} audio: da 1 a {MAX_MOH_SOUNDS}",
                names.len()
            )));
        }
        for (index, name) in names.iter().enumerate() {
            if names[..index].contains(name) {
                return Err(TelephonyError::InvalidValue(format!(
                    "l'audio '{name}' è ripetuto nella musica d'attesa"
                )));
            }
        }
    }
    for name in queue.sounds() {
        validate_identifier(name)?;
    }
    check_range(
        queue.announce_every_s,
        &ANNOUNCE_EVERY_RANGE,
        "annunci ogni",
    )?;
    if queue.announce_every_s != 0 && queue.announce_every_s < MIN_ANNOUNCE_EVERY_S {
        return Err(TelephonyError::InvalidValue(format!(
            "annunci ogni {} secondi: 0 (spenti) o almeno {MIN_ANNOUNCE_EVERY_S}",
            queue.announce_every_s
        )));
    }
    if let Some(seconds) = queue.max_wait_s {
        check_range(seconds, &MAX_WAIT_RANGE, "attesa massima di secondi")?;
    }
    if let Some(length) = queue.max_len {
        check_range(length, &MAX_LEN_RANGE, "lunghezza massima")?;
    }
    if queue.on_timeout.is_some() && queue.max_wait_s.is_none() {
        return Err(TelephonyError::InvalidValue(
            "l'uscita a tempo scaduto richiede l'attesa massima".to_string(),
        ));
    }
    if queue.on_full.is_some() && queue.max_len.is_none() {
        return Err(TelephonyError::InvalidValue(
            "l'uscita a coda piena richiede la lunghezza massima".to_string(),
        ));
    }
    check_range(
        queue.agent_ring_s,
        &AGENT_RING_RANGE,
        "squillo per operatore di secondi",
    )?;
    check_range(
        queue.retry_s,
        &RETRY_RANGE,
        "pausa fra i tentativi di secondi",
    )?;
    check_range(queue.wrapup_s, &WRAPUP_RANGE, "riordino di secondi")?;
    for exit in queue.exits() {
        validate_destination(exit)?;
        // La coda non ha una classe per le uscite esterne: senza, un numero
        // esterno uscirebbe da rotte non scelte da nessuno.
        if exit.kind == DestinationKind::External {
            return Err(TelephonyError::InvalidValue(
                "le uscite della coda non possono essere numeri esterni: per uscire verso un numero esterno usa un ring group con quel numero come membro"
                    .to_string(),
            ));
        }
    }
    Ok(())
}

/// Riferimenti della coda (formati già validati): audio, operatori
/// autorizzati, giri e uscite.
async fn check_queue_references(db: &Database, queue: &Queue) -> Result<(), TelephonyError> {
    let own = Ref::Queue(queue.number.clone());
    for name in queue.sounds() {
        if crate::sound::find_sound(db, name).await?.is_none() {
            return Err(TelephonyError::NotFound(format!(
                "l'audio '{name}' non esiste"
            )));
        }
    }
    for agent in &queue.dynamic_agents {
        if crate::extension::find_extension(db, agent).await?.is_none() {
            return Err(TelephonyError::NotFound(format!(
                "l'interno '{agent}' non esiste"
            )));
        }
    }
    let steps: Vec<CallStep<'_>> = queue.steps().collect();
    reject_cycle(db, own.clone(), &steps).await?;
    let exits: Vec<&Destination> = queue.exits().collect();
    check_destinations(db, &exits, None).await?;
    crate::conference::check_exposure_of(db, &own, queue.references()).await
}

fn map_duplicate(error: mongodb::error::Error) -> TelephonyError {
    if is_duplicate_key_error(&error) {
        TelephonyError::AlreadyExists
    } else {
        TelephonyError::Db(error)
    }
}

/// Crea una coda con i valori predefiniti (vedi [`Queue::new`]).
pub async fn create_queue(
    db: &Database,
    number: &str,
    display_name: &str,
    strategy: QueueStrategy,
    members: Vec<String>,
) -> Result<Queue, TelephonyError> {
    insert_queue(db, &Queue::new(number, display_name, strategy, members)).await
}

/// Crea la coda con tutti i campi (`created_at` è quello del momento).
/// `AlreadyExists` se il numero è usato da un interno, una coda, un IVR o un
/// ring group; `NotFound` per un audio, un operatore autorizzato o
/// un'uscita inesistenti; `Cycle` se un'uscita chiude un giro.
pub async fn insert_queue(db: &Database, queue: &Queue) -> Result<Queue, TelephonyError> {
    // `new` è riservato (pagina di creazione della UI), come per i trunk.
    validate_queue(queue)?;
    // Interni, code, IVR e ring group condividono il context dialplan:
    // vedi la nota analoga in `create_extension`.
    if crate::references::number_taken(db, &queue.number)
        .await?
        .is_some()
    {
        return Err(TelephonyError::AlreadyExists);
    }
    check_queue_references(db, queue).await?;
    let queue = Queue {
        created_at: DateTime::now(),
        ..queue.clone()
    };
    db.collection::<Queue>(QUEUES_COLLECTION)
        .insert_one(queue.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(queue)
}

pub async fn find_queue(db: &Database, number: &str) -> Result<Option<Queue>, TelephonyError> {
    Ok(db
        .collection::<Queue>(QUEUES_COLLECTION)
        .find_one(doc! { "_id": number })
        .await?)
}

pub async fn list_queues(db: &Database) -> Result<Vec<Queue>, TelephonyError> {
    let mut cursor = db
        .collection::<Queue>(QUEUES_COLLECTION)
        .find(doc! {})
        // Ordine stabile: la generazione della configurazione non dipende
        // dall\'ordine naturale di MongoDB (che un ripristino cambia).
        .sort(doc! { "_id": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(queue) = cursor.try_next().await? {
        result.push(queue);
    }
    Ok(result)
}

/// Cambia solo nome, strategia e operatori fissi (le pagine del pezzo 1);
/// gli altri campi restano. `false` se la coda non esiste.
pub async fn update_queue(
    db: &Database,
    number: &str,
    display_name: &str,
    strategy: QueueStrategy,
    members: Vec<String>,
) -> Result<bool, TelephonyError> {
    for member in &members {
        validate_identifier(member)?;
    }
    let result = db
        .collection::<Queue>(QUEUES_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": {
                "display_name": display_name,
                "strategy": strategy.as_storage_str(),
                "members": members,
            } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Sostituisce tutti i campi della coda `queue.number` tranne
/// `created_at`, con i controlli di [`insert_queue`]. `false` se non
/// esiste.
pub async fn replace_queue(db: &Database, queue: &Queue) -> Result<bool, TelephonyError> {
    // Il numero è la chiave del documento: non cambia, resta libero.
    validate_queue(queue)?;
    check_queue_references(db, queue).await?;
    let Some(current) = find_queue(db, &queue.number).await? else {
        return Ok(false);
    };
    let replacement = Queue {
        created_at: current.created_at,
        ..queue.clone()
    };
    let result = db
        .collection::<Queue>(QUEUES_COLLECTION)
        .replace_one(doc! { "_id": &queue.number }, replacement)
        .await?;
    Ok(result.matched_count > 0)
}

/// Cancella la coda e le copie dei suoi operatori entrati. `Conflict` se è
/// la destinazione di una rotta in entrata, `InUse` se lo è di un IVR, di un
/// ring group, dell'uscita di un'altra coda o di un passo di un follow-me
/// (vedi `delete_extension`).
pub async fn delete_queue(db: &Database, number: &str) -> Result<bool, TelephonyError> {
    if crate::route::destination_in_use(db, crate::route::DestinationKind::Queue, number).await? {
        return Err(TelephonyError::Conflict(format!(
            "la coda '{number}' è la destinazione di una rotta in entrata"
        )));
    }
    let users = crate::references::destination_users(
        db,
        &crate::references::Ref::Queue(number.to_string()),
    )
    .await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(users));
    }
    let result = db
        .collection::<Queue>(QUEUES_COLLECTION)
        .delete_one(doc! { "_id": number })
        .await?;
    db.collection::<QueueAgentCopy>(QUEUE_AGENTS_COLLECTION)
        .delete_many(doc! { "queue": number })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Copia in MongoDB di un operatore entrato in coda (`*45` o pannello): lo
/// stato che decide è in AstDB, questa copia lo semina dove la chiave manca
/// (prima installazione, ripristino). Nessuna copia = operatore fuori.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueAgentCopy {
    pub queue: String,
    pub extension: String,
    pub paused: bool,
}

/// Scrive (o sostituisce) la copia dell'operatore `extension` nella coda
/// `queue`.
pub async fn save_queue_agent_copy(
    db: &Database,
    copy: &QueueAgentCopy,
) -> Result<(), TelephonyError> {
    validate_identifier(&copy.queue)?;
    validate_identifier(&copy.extension)?;
    db.collection::<QueueAgentCopy>(QUEUE_AGENTS_COLLECTION)
        .replace_one(
            doc! { "queue": &copy.queue, "extension": &copy.extension },
            copy.clone(),
        )
        .upsert(true)
        .await?;
    Ok(())
}

/// Toglie la copia: l'operatore è uscito. `false` se non c'era.
pub async fn remove_queue_agent_copy(
    db: &Database,
    queue: &str,
    extension: &str,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<QueueAgentCopy>(QUEUE_AGENTS_COLLECTION)
        .delete_one(doc! { "queue": queue, "extension": extension })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Copie degli operatori entrati, in ordine di coda e interno.
pub async fn list_queue_agent_copies(db: &Database) -> Result<Vec<QueueAgentCopy>, TelephonyError> {
    let mut cursor = db
        .collection::<QueueAgentCopy>(QUEUE_AGENTS_COLLECTION)
        .find(doc! {})
        .sort(doc! { "queue": 1, "extension": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(copy) = cursor.try_next().await? {
        result.push(copy);
    }
    Ok(result)
}
