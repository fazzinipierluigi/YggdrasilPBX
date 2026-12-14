//! Applicazioni del tenant e loro token (spec Fase 4, pezzo 2, §6-§8): chi
//! le gestisce, limiti, stato dei token e autenticazione del Bearer, una volta
//! sola per API v1, pannello e TUI.
//!
//! Le scritture che contano (creazione di applicazioni e token, con i loro
//! limiti) e quelle che leggono i permessi attuali dell'applicazione prima
//! di agire stanno nel blocco del tenant di `services::users`
//! (`ADMIN_LOCK_COLLECTION`): due richieste concorrenti non superano i
//! limiti né agiscono su permessi appena cambiati.
//!
//! Il valore del token e il segreto non finiscono mai in log, audit o
//! errori: escono solo in [`CreatedToken::value`].

use super::actor::Actor;
use super::page::{Page, PageRequest};
use super::users::{is_duplicate, literal_regex, record_audit, with_admin_lock};
use super::{ServiceError, audit};
use crate::tenant::{AppState, TenantContext};
use futures::TryStreamExt;
use mongodb::bson::{self, DateTime, Document, doc};
use mongodb::{Collection, Database};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;
use yggdrasil_acl::{GrantEntry, Level, Module, grantable_to_applications, grants_within};
use yggdrasil_auth::app_token::{
    APP_TOKENS_COLLECTION, APPLICATIONS_COLLECTION, AppTokenDoc, ApplicationDoc, generate_token,
    parse_token, token_prefix,
};
use yggdrasil_db::{TenantSlug, TenantStatus, get_tenant};

/// Stato di un token nella risorsa.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenStatus {
    Active,
    Expired,
    Revoked,
}

/// Token come lo vedono API, pannello e TUI: mai il valore né l'hash.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenView {
    pub id: String,
    pub label: Option<String>,
    /// `yggt_<slug>_<id>`.
    pub prefix: String,
    pub created_at: DateTime,
    pub created_by: String,
    pub expires_at: Option<DateTime>,
    pub last_used_at: Option<DateTime>,
    pub revoked_at: Option<DateTime>,
    pub status: TokenStatus,
}

/// Applicazione come la vedono API, pannello e TUI.
#[derive(Debug, Clone, PartialEq)]
pub struct ApplicationView {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// Tutti i moduli concedibili, nell'ordine di `Module::ALL`.
    pub grants: Vec<GrantEntry>,
    pub active: bool,
    pub created_at: DateTime,
    pub updated_at: DateTime,
    pub created_by: String,
    pub active_tokens: u32,
    pub last_used_at: Option<DateTime>,
    /// Solo nel dettaglio; vuoto nell'elenco.
    pub tokens: Vec<TokenView>,
}

/// Applicazione nuova.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewApplication {
    pub name: String,
    pub description: Option<String>,
    pub grants: Vec<GrantEntry>,
}

/// Campi da cambiare (assenti: invariati; `description: Some(None)` la
/// toglie).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplicationPatch {
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub grants: Option<Vec<GrantEntry>>,
    pub active: Option<bool>,
}

/// Filtri dell'elenco delle applicazioni.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplicationFilter {
    /// Testo cercato nel nome e nella descrizione.
    pub q: Option<String>,
    pub active: Option<bool>,
}

/// Token nuovo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewToken {
    pub label: Option<String>,
    pub expires_at: Option<DateTime>,
}

/// Esito della creazione di un token: il valore esce solo qui, una volta.
#[derive(Clone, PartialEq)]
pub struct CreatedToken {
    pub token: TokenView,
    pub value: String,
}

/// Senza il valore.
impl std::fmt::Debug for CreatedToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedToken")
            .field("token", &self.token)
            .field("value", &"<omesso>")
            .finish()
    }
}

/// Applicazione che fa la richiesta con un token valido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPrincipal {
    pub app_id: String,
    pub app_name: String,
    pub token_id: String,
    /// `yggt_<slug>_<id>`.
    pub prefix: String,
    pub expires_at: Option<DateTime>,
    pub grants: Vec<GrantEntry>,
}

/// Perché un Bearer non vale. `Expired`, `Revoked` e `Disabled` solo con il
/// segreto giusto, e portano l'id del token: anche questi rifiuti passano
/// dal limite di frequenza; ogni altro caso è `Unknown`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenRejection {
    Unknown,
    Expired { token_id: String },
    Revoked { token_id: String },
    Disabled { token_id: String },
    Internal,
}

