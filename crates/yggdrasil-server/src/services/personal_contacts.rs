//! Contatti personali dell'utente (Fase 3, pezzo 7): lo strato di servizio
//! di REST e pannello.
//!
//! Regola di riservatezza: `owner` è l'id dell'utente della sessione
//! (`TenantUser` nella REST, `ui_manage::tenant_guard` nella web), mai un input.
//! Ogni accesso ai contatti passa da `ContactStore::personal(db, owner)`.
//! Nessun nome, numero, email o nota in log, audit o errori. Nessuna
//! rigenerazione della configurazione: il nome del chiamante legge i
//! contatti al momento della chiamata.

use super::contacts::{ImportReport, LookupResult, Saved};
use super::contacts_common::{self as common, AuditActions, ContactScope, Limits};
use super::page::{Page, PageRequest};
use super::{ServiceError, audit};
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::{Document, doc};
use serde::{Deserialize, Serialize};
use yggdrasil_telephony::contacts::{
    Contact, ContactFields, ContactPage, ContactPatch, ContactStore, ImportMode, LinkedExtension,
    MAX_DELETE_IDS, MAX_PERSONAL_CONTACTS, MAX_PERSONAL_IMPORT_BYTES, MAX_PERSONAL_IMPORT_ROWS,
    PersonalSettings, extension_of, load_personal_settings, purge_orphans, save_personal_settings,
};
use yggdrasil_telephony::provisioning::directory::store::last_personal_of;

/// L'utente della sessione, il suo interno e le sue scelte (`GET /me`).
#[derive(Debug, Clone, Serialize)]
pub struct Me {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub extension: Option<LinkedExtension>,
    pub settings: PersonalSettings,
    /// Ultimo scaricamento dei propri contatti da un telefono (pezzo 8,
    /// spec §8.6); `null` se mai.
    pub phone_directory_last: Option<PhoneDirectoryLast>,
}

/// Quando e da dove un telefono ha scaricato i contatti dell'utente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PhoneDirectoryLast {
    /// RFC 3339.
    pub at: String,
    pub ip: String,
}

/// Scelte da cambiare (`PUT /me/settings`): un campo assente resta com'è.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PersonalSettingsPatch {
    pub caller_name: Option<bool>,
    pub phone_directory: Option<bool>,
}

/// I contatti personali di `owner`; `actor` agisce (lo `user_id` per la
/// sessione, il pannello e la TUI, `personale:<user_id>:<token_id>` per un
/// token personale nella v1, pezzo 10, spec §15).
struct Personal<'a> {
    owner: &'a str,
    actor: &'a str,
}

impl<'a> Personal<'a> {
    /// Lettura: chi legge è il proprietario.
    fn reader(owner: &'a str) -> Self {
        Personal {
            owner,
            actor: owner,
        }
    }
}

impl ContactScope for Personal<'_> {
    fn store(&self, tenant: &TenantContext) -> ContactStore {
        store(tenant, self.owner)
    }

    fn limits() -> Limits {
        Limits {
            max_contacts: MAX_PERSONAL_CONTACTS,
            max_import_bytes: MAX_PERSONAL_IMPORT_BYTES,
            too_large: "Il file supera 1 MiB",
            max_import_rows: Some(MAX_PERSONAL_IMPORT_ROWS),
        }
    }

    fn audit() -> AuditActions {
        AuditActions {
            create: audit::PERSONAL_CONTACT_CREATE,
            update: audit::PERSONAL_CONTACT_UPDATE,
            delete: audit::PERSONAL_CONTACT_DELETE,
            delete_many: audit::PERSONAL_CONTACTS_DELETE,
            import: audit::PERSONAL_CONTACTS_IMPORT,
        }
    }

    fn author(&self) -> &str {
        self.owner
    }

    fn actor(&self) -> &str {
        self.actor
    }

    fn regenerates() -> bool {
        false
    }
}

fn store(tenant: &TenantContext, owner: &str) -> ContactStore {
    ContactStore::personal(&tenant.db, owner)
}

