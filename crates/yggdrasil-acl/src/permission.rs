use crate::{
    error::AclError,
    module::{Level, Module},
};
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};
use yggdrasil_db::{MongoContext, TenantSlug};

#[derive(Debug, Clone, Copy)]
pub struct PermissionDeclaration {
    pub module: Module,
    pub level: Level,
    pub operation: &'static str,
    pub route: &'static str,
}

inventory::collect!(PermissionDeclaration);

/// Rotta servita senza sessione né permesso del tenant, dichiarata con il
/// motivo accanto al codice che la monta (`"<METODO> <percorso>"`, per
/// esempio `"GET /healthz"`). Il test `public_routes` del server fissa
/// l'insieme esatto: una rotta pubblica nuova va dichiarata qui.
#[derive(Debug, Clone, Copy)]
pub struct PublicRoute {
    pub route: &'static str,
    pub reason: &'static str,
}

inventory::collect!(PublicRoute);

/// Rotta personale: serve un utente autenticato del tenant, qualunque ruolo
/// abbia, e lavora solo sui dati di quell'utente (il proprietario viene dalla
/// sessione, mai da un input). Dichiarata con il motivo accanto al codice che
/// la monta (`"<METODO> <percorso>"`). Il test `self_routes` del server fissa
/// l'insieme esatto: una rotta personale nuova va dichiarata qui.
#[derive(Debug, Clone, Copy)]
pub struct SelfRoute {
    pub route: &'static str,
    pub reason: &'static str,
}

inventory::collect!(SelfRoute);

/// Rotta interna del pannello (per esempio un export o un import di file
/// aperto dal browser): solo cookie di sessione, mai il Bearer di
/// un'applicazione. Dichiarata con il motivo accanto al codice che la monta
/// (`"<METODO> <percorso>"`). L'inventario della v1 controlla che ogni rotta
/// dichiarata esista e rifiuti il Bearer.
#[derive(Debug, Clone, Copy)]
pub struct PanelRoute {
    pub route: &'static str,
    pub reason: &'static str,
}

inventory::collect!(PanelRoute);

/// Rotta della v1 che un token personale può usare anche senza il livello di
/// modulo, ma solo sul proprio interno (spec Fase 4, pezzo 11, §15).
/// Dichiarata con il motivo accanto al codice che la monta
/// (`"<METODO> <percorso>"`).
#[derive(Debug)]
pub struct OwnExtensionRoute {
    pub route: &'static str,
    pub reason: &'static str,
}

inventory::collect!(OwnExtensionRoute);

#[derive(Debug, Serialize, Deserialize)]
struct PermissionRecord {
    #[serde(rename = "_id")]
    operation: String,
    module: Module,
    level: Level,
    route: String,
}

#[derive(Debug, Default)]
pub struct ImportReport {
    pub created: Vec<String>,
    pub removed: Vec<String>,
    pub unchanged: usize,
}

pub async fn import_permissions(
    ctx: &MongoContext,
    tenant: &TenantSlug,
    additional: &[PermissionDeclaration],
) -> Result<ImportReport, AclError> {
    if inventory::iter::<PermissionDeclaration>().count() == 0 {
        return Err(AclError::EmptyPermissionInventory);
    }
    let db = ctx.tenant(tenant);
    let coll = db.collection::<PermissionRecord>("permissions");

    let desired: Vec<PermissionDeclaration> = inventory::iter::<PermissionDeclaration>()
        .copied()
        .chain(additional.iter().copied())
        .collect();

    let mut existing_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    {
        use futures::stream::TryStreamExt;
        let mut cursor = coll
            .find(doc! {})
            .await
            .map_err(yggdrasil_db::DbError::from)?;
        while let Some(record) = cursor
            .try_next()
            .await
            .map_err(yggdrasil_db::DbError::from)?
        {
            existing_ids.insert(record.operation);
        }
    }

    let mut report = ImportReport::default();
    let desired_ids: std::collections::HashSet<String> =
        desired.iter().map(|d| d.operation.to_string()).collect();

    for decl in &desired {
        let id = decl.operation.to_string();
        if existing_ids.contains(&id) {
            report.unchanged += 1;
            continue;
        }
        let record = PermissionRecord {
            operation: id.clone(),
            module: decl.module,
            level: decl.level,
            route: decl.route.to_string(),
        };
        coll.insert_one(record)
            .await
            .map_err(yggdrasil_db::DbError::from)?;
        report.created.push(id);
    }

    for existing_id in &existing_ids {
        if !desired_ids.contains(existing_id) {
            coll.delete_one(doc! { "_id": existing_id })
                .await
                .map_err(yggdrasil_db::DbError::from)?;
            report.removed.push(existing_id.clone());
        }
    }

    Ok(report)
}
