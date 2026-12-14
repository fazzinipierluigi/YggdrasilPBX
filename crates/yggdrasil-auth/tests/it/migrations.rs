use crate::common;

use futures::TryStreamExt;
use mongodb::bson::Document;
use yggdrasil_auth::personal_token::{
    PERSONAL_TOKEN_TENANT_INDEX, PERSONAL_TOKEN_USER_INDEX, PERSONAL_TOKENS_COLLECTION,
};
use yggdrasil_auth::user::USER_MIGRATIONS;
use yggdrasil_auth::webhook::{
    DELIVERY_PENDING_INDEX, DELIVERY_REGISTRY_INDEX, DELIVERY_TTL_INDEX, DELIVERY_TTL_SECONDS,
    DELIVERY_WEBHOOK_STATUS_INDEX, WEBHOOK_APP_INDEX, WEBHOOK_DELIVERIES_COLLECTION,
    WEBHOOKS_COLLECTION,
};
use yggdrasil_db::apply_pending;

async fn indexes(db: &mongodb::Database, collection: &str) -> Vec<mongodb::IndexModel> {
    db.collection::<Document>(collection)
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

fn names(models: &[mongodb::IndexModel]) -> Vec<String> {
    models
        .iter()
        .filter_map(|m| m.options.as_ref().and_then(|o| o.name.clone()))
        .collect()
}

/// La migrazione 5 crea i quattro indici dei webhook (il TTL a 7 giorni), si
/// può rilanciare e la `down` li toglie.
#[tokio::test]
async fn webhook_indexes_are_created_and_dropped() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();
    let step = USER_MIGRATIONS
        .steps
        .iter()
        .find(|step| step.version == 5)
        .unwrap();
    // Idempotente.
    (step.up)(&db).await.unwrap();

    let webhooks = indexes(&db, WEBHOOKS_COLLECTION).await;
    assert!(names(&webhooks).contains(&WEBHOOK_APP_INDEX.to_string()));
    let deliveries = indexes(&db, WEBHOOK_DELIVERIES_COLLECTION).await;
    let found = names(&deliveries);
    for name in [
        DELIVERY_REGISTRY_INDEX,
        DELIVERY_PENDING_INDEX,
        DELIVERY_WEBHOOK_STATUS_INDEX,
        DELIVERY_TTL_INDEX,
    ] {
        assert!(found.contains(&name.to_string()), "{name} in {found:?}");
    }
    let ttl = deliveries
        .iter()
        .find(|m| m.options.as_ref().and_then(|o| o.name.as_deref()) == Some(DELIVERY_TTL_INDEX))
        .and_then(|m| m.options.as_ref().and_then(|o| o.expire_after))
        .map(|d| d.as_secs());
    assert_eq!(ttl, Some(DELIVERY_TTL_SECONDS.unsigned_abs()));

    (step.down)(&db).await.unwrap();
    assert!(
        !names(&indexes(&db, WEBHOOKS_COLLECTION).await).contains(&WEBHOOK_APP_INDEX.to_string())
    );
    let after = names(&indexes(&db, WEBHOOK_DELIVERIES_COLLECTION).await);
    assert!(
        !after.contains(&DELIVERY_TTL_INDEX.to_string()),
        "{after:?}"
    );
}

/// La migrazione 6 crea i due indici dei token personali, si può rilanciare
/// e la `down` li toglie.
#[tokio::test]
async fn personal_token_indexes_are_created_and_dropped() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();
    let step = USER_MIGRATIONS.steps.last().unwrap();
    assert_eq!(step.version, 6);
    // Idempotente.
    (step.up)(&db).await.unwrap();

    let found = names(&indexes(&db, PERSONAL_TOKENS_COLLECTION).await);
    for name in [PERSONAL_TOKEN_USER_INDEX, PERSONAL_TOKEN_TENANT_INDEX] {
        assert!(found.contains(&name.to_string()), "{name} in {found:?}");
    }

    (step.down)(&db).await.unwrap();
    let after = names(&indexes(&db, PERSONAL_TOKENS_COLLECTION).await);
    for name in [PERSONAL_TOKEN_USER_INDEX, PERSONAL_TOKEN_TENANT_INDEX] {
        assert!(!after.contains(&name.to_string()), "{name} in {after:?}");
    }
}
