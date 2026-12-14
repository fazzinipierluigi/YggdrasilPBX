//! Rubrica del canale locale (Fase 3, pezzo 6).
//!
//! Chiama direttamente `services::contacts`, lo stesso strato delle rotte
//! REST: stessi permessi (`Contacts`: elenco e prova di un numero da
//! `Elenco`; dettaglio, esportazione e impostazioni in lettura da `Lettura`;
//! il resto da `Scrittura`), stessi 422 e 404 con campo e messaggio. Il
//! livello vero di chi chiede va al servizio, che toglie email e note sotto
//! `Lettura`.
//!
//! Il file non viaggia nel canale. L'importazione legge dalla cartella
//! `/srv/yggdrasil-import/<slug>/` (come l'audio): un nome solo, la cartella
//! del tenant, mai un collegamento, un unico errore per ogni problema.
//! L'esportazione scrive in `/var/lib/yggdrasil/exports/<slug>/`
//! ([`crate::contacts::exports`]): cartelle `0700` create dal servizio, mai
//! collegamenti, file `0600`, audit solo dopo il file scritto.

use crate::contacts::exports::{CONTACTS_EXPORT_DIR, prepare_export_dir};
use crate::services::ServiceError;
use crate::services::contacts::{self as service, ImportReport, Saved};
use crate::tenant::{AppState, TenantContext};
use crate::ui_call_apps::read_import_bytes;
use crate::ui_manage::{TenantGuard, tenant_guard};
use serde::Serialize;
use serde_json::{Value, json};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::contacts::{
    self as domain, Contact, ContactFields, ContactNumber, ContactPatch, ContactsSettings,
    MAX_IMPORT_BYTES,
};
use yggdrasil_tui::{ExportedFile, ManageError, Op};
use yggdrasil_ui::call_apps::SOUND_IMPORT_DIR;
use yggdrasil_ui::contacts::{
    self as text, CallerNameMode, EXPORT_UNAVAILABLE, ImportMode, NumberType,
};
use yggdrasil_ui::server::{
    ACCESS_DENIED, ContactDetail, ContactForm, ContactRow, ContactSettingsView, ContactsView,
    DuplicateView, ImportRowError, ImportSummary, LookupOutcome, LookupStatsView, NOT_FOUND,
    NumberView, SERVICE_UNAVAILABLE, SavedContact,
};

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Contacts,
        level,
    }
}

const ELENCO: RequiredPermission = permission(Level::Elenco);
const LETTURA: RequiredPermission = permission(Level::Lettura);
const SCRITTURA: RequiredPermission = permission(Level::Scrittura);

/// Errore del servizio come lo darebbe la REST: 422 e 413 con campo e
/// messaggio, 404 senza dettagli, tutto il resto il messaggio generico.
fn service_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::NotFound => ManageError::general(NOT_FOUND),
        ServiceError::Invalid { field, message } | ServiceError::TooLarge { field, message } => {
            ManageError::at(field, &message)
        }
        ServiceError::Unavailable { message } => ManageError::general(&message),
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

fn json_of<T: Serialize>(value: T) -> Result<Value, ManageError> {
    serde_json::to_value(value).map_err(|_| ManageError::general(SERVICE_UNAVAILABLE))
}

/// Livello vero di chi chiede sul modulo (la chiamata ha già verificato
/// almeno `Elenco`).
fn level_of(guard: &TenantGuard) -> Level {
    if guard.allowed(SCRITTURA) {
        Level::Scrittura
    } else if guard.allowed(LETTURA) {
        Level::Lettura
    } else {
        Level::Elenco
    }
}

/// Utente autorizzato, stato e tenant.
async fn caller(
    t: &str,
    required: RequiredPermission,
) -> Result<(AppState, TenantContext, String), ManageError> {
    let TenantGuard {
        state,
        ctx,
        principal,
    } = tenant_guard(t, Some(required)).await?;
    Ok((state, ctx, principal.user_id))
}

