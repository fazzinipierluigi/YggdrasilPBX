//! IVR del tenant: un audio d'apertura e le opzioni `0`-`9`, `*`, `#`,
//! ognuna verso una destinazione; «nessuna scelta» dopo il timeout ripetuto,
//! «non valida» dopo i tentativi sbagliati. Vedi
//! `docs/superpowers/specs/2026-11-16-phase2-call-apps-design.md`, §3.
//!
//! I riferimenti (audio, destinazioni, classe per le uscite esterne) e i giri
//! chiusi sono controllati prima della scrittura, come per gli orari
//! (controllo e scrittura non sono atomici). Il numero interno facoltativo
//! sta nello spazio di interni, code e ring group; l'indice unico parziale
//! su `number` viene da [`crate::TELEPHONY_MIGRATIONS`] (versione 7).

use crate::error::TelephonyError;
use crate::references::{CallStep, Ref, StepKind, ensure_number_free, reject_cycle};
use crate::route::{Destination, check_destinations, validate_destination};
use crate::validation::{validate_identifier, validate_name};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use yggdrasil_db::is_duplicate_key_error;

pub const IVRS_COLLECTION: &str = "ivrs";

/// Secondi di attesa di una scelta dopo l'audio d'apertura.
pub const IVR_TIMEOUT_RANGE: RangeInclusive<u8> = 1..=30;
/// Ripetizioni dell'audio senza scelta prima di «nessuna scelta».
pub const IVR_REPEATS_RANGE: RangeInclusive<u8> = 0..=10;
/// Scelte non valide ammesse prima di «non valida».
pub const IVR_ATTEMPTS_RANGE: RangeInclusive<u8> = 1..=10;
/// Tasti di un'opzione.
pub const IVR_OPTION_KEYS: [&str; 12] =
    ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "#"];

fn default_timeout_s() -> u8 {
    5
}

fn default_timeout_repeats() -> u8 {
    2
}

fn default_invalid_attempts() -> u8 {
    3
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ivr {
    #[serde(rename = "_id")]
    pub name: String,
    /// Numero interno facoltativo; assente nel documento quando manca.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    /// Audio d'apertura della libreria.
    pub greeting: String,
    /// Tasto (uno di [`IVR_OPTION_KEYS`]) → destinazione.
    #[serde(default)]
    pub options: BTreeMap<String, Destination>,
    #[serde(default = "default_timeout_s")]
    pub timeout_s: u8,
    #[serde(default = "default_timeout_repeats")]
    pub timeout_repeats: u8,
    /// Destinazione «nessuna scelta».
    pub no_input: Destination,
    /// Audio della libreria per l'opzione non valida; assente → quello di
    /// sistema.
    #[serde(default)]
    pub invalid_sound: Option<String>,
    #[serde(default = "default_invalid_attempts")]
    pub invalid_attempts: u8,
    /// Destinazione «non valida».
    pub invalid: Destination,
    /// Chi chiama può comporre il numero di un interno del tenant.
    #[serde(default)]
    pub direct_dial: bool,
    /// Classe di servizio per le uscite esterne: obbligatoria se una
    /// destinazione è `external`.
    #[serde(default)]
    pub external_class: Option<String>,
    pub created_at: DateTime,
}

impl Ivr {
    /// IVR senza opzioni né numero, con i valori predefiniti.
    pub fn new(name: &str, greeting: &str, no_input: Destination, invalid: Destination) -> Self {
        Self {
            name: name.to_string(),
            number: None,
            greeting: greeting.to_string(),
            options: BTreeMap::new(),
            timeout_s: default_timeout_s(),
            timeout_repeats: default_timeout_repeats(),
            no_input,
            invalid_sound: None,
            invalid_attempts: default_invalid_attempts(),
            invalid,
            direct_dial: false,
            external_class: None,
            created_at: DateTime::now(),
        }
    }

    /// Destinazioni delle opzioni (in ordine di tasto), poi «nessuna
    /// scelta» e «non valida».
    pub fn destinations(&self) -> impl Iterator<Item = &Destination> {
        self.options.values().chain([&self.no_input, &self.invalid])
    }

    /// Passi verso le destinazioni: opzioni e «non valida» scelti da chi
    /// chiama, «nessuna scelta» automatico.
    pub fn steps(&self) -> impl Iterator<Item = CallStep<'_>> {
        self.options
            .values()
            .map(|destination| (StepKind::CallerChoice, destination))
            .chain([
                (StepKind::Automatic, &self.no_input),
                (StepKind::CallerChoice, &self.invalid),
            ])
    }

    /// Elementi citati: audio, destinazioni, classe.
    pub fn references(&self) -> Vec<Ref> {
        std::iter::once(Ref::Sound(self.greeting.clone()))
            .chain(self.invalid_sound.iter().cloned().map(Ref::Sound))
            .chain(self.destinations().filter_map(Destination::target))
            .chain(self.external_class.iter().cloned().map(Ref::Class))
            .collect()
    }
}

