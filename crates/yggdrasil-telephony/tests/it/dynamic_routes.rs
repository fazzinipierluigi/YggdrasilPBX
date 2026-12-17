//! Prove degli instradamenti dinamici in telephony (Fase 5, pezzo 3, spec
//! `2026-12-17-phase5-dynamic-routes-design.md`): tipo di destinazione,
//! follow-me, CRUD, riferimenti, giri, catene e dialplan.

use crate::common;
use crate::dialplan::{Call, End, find_exten, parse_dialplan, run};
use futures::TryStreamExt;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document, doc};
use std::collections::HashMap;
use yggdrasil_db::{MigrationSet, TenantSlug, apply_pending, provision_tenant, rollback_to};
use yggdrasil_heimdall::exten::goto_exten;
use yggdrasil_telephony::actuator::{Actuator, ActuatorLimits, create_actuator, update_actuator};
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::dynamic_route::{
    DYNAMIC_ROUTES_COLLECTION, DynamicRoute, FlowLimits, count_dynamic_routes,
    create_dynamic_route, delete_dynamic_route, find_dynamic_route, find_dynamic_route_by_name,
    list_dynamic_routes, update_dynamic_route,
};
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::follow_me::{FollowMe, FollowMeStep, validate_follow_me};
use yggdrasil_telephony::ivr::{Ivr, create_ivr, update_ivr};
use yggdrasil_telephony::parking::{ParkingLot, create_lot};
use yggdrasil_telephony::queue::{Queue, QueueStrategy, insert_queue};
use yggdrasil_telephony::references::{Ref, target_of};
use yggdrasil_telephony::ring_group::{RingGroup, RingMember, create_ring_group};
use yggdrasil_telephony::route::{Destination, DestinationKind, validate_destination};
use yggdrasil_telephony::route::{InboundRule, create_inbound_route, set_inbound_rules};
use yggdrasil_telephony::schedule::{ScheduleRule, create_schedule};
use yggdrasil_telephony::secretary_filter::{FilterExit, SecretaryFilter, create_filter};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
use yggdrasil_telephony::trunk::create_trunk;
use yggdrasil_telephony::{TELEPHONY_MIGRATIONS, TelephonyError};
use yggdrasil_wire::flow::{CondOp, Condition, GotoStep, IfStep, Match, PlayStep, Step};

fn to_route(name: &str) -> Destination {
    Destination::new(DestinationKind::DynamicRoute, name)
}

/// Un passo del follow-me non può essere un instradamento dinamico (Ruling
/// 9): sono gambe da far squillare, non instradamenti.
#[test]
fn follow_me_rejects_dynamic_route() {
    let follow_me = FollowMe {
        initial_ring_s: 15,
        steps: vec![FollowMeStep {
            destination: to_route("cattivi_pagatori"),
            ring_s: 20,
        }],
        confirm_external: true,
        active_copy: false,
    };
    let error = validate_follow_me("100", &follow_me).unwrap_err();
    let TelephonyError::InvalidValue(message) = error else {
        panic!("atteso InvalidValue, avuto {error:?}");
    };
    assert!(message.contains("dynamic_route"), "{message}");
}

/// Il `number` di una destinazione `dynamic_route` è il nome
/// dell'instradamento: un identificatore. Porta al nodo
/// `Ref::DynamicRoute`, scritto `dynamic_route <nome>`.
#[test]
fn dynamic_route_destination_validated() {
    assert!(validate_destination(&to_route("cattivi_pagatori")).is_ok());
    assert!(validate_destination(&to_route("Clienti2")).is_ok());
    for bad in ["", "a-b", "con spazio", "è", &"a".repeat(65)] {
        assert!(validate_destination(&to_route(bad)).is_err(), "{bad:?}");
    }
    let mut prioritized = to_route("cattivi_pagatori");
    prioritized.priority = Some(3);
    assert!(validate_destination(&prioritized).is_err());

    let node = target_of(&to_route("cattivi_pagatori"));
    assert_eq!(
        node,
        Some(Ref::DynamicRoute("cattivi_pagatori".to_string()))
    );
    assert_eq!(
        Ref::DynamicRoute("cattivi_pagatori".to_string()).to_string(),
        "dynamic_route cattivi_pagatori"
    );
}

/// Versione 22: indice unico `name_1` su `dynamic_routes`; `down` lo toglie
/// e i documenti restano; di nuovo su lo rimette.
#[tokio::test]
async fn migration_22_unique_name_index() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&TenantSlug::parse("instradamenti").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    let last = TELEPHONY_MIGRATIONS.steps.last().map(|step| step.version);
    assert_eq!(last, Some(22));
    assert_eq!(DYNAMIC_ROUTES_COLLECTION, "dynamic_routes");

    let routes = db.collection::<Document>(DYNAMIC_ROUTES_COLLECTION);
    let names = |models: Vec<mongodb::IndexModel>| -> Vec<(String, bool)> {
        models
            .into_iter()
            .map(|model| {
                let options = model.options.unwrap_or_default();
                (
                    options.name.unwrap_or_default(),
                    options.unique.unwrap_or(false),
                )
            })
            .collect()
    };
    let found = names(
        routes
            .list_indexes()
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap(),
    );
    assert!(found.contains(&("name_1".to_string(), true)), "{found:?}");

    routes.insert_one(doc! { "name": "morosi" }).await.unwrap();
    assert!(routes.insert_one(doc! { "name": "morosi" }).await.is_err());

    rollback_to(&db, &TELEPHONY_MIGRATIONS, 21).await.unwrap();
    let after = names(
        routes
            .list_indexes()
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap(),
    );
    assert!(after.iter().all(|entry| entry.0 == "_id_"), "{after:?}");
    assert_eq!(routes.count_documents(doc! {}).await.unwrap(), 1);

    assert_eq!(
        apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap(),
        vec![22]
    );
}

