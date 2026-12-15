//! Rubrica condivisa del tenant (Fase 3, pezzo 6): lo strato di servizio
//! di REST, pannello e TUI. Contratti del Task 2: le firme sono quelle
//! definitive, i corpi arrivano nel Task 4 (per ora `Internal`).
//!
//! Il chiamante ha già verificato il permesso del modulo `Contacts`; `user`
//! è l'id dell'utente per l'audit e `updated_by`.

use super::contacts_common::{self as common, AuditActions, ContactScope, Limits};
use super::page::{Page, PageRequest};
use super::{ServiceError, audit};
use crate::tenant::{AppState, TenantContext};
use serde::Serialize;
use std::sync::atomic::Ordering;
use yggdrasil_acl::Level;
use yggdrasil_telephony::contacts::{
    CallerNameMode, Contact, ContactFields, ContactPage, ContactPatch, ContactStore,
    ContactsSettings, ImportMode, MAX_CONTACTS, MAX_IMPORT_BYTES, load_contacts_settings,
    save_contacts_settings,
};

pub use super::contacts_common::{ImportReport, LookupResult, Saved};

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

/// La rubrica condivisa vista da `user`, che scrive e agisce.
struct Shared<'a> {
    user: &'a str,
}

impl ContactScope for Shared<'_> {
    fn store(&self, tenant: &TenantContext) -> ContactStore {
        store(tenant)
    }

    fn limits() -> Limits {
        Limits {
            max_contacts: MAX_CONTACTS,
            max_import_bytes: MAX_IMPORT_BYTES,
            too_large: "Il file supera i 5 MiB",
            max_import_rows: None,
        }
    }

    fn audit() -> AuditActions {
        AuditActions {
            create: audit::CONTACT_CREATE,
            update: audit::CONTACT_UPDATE,
            delete: audit::CONTACT_DELETE,
            delete_many: audit::CONTACTS_DELETE,
            import: audit::CONTACTS_IMPORT,
        }
    }

    fn author(&self) -> &str {
        self.user
    }

    fn actor(&self) -> &str {
        self.user
    }

    fn regenerates() -> bool {
        true
    }
}

/// Lettura senza autore: chi legge non scrive né lascia audit.
const READER: Shared<'static> = Shared { user: "" };

fn store(tenant: &TenantContext) -> ContactStore {
    ContactStore::shared(&tenant.db)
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
    let mut found = common::list(&READER, tenant, q, page).await?;
    found.items = found
        .items
        .into_iter()
        .map(|contact| strip_for(level, contact))
        .collect();
    Ok(found)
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
    let found = common::contacts_page(&store(tenant), q, &page).await?;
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
    common::get(&READER, tenant, id)
        .await
        .map(|contact| strip_for(level, contact))
}

pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    fields: ContactFields,
) -> Result<Saved, ServiceError> {
    common::create(state, tenant, &Shared { user }, fields).await
}

pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    id: &str,
    patch: ContactPatch,
) -> Result<Saved, ServiceError> {
    common::update(state, tenant, &Shared { user }, id, patch).await
}

pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    id: &str,
) -> Result<(), ServiceError> {
    common::delete(state, tenant, &Shared { user }, id).await
}

pub async fn delete_many(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    ids: &[String],
) -> Result<u64, ServiceError> {
    common::delete_many(state, tenant, &Shared { user }, ids).await
}

pub async fn lookup(
    state: &AppState,
    tenant: &TenantContext,
    number: &str,
) -> Result<LookupResult, ServiceError> {
    common::lookup(state, tenant, &READER, number).await
}

/// File CSV della rubrica (con `q` come filtro) e numero delle righe, senza
/// audit: chi lo scrive su disco registra con [`record_export`] solo dopo il
/// file.
pub async fn build_export(
    tenant: &TenantContext,
    q: &str,
) -> Result<(Vec<u8>, usize), ServiceError> {
    common::build_export(&store(tenant), q).await
}

/// Audit `contacts.export` di un'esportazione riuscita di `rows` righe.
pub async fn record_export(tenant: &TenantContext, user: &str, rows: usize, q: &str) {
    common::record(
        tenant,
        user,
        audit::CONTACTS_EXPORT,
        &common::export_subject(rows, q, "tutta"),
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
    common::import_csv(state, tenant, &Shared { user }, bytes, mode, dry_run).await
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
    common::record(tenant, user, audit::CONTACTS_SETTINGS, &name).await;
    let off = |mode: CallerNameMode| mode == CallerNameMode::Mai;
    if off(previous.caller_name) != off(settings.caller_name) {
        super::regenerate_and_reload(state).await?;
    }
    settings_view(state, tenant, settings).await
}