/// Applicazioni al massimo per tenant (spec §6.4).
pub const MAX_APPLICATIONS: u64 = 100;
/// Token attivi (non revocati e non scaduti) al massimo per applicazione.
pub const MAX_ACTIVE_TOKENS: u64 = 5;
/// Lunghezza massima del nome di un'applicazione.
const MAX_NAME: usize = 60;
/// Lunghezza massima della descrizione.
const MAX_DESCRIPTION: usize = 200;
/// Lunghezza massima dell'etichetta di un token.
const MAX_LABEL: usize = 60;

// ---------------------------------------------------------------------------
// Regole (spec §6)
// ---------------------------------------------------------------------------

/// Livelli propri di chi scrive: solo un utente del tenant con
/// `Applications: Scrittura` dai propri ruoli (il breakglass non conta,
/// §6.1); la piattaforma non gestisce le applicazioni del tenant (§6.3).
fn require_writer(actor: &Actor) -> Result<&BTreeMap<Module, Level>, ServiceError> {
    match actor {
        Actor::Tenant { own, .. }
            if own
                .get(&Module::Applications)
                .copied()
                .unwrap_or(Level::Nessuno)
                >= Level::Scrittura =>
        {
            Ok(own)
        }
        _ => Err(ServiceError::Forbidden),
    }
}

/// Le voci `grants` sono entro i livelli propri (§6.3).
fn require_within(
    grants: &[GrantEntry],
    own: &BTreeMap<Module, Level>,
) -> Result<(), ServiceError> {
    if grants_within(grants, own) {
        Ok(())
    } else {
        Err(ServiceError::Forbidden)
    }
}

/// `actor` può scrivere le applicazioni (`Applications: Scrittura`
/// propria). Pannello e TUI mostrano le azioni solo con questo.
pub fn can_write(actor: &Actor) -> bool {
    require_writer(actor).is_ok()
}

/// `actor` può agire sull'applicazione (nome, sospensione, token,
/// cancellazione): scrittore e permessi dell'applicazione entro i suoi.
pub fn can_act_on(actor: &Actor, app: &ApplicationView) -> bool {
    require_writer(actor).is_ok_and(|own| grants_within(&app.grants, own))
}

/// Livello più alto di `module` che `actor` può concedere a
/// un'applicazione: il suo livello proprio se scrive le applicazioni,
/// altrimenti `Nessuno` (§6.3). Pannello e TUI spengono i livelli sopra.
pub fn max_grantable(actor: &Actor, module: Module) -> Level {
    require_writer(actor)
        .ok()
        .and_then(|own| own.get(&module).copied())
        .unwrap_or(Level::Nessuno)
}

// ---------------------------------------------------------------------------
// Validazione (spec §7.1, §8.2-§8.3)
// ---------------------------------------------------------------------------

fn invalid(field: &'static str, message: &str) -> ServiceError {
    ServiceError::Invalid {
        field,
        message: message.to_string(),
    }
}

/// Nome: 1-60 caratteri, senza spazi ai lati.
fn validate_name(name: &str) -> Result<String, ServiceError> {
    let trimmed = name.trim();
    if (1..=MAX_NAME).contains(&trimmed.chars().count()) {
        Ok(trimmed.to_string())
    } else {
        Err(invalid("name", "nome di 1-60 caratteri"))
    }
}

/// Descrizione facoltativa (vuota vale assente), al più 200 caratteri.
fn validate_description(description: Option<String>) -> Result<Option<String>, ServiceError> {
    match super::non_empty(description.map(|text| text.trim().to_string())) {
        Some(text) if text.chars().count() > MAX_DESCRIPTION => Err(invalid(
            "description",
            "descrizione di al più 200 caratteri",
        )),
        description => Ok(description),
    }
}

/// Un modulo al più una volta, mai `Users` né `Applications` (anche a
/// `Nessuno`); le voci `Nessuno` non si salvano (assente vale `Nessuno`).
fn validate_grants(grants: Vec<GrantEntry>) -> Result<Vec<GrantEntry>, ServiceError> {
    let mut seen = HashSet::new();
    for grant in &grants {
        if !grantable_to_applications(grant.module) {
            return Err(invalid(
                "grants",
                "Utenti e ruoli e Applicazioni non si concedono a un'applicazione",
            ));
        }
        if !seen.insert(grant.module) {
            return Err(invalid("grants", "un solo livello per modulo"));
        }
    }
    Ok(grants
        .into_iter()
        .filter(|grant| grant.level != Level::Nessuno)
        .collect())
}

