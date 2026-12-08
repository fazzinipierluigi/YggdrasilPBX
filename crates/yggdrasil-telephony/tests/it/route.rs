use crate::common;

use mongodb::Database;
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::queue::{QueueStrategy, create_queue};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, MoveDirection, create_inbound_route, create_outbound_route,
    delete_inbound_route, delete_outbound_route, find_inbound_route, find_outbound_route,
    list_inbound_routes, list_outbound_routes, move_outbound_route, routes_using_trunk,
    routes_with_destination, update_inbound_route, update_outbound_route,
};
use yggdrasil_telephony::trunk::create_trunk;

/// Database del tenant `acme` con le migrazioni di telefonia (indici unici)
/// e un trunk `prov`.
async fn tenant_db(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    db
}

fn to_extension(number: &str) -> Destination {
    Destination {
        kind: DestinationKind::Extension,
        number: number.to_string(),
        priority: None,
        greeting: None,
    }
}

#[tokio::test]
async fn outbound_routes_are_listed_by_priority() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;

    create_outbound_route(
        &db,
        "nazionali",
        20,
        "_0X.",
        1,
        "+39",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "internaz",
        10,
        "_00X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        Some("+390612345"),
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "emergenza",
        5,
        "112",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();

    let names: Vec<String> = list_outbound_routes(&db)
        .await
        .unwrap()
        .into_iter()
        .map(|route| route.name)
        .collect();
    assert_eq!(names, ["emergenza", "internaz", "nazionali"]);

    let found = find_outbound_route(&db, "internaz").await.unwrap().unwrap();
    assert_eq!(found.priority, 10);
    assert_eq!(found.pattern, "_00X.");
    assert_eq!(found.strip, 0);
    assert_eq!(found.fallback.trunks, ["prov"]);
    assert_eq!(found.caller_id.as_deref(), Some("+390612345"));
}

