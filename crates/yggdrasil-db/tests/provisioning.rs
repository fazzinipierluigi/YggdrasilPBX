mod common;

use mongodb::bson::doc;
use yggdrasil_db::{
    MigrationSet, TenantDocument, TenantSlug, TenantStatus, get_tenant, provision_tenant,
};

const EMPTY_SET: MigrationSet = MigrationSet(&[]);

#[tokio::test]
async fn fresh_tenant_ends_up_active() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    provision_tenant(
        &mongo.ctx,
        slug.clone(),
        "Acme Corp",
        &EMPTY_SET,
        &EMPTY_SET,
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

    provision_tenant(&mongo.ctx, slug.clone(), "Beta", &EMPTY_SET, &EMPTY_SET)
        .await
        .unwrap();
    provision_tenant(&mongo.ctx, slug.clone(), "Beta", &EMPTY_SET, &EMPTY_SET)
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

    provision_tenant(&mongo.ctx, slug.clone(), "Gamma", &EMPTY_SET, &EMPTY_SET)
        .await
        .unwrap();

    let doc = get_tenant(&mongo.ctx, &slug).await.unwrap().unwrap();
    assert_eq!(doc.status, TenantStatus::Active);
}
