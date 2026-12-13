//! Servizio dei token personali (Fase 4, pezzo 10): creazione, elenchi,
//! dettaglio, revoca, limiti, ciclo di vita con l'utente e lettura del
//! Bearer `yggp_…`, una volta sola per API v1, pannello e TUI.
//!
//! Conteggio e scrittura di un token nuovo stanno nel blocco del tenant di
//! `services::users` (`with_admin_lock`): due creazioni concorrenti non
//! superano i limiti. Ogni richiesta rilegge token, utente e ruoli: nessuna
//! cache.
//!
//! Il valore del token, il segreto e l'hash non compaiono mai in log, audit,
//! `Debug` o errori: il valore esce solo in [`CreatedPersonalToken::value`].
//! [`PersonalPrincipal`] porta l'id e il prefisso pubblico, niente altro.

use super::actor::Actor;
use super::applications::TokenStatus;
use super::page::{Page, PageRequest, join_key, split_key};
use super::users::{record_audit, require_within, require_writer, user_levels, with_admin_lock};
use super::{ServiceError, audit};
use crate::tenant::{AppState, TenantContext};
use futures::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc};
use mongodb::{Collection, Database};
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;
use yggdrasil_acl::{GrantEntry, Level, Module, grantable_to_personal_tokens};
use yggdrasil_auth::app_token::{TokenKind, generate_token_of, parse_token_of, token_prefix_of};
use yggdrasil_auth::personal_token::{PERSONAL_TOKENS_COLLECTION, PersonalTokenDoc};
use yggdrasil_auth::user::{USERS_COLLECTION, User};
use yggdrasil_db::{TenantSlug, TenantStatus, get_tenant};
use yggdrasil_telephony::extension::EXTENSIONS_COLLECTION;

/// Token personali attivi (non revocati, non scaduti) per utente.
pub const MAX_ACTIVE_PER_USER: u64 = 10;
/// Token personali attivi per tenant.
pub const MAX_ACTIVE_PER_TENANT: u64 = 500;
/// Durata massima di un token dalla creazione, in giorni.
pub const MAX_LIFETIME_DAYS: i64 = 366;
/// Lunghezza massima dell'etichetta, dopo il `trim`.
pub const MAX_LABEL: usize = 60;

/// Chi agisce con un token personale valido, riletto a ogni richiesta (spec
/// §11.2). `own` sono i livelli propri dell'utente dai ruoli assegnati
/// adesso, mai il breakglass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalPrincipal {
    pub user_id: String,
    pub username: String,
    pub token_id: String,
    /// Prefisso pubblico `yggp_<slug>_<id>`.
    pub prefix: String,
    pub expires_at: DateTime,
    /// `None`: il token segue l'utente; `Some`: al più queste voci.
    pub grants: Option<Vec<GrantEntry>>,
    pub own: BTreeMap<Module, Level>,
    pub me_access: bool,
    /// Numero del proprio interno (legato da `extensions.user_id`), se c'è.
    pub extension: Option<String>,
}

/// Perché un token personale non entra (spec §11.3). Il segreto sbagliato, il
/// tenant e l'utente cancellato sono tutti `Unknown`; i casi con `token_id`
/// valgono solo dopo il segreto giusto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersonalTokenRejection {
    Unknown,
    Expired { token_id: String },
    Revoked { token_id: String },
    UserDisabled { token_id: String },
    NotAllowed { token_id: String },
    PasswordChangeRequired { token_id: String },
    Internal,
}

/// Chiave del secchiello e del registro dell'ultimo uso in `ApiLimits` per un
/// token personale: `personal:<id>` (le chiavi dei token delle applicazioni
/// restano l'id nudo).
pub fn limit_key(token_id: &str) -> String {
    format!("personal:{token_id}")
}

/// Proprietario del token, come lo mostrano API, pannello e TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenOwner {
    pub id: String,
    pub username: String,
    pub display_name: String,
}

/// Token come lo vedono API, pannello e TUI: mai il valore né l'hash.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonalTokenView {
    pub id: String,
    pub label: Option<String>,
    /// `yggp_<slug>_<id>`.
    pub prefix: String,
    pub user: TokenOwner,
    /// `None`: «tutti i miei permessi»; `Some`: le voci sopra `Nessuno`
    /// nell'ordine di `Module::ALL`.
    pub grants: Option<Vec<GrantEntry>>,
    pub me_access: bool,
    pub created_at: DateTime,
    pub expires_at: DateTime,
    pub last_used_at: Option<DateTime>,
    pub revoked_at: Option<DateTime>,
    /// Nome d'attore di chi l'ha revocato.
    pub revoked_by: Option<String>,
    pub status: TokenStatus,
}

/// Perché un token non funzionerebbe adesso (§8.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnusableReason {
    Expired,
    Revoked,
    UserDisabled,
    NotAllowed,
    PasswordChangeRequired,
}

impl UnusableReason {
    /// Il codice della v1.
    pub fn as_str(self) -> &'static str {
        match self {
            UnusableReason::Expired => "expired",
            UnusableReason::Revoked => "revoked",
            UnusableReason::UserDisabled => "user_disabled",
            UnusableReason::NotAllowed => "not_allowed",
            UnusableReason::PasswordChangeRequired => "password_change_required",
        }
    }
}

/// Dettaglio: il token, se funzionerebbe adesso e i livelli effettivi.
#[derive(Debug, Clone, PartialEq)]
pub struct PersonalTokenDetail {
    pub token: PersonalTokenView,
    pub usable: bool,
    pub unusable_reason: Option<UnusableReason>,
    /// Livello effettivo di ogni modulo di `Module::ALL`, adesso (§7.2).
    pub permissions: Vec<(Module, Level)>,
}

