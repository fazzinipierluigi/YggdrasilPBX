//! Ruoli del tenant: elenco, dettaglio, creazione, modifica e cancellazione
//! dei ruoli personalizzati, catalogo dei moduli (spec della Fase 4, pezzo
//! 1, §6.2 e §8). Le regole di concessione stanno qui, una volta sola; il
//! blocco del tenant e il controllo dell'ultimo gestore sono quelli di
//! `services::users`.

use super::actor::Actor;
use super::users::{
    ASSIGNMENTS_COLLECTION, Change, Page, PageRequest, ROLES_COLLECTION, guard_last_manager,
    record_audit, require_writer, with_admin_lock,
};
use super::{ServiceError, audit};
use crate::tenant::{AppState, TenantContext};
use futures::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{Document, doc};
use std::collections::{BTreeMap, HashSet};
use yggdrasil_acl::{GrantEntry, Level, Module, Role, RoleAssignment, grants_within};
use yggdrasil_auth::user::{USERS_COLLECTION, User};

/// Ruolo come lo vedono API, pannello e TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleView {
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub priority: u8,
    /// Una voce per ogni modulo, nell'ordine di [`Module::ALL`] (i moduli
    /// assenti dal ruolo valgono `Nessuno`).
    pub grants: Vec<GrantEntry>,
    pub is_system: bool,
    /// Utenti a cui è assegnato.
    pub users: u64,
}

/// Ruolo nuovo; `priority` assente vale 10.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRole {
    pub slug: String,
    pub name: String,
    pub description: Option<String>,
    pub priority: Option<u8>,
    pub grants: Vec<GrantEntry>,
}

/// Campi da cambiare (assenti: invariati; `description: Some(None)` la
/// toglie).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RolePatch {
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub priority: Option<u8>,
    pub grants: Option<Vec<GrantEntry>>,
}

/// Voce del catalogo dei moduli: nome e descrizione italiani e livelli.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    pub module: Module,
    pub label: &'static str,
    pub description: &'static str,
    pub levels: [Level; 4],
}

/// Catalogo dei moduli e dei livelli, generato da [`Module::ALL`]: un
/// modulo nuovo compare da solo.
pub fn module_catalog() -> Vec<ModuleInfo> {
    Module::ALL
        .into_iter()
        .map(|module| ModuleInfo {
            module,
            label: module.label_it(),
            description: module.description_it(),
            levels: [
                Level::Nessuno,
                Level::Elenco,
                Level::Lettura,
                Level::Scrittura,
            ],
        })
        .collect()
}

/// Livello più alto che `actor` può concedere per ogni modulo e priorità
/// più alta che può dare (§6.2): i livelli e la priorità propri. La
/// piattaforma non modifica i ruoli del tenant (§6.6): `Nessuno` e 0.
pub fn grant_caps(actor: &Actor) -> (BTreeMap<Module, Level>, u8) {
    match actor {
        Actor::Tenant { own, priority, .. } if require_writer(actor).is_ok() => {
            (own.clone(), *priority)
        }
        _ => (BTreeMap::new(), 0),
    }
}

/// `actor` può assegnare o togliere un ruolo con queste voci (§6.2; la
/// piattaforma sempre, §6.6).
pub fn assignable(actor: &Actor, grants: &[GrantEntry]) -> bool {
    match actor {
        Actor::Platform { .. } => true,
        Actor::Tenant { own, .. } => grants_within(grants, own),
    }
}

/// Azioni di `actor` su un ruolo: (modifica, cancellazione), con le regole
/// di [`update_role`] e [`delete_role`] (resta il controllo degli utenti
/// che lo hanno e dell'ultimo gestore, fatti solo scrivendo).
pub fn role_actions(actor: &Actor, role: &RoleView) -> (bool, bool) {
    if role.is_system || require_role_writer(actor).is_err() {
        return (false, false);
    }
    let Actor::Tenant { own, .. } = actor else {
        return (false, false);
    };
    let within = grants_within(&role.grants, own);
    (
        within && require_role_within(actor, &role.grants, role.priority).is_ok(),
        within,
    )
}

/// Slug riservati ai ruoli di sistema.
const RESERVED_SLUGS: [&str; 2] = ["tenant-admin", "privacy-admin"];
/// Priorità di un ruolo nuovo senza priorità.
const DEFAULT_PRIORITY: u8 = 10;
/// Priorità massima.
const MAX_PRIORITY: u8 = 99;

fn invalid(field: &'static str, message: &str) -> ServiceError {
    ServiceError::Invalid {
        field,
        message: message.to_string(),
    }
}

