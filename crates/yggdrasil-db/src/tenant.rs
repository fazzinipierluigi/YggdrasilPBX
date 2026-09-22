use crate::{context::MongoContext, error::DbError, slug::TenantSlug};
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
