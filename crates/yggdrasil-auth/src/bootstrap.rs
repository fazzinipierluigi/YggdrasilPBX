use crate::error::AuthError;
use crate::platform_admin::PLATFORM_ADMINS_COLLECTION;
use crate::user::USERS_COLLECTION;
use mongodb::bson::doc;
use yggdrasil_db::{MongoContext, default_tenant, list_active_tenants};

pub async fn is_platform_bootstrapped(mongo: &MongoContext) -> Result<bool, AuthError> {
    let active_tenants = list_active_tenants(mongo)
        .await
        .map_err(AuthError::Migration)?;
    if active_tenants.is_empty() {
        return Ok(false);
    }

    let platform_admin_count = mongo
        .control()
        .collection::<mongodb::bson::Document>(PLATFORM_ADMINS_COLLECTION)
        .count_documents(doc! {})
        .await?;
    if platform_admin_count == 0 {
        return Ok(false);
    }

    let Some(default) = default_tenant(mongo).await.map_err(AuthError::Migration)? else {
        return Ok(false);
    };
    let default_slug =
        yggdrasil_db::TenantSlug::parse(&default.slug).map_err(AuthError::Migration)?;
    let default_tenant_user_count = mongo
        .tenant(&default_slug)
        .collection::<mongodb::bson::Document>(USERS_COLLECTION)
        .count_documents(doc! {})
        .await?;
    if default_tenant_user_count == 0 {
        return Ok(false);
    }

    match yggdrasil_asterisk_supervisor::load_config(&mongo.control()).await {
        Ok(_) => Ok(true),
        Err(yggdrasil_asterisk_supervisor::SupervisorError::PlatformConfigMissing) => Ok(false),
        Err(other) => Err(AuthError::PlatformConfig(other.to_string())),
    }
}
