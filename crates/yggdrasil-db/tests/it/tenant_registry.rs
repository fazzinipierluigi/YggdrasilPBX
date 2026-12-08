use crate::common;

use mongodb::bson::DateTime;
use std::time::{Duration, SystemTime};
use yggdrasil_db::{
    TenantDocument, TenantSlug, TenantStatus, default_tenant, get_tenant, list_active_tenants,
    list_tenant_slugs,
};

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

#[tokio::test]
async fn default_tenant_returns_none_when_no_active_tenant_exists() {
    let mongo = common::start().await;

    let result = default_tenant(&mongo.ctx).await.unwrap();

    assert!(result.is_none());
}

#[tokio::test]
async fn default_tenant_returns_the_oldest_active_tenant() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    let older = DateTime::from_system_time(SystemTime::now() - Duration::from_secs(120));
    let newer = DateTime::from_system_time(SystemTime::now());

    coll.insert_one(TenantDocument {
        slug: "newer-tenant".to_string(),
        display_name: "Newer Tenant".to_string(),
        status: TenantStatus::Active,
        created_at: newer,
    })
    .await
    .unwrap();
    coll.insert_one(TenantDocument {
        slug: "older-tenant".to_string(),
        display_name: "Older Tenant".to_string(),
        status: TenantStatus::Active,
        created_at: older,
    })
    .await
    .unwrap();

    let result = default_tenant(&mongo.ctx).await.unwrap().unwrap();

    assert_eq!(result.slug, "older-tenant");
}

#[tokio::test]
async fn default_tenant_ignores_non_active_tenants() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");

    coll.insert_one(TenantDocument {
        slug: "suspended-tenant".to_string(),
        display_name: "Suspended Tenant".to_string(),
        status: TenantStatus::Suspended,
        created_at: DateTime::from_system_time(SystemTime::now() - Duration::from_secs(120)),
    })
    .await
    .unwrap();
    coll.insert_one(TenantDocument {
        slug: "active-tenant".to_string(),
        display_name: "Active Tenant".to_string(),
        status: TenantStatus::Active,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();

    let result = default_tenant(&mongo.ctx).await.unwrap().unwrap();

    assert_eq!(result.slug, "active-tenant");
}

#[tokio::test]
async fn list_tenant_slugs_includes_every_status_in_order() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    for (slug, status) in [
        ("sospeso", TenantStatus::Suspended),
        ("attivo", TenantStatus::Active),
        ("nuovo", TenantStatus::Provisioning),
    ] {
        coll.insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    }

    let slugs = list_tenant_slugs(&mongo.ctx).await.unwrap();

    assert_eq!(slugs, vec!["attivo", "nuovo", "sospeso"]);
}