pub async fn me(
    _state: &AppState,
    tenant: &TenantContext,
    owner: &str,
) -> Result<Me, ServiceError> {
    let user = tenant
        .db
        .collection::<Document>("users")
        .find_one(doc! { "_id": owner })
        .projection(doc! { "username": 1, "display_name": 1 })
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let text = |key: &str| user.get_str(key).unwrap_or_default().to_string();
    Ok(Me {
        id: owner.to_string(),
        username: text("username"),
        display_name: text("display_name"),
        extension: extension_of(&tenant.db, owner)
            .await
            .map_err(ServiceError::internal)?,
        settings: load_personal_settings(&tenant.db, owner)
            .await
            .map_err(ServiceError::internal)?,
        phone_directory_last: last_personal_of(&tenant.db, owner)
            .await
            .map_err(ServiceError::internal)?
            .map(|last| PhoneDirectoryLast {
                at: last.at.try_to_rfc3339_string().unwrap_or_default(),
                ip: last.ip,
            }),
    })
}

/// Cambia le scelte dell'utente: i campi assenti di `patch` restano come
/// sono (salvare il nome del chiamante non spegne `phone_directory`).
/// Restituisce le scelte salvate.
pub async fn settings_set(
    _state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
    patch: PersonalSettingsPatch,
) -> Result<PersonalSettings, ServiceError> {
    let mut settings = load_personal_settings(&tenant.db, owner)
        .await
        .map_err(ServiceError::internal)?;
    if let Some(caller_name) = patch.caller_name {
        settings.caller_name = caller_name;
    }
    if let Some(phone_directory) = patch.phone_directory {
        settings.phone_directory = phone_directory;
    }
    save_personal_settings(&tenant.db, owner, &settings)
        .await
        .map_err(ServiceError::internal)?;
    common::record(
        tenant,
        actor,
        audit::PERSONAL_SETTINGS_UPDATE,
        &settings_subject(&settings, patch),
    )
    .await;
    Ok(settings)
}

/// Oggetto dell'audit: il nome del chiamante (`true`/`false`, come nel
/// pezzo 7) e `phone_directory: sì|no` se la richiesta la porta.
fn settings_subject(settings: &PersonalSettings, patch: PersonalSettingsPatch) -> String {
    let mut parts = Vec::with_capacity(2);
    if patch.caller_name.is_some() || patch.phone_directory.is_none() {
        parts.push(settings.caller_name.to_string());
    }
    if let Some(on) = patch.phone_directory {
        parts.push(format!("phone_directory: {}", if on { "sì" } else { "no" }));
    }
    parts.join(", ")
}

pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    q: &str,
    page: u64,
) -> Result<ContactPage, ServiceError> {
    common::list(&Personal::reader(owner), tenant, q, page).await
}

/// Pagina a cursore dei contatti personali di `user_id` (`sort_key`,
/// `_id`); `user_id` viene dalla sessione, mai da un input.
pub async fn list_page(
    _state: &AppState,
    tenant: &TenantContext,
    user_id: &str,
    q: &str,
    page: PageRequest,
) -> Result<Page<Contact>, ServiceError> {
    common::contacts_page(&store(tenant, user_id), q, &page).await
}

pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    id: &str,
) -> Result<Contact, ServiceError> {
    common::get(&Personal::reader(owner), tenant, id).await
}

pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
    fields: ContactFields,
) -> Result<Saved, ServiceError> {
    common::create(state, tenant, &Personal { owner, actor }, fields).await
}

pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
    id: &str,
    patch: ContactPatch,
) -> Result<Saved, ServiceError> {
    common::update(state, tenant, &Personal { owner, actor }, id, patch).await
}

pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
    id: &str,
) -> Result<(), ServiceError> {
    common::delete(state, tenant, &Personal { owner, actor }, id).await
}

pub async fn delete_many(
    state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
    ids: &[String],
) -> Result<u64, ServiceError> {
    common::delete_many(state, tenant, &Personal { owner, actor }, ids).await
}

