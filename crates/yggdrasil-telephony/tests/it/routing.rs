//! Regole delle rotte, gruppi di trunk, listini e limite di canali (Fase 2,
//! pezzo 2, Task 2).

use crate::common;

use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::config_gen::{MobileContext, MobileReach, mobile_reach};
use yggdrasil_telephony::extension::{
    MobileForward, MobileMode, create_extension, find_extension, list_extensions,
    set_extension_options,
};
use yggdrasil_telephony::queue::list_queues;
use yggdrasil_telephony::route::{
    Destination, DestinationKind, INBOUND_ROUTES_COLLECTION, InboundRule,
    OUTBOUND_ROUTES_COLLECTION, OutboundConditions, OutboundRule, TrunkGroup, TrunkStrategy,
    create_inbound_route, create_outbound_route, find_inbound_route, find_outbound_route,
    list_outbound_routes, reorder_inbound_rules, reorder_outbound_rules, routes_using_schedule,
    routes_using_trunk, routes_with_destination, set_inbound_rules, set_outbound_rules,
    update_outbound_route,
};
use yggdrasil_telephony::schedule::{ScheduleRule, create_schedule};
use yggdrasil_telephony::trunk::{
    TRUNKS_COLLECTION, TariffLine, Trunk, TrunkAuthMode, TrunkOptions, create_trunk,
    create_trunk_with_options, delete_trunk, find_trunk, list_trunks, order_by_cost,
    set_trunk_limit, set_trunk_tariff, trunk_cost,
};

/// Database del tenant `acme` con le migrazioni di telefonia, i trunk
/// `prov` e `alt` e l'orario `ufficio`.
async fn tenant_db(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    for name in ["prov", "alt"] {
        create_trunk(&db, name, "Provider", "sip.provider.test", 5060, "u", "p")
            .await
            .unwrap();
    }
    create_schedule(&db, "ufficio", None, &[ScheduleRule::default()])
        .await
        .unwrap();
    db
}

/// Nomi dei trunk del gruppo in ordine di costo per `number`: i nomi del
/// gruppo che non sono in `trunks` sono tolti, poi [`order_by_cost`].
pub(crate) fn names_by_cost(group: &TrunkGroup, trunks: &[Trunk], number: &str) -> Vec<String> {
    let resolved: Vec<&Trunk> = group
        .trunks
        .iter()
        .filter_map(|name| trunks.iter().find(|trunk| &trunk.name == name))
        .collect();
    order_by_cost(&resolved, number)
        .into_iter()
        .map(|index| resolved[index].name.clone())
        .collect()
}

fn group(trunks: &[&str], strategy: TrunkStrategy) -> TrunkGroup {
    TrunkGroup {
        trunks: trunks.iter().map(|trunk| trunk.to_string()).collect(),
        strategy,
    }
}

fn to_extension(number: &str) -> Destination {
    Destination {
        kind: DestinationKind::Extension,
        number: number.to_string(),
        priority: None,
        greeting: None,
    }
}

fn outbound_rule(schedule: Option<&str>, prefixes: &[&str], trunks: &[&str]) -> OutboundRule {
    OutboundRule {
        conditions: OutboundConditions {
            schedule: schedule.map(str::to_string),
            classes: Vec::new(),
            extensions: Vec::new(),
            prefixes: prefixes.iter().map(|prefix| prefix.to_string()).collect(),
        },
        group: group(trunks, TrunkStrategy::Ordered),
    }
}

fn line(prefix: &str, per_minute: u32, setup: u32) -> TariffLine {
    TariffLine {
        prefix: prefix.to_string(),
        per_minute,
        setup,
    }
}

async fn step(db: &Database, version: u32, up: bool) {
    let step = TELEPHONY_MIGRATIONS
        .steps
        .iter()
        .find(|step| step.version == version)
        .unwrap();
    if up {
        (step.up)(db).await.unwrap();
    } else {
        (step.down)(db).await.unwrap();
    }
}

