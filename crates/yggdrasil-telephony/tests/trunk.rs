mod common;

use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::trunk::{
    create_trunk, delete_trunk, find_trunk, list_trunks, update_trunk,
};

#[tokio::test]
async fn create_then_find_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(
        &db,
        "provider1",
        "Provider Uno",
        "sip.provider.test",
        5060,
        "user1",
        "secret1",
    )
    .await
    .unwrap();

    let found = find_trunk(&db, "provider1")
        .await
        .unwrap()
        .expect("deve esistere");
    assert_eq!(found.host, "sip.provider.test");
    assert_eq!(found.port, 5060);
    assert_eq!(found.username, "user1");
    assert_eq!(found.password, "secret1");
}

#[tokio::test]
async fn create_with_duplicate_name_fails() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Uno", "host", 5060, "u", "p")
        .await
        .unwrap();
    let second = create_trunk(&db, "provider1", "Due", "host2", 5060, "u2", "p2").await;

    assert!(matches!(
        second,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists)
    ));
}

#[tokio::test]
async fn list_returns_all_trunks_in_tenant() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Uno", "host1", 5060, "u1", "p1")
        .await
        .unwrap();
    create_trunk(&db, "provider2", "Due", "host2", 5060, "u2", "p2")
        .await
        .unwrap();

    assert_eq!(list_trunks(&db).await.unwrap().len(), 2);
}

#[tokio::test]
async fn update_replaces_mutable_fields_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Vecchio", "host-vecchio", 5060, "u", "p")
        .await
        .unwrap();
    let updated = update_trunk(&db, "provider1", "Nuovo", "host-nuovo", 5061, "u2", "p2")
        .await
        .unwrap();

    assert!(updated);
    let found = find_trunk(&db, "provider1").await.unwrap().unwrap();
    assert_eq!(found.display_name, "Nuovo");
    assert_eq!(found.host, "host-nuovo");
    assert_eq!(found.port, 5061);
    assert_eq!(found.username, "u2");
    assert_eq!(found.password, "p2");
}

#[tokio::test]
async fn update_unknown_name_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let updated = update_trunk(&db, "assente", "X", "h", 5060, "u", "p")
        .await
        .unwrap();

    assert!(!updated);
}

#[tokio::test]
async fn delete_removes_trunk_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Uno", "host", 5060, "u", "p")
        .await
        .unwrap();
    assert!(delete_trunk(&db, "provider1").await.unwrap());
    assert!(find_trunk(&db, "provider1").await.unwrap().is_none());
}

#[tokio::test]
async fn delete_unknown_name_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    assert!(!delete_trunk(&db, "assente").await.unwrap());
}

#[tokio::test]
async fn create_with_injected_host_fails_and_writes_nothing() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let malicious_host = "host.test;type=endpoint";
    let result = create_trunk(&db, "provider1", "Uno", malicious_host, 5060, "u", "p").await;

    assert!(matches!(
        result,
        Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
    ));
    assert!(find_trunk(&db, "provider1").await.unwrap().is_none());
    assert!(list_trunks(&db).await.unwrap().is_empty());
}