/// `^[a-z0-9][a-z0-9-]{2,39}$`, diverso dagli slug di sistema.
fn validate_slug(slug: &str) -> Result<(), ServiceError> {
    let mut chars = slug.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if first_ok && rest_ok && (3..=40).contains(&slug.len()) && !RESERVED_SLUGS.contains(&slug) {
        Ok(())
    } else {
        Err(invalid(
            "slug",
            "identificatore di 3-40 caratteri fra a-z, 0-9 e trattino, che inizia con una \
             lettera o una cifra, diverso da tenant-admin e privacy-admin",
        ))
    }
}

/// Nome: 1-60 caratteri, senza spazi ai lati.
fn validate_name(name: &str) -> Result<String, ServiceError> {
    let trimmed = name.trim();
    if (1..=60).contains(&trimmed.chars().count()) {
        Ok(trimmed.to_string())
    } else {
        Err(invalid("name", "nome di 1-60 caratteri"))
    }
}

/// Descrizione facoltativa (vuota vale assente), al più 200 caratteri.
fn validate_description(description: Option<String>) -> Result<Option<String>, ServiceError> {
    let description = super::non_empty(description.map(|text| text.trim().to_string()));
    match description {
        Some(text) if text.chars().count() > 200 => Err(invalid(
            "description",
            "descrizione di al più 200 caratteri",
        )),
        description => Ok(description),
    }
}

fn validate_priority(priority: u8) -> Result<u8, ServiceError> {
    if priority <= MAX_PRIORITY {
        Ok(priority)
    } else {
        Err(invalid("priority", "priorità fra 0 e 99"))
    }
}

/// Un livello per modulo: un modulo ripetuto è un errore.
fn validate_grants(grants: Vec<GrantEntry>) -> Result<Vec<GrantEntry>, ServiceError> {
    let mut seen = HashSet::new();
    for grant in &grants {
        if !seen.insert(grant.module) {
            return Err(invalid("grants", "un solo livello per modulo"));
        }
    }
    Ok(grants)
}

/// Un utente del tenant crea, modifica o cancella solo ruoli con voci ≤ ai
/// propri livelli e priorità ≤ alla propria (§6.2); la piattaforma non
/// tocca i ruoli del tenant (§6.6).
fn require_role_within(
    actor: &Actor,
    grants: &[GrantEntry],
    priority: u8,
) -> Result<(), ServiceError> {
    match actor {
        Actor::Tenant {
            own,
            priority: own_priority,
            ..
        } if grants_within(grants, own) && priority <= *own_priority => Ok(()),
        _ => Err(ServiceError::Forbidden),
    }
}

/// Scritture sui ruoli: mai dalla piattaforma, dal tenant solo con
/// `Users: Scrittura` propria.
fn require_role_writer(actor: &Actor) -> Result<(), ServiceError> {
    if matches!(actor, Actor::Platform { .. }) {
        return Err(ServiceError::Forbidden);
    }
    require_writer(actor)
}

/// Voci per l'audit: priorità e livelli diversi da `Nessuno`.
fn summary(role: &Role) -> String {
    let grants: Vec<String> = Module::ALL
        .into_iter()
        .filter_map(|module| match role.level_for(module) {
            Level::Nessuno => None,
            level => Some(format!("{module:?}:{level:?}")),
        })
        .collect();
    format!("priorità {}; {}", role.priority, grants.join(", "))
}