#[tokio::test]
async fn phase1_documents_are_migrated_and_read() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let now = DateTime::now();
    db.collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
        .insert_one(doc! {
            "_id": "nazionali", "priority": 10, "pattern": "_0X.", "strip": 0,
            "prepend": "", "trunk": "prov", "caller_id": null, "created_at": now,
        })
        .await
        .unwrap();
    db.collection::<Document>(INBOUND_ROUTES_COLLECTION)
        .insert_one(doc! {
            "_id": "centralino", "trunk": "prov", "did": "any",
            "destination": { "kind": "extension", "number": "100" }, "created_at": now,
        })
        .await
        .unwrap();

    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();

    let stored = db
        .collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
        .find_one(doc! { "_id": "nazionali" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.get_document("fallback").unwrap(),
        &doc! { "trunks": ["prov"], "strategy": "ordered" }
    );
    assert!(stored.get_array("rules").unwrap().is_empty());
    assert!(!stored.contains_key("trunk"), "{stored}");
    let route = find_outbound_route(&db, "nazionali")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(route.fallback, group(&["prov"], TrunkStrategy::Ordered));
    assert!(route.rules.is_empty());

    // Di nuovo: nessun cambiamento.
    step(&db, 5, true).await;
    let again = db
        .collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
        .find_one(doc! { "_id": "nazionali" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again, stored);

    let inbound = find_inbound_route(&db, "centralino")
        .await
        .unwrap()
        .unwrap();
    assert!(inbound.rules.is_empty());
    assert_eq!(inbound.destination, to_extension("100"));

    // Il down rimette il trunk unico.
    step(&db, 5, false).await;
    let down = db
        .collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
        .find_one(doc! { "_id": "nazionali" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(down.get_str("trunk").unwrap(), "prov");
    assert!(!down.contains_key("fallback") && !down.contains_key("rules"));
}

#[tokio::test]
async fn phase1_document_without_migration_is_still_read() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    db.collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
        .insert_one(doc! {
            "_id": "vecchia", "priority": 3, "pattern": "_0X.", "strip": 0,
            "prepend": "", "trunk": "prov", "created_at": DateTime::now(),
        })
        .await
        .unwrap();
    let route = find_outbound_route(&db, "vecchia").await.unwrap().unwrap();
    assert_eq!(route.fallback, group(&["prov"], TrunkStrategy::Ordered));
}

#[tokio::test]
async fn fallback_group_is_written_whole_by_create_and_update() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    let route = create_outbound_route(
        &db,
        "naz",
        10,
        "_0X.",
        0,
        "",
        &group(&["prov", "alt"], TrunkStrategy::Cost),
        None,
    )
    .await
    .unwrap();
    assert_eq!(route.fallback, group(&["prov", "alt"], TrunkStrategy::Cost));
    assert!(route.rules.is_empty());

    assert!(
        update_outbound_route(
            &db,
            "naz",
            10,
            "_0X.",
            0,
            "",
            &group(&["alt"], TrunkStrategy::Ordered),
            None,
        )
        .await
        .unwrap()
    );
    let route = find_outbound_route(&db, "naz").await.unwrap().unwrap();
    assert_eq!(route.fallback, group(&["alt"], TrunkStrategy::Ordered));
    let stored = db
        .collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
        .find_one(doc! { "_id": "naz" })
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.contains_key("trunk"), "{stored}");
}

#[test]
fn with_first_keeps_the_other_trunks_and_the_strategy() {
    let current = group(&["prov", "alt", "terzo"], TrunkStrategy::Cost);
    assert_eq!(
        current.with_first("nuovo"),
        group(&["nuovo", "alt", "terzo"], TrunkStrategy::Cost)
    );
    // Il primo che diventa uno dei successivi non si ripete.
    assert_eq!(
        current.with_first("terzo"),
        group(&["terzo", "alt"], TrunkStrategy::Cost)
    );
    assert_eq!(
        TrunkGroup::default().with_first("prov"),
        TrunkGroup::single("prov")
    );
}