fn ui_type(kind: domain::NumberType) -> NumberType {
    serde_json::to_value(kind)
        .ok()
        .and_then(|value| value.as_str().and_then(NumberType::from_value))
        .unwrap_or(NumberType::Altro)
}

fn domain_type(kind: NumberType) -> domain::NumberType {
    serde_json::from_value(Value::String(kind.value().to_string()))
        .unwrap_or(domain::NumberType::Altro)
}

fn unix(date: mongodb::bson::DateTime) -> i64 {
    date.timestamp_millis().div_euclid(1000)
}

fn row(contact: &Contact) -> ContactRow {
    ContactRow {
        id: contact.id.to_hex(),
        label: domain::contact_label(&contact.fields()),
        first_name: contact.first_name.clone(),
        last_name: contact.last_name.clone(),
        company: contact.company.clone(),
        email: contact.email.clone(),
        numbers: contact
            .numbers
            .iter()
            .map(|n| NumberView {
                r#type: ui_type(n.r#type),
                number: n.number.clone(),
            })
            .collect(),
    }
}

fn detail(contact: &Contact) -> ContactDetail {
    ContactDetail {
        id: contact.id.to_hex(),
        label: domain::contact_label(&contact.fields()),
        form: ContactForm {
            first_name: contact.first_name.clone(),
            last_name: contact.last_name.clone(),
            company: contact.company.clone(),
            email: contact.email.clone(),
            notes: contact.notes.clone(),
            numbers: row(contact).numbers,
        },
        created_unix: unix(contact.created_at),
        updated_unix: unix(contact.updated_at),
    }
}

fn numbers_of(form: &ContactForm) -> Vec<ContactNumber> {
    form.numbers
        .iter()
        .map(|n| ContactNumber {
            r#type: domain_type(n.r#type),
            number: n.number.clone(),
        })
        .collect()
}

fn fields_of(form: ContactForm) -> ContactFields {
    ContactFields {
        numbers: numbers_of(&form),
        first_name: form.first_name,
        last_name: form.last_name,
        company: form.company,
        email: form.email,
        notes: form.notes,
    }
}

/// Il modulo della TUI porta sempre tutti i campi: la modifica li sostituisce
/// tutti.
fn patch_of(form: ContactForm) -> ContactPatch {
    ContactPatch {
        numbers: Some(numbers_of(&form)),
        first_name: Some(form.first_name),
        last_name: Some(form.last_name),
        company: Some(form.company),
        email: Some(form.email),
        notes: Some(form.notes),
    }
}

fn saved_view(saved: &Saved) -> SavedContact {
    SavedContact {
        id: saved.contact.id.to_hex(),
        duplicates: saved
            .duplicates
            .iter()
            .map(|duplicate| DuplicateView {
                id: duplicate.id.to_hex(),
                label: duplicate.label.clone(),
            })
            .collect(),
    }
}

fn summary(report: ImportReport) -> ImportSummary {
    ImportSummary {
        created: report.created,
        updated: report.updated,
        deleted: report.deleted,
        warnings: report.warnings,
        errors: report
            .errors
            .into_iter()
            .map(|error| ImportRowError {
                row: error.row as u64,
                column: error.column,
                message: error.message,
            })
            .collect(),
        more: report.more,
    }
}

fn import_mode(mode: ImportMode) -> domain::ImportMode {
    match mode {
        ImportMode::Aggiungi => domain::ImportMode::Aggiungi,
        ImportMode::Sostituisci => domain::ImportMode::Sostituisci,
    }
}

fn mode_of(mode: CallerNameMode) -> domain::CallerNameMode {
    match mode {
        CallerNameMode::Sempre => domain::CallerNameMode::Sempre,
        CallerNameMode::SeManca => domain::CallerNameMode::SeManca,
        CallerNameMode::Mai => domain::CallerNameMode::Mai,
    }
}

fn mode_view(mode: domain::CallerNameMode) -> CallerNameMode {
    match mode {
        domain::CallerNameMode::Sempre => CallerNameMode::Sempre,
        domain::CallerNameMode::SeManca => CallerNameMode::SeManca,
        domain::CallerNameMode::Mai => CallerNameMode::Mai,
    }
}