/// Etichetta facoltativa (vuota vale assente), al più 60 caratteri.
fn validate_label(label: Option<String>) -> Result<Option<String>, ServiceError> {
    match super::non_empty(label.map(|text| text.trim().to_string())) {
        Some(text) if text.chars().count() > MAX_LABEL => {
            Err(invalid("label", "etichetta di al più 60 caratteri"))
        }
        label => Ok(label),
    }
}

/// Scadenza facoltativa, nel futuro.
fn validate_expires_at(expires_at: Option<DateTime>) -> Result<Option<DateTime>, ServiceError> {
    match expires_at {
        Some(at) if at <= DateTime::now() => {
            Err(invalid("expires_at", "la scadenza deve essere nel futuro"))
        }
        expires_at => Ok(expires_at),
    }
}

// ---------------------------------------------------------------------------
// Lettura
// ---------------------------------------------------------------------------

fn applications(db: &Database) -> Collection<ApplicationDoc> {
    db.collection(APPLICATIONS_COLLECTION)
}

fn tokens(db: &Database) -> Collection<AppTokenDoc> {
    db.collection(APP_TOKENS_COLLECTION)
}

async fn find_app(db: &Database, id: &str) -> Result<ApplicationDoc, ServiceError> {
    applications(db)
        .find_one(doc! { "_id": id })
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

/// Grant dell'applicazione (tutti i moduli concedibili, come in
/// [`ApplicationView::grants`]) con la sola lettura del documento: niente
/// token. `NotFound` se non c'è.
pub(crate) async fn application_grants(
    tenant: &TenantContext,
    id: &str,
) -> Result<Vec<GrantEntry>, ServiceError> {
    let app = find_app(&tenant.db, id).await?;
    Ok(full_grants(&app.grants))
}

/// Livello di ogni modulo concedibile, nell'ordine di `Module::ALL`.
fn full_grants(grants: &[GrantEntry]) -> Vec<GrantEntry> {
    Module::ALL
        .into_iter()
        .filter(|module| grantable_to_applications(*module))
        .map(|module| GrantEntry {
            module,
            level: grants
                .iter()
                .find(|grant| grant.module == module)
                .map_or(Level::Nessuno, |grant| grant.level),
        })
        .collect()
}

/// Stato del token adesso.
fn status_of(token: &AppTokenDoc, now: DateTime) -> TokenStatus {
    if token.revoked_at.is_some() {
        TokenStatus::Revoked
    } else if token.expires_at.is_some_and(|at| at <= now) {
        TokenStatus::Expired
    } else {
        TokenStatus::Active
    }
}

fn token_view(slug: &TenantSlug, token: AppTokenDoc, now: DateTime) -> TokenView {
    TokenView {
        status: status_of(&token, now),
        prefix: token_prefix(slug.as_str(), &token.id),
        id: token.id,
        label: token.label,
        created_at: token.created_at,
        created_by: token.created_by,
        expires_at: token.expires_at,
        last_used_at: token.last_used_at,
        revoked_at: token.revoked_at,
    }
}

fn app_view(
    app: ApplicationDoc,
    active_tokens: u32,
    last_used_at: Option<DateTime>,
    tokens: Vec<TokenView>,
) -> ApplicationView {
    ApplicationView {
        grants: full_grants(&app.grants),
        id: app.id,
        name: app.name,
        description: app.description,
        active: app.active,
        created_at: app.created_at,
        updated_at: app.updated_at,
        created_by: app.created_by,
        active_tokens,
        last_used_at,
        tokens,
    }
}

/// Filtro dei token attivi (non revocati e non scaduti) di `app_id`.
fn active_tokens_filter(app_id: &str, now: DateTime) -> Document {
    doc! {
        "app_id": app_id,
        "revoked_at": null,
        "$or": [ { "expires_at": null }, { "expires_at": { "$gt": now } } ],
    }
}

/// Dettaglio con tutti i token, dal più recente.
async fn detail(
    tenant: &TenantContext,
    app: ApplicationDoc,
) -> Result<ApplicationView, ServiceError> {
    let now = DateTime::now();
    let docs: Vec<AppTokenDoc> = tokens(&tenant.db)
        .find(doc! { "app_id": &app.id })
        .sort(doc! { "created_at": -1, "_id": 1 })
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    let views: Vec<TokenView> = docs
        .into_iter()
        .map(|token| token_view(&tenant.slug, token, now))
        .collect();
    let active = views
        .iter()
        .filter(|token| token.status == TokenStatus::Active)
        .count();
    let last_used_at = views.iter().filter_map(|token| token.last_used_at).max();
    Ok(app_view(
        app,
        u32::try_from(active).unwrap_or(u32::MAX),
        last_used_at,
        views,
    ))
}

/// Token attivi e ultimo uso di ogni applicazione di `ids`, con una sola
/// aggregazione su `app_tokens`.
async fn token_counts(
    db: &Database,
    ids: &[String],
) -> Result<HashMap<String, (u32, Option<DateTime>)>, ServiceError> {
    let now = DateTime::now();
    let active = doc! {
        "$and": [
            { "$eq": [ { "$ifNull": [ "$revoked_at", null ] }, null ] },
            { "$or": [
                { "$eq": [ { "$ifNull": [ "$expires_at", null ] }, null ] },
                { "$gt": [ "$expires_at", now ] },
            ] },
        ]
    };
    let pipeline = vec![
        doc! { "$match": { "app_id": { "$in": ids } } },
        doc! { "$group": {
            "_id": "$app_id",
            "active": { "$sum": { "$cond": [ active, 1, 0 ] } },
            "last_used_at": { "$max": "$last_used_at" },
        } },
    ];
    let rows: Vec<Document> = db
        .collection::<Document>(APP_TOKENS_COLLECTION)
        .aggregate(pipeline)
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let id = row.get_str("_id").ok()?.to_string();
            let active = match row.get("active") {
                Some(bson::Bson::Int32(n)) => u32::try_from(*n).unwrap_or(0),
                Some(bson::Bson::Int64(n)) => u32::try_from(*n).unwrap_or(0),
                _ => 0,
            };
            let last_used_at = row.get_datetime("last_used_at").ok().copied();
            Some((id, (active, last_used_at)))
        })
        .collect())
}