/// Token nuovo. `grants: None`: tutti i miei permessi.
#[derive(Debug, Clone, PartialEq)]
pub struct NewPersonalToken {
    pub label: Option<String>,
    pub expires_at: DateTime,
    pub grants: Option<Vec<GrantEntry>>,
    pub me_access: bool,
}

/// Esito della creazione: il valore esce solo qui, una volta.
#[derive(Clone, PartialEq)]
pub struct CreatedPersonalToken {
    pub token: PersonalTokenView,
    pub value: String,
}

/// Senza il valore.
impl std::fmt::Debug for CreatedPersonalToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreatedPersonalToken")
            .field("token", &self.token)
            .field("value", &"<omesso>")
            .finish()
    }
}

impl PersonalPrincipal {
    /// Livello effettivo del token sul modulo (§7.2).
    pub fn level(&self, module: Module) -> Level {
        effective_level(self.grants.as_deref(), &self.own, module)
    }
}

// ---------------------------------------------------------------------------
// Regole (spec §6-§8)
// ---------------------------------------------------------------------------

fn level_of(own: &BTreeMap<Module, Level>, module: Module) -> Level {
    own.get(&module).copied().unwrap_or(Level::Nessuno)
}

/// Livello effettivo di un token sul modulo (§7.2): `Nessuno` se il modulo
/// non si concede ai token personali; il livello proprio dell'utente se
/// `grants` è `None`; altrimenti il minimo fra la voce (assente: `Nessuno`) e
/// il livello proprio. `own` sono i livelli dai ruoli assegnati adesso,
/// senza breakglass.
pub fn effective_level(
    grants: Option<&[GrantEntry]>,
    own: &BTreeMap<Module, Level>,
    module: Module,
) -> Level {
    if !grantable_to_personal_tokens(module) {
        return Level::Nessuno;
    }
    let own = level_of(own, module);
    match grants {
        None => own,
        Some(grants) => grants
            .iter()
            .find(|grant| grant.module == module)
            .map_or(Level::Nessuno, |grant| grant.level.min(own)),
    }
}

/// `actor` può creare token personali: un utente del tenant con
/// `PersonalTokens: Scrittura` dai propri ruoli (il breakglass non conta,
/// §6.1). Pannello e TUI mostrano la creazione solo con questo.
pub fn can_create(actor: &Actor) -> bool {
    match actor {
        Actor::Tenant { own, .. } => level_of(own, Module::PersonalTokens) >= Level::Scrittura,
        Actor::Platform { .. } => false,
    }
}

fn invalid(field: &'static str, message: &str) -> ServiceError {
    ServiceError::Invalid {
        field,
        message: message.to_string(),
    }
}

/// Etichetta facoltativa: 1-60 caratteri dopo il `trim`.
fn validate_label(label: Option<String>) -> Result<Option<String>, ServiceError> {
    let Some(label) = label else {
        return Ok(None);
    };
    let trimmed = label.trim();
    if (1..=MAX_LABEL).contains(&trimmed.chars().count()) {
        Ok(Some(trimmed.to_string()))
    } else {
        Err(invalid("label", "etichetta di 1-60 caratteri"))
    }
}

/// Scadenza nel futuro e al più [`MAX_LIFETIME_DAYS`] giorni dopo `now`
/// (§8.4).
pub fn validate_expires_at(expires_at: DateTime, now: DateTime) -> Result<DateTime, ServiceError> {
    let limit = now
        .timestamp_millis()
        .saturating_add(MAX_LIFETIME_DAYS * 86_400_000);
    if expires_at <= now {
        Err(invalid("expires_at", "la scadenza deve essere nel futuro"))
    } else if expires_at.timestamp_millis() > limit {
        Err(invalid(
            "expires_at",
            "la scadenza non può superare i 366 giorni",
        ))
    } else {
        Ok(expires_at)
    }
}

/// Permessi di un token nuovo (§7.1, §7.3): un modulo al più una volta,
/// mai quelli non concessi (anche a `Nessuno`), nessuna voce sopra i livelli
/// propri; le voci `Nessuno` si tolgono e il resto va nell'ordine di
/// `Module::ALL`. Un token che non apre niente (nessuna voce utile e senza
/// `me_access`) non serve.
pub fn validate_grants(
    grants: Option<Vec<GrantEntry>>,
    me_access: bool,
    own: &BTreeMap<Module, Level>,
) -> Result<Option<Vec<GrantEntry>>, ServiceError> {
    let Some(grants) = grants else {
        return Ok(None);
    };
    let mut seen = Vec::new();
    for grant in &grants {
        let label = grant.module.label_it();
        if !grantable_to_personal_tokens(grant.module) {
            return Err(invalid(
                "grants",
                &format!("{label}: modulo non concedibile a un token personale"),
            ));
        }
        if seen.contains(&grant.module) {
            return Err(invalid(
                "grants",
                &format!("{label}: un solo livello per modulo"),
            ));
        }
        seen.push(grant.module);
        if grant.level > level_of(own, grant.module) {
            return Err(invalid(
                "grants",
                &format!("{label}: livello sopra i tuoi permessi"),
            ));
        }
    }
    let useful: Vec<GrantEntry> = Module::ALL
        .into_iter()
        .filter_map(|module| {
            grants
                .iter()
                .find(|grant| grant.module == module && grant.level != Level::Nessuno)
                .copied()
        })
        .collect();
    if useful.is_empty() && !me_access {
        return Err(invalid(
            "grants",
            "il token non aprirebbe niente: scegliere almeno un permesso o i dati personali",
        ));
    }
    Ok(Some(useful))
}

