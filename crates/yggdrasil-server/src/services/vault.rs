//! Servizio del portafoglio credenziali (Fase 5, pezzo 1): elenco, dettaglio,
//! creazione, modifica, sostituzione del valore e cancellazione dei segreti
//! del tenant (spec `2026-12-16-phase5-vault-design.md`, §7-§9). Lo usano la
//! v1, il pannello e la TUI; i permessi (`Vault`) li controlla chi chiama.
//!
//! Il valore di un segreto non esce mai: le viste portano `value_set`,
//! `value_hint` e `value_updated_at`. I tipi che portano un valore
//! ([`NewVaultSecret`]) hanno un `Debug` scritto a mano che scrive `***`.
//! Nei log solo id, nome e slug; mai valore, chiave o indizio.
//!
//! Le scritture stanno nel blocco del tenant di `services::users`
//! (`with_admin_lock`), come quelle dei webhook, con la validazione completa
//! prima di scrivere. La chiave maestra si genera alla prima creazione, solo
//! se non esiste alcun segreto in nessun tenant.

use super::actor::Actor;
use super::page::{Page, PageRequest, invalid_cursor, join_key, split_key};
use super::users::{is_duplicate, record_audit, with_admin_lock};
use super::{ServiceError, audit};
use crate::tenant::{AppState, TenantContext};
use futures::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc, oid::ObjectId};
use mongodb::{Collection, Database};
use yggdrasil_vault::crypto::{self, MasterKey};
use yggdrasil_vault::store::StoredValue;
use yggdrasil_vault::{Reference, SecretDoc, SecretKind, VAULT_SECRETS_COLLECTION, VaultError};
use zeroize::Zeroizing;

/// Al più 500 segreti per tenant (409 `limit_reached`).
pub const MAX_SECRETS_PER_TENANT: u64 = 500;

/// Lunghezza massima del valore, in byte.
pub const MAX_VALUE_BYTES: usize = 8192;

/// Segreto come lo vedono API, pannello e TUI: mai il valore. `Debug` a
/// mano: `value_hint` non va in un log.
#[derive(Clone, PartialEq)]
pub struct VaultSecretView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: SecretKind,
    pub username: Option<String>,
    /// Sempre vero dopo la creazione.
    pub value_set: bool,
    /// Ultimi 4 caratteri se il valore ha almeno 16 caratteri, altrimenti
    /// vuoto. Mai nei log.
    pub value_hint: String,
    pub value_updated_at: DateTime,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}

impl std::fmt::Debug for VaultSecretView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultSecretView")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("value_set", &self.value_set)
            .field("value_hint", &"***")
            .finish_non_exhaustive()
    }
}

/// Dettaglio: la vista più `decryptable` (il valore si decifra con la chiave
/// corrente) e chi usa il segreto.
#[derive(Debug, Clone, PartialEq)]
pub struct VaultSecretDetail {
    pub view: VaultSecretView,
    pub decryptable: bool,
    pub used_by: Vec<Reference>,
}

/// Nuovo segreto: il valore è in memoria azzerata.
pub struct NewVaultSecret {
    pub name: String,
    pub description: String,
    pub kind: SecretKind,
    pub username: Option<String>,
    pub value: Zeroizing<String>,
}

impl std::fmt::Debug for NewVaultSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewVaultSecret")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("value", &"***")
            .finish_non_exhaustive()
    }
}

/// Modifica: mai `kind` né `value`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultSecretPatch {
    pub name: Option<String>,
    pub description: Option<String>,
    pub username: Option<String>,
}

/// Lunghezza massima del nome, in caratteri.
pub const MAX_NAME_CHARS: usize = 64;

/// Lunghezza massima della descrizione, in caratteri.
pub const MAX_DESCRIPTION_CHARS: usize = 500;

/// Lunghezza massima dell'utente, in caratteri.
pub const MAX_USERNAME_CHARS: usize = 256;

/// Voci per pagina: massimo.
const MAX_PAGE: u32 = 200;

const DUPLICATE_NAME: &str = "Esiste già una credenziale con questo nome.";

// ---------------------------------------------------------------------------
// Validazione (spec §7.1)
// ---------------------------------------------------------------------------