async fn find_role(db: &Database, slug: &str) -> Result<Role, ServiceError> {
    db.collection::<Role>(ROLES_COLLECTION)
        .find_one(doc! { "_id": slug })
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

/// Id degli utenti a cui è assegnato `slug`.
async fn holders(db: &Database, slug: &str) -> Result<Vec<String>, ServiceError> {
    Ok(db
        .collection::<RoleAssignment>(ASSIGNMENTS_COLLECTION)
        .find(doc! { "role_slugs": slug })
        .await
        .map_err(ServiceError::internal)?
        .try_collect::<Vec<_>>()
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .map(|assignment| assignment.user_id)
        .collect())
}

async fn view(db: &Database, role: Role) -> Result<RoleView, ServiceError> {
    let users = db
        .collection::<Document>(ASSIGNMENTS_COLLECTION)
        .count_documents(doc! { "role_slugs": &role.slug })
        .await
        .map_err(ServiceError::internal)?;
    Ok(RoleView {
        grants: Module::ALL
            .into_iter()
            .map(|module| GrantEntry {
                module,
                level: role.level_for(module),
            })
            .collect(),
        slug: role.slug,
        name: role.name,
        description: role.description,
        priority: role.priority,
        is_system: role.is_system,
        users,
    })
}

/// `Duplicate` sul nome se un altro ruolo (diverso da `slug`) lo usa già.
async fn ensure_name_free(db: &Database, name: &str, slug: &str) -> Result<(), ServiceError> {
    let taken = db
        .collection::<Document>(ROLES_COLLECTION)
        .find_one(doc! { "name": name, "_id": { "$ne": slug } })
        .await
        .map_err(ServiceError::internal)?
        .is_some();
    if taken {
        Err(ServiceError::Duplicate { field: "name" })
    } else {
        Ok(())
    }
}

/// Elenco in ordine di slug, al più `page.limit` voci dopo `page.after`.
pub async fn list_roles(
    _state: &AppState,
    tenant: &TenantContext,
    page: PageRequest,
) -> Result<Page<RoleView>, ServiceError> {
    let query = match page.after {
        Some(after) => doc! { "_id": { "$gt": after } },
        None => doc! {},
    };
    let limit = page.limit.max(1);
    let mut roles: Vec<Role> = tenant
        .db
        .collection::<Role>(ROLES_COLLECTION)
        .find(query)
        .sort(doc! { "_id": 1 })
        .limit(i64::from(limit) + 1)
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    let more = roles.len() > limit as usize;
    roles.truncate(limit as usize);
    let next_after = if more {
        roles.last().map(|role| role.slug.clone())
    } else {
        None
    };
    let mut items = Vec::with_capacity(roles.len());
    for role in roles {
        items.push(view(&tenant.db, role).await?);
    }
    Ok(Page { items, next_after })
}

pub async fn get_role(
    _state: &AppState,
    tenant: &TenantContext,
    slug: &str,
) -> Result<RoleView, ServiceError> {
    let role = find_role(&tenant.db, slug).await?;
    view(&tenant.db, role).await
}

pub async fn create_role(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    new: NewRole,
) -> Result<RoleView, ServiceError> {
    require_role_writer(actor)?;
    validate_slug(&new.slug)?;
    let name = validate_name(&new.name)?;
    let description = validate_description(new.description)?;
    let priority = validate_priority(new.priority.unwrap_or(DEFAULT_PRIORITY))?;
    let grants = validate_grants(new.grants)?;
    require_role_within(actor, &grants, priority)?;
    let roles = tenant.db.collection::<Role>(ROLES_COLLECTION);
    if roles
        .find_one(doc! { "_id": &new.slug })
        .await
        .map_err(ServiceError::internal)?
        .is_some()
    {
        return Err(ServiceError::Duplicate { field: "slug" });
    }
    ensure_name_free(&tenant.db, &name, &new.slug).await?;
    let role = Role {
        slug: new.slug,
        name,
        description,
        priority,
        grants,
        is_system: false,
    };
    if let Err(error) = roles.insert_one(&role).await {
        if yggdrasil_db::is_duplicate_key_error(&error) {
            // Corsa con un'altra creazione: chi ha vinto decide il campo.
            let slug_taken = roles
                .find_one(doc! { "_id": &role.slug })
                .await
                .map_err(ServiceError::internal)?
                .is_some();
            let field = if slug_taken { "slug" } else { "name" };
            return Err(ServiceError::Duplicate { field });
        }
        return Err(ServiceError::internal(error));
    }
    record_audit(state, tenant, actor, audit::ROLE_CREATE, &role.slug).await;
    view(&tenant.db, role).await
}

/// Modifica un ruolo personalizzato: le voci e la priorità di prima **e** di
/// dopo devono stare entro i livelli e la priorità di chi agisce (§6.2). Un
/// cambio delle voci non può togliere l'ultimo gestore. Il ruolo di prima si
/// legge dentro il blocco del tenant, insieme a regole e scrittura: una
/// modifica più forte fatta nel frattempo non si sovrascrive in silenzio.
pub async fn update_role(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    slug: &str,
    patch: RolePatch,
) -> Result<RoleView, ServiceError> {
    require_role_writer(actor)?;
    let roles = tenant.db.collection::<Role>(ROLES_COLLECTION);
    let (before, after) = with_admin_lock(&tenant.db, async {
        let before = find_role(&tenant.db, slug).await?;
        if before.is_system {
            return Err(ServiceError::Forbidden);
        }
        let mut after = before.clone();
        if let Some(name) = patch.name {
            after.name = validate_name(&name)?;
        }
        if let Some(description) = patch.description {
            after.description = validate_description(description)?;
        }
        if let Some(priority) = patch.priority {
            after.priority = validate_priority(priority)?;
        }
        let grants_changed = patch.grants.is_some();
        if let Some(grants) = patch.grants {
            after.grants = validate_grants(grants)?;
        }
        require_role_within(actor, &before.grants, before.priority)?;
        require_role_within(actor, &after.grants, after.priority)?;
        if after.name != before.name {
            ensure_name_free(&tenant.db, &after.name, slug).await?;
        }
        if grants_changed {
            guard_last_manager(
                &tenant.db,
                Change {
                    role: Some(&after),
                    ..Default::default()
                },
            )
            .await?;
        }
        roles
            .replace_one(doc! { "_id": slug }, &after)
            .await
            .map_err(|error| {
                if yggdrasil_db::is_duplicate_key_error(&error) {
                    ServiceError::Duplicate { field: "name" }
                } else {
                    ServiceError::internal(error)
                }
            })?;
        Ok((before, after))
    })
    .await?;
    let subject = format!("{slug}: {} → {}", summary(&before), summary(&after));
    record_audit(state, tenant, actor, audit::ROLE_UPDATE, &subject).await;
    view(&tenant.db, after).await
}

/// Cancella un ruolo personalizzato entro i propri livelli e senza utenti
/// (altrimenti `InUse` con i loro nomi utente).
pub async fn delete_role(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    slug: &str,
) -> Result<(), ServiceError> {
    require_role_writer(actor)?;
    let role = find_role(&tenant.db, slug).await?;
    if role.is_system {
        return Err(ServiceError::Forbidden);
    }
    match actor {
        Actor::Tenant { own, .. } if grants_within(&role.grants, own) => {}
        _ => return Err(ServiceError::Forbidden),
    }
    // Dentro il blocco: nessuna assegnazione nuova fra il controllo e la
    // cancellazione.
    with_admin_lock(&tenant.db, async {
        let ids = holders(&tenant.db, slug).await?;
        if !ids.is_empty() {
            let mut by: Vec<String> = tenant
                .db
                .collection::<User>(USERS_COLLECTION)
                .find(doc! { "_id": { "$in": &ids } })
                .await
                .map_err(ServiceError::internal)?
                .try_collect::<Vec<_>>()
                .await
                .map_err(ServiceError::internal)?
                .into_iter()
                .map(|user| user.username)
                .collect();
            if by.is_empty() {
                // Assegnazioni di utenti che non esistono più: valgono gli id.
                by = ids;
            }
            by.sort();
            return Err(ServiceError::InUse { by });
        }
        tenant
            .db
            .collection::<Role>(ROLES_COLLECTION)
            .delete_one(doc! { "_id": slug })
            .await
            .map_err(ServiceError::internal)?;
        Ok(())
    })
    .await?;
    record_audit(state, tenant, actor, audit::ROLE_DELETE, slug).await;
    Ok(())
}

/// Che cosa `actor` può fare su un ruolo (sola presentazione: le scritture
/// controllano di nuovo, §6.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RoleActions {
    pub editable: bool,
    pub deletable: bool,
}

