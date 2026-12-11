//! Filtro segretaria dell'interno: le chiamate dirette all'interno
//! squillano prima alle segretarie, tranne quelle che passano. Vedi
//! `docs/superpowers/specs/2026-11-24-phase2-call-services-design.md`, §5.
//!
//! Un filtro per interno (collezione `secretary_filters`, chiave
//! `extension`). Lo stato «attivo» decide in AstDB e `active_copy` ne è la
//! copia in MongoDB, come per il follow-me ([`crate::follow_me`]).
//!
//! **Classe delle uscite esterne.** Come il follow-me, un'uscita `external`
//! usa la classe dell'interno filtrato: senza classe vale tutte le rotte; in
//! scrittura è rifiutata solo se l'interno ne cita una che non esiste.
//!
//! Segretarie e interni che passano devono esistere in scrittura ma non
//! bloccano la cancellazione (come i membri di un ring group). La
//! destinazione di «nessuna risposta» sì. Un filtro segue il suo interno: la
//! cancellazione dell'interno lo toglie.

use crate::error::TelephonyError;
use crate::references::Ref;
use crate::route::{Destination, DestinationKind, ensure_destination_exists, validate_destination};
use crate::validation::{validate_identifier, validate_pattern};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use yggdrasil_db::is_duplicate_key_error;

pub const SECRETARY_FILTERS_COLLECTION: &str = "secretary_filters";

/// Secondi di squillo per segretaria.
pub const FILTER_RING_RANGE: RangeInclusive<u8> = 5..=120;
/// Segretarie al massimo.
pub const MAX_SECRETARIES: usize = 20;
/// Numeri e interni che passano, al massimo per ciascun elenco.
pub const MAX_PASS_ENTRIES: usize = 100;