#[tokio::test]
async fn fallback_group_is_validated() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    let write = |fallback: TrunkGroup| {
        let db = db.clone();
        async move { create_outbound_route(&db, "naz", 10, "_0X.", 0, "", &fallback, None).await }
    };

    let empty = write(group(&[], TrunkStrategy::Ordered)).await;
    assert!(
        matches!(empty, Err(TelephonyError::InvalidValue(_))),
        "{empty:?}"
    );
    let missing = write(group(&["prov", "nessuno"], TrunkStrategy::Ordered)).await;
    assert!(
        matches!(missing, Err(TelephonyError::NotFound(_))),
        "{missing:?}"
    );
    let repeated = write(group(&["prov", "prov"], TrunkStrategy::Ordered)).await;
    assert!(
        matches!(repeated, Err(TelephonyError::InvalidValue(_))),
        "{repeated:?}"
    );
    let names: Vec<String> = (0..21).map(|index| format!("t{index}")).collect();
    for name in &names {
        create_trunk(&db, name, "T", "sip.t.test", 5060, "u", "p")
            .await
            .unwrap();
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let too_many = write(group(&names, TrunkStrategy::Ordered)).await;
    assert!(
        matches!(too_many, Err(TelephonyError::InvalidValue(_))),
        "{too_many:?}"
    );
    write(group(&names[..20], TrunkStrategy::Ordered))
        .await
        .unwrap();
    let update = update_outbound_route(
        &db,
        "naz",
        10,
        "_0X.",
        0,
        "",
        &group(&[], TrunkStrategy::Ordered),
        None,
    )
    .await;
    assert!(
        matches!(update, Err(TelephonyError::InvalidValue(_))),
        "{update:?}"
    );
    assert_eq!(
        find_outbound_route(&db, "naz")
            .await
            .unwrap()
            .unwrap()
            .fallback
            .trunks
            .len(),
        20
    );
}

#[tokio::test]
async fn outbound_rules_are_validated_and_saved() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    create_outbound_route(
        &db,
        "naz",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_class_of_service(&db, "base", None, &[])
        .await
        .unwrap();

    let cases = [
        (outbound_rule(Some("nessuno"), &[], &["prov"]), "orario"),
        (outbound_rule(None, &[], &["nessuno"]), "trunk"),
        (outbound_rule(None, &[], &[]), "gruppo vuoto"),
        (outbound_rule(None, &["33a"], &["prov"]), "prefisso"),
        (outbound_rule(None, &[""], &["prov"]), "prefisso vuoto"),
        (outbound_rule(None, &["+39"], &["prov"]), "prefisso con +"),
    ];
    for (rule, label) in cases {
        let result = set_outbound_rules(&db, "naz", &[rule]).await;
        assert!(
            matches!(
                result,
                Err(TelephonyError::NotFound(_)
                    | TelephonyError::InvalidValue(_)
                    | TelephonyError::InvalidIdentifier(_))
            ),
            "{label}: {result:?}"
        );
    }
    let mut unknown_class = outbound_rule(None, &[], &["prov"]);
    unknown_class.conditions.classes = vec!["nessuna".to_string()];
    let result = set_outbound_rules(&db, "naz", &[unknown_class]).await;
    assert!(
        matches!(result, Err(TelephonyError::NotFound(_))),
        "{result:?}"
    );
    let mut unknown_extension = outbound_rule(None, &[], &["prov"]);
    unknown_extension.conditions.extensions = vec!["999".to_string()];
    let result = set_outbound_rules(&db, "naz", &[unknown_extension]).await;
    assert!(
        matches!(result, Err(TelephonyError::NotFound(_))),
        "{result:?}"
    );
    assert!(
        find_outbound_route(&db, "naz")
            .await
            .unwrap()
            .unwrap()
            .rules
            .is_empty()
    );

    let mut full = outbound_rule(Some("ufficio"), &["3", "00"], &["alt", "prov"]);
    full.conditions.classes = vec!["base".to_string()];
    full.conditions.extensions = vec!["100".to_string()];
    full.group.strategy = TrunkStrategy::Cost;
    let rules = vec![full, outbound_rule(None, &[], &["alt"])];
    assert!(set_outbound_rules(&db, "naz", &rules).await.unwrap());
    assert_eq!(
        find_outbound_route(&db, "naz")
            .await
            .unwrap()
            .unwrap()
            .rules,
        rules
    );
    assert!(!set_outbound_rules(&db, "assente", &rules).await.unwrap());

    // Nomi dei campi stabili.
    let stored = db
        .collection::<Document>(OUTBOUND_ROUTES_COLLECTION)
        .find_one(doc! { "_id": "naz" })
        .await
        .unwrap()
        .unwrap();
    let first = stored.get_array("rules").unwrap()[0]
        .as_document()
        .unwrap()
        .clone();
    assert_eq!(
        first,
        doc! {
            "conditions": {
                "schedule": "ufficio", "classes": ["base"], "extensions": ["100"],
                "prefixes": ["3", "00"],
            },
            "group": { "trunks": ["alt", "prov"], "strategy": "cost" },
        }
    );

    // Un trunk usato solo da una regola blocca comunque la cancellazione.
    assert!(matches!(
        delete_trunk(&db, "alt").await,
        Err(TelephonyError::Conflict(_))
    ));
    assert_eq!(routes_using_trunk(&db, "alt").await.unwrap(), ["naz"]);
}

