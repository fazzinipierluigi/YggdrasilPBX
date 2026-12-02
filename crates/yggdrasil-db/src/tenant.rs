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

/// Slug di TUTTI i tenant registrati, qualunque `status`, in ordine di slug.
/// Serve ad attribuire risorse condivise (per esempio i canali di Asterisk)
/// al tenant giusto anche quando il proprietario non è attivo: con i soli
/// tenant attivi, un canale di `acme-two` sospeso finirebbe ad `acme`.
pub async fn list_tenant_slugs(ctx: &MongoContext) -> Result<Vec<String>, DbError> {
    #[derive(Deserialize)]
    struct SlugOnly {
        #[serde(rename = "_id")]
        slug: String,
    }
    let coll = ctx.control().collection::<SlugOnly>("tenants");
    let mut cursor = coll
        .find(doc! {})
        .projection(doc! { "_id": 1 })
        .sort(doc! { "_id": 1 })
        .await?;
    let mut result = Vec::new();
    while let Some(doc) = cursor.try_next().await? {
        result.push(doc.slug);
    }
    Ok(result)
}

pub async fn default_tenant(ctx: &MongoContext) -> Result<Option<TenantDocument>, DbError> {
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    Ok(coll
        .find_one(doc! { "status": "active" })
        .sort(doc! { "created_at": 1 })
        .await?)
}

/// Il tenant registrato da più tempo, in qualunque stato: il tenant
/// predefinito ([`default_tenant`]) se c'è, altrimenti il primo per
/// `created_at` anche se sospeso. Serve al controllo di bootstrap, che non
/// deve tornare alla procedura guidata con l'unico tenant sospeso (per
/// esempio durante un ripristino interrotto).
pub async fn first_registered_tenant(
    ctx: &MongoContext,
) -> Result<Option<TenantDocument>, DbError> {
    if let Some(active) = default_tenant(ctx).await? {
        return Ok(Some(active));
    }
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    Ok(coll
        .find_one(doc! {})
        .sort(doc! { "created_at": 1 })
        .await?)
}

/// Cambia lo stato del tenant da `from` a `to` solo se è ancora `from`
/// (confronto e scambio in un solo `update_one`): due ripristini o un
/// provisioning concorrente non si pestano. `Ok(true)` se lo stato è
/// cambiato (o era già `to` con `from == to`), `Ok(false)` se il tenant non
/// esiste o ha un altro stato.
pub async fn set_tenant_status(
    ctx: &MongoContext,
    slug: &TenantSlug,
    from: TenantStatus,
    to: TenantStatus,
) -> Result<bool, DbError> {
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    let result = coll
        .update_one(
            doc! { "_id": slug.as_str(), "status": status_value(from) },
            doc! { "$set": { "status": status_value(to) } },
        )
        .await?;
    Ok(result.matched_count == 1)
}

/// Valore serializzato di uno stato (`"active"`, …), come nel documento.
fn status_value(status: TenantStatus) -> &'static str {
    match status {
        TenantStatus::Provisioning => "provisioning",
        TenantStatus::Active => "active",
        TenantStatus::Suspended => "suspended",
    }
}

/// Serializza `provision_tenant` nel processo. Il provisioning è raro (wizard
/// di primo avvio) e fa più passi non atomici su MongoDB: un lock unico è più
/// semplice e più sicuro di un lock per slug.
static PROVISION_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Effettua il provisioning (idempotente) di un tenant nel database di controllo,
/// applicando le migrazioni di controllo e di tenant fornite. Le migrazioni di
/// tenant sono più insiemi (uno per crate di dominio, per esempio ACL e
/// telefonia), applicati nell'ordine dato.
///
/// Casi supportati, tutti idempotenti rispetto a chiamate ripetute con lo stesso `slug`:
/// - **assente**: il tenant non esiste ancora → viene creato con status `Provisioning`,
///   le migrazioni vengono applicate, poi lo status passa ad `Active`.
/// - **`Active`**: il tenant è già attivo → no-op, ritorna subito `Ok(())`.
/// - **`Provisioning`**: un provisioning precedente si è interrotto prima di completare →
///   si riprende applicando le migrazioni mancanti e si porta lo status ad `Active`.
///
/// Un tenant in stato **`Suspended`** NON viene mai riattivato da questa funzione: viene
/// restituito `Err(DbError::TenantNotActive)` e lo stato del tenant resta invariato. La
/// riattivazione di un tenant sospeso è una decisione operativa esplicita che deve passare
/// da un percorso dedicato, non da una chiamata di provisioning.
///
/// # Concorrenza
///
/// Le chiamate concorrenti nello stesso processo sono eseguite in sequenza
/// (lock di processo): due provisioning dello stesso `slug` si comportano come
/// due chiamate successive, la seconda trova il tenant `Active` e non fa nulla.
///
/// Il lock NON copre più processi: due istanze di `yggdrasil` collegate allo
/// stesso MongoDB possono ancora intrecciare il provisioning dello stesso
/// tenant. È uno scenario non previsto; servirebbe un lease nel database.
pub async fn provision_tenant(
    ctx: &MongoContext,
    slug: TenantSlug,
    display_name: &str,
    control_migrations: &MigrationSet,
    tenant_migrations: &[&MigrationSet],
) -> Result<(), DbError> {
    let _guard = PROVISION_LOCK.lock().await;
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    let existing = coll.find_one(doc! { "_id": slug.as_str() }).await?;

    match existing {
        Some(doc) if doc.status == TenantStatus::Active => return Ok(()),
        Some(doc) if doc.status == TenantStatus::Suspended => {
            return Err(DbError::TenantNotActive(slug.as_str().to_string()));
        }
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
    let tenant_db = ctx.tenant(&slug);
    for set in tenant_migrations {
        apply_pending(&tenant_db, set).await?;
    }

    coll.update_one(
        doc! { "_id": slug.as_str() },
        doc! { "$set": { "status": "active" } },
    )
    .await?;

    Ok(())
}
