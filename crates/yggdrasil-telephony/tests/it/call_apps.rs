//! Destinazioni componibili, IVR, ring group e grafo dei riferimenti (Fase 2
//! pezzo 3, Task 3).

use crate::common;

use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use yggdrasil_db::{TenantSlug, apply_pending, rollback_to};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::class_of_service::{create_class_of_service, delete_class_of_service};
use yggdrasil_telephony::extension::{create_extension, delete_extension, set_extension_options};
use yggdrasil_telephony::ivr::{Ivr, create_ivr, delete_ivr, find_ivr, list_ivrs, update_ivr};
use yggdrasil_telephony::queue::{QueueStrategy, create_queue, delete_queue};
use yggdrasil_telephony::references::{Ref, number_taken, uses, would_cycle};
use yggdrasil_telephony::ring_group::{
    RingGroup, RingMember, RingStrategy, create_ring_group, delete_ring_group, find_ring_group,
    update_ring_group,
};
use yggdrasil_telephony::route::{
    Destination, DestinationKind, INBOUND_ROUTES_COLLECTION, create_inbound_route,
    create_inbound_route_with_class, find_inbound_route, set_inbound_external_class,
    validate_destination,
};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound, delete_sound};
use yggdrasil_telephony::trunk::{TRUNKS_COLLECTION, create_trunk, find_trunk};

async fn tenant(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

fn hangup() -> Destination {
    Destination::new(DestinationKind::Hangup, "")
}

/// Tenant con un audio `benvenuto`, l'interno 100, la coda 600 e la classe
/// `locali`.
async fn furnished(mongo: &common::TestMongo) -> Database {
    let db = tenant(mongo).await;
    create_sound(&db, "benvenuto", None, SoundOrigin::Uploaded, 1000, None)
        .await
        .unwrap();
    create_extension(&db, "100", "Mario", "acme").await.unwrap();
    create_queue(&db, "600", "Supporto", QueueStrategy::RingAll, vec![])
        .await
        .unwrap();
    create_class_of_service(&db, "locali", None, &[])
        .await
        .unwrap();
    db
}

fn ivr(name: &str) -> Ivr {
    Ivr::new(name, "benvenuto", hangup(), hangup())
}

fn ring_group(name: &str, members: Vec<RingMember>) -> RingGroup {
    RingGroup::new(name, members, hangup())
}

// --- Destinazioni ---

#[tokio::test]
async fn phase2_destination_documents_are_read_unchanged() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    db.collection::<Document>(INBOUND_ROUTES_COLLECTION)
        .insert_one(doc! {
            "_id": "vecchia", "trunk": "prov", "did": "any",
            "destination": { "kind": "queue", "number": "600" },
            "rules": [{
                "schedule": "ufficio",
                "destination": { "kind": "extension", "number": "100" },
            }],
            "created_at": DateTime::now(),
        })
        .await
        .unwrap();

    let route = find_inbound_route(&db, "vecchia").await.unwrap().unwrap();
    assert_eq!(route.destination, to(DestinationKind::Queue, "600"));
    assert_eq!(route.destination.priority, None);
    assert_eq!(
        route.rules[0].destination,
        to(DestinationKind::Extension, "100")
    );
    assert_eq!(route.external_class, None);
}

#[test]
fn destination_kinds_are_stored_in_snake_case() {
    for (kind, value) in [
        (DestinationKind::Extension, "extension"),
        (DestinationKind::Queue, "queue"),
        (DestinationKind::Ivr, "ivr"),
        (DestinationKind::RingGroup, "ring_group"),
        (DestinationKind::Sound, "sound"),
        (DestinationKind::Hangup, "hangup"),
        (DestinationKind::External, "external"),
    ] {
        assert_eq!(
            mongodb::bson::to_bson(&kind).unwrap(),
            mongodb::bson::Bson::String(value.to_string())
        );
        assert_eq!(kind.as_storage_str(), value);
    }
    // Senza priorità il documento resta quello del pezzo 2.
    let stored = mongodb::bson::to_document(&to(DestinationKind::Extension, "100")).unwrap();
    assert_eq!(stored, doc! { "kind": "extension", "number": "100" });
}

