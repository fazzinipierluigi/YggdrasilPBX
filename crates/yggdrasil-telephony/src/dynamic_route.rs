//! Instradamenti dinamici: destinazioni che decidono dove va la chiamata con
//! una sequenza di passi (spec `2026-12-17-phase5-dynamic-routes-design.md`,
//! §8, §11 e §15): il documento della collezione `dynamic_routes` del
//! tenant, i controlli prima della scrittura (passi come gli attuatori,
//! ripiego, classe esterna, limite, giri e catene) e il CRUD.
//!
//! Il nome è un identificatore, unico nel tenant e non modificabile: è il
//! `number` delle destinazioni `dynamic_route` e il nome del context
//! ([`crate::config_gen_dynamic_routes::dynamic_route_context`]). I passi non
//! validi escono tutti insieme in [`TelephonyError::InvalidSteps`], come per
//! gli attuatori; il ripiego non valido in [`TelephonyError::InvalidFallback`].

use crate::actuator::{issue, step_issues, text_of};
use crate::error::TelephonyError;
use crate::references::{CallStep, Ref, StepKind, check_call_graph};
use crate::route::{Destination, DestinationKind, ensure_destination_exists, validate_destination};
use crate::validation::validate_name;
use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{collect_sorted, is_duplicate_key_error};
use yggdrasil_heimdall::compile::Mode;
use yggdrasil_heimdall::limits::{MAX_DYNAMIC_ROUTES_PER_TENANT, TOTAL_S};
use yggdrasil_wire::flow::{Step, walk_steps};

pub use yggdrasil_wire::actuators::FlowLimits;

pub const DYNAMIC_ROUTES_COLLECTION: &str = "dynamic_routes";

/// Un instradamento dinamico.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicRoute {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Spento: la chiamata va subito al ripiego, senza Stasis.
    pub enabled: bool,
    /// Destinazione dell'exten `err`: dove va la chiamata quando la
    /// sequenza non decide.
    pub fallback: Destination,
    /// Obbligatoria se un `goto` o il ripiego portano a `external`.
    #[serde(default)]
    pub external_class: Option<String>,
    pub limits: FlowLimits,
    pub steps: Vec<Step>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

/// Lunghezza massima della descrizione, in caratteri.
const MAX_DESCRIPTION_CHARS: usize = 500;

fn routes(db: &Database) -> mongodb::Collection<DynamicRoute> {
    db.collection::<DynamicRoute>(DYNAMIC_ROUTES_COLLECTION)
}

/// L'instradamento con `_id` uguale a `id`, se c'è.
pub async fn find_dynamic_route(
    db: &Database,
    id: &ObjectId,
) -> Result<Option<DynamicRoute>, TelephonyError> {
    Ok(routes(db).find_one(doc! { "_id": id }).await?)
}

/// L'instradamento di nome `name`, se c'è.
pub async fn find_dynamic_route_by_name(
    db: &Database,
    name: &str,
) -> Result<Option<DynamicRoute>, TelephonyError> {
    Ok(routes(db).find_one(doc! { "name": name }).await?)
}

/// Instradamenti per nome.
pub async fn list_dynamic_routes(db: &Database) -> Result<Vec<DynamicRoute>, TelephonyError> {
    Ok(collect_sorted(&routes(db), doc! {}, doc! { "name": 1 }).await?)
}

/// Quanti instradamenti ha il tenant.
pub async fn count_dynamic_routes(db: &Database) -> Result<u64, TelephonyError> {
    Ok(routes(db).count_documents(doc! {}).await?)
}

impl DynamicRoute {
    /// Destinazione di ogni `goto`, rami compresi, in ordine di visita (il
    /// ripiego escluso).
    pub fn destinations(&self) -> Vec<&Destination> {
        let mut found = Vec::new();
        walk_steps(&self.steps, &mut |_, step| {
            if let Step::Goto(goto) = step {
                found.push(&goto.destination);
            }
        });
        found
    }

