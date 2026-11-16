//! Migrazioni dei database dei tenant all'avvio in modalità normale.

use mongodb::bson::{Bson, doc};
use yggdrasil_db::{
    DbError, MigrationSet, MongoContext, TenantDocument, TenantSlug, apply_pending,
};

/// Migrazioni del database di ogni tenant, nell'ordine di applicazione: il
/// seed ACL ([`yggdrasil_acl::SEED_MIGRATIONS`]), la telefonia
/// ([`yggdrasil_telephony::TELEPHONY_MIGRATIONS`]) e gli utenti
/// ([`yggdrasil_auth::user::USER_MIGRATIONS`]). Le usano sia il
/// provisioning del wizard sia [`migrate_tenants`].
pub(crate) const TENANT_MIGRATIONS: [&MigrationSet; 3] = [
    &yggdrasil_acl::SEED_MIGRATIONS,
    &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
    &yggdrasil_auth::user::USER_MIGRATIONS,
];

/// Applica le migrazioni dei tenant del binario ([`TENANT_MIGRATIONS`]) a
/// OGNI tenant registrato, qualunque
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
        let db = mongo.tenant(&slug);
        for set in TENANT_MIGRATIONS {
            let applied = apply_pending(&db, set).await?;
            if !applied.is_empty() {
                tracing::info!(
                    "tenant {}: migrazioni {} applicate {applied:?}",
                    slug.as_str(),
                    set.owner
                );
            }
        }
    }
    Ok(slugs.len())
}

/// Riallinea all'avvio l'indice TTL del registro chiamate di ogni tenant
/// alla conservazione salvata nelle impostazioni. Cambiare la conservazione
/// cancella e ricrea l'indice ([`yggdrasil_telephony::cdr::store::set_retention`]):
/// se la creazione fallisce, l'indice manca finché qualcuno non salva di
/// nuovo. Qui lo si ricrea; un indice già giusto resta com'è. Un errore è un
/// `warn` per quel tenant e non ferma l'avvio: senza indice nessun record
/// scade, e il registro resta utilizzabile.
pub async fn reconcile_cdr_retention(mongo: &MongoContext) {
    let slugs = match mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .distinct("_id", doc! {})
        .await
    {
        Ok(slugs) => slugs,
        Err(error) => {
            tracing::warn!("conservazione del registro chiamate non riallineata: {error}");
            return;
        }
    };
    for value in &slugs {
        let Some(slug) = value.as_str().and_then(|raw| TenantSlug::parse(raw).ok()) else {
            continue;
        };
        let db = mongo.tenant(&slug);
        let result = match yggdrasil_telephony::settings::get_settings(&db).await {
            Ok(settings) => {
                yggdrasil_telephony::cdr::store::set_retention(&db, settings.cdr_retention_months)
                    .await
            }
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            tracing::warn!(
                "tenant {}: conservazione del registro chiamate non riallineata: {error}",
                slug.as_str()
            );
        }
    }
}
