mod common;

use futures::future::BoxFuture;
use mongodb::{Database, bson::doc};
use yggdrasil_db::{DbError, MigrationSet, MigrationStep, apply_pending, rollback_to};

// I campi `up`/`down` di MigrationStep sono `fn` puntatori senza cattura:
// per i test usiamo funzioni libere dedicate, una per versione, invece di closure.
async fn v1_up(db: &Database) -> Result<(), DbError> {
    db.collection::<mongodb::bson::Document>("markers")
        .insert_one(doc! { "version": 1 })
        .await?;
    Ok(())
}
fn v1_up_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(v1_up(db))
}
async fn v1_down(db: &Database) -> Result<(), DbError> {
    db.collection::<mongodb::bson::Document>("markers")
        .delete_one(doc! { "version": 1 })
        .await?;
    Ok(())
}
fn v1_down_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(v1_down(db))
}

async fn v2_up(db: &Database) -> Result<(), DbError> {
    db.collection::<mongodb::bson::Document>("markers")
        .insert_one(doc! { "version": 2 })
        .await?;
    Ok(())
}
fn v2_up_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(v2_up(db))
}
async fn v2_down(db: &Database) -> Result<(), DbError> {
    db.collection::<mongodb::bson::Document>("markers")
        .delete_one(doc! { "version": 2 })
        .await?;
    Ok(())
}
fn v2_down_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(v2_down(db))
}

async fn v3_up(db: &Database) -> Result<(), DbError> {
    db.collection::<mongodb::bson::Document>("markers")
        .insert_one(doc! { "version": 3 })
        .await?;
    Ok(())
}
fn v3_up_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(v3_up(db))
}
fn v3_down_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<mongodb::bson::Document>("markers")
            .delete_one(doc! { "version": 3 })
            .await?;
        Ok(())
    })
}

fn failing_up_fn(_db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move { Err(DbError::TenantNotFound("simulato".to_string())) })
}
fn noop_down_fn(_db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move { Ok(()) })
}

const TWO_STEPS: MigrationSet = MigrationSet(&[
    MigrationStep {
        version: 1,
        description: "crea marker v1",
        up: v1_up_fn,
        down: v1_down_fn,
    },
    MigrationStep {
        version: 2,
        description: "crea marker v2",
        up: v2_up_fn,
        down: v2_down_fn,
    },
]);

const THREE_STEPS: MigrationSet = MigrationSet(&[
    MigrationStep {
        version: 1,
        description: "crea marker v1",
        up: v1_up_fn,
        down: v1_down_fn,
    },
    MigrationStep {
        version: 2,
        description: "crea marker v2",
        up: v2_up_fn,
        down: v2_down_fn,
    },
    MigrationStep {
        version: 3,
        description: "crea marker v3",
        up: v3_up_fn,
        down: v3_down_fn,
    },
]);

const ONE_FAILING_STEP: MigrationSet = MigrationSet(&[MigrationStep {
    version: 1,
    description: "step che fallisce sempre",
    up: failing_up_fn,
    down: noop_down_fn,
}]);

#[tokio::test]
async fn applies_steps_in_order_and_records_versions() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());

    let applied = apply_pending(&db, &TWO_STEPS).await.unwrap();

    assert_eq!(applied, vec![1, 2]);
    let count = db
        .collection::<mongodb::bson::Document>("markers")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn second_call_is_idempotent_noop() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("beta").unwrap());

    apply_pending(&db, &TWO_STEPS).await.unwrap();
    let second = apply_pending(&db, &TWO_STEPS).await.unwrap();

    assert_eq!(second, Vec::<u32>::new());
}

#[tokio::test]
async fn resumes_only_missing_steps_when_set_grows() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("gamma").unwrap());

    apply_pending(&db, &TWO_STEPS).await.unwrap();
    let resumed = apply_pending(&db, &THREE_STEPS).await.unwrap();

    assert_eq!(resumed, vec![3]);
}

#[tokio::test]
async fn failing_step_is_not_recorded_as_applied() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("delta").unwrap());

    let result = apply_pending(&db, &ONE_FAILING_STEP).await;

    assert!(matches!(
        result,
        Err(DbError::MigrationFailed { version: 1, .. })
    ));
    let count = db
        .collection::<mongodb::bson::Document>("_schema_migrations")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn rollback_reverts_steps_above_target_and_removes_records() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("epsilon").unwrap());

    apply_pending(&db, &THREE_STEPS).await.unwrap();
    rollback_to(&db, &THREE_STEPS, 1).await.unwrap();

    let markers = db
        .collection::<mongodb::bson::Document>("markers")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(markers, 1); // solo v1 resta

    let migrations = db
        .collection::<mongodb::bson::Document>("_schema_migrations")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(migrations, 1); // solo il record v1 resta
}
