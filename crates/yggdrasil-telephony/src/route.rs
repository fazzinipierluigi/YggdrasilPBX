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
    validate_caller_id, validate_did, validate_identifier, validate_name, validate_pattern,
    validate_prepend,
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

/// Cifre da togliere in testa al numero composto: al massimo 20.
pub fn validate_strip(strip: u8) -> Result<(), TelephonyError> {
    if strip > MAX_STRIP {
        return Err(TelephonyError::InvalidValue(format!(
            "cifre da togliere {strip}: al massimo {MAX_STRIP}"
        )));
    }
    Ok(())
}

/// L'ordine dei controlli (pattern, cifre da togliere, prefisso, CallerID,
/// dopo il nome) è ripetuto in `yggdrasil-server/src/services/routes.rs`
/// (`check_outbound`) per attribuire l'errore al campo: va cambiato in
/// entrambi.
fn validate_outbound(
    pattern: &str,
    strip: u8,
    prepend: &str,
    caller_id: Option<&str>,
) -> Result<(), TelephonyError> {
    validate_pattern(pattern)?;
    validate_strip(strip)?;
    validate_prepend(prepend)?;
    if let Some(caller_id) = caller_id {
        validate_caller_id(caller_id)?;
    }
    Ok(())
}

/// Valida i campi di una rotta in entrata e verifica che trunk e
/// destinazione esistano.
///
/// L'ordine dei controlli di formato (DID, numero di destinazione, dopo il
/// nome) è ripetuto in `yggdrasil-server/src/services/routes.rs`
/// (`check_inbound`): va cambiato in entrambi.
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
    validate_name(name)?;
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

/// Verso dello spostamento di una rotta in uscita nell'ordine di
/// valutazione: `Up` verso le priorità più basse (valutata prima), `Down`
/// verso le più alte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveDirection {
    Up,
    Down,
}

/// Scambia la priorità della rotta `name` con quella della rotta adiacente
/// nel verso indicato. Già in cima (o in fondo) → nessuna modifica.
/// `NotFound` se la rotta non esiste.
///
/// L'indice unico su `priority` impedisce lo scambio diretto: la rotta passa
/// prima per una priorità temporanea libera (dopo la più alta usata), poi
/// la vicina prende la sua priorità e infine lei quella della vicina (tre
/// aggiornamenti, nessuna violazione dell'indice). Se il secondo o il terzo
/// aggiornamento fallisce, le due rotte tornano alle loro priorità e
/// l'errore va al chiamante.
///
/// Come per gli altri controlli di questo modulo le scritture non sono
/// atomiche: con scritture concorrenti (una rotta creata sulla priorità
/// appena liberata, una cancellata nel frattempo) il ripristino può non
/// riuscire. Allora l'ordine NON è più quello di prima: la rotta resta sulla
/// priorità temporanea, valutata dopo tutte le altre, e il caso finisce nel
/// log come errore. Due rotte con la stessa priorità non ci sono mai.
pub async fn move_outbound_route(
    db: &Database,
    name: &str,
    direction: MoveDirection,
) -> Result<(), TelephonyError> {
    let routes = list_outbound_routes(db).await?;
    let not_found = || TelephonyError::NotFound(format!("la rotta '{name}' non esiste"));
    let index = routes
        .iter()
        .position(|route| route.name == name)
        .ok_or_else(not_found)?;
    let neighbour_index = match direction {
        MoveDirection::Up => index.checked_sub(1),
        MoveDirection::Down => index.checked_add(1),
    };
    let (Some(route), Some(neighbour)) = (
        routes.get(index),
        neighbour_index.and_then(|neighbour| routes.get(neighbour)),
    ) else {
        return Ok(());
    };
    let used: Vec<u32> = routes.iter().map(|route| route.priority).collect();
    let temporary = temporary_priority(&used)
        .ok_or_else(|| TelephonyError::Conflict("nessuna priorità libera".to_string()))?;

    swap_outbound_priorities(
        db,
        (&route.name, route.priority),
        (&neighbour.name, neighbour.priority),
        temporary,
        std::future::ready(()),
    )
    .await
}