// ---- Fixture ----

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "dynamic-routes-test",
    steps: &[],
};

/// Tenant `acme`: trunk `prov`, interni 201 e 202, audio `ok` e `ko`, classe
/// `uscita`, orario `ufficio`.
async fn tenant(mongo: &common::TestMongo) -> mongodb::Database {
    provision_tenant(
        &mongo.ctx,
        TenantSlug::parse("acme").unwrap(),
        "acme",
        &EMPTY_SET,
        &[&TELEPHONY_MIGRATIONS],
    )
    .await
    .unwrap();
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "prov", "Provider", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    for number in ["201", "202"] {
        create_extension(&db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    for name in ["ok", "ko"] {
        create_sound(&db, name, None, SoundOrigin::Uploaded, 1000, None)
            .await
            .unwrap();
    }
    create_class_of_service(&db, "uscita", None, &[])
        .await
        .unwrap();
    create_schedule(&db, "ufficio", None, &[ScheduleRule::default()])
        .await
        .unwrap();
    db
}

fn to(kind: DestinationKind, number: &str) -> Destination {
    Destination::new(kind, number)
}

fn hangup() -> Destination {
    to(DestinationKind::Hangup, "")
}

fn goto(kind: DestinationKind, number: &str) -> Step {
    Step::Goto(GotoStep {
        destination: to(kind, number),
    })
}

fn play(sound: &str) -> Step {
    Step::Play(PlayStep {
        sound: sound.to_string(),
    })
}

fn branch(then: Vec<Step>, else_: Vec<Step>) -> Step {
    Step::If(IfStep {
        match_: Match::All,
        conditions: vec![Condition {
            var: "caller.number".to_string(),
            op: CondOp::Exists,
            value: None,
        }],
        then,
        else_,
    })
}

fn dynamic(name: &str, steps: Vec<Step>, fallback: Destination) -> DynamicRoute {
    DynamicRoute {
        id: ObjectId::new(),
        name: name.to_string(),
        description: String::new(),
        enabled: true,
        fallback,
        external_class: None,
        limits: FlowLimits { total_s: 120 },
        steps,
        created_at: DateTime::now(),
        updated_at: DateTime::now(),
    }
}

/// Instradamento che va all'interno 201 e ripiega sul riaggancio.
fn simple(name: &str) -> DynamicRoute {
    dynamic(
        name,
        vec![play("ok"), goto(DestinationKind::Extension, "201")],
        hangup(),
    )
}

fn actuator(number: &str, steps: Vec<Step>) -> Actuator {
    Actuator {
        id: ObjectId::new(),
        number: number.to_string(),
        name: format!("Attuatore {number}"),
        name_lower: format!("attuatore {number}"),
        description: String::new(),
        enabled: true,
        allowed_extensions: Vec::new(),
        external_class: None,
        error_sound: None,
        limits: ActuatorLimits { total_s: 120 },
        steps,
        created_at: DateTime::now(),
        updated_at: DateTime::now(),
    }
}

fn issues_of(error: TelephonyError) -> Vec<(String, String)> {
    match error {
        TelephonyError::InvalidSteps(rows) => rows
            .into_iter()
            .map(|row| (row.path, row.message))
            .collect(),
        other => panic!("atteso InvalidSteps, trovato {other:?}"),
    }
}

fn cycle_of(result: Result<impl std::fmt::Debug, TelephonyError>) -> Vec<String> {
    match result {
        Err(TelephonyError::Cycle(path)) => path,
        other => panic!("atteso Cycle, trovato {other:?}"),
    }
}

fn chain_of(result: Result<impl std::fmt::Debug, TelephonyError>) -> Vec<String> {
    match result {
        Err(TelephonyError::ChainTooLong(path)) => path,
        other => panic!("atteso ChainTooLong, trovato {other:?}"),
    }
}

// ---- CRUD, nome, limiti ----

#[tokio::test]
async fn crud_roundtrip_name_immutable() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let id = create_dynamic_route(&db, &simple("morosi")).await.unwrap();

    let stored = find_dynamic_route(&db, &id).await.unwrap().unwrap();
    assert_eq!(stored.name, "morosi");
    assert_eq!(
        find_dynamic_route_by_name(&db, "morosi")
            .await
            .unwrap()
            .unwrap()
            .id,
        id
    );
    assert!(
        find_dynamic_route_by_name(&db, "altro")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(count_dynamic_routes(&db).await.unwrap(), 1);
    create_dynamic_route(&db, &simple("buoni")).await.unwrap();
    let names: Vec<String> = list_dynamic_routes(&db)
        .await
        .unwrap()
        .into_iter()
        .map(|route| route.name)
        .collect();
    assert_eq!(names, ["buoni", "morosi"]);

    let mut changed = stored.clone();
    changed.description = "clienti in ritardo".to_string();
    changed.enabled = false;
    changed.steps = vec![goto(DestinationKind::Extension, "202")];
    changed.fallback = to(DestinationKind::Extension, "201");
    assert!(update_dynamic_route(&db, &changed).await.unwrap());
    let after = find_dynamic_route(&db, &id).await.unwrap().unwrap();
    assert_eq!(after.description, "clienti in ritardo");
    assert!(!after.enabled);
    assert_eq!(after.fallback, to(DestinationKind::Extension, "201"));
    assert_eq!(after.created_at, stored.created_at);

    // Il nome non si cambia.
    let mut renamed = after.clone();
    renamed.name = "rinominato".to_string();
    assert!(matches!(
        update_dynamic_route(&db, &renamed).await,
        Err(TelephonyError::InvalidValue(_))
    ));
    // Un id che non c'è.
    let mut ghost = after.clone();
    ghost.id = ObjectId::new();
    assert!(!update_dynamic_route(&db, &ghost).await.unwrap());

    assert!(delete_dynamic_route(&db, &id).await.unwrap());
    assert!(!delete_dynamic_route(&db, &id).await.unwrap());
    assert!(find_dynamic_route(&db, &id).await.unwrap().is_none());
}

#[tokio::test]
async fn name_rules() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for bad in ["new", "a-b", "", &"a".repeat(65)] {
        assert!(
            create_dynamic_route(&db, &simple(bad)).await.is_err(),
            "{bad:?}"
        );
    }
    assert_eq!(count_dynamic_routes(&db).await.unwrap(), 0);
    create_dynamic_route(&db, &simple(&"a".repeat(64)))
        .await
        .unwrap();
    create_dynamic_route(&db, &simple("morosi")).await.unwrap();
    assert!(matches!(
        create_dynamic_route(&db, &simple("morosi")).await,
        Err(TelephonyError::AlreadyExists)
    ));
    assert_eq!(count_dynamic_routes(&db).await.unwrap(), 2);
}

#[tokio::test]
async fn limit_200() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let many: Vec<DynamicRoute> = (0..200)
        .map(|index| simple(&format!("r{index:03}")))
        .collect();
    db.collection::<DynamicRoute>(DYNAMIC_ROUTES_COLLECTION)
        .insert_many(&many)
        .await
        .unwrap();
    assert_eq!(count_dynamic_routes(&db).await.unwrap(), 200);
    assert!(matches!(
        create_dynamic_route(&db, &simple("oltre")).await,
        Err(TelephonyError::LimitReached(200))
    ));
    // Una modifica non cambia il conteggio e resta ammessa.
    let mut first = many[0].clone();
    first.description = "aggiornato".to_string();
    assert!(update_dynamic_route(&db, &first).await.unwrap());
}

