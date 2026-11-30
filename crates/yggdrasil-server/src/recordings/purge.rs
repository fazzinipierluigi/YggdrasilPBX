//! Pulizia delle registrazioni scadute: ogni ora, per ogni tenant, cancella
//! file e metadati la cui fine tratto è più vecchia della conservazione
//! del tenant (`recording_retention_days`). Un file sparito non è un errore.

use super::tenant_audio_file;
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use yggdrasil_db::{MongoContext, TenantSlug, list_tenant_slugs};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::recording::{
    RECORDINGS_COLLECTION, RecordingMeta, delete_recording, mark_missing,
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
    /// File `.wav` senza metadati, più vecchi della conservazione,
    /// cancellati.
    pub orphans: u64,
}

/// Registrazioni scadute lette per volta.
const BATCH: i64 = 500;
/// Lotti al massimo per giro: il resto va al giro successivo.
const MAX_BATCHES: usize = 100;
/// File visitati al massimo per giro nella ricerca degli orfani.
const MAX_ORPHAN_SCAN: usize = 50_000;

/// Slug del tenant dal nome del suo database (`tenant_<slug>`).
fn slug_of(db: &Database) -> Option<String> {
    db.name().strip_prefix("tenant_").map(str::to_string)
}

/// Cancella file e metadati scaduti del tenant di `db` (il file sta sotto
/// `root/<tenant>`, mai altrove), a lotti di 500, e poi i file orfani (senza
/// metadati) più vecchi della conservazione. Un file sparito conta in
/// `missing` e il giro continua; un errore su una singola registrazione è un
/// `warn` e si passa alla successiva (riproverà il giro dopo).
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
    let limit = now.timestamp_millis() - i64::from(days) * 86_400_000;
    let collection = db.collection::<RecordingMeta>(RECORDINGS_COLLECTION);
    let mut skipped: Vec<String> = Vec::new();
    for _ in 0..MAX_BATCHES {
        let batch: Vec<RecordingMeta> = collection
            .find(doc! {
                "ended_at": { "$lt": DateTime::from_millis(limit) },
                "_id": { "$nin": &skipped },
            })
            .sort(doc! { "ended_at": 1 })
            .limit(BATCH)
            .await?
            .try_collect()
            .await?;
        if batch.is_empty() {
            break;
        }
        for meta in batch {
            let path = tenant_audio_file(root, &slug, &meta.file);
            let mut counted = (0, 0);
            match &path {
                Some(path) => match std::fs::remove_file(path) {
                    Ok(()) => counted.0 = 1,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => counted.1 = 1,
                    Err(_) => {
                        tracing::warn!(
                            tenant = slug,
                            id = meta.id,
                            "registrazioni: file scaduto non cancellato"
                        );
                        skipped.push(meta.id);
                        continue;
                    }
                },
                None => {
                    tracing::warn!(
                        tenant = slug,
                        id = meta.id,
                        "registrazioni: percorso fuori dal tenant"
                    );
                    counted.1 = 1;
                }
            }
            if delete_recording(db, &meta.id).await.is_err() {
                tracing::warn!(
                    tenant = slug,
                    id = meta.id,
                    "registrazioni: metadati non cancellati"
                );
                skipped.push(meta.id);
                continue;
            }
            report.deleted += counted.0;
            report.missing += counted.1;
            if let Some(path) = path {
                remove_empty_dirs(root, &slug, &path);
            }
        }
    }
    report.orphans = purge_orphans(db, root, &slug, limit).await;
    Ok(report)
}

/// Cancella i `.wav` di `root/<slug>` modificati prima di `limit_ms` che non
/// hanno metadati (per un crash fra spostamento e salvataggio, o un
/// salvataggio fallito). Non segue i symlink e non esce dal tenant.
async fn purge_orphans(db: &Database, root: &Path, slug: &str, limit_ms: i64) -> u64 {
    let tenant_dir = root.join(slug);
    let mut stack = vec![tenant_dir.clone()];
    let mut visited = 0usize;
    let mut removed = 0;
    let collection = db.collection::<mongodb::bson::Document>(RECORDINGS_COLLECTION);
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_ORPHAN_SCAN {
                return removed;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            if !kind.is_file() || path.extension().and_then(|e| e.to_str()) != Some("wav") {
                continue;
            }
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX) < limit_ms);
            let Some(relative) = path
                .strip_prefix(root)
                .ok()
                .and_then(|p| p.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            if !old {
                continue;
            }
            match collection.count_documents(doc! { "file": &relative }).await {
                Ok(0) => {}
                _ => continue,
            }
            if std::fs::remove_file(&path).is_ok() {
                removed += 1;
                remove_empty_dirs(root, slug, &path);
            }
        }
    }
    removed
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
            Ok(report) if report.deleted + report.missing + report.orphans > 0 => tracing::info!(
                tenant = text,
                deleted = report.deleted,
                missing = report.missing,
                orphans = report.orphans,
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
