//! Lotti di parcheggio del tenant e stato degli slot occupati. Vedi
//! `docs/superpowers/specs/2026-11-24-phase2-call-services-design.md`, §3.
//!
//! Il numero del lotto e ogni numero di slot (`first_slot ..
//! first_slot + slot_count`) stanno nello spazio dei numeri interni
//! ([`crate::references::number_taken`]). Le chiamate sugli slot sono record
//! di `parked_calls`: tutte le transizioni di stato sono aggiornamenti
//! atomici di un solo documento, così due riprese o una ripresa e una
//! scadenza in gara hanno un solo vincitore.

use crate::error::TelephonyError;
use crate::references::{Ref, ensure_number_free};
use crate::route::{Destination, check_destinations};
use crate::validation::{validate_identifier, validate_name};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::options::ReturnDocument;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ops::RangeInclusive;
use yggdrasil_db::is_duplicate_key_error;

pub const PARKING_LOTS_COLLECTION: &str = "parking_lots";
pub const PARKED_CALLS_COLLECTION: &str = "parked_calls";

/// Slot di un lotto.
pub const SLOT_COUNT_RANGE: RangeInclusive<u8> = 1..=100;
/// Secondi di parcheggio prima dell'uscita al timeout.
pub const PARK_TIMEOUT_RANGE: RangeInclusive<u32> = 10..=3600;
/// Numero di slot più alto ammesso (vale per ogni slot del lotto).
pub const MAX_SLOT_NUMBER: u32 = 999_999;

fn default_timeout_s() -> u32 {
    120
}

fn default_announce_slot() -> bool {
    true
}

/// Dove va la chiamata quando il tempo finisce.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "kind", content = "destination", rename_all = "snake_case")]
pub enum ParkTimeout {
    /// Torna a chi l'ha parcheggiata (se non risponde o non è un interno,
    /// va al `fallback` del lotto).
    #[default]
    ReturnToParker,
    Destination(Destination),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParkingLot {
    pub name: String,
    /// Numero del lotto: parcheggia la chiamata sul primo slot libero.
    pub number: String,
    pub first_slot: u32,
    pub slot_count: u8,
    #[serde(default = "default_timeout_s")]
    pub timeout_s: u32,
    #[serde(default)]
    pub on_timeout: ParkTimeout,
    /// Destinazione di riserva: lotto pieno o chi ha parcheggiato non
    /// risponde.
    pub fallback: Destination,
    /// Classe di musica d'attesa di Asterisk.
    #[serde(default)]
    pub music_class: Option<String>,
    /// Annuncia a chi parcheggia il numero dello slot.
    #[serde(default = "default_announce_slot")]
    pub announce_slot: bool,
}

impl ParkingLot {
    /// Lotto con i valori predefiniti (120 s, ritorno a chi ha parcheggiato,
    /// annuncio dello slot).
    pub fn new(
        name: &str,
        number: &str,
        first_slot: u32,
        slot_count: u8,
        fallback: Destination,
    ) -> Self {
        Self {
            name: name.to_string(),
            number: number.to_string(),
            first_slot,
            slot_count,
            timeout_s: default_timeout_s(),
            on_timeout: ParkTimeout::ReturnToParker,
            fallback,
            music_class: None,
            announce_slot: true,
        }
    }

    /// Numeri degli slot, in ordine.
    pub fn slots(&self) -> RangeInclusive<u32> {
        // Con `slot_count` zero l'intervallo è vuoto (validazione a parte);
        // la somma satura, così non va mai in overflow.
        self.first_slot
            ..=self
                .first_slot
                .saturating_add(u32::from(self.slot_count))
                .saturating_sub(1)
    }

    pub fn contains_slot(&self, slot: u32) -> bool {
        self.slot_count > 0 && self.slots().contains(&slot)
    }

