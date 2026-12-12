//! Registrazioni delle chiamate: elenco, dettaglio, ascolto e download,
//! cancellazione e conservazione (Fase 2, pezzo 6, Task 7). Vedi
//! `docs/superpowers/specs/2026-11-30-phase2-recordings-design.md`, §5-§7.
//!
//! Il permesso (`CallRecordings`) lo controlla chi chiama. I numeri esterni
//! sono salvati completi nei metadati: li maschera questo servizio con le
//! stesse regole del registro chiamate (`PersonalData: Lettura`). L'ascolto
//! autorizza sempre con `tenant_audio_file` e lo slug del tenant della
//! sessione, mai con il percorso letto dai metadati da solo. Ogni ascolto,
//! download e cancellazione scrive una voce di audit con l'utente e l'id
//! della registrazione, mai un numero.

use super::cdr::shown_number;
use super::page::{Page, PageRequest, invalid_cursor, join_key, split_key};
use super::voicemail::AudioUse;
use super::{ServiceError, audit, regenerate_and_reload};
use crate::recordings::{recordings_root, tenant_audio_file};
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::DateTime;
use serde::Serialize;
use yggdrasil_telephony::cdr::number::normalize;
use yggdrasil_telephony::recording::{
    self, RecordingMeta, RecordingOrigin, RecordingQuery, check_retention_days,
};
use yggdrasil_telephony::settings::{self, TenantSettings};

/// Una registrazione come la vede chi ha il permesso: senza percorso del
/// file, con i numeri esterni completi o censurati.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecordingView {
    pub id: String,
    /// Chiamata del registro a cui appartiene.
    pub linkedid: String,
    pub origin: RecordingOrigin,
    pub started_ms: i64,
    pub ended_ms: i64,
    pub duration_s: u32,
    pub size_bytes: u64,
    pub caller: String,
    pub called: String,
    /// Interni coinvolti.
    pub extensions: Vec<String>,
    /// Il file non c'è più sul disco: resta nell'elenco finché scade.
    pub missing: bool,
}

/// Una pagina dell'elenco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecordingsPage {
    pub recordings: Vec<RecordingView>,
    pub has_more: bool,
    /// Spazio occupato da tutte le registrazioni del tenant (somma delle
    /// dimensioni nei metadati), non solo da questa pagina.
    pub used_bytes: u64,
}

/// Numero di una parte: un interno della chiamata com'è, un numero esterno
/// completo o censurato come nel registro.
fn shown_party(
    number: &str,
    extensions: &[String],
    settings: &TenantSettings,
    visible: bool,
) -> String {
    if extensions.iter().any(|extension| extension == number) {
        return number.to_string();
    }
    shown_number(&normalize(number, &settings.default_country), visible)
}

fn view(meta: RecordingMeta, settings: &TenantSettings, visible: bool) -> RecordingView {
    RecordingView {
        caller: shown_party(&meta.caller, &meta.extensions, settings, visible),
        called: shown_party(&meta.called, &meta.extensions, settings, visible),
        id: meta.id,
        linkedid: meta.linkedid,
        origin: meta.origin,
        started_ms: meta.started_at.timestamp_millis(),
        ended_ms: meta.ended_at.timestamp_millis(),
        duration_s: meta.duration_s,
        size_bytes: meta.size_bytes,
        extensions: meta.extensions,
        missing: meta.missing,
    }
}

async fn tenant_settings(tenant: &TenantContext) -> Result<TenantSettings, ServiceError> {
    settings::get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)
}

/// Pagina `page` (da 0) delle registrazioni, dalla più recente.
/// `numbers_visible`: l'utente ha `PersonalData: Lettura`; senza, il filtro
/// per numero guarda solo gli interni e i numeri esterni sono censurati. Il
/// Paese predefinito è quello del tenant.
pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
    mut query: RecordingQuery,
    page: u32,
    numbers_visible: bool,
) -> Result<RecordingsPage, ServiceError> {
    let settings = tenant_settings(tenant).await?;
    query.default_country = settings.default_country.clone();
    query.numbers_allowed = numbers_visible;
    let (rows, has_more) = recording::recordings_page(&tenant.db, &query, page)
        .await
        .map_err(ServiceError::internal)?;
    let used_bytes = recording::total_size_bytes(&tenant.db)
        .await
        .map_err(ServiceError::internal)?;
    Ok(RecordingsPage {
        recordings: rows
            .into_iter()
            .map(|meta| view(meta, &settings, numbers_visible))
            .collect(),
        has_more,
        used_bytes,
    })
}

/// Chiave del cursore delle registrazioni: `started_at` in millisecondi e
/// `_id`.
fn recording_key(meta: &RecordingMeta) -> String {
    join_key(&meta.started_at.timestamp_millis().to_string(), &meta.id)
}

/// La chiave di [`recording_key`]; un cursore illeggibile è `Invalid` su
/// `cursor`.
fn parse_recording_key(key: &str) -> Result<(i64, String), ServiceError> {
    let (millis, id) = split_key(key).ok_or_else(invalid_cursor)?;
    let millis: i64 = millis.parse().map_err(|_| invalid_cursor())?;
    Ok((millis, id.to_string()))
}