/// Nome: da 1 a 64 caratteri dopo il `trim`, lettere, cifre, spazio, `_`, `.`,
/// `-` e le lettere accentate. Restituisce il nome pulito.
pub fn validate_name(name: &str) -> Result<String, ServiceError> {
    let name = name.trim();
    let count = name.chars().count();
    if count == 0 || count > MAX_NAME_CHARS {
        return Err(ServiceError::invalid(
            "name",
            "Il nome è di 1-64 caratteri.",
        ));
    }
    // Lettere latine (anche accentate): fino a U+024F.
    let allowed = |c: char| {
        c.is_ascii_alphanumeric()
            || matches!(c, ' ' | '_' | '.' | '-')
            || (c.is_alphabetic() && u32::from(c) <= 0x24F)
    };
    if !name.chars().all(allowed) {
        return Err(ServiceError::invalid(
            "name",
            "Il nome ammette lettere, cifre, spazio, trattino, punto e trattino basso.",
        ));
    }
    Ok(name.to_string())
}

fn validate_description(description: &str) -> Result<String, ServiceError> {
    let description = description.trim();
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(ServiceError::invalid(
            "description",
            "La descrizione è di al più 500 caratteri.",
        ));
    }
    Ok(description.to_string())
}

/// Utente facoltativo (vuoto vale assente), al più 256 caratteri.
fn validate_username(username: Option<String>) -> Result<Option<String>, ServiceError> {
    let Some(username) = username else {
        return Ok(None);
    };
    let username = username.trim();
    if username.chars().count() > MAX_USERNAME_CHARS {
        return Err(ServiceError::invalid(
            "username",
            "L'utente è di al più 256 caratteri.",
        ));
    }
    Ok((!username.is_empty()).then(|| username.to_string()))
}

/// `username` ammesso solo con `basic`.
fn check_username_kind(kind: SecretKind, username: &Option<String>) -> Result<(), ServiceError> {
    if username.is_some() && kind != SecretKind::Basic {
        return Err(ServiceError::invalid(
            "username",
            "L'utente si indica solo per le credenziali di tipo Utente e password.",
        ));
    }
    Ok(())
}

/// Valore: da 1 a 8192 byte, nessun carattere di controllo; solo i `token`
/// ammettono `\n` e `\r`. Il messaggio non riporta mai il valore.
pub fn validate_value(kind: SecretKind, value: &str) -> Result<(), ServiceError> {
    if value.is_empty() || value.len() > MAX_VALUE_BYTES {
        return Err(ServiceError::invalid(
            "value",
            "Il valore è di 1-8192 byte.",
        ));
    }
    let multiline = kind == SecretKind::Token;
    let clean = value
        .chars()
        .all(|c| !c.is_control() || (multiline && matches!(c, '\n' | '\r')));
    if !clean {
        return Err(ServiceError::invalid(
            "value",
            "Il valore contiene caratteri di controllo non ammessi.",
        ));
    }
    // La stringa di connessione si legge con il parser degli script (§12.4
    // della spec dei database): il messaggio non ripete mai il valore, al
    // più il nome di un'opzione.
    if kind == SecretKind::Database
        && let Err(error) = crate::scripts::db::uri::parse(value)
    {
        return Err(ServiceError::invalid(
            "value",
            format!("Stringa di connessione non valida: {}.", error.message()),
        ));
    }
    Ok(())
}

/// Caratteri dell'host nell'indizio di una stringa di connessione, al più
/// (oltre, solo la coda dopo `…`).
const MAX_HINT_HOST_CHARS: usize = 40;

/// Indizio sul valore: gli ultimi 4 caratteri se ne ha almeno 16, altrimenti
/// vuoto. Per il tipo `database` mai dalla stringa grezza (la coda può
/// essere la password o l'utente): schema e primo host della stringa letta,
/// come `postgres://…@db.example` ([`database_hint`]).
pub fn value_hint(kind: SecretKind, value: &str) -> String {
    if kind == SecretKind::Database {
        return database_hint(value);
    }
    let count = value.chars().count();
    if count < 16 {
        return String::new();
    }
    value.chars().skip(count - 4).collect()
}

