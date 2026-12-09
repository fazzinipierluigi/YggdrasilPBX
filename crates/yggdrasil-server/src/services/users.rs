//! Utenti del tenant: elenco, dettaglio, creazione, modifica,
//! disattivazione, cancellazione, ruoli e password (spec della Fase 4,
//! pezzo 1, §6-§7). Le regole di sicurezza stanno qui, una volta sola, per
//! API v1, pannello e TUI.
//!
//! Ultimo gestore (§6.5): MongoDB dei test e delle installazioni più
//! semplici non è un replica set, quindi niente transazioni. Le operazioni
//! che possono togliere l'ultimo utente attivo con `Users: Scrittura`
//! (disattivazione, cancellazione, cambio dei ruoli, modifica e
//! cancellazione di un ruolo) girano dentro un blocco per tenant: un
//! documento della collezione [`ADMIN_LOCK_COLLECTION`] preso con
//! `findOneAndUpdate` (upsert sull'`_id` unico, che fa da arbitro) e
//! rilasciato alla fine. Il controllo e la scrittura stanno dentro lo stesso
//! blocco, così due operazioni concorrenti non lo superano entrambe. Il
//! blocco scade da solo dopo [`ADMIN_LOCK_LEASE`] se chi lo tiene sparisce.

use super::actor::Actor;
use super::{ServiceError, audit, platform_audit};
use crate::tenant::{AppState, TenantContext};
use futures::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::{Database, bson};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, SystemTime};
use yggdrasil_acl::{
    Level, Module, Role, RoleAssignment, grants_within, levels_within, own_levels,
};
use yggdrasil_auth::session::delete_user_sessions;
use yggdrasil_auth::user::{AuthSource, USERS_COLLECTION, User, find_user_by_id};

/// Utente come lo vedono API, pannello e TUI: mai `password_hash`.
#[derive(Debug, Clone, PartialEq)]
pub struct UserView {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub active: bool,
    pub auth_source: AuthSource,
    pub must_change_password: bool,
    /// Slug dei ruoli assegnati.
    pub roles: Vec<String>,
    /// Interno legato all'utente (sola lettura).
    pub extension: Option<String>,
    pub created_at: DateTime,
    pub updated_at: Option<DateTime>,
    pub last_login_at: Option<DateTime>,
}

/// Filtri dell'elenco degli utenti.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserFilter {
    /// Testo cercato in nome utente, nome ed email.
    pub q: Option<String>,
    pub active: Option<bool>,
    /// Slug di un ruolo assegnato.
    pub role: Option<String>,
}

/// Pagina richiesta: al più `limit` voci dopo la chiave `after`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRequest {
    pub limit: u32,
    pub after: Option<String>,
}

/// Pagina di un elenco: `next_after` è la chiave dell'ultima voce se ce ne
/// sono altre, `None` in fondo.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_after: Option<String>,
}

/// Utente nuovo. `password` assente: la genera il server.
#[derive(Clone, PartialEq, Eq)]
pub struct NewUser {
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub password: Option<String>,
    pub roles: Vec<String>,
}

/// Senza la password.
impl std::fmt::Debug for NewUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewUser")
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("email", &self.email)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .field("roles", &self.roles)
            .finish()
    }
}

/// Campi da cambiare (assenti: invariati; `email: Some(None)` la toglie).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserPatch {
    pub display_name: Option<String>,
    pub email: Option<Option<String>>,
    pub active: Option<bool>,
}

/// Esito della creazione: la password generata esce solo qui, una volta.
#[derive(Clone, PartialEq)]
pub struct CreatedUser {
    pub user: UserView,
    pub generated_password: Option<String>,
}

/// Senza la password generata.
impl std::fmt::Debug for CreatedUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedUser")
            .field("user", &self.user)
            .field(
                "generated_password",
                &self.generated_password.as_ref().map(|_| "***"),
            )
            .finish()
    }
}

/// Profilo dell'utente della sessione con i permessi effettivi
/// (breakglass compreso).
#[derive(Debug, Clone, PartialEq)]
pub struct MeView {
    pub user: UserView,
    pub permissions: BTreeMap<Module, Level>,
}

/// Collezione dei ruoli del tenant (`yggdrasil_acl`).
pub(super) const ROLES_COLLECTION: &str = "roles";
/// Collezione delle assegnazioni dei ruoli (`_id` = id dell'utente).
pub(super) const ASSIGNMENTS_COLLECTION: &str = "role_assignments";
/// Collezione del blocco per tenant delle operazioni su utenti e ruoli.
pub const ADMIN_LOCK_COLLECTION: &str = "user_admin_lock";
/// `_id` dell'unico documento di blocco.
const ADMIN_LOCK_ID: &str = "lock";
/// Durata del blocco: scade da solo se chi lo tiene sparisce.
const ADMIN_LOCK_LEASE: Duration = Duration::from_secs(30);
/// Attesa massima del blocco prima di rinunciare.
const ADMIN_LOCK_WAIT: Duration = Duration::from_secs(10);
/// Pausa fra due tentativi di prendere il blocco.
const ADMIN_LOCK_RETRY: Duration = Duration::from_millis(20);

/// Alfabeto delle password generate: niente caratteri che si confondono
/// (`i`, `l`, `o`, `I`, `L`, `O`, `0`, `1`).
const PASSWORD_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKMNPQRSTUVWXYZ23456789";
/// Lunghezza delle password generate.
const GENERATED_PASSWORD_LEN: usize = 20;
/// Lunghezza minima di una password (la stessa di `hash_password`).
const MIN_PASSWORD_LEN: usize = 8;