#[tokio::test]
async fn duplicate_priority_is_rejected() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;

    create_outbound_route(
        &db,
        "uno",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    let second = create_outbound_route(
        &db,
        "due",
        10,
        "_3X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await;
    assert!(matches!(second, Err(TelephonyError::AlreadyExists)));

    // Anche spostando una rotta esistente sulla priorità di un'altra.
    create_outbound_route(
        &db,
        "tre",
        30,
        "_3X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    let moved = update_outbound_route(
        &db,
        "tre",
        10,
        "_3X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await;
    assert!(matches!(moved, Err(TelephonyError::AlreadyExists)));
}

#[tokio::test]
async fn route_with_missing_trunk_is_not_found() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;

    let outbound = create_outbound_route(
        &db,
        "uno",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("assente"),
        None,
    )
    .await;
    assert!(matches!(outbound, Err(TelephonyError::NotFound(_))));

    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    let inbound = create_inbound_route(
        &db,
        "ingresso",
        "assente",
        "0612345678",
        &to_extension("100"),
    )
    .await;
    assert!(matches!(inbound, Err(TelephonyError::NotFound(_))));

    assert!(list_outbound_routes(&db).await.unwrap().is_empty());
    assert!(list_inbound_routes(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn inbound_route_with_missing_destination_is_not_found() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;

    let to_missing_extension =
        create_inbound_route(&db, "ingresso", "prov", "0612345678", &to_extension("100")).await;
    assert!(matches!(
        to_missing_extension,
        Err(TelephonyError::NotFound(_))
    ));

    // Un interno con quel numero non basta per una destinazione di tipo coda.
    create_extension(&db, "600", "Interno", "acme")
        .await
        .unwrap();
    let to_missing_queue = create_inbound_route(
        &db,
        "ingresso",
        "prov",
        "any",
        &Destination {
            kind: DestinationKind::Queue,
            number: "600".to_string(),
            priority: None,
            greeting: None,
        },
    )
    .await;
    assert!(matches!(to_missing_queue, Err(TelephonyError::NotFound(_))));
    assert!(list_inbound_routes(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn inbound_routes_roundtrip_and_update() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    create_queue(&db, "600", "Vendite", QueueStrategy::RingAll, vec![])
        .await
        .unwrap();

    create_inbound_route(&db, "ingresso", "prov", "0612345678", &to_extension("100"))
        .await
        .unwrap();
    let queue = Destination {
        kind: DestinationKind::Queue,
        number: "600".to_string(),
        priority: None,
        greeting: None,
    };
    assert!(
        update_inbound_route(&db, "ingresso", "prov", "any", &queue)
            .await
            .unwrap()
    );
    let found = find_inbound_route(&db, "ingresso").await.unwrap().unwrap();
    assert_eq!(found.did, "any");
    assert_eq!(found.destination, queue);
    assert!(
        !update_inbound_route(&db, "assente", "prov", "any", &queue)
            .await
            .unwrap()
    );

    assert!(delete_inbound_route(&db, "ingresso").await.unwrap());
    assert!(!delete_inbound_route(&db, "ingresso").await.unwrap());

    create_outbound_route(
        &db,
        "uno",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    assert!(delete_outbound_route(&db, "uno").await.unwrap());
    assert!(find_outbound_route(&db, "uno").await.unwrap().is_none());
}

#[tokio::test]
async fn duplicate_trunk_did_is_rejected() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    create_extension(&db, "101", "Ufficio", "acme")
        .await
        .unwrap();

    create_inbound_route(&db, "uno", "prov", "0612345678", &to_extension("100"))
        .await
        .unwrap();
    let second = create_inbound_route(&db, "due", "prov", "0612345678", &to_extension("101")).await;
    assert!(matches!(second, Err(TelephonyError::AlreadyExists)));

    // Stesso DID su un altro trunk: ammesso.
    create_trunk(&db, "altro", "Altro", "sip.altro.test", 5060, "u", "p")
        .await
        .unwrap();
    create_inbound_route(&db, "tre", "altro", "0612345678", &to_extension("101"))
        .await
        .unwrap();
}

#[tokio::test]
async fn injection_characters_are_rejected() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();

    let pattern = create_outbound_route(
        &db,
        "uno",
        10,
        "_0X.\n[evil]",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await;
    assert!(matches!(pattern, Err(TelephonyError::InvalidValue(_))));

    let prepend = create_outbound_route(
        &db,
        "uno",
        10,
        "_0X.",
        0,
        "1;x",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await;
    assert!(matches!(prepend, Err(TelephonyError::InvalidValue(_))));

    let caller_id = create_outbound_route(
        &db,
        "uno",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        Some("1\n[x]"),
    )
    .await;
    assert!(matches!(caller_id, Err(TelephonyError::InvalidValue(_))));

    let strip = create_outbound_route(
        &db,
        "uno",
        10,
        "_0X.",
        21,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await;
    assert!(matches!(strip, Err(TelephonyError::InvalidValue(_))));

    let did = create_inbound_route(&db, "ingresso", "prov", "1,2", &to_extension("100")).await;
    assert!(matches!(did, Err(TelephonyError::InvalidValue(_))));

    let name = create_outbound_route(
        &db,
        "a-b",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await;
    assert!(matches!(name, Err(TelephonyError::InvalidIdentifier(_))));

    assert!(list_outbound_routes(&db).await.unwrap().is_empty());
    assert!(list_inbound_routes(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn telephony_migration_down_removes_indexes_and_auth_mode() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    let trunks = db.collection::<mongodb::bson::Document>("trunks");
    let trunk = trunks
        .find_one(mongodb::bson::doc! { "_id": "prov" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(trunk.get_str("auth_mode").unwrap(), "registration");

    yggdrasil_db::rollback_to(&db, &TELEPHONY_MIGRATIONS, 0)
        .await
        .unwrap();

    let trunk = trunks
        .find_one(mongodb::bson::doc! { "_id": "prov" })
        .await
        .unwrap()
        .unwrap();
    assert!(!trunk.contains_key("auth_mode"));
    for collection in ["outbound_routes", "inbound_routes"] {
        let names = db
            .collection::<mongodb::bson::Document>(collection)
            .list_index_names()
            .await
            .unwrap_or_default();
        assert!(
            names.iter().all(|name| name == "_id_"),
            "{collection}: {names:?}"
        );
    }
    // Senza indice la priorità duplicata non è più rifiutata: è l'indice a
    // garantirla.
    create_outbound_route(
        &db,
        "uno",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "due",
        10,
        "_3X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    // Riapplicata, la migrazione fallisce sui duplicati invece di perderli.
    assert!(apply_pending(&db, &TELEPHONY_MIGRATIONS).await.is_err());
}

async fn priorities(db: &Database) -> Vec<(String, u32)> {
    list_outbound_routes(db)
        .await
        .unwrap()
        .into_iter()
        .map(|route| (route.name, route.priority))
        .collect()
}

fn pairs(expected: &[(&str, u32)]) -> Vec<(String, u32)> {
    expected
        .iter()
        .map(|(name, priority)| (name.to_string(), *priority))
        .collect()
}

#[tokio::test]
async fn move_outbound_route_swaps_priorities_with_the_neighbour() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    // Priorità non contigue e una rotta sulla priorità 0: la priorità
    // temporanea deve essere libera, non un valore fisso.
    for (name, priority) in [("a", 0), ("b", 1), ("c", 7), ("d", 30)] {
        create_outbound_route(
            &db,
            name,
            priority,
            "_0X.",
            0,
            "",
            &yggdrasil_telephony::route::TrunkGroup::single("prov"),
            None,
        )
        .await
        .unwrap();
    }

    move_outbound_route(&db, "c", MoveDirection::Up)
        .await
        .unwrap();
    assert_eq!(
        priorities(&db).await,
        pairs(&[("a", 0), ("c", 1), ("b", 7), ("d", 30)])
    );

    move_outbound_route(&db, "c", MoveDirection::Down)
        .await
        .unwrap();
    assert_eq!(
        priorities(&db).await,
        pairs(&[("a", 0), ("b", 1), ("c", 7), ("d", 30)])
    );
    move_outbound_route(&db, "b", MoveDirection::Down)
        .await
        .unwrap();
    move_outbound_route(&db, "b", MoveDirection::Down)
        .await
        .unwrap();
    assert_eq!(
        priorities(&db).await,
        pairs(&[("a", 0), ("c", 1), ("d", 7), ("b", 30)])
    );

    // Agli estremi non cambia nulla.
    move_outbound_route(&db, "a", MoveDirection::Up)
        .await
        .unwrap();
    move_outbound_route(&db, "b", MoveDirection::Down)
        .await
        .unwrap();
    assert_eq!(
        priorities(&db).await,
        pairs(&[("a", 0), ("c", 1), ("d", 7), ("b", 30)])
    );

    let missing = move_outbound_route(&db, "assente", MoveDirection::Up).await;
    assert!(matches!(missing, Err(TelephonyError::NotFound(_))));
}

#[tokio::test]
async fn move_outbound_route_with_a_single_route_is_a_no_op() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    create_outbound_route(
        &db,
        "sola",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();

    move_outbound_route(&db, "sola", MoveDirection::Up)
        .await
        .unwrap();
    move_outbound_route(&db, "sola", MoveDirection::Down)
        .await
        .unwrap();

    assert_eq!(priorities(&db).await, pairs(&[("sola", 10)]));
}

#[tokio::test]
async fn references_list_the_names_of_the_blocking_routes() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    create_trunk(&db, "altro", "Altro", "sip.altro.test", 5060, "u", "p")
        .await
        .unwrap();
    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    create_queue(&db, "600", "Vendite", QueueStrategy::RingAll, vec![])
        .await
        .unwrap();
    create_outbound_route(
        &db,
        "uscita_mobile",
        10,
        "_3X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "uscita_altro",
        20,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("altro"),
        None,
    )
    .await
    .unwrap();
    create_inbound_route(&db, "entrata_sede", "prov", "any", &to_extension("100"))
        .await
        .unwrap();
    create_inbound_route(
        &db,
        "entrata_ufficio",
        "altro",
        "0612",
        &to_extension("100"),
    )
    .await
    .unwrap();
    let to_queue = Destination {
        kind: DestinationKind::Queue,
        number: "600".to_string(),
        priority: None,
        greeting: None,
    };
    create_inbound_route(&db, "entrata_vendite", "altro", "0613", &to_queue)
        .await
        .unwrap();

    assert_eq!(
        routes_using_trunk(&db, "prov").await.unwrap(),
        ["entrata_sede", "uscita_mobile"]
    );
    assert_eq!(
        routes_with_destination(&db, DestinationKind::Extension, "100")
            .await
            .unwrap(),
        ["entrata_sede", "entrata_ufficio"]
    );
    assert_eq!(
        routes_with_destination(&db, DestinationKind::Queue, "600")
            .await
            .unwrap(),
        ["entrata_vendite"]
    );
    // Il tipo conta: nessuna coda 100.
    assert!(
        routes_with_destination(&db, DestinationKind::Queue, "100")
            .await
            .unwrap()
            .is_empty()
    );
    assert!(routes_using_trunk(&db, "nessuno").await.unwrap().is_empty());
}