/// L'indizio di una stringa di connessione: lo schema canonico del motore,
/// `…@` se la stringa ha un utente, il primo host (nome in minuscolo o IP
/// canonico, già controllato dal parser: niente percent-encoding) e `,…` se
/// ce ne sono altri. Mai utente, password, porta, database né opzioni.
/// Vuoto se la stringa non si legge.
fn database_hint(value: &str) -> String {
    let Ok(uri) = crate::scripts::db::uri::parse(value) else {
        return String::new();
    };
    let Some((host, _)) = uri.hosts.first() else {
        return String::new();
    };
    let count = host.chars().count();
    let mut host = if count > MAX_HINT_HOST_CHARS {
        let tail: String = host.chars().skip(count - MAX_HINT_HOST_CHARS).collect();
        format!("…{tail}")
    } else {
        host.clone()
    };
    if host.contains(':') {
        host = format!("[{host}]");
    }
    let user = if uri.username.is_some() { "…@" } else { "" };
    let more = if uri.hosts.len() > 1 { ",…" } else { "" };
    format!("{}://{user}{host}{more}", uri.engine.as_str())
}

/// L'indizio salvato, come si mostra: per il tipo `database` solo nella
/// forma di [`database_hint`]. Un indizio di prima (gli ultimi 4 caratteri
/// della stringa grezza, che possono essere della password) non esce.
fn shown_hint(kind: SecretKind, hint: &str) -> String {
    if kind != SecretKind::Database {
        return hint.to_string();
    }
    let canonical = ["postgres://", "mysql://", "mssql://", "mongodb://"];
    if canonical.iter().any(|scheme| hint.starts_with(scheme)) {
        hint.to_string()
    } else {
        String::new()
    }
}

// ---------------------------------------------------------------------------
// Aiuti
// ---------------------------------------------------------------------------

fn secrets(db: &Database) -> Collection<SecretDoc> {
    db.collection::<SecretDoc>(VAULT_SECRETS_COLLECTION)
}

fn parse_id(id: &str) -> Result<ObjectId, ServiceError> {
    ObjectId::parse_str(id).map_err(|_| ServiceError::NotFound)
}

/// Chiave mancante o file non valido: 503; il resto è interno, con il
/// dettaglio nel log.
fn map_vault_error(error: VaultError) -> ServiceError {
    match error {
        VaultError::KeyMissing | VaultError::KeyFileInvalid => ServiceError::VaultUnavailable,
        VaultError::NotFound => ServiceError::NotFound,
        other => ServiceError::internal(other),
    }
}

fn map_write(error: mongodb::error::Error) -> ServiceError {
    if is_duplicate(&error) {
        ServiceError::Conflict {
            field: "name",
            message: DUPLICATE_NAME.to_string(),
        }
    } else {
        ServiceError::internal(error)
    }
}

fn view_of(secret: &SecretDoc) -> VaultSecretView {
    VaultSecretView {
        id: secret.id.to_hex(),
        name: secret.name.clone(),
        description: secret.description.clone(),
        kind: secret.kind,
        username: secret.username.clone(),
        value_set: true,
        value_hint: shown_hint(secret.kind, &secret.value_hint),
        value_updated_at: secret.value_updated_at,
        created_at: secret.created_at,
        updated_at: secret.updated_at,
    }
}