/// Elenco in ordine di nome, al più `page.limit` voci dopo `page.after`;
/// senza token (solo i conteggi).
pub async fn list_applications(
    _state: &AppState,
    tenant: &TenantContext,
    filter: ApplicationFilter,
    page: PageRequest,
) -> Result<Page<ApplicationView>, ServiceError> {
    let mut query = doc! {};
    if let Some(text) = super::non_empty(filter.q.map(|q| q.trim().to_string())) {
        let regex = bson::Regex {
            pattern: literal_regex(&text),
            options: "i".to_string(),
        };
        query.insert(
            "$or",
            vec![
                doc! { "name": regex.clone() },
                doc! { "description": regex },
            ],
        );
    }
    if let Some(active) = filter.active {
        query.insert("active", active);
    }
    if let Some(after) = page.after {
        query.insert("name", doc! { "$gt": after });
    }
    let limit = page.limit.max(1);
    let mut apps: Vec<ApplicationDoc> = applications(&tenant.db)
        .find(query)
        .sort(doc! { "name": 1 })
        .limit(i64::from(limit) + 1)
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    let more = apps.len() > limit as usize;
    apps.truncate(limit as usize);
    let next_after = if more {
        apps.last().map(|app| app.name.clone())
    } else {
        None
    };
    let ids: Vec<String> = apps.iter().map(|app| app.id.clone()).collect();
    let counts = token_counts(&tenant.db, &ids).await?;
    let items = apps
        .into_iter()
        .map(|app| {
            let (active, last_used_at) = counts.get(&app.id).copied().unwrap_or((0, None));
            app_view(app, active, last_used_at, Vec::new())
        })
        .collect();
    Ok(Page { items, next_after })
}

/// Dettaglio con i token (mai il valore né l'hash).
pub async fn get_application(
    _state: &AppState,
    tenant: &TenantContext,
    id: &str,
) -> Result<ApplicationView, ServiceError> {
    let app = find_app(&tenant.db, id).await?;
    detail(tenant, app).await
}

// ---------------------------------------------------------------------------
// Scrittura
// ---------------------------------------------------------------------------

