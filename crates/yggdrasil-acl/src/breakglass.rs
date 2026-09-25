use crate::error::AclError;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{MongoContext, TenantSlug};

#[derive(Debug, Clone)]
pub enum BreakglassScope {
    Tenant(TenantSlug),
    Global,
}

#[derive(Debug, Clone)]
pub struct BreakglassGrant {
    pub activated_by: String,
    pub elevated_user: String,
    pub scope: BreakglassScope,
    pub reason: String,
    pub expires_at: DateTime,
}

#[derive(Debug, Serialize, Deserialize)]
struct BreakglassRecord {
    activated_by: String,
    elevated_user: String,
    tenant_scope: Option<String>,
    reason: String,
    expires_at: DateTime,
}

pub fn authorize_activation(
    scope: &BreakglassScope,
    config_allows_global: bool,
) -> Result<(), AclError> {
    match scope {
        BreakglassScope::Global if !config_allows_global => Err(AclError::BreakglassNotAuthorized),
        _ => Ok(()),
    }
}

pub async fn activate_breakglass(
    ctx: &MongoContext,
    grant: BreakglassGrant,
    config_allows_global: bool,
) -> Result<(), AclError> {
    authorize_activation(&grant.scope, config_allows_global)?;

    let record = BreakglassRecord {
        activated_by: grant.activated_by,
        elevated_user: grant.elevated_user,
        tenant_scope: match &grant.scope {
            BreakglassScope::Tenant(slug) => Some(slug.as_str().to_string()),
            BreakglassScope::Global => None,
        },
        reason: grant.reason,
        expires_at: grant.expires_at,
    };

    ctx.control()
        .collection::<BreakglassRecord>("breakglass_grants")
        .insert_one(record)
        .await
        .map_err(yggdrasil_db::DbError::from)?;

    Ok(())
}

pub async fn is_elevated(
    ctx: &MongoContext,
    user_id: &str,
    tenant: &TenantSlug,
) -> Result<bool, AclError> {
    let now = DateTime::now();
    let coll = ctx
        .control()
        .collection::<BreakglassRecord>("breakglass_grants");

    let filter = doc! {
        "elevated_user": user_id,
        "expires_at": { "$gt": now },
        "$or": [
            { "tenant_scope": tenant.as_str() },
            { "tenant_scope": null },
        ],
    };

    Ok(coll
        .find_one(filter)
        .await
        .map_err(yggdrasil_db::DbError::from)?
        .is_some())
}