#[test]
fn priority_is_only_for_queues_and_within_range() {
    let with = |kind, number: &str, priority| Destination {
        greeting: None,
        kind,
        number: number.to_string(),
        priority: Some(priority),
    };
    assert!(validate_destination(&with(DestinationKind::Queue, "600", 0)).is_ok());
    assert!(validate_destination(&with(DestinationKind::Queue, "600", 10)).is_ok());
    assert!(matches!(
        validate_destination(&with(DestinationKind::Queue, "600", 11)),
        Err(TelephonyError::InvalidValue(_))
    ));
    assert!(matches!(
        validate_destination(&with(DestinationKind::Extension, "100", 1)),
        Err(TelephonyError::InvalidValue(_))
    ));
}

#[test]
fn destination_numbers_follow_the_kind() {
    assert!(validate_destination(&hangup()).is_ok());
    assert!(validate_destination(&to(DestinationKind::Hangup, "100")).is_err());
    assert!(validate_destination(&to(DestinationKind::External, "+393331234567")).is_ok());
    assert!(validate_destination(&to(DestinationKind::External, "_0X.")).is_err());
    assert!(validate_destination(&to(DestinationKind::Ivr, "")).is_err());
    assert!(validate_destination(&to(DestinationKind::Sound, "../x")).is_err());
}

#[tokio::test]
async fn inbound_route_to_external_needs_an_existing_class() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    create_trunk(&db, "prov", "Provider", "sip.prov.test", 5060, "u", "p")
        .await
        .unwrap();
    let external = to(DestinationKind::External, "3331234567");

    let missing = create_inbound_route(&db, "fuori", "prov", "any", &external).await;
    assert!(
        matches!(missing, Err(TelephonyError::ExternalClassRequired)),
        "{missing:?}"
    );
    let unknown =
        create_inbound_route_with_class(&db, "fuori", "prov", "any", &external, Some("nessuna"))
            .await;
    assert!(
        matches!(unknown, Err(TelephonyError::NotFound(_))),
        "{unknown:?}"
    );

    create_inbound_route_with_class(&db, "fuori", "prov", "any", &external, Some("locali"))
        .await
        .unwrap();
    let route = find_inbound_route(&db, "fuori").await.unwrap().unwrap();
    assert_eq!(route.external_class.as_deref(), Some("locali"));
    // Togliere la classe lascerebbe l'uscita esterna senza rotte.
    let cleared = set_inbound_external_class(&db, "fuori", None).await;
    assert!(
        matches!(cleared, Err(TelephonyError::ExternalClassRequired)),
        "{cleared:?}"
    );
}

#[tokio::test]
async fn inbound_route_to_a_missing_ivr_is_rejected() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    create_trunk(&db, "prov", "Provider", "sip.prov.test", 5060, "u", "p")
        .await
        .unwrap();
    let result = create_inbound_route(
        &db,
        "menu",
        "prov",
        "any",
        &to(DestinationKind::Ivr, "manca"),
    )
    .await;
    assert!(
        matches!(result, Err(TelephonyError::NotFound(_))),
        "{result:?}"
    );
}

// --- IVR ---

#[tokio::test]
async fn ivr_roundtrips_with_defaults() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let mut menu = ivr("menu");
    menu.options
        .insert("1".to_string(), to(DestinationKind::Extension, "100"));
    menu.options.insert(
        "#".to_string(),
        Destination {
            kind: DestinationKind::Queue,
            number: "600".to_string(),
            priority: Some(5),
            greeting: None,
        },
    );
    create_ivr(&db, &menu).await.unwrap();

    let found = find_ivr(&db, "menu").await.unwrap().unwrap();
    assert_eq!(found.timeout_s, 5);
    assert_eq!(found.timeout_repeats, 2);
    assert_eq!(found.invalid_attempts, 3);
    assert!(!found.direct_dial);
    assert_eq!(found.options, menu.options);
    assert_eq!(list_ivrs(&db).await.unwrap().len(), 1);
    assert!(matches!(
        create_ivr(&db, &menu).await,
        Err(TelephonyError::AlreadyExists)
    ));
}