/// Voci diverse da `Nessuno` per l'audit: `Modulo:Livello`, separate da
/// virgole (`nessuno` se non ce ne sono).
fn grants_summary(grants: &[GrantEntry]) -> String {
    let parts: Vec<String> = full_grants(grants)
        .into_iter()
        .filter(|grant| grant.level != Level::Nessuno)
        .map(|grant| format!("{:?}:{:?}", grant.module, grant.level))
        .collect();
    if parts.is_empty() {
        "nessuno".to_string()
    } else {
        parts.join(", ")
    }
}

/// Soggetto d'audit di un token: `<nome>: <id>` e l'etichetta.
fn token_subject(app_name: &str, token_id: &str, label: Option<&str>) -> String {
    match label {
        Some(label) => format!("{app_name}: {token_id} ({label})"),
        None => format!("{app_name}: {token_id}"),
    }
}

/// `Duplicate` sul nome se un'altra applicazione (diversa da `except`) lo
/// usa già.
async fn check_name_free(
    db: &Database,
    name: &str,
    except: Option<&str>,
) -> Result<(), ServiceError> {
    let mut query = doc! { "name": name };
    if let Some(id) = except {
        query.insert("_id", doc! { "$ne": id });
    }
    let taken = applications(db)
        .find_one(query)
        .await
        .map_err(ServiceError::internal)?
        .is_some();
    if taken {
        Err(ServiceError::Duplicate { field: "name" })
    } else {
        Ok(())
    }
}

fn map_duplicate(error: mongodb::error::Error) -> ServiceError {
    if is_duplicate(&error) {
        ServiceError::Duplicate { field: "name" }
    } else {
        ServiceError::internal(error)
    }
}

/// Crea un'applicazione attiva con permessi entro i livelli propri; al più
/// [`MAX_APPLICATIONS`] per tenant.
pub async fn create_application(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    new: NewApplication,
) -> Result<ApplicationView, ServiceError> {
    let own = require_writer(actor)?;
    let name = validate_name(&new.name)?;
    let description = validate_description(new.description)?;
    let grants = validate_grants(new.grants)?;
    require_within(&grants, own)?;
    let now = DateTime::now();
    let app = ApplicationDoc {
        id: uuid::Uuid::new_v4().to_string(),
        name,
        description,
        grants,
        active: true,
        created_at: now,
        updated_at: now,
        created_by: actor.audit_name(),
    };
    with_admin_lock(&tenant.db, async {
        let count = applications(&tenant.db)
            .count_documents(doc! {})
            .await
            .map_err(ServiceError::internal)?;
        if count >= MAX_APPLICATIONS {
            return Err(ServiceError::LimitReached {
                message: format!("al massimo {MAX_APPLICATIONS} applicazioni per tenant"),
            });
        }
        check_name_free(&tenant.db, &app.name, None).await?;
        applications(&tenant.db)
            .insert_one(&app)
            .await
            .map_err(map_duplicate)?;
        Ok(())
    })
    .await?;
    record_audit(state, tenant, actor, audit::APPLICATION_CREATE, &app.name).await;
    Ok(app_view(app, 0, None, Vec::new()))
}

/// Modifica nome, descrizione, permessi e stato. Le voci attuali devono
/// essere entro i livelli propri; se cambiano i permessi, anche quelle
/// nuove (§6.3).
pub async fn update_application(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
    patch: ApplicationPatch,
) -> Result<ApplicationView, ServiceError> {
    let own = require_writer(actor)?;
    let name = patch.name.as_deref().map(validate_name).transpose()?;
    let description = patch.description.map(validate_description).transpose()?;
    let grants = patch.grants.map(validate_grants).transpose()?;
    let (before, after) = with_admin_lock(&tenant.db, async {
        let before = find_app(&tenant.db, id).await?;
        require_within(&before.grants, own)?;
        if let Some(grants) = &grants {
            require_within(grants, own)?;
        }
        let mut after = before.clone();
        if let Some(name) = name {
            if name != before.name {
                check_name_free(&tenant.db, &name, Some(id)).await?;
            }
            after.name = name;
        }
        if let Some(description) = description {
            after.description = description;
        }
        if let Some(grants) = grants {
            after.grants = grants;
        }
        if let Some(active) = patch.active {
            after.active = active;
        }
        after.updated_at = DateTime::now();
        applications(&tenant.db)
            .replace_one(doc! { "_id": id }, &after)
            .await
            .map_err(map_duplicate)?;
        Ok((before, after))
    })
    .await?;

    let grants_changed = full_grants(&before.grants) != full_grants(&after.grants);
    if before.name != after.name || before.description != after.description || grants_changed {
        let mut subject = if before.name == after.name {
            after.name.clone()
        } else {
            format!("{} → {}", before.name, after.name)
        };
        if grants_changed {
            subject.push_str(&format!(
                "; {} → {}",
                grants_summary(&before.grants),
                grants_summary(&after.grants)
            ));
        }
        record_audit(state, tenant, actor, audit::APPLICATION_UPDATE, &subject).await;
    }
    if before.active != after.active {
        let action = if after.active {
            audit::APPLICATION_ENABLE
        } else {
            audit::APPLICATION_DISABLE
        };
        record_audit(state, tenant, actor, action, &after.name).await;
    }
    // Permessi o stato cambiati: le connessioni degli eventi rileggono.
    state
        .services
        .events()
        .credentials_changed(tenant.slug.as_str());
    detail(tenant, after).await
}