fn default_ring_seconds() -> u8 {
    20
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum FilterStrategy {
    /// Tutte le segretarie insieme.
    #[default]
    RingAll,
    /// Una alla volta, nell'ordine.
    Ordered,
}

/// Uscita se nessuna segretaria risponde.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(tag = "kind", content = "destination", rename_all = "snake_case")]
pub enum FilterExit {
    /// Fa squillare l'interno filtrato.
    #[default]
    RingTarget,
    Destination(Destination),
    Hangup,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SecretaryFilter {
    /// Interno filtrato.
    pub extension: String,
    /// Copia dello stato «attivo» di AstDB.
    #[serde(default)]
    pub active_copy: bool,
    pub secretaries: Vec<String>,
    #[serde(default)]
    pub strategy: FilterStrategy,
    #[serde(default = "default_ring_seconds")]
    pub ring_seconds: u8,
    /// Numeri o pattern (come le rotte in uscita) che passano.
    #[serde(default)]
    pub pass_numbers: Vec<String>,
    /// Interni che passano, se chiamano da dentro.
    #[serde(default)]
    pub pass_extensions: Vec<String>,
    #[serde(default)]
    pub no_answer: FilterExit,
}

impl SecretaryFilter {
    /// Filtro non attivo con i valori predefiniti (`ring_all`, 20 s, nessuna
    /// eccezione, «nessuna risposta» fa squillare l'interno).
    pub fn new(extension: &str, secretaries: Vec<String>) -> Self {
        Self {
            extension: extension.to_string(),
            active_copy: false,
            secretaries,
            strategy: FilterStrategy::RingAll,
            ring_seconds: default_ring_seconds(),
            pass_numbers: Vec::new(),
            pass_extensions: Vec::new(),
            no_answer: FilterExit::RingTarget,
        }
    }

    /// Elementi citati che ne bloccano la cancellazione: la destinazione di
    /// «nessuna risposta».
    pub fn references(&self) -> Vec<Ref> {
        match &self.no_answer {
            FilterExit::Destination(destination) => destination.target().into_iter().collect(),
            FilterExit::RingTarget | FilterExit::Hangup => Vec::new(),
        }
    }
}

/// Esito del filtro su una chiamata diretta all'interno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterDecision {
    /// La chiamata arriva all'interno senza filtro.
    Pass,
    /// Squillano le segretarie.
    Screen,
}

/// Decide se `caller` passa: l'interno stesso, le sue segretarie, gli
/// interni elencati (solo se `caller_is_internal`) e i numeri o pattern
/// elencati passano; gli altri sono filtrati.
pub fn filter_decision(
    filter: &SecretaryFilter,
    caller: &str,
    caller_is_internal: bool,
) -> FilterDecision {
    let passes = caller == filter.extension
        || filter
            .secretaries
            .iter()
            .any(|secretary| secretary == caller)
        || (caller_is_internal
            && filter
                .pass_extensions
                .iter()
                .any(|extension| extension == caller))
        || filter
            .pass_numbers
            .iter()
            .any(|pattern| crate::config_gen::pattern_matches(pattern, caller));
    if passes {
        FilterDecision::Pass
    } else {
        FilterDecision::Screen
    }
}

/// `*48`: scavalca il filtro solo se chi trasferisce è una segretaria.
pub fn can_bypass(filter: &SecretaryFilter, transferor: &str) -> bool {
    filter
        .secretaries
        .iter()
        .any(|secretary| secretary == transferor)
}

fn check_list<'a>(
    items: &'a [String],
    what: &str,
    check: impl Fn(&'a str) -> Result<(), TelephonyError>,
) -> Result<(), TelephonyError> {
    if items.len() > MAX_PASS_ENTRIES {
        return Err(TelephonyError::InvalidValue(format!(
            "{} {what}: al massimo {MAX_PASS_ENTRIES}",
            items.len()
        )));
    }
    for (index, item) in items.iter().enumerate() {
        check(item)?;
        if items[..index].contains(item) {
            return Err(TelephonyError::InvalidValue(format!(
                "{what}: '{}' è ripetuto",
                item.escape_debug()
            )));
        }
    }
    Ok(())
}

/// Formati del filtro, senza guardare il database: da 1 a
/// [`MAX_SECRETARIES`] segretarie senza ripetizioni e mai l'interno stesso,
/// squillo nei limiti, numeri (pattern) e interni validi e senza
/// ripetizioni, uscita valida e mai l'interno stesso.
pub fn validate_filter(filter: &SecretaryFilter) -> Result<(), TelephonyError> {
    validate_identifier(&filter.extension)?;
    if filter.secretaries.is_empty() || filter.secretaries.len() > MAX_SECRETARIES {
        return Err(TelephonyError::InvalidValue(format!(
            "{} segretarie: da 1 a {MAX_SECRETARIES}",
            filter.secretaries.len()
        )));
    }
    check_list(&filter.secretaries, "segretarie", validate_identifier)?;
    if filter.secretaries.contains(&filter.extension) {
        return Err(TelephonyError::InvalidValue(
            "l'interno filtrato non può essere una segretaria di sé stesso".to_string(),
        ));
    }
    if !FILTER_RING_RANGE.contains(&filter.ring_seconds) {
        return Err(TelephonyError::InvalidValue(format!(
            "squillo di {} secondi: da {} a {}",
            filter.ring_seconds,
            FILTER_RING_RANGE.start(),
            FILTER_RING_RANGE.end()
        )));
    }
    check_list(&filter.pass_numbers, "numeri che passano", validate_pattern)?;
    check_list(
        &filter.pass_extensions,
        "interni che passano",
        validate_identifier,
    )?;
    if let FilterExit::Destination(destination) = &filter.no_answer {
        validate_destination(destination)?;
        if destination.kind == DestinationKind::Extension && destination.number == filter.extension
        {
            return Err(TelephonyError::InvalidValue(
                "«nessuna risposta» non può portare all'interno filtrato: usa «squilla l'interno»"
                    .to_string(),
            ));
        }
    }
    Ok(())
}

async fn ensure_extension(db: &Database, number: &str) -> Result<(), TelephonyError> {
    if crate::extension::find_extension(db, number)
        .await?
        .is_none()
    {
        return Err(TelephonyError::NotFound(format!(
            "l'interno '{number}' non esiste"
        )));
    }
    Ok(())
}

/// Formati, poi esistenza di interno, segretarie, interni e uscita, e classe
/// dell'interno per un'uscita esterna (vedi la nota del modulo).
async fn check_filter(db: &Database, filter: &SecretaryFilter) -> Result<(), TelephonyError> {
    validate_filter(filter)?;
    let Some(extension) = crate::extension::find_extension(db, &filter.extension).await? else {
        return Err(TelephonyError::NotFound(format!(
            "l'interno '{}' non esiste",
            filter.extension
        )));
    };
    for number in filter.secretaries.iter().chain(&filter.pass_extensions) {
        ensure_extension(db, number).await?;
    }
    if let FilterExit::Destination(destination) = &filter.no_answer {
        ensure_destination_exists(db, destination).await?;
        if destination.kind == DestinationKind::External
            && let Some(class) = &extension.class_of_service
            && crate::class_of_service::find_class_of_service(db, class)
                .await?
                .is_none()
        {
            return Err(TelephonyError::NotFound(format!(
                "la classe di servizio '{class}' non esiste"
            )));
        }
    }
    // Con i passi del follow-me salvato: stesso nodo del grafo.
    let mut refs = filter.references();
    if let Some(follow_me) = &extension.follow_me {
        refs.extend(follow_me.references());
    }
    crate::conference::check_exposure_of(db, &Ref::Extension(filter.extension.clone()), refs).await
}

fn filters(db: &Database) -> mongodb::Collection<SecretaryFilter> {
    db.collection::<SecretaryFilter>(SECRETARY_FILTERS_COLLECTION)
}

fn map_duplicate(error: mongodb::error::Error) -> TelephonyError {
    if is_duplicate_key_error(&error) {
        TelephonyError::AlreadyExists
    } else {
        TelephonyError::Db(error)
    }
}

/// Crea il filtro dell'interno. Errori: `AlreadyExists` (l'interno ne ha
/// già uno), `InvalidValue`, `NotFound`.
pub async fn create_filter(
    db: &Database,
    filter: &SecretaryFilter,
) -> Result<SecretaryFilter, TelephonyError> {
    check_filter(db, filter).await?;
    filters(db)
        .insert_one(filter.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(filter.clone())
}

pub async fn find_filter(
    db: &Database,
    extension: &str,
) -> Result<Option<SecretaryFilter>, TelephonyError> {
    Ok(filters(db)
        .find_one(doc! { "extension": extension })
        .await?)
}

/// Filtri in ordine di interno.
pub async fn list_filters(db: &Database) -> Result<Vec<SecretaryFilter>, TelephonyError> {
    let mut cursor = filters(db)
        .find(doc! {})
        .sort(doc! { "extension": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(filter) = cursor.try_next().await? {
        result.push(filter);
    }
    Ok(result)
}

/// Sostituisce i campi del filtro di `filter.extension`, con i controlli di
/// [`create_filter`]; `active_copy` resta quello salvato, perché lo stato
/// lo decide AstDB ([`set_filter_active_copy`]). `false` se non esiste.
pub async fn update_filter(
    db: &Database,
    filter: &SecretaryFilter,
) -> Result<bool, TelephonyError> {
    check_filter(db, filter).await?;
    let Some(current) = find_filter(db, &filter.extension).await? else {
        return Ok(false);
    };
    let replacement = SecretaryFilter {
        active_copy: current.active_copy,
        ..filter.clone()
    };
    let result = filters(db)
        .replace_one(doc! { "extension": &filter.extension }, replacement)
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

/// Aggiorna la copia dello stato «attivo» letto da AstDB. `false` se
/// l'interno non ha un filtro.
pub async fn set_filter_active_copy(
    db: &Database,
    extension: &str,
    active: bool,
) -> Result<bool, TelephonyError> {
    let result = filters(db)
        .update_one(
            doc! { "extension": extension },
            doc! { "$set": { "active_copy": active } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Cancella il filtro dell'interno; `false` se non esiste.
pub async fn delete_filter(db: &Database, extension: &str) -> Result<bool, TelephonyError> {
    let result = filters(db)
        .delete_one(doc! { "extension": extension })
        .await?;
    Ok(result.deleted_count > 0)
}
