//! Filtro segretaria (Fase 2 pezzo 4, Task 4).

use crate::common;

use mongodb::Database;
use yggdrasil_db::{TenantSlug, apply_pending};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::class_of_service::create_class_of_service;
use yggdrasil_telephony::extension::{create_extension, delete_extension};
use yggdrasil_telephony::ring_group::{
    RingGroup, RingMember, create_ring_group, delete_ring_group,
};
use yggdrasil_telephony::route::{Destination, DestinationKind};
use yggdrasil_telephony::secretary_filter::{
    FilterDecision, FilterExit, FilterStrategy, SecretaryFilter, can_bypass, create_filter,
    delete_filter, filter_decision, find_filter, list_filters, set_filter_active_copy,
    update_filter, validate_filter,
};

async fn tenant(mongo: &common::TestMongo) -> Database {
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

fn filter() -> SecretaryFilter {
    let mut filter = SecretaryFilter::new("100", vec!["101".to_string(), "102".to_string()]);
    filter.pass_extensions = vec!["103".to_string()];
    filter.pass_numbers = vec!["0612345678".to_string(), "_0X.".to_string()];
    filter
}

#[test]
fn defaults_follow_the_spec() {
    let filter = SecretaryFilter::new("100", vec!["101".to_string()]);
    assert!(!filter.active_copy);
    assert_eq!(filter.strategy, FilterStrategy::RingAll);
    assert_eq!(filter.ring_seconds, 20);
    assert_eq!(filter.no_answer, FilterExit::RingTarget);
}

#[test]
fn secretary_and_target_always_pass() {
    let filter = filter();
    // Il chiamante è l'interno stesso o una segretaria, anche da fuori
    // dell'interno (`caller_is_internal` falso).
    for internal in [true, false] {
        assert_eq!(
            filter_decision(&filter, "100", internal),
            FilterDecision::Pass
        );
        assert_eq!(
            filter_decision(&filter, "101", internal),
            FilterDecision::Pass
        );
        assert_eq!(
            filter_decision(&filter, "102", internal),
            FilterDecision::Pass
        );
    }
}

#[test]
fn listed_numbers_and_patterns_pass() {
    let filter = filter();
    assert_eq!(
        filter_decision(&filter, "0612345678", false),
        FilterDecision::Pass
    );
    assert_eq!(
        filter_decision(&filter, "0331234567", false),
        FilterDecision::Pass
    );
    // Gli interni elencati passano solo se il chiamante è interno.
    assert_eq!(filter_decision(&filter, "103", true), FilterDecision::Pass);
    assert_eq!(
        filter_decision(&filter, "103", false),
        FilterDecision::Screen
    );
}

#[test]
fn other_callers_are_screened() {
    let filter = filter();
    assert_eq!(
        filter_decision(&filter, "104", true),
        FilterDecision::Screen
    );
    assert_eq!(
        filter_decision(&filter, "3331234567", false),
        FilterDecision::Screen
    );
    assert_eq!(
        filter_decision(&filter, "anonymous", false),
        FilterDecision::Screen
    );
    assert_eq!(filter_decision(&filter, "", false), FilterDecision::Screen);
}

#[test]
fn only_a_secretary_can_bypass() {
    let filter = filter();
    assert!(can_bypass(&filter, "101"));
    assert!(can_bypass(&filter, "102"));
    assert!(!can_bypass(&filter, "100"));
    assert!(!can_bypass(&filter, "103"));
    assert!(!can_bypass(&filter, "0612345678"));
}

#[test]
fn filter_rejects_self_as_secretary() {
    validate_filter(&filter()).unwrap();
    let mut bad = filter();
    bad.secretaries.push("100".to_string());
    assert!(validate_filter(&bad).is_err());
    // Nessuna segretaria, ripetuta, squillo e pattern fuori forma.
    let mut bad = filter();
    bad.secretaries.clear();
    assert!(validate_filter(&bad).is_err());
    let mut bad = filter();
    bad.secretaries = vec!["101".to_string(), "101".to_string()];
    assert!(validate_filter(&bad).is_err());
    for seconds in [0, 4, 121, u8::MAX] {
        let mut bad = filter();
        bad.ring_seconds = seconds;
        assert!(validate_filter(&bad).is_err(), "{seconds}");
    }
    let mut bad = filter();
    bad.pass_numbers = vec!["a,b".to_string()];
    assert!(validate_filter(&bad).is_err());
    let mut bad = filter();
    bad.no_answer = FilterExit::Destination(Destination::new(DestinationKind::Extension, "100"));
    assert!(validate_filter(&bad).is_err());
}

#[tokio::test]
async fn filter_crud_checks_references() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for number in ["100", "101", "102", "103"] {
        create_extension(&db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    // L'interno filtrato deve esistere, e così le segretarie e gli interni.
    let mut orphan = filter();
    orphan.extension = "999".to_string();
    assert!(matches!(
        create_filter(&db, &orphan).await,
        Err(TelephonyError::NotFound(_))
    ));
    let mut missing = filter();
    missing.secretaries.push("998".to_string());
    assert!(matches!(
        create_filter(&db, &missing).await,
        Err(TelephonyError::NotFound(_))
    ));
    let mut missing = filter();
    missing.pass_extensions.push("997".to_string());
    assert!(matches!(
        create_filter(&db, &missing).await,
        Err(TelephonyError::NotFound(_))
    ));

    let created = create_filter(&db, &filter()).await.unwrap();
    assert_eq!(
        find_filter(&db, "100").await.unwrap(),
        Some(created.clone())
    );
    assert_eq!(list_filters(&db).await.unwrap(), vec![created.clone()]);
    // Uno solo per interno.
    assert!(matches!(
        create_filter(&db, &filter()).await,
        Err(TelephonyError::AlreadyExists)
    ));

    // La copia dello stato attivo si aggiorna da sola e l'aggiornamento la
    // conserva.
    assert!(set_filter_active_copy(&db, "100", true).await.unwrap());
    assert!(!set_filter_active_copy(&db, "555", true).await.unwrap());
    let mut changed = filter();
    changed.strategy = FilterStrategy::Ordered;
    assert!(update_filter(&db, &changed).await.unwrap());
    let stored = find_filter(&db, "100").await.unwrap().unwrap();
    assert_eq!(stored.strategy, FilterStrategy::Ordered);
    assert!(stored.active_copy);
    let mut ghost = filter();
    ghost.extension = "103".to_string();
    ghost.secretaries = vec!["101".to_string()];
    assert!(!update_filter(&db, &ghost).await.unwrap());

    // Una segretaria cancellata non blocca; l'interno filtrato porta via il
    // suo filtro.
    assert!(delete_extension(&db, "101").await.unwrap());
    assert!(delete_extension(&db, "100").await.unwrap());
    assert_eq!(find_filter(&db, "100").await.unwrap(), None);
    assert!(!delete_filter(&db, "100").await.unwrap());
}

#[tokio::test]
async fn no_answer_destination_is_a_blocking_reference() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for number in ["100", "101"] {
        create_extension(&db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    let group = RingGroup::new(
        "vendite",
        vec![RingMember::Extension("101".to_string())],
        Destination::new(DestinationKind::Hangup, ""),
    );
    create_ring_group(&db, &group).await.unwrap();

    let mut with_exit = filter();
    with_exit.pass_extensions.clear();
    with_exit.secretaries = vec!["101".to_string()];
    with_exit.no_answer =
        FilterExit::Destination(Destination::new(DestinationKind::RingGroup, "vendite"));
    create_filter(&db, &with_exit).await.unwrap();
    match delete_ring_group(&db, "vendite").await {
        Err(TelephonyError::InUse(users)) => {
            assert_eq!(users, vec!["secretary_filter 100".to_string()]);
        }
        other => panic!("atteso InUse, trovato {other:?}"),
    }
    // Una destinazione inesistente è rifiutata.
    let mut bad = with_exit.clone();
    bad.no_answer = FilterExit::Destination(Destination::new(DestinationKind::Queue, "nessuna"));
    assert!(matches!(
        update_filter(&db, &bad).await,
        Err(TelephonyError::NotFound(_))
    ));
}

#[tokio::test]
async fn external_exit_uses_the_extension_class() {
    let mongo = common::start().await;
    let db = tenant(&mongo).await;
    for number in ["100", "101"] {
        create_extension(&db, number, "Interno", "acme")
            .await
            .unwrap();
    }
    let mut external = filter();
    external.pass_extensions.clear();
    external.secretaries = vec!["101".to_string()];
    external.no_answer =
        FilterExit::Destination(Destination::new(DestinationKind::External, "0612345678"));
    // Senza classe sull'interno vale tutte le rotte, come il follow-me.
    create_filter(&db, &external).await.unwrap();
    // Una classe che l'interno cita ma che non esiste è rifiutata.
    create_class_of_service(&db, "ufficio", None, &[])
        .await
        .unwrap();
    yggdrasil_telephony::extension::set_extension_options(
        &db,
        "100",
        Some("ufficio"),
        1,
        None,
        false,
    )
    .await
    .unwrap();
    assert!(update_filter(&db, &external).await.unwrap());
}
