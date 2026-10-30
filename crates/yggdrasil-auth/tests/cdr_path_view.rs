mod common;

use mongodb::bson::{DateTime, Document, doc};
use yggdrasil_auth::user::{USER_MIGRATIONS, USERS_COLLECTION, create_user, find_user_by_username};
use yggdrasil_auth::{PathView, cdr_path_view, set_cdr_path_view};
use yggdrasil_db::apply_pending;

#[tokio::test]
async fn existing_user_without_field_reads_timeline() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    // Utente "vecchio": documento senza il campo `cdr_path_view`.
    db.collection::<Document>(USERS_COLLECTION)
        .insert_one(doc! {
            "_id": "utente-vecchio",
            "display_name": "Luigi Verdi",
            "username": "lverdi",
            "password_hash": "hash",
            "created_at": DateTime::now(),
        })
        .await
        .unwrap();

    let view = cdr_path_view(&db, "utente-vecchio").await.unwrap();
    assert_eq!(view, PathView::Timeline);

    let found = find_user_by_username(&db, "lverdi")
        .await
        .unwrap()
        .expect("l'utente senza campo deve essere deserializzabile");
    assert_eq!(found.user_id, "utente-vecchio");
    assert_eq!(found.cdr_path_view, PathView::Timeline);
}

#[tokio::test]
async fn set_then_read_table() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    let created = create_user(&db, "Mario Rossi", "mrossi", None, "password123")
        .await
        .unwrap();
    assert_eq!(created.cdr_path_view, PathView::Timeline);

    let updated = set_cdr_path_view(&db, &created.user_id, PathView::Table)
        .await
        .unwrap();
    assert!(updated);

    let view = cdr_path_view(&db, &created.user_id).await.unwrap();
    assert_eq!(view, PathView::Table);
}

#[tokio::test]
async fn set_back_to_timeline() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    let created = create_user(&db, "Mario Rossi", "mrossi", None, "password123")
        .await
        .unwrap();
    set_cdr_path_view(&db, &created.user_id, PathView::Table)
        .await
        .unwrap();

    let updated = set_cdr_path_view(&db, &created.user_id, PathView::Timeline)
        .await
        .unwrap();
    assert!(updated);

    let view = cdr_path_view(&db, &created.user_id).await.unwrap();
    assert_eq!(view, PathView::Timeline);
}

#[tokio::test]
async fn unknown_user_reads_timeline() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    let view = cdr_path_view(&db, "non-esiste").await.unwrap();
    assert_eq!(view, PathView::Timeline);
}

#[tokio::test]
async fn unknown_user_is_false() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    let updated = set_cdr_path_view(&db, "non-esiste", PathView::Table)
        .await
        .unwrap();
    assert!(!updated);
}
