//! Libreria dei firmware della piattaforma (spec §9.1, §9.2, §11.2, §15):
//! caricamento in streaming, modifica, cancellazione e versioni
//! predefinite per modello. Solo l'amministratore di piattaforma; ogni
//! scrittura va in `platform_audit`.

use super::ServiceError;
use super::platform_audit;
use super::security::PlatformCtx;
use crate::provisioning::FirmwareLimits;
use crate::provisioning::firmware_files::{self, UploadError};
use crate::tenant::AppState;
use axum::body::Body;
use serde::Serialize;
use std::collections::BTreeMap;
use yggdrasil_db::{TenantSlug, list_tenant_slugs};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::provisioning::file_templates::get_firmware_choices;
use yggdrasil_telephony::provisioning::firmware_store::{
    self as store, FirmwareReference, get_defaults,
};
use yggdrasil_telephony::provisioning::{
    FirmwareChoice, FirmwareDefaults, FirmwareEntry, InvalidSetting, SHORT_ID_LEN, Vendor,
    clean_file_name, find_model, template_id, validate_entry_models, validate_version,
};

/// Nota di una voce: al massimo 200 caratteri.
const MAX_NOTE: usize = 200;

/// Parametri del caricamento, dalla query di `POST /platform/firmware`.
/// Testi come arrivano: la validazione è qui, prima di leggere il corpo.
#[derive(Debug, Clone, Default)]
pub struct UploadParams {
    pub vendor: String,
    pub version: String,
    pub models: Vec<String>,
    pub file_name: String,
    /// SHA-256 dichiarato (maiuscole ammesse).
    pub sha256: Option<String>,
    pub note: Option<String>,
}

/// Una voce della libreria come la vede la pagina.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntryRow {
    pub short_id: String,
    pub sha256: String,
    pub vendor: Vendor,
    pub models: Vec<String>,
    pub version: String,
    pub file_name: String,
    pub size: u64,
    /// RFC 3339.
    pub uploaded_at: String,
    pub note: Option<String>,
    /// Il file `<sha256>.bin` c'è sul disco.
    pub file_present: bool,
    /// Predefiniti e scelte dei tenant che usano questa versione.
    pub used_by: Vec<FirmwareReference>,
}

/// La libreria con lo spazio occupato e il massimo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LibraryView {
    pub entries: Vec<EntryRow>,
    pub total_size: u64,
    pub quota: u64,
}

fn internal(error: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(error)
}

fn invalid(error: InvalidSetting) -> ServiceError {
    ServiceError::Invalid {
        field: error.field,
        message: error.message,
    }
}

fn invalid_at(field: &'static str, message: impl Into<String>) -> ServiceError {
    ServiceError::Invalid {
        field,
        message: message.into(),
    }
}

/// `InvalidValue` del dominio (422 su `field`), `Conflict` (409); il resto
/// è interno.
fn from_store(error: TelephonyError, field: &'static str) -> ServiceError {
    match error {
        TelephonyError::InvalidValue(message) => invalid_at(field, message),
        TelephonyError::Conflict(message) => ServiceError::Conflict { field, message },
        other => internal(other),
    }
}

fn parse_vendor(vendor: &str) -> Option<Vendor> {
    serde_json::from_value(serde_json::Value::String(vendor.to_string())).ok()
}

fn vendor_name(vendor: Vendor) -> String {
    match serde_json::to_value(vendor) {
        Ok(serde_json::Value::String(name)) => name,
        _ => format!("{vendor:?}").to_lowercase(),
    }
}

fn mib(bytes: u64) -> u64 {
    bytes / (1024 * 1024)
}

/// Nota rifilata, vuota → nessuna; al massimo 200 caratteri, senza
/// caratteri di controllo.
fn clean_note(note: Option<String>) -> Result<Option<String>, ServiceError> {
    let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    if let Some(note) = &note {
        if note.chars().count() > MAX_NOTE {
            return Err(invalid_at(
                "note",
                format!("la nota va al massimo a {MAX_NOTE} caratteri"),
            ));
        }
        if note.chars().any(char::is_control) {
            return Err(invalid_at(
                "note",
                "la nota non può contenere caratteri di controllo",
            ));
        }
    }
    Ok(note)
}

/// Testo di un riferimento per il 409: `piattaforma yealink/T54W` o
/// `tenant acme (yealink/T54W)`.
fn reference_text(reference: &FirmwareReference) -> String {
    match reference {
        FirmwareReference::Platform { model } => format!("piattaforma {model}"),
        FirmwareReference::Tenant { slug, model } => format!("tenant {slug} ({model})"),
    }
}