/// Cancella l'applicazione, tutti i suoi token, anche revocati (§7.2), e i
/// suoi webhook con le loro consegne.
pub async fn delete_application(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
) -> Result<(), ServiceError> {
    let own = require_writer(actor)?;
    let name = with_admin_lock(&tenant.db, async {
        let app = find_app(&tenant.db, id).await?;
        require_within(&app.grants, own)?;
        // Prima l'applicazione: un token rimasto senza applicazione non vale
        // più (`authenticate_token` risponde `Unknown`).
        applications(&tenant.db)
            .delete_one(doc! { "_id": id })
            .await
            .map_err(ServiceError::internal)?;
        tokens(&tenant.db)
            .delete_many(doc! { "app_id": id })
            .await
            .map_err(ServiceError::internal)?;
        // Poi i suoi webhook e le loro consegne (spec pezzo 9, §8.4).
        crate::webhooks::store::delete_for_application(&tenant.db, id).await?;
        Ok(app.name)
    })
    .await?;
    state
        .services
        .webhooks()
        .registry()
        .invalidate(tenant.slug.as_str());
    record_audit(state, tenant, actor, audit::APPLICATION_DELETE, &name).await;
    state
        .services
        .events()
        .credentials_changed(tenant.slug.as_str());
    Ok(())
}

/// Token nuovo dell'applicazione `app_id`: il valore esce solo qui. Al più
/// [`MAX_ACTIVE_TOKENS`] attivi per applicazione.
pub async fn create_token(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    app_id: &str,
    new: NewToken,
) -> Result<CreatedToken, ServiceError> {
    let own = require_writer(actor)?;
    let label = validate_label(new.label)?;
    let expires_at = validate_expires_at(new.expires_at)?;
    let (app_name, doc, value) = with_admin_lock(&tenant.db, async {
        let app = find_app(&tenant.db, app_id).await?;
        require_within(&app.grants, own)?;
        let now = DateTime::now();
        let active = tokens(&tenant.db)
            .count_documents(active_tokens_filter(app_id, now))
            .await
            .map_err(ServiceError::internal)?;
        if active >= MAX_ACTIVE_TOKENS {
            return Err(ServiceError::LimitReached {
                message: format!(
                    "al massimo {MAX_ACTIVE_TOKENS} token attivi per applicazione: revocarne uno"
                ),
            });
        }
        let generated = generate_token(&tenant.slug);
        let doc = AppTokenDoc {
            id: generated.id,
            app_id: app.id,
            label,
            secret_hash: generated.secret_hash,
            created_at: now,
            created_by: actor.audit_name(),
            expires_at,
            last_used_at: None,
            revoked_at: None,
            revoked_by: None,
        };
        tokens(&tenant.db)
            .insert_one(&doc)
            .await
            .map_err(ServiceError::internal)?;
        Ok((app.name, doc, generated.value))
    })
    .await?;
    let subject = token_subject(&app_name, &doc.id, doc.label.as_deref());
    record_audit(
        state,
        tenant,
        actor,
        audit::APPLICATION_TOKEN_CREATE,
        &subject,
    )
    .await;
    Ok(CreatedToken {
        token: token_view(&tenant.slug, doc, DateTime::now()),
        value,
    })
}

