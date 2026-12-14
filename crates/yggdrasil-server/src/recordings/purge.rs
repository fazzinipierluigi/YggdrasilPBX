//! Pulizia delle registrazioni scadute: ogni ora, per ogni tenant, cancella
//! file e metadati la cui fine tratto è più vecchia della conservazione
//! del tenant (`recording_retention_days`) e i file orfani di
//! `recordings/<tenant>`. Un file sparito non è un errore.
//!
//! Nello stesso giro cancella i file rimasti negli spool di Asterisk
//! (`spool/monitor` per i tratti del tasto, `spool/recording` per le sale)
//! non modificati da [`SPOOL_MAX_AGE`]: un file che il collettore non ha
//! raccolto (riavvio durante la chiamata, spostamento fallito) non ha
//! metadati e altrimenti non scadrebbe mai. Una registrazione in corso
//! aggiorna la modifica del file.

use super::{RecordingPaths, tenant_audio_file};
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use yggdrasil_db::{MongoContext, TenantSlug, list_tenant_slugs};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::recording::{RECORDINGS_COLLECTION, RecordingMeta, mark_missing};
use yggdrasil_telephony::settings::get_settings;

/// Ogni quanto gira la pulizia.
pub const PURGE_PERIOD: Duration = Duration::from_secs(3600);
/// Attesa prima del primo giro dopo l'avvio.
pub const PURGE_FIRST_DELAY: Duration = Duration::from_secs(60);
/// Età oltre la quale un file rimasto negli spool si cancella: un giorno,
/// la conservazione minima.
pub const SPOOL_MAX_AGE: Duration = Duration::from_secs(86_400);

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
    /// File `.wav` rimasti negli spool più vecchi di [`SPOOL_MAX_AGE`],
    /// cancellati (solo in [`purge_spools`]).
    pub spool: u64,
}

/// Registrazioni scadute lette per volta.
const BATCH: i64 = 500;
/// Lotti al massimo per giro: il resto va al giro successivo.
const MAX_BATCHES: usize = 100;
/// File visitati al massimo per giro nella ricerca degli orfani.
const MAX_ORPHAN_SCAN: usize = 50_000;
/// File orfani candidati cercati fra i metadati con un solo `find`.
const ORPHAN_CHUNK: usize = 500;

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
        // File tolti fuori dal runtime; poi i metadati in un solo
        // `delete_many`.
        let removals = {
            let (root, tenant) = (root.to_path_buf(), slug.clone());
            match tokio::task::spawn_blocking(move || remove_expired_files(&root, &tenant, batch))
                .await
            {
                Ok(removals) => removals,
                Err(_) => {
                    tracing::warn!(
                        tenant = slug,
                        "registrazioni: cancellazione dei file interrotta"
                    );
                    break;
                }
            }
        };
        let mut removed = Vec::with_capacity(removals.len());
        for removal in removals {
            match removal.outcome {
                Removal::Failed => {
                    tracing::warn!(
                        tenant = slug,
                        id = removal.id,
                        "registrazioni: file scaduto non cancellato"
                    );
                    skipped.push(removal.id);
                }
                Removal::OutsideTenant => {
                    tracing::warn!(
                        tenant = slug,
                        id = removal.id,
                        "registrazioni: percorso fuori dal tenant"
                    );
                    removed.push(removal);
                }
                Removal::Deleted | Removal::Missing => removed.push(removal),
            }
        }
        if removed.is_empty() {
            continue;
        }
        let ids: Vec<&str> = removed.iter().map(|removal| removal.id.as_str()).collect();
        if collection
            .delete_many(doc! { "_id": { "$in": &ids } })
            .await
            .is_err()
        {
            for removal in removed {
                tracing::warn!(
                    tenant = slug,
                    id = removal.id,
                    "registrazioni: metadati non cancellati"
                );
                skipped.push(removal.id);
            }
            continue;
        }
        let mut emptied = Vec::new();
        for removal in removed {
            match removal.outcome {
                Removal::Deleted => report.deleted += 1,
                _ => report.missing += 1,
            }
            emptied.extend(removal.path);
        }
        let (root, tenant) = (root.to_path_buf(), slug.clone());
        let _ = tokio::task::spawn_blocking(move || {
            for path in emptied {
                remove_empty_dirs(&root, &tenant, &path);
            }
        })
        .await;
    }
    report.orphans = purge_orphans(db, root, &slug, limit).await;
    Ok(report)
}

