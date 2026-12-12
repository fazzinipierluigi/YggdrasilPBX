//! Sale di conferenza del tenant e sessioni dei partecipanti. Vedi
//! `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`,
//! §4 e §8.6-8.7.
//!
//! Una sala è un documento di `conference_rooms` con `_id` uguale al suo
//! numero, che sta nello spazio dei numeri interni
//! ([`crate::references::number_taken`]); il numero non cambia dopo la
//! creazione (le rotte citano la sala per numero). Controlli prima della
//! scrittura e CRUD come per i ring group ([`crate::ring_group`]). I PIN sono
//! [`Secret`]: mai in `Debug`, mai nelle viste ([`ConferenceRoomView`]).
//!
//! Le sessioni (`conference_sessions`) sono una voce per canale ARI: sala,
//! ruolo, silenziato, ingresso. All'avvio si svuotano ([`clear_sessions`]),
//! come `parked_calls`.

use crate::error::TelephonyError;
use crate::references::{Ref, ensure_number_free};
use crate::route::{Destination, InboundRoute, list_inbound_routes};
use crate::validation::{validate_identifier, validate_name};
use crate::voicemail::{Secret, validate_secret_pin};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::ops::RangeInclusive;
use yggdrasil_db::is_duplicate_key_error;

pub const CONFERENCE_ROOMS_COLLECTION: &str = "conference_rooms";
pub const CONFERENCE_SESSIONS_COLLECTION: &str = "conference_sessions";

/// Partecipanti di una sala.
pub const MAX_MEMBERS_RANGE: RangeInclusive<u32> = 2..=200;

fn default_max_members() -> u32 {
    50
}

fn default_announce_count() -> bool {
    true
}

/// Ruolo di chi è in sala.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Moderatore: blocca la sala, silenzia, espelle.
    Admin,
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConferenceRoom {
    pub name: String,
    /// Numero della sala (`_id`): nello spazio comune dei numeri.
    #[serde(rename = "_id")]
    pub number: String,
    /// Facoltativo; obbligatorio se `trunk_reachable`.
    #[serde(default)]
    pub user_pin: Option<Secret>,
    #[serde(default)]
    pub admin_pin: Option<Secret>,
    #[serde(default = "default_max_members")]
    pub max_members: u32,
    /// I partecipanti attendono (con la musica) che entri un moderatore.
    #[serde(default)]
    pub wait_for_admin: bool,
    /// Quando esce l'ultimo moderatore la sala si chiude.
    #[serde(default)]
    pub end_on_admin_leave: bool,
    /// I partecipanti entrano silenziati.
    #[serde(default)]
    pub muted_on_join: bool,
    /// All'ingresso annuncia quanti sono presenti.
    #[serde(default = "default_announce_count")]
    pub announce_count: bool,
    /// Suono quando qualcuno entra o esce.
    #[serde(default)]
    pub join_leave_sound: bool,
    /// Classe di musica d'attesa; assente: quella predefinita.
    #[serde(default)]
    pub music_class: Option<String>,
    /// Una rotta in entrata o un IVR raggiungibile da trunk può portarci.
    #[serde(default)]
    pub trunk_reachable: bool,
    /// Registra la sala dal primo partecipante a quando si svuota.
    #[serde(default)]
    pub record: bool,
    /// Audio dell'avviso a chi entra; assente: `conf-now-recording`.
    #[serde(default)]
    pub record_announce_sound: Option<String>,
}

impl ConferenceRoom {
    /// Sala senza PIN, con i valori predefiniti.
    pub fn new(name: &str, number: &str) -> Self {
        Self {
            name: name.to_string(),
            number: number.to_string(),
            user_pin: None,
            admin_pin: None,
            max_members: default_max_members(),
            wait_for_admin: false,
            end_on_admin_leave: false,
            muted_on_join: false,
            announce_count: default_announce_count(),
            join_leave_sound: false,
            music_class: None,
            trunk_reachable: false,
            record: false,
            record_announce_sound: None,
        }
    }
}

/// Sala come la vedono REST e pannello: senza PIN, solo se ci sono.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConferenceRoomView {
    pub name: String,
    pub number: String,
    pub user_pin_set: bool,
    pub admin_pin_set: bool,
    pub max_members: u32,
    pub wait_for_admin: bool,
    pub end_on_admin_leave: bool,
    pub muted_on_join: bool,
    pub announce_count: bool,
    pub join_leave_sound: bool,
    pub music_class: Option<String>,
    pub trunk_reachable: bool,
    pub record: bool,
    pub record_announce_sound: Option<String>,
}