#[tokio::test]
async fn ivr_options_are_single_keypad_keys() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    for key in ["10", "a", "", "**"] {
        let mut menu = ivr("menu");
        menu.options.insert(key.to_string(), hangup());
        let result = create_ivr(&db, &menu).await;
        assert!(
            matches!(result, Err(TelephonyError::InvalidValue(_))),
            "{key}: {result:?}"
        );
    }
    let mut menu = ivr("menu");
    for key in ["0", "9", "*", "#"] {
        menu.options.insert(key.to_string(), hangup());
    }
    create_ivr(&db, &menu).await.unwrap();
}

#[tokio::test]
async fn ivr_greeting_and_invalid_sound_must_exist() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let missing = Ivr::new("menu", "manca", hangup(), hangup());
    let result = create_ivr(&db, &missing).await;
    assert!(
        matches!(result, Err(TelephonyError::NotFound(_))),
        "{result:?}"
    );

    let mut menu = ivr("menu");
    menu.invalid_sound = Some("manca".to_string());
    let result = create_ivr(&db, &menu).await;
    assert!(
        matches!(result, Err(TelephonyError::NotFound(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn ivr_timeouts_and_attempts_are_bounded() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let cases: [fn(&mut Ivr); 5] = [
        |menu| menu.timeout_s = 0,
        |menu| menu.timeout_s = 31,
        |menu| menu.timeout_repeats = 11,
        |menu| menu.invalid_attempts = 0,
        |menu| menu.invalid_attempts = 11,
    ];
    for change in cases {
        let mut menu = ivr("menu");
        change(&mut menu);
        let result = create_ivr(&db, &menu).await;
        assert!(
            matches!(result, Err(TelephonyError::InvalidValue(_))),
            "{result:?}"
        );
    }
    let mut menu = ivr("menu");
    menu.timeout_s = 30;
    menu.timeout_repeats = 0;
    menu.invalid_attempts = 10;
    create_ivr(&db, &menu).await.unwrap();
}

#[tokio::test]
async fn ivr_destinations_must_exist() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let mut menu = ivr("menu");
    menu.options
        .insert("1".to_string(), to(DestinationKind::Extension, "999"));
    let result = create_ivr(&db, &menu).await;
    assert!(
        matches!(result, Err(TelephonyError::NotFound(_))),
        "{result:?}"
    );

    let menu = Ivr::new(
        "menu",
        "benvenuto",
        to(DestinationKind::RingGroup, "manca"),
        hangup(),
    );
    let result = create_ivr(&db, &menu).await;
    assert!(
        matches!(result, Err(TelephonyError::NotFound(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn ivr_external_option_needs_an_existing_class() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let mut menu = ivr("menu");
    menu.options
        .insert("9".to_string(), to(DestinationKind::External, "3331234567"));
    let result = create_ivr(&db, &menu).await;
    assert!(
        matches!(result, Err(TelephonyError::ExternalClassRequired)),
        "{result:?}"
    );
    menu.external_class = Some("nessuna".to_string());
    let result = create_ivr(&db, &menu).await;
    assert!(
        matches!(result, Err(TelephonyError::NotFound(_))),
        "{result:?}"
    );
    menu.external_class = Some("locali".to_string());
    create_ivr(&db, &menu).await.unwrap();
}

// --- Ring group ---

#[tokio::test]
async fn ring_group_roundtrips_with_defaults() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let mut group = ring_group(
        "vendite",
        vec![
            RingMember::Extension("100".to_string()),
            RingMember::External("+393331234567".to_string()),
        ],
    );
    group.strategy = RingStrategy::Memory;
    group.cid_prefix = Some("Vendite:".to_string());
    group.external_class = Some("locali".to_string());
    create_ring_group(&db, &group).await.unwrap();

    let found = find_ring_group(&db, "vendite").await.unwrap().unwrap();
    assert_eq!(found.ring_s, 20);
    assert_eq!(found.strategy, RingStrategy::Memory);
    assert_eq!(found.members, group.members);
    assert!(!found.confirm_external);

    group.strategy = RingStrategy::Ordered;
    group.ring_s = 30;
    assert!(update_ring_group(&db, &group).await.unwrap());
    let found = find_ring_group(&db, "vendite").await.unwrap().unwrap();
    assert_eq!((found.strategy, found.ring_s), (RingStrategy::Ordered, 30));
}

#[tokio::test]
async fn ring_group_members_are_checked() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let missing = ring_group("vendite", vec![RingMember::Extension("999".to_string())]);
    let result = create_ring_group(&db, &missing).await;
    assert!(
        matches!(result, Err(TelephonyError::NotFound(_))),
        "{result:?}"
    );

    let mut bad = ring_group("vendite", vec![RingMember::External("_0X.".to_string())]);
    bad.external_class = Some("locali".to_string());
    let result = create_ring_group(&db, &bad).await;
    assert!(
        matches!(result, Err(TelephonyError::InvalidValue(_))),
        "{result:?}"
    );

    let external = ring_group(
        "vendite",
        vec![RingMember::External("3331234567".to_string())],
    );
    let result = create_ring_group(&db, &external).await;
    assert!(
        matches!(result, Err(TelephonyError::ExternalClassRequired)),
        "{result:?}"
    );

    let empty = ring_group("vendite", vec![]);
    let result = create_ring_group(&db, &empty).await;
    assert!(
        matches!(result, Err(TelephonyError::InvalidValue(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn ring_group_external_no_answer_needs_a_class() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let group = RingGroup::new(
        "vendite",
        vec![RingMember::Extension("100".to_string())],
        to(DestinationKind::External, "3331234567"),
    );
    let result = create_ring_group(&db, &group).await;
    assert!(
        matches!(result, Err(TelephonyError::ExternalClassRequired)),
        "{result:?}"
    );
}

// --- Giri chiusi (solo passi automatici) ---

#[tokio::test]
async fn ivr_ring_group_ivr_loop_is_rejected() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    create_ivr(&db, &ivr("A")).await.unwrap();
    let group = RingGroup::new(
        "B",
        vec![RingMember::Extension("100".to_string())],
        to(DestinationKind::Ivr, "A"),
    );
    create_ring_group(&db, &group).await.unwrap();

    let a = Ivr::new(
        "A",
        "benvenuto",
        to(DestinationKind::RingGroup, "B"),
        hangup(),
    );
    match update_ivr(&db, &a).await {
        Err(TelephonyError::Cycle(path)) => assert_eq!(path, ["ivr A", "ring_group B", "ivr A"]),
        other => panic!("atteso Cycle, ottenuto {other:?}"),
    }
    let steps: Vec<_> = a.steps().collect();
    let path = would_cycle(&db, Ref::Ivr("A".to_string()), &steps)
        .await
        .unwrap();
    assert_eq!(
        path,
        Some(vec![
            Ref::Ivr("A".to_string()),
            Ref::RingGroup("B".to_string()),
            Ref::Ivr("A".to_string()),
        ])
    );
    // L'IVR salvato non è cambiato.
    assert_eq!(
        find_ivr(&db, "A").await.unwrap().unwrap().no_input,
        hangup()
    );
}

#[tokio::test]
async fn no_input_loop_between_ivrs_is_rejected() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    create_ivr(&db, &ivr("A")).await.unwrap();
    let b = Ivr::new("B", "benvenuto", to(DestinationKind::Ivr, "A"), hangup());
    create_ivr(&db, &b).await.unwrap();
    let a = Ivr::new("A", "benvenuto", to(DestinationKind::Ivr, "B"), hangup());
    match update_ivr(&db, &a).await {
        Err(TelephonyError::Cycle(path)) => assert_eq!(path, ["ivr A", "ivr B", "ivr A"]),
        other => panic!("atteso Cycle, ottenuto {other:?}"),
    }
}

#[tokio::test]
async fn no_answer_loop_between_ring_groups_is_rejected() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let member = || vec![RingMember::Extension("100".to_string())];
    create_ring_group(&db, &ring_group("X", member()))
        .await
        .unwrap();
    let y = RingGroup::new("Y", member(), to(DestinationKind::RingGroup, "X"));
    create_ring_group(&db, &y).await.unwrap();
    let x = RingGroup::new("X", member(), to(DestinationKind::RingGroup, "Y"));
    match update_ring_group(&db, &x).await {
        Err(TelephonyError::Cycle(path)) => {
            assert_eq!(path, ["ring_group X", "ring_group Y", "ring_group X"])
        }
        other => panic!("atteso Cycle, ottenuto {other:?}"),
    }
}

#[tokio::test]
async fn ivr_no_input_to_itself_is_a_loop() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let menu = Ivr::new("A", "benvenuto", to(DestinationKind::Ivr, "A"), hangup());
    match create_ivr(&db, &menu).await {
        Err(TelephonyError::Cycle(path)) => assert_eq!(path, ["ivr A", "ivr A"]),
        other => panic!("atteso Cycle, ottenuto {other:?}"),
    }
}

/// Le opzioni e «non valida» nascono dai tasti di chi chiama: «torna al
/// menu principale» e «riprova» non sono giri chiusi.
#[tokio::test]
async fn back_to_main_menu_is_accepted() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    create_ivr(&db, &ivr("principale")).await.unwrap();
    let mut sotto = ivr("sotto");
    sotto
        .options
        .insert("0".to_string(), to(DestinationKind::Ivr, "principale"));
    create_ivr(&db, &sotto).await.unwrap();
    let mut main = Ivr::new(
        "principale",
        "benvenuto",
        hangup(),
        to(DestinationKind::Ivr, "sotto"),
    );
    main.options
        .insert("1".to_string(), to(DestinationKind::Ivr, "sotto"));
    assert!(update_ivr(&db, &main).await.unwrap());

    let retry = Ivr::new(
        "riprova",
        "benvenuto",
        hangup(),
        to(DestinationKind::Ivr, "riprova"),
    );
    create_ivr(&db, &retry).await.unwrap();
}

#[tokio::test]
async fn submenus_without_loops_are_accepted() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    create_ivr(&db, &ivr("sotto")).await.unwrap();
    let main = Ivr::new(
        "principale",
        "benvenuto",
        to(DestinationKind::Ivr, "sotto"),
        hangup(),
    );
    create_ivr(&db, &main).await.unwrap();
    let steps: Vec<_> = main.steps().collect();
    assert_eq!(
        would_cycle(&db, Ref::Ivr("principale".to_string()), &steps)
            .await
            .unwrap(),
        None
    );
}

// --- Spazio dei numeri ---

#[tokio::test]
async fn internal_numbers_are_unique_across_all_kinds() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    let mut group = ring_group("vendite", vec![RingMember::Extension("100".to_string())]);
    group.number = Some("700".to_string());
    create_ring_group(&db, &group).await.unwrap();

    for taken in ["100", "600", "700"] {
        let mut menu = ivr("menu");
        menu.number = Some(taken.to_string());
        let result = create_ivr(&db, &menu).await;
        assert!(
            matches!(result, Err(TelephonyError::AlreadyExists)),
            "{taken}: {result:?}"
        );
    }
    let mut menu = ivr("menu");
    menu.number = Some("800".to_string());
    create_ivr(&db, &menu).await.unwrap();
    // Il proprio numero non è occupato da sé stesso.
    assert!(update_ivr(&db, &menu).await.unwrap());
    assert_eq!(
        number_taken(&db, "800").await.unwrap(),
        Some(Ref::Ivr("menu".to_string()))
    );

    assert!(matches!(
        create_extension(&db, "800", "Luigi", "acme").await,
        Err(TelephonyError::AlreadyExists)
    ));
    assert!(matches!(
        create_extension(&db, "700", "Luigi", "acme").await,
        Err(TelephonyError::AlreadyExists)
    ));
    assert!(matches!(
        create_queue(&db, "800", "Altra", QueueStrategy::RingAll, vec![]).await,
        Err(TelephonyError::AlreadyExists)
    ));
    let mut other = ring_group("altro", vec![RingMember::Extension("100".to_string())]);
    other.number = Some("800".to_string());
    assert!(matches!(
        create_ring_group(&db, &other).await,
        Err(TelephonyError::AlreadyExists)
    ));
    other.number = Some("600".to_string());
    assert!(matches!(
        create_ring_group(&db, &other).await,
        Err(TelephonyError::AlreadyExists)
    ));
}

// --- Cancellazioni di elementi usati (Review Focus 4) ---

#[tokio::test]
async fn deleting_used_elements_lists_the_users() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    create_trunk(&db, "prov", "Provider", "sip.prov.test", 5060, "u", "p")
        .await
        .unwrap();
    let group = ring_group(
        "vendite",
        vec![RingMember::External("3331234567".to_string())],
    );
    let group = RingGroup {
        external_class: Some("locali".to_string()),
        ..group
    };
    create_ring_group(&db, &group).await.unwrap();
    let mut menu = ivr("menu");
    menu.options
        .insert("1".to_string(), to(DestinationKind::RingGroup, "vendite"));
    create_ivr(&db, &menu).await.unwrap();
    create_inbound_route(
        &db,
        "entrata",
        "prov",
        "any",
        &to(DestinationKind::Ivr, "menu"),
    )
    .await
    .unwrap();
    assert!(
        set_extension_options(&db, "100", Some("locali"), 1, None, false)
            .await
            .unwrap()
    );

    let in_use = |result: Result<bool, TelephonyError>| match result {
        Err(TelephonyError::InUse(by)) => by,
        other => panic!("atteso InUse, ottenuto {other:?}"),
    };
    assert_eq!(in_use(delete_sound(&db, "benvenuto").await), ["ivr menu"]);
    assert_eq!(
        in_use(delete_ivr(&db, "menu").await),
        ["inbound_route entrata"]
    );
    assert_eq!(
        in_use(delete_ring_group(&db, "vendite").await),
        ["ivr menu"]
    );
    assert_eq!(
        in_use(delete_class_of_service(&db, "locali").await),
        ["extension 100", "ring_group vendite"]
    );
    assert_eq!(
        uses(&db, &Ref::Sound("benvenuto".to_string()))
            .await
            .unwrap(),
        [Ref::Ivr("menu".to_string())]
    );

    // Senza utenti la cancellazione riesce.
    assert!(
        yggdrasil_telephony::route::delete_inbound_route(&db, "entrata")
            .await
            .unwrap()
    );
    assert!(delete_ivr(&db, "menu").await.unwrap());
    assert!(delete_ring_group(&db, "vendite").await.unwrap());
    assert!(delete_sound(&db, "benvenuto").await.unwrap());
}