/// Esito della cancellazione del file di una registrazione scaduta.
enum Removal {
    /// File cancellato.
    Deleted,
    /// Il file non c'era già più.
    Missing,
    /// Percorso fuori dalla cartella del tenant: il file non si tocca.
    OutsideTenant,
    /// File non cancellato: la registrazione resta per il giro dopo.
    Failed,
}

struct RemovedFile {
    id: String,
    /// Il file, per togliere le cartelle rimaste vuote.
    path: Option<PathBuf>,
    outcome: Removal,
}

/// Cancella dal disco i file delle registrazioni di un lotto (sincrono: va
/// chiamata con `spawn_blocking`).
fn remove_expired_files(root: &Path, slug: &str, batch: Vec<RecordingMeta>) -> Vec<RemovedFile> {
    batch
        .into_iter()
        .map(|meta| {
            let path = tenant_audio_file(root, slug, &meta.file);
            let outcome = match &path {
                Some(path) => match std::fs::remove_file(path) {
                    Ok(()) => Removal::Deleted,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Removal::Missing,
                    Err(_) => Removal::Failed,
                },
                None => Removal::OutsideTenant,
            };
            RemovedFile {
                id: meta.id,
                path,
                outcome,
            }
        })
        .collect()
}

/// Cancella i `.wav` di `root/<slug>` modificati prima di `limit_ms` che non
/// hanno metadati (per un crash fra spostamento e salvataggio, o un
/// salvataggio fallito). Non segue i symlink e non esce dal tenant. La
/// visita va dalle date più vecchie, le sole che possono avere orfani
/// scaduti, e salta le cartelle di date più recenti della conservazione:
/// oltre [`MAX_ORPHAN_SCAN`] voci il giro si ferma, ma le cartelle vecchie
/// si svuotano (registrazioni scadute e orfani cancellati) e il giro dopo
/// arriva più avanti.
async fn purge_orphans(db: &Database, root: &Path, slug: &str, limit_ms: i64) -> u64 {
    let tenant_dir = root.join(slug);
    let candidates = {
        let tenant_dir = tenant_dir.clone();
        tokio::task::spawn_blocking(move || {
            let skip = |dir: &Path| {
                period_start_ms(&tenant_dir, dir).is_some_and(|start| start > limit_ms + 2 * DAY_MS)
            };
            old_wav_files(&tenant_dir, limit_ms, MAX_ORPHAN_SCAN, &skip)
        })
        .await
        .unwrap_or_default()
    };
    let collection = db.collection::<mongodb::bson::Document>(RECORDINGS_COLLECTION);
    let candidates: Vec<(PathBuf, String)> = candidates
        .into_iter()
        .filter_map(|path| {
            let relative = path.strip_prefix(root).ok()?.to_str()?.to_string();
            Some((path, relative))
        })
        .collect();
    let mut orphans = Vec::new();
    for chunk in candidates.chunks(ORPHAN_CHUNK) {
        let files: Vec<&str> = chunk.iter().map(|(_, file)| file.as_str()).collect();
        let known = match collection
            .find(doc! { "file": { "$in": &files } })
            .projection(doc! { "_id": 0, "file": 1 })
            .await
        {
            Ok(cursor) => cursor.try_collect::<Vec<_>>().await,
            Err(error) => Err(error),
        };
        // Metadati illeggibili: nessun file del blocco si tocca.
        let Ok(known) = known else {
            continue;
        };
        let known: std::collections::HashSet<&str> = known
            .iter()
            .filter_map(|row| row.get_str("file").ok())
            .collect();
        orphans.extend(
            chunk
                .iter()
                .filter(|(_, file)| !known.contains(file.as_str()))
                .map(|(path, _)| path.clone()),
        );
    }
    let (root, slug) = (root.to_path_buf(), slug.to_string());
    tokio::task::spawn_blocking(move || {
        let mut removed = 0;
        for path in orphans {
            if std::fs::remove_file(&path).is_ok() {
                removed += 1;
                remove_empty_dirs(&root, &slug, &path);
            }
        }
        removed
    })
    .await
    .unwrap_or(0)
}

