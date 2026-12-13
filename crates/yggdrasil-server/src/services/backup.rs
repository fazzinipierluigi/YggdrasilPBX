//! Backup di piattaforma: stato, impostazioni, esecuzione, download,
//! cancellazione, ripristino di un tenant e chiave di recupero. Lo usano la
//! v1 (`/api/v1/platform/backup…`), il pannello e la TUI.
//!
//! Il chiamante ha già verificato l'accesso di piattaforma e passa chi è
//! (`PlatformCtx`). Ogni operazione che cambia qualcosa o fa uscire dati
//! scrive l'audit di piattaforma (`backup.*`). Il contesto dei backup
//! (chiavi, percorsi di Asterisk) si costruisce qui al primo uso
//! ([`BackupShared::ctx`]). La chiave di recupero esce solo da
//! [`reveal_key`], che usa il pannello: mai dalla v1 né dalla TUI.

use std::path::Path;
use std::sync::Arc;

use age::secrecy::SecretString;
use serde::Serialize;

use super::ServiceError;
use super::platform_audit;
pub use super::security::PlatformCtx;
use crate::backup::archive::is_valid_name;
use crate::backup::manifest::BackupKind;
use crate::backup::ops::{
    self, BackupCtx, BackupError, BackupLock, LockError, RestoreError, delete_backup, list_backups,
    reserve_backup,
};
use crate::backup::schedule::{dir_has_backups, last_scheduled_success, next_due};
use crate::backup::settings::{self, BackupSettings, Outcome, SettingsStoreError};
use crate::tenant::AppState;

/// Soggetto dell'audit per le impostazioni.
const SUBJECT_SETTINGS: &str = "impostazioni";
/// Soggetto dell'audit per la conferma della chiave salvata.
const SUBJECT_KEY_SAVED: &str = "chiave_salvata";
/// Soggetto dell'audit per la lettura della chiave.
const SUBJECT_KEY: &str = "chiave di recupero";

/// Stato dei backup per pannello, TUI e v1 (`GET /api/v1/platform/backup`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackupStatus {
    pub impostazioni: BackupSettings,
    /// Un amministratore ha confermato di aver salvato la chiave di recupero.
    pub chiave_salvata: bool,
    pub ultimo_esito: Option<Outcome>,
    /// Prossimo backup pianificato; `None` se non pianificati.
    pub prossimo: Option<jiff::Timestamp>,
    /// I file della cartella, dal più recente.
    pub file: Vec<BackupFile>,
    /// Backup interni disattivati: pianificati spenti e nessun backup nella
    /// cartella.
    pub disabled: bool,
}

/// Un backup della cartella.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackupFile {
    pub nome: String,
    /// Dal riepilogo o dal manifesto; `None` se il file è illeggibile.
    pub tipo: Option<BackupKind>,
    pub creato: Option<jiff::Timestamp>,
    pub dimensione: u64,
    pub versione: Option<String>,
    pub tenants: Vec<String>,
    pub segreterie: Option<bool>,
    /// Falso se il riepilogo manca e il file non si decifra.
    pub leggibile: bool,
}

/// Esito di un ripristino di un tenant riuscito.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RestoreDone {
    pub tenant: String,
    /// Backup ripristinato.
    pub nome: String,
    /// Backup «prima del ripristino» fatto all'inizio.
    pub backup_di_sicurezza: String,
    /// Avvisi del ripristino riuscito (per esempio il SIP cifrato spento
    /// sulla piattaforma mentre il tenant lo usa).
    pub avvisi: Vec<String>,
}

/// Backup da scaricare: file aperto e dimensione. L'audit è già scritto.
#[derive(Debug)]
pub struct BackupDownload {
    pub nome: String,
    pub file: tokio::fs::File,
    pub dimensione: u64,
}

/// Il contesto dei backup, o un errore con il motivo (senza segreti).
async fn backup_ctx(state: &AppState) -> Result<Arc<BackupCtx>, ServiceError> {
    state.backup.ctx(&state.mongo).await.map_err(|error| {
        tracing::error!("backup non disponibili: {error}");
        ServiceError::Failed {
            message: format!("backup non disponibili: {error}"),
        }
    })
}

/// Nome del file controllato prima di toccare il disco: 400 se non valido.
fn check_name(name: &str) -> Result<(), ServiceError> {
    if is_valid_name(name) {
        Ok(())
    } else {
        Err(ServiceError::Malformed {
            field: "nome",
            message: BackupError::InvalidName.to_string(),
        })
    }
}

fn busy() -> ServiceError {
    ServiceError::Busy {
        message: BackupError::Busy.to_string(),
    }
}