fn settings_view(view: service::SettingsView) -> ContactSettingsView {
    ContactSettingsView {
        caller_name: mode_view(view.caller_name),
        lookup: LookupStatsView {
            active: view.lookup.active,
            hits: view.lookup.hits,
            misses: view.lookup.misses,
            refused: view.lookup.refused,
            errors: view.lookup.errors,
            last_hit: view.lookup.last_hit,
        },
    }
}

/// Importa il CSV `file` dalla cartella di importazione del tenant sotto
/// `base` (in produzione `/srv/yggdrasil-import`). Un file con errori di riga
/// non scrive nulla e restituisce comunque il riepilogo con gli errori.
pub async fn import_contacts_file(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    base: &Path,
    file: &str,
    mode: ImportMode,
    dry_run: bool,
) -> Result<ImportSummary, ManageError> {
    let (base, data_dir) = (base.to_path_buf(), state.asterisk_data_dir.clone());
    let (slug, owned) = (tenant.slug.as_str().to_string(), file.to_string());
    // Un byte oltre il limite: lo rifiuta il servizio, con il suo messaggio.
    let bytes = tokio::task::spawn_blocking(move || {
        read_import_bytes(
            &base,
            &data_dir,
            &slug,
            &owned,
            MAX_IMPORT_BYTES as u64 + 1,
            text::FILE_TOO_BIG,
        )
    })
    .await
    .map_err(|error| {
        tracing::error!("lettura del file di importazione della rubrica non riuscita: {error}");
        ManageError::general(SERVICE_UNAVAILABLE)
    })?
    .map_err(|message| ManageError::at("file", message))?;
    service::import_csv(state, tenant, user, &bytes, import_mode(mode), dry_run)
        .await
        .map(summary)
        .map_err(service_error)
}