/// Un giorno in millisecondi.
const DAY_MS: i64 = 86_400_000;

/// Inizio (UTC, millisecondi) del periodo di una cartella delle
/// registrazioni: `AAAA`, `AAAA/MM` o `AAAA/MM/GG` sotto `tenant_dir`.
/// `None` per ogni altro nome.
fn period_start_ms(tenant_dir: &Path, dir: &Path) -> Option<i64> {
    let parts: Vec<&str> = dir
        .strip_prefix(tenant_dir)
        .ok()?
        .iter()
        .map(|part| part.to_str())
        .collect::<Option<_>>()?;
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let number = |index: usize, default: i8| -> Option<i8> {
        match parts.get(index) {
            Some(text) => text.parse().ok(),
            None => Some(default),
        }
    };
    let year: i16 = parts.first()?.parse().ok()?;
    let date = jiff::civil::Date::new(year, number(1, 1)?, number(2, 1)?).ok()?;
    let start = date.to_zoned(jiff::tz::TimeZone::UTC).ok()?;
    Some(start.timestamp().as_millisecond())
}

/// File `.wav` sotto `base` modificati prima di `limit_ms`, in ordine di
/// nome: in ogni cartella le voci si leggono ordinate e si scende prima
/// nella più piccola (per le registrazioni, la data più vecchia). Al più
/// `max_scan` voci visitate; non segue i symlink e non entra nelle
/// cartelle per cui `skip` dice `true`.
fn old_wav_files(
    base: &Path,
    limit_ms: i64,
    max_scan: usize,
    skip: &dyn Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![base.to_path_buf()];
    let mut visited = 0usize;
    'scan: while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<std::fs::DirEntry> = entries.flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        let mut subdirs = Vec::new();
        for entry in entries {
            visited += 1;
            if visited > max_scan {
                break 'scan;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !skip(&path) {
                    subdirs.push(path);
                }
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
            if old {
                found.push(path);
            }
        }
        // La più piccola esce per prima dallo stack.
        stack.extend(subdirs.into_iter().rev());
    }
    found
}