#[tokio::test]
async fn inbound_rules_are_validated_and_saved() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_extension(&db, "101", "Due", "acme").await.unwrap();
    create_inbound_route(&db, "centralino", "prov", "any", &to_extension("100"))
        .await
        .unwrap();

    let bad_schedule = InboundRule {
        schedule: "nessuno".to_string(),
        destination: to_extension("101"),
    };
    let result = set_inbound_rules(&db, "centralino", &[bad_schedule]).await;
    assert!(
        matches!(result, Err(TelephonyError::NotFound(_))),
        "{result:?}"
    );
    let bad_destination = InboundRule {
        schedule: "ufficio".to_string(),
        destination: to_extension("999"),
    };
    let result = set_inbound_rules(&db, "centralino", &[bad_destination]).await;
    assert!(
        matches!(result, Err(TelephonyError::NotFound(_))),
        "{result:?}"
    );

    let rules = vec![InboundRule {
        schedule: "ufficio".to_string(),
        destination: to_extension("101"),
    }];
    assert!(set_inbound_rules(&db, "centralino", &rules).await.unwrap());
    let route = find_inbound_route(&db, "centralino")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(route.rules, rules);
    assert_eq!(route.destination, to_extension("100"));
    assert!(!set_inbound_rules(&db, "assente", &rules).await.unwrap());

    let stored = db
        .collection::<Document>(INBOUND_ROUTES_COLLECTION)
        .find_one(doc! { "_id": "centralino" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.get_array("rules").unwrap()[0].as_document().unwrap(),
        &doc! { "schedule": "ufficio", "destination": { "kind": "extension", "number": "101" } }
    );
    // La destinazione di una regola conta fra gli usi dell'interno.
    assert_eq!(
        routes_with_destination(&db, DestinationKind::Extension, "101")
            .await
            .unwrap(),
        ["centralino"]
    );
}

