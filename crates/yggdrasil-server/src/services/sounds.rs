//! Libreria di audio del tenant: elenco, caricamento con conversione, voci
//! da registrare dal telefono, modifica, cancellazione e lettura del WAV.
//!
//! La conversione costa fino a 150-250 MB per file: gira in `spawn_blocking`
//! dietro [`CONVERSIONS`]. Il percorso dei file nasce solo dallo slug
//! validato del tenant e da un nome validato.

use super::{ServiceError, non_empty, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use serde::Serialize;
use std::path::Path;
use tokio::sync::Semaphore;
use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::sound::{
    self as domain, Sound, SoundOrigin, remove_sound_files, set_sound_content, sound_dir,
    store_sound_files,
};
use yggdrasil_telephony::sound_convert::{MAX_SOUND_BYTES, convert};
use yggdrasil_telephony::validation::{validate_identifier, validate_name};

/// Conversioni contemporanee in tutto il servizio.
static CONVERSIONS: Semaphore = Semaphore::const_new(2);

/// Audio come appare in elenco e in dettaglio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SoundInfo {
    pub name: String,
    pub description: Option<String>,
    pub duration_ms: u32,
    pub origin: SoundOrigin,
    pub phone_code: Option<String>,
    /// Millisecondi Unix dell'ultima modifica.
    pub updated_at_ms: i64,
    /// Chi lo usa (ne blocca la cancellazione).
    pub used_by: Vec<String>,
}

fn info(sound: Sound, used_by: Vec<String>) -> SoundInfo {
    SoundInfo {
        name: sound.name,
        description: sound.description,
        duration_ms: sound.duration_ms,
        origin: sound.origin,
        phone_code: sound.phone_code,
        updated_at_ms: sound.updated_at.timestamp_millis(),
        used_by,
    }
}

/// Voce nuova, senza file: si registra dal telefono o si carica dopo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSound {
    pub name: String,
    pub description: Option<String>,
    pub phone_code: Option<String>,
}

/// Modifica di descrizione e codice telefono (vuoti o assenti: tolti).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundChanges {
    pub description: Option<String>,
    pub phone_code: Option<String>,
}

fn write_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::AlreadyExists => ServiceError::Duplicate { field: "name" },
        // Il codice telefono è già di un altro audio.
        TelephonyError::Conflict(_) => ServiceError::Duplicate {
            field: "phone_code",
        },
        error => ServiceError::from_validation(error, "phone_code", false),
    }
}

pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<Vec<SoundInfo>, ServiceError> {
    let sounds = domain::list_sounds(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    let mut result = Vec::with_capacity(sounds.len());
    for sound in sounds {
        let used_by = domain::sounds_using(&tenant.db, &sound.name)
            .await
            .map_err(ServiceError::internal)?;
        result.push(info(sound, used_by));
    }
    Ok(result)
}

pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<SoundInfo, ServiceError> {
    let sound = domain::find_sound(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let used_by = domain::sounds_using(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?;
    Ok(info(sound, used_by))
}

/// Crea la voce senza file (`origin: Pending`).
pub async fn create_pending(
    state: &AppState,
    tenant: &TenantContext,
    input: NewSound,
) -> Result<SoundInfo, ServiceError> {
    validate_name(&input.name)
        .map_err(|error| ServiceError::from_validation(error, "name", false))?;
    let description = non_empty(input.description);
    let phone_code = non_empty(input.phone_code);
    let sound = domain::create_sound(
        &tenant.db,
        &input.name,
        description.as_deref(),
        SoundOrigin::Pending,
        0,
        phone_code.as_deref(),
    )
    .await
    .map_err(write_error)?;
    regenerate_and_reload(state).await?;
    Ok(info(sound, Vec::new()))
}

/// Converte `bytes` e scrive i due file nella cartella del tenant; un file
/// non valido lascia intatti quelli di prima. Restituisce la durata.
pub(crate) async fn convert_and_store(
    data_dir: &Path,
    slug: &TenantSlug,
    name: &str,
    bytes: Vec<u8>,
) -> Result<u32, ServiceError> {
    let _slot = CONVERSIONS
        .acquire()
        .await
        .map_err(ServiceError::internal)?;
    let dir = sound_dir(data_dir, slug.as_str());
    let name = name.to_string();
    tokio::task::spawn_blocking(move || {
        let converted = convert(&bytes).map_err(|error| match error {
            TelephonyError::InvalidValue(message) => ServiceError::Invalid {
                field: "file",
                message,
            },
            error => ServiceError::internal(error),
        })?;
        drop(bytes);
        store_sound_files(&dir, &name, &converted).map_err(ServiceError::internal)?;
        Ok(converted.duration_ms)
    })
    .await
    .map_err(ServiceError::internal)?
}

/// Carica il contenuto di un audio (WAV o MP3): lo crea se non esiste,
/// altrimenti ne sostituisce i file senza cambiare nome, descrizione e
/// codice.
pub async fn upload(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    bytes: Vec<u8>,
) -> Result<SoundInfo, ServiceError> {
    if bytes.len() > MAX_SOUND_BYTES {
        return Err(too_large());
    }
    let known = domain::find_sound(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .is_some();
    if !known {
        validate_name(name).map_err(|error| ServiceError::from_validation(error, "name", false))?;
    }
    validate_identifier(name)
        .map_err(|error| ServiceError::from_validation(error, "name", false))?;
    let duration = convert_and_store(&state.asterisk_data_dir, &tenant.slug, name, bytes).await?;
    if known {
        set_sound_content(&tenant.db, name, duration, SoundOrigin::Uploaded)
            .await
            .map_err(ServiceError::internal)?;
    } else {
        domain::create_sound(
            &tenant.db,
            name,
            None,
            SoundOrigin::Uploaded,
            duration,
            None,
        )
        .await
        .map_err(write_error)?;
    }
    regenerate_and_reload(state).await?;
    get(state, tenant, name).await
}

/// File oltre il limite di dimensione.
pub(crate) fn too_large() -> ServiceError {
    ServiceError::TooLarge {
        field: "file",
        message: format!(
            "file troppo grande: al massimo {} MB",
            MAX_SOUND_BYTES / (1024 * 1024)
        ),
    }
}

pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
    changes: SoundChanges,
) -> Result<(), ServiceError> {
    let description = non_empty(changes.description);
    let phone_code = non_empty(changes.phone_code);
    let updated = domain::update_sound(
        &tenant.db,
        name,
        description.as_deref(),
        phone_code.as_deref(),
    )
    .await
    .map_err(write_error)?;
    if !updated {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await
}

/// `InUse` con chi usa l'audio. Cancellata la voce, toglie i file.
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<(), ServiceError> {
    let deleted = domain::delete_sound(&tenant.db, name)
        .await
        .map_err(|error| match error {
            TelephonyError::InUse(by) => ServiceError::InUse { by },
            error => ServiceError::internal(error),
        })?;
    if !deleted {
        return Err(ServiceError::NotFound);
    }
    regenerate_and_reload(state).await?;
    let dir = sound_dir(&state.asterisk_data_dir, tenant.slug.as_str());
    let owned = name.to_string();
    let removed = tokio::task::spawn_blocking(move || remove_sound_files(&dir, &owned)).await;
    if !matches!(removed, Ok(Ok(()))) {
        tracing::warn!("file dell'audio {name} non tolti");
    }
    Ok(())
}

/// Il WAV convertito dell'audio del tenant. Una voce da registrare, o senza
/// file su disco, è `NotFound`.
pub async fn file(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<Vec<u8>, ServiceError> {
    validate_identifier(name).map_err(|_| ServiceError::NotFound)?;
    let sound = domain::find_sound(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    if sound.origin == SoundOrigin::Pending {
        return Err(ServiceError::NotFound);
    }
    let path =
        sound_dir(&state.asterisk_data_dir, tenant.slug.as_str()).join(format!("{name}.wav"));
    match tokio::fs::read(&path).await {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(ServiceError::NotFound),
        Err(error) => Err(ServiceError::internal(error)),
    }
}