/// Revoca il token `token_id` dell'applicazione `app_id`; un token già
/// revocato resta com'è, senza voce d'audit nuova (§8.4).
pub async fn revoke_token(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    app_id: &str,
    token_id: &str,
) -> Result<(), ServiceError> {
    let own = require_writer(actor)?;
    let revoked = with_admin_lock(&tenant.db, async {
        let app = find_app(&tenant.db, app_id).await?;
        require_within(&app.grants, own)?;
        let token = tokens(&tenant.db)
            .find_one(doc! { "_id": token_id, "app_id": app_id })
            .await
            .map_err(ServiceError::internal)?
            .ok_or(ServiceError::NotFound)?;
        if token.revoked_at.is_some() {
            return Ok(None);
        }
        tokens(&tenant.db)
            .update_one(
                doc! { "_id": token_id, "revoked_at": null },
                doc! { "$set": {
                    "revoked_at": DateTime::now(),
                    "revoked_by": actor.audit_name(),
                } },
            )
            .await
            .map_err(ServiceError::internal)?;
        Ok(Some(token_subject(
            &app.name,
            &token.id,
            token.label.as_deref(),
        )))
    })
    .await?;
    if let Some(subject) = revoked {
        record_audit(
            state,
            tenant,
            actor,
            audit::APPLICATION_TOKEN_REVOKE,
            &subject,
        )
        .await;
        state
            .services
            .events()
            .credentials_changed(tenant.slug.as_str());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Bearer (spec §9.1, §9.3)
// ---------------------------------------------------------------------------

fn internal_rejection(error: impl std::fmt::Display) -> TokenRejection {
    tracing::warn!("lettura di un token delle applicazioni non riuscita: {error}");
    TokenRejection::Internal
}

/// Tenant e applicazione di un Bearer (forma, slug, tenant attivo,
/// documento, hash, poi revoca, scadenza, applicazione esistente e attiva).
/// `Expired`, `Revoked` e `Disabled` solo con il segreto giusto; ogni altro
/// rifiuto è `Unknown`. Niente cache: ogni richiesta rilegge il DB.
pub async fn authenticate_token(
    state: &AppState,
    raw: &str,
) -> Result<(TenantContext, AppPrincipal), TokenRejection> {
    let parsed = parse_token(raw).ok_or(TokenRejection::Unknown)?;
    let slug = TenantSlug::parse(parsed.slug).map_err(|_| TokenRejection::Unknown)?;
    let tenant = get_tenant(&state.mongo, &slug)
        .await
        .map_err(internal_rejection)?;
    if tenant.is_none_or(|tenant| tenant.status != TenantStatus::Active) {
        return Err(TokenRejection::Unknown);
    }
    let db = state.mongo.tenant(&slug);
    let token = tokens(&db)
        .find_one(doc! { "_id": parsed.id })
        .await
        .map_err(internal_rejection)?
        .ok_or(TokenRejection::Unknown)?;
    if !parsed.matches(&token.secret_hash) {
        return Err(TokenRejection::Unknown);
    }
    if token.revoked_at.is_some() {
        return Err(TokenRejection::Revoked { token_id: token.id });
    }
    if token.expires_at.is_some_and(|at| at <= DateTime::now()) {
        return Err(TokenRejection::Expired { token_id: token.id });
    }
    let app = applications(&db)
        .find_one(doc! { "_id": &token.app_id })
        .await
        .map_err(internal_rejection)?
        .ok_or(TokenRejection::Unknown)?;
    if !app.active {
        return Err(TokenRejection::Disabled { token_id: token.id });
    }
    let principal = AppPrincipal {
        prefix: token_prefix(slug.as_str(), &token.id),
        app_id: app.id,
        app_name: app.name,
        token_id: token.id,
        expires_at: token.expires_at,
        grants: app
            .grants
            .into_iter()
            .filter(|grant| grantable_to_applications(grant.module))
            .collect(),
    };
    Ok((TenantContext { slug, db }, principal))
}

/// Scrive `last_used_at` del token alla prima richiesta accettata e poi al
/// più una volta al minuto (§8.5). Un errore resta nel log: la richiesta
/// non fallisce per questo.
pub async fn touch_last_used(state: &AppState, tenant: &TenantContext, token_id: &str) {
    let due = match state.security.api_limits.lock() {
        Ok(mut limits) => limits.should_touch(token_id, Instant::now()),
        Err(poisoned) => poisoned.into_inner().should_touch(token_id, Instant::now()),
    };
    if !due {
        return;
    }
    if let Err(error) = tokens(&tenant.db)
        .update_one(
            doc! { "_id": token_id },
            doc! { "$set": { "last_used_at": DateTime::now() } },
        )
        .await
    {
        tracing::warn!("ultimo uso del token {token_id} non scritto: {error}");
    }
}
