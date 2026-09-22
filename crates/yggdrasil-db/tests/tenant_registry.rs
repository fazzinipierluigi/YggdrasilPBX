mod common;

use mongodb::bson::DateTime;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, get_tenant, list_active_tenants};

#[tokio::test]
async fn get_tenant_returns_none_when_absent() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("assente").unwrap();

    let result = get_tenant(&mongo.ctx, &slug).await.unwrap();

    assert!(result.is_none());
}

#[tokio::test]
async fn get_tenant_returns_document_when_present() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.as_str().to_string(),
            display_name: "Acme Corp".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();

    let result = get_tenant(&mongo.ctx, &slug).await.unwrap().unwrap();

    assert_eq!(result.display_name, "Acme Corp");
    assert_eq!(result.status, TenantStatus::Active);
}

#[tokio::test]
async fn list_active_tenants_excludes_non_active() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");

    coll.insert_one(TenantDocument {
        slug: "attivo".to_string(),
        display_name: "Attivo".to_string(),
        status: TenantStatus::Active,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
    coll.insert_one(TenantDocument {
        slug: "sospeso".to_string(),
        display_name: "Sospeso".to_string(),
        status: TenantStatus::Suspended,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();

    let active = list_active_tenants(&mongo.ctx).await.unwrap();

    assert_eq!(active.len(), 1);
    assert_eq!(active[0].slug, "attivo");
}
