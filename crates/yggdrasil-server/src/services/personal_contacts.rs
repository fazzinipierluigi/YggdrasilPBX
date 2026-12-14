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
use super::page::{Page, PageRequest};
use super::{ServiceError, audit};
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{Document, doc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::contacts::{
    Contact, ContactFields, ContactMatch, ContactPage, ContactPatch, ContactStore, ImportMode,
    LinkedExtension, MAX_DELETE_IDS, MAX_PERSONAL_CONTACTS, MAX_PERSONAL_IMPORT_BYTES,
    MAX_PERSONAL_IMPORT_ROWS, MAX_QUERY_CHARS, PAGE_SIZE, PersonalSettings, caller_label,
    dialplan_safe_name, export_header, export_row, extension_of, load_personal_settings,
    lookup_keys, parse_import, plan_import_with_limit, purge_orphans, save_personal_settings,
    validate_contact,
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

/// Pagine possibili dell'elenco (da 0): oltre non ci può essere nulla.
fn page_count() -> u64 {
    MAX_PERSONAL_CONTACTS.div_ceil(PAGE_SIZE)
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

fn store(tenant: &TenantContext, owner: &str) -> ContactStore {
    ContactStore::personal(&tenant.db, owner)
}

async fn country(state: &AppState, tenant: &TenantContext) -> Result<String, ServiceError> {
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
        TelephonyError::Conflict(message) => ServiceError::Invalid {
            field: "contacts",
            message,
        },
        TelephonyError::NotFound(_) => ServiceError::NotFound,
        error => ServiceError::internal(error),
    }
}

fn invalid_field(fields: &ContactFields) -> &'static str {
    validate_contact(fields)
        .err()
        .map_or("numbers", |e| e.field)
}

/// Voce d'audit con `user` come attore. Le scritture ricevono l'attore a
/// parte dal proprietario (`actor`): lo `user_id` per la sessione, il
/// pannello e la TUI, `personale:<user_id>:<token_id>` per un token
/// personale nella v1 (pezzo 10, spec §15).
async fn record(tenant: &TenantContext, user: &str, action: &str, subject: &str) {
    if let Err(error) = audit::record(&tenant.db, user, action, subject).await {
        tracing::warn!("audit del tenant non scritto ({action}, utente {user}): {error:?}");
    }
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
    record(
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
    check_query(q)?;
    if page >= page_count() {
        return Err(ServiceError::Invalid {
            field: "page",
            message: "Pagina fuori intervallo".to_string(),
        });
    }
    store(tenant, owner)
        .list(q, page)
        .await
        .map_err(ServiceError::internal)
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
    super::contacts::contacts_page(&store(tenant, user_id), q, &page).await
}

pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    id: &str,
) -> Result<Contact, ServiceError> {
    store(tenant, owner)
        .get(parse_id(id)?)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
    fields: ContactFields,
) -> Result<Saved, ServiceError> {
    let country = country(state, tenant).await?;
    let store = store(tenant, owner);
    let field = invalid_field(&fields);
    let contact = store
        .create(fields, owner, &country)
        .await
        .map_err(|error| store_error(error, field))?;
    record(
        tenant,
        actor,
        audit::PERSONAL_CONTACT_CREATE,
        &contact.id.to_hex(),
    )
    .await;
    let duplicates = duplicates_of(&store, &contact).await?;
    Ok(Saved {
        contact,
        duplicates,
    })
}

pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
    id: &str,
    patch: ContactPatch,
) -> Result<Saved, ServiceError> {
    let id = parse_id(id)?;
    let country = country(state, tenant).await?;
    let store = store(tenant, owner);
    let existing = store
        .get(id)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let mut merged = existing.fields();
    patch.clone().apply(&mut merged);
    let field = invalid_field(&merged);
    let contact = store
        .update(id, patch, owner, &country)
        .await
        .map_err(|error| store_error(error, field))?;
    record(
        tenant,
        actor,
        audit::PERSONAL_CONTACT_UPDATE,
        &contact.id.to_hex(),
    )
    .await;
    let duplicates = duplicates_of(&store, &contact).await?;
    Ok(Saved {
        contact,
        duplicates,
    })
}

pub async fn delete(
    _state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
    id: &str,
) -> Result<(), ServiceError> {
    let id = parse_id(id)?;
    if !store(tenant, owner)
        .delete(id)
        .await
        .map_err(ServiceError::internal)?
    {
        return Err(ServiceError::NotFound);
    }
    record(tenant, actor, audit::PERSONAL_CONTACT_DELETE, &id.to_hex()).await;
    Ok(())
}

pub async fn delete_many(
    _state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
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
    let deleted = store(tenant, owner)
        .delete_many(&ids)
        .await
        .map_err(ServiceError::internal)?;
    if deleted > 0 {
        record(
            tenant,
            actor,
            audit::PERSONAL_CONTACTS_DELETE,
            &deleted.to_string(),
        )
        .await;
    }
    Ok(deleted)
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
        record(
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
    let country = country(state, tenant).await?;
    let keys = lookup_keys(number, &country);
    let found = store(tenant, owner)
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

pub async fn export_csv(
    _state: &AppState,
    tenant: &TenantContext,
    owner: &str,
    actor: &str,
    q: &str,
) -> Result<Vec<u8>, ServiceError> {
    check_query(q)?;
    let contacts = store(tenant, owner)
        .search_all(q)
        .await
        .map_err(ServiceError::internal)?;
    let mut text = export_header();
    for contact in &contacts {
        text.push_str(&export_row(contact));
    }
    let filter = if q.trim().is_empty() {
        "tutti"
    } else {
        "con filtro"
    };
    record(
        tenant,
        actor,
        audit::PERSONAL_CONTACTS_EXPORT,
        &format!("{} righe, {filter}", contacts.len()),
    )
    .await;
    Ok(text.into_bytes())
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
    if bytes.len() > MAX_PERSONAL_IMPORT_BYTES {
        return Err(ServiceError::TooLarge {
            field: "file",
            message: "Il file supera 1 MiB".to_string(),
        });
    }
    let parsed = parse_import(bytes).map_err(|reject| ServiceError::Invalid {
        field: "file",
        message: reject.message,
    })?;
    // Ogni riga di dati è in `rows` o in `errors`, mai in entrambi.
    if parsed.rows.len() + parsed.errors.len() > MAX_PERSONAL_IMPORT_ROWS {
        return Err(ServiceError::Invalid {
            field: "file",
            message: format!("Il file supera le {MAX_PERSONAL_IMPORT_ROWS} righe di contatti"),
        });
    }
    let country = country(state, tenant).await?;
    let store = store(tenant, owner);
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
        .apply_import(&plan, owner, &country)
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
    record(tenant, actor, audit::PERSONAL_CONTACTS_IMPORT, &subject).await;
    Ok(report)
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