/// Predefiniti e scelte di tutti i tenant registrati, letti una volta.
struct Usage {
    defaults: FirmwareDefaults,
    tenants: Vec<(String, BTreeMap<String, FirmwareChoice>)>,
}

impl Usage {
    async fn load(state: &AppState) -> Result<Self, ServiceError> {
        let defaults = get_defaults(&state.mongo.control())
            .await
            .map_err(internal)?;
        let mut tenants = Vec::new();
        for slug in list_tenant_slugs(&state.mongo).await.map_err(internal)? {
            let Ok(parsed) = TenantSlug::parse(&slug) else {
                continue;
            };
            let choices = get_firmware_choices(&state.mongo.tenant(&parsed))
                .await
                .map_err(internal)?;
            tenants.push((slug, choices.choices));
        }
        Ok(Self { defaults, tenants })
    }

    /// Come `firmware_store::firmware_references`, per una voce.
    fn references(&self, entry: &FirmwareEntry) -> Vec<FirmwareReference> {
        let keys: Vec<String> = entry
            .models
            .iter()
            .map(|model| template_id(entry.vendor, model))
            .collect();
        let mut references: Vec<FirmwareReference> = keys
            .iter()
            .filter(|key| self.defaults.defaults.get(*key) == Some(&entry.version))
            .map(|key| FirmwareReference::Platform { model: key.clone() })
            .collect();
        for (slug, choices) in &self.tenants {
            for key in &keys {
                if let Some(FirmwareChoice::Version { version }) = choices.get(key)
                    && *version == entry.version
                {
                    references.push(FirmwareReference::Tenant {
                        slug: slug.clone(),
                        model: key.clone(),
                    });
                }
            }
        }
        references
    }
}

fn row(state: &AppState, entry: FirmwareEntry, used_by: Vec<FirmwareReference>) -> EntryRow {
    let file_present =
        firmware_files::file_present(&state.provisioning.firmware_dir, &entry.sha256);
    EntryRow {
        uploaded_at: entry
            .uploaded_at
            .try_to_rfc3339_string()
            .unwrap_or_default(),
        short_id: entry.short_id,
        sha256: entry.sha256,
        vendor: entry.vendor,
        models: entry.models,
        version: entry.version,
        file_name: entry.file_name,
        size: entry.size,
        note: entry.note,
        file_present,
        used_by,
    }
}

/// La voce appena scritta, come riga (nessun riferimento ancora).
pub fn entry_row(state: &AppState, entry: FirmwareEntry) -> EntryRow {
    row(state, entry, Vec::new())
}

/// Tutta la libreria, con il file sul disco e chi usa ogni voce.
pub async fn library(state: &AppState) -> Result<LibraryView, ServiceError> {
    let entries = store::list_firmware(&state.mongo.control())
        .await
        .map_err(internal)?;
    let usage = Usage::load(state).await?;
    let total_size = entries.iter().map(|e| e.size).sum();
    let entries = entries
        .into_iter()
        .map(|entry| {
            let used_by = usage.references(&entry);
            row(state, entry, used_by)
        })
        .collect();
    Ok(LibraryView {
        entries,
        total_size,
        quota: state.provisioning.firmware_limits.max_library,
    })
}

/// Parametri validati.
struct Checked {
    vendor: Vendor,
    version: String,
    models: Vec<String>,
    file_name: String,
    sha256: Option<String>,
    note: Option<String>,
}

fn check_params(params: UploadParams) -> Result<Checked, ServiceError> {
    let vendor = parse_vendor(params.vendor.trim())
        .ok_or_else(|| invalid_at("vendor", "produttore sconosciuto"))?;
    let version = params.version.trim().to_string();
    validate_version(&version).map_err(invalid)?;
    let models: Vec<String> = params
        .models
        .iter()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .collect();
    validate_entry_models(vendor, &models).map_err(invalid)?;
    if params.file_name.trim().is_empty() {
        return Err(invalid_at("file_name", "serve il nome del file"));
    }
    let file_name = clean_file_name(params.file_name.trim());
    let sha256 = match params.sha256.map(|s| s.trim().to_ascii_lowercase()) {
        Some(sha) if sha.is_empty() => None,
        Some(sha) if sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()) => Some(sha),
        Some(_) => {
            return Err(invalid_at(
                "sha256",
                "lo SHA-256 va scritto con 64 cifre esadecimali",
            ));
        }
        None => None,
    };
    let note = clean_note(params.note)?;
    Ok(Checked {
        vendor,
        version,
        models,
        file_name,
        sha256,
        note,
    })
}