#[tokio::test]
async fn reorder_accepts_only_an_exact_permutation() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    create_schedule(&db, "sera", None, &[ScheduleRule::default()])
        .await
        .unwrap();
    for number in ["100", "101", "102"] {
        create_extension(&db, number, "X", "acme").await.unwrap();
    }
    create_inbound_route(&db, "centralino", "prov", "any", &to_extension("100"))
        .await
        .unwrap();
    let a = InboundRule {
        schedule: "ufficio".to_string(),
        destination: to_extension("101"),
    };
    let b = InboundRule {
        schedule: "sera".to_string(),
        destination: to_extension("102"),
    };
    set_inbound_rules(&db, "centralino", &[a.clone(), b.clone()])
        .await
        .unwrap();

    for wrong in [
        vec![b.clone()],
        vec![b.clone(), a.clone(), a.clone()],
        vec![b.clone(), b.clone()],
        vec![
            b.clone(),
            InboundRule {
                schedule: "ufficio".to_string(),
                destination: to_extension("100"),
            },
        ],
    ] {
        let result = reorder_inbound_rules(&db, "centralino", &wrong).await;
        assert!(
            matches!(&result, Err(TelephonyError::InvalidValue(message)) if message == NOT_A_PERMUTATION),
            "{result:?}"
        );
    }
    assert_eq!(
        find_inbound_route(&db, "centralino")
            .await
            .unwrap()
            .unwrap()
            .rules,
        [a.clone(), b.clone()]
    );
    assert!(
        reorder_inbound_rules(&db, "centralino", &[b.clone(), a.clone()])
            .await
            .unwrap()
    );
    assert_eq!(
        find_inbound_route(&db, "centralino")
            .await
            .unwrap()
            .unwrap()
            .rules,
        [b.clone(), a.clone()]
    );
    assert!(
        !reorder_inbound_rules(&db, "assente", std::slice::from_ref(&b))
            .await
            .unwrap()
    );

    create_outbound_route(
        &db,
        "naz",
        10,
        "_0X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    let x = outbound_rule(None, &["3"], &["alt"]);
    let y = outbound_rule(Some("ufficio"), &[], &["prov"]);
    set_outbound_rules(&db, "naz", &[x.clone(), y.clone()])
        .await
        .unwrap();
    let result = reorder_outbound_rules(&db, "naz", &[y.clone(), y.clone()]).await;
    assert!(
        matches!(&result, Err(TelephonyError::InvalidValue(message)) if message == NOT_A_PERMUTATION),
        "{result:?}"
    );
    assert!(
        reorder_outbound_rules(&db, "naz", &[y.clone(), x.clone()])
            .await
            .unwrap()
    );
    assert_eq!(
        find_outbound_route(&db, "naz")
            .await
            .unwrap()
            .unwrap()
            .rules,
        [y, x]
    );
}

const NOT_A_PERMUTATION: &str =
    "l'elenco non contiene esattamente le regole della rotta: rileggi la rotta e riprova";

