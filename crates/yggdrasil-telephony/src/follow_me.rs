//! Follow-me dell'interno: dopo lo squillo iniziale dei suoi telefoni, una
//! catena di passi (interno, numero esterno, ring group, coda), ognuno con
//! il suo tempo di squillo. Vedi
//! `docs/superpowers/specs/2026-11-16-phase2-call-apps-design.md`, §6.
//!
//! La catena vive in MongoDB, nel documento dell'interno; lo stato «attivo»
//! decide in AstDB e `active_copy` ne è la copia, che la generazione usa
//! per seminare la chiave dove manca. Un passo `ring_group` o `queue` è
//! finale: la chiamata passa a quell'elemento e la catena finisce lì.
//!
//! **Rotte dei passi esterni (contratto per la generazione).** Il follow-me
//! usa la classe dell'interno, cioè esce dalle stesse rotte che l'interno
//! può comporre con le sue chiamate (come il cellulare «insieme»): un
//! interno con una classe usa solo le rotte di quella classe; un interno
//! **senza** classe usa tutte le rotte, esattamente come le sue chiamate.
//! In scrittura un passo esterno non richiede quindi una classe: è rifiutato
//! solo se l'interno ne cita una che non esiste. Un follow-me migrato da un
//! interno senza classe è valido e modificabile, e togliere la classe a un
//! interno con un follow-me è ammesso.
//!
//! Nel grafo dei giri ([`crate::references`]) l'interno con un follow-me è
//! un nodo e i passi finali sono archi automatici. I passi `extension` ed
//! `external` no: fanno squillare i telefoni dell'interno o il numero
//! insieme a quelli di chi è chiamato, senza il follow-me dell'altro
//! interno (come un membro di un ring group), quindi non portano altrove.

use crate::error::TelephonyError;
use crate::extension::{EXTENSIONS_COLLECTION, Extension, find_extension};
use crate::references::{CallStep, Ref, StepKind, check_call_graph};
use crate::route::{Destination, DestinationKind, ensure_destination_exists, validate_destination};
use mongodb::Database;
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// Secondi di squillo dei telefoni dell'interno prima del primo passo.
pub const INITIAL_RING_RANGE: RangeInclusive<u8> = 5..=120;
/// Secondi di squillo di un passo.
pub const STEP_RING_RANGE: RangeInclusive<u8> = 5..=120;
/// Passi al massimo della catena.
pub const MAX_FOLLOW_ME_STEPS: usize = 10;

fn default_initial_ring_s() -> u8 {
    15
}

fn default_confirm_external() -> bool {
    true
}

/// Passo della catena.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FollowMeStep {
    /// `extension`, `external`, `ring_group` o `queue`.
    pub destination: Destination,
    /// Secondi di squillo ([`STEP_RING_RANGE`]). Su un passo finale
    /// (`ring_group`, `queue`) non si applica: è accettato qualunque valore
    /// e ignorato, perché lì decidono i tempi del ring group o della coda.
    pub ring_s: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FollowMe {
    #[serde(default = "default_initial_ring_s")]
    pub initial_ring_s: u8,
    pub steps: Vec<FollowMeStep>,
    /// Conferma «premi 1 per accettare» sui passi esterni, perché la
    /// segreteria del cellulare non prenda la chiamata.
    #[serde(default = "default_confirm_external")]
    pub confirm_external: bool,
    /// Copia dello stato «attivo» di AstDB.
    #[serde(default)]
    pub active_copy: bool,
}

impl FollowMe {
    /// Follow-me non attivo con i valori predefiniti.
    pub fn new(steps: Vec<FollowMeStep>) -> Self {
        Self {
            initial_ring_s: default_initial_ring_s(),
            steps,
            confirm_external: default_confirm_external(),
            active_copy: false,
        }
    }

    /// Destinazioni dei passi, in ordine.
    pub fn destinations(&self) -> impl Iterator<Item = &Destination> {
        self.steps.iter().map(|step| &step.destination)
    }

    /// Passi che passano la chiamata a un altro nodo: solo quelli finali
    /// (`ring_group`, `queue`), automatici. Vedi la nota del modulo.
    pub fn steps(&self) -> impl Iterator<Item = CallStep<'_>> {
        self.destinations()
            .filter(|destination| is_final(destination.kind))
            .map(|destination| (StepKind::Automatic, destination))
    }

    /// Elementi citati che ne bloccano la cancellazione: interni, ring
    /// group e code dei passi.
    pub fn references(&self) -> Vec<Ref> {
        self.destinations()
            .filter_map(crate::references::target_of)
            .collect()
    }

    /// Un passo esce verso un numero esterno.
    pub fn has_external(&self) -> bool {
        self.destinations()
            .any(|destination| destination.kind == DestinationKind::External)
    }
}

/// Il passo chiude la catena.
fn is_final(kind: DestinationKind) -> bool {
    matches!(kind, DestinationKind::RingGroup | DestinationKind::Queue)
}