fn from_backup_error(error: BackupError) -> ServiceError {
    match error {
        BackupError::Busy => busy(),
        BackupError::NotFound => ServiceError::NotFound,
        BackupError::InvalidName => ServiceError::Malformed {
            field: "nome",
            message: error.to_string(),
        },
        other => {
            tracing::error!("operazione sui backup non riuscita: {other}");
            ServiceError::Failed {
                message: other.to_string(),
            }
        }
    }
}

fn from_restore_error(error: RestoreError) -> ServiceError {
    let message = error.to_string();
    match error {
        RestoreError::Busy => busy(),
        RestoreError::NotFound => ServiceError::NotFound,
        RestoreError::InvalidName => ServiceError::Malformed {
            field: "nome",
            message,
        },
        RestoreError::InvalidSlug | RestoreError::TenantNotInBackup => ServiceError::Invalid {
            field: "tenant",
            message,
        },
        RestoreError::UnknownMigrations(_) => ServiceError::Invalid {
            field: "migrazioni",
            message,
        },
        RestoreError::Archive(_) => ServiceError::Invalid {
            field: "nome",
            message,
        },
        RestoreError::NoSpace { .. }
        | RestoreError::SafetyBackup(_)
        | RestoreError::Failed(_)
        | RestoreError::RolledBack { .. }
        | RestoreError::StuckSuspended { .. } => {
            tracing::error!("ripristino non riuscito: {message}");
            ServiceError::Failed { message }
        }
    }
}

fn from_settings_error(error: SettingsStoreError) -> ServiceError {
    match error {
        SettingsStoreError::Invalid(error) => ServiceError::Invalid {
            field: error.field(),
            message: error.to_string(),
        },
        other => ServiceError::internal(other),
    }
}

async fn audit(
    state: &AppState,
    ctx: &PlatformCtx,
    action: &str,
    subject: &str,
) -> Result<(), ServiceError> {
    platform_audit::record(
        &state.mongo.control(),
        &ctx.admin.0,
        action,
        subject,
        ctx.ip,
    )
    .await
}

fn file_view(dir: &Path, listing: ops::Listing) -> BackupFile {
    let on_disk = || {
        std::fs::metadata(dir.join(&listing.name))
            .map(|meta| meta.len())
            .unwrap_or(0)
    };
    match listing.summary {
        Some(summary) => BackupFile {
            nome: listing.name,
            tipo: Some(summary.tipo),
            creato: Some(summary.creato),
            dimensione: summary.dimensione,
            versione: Some(summary.versione),
            tenants: summary.tenants,
            segreterie: Some(summary.segreterie),
            leggibile: listing.leggibile,
        },
        None => BackupFile {
            dimensione: on_disk(),
            nome: listing.name,
            tipo: None,
            creato: None,
            versione: None,
            tenants: Vec::new(),
            segreterie: None,
            leggibile: listing.leggibile,
        },
    }
}

/// Impostazioni, ultimo esito, prossimo backup pianificato ed elenco dei
/// file.
pub async fn status(state: &AppState) -> Result<BackupStatus, ServiceError> {
    let (impostazioni, stored) = settings::load(&state.mongo.control())
        .await
        .map_err(ServiceError::internal)?;
    // Disattivati: lo stato si calcola senza costruire il contesto, quindi
    // senza creare cartella né chiave.
    if !impostazioni.pianificato && !dir_has_backups(state.backup.dir()) {
        return Ok(BackupStatus {
            impostazioni,
            chiave_salvata: stored.chiave_salvata,
            ultimo_esito: stored.ultimo_esito,
            prossimo: None,
            file: Vec::new(),
            disabled: true,
        });
    }
    let ctx = backup_ctx(state).await?;
    let prossimo = impostazioni
        .time()
        .filter(|_| impostazioni.pianificato)
        .map(|ora| {
            let last = last_scheduled_success(&ctx.dir, stored.ultimo_esito.as_ref());
            next_due(&jiff::Zoned::now(), ora, last).timestamp()
        });
    // `list_backups` decifra (in `block_in_place`) solo i file senza
    // riepilogo.
    let file = list_backups(&ctx.dir, &ctx.keys)
        .into_iter()
        .map(|listing| file_view(&ctx.dir, listing))
        .collect();
    Ok(BackupStatus {
        impostazioni,
        chiave_salvata: stored.chiave_salvata,
        ultimo_esito: stored.ultimo_esito,
        prossimo,
        file,
        disabled: false,
    })
}