async fn find(tenant: &TenantContext, id: &ObjectId) -> Result<SecretDoc, ServiceError> {
    secrets(&tenant.db)
        .find_one(doc! { "_id": id })
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

/// Esiste almeno un segreto in un tenant qualunque (anche sospeso): con un
/// conteggio limitato a 1 per tenant. Serve solo quando la chiave manca.
async fn any_secret_exists(state: &AppState) -> Result<bool, VaultError> {
    for slug in yggdrasil_db::list_tenant_slugs(&state.mongo).await? {
        let slug = yggdrasil_db::TenantSlug::parse(&slug)?;
        let count = state
            .mongo
            .tenant(&slug)
            .collection::<Document>(VAULT_SECRETS_COLLECTION)
            .count_documents(doc! {})
            .limit(1)
            .await
            .map_err(yggdrasil_db::DbError::from)?;
        if count > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// La chiave per cifrare: generata se serve e ammesso (spec §9.2).
async fn write_key(state: &AppState) -> Result<MasterKey, ServiceError> {
    let had_key = state.vault.has_key();
    let key = state
        .vault
        .key_for_write(any_secret_exists(state))
        .await
        .map_err(map_vault_error)?;
    if !had_key {
        tracing::info!("chiave del portafoglio credenziali pronta (generata o ritrovata)");
    }
    Ok(key)
}

/// Il filtro di testo come espressione regolare che cerca la stringa letterale.
fn escape_regex(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\.^$|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------------------
// Operazioni
// ---------------------------------------------------------------------------

/// Voce dell'elenco del pannello: la vista e se il valore si decifra con la
/// chiave corrente.
#[derive(Debug, Clone, PartialEq)]
pub struct VaultSecretListed {
    pub view: VaultSecretView,
    pub decryptable: bool,
}

/// Se il valore del documento si decifra con la chiave corrente: decifra e
/// scarta subito.
fn is_decryptable(state: &AppState, tenant: &TenantContext, secret: &SecretDoc) -> bool {
    secret.value.to_sealed().is_some_and(|sealed| {
        state
            .vault
            .open(tenant.slug.as_str(), &secret.id.to_hex(), &sealed)
            .is_ok()
    })
}

/// Elenco dal più recente, a cursore, con filtro per tipo e per testo
/// (maiuscole ignorate, sul nome e sulla descrizione).
pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
    page: PageRequest,
    kind: Option<SecretKind>,
    q: Option<String>,
) -> Result<Page<VaultSecretView>, ServiceError> {
    let page = list_docs(tenant, page, kind, q).await?;
    Ok(Page {
        items: page.items.iter().map(view_of).collect(),
        next_after: page.next_after,
    })
}

/// Come [`list`], con `decryptable` calcolato dai documenti già letti: nessuna
/// lettura in più per segreto e nessun riferimento (`used_by`).
pub async fn list_with_status(
    state: &AppState,
    tenant: &TenantContext,
    page: PageRequest,
    kind: Option<SecretKind>,
    q: Option<String>,
) -> Result<Page<VaultSecretListed>, ServiceError> {
    let page = list_docs(tenant, page, kind, q).await?;
    Ok(Page {
        items: page
            .items
            .iter()
            .map(|secret| VaultSecretListed {
                view: view_of(secret),
                decryptable: is_decryptable(state, tenant, secret),
            })
            .collect(),
        next_after: page.next_after,
    })
}

/// Se il valore del segreto si decifra con la chiave corrente (senza
/// `used_by`). Un segreto che non c'è è `NotFound`.
pub async fn decryptable(
    state: &AppState,
    tenant: &TenantContext,
    id: &str,
) -> Result<bool, ServiceError> {
    let secret = find(tenant, &parse_id(id)?).await?;
    Ok(is_decryptable(state, tenant, &secret))
}

async fn list_docs(
    tenant: &TenantContext,
    page: PageRequest,
    kind: Option<SecretKind>,
    q: Option<String>,
) -> Result<Page<SecretDoc>, ServiceError> {
    let limit = page.limit.clamp(1, MAX_PAGE);
    let mut clauses: Vec<Document> = Vec::new();
    if let Some(kind) = kind {
        clauses.push(doc! { "kind": kind.as_str() });
    }
    if let Some(text) = q.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
        let pattern = escape_regex(text);
        clauses.push(doc! { "$or": [
            { "name_lower": { "$regex": escape_regex(&text.to_lowercase()) } },
            { "description": { "$regex": pattern, "$options": "i" } },
        ] });
    }
    if let Some(after) = &page.after {
        let (millis, id) = split_key(after).ok_or_else(invalid_cursor)?;
        let millis: i64 = millis.parse().map_err(|_| invalid_cursor())?;
        let id = ObjectId::parse_str(id).map_err(|_| invalid_cursor())?;
        let at = DateTime::from_millis(millis);
        clauses.push(doc! { "$or": [
            { "created_at": { "$lt": at } },
            { "created_at": at, "_id": { "$lt": id } },
        ] });
    }
    let filter = if clauses.is_empty() {
        doc! {}
    } else {
        doc! { "$and": clauses }
    };
    let found: Vec<SecretDoc> = secrets(&tenant.db)
        .find(filter)
        .sort(doc! { "created_at": -1, "_id": -1 })
        .limit(i64::from(limit) + 1)
        .await
        .map_err(ServiceError::internal)?
        .try_collect()
        .await
        .map_err(ServiceError::internal)?;
    Ok(Page::from_overfetch(found, limit, |secret: &SecretDoc| {
        join_key(
            &secret.created_at.timestamp_millis().to_string(),
            &secret.id.to_hex(),
        )
    }))
}

/// Dettaglio: la vista, se il valore si decifra con la chiave corrente e chi
/// usa il segreto. Il calcolo di `decryptable` decifra e scarta subito.
pub async fn get(
    state: &AppState,
    tenant: &TenantContext,
    id: &str,
) -> Result<VaultSecretDetail, ServiceError> {
    let oid = parse_id(id)?;
    let secret = find(tenant, &oid).await?;
    let decryptable = is_decryptable(state, tenant, &secret);
    let used_by = state
        .secret_references
        .used_by(&tenant.db, &oid.to_hex())
        .await
        .map_err(map_vault_error)?;
    Ok(VaultSecretDetail {
        view: view_of(&secret),
        decryptable,
        used_by,
    })
}

/// Crea un segreto: valida, cifra con la chiave del tenant (generando la
/// chiave maestra se è il primo segreto in assoluto) e scrive.
pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    new: NewVaultSecret,
) -> Result<VaultSecretView, ServiceError> {
    let name = validate_name(&new.name)?;
    let description = validate_description(&new.description)?;
    let username = validate_username(new.username.clone())?;
    check_username_kind(new.kind, &username)?;
    validate_value(new.kind, &new.value)?;

    let now = DateTime::now();
    let id = ObjectId::new();
    let secret = with_admin_lock(&tenant.db, async {
        let count = secrets(&tenant.db)
            .count_documents(doc! {})
            .await
            .map_err(ServiceError::internal)?;
        if count >= MAX_SECRETS_PER_TENANT {
            return Err(ServiceError::LimitReached {
                message: "Al massimo 500 credenziali per tenant.".to_string(),
            });
        }
        let master = write_key(state).await?;
        let sealed = crypto::seal(
            &master,
            tenant.slug.as_str(),
            &id.to_hex(),
            new.value.as_bytes(),
        )
        .map_err(map_vault_error)?;
        let secret = SecretDoc {
            id,
            name_lower: name.to_lowercase(),
            name: name.clone(),
            description,
            kind: new.kind,
            username,
            value: StoredValue::from_sealed(&sealed),
            value_hint: value_hint(new.kind, &new.value),
            value_updated_at: now,
            created_at: now,
            updated_at: now,
        };
        secrets(&tenant.db)
            .insert_one(&secret)
            .await
            .map_err(map_write)?;
        Ok(secret)
    })
    .await?;
    let subject = format!("{} ({})", secret.name, secret.kind.as_str());
    record_audit(state, tenant, actor, audit::VAULT_SECRET_CREATE, &subject).await;
    tracing::info!(
        "credenziale creata: tenant {}, id {}, nome {}",
        tenant.slug.as_str(),
        secret.id.to_hex(),
        secret.name
    );
    Ok(view_of(&secret))
}

/// Cambia nome, descrizione o utente; mai il tipo né il valore. Senza
/// cambiamenti restituisce la vista com'è, senza audit.
pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
    patch: VaultSecretPatch,
) -> Result<VaultSecretView, ServiceError> {
    let oid = parse_id(id)?;
    let name = patch.name.as_deref().map(validate_name).transpose()?;
    let description = patch
        .description
        .as_deref()
        .map(validate_description)
        .transpose()?;
    let username = patch
        .username
        .clone()
        .map(|username| validate_username(Some(username)))
        .transpose()?;

    let (secret, changed) = with_admin_lock(&tenant.db, async {
        let current = find(tenant, &oid).await?;
        if let Some(Some(_)) = &username {
            check_username_kind(current.kind, username.as_ref().unwrap_or(&None))?;
        }
        let mut set = Document::new();
        let mut changed: Vec<&str> = Vec::new();
        if let Some(name) = name.filter(|name| *name != current.name) {
            set.insert("name_lower", name.to_lowercase());
            set.insert("name", name);
            changed.push("name");
        }
        if let Some(description) = description.filter(|text| *text != current.description) {
            set.insert("description", description);
            changed.push("description");
        }
        if let Some(username) = username.filter(|value| *value != current.username) {
            set.insert("username", username);
            changed.push("username");
        }
        if changed.is_empty() {
            return Ok((current, changed));
        }
        set.insert("updated_at", DateTime::now());
        let updated = secrets(&tenant.db)
            .find_one_and_update(doc! { "_id": oid }, doc! { "$set": set })
            .return_document(mongodb::options::ReturnDocument::After)
            .await
            .map_err(map_write)?
            .ok_or(ServiceError::NotFound)?;
        Ok((updated, changed))
    })
    .await?;
    if !changed.is_empty() {
        let subject = format!("{}: {}", secret.name, changed.join(", "));
        record_audit(state, tenant, actor, audit::VAULT_SECRET_UPDATE, &subject).await;
    }
    Ok(view_of(&secret))
}