/// Un'altra voce dello stesso produttore con la stessa versione e un
/// modello in comune (422, come `insert_firmware`, ma prima del corpo).
fn shared_version(library: &[FirmwareEntry], checked: &Checked) -> Result<(), ServiceError> {
    for entry in library {
        if entry.vendor != checked.vendor || entry.version != checked.version {
            continue;
        }
        let shared: Vec<&str> = checked
            .models
            .iter()
            .filter(|m| entry.models.contains(m))
            .map(String::as_str)
            .collect();
        if !shared.is_empty() {
            return Err(invalid_at(
                "version",
                format!(
                    "la versione {} c'è già nella libreria per {}",
                    checked.version,
                    shared.join(", ")
                ),
            ));
        }
    }
    Ok(())
}

fn library_full(total: u64, max: u64) -> ServiceError {
    ServiceError::Conflict {
        field: "size",
        message: format!(
            "La libreria dei firmware è piena: {} MiB usati su {} MiB. Cancella i firmware che non servono più",
            mib(total),
            mib(max)
        ),
    }
}

fn too_large(limits: FirmwareLimits) -> ServiceError {
    ServiceError::TooLarge {
        field: "size",
        message: format!(
            "Il file supera il limite di {} MiB per firmware",
            mib(limits.max_file)
        ),
    }
}

fn upload_busy() -> ServiceError {
    ServiceError::Conflict {
        field: "file",
        message: "Un caricamento è già in corso: riprova quando è finito".to_string(),
    }
}

/// Controlli che non leggono il corpo, dopo i parametri e il lucchetto:
/// versione già presente su un modello (422), libreria piena (409), spazio
/// libero (507). Restituisce la libreria e i byte usati.
async fn library_checks(
    state: &AppState,
    checked: &Checked,
    declared_len: Option<u64>,
) -> Result<(Vec<FirmwareEntry>, u64), ServiceError> {
    let shared = &state.provisioning;
    let limits = shared.firmware_limits;
    let library = store::list_firmware(&state.mongo.control())
        .await
        .map_err(internal)?;
    shared_version(&library, checked)?;
    let total: u64 = library.iter().map(|e| e.size).sum();
    if total.saturating_add(declared_len.unwrap_or(0)) > limits.max_library
        || total >= limits.max_library
    {
        return Err(library_full(total, limits.max_library));
    }
    let dir = &shared.firmware_dir;
    firmware_files::ensure_dir(dir).await.map_err(internal)?;
    let free = crate::backup::ops::free_space(dir, shared.free_space_override).map_err(internal)?;
    let need = declared_len
        .unwrap_or(limits.max_file)
        .saturating_add(limits.min_free);
    if free < need {
        return Err(ServiceError::NoSpace {
            message: format!(
                "Spazio libero insufficiente: servono {} MiB liberi dopo il caricamento, ce ne sono {}",
                mib(limits.min_free),
                mib(free)
            ),
        });
    }
    Ok((library, total))
}

/// Controllo preventivo del caricamento, senza corpo (`POST
/// /platform/firmware/check`, revisione finale I4): gli stessi controlli
/// che [`upload`] fa prima di leggere il corpo, con la dimensione `size`
/// al posto di `Content-Length`, e gli stessi esiti (422, 413, 409, 507).
/// Un rifiuto di [`upload`] prima del corpo chiude la connessione mentre
/// il client sta ancora inviando, e il browser vede solo un errore di
/// rete: la pagina chiede prima qui. Non prende il lucchetto: dice solo
/// se adesso è libero.
pub async fn check_upload(
    state: &AppState,
    params: UploadParams,
    size: u64,
) -> Result<(), ServiceError> {
    let limits = state.provisioning.firmware_limits;
    let checked = check_params(params)?;
    if size > limits.max_file {
        return Err(too_large(limits));
    }
    if state.provisioning.upload_lock.try_lock().is_err() {
        return Err(upload_busy());
    }
    library_checks(state, &checked, Some(size)).await?;
    Ok(())
}