/// Le impostazioni salvate (i predefiniti se mancano), senza costruire il
/// contesto dei backup: si leggono anche con i backup non disponibili.
pub async fn settings(state: &AppState) -> Result<BackupSettings, ServiceError> {
    settings::load(&state.mongo.control())
        .await
        .map(|(impostazioni, _)| impostazioni)
        .map_err(ServiceError::internal)
}

/// Modifica parziale delle impostazioni: un campo `None` resta com'è.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupSettingsPatch {
    pub pianificato: Option<bool>,
    pub ora: Option<String>,
    pub conserva: Option<u32>,
    pub includi_segreterie: Option<bool>,
}

/// Unisce i campi presenti di `patch` alle impostazioni salvate e le salva
/// con [`save_settings`] (validazione, una voce d'audit `backup.settings`).
/// Restituisce le impostazioni salvate.
pub async fn patch_settings(
    state: &AppState,
    ctx: &PlatformCtx,
    patch: BackupSettingsPatch,
) -> Result<BackupSettings, ServiceError> {
    let current = settings(state).await?;
    let merged = BackupSettings {
        pianificato: patch.pianificato.unwrap_or(current.pianificato),
        ora: patch.ora.unwrap_or(current.ora),
        conserva: patch.conserva.unwrap_or(current.conserva),
        includi_segreterie: patch
            .includi_segreterie
            .unwrap_or(current.includi_segreterie),
    };
    save_settings(state, ctx, merged.clone()).await?;
    Ok(merged)
}

/// Salva le impostazioni dopo la validazione (422 con il campo) e scrive
/// l'audit `backup.settings`. Il pianificatore le rilegge al prossimo giro.
pub async fn save_settings(
    state: &AppState,
    ctx: &PlatformCtx,
    impostazioni: BackupSettings,
) -> Result<(), ServiceError> {
    impostazioni
        .validate()
        .map_err(|error| ServiceError::Invalid {
            field: error.field(),
            message: error.to_string(),
        })?;
    settings::save_settings(&state.mongo.control(), &impostazioni)
        .await
        .map_err(from_settings_error)?;
    audit(
        state,
        ctx,
        platform_audit::BACKUP_SETTINGS,
        SUBJECT_SETTINGS,
    )
    .await
}

/// Avvia un backup manuale in un task e restituisce il nome del file. Il
/// lucchetto si prende prima di rispondere: se un backup o un ripristino è
/// già in corso, 409. L'audit `backup.run` si scrive all'avvio; l'esito
/// finisce in `ultimo_esito` come per ogni backup.
pub async fn run_now(state: &AppState, ctx: &PlatformCtx) -> Result<String, ServiceError> {
    let backup = backup_ctx(state).await?;
    let reserved = reserve_backup(&backup, BackupKind::Manual)
        .await
        .map_err(from_backup_error)?;
    let name = reserved.name().to_string();
    // Se l'audit non si scrive il backup non parte (il lucchetto si
    // rilascia con `reserved`).
    audit(state, ctx, platform_audit::BACKUP_RUN, &name).await?;
    tokio::spawn(async move {
        // L'esito va nel log e in `ultimo_esito` (`run_backup_locked`).
        let _ = reserved.run(&backup).await;
    });
    Ok(name)
}

/// Apre un backup da scaricare e scrive l'audit `backup.download`. Nome non
/// valido: 400 senza toccare il disco; file assente: 404.
pub async fn download(
    state: &AppState,
    ctx: &PlatformCtx,
    name: &str,
) -> Result<BackupDownload, ServiceError> {
    check_name(name)?;
    let backup = backup_ctx(state).await?;
    let file = match tokio::fs::File::open(backup.dir.join(name)).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ServiceError::NotFound);
        }
        Err(error) => return Err(ServiceError::internal(error)),
    };
    let meta = file.metadata().await.map_err(ServiceError::internal)?;
    if !meta.is_file() {
        return Err(ServiceError::NotFound);
    }
    audit(state, ctx, platform_audit::BACKUP_DOWNLOAD, name).await?;
    Ok(BackupDownload {
        nome: name.to_string(),
        file,
        dimensione: meta.len(),
    })
}

/// Cancella un backup e il suo riepilogo, sotto il lucchetto (un ripristino
/// in corso legge il file), e scrive l'audit `backup.delete`.
pub async fn delete(state: &AppState, ctx: &PlatformCtx, name: &str) -> Result<(), ServiceError> {
    check_name(name)?;
    let backup = backup_ctx(state).await?;
    let lock = BackupLock::try_acquire(&backup.dir).map_err(|error| match error {
        LockError::Busy => busy(),
        LockError::Io(error) => ServiceError::internal(error),
    })?;
    let deleted = delete_backup(&backup.dir, name);
    drop(lock);
    deleted.map_err(from_backup_error)?;
    audit(state, ctx, platform_audit::BACKUP_DELETE, name).await
}

