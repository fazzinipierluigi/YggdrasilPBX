use crate::common;

use futures::future::BoxFuture;
use mongodb::{Database, bson::doc};
use std::sync::atomic::{AtomicUsize, Ordering};
use yggdrasil_db::{
    DbError, MigrationSet, MigrationStep, TenantDocument, TenantSlug, TenantStatus, get_tenant,
    provision_tenant,
};

const EMPTY_SET: MigrationSet = MigrationSet {
    owner: "test-empty",
    steps: &[],
};

#[tokio::test]
async fn fresh_tenant_ends_up_active() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    provision_tenant(
        &mongo.ctx,
        slug.clone(),
        "Acme Corp",
        &EMPTY_SET,
        &[&EMPTY_SET],
    )
    .await
    .unwrap();

    let doc = get_tenant(&mongo.ctx, &slug).await.unwrap().unwrap();
    assert_eq!(doc.status, TenantStatus::Active);
    assert_eq!(doc.display_name, "Acme Corp");
}

#[tokio::test]
async fn calling_twice_is_a_noop_on_second_call() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("beta").unwrap();

    provision_tenant(&mongo.ctx, slug.clone(), "Beta", &EMPTY_SET, &[&EMPTY_SET])
        .await
        .unwrap();
    provision_tenant(&mongo.ctx, slug.clone(), "Beta", &EMPTY_SET, &[&EMPTY_SET])
        .await
        .unwrap();

    let count = mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .count_documents(doc! { "_id": slug.as_str() })
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn resumes_from_interrupted_provisioning() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("gamma").unwrap();

    // Simula un provisioning precedente interrotto subito dopo l'insert iniziale:
    // il documento esiste già con status Provisioning.
    mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.as_str().to_string(),
            display_name: "Gamma".to_string(),
            status: TenantStatus::Provisioning,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();

    provision_tenant(&mongo.ctx, slug.clone(), "Gamma", &EMPTY_SET, &[&EMPTY_SET])
        .await
        .unwrap();

    let doc = get_tenant(&mongo.ctx, &slug).await.unwrap().unwrap();
    assert_eq!(doc.status, TenantStatus::Active);
}

#[tokio::test]
async fn suspended_tenant_is_not_reactivated() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("delta").unwrap();

    mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.as_str().to_string(),
            display_name: "Delta".to_string(),
            status: TenantStatus::Suspended,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();

    let result =
        provision_tenant(&mongo.ctx, slug.clone(), "Delta", &EMPTY_SET, &[&EMPTY_SET]).await;

    assert!(matches!(result, Err(DbError::TenantNotActive(s)) if s == slug.as_str()));

    let doc = get_tenant(&mongo.ctx, &slug).await.unwrap().unwrap();
    assert_eq!(doc.status, TenantStatus::Suspended);
}

static CONCURRENT_UP_CALLS: AtomicUsize = AtomicUsize::new(0);

fn counting_up(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        CONCURRENT_UP_CALLS.fetch_add(1, Ordering::SeqCst);
        // Una scrittura reale: cede il controllo al runtime, così senza
        // serializzazione l'altra chiamata entra qui prima che questa
        // registri la versione come applicata.
        db.collection::<mongodb::bson::Document>("concurrent_probe")
            .insert_one(doc! { "probe": true })
            .await?;
        Ok(())
    })
}

fn counting_down(_db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async { Ok(()) })
}

const COUNTING_SET: MigrationSet = MigrationSet {
    owner: "test-concurrent",
    steps: &[MigrationStep {
        version: 1,
        description: "conta le esecuzioni",
        up: counting_up,
        down: counting_down,
    }],
};

/// Due provisioning concorrenti dello stesso tenant nuovo devono comportarsi
/// come due chiamate in sequenza: la prima crea e migra, la seconda trova il
/// tenant `Active` e non fa nulla.
#[tokio::test]
async fn concurrent_provisioning_of_same_tenant_runs_migrations_once() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("delta").unwrap();

    let (first, second) = tokio::join!(
        provision_tenant(
            &mongo.ctx,
            slug.clone(),
            "Delta",
            &EMPTY_SET,
            &[&COUNTING_SET]
        ),
        provision_tenant(
            &mongo.ctx,
            slug.clone(),
            "Delta",
            &EMPTY_SET,
            &[&COUNTING_SET]
        ),
    );

    assert!(first.is_ok(), "prima chiamata: {first:?}");
    assert!(second.is_ok(), "seconda chiamata: {second:?}");
    let doc = get_tenant(&mongo.ctx, &slug).await.unwrap().unwrap();
    assert_eq!(doc.status, TenantStatus::Active);
    assert_eq!(
        CONCURRENT_UP_CALLS.load(Ordering::SeqCst),
        1,
        "la migrazione del tenant deve essere eseguita una sola volta"
    );
}
