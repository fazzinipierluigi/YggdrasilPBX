mod common;

use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::queue::{
    QueueStrategy, create_queue, delete_queue, find_queue, list_queues, update_queue,
};

#[tokio::test]
async fn create_then_find_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_queue(
        &db,
        "600",
        "Supporto",
        QueueStrategy::RingAll,
        vec!["100".to_string(), "101".to_string()],
    )
    .await
    .unwrap();

    let found = find_queue(&db, "600")
        .await
        .unwrap()
        .expect("deve esistere");
    assert_eq!(found.display_name, "Supporto");
    assert!(matches!(found.strategy, QueueStrategy::RingAll));
    assert_eq!(found.members, vec!["100".to_string(), "101".to_string()]);
}

#[tokio::test]
async fn create_with_duplicate_number_fails() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_queue(&db, "600", "Uno", QueueStrategy::RingAll, vec![])
        .await
        .unwrap();
    let second = create_queue(&db, "600", "Due", QueueStrategy::Random, vec![]).await;

    assert!(matches!(
        second,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists)
    ));
}

#[tokio::test]
async fn list_returns_all_queues_in_tenant() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_queue(&db, "600", "Uno", QueueStrategy::RingAll, vec![])
        .await
        .unwrap();
    create_queue(&db, "601", "Due", QueueStrategy::LeastRecent, vec![])
        .await
        .unwrap();

    assert_eq!(list_queues(&db).await.unwrap().len(), 2);
}

#[tokio::test]
async fn update_replaces_mutable_fields_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_queue(
        &db,
        "600",
        "Vecchio",
        QueueStrategy::RingAll,
        vec!["100".to_string()],
    )
    .await
    .unwrap();
    let updated = update_queue(
        &db,
        "600",
        "Nuovo",
        QueueStrategy::Random,
        vec!["101".to_string(), "102".to_string()],
    )
    .await
    .unwrap();

    assert!(updated);
    let found = find_queue(&db, "600").await.unwrap().unwrap();
    assert_eq!(found.display_name, "Nuovo");
    assert!(matches!(found.strategy, QueueStrategy::Random));
    assert_eq!(found.members, vec!["101".to_string(), "102".to_string()]);
}

#[tokio::test]
async fn update_unknown_number_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let updated = update_queue(&db, "999", "X", QueueStrategy::RingAll, vec![])
        .await
        .unwrap();

    assert!(!updated);
}

#[tokio::test]
async fn delete_removes_queue_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_queue(&db, "600", "Uno", QueueStrategy::RingAll, vec![])
        .await
        .unwrap();
    assert!(delete_queue(&db, "600").await.unwrap());
    assert!(find_queue(&db, "600").await.unwrap().is_none());
}

#[tokio::test]
async fn delete_unknown_number_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    assert!(!delete_queue(&db, "999").await.unwrap());
}

#[tokio::test]
async fn create_fails_when_number_is_used_by_an_extension() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::extension::create_extension(&db, "600", "Interno", "acme")
        .await
        .unwrap();

    let result = create_queue(&db, "600", "Supporto", QueueStrategy::RingAll, vec![]).await;

    assert!(matches!(
        result,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists)
    ));
    assert!(find_queue(&db, "600").await.unwrap().is_none());
}