#[tokio::test]
async fn fallback_required_and_existing() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    // Formato non valido.
    let route = dynamic("morosi", vec![goto(DestinationKind::Extension, "201")], {
        to(DestinationKind::Extension, "a-b")
    });
    assert!(matches!(
        create_dynamic_route(&db, &route).await,
        Err(TelephonyError::InvalidFallback(_))
    ));
    // Elemento inesistente, anche un altro instradamento.
    for missing in [
        to(DestinationKind::Extension, "999"),
        to(DestinationKind::DynamicRoute, "sparito"),
        to(DestinationKind::Hangup, "x"),
    ] {
        let mut route = route.clone();
        route.fallback = missing.clone();
        match create_dynamic_route(&db, &route).await {
            Err(TelephonyError::InvalidFallback(message)) => assert!(!message.is_empty()),
            other => panic!("atteso InvalidFallback per {missing:?}, trovato {other:?}"),
        }
    }
    assert_eq!(count_dynamic_routes(&db).await.unwrap(), 0);
    // Un ripiego esistente passa, anche verso un altro instradamento.
    create_dynamic_route(&db, &simple("buoni")).await.unwrap();
    let mut route = route.clone();
    route.fallback = to(DestinationKind::DynamicRoute, "buoni");
    create_dynamic_route(&db, &route).await.unwrap();
}

#[tokio::test]
async fn external_class_required_by_fallback() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut route = dynamic(
        "morosi",
        vec![goto(DestinationKind::Extension, "201")],
        to(DestinationKind::External, "0612345678"),
    );
    assert!(matches!(
        create_dynamic_route(&db, &route).await,
        Err(TelephonyError::ExternalClassRequired)
    ));
    route.external_class = Some("manca".to_string());
    assert!(matches!(
        create_dynamic_route(&db, &route).await,
        Err(TelephonyError::NotFound(_))
    ));
    route.external_class = Some("uscita".to_string());
    create_dynamic_route(&db, &route).await.unwrap();
    // Anche un `goto` esterno la chiede.
    let external_goto = dynamic(
        "esterno",
        vec![goto(DestinationKind::External, "0612345678")],
        hangup(),
    );
    assert!(matches!(
        create_dynamic_route(&db, &external_goto).await,
        Err(TelephonyError::ExternalClassRequired)
    ));
}

