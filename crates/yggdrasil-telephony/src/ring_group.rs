//! Ring group del tenant: interni e numeri esterni che squillano insieme
//! (`all`), uno alla volta (`ordered`) o ripartendo dal successivo di chi ha
//! risposto l'ultima volta (`memory`), poi una destinazione se nessuno
//! risponde. Vedi
//! `docs/superpowers/specs/2026-11-16-phase2-call-apps-design.md`, §4.
//!
//! Controlli prima della scrittura come per gli IVR ([`crate::ivr`]);
//! l'indice unico parziale su `number` viene dalla migrazione 7.

use crate::error::TelephonyError;
use crate::references::{CallStep, Ref, StepKind, ensure_number_free, reject_cycle};
use crate::route::{Destination, check_destinations, validate_destination};
use crate::validation::{
    validate_cid_prefix, validate_external_number, validate_identifier, validate_name,
};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use yggdrasil_db::is_duplicate_key_error;

pub const RING_GROUPS_COLLECTION: &str = "ring_groups";

/// Secondi di squillo: per membro con `ordered`/`memory`, in tutto con
/// `all`.
pub const RING_SECONDS_RANGE: RangeInclusive<u8> = 5..=120;
/// Massimo di membri di un ring group.
pub const MAX_RING_MEMBERS: usize = 50;