/// Ripristino a caldo di un tenant (§7.2 della spec) e audit
/// `backup.restore.tenant`. Gira in un task, audit compreso: se la richiesta
/// si chiude a metà il ripristino arriva comunque alla fine (o torna
/// indietro) e l'audit si scrive lo stesso.
///
/// L'audit registra ogni esito che arriva al ripristino vero e proprio
/// (dopo le verifiche di nome, tenant, migrazioni e il backup di
/// sicurezza): soggetto `<slug> da <nome>` se riuscito, con `: <esito>` in
/// fondo se no (vedi [`restore_outcome`]). Se l'audit non si scrive resta
/// un `warn` nel log e il chiamante riceve l'esito vero del ripristino.
pub async fn restore_tenant(
    state: &AppState,
    ctx: &PlatformCtx,
    name: &str,
    slug: &str,
) -> Result<RestoreDone, ServiceError> {
    check_name(name)?;
    let backup = backup_ctx(state).await?;
    let task_state = state.clone();
    let task_ctx = ctx.clone();
    let (task_name, task_slug) = (name.to_string(), slug.to_string());
    let report = tokio::spawn(async move {
        let result = ops::restore_tenant(&backup, &task_state, &task_name, &task_slug).await;
        if let Some(outcome) = restore_outcome(&result) {
            let subject = match outcome {
                "" => format!("{task_slug} da {task_name}"),
                outcome => format!("{task_slug} da {task_name}: {outcome}"),
            };
            if let Err(error) = audit(
                &task_state,
                &task_ctx,
                platform_audit::BACKUP_RESTORE_TENANT,
                &subject,
            )
            .await
            {
                tracing::warn!("audit del ripristino del tenant non scritto: {error:?}");
            }
        }
        result
    })
    .await
    .map_err(ServiceError::internal)?
    .map_err(from_restore_error)?;
    Ok(RestoreDone {
        tenant: slug.to_string(),
        nome: name.to_string(),
        backup_di_sicurezza: report.safety_backup,
        avvisi: report.warnings,
    })
}

/// Esito del ripristino per l'audit: `Some("")` se riuscito, `Some(esito)`
/// se è fallito dopo il backup di sicurezza (dati toccati o tenant
/// sospeso), `None` se si è fermato prima (nome, tenant, migrazioni,
/// lucchetto, spazio, backup di sicurezza: nulla di cambiato).
pub fn restore_outcome(result: &Result<ops::RestoreReport, RestoreError>) -> Option<&'static str> {
    match result {
        Ok(_) => Some(""),
        Err(RestoreError::Failed(_)) => Some("non riuscito, nulla toccato"),
        Err(RestoreError::RolledBack { .. }) => Some("non riuscito, tornato com'era"),
        Err(RestoreError::StuckSuspended { .. }) => {
            Some("non riuscito, tenant sospeso da ripristinare a mano")
        }
        Err(
            RestoreError::Busy
            | RestoreError::NotFound
            | RestoreError::InvalidName
            | RestoreError::InvalidSlug
            | RestoreError::TenantNotInBackup
            | RestoreError::UnknownMigrations(_)
            | RestoreError::NoSpace { .. }
            | RestoreError::Archive(_)
            | RestoreError::SafetyBackup(_),
        ) => None,
    }
}

/// Segna se la chiave di recupero risulta salvata fuori dalla macchina
/// (audit `backup.settings`, soggetto `chiave_salvata`).
pub async fn mark_key_saved(
    state: &AppState,
    ctx: &PlatformCtx,
    saved: bool,
) -> Result<(), ServiceError> {
    settings::set_key_saved(&state.mongo.control(), saved)
        .await
        .map_err(ServiceError::internal)?;
    audit(
        state,
        ctx,
        platform_audit::BACKUP_SETTINGS,
        SUBJECT_KEY_SAVED,
    )
    .await
}

/// La chiave di recupero (identità privata della prima chiave), solo per il
/// pannello dopo una conferma esplicita: mai dalla v1 né dalla TUI. L'audit
/// `backup.key.view` si scrive prima: se non riesce la chiave non esce.
pub async fn reveal_key(state: &AppState, ctx: &PlatformCtx) -> Result<SecretString, ServiceError> {
    let backup = backup_ctx(state).await?;
    audit(state, ctx, platform_audit::BACKUP_KEY_VIEW, SUBJECT_KEY).await?;
    Ok(backup.keys.primary_secret())
}