/// Scrive `rubrica-<AAAAMMGG-hhmmss>.csv` (`0600`) in `base/<slug>/`
/// (in produzione `/var/lib/yggdrasil/exports`, scrivibile dal servizio con
/// systemd e con OpenRC; cartelle `0700` create qui, mai collegamenti), con
/// `q` come filtro; l'audit segue il file scritto. La risposta porta il nome
/// e il percorso completo.
pub async fn export_contacts_file(
    _state: &AppState,
    tenant: &TenantContext,
    user: &str,
    base: &Path,
    q: &str,
) -> Result<ExportedFile, ManageError> {
    let (bytes, rows) = service::build_export(tenant, q)
        .await
        .map_err(service_error)?;
    let (base, slug) = (base.to_path_buf(), tenant.slug.as_str().to_string());
    let stem = format!("rubrica-{}", jiff::Zoned::now().strftime("%Y%m%d-%H%M%S"));
    let written = tokio::task::spawn_blocking(move || {
        let dir = prepare_export_dir(&base, &slug)?;
        // Due esportazioni nello stesso secondo: la seconda prende un suffisso.
        for attempt in 0..100u32 {
            let name = if attempt == 0 {
                format!("{stem}.csv")
            } else {
                format!("{stem}-{attempt}.csv")
            };
            let opened = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(dir.join(&name));
            match opened {
                Ok(mut file) => {
                    // Un file scritto a metà non resta.
                    let done = file.write_all(&bytes).and_then(|()| file.sync_all());
                    if let Err(error) = done {
                        let _ = std::fs::remove_file(dir.join(&name));
                        return Err(error);
                    }
                    return Ok((name.clone(), dir.join(&name)));
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
    })
    .await
    .map_err(|_| ManageError::general(SERVICE_UNAVAILABLE))?
    .map_err(|error| {
        tracing::warn!("file di esportazione della rubrica non scritto: {error}");
        ManageError::at("file", EXPORT_UNAVAILABLE)
    })?;
    service::record_export(tenant, user, rows, q).await;
    let (file, path) = written;
    Ok(ExportedFile {
        file,
        path: path.to_string_lossy().into_owned(),
    })
}

/// Esegue un'operazione della rubrica per il tenant `t`.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    match op {
        Op::ContactsList { q, page } => {
            let guard = tenant_guard(&t, Some(ELENCO)).await?;
            let level = level_of(&guard);
            let TenantGuard {
                state, ctx: tenant, ..
            } = guard;
            let found = service::list(&state, &tenant, level, &q, page)
                .await
                .map_err(service_error)?;
            json_of(ContactsView {
                rows: found.items.iter().map(row).collect(),
                total: found.total,
                page: found.page,
                page_size: found.page_size,
                details_visible: level >= Level::Lettura,
            })
        }
        Op::ContactGet { id } => {
            let guard = tenant_guard(&t, Some(LETTURA)).await?;
            let level = level_of(&guard);
            let TenantGuard {
                state, ctx: tenant, ..
            } = guard;
            let contact = service::get(&state, &tenant, level, &id)
                .await
                .map_err(service_error)?;
            json_of(detail(&contact))
        }
        Op::ContactSave { id, payload } => {
            let (state, tenant, user) = caller(&t, SCRITTURA).await?;
            let form: ContactForm = serde_json::from_str(&payload)
                .map_err(|_| ManageError::at("payload", text::INVALID_FORM_PAYLOAD))?;
            let saved = match id {
                Some(id) => service::update(&state, &tenant, &user, &id, patch_of(form)).await,
                None => service::create(&state, &tenant, &user, fields_of(form)).await,
            }
            .map_err(service_error)?;
            json_of(saved_view(&saved))
        }
        Op::ContactDelete { id } => {
            let (state, tenant, user) = caller(&t, SCRITTURA).await?;
            service::delete(&state, &tenant, &user, &id)
                .await
                .map_err(service_error)?;
            Ok(Value::Null)
        }
        Op::ContactsDelete { ids } => {
            let (state, tenant, user) = caller(&t, SCRITTURA).await?;
            let deleted = service::delete_many(&state, &tenant, &user, &ids)
                .await
                .map_err(service_error)?;
            Ok(json!({ "deleted": deleted }))
        }
        Op::ContactLookup { number } => {
            let (state, tenant, _) = caller(&t, ELENCO).await?;
            let result = service::lookup(&state, &tenant, &number)
                .await
                .map_err(service_error)?;
            json_of(LookupOutcome {
                keys: result.keys,
                matched: result.matched.map(|found| DuplicateView {
                    id: found.id.to_hex(),
                    label: found.label,
                }),
                name: result.name,
            })
        }
        Op::ContactsImportPath {
            file,
            mode,
            dry_run,
        } => {
            let (state, tenant, user) = caller(&t, SCRITTURA).await?;
            json_of(
                import_contacts_file(
                    &state,
                    &tenant,
                    &user,
                    Path::new(SOUND_IMPORT_DIR),
                    &file,
                    mode,
                    dry_run,
                )
                .await?,
            )
        }
        Op::ContactsExportPath { q } => {
            let (state, tenant, user) = caller(&t, LETTURA).await?;
            json_of(
                export_contacts_file(&state, &tenant, &user, Path::new(CONTACTS_EXPORT_DIR), &q)
                    .await?,
            )
        }
        Op::ContactsSettingsGet => {
            let (state, tenant, _) = caller(&t, LETTURA).await?;
            json_of(settings_view(
                service::settings_get(&state, &tenant)
                    .await
                    .map_err(service_error)?,
            ))
        }
        Op::ContactsSettingsSet { caller_name } => {
            let (state, tenant, user) = caller(&t, SCRITTURA).await?;
            let settings = ContactsSettings {
                caller_name: mode_of(caller_name),
            };
            json_of(settings_view(
                service::settings_set(&state, &tenant, &user, settings)
                    .await
                    .map_err(service_error)?,
            ))
        }
        // Le altre operazioni non passano da qui.
        _ => Err(ManageError::general(ACCESS_DENIED)),
    }
}
