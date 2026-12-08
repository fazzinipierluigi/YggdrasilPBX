use crate::common;

use std::time::Duration;
use yggdrasil_auth::session::{create_session, delete_session, validate_session};

#[tokio::test]
async fn create_then_validate_returns_session_with_matching_subject() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();

    let created = create_session(&db, "sessions", "user-123", Duration::from_secs(3600))
        .await
        .unwrap();

    let validated = validate_session(&db, "sessions", &created.token)
        .await
        .unwrap()
        .expect("la sessione appena creata deve essere valida");

    assert_eq!(validated.subject_id, "user-123");
    assert_eq!(validated.token, created.token);
}

#[tokio::test]
async fn expired_session_is_not_returned() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();

    let created = create_session(&db, "sessions", "user-123", Duration::from_secs(0))
        .await
        .unwrap();
    // TTL zero: created_at == expires_at, e il tempo trascorso durante il
    // round-trip verso Mongo la rende già scaduta al momento della lettura.
    tokio::time::sleep(Duration::from_millis(50)).await;

    let validated = validate_session(&db, "sessions", &created.token)
        .await
        .unwrap();

    assert!(validated.is_none());
}

#[tokio::test]
async fn delete_session_makes_it_invalid() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();

    let created = create_session(&db, "sessions", "user-123", Duration::from_secs(3600))
        .await
        .unwrap();
    delete_session(&db, "sessions", &created.token)
        .await
        .unwrap();

    let validated = validate_session(&db, "sessions", &created.token)
        .await
        .unwrap();

    assert!(validated.is_none());
}

#[tokio::test]
async fn validate_unknown_token_returns_none() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();

    let validated = validate_session(&db, "sessions", "nonexistent-token")
        .await
        .unwrap();

    assert!(validated.is_none());
}