// ---------------------------------------------------------------------------
// Regole comuni a utenti e ruoli (spec §6)
// ---------------------------------------------------------------------------

/// Ogni scrittura su utenti e ruoli: l'amministratore della piattaforma
/// passa (le sue eccezioni le decide chi chiama), un utente del tenant
/// solo con `Users: Scrittura` dai propri ruoli (il breakglass non conta,
/// §6.1).
pub(super) fn require_writer(actor: &Actor) -> Result<(), ServiceError> {
    match actor {
        Actor::Platform { .. } => Ok(()),
        Actor::Tenant { own, .. } => {
            if own.get(&Module::Users).copied().unwrap_or(Level::Nessuno) >= Level::Scrittura {
                Ok(())
            } else {
                Err(ServiceError::Forbidden)
            }
        }
    }
}

/// Un utente del tenant agisce solo su chi ha permessi effettivi (senza
/// breakglass) ≤ ai propri in ogni modulo (§6.3); la piattaforma sempre.
fn require_within(actor: &Actor, target: &BTreeMap<Module, Level>) -> Result<(), ServiceError> {
    match actor {
        Actor::Platform { .. } => Ok(()),
        Actor::Tenant { own, .. } if levels_within(target, own) => Ok(()),
        Actor::Tenant { .. } => Err(ServiceError::Forbidden),
    }
}

/// Nessuno disattiva, cancella, cambia i ruoli o reimposta la password di
/// se stesso (§6.4).
fn forbid_self(actor: &Actor, target_id: &str) -> Result<(), ServiceError> {
    match actor {
        Actor::Tenant { user_id, .. } if user_id == target_id => Err(ServiceError::Forbidden),
        _ => Ok(()),
    }
}

/// Tutti i ruoli del tenant per slug.
pub(super) async fn all_roles(db: &Database) -> Result<HashMap<String, Role>, ServiceError> {
    let roles: Vec<Role> = db
        .collection::<Role>(ROLES_COLLECTION)
        .find(doc! {})
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    Ok(roles
        .into_iter()
        .map(|role| (role.slug.clone(), role))
        .collect())
}

/// Slug dei ruoli assegnati all'utente (vuoto senza assegnazione).
async fn assigned_slugs(db: &Database, user_id: &str) -> Result<Vec<String>, ServiceError> {
    Ok(db
        .collection::<RoleAssignment>(ASSIGNMENTS_COLLECTION)
        .find_one(doc! { "_id": user_id })
        .await
        .map_err(ServiceError::internal)?
        .map(|assignment| assignment.role_slugs)
        .unwrap_or_default())
}

/// Livelli effettivi senza breakglass di chi ha i ruoli `slugs` (i ruoli
/// spariti non contano).
fn levels_of(slugs: &[String], roles: &HashMap<String, Role>) -> BTreeMap<Module, Level> {
    let held: Vec<Role> = slugs
        .iter()
        .filter_map(|slug| roles.get(slug).cloned())
        .collect();
    own_levels(&held)
}

/// Cambiamento ipotetico da verificare contro l'ultimo gestore (§6.5).
#[derive(Default)]
pub(super) struct Change<'a> {
    /// Utente che smette di contare (disattivato o cancellato).
    pub without_user: Option<&'a str>,
    /// Utente con i ruoli nuovi.
    pub user_roles: Option<(&'a str, &'a [String])>,
    /// Ruolo con le voci nuove.
    pub role: Option<&'a Role>,
}

/// Utenti attivi con `Users: Scrittura` dai propri ruoli, dopo `change`.
async fn count_managers(db: &Database, change: &Change<'_>) -> Result<usize, ServiceError> {
    let mut roles = all_roles(db).await?;
    if let Some(role) = change.role {
        roles.insert(role.slug.clone(), role.clone());
    }
    let assignments: HashMap<String, Vec<String>> = db
        .collection::<RoleAssignment>(ASSIGNMENTS_COLLECTION)
        .find(doc! {})
        .await
        .map_err(ServiceError::internal)?
        .try_collect::<Vec<_>>()
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .map(|assignment| (assignment.user_id, assignment.role_slugs))
        .collect();
    let mut active = db
        .collection::<Document>(USERS_COLLECTION)
        .find(doc! { "active": { "$ne": false } })
        .projection(doc! { "_id": 1 })
        .await
        .map_err(ServiceError::internal)?;
    let mut managers = 0;
    while active.advance().await.map_err(ServiceError::internal)? {
        let document = active
            .deserialize_current()
            .map_err(ServiceError::internal)?;
        let Ok(user_id) = document.get_str("_id") else {
            continue;
        };
        if change.without_user == Some(user_id) {
            continue;
        }
        let slugs = match change.user_roles {
            Some((changed, slugs)) if changed == user_id => slugs,
            _ => assignments
                .get(user_id)
                .map(Vec::as_slice)
                .unwrap_or_default(),
        };
        let level = levels_of(slugs, &roles)
            .get(&Module::Users)
            .copied()
            .unwrap_or(Level::Nessuno);
        if level >= Level::Scrittura {
            managers += 1;
        }
    }
    Ok(managers)
}

