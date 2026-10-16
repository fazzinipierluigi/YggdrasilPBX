//! Migrazioni dei database dei tenant all'avvio in modalità normale.

use mongodb::bson::{Bson, doc};
use yggdrasil_db::{DbError, MongoContext, TenantDocument, TenantSlug, apply_pending};

/// Applica le migrazioni dei tenant del binario (oggi il seed ACL,
/// [`yggdrasil_acl::SEED_MIGRATIONS`]) a OGNI tenant registrato, qualunque
/// sia il suo stato (attivo, sospeso, provisioning interrotto): un tenant
/// creato da un binario precedente riceve i passi nuovi (per esempio la
/// grant di `Stato` della versione 2) senza passare dal provisioning.
///
/// Idempotente. Restituisce il numero di tenant visitati. Un errore (MongoDB,
/// migrazione fallita, slug registrato non valido) va propagato: il chiamante
/// ferma l'avvio, perché un tenant a metà migrazione non va servito.
pub async fn migrate_tenants(mongo: &MongoContext) -> Result<usize, DbError> {
    let slugs = mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .distinct("_id", doc! {})
        .await?;
    for value in &slugs {
        let Bson::String(raw) = value else {
            return Err(DbError::InvalidSlug(value.to_string()));
        };
        let slug = TenantSlug::parse(raw)?;
        let applied = apply_pending(&mongo.tenant(&slug), &yggdrasil_acl::SEED_MIGRATIONS).await?;
        if !applied.is_empty() {
            tracing::info!(
                "tenant {}: migrazioni ACL applicate {applied:?}",
                slug.as_str()
            );
        }
    }
    Ok(slugs.len())
}
