//! Rubrica condivisa del tenant (Fase 3, pezzo 6): lo strato di servizio
//! di REST, pannello e TUI. Contratti del Task 2: le firme sono quelle
//! definitive, i corpi arrivano nel Task 4 (per ora `Internal`).
//!
//! Il chiamante ha già verificato il permesso del modulo `Contacts`; `user`
//! è l'id dell'utente per l'audit e `updated_by`.

use super::page::{Page, PageRequest, invalid_cursor, join_key, split_key};
use super::{ServiceError, audit};
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::oid::ObjectId;
use serde::Serialize;
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use yggdrasil_acl::Level;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::contacts::{
    CallerNameMode, Contact, ContactFields, ContactMatch, ContactPage, ContactPatch, ContactStore,
    ContactsSettings, ImportMode, MAX_CONTACTS, MAX_DELETE_IDS, MAX_IMPORT_BYTES, MAX_QUERY_CHARS,
    PAGE_SIZE, RowError, caller_label, dialplan_safe_name, export_header, export_row,
    load_contacts_settings, lookup_keys, parse_import, plan_import, save_contacts_settings,
    validate_contact,
};

/// Contatto scritto, con gli altri contatti che hanno già uno dei suoi
/// numeri.
#[derive(Debug, Clone, Serialize)]
pub struct Saved {
    pub contact: Contact,
    pub duplicates: Vec<ContactMatch>,
}

/// Che nome avrebbe un numero (`GET …/contacts/lookup`).
#[derive(Debug, Clone, Serialize)]
pub struct LookupResult {
    pub keys: Vec<String>,
    #[serde(rename = "match")]
    pub matched: Option<ContactMatch>,
    pub name: Option<String>,
}

/// Esito di un'importazione, anche in anteprima.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ImportReport {
    pub created: u64,
    pub updated: u64,
    pub deleted: u64,
    pub warnings: Vec<String>,
    pub errors: Vec<RowError>,
    /// Errori oltre i primi elencati.
    pub more: u64,
}

/// Contatori del listener interno, per la scheda delle impostazioni.
#[derive(Debug, Clone, Default, Serialize)]
pub struct LookupStats {
    pub active: bool,
    pub hits: u64,
    pub misses: u64,
    pub refused: u64,
    pub errors: u64,
    pub last_hit: Option<String>,
}

/// Impostazioni della rubrica e stato del listener.
#[derive(Debug, Clone, Serialize)]
pub struct SettingsView {
    pub caller_name: CallerNameMode,
    pub lookup: LookupStats,
}

/// Pagine possibili dell'elenco (da 0): oltre non ci può essere nulla.
fn page_count() -> u64 {
    MAX_CONTACTS.div_ceil(PAGE_SIZE)
}

fn check_query(q: &str) -> Result<(), ServiceError> {
    if q.chars().count() > MAX_QUERY_CHARS {
        return Err(ServiceError::Invalid {
            field: "q",
            message: format!("La ricerca può avere al massimo {MAX_QUERY_CHARS} caratteri"),
        });
    }
    Ok(())
}

fn store(tenant: &TenantContext) -> ContactStore {
    ContactStore::shared(&tenant.db)
}

async fn country(state: &AppState, tenant: &TenantContext) -> Result<String, ServiceError> {
    Ok(super::cdr::settings_get(state, tenant)
        .await?
        .default_country)
}

fn parse_id(id: &str) -> Result<ObjectId, ServiceError> {
    ObjectId::parse_str(id).map_err(|_| ServiceError::NotFound)
}

/// Errore dell'archivio verso il chiamante: `field` è il campo che la
/// validazione ha indicato.
fn store_error(error: TelephonyError, field: &'static str) -> ServiceError {
    match error {
        TelephonyError::InvalidValue(message) => ServiceError::Invalid { field, message },
        TelephonyError::Conflict(message) => ServiceError::Invalid {
            field: "contacts",
            message,
        },
        TelephonyError::NotFound(_) => ServiceError::NotFound,
        error => ServiceError::internal(error),
    }
}

/// Campo che la validazione dei `fields` indica, per i messaggi 422;
/// `numbers` per gli errori che l'archivio trova dopo (numero ripetuto).
fn invalid_field(fields: &ContactFields) -> &'static str {
    validate_contact(fields)
        .err()
        .map_or("numbers", |e| e.field)
}