fn default_ring_s() -> u8 {
    20
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum RingStrategy {
    /// Tutti insieme.
    #[default]
    All,
    /// Uno alla volta, nell'ordine.
    Ordered,
    /// Uno alla volta, dal successivo di chi ha risposto l'ultima volta
    /// (stato in AstDB, scritto dal dialplan).
    Memory,
}

/// Membro: un interno del tenant (squillano tutti i suoi telefoni) o un
/// numero esterno (esce con la classe del ring group).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum RingMember {
    Extension(String),
    External(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingGroup {
    #[serde(rename = "_id")]
    pub name: String,
    /// Numero interno facoltativo; assente nel documento quando manca.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    #[serde(default)]
    pub strategy: RingStrategy,
    pub members: Vec<RingMember>,
    #[serde(default = "default_ring_s")]
    pub ring_s: u8,
    /// Destinazione se nessuno risponde.
    pub no_answer: Destination,
    /// Prefisso del nome chiamante («Vendite: »).
    #[serde(default)]
    pub cid_prefix: Option<String>,
    /// Conferma «premi 1» sui membri esterni.
    #[serde(default)]
    pub confirm_external: bool,
    /// Classe di servizio per le uscite esterne: obbligatoria con un membro
    /// esterno o una destinazione `external`.
    #[serde(default)]
    pub external_class: Option<String>,
    pub created_at: DateTime,
}

impl RingGroup {
    /// Ring group `all` senza numero, con i valori predefiniti.
    pub fn new(name: &str, members: Vec<RingMember>, no_answer: Destination) -> Self {
        Self {
            name: name.to_string(),
            number: None,
            strategy: RingStrategy::All,
            members,
            ring_s: default_ring_s(),
            no_answer,
            cid_prefix: None,
            confirm_external: false,
            external_class: None,
            created_at: DateTime::now(),
        }
    }

    /// Passo verso la destinazione: «nessuno risponde», automatico.
    pub fn steps(&self) -> impl Iterator<Item = CallStep<'_>> {
        std::iter::once((StepKind::Automatic, &self.no_answer))
    }

    /// Elementi citati che ne bloccano la cancellazione: destinazione e
    /// classe. Gli interni membri no: si cancellano come i membri di una
    /// coda e la generazione li salta (vedi [`RingGroup::member_extensions`]).
    pub fn references(&self) -> Vec<Ref> {
        self.no_answer
            .target()
            .into_iter()
            .chain(self.external_class.iter().cloned().map(Ref::Class))
            .collect()
    }

    /// Numeri degli interni membri.
    pub fn member_extensions(&self) -> impl Iterator<Item = &str> {
        self.members.iter().filter_map(|member| match member {
            RingMember::Extension(number) => Some(number.as_str()),
            RingMember::External(_) => None,
        })
    }
}

/// Formati, poi numero e membri, giri, destinazione e classe.
async fn check_ring_group(db: &Database, group: &RingGroup) -> Result<(), TelephonyError> {
    if let Some(number) = &group.number {
        validate_name(number)?;
    }
    if group.members.is_empty() || group.members.len() > MAX_RING_MEMBERS {
        return Err(TelephonyError::InvalidValue(format!(
            "{} membri: da 1 a {MAX_RING_MEMBERS}",
            group.members.len()
        )));
    }
    for (index, member) in group.members.iter().enumerate() {
        match member {
            RingMember::Extension(number) => validate_identifier(number)?,
            RingMember::External(number) => validate_external_number(number)?,
        }
        if group.members[..index].contains(member) {
            return Err(TelephonyError::InvalidValue(
                "un membro è ripetuto nel ring group".to_string(),
            ));
        }
    }
    if !RING_SECONDS_RANGE.contains(&group.ring_s) {
        return Err(TelephonyError::InvalidValue(format!(
            "squillo di {} secondi: da {} a {}",
            group.ring_s,
            RING_SECONDS_RANGE.start(),
            RING_SECONDS_RANGE.end()
        )));
    }
    if let Some(prefix) = &group.cid_prefix {
        validate_cid_prefix(prefix)?;
    }
    let own = Ref::RingGroup(group.name.clone());
    if let Some(number) = &group.number {
        ensure_number_free(db, number, &own).await?;
    }
    for member in &group.members {
        if let RingMember::Extension(number) = member
            && crate::extension::find_extension(db, number)
                .await?
                .is_none()
        {
            return Err(TelephonyError::NotFound(format!(
                "l'interno '{number}' non esiste"
            )));
        }
    }
    validate_destination(&group.no_answer)?;
    let steps: Vec<CallStep<'_>> = group.steps().collect();
    reject_cycle(db, own.clone(), &steps).await?;
    check_destinations(db, &[&group.no_answer], group.external_class.as_deref()).await?;
    crate::conference::check_exposure_of(db, &own, group.references()).await?;
    let external_member = group
        .members
        .iter()
        .any(|member| matches!(member, RingMember::External(_)));
    crate::class_of_service::check_external_class(
        db,
        group.external_class.as_deref(),
        external_member,
    )
    .await
}

fn map_duplicate(error: mongodb::error::Error) -> TelephonyError {
    if is_duplicate_key_error(&error) {
        TelephonyError::AlreadyExists
    } else {
        TelephonyError::Db(error)
    }
}

/// Crea il ring group (`created_at` è quello del momento). Errori come
/// [`crate::ivr::create_ivr`]: `AlreadyExists`, `NotFound`,
/// `ExternalClassRequired`, `Cycle`.
pub async fn create_ring_group(
    db: &Database,
    group: &RingGroup,
) -> Result<RingGroup, TelephonyError> {
    validate_name(&group.name)?;
    check_ring_group(db, group).await?;
    let group = RingGroup {
        created_at: DateTime::now(),
        ..group.clone()
    };
    db.collection::<RingGroup>(RING_GROUPS_COLLECTION)
        .insert_one(group.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(group)
}

pub async fn find_ring_group(
    db: &Database,
    name: &str,
) -> Result<Option<RingGroup>, TelephonyError> {
    Ok(db
        .collection::<RingGroup>(RING_GROUPS_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

/// Ring group in ordine alfabetico di nome.
pub async fn list_ring_groups(db: &Database) -> Result<Vec<RingGroup>, TelephonyError> {
    let mut cursor = db
        .collection::<RingGroup>(RING_GROUPS_COLLECTION)
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(group) = cursor.try_next().await? {
        result.push(group);
    }
    Ok(result)
}

/// Sostituisce tutti i campi del ring group `group.name` tranne
/// `created_at`, con i controlli di [`create_ring_group`]. `false` se non
/// esiste.
pub async fn update_ring_group(db: &Database, group: &RingGroup) -> Result<bool, TelephonyError> {
    check_ring_group(db, group).await?;
    let Some(current) = find_ring_group(db, &group.name).await? else {
        return Ok(false);
    };
    let replacement = RingGroup {
        created_at: current.created_at,
        ..group.clone()
    };
    let result = db
        .collection::<RingGroup>(RING_GROUPS_COLLECTION)
        .replace_one(doc! { "_id": &group.name }, replacement)
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

/// Cancella il ring group. `InUse` con chi lo usa (IVR, altri ring group,
/// rotte in entrata); `false` se non esiste.
pub async fn delete_ring_group(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let users = crate::references::uses(db, &Ref::RingGroup(name.to_string())).await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(
            users.iter().map(ToString::to_string).collect(),
        ));
    }
    let result = db
        .collection::<RingGroup>(RING_GROUPS_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}