    /// Audio citati dai passi (`play`, `read_digits.prompt`).
    pub fn sounds(&self) -> Vec<&str> {
        let mut found = Vec::new();
        walk_steps(&self.steps, &mut |_, step| match step {
            Step::Play(play) => found.push(play.sound.as_str()),
            Step::ReadDigits(digits) => found.extend(digits.prompt.as_deref()),
            _ => {}
        });
        found
    }

    /// Passi verso le destinazioni dei `goto` e verso il ripiego: tutti
    /// automatici (spec §11).
    pub fn steps(&self) -> impl Iterator<Item = CallStep<'_>> {
        self.destinations()
            .into_iter()
            .chain(std::iter::once(&self.fallback))
            .map(|destination| (StepKind::Automatic, destination))
    }

    /// Elementi citati che ne bloccano la cancellazione: audio, destinazioni
    /// dei `goto`, ripiego e classe esterna.
    pub fn references(&self) -> Vec<Ref> {
        self.sounds()
            .into_iter()
            .map(|name| Ref::Sound(name.to_string()))
            .chain(
                self.destinations()
                    .into_iter()
                    .chain(std::iter::once(&self.fallback))
                    .filter_map(crate::references::target_of),
            )
            .chain(self.external_class.iter().cloned().map(Ref::Class))
            .collect()
    }
}

/// Il ripiego: formato ed esistenza. Un ripiego verso l'instradamento
/// stesso non si cerca (magari non è ancora salvato): è un giro, che il
/// controllo dei giri rifiuta. Gli errori di formato e di esistenza
/// diventano `InvalidFallback`.
async fn check_fallback(
    db: &Database,
    route: &DynamicRoute,
    own: &Ref,
) -> Result<(), TelephonyError> {
    let checked = match validate_destination(&route.fallback) {
        Ok(()) if crate::references::target_of(&route.fallback).as_ref() == Some(own) => Ok(()),
        Ok(()) => ensure_destination_exists(db, &route.fallback).await,
        Err(error) => Err(error),
    };
    match checked {
        Ok(()) => Ok(()),
        Err(error) => Err(TelephonyError::InvalidFallback(text_of(error)?)),
    }
}

/// Formati, passi, ripiego, classe esterna, limite (`create`), giri,
/// catene e sale esposte. Pubblica perché il server unisce le righe dei
/// passi a quelle dei segreti senza scrivere.
pub async fn check_dynamic_route(
    db: &Database,
    route: &DynamicRoute,
    create: bool,
) -> Result<(), TelephonyError> {
    validate_name(&route.name)?;
    if route.description.chars().count() > MAX_DESCRIPTION_CHARS
        || route
            .description
            .chars()
            .any(|c| c.is_control() && c != '\n')
    {
        return Err(TelephonyError::InvalidValue(format!(
            "descrizione dell'instradamento: al massimo {MAX_DESCRIPTION_CHARS} caratteri, \
             senza caratteri di controllo"
        )));
    }
    if !TOTAL_S.contains(&route.limits.total_s) {
        return Err(TelephonyError::InvalidValue(format!(
            "tempo complessivo di {} secondi: da {} a {}",
            route.limits.total_s,
            TOTAL_S.start(),
            TOTAL_S.end()
        )));
    }

    let own = Ref::DynamicRoute(route.name.clone());
    let mut issues = step_issues(db, &route.steps, Mode::DynamicRoute, Some(&own)).await?;
    // Da 1 a 100 passi (spec §8.1): la struttura di heimdall ammette una
    // lista vuota, l'instradamento no.
    if route.steps.is_empty() {
        issues.insert(0, issue("steps", "serve almeno un passo"));
    }
    if !issues.is_empty() {
        return Err(TelephonyError::InvalidSteps(issues));
    }
    check_fallback(db, route, &own).await?;

    let external = route
        .destinations()
        .into_iter()
        .chain(std::iter::once(&route.fallback))
        .any(|destination| destination.kind == DestinationKind::External);
    crate::class_of_service::check_external_class(db, route.external_class.as_deref(), external)
        .await?;
    if create {
        if find_dynamic_route_by_name(db, &route.name).await?.is_some() {
            return Err(TelephonyError::AlreadyExists);
        }
        if count_dynamic_routes(db).await? >= MAX_DYNAMIC_ROUTES_PER_TENANT as u64 {
            return Err(TelephonyError::LimitReached(
                MAX_DYNAMIC_ROUTES_PER_TENANT as u32,
            ));
        }
    }
    let steps: Vec<CallStep<'_>> = route.steps().collect();
    check_call_graph(db, own.clone(), &steps).await?;
    // Prima le uscite dei passi, poi il ripiego da solo: una sala interna
    // raggiunta dal ripiego è un errore del ripiego, non dei passi.
    let exits: Vec<Ref> = route
        .destinations()
        .into_iter()
        .filter_map(crate::references::target_of)
        .collect();
    crate::conference::check_exposure_of(db, &own, exits).await?;
    let Some(fallback) = crate::references::target_of(&route.fallback) else {
        return Ok(());
    };
    match crate::conference::check_exposure_of(db, &own, vec![fallback]).await {
        Err(TelephonyError::InvalidValue(message)) => Err(TelephonyError::InvalidFallback(message)),
        other => other,
    }
}

