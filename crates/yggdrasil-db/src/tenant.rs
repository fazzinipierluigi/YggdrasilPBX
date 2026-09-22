use crate::{
    context::MongoContext,
    error::DbError,
    migration::{MigrationSet, apply_pending},
    slug::TenantSlug,
};
use futures::stream::TryStreamExt;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TenantStatus {
    Provisioning,
    Active,
    Suspended,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantDocument {
    #[serde(rename = "_id")]
    pub slug: String,
    pub display_name: String,
    pub status: TenantStatus,
    pub created_at: DateTime,
}

pub async fn get_tenant(
    ctx: &MongoContext,
    slug: &TenantSlug,
) -> Result<Option<TenantDocument>, DbError> {
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    Ok(coll.find_one(doc! { "_id": slug.as_str() }).await?)
}

pub async fn list_active_tenants(ctx: &MongoContext) -> Result<Vec<TenantDocument>, DbError> {
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    let mut cursor = coll.find(doc! { "status": "active" }).await?;
    let mut result = Vec::new();
    while let Some(doc) = cursor.try_next().await? {
        result.push(doc);
    }
    Ok(result)
}

pub async fn provision_tenant(
    ctx: &MongoContext,
    slug: TenantSlug,
    display_name: &str,
    control_migrations: &MigrationSet,
    tenant_migrations: &MigrationSet,
) -> Result<(), DbError> {
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    let existing = coll.find_one(doc! { "_id": slug.as_str() }).await?;

    match existing {
        Some(doc) if doc.status == TenantStatus::Active => return Ok(()),
        Some(_) => {
            // status Provisioning da una run precedente interrotta: si riprende sotto.
        }
        None => {
            let new_doc = TenantDocument {
                slug: slug.as_str().to_string(),
                display_name: display_name.to_string(),
                status: TenantStatus::Provisioning,
                created_at: DateTime::now(),
            };
            coll.insert_one(new_doc).await?;
        }
    }

    apply_pending(&ctx.control(), control_migrations).await?;
    apply_pending(&ctx.tenant(&slug), tenant_migrations).await?;

    coll.update_one(
        doc! { "_id": slug.as_str() },
        doc! { "$set": { "status": "active" } },
    )
    .await?;

    Ok(())
}