/// `LastUserManager` se `change` lascerebbe il tenant senza alcun utente
/// attivo con `Users: Scrittura` (un tenant che già non ne ha non peggiora).
/// Va chiamata dentro [`with_admin_lock`], insieme alla scrittura.
pub(super) async fn guard_last_manager(
    db: &Database,
    change: Change<'_>,
) -> Result<(), ServiceError> {
    let after = count_managers(db, &change).await?;
    if after > 0 {
        return Ok(());
    }
    if count_managers(db, &Change::default()).await? > 0 {
        return Err(ServiceError::LastUserManager);
    }
    Ok(())
}

fn is_duplicate(error: &mongodb::error::Error) -> bool {
    yggdrasil_db::is_duplicate_key_error(error)
        || matches!(
            error.kind.as_ref(),
            mongodb::error::ErrorKind::Command(command) if command.code == 11000
        )
}

/// Prende il blocco del tenant: restituisce il gettone con cui rilasciarlo.
async fn acquire_admin_lock(db: &Database) -> Result<String, ServiceError> {
    let token = uuid::Uuid::new_v4().to_string();
    let collection = db.collection::<Document>(ADMIN_LOCK_COLLECTION);
    let deadline = tokio::time::Instant::now() + ADMIN_LOCK_WAIT;
    loop {
        let now = DateTime::now();
        let expires_at = DateTime::from_system_time(SystemTime::now() + ADMIN_LOCK_LEASE);
        let taken = collection
            .find_one_and_update(
                doc! {
                    "_id": ADMIN_LOCK_ID,
                    "$or": [ { "owner": null }, { "expires_at": { "$lte": now } } ],
                },
                doc! { "$set": { "owner": &token, "expires_at": expires_at } },
            )
            .upsert(true)
            .await;
        match taken {
            Ok(_) => return Ok(token),
            Err(error) if is_duplicate(&error) => {}
            Err(error) => return Err(ServiceError::internal(error)),
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(ServiceError::Busy {
                message: "un'altra modifica di utenti e ruoli è in corso: riprovare".to_string(),
            });
        }
        tokio::time::sleep(ADMIN_LOCK_RETRY).await;
    }
}

async fn release_admin_lock(db: &Database, token: &str) {
    if let Err(error) = db
        .collection::<Document>(ADMIN_LOCK_COLLECTION)
        .update_one(
            doc! { "_id": ADMIN_LOCK_ID, "owner": token },
            doc! { "$set": { "owner": null } },
        )
        .await
    {
        tracing::warn!("blocco di utenti e ruoli non rilasciato (scade da solo): {error}");
    }
}

/// Esegue `operation` dentro il blocco del tenant (vedi il commento del
/// modulo). Tutte le letture su cui si basano le regole (utente, ruoli,
/// assegnazioni) vanno fatte dentro `operation`, non prima: altrimenti chi
/// scrive dopo un'altra operazione lo farebbe su dati vecchi.
///
/// Limiti del blocco: dura [`ADMIN_LOCK_LEASE`] (30 s) e non si rinnova,
/// quindi un'operazione più lunga lo perde e un'altra può entrare; un
/// future abbandonato a metà (richiesta annullata, task interrotto) non lo
/// rilascia e il tenant resta bloccato fino alla scadenza. Le operazioni
/// dentro il blocco sono poche letture e una scrittura: restano lontane dai
/// 30 s.
pub(super) async fn with_admin_lock<T>(
    db: &Database,
    operation: impl Future<Output = Result<T, ServiceError>>,
) -> Result<T, ServiceError> {
    let token = acquire_admin_lock(db).await?;
    let result = operation.await;
    release_admin_lock(db, &token).await;
    result
}

/// Scrive la voce nell'audit del tenant (attore `user_id` o
/// `piattaforma:<id>`) e, per la piattaforma, anche nel suo audit con
/// l'azione `tenant_<azione>` e il soggetto `<slug>/<soggetto>`. Un errore
/// resta nel log: l'operazione è già fatta.
pub(super) async fn record_audit(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    action: &str,
    subject: &str,
) {
    let name = actor.audit_name();
    if let Err(error) = audit::record(&tenant.db, &name, action, subject).await {
        tracing::warn!("audit del tenant non scritto ({action}, attore {name}): {error:?}");
    }
    let Actor::Platform { admin_id } = actor else {
        return;
    };
    let Some(platform_action) = platform_action(action) else {
        return;
    };
    let platform_subject = format!("{}/{subject}", tenant.slug.as_str());
    if let Err(error) = platform_audit::record(
        &state.mongo.control(),
        admin_id,
        platform_action,
        &platform_subject,
        None,
    )
    .await
    {
        tracing::warn!("audit della piattaforma non scritto ({platform_action}): {error:?}");
    }
}

/// Azione della piattaforma corrispondente a quella del tenant.
fn platform_action(action: &str) -> Option<&'static str> {
    Some(match action {
        audit::USER_CREATE => platform_audit::TENANT_USER_CREATE,
        audit::USER_ROLES => platform_audit::TENANT_USER_ROLES,
        audit::USER_PASSWORD_RESET => platform_audit::TENANT_USER_PASSWORD_RESET,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Validazione (spec §7.1, Valori)
// ---------------------------------------------------------------------------

fn invalid(field: &'static str, message: &str) -> ServiceError {
    ServiceError::Invalid {
        field,
        message: message.to_string(),
    }
}

/// `^[a-z0-9][a-z0-9._-]{2,63}$`.
fn validate_username(username: &str) -> Result<(), ServiceError> {
    let mut chars = username.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c));
    if first_ok && rest_ok && (3..=64).contains(&username.len()) {
        Ok(())
    } else {
        Err(invalid(
            "username",
            "nome utente di 3-64 caratteri fra a-z, 0-9, punto, trattino e trattino basso, \
             che inizia con una lettera o una cifra",
        ))
    }
}