// ---------------------------------------------------------------------------
// Lettura
// ---------------------------------------------------------------------------

fn collection(db: &Database) -> Collection<PersonalTokenDoc> {
    db.collection(PERSONAL_TOKENS_COLLECTION)
}

/// Stato del token adesso: revocato vince su scaduto.
fn status_of(token: &PersonalTokenDoc, now: DateTime) -> TokenStatus {
    if token.revoked_at.is_some() {
        TokenStatus::Revoked
    } else if token.expires_at <= now {
        TokenStatus::Expired
    } else {
        TokenStatus::Active
    }
}

fn owner_of(user: &User) -> TokenOwner {
    TokenOwner {
        id: user.user_id.clone(),
        username: user.username.clone(),
        display_name: user.display_name.clone(),
    }
}

/// Proprietario di un token il cui utente non c'è più (avanzo di una
/// pulizia non riuscita): solo l'id.
fn orphan_owner(user_id: &str) -> TokenOwner {
    TokenOwner {
        id: user_id.to_string(),
        username: user_id.to_string(),
        display_name: user_id.to_string(),
    }
}

fn view_of(
    slug: &TenantSlug,
    token: PersonalTokenDoc,
    owner: TokenOwner,
    now: DateTime,
) -> PersonalTokenView {
    PersonalTokenView {
        status: status_of(&token, now),
        prefix: token_prefix_of(TokenKind::Personal, slug.as_str(), &token.id),
        id: token.id,
        label: token.label,
        user: owner,
        grants: token.grants,
        me_access: token.me_access,
        created_at: token.created_at,
        expires_at: token.expires_at,
        last_used_at: token.last_used_at,
        revoked_at: token.revoked_at,
        revoked_by: token.revoked_by,
    }
}

async fn find_owner(db: &Database, user_id: &str) -> Result<Option<User>, ServiceError> {
    db.collection::<User>(USERS_COLLECTION)
        .find_one(doc! { "_id": user_id })
        .await
        .map_err(ServiceError::internal)
}