/// Carica un firmware (spec §9.1). Prima di leggere il corpo: parametri
/// (422), `Content-Length` oltre il limite (413), un caricamento alla volta
/// (409), versione già presente su un modello (422), libreria piena (409),
/// spazio libero (507); gli stessi di [`check_upload`], che la pagina
/// chiama prima: qui restano la difesa contro una corsa fra i due. Il
/// corpo non letto non si scarica: hyper chiude la connessione. Poi il
/// corpo in streaming nel parziale; alla fine SHA-256 dichiarato (422),
/// stesso file (409), `rename` e documento (se il documento non si scrive,
/// il file si cancella).
pub async fn upload(
    state: &AppState,
    ctx: &PlatformCtx,
    params: UploadParams,
    body: Body,
    declared_len: Option<u64>,
) -> Result<FirmwareEntry, ServiceError> {
    let shared = &state.provisioning;
    let limits = shared.firmware_limits;
    let checked = check_params(params)?;
    let too_large = || too_large(limits);
    if declared_len.is_some_and(|len| len > limits.max_file) {
        return Err(too_large());
    }
    let Ok(_upload) = shared.upload_lock.try_lock() else {
        return Err(upload_busy());
    };
    let control = state.mongo.control();
    let (library, total) = library_checks(state, &checked, declared_len).await?;
    let dir = &shared.firmware_dir;

    let received = firmware_files::receive(shared, body, declared_len)
        .await
        .map_err(|error| match error {
            UploadError::TooLarge => too_large(),
            UploadError::Interrupted => ServiceError::Malformed {
                field: "file",
                message: "Caricamento interrotto: il file non è arrivato per intero".to_string(),
            },
            UploadError::Io(error) => internal(format!("firmware non scritto: {error}")),
        })?;
    if checked
        .sha256
        .as_deref()
        .is_some_and(|sha| sha != received.sha256)
    {
        return Err(invalid_at(
            "sha256",
            "Lo SHA-256 non corrisponde: il file è arrivato diverso da quello dichiarato",
        ));
    }
    if let Some(existing) = library.iter().find(|e| e.sha256 == received.sha256) {
        return Err(ServiceError::Conflict {
            field: "file",
            message: format!(
                "Questo file è già nella libreria (versione {})",
                existing.version
            ),
        });
    }
    let short_id = received.sha256[..SHORT_ID_LEN].to_string();
    if library.iter().any(|e| e.short_id == short_id) {
        return Err(ServiceError::Conflict {
            field: "file",
            message: "un firmware con lo stesso identificativo è già nella libreria".to_string(),
        });
    }
    if total.saturating_add(received.size) > limits.max_library {
        return Err(library_full(total, limits.max_library));
    }

    let entry = FirmwareEntry {
        sha256: received.sha256.clone(),
        short_id,
        vendor: checked.vendor,
        models: checked.models,
        version: checked.version,
        file_name: checked.file_name,
        size: received.size,
        uploaded_at: mongodb::bson::DateTime::now(),
        uploaded_by: ctx.admin.0.clone(),
        note: checked.note,
    };
    firmware_files::commit(dir, received)
        .await
        .map_err(|error| internal(format!("firmware non spostato: {error}")))?;
    if let Err(error) = store::insert_firmware(&control, &entry).await {
        if let Err(io) = firmware_files::remove(dir, &entry.sha256).await {
            tracing::warn!("firmware {} non cancellato: {io}", entry.short_id);
        }
        return Err(from_store(error, "version"));
    }
    let vendor = vendor_name(entry.vendor);
    tracing::info!(
        "firmware {vendor} {} caricato ({} byte, sha256:{})",
        entry.version,
        entry.size,
        entry.short_id
    );
    audit(
        state,
        ctx,
        platform_audit::FIRMWARE_UPLOAD,
        &format!(
            "{vendor} {} {} sha256:{} {} byte",
            entry.version,
            entry.models.join(","),
            entry.short_id,
            entry.size
        ),
    )
    .await;
    Ok(entry)
}

async fn audit(state: &AppState, ctx: &PlatformCtx, action: &str, subject: &str) {
    if let Err(error) = platform_audit::record(
        &state.mongo.control(),
        &ctx.admin.0,
        action,
        subject,
        ctx.ip,
    )
    .await
    {
        tracing::warn!(
            "audit di piattaforma non scritto (firmware, utente {}): {error:?}",
            ctx.admin.0
        );
    }
}

async fn find(state: &AppState, short_id: &str) -> Result<FirmwareEntry, ServiceError> {
    store::find_firmware_by_short_id(&state.mongo.control(), short_id)
        .await
        .map_err(internal)?
        .ok_or(ServiceError::NotFound)
}