/// Cancella i `.wav` di `spool/monitor` e `spool/recording` non modificati
/// da [`SPOOL_MAX_AGE`] prima di `now`: tratti del tasto e sale che il
/// collettore non ha raccolto, senza metadati. Non segue i symlink. Ogni
/// file cancellato è un `warn` senza nome né numeri; il totale va in
/// [`PurgeReport::spool`].
pub fn purge_spools(paths: &RecordingPaths, now: DateTime) -> PurgeReport {
    let max_age_ms = i64::try_from(SPOOL_MAX_AGE.as_millis()).unwrap_or(i64::MAX);
    let limit_ms = now.timestamp_millis().saturating_sub(max_age_ms);
    let mut report = PurgeReport::default();
    for spool in [&paths.monitor, &paths.room_spool] {
        for path in old_wav_files(spool, limit_ms, MAX_ORPHAN_SCAN, &|_| false) {
            if std::fs::remove_file(&path).is_ok() {
                tracing::warn!("registrazioni: file non raccolto cancellato dallo spool");
                report.spool += 1;
            }
        }
    }
    report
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

/// Un giro su tutti i tenant, poi sugli spool.
async fn purge_all(mongo: &MongoContext, paths: &RecordingPaths) {
    let root = paths.root.as_path();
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
    let spool_paths = paths.clone();
    match tokio::task::spawn_blocking(move || purge_spools(&spool_paths, DateTime::now())).await {
        Ok(report) if report.spool > 0 => tracing::info!(
            spool = report.spool,
            "registrazioni: file non raccolti cancellati dagli spool"
        ),
        Ok(_) => {}
        Err(_) => tracing::error!("registrazioni: pulizia degli spool non riuscita"),
    }
}

/// Lavoro periodico: il primo giro dopo [`PURGE_FIRST_DELAY`], poi ogni
/// [`PURGE_PERIOD`], fino allo spegnimento. Non fallisce mai.
pub async fn run_recording_purge(
    mongo: Arc<MongoContext>,
    paths: RecordingPaths,
    shutdown: impl Future<Output = ()>,
) {
    run_recording_purge_with(mongo, paths, PURGE_FIRST_DELAY, PURGE_PERIOD, shutdown).await;
}

/// Come [`run_recording_purge`], con attesa e periodo a scelta.
pub async fn run_recording_purge_with(
    mongo: Arc<MongoContext>,
    paths: RecordingPaths,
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
            () = purge_all(&mongo, &paths) => {}
        }
        next = tokio::time::Instant::now() + period;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    /// 2026-06-01T00:00:00Z.
    const LIMIT_MS: i64 = 1_780_272_000_000;

    fn file_at(path: &Path, modified_ms: i64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
        let at = UNIX_EPOCH + Duration::from_millis(u64::try_from(modified_ms).unwrap());
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    #[test]
    fn period_start_reads_year_month_and_day() {
        let tenant = Path::new("/r/acme");
        assert_eq!(
            period_start_ms(tenant, Path::new("/r/acme/2026/06/01")),
            Some(LIMIT_MS)
        );
        assert_eq!(
            period_start_ms(tenant, Path::new("/r/acme/2026/06")),
            Some(LIMIT_MS)
        );
        assert!(period_start_ms(tenant, Path::new("/r/acme/2026")).unwrap() < LIMIT_MS);
        assert_eq!(period_start_ms(tenant, Path::new("/r/acme/altro")), None);
        assert_eq!(period_start_ms(tenant, Path::new("/r/acme")), None);
        assert_eq!(
            period_start_ms(tenant, Path::new("/r/acme/2026/13/01")),
            None
        );
    }

    /// M-c (revisione finale): oltre il limite di voci la ricerca degli
    /// orfani parte dalle date più vecchie e salta quelle recenti; giro
    /// dopo giro, con le cartelle vecchie che si svuotano, arriva a tutte.
    #[test]
    fn orphan_scan_advances_from_the_oldest_dates() {
        let dir = tempfile::tempdir().unwrap();
        let tenant = dir.path().join("acme");
        let old_ms = LIMIT_MS - 90 * DAY_MS;
        let recent_ms = LIMIT_MS + 150 * DAY_MS;
        // Molte registrazioni recenti: prima della correzione potevano
        // esaurire il limite a ogni giro.
        for n in 0..30 {
            file_at(
                &tenant.join(format!("2026/11/30/new-{n:02}.wav")),
                recent_ms,
            );
        }
        // Una cartella di date future con un file vecchio: non si visita.
        file_at(&tenant.join("2027/01/01/futuro.wav"), old_ms);
        // File scaduti (con metadati, la pulizia li cancella) prima
        // dell'orfano.
        for n in 0..12 {
            file_at(&tenant.join(format!("2025/03/01/old-{n:02}.wav")), old_ms);
        }
        let orphan = tenant.join("2026/01/05/orfano.wav");
        file_at(&orphan, old_ms);
        let skip = |path: &Path| {
            period_start_ms(&tenant, path).is_some_and(|start| start > LIMIT_MS + 2 * DAY_MS)
        };

        let first = old_wav_files(&tenant, LIMIT_MS, 10, &skip);
        assert_eq!(first.len(), 5, "{first:?}");
        assert!(first.iter().all(|path| path.ends_with(
            Path::new("2025/03/01").join(path.file_name().unwrap())
        )));
        assert!(first[0].ends_with("old-00.wav"));

        let mut reached = false;
        for _ in 0..10 {
            let found = old_wav_files(&tenant, LIMIT_MS, 10, &skip);
            assert!(!found.is_empty(), "nessun progresso");
            assert!(
                found
                    .iter()
                    .all(|path| !path.starts_with(tenant.join("2026/11")))
            );
            assert!(
                found
                    .iter()
                    .all(|path| !path.starts_with(tenant.join("2027")))
            );
            if found.contains(&orphan) {
                reached = true;
                break;
            }
            // Il giro cancella ciò che trova.
            for path in found {
                std::fs::remove_file(path).unwrap();
            }
        }
        assert!(reached, "l'orfano non è mai stato raggiunto");
    }
}