/// Sostituisce il valore: nuovo nonce, nuovo indizio, nuova data del valore.
/// Anche per riparare un valore non decifrabile.
pub async fn set_value(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
    value: Zeroizing<String>,
) -> Result<VaultSecretView, ServiceError> {
    let oid = parse_id(id)?;
    let secret = with_admin_lock(&tenant.db, async {
        let current = find(tenant, &oid).await?;
        validate_value(current.kind, &value)?;
        let master = write_key(state).await?;
        let sealed = crypto::seal(
            &master,
            tenant.slug.as_str(),
            &oid.to_hex(),
            value.as_bytes(),
        )
        .map_err(map_vault_error)?;
        let now = DateTime::now();
        let stored = mongodb::bson::to_bson(&StoredValue::from_sealed(&sealed))
            .map_err(ServiceError::internal)?;
        secrets(&tenant.db)
            .find_one_and_update(
                doc! { "_id": oid },
                doc! { "$set": {
                    "value": stored,
                    "value_hint": value_hint(current.kind, &value),
                    "value_updated_at": now,
                    "updated_at": now,
                } },
            )
            .return_document(mongodb::options::ReturnDocument::After)
            .await
            .map_err(ServiceError::internal)?
            .ok_or(ServiceError::NotFound)
    })
    .await?;
    record_audit(
        state,
        tenant,
        actor,
        audit::VAULT_SECRET_VALUE,
        &secret.name,
    )
    .await;
    tracing::info!(
        "valore della credenziale sostituito: tenant {}, id {}, nome {}",
        tenant.slug.as_str(),
        secret.id.to_hex(),
        secret.name
    );
    Ok(view_of(&secret))
}

