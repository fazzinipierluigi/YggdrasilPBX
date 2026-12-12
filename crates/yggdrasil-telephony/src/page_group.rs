//! Gruppi di paging del tenant: un numero interno che annuncia a una lista
//! di interni, con risposta automatica dei telefoni. Vedi
//! `docs/superpowers/specs/2026-11-24-phase2-call-services-design.md`, §4.
//!
//! Il numero sta nello spazio dei numeri interni
//! ([`crate::references::number_taken`]). I membri sono interni del tenant
//! che devono esistere in scrittura, ma non sono riferimenti che bloccano:
//! come i membri di un ring group, un interno si cancella e la generazione
//! lo salta. Le classi autorizzate bloccano invece la cancellazione della
//! classe.

use crate::error::TelephonyError;
use crate::references::{Ref, ensure_number_free};
use crate::validation::{validate_identifier, validate_name};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use yggdrasil_db::is_duplicate_key_error;

pub const PAGE_GROUPS_COLLECTION: &str = "page_groups";

/// Membri di un gruppo di paging.
pub const PAGE_MEMBERS_RANGE: RangeInclusive<usize> = 1..=100;
/// Durata massima dell'annuncio, in secondi.
pub const PAGE_SECONDS_RANGE: RangeInclusive<u32> = 10..=3600;
/// Classi autorizzate al massimo.
pub const MAX_ALLOWED_CLASSES: usize = 50;

fn default_skip_busy() -> bool {
    true
}

fn default_max_seconds() -> u32 {
    120
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum PageMode {
    /// Chi chiama parla, i membri ascoltano muti.
    #[default]
    OneWay,
    /// Tutti possono parlare.
    TwoWay,
}

/// Come i telefoni dei membri rispondono da soli.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum AutoAnswer {
    /// `Call-Info` e `Alert-Info`: la maggior parte dei telefoni.
    #[default]
    Auto,
    CallInfo,
    AlertInfo,
    Intercom,
    /// Il telefono squilla normalmente.
    None,
}