async fn record(tenant: &TenantContext, user: &str, action: &str, subject: &str) {
    if let Err(error) = audit::record(&tenant.db, user, action, subject).await {
        tracing::warn!("audit del tenant non scritto ({action}, utente {user}): {error:?}");
    }
}

/// Rigenera solo se la rubrica è passata da vuota a piena o viceversa.
async fn regenerate_on_crossing(
    state: &AppState,
    store: &ContactStore,
    was_empty: bool,
) -> Result<(), ServiceError> {
    let is_empty = store.count().await.map_err(ServiceError::internal)? == 0;
    if was_empty != is_empty {
        super::regenerate_and_reload(state).await?;
    }
    Ok(())
}

async fn duplicates_of(
    store: &ContactStore,
    contact: &Contact,
) -> Result<Vec<ContactMatch>, ServiceError> {
    let keys: Vec<String> = contact.numbers.iter().map(|n| n.key.clone()).collect();
    store
        .duplicates(&keys, Some(contact.id))
        .await
        .map_err(ServiceError::internal)
}

/// Sotto `Lettura` email e note non si vedono: il livello di chi chiede
/// decide qui, una volta sola, per REST, pannello e TUI.
fn strip_for(level: Level, mut contact: Contact) -> Contact {
    if level < Level::Lettura {
        contact.email.clear();
        contact.notes.clear();
    }
    contact
}

pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
    level: Level,
    q: &str,
    page: u64,
) -> Result<ContactPage, ServiceError> {
    check_query(q)?;
    if page >= page_count() {
        return Err(ServiceError::Invalid {
            field: "page",
            message: "Pagina fuori intervallo".to_string(),
        });
    }
    let mut found = store(tenant)
        .list(q, page)
        .await
        .map_err(ServiceError::internal)?;
    found.items = found
        .items
        .into_iter()
        .map(|contact| strip_for(level, contact))
        .collect();
    Ok(found)
}

/// Chiave del cursore dei contatti: `sort_key` e `_id` esadecimale.
pub(crate) fn contact_key(contact: &Contact) -> String {
    join_key(&contact.sort_key, &contact.id.to_hex())
}

/// La chiave di [`contact_key`]; un cursore illeggibile è `Invalid` su
/// `cursor`.
pub(crate) fn parse_contact_key(key: &str) -> Result<(&str, ObjectId), ServiceError> {
    let (sort_key, id) = split_key(key).ok_or_else(invalid_cursor)?;
    let id = ObjectId::parse_str(id).map_err(|_| invalid_cursor())?;
    Ok((sort_key, id))
}

/// Una pagina di contatti dall'archivio `store` dopo `page.after`, in
/// ordine `sort_key` e `_id`.
pub(crate) async fn contacts_page(
    store: &ContactStore,
    q: &str,
    page: &PageRequest,
) -> Result<Page<Contact>, ServiceError> {
    check_query(q)?;
    let after = page.after.as_deref().map(parse_contact_key).transpose()?;
    let (items, more) = store
        .list_after(q, after, page.limit)
        .await
        .map_err(ServiceError::internal)?;
    let next_after = if more {
        items.last().map(contact_key)
    } else {
        None
    };
    Ok(Page { items, next_after })
}

/// Pagina a cursore della rubrica (`sort_key`, `_id`), con la stessa vista
/// di [`list`] per il livello `level`.
pub async fn list_page(
    _state: &AppState,
    tenant: &TenantContext,
    level: Level,
    q: &str,
    page: PageRequest,
) -> Result<Page<Contact>, ServiceError> {
    let found = contacts_page(&store(tenant), q, &page).await?;
    Ok(Page {
        items: found
            .items
            .into_iter()
            .map(|contact| strip_for(level, contact))
            .collect(),
        next_after: found.next_after,
    })
}

pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    level: Level,
    id: &str,
) -> Result<Contact, ServiceError> {
    store(tenant)
        .get(parse_id(id)?)
        .await
        .map_err(ServiceError::internal)?
        .map(|contact| strip_for(level, contact))
        .ok_or(ServiceError::NotFound)
}

pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    fields: ContactFields,
) -> Result<Saved, ServiceError> {
    let country = country(state, tenant).await?;
    let store = store(tenant);
    let field = invalid_field(&fields);
    let was_empty = store.count().await.map_err(ServiceError::internal)? == 0;
    let contact = store
        .create(fields, user, &country)
        .await
        .map_err(|error| store_error(error, field))?;
    record(tenant, user, audit::CONTACT_CREATE, &contact.id.to_hex()).await;
    let duplicates = duplicates_of(&store, &contact).await?;
    regenerate_on_crossing(state, &store, was_empty).await?;
    Ok(Saved {
        contact,
        duplicates,
    })
}

pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    id: &str,
    patch: ContactPatch,
) -> Result<Saved, ServiceError> {
    let id = parse_id(id)?;
    let country = country(state, tenant).await?;
    let store = store(tenant);
    let existing = store
        .get(id)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let mut merged = existing.fields();
    patch.clone().apply(&mut merged);
    let field = invalid_field(&merged);
    let contact = store
        .update(id, patch, user, &country)
        .await
        .map_err(|error| store_error(error, field))?;
    record(tenant, user, audit::CONTACT_UPDATE, &contact.id.to_hex()).await;
    let duplicates = duplicates_of(&store, &contact).await?;
    Ok(Saved {
        contact,
        duplicates,
    })
}

pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    id: &str,
) -> Result<(), ServiceError> {
    let id = parse_id(id)?;
    let store = store(tenant);
    if !store.delete(id).await.map_err(ServiceError::internal)? {
        return Err(ServiceError::NotFound);
    }
    record(tenant, user, audit::CONTACT_DELETE, &id.to_hex()).await;
    regenerate_on_crossing(state, &store, false).await
}

pub async fn delete_many(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    ids: &[String],
) -> Result<u64, ServiceError> {
    if ids.len() > MAX_DELETE_IDS {
        return Err(ServiceError::Invalid {
            field: "ids",
            message: format!("Al massimo {MAX_DELETE_IDS} contatti per cancellazione"),
        });
    }
    let ids: Vec<ObjectId> = ids
        .iter()
        .map(|id| {
            ObjectId::parse_str(id).map_err(|_| ServiceError::Invalid {
                field: "ids",
                message: "Identificativo non valido".to_string(),
            })
        })
        .collect::<Result<_, _>>()?;
    let store = store(tenant);
    let deleted = store
        .delete_many(&ids)
        .await
        .map_err(ServiceError::internal)?;
    if deleted > 0 {
        record(tenant, user, audit::CONTACTS_DELETE, &deleted.to_string()).await;
        regenerate_on_crossing(state, &store, false).await?;
    }
    Ok(deleted)
}