#[tokio::test]
async fn invalid_steps_rows() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let bad = dynamic(
        "rotto",
        vec![
            play("inesistente"),
            branch(vec![goto(DestinationKind::Extension, "999")], vec![]),
        ],
        hangup(),
    );
    let rows = issues_of(create_dynamic_route(&db, &bad).await.unwrap_err());
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0].0, "steps.0.sound");
    assert_eq!(rows[1].0, "steps.1.then.0.destination");
    assert!(rows[0].1.contains("inesistente"));

    // Anche la struttura (heimdall) entra nelle righe.
    let mixed = dynamic(
        "misto",
        vec![
            Step::Wait(yggdrasil_wire::flow::WaitStep { seconds: 0 }),
            play("inesistente"),
        ],
        hangup(),
    );
    let rows = issues_of(create_dynamic_route(&db, &mixed).await.unwrap_err());
    assert!(
        rows.iter().any(|row| row.0 == "steps.0.seconds"),
        "{rows:?}"
    );
    assert!(rows.iter().any(|row| row.0 == "steps.1.sound"), "{rows:?}");
    // Nessun passo: telephony lo rifiuta (la compilazione di heimdall lo accetterebbe).
    let empty = dynamic("vuoto", vec![], hangup());
    assert!(matches!(
        create_dynamic_route(&db, &empty).await,
        Err(TelephonyError::InvalidSteps(_))
    ));
    assert_eq!(count_dynamic_routes(&db).await.unwrap(), 0);
}

// ---- Riferimenti ----

/// Gli 11 luoghi del §9 che ammettono un instradamento ne bloccano la
/// cancellazione, ognuno nominato fra gli utenti.
#[tokio::test]
async fn in_use_from_every_place() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let id = create_dynamic_route(&db, &simple("morosi")).await.unwrap();
    let target = to(DestinationKind::DynamicRoute, "morosi");

    // 1. Rotta in entrata.
    create_inbound_route(&db, "principale", "prov", "0611111", &target)
        .await
        .unwrap();
    // 2. Regola oraria di un'altra rotta.
    create_inbound_route(
        &db,
        "orari",
        "prov",
        "0622222",
        &to(DestinationKind::Extension, "201"),
    )
    .await
    .unwrap();
    assert!(
        set_inbound_rules(
            &db,
            "orari",
            &[InboundRule {
                schedule: "ufficio".to_string(),
                destination: target.clone(),
            }],
        )
        .await
        .unwrap()
    );
    // 3-5. IVR: opzione, nessuna scelta, scelta non valida.
    let mut option = Ivr::new("opzione", "ok", hangup(), hangup());
    option.options.insert("1".to_string(), target.clone());
    create_ivr(&db, &option).await.unwrap();
    create_ivr(&db, &Ivr::new("silenzio", "ok", target.clone(), hangup()))
        .await
        .unwrap();
    create_ivr(&db, &Ivr::new("sbaglio", "ok", hangup(), target.clone()))
        .await
        .unwrap();
    // 6. Ring group.
    create_ring_group(
        &db,
        &RingGroup::new(
            "squillo",
            vec![RingMember::Extension("201".to_string())],
            target.clone(),
        ),
    )
    .await
    .unwrap();
    // 7. Le tre uscite di coda.
    let mut timeout = Queue::new("501", "Tempo", QueueStrategy::RingAll, vec![]);
    timeout.max_wait_s = Some(60);
    timeout.on_timeout = Some(target.clone());
    insert_queue(&db, &timeout).await.unwrap();
    let mut full = Queue::new("502", "Piena", QueueStrategy::RingAll, vec![]);
    full.max_len = Some(5);
    full.on_full = Some(target.clone());
    insert_queue(&db, &full).await.unwrap();
    let mut empty = Queue::new("503", "Vuota", QueueStrategy::RingAll, vec![]);
    empty.on_no_agents = Some(target.clone());
    insert_queue(&db, &empty).await.unwrap();
    // 8. Lotto di parcheggio.
    create_lot(
        &db,
        &ParkingLot::new("lotto", "700", 701, 5, target.clone()),
    )
    .await
    .unwrap();
    // 9. Filtro segretaria.
    let mut filter = SecretaryFilter::new("202", vec!["201".to_string()]);
    filter.no_answer = FilterExit::Destination(target.clone());
    create_filter(&db, &filter).await.unwrap();
    // 10. `goto` di un attuatore.
    create_actuator(
        &db,
        &actuator(
            "600",
            vec![Step::Goto(GotoStep {
                destination: target.clone(),
            })],
        ),
    )
    .await
    .unwrap();
    // 11-12. `goto` e ripiego di altri instradamenti.
    create_dynamic_route(
        &db,
        &dynamic(
            "salto",
            vec![Step::Goto(GotoStep {
                destination: target.clone(),
            })],
            hangup(),
        ),
    )
    .await
    .unwrap();
    create_dynamic_route(
        &db,
        &dynamic(
            "riserva",
            vec![goto(DestinationKind::Extension, "201")],
            target.clone(),
        ),
    )
    .await
    .unwrap();

    match delete_dynamic_route(&db, &id).await {
        Err(TelephonyError::InUse(users)) => {
            for expected in [
                "inbound_route principale",
                "inbound_route orari",
                "ivr opzione",
                "ivr silenzio",
                "ivr sbaglio",
                "ring_group squillo",
                "queue 501",
                "queue 502",
                "queue 503",
                "parking_lot lotto",
                "secretary_filter 202",
                "actuator 600",
                "dynamic_route salto",
                "dynamic_route riserva",
            ] {
                assert!(
                    users.contains(&expected.to_string()),
                    "{expected}: {users:?}"
                );
            }
            assert!(!users.contains(&"dynamic_route morosi".to_string()));
        }
        other => panic!("atteso InUse, trovato {other:?}"),
    }
}

