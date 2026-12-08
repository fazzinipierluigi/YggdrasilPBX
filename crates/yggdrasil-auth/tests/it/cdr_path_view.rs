use crate::common;

use mongodb::bson::{Bson, DateTime, Document, doc};
use yggdrasil_auth::user::{USER_MIGRATIONS, USERS_COLLECTION, create_user, find_user_by_username};
use yggdrasil_auth::{PathView, cdr_path_view, clear_cdr_path_view, set_cdr_path_view};
use yggdrasil_db::apply_pending;

/// Documento utente com'era prima della scelta facoltativa, con
/// `cdr_path_view` impostato a `view` (o assente).
fn old_user(id: &str, username: &str, view: Option<Bson>) -> Document {
    let mut document = doc! {
        "_id": id,
        "display_name": "Luigi Verdi",
        "username": username,
        "password_hash": "hash",
        "created_at": DateTime::now(),
    };
    if let Some(view) = view {
        document.insert("cdr_path_view", view);
    }
    document
}

/// Campo assente o `null`: nessuna scelta, l'utente segue il default del
/// tenant. Un valore già salvato (utenti esistenti) resta la loro scelta.
#[tokio::test]
async fn user_without_choice_follows_tenant() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();
    let users = db.collection::<Document>(USERS_COLLECTION);
    users
        .insert_many([
            old_user("senza-campo", "lverdi", None),
            old_user("campo-nullo", "abianchi", Some(Bson::Null)),
            old_user("tabella", "gneri", Some(Bson::String("table".into()))),
            old_user("linea", "mgialli", Some(Bson::String("timeline".into()))),
        ])
        .await
        .unwrap();

    assert_eq!(cdr_path_view(&db, "senza-campo").await.unwrap(), None);
    assert_eq!(cdr_path_view(&db, "campo-nullo").await.unwrap(), None);
    assert_eq!(
        cdr_path_view(&db, "tabella").await.unwrap(),
        Some(PathView::Table)
    );
    assert_eq!(
        cdr_path_view(&db, "linea").await.unwrap(),
        Some(PathView::Timeline)
    );

    for (username, expected) in [
        ("lverdi", None),
        ("abianchi", None),
        ("gneri", Some(PathView::Table)),
        ("mgialli", Some(PathView::Timeline)),
    ] {
        let found = find_user_by_username(&db, username)
            .await
            .unwrap()
            .expect("il documento esistente deve essere deserializzabile");
        assert_eq!(found.cdr_path_view, expected, "{username}");
    }
}

#[tokio::test]
async fn new_user_has_no_choice_and_no_field() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    let created = create_user(&db, "Mario Rossi", "mrossi", None, "password123")
        .await
        .unwrap();
    assert_eq!(created.cdr_path_view, None);
    assert_eq!(cdr_path_view(&db, &created.user_id).await.unwrap(), None);
    let stored = db
        .collection::<Document>(USERS_COLLECTION)
        .find_one(doc! { "_id": &created.user_id })
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.contains_key("cdr_path_view"), "{stored}");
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
    let updated = set_cdr_path_view(&db, &created.user_id, PathView::Table)
        .await
        .unwrap();
    assert!(updated);

    let view = cdr_path_view(&db, &created.user_id).await.unwrap();
    assert_eq!(view, Some(PathView::Table));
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
    assert_eq!(view, Some(PathView::Timeline));
}

/// Togliere la scelta riporta l'utente al default del tenant: il campo
/// sparisce dal documento.
#[tokio::test]
async fn clear_choice() {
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

    let cleared = clear_cdr_path_view(&db, &created.user_id).await.unwrap();
    assert!(cleared);
    assert_eq!(cdr_path_view(&db, &created.user_id).await.unwrap(), None);
    let stored = db
        .collection::<Document>(USERS_COLLECTION)
        .find_one(doc! { "_id": &created.user_id })
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.contains_key("cdr_path_view"), "{stored}");

    // Senza scelta, togliere di nuovo non è un errore.
    assert!(clear_cdr_path_view(&db, &created.user_id).await.unwrap());
    assert!(!clear_cdr_path_view(&db, "non-esiste").await.unwrap());
}

#[tokio::test]
async fn unknown_user_has_no_choice() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    let view = cdr_path_view(&db, "non-esiste").await.unwrap();
    assert_eq!(view, None);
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