pub async fn lookup(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<LookupResult, ServiceError> {
    let country = country(state, tenant).await?;
    let keys = lookup_keys(number, &country);
    let found = store(tenant)
        .find_by_keys(&keys)
        .await
        .map_err(ServiceError::internal)?;
    let label = caller_label(&found);
    Ok(LookupResult {
        keys,
        matched: found.first().cloned(),
        name: label.as_deref().and_then(dialplan_safe_name),
    })
}

/// File CSV della rubrica (con `q` come filtro) e numero delle righe, senza
/// audit: chi lo scrive su disco registra con [`record_export`] solo dopo il
/// file.
pub async fn build_export(
    tenant: &TenantContext,
    q: &str,
) -> Result<(Vec<u8>, usize), ServiceError> {
    check_query(q)?;
    let contacts = store(tenant)
        .search_all(q)
        .await
        .map_err(ServiceError::internal)?;
    let mut text = export_header();
    for contact in &contacts {
        text.push_str(&export_row(contact));
    }
    Ok((text.into_bytes(), contacts.len()))
}

/// Audit `contacts.export` di un'esportazione riuscita di `rows` righe.
pub async fn record_export(tenant: &TenantContext, user: &str, rows: usize, q: &str) {
    let filter = if q.trim().is_empty() {
        "tutta"
    } else {
        "con filtro"
    };
    record(
        tenant,
        user,
        audit::CONTACTS_EXPORT,
        &format!("{rows} righe, {filter}"),
    )
    .await;
}

/// Esportazione della REST: il corpo, poi l'audit.
pub async fn export_csv(
    _state: &AppState,
    tenant: &TenantContext,
    user: &str,
    q: &str,
) -> Result<Vec<u8>, ServiceError> {
    let (bytes, rows) = build_export(tenant, q).await?;
    record_export(tenant, user, rows, q).await;
    Ok(bytes)
}

pub async fn import_csv(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    bytes: &[u8],
    mode: ImportMode,
    dry_run: bool,
) -> Result<ImportReport, ServiceError> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(ServiceError::TooLarge {
            field: "file",
            message: "Il file supera i 5 MiB".to_string(),
        });
    }
    let parsed = parse_import(bytes).map_err(|reject| ServiceError::Invalid {
        field: "file",
        message: reject.message,
    })?;
    let country = country(state, tenant).await?;
    let store = store(tenant);
    let ids: HashSet<ObjectId> = store
        .all_ids()
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .collect();
    let count = ids.len() as u64;
    // Campi salvati dei contatti del file: le colonne assenti li lasciano.
    let in_file: Vec<ObjectId> = parsed
        .rows
        .iter()
        .filter_map(|row| row.id)
        .filter(|id| ids.contains(id))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let stored = store
        .fields_by_ids(&in_file)
        .await
        .map_err(ServiceError::internal)?;
    let plan = plan_import(&ids, &stored, count, parsed, mode);
    let mut report = ImportReport {
        warnings: plan.warnings.clone(),
        errors: plan.errors.clone(),
        more: plan.more,
        ..ImportReport::default()
    };
    if !plan.errors.is_empty() || dry_run {
        report.created = plan.create.len() as u64;
        report.updated = plan.update.len() as u64;
        report.deleted = plan.delete.len() as u64;
        return Ok(report);
    }
    let counts = store
        .apply_import(&plan, user, &country)
        .await
        .map_err(|error| store_error(error, "file"))?;
    report.created = counts.created;
    report.updated = counts.updated;
    report.deleted = counts.deleted;
    let mode_name = match mode {
        ImportMode::Aggiungi => "aggiungi",
        ImportMode::Sostituisci => "sostituisci",
    };
    let mut subject = format!(
        "{mode_name}: {} nuovi, {} aggiornati",
        counts.created, counts.updated
    );
    if counts.deleted > 0 {
        subject.push_str(&format!(", {} tolti", counts.deleted));
    }
    record(tenant, user, audit::CONTACTS_IMPORT, &subject).await;
    regenerate_on_crossing(state, &store, count == 0).await?;
    Ok(report)
}

async fn settings_view(
    state: &AppState,
    tenant: &TenantContext,
    settings: ContactsSettings,
) -> Result<SettingsView, ServiceError> {
    let _ = tenant;
    let shared = &state.contacts_lookup;
    let last_hit = shared
        .last_hit
        .lock()
        .ok()
        .and_then(|at| *at)
        .and_then(|at| at.try_to_rfc3339_string().ok());
    let active = shared
        .addr
        .lock()
        .map(|addr| addr.is_some())
        .unwrap_or(false);
    Ok(SettingsView {
        caller_name: settings.caller_name,
        lookup: LookupStats {
            active,
            hits: shared.hits.load(Ordering::Relaxed),
            misses: shared.misses.load(Ordering::Relaxed),
            refused: shared.refused.load(Ordering::Relaxed),
            errors: shared.errors.load(Ordering::Relaxed),
            last_hit,
        },
    })
}

pub async fn settings_get(
    state: &AppState,
    tenant: &TenantContext,
) -> Result<SettingsView, ServiceError> {
    let settings = load_contacts_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    settings_view(state, tenant, settings).await
}

pub async fn settings_set(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    settings: ContactsSettings,
) -> Result<SettingsView, ServiceError> {
    let previous = load_contacts_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    save_contacts_settings(&tenant.db, &settings)
        .await
        .map_err(ServiceError::internal)?;
    let name = serde_json::to_value(settings.caller_name)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default();
    record(tenant, user, audit::CONTACTS_SETTINGS, &name).await;
    let off = |mode: CallerNameMode| mode == CallerNameMode::Mai;
    if off(previous.caller_name) != off(settings.caller_name) {
        super::regenerate_and_reload(state).await?;
    }
    settings_view(state, tenant, settings).await
}