/// L'instradamento cita audio, classe esterna e destinazioni: ne blocca la
/// cancellazione.
#[tokio::test]
async fn route_references_block_delete() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut route = dynamic(
        "morosi",
        vec![
            play("ok"),
            branch(vec![goto(DestinationKind::Extension, "202")], vec![]),
        ],
        to(DestinationKind::External, "0612345678"),
    );
    route.external_class = Some("uscita".to_string());
    create_dynamic_route(&db, &route).await.unwrap();
    for result in [
        yggdrasil_telephony::sound::delete_sound(&db, "ok").await,
        yggdrasil_telephony::class_of_service::delete_class_of_service(&db, "uscita").await,
        yggdrasil_telephony::extension::delete_extension(&db, "202").await,
    ] {
        match result {
            Err(TelephonyError::InUse(users)) => {
                assert!(
                    users.contains(&"dynamic_route morosi".to_string()),
                    "{users:?}"
                )
            }
            other => panic!("atteso InUse, trovato {other:?}"),
        }
    }
}

// ---- Giri e catene ----

#[tokio::test]
async fn cycles_rejected() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let id = create_dynamic_route(&db, &simple("a")).await.unwrap();
    let mut a = find_dynamic_route(&db, &id).await.unwrap().unwrap();

    // A → A via ripiego.
    a.fallback = to(DestinationKind::DynamicRoute, "a");
    assert_eq!(
        cycle_of(update_dynamic_route(&db, &a).await),
        ["dynamic_route a", "dynamic_route a"]
    );
    // A → A via `goto`, anche alla creazione.
    let selfish = dynamic(
        "b",
        vec![branch(
            vec![goto(DestinationKind::DynamicRoute, "b")],
            vec![],
        )],
        hangup(),
    );
    assert_eq!(
        cycle_of(create_dynamic_route(&db, &selfish).await),
        ["dynamic_route b", "dynamic_route b"]
    );

    // A → B → A.
    create_dynamic_route(
        &db,
        &dynamic(
            "b",
            vec![goto(DestinationKind::DynamicRoute, "a")],
            hangup(),
        ),
    )
    .await
    .unwrap();
    a.fallback = hangup();
    a.steps = vec![goto(DestinationKind::DynamicRoute, "b")];
    assert_eq!(
        cycle_of(update_dynamic_route(&db, &a).await),
        ["dynamic_route a", "dynamic_route b", "dynamic_route a"]
    );

    // A → IVR (nessuna scelta) → A.
    create_ivr(
        &db,
        &Ivr::new(
            "menu",
            "ok",
            to(DestinationKind::DynamicRoute, "a"),
            hangup(),
        ),
    )
    .await
    .unwrap();
    a.steps = vec![goto(DestinationKind::Ivr, "menu")];
    assert_eq!(
        cycle_of(update_dynamic_route(&db, &a).await),
        ["dynamic_route a", "ivr menu", "dynamic_route a"]
    );

    // Attuatore → A → attuatore: rifiutato salvando l'attuatore.
    a.steps = vec![goto(DestinationKind::Extension, "201")];
    a.fallback = to(DestinationKind::Actuator, "600");
    let gate = actuator("600", vec![goto(DestinationKind::Extension, "201")]);
    let gate_id = create_actuator(&db, &gate).await.unwrap();
    assert!(update_dynamic_route(&db, &a).await.unwrap());
    let mut gate = gate.clone();
    gate.id = gate_id;
    gate.steps = vec![goto(DestinationKind::DynamicRoute, "a")];
    assert_eq!(
        cycle_of(update_actuator(&db, &gate).await),
        ["actuator 600", "dynamic_route a", "actuator 600"]
    );
}

