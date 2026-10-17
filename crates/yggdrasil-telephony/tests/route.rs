mod common;

use mongodb::Database;
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::queue::{QueueStrategy, create_queue};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, create_inbound_route, create_outbound_route,
    delete_inbound_route, delete_outbound_route, find_inbound_route, find_outbound_route,
    list_inbound_routes, list_outbound_routes, update_inbound_route, update_outbound_route,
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
    }
}

#[tokio::test]
async fn outbound_routes_are_listed_by_priority() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;

    create_outbound_route(&db, "nazionali", 20, "_0X.", 1, "+39", "prov", None)
        .await
        .unwrap();
    create_outbound_route(
        &db,
        "internaz",
        10,
        "_00X.",
        0,
        "",
        "prov",
        Some("+390612345"),
    )
    .await
    .unwrap();
    create_outbound_route(&db, "emergenza", 5, "112", 0, "", "prov", None)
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
    assert_eq!(found.trunk, "prov");
    assert_eq!(found.caller_id.as_deref(), Some("+390612345"));
}

#[tokio::test]
async fn duplicate_priority_is_rejected() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;

    create_outbound_route(&db, "uno", 10, "_0X.", 0, "", "prov", None)
        .await
        .unwrap();
    let second = create_outbound_route(&db, "due", 10, "_3X.", 0, "", "prov", None).await;
    assert!(matches!(second, Err(TelephonyError::AlreadyExists)));

    // Anche spostando una rotta esistente sulla priorità di un'altra.
    create_outbound_route(&db, "tre", 30, "_3X.", 0, "", "prov", None)
        .await
        .unwrap();
    let moved = update_outbound_route(&db, "tre", 10, "_3X.", 0, "", "prov", None).await;
    assert!(matches!(moved, Err(TelephonyError::AlreadyExists)));
}

#[tokio::test]
async fn route_with_missing_trunk_is_not_found() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;

    let outbound = create_outbound_route(&db, "uno", 10, "_0X.", 0, "", "assente", None).await;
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

    create_outbound_route(&db, "uno", 10, "_0X.", 0, "", "prov", None)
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

    let pattern = create_outbound_route(&db, "uno", 10, "_0X.\n[evil]", 0, "", "prov", None).await;
    assert!(matches!(pattern, Err(TelephonyError::InvalidValue(_))));

    let prepend = create_outbound_route(&db, "uno", 10, "_0X.", 0, "1;x", "prov", None).await;
    assert!(matches!(prepend, Err(TelephonyError::InvalidValue(_))));

    let caller_id =
        create_outbound_route(&db, "uno", 10, "_0X.", 0, "", "prov", Some("1\n[x]")).await;
    assert!(matches!(caller_id, Err(TelephonyError::InvalidValue(_))));

    let strip = create_outbound_route(&db, "uno", 10, "_0X.", 21, "", "prov", None).await;
    assert!(matches!(strip, Err(TelephonyError::InvalidValue(_))));

    let did = create_inbound_route(&db, "ingresso", "prov", "1,2", &to_extension("100")).await;
    assert!(matches!(did, Err(TelephonyError::InvalidValue(_))));

    let name = create_outbound_route(&db, "a-b", 10, "_0X.", 0, "", "prov", None).await;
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
    create_outbound_route(&db, "uno", 10, "_0X.", 0, "", "prov", None)
        .await
        .unwrap();
    create_outbound_route(&db, "due", 10, "_3X.", 0, "", "prov", None)
        .await
        .unwrap();
    // Riapplicata, la migrazione fallisce sui duplicati invece di perderli.
    assert!(apply_pending(&db, &TELEPHONY_MIGRATIONS).await.is_err());
}