fn check_range(value: u8, range: &RangeInclusive<u8>, what: &str) -> Result<(), TelephonyError> {
    if range.contains(&value) {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "{what} di {value} secondi: da {} a {}",
            range.start(),
            range.end()
        )))
    }
}

/// Formati del follow-me dell'interno `owner`, senza guardare il database:
/// squilli nei limiti (non sui passi finali, dove lo squillo è ignorato), da 1 a [`MAX_FOLLOW_ME_STEPS`] passi senza
/// ripetizioni, solo i tipi ammessi, un passo finale solo per ultimo, mai
/// l'interno stesso.
pub fn validate_follow_me(owner: &str, follow_me: &FollowMe) -> Result<(), TelephonyError> {
    check_range(
        follow_me.initial_ring_s,
        &INITIAL_RING_RANGE,
        "squillo iniziale",
    )?;
    let count = follow_me.steps.len();
    if count == 0 || count > MAX_FOLLOW_ME_STEPS {
        return Err(TelephonyError::InvalidValue(format!(
            "follow-me con {count} passi: da 1 a {MAX_FOLLOW_ME_STEPS}"
        )));
    }
    for (index, step) in follow_me.steps.iter().enumerate() {
        let destination = &step.destination;
        match destination.kind {
            DestinationKind::Extension
            | DestinationKind::External
            | DestinationKind::RingGroup
            | DestinationKind::Queue => {}
            other => {
                return Err(TelephonyError::InvalidValue(format!(
                    "un passo del follow-me non può essere di tipo {}: solo interno, numero esterno, ring group o coda",
                    other.as_storage_str()
                )));
            }
        }
        validate_destination(destination)?;
        if !is_final(destination.kind) {
            check_range(step.ring_s, &STEP_RING_RANGE, "squillo del passo")?;
        }
        if is_final(destination.kind) && index + 1 != count {
            return Err(TelephonyError::InvalidValue(
                "un passo verso un ring group o una coda chiude la catena: va per ultimo"
                    .to_string(),
            ));
        }
        if destination.kind == DestinationKind::Extension && destination.number == owner {
            return Err(TelephonyError::InvalidValue(
                "un passo del follow-me non può essere l'interno stesso".to_string(),
            ));
        }
        if follow_me.steps[..index]
            .iter()
            .any(|earlier| earlier.destination == *destination)
        {
            return Err(TelephonyError::InvalidValue(
                "un passo è ripetuto nel follow-me".to_string(),
            ));
        }
    }
    Ok(())
}

/// Formati, esistenza dei passi, classe dell'interno (se ne cita una deve
/// esistere; senza classe i passi esterni usano tutte le rotte, vedi la nota
/// del modulo) e giri chiusi.
async fn check_follow_me(
    db: &Database,
    extension: &Extension,
    follow_me: &FollowMe,
) -> Result<(), TelephonyError> {
    validate_follow_me(&extension.number, follow_me)?;
    for destination in follow_me.destinations() {
        ensure_destination_exists(db, destination).await?;
    }
    if let Some(class) = &extension.class_of_service
        && follow_me.has_external()
        && crate::class_of_service::find_class_of_service(db, class)
            .await?
            .is_none()
    {
        return Err(TelephonyError::NotFound(format!(
            "la classe di servizio '{class}' non esiste"
        )));
    }
    let steps: Vec<CallStep<'_>> = follow_me.steps().collect();
    let own = Ref::Extension(extension.number.clone());
    check_call_graph(db, own.clone(), &steps).await?;
    // Con le uscite del filtro segretaria salvato: stesso nodo del grafo.
    let mut refs = follow_me.references();
    if let Some(filter) = crate::secretary_filter::find_filter(db, &extension.number).await? {
        refs.extend(filter.references());
    }
    crate::conference::check_exposure_of(db, &own, refs).await
}

/// Imposta (o toglie, con `None`) il follow-me dell'interno, `active_copy`
/// compreso. `false` se l'interno non esiste; `InvalidValue` per una
/// postazione condivisa; `NotFound` (anche per la classe dell'interno, se
/// non esiste e c'è un passo esterno) e `Cycle` come
/// le altre applicazioni di chiamata.
pub async fn set_follow_me(
    db: &Database,
    number: &str,
    follow_me: Option<&FollowMe>,
) -> Result<bool, TelephonyError> {
    let Some(mut extension) = find_extension(db, number).await? else {
        return Ok(false);
    };
    extension.follow_me = follow_me.cloned();
    crate::extension::validate_extension_options(&extension)?;
    if let Some(follow_me) = follow_me {
        check_follow_me(db, &extension, follow_me).await?;
    }
    let value = mongodb::bson::to_bson(&extension.follow_me)
        .map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "follow_me": value } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

/// Aggiorna la copia dello stato «attivo» letto da AstDB. `false` se
/// l'interno non esiste o non ha un follow-me.
pub async fn set_follow_me_active_copy(
    db: &Database,
    number: &str,
    active: bool,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number, "follow_me": { "$type": "object" } },
            doc! { "$set": { "follow_me.active_copy": active } },
        )
        .await?;
    Ok(result.matched_count > 0)
}