/// Pagina a cursore delle registrazioni (API v1, Fase 4, pezzo 7b, spec
/// §14), dalla più recente come [`list`] (a pari inizio per id), con la
/// ricerca a cursore del dominio: nessuna pagina in memoria. Filtri,
/// censura e Paese come [`list`].
pub async fn search(
    _state: &AppState,
    tenant: &TenantContext,
    mut query: RecordingQuery,
    page: PageRequest,
    numbers_visible: bool,
) -> Result<Page<RecordingView>, ServiceError> {
    let after = page.after.as_deref().map(parse_recording_key).transpose()?;
    let settings = tenant_settings(tenant).await?;
    query.default_country = settings.default_country.clone();
    query.numbers_allowed = numbers_visible;
    let (rows, more) = recording::search_after(&tenant.db, &query, after, page.limit)
        .await
        .map_err(ServiceError::internal)?;
    let next_after = if more {
        rows.last().map(recording_key)
    } else {
        None
    };
    Ok(Page {
        items: rows
            .into_iter()
            .map(|meta| view(meta, &settings, numbers_visible))
            .collect(),
        next_after,
    })
}

/// Spazio occupato da tutte le registrazioni del tenant (somma delle
/// dimensioni nei metadati).
pub async fn used_bytes(_state: &AppState, tenant: &TenantContext) -> Result<u64, ServiceError> {
    recording::total_size_bytes(&tenant.db)
        .await
        .map_err(ServiceError::internal)
}

async fn find(tenant: &TenantContext, id: &str) -> Result<RecordingMeta, ServiceError> {
    recording::get_recording(&tenant.db, id)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

/// Una registrazione; `NotFound` se non è di questo tenant.
pub async fn get(
    _state: &AppState,
    tenant: &TenantContext,
    id: &str,
    numbers_visible: bool,
) -> Result<RecordingView, ServiceError> {
    let settings = tenant_settings(tenant).await?;
    Ok(view(find(tenant, id).await?, &settings, numbers_visible))
}

/// File audio aperto, pronto da servire a pezzi.
#[derive(Debug)]
pub struct RecordingAudio {
    pub file: tokio::fs::File,
    pub len: u64,
    /// Nome per il download: la data (UTC) e l'id, mai un numero.
    pub filename: String,
}

fn download_name(meta: &RecordingMeta) -> String {
    let date = jiff::Timestamp::from_millisecond(meta.started_at.timestamp_millis())
        .map(|at| {
            at.to_zoned(jiff::tz::TimeZone::UTC)
                .strftime("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_default();
    format!("registrazione-{date}-{}.wav", meta.id)
}

/// Il file della registrazione `id`, aperto dopo la voce di audit (utente
/// `user`, id; mai un numero). Il percorso si autorizza con lo slug del
/// tenant della sessione. Un file sparito dal disco segna la registrazione
/// «mancante» e dà `FileMissing` (404 con un messaggio), mai un errore
/// interno.
pub async fn audio(
    state: &AppState,
    tenant: &TenantContext,
    id: &str,
    user: &str,
    usage: AudioUse,
) -> Result<RecordingAudio, ServiceError> {
    let meta = find(tenant, id).await?;
    let root = recordings_root(&state.asterisk_data_dir);
    let path =
        tenant_audio_file(&root, tenant.slug.as_str(), &meta.file).ok_or(ServiceError::NotFound)?;
    let missing = || ServiceError::FileMissing {
        message: "il file della registrazione non c'è più sul disco".to_string(),
    };
    let file = match tokio::fs::File::open(&path).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            recording::mark_missing(&tenant.db, id)
                .await
                .map_err(ServiceError::internal)?;
            return Err(missing());
        }
        Err(error) => return Err(ServiceError::internal(error)),
    };
    let metadata = file.metadata().await.map_err(ServiceError::internal)?;
    if !metadata.is_file() {
        recording::mark_missing(&tenant.db, id)
            .await
            .map_err(ServiceError::internal)?;
        return Err(missing());
    }
    let action = match usage {
        AudioUse::Listen => audit::RECORDING_LISTEN,
        AudioUse::Download => audit::RECORDING_DOWNLOAD,
    };
    audit::record(&tenant.db, user, action, id).await?;
    Ok(RecordingAudio {
        file,
        len: metadata.len(),
        filename: download_name(&meta),
    })
}

/// Cancella file e metadati. Il passo `recording` del registro chiamate
/// resta: la cancellazione non tocca il registro. La voce di audit (chi e
/// quando) si scrive prima, e se non riesce nulla si cancella.
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    id: &str,
    user: &str,
) -> Result<(), ServiceError> {
    let meta = find(tenant, id).await?;
    audit::record(&tenant.db, user, audit::RECORDING_DELETE, id).await?;
    let root = recordings_root(&state.asterisk_data_dir);
    // Un percorso che esce dalla cartella del tenant non si tocca: si
    // cancellano solo i metadati.
    if let Some(path) = tenant_audio_file(&root, tenant.slug.as_str(), &meta.file) {
        match tokio::fs::remove_file(&path).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(ServiceError::internal(error)),
        }
    }
    if !recording::delete_recording(&tenant.db, id)
        .await
        .map_err(ServiceError::internal)?
    {
        return Err(ServiceError::NotFound);
    }
    Ok(())
}

