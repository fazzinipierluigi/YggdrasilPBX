use crate::{
    error::AclError,
    role::{Role, RoleAssignment},
};
use futures::TryStreamExt;
use mongodb::bson::doc;
use yggdrasil_db::{MongoContext, TenantSlug};

pub async fn get_assignment(
    ctx: &MongoContext,
    tenant: &TenantSlug,
    user_id: &str,
) -> Result<Option<RoleAssignment>, AclError> {
    let coll = ctx
        .tenant(tenant)
        .collection::<RoleAssignment>("role_assignments");
    Ok(coll
        .find_one(doc! { "_id": user_id })
        .await
        .map_err(yggdrasil_db::DbError::from)?)
}

pub async fn assign_roles(
    ctx: &MongoContext,
    tenant: &TenantSlug,
    user_id: &str,
    role_slugs: Vec<String>,
) -> Result<(), AclError> {
    let coll = ctx
        .tenant(tenant)
        .collection::<RoleAssignment>("role_assignments");
    let assignment = RoleAssignment {
        user_id: user_id.to_string(),
        role_slugs,
    };
    coll.replace_one(doc! { "_id": user_id }, assignment)
        .upsert(true)
        .await
        .map_err(yggdrasil_db::DbError::from)?;
    Ok(())
}

pub async fn resolve_effective_roles(
    ctx: &MongoContext,
    tenant: &TenantSlug,
    user_id: &str,
) -> Result<Vec<Role>, AclError> {
    let Some(assignment) = get_assignment(ctx, tenant, user_id).await? else {
        return Ok(Vec::new());
    };

    if assignment.role_slugs.is_empty() {
        return Ok(Vec::new());
    }

    let coll = ctx.tenant(tenant).collection::<Role>("roles");
    let fetched: Vec<Role> = coll
        .find(doc! { "_id": { "$in": &assignment.role_slugs } })
        .await
        .map_err(yggdrasil_db::DbError::from)?
        .try_collect()
        .await
        .map_err(yggdrasil_db::DbError::from)?;

    // Ricostruisce l'ordine di `role_slugs`: `$in` non garantisce ordine.
    // I ruoli mancanti non compaiono in `fetched` e vengono saltati.
    let roles = assignment
        .role_slugs
        .iter()
        .filter_map(|slug| fetched.iter().find(|role| &role.slug == slug).cloned())
        .collect();
    Ok(roles)
}
