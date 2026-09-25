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
    activated_at: DateTime,
    expires_at: DateTime,
}

/// Durata massima consentita per un'attivazione breakglass: mantiene la
/// promessa "a tempo limitato" della spec, impedendo a un chiamante di
/// creare un bypass RBAC permanente e invisibile passando un `expires_at`
/// arbitrariamente lontano nel futuro.
const MAX_BREAKGLASS_DURATION: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// Rifiuta un `expires_at` già scaduto o che supera la durata massima
/// consentita ([`MAX_BREAKGLASS_DURATION`]).
fn validate_expiry(expires_at: DateTime, now: DateTime) -> Result<(), AclError> {
    if expires_at <= now {
        return Err(AclError::BreakglassInvalidDuration { max_hours: 24 });
    }
    let requested = expires_at
        .to_system_time()
        .duration_since(now.to_system_time())
        .map_err(|_| AclError::BreakglassInvalidDuration { max_hours: 24 })?;
    if requested > MAX_BREAKGLASS_DURATION {
        return Err(AclError::BreakglassInvalidDuration { max_hours: 24 });
    }
    Ok(())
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
    let now = DateTime::now();
    validate_expiry(grant.expires_at, now)?;

    let record = BreakglassRecord {
        activated_by: grant.activated_by,
        elevated_user: grant.elevated_user,
        tenant_scope: match &grant.scope {
            BreakglassScope::Tenant(slug) => Some(slug.as_str().to_string()),
            BreakglassScope::Global => None,
        },
        reason: grant.reason,
        activated_at: now,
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