/// Nome visualizzato: 1-100 caratteri, senza spazi ai lati.
fn validate_display_name(display_name: &str) -> Result<String, ServiceError> {
    let trimmed = display_name.trim();
    let count = trimmed.chars().count();
    if (1..=100).contains(&count) {
        Ok(trimmed.to_string())
    } else {
        Err(invalid("display_name", "nome di 1-100 caratteri"))
    }
}

/// Email facoltativa: vuota vale assente; `locale@dominio` con un punto nel
/// dominio, al più 254 caratteri.
fn validate_email(email: Option<String>) -> Result<Option<String>, ServiceError> {
    let Some(email) = super::non_empty(email.map(|email| email.trim().to_string())) else {
        return Ok(None);
    };
    let valid = email.chars().count() <= 254
        && !email.chars().any(char::is_whitespace)
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
                && !domain.contains("..")
        });
    if valid {
        Ok(Some(email))
    } else {
        Err(invalid("email", "indirizzo email non valido"))
    }
}

fn validate_password(field: &'static str, password: &str) -> Result<(), ServiceError> {
    if password.chars().count() >= MIN_PASSWORD_LEN {
        Ok(())
    } else {
        Err(invalid(field, "password troppo corta (minimo 8 caratteri)"))
    }
}

/// Password temporanea: 20 caratteri dall'alfabeto leggibile, generatore
/// crittografico del sistema.
fn generate_password() -> String {
    use rand::Rng;
    let mut rng = rand::rngs::OsRng;
    (0..GENERATED_PASSWORD_LEN)
        .map(|_| char::from(PASSWORD_ALPHABET[rng.gen_range(0..PASSWORD_ALPHABET.len())]))
        .collect()
}

fn hash(password: &str) -> Result<String, ServiceError> {
    yggdrasil_auth::hash_password(password).map_err(ServiceError::internal)
}

/// Slug senza ripetizioni, nell'ordine dato; ogni ruolo deve esistere.
fn resolve_roles(
    slugs: Vec<String>,
    roles: &HashMap<String, Role>,
) -> Result<Vec<String>, ServiceError> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for slug in slugs {
        if !roles.contains_key(&slug) {
            return Err(invalid("roles", "ruolo inesistente"));
        }
        if seen.insert(slug.clone()) {
            unique.push(slug);
        }
    }
    Ok(unique)
}