/// Cancella tutti i contatti dell'utente (diritto alla cancellazione).
pub async fn delete_all(
    _state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
) -> Result<u64, ServiceError> {
    let store = store(tenant, owner);
    let ids = store.all_ids().await.map_err(ServiceError::internal)?;
    let mut deleted = 0u64;
    for block in ids.chunks(MAX_DELETE_IDS) {
        deleted += store
            .delete_many(block)
            .await
            .map_err(ServiceError::internal)?;
    }
    if deleted > 0 {
        common::record(
            tenant,
            actor,
            audit::PERSONAL_CONTACTS_DELETE_ALL,
            &deleted.to_string(),
        )
        .await;
    }
    Ok(deleted)
}

pub async fn lookup(
    state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    number: &str,
) -> Result<LookupResult, ServiceError> {
    common::lookup(state, tenant, &Personal::reader(owner), number).await
}

pub async fn export_csv(
    _state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
    q: &str,
) -> Result<Vec<u8>, ServiceError> {
    let (bytes, rows) = common::build_export(&store(tenant, owner), q).await?;
    common::record(
        tenant,
        actor,
        audit::PERSONAL_CONTACTS_EXPORT,
        &common::export_subject(rows, q, "tutti"),
    )
    .await;
    Ok(bytes)
}

pub async fn import_csv(
    state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
    bytes: &[u8],
    mode: ImportMode,
    dry_run: bool,
) -> Result<ImportReport, ServiceError> {
    common::import_csv(
        state,
        tenant,
        &Personal { owner, actor },
        bytes,
        mode,
        dry_run,
    )
    .await
}

/// Pulizia di sistema di tutti i tenant attivi: dati e legami di utenti che
/// non esistono più ([`purge_orphans`]), con una voce di audit per utente
/// (attore `sistema`, id dell'utente e numero di contatti). Gira
/// all'avvio, dopo le migrazioni, e di notte prima della rigenerazione:
/// entrambe rigenerano subito dopo, quindi un legame tolto qui arriva alla
/// configurazione senza una rigenerazione a parte (password del telefono nel
/// browser compresa). Un tenant che fallisce è
/// solo un avviso nel log e non ferma gli altri. Restituisce i legami tolti.
pub async fn purge_orphans_all(state: &AppState) -> u64 {
    use futures::TryStreamExt;
    use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
    let tenants: Result<Vec<TenantDocument>, mongodb::error::Error> = async {
        state
            .mongo
            .control()
            .collection::<TenantDocument>("tenants")
            .find(doc! {})
            .await?
            .try_collect()
            .await
    }
    .await;
    let tenants = match tenants {
        Ok(tenants) => tenants,
        Err(error) => {
            tracing::warn!("pulizia dei contatti personali: tenant non letti: {error}");
            return 0;
        }
    };
    let mut links = 0u64;
    for tenant in tenants
        .into_iter()
        .filter(|t| t.status == TenantStatus::Active)
    {
        let Ok(slug) = TenantSlug::parse(&tenant.slug) else {
            continue;
        };
        let db = state.mongo.tenant(&slug);
        match purge_orphans(&db).await {
            Ok(report) => {
                links += report.links_removed;
                // Legami tolti: titolari cambiati e credenziali del telefono
                // nel browser rigenerate (spec 12 §8.3, Ruling P5 del pezzo
                // 12a).
                if report.links_removed > 0 {
                    state.services.events().credentials_changed(slug.as_str());
                }
                for (user_id, contacts) in &report.users {
                    if let Err(error) = audit::record(
                        &db,
                        audit::SYSTEM_ACTOR,
                        audit::PERSONAL_CONTACTS_PURGE,
                        &format!("{user_id}: {contacts} contatti"),
                    )
                    .await
                    {
                        tracing::warn!(
                            tenant = slug.as_str(),
                            "audit della pulizia non scritto: {error:?}"
                        );
                    }
                }
                if !report.users.is_empty() {
                    tracing::info!(
                        tenant = slug.as_str(),
                        "pulizia dei contatti personali: {} utenti non più presenti",
                        report.users.len()
                    );
                }
            }
            Err(error) => tracing::warn!(
                tenant = slug.as_str(),
                "pulizia dei contatti personali non riuscita: {error}"
            ),
        }
    }
    links
}
