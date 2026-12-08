use crate::common;

use yggdrasil_auth::platform_admin::{
    PLATFORM_ADMIN_MIGRATIONS, create_platform_admin, find_platform_admin_by_username,
};
use yggdrasil_db::apply_pending;

#[tokio::test]
async fn create_platform_admin_then_find_by_username_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    apply_pending(&db, &PLATFORM_ADMIN_MIGRATIONS)
        .await
        .unwrap();

    let created = create_platform_admin(&db, "Ops Root", "root", None, "password123")
        .await
        .unwrap();

    let found = find_platform_admin_by_username(&db, "root")
        .await
        .unwrap()
        .expect("il platform admin appena creato deve essere trovabile");

    assert_eq!(found.admin_id, created.admin_id);
    assert_ne!(found.password_hash, "password123");
}

#[tokio::test]
async fn create_platform_admin_with_duplicate_username_fails() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    apply_pending(&db, &PLATFORM_ADMIN_MIGRATIONS)
        .await
        .unwrap();

    create_platform_admin(&db, "Ops Root", "root", None, "password123")
        .await
        .unwrap();
    let second = create_platform_admin(&db, "Altro Root", "root", None, "password456").await;

    assert!(matches!(
        second,
        Err(yggdrasil_auth::AuthError::UsernameTaken)
    ));
}
