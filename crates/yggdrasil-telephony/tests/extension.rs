mod common;

use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::extension::{
    create_extension, delete_extension, find_extension, list_extensions, update_extension,
};

#[tokio::test]
async fn create_then_find_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let created = create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();

    let found = find_extension(&db, "100")
        .await
        .unwrap()
        .expect("deve esistere");
    assert_eq!(found.number, "100");
    assert_eq!(found.display_name, "Reception");
    assert_eq!(found.sip_username, "acme-100");
    assert_eq!(found.sip_password, created.sip_password);
    assert!(!found.sip_password.is_empty());
}

#[tokio::test]
async fn create_with_duplicate_number_fails() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Reception", "acme")
        .await
        .unwrap();
    let second = create_extension(&db, "100", "Altro", "acme").await;

    assert!(matches!(
        second,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists)
    ));
}

#[tokio::test]
async fn list_returns_all_extensions_in_tenant() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    create_extension(&db, "101", "Due", "acme").await.unwrap();

    let all = list_extensions(&db).await.unwrap();
    assert_eq!(all.len(), 2);
}

#[tokio::test]
async fn update_changes_display_name_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Vecchio", "acme")
        .await
        .unwrap();
    let updated = update_extension(&db, "100", "Nuovo").await.unwrap();

    assert!(updated);
    let found = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(found.display_name, "Nuovo");
}

#[tokio::test]
async fn update_unknown_number_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let updated = update_extension(&db, "999", "Nuovo").await.unwrap();

    assert!(!updated);
}

#[tokio::test]
async fn delete_removes_extension_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Uno", "acme").await.unwrap();
    let deleted = delete_extension(&db, "100").await.unwrap();

    assert!(deleted);
    assert!(find_extension(&db, "100").await.unwrap().is_none());
}

#[tokio::test]
async fn delete_unknown_number_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let deleted = delete_extension(&db, "999").await.unwrap();

    assert!(!deleted);
}

#[tokio::test]
async fn create_with_injected_newline_in_number_fails_and_writes_nothing() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let malicious_number = "100\n[iniettata]";
    let result = create_extension(&db, malicious_number, "Reception", "acme").await;

    assert!(matches!(
        result,
        Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
    ));
    assert!(
        find_extension(&db, malicious_number)
            .await
            .unwrap()
            .is_none()
    );
    assert!(list_extensions(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn create_fails_when_number_is_used_by_a_queue() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::queue::create_queue(
        &db,
        "600",
        "Supporto",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        vec![],
    )
    .await
    .unwrap();

    let result = create_extension(&db, "600", "Interno", "acme").await;

    assert!(matches!(
        result,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists)
    ));
    assert!(find_extension(&db, "600").await.unwrap().is_none());
}
