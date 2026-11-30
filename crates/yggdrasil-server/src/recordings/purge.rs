//! Pulizia delle registrazioni scadute: ogni ora, per ogni tenant, cancella
//! file e metadati la cui fine tratto è più vecchia della conservazione
//! del tenant (`recording_retention_days`). Un file sparito non è un errore.

use super::tenant_audio_file;
use mongodb::Database;
use mongodb::bson::DateTime;
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use yggdrasil_db::{MongoContext, TenantSlug, list_tenant_slugs};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::recording::{
    RecordingMeta, delete_recording, expired_recordings, mark_missing,
};
use yggdrasil_telephony::settings::get_settings;

/// Ogni quanto gira la pulizia.
pub const PURGE_PERIOD: Duration = Duration::from_secs(3600);
/// Attesa prima del primo giro dopo l'avvio.
pub const PURGE_FIRST_DELAY: Duration = Duration::from_secs(60);

/// Esito di un giro su un tenant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PurgeReport {
    /// File cancellati dal disco (con i loro metadati).
    pub deleted: u64,
    /// Metadati cancellati il cui file non c'era già più.
    pub missing: u64,
}

/// Slug del tenant dal nome del suo database (`tenant_<slug>`).
fn slug_of(db: &Database) -> Option<String> {
    db.name().strip_prefix("tenant_").map(str::to_string)
}

/// Cancella file e metadati scaduti del tenant di `db` (il file sta sotto
/// `root/<tenant>`, mai altrove). Un file sparito conta in `missing` e il
/// giro continua; un errore di cancellazione diverso lascia i metadati per il
/// giro successivo.
pub async fn purge_tenant(
    db: &Database,
    root: &Path,
    now: DateTime,
) -> Result<PurgeReport, TelephonyError> {
    let mut report = PurgeReport::default();
    let Some(slug) = slug_of(db) else {
        return Ok(report);
    };
    let days = get_settings(db).await?.recording_retention_days;
    for meta in expired_recordings(db, now, days).await? {
        match tenant_audio_file(root, &slug, &meta.file) {
            Some(path) => match std::fs::remove_file(&path) {
                Ok(()) => report.deleted += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    report.missing += 1;
                }
                Err(_) => {
                    tracing::warn!(tenant = slug, "registrazioni: file scaduto non cancellato");
                    continue;
                }
            },
            None => {
                tracing::warn!(tenant = slug, "registrazioni: percorso fuori dal tenant");
                report.missing += 1;
            }
        }
        delete_recording(db, &meta.id).await?;
        if let Some(path) = tenant_audio_file(root, &slug, &meta.file) {
            remove_empty_dirs(root, &slug, &path);
        }
    }
    Ok(report)
}

/// Toglie le cartelle del giorno, del mese e dell'anno rimaste vuote, mai
/// quella del tenant.
fn remove_empty_dirs(root: &Path, slug: &str, file: &Path) {
    let tenant_dir = root.join(slug);
    let mut dir = file.parent();
    while let Some(current) = dir {
        if current == tenant_dir || !current.starts_with(&tenant_dir) {
            break;
        }
        if std::fs::remove_dir(current).is_err() {
            break;
        }
        dir = current.parent();
    }
}

/// `true` se il file di `meta` c'è; altrimenti segna la registrazione
/// «mancante» e restituisce `false`. Non è mai un errore: per l'ascolto del
/// Task 7 (404 con un messaggio chiaro).
pub async fn check_present(
    db: &Database,
    root: &Path,
    slug: &str,
    meta: &RecordingMeta,
) -> Result<bool, TelephonyError> {
    let present = tenant_audio_file(root, slug, &meta.file).is_some_and(|path| path.is_file());
    if !present && !meta.missing {
        mark_missing(db, &meta.id).await?;
    }
    Ok(present)
}

/// Un giro su tutti i tenant.
async fn purge_all(mongo: &MongoContext, root: &Path) {
    let slugs = match list_tenant_slugs(mongo).await {
        Ok(slugs) => slugs,
        Err(_) => {
            tracing::error!("registrazioni: elenco dei tenant non letto, pulizia saltata");
            return;
        }
    };
    for text in slugs {
        let Ok(slug) = TenantSlug::parse(&text) else {
            continue;
        };
        let db = mongo.tenant(&slug);
        match purge_tenant(&db, root, DateTime::now()).await {
            Ok(report) if report.deleted + report.missing > 0 => tracing::info!(
                tenant = text,
                deleted = report.deleted,
                missing = report.missing,
                "registrazioni scadute cancellate"
            ),
            Ok(_) => {}
            Err(_) => tracing::error!(tenant = text, "registrazioni: pulizia non riuscita"),
        }
    }
}

/// Lavoro periodico: il primo giro dopo [`PURGE_FIRST_DELAY`], poi ogni
/// [`PURGE_PERIOD`], fino allo spegnimento. Non fallisce mai.
pub async fn run_recording_purge(
    mongo: Arc<MongoContext>,
    root: std::path::PathBuf,
    shutdown: impl Future<Output = ()>,
) {
    run_recording_purge_with(mongo, root, PURGE_FIRST_DELAY, PURGE_PERIOD, shutdown).await;
}

/// Come [`run_recording_purge`], con attesa e periodo a scelta.
pub async fn run_recording_purge_with(
    mongo: Arc<MongoContext>,
    root: std::path::PathBuf,
    first_delay: Duration,
    period: Duration,
    shutdown: impl Future<Output = ()>,
) {
    tokio::pin!(shutdown);
    let mut next = tokio::time::Instant::now() + first_delay;
    loop {
        tokio::select! {
            () = &mut shutdown => return,
            () = tokio::time::sleep_until(next) => {}
        }
        tokio::select! {
            () = &mut shutdown => return,
            () = purge_all(&mongo, &root) => {}
        }
        next = tokio::time::Instant::now() + period;
    }
}