/// Cancella il segreto, salvo che sia usato da altre risorse (409 `in_use`).
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
) -> Result<(), ServiceError> {
    let oid = parse_id(id)?;
    let name = with_admin_lock(&tenant.db, async {
        let current = find(tenant, &oid).await?;
        let references = state
            .secret_references
            .used_by(&tenant.db, &oid.to_hex())
            .await
            .map_err(map_vault_error)?;
        if !references.is_empty() {
            return Err(ServiceError::SecretInUse { references });
        }
        secrets(&tenant.db)
            .delete_one(doc! { "_id": oid })
            .await
            .map_err(ServiceError::internal)?;
        Ok(current.name)
    })
    .await?;
    record_audit(state, tenant, actor, audit::VAULT_SECRET_DELETE, &name).await;
    tracing::info!(
        "credenziale cancellata: tenant {}, id {}, nome {}",
        tenant.slug.as_str(),
        oid.to_hex(),
        name
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_secret_debug_hides_the_value() {
        let new = NewVaultSecret {
            name: "crm".into(),
            description: String::new(),
            kind: SecretKind::Token,
            username: None,
            value: Zeroizing::new("valore-segreto-MARKER".to_string()),
        };
        let text = format!("{new:?} {new:#?}");
        assert!(!text.contains("MARKER"), "{text}");
        assert!(text.contains("crm") && text.contains("***"), "{text}");
    }

    #[test]
    fn view_and_detail_debug_hide_the_hint() {
        let view = VaultSecretView {
            id: "i".into(),
            name: "crm".into(),
            description: String::new(),
            kind: SecretKind::Token,
            username: None,
            value_set: true,
            value_hint: "H1NT".into(),
            value_updated_at: DateTime::now(),
            created_at: DateTime::now(),
            updated_at: DateTime::now(),
        };
        let detail = VaultSecretDetail {
            view: view.clone(),
            decryptable: true,
            used_by: vec![],
        };
        let text = format!("{view:?} {view:#?} {detail:?} {detail:#?}");
        assert!(!text.contains("H1NT"), "{text}");
        assert!(text.contains("crm") && text.contains("***"), "{text}");
    }

    #[test]
    fn limits_are_the_documented_ones() {
        assert_eq!(MAX_SECRETS_PER_TENANT, 500);
        assert_eq!(MAX_VALUE_BYTES, 8192);
    }

    #[test]
    fn value_hint_rules() {
        let hint = |value: &str| value_hint(SecretKind::Token, value);
        assert_eq!(hint(&"a".repeat(15)), "");
        assert_eq!(hint(""), "");
        assert_eq!(hint("0123456789abcdef"), "cdef");
        assert_eq!(hint(&format!("{}wxyz", "a".repeat(20))), "wxyz");
        // Contano i caratteri, non i byte: 15 caratteri multibyte (30 byte).
        assert_eq!(hint(&"è".repeat(15)), "");
        assert_eq!(hint(&format!("{}àèìò", "x".repeat(12))), "àèìò");
        assert_eq!(value_hint(SecretKind::Basic, "0123456789abcdef"), "cdef");
    }

    #[test]
    fn database_hint_has_only_scheme_and_host() {
        let hint = |value: &str| value_hint(SecretKind::Database, value);
        // Ogni schema, con l'host corto che prima lasciava passare la
        // password o l'utente negli ultimi 4 caratteri.
        for (value, expected) in [
            ("postgres://app:hunter2@db", "postgres://…@db"),
            ("postgresql://app:hunter2@db/crm", "postgres://…@db"),
            ("mysql://root:pass1234@h", "mysql://…@h"),
            ("mysql://utentelungo@h", "mysql://…@h"),
            ("mariadb://root:pass1234@h:3307/crm", "mysql://…@h"),
            ("mssql://sa:Segreto-1@ms/crm", "mssql://…@ms"),
            ("sqlserver://sa:Segreto-1@ms:1433", "mssql://…@ms"),
            ("mongodb://u:Segreto-1@m1,m2:27018/crm", "mongodb://…@m1,…"),
            (
                "mongodb://u:Segreto-1@M1.Example/crm",
                "mongodb://…@m1.example",
            ),
            ("postgres://u:pw@[::1]/crm", "postgres://…@[::1]"),
            ("postgres://db.example/crm", "postgres://db.example"),
            // `@` codificato nella password: il parser prende l'ultima `@`
            // dell'autorità, l'indizio non vede la password.
            ("postgres://u:p%40ss%40w0rd@db/crm", "postgres://…@db"),
            ("mysql://u%40x:p%40@h/crm", "mysql://…@h"),
        ] {
            assert_eq!(hint(value), expected, "{value}");
        }
        // Opzioni con una password (non ammesse): stringa non valida,
        // nessun indizio; mai le opzioni nell'indizio.
        assert_eq!(hint("postgres://u@db/crm?password=Segreto-1"), "");
        assert_eq!(hint("mssql://u@ms/crm?password=Segreto-1"), "");
        let with_option = hint("postgres://u:Segreto-1@db/crm?sslmode=require&application_name=x");
        assert_eq!(with_option, "postgres://…@db");
        // Host lungo: solo la coda.
        let long = format!("postgres://u:pw@{}.example/crm", "a".repeat(60));
        let long_hint = hint(&long);
        assert!(long_hint.starts_with("postgres://…@…"), "{long_hint}");
        assert!(long_hint.ends_with("aaaa.example"), "{long_hint}");
        // Stringa illeggibile: vuoto.
        assert_eq!(hint("non una stringa con password Segreto-1"), "");
        for value in [
            "postgres://app:hunter2@db",
            "mysql://root:pass1234@h",
            "mysql://u:p%40ss@h",
        ] {
            let shown = hint(value);
            for secret in ["hunter2", "pass1234", "p%40ss", "p@ss", "app", "root"] {
                assert!(!shown.contains(secret), "{secret} in {shown}");
            }
        }
    }

    #[test]
    fn stored_database_hint_of_the_old_form_is_not_shown() {
        // Indizi salvati prima della correzione (ultimi 4 caratteri).
        assert_eq!(shown_hint(SecretKind::Database, "2@db"), "");
        assert_eq!(shown_hint(SecretKind::Database, "go@h"), "");
        assert_eq!(shown_hint(SecretKind::Database, ""), "");
        assert_eq!(
            shown_hint(SecretKind::Database, "postgres://…@db"),
            "postgres://…@db"
        );
        assert_eq!(shown_hint(SecretKind::Token, "cdef"), "cdef");
        assert_eq!(shown_hint(SecretKind::Basic, "2@db"), "2@db");
    }

    #[test]
    fn validate_value_rules() {
        let ok = |kind, value: &str| validate_value(kind, value).is_ok();
        assert!(!ok(SecretKind::Token, ""));
        assert!(ok(SecretKind::Token, "x"));
        assert!(ok(SecretKind::Basic, &"a".repeat(8192)));
        assert!(!ok(SecretKind::Basic, &"a".repeat(8193)));
        // Il limite è in byte (18 byte attorno alla password).
        let url = |n: usize| format!("postgres://u:{}@h/db", "è".repeat(n));
        assert!(ok(SecretKind::Database, &url(4087)));
        assert!(!ok(SecretKind::Database, &url(4088)));
        // `\n` e `\r` solo nei token.
        assert!(ok(SecretKind::Token, "riga1\nriga2\r\n"));
        assert!(!ok(SecretKind::Basic, "a\nb"));
        assert!(!ok(SecretKind::Database, "postgres://h/a\rb"));
        // Una stringa `database` non valida: 422 senza il valore.
        for bad in [
            "valore",
            "mongodb+srv://u:MARCATORE@h/db",
            "postgres://u:MARCATORE@h/db?sslmode=MARCATORE",
        ] {
            let error = validate_value(SecretKind::Database, bad).unwrap_err();
            let ServiceError::Invalid { field, message } = &error else {
                panic!("atteso Invalid: {error:?}");
            };
            assert_eq!(*field, "value");
            assert!(!message.contains("MARCATORE"), "{message}");
        }
        // Il NUL e gli altri controlli mai.
        for kind in SecretKind::ALL {
            assert!(!ok(kind, "a\u{0}b"));
            assert!(!ok(kind, "a\tb"));
            assert!(!ok(kind, "a\u{7f}b"));
        }
        let error = validate_value(SecretKind::Token, "").unwrap_err();
        assert!(matches!(
            error,
            ServiceError::Invalid { field: "value", .. }
        ));
    }

    #[test]
    fn validate_name_rules() {
        assert_eq!(validate_name("  Crm Web_1.x-y  ").unwrap(), "Crm Web_1.x-y");
        assert_eq!(validate_name("Città è").unwrap(), "Città è");
        assert!(validate_name("").is_err());
        assert!(validate_name("   ").is_err());
        assert!(validate_name(&"a".repeat(64)).is_ok());
        assert!(validate_name(&"a".repeat(65)).is_err());
        // Il limite conta i caratteri, dopo il `trim`.
        assert!(validate_name(&format!(" {} ", "a".repeat(64))).is_ok());
        for bad in ["a/b", "a\\b", "a:b", "a\nb", "日本", "a@b"] {
            assert!(
                matches!(
                    validate_name(bad),
                    Err(ServiceError::Invalid { field: "name", .. })
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn validate_text_limits() {
        assert!(validate_description(&"d".repeat(500)).is_ok());
        assert!(validate_description(&"d".repeat(501)).is_err());
        assert_eq!(
            validate_username(Some(" mario ".into()))
                .unwrap()
                .as_deref(),
            Some("mario")
        );
        assert_eq!(validate_username(Some("  ".into())).unwrap(), None);
        assert!(validate_username(Some("u".repeat(257))).is_err());
        assert!(validate_username(Some("u".repeat(256))).is_ok());
    }
}
