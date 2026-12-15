//! Parte comune della rubrica condivisa ([`super::contacts`]) e dei contatti
//! personali ([`super::personal_contacts`]): gli helper, il CRUD e
//! l'importazione, parametrizzati da un [`ContactScope`] (archivio, limiti,
//! azioni d'audit e rigenerazione).

use super::page::{Page, PageRequest, invalid_cursor, join_key, split_key};
use super::{ServiceError, audit};
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::oid::ObjectId;
use serde::Serialize;
use std::collections::HashSet;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::contacts::{
    Contact, ContactFields, ContactMatch, ContactPage, ContactPatch, ContactStore, ImportMode,
    MAX_DELETE_IDS, MAX_QUERY_CHARS, PAGE_SIZE, RowError, caller_label, dialplan_safe_name,
    export_header, export_row, lookup_keys, parse_import, plan_import_with_limit, validate_contact,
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

/// Limiti di un archivio di contatti.
pub(crate) struct Limits {
    /// Massimo dei contatti: decide le pagine possibili dell'elenco.
    pub max_contacts: u64,
    /// Massimo dei byte di un file da importare.
    pub max_import_bytes: usize,
    /// Messaggio del file oltre `max_import_bytes`.
    pub too_large: &'static str,
    /// Massimo delle righe di contatti di un file, se c'è.
    pub max_import_rows: Option<usize>,
}

/// Azioni d'audit delle scritture di un archivio.
pub(crate) struct AuditActions {
    pub create: &'static str,
    pub update: &'static str,
    pub delete: &'static str,
    pub delete_many: &'static str,
    pub import: &'static str,
}

/// Un archivio di contatti visto da chi agisce: la rubrica condivisa o i
/// contatti personali di un utente.
pub(crate) trait ContactScope {
    /// L'archivio dei contatti.
    fn store(&self, tenant: &TenantContext) -> ContactStore;
    /// I limiti dell'archivio.
    fn limits() -> Limits;
    /// Le azioni d'audit delle scritture.
    fn audit() -> AuditActions;
    /// Chi scrive, per `updated_by` dei contatti.
    fn author(&self) -> &str;
    /// Chi agisce, per l'audit.
    fn actor(&self) -> &str;
    /// Se la configurazione si rigenera quando l'archivio passa da vuoto a
    /// pieno o viceversa.
    fn regenerates() -> bool;
}

/// Pagine possibili dell'elenco (da 0): oltre non ci può essere nulla.
fn page_count(max_contacts: u64) -> u64 {
    max_contacts.div_ceil(PAGE_SIZE)
}

pub(crate) fn check_query(q: &str) -> Result<(), ServiceError> {
    if q.chars().count() > MAX_QUERY_CHARS {
        return Err(ServiceError::invalid(
            "q",
            format!("La ricerca può avere al massimo {MAX_QUERY_CHARS} caratteri"),
        ));
    }
    Ok(())
}

pub(crate) async fn country(
    state: &AppState,
    tenant: &TenantContext,
) -> Result<String, ServiceError> {
    Ok(super::cdr::settings_get(state, tenant)
        .await?
        .default_country)
}

/// Un id malformato risponde come uno inesistente o altrui.
fn parse_id(id: &str) -> Result<ObjectId, ServiceError> {
    ObjectId::parse_str(id).map_err(|_| ServiceError::NotFound)
}

/// Errore dell'archivio verso il chiamante: `field` è il campo che la
/// validazione ha indicato. Il testo di un errore interno resta nel log.
fn store_error(error: TelephonyError, field: &'static str) -> ServiceError {
    match error {
        TelephonyError::InvalidValue(message) => ServiceError::Invalid { field, message },
        TelephonyError::Conflict(message) => ServiceError::invalid("contacts", message),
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

/// Voce d'audit del tenant con `user` come attore: un errore è solo un
/// avviso nel log.
pub(crate) async fn record(tenant: &TenantContext, user: &str, action: &str, subject: &str) {
    if let Err(error) = audit::record(&tenant.db, user, action, subject).await {
        tracing::warn!("audit del tenant non scritto ({action}, utente {user}): {error:?}");
    }
}

/// Rigenera solo se l'archivio è passato da vuoto a pieno o viceversa.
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

/// Pagina numerata `page` dei contatti che corrispondono a `q`.
pub(crate) async fn list<S: ContactScope>(
    scope: &S,
    tenant: &TenantContext,
    q: &str,
    page: u64,
) -> Result<ContactPage, ServiceError> {
    check_query(q)?;
    if page >= page_count(S::limits().max_contacts) {
        return Err(ServiceError::invalid("page", "Pagina fuori intervallo"));
    }
    scope
        .store(tenant)
        .list(q, page)
        .await
        .map_err(ServiceError::internal)
}

pub(crate) async fn get<S: ContactScope>(
    scope: &S,
    tenant: &TenantContext,
    id: &str,
) -> Result<Contact, ServiceError> {
    scope
        .store(tenant)
        .get(parse_id(id)?)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

pub(crate) async fn create<S: ContactScope>(
    state: &AppState,
    tenant: &TenantContext,
    scope: &S,
    fields: ContactFields,
) -> Result<Saved, ServiceError> {
    let country = country(state, tenant).await?;
    let store = scope.store(tenant);
    let field = invalid_field(&fields);
    let was_empty = if S::regenerates() {
        store.count().await.map_err(ServiceError::internal)? == 0
    } else {
        false
    };
    let contact = store
        .create(fields, scope.author(), &country)
        .await
        .map_err(|error| store_error(error, field))?;
    record(
        tenant,
        scope.actor(),
        S::audit().create,
        &contact.id.to_hex(),
    )
    .await;
    let duplicates = duplicates_of(&store, &contact).await?;
    if S::regenerates() {
        regenerate_on_crossing(state, &store, was_empty).await?;
    }
    Ok(Saved {
        contact,
        duplicates,
    })
}

pub(crate) async fn update<S: ContactScope>(
    state: &AppState,
    tenant: &TenantContext,
    scope: &S,
    id: &str,
    patch: ContactPatch,
) -> Result<Saved, ServiceError> {
    let id = parse_id(id)?;
    let country = country(state, tenant).await?;
    let store = scope.store(tenant);
    let existing = store
        .get(id)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let mut merged = existing.fields();
    patch.clone().apply(&mut merged);
    let field = invalid_field(&merged);
    let contact = store
        .update(id, patch, scope.author(), &country)
        .await
        .map_err(|error| store_error(error, field))?;
    record(
        tenant,
        scope.actor(),
        S::audit().update,
        &contact.id.to_hex(),
    )
    .await;
    let duplicates = duplicates_of(&store, &contact).await?;
    Ok(Saved {
        contact,
        duplicates,
    })
}

pub(crate) async fn delete<S: ContactScope>(
    state: &AppState,
    tenant: &TenantContext,
    scope: &S,
    id: &str,
) -> Result<(), ServiceError> {
    let id = parse_id(id)?;
    let store = scope.store(tenant);
    if !store.delete(id).await.map_err(ServiceError::internal)? {
        return Err(ServiceError::NotFound);
    }
    record(tenant, scope.actor(), S::audit().delete, &id.to_hex()).await;
    if S::regenerates() {
        regenerate_on_crossing(state, &store, false).await?;
    }
    Ok(())
}

pub(crate) async fn delete_many<S: ContactScope>(
    state: &AppState,
    tenant: &TenantContext,
    scope: &S,
    ids: &[String],
) -> Result<u64, ServiceError> {
    if ids.len() > MAX_DELETE_IDS {
        return Err(ServiceError::invalid(
            "ids",
            format!("Al massimo {MAX_DELETE_IDS} contatti per cancellazione"),
        ));
    }
    let ids: Vec<ObjectId> = ids
        .iter()
        .map(|id| {
            ObjectId::parse_str(id)
                .map_err(|_| ServiceError::invalid("ids", "Identificativo non valido"))
        })
        .collect::<Result<_, _>>()?;
    let store = scope.store(tenant);
    let deleted = store
        .delete_many(&ids)
        .await
        .map_err(ServiceError::internal)?;
    if deleted > 0 {
        record(
            tenant,
            scope.actor(),
            S::audit().delete_many,
            &deleted.to_string(),
        )
        .await;
        if S::regenerates() {
            regenerate_on_crossing(state, &store, false).await?;
        }
    }
    Ok(deleted)
}

pub(crate) async fn lookup<S: ContactScope>(
    state: &AppState,
    tenant: &TenantContext,
    scope: &S,
    number: &str,
) -> Result<LookupResult, ServiceError> {
    let country = country(state, tenant).await?;
    let keys = lookup_keys(number, &country);
    let found = scope
        .store(tenant)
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

/// File CSV dei contatti che corrispondono a `q` e numero delle righe,
/// senza audit.
pub(crate) async fn build_export(
    store: &ContactStore,
    q: &str,
) -> Result<(Vec<u8>, usize), ServiceError> {
    check_query(q)?;
    let contacts = store.search_all(q).await.map_err(ServiceError::internal)?;
    let mut text = export_header();
    for contact in &contacts {
        text.push_str(&export_row(contact));
    }
    Ok((text.into_bytes(), contacts.len()))
}

/// Soggetto dell'audit di un'esportazione di `rows` righe: `all` senza
/// filtro.
pub(crate) fn export_subject(rows: usize, q: &str, all: &str) -> String {
    let filter = if q.trim().is_empty() {
        all
    } else {
        "con filtro"
    };
    format!("{rows} righe, {filter}")
}

pub(crate) async fn import_csv<S: ContactScope>(
    state: &AppState,
    tenant: &TenantContext,
    scope: &S,
    bytes: &[u8],
    mode: ImportMode,
    dry_run: bool,
) -> Result<ImportReport, ServiceError> {
    let limits = S::limits();
    if bytes.len() > limits.max_import_bytes {
        return Err(ServiceError::TooLarge {
            field: "file",
            message: limits.too_large.to_string(),
        });
    }
    let parsed =
        parse_import(bytes).map_err(|reject| ServiceError::invalid("file", reject.message))?;
    // Ogni riga di dati è in `rows` o in `errors`, mai in entrambi.
    if let Some(max_rows) = limits.max_import_rows
        && parsed.rows.len() + parsed.errors.len() > max_rows
    {
        return Err(ServiceError::invalid(
            "file",
            format!("Il file supera le {max_rows} righe di contatti"),
        ));
    }
    let country = country(state, tenant).await?;
    let store = scope.store(tenant);
    let ids: HashSet<ObjectId> = store
        .all_ids()
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .collect();
    let count = ids.len() as u64;
    let (max, full) = store.capacity();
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
    let plan = plan_import_with_limit(&ids, &stored, count, parsed, mode, max, &full);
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
        .apply_import(&plan, scope.author(), &country)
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
    record(tenant, scope.actor(), S::audit().import, &subject).await;
    if S::regenerates() {
        regenerate_on_crossing(state, &store, count == 0).await?;
    }
    Ok(report)
}