fn map_duplicate(error: mongodb::error::Error) -> TelephonyError {
    if is_duplicate_key_error(&error) {
        TelephonyError::AlreadyExists
    } else {
        TelephonyError::Db(error)
    }
}

/// Crea l'instradamento (`id` e date sono quelli del momento).
/// `AlreadyExists` se il nome c'è già; `InvalidSteps` con una riga per ogni
/// passo non valido; `InvalidFallback`, `ExternalClassRequired`,
/// `LimitReached`, `Cycle`, `ChainTooLong`.
pub async fn create_dynamic_route(
    db: &Database,
    route: &DynamicRoute,
) -> Result<ObjectId, TelephonyError> {
    check_dynamic_route(db, route, true).await?;
    let now = DateTime::now();
    let stored = DynamicRoute {
        id: ObjectId::new(),
        created_at: now,
        updated_at: now,
        ..route.clone()
    };
    routes(db)
        .insert_one(&stored)
        .await
        .map_err(map_duplicate)?;
    Ok(stored.id)
}

/// Sostituisce tutti i campi dell'instradamento `route.id` tranne `name` e
/// `created_at`, con i controlli di [`create_dynamic_route`]. `false` se non
/// esiste. Un `name` diverso da quello salvato è un errore.
pub async fn update_dynamic_route(
    db: &Database,
    route: &DynamicRoute,
) -> Result<bool, TelephonyError> {
    let Some(current) = find_dynamic_route(db, &route.id).await? else {
        return Ok(false);
    };
    if current.name != route.name {
        return Err(TelephonyError::InvalidValue(
            "il nome dell'instradamento non si modifica".to_string(),
        ));
    }
    check_dynamic_route(db, route, false).await?;
    let replacement = DynamicRoute {
        created_at: current.created_at,
        updated_at: DateTime::now(),
        ..route.clone()
    };
    let result = routes(db)
        .replace_one(doc! { "_id": &route.id }, &replacement)
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

/// Cancella l'instradamento. `InUse` con chi lo cita (rotte in entrata,
/// IVR, ring group, code, lotti, filtri, attuatori, altri instradamenti);
/// `false` se non esiste.
pub async fn delete_dynamic_route(db: &Database, id: &ObjectId) -> Result<bool, TelephonyError> {
    let Some(current) = find_dynamic_route(db, id).await? else {
        return Ok(false);
    };
    let users = crate::references::uses(db, &Ref::DynamicRoute(current.name.clone())).await?;
    if !users.is_empty() {
        return Err(TelephonyError::InUse(
            users.iter().map(ToString::to_string).collect(),
        ));
    }
    let result = routes(db).delete_one(doc! { "_id": id }).await?;
    Ok(result.deleted_count > 0)
}