/// Priorità temporanea per lo scambio: dopo la più alta usata, così una
/// rotta rimasta lì per un errore è valutata per ultima e non prende le
/// chiamate delle altre; solo se la più alta è `u32::MAX`, la più piccola
/// libera.
fn temporary_priority(used: &[u32]) -> Option<u32> {
    match used.iter().max() {
        None => Some(0),
        Some(&max) => max.checked_add(1).or_else(|| {
            let used: std::collections::HashSet<u32> = used.iter().copied().collect();
            (0..=u32::MAX).find(|priority| !used.contains(priority))
        }),
    }
}

/// Scambio delle priorità di `route` e `neighbour` (nome, priorità attuale)
/// passando per `temporary`, libera. `between` è atteso prima dell'ultima
/// scrittura: in produzione non fa nulla, nei test simula una scrittura
/// concorrente.
async fn swap_outbound_priorities(
    db: &Database,
    route: (&str, u32),
    neighbour: (&str, u32),
    temporary: u32,
    between: impl std::future::Future<Output = ()>,
) -> Result<(), TelephonyError> {
    let (route_name, route_priority) = route;
    let (neighbour_name, neighbour_priority) = neighbour;
    set_outbound_priority(db, route_name, temporary).await?;
    if let Err(error) = set_outbound_priority(db, neighbour_name, route_priority).await {
        if let Err(restore) = set_outbound_priority(db, route_name, route_priority).await {
            tracing::error!(
                "rotta '{route_name}' rimasta sulla priorità temporanea {temporary}: {restore}"
            );
        }
        return Err(error);
    }
    between.await;
    if let Err(error) = set_outbound_priority(db, route_name, neighbour_priority).await {
        // La vicina torna sulla sua priorità (liberando quella della rotta),
        // poi la rotta sulla sua.
        let restored = match set_outbound_priority(db, neighbour_name, neighbour_priority).await {
            Ok(()) => set_outbound_priority(db, route_name, route_priority).await,
            Err(restore) => Err(restore),
        };
        if let Err(restore) = restored {
            tracing::error!(
                "riordino di '{route_name}' e '{neighbour_name}' non ripristinato \
                 ('{route_name}' sulla priorità temporanea {temporary}): {restore}"
            );
        }
        return Err(error);
    }
    Ok(())
}

async fn set_outbound_priority(
    db: &Database,
    name: &str,
    priority: u32,
) -> Result<(), TelephonyError> {
    let result = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": { "priority": i64::from(priority) } },
        )
        .await
        .map_err(map_duplicate)?;
    if result.matched_count == 0 {
        return Err(TelephonyError::NotFound(format!(
            "la rotta '{name}' non esiste"
        )));
    }
    Ok(())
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
    validate_name(name)?;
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

/// Nomi (ordinati, senza ripetizioni) delle rotte in uscita e in entrata
/// che usano il trunk: sono quelle che ne bloccano la cancellazione.
pub async fn routes_using_trunk(db: &Database, trunk: &str) -> Result<Vec<String>, TelephonyError> {
    let mut names = Vec::new();
    let mut outbound = db
        .collection::<OutboundRoute>(OUTBOUND_ROUTES_COLLECTION)
        .find(doc! { "trunk": trunk })
        .await?;
    while let Some(route) = outbound.try_next().await? {
        names.push(route.name);
    }
    let mut inbound = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .find(doc! { "trunk": trunk })
        .await?;
    while let Some(route) = inbound.try_next().await? {
        names.push(route.name);
    }
    names.sort();
    names.dedup();
    Ok(names)
}