impl AutoAnswer {
    /// Intestazioni SIP (nome, valore) da aggiungere all'invito.
    pub fn headers(&self) -> Vec<(&'static str, &'static str)> {
        const CALL_INFO: (&str, &str) = ("Call-Info", "answer-after=0");
        const AUTO_ANSWER: (&str, &str) = ("Alert-Info", "auto answer");
        match self {
            AutoAnswer::Auto => vec![CALL_INFO, AUTO_ANSWER],
            AutoAnswer::CallInfo => vec![CALL_INFO],
            AutoAnswer::AlertInfo => vec![AUTO_ANSWER],
            AutoAnswer::Intercom => vec![("Alert-Info", "intercom")],
            AutoAnswer::None => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageGroup {
    #[serde(rename = "_id")]
    pub name: String,
    pub number: String,
    /// Interni destinatari dell'annuncio.
    pub members: Vec<String>,
    #[serde(default)]
    pub mode: PageMode,
    /// Salta i membri occupati.
    #[serde(default = "default_skip_busy")]
    pub skip_busy: bool,
    #[serde(default)]
    pub auto_answer: AutoAnswer,
    #[serde(default = "default_max_seconds")]
    pub max_seconds: u32,
    /// Classi di servizio che possono chiamare il gruppo; vuoto = tutti gli
    /// interni del tenant. Un trunk non lo raggiunge mai.
    #[serde(default)]
    pub allowed_classes: Vec<String>,
}

impl PageGroup {
    /// Gruppo `one_way` con i valori predefiniti (occupati saltati,
    /// risposta automatica, 120 s, tutte le classi).
    pub fn new(name: &str, number: &str, members: Vec<String>) -> Self {
        Self {
            name: name.to_string(),
            number: number.to_string(),
            members,
            mode: PageMode::OneWay,
            skip_busy: default_skip_busy(),
            auto_answer: AutoAnswer::Auto,
            max_seconds: default_max_seconds(),
            allowed_classes: Vec::new(),
        }
    }

    /// Elementi citati che ne bloccano la cancellazione: le classi
    /// autorizzate.
    pub fn references(&self) -> Vec<Ref> {
        self.allowed_classes
            .iter()
            .cloned()
            .map(Ref::Class)
            .collect()
    }
}

/// Formati del gruppo, senza guardare il database: nome e numero, da 1 a
/// 100 membri senza ripetizioni, durata nei limiti, classi senza ripetizioni.
pub fn validate_page_group(group: &PageGroup) -> Result<(), TelephonyError> {
    validate_name(&group.name)?;
    validate_name(&group.number)?;
    if !PAGE_MEMBERS_RANGE.contains(&group.members.len()) {
        return Err(TelephonyError::InvalidValue(format!(
            "{} membri: da {} a {}",
            group.members.len(),
            PAGE_MEMBERS_RANGE.start(),
            PAGE_MEMBERS_RANGE.end()
        )));
    }
    for (index, member) in group.members.iter().enumerate() {
        validate_identifier(member)?;
        if group.members[..index].contains(member) {
            return Err(TelephonyError::InvalidValue(
                "un membro è ripetuto nel gruppo di paging".to_string(),
            ));
        }
    }
    if !PAGE_SECONDS_RANGE.contains(&group.max_seconds) {
        return Err(TelephonyError::InvalidValue(format!(
            "durata massima di {} secondi: da {} a {}",
            group.max_seconds,
            PAGE_SECONDS_RANGE.start(),
            PAGE_SECONDS_RANGE.end()
        )));
    }
    if group.allowed_classes.len() > MAX_ALLOWED_CLASSES {
        return Err(TelephonyError::InvalidValue(format!(
            "{} classi autorizzate: al massimo {MAX_ALLOWED_CLASSES}",
            group.allowed_classes.len()
        )));
    }
    for (index, class) in group.allowed_classes.iter().enumerate() {
        validate_name(class)?;
        if group.allowed_classes[..index].contains(class) {
            return Err(TelephonyError::InvalidValue(
                "una classe autorizzata è ripetuta".to_string(),
            ));
        }
    }
    Ok(())
}

/// Formati, poi numero nello spazio comune, membri e classi esistenti.
async fn check_page_group(db: &Database, group: &PageGroup) -> Result<(), TelephonyError> {
    validate_page_group(group)?;
    ensure_number_free(db, &group.number, &Ref::PageGroup(group.name.clone())).await?;
    for member in &group.members {
        if crate::extension::find_extension(db, member)
            .await?
            .is_none()
        {
            return Err(TelephonyError::NotFound(format!(
                "l'interno '{member}' non esiste"
            )));
        }
    }
    for class in &group.allowed_classes {
        if crate::class_of_service::find_class_of_service(db, class)
            .await?
            .is_none()
        {
            return Err(TelephonyError::NotFound(format!(
                "la classe di servizio '{class}' non esiste"
            )));
        }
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

/// Crea il gruppo. Errori: `AlreadyExists` (nome o numero già presi),
/// `InvalidValue`, `NotFound` (membro o classe).
pub async fn create_page_group(
    db: &Database,
    group: &PageGroup,
) -> Result<PageGroup, TelephonyError> {
    check_page_group(db, group).await?;
    db.collection::<PageGroup>(PAGE_GROUPS_COLLECTION)
        .insert_one(group.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(group.clone())
}

pub async fn find_page_group(
    db: &Database,
    name: &str,
) -> Result<Option<PageGroup>, TelephonyError> {
    Ok(db
        .collection::<PageGroup>(PAGE_GROUPS_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

/// Gruppi in ordine alfabetico di nome.
pub async fn list_page_groups(db: &Database) -> Result<Vec<PageGroup>, TelephonyError> {
    let mut cursor = db
        .collection::<PageGroup>(PAGE_GROUPS_COLLECTION)
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(group) = cursor.try_next().await? {
        result.push(group);
    }
    Ok(result)
}

/// Sostituisce tutti i campi del gruppo `group.name`, con i controlli di
/// [`create_page_group`]. `false` se non esiste.
pub async fn update_page_group(db: &Database, group: &PageGroup) -> Result<bool, TelephonyError> {
    check_page_group(db, group).await?;
    let result = db
        .collection::<PageGroup>(PAGE_GROUPS_COLLECTION)
        .replace_one(doc! { "_id": &group.name }, group.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

/// Cancella il gruppo. `InUse` con chi lo cita (mai oggi: nessuna
/// destinazione porta a un gruppo); `false` se non esiste.
pub async fn delete_page_group(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let users = crate::references::uses(db, &Ref::PageGroup(name.to_string())).await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(
            users.iter().map(ToString::to_string).collect(),
        ));
    }
    let result = db
        .collection::<PageGroup>(PAGE_GROUPS_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}