impl From<&ConferenceRoom> for ConferenceRoomView {
    fn from(room: &ConferenceRoom) -> Self {
        Self {
            name: room.name.clone(),
            number: room.number.clone(),
            user_pin_set: room.user_pin.is_some(),
            admin_pin_set: room.admin_pin.is_some(),
            max_members: room.max_members,
            wait_for_admin: room.wait_for_admin,
            end_on_admin_leave: room.end_on_admin_leave,
            muted_on_join: room.muted_on_join,
            announce_count: room.announce_count,
            join_leave_sound: room.join_leave_sound,
            music_class: room.music_class.clone(),
            trunk_reachable: room.trunk_reachable,
            record: room.record,
            record_announce_sound: room.record_announce_sound.clone(),
        }
    }
}

/// Regole della sala, senza guardare il database: nome e numero, PIN di 4-10
/// cifre, partecipanti da 2 a 200, e il PIN partecipante obbligatorio se la
/// sala è raggiungibile da trunk.
pub fn room_validation(room: &ConferenceRoom) -> Result<(), TelephonyError> {
    validate_name(&room.number)?;
    if !crate::extension::is_numeric_number(&room.number) {
        return Err(TelephonyError::InvalidValue(
            "numero della sala: solo cifre (si compone da un telefono)".to_string(),
        ));
    }
    if room.name.trim().is_empty()
        || room.name.chars().count() > 64
        || room.name.chars().any(char::is_control)
    {
        return Err(TelephonyError::InvalidValue(
            "nome della sala: da 1 a 64 caratteri, senza caratteri di controllo".to_string(),
        ));
    }
    if let Some(pin) = &room.user_pin {
        validate_secret_pin(pin, "PIN partecipanti")?;
    }
    if let Some(pin) = &room.admin_pin {
        validate_secret_pin(pin, "PIN moderatori")?;
    }
    if !MAX_MEMBERS_RANGE.contains(&room.max_members) {
        return Err(TelephonyError::InvalidValue(format!(
            "partecipanti {}: da {} a {}",
            room.max_members,
            MAX_MEMBERS_RANGE.start(),
            MAX_MEMBERS_RANGE.end()
        )));
    }
    if let Some(class) = &room.music_class {
        validate_identifier(class)?;
    }
    if room.trunk_reachable && room.user_pin.is_none() {
        return Err(TelephonyError::InvalidValue(
            "una sala raggiungibile da trunk richiede il PIN dei partecipanti".to_string(),
        ));
    }
    Ok(())
}