/// Un interno o una coda destinazione di un IVR o di un ring group non si
/// cancella; un interno solo membro di un ring group sì.
#[tokio::test]
async fn extensions_and_queues_used_as_destinations_are_kept() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    create_extension(&db, "101", "Luigi", "acme").await.unwrap();
    create_extension(&db, "102", "Anna", "acme").await.unwrap();
    let mut menu = Ivr::new(
        "menu",
        "benvenuto",
        hangup(),
        to(DestinationKind::Queue, "600"),
    );
    menu.options
        .insert("1".to_string(), to(DestinationKind::Extension, "100"));
    create_ivr(&db, &menu).await.unwrap();
    let group = RingGroup::new(
        "vendite",
        vec![RingMember::Extension("102".to_string())],
        to(DestinationKind::Extension, "101"),
    );
    create_ring_group(&db, &group).await.unwrap();

    let in_use = |result: Result<bool, TelephonyError>| match result {
        Err(TelephonyError::InUse(by)) => by,
        other => panic!("atteso InUse, ottenuto {other:?}"),
    };
    assert_eq!(in_use(delete_extension(&db, "100").await), ["ivr menu"]);
    assert_eq!(
        in_use(delete_extension(&db, "101").await),
        ["ring_group vendite"]
    );
    assert_eq!(in_use(delete_queue(&db, "600").await), ["ivr menu"]);
    assert!(delete_extension(&db, "102").await.unwrap());
}