fn check_range(value: u8, range: &RangeInclusive<u8>, what: &str) -> Result<(), TelephonyError> {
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

/// Formati, poi numero e audio, giri, destinazioni e classe.
async fn check_ivr(db: &Database, ivr: &Ivr) -> Result<(), TelephonyError> {
    if let Some(number) = &ivr.number {
        validate_name(number)?;
    }
    validate_identifier(&ivr.greeting)?;
    if let Some(sound) = &ivr.invalid_sound {
        validate_identifier(sound)?;
    }
    for key in ivr.options.keys() {
        if !IVR_OPTION_KEYS.contains(&key.as_str()) {
            return Err(TelephonyError::InvalidValue(format!(
                "opzione '{}': un solo tasto fra 0-9, '*' e '#'",
                key.escape_debug()
            )));
        }
    }
    check_range(
        ivr.timeout_s,
        &IVR_TIMEOUT_RANGE,
        "attesa della scelta (secondi)",
    )?;
    check_range(
        ivr.timeout_repeats,
        &IVR_REPEATS_RANGE,
        "ripetizioni senza scelta",
    )?;
    check_range(
        ivr.invalid_attempts,
        &IVR_ATTEMPTS_RANGE,
        "tentativi non validi",
    )?;
    let own = Ref::Ivr(ivr.name.clone());
    if let Some(number) = &ivr.number {
        ensure_number_free(db, number, &own).await?;
    }
    for sound in std::iter::once(&ivr.greeting).chain(&ivr.invalid_sound) {
        if crate::sound::find_sound(db, sound).await?.is_none() {
            return Err(TelephonyError::NotFound(format!(
                "l'audio '{sound}' non esiste"
            )));
        }
    }
    for destination in ivr.destinations() {
        validate_destination(destination)?;
    }
    // Il giro prima dell'esistenza: un IVR nuovo che torna su sé stesso è
    // un giro, non una destinazione mancante.
    let steps: Vec<CallStep<'_>> = ivr.steps().collect();
    reject_cycle(db, own.clone(), &steps).await?;
    // Un'opzione che torna sullo stesso IVR («ripeti il menu») esiste già
    // anche quando l'IVR è nuovo.
    let destinations: Vec<&Destination> = ivr
        .destinations()
        .filter(|destination| destination.target().as_ref() != Some(&own))
        .collect();
    check_destinations(db, &destinations, ivr.external_class.as_deref()).await?;
    // Un IVR raggiungibile da trunk porta solo a sale che lo ammettono.
    if crate::conference::trunk_reachable_ivrs(db)
        .await?
        .contains(&ivr.name)
    {
        let all: Vec<&Destination> = ivr.destinations().collect();
        crate::conference::check_trunk_exposure(db, &all, Some(&ivr.name)).await?;
    }
    Ok(())
}

fn map_duplicate(error: mongodb::error::Error) -> TelephonyError {
    if is_duplicate_key_error(&error) {
        TelephonyError::AlreadyExists
    } else {
        TelephonyError::Db(error)
    }
}

/// Crea l'IVR (`created_at` è quello del momento). `AlreadyExists` se il
/// nome c'è già o il numero è di un interno, di una coda, di un altro IVR o
/// di un ring group; `NotFound` per un audio o una destinazione mancante;
/// `ExternalClassRequired` per un'uscita esterna senza classe; `Cycle` se
/// le destinazioni tornerebbero a lui.
pub async fn create_ivr(db: &Database, ivr: &Ivr) -> Result<Ivr, TelephonyError> {
    validate_name(&ivr.name)?;
    check_ivr(db, ivr).await?;
    let ivr = Ivr {
        created_at: DateTime::now(),
        ..ivr.clone()
    };
    db.collection::<Ivr>(IVRS_COLLECTION)
        .insert_one(ivr.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(ivr)
}

pub async fn find_ivr(db: &Database, name: &str) -> Result<Option<Ivr>, TelephonyError> {
    Ok(db
        .collection::<Ivr>(IVRS_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

/// IVR in ordine alfabetico di nome.
pub async fn list_ivrs(db: &Database) -> Result<Vec<Ivr>, TelephonyError> {
    let mut cursor = db
        .collection::<Ivr>(IVRS_COLLECTION)
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(ivr) = cursor.try_next().await? {
        result.push(ivr);
    }
    Ok(result)
}

/// Sostituisce tutti i campi dell'IVR `ivr.name` tranne `created_at`, con i
/// controlli di [`create_ivr`]. `false` se l'IVR non esiste.
pub async fn update_ivr(db: &Database, ivr: &Ivr) -> Result<bool, TelephonyError> {
    check_ivr(db, ivr).await?;
    let Some(current) = find_ivr(db, &ivr.name).await? else {
        return Ok(false);
    };
    let replacement = Ivr {
        created_at: current.created_at,
        ..ivr.clone()
    };
    let result = db
        .collection::<Ivr>(IVRS_COLLECTION)
        .replace_one(doc! { "_id": &ivr.name }, replacement)
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

/// Cancella l'IVR. `InUse` con chi lo usa (altri IVR, ring group, rotte in
/// entrata); `false` se non esiste.
pub async fn delete_ivr(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let users = crate::references::uses(db, &Ref::Ivr(name.to_string())).await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(
            users.iter().map(ToString::to_string).collect(),
        ));
    }
    let result = db
        .collection::<Ivr>(IVRS_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}