/// Confronto di durata costante nella lunghezza del più corto: il tempo non
/// rivela da quale cifra i PIN differiscono.
fn pin_matches(secret: &Secret, entered: &str) -> bool {
    let (a, b) = (secret.expose().as_bytes(), entered.as_bytes());
    let mut diff = a.len() ^ b.len();
    for (x, y) in a.iter().zip(b) {
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

/// Ruolo di chi digita `entered`: il PIN moderatore dà `Admin` (provato per
/// primo, vince se i due PIN coincidono); il PIN partecipante `User`. Senza
/// PIN partecipante si entra subito come `User`, qualunque cosa si digiti. Un
/// PIN sbagliato dà `None`.
pub fn pin_role(room: &ConferenceRoom, entered: &str) -> Option<Role> {
    if !entered.is_empty()
        && room
            .admin_pin
            .as_ref()
            .is_some_and(|pin| pin_matches(pin, entered))
    {
        return Some(Role::Admin);
    }
    match &room.user_pin {
        None => Some(Role::User),
        Some(pin) if !entered.is_empty() && pin_matches(pin, entered) => Some(Role::User),
        Some(_) => None,
    }
}

/// Elementi a cui porta `node` con le sue uscite (nei dati salvati): IVR,
/// ring group e code con le loro destinazioni; un interno con i passi del
/// follow-me e l'uscita del filtro segretaria. Gli altri elementi non
/// portano altrove.
async fn exits_of(db: &Database, node: &Ref) -> Result<Vec<Ref>, TelephonyError> {
    Ok(match node {
        Ref::Ivr(name) => crate::ivr::find_ivr(db, name)
            .await?
            .map(|ivr| ivr.references())
            .unwrap_or_default(),
        Ref::RingGroup(name) => crate::ring_group::find_ring_group(db, name)
            .await?
            .map(|group| group.references())
            .unwrap_or_default(),
        Ref::Queue(number) => crate::queue::find_queue(db, number)
            .await?
            .map(|queue| queue.references())
            .unwrap_or_default(),
        Ref::Extension(number) => {
            let mut refs = crate::extension::find_extension(db, number)
                .await?
                .and_then(|extension| extension.follow_me)
                .map(|follow_me| follow_me.references())
                .unwrap_or_default();
            if let Some(filter) = crate::secretary_filter::find_filter(db, number).await? {
                refs.extend(filter.references());
            }
            refs
        }
        _ => Vec::new(),
    })
}

/// Tutto ciò che si raggiunge da `starts` seguendo le uscite di ogni elemento
/// (`starts` compresi). `skip` è l'elemento che si sta scrivendo: i suoi dati
/// salvati non si seguono, valgono quelli nuovi dati in `starts`. Ogni nodo
/// si visita una volta sola, quindi i giri non fermano la visita.
async fn reach(
    db: &Database,
    starts: Vec<Ref>,
    skip: Option<&Ref>,
) -> Result<HashSet<Ref>, TelephonyError> {
    let mut visited: HashSet<Ref> = HashSet::new();
    let mut pending = starts;
    while let Some(node) = pending.pop() {
        if !visited.insert(node.clone()) || skip == Some(&node) {
            continue;
        }
        pending.extend(exits_of(db, &node).await?);
    }
    Ok(visited)
}

/// Elementi raggiunti da una rotta in entrata, direttamente o attraverso
/// qualunque uscita (nei dati salvati).
async fn trunk_reachable_set(db: &Database) -> Result<HashSet<Ref>, TelephonyError> {
    let roots: Vec<Ref> = list_inbound_routes(db)
        .await?
        .iter()
        .flat_map(InboundRoute::destinations)
        .filter_map(Destination::target)
        .collect();
    reach(db, roots, None).await
}

/// `refs` (le uscite di un elemento raggiunto da trunk) non portano, nemmeno
/// attraverso altre uscite, a una sala con `trunk_reachable` spento.
/// `InvalidValue` con il numero della sala.
pub(crate) async fn check_trunk_exposure(
    db: &Database,
    refs: Vec<Ref>,
    skip: Option<&Ref>,
) -> Result<(), TelephonyError> {
    for node in reach(db, refs, skip).await? {
        if let Ref::Conference(number) = node
            && let Some(room) = find_room(db, &number).await?
            && !room.trunk_reachable
        {
            return Err(TelephonyError::InvalidValue(format!(
                "la sala '{}' non è raggiungibile da trunk",
                room.number
            )));
        }
    }
    Ok(())
}

/// Come [`check_trunk_exposure`] per le uscite `refs` di `own`, ma solo se
/// una rotta in entrata porta a `own` (nei dati salvati): un elemento non
/// raggiunto da trunk può puntare a qualunque sala.
pub(crate) async fn check_exposure_of(
    db: &Database,
    own: &Ref,
    refs: Vec<Ref>,
) -> Result<(), TelephonyError> {
    if trunk_reachable_set(db).await?.contains(own) {
        check_trunk_exposure(db, refs, Some(own)).await?;
    }
    Ok(())
}

/// Formati e numero libero nello spazio dei numeri.
async fn check_room(db: &Database, room: &ConferenceRoom) -> Result<(), TelephonyError> {
    room_validation(room)?;
    ensure_number_free(db, &room.number, &Ref::Conference(room.number.clone())).await
}

fn map_duplicate(error: mongodb::error::Error) -> TelephonyError {
    if is_duplicate_key_error(&error) {
        TelephonyError::AlreadyExists
    } else {
        TelephonyError::Db(error)
    }
}

fn rooms(db: &Database) -> mongodb::Collection<ConferenceRoom> {
    db.collection::<ConferenceRoom>(CONFERENCE_ROOMS_COLLECTION)
}

/// Crea la sala. `AlreadyExists` se il numero è di un altro elemento o il
/// nome c'è già.
pub async fn create_room(
    db: &Database,
    room: &ConferenceRoom,
) -> Result<ConferenceRoom, TelephonyError> {
    check_room(db, room).await?;
    rooms(db)
        .insert_one(room.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(room.clone())
}

pub async fn find_room(
    db: &Database,
    number: &str,
) -> Result<Option<ConferenceRoom>, TelephonyError> {
    Ok(rooms(db).find_one(doc! { "_id": number }).await?)
}

/// Sale per numero.
pub async fn list_rooms(db: &Database) -> Result<Vec<ConferenceRoom>, TelephonyError> {
    let mut cursor = rooms(db).find(doc! {}).sort(doc! { "_id": 1 }).await?;
    let mut result = Vec::new();
    while let Some(room) = cursor.try_next().await? {
        result.push(room);
    }
    Ok(result)
}

/// Sostituisce tutti i campi della sala `room.number`, con i controlli di
/// [`create_room`]. `Conflict` se toglie «raggiungibile da trunk» a una sala
/// che una rotta in entrata, o un IVR raggiungibile da trunk, usa. `false`
/// se non esiste.
pub async fn update_room(db: &Database, room: &ConferenceRoom) -> Result<bool, TelephonyError> {
    check_room(db, room).await?;
    let Some(current) = find_room(db, &room.number).await? else {
        return Ok(false);
    };
    if current.trunk_reachable
        && !room.trunk_reachable
        && trunk_reachable_set(db)
            .await?
            .contains(&Ref::Conference(room.number.clone()))
    {
        return Err(TelephonyError::Conflict(format!(
            "la sala '{}' è raggiungibile da trunk: una rotta in entrata ci porta, direttamente o attraverso IVR, ring group, code o follow-me",
            room.number
        )));
    }
    let result = rooms(db)
        .replace_one(doc! { "_id": &room.number }, room)
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

/// Cancella la sala. `InUse` con chi la usa (IVR, ring group, code, rotte in
/// entrata…); `false` se non esiste.
pub async fn delete_room(db: &Database, number: &str) -> Result<bool, TelephonyError> {
    let users = crate::references::uses(db, &Ref::Conference(number.to_string())).await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(
            users.iter().map(ToString::to_string).collect(),
        ));
    }
    let result = rooms(db).delete_one(doc! { "_id": number }).await?;
    Ok(result.deleted_count > 0)
}

/// Chi è in sala: una voce per canale ARI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConferenceSession {
    /// Numero della sala.
    pub room: String,
    /// Canale ARI (`_id`).
    #[serde(rename = "_id")]
    pub channel: String,
    pub role: Role,
    pub muted: bool,
    pub joined_at: DateTime,
}

fn sessions(db: &Database) -> mongodb::Collection<ConferenceSession> {
    db.collection::<ConferenceSession>(CONFERENCE_SESSIONS_COLLECTION)
}

/// Registra l'ingresso del canale, non silenziato (il silenziamento d'ingresso
/// si applica con [`set_muted`]). Lo stesso canale non si duplica:
/// l'ultimo ingresso sostituisce il precedente.
pub async fn join_session(
    db: &Database,
    room: &str,
    channel: &str,
    role: Role,
) -> Result<(), TelephonyError> {
    let session = ConferenceSession {
        room: room.to_string(),
        channel: channel.to_string(),
        role,
        muted: false,
        joined_at: DateTime::now(),
    };
    sessions(db)
        .replace_one(doc! { "_id": channel }, session)
        .upsert(true)
        .await?;
    Ok(())
}

/// Toglie il canale; la sessione che c'era, se c'era.
pub async fn leave_session(
    db: &Database,
    channel: &str,
) -> Result<Option<ConferenceSession>, TelephonyError> {
    Ok(sessions(db)
        .find_one_and_delete(doc! { "_id": channel })
        .await?)
}

/// Silenzia o riattiva il canale. `false` se non è in sala.
pub async fn set_muted(db: &Database, channel: &str, muted: bool) -> Result<bool, TelephonyError> {
    let result = sessions(db)
        .update_one(doc! { "_id": channel }, doc! { "$set": { "muted": muted } })
        .await?;
    Ok(result.matched_count > 0)
}

/// Sessioni di una sala o di tutte, per sala e ingresso.
pub async fn list_sessions(
    db: &Database,
    room: Option<&str>,
) -> Result<Vec<ConferenceSession>, TelephonyError> {
    let filter = match room {
        Some(room) => doc! { "room": room },
        None => doc! {},
    };
    let mut cursor = sessions(db)
        .find(filter)
        .sort(doc! { "room": 1, "joined_at": 1, "_id": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(session) = cursor.try_next().await? {
        result.push(session);
    }
    Ok(result)
}

/// Svuota le sessioni (all'avvio: i canali di prima non ci sono più);
/// quante ne ha tolte.
pub async fn clear_sessions(db: &Database) -> Result<u64, TelephonyError> {
    Ok(sessions(db).delete_many(doc! {}).await?.deleted_count)
}