/// Nomi (ordinati) delle rotte in entrata che hanno come destinazione
/// l'interno o la coda: sono quelle che ne bloccano la cancellazione.
pub async fn routes_with_destination(
    db: &Database,
    kind: DestinationKind,
    number: &str,
) -> Result<Vec<String>, TelephonyError> {
    let mut cursor = db
        .collection::<InboundRoute>(INBOUND_ROUTES_COLLECTION)
        .find(doc! {
            "destination.kind": kind.as_storage_str(),
            "destination.number": number,
        })
        .sort(doc! { "_id": 1 })
        .await?;
    let mut names = Vec::new();
    while let Some(route) = cursor.try_next().await? {
        names.push(route.name);
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use testcontainers_modules::mongo::Mongo;
    use testcontainers_modules::testcontainers::runners::AsyncRunner;

    #[test]
    fn temporary_priority_follows_the_highest_used() {
        assert_eq!(temporary_priority(&[]), Some(0));
        assert_eq!(temporary_priority(&[0, 1, 7, 30]), Some(31));
        assert_eq!(temporary_priority(&[u32::MAX, 0, 1]), Some(2));
    }

    async fn swap_fixture() -> (
        testcontainers_modules::testcontainers::ContainerAsync<Mongo>,
        Database,
    ) {
        let container = Mongo::default().start().await.unwrap();
        let host = container.get_host().await.unwrap();
        let port = container.get_host_port_ipv4(27017).await.unwrap();
        let mongo = yggdrasil_db::MongoContext::connect(&format!("mongodb://{host}:{port}/"))
            .await
            .unwrap();
        let db = mongo.tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
        yggdrasil_db::apply_pending(&db, &crate::TELEPHONY_MIGRATIONS)
            .await
            .unwrap();
        crate::trunk::create_trunk(&db, "prov", "Provider", "sip.prov.test", 5060, "u", "p")
            .await
            .unwrap();
        for (name, priority) in [("a", 10), ("b", 20), ("c", 30)] {
            create_outbound_route(&db, name, priority, "_0X.", 0, "", "prov", None)
                .await
                .unwrap();
        }
        (container, db)
    }

    async fn priorities(db: &Database) -> Vec<(String, u32)> {
        list_outbound_routes(db)
            .await
            .unwrap()
            .into_iter()
            .map(|route| (route.name, route.priority))
            .collect()
    }

    /// L'ultima scrittura fallisce perché la priorità di destinazione è
    /// stata occupata da un'altra rotta dopo la lettura: il ripristino della
    /// vicina non può riuscire, l'errore torna al chiamante.
    #[tokio::test]
    async fn failed_last_swap_write_on_occupied_priority_returns_the_error() {
        let (_container, db) = swap_fixture().await;

        // Fra la seconda e la terza scrittura un'altra richiesta crea una
        // rotta sulla priorità 20, appena liberata da `b`.
        let concurrent = async {
            create_outbound_route(&db, "d", 20, "_0X.", 0, "", "prov", None)
                .await
                .unwrap();
        };
        let result = swap_outbound_priorities(&db, ("a", 10), ("b", 20), 31, concurrent).await;

        assert!(
            matches!(result, Err(TelephonyError::AlreadyExists)),
            "{result:?}"
        );
        let priorities = priorities(&db).await;
        // `d` tiene la 20: `b` non può tornarci e `a` non può tornare sulla
        // 10 (ora di `b`). `a` resta sulla temporanea, dopo tutte le altre
        // (mai prima: non deve prendere le chiamate di altre rotte).
        assert_eq!(
            priorities,
            [
                ("b".to_string(), 10),
                ("d".to_string(), 20),
                ("c".to_string(), 30),
                ("a".to_string(), 31)
            ]
        );
    }

    /// L'ultima scrittura fallisce perché la rotta è stata cancellata nel
    /// frattempo: la vicina torna sulla sua priorità.
    #[tokio::test]
    async fn failed_last_swap_write_restores_the_neighbour() {
        let (_container, db) = swap_fixture().await;

        let concurrent = async {
            assert!(delete_outbound_route(&db, "a").await.unwrap());
        };
        let result = swap_outbound_priorities(&db, ("a", 10), ("b", 20), 31, concurrent).await;

        assert!(
            matches!(result, Err(TelephonyError::NotFound(_))),
            "{result:?}"
        );
        assert_eq!(
            priorities(&db).await,
            [("b".to_string(), 20), ("c".to_string(), 30)]
        );
    }
}