/// Le opzioni dell'IVR sono scelte del chiamante: non chiudono giri né
/// allungano catene.
#[tokio::test]
async fn ivr_option_does_not_count() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut menu = Ivr::new("menu", "ok", hangup(), hangup());
    create_ivr(&db, &menu).await.unwrap();
    create_dynamic_route(
        &db,
        &dynamic("a", vec![goto(DestinationKind::Ivr, "menu")], hangup()),
    )
    .await
    .unwrap();
    menu.options
        .insert("1".to_string(), to(DestinationKind::DynamicRoute, "a"));
    menu.invalid = to(DestinationKind::DynamicRoute, "a");
    assert!(update_ivr(&db, &menu).await.unwrap());

    // Catena di quattro attraverso un'opzione: b → c → d → menu2
    // (opzione 1) → e, ammessa.
    create_dynamic_route(&db, &simple("e")).await.unwrap();
    let mut second = Ivr::new("menu2", "ok", hangup(), hangup());
    second
        .options
        .insert("1".to_string(), to(DestinationKind::DynamicRoute, "e"));
    create_ivr(&db, &second).await.unwrap();
    create_dynamic_route(
        &db,
        &dynamic("d", vec![goto(DestinationKind::Ivr, "menu2")], hangup()),
    )
    .await
    .unwrap();
    for (name, next) in [("c", "d"), ("b", "c")] {
        create_dynamic_route(
            &db,
            &dynamic(
                name,
                vec![goto(DestinationKind::DynamicRoute, next)],
                hangup(),
            ),
        )
        .await
        .unwrap();
    }
    assert_eq!(count_dynamic_routes(&db).await.unwrap(), 5);
}

#[tokio::test]
async fn chain_of_three_allowed() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_dynamic_route(&db, &simple("c3")).await.unwrap();
    create_dynamic_route(
        &db,
        &dynamic("c2", vec![goto(DestinationKind::Extension, "201")], {
            to(DestinationKind::DynamicRoute, "c3")
        }),
    )
    .await
    .unwrap();
    create_ivr(
        &db,
        &Ivr::new(
            "menu",
            "ok",
            to(DestinationKind::DynamicRoute, "c2"),
            hangup(),
        ),
    )
    .await
    .unwrap();
    // c1 → IVR (nessuna scelta) → c2 → (ripiego) c3.
    create_dynamic_route(
        &db,
        &dynamic("c1", vec![goto(DestinationKind::Ivr, "menu")], hangup()),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn chain_of_four_rejected_on_route_save() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_dynamic_route(&db, &simple("c4")).await.unwrap();
    for (name, next) in [("c3", "c4"), ("c2", "c3")] {
        create_dynamic_route(
            &db,
            &dynamic(
                name,
                vec![goto(DestinationKind::DynamicRoute, next)],
                hangup(),
            ),
        )
        .await
        .unwrap();
    }
    // Il quarto in testa.
    let path = chain_of(
        create_dynamic_route(
            &db,
            &dynamic(
                "c1",
                vec![goto(DestinationKind::DynamicRoute, "c2")],
                hangup(),
            ),
        )
        .await,
    );
    assert_eq!(
        path,
        [
            "dynamic_route c1",
            "dynamic_route c2",
            "dynamic_route c3",
            "dynamic_route c4"
        ]
    );
    // Anche attraverso il ripiego: c0 → (ripiego) c2 → c3 → c4.
    let path = chain_of(
        create_dynamic_route(
            &db,
            &dynamic("c0", vec![goto(DestinationKind::Extension, "201")], {
                to(DestinationKind::DynamicRoute, "c2")
            }),
        )
        .await,
    );
    assert_eq!(path.len(), 4, "{path:?}");
    assert_eq!(count_dynamic_routes(&db).await.unwrap(), 3);
}

#[tokio::test]
async fn chain_of_four_rejected_via_ivr_update() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    // c1 → IVR menu (nessuna scelta) → c2 → c3 → IVR fine (nessuna scelta,
    // oggi riaggancia).
    create_ivr(&db, &Ivr::new("fine", "ok", hangup(), hangup()))
        .await
        .unwrap();
    create_dynamic_route(
        &db,
        &dynamic("c3", vec![goto(DestinationKind::Ivr, "fine")], hangup()),
    )
    .await
    .unwrap();
    create_dynamic_route(
        &db,
        &dynamic(
            "c2",
            vec![goto(DestinationKind::DynamicRoute, "c3")],
            hangup(),
        ),
    )
    .await
    .unwrap();
    create_ivr(
        &db,
        &Ivr::new(
            "menu",
            "ok",
            to(DestinationKind::DynamicRoute, "c2"),
            hangup(),
        ),
    )
    .await
    .unwrap();
    create_dynamic_route(
        &db,
        &dynamic("c1", vec![goto(DestinationKind::Ivr, "menu")], hangup()),
    )
    .await
    .unwrap();
    create_dynamic_route(&db, &simple("c4")).await.unwrap();

    // L'IVR fra c3 e c4 allunga la catena a quattro: rifiutato salvando l'IVR.
    let fine = Ivr::new(
        "fine",
        "ok",
        to(DestinationKind::DynamicRoute, "c4"),
        hangup(),
    );
    let path = chain_of(update_ivr(&db, &fine).await);
    assert_eq!(
        path,
        [
            "dynamic_route c1",
            "ivr menu",
            "dynamic_route c2",
            "dynamic_route c3",
            "ivr fine",
            "dynamic_route c4"
        ]
    );
    assert_eq!(
        TelephonyError::ChainTooLong(path.clone()).to_string(),
        format!(
            "catena di instradamenti dinamici troppo lunga: {}",
            path.join(" → ")
        )
    );
}

// ---- Dialplan ----