/// Modifica ed eliminazione: solo ruoli personalizzati entro i propri
/// livelli (la modifica anche entro la propria priorità); mai la
/// piattaforma, che non tocca i ruoli del tenant (§6.6).
pub fn role_actions(actor: &Actor, role: &RoleView) -> RoleActions {
    if role.is_system || require_role_writer(actor).is_err() {
        return RoleActions::default();
    }
    let within = super::users::can_grant(actor, &role.grants);
    RoleActions {
        editable: within && role.priority <= max_priority(actor),
        deletable: within,
    }
}

/// Priorità più alta che `actor` può dare a un ruolo: la propria.
pub fn max_priority(actor: &Actor) -> u8 {
    match actor {
        Actor::Tenant { priority, .. } => *priority,
        Actor::Platform { .. } => 0,
    }
}

/// Livello più alto che `actor` può concedere su `module`: il proprio
/// (`Nessuno` per la piattaforma, che non modifica i ruoli).
pub fn max_level(actor: &Actor, module: Module) -> Level {
    match actor {
        Actor::Tenant { own, .. } => own.get(&module).copied().unwrap_or(Level::Nessuno),
        Actor::Platform { .. } => Level::Nessuno,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_every_module_with_four_levels() {
        let catalog = module_catalog();
        assert_eq!(catalog.len(), Module::ALL.len());
        assert!(
            catalog
                .iter()
                .any(|info| info.module == Module::Users && info.label == "Utenti e ruoli")
        );
    }
}