#[tokio::test]
async fn clearing_the_external_class_removes_the_field() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    create_trunk(&db, "prov", "Provider", "sip.prov.test", 5060, "u", "p")
        .await
        .unwrap();
    create_inbound_route_with_class(
        &db,
        "entrata",
        "prov",
        "any",
        &to(DestinationKind::Extension, "100"),
        Some("locali"),
    )
    .await
    .unwrap();
    assert!(
        set_inbound_external_class(&db, "entrata", None)
            .await
            .unwrap()
    );
    let raw = db
        .collection::<Document>(INBOUND_ROUTES_COLLECTION)
        .find_one(doc! { "_id": "entrata" })
        .await
        .unwrap()
        .unwrap();
    assert!(!raw.contains_key("external_class"), "{raw:?}");
}

// --- Migrazione 7 ---

#[tokio::test]
async fn migration_7_sets_accepts_foreign_cli_and_is_idempotent() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    rollback_to(&db, &TELEPHONY_MIGRATIONS, 6).await.unwrap();
    let trunks = db.collection::<Document>(TRUNKS_COLLECTION);
    trunks
        .insert_many([
            doc! {
                "_id": "vecchio", "display_name": "V", "host": "sip.prov.test", "port": 5060,
                "username": "u", "password": "p", "auth_mode": "registration",
                "created_at": DateTime::now(),
            },
            doc! {
                "_id": "aperto", "display_name": "A", "host": "sip.altro.test", "port": 5060,
                "username": "u", "password": "p", "auth_mode": "registration",
                "accepts_foreign_cli": true, "created_at": DateTime::now(),
            },
        ])
        .await
        .unwrap();

    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    let raw = |name: &'static str| {
        let trunks = trunks.clone();
        async move {
            trunks
                .find_one(doc! { "_id": name })
                .await
                .unwrap()
                .unwrap()
                .get_bool("accepts_foreign_cli")
                .unwrap()
        }
    };
    assert!(!raw("vecchio").await);
    assert!(raw("aperto").await);
    assert!(
        !find_trunk(&db, "vecchio")
            .await
            .unwrap()
            .unwrap()
            .accepts_foreign_cli
    );

    // Di nuovo giù e su: nessun valore cambia.
    rollback_to(&db, &TELEPHONY_MIGRATIONS, 6).await.unwrap();
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    assert!(!raw("vecchio").await);
    assert!(raw("aperto").await);

    let names = db
        .collection::<Document>("ivrs")
        .list_index_names()
        .await
        .unwrap();
    assert!(names.iter().any(|name| name == "number_1"), "{names:?}");
    let names = db
        .collection::<Document>("ring_groups")
        .list_index_names()
        .await
        .unwrap();
    assert!(names.iter().any(|name| name == "number_1"), "{names:?}");
}

#[tokio::test]
async fn new_trunks_do_not_accept_foreign_cli() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let trunk = create_trunk(&db, "prov", "Provider", "sip.prov.test", 5060, "u", "p")
        .await
        .unwrap();
    assert!(!trunk.accepts_foreign_cli);
}

#[tokio::test]
async fn ivrs_without_number_coexist() {
    let mongo = common::start().await;
    let db = furnished(&mongo).await;
    create_ivr(&db, &ivr("uno")).await.unwrap();
    create_ivr(&db, &ivr("due")).await.unwrap();
}