struct Generated {
    text: String,
    contexts: crate::dialplan::Dialplan,
}

async fn generate(mongo: &common::TestMongo) -> Generated {
    let config = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    generate_config(&mongo.ctx, config.path(), data.path())
        .await
        .unwrap();
    let text = std::fs::read_to_string(config.path().join("extensions.conf")).unwrap();
    Generated {
        contexts: parse_dialplan(&text),
        text,
    }
}

/// La sezione `[name]` del dialplan.
fn section<'t>(text: &'t str, name: &str) -> &'t str {
    let header = format!("[{name}]\n");
    let start = text
        .find(&header)
        .unwrap_or_else(|| panic!("manca {header}"));
    let body = &text[start + header.len()..];
    &body[..body.find("\n[").map_or(body.len(), |end| end + 1)]
}

const CONTEXT: &str = "tenant-acme-dyn_morosi";
const FIXED_ID: &str = "0123456789abcdef01234567";

/// Inserisce a mano un instradamento con l'id fisso `FIXED_ID` (gli
/// snapshot non cambiano fra un giro e l'altro).
async fn insert_fixed(db: &mongodb::Database, mut route: DynamicRoute) -> DynamicRoute {
    route.id = ObjectId::parse_str(FIXED_ID).unwrap();
    db.collection::<DynamicRoute>(DYNAMIC_ROUTES_COLLECTION)
        .insert_one(&route)
        .await
        .unwrap();
    route
}

fn step_texts(generated: &Generated, context: &str, exten: &str) -> Vec<String> {
    find_exten(&generated.contexts, context, exten)
        .unwrap_or_else(|| panic!("manca {exten} in {context}"))
        .iter()
        .map(|(_, step)| step.clone())
        .collect()
}

fn trunk_call(did: &str) -> Call {
    Call {
        number: did.to_string(),
        endpoint: Some("acme-prov".to_string()),
        vars: HashMap::from([("CALLERID(num)".to_string(), "3331112222".to_string())]),
        ..Call::default()
    }
}

#[tokio::test]
async fn dynamic_route_context_snapshot() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    insert_fixed(
        &db,
        dynamic(
            "morosi",
            vec![play("ok"), goto(DestinationKind::Extension, "201")],
            to(DestinationKind::Extension, "202"),
        ),
    )
    .await;
    let generated = generate(&mongo).await;
    insta::assert_snapshot!(section(&generated.text, CONTEXT));

    // `s`: il salto, la scadenza breve e Stasis con `route`.
    let s = step_texts(&generated, CONTEXT, "s");
    assert!(
        s.iter()
            .any(|step| step.contains("element: dynamic_route,name: morosi"))
    );
    assert!(s.contains(&"Set(YGG_FLOW_HANDLED=)".to_string()));
    assert!(s.contains(&"Set(TIMEOUT(absolute)=3)".to_string()));
    assert!(s.contains(&format!("Stasis(yggdrasil-heimdall,route,acme,{FIXED_ID})")));
    assert_eq!(
        s.iter()
            .filter(|step| step.starts_with("GotoIf(") && step.ends_with("?err,1)"))
            .count(),
        2
    );
    // Nessun numero nel context interno.
    assert!(!section(&generated.text, "tenant-acme-sys_internal").contains(CONTEXT));
}

#[tokio::test]
async fn goto_extens_one_per_distinct_destination() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let steps = vec![
        branch(
            vec![goto(DestinationKind::Extension, "201")],
            vec![goto(DestinationKind::Extension, "202")],
        ),
        branch(vec![goto(DestinationKind::Extension, "201")], vec![]),
        goto(DestinationKind::Hangup, ""),
    ];
    insert_fixed(&db, dynamic("morosi", steps, hangup())).await;
    let generated = generate(&mongo).await;

    let mut found: Vec<String> = generated.contexts[CONTEXT]
        .keys()
        .filter(|name| name.starts_with('g'))
        .cloned()
        .collect();
    found.sort();
    let mut expected: Vec<String> = [
        to(DestinationKind::Extension, "201"),
        to(DestinationKind::Extension, "202"),
        hangup(),
    ]
    .iter()
    .map(goto_exten)
    .collect();
    expected.sort();
    assert_eq!(found, expected);
    assert_eq!(
        step_texts(
            &generated,
            CONTEXT,
            &goto_exten(&to(DestinationKind::Extension, "201"))
        ),
        [
            "Set(TIMEOUT(absolute)=0)",
            "Goto(tenant-acme-sys_internal,201,1)"
        ]
    );
}

#[tokio::test]
async fn fallback_err_resets_timeout_first() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut route = dynamic(
        "morosi",
        vec![
            goto(DestinationKind::Extension, "201"),
            goto(DestinationKind::Sound, "ok"),
        ],
        to(DestinationKind::External, "0612345678"),
    );
    route.external_class = Some("uscita".to_string());
    insert_fixed(&db, route).await;
    let generated = generate(&mongo).await;

    let mut checked = 0;
    for (name, steps) in &generated.contexts[CONTEXT] {
        if name.starts_with('g') || name == "err" {
            assert_eq!(steps[0].1, "Set(TIMEOUT(absolute)=0)", "{name}");
            checked += 1;
        }
    }
    assert_eq!(checked, 3);
    // `err` = i passi del ripiego, classe esterna compresa.
    let err = step_texts(&generated, CONTEXT, "err");
    assert_eq!(err[0], "Set(TIMEOUT(absolute)=0)");
    assert!(
        err.contains(&"Set(__YGG_XCLASS=uscita)".to_string()),
        "{err:?}"
    );
    assert!(
        err.iter()
            .any(|step| step.starts_with("Goto(tenant-acme-ext_out")),
        "{err:?}"
    );
}