#[tokio::test]
async fn rules_per_route_are_limited() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_inbound_route(&db, "centralino", "prov", "any", &to_extension("100"))
        .await
        .unwrap();
    create_outbound_route(
        &db,
        "naz",
        10,
        "_0X.",
        0,
        "",
        &TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    let inbound = InboundRule {
        schedule: "ufficio".to_string(),
        destination: to_extension("100"),
    };
    let outbound = outbound_rule(None, &[], &["prov"]);

    let result = set_inbound_rules(&db, "centralino", &vec![inbound.clone(); 101]).await;
    assert!(
        matches!(result, Err(TelephonyError::InvalidValue(_))),
        "{result:?}"
    );
    let result = set_outbound_rules(&db, "naz", &vec![outbound.clone(); 101]).await;
    assert!(
        matches!(result, Err(TelephonyError::InvalidValue(_))),
        "{result:?}"
    );
    assert!(
        set_inbound_rules(&db, "centralino", &vec![inbound; 100])
            .await
            .unwrap()
    );
    assert!(
        set_outbound_rules(&db, "naz", &vec![outbound; 100])
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn routes_citing_a_schedule_are_listed() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    create_schedule(&db, "sera", None, &[ScheduleRule::default()])
        .await
        .unwrap();
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    for name in ["zeta", "alfa"] {
        create_inbound_route(
            &db,
            name,
            "prov",
            if name == "zeta" { "any" } else { "0612" },
            &to_extension("100"),
        )
        .await
        .unwrap();
    }
    set_inbound_rules(
        &db,
        "zeta",
        &[InboundRule {
            schedule: "ufficio".to_string(),
            destination: to_extension("100"),
        }],
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "naz",
        10,
        "_0X.",
        0,
        "",
        &TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "cell",
        20,
        "_3X.",
        0,
        "",
        &TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    set_outbound_rules(
        &db,
        "naz",
        &[
            outbound_rule(Some("sera"), &[], &["prov"]),
            outbound_rule(Some("ufficio"), &[], &["alt"]),
        ],
    )
    .await
    .unwrap();

    assert_eq!(
        routes_using_schedule(&db, "ufficio").await.unwrap(),
        ["naz", "zeta"]
    );
    assert_eq!(routes_using_schedule(&db, "sera").await.unwrap(), ["naz"]);
    assert!(
        routes_using_schedule(&db, "altro")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn tariff_and_limit_are_validated() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;

    for (lines, label) in [
        (vec![line("39a", 1, 1)], "prefisso con lettere"),
        (vec![line("", 1, 1)], "prefisso vuoto"),
        (vec![line("+39", 1, 1)], "prefisso con +"),
        (vec![line("39", 10_000_001, 0)], "prezzo al minuto"),
        (vec![line("39", 0, 10_000_001)], "scatto"),
        (
            vec![line("39", 1, 1), line("39", 2, 2)],
            "prefisso ripetuto",
        ),
    ] {
        let result = set_trunk_tariff(&db, "prov", &lines).await;
        assert!(
            matches!(result, Err(TelephonyError::InvalidValue(_))),
            "{label}: {result:?}"
        );
    }
    let tariff = vec![line("39", 10_000_000, 10_000_000), line("393", 0, 0)];
    assert!(set_trunk_tariff(&db, "prov", &tariff).await.unwrap());
    assert!(!set_trunk_tariff(&db, "assente", &tariff).await.unwrap());

    for limit in [0, 1001] {
        let result = set_trunk_limit(&db, "prov", Some(limit)).await;
        assert!(
            matches!(result, Err(TelephonyError::InvalidValue(_))),
            "{limit}: {result:?}"
        );
    }
    assert!(set_trunk_limit(&db, "prov", Some(1000)).await.unwrap());
    let trunk = find_trunk(&db, "prov").await.unwrap().unwrap();
    assert_eq!(trunk.tariff, tariff);
    assert_eq!(trunk.max_channels, Some(1000));
    let stored = db
        .collection::<Document>(TRUNKS_COLLECTION)
        .find_one(doc! { "_id": "prov" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.get_array("tariff").unwrap()[0]
            .as_document()
            .unwrap(),
        &doc! { "prefix": "39", "per_minute": 10_000_000_i64, "setup": 10_000_000_i64 }
    );
    assert!(set_trunk_limit(&db, "prov", None).await.unwrap());
    assert!(!set_trunk_limit(&db, "assente", None).await.unwrap());
    let trunk = find_trunk(&db, "prov").await.unwrap().unwrap();
    assert_eq!(trunk.max_channels, None);

    // Un trunk della Fase 1 non ha né listino né limite.
    let old = find_trunk(&db, "alt").await.unwrap().unwrap();
    assert!(old.tariff.is_empty());
    assert_eq!(old.max_channels, None);
}

fn trunk_with(name: &str, tariff: Vec<TariffLine>) -> Trunk {
    Trunk {
        name: name.to_string(),
        display_name: name.to_string(),
        host: "sip.test".to_string(),
        port: 5060,
        username: String::new(),
        password: String::new(),
        auth_mode: TrunkAuthMode::Registration,
        caller_id: None,
        approval: None,
        rejection_reason: None,
        tariff,
        max_channels: None,
        accepts_foreign_cli: false,
        transport: Default::default(),
        encryption: Default::default(),
        created_at: DateTime::now(),
    }
}

#[test]
fn trunk_cost_uses_the_longest_prefix() {
    let trunk = trunk_with(
        "prov",
        vec![
            line("39", 100, 10),
            line("3933", 300, 30),
            line("393", 200, 20),
        ],
    );
    assert_eq!(trunk_cost(&trunk, "39061234"), (100, 10));
    assert_eq!(trunk_cost(&trunk, "3931234"), (200, 20));
    assert_eq!(trunk_cost(&trunk, "39331234"), (300, 30));
    // Il `+` iniziale (da `prepend`) non conta.
    assert_eq!(trunk_cost(&trunk, "+39331234"), (300, 30));
    assert_eq!(trunk_cost(&trunk, "0612345"), (0, 0));
    assert_eq!(
        trunk_cost(&trunk_with("vuoto", Vec::new()), "39331234"),
        (0, 0)
    );
}

#[test]
fn order_by_cost_is_deterministic() {
    let trunks = vec![
        trunk_with("caro", vec![line("39", 500, 0)]),
        trunk_with("pari_a", vec![line("39", 100, 50)]),
        trunk_with("pari_b", vec![line("39", 100, 50)]),
        trunk_with("scatto", vec![line("39", 100, 10)]),
        trunk_with("senza", Vec::new()),
    ];
    let cost = group(
        &["caro", "pari_b", "pari_a", "scatto", "senza", "sparito"],
        TrunkStrategy::Cost,
    );
    assert_eq!(
        names_by_cost(&cost, &trunks, "39061234"),
        ["senza", "scatto", "pari_b", "pari_a", "caro"]
    );
    // Nessuna riga corrispondente: tutti a costo 0, ordine dell'elenco.
    assert_eq!(
        names_by_cost(&cost, &trunks, "0044123"),
        ["caro", "pari_b", "pari_a", "scatto", "senza"]
    );
}

#[tokio::test]
async fn mobile_is_reachable_through_a_rule_or_the_fallback() {
    let mongo = common::start().await;
    let db = tenant_db(&mongo).await;
    create_trunk_with_options(
        &db,
        "ipt",
        "In attesa",
        "203.0.113.9",
        5060,
        "",
        "",
        &TrunkOptions {
            auth_mode: TrunkAuthMode::Ip,
            caller_id: None,
        },
    )
    .await
    .unwrap();
    create_outbound_route(
        &db,
        "cell",
        10,
        "_3X.",
        0,
        "",
        &yggdrasil_telephony::route::TrunkGroup::single("ipt"),
        None,
    )
    .await
    .unwrap();
    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    set_extension_options(
        &db,
        "100",
        None,
        1,
        Some(&MobileForward {
            number: "3331234567".to_string(),
            mode: MobileMode::Together,
        }),
        false,
    )
    .await
    .unwrap();

    async fn reach(db: &Database) -> Option<MobileReach> {
        let extension = find_extension(db, "100").await.unwrap().unwrap();
        let extensions = list_extensions(db).await.unwrap();
        let queues = list_queues(db).await.unwrap();
        let trunks = list_trunks(db).await.unwrap();
        let routes = list_outbound_routes(db).await.unwrap();
        mobile_reach(
            &extension,
            &MobileContext {
                extensions: &extensions,
                queues: &queues,
                trunks: &trunks,
                outbound_routes: &routes,
                classes: &[],
            },
        )
    }

    // Solo il trunk in attesa: nessuna rotta utilizzabile.
    assert_eq!(reach(&db).await, Some(MobileReach::NoRoute));
    // Un trunk utilizzabile in una regola basta.
    set_outbound_rules(&db, "cell", &[outbound_rule(None, &["33"], &["prov"])])
        .await
        .unwrap();
    assert_eq!(reach(&db).await, Some(MobileReach::Reachable));
    // E basta anche in «altrimenti».
    set_outbound_rules(&db, "cell", &[]).await.unwrap();
    update_outbound_route(
        &db,
        "cell",
        10,
        "_3X.",
        0,
        "",
        &group(&["ipt", "alt"], TrunkStrategy::Ordered),
        None,
    )
    .await
    .unwrap();
    assert_eq!(reach(&db).await, Some(MobileReach::Reachable));
}