/// Cambia modelli e nota. Togliere un modello che un predefinito o un
/// tenant usa con questa versione → `InUse` (409) con i riferimenti.
pub async fn update(
    state: &AppState,
    ctx: &PlatformCtx,
    short_id: &str,
    models: Vec<String>,
    note: Option<String>,
) -> Result<FirmwareEntry, ServiceError> {
    let current = find(state, short_id).await?;
    let models: Vec<String> = models.iter().map(|m| m.trim().to_string()).collect();
    validate_entry_models(current.vendor, &models).map_err(invalid)?;
    let note = clean_note(note)?;
    let removed = FirmwareEntry {
        models: current
            .models
            .iter()
            .filter(|m| !models.contains(m))
            .cloned()
            .collect(),
        ..current.clone()
    };
    if !removed.models.is_empty() {
        let by: Vec<String> = store::firmware_references(&state.mongo, &removed)
            .await
            .map_err(internal)?
            .iter()
            .map(reference_text)
            .collect();
        if !by.is_empty() {
            return Err(ServiceError::InUse { by });
        }
    }
    let updated = store::update_firmware(&state.mongo.control(), short_id, models, note)
        .await
        .map_err(|error| from_store(error, "models"))?
        .ok_or(ServiceError::NotFound)?;
    audit(
        state,
        ctx,
        platform_audit::FIRMWARE_UPDATE,
        &format!("{} {}", vendor_name(updated.vendor), updated.version),
    )
    .await;
    Ok(updated)
}

/// Cancella voce e file; `InUse` (409) con i riferimenti se un predefinito
/// o un tenant usa la versione per uno dei modelli.
pub async fn delete(
    state: &AppState,
    ctx: &PlatformCtx,
    short_id: &str,
) -> Result<(), ServiceError> {
    let entry = find(state, short_id).await?;
    let by: Vec<String> = store::firmware_references(&state.mongo, &entry)
        .await
        .map_err(internal)?
        .iter()
        .map(reference_text)
        .collect();
    if !by.is_empty() {
        return Err(ServiceError::InUse { by });
    }
    let Some(entry) = store::delete_firmware_entry(&state.mongo.control(), short_id)
        .await
        .map_err(internal)?
    else {
        return Err(ServiceError::NotFound);
    };
    if let Err(error) =
        firmware_files::remove(&state.provisioning.firmware_dir, &entry.sha256).await
    {
        // La voce non c'è più: il file resta orfano e il controllo 15 lo dice.
        tracing::warn!(
            "firmware {} non cancellato dal disco: {error}",
            entry.short_id
        );
    }
    audit(
        state,
        ctx,
        platform_audit::FIRMWARE_DELETE,
        &format!("{} {}", vendor_name(entry.vendor), entry.version),
    )
    .await;
    Ok(())
}

/// Versioni predefinite per modello.
pub async fn defaults(state: &AppState) -> Result<FirmwareDefaults, ServiceError> {
    get_defaults(&state.mongo.control()).await.map_err(internal)
}

/// Scrive (o toglie, con `None`) la versione predefinita di un modello.
/// `NotFound` per un modello fuori catalogo; `Invalid` (422) per Fanvil o
/// una versione che la libreria non ha per quel modello.
pub async fn set_default(
    state: &AppState,
    ctx: &PlatformCtx,
    vendor: &str,
    model: &str,
    version: Option<String>,
) -> Result<FirmwareDefaults, ServiceError> {
    let info = parse_vendor(vendor)
        .and_then(|vendor| find_model(vendor, model))
        .ok_or(ServiceError::NotFound)?;
    if info.vendor == Vendor::Fanvil {
        return Err(invalid_at(
            "vendor",
            "Fanvil non riceve il firmware dal provisioning: aggiornamento dalla pagina web del telefono",
        ));
    }
    let version = version
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let control = state.mongo.control();
    let key = template_id(info.vendor, info.model);
    let before = get_defaults(&control).await.map_err(internal)?;
    let library = store::list_firmware(&control).await.map_err(internal)?;
    let after = store::set_default(&control, info, version.as_deref(), &library)
        .await
        .map_err(|error| from_store(error, "version"))?;
    if before.defaults.get(&key) != after.defaults.get(&key) {
        let target = version.as_deref().unwrap_or("nessuno");
        audit(
            state,
            ctx,
            platform_audit::FIRMWARE_DEFAULT,
            &format!("{key} → {target}"),
        )
        .await;
    }
    Ok(after)
}