#[tokio::test]
async fn disabled_goes_straight_to_fallback() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    let mut off = dynamic(
        "morosi",
        vec![goto(DestinationKind::Extension, "201")],
        to(DestinationKind::Sound, "ko"),
    );
    off.enabled = false;
    let off = insert_fixed(&db, off).await;
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        "0612345",
        &to(DestinationKind::DynamicRoute, &off.name),
    )
    .await
    .unwrap();
    let generated = generate(&mongo).await;

    assert_eq!(step_texts(&generated, CONTEXT, "s"), ["Goto(err,1)"]);
    let outcome = run(
        &generated.contexts,
        "from-trunk-acme-prov",
        "0612345",
        &trunk_call("0612345"),
    );
    assert!(outcome.stasis.is_empty(), "{outcome:?}");
    assert!(
        outcome.played.iter().any(|file| file.ends_with("/ko")),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn t_and_i_go_to_err() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    insert_fixed(&db, simple("morosi")).await;
    let generated = generate(&mongo).await;
    for exten in ["T", "i"] {
        assert_eq!(step_texts(&generated, CONTEXT, exten), ["Goto(err,1)"]);
    }
}

/// Ripiego cancellato a mano: `err` riaggancia (con un `warn` nel log del
/// generatore).
#[tokio::test]
async fn missing_fallback_hangs_up() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    insert_fixed(
        &db,
        dynamic(
            "morosi",
            vec![goto(DestinationKind::Extension, "201")],
            to(DestinationKind::Ivr, "sparito"),
        ),
    )
    .await;
    let generated = generate(&mongo).await;
    assert_eq!(
        step_texts(&generated, CONTEXT, "err"),
        [
            "Set(TIMEOUT(absolute)=0)",
            "Goto(tenant-acme-sys_hangup,s,1)"
        ]
    );
    assert!(generated.contexts.contains_key("tenant-acme-sys_hangup"));
}

#[tokio::test]
async fn inbound_and_ivr_goto_dynamic_route_context() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_dynamic_route(&db, &simple("morosi")).await.unwrap();
    create_inbound_route(
        &db,
        "ufficio",
        "prov",
        "0612345",
        &to(DestinationKind::DynamicRoute, "morosi"),
    )
    .await
    .unwrap();
    let mut menu = Ivr::new("menu", "ok", hangup(), hangup());
    menu.options
        .insert("1".to_string(), to(DestinationKind::DynamicRoute, "morosi"));
    create_ivr(&db, &menu).await.unwrap();
    let generated = generate(&mongo).await;

    let mut call = trunk_call("0612345");
    call.stasis_fails = true;
    let outcome = run(
        &generated.contexts,
        "from-trunk-acme-prov",
        "0612345",
        &call,
    );
    assert_eq!(outcome.stasis.len(), 1, "{outcome:?}");
    assert!(outcome.stasis[0].starts_with("yggdrasil-heimdall,route,acme,"));
    // Applicazione non connessa: `err`, cioè il ripiego (riaggancio).
    assert_eq!(outcome.end, End::Hangup);
    assert!(
        section(&generated.text, "tenant-acme-ivr_menu").contains(&format!("Goto({CONTEXT},s,1)"))
    );
}

/// Un instradamento raggiunto da trunk non porta a una sala interna: se ci
/// porta il ripiego l'errore è del ripiego (`InvalidFallback`), se ci porta
/// un passo è un valore non valido dei passi.
#[tokio::test]
async fn trunk_exposure_blames_fallback_or_steps() {
    use yggdrasil_telephony::conference::{ConferenceRoom, create_room};
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    create_room(&db, &ConferenceRoom::new("interna", "800"))
        .await
        .unwrap();
    let id = create_dynamic_route(&db, &simple("aperta")).await.unwrap();
    create_inbound_route(
        &db,
        "principale",
        "prov",
        "0611111",
        &to(DestinationKind::DynamicRoute, "aperta"),
    )
    .await
    .unwrap();

    let mut by_fallback = simple("aperta");
    by_fallback.id = id;
    by_fallback.fallback = to(DestinationKind::Conference, "800");
    let result = update_dynamic_route(&db, &by_fallback).await;
    assert!(
        matches!(&result, Err(TelephonyError::InvalidFallback(message)) if message.contains("800")),
        "{result:?}"
    );

    let mut by_step = simple("aperta");
    by_step.id = id;
    by_step.steps = vec![goto(DestinationKind::Conference, "800")];
    let result = update_dynamic_route(&db, &by_step).await;
    assert!(
        matches!(&result, Err(TelephonyError::InvalidValue(message)) if message.contains("800")),
        "{result:?}"
    );
}