/// Un utente del tenant concede o toglie solo ruoli con voci ≤ ai propri
/// livelli (§6.2); la piattaforma sempre.
fn require_grantable<'a>(
    actor: &Actor,
    slugs: impl IntoIterator<Item = &'a String>,
    roles: &HashMap<String, Role>,
) -> Result<(), ServiceError> {
    let Actor::Tenant { own, .. } = actor else {
        return Ok(());
    };
    for slug in slugs {
        if let Some(role) = roles.get(slug)
            && !grants_within(&role.grants, own)
        {
            return Err(ServiceError::Forbidden);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Lettura
// ---------------------------------------------------------------------------

/// Viste degli utenti `users`, con ruoli e interno legato (due letture in
/// tutto, non due per utente).
async fn views(db: &Database, users: Vec<User>) -> Result<Vec<UserView>, ServiceError> {
    let ids: Vec<&str> = users.iter().map(|user| user.user_id.as_str()).collect();
    let roles: HashMap<String, Vec<String>> = db
        .collection::<RoleAssignment>(ASSIGNMENTS_COLLECTION)
        .find(doc! { "_id": { "$in": &ids } })
        .await
        .map_err(ServiceError::internal)?
        .try_collect::<Vec<_>>()
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .map(|assignment| (assignment.user_id, assignment.role_slugs))
        .collect();
    let mut extensions = HashMap::new();
    let mut cursor = db
        .collection::<Document>(yggdrasil_telephony::extension::EXTENSIONS_COLLECTION)
        .find(doc! { "user_id": { "$in": &ids } })
        .projection(doc! { "_id": 1, "user_id": 1 })
        .await
        .map_err(ServiceError::internal)?;
    while cursor.advance().await.map_err(ServiceError::internal)? {
        let document = cursor
            .deserialize_current()
            .map_err(ServiceError::internal)?;
        if let (Ok(number), Ok(user_id)) = (document.get_str("_id"), document.get_str("user_id")) {
            extensions.insert(user_id.to_string(), number.to_string());
        }
    }
    Ok(users
        .into_iter()
        .map(|user| UserView {
            roles: roles.get(&user.user_id).cloned().unwrap_or_default(),
            extension: extensions.get(&user.user_id).cloned(),
            id: user.user_id,
            username: user.username,
            display_name: user.display_name,
            email: user.email,
            active: user.active,
            auth_source: user.auth_source,
            must_change_password: user.must_change_password,
            created_at: user.created_at,
            updated_at: user.updated_at,
            last_login_at: user.last_login_at,
        })
        .collect())
}

async fn find_user(db: &Database, id: &str) -> Result<User, ServiceError> {
    find_user_by_id(db, id)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

async fn view_of(db: &Database, id: &str) -> Result<UserView, ServiceError> {
    let user = find_user(db, id).await?;
    views(db, vec![user])
        .await?
        .pop()
        .ok_or(ServiceError::Internal)
}

/// Testo cercato come espressione regolare letterale (ogni carattere ASCII
/// non alfanumerico preceduto da `\`).
fn literal_regex(text: &str) -> String {
    let mut pattern = String::with_capacity(text.len() * 2);
    for c in text.chars() {
        if c.is_ascii() && !c.is_ascii_alphanumeric() && c != ' ' {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern
}

/// Elenco in ordine di `username`, al più `page.limit` voci dopo
/// `page.after`.
pub async fn list_users(
    _state: &AppState,
    tenant: &TenantContext,
    filter: UserFilter,
    page: PageRequest,
) -> Result<Page<UserView>, ServiceError> {
    let mut query = doc! {};
    if let Some(text) = super::non_empty(filter.q.map(|q| q.trim().to_string())) {
        let regex = bson::Regex {
            pattern: literal_regex(&text),
            options: "i".to_string(),
        };
        query.insert(
            "$or",
            vec![
                doc! { "username": regex.clone() },
                doc! { "display_name": regex.clone() },
                doc! { "email": regex },
            ],
        );
    }
    match filter.active {
        Some(true) => {
            query.insert("active", doc! { "$ne": false });
        }
        Some(false) => {
            query.insert("active", false);
        }
        None => {}
    }
    if let Some(role) = filter.role {
        let holders: Vec<String> = tenant
            .db
            .collection::<RoleAssignment>(ASSIGNMENTS_COLLECTION)
            .find(doc! { "role_slugs": &role })
            .await
            .map_err(ServiceError::internal)?
            .try_collect::<Vec<_>>()
            .await
            .map_err(ServiceError::internal)?
            .into_iter()
            .map(|assignment| assignment.user_id)
            .collect();
        query.insert("_id", doc! { "$in": holders });
    }
    if let Some(after) = page.after {
        query.insert("username", doc! { "$gt": after });
    }
    let limit = page.limit.max(1);
    let mut users: Vec<User> = tenant
        .db
        .collection::<User>(USERS_COLLECTION)
        .find(query)
        .sort(doc! { "username": 1 })
        .limit(i64::from(limit) + 1)
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    let more = users.len() > limit as usize;
    users.truncate(limit as usize);
    let next_after = if more {
        users.last().map(|user| user.username.clone())
    } else {
        None
    };
    Ok(Page {
        items: views(&tenant.db, users).await?,
        next_after,
    })
}

pub async fn get_user(
    _state: &AppState,
    tenant: &TenantContext,
    id: &str,
) -> Result<UserView, ServiceError> {
    view_of(&tenant.db, id).await
}

/// Azioni che chi agisce può fare su un utente, con le stesse regole delle
/// scritture (§6.3-§6.6): pannello e TUI mostrano solo queste. Non dice
/// nulla dell'ultimo gestore (§6.5), che si controlla solo scrivendo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UserActions {
    /// Nome ed email.
    pub edit: bool,
    /// Disattivazione e riattivazione.
    pub toggle_active: bool,
    pub delete: bool,
    pub reset_password: bool,
    pub set_roles: bool,
}

/// `actor` può scrivere utenti e ruoli (`Users: Scrittura` propria; la
/// piattaforma sì, con le sue eccezioni).
pub fn can_write(actor: &Actor) -> bool {
    require_writer(actor).is_ok()
}

/// [`UserActions`] di `actor` su ogni utente di `users`, nello stesso
/// ordine.
pub async fn user_actions(
    tenant: &TenantContext,
    actor: &Actor,
    users: &[UserView],
) -> Result<Vec<UserActions>, ServiceError> {
    if !can_write(actor) {
        return Ok(vec![UserActions::default(); users.len()]);
    }
    let roles = all_roles(&tenant.db).await?;
    let tenant_actor = matches!(actor, Actor::Tenant { .. });
    Ok(users
        .iter()
        .map(|user| {
            let within = require_within(actor, &levels_of(&user.roles, &roles)).is_ok();
            let other = forbid_self(actor, &user.id).is_ok();
            UserActions {
                edit: within && tenant_actor,
                toggle_active: within && other && tenant_actor,
                delete: within && other && tenant_actor,
                reset_password: within && other,
                set_roles: within && other,
            }
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Scrittura
// ---------------------------------------------------------------------------

/// Crea un utente attivo, locale, con la password da cambiare al primo
/// accesso. Un utente del tenant dà solo ruoli entro i propri livelli; la
/// piattaforma qualunque ruolo.
pub async fn create_user(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    new: NewUser,
) -> Result<CreatedUser, ServiceError> {
    require_writer(actor)?;
    validate_username(&new.username)?;
    let display_name = validate_display_name(&new.display_name)?;
    let email = validate_email(new.email)?;
    if let Some(password) = &new.password {
        validate_password("password", password)?;
    }
    let roles = all_roles(&tenant.db).await?;
    let slugs = resolve_roles(new.roles, &roles)?;
    require_grantable(actor, &slugs, &roles)?;
    if yggdrasil_auth::user::find_user_by_username(&tenant.db, &new.username)
        .await
        .map_err(ServiceError::internal)?
        .is_some()
    {
        return Err(ServiceError::Duplicate { field: "username" });
    }
    let generated_password = match new.password {
        Some(_) => None,
        None => Some(generate_password()),
    };
    let password_hash = match (&new.password, &generated_password) {
        (Some(password), _) | (None, Some(password)) => hash(password)?,
        (None, None) => return Err(ServiceError::Internal),
    };
    let now = DateTime::now();
    let user = User {
        user_id: uuid::Uuid::new_v4().to_string(),
        display_name,
        username: new.username,
        email,
        password_hash,
        created_at: now,
        cdr_path_view: None,
        active: true,
        auth_source: AuthSource::Local,
        must_change_password: true,
        updated_at: Some(now),
        last_login_at: None,
    };
    tenant
        .db
        .collection::<User>(USERS_COLLECTION)
        .insert_one(&user)
        .await
        .map_err(|error| {
            if is_duplicate(&error) {
                ServiceError::Duplicate { field: "username" }
            } else {
                ServiceError::internal(error)
            }
        })?;
    if let Err(error) =
        yggdrasil_acl::assign_roles(&state.mongo, &tenant.slug, &user.user_id, slugs).await
    {
        // Senza ruoli l'utente creato a metà non serve: si toglie.
        let _ = tenant
            .db
            .collection::<User>(USERS_COLLECTION)
            .delete_one(doc! { "_id": &user.user_id })
            .await;
        return Err(ServiceError::internal(error));
    }
    record_audit(state, tenant, actor, audit::USER_CREATE, &user.username).await;
    let view = view_of(&tenant.db, &user.user_id).await?;
    Ok(CreatedUser {
        user: view,
        generated_password,
    })
}

/// Livelli effettivi (senza breakglass) dell'utente `id`.
async fn user_levels(db: &Database, id: &str) -> Result<BTreeMap<Module, Level>, ServiceError> {
    let roles = all_roles(db).await?;
    Ok(levels_of(&assigned_slugs(db, id).await?, &roles))
}

/// Modifica nome, email e stato. La disattivazione chiude le sessioni e
/// non può toccare se stessi né l'ultimo gestore. Non per la piattaforma
/// (§6.6: crea utenti, assegna ruoli e reimposta password, niente altro).
/// Lettura dell'utente, regole e scrittura stanno nel blocco del tenant.
pub async fn update_user(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
    patch: UserPatch,
) -> Result<UserView, ServiceError> {
    if matches!(actor, Actor::Platform { .. }) {
        return Err(ServiceError::Forbidden);
    }
    require_writer(actor)?;
    if patch.active == Some(false) {
        forbid_self(actor, id)?;
    }
    let display_name = patch
        .display_name
        .as_deref()
        .map(validate_display_name)
        .transpose()?;
    let email = patch.email.map(validate_email).transpose()?;
    let users = tenant.db.collection::<Document>(USERS_COLLECTION);
    let (username, details_changed, state_change) = with_admin_lock(&tenant.db, async {
        let target = find_user(&tenant.db, id).await?;
        require_within(actor, &user_levels(&tenant.db, id).await?)?;
        let mut set = doc! { "updated_at": DateTime::now() };
        let mut unset = doc! {};
        let mut details_changed = false;
        if let Some(display_name) = display_name
            && display_name != target.display_name
        {
            set.insert("display_name", display_name);
            details_changed = true;
        }
        if let Some(email) = email
            && email != target.email
        {
            match email {
                Some(email) => {
                    set.insert("email", email);
                }
                None => {
                    unset.insert("email", "");
                }
            }
            details_changed = true;
        }
        let state_change = patch.active.filter(|active| *active != target.active);
        if let Some(active) = state_change {
            set.insert("active", active);
        }
        if !details_changed && state_change.is_none() {
            return Ok((target.username, false, None));
        }
        if state_change == Some(false) {
            guard_last_manager(
                &tenant.db,
                Change {
                    without_user: Some(id),
                    ..Default::default()
                },
            )
            .await?;
        }
        let mut update = doc! { "$set": set };
        if !unset.is_empty() {
            update.insert("$unset", unset);
        }
        users
            .update_one(doc! { "_id": id }, update)
            .await
            .map_err(ServiceError::internal)?;
        Ok((target.username, details_changed, state_change))
    })
    .await?;
    if details_changed {
        record_audit(state, tenant, actor, audit::USER_UPDATE, &username).await;
    }
    match state_change {
        Some(false) => {
            record_audit(state, tenant, actor, audit::USER_DISABLE, &username).await;
            delete_user_sessions(&tenant.db, id, None)
                .await
                .map_err(ServiceError::internal)?;
        }
        Some(true) => record_audit(state, tenant, actor, audit::USER_ENABLE, &username).await,
        None => {}
    }
    view_of(&tenant.db, id).await
}

/// Cancella l'utente con assegnazione, sessioni, contatti e scelte
/// personali, e toglie il legame all'interno rigenerando la configurazione.
/// Le voci d'audit restano. Non per la piattaforma (§6.6).
///
/// Utente e assegnazione si cancellano nel blocco del tenant, dopo aver
/// riletto l'utente e rifatto le regole; l'audit si scrive subito dopo.
/// Il resto (sessioni, legame dell'interno con la rigenerazione, dati
/// personali) è pulizia: un errore resta nel log e la cancellazione è
/// comunque riuscita (gli avanzi li toglie la pulizia degli orfani).
pub async fn delete_user(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
) -> Result<(), ServiceError> {
    if matches!(actor, Actor::Platform { .. }) {
        return Err(ServiceError::Forbidden);
    }
    require_writer(actor)?;
    forbid_self(actor, id)?;
    let username = with_admin_lock(&tenant.db, async {
        let target = find_user(&tenant.db, id).await?;
        require_within(actor, &user_levels(&tenant.db, id).await?)?;
        guard_last_manager(
            &tenant.db,
            Change {
                without_user: Some(id),
                ..Default::default()
            },
        )
        .await?;
        tenant
            .db
            .collection::<Document>(USERS_COLLECTION)
            .delete_one(doc! { "_id": id })
            .await
            .map_err(ServiceError::internal)?;
        tenant
            .db
            .collection::<Document>(ASSIGNMENTS_COLLECTION)
            .delete_one(doc! { "_id": id })
            .await
            .map_err(ServiceError::internal)?;
        Ok(target.username)
    })
    .await?;
    record_audit(state, tenant, actor, audit::USER_DELETE, &username).await;
    if let Err(error) = delete_user_sessions(&tenant.db, id, None).await {
        tracing::warn!("sessioni dell'utente cancellato {id} non chiuse: {error}");
    }
    match tenant
        .db
        .collection::<Document>(yggdrasil_telephony::extension::EXTENSIONS_COLLECTION)
        .find_one(doc! { "user_id": id })
        .projection(doc! { "_id": 1 })
        .await
    {
        Ok(Some(document)) => {
            if let Ok(number) = document.get_str("_id")
                && let Err(error) = super::extensions::set_user_link(
                    state,
                    tenant,
                    &actor.audit_name(),
                    number,
                    None,
                )
                .await
            {
                tracing::warn!(
                    "legame dell'interno {number} dell'utente cancellato {id} non tolto \
                     o configurazione non rigenerata: {error:?}"
                );
            }
        }
        Ok(None) => {}
        Err(error) => {
            tracing::warn!("interno dell'utente cancellato {id} non letto: {error}");
        }
    }
    if let Err(error) =
        yggdrasil_telephony::contacts::personal::purge_user_data(&tenant.db, id).await
    {
        tracing::warn!("dati personali dell'utente cancellato {id} non tolti: {error}");
    }
    Ok(())
}

/// Elenco di slug per l'audit (`nessuno` se vuoto).
fn slug_list(slugs: &[String]) -> String {
    if slugs.is_empty() {
        "nessuno".to_string()
    } else {
        slugs.join(", ")
    }
}

/// Sostituisce i ruoli dell'utente. Un utente del tenant aggiunge e toglie
/// solo ruoli entro i propri livelli, su utenti entro i propri livelli e mai
/// su se stesso; la piattaforma qualunque ruolo. Mai senza l'ultimo gestore.
/// Ruoli di prima, regole e scrittura stanno nel blocco del tenant: un ruolo
/// più forte dato nel frattempo da altri non si toglie in silenzio.
pub async fn set_user_roles(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
    roles: Vec<String>,
) -> Result<UserView, ServiceError> {
    require_writer(actor)?;
    forbid_self(actor, id)?;
    let (username, before, after) = with_admin_lock(&tenant.db, async {
        let target = find_user(&tenant.db, id).await?;
        let all = all_roles(&tenant.db).await?;
        let before = assigned_slugs(&tenant.db, id).await?;
        require_within(actor, &levels_of(&before, &all))?;
        let after = resolve_roles(roles, &all)?;
        let added = after.iter().filter(|slug| !before.contains(slug));
        let removed = before.iter().filter(|slug| !after.contains(slug));
        require_grantable(actor, added.chain(removed), &all)?;
        guard_last_manager(
            &tenant.db,
            Change {
                user_roles: Some((id, &after)),
                ..Default::default()
            },
        )
        .await?;
        yggdrasil_acl::assign_roles(&state.mongo, &tenant.slug, id, after.clone())
            .await
            .map_err(ServiceError::internal)?;
        Ok((target.username, before, after))
    })
    .await?;
    let subject = format!("{username}: {} → {}", slug_list(&before), slug_list(&after));
    record_audit(state, tenant, actor, audit::USER_ROLES, &subject).await;
    view_of(&tenant.db, id).await
}

/// Reimposta la password (scelta o, con `None`, generata): restituisce la
/// password generata, una volta sola. L'utente dovrà cambiarla al primo
/// accesso; tutte le sue sessioni si chiudono. Lettura dell'utente, regole
/// e scrittura stanno nel blocco del tenant (l'hash, lento, si calcola
/// prima).
pub async fn reset_password(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
    password: Option<String>,
) -> Result<Option<String>, ServiceError> {
    require_writer(actor)?;
    forbid_self(actor, id)?;
    if let Some(password) = &password {
        validate_password("password", password)?;
    }
    let generated = match password {
        Some(_) => None,
        None => Some(generate_password()),
    };
    let password_hash = match (&password, &generated) {
        (Some(password), _) | (None, Some(password)) => hash(password)?,
        (None, None) => return Err(ServiceError::Internal),
    };
    let username = with_admin_lock(&tenant.db, async {
        let target = find_user(&tenant.db, id).await?;
        require_within(actor, &user_levels(&tenant.db, id).await?)?;
        match target.auth_source {
            AuthSource::Local => {}
        }
        tenant
            .db
            .collection::<Document>(USERS_COLLECTION)
            .update_one(
                doc! { "_id": id },
                doc! { "$set": {
                    "password_hash": password_hash,
                    "must_change_password": true,
                    "updated_at": DateTime::now(),
                } },
            )
            .await
            .map_err(ServiceError::internal)?;
        Ok(target.username)
    })
    .await?;
    delete_user_sessions(&tenant.db, id, None)
        .await
        .map_err(ServiceError::internal)?;
    record_audit(state, tenant, actor, audit::USER_PASSWORD_RESET, &username).await;
    Ok(generated)
}

/// Cambio della propria password con la vecchia; chiude le altre sessioni
/// tranne quella di `keep_token` e toglie l'obbligo di cambio.
pub async fn change_own_password(
    state: &AppState,
    tenant: &TenantContext,
    user_id: &str,
    current: &str,
    new: &str,
    keep_token: &str,
) -> Result<(), ServiceError> {
    let user = find_user(&tenant.db, user_id).await?;
    match user.auth_source {
        AuthSource::Local => {}
    }
    let matches = yggdrasil_auth::verify_password(current, &user.password_hash)
        .map_err(ServiceError::internal)?;
    if !matches {
        return Err(invalid("current_password", "password attuale errata"));
    }
    validate_password("new_password", new)?;
    if new == current {
        return Err(invalid(
            "new_password",
            "la nuova password deve essere diversa da quella attuale",
        ));
    }
    let password_hash = hash(new)?;
    tenant
        .db
        .collection::<Document>(USERS_COLLECTION)
        .update_one(
            doc! { "_id": user_id },
            doc! { "$set": {
                "password_hash": password_hash,
                "must_change_password": false,
                "updated_at": DateTime::now(),
            } },
        )
        .await
        .map_err(ServiceError::internal)?;
    delete_user_sessions(&tenant.db, user_id, Some(keep_token))
        .await
        .map_err(ServiceError::internal)?;
    let actor = Actor::Tenant {
        user_id: user_id.to_string(),
        own: BTreeMap::new(),
        priority: 0,
    };
    record_audit(
        state,
        tenant,
        &actor,
        audit::USER_PASSWORD_CHANGE,
        &user.username,
    )
    .await;
    Ok(())
}

/// Profilo dell'utente della sessione con i permessi effettivi di ogni
/// modulo; il breakglass attivo vale `Scrittura` ovunque, come nella
/// guardia di rotta.
pub async fn me(
    state: &AppState,
    tenant: &TenantContext,
    user_id: &str,
) -> Result<MeView, ServiceError> {
    let user = view_of(&tenant.db, user_id).await?;
    let elevated = yggdrasil_acl::is_elevated(&state.mongo, user_id, &tenant.slug)
        .await
        .map_err(ServiceError::internal)?;
    let own = user_levels(&tenant.db, user_id).await?;
    let permissions = Module::ALL
        .into_iter()
        .map(|module| {
            let level = if elevated {
                Level::Scrittura
            } else {
                own.get(&module).copied().unwrap_or(Level::Nessuno)
            };
            (module, level)
        })
        .collect();
    Ok(MeView { user, permissions })
}

// ---------------------------------------------------------------------------
// Azioni mostrate (sola presentazione: ogni scrittura rifà i controlli)
// ---------------------------------------------------------------------------

/// Che cosa `actor` può fare su un utente, con le stesse regole delle
/// scritture di questo modulo (§6.3-§6.6). Serve a pannello e TUI per
/// mostrare solo le azioni che il servizio accetterebbe; non è un permesso:
/// ogni scrittura controlla di nuovo, nel blocco del tenant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UserActions {
    pub edit: bool,
    pub toggle_active: bool,
    pub delete: bool,
    pub reset_password: bool,
    pub set_roles: bool,
}

/// Azioni di `actor` su ognuno di `users` (una lettura dei ruoli in tutto).
pub async fn user_actions(
    tenant: &TenantContext,
    actor: &Actor,
    users: &[UserView],
) -> Result<Vec<UserActions>, ServiceError> {
    // La piattaforma crea, assegna ruoli e reimposta: niente altro (§6.6).
    if matches!(actor, Actor::Platform { .. }) {
        return Ok(users
            .iter()
            .map(|_| UserActions {
                reset_password: true,
                set_roles: true,
                ..UserActions::default()
            })
            .collect());
    }
    if require_writer(actor).is_err() {
        return Ok(users.iter().map(|_| UserActions::default()).collect());
    }
    let all = all_roles(&tenant.db).await?;
    Ok(users
        .iter()
        .map(|user| {
            let within = require_within(actor, &levels_of(&user.roles, &all)).is_ok();
            let other = forbid_self(actor, &user.id).is_ok();
            UserActions {
                edit: within,
                toggle_active: within && other,
                delete: within && other,
                reset_password: within && other,
                set_roles: within && other,
            }
        })
        .collect())
}

/// `actor` scrive su utenti e ruoli (`Users: Scrittura` propria, o la
/// piattaforma).
pub fn can_write(actor: &Actor) -> bool {
    require_writer(actor).is_ok()
}

/// Un ruolo con le voci `grants` si può concedere o togliere (§6.2).
pub fn can_grant(actor: &Actor, grants: &[yggdrasil_acl::GrantEntry]) -> bool {
    match actor {
        Actor::Platform { .. } => true,
        Actor::Tenant { own, .. } => grants_within(grants, own),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_passwords_use_the_alphabet() {
        let password = generate_password();
        assert_eq!(password.chars().count(), GENERATED_PASSWORD_LEN);
        assert!(password.bytes().all(|b| PASSWORD_ALPHABET.contains(&b)));
        assert_ne!(password, generate_password());
    }

    #[test]
    fn literal_regex_escapes_metacharacters() {
        assert_eq!(literal_regex("a.b*"), "a\\.b\\*");
        assert_eq!(literal_regex("Mario Rossi"), "Mario Rossi");
        assert_eq!(literal_regex("è"), "è");
    }
}