    /// Elementi citati che ne bloccano la cancellazione: destinazione di
    /// riserva e di timeout.
    pub fn references(&self) -> Vec<Ref> {
        let timeout = match &self.on_timeout {
            ParkTimeout::Destination(destination) => Some(destination),
            ParkTimeout::ReturnToParker => None,
        };
        std::iter::once(&self.fallback)
            .chain(timeout)
            .filter_map(Destination::target)
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ParkState {
    /// Slot prenotato da una consultazione: nessuna chiamata parcheggiata.
    Reserved,
    /// Chiamata in attesa sullo slot.
    Parked,
    /// Ripresa: i due canali sono collegati.
    Connected,
}

/// Chiamata su uno slot (collezione `parked_calls`, indice unico
/// `(lot, slot)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParkedCall {
    pub lot: String,
    pub slot: u32,
    pub channel: String,
    pub state: ParkState,
    /// Interno che ha parcheggiato, se noto.
    #[serde(default)]
    pub parked_by: Option<String>,
    pub caller: String,
    pub parked_at: DateTime,
    /// Momento del timeout.
    pub deadline: DateTime,
    /// Bridge della ripresa, una volta `Connected`.
    #[serde(default)]
    pub bridge: Option<String>,
}

/// Slot per una chiamata: quello richiesto se è del lotto e libero, altrimenti
/// il primo libero; `None` con il lotto pieno.
pub fn pick_slot(
    lot: &ParkingLot,
    requested: Option<u32>,
    occupied: &BTreeSet<u32>,
) -> Option<u32> {
    if let Some(slot) = requested
        && lot.contains_slot(slot)
        && !occupied.contains(&slot)
    {
        return Some(slot);
    }
    if lot.slot_count == 0 {
        return None;
    }
    lot.slots().find(|slot| !occupied.contains(slot))
}

/// Slot occupati che il lotto `new` non ha più rispetto a `old`, in ordine.
pub fn occupied_in_removed_range(
    old: &ParkingLot,
    new: &ParkingLot,
    occupied: &BTreeSet<u32>,
) -> Vec<u32> {
    occupied
        .iter()
        .copied()
        .filter(|slot| old.contains_slot(*slot) && !new.contains_slot(*slot))
        .collect()
}

fn range_error(what: &str, value: impl std::fmt::Display, min: u32, max: u32) -> TelephonyError {
    TelephonyError::InvalidValue(format!("{what} {value}: da {min} a {max}"))
}

/// Formati, poi numeri nello spazio comune e destinazioni.
async fn check_lot(db: &Database, lot: &ParkingLot) -> Result<(), TelephonyError> {
    validate_name(&lot.name)?;
    validate_name(&lot.number)?;
    if !SLOT_COUNT_RANGE.contains(&lot.slot_count) {
        return Err(range_error(
            "slot",
            lot.slot_count,
            u32::from(*SLOT_COUNT_RANGE.start()),
            u32::from(*SLOT_COUNT_RANGE.end()),
        ));
    }
    if !PARK_TIMEOUT_RANGE.contains(&lot.timeout_s) {
        return Err(range_error(
            "timeout di secondi",
            lot.timeout_s,
            *PARK_TIMEOUT_RANGE.start(),
            *PARK_TIMEOUT_RANGE.end(),
        ));
    }
    let last = u64::from(lot.first_slot) + u64::from(lot.slot_count) - 1;
    if lot.first_slot < 1 || last > u64::from(MAX_SLOT_NUMBER) {
        return Err(TelephonyError::InvalidValue(format!(
            "slot da {} a {last}: i numeri vanno da 1 a {MAX_SLOT_NUMBER}",
            lot.first_slot
        )));
    }
    if let Some(class) = &lot.music_class {
        validate_identifier(class)?;
    }
    if lot
        .number
        .parse::<u32>()
        .is_ok_and(|number| lot.contains_slot(number))
    {
        return Err(TelephonyError::InvalidValue(
            "il numero del lotto cade fra i suoi slot".to_string(),
        ));
    }
    let own = Ref::ParkingLot(lot.name.clone());
    ensure_number_free(db, &lot.number, &own).await?;
    for slot in lot.slots() {
        ensure_number_free(db, &slot.to_string(), &own).await?;
    }
    let mut destinations = vec![&lot.fallback];
    if let ParkTimeout::Destination(destination) = &lot.on_timeout {
        destinations.push(destination);
    }
    check_destinations(db, &destinations, None).await
}

fn map_duplicate(error: mongodb::error::Error) -> TelephonyError {
    if is_duplicate_key_error(&error) {
        TelephonyError::AlreadyExists
    } else {
        TelephonyError::Db(error)
    }
}

/// Crea il lotto. Errori: `AlreadyExists` (nome o numeri già presi),
/// `InvalidValue`, `NotFound` (destinazione).
pub async fn create_lot(db: &Database, lot: &ParkingLot) -> Result<ParkingLot, TelephonyError> {
    check_lot(db, lot).await?;
    db.collection::<ParkingLot>(PARKING_LOTS_COLLECTION)
        .insert_one(lot.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(lot.clone())
}

pub async fn find_lot(db: &Database, name: &str) -> Result<Option<ParkingLot>, TelephonyError> {
    Ok(db
        .collection::<ParkingLot>(PARKING_LOTS_COLLECTION)
        .find_one(doc! { "name": name })
        .await?)
}

/// Lotti in ordine alfabetico di nome.
pub async fn list_lots(db: &Database) -> Result<Vec<ParkingLot>, TelephonyError> {
    let mut cursor = db
        .collection::<ParkingLot>(PARKING_LOTS_COLLECTION)
        .find(doc! {})
        .sort(doc! { "name": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(lot) = cursor.try_next().await? {
        result.push(lot);
    }
    Ok(result)
}

async fn occupied_slots(db: &Database, lot: &str) -> Result<BTreeSet<u32>, TelephonyError> {
    Ok(list_parked(db, Some(lot))
        .await?
        .into_iter()
        .map(|call| call.slot)
        .collect())
}

fn busy_conflict(slots: &[u32]) -> TelephonyError {
    let list: Vec<String> = slots.iter().map(ToString::to_string).collect();
    TelephonyError::Conflict(format!("slot occupati: {}", list.join(", ")))
}

/// Sostituisce tutti i campi del lotto `lot.name`, con i controlli di
/// [`create_lot`]. `Conflict` con l'elenco se toglie slot occupati; `false`
/// se non esiste.
pub async fn update_lot(db: &Database, lot: &ParkingLot) -> Result<bool, TelephonyError> {
    check_lot(db, lot).await?;
    let Some(current) = find_lot(db, &lot.name).await? else {
        return Ok(false);
    };
    let busy = occupied_in_removed_range(&current, lot, &occupied_slots(db, &lot.name).await?);
    if !busy.is_empty() {
        return Err(busy_conflict(&busy));
    }
    let result = db
        .collection::<ParkingLot>(PARKING_LOTS_COLLECTION)
        .replace_one(doc! { "name": &lot.name }, lot.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

/// Cancella il lotto. `Conflict` con gli slot occupati, `InUse` se citato
/// (mai oggi: nessuna destinazione porta a un lotto); `false` se non esiste.
pub async fn delete_lot(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let busy: Vec<u32> = occupied_slots(db, name).await?.into_iter().collect();
    if !busy.is_empty() {
        return Err(busy_conflict(&busy));
    }
    let users = crate::references::uses(db, &Ref::ParkingLot(name.to_string())).await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(
            users.iter().map(ToString::to_string).collect(),
        ));
    }
    let result = db
        .collection::<ParkingLot>(PARKING_LOTS_COLLECTION)
        .delete_one(doc! { "name": name })
        .await?;
    Ok(result.deleted_count > 0)
}

fn calls(db: &Database) -> mongodb::Collection<ParkedCall> {
    db.collection::<ParkedCall>(PARKED_CALLS_COLLECTION)
}

/// Occupa lo slot con `call`: `false` se è già preso (indice unico
/// `(lot, slot)`), mai un errore.
pub async fn claim_slot(db: &Database, call: &ParkedCall) -> Result<bool, TelephonyError> {
    match calls(db).insert_one(call.clone()).await {
        Ok(_) => Ok(true),
        Err(error) if is_duplicate_key_error(&error) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Porta lo slot da `Parked` a `new_state` (con il `bridge` se dato) in un
/// solo aggiornamento atomico: fra più chiamanti simultanei ne vince uno.
/// Restituisce il record aggiornato; `None` se lo slot non è `Parked`.
pub async fn take_parked(
    db: &Database,
    lot: &str,
    slot: u32,
    new_state: ParkState,
    bridge: Option<&str>,
) -> Result<Option<ParkedCall>, TelephonyError> {
    let mut set = Document::new();
    set.insert(
        "state",
        mongodb::bson::to_bson(&new_state).map_err(bson_error)?,
    );
    if let Some(bridge) = bridge {
        set.insert("bridge", bridge);
    }
    Ok(calls(db)
        .find_one_and_update(
            doc! { "lot": lot, "slot": i64::from(slot), "state": "parked" },
            doc! { "$set": set },
        )
        .return_document(ReturnDocument::After)
        .await?)
}

fn bson_error(error: mongodb::bson::ser::Error) -> TelephonyError {
    TelephonyError::InvalidValue(format!("stato non serializzabile: {error}"))
}

/// Fa scadere lo slot: toglie il record `Parked` con `deadline <= now` e lo
/// restituisce (lo slot torna libero). Atomico come [`take_parked`]: la
/// scadenza e la ripresa sullo stesso record hanno un solo vincitore. `None`
/// se non c'è, non è `Parked` o non è ancora scaduto.
pub async fn expire_parked(
    db: &Database,
    lot: &str,
    slot: u32,
    now: DateTime,
) -> Result<Option<ParkedCall>, TelephonyError> {
    Ok(calls(db)
        .find_one_and_delete(doc! {
            "lot": lot,
            "slot": i64::from(slot),
            "state": "parked",
            "deadline": { "$lte": now },
        })
        .await?)
}

/// Trasferimento assistito completato: lo slot `Reserved` della
/// consultazione `reserved_by` diventa `Parked` con la chiamata `channel`
/// entrata al suo posto, il numero di chi chiama e la scadenza. Atomico;
/// `false` se lo slot non è più prenotato da quella consultazione.
pub async fn park_reserved(
    db: &Database,
    lot: &str,
    slot: u32,
    reserved_by: &str,
    channel: &str,
    caller: &str,
    deadline: DateTime,
) -> Result<bool, TelephonyError> {
    let result = calls(db)
        .update_one(
            doc! {
                "lot": lot,
                "slot": i64::from(slot),
                "state": "reserved",
                "channel": reserved_by,
            },
            doc! { "$set": {
                "state": "parked",
                "channel": channel,
                "caller": caller,
                "parked_at": DateTime::now(),
                "deadline": deadline,
            } },
        )
        .await?;
    Ok(result.modified_count > 0)
}

/// Il canale `old` dello slot è stato sostituito da `new` (un trasferimento
/// di una delle due parti di una conversazione ripresa mette un canale
/// `Local` al suo posto). `false` se lo slot non è più di `old`.
pub async fn replace_channel(
    db: &Database,
    lot: &str,
    slot: u32,
    old: &str,
    new: &str,
) -> Result<bool, TelephonyError> {
    let result = calls(db)
        .update_one(
            doc! { "lot": lot, "slot": i64::from(slot), "channel": old },
            doc! { "$set": { "channel": new } },
        )
        .await?;
    Ok(result.modified_count > 0)
}

/// Libera lo slot solo se lo occupa ancora `channel`; `false` altrimenti.
pub async fn release_slot(
    db: &Database,
    lot: &str,
    slot: u32,
    channel: &str,
) -> Result<bool, TelephonyError> {
    let result = calls(db)
        .delete_one(doc! { "lot": lot, "slot": i64::from(slot), "channel": channel })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Chiamate sugli slot (di un solo lotto o di tutti), per lotto e slot.
pub async fn list_parked(
    db: &Database,
    lot: Option<&str>,
) -> Result<Vec<ParkedCall>, TelephonyError> {
    let filter = match lot {
        Some(lot) => doc! { "lot": lot },
        None => doc! {},
    };
    let mut cursor = calls(db)
        .find(filter)
        .sort(doc! { "lot": 1, "slot": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(call) = cursor.try_next().await? {
        result.push(call);
    }
    Ok(result)
}
