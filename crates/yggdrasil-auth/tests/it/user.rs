use crate::common;

use yggdrasil_auth::user::{USER_MIGRATIONS, create_user, find_user_by_username};
use yggdrasil_db::apply_pending;

#[tokio::test]
async fn create_user_then_find_by_username_roundtrips() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    let created = create_user(
        &db,
        "Mario Rossi",
        "mrossi",
        Some("mario@acme.test"),
        "password123",
    )
    .await
    .unwrap();

    let found = find_user_by_username(&db, "mrossi")
        .await
        .unwrap()
        .expect("l'utente appena creato deve essere trovabile");

    assert_eq!(found.user_id, created.user_id);
    assert_eq!(found.display_name, "Mario Rossi");
    assert_eq!(found.email.as_deref(), Some("mario@acme.test"));
    assert_ne!(found.password_hash, "password123");
}

#[tokio::test]
async fn create_user_with_duplicate_username_fails() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    create_user(&db, "Mario Rossi", "mrossi", None, "password123")
        .await
        .unwrap();
    let second = create_user(&db, "Altro Mario", "mrossi", None, "password456").await;

    assert!(matches!(
        second,
        Err(yggdrasil_auth::AuthError::UsernameTaken)
    ));
}

#[tokio::test]
async fn find_user_by_unknown_username_returns_none() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    let found = find_user_by_username(&db, "nonexistent").await.unwrap();

    assert!(found.is_none());
}
