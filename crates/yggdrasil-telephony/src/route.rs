//! Rotte in uscita (pattern composto → trunk) e in entrata (DID di un trunk
//! → interno o coda) del tenant. Vedi
//! `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`, "Modello dati".
//!
//! Gli indici unici (`outbound_routes.priority`, `inbound_routes.{trunk,did}`)
//! vengono da [`crate::TELEPHONY_MIGRATIONS`]; i riferimenti a trunk e
//! destinazioni sono controllati qui, prima della scrittura (controllo e
//! scrittura non sono atomici: due richieste concorrenti che creano una
//! rotta e cancellano il trunk possono ancora intrecciarsi).

use crate::error::TelephonyError;
use crate::validation::{
    validate_caller_id, validate_did, validate_identifier, validate_pattern, validate_prepend,
};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use yggdrasil_db::is_duplicate_key_error;

pub const OUTBOUND_ROUTES_COLLECTION: &str = "outbound_routes";
pub const INBOUND_ROUTES_COLLECTION: &str = "inbound_routes";

/// Massimo di cifre tolte in testa al numero composto.
const MAX_STRIP: u8 = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundRoute {
    #[serde(rename = "_id")]
    pub name: String,
    /// Ordine di valutazione (più bassa = prima), unico nel tenant.
    pub priority: u32,
    pub pattern: String,
    /// Cifre tolte in testa al numero composto, 0-20.
    pub strip: u8,
    /// Cifre aggiunte in testa alle cifre rimaste.
    pub prepend: String,
    pub trunk: String,
    pub caller_id: Option<String>,
    pub created_at: DateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationKind {
    Extension,
    Queue,
}

impl DestinationKind {
    /// Valore memorizzato su MongoDB, identico a quello di serde.
    pub fn as_storage_str(self) -> &'static str {
        match self {
            DestinationKind::Extension => "extension",
            DestinationKind::Queue => "queue",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Destination {
    pub kind: DestinationKind,
    pub number: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundRoute {
    #[serde(rename = "_id")]
    pub name: String,
    pub trunk: String,
    /// Numero esatto oppure `any`.
    pub did: String,
    pub destination: Destination,
    pub created_at: DateTime,
}

fn map_duplicate(error: mongodb::error::Error) -> TelephonyError {
    if is_duplicate_key_error(&error) {
        TelephonyError::AlreadyExists
    } else {
        TelephonyError::Db(error)
    }
}

async fn ensure_trunk_exists(db: &Database, trunk: &str) -> Result<(), TelephonyError> {
    if crate::trunk::find_trunk(db, trunk).await?.is_none() {
        return Err(TelephonyError::NotFound(format!(
            "il trunk '{trunk}' non esiste"
        )));
    }
    Ok(())
}

fn validate_outbound(
    pattern: &str,
    strip: u8,
    prepend: &str,
    caller_id: Option<&str>,
) -> Result<(), TelephonyError> {
    validate_pattern(pattern)?;
    if strip > MAX_STRIP {
        return Err(TelephonyError::InvalidValue(format!(
            "cifre da togliere {strip}: al massimo {MAX_STRIP}"
        )));
    }
    validate_prepend(prepend)?;
    if let Some(caller_id) = caller_id {
        validate_caller_id(caller_id)?;
    }
    Ok(())
}

/// Valida i campi di una rotta in entrata e verifica che trunk e
/// destinazione esistano.
async fn check_inbound(
    db: &Database,
    trunk: &str,
    did: &str,
    destination: &Destination,
) -> Result<(), TelephonyError> {
    validate_did(did)?;
    validate_identifier(&destination.number)?;
    ensure_trunk_exists(db, trunk).await?;
    let exists = match destination.kind {
        DestinationKind::Extension => crate::extension::find_extension(db, &destination.number)
            .await?
            .is_some(),
        DestinationKind::Queue => crate::queue::find_queue(db, &destination.number)
            .await?
            .is_some(),
    };
    if !exists {
        let label = match destination.kind {
            DestinationKind::Extension => "l'interno",
            DestinationKind::Queue => "la coda",
        };
        return Err(TelephonyError::NotFound(format!(
            "{label} '{}' non esiste",
            destination.number
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn create_outbound_route(
    db: &Database,
    name: &str,
    priority: u32,
    pattern: &str,
    strip: u8,
    prepend: &str,
    trunk: &str,
    caller_id: Option<&str>,
) -> Result<OutboundRoute, TelephonyError> {
    validate_identifier(name)?;
    validate_outbound(pattern, strip, prepend, caller_id)?;
    ensure_trunk_exists(db, trunk).await?;
    let route = OutboundRoute {
        name: name.to_string(),
        priority,
        pattern: pattern.to_string(),
        strip,
        prepend: prepend.to_string(),
        trunk: trunk.to_string(),
        caller_id: caller_id.map(str::to_string),
        created_at: DateTime::now(),
    };
    db.collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .insert_one(route.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(route)
}

pub async fn find_outbound_route(
    db: &Database,
    name: &str,
) -> Result<Option<OutboundRoute>, TelephonyError> {
    Ok(db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

/// Rotte in uscita in ordine di priorità crescente (ordine di valutazione).
pub async fn list_outbound_routes(db: &Database) -> Result<Vec<OutboundRoute>, TelephonyError> {
    let mut cursor = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .find(doc! {})
        .sort(doc! { "priority": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(route) = cursor.try_next().await? {
        result.push(route);
    }
    Ok(result)
}

/// `false` se la rotta non esiste. Priorità già usata da un'altra rotta →
/// `AlreadyExists`.
#[allow(clippy::too_many_arguments)]
pub async fn update_outbound_route(
    db: &Database,
    name: &str,
    priority: u32,
    pattern: &str,
    strip: u8,
    prepend: &str,
    trunk: &str,
    caller_id: Option<&str>,
) -> Result<bool, TelephonyError> {
    validate_outbound(pattern, strip, prepend, caller_id)?;
    ensure_trunk_exists(db, trunk).await?;
    let result = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": {
                "priority": i64::from(priority),
                "pattern": pattern,
                "strip": i32::from(strip),
                "prepend": prepend,
                "trunk": trunk,
                "caller_id": caller_id,
            } },
        )
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

pub async fn delete_outbound_route(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}

pub async fn create_inbound_route(
    db: &Database,
    name: &str,
    trunk: &str,
    did: &str,
    destination: &Destination,
) -> Result<InboundRoute, TelephonyError> {
    validate_identifier(name)?;
    check_inbound(db, trunk, did, destination).await?;
    let route = InboundRoute {
        name: name.to_string(),
        trunk: trunk.to_string(),
        did: did.to_string(),
        destination: destination.clone(),
        created_at: DateTime::now(),
    };
    db.collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .insert_one(route.clone())
        .await
        .map_err(map_duplicate)?;
    Ok(route)
}

pub async fn find_inbound_route(
    db: &Database,
    name: &str,
) -> Result<Option<InboundRoute>, TelephonyError> {
    Ok(db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

/// Rotte in entrata ordinate per trunk e DID.
pub async fn list_inbound_routes(db: &Database) -> Result<Vec<InboundRoute>, TelephonyError> {
    let mut cursor = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .find(doc! {})
        .sort(doc! { "trunk": 1, "did": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(route) = cursor.try_next().await? {
        result.push(route);
    }
    Ok(result)
}

/// `false` se la rotta non esiste. `(trunk, did)` già usati da un'altra
/// rotta → `AlreadyExists`.
pub async fn update_inbound_route(
    db: &Database,
    name: &str,
    trunk: &str,
    did: &str,
    destination: &Destination,
) -> Result<bool, TelephonyError> {
    check_inbound(db, trunk, did, destination).await?;
    let result = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": {
                "trunk": trunk,
                "did": did,
                "destination": {
                    "kind": destination.kind.as_storage_str(),
                    "number": &destination.number,
                },
            } },
        )
        .await
        .map_err(map_duplicate)?;
    Ok(result.matched_count > 0)
}

pub async fn delete_inbound_route(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}

/// Vero se una rotta in uscita o in entrata usa il trunk.
pub(crate) async fn trunk_in_use(db: &Database, trunk: &str) -> Result<bool, TelephonyError> {
    let outbound = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .count_documents(doc! { "trunk": trunk })
        .limit(1)
        .await?;
    if outbound > 0 {
        return Ok(true);
    }
    let inbound = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .count_documents(doc! { "trunk": trunk })
        .limit(1)
        .await?;
    Ok(inbound > 0)
}

/// Vero se una rotta in entrata ha come destinazione l'interno o la coda.
pub(crate) async fn destination_in_use(
    db: &Database,
    kind: DestinationKind,
    number: &str,
) -> Result<bool, TelephonyError> {
    let count = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .count_documents(doc! {
            "destination.kind": kind.as_storage_str(),
            "destination.number": number,
        })
        .limit(1)
        .await?;
    Ok(count > 0)
}