/// Impostazioni delle registrazioni del tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecordingSettings {
    pub retention_days: u16,
    /// Audio dell'avviso dalla libreria; assente: un bip.
    pub announce_sound: Option<String>,
}

impl From<&TenantSettings> for RecordingSettings {
    fn from(settings: &TenantSettings) -> Self {
        Self {
            retention_days: settings.recording_retention_days,
            announce_sound: settings.recording_announce_sound.clone(),
        }
    }
}

pub async fn settings_get(
    _state: &AppState,
    tenant: &TenantContext,
) -> Result<RecordingSettings, ServiceError> {
    Ok(RecordingSettings::from(&tenant_settings(tenant).await?))
}

/// Nome dell'audio senza spazi ai lati; vuoto: nessun audio.
fn clean_sound(sound: &str) -> Option<String> {
    let sound = sound.trim();
    (!sound.is_empty()).then(|| sound.to_string())
}

fn checked_days(days: u32) -> Result<u16, ServiceError> {
    let days = u16::try_from(days).unwrap_or(u16::MAX);
    check_retention_days(days)
        .map_err(|error| ServiceError::from_validation(error, "retention_days", false))?;
    Ok(days)
}

/// Quante registrazioni verranno cancellate dal prossimo giro del lavoro se
/// la conservazione diventasse `days` (1-3650). Non salva nulla.
pub async fn retention_preview(
    _state: &AppState,
    tenant: &TenantContext,
    days: u32,
) -> Result<u64, ServiceError> {
    let days = checked_days(days)?;
    recording::count_expired(&tenant.db, DateTime::now(), days)
        .await
        .map_err(ServiceError::internal)
}

/// Salva la conservazione (1-3650 giorni); le altre impostazioni restano.
pub async fn set_retention(
    state: &AppState,
    tenant: &TenantContext,
    days: u32,
) -> Result<RecordingSettings, ServiceError> {
    update_settings(state, tenant, days, None).await
}

/// Salva la conservazione e, se `announce_sound` c'è, l'audio dell'avviso
/// (vuoto: il bip). Un cambio dell'audio rigenera la configurazione.
pub async fn update_settings(
    state: &AppState,
    tenant: &TenantContext,
    days: u32,
    announce_sound: Option<String>,
) -> Result<RecordingSettings, ServiceError> {
    let days = checked_days(days)?;
    let current = tenant_settings(tenant).await?;
    let announce = match announce_sound {
        Some(sound) => clean_sound(&sound),
        None => current.recording_announce_sound.clone(),
    };
    let changed_sound = announce != current.recording_announce_sound;
    let next = TenantSettings {
        recording_retention_days: days,
        recording_announce_sound: announce,
        ..current
    };
    settings::update_settings(&tenant.db, &next)
        .await
        .map_err(|error| ServiceError::from_validation(error, "retention_days", false))?;
    if changed_sound {
        regenerate_and_reload(state).await?;
    }
    Ok(RecordingSettings::from(&next))
}

/// Modifica parziale delle impostazioni delle registrazioni (API v1, spec
/// §14): un campo assente resta; `announce_sound: Some(None)` (o un nome
/// vuoto) torna al bip.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordingsSettingsPatch {
    pub retention_days: Option<u32>,
    pub announce_sound: Option<Option<String>>,
}

impl RecordingsSettingsPatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        self.retention_days.is_none() && self.announce_sound.is_none()
    }

    /// Nomi dei campi presenti, per l'audit.
    pub fn changed_fields(&self) -> Vec<&'static str> {
        let mut fields = Vec::new();
        if self.retention_days.is_some() {
            fields.push("retention_days");
        }
        if self.announce_sound.is_some() {
            fields.push("announce_sound");
        }
        fields
    }
}

/// Applica [`RecordingsSettingsPatch`]: valida prima di scrivere, salva una
/// volta e rigenera solo se cambia l'audio dell'avviso, come
/// [`update_settings`].
pub async fn patch_settings(
    state: &AppState,
    tenant: &TenantContext,
    patch: RecordingsSettingsPatch,
) -> Result<RecordingSettings, ServiceError> {
    let current = tenant_settings(tenant).await?;
    let days = match patch.retention_days {
        Some(days) => checked_days(days)?,
        None => current.recording_retention_days,
    };
    let announce = match patch.announce_sound {
        Some(sound) => sound.as_deref().and_then(clean_sound),
        None => current.recording_announce_sound.clone(),
    };
    let changed_sound = announce != current.recording_announce_sound;
    let next = TenantSettings {
        recording_retention_days: days,
        recording_announce_sound: announce,
        ..current
    };
    settings::update_settings(&tenant.db, &next)
        .await
        .map_err(|error| ServiceError::from_validation(error, "retention_days", false))?;
    if changed_sound {
        regenerate_and_reload(state).await?;
    }
    Ok(RecordingSettings::from(&next))
}