async fn owners_of(
    db: &Database,
    docs: &[PersonalTokenDoc],
) -> Result<HashMap<String, TokenOwner>, ServiceError> {
    let mut ids: Vec<&str> = docs.iter().map(|token| token.user_id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    let users: Vec<User> = db
        .collection::<User>(USERS_COLLECTION)
        .find(doc! { "_id": { "$in": ids } })
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    Ok(users
        .iter()
        .map(|user| (user.user_id.clone(), owner_of(user)))
        .collect())
}

/// Condizione sullo stato (§12.2); `None` per «tutti».
fn status_filter(status: Option<&str>, now: DateTime) -> Result<Option<Document>, ServiceError> {
    Ok(match status {
        None => None,
        Some("active") => Some(doc! { "revoked_at": null, "expires_at": { "$gt": now } }),
        Some("expired") => Some(doc! { "revoked_at": null, "expires_at": { "$lte": now } }),
        Some("revoked") => Some(doc! { "revoked_at": { "$ne": null } }),
        Some(_) => {
            return Err(invalid(
                "status",
                "stato non valido: active, expired o revoked",
            ));
        }
    })
}

/// Pagina dal più recente, con `base` come filtro di partenza.
async fn list_page(
    tenant: &TenantContext,
    base: Document,
    status: Option<String>,
    request: PageRequest,
) -> Result<Page<PersonalTokenView>, ServiceError> {
    let now = DateTime::now();
    let mut conditions = vec![base];
    conditions.extend(status_filter(status.as_deref(), now)?);
    if let Some(after) = &request.after {
        let (created, id) = split_key(after)
            .and_then(|(created, id)| Some((created.parse::<i64>().ok()?, id)))
            .ok_or_else(super::page::invalid_cursor)?;
        let created = DateTime::from_millis(created);
        conditions.push(doc! { "$or": [
            { "created_at": { "$lt": created } },
            { "created_at": created, "_id": { "$lt": id } },
        ] });
    }
    let limit = request.limit.max(1) as usize;
    let mut docs: Vec<PersonalTokenDoc> = collection(&tenant.db)
        .find(doc! { "$and": conditions })
        .sort(doc! { "created_at": -1, "_id": -1 })
        .limit(i64::try_from(limit + 1).unwrap_or(i64::MAX))
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    let more = docs.len() > limit;
    docs.truncate(limit);
    let next_after = if more {
        docs.last()
            .map(|token| join_key(&token.created_at.timestamp_millis().to_string(), &token.id))
    } else {
        None
    };
    let owners = owners_of(&tenant.db, &docs).await?;
    let items = docs
        .into_iter()
        .map(|token| {
            let owner = owners
                .get(&token.user_id)
                .cloned()
                .unwrap_or_else(|| orphan_owner(&token.user_id));
            view_of(&tenant.slug, token, owner, now)
        })
        .collect();
    Ok(Page { items, next_after })
}

/// I token dell'utente `user_id`, dal più recente. `status`: `active`,
/// `expired` o `revoked` (altro: `Invalid` su `status`).
pub async fn list_own(
    _state: &AppState,
    tenant: &TenantContext,
    user_id: &str,
    status: Option<String>,
    page: PageRequest,
) -> Result<Page<PersonalTokenView>, ServiceError> {
    list_page(tenant, doc! { "user_id": user_id }, status, page).await
}

/// I token del tenant, dal più recente, di un solo utente con `user_id`
/// (un id sconosciuto dà una pagina vuota).
pub async fn list_tenant(
    _state: &AppState,
    tenant: &TenantContext,
    user_id: Option<String>,
    status: Option<String>,
    page: PageRequest,
) -> Result<Page<PersonalTokenView>, ServiceError> {
    let base = match user_id {
        Some(user_id) => doc! { "user_id": user_id },
        None => doc! {},
    };
    list_page(tenant, base, status, page).await
}

/// Perché il token non funzionerebbe adesso, nell'ordine di `authenticate`.
fn unusable_reason(
    token: &PersonalTokenDoc,
    user: &User,
    own: &BTreeMap<Module, Level>,
    now: DateTime,
) -> Option<UnusableReason> {
    if token.revoked_at.is_some() {
        Some(UnusableReason::Revoked)
    } else if token.expires_at <= now {
        Some(UnusableReason::Expired)
    } else if !user.active {
        Some(UnusableReason::UserDisabled)
    } else if user.must_change_password {
        Some(UnusableReason::PasswordChangeRequired)
    } else if level_of(own, Module::PersonalTokens) < Level::Scrittura {
        Some(UnusableReason::NotAllowed)
    } else {
        None
    }
}

/// Il dettaglio. Un token orfano (utente cancellato, pulizia non riuscita)
/// c'è come nell'elenco, con [`orphan_owner`]: nessun permesso e, se non è
/// già revocato o scaduto, `user_disabled`, come un utente che non entra più.
async fn detail_of(
    tenant: &TenantContext,
    token: PersonalTokenDoc,
) -> Result<PersonalTokenDetail, ServiceError> {
    let now = DateTime::now();
    let (owner, own, unusable_reason) = match find_owner(&tenant.db, &token.user_id).await? {
        Some(user) => {
            let own = user_levels(&tenant.db, &token.user_id).await?;
            let reason = unusable_reason(&token, &user, &own, now);
            (owner_of(&user), own, reason)
        }
        None => {
            let reason = if token.revoked_at.is_some() {
                UnusableReason::Revoked
            } else if token.expires_at <= now {
                UnusableReason::Expired
            } else {
                UnusableReason::UserDisabled
            };
            (orphan_owner(&token.user_id), BTreeMap::new(), Some(reason))
        }
    };
    let permissions = Module::ALL
        .into_iter()
        .map(|module| {
            (
                module,
                effective_level(token.grants.as_deref(), &own, module),
            )
        })
        .collect();
    Ok(PersonalTokenDetail {
        token: view_of(&tenant.slug, token, owner, now),
        usable: unusable_reason.is_none(),
        unusable_reason,
        permissions,
    })
}

/// Dettaglio di un token dell'utente `user_id`; `NotFound` per quello di
/// altri o inesistente.
pub async fn get_own(
    _state: &AppState,
    tenant: &TenantContext,
    user_id: &str,
    token_id: &str,
) -> Result<PersonalTokenDetail, ServiceError> {
    let token = collection(&tenant.db)
        .find_one(doc! { "_id": token_id, "user_id": user_id })
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    detail_of(tenant, token).await
}

/// Dettaglio di un token qualunque del tenant (amministratore).
pub async fn get_any(
    _state: &AppState,
    tenant: &TenantContext,
    token_id: &str,
) -> Result<PersonalTokenDetail, ServiceError> {
    detail_of(tenant, find_token(&tenant.db, token_id).await?).await
}

async fn find_token(db: &Database, token_id: &str) -> Result<PersonalTokenDoc, ServiceError> {
    collection(db)
        .find_one(doc! { "_id": token_id })
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

// ---------------------------------------------------------------------------
// Scrittura
// ---------------------------------------------------------------------------

/// Soggetto d'audit di un token: `<utente>: <id>` e l'etichetta.
fn token_subject(username: &str, token_id: &str, label: Option<&str>) -> String {
    match label {
        Some(label) => format!("{username}: {token_id} ({label})"),
        None => format!("{username}: {token_id}"),
    }
}

/// Permessi per l'audit: `tutti` o `Modulo: Livello, …` (`nessuno` se la
/// lista è vuota).
fn grants_summary(grants: Option<&[GrantEntry]>) -> String {
    match grants {
        None => "tutti".to_string(),
        Some([]) => "nessuno".to_string(),
        Some(grants) => grants
            .iter()
            .map(|grant| format!("{:?}: {:?}", grant.module, grant.level))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// Filtro dei token attivi (non revocati e non scaduti), di tutti o di un
/// utente.
fn active_filter(user_id: Option<&str>, now: DateTime) -> Document {
    let mut filter = doc! { "revoked_at": null, "expires_at": { "$gt": now } };
    if let Some(user_id) = user_id {
        filter.insert("user_id", user_id);
    }
    filter
}

/// Crea un token dell'attore. Ordine dei controlli (§8.4): permesso proprio
/// (`Forbidden`), corpo (`Invalid`), utente riletto (`Forbidden` se manca, è
/// disattivato o deve cambiare la password), limiti (`LimitReached`),
/// scrittura; rilettura, limiti e scrittura stanno nel blocco del tenant. Il valore esce solo
/// in [`CreatedPersonalToken::value`].
pub async fn create_token(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    new: NewPersonalToken,
) -> Result<CreatedPersonalToken, ServiceError> {
    let Actor::Tenant { user_id, own, .. } = actor else {
        return Err(ServiceError::Forbidden);
    };
    if !can_create(actor) {
        return Err(ServiceError::Forbidden);
    }
    let label = validate_label(new.label)?;
    let expires_at = validate_expires_at(new.expires_at, DateTime::now())?;
    let grants = validate_grants(new.grants, new.me_access, own)?;
    let (user, doc, value) = with_admin_lock(&tenant.db, async {
        // L'utente si rilegge nel blocco: una reimpostazione della password
        // (o una disattivazione) scrive nello stesso blocco, quindi o la
        // creazione la precede e la revoca di massa che segue prende anche
        // questo token, o la segue e vede l'obbligo (§9).
        let user = find_owner(&tenant.db, user_id)
            .await?
            .ok_or(ServiceError::Forbidden)?;
        if !user.active || user.must_change_password {
            return Err(ServiceError::Forbidden);
        }
        let now = DateTime::now();
        let mine = collection(&tenant.db)
            .count_documents(active_filter(Some(user_id), now))
            .await
            .map_err(ServiceError::internal)?;
        if mine >= MAX_ACTIVE_PER_USER {
            return Err(ServiceError::LimitReached {
                message: format!(
                    "al massimo {MAX_ACTIVE_PER_USER} token personali attivi: revocarne uno"
                ),
            });
        }
        let all = collection(&tenant.db)
            .count_documents(active_filter(None, now))
            .await
            .map_err(ServiceError::internal)?;
        if all >= MAX_ACTIVE_PER_TENANT {
            return Err(ServiceError::LimitReached {
                message: format!(
                    "al massimo {MAX_ACTIVE_PER_TENANT} token personali attivi per tenant"
                ),
            });
        }
        let generated = generate_token_of(TokenKind::Personal, &tenant.slug);
        let doc = PersonalTokenDoc {
            id: generated.id,
            user_id: user_id.clone(),
            label,
            secret_hash: generated.secret_hash,
            grants,
            me_access: new.me_access,
            created_at: now,
            expires_at,
            last_used_at: None,
            revoked_at: None,
            revoked_by: None,
        };
        collection(&tenant.db)
            .insert_one(&doc)
            .await
            .map_err(ServiceError::internal)?;
        Ok((user, doc, generated.value))
    })
    .await?;
    let expires = doc
        .expires_at
        .try_to_rfc3339_string()
        .unwrap_or_else(|_| doc.expires_at.timestamp_millis().to_string());
    let subject = format!(
        "{}; permessi: {}; me_access: {}; scadenza: {expires}",
        token_subject(&user.username, &doc.id, doc.label.as_deref()),
        grants_summary(doc.grants.as_deref()),
        doc.me_access,
    );
    record_audit(state, tenant, actor, audit::PERSONAL_TOKEN_CREATE, &subject).await;
    Ok(CreatedPersonalToken {
        token: view_of(&tenant.slug, doc, owner_of(&user), DateTime::now()),
        value,
    })
}

/// Segna il token revocato da `by` se non lo è già: `true` se questa
/// chiamata l'ha revocato (audit e avviso solo allora).
async fn mark_revoked(db: &Database, token_id: &str, by: &str) -> Result<bool, ServiceError> {
    let result = collection(db)
        .update_one(
            doc! { "_id": token_id, "revoked_at": null },
            doc! { "$set": { "revoked_at": DateTime::now(), "revoked_by": by } },
        )
        .await
        .map_err(ServiceError::internal)?;
    Ok(result.modified_count == 1)
}

/// Revoca `token` per conto di `actor`; già revocato: niente.
async fn revoke_doc(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    token: &PersonalTokenDoc,
) -> Result<(), ServiceError> {
    if !mark_revoked(&tenant.db, &token.id, &actor.audit_name()).await? {
        return Ok(());
    }
    let username = match find_owner(&tenant.db, &token.user_id).await {
        Ok(Some(user)) => user.username,
        _ => token.user_id.clone(),
    };
    let subject = token_subject(&username, &token.id, token.label.as_deref());
    record_audit(state, tenant, actor, audit::PERSONAL_TOKEN_REVOKE, &subject).await;
    state
        .services
        .events()
        .credentials_changed(tenant.slug.as_str());
    Ok(())
}

/// Revoca un token proprio: di altri, inesistente o senza utente del tenant
/// come attore, `NotFound`. Già revocato: niente audit; scaduto: si revoca.
pub async fn revoke_own(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    token_id: &str,
) -> Result<(), ServiceError> {
    let Actor::Tenant { user_id, .. } = actor else {
        return Err(ServiceError::NotFound);
    };
    let token = collection(&tenant.db)
        .find_one(doc! { "_id": token_id, "user_id": user_id })
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    revoke_doc(state, tenant, actor, &token).await
}

/// Revoca il token di un altro: prima il token (`NotFound`), poi
/// `Users: Scrittura` propria e livelli del proprietario entro i propri
/// (§6.2), altrimenti `Forbidden`.
pub async fn revoke_as_admin(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    token_id: &str,
) -> Result<(), ServiceError> {
    let token = find_token(&tenant.db, token_id).await?;
    require_writer(actor)?;
    require_within(actor, &user_levels(&tenant.db, &token.user_id).await?)?;
    revoke_doc(state, tenant, actor, &token).await
}

/// Per ogni token di `tokens`, se `actor` può revocarlo (la regola di
/// [`revoke_as_admin`]): per pannello e TUI. Un errore di lettura vale
/// «no».
pub async fn admin_revoke_allowed(
    tenant: &TenantContext,
    actor: &Actor,
    tokens: &[PersonalTokenView],
) -> Vec<bool> {
    if require_writer(actor).is_err() {
        return vec![false; tokens.len()];
    }
    let mut by_owner: HashMap<&str, bool> = HashMap::new();
    let mut allowed = Vec::with_capacity(tokens.len());
    for token in tokens {
        let owner = token.user.id.as_str();
        let ok = match by_owner.get(owner) {
            Some(ok) => *ok,
            None => {
                let ok = match user_levels(&tenant.db, owner).await {
                    Ok(levels) => require_within(actor, &levels).is_ok(),
                    Err(_) => false,
                };
                by_owner.insert(owner, ok);
                ok
            }
        };
        allowed.push(ok);
    }
    allowed
}

/// Revoca tutti i token non revocati dell'utente (reimpostazione della
/// password): restituisce quanti; con almeno uno scrive una voce
/// `personal_token.revoke_all`. Un errore resta nel log e torna a chi
/// chiama, che lo propaga: l'amministratore ripete la reimpostazione,
/// idempotente sui token. L'avviso sul bus lo dà chi chiama.
pub(crate) async fn revoke_all_of_user(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    user_id: &str,
    username: &str,
) -> Result<u64, ServiceError> {
    let result = collection(&tenant.db)
        .update_many(
            doc! { "user_id": user_id, "revoked_at": null },
            doc! { "$set": { "revoked_at": DateTime::now(), "revoked_by": actor.audit_name() } },
        )
        .await;
    let count = match result {
        Ok(result) => result.modified_count,
        Err(error) => {
            tracing::warn!("token personali dell'utente {user_id} non revocati: {error}");
            return Err(ServiceError::internal(error));
        }
    };
    if count >= 1 {
        let subject = format!("{username}: {count} token");
        record_audit(
            state,
            tenant,
            actor,
            audit::PERSONAL_TOKEN_REVOKE_ALL,
            &subject,
        )
        .await;
    }
    Ok(count)
}

/// Cancella tutti i token dell'utente (cancellazione dell'utente): quanti.
/// Un errore resta nel log e dà 0: un token senza utente non funziona
/// comunque (§11.2).
pub(crate) async fn delete_all_of_user(tenant: &TenantContext, user_id: &str) -> u64 {
    match collection(&tenant.db)
        .delete_many(doc! { "user_id": user_id })
        .await
    {
        Ok(result) => result.deleted_count,
        Err(error) => {
            tracing::warn!("token personali dell'utente cancellato {user_id} non tolti: {error}");
            0
        }
    }
}

// ---------------------------------------------------------------------------
// Bearer (spec §11.2)
// ---------------------------------------------------------------------------

fn internal_rejection(error: impl std::fmt::Debug) -> PersonalTokenRejection {
    tracing::warn!("lettura di un token personale non riuscita: {error:?}");
    PersonalTokenRejection::Internal
}

/// Tenant e utente di un Bearer `yggp_…`, nell'ordine del §11.2: forma,
/// slug, tenant attivo, documento, hash, poi revoca, scadenza, utente
/// (assente: `Unknown`), utente attivo, senza obbligo di cambio password,
/// `PersonalTokens: Scrittura` propria e interno legato. I rifiuti dopo
/// l'hash portano l'id del token. Niente cache: ogni richiesta rilegge il DB.
pub async fn authenticate(
    state: &AppState,
    raw: &str,
) -> Result<(TenantContext, PersonalPrincipal), PersonalTokenRejection> {
    let parsed = parse_token_of(TokenKind::Personal, raw).ok_or(PersonalTokenRejection::Unknown)?;
    let slug = TenantSlug::parse(parsed.slug).map_err(|_| PersonalTokenRejection::Unknown)?;
    let tenant = get_tenant(&state.mongo, &slug)
        .await
        .map_err(internal_rejection)?;
    if tenant.is_none_or(|tenant| tenant.status != TenantStatus::Active) {
        return Err(PersonalTokenRejection::Unknown);
    }
    let db = state.mongo.tenant(&slug);
    let token = collection(&db)
        .find_one(doc! { "_id": parsed.id })
        .await
        .map_err(internal_rejection)?
        .ok_or(PersonalTokenRejection::Unknown)?;
    if !parsed.matches(&token.secret_hash) {
        return Err(PersonalTokenRejection::Unknown);
    }
    let token_id = token.id.clone();
    if token.revoked_at.is_some() {
        return Err(PersonalTokenRejection::Revoked { token_id });
    }
    if token.expires_at <= DateTime::now() {
        return Err(PersonalTokenRejection::Expired { token_id });
    }
    let user = db
        .collection::<User>(USERS_COLLECTION)
        .find_one(doc! { "_id": &token.user_id })
        .await
        .map_err(internal_rejection)?
        .ok_or(PersonalTokenRejection::Unknown)?;
    if !user.active {
        return Err(PersonalTokenRejection::UserDisabled { token_id });
    }
    if user.must_change_password {
        return Err(PersonalTokenRejection::PasswordChangeRequired { token_id });
    }
    let own = user_levels(&db, &user.user_id)
        .await
        .map_err(internal_rejection)?;
    if level_of(&own, Module::PersonalTokens) < Level::Scrittura {
        return Err(PersonalTokenRejection::NotAllowed { token_id });
    }
    let extension = db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .find_one(doc! { "user_id": &user.user_id })
        .projection(doc! { "_id": 1 })
        .await
        .map_err(internal_rejection)?
        .and_then(|document| document.get_str("_id").ok().map(str::to_string));
    let principal = PersonalPrincipal {
        prefix: token_prefix_of(TokenKind::Personal, slug.as_str(), &token.id),
        user_id: user.user_id,
        username: user.username,
        token_id: token.id,
        expires_at: token.expires_at,
        grants: token.grants,
        own,
        me_access: token.me_access,
        extension,
    };
    Ok((TenantContext { slug, db }, principal))
}

/// Scrive `last_used_at` del token alla prima richiesta accettata e poi al
/// più una volta al minuto (§8.6), con la chiave [`limit_key`]. Un errore
/// resta nel log: la richiesta non fallisce per questo.
pub async fn touch_last_used(state: &AppState, tenant: &TenantContext, token_id: &str) {
    let key = limit_key(token_id);
    let due = match state.security.api_limits.lock() {
        Ok(mut limits) => limits.should_touch(&key, Instant::now()),
        Err(poisoned) => poisoned.into_inner().should_touch(&key, Instant::now()),
    };
    if !due {
        return;
    }
    if let Err(error) = collection(&tenant.db)
        .update_one(
            doc! { "_id": token_id },
            doc! { "$set": { "last_used_at": DateTime::now() } },
        )
        .await
    {
        tracing::warn!("ultimo uso del token personale {token_id} non scritto: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::ServiceError;
    use crate::services::actor::Actor;
    use crate::services::applications::TokenStatus;

    fn grant(module: Module, level: Level) -> GrantEntry {
        GrantEntry { module, level }
    }

    fn own(entries: &[(Module, Level)]) -> BTreeMap<Module, Level> {
        entries.iter().copied().collect()
    }

    #[test]
    fn limit_key_is_prefixed() {
        assert_eq!(limit_key("0123456789abcdef"), "personal:0123456789abcdef");
    }

    #[test]
    fn effective_level_rules() {
        let own = own(&[
            (Module::Contacts, Level::Lettura),
            (Module::Cdr, Level::Scrittura),
            (Module::Users, Level::Scrittura),
            (Module::Applications, Level::Scrittura),
            (Module::PersonalTokens, Level::Scrittura),
        ]);
        // `None` segue i livelli propri.
        assert_eq!(
            effective_level(None, &own, Module::Contacts),
            Level::Lettura
        );
        assert_eq!(effective_level(None, &own, Module::Cdr), Level::Scrittura);
        assert_eq!(effective_level(None, &own, Module::Trunks), Level::Nessuno);
        // Lista: il minimo; voce assente vale `Nessuno`.
        let list = [
            grant(Module::Contacts, Level::Scrittura),
            grant(Module::Cdr, Level::Elenco),
        ];
        assert_eq!(
            effective_level(Some(&list), &own, Module::Contacts),
            Level::Lettura
        );
        assert_eq!(
            effective_level(Some(&list), &own, Module::Cdr),
            Level::Elenco
        );
        assert_eq!(
            effective_level(Some(&list), &own, Module::Trunks),
            Level::Nessuno
        );
        // Voce sopra i livelli propri dopo un ruolo perso: vale `own`.
        let lost = [grant(Module::Trunks, Level::Scrittura)];
        assert_eq!(
            effective_level(Some(&lost), &own, Module::Trunks),
            Level::Nessuno
        );
        // Mai concessi: `Nessuno` anche con `own` `Scrittura`.
        let forced = [
            grant(Module::Users, Level::Scrittura),
            grant(Module::Applications, Level::Scrittura),
            grant(Module::PersonalTokens, Level::Scrittura),
        ];
        for module in [Module::Users, Module::Applications, Module::PersonalTokens] {
            assert_eq!(effective_level(None, &own, module), Level::Nessuno);
            assert_eq!(effective_level(Some(&forced), &own, module), Level::Nessuno);
        }
    }

    fn principal(grants: Option<Vec<GrantEntry>>) -> PersonalPrincipal {
        PersonalPrincipal {
            user_id: "u1".to_string(),
            username: "mario".to_string(),
            token_id: "0123456789abcdef".to_string(),
            prefix: "yggp_acme_0123456789abcdef".to_string(),
            expires_at: DateTime::now(),
            grants,
            own: own(&[(Module::Contacts, Level::Scrittura)]),
            me_access: true,
            extension: None,
        }
    }

    #[test]
    fn principal_level_uses_the_same_rule() {
        let all = principal(None);
        assert_eq!(all.level(Module::Contacts), Level::Scrittura);
        assert_eq!(all.level(Module::Users), Level::Nessuno);
        let subset = principal(Some(vec![grant(Module::Contacts, Level::Elenco)]));
        assert_eq!(subset.level(Module::Contacts), Level::Elenco);
        assert_eq!(subset.level(Module::Cdr), Level::Nessuno);
    }

    fn invalid_field(result: Result<impl std::fmt::Debug, ServiceError>) -> &'static str {
        match result {
            Err(ServiceError::Invalid { field, .. }) => field,
            other => panic!("atteso Invalid, trovato {other:?}"),
        }
    }

    #[test]
    fn expires_at_bounds() {
        let now = DateTime::from_millis(1_800_000_000_000);
        let day = 86_400_000_i64;
        let at = |millis: i64| DateTime::from_millis(now.timestamp_millis() + millis);
        assert_eq!(
            invalid_field(validate_expires_at(at(-day), now)),
            "expires_at"
        );
        assert_eq!(invalid_field(validate_expires_at(now, now)), "expires_at");
        assert_eq!(validate_expires_at(at(1), now).unwrap(), at(1));
        assert_eq!(
            validate_expires_at(at(366 * day), now).unwrap(),
            at(366 * day)
        );
        assert_eq!(
            invalid_field(validate_expires_at(at(366 * day + 1000), now)),
            "expires_at"
        );
        // Un'ora con offset si confronta in UTC.
        let utc = DateTime::parse_rfc3339_str("2027-03-01T00:00:00Z").unwrap();
        let offset = DateTime::parse_rfc3339_str("2027-03-01T02:00:00+02:00").unwrap();
        assert_eq!(utc, offset);
        let now = DateTime::from_millis(utc.timestamp_millis() - 366 * day);
        assert_eq!(validate_expires_at(offset, now).unwrap(), utc);
        let later = DateTime::parse_rfc3339_str("2027-03-01T02:00:01+02:00").unwrap();
        assert_eq!(invalid_field(validate_expires_at(later, now)), "expires_at");
    }

    #[test]
    fn grants_validation() {
        let own = own(&[
            (Module::Contacts, Level::Scrittura),
            (Module::Cdr, Level::Lettura),
            (Module::Trunks, Level::Lettura),
            (Module::PersonalData, Level::Elenco),
            (Module::Users, Level::Scrittura),
        ]);
        // `None`: tutti i miei permessi.
        assert_eq!(validate_grants(None, false, &own).unwrap(), None);
        // Doppione.
        let dup = vec![
            grant(Module::Contacts, Level::Lettura),
            grant(Module::Contacts, Level::Elenco),
        ];
        assert_eq!(
            invalid_field(validate_grants(Some(dup), true, &own)),
            "grants"
        );
        // Modulo mai concesso, anche a `Nessuno`.
        for module in [Module::Users, Module::Applications, Module::PersonalTokens] {
            let never = vec![grant(module, Level::Nessuno)];
            assert_eq!(
                invalid_field(validate_grants(Some(never), true, &own)),
                "grants"
            );
        }
        // Voce sopra `own`: il messaggio nomina il modulo in italiano.
        let above = vec![grant(Module::PersonalData, Level::Lettura)];
        match validate_grants(Some(above), true, &own) {
            Err(ServiceError::Invalid { field, message }) => {
                assert_eq!(field, "grants");
                assert_eq!(message, "Dati personali: livello sopra i tuoi permessi");
            }
            other => panic!("atteso Invalid, trovato {other:?}"),
        }
        // Voci `Nessuno` tolte, ordine di `Module::ALL`.
        let mixed = vec![
            grant(Module::Contacts, Level::Lettura),
            grant(Module::Trunks, Level::Nessuno),
            grant(Module::Cdr, Level::Elenco),
        ];
        assert_eq!(
            validate_grants(Some(mixed), false, &own).unwrap(),
            Some(vec![
                grant(Module::Cdr, Level::Elenco),
                grant(Module::Contacts, Level::Lettura),
            ])
        );
        // Un token che non apre niente non serve (anche di sole voci
        // `Nessuno`, Ruling P11).
        assert_eq!(
            invalid_field(validate_grants(Some(vec![]), false, &own)),
            "grants"
        );
        let none_only = vec![grant(Module::Trunks, Level::Nessuno)];
        assert_eq!(
            invalid_field(validate_grants(Some(none_only.clone()), false, &own)),
            "grants"
        );
        assert_eq!(
            validate_grants(Some(vec![]), true, &own).unwrap(),
            Some(vec![])
        );
        assert_eq!(
            validate_grants(Some(none_only), true, &own).unwrap(),
            Some(vec![])
        );
    }

    #[test]
    fn created_debug_hides_value() {
        let created = CreatedPersonalToken {
            token: PersonalTokenView {
                id: "0123456789abcdef".to_string(),
                label: None,
                prefix: "yggp_acme_0123456789abcdef".to_string(),
                user: TokenOwner {
                    id: "u1".to_string(),
                    username: "mario".to_string(),
                    display_name: "Mario".to_string(),
                },
                grants: None,
                me_access: true,
                created_at: DateTime::now(),
                expires_at: DateTime::now(),
                last_used_at: None,
                revoked_at: None,
                revoked_by: None,
                status: TokenStatus::Active,
            },
            value: "yggp_acme_0123456789abcdef_SEGRETISSIMO".to_string(),
        };
        let shown = format!("{created:?}");
        assert!(!shown.contains("SEGRETISSIMO"));
        assert!(shown.contains("yggp_acme_0123456789abcdef"));
    }

    #[test]
    fn can_create_ignores_breakglass() {
        // Nessun ruolo: solo il breakglass, che non conta.
        assert!(!can_create(&Actor::tenant("u1", &[])));
        let with = |level: Level| Actor::Tenant {
            user_id: "u1".to_string(),
            own: own(&[(Module::PersonalTokens, level)]),
            priority: 0,
        };
        assert!(can_create(&with(Level::Scrittura)));
        assert!(!can_create(&with(Level::Lettura)));
        assert!(!can_create(&with(Level::Nessuno)));
        assert!(!can_create(&Actor::Platform {
            admin_id: "pa1".to_string()
        }));
    }

    #[test]
    fn unusable_reasons_have_wire_names() {
        assert_eq!(UnusableReason::Expired.as_str(), "expired");
        assert_eq!(UnusableReason::Revoked.as_str(), "revoked");
        assert_eq!(UnusableReason::UserDisabled.as_str(), "user_disabled");
        assert_eq!(UnusableReason::NotAllowed.as_str(), "not_allowed");
        assert_eq!(
            UnusableReason::PasswordChangeRequired.as_str(),
            "password_change_required"
        );
    }
}
