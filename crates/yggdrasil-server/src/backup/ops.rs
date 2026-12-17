//! Operazioni dei backup (§5.3-5.5, §6 e §7.2 della spec): backup completo,
//! elenco, cancellazione e ripristino a caldo di un tenant, sotto il
//! lucchetto di file `backups/.lock`.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::future::Future;
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use mongodb::bson::{Document, RawDocumentBuf, doc};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus, set_tenant_status};

use super::archive::{
    ArchiveError, ArchiveWriter, KeyRing, file_name, for_each_member, is_valid_name, verify,
};
use super::catalog::DbKind;
use super::manifest::{BackupKind, CollectionEntry, DbEntry, FORMAT, Manifest, Summary};
use super::mongo::{
    BackupDbError, drop_temp_database, dump_database, ensure_indexes, known_migrations,
    migrations_of, swap_collection, unknown_migrations, write_collection,
};
use super::settings::{self, Outcome};

/// Cartella dei backup nell'installazione (§5.1).
pub const BACKUP_DIR: &str = "/var/lib/yggdrasil/backups";
/// Cartella dati del portafoglio credenziali nell'installazione (spec §9.2):
/// la chiave maestra sta in `<VAULT_DATA_DIR>/vault/master.key`, fuori dalla
/// cartella dei dati di Asterisk.
pub const VAULT_DATA_DIR: &str = "/var/lib/yggdrasil";
/// File del lucchetto nella cartella dei backup.
pub const LOCK_FILE: &str = ".lock";
/// Spazio libero minimo quando non c'è ancora un backup: 100 MiB.
pub const MIN_FREE_WITHOUT_BACKUPS: u64 = 100 * 1024 * 1024;
/// Suffisso del database temporaneo del ripristino.
const TEMP_DB_SUFFIX: &str = "__ripristino";
/// Suffissi delle cartelle di appoggio dei file durante lo scambio.
const STAGING_SUFFIX: &str = ".ripristino";
const ASIDE_SUFFIX: &str = ".prima";

// ------------------------------------------------------------------ errori

/// Errori del backup, dell'elenco e della cancellazione. Nessun segreto nei
/// messaggi.
#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("backup o ripristino già in corso")]
    Busy,
    #[error("backup non trovato")]
    NotFound,
    #[error("nome di backup non valido")]
    InvalidName,
    #[error(
        "spazio insufficiente nella cartella dei backup: servono {need} byte liberi, ce ne sono {free}"
    )]
    NoSpace { need: u64, free: u64 },
    #[error("configurazione di Asterisk assente o incompleta in platform_config")]
    PlatformConfig,
    #[error("verifica del backup scritto fallita: {0}")]
    Verify(String),
    #[error("impostazioni dei backup: {0}")]
    Settings(String),
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error(transparent)]
    Db(#[from] BackupDbError),
    #[error("errore di MongoDB: {0}")]
    Mongo(String),
    #[error("errore di lettura o scrittura: {0}")]
    Io(#[from] io::Error),
}

impl From<yggdrasil_db::DbError> for BackupError {
    fn from(error: yggdrasil_db::DbError) -> Self {
        BackupError::Mongo(error.to_string())
    }
}

impl From<mongodb::error::Error> for BackupError {
    fn from(error: mongodb::error::Error) -> Self {
        BackupError::Mongo(error.to_string())
    }
}

/// Errori del ripristino di un tenant.
#[derive(Debug, thiserror::Error)]
pub enum RestoreError {
    #[error("backup o ripristino già in corso")]
    Busy,
    #[error("backup non trovato")]
    NotFound,
    #[error("nome di backup non valido")]
    InvalidName,
    #[error("tenant non valido")]
    InvalidSlug,
    #[error("il tenant non è in questo backup")]
    TenantNotInBackup,
    #[error(
        "il backup è di una versione più nuova: migrazioni sconosciute {}",
        .0.join(", ")
    )]
    UnknownMigrations(Vec<String>),
    #[error(
        "spazio insufficiente per il backup di sicurezza: servono {need} byte liberi, ce ne sono {free}"
    )]
    NoSpace { need: u64, free: u64 },
    #[error("backup illeggibile: {0}")]
    Archive(#[from] ArchiveError),
    #[error("backup di sicurezza non riuscito, nulla è stato toccato: {0}")]
    SafetyBackup(String),
    #[error("ripristino non riuscito, nulla è stato toccato: {0}")]
    Failed(String),
    #[error(
        "ripristino non riuscito ({cause}); il tenant è tornato com'era con il backup {safety_backup}"
    )]
    RolledBack {
        cause: String,
        safety_backup: String,
    },
    #[error(
        "ripristino non riuscito ({cause}) e ritorno indietro non riuscito: il tenant resta sospeso; ripristinarlo a mano dal backup {safety_backup}"
    )]
    StuckSuspended {
        cause: String,
        safety_backup: String,
    },
}

impl From<LockError> for BackupError {
    fn from(error: LockError) -> Self {
        match error {
            LockError::Busy => BackupError::Busy,
            LockError::Io(e) => BackupError::Io(e),
        }
    }
}

// ---------------------------------------------------------------- contesto

/// Tutto quello che serve alle operazioni: MongoDB, cartelle e chiavi.
pub struct BackupCtx {
    pub mongo: Arc<MongoContext>,
    /// Cartella dei backup (0700).
    pub dir: PathBuf,
    /// Cartella dei dati di Asterisk (`platform_config` `asterisk`).
    pub data_dir: PathBuf,
    /// Cartella sotto cui sta `vault/master.key` ([`VAULT_DATA_DIR`]).
    pub vault_dir: PathBuf,
    /// Cartella della configurazione di Asterisk.
    pub config_dir: PathBuf,
    pub keys: KeyRing,
    /// Spazio libero da usare al posto di quello misurato (per le prove).
    pub free_space_override: Option<u64>,
    /// Guasto da simulare una volta nello scambio (solo per le prove).
    #[cfg(feature = "test-fixtures")]
    pub fail_at: std::sync::Mutex<Option<FailPoint>>,
}

/// Punti dello scambio in cui le prove possono simulare un guasto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailPoint {
    /// Prima di scambiare la collezione di questo indice (le precedenti sono
    /// già scambiate, il tenant è sospeso).
    CollectionSwap(usize),
    /// Dopo lo scambio della cartella degli audio, prima delle segreterie.
    FileSwap,
}

/// Errore se le prove hanno chiesto un guasto in `here` (una volta sola).
#[cfg(feature = "test-fixtures")]
fn injected(ctx: &BackupCtx, here: FailPoint) -> Result<(), String> {
    let mut point = crate::util::lock_unpoisoned(&ctx.fail_at);
    if *point == Some(here) {
        *point = None;
        return Err(format!("guasto simulato: {here:?}"));
    }
    Ok(())
}

#[cfg(not(feature = "test-fixtures"))]
fn injected(_ctx: &BackupCtx, _here: FailPoint) -> Result<(), String> {
    Ok(())
}

impl std::fmt::Debug for BackupCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackupCtx")
            .field("dir", &self.dir)
            .field("data_dir", &self.data_dir)
            .field("vault_dir", &self.vault_dir)
            .field("config_dir", &self.config_dir)
            .field("keys", &self.keys)
            .finish_non_exhaustive()
    }
}

/// Crea la cartella dei backup (0700) se manca; una cartella esistente
/// resta com'è (i permessi li controlla `check-security`).
pub fn prepare_dir(dir: &Path) -> io::Result<()> {
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => Ok(()),
        Err(e) => Err(e),
    }
}

impl BackupCtx {
    /// Legge i percorsi da `platform_config` `_id: "asterisk"`, prepara la
    /// cartella e carica (o crea) le chiavi.
    pub async fn from_platform(
        mongo: Arc<MongoContext>,
        dir: PathBuf,
    ) -> Result<BackupCtx, BackupError> {
        let asterisk = mongo
            .control()
            .collection::<Document>("platform_config")
            .find_one(doc! { "_id": "asterisk" })
            .await?
            .ok_or(BackupError::PlatformConfig)?;
        let path = |field: &str| {
            asterisk
                .get_str(field)
                .map(PathBuf::from)
                .map_err(|_| BackupError::PlatformConfig)
        };
        let data_dir = path("data_dir")?;
        let config_dir = path("config_dir")?;
        prepare_dir(&dir)?;
        let keys = KeyRing::load_or_create(&dir)?;
        Ok(BackupCtx {
            mongo,
            dir,
            data_dir,
            vault_dir: PathBuf::from(VAULT_DATA_DIR),
            config_dir,
            keys,
            free_space_override: None,
            #[cfg(feature = "test-fixtures")]
            fail_at: std::sync::Mutex::new(None),
        })
    }

    /// Come [`BackupCtx::from_platform`] ma senza `platform_config`
    /// `asterisk` (macchina nuova, solo per il ripristino completo): percorsi
    /// vuoti, il ripristino legge quelli giusti dopo aver scritto i database.
    pub fn without_platform(
        mongo: Arc<MongoContext>,
        dir: PathBuf,
    ) -> Result<BackupCtx, BackupError> {
        prepare_dir(&dir)?;
        let keys = KeyRing::load_or_create(&dir)?;
        Ok(BackupCtx {
            mongo,
            dir,
            data_dir: PathBuf::new(),
            vault_dir: PathBuf::from(VAULT_DATA_DIR),
            config_dir: PathBuf::new(),
            keys,
            free_space_override: None,
            #[cfg(feature = "test-fixtures")]
            fail_at: std::sync::Mutex::new(None),
        })
    }

    fn sounds_dir(&self, slug: &str) -> PathBuf {
        yggdrasil_asterisk_supervisor::sounds_base_dir(&self.data_dir).join(slug)
    }

    fn voicemail_dir(&self, slug: &str) -> PathBuf {
        yggdrasil_asterisk_supervisor::voicemail_spool_dir(&self.data_dir)
            .join(format!("tenant-{slug}"))
    }
}

/// Contesto dei backup condiviso dal servizio (REST, pannello, TUI e
/// pianificatore), costruito al primo uso: al primo avvio la configurazione
/// di Asterisk in `platform_config` non c'è ancora, e dopo il setup i backup
/// funzionano senza riavviare. Un tentativo fallito non resta in memoria: il
/// successivo riprova.
#[derive(Clone)]
pub struct BackupShared {
    inner: Arc<SharedInner>,
}

struct SharedInner {
    dir: PathBuf,
    ctx: tokio::sync::OnceCell<Arc<BackupCtx>>,
}

impl BackupShared {
    /// Contesto da costruire al primo uso nella cartella `dir`.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            inner: Arc::new(SharedInner {
                dir,
                ctx: tokio::sync::OnceCell::new(),
            }),
        }
    }

    /// Contesto già pronto (per le prove).
    pub fn with_ctx(ctx: BackupCtx) -> Self {
        Self {
            inner: Arc::new(SharedInner {
                dir: ctx.dir.clone(),
                ctx: tokio::sync::OnceCell::new_with(Some(Arc::new(ctx))),
            }),
        }
    }

    /// Cartella dei backup.
    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    /// Il contesto, costruito ora se manca ([`BackupCtx::from_platform`]).
    pub async fn ctx(&self, mongo: &Arc<MongoContext>) -> Result<Arc<BackupCtx>, BackupError> {
        self.inner
            .ctx
            .get_or_try_init(|| async {
                BackupCtx::from_platform(mongo.clone(), self.inner.dir.clone())
                    .await
                    .map(Arc::new)
            })
            .await
            .cloned()
    }
}

/// Nella cartella dell'installazione.
impl Default for BackupShared {
    fn default() -> Self {
        Self::new(PathBuf::from(BACKUP_DIR))
    }
}

impl std::fmt::Debug for BackupShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackupShared")
            .field("dir", &self.inner.dir)
            .field("ready", &self.inner.ctx.initialized())
            .finish()
    }
}

/// Esegue `f`, che fa I/O bloccante (cifratura, file), senza fermare gli
/// altri task: sul runtime multi-thread passa il thread a `block_in_place`.
pub(crate) fn blocking<T>(f: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(f)
        }
        _ => f(),
    }
}

// ---------------------------------------------------------------- lucchetto

/// Errore del lucchetto.
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("backup o ripristino già in corso")]
    Busy,
    #[error("lucchetto dei backup non disponibile: {0}")]
    Io(#[from] io::Error),
}

/// Lucchetto di file (`flock` esclusivo su `backups/.lock`): un solo
/// backup o ripristino alla volta, anche fra processi diversi. Si rilascia
/// quando il valore esce di scena.
#[derive(Debug)]
pub struct BackupLock {
    _file: File,
}

impl BackupLock {
    /// Prova a prendere il lucchetto senza aspettare.
    pub fn try_acquire(dir: &Path) -> Result<BackupLock, LockError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(dir.join(LOCK_FILE))?;
        match rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(BackupLock { _file: file }),
            Err(rustix::io::Errno::WOULDBLOCK) => Err(LockError::Busy),
            Err(e) => Err(LockError::Io(e.into())),
        }
    }
}

// ------------------------------------------------------------------ backup

/// Backup scritto e verificato.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedBackup {
    pub name: String,
    pub size: u64,
}

/// Esegue un backup completo: lucchetto, cancellazione dei `.part` rimasti,
/// controllo dello spazio, database e file, verifica, rotazione dei
/// pianificati ed esito in `platform_config`.
pub async fn run_backup(ctx: &BackupCtx, kind: BackupKind) -> Result<FinishedBackup, BackupError> {
    let lock = BackupLock::try_acquire(&ctx.dir)?;
    let result = run_backup_locked(ctx, kind, &lock, None).await;
    drop(lock);
    result
}

/// Backup prenotato: il lucchetto è preso e il nome scelto, così chi lo
/// avvia in un task può rispondere subito con il nome (o con «già in
/// corso»). Il lucchetto si rilascia alla fine di [`ReservedBackup::run`] o
/// se il valore esce di scena senza partire.
#[derive(Debug)]
pub struct ReservedBackup {
    lock: BackupLock,
    kind: BackupKind,
    name: String,
}

impl ReservedBackup {
    /// Nome del file che il backup scriverà.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Esegue il backup prenotato (come [`run_backup`]).
    pub async fn run(self, ctx: &BackupCtx) -> Result<FinishedBackup, BackupError> {
        let result = run_backup_locked(ctx, self.kind, &self.lock, Some(self.name)).await;
        drop(self.lock);
        result
    }
}

/// Prende il lucchetto e sceglie il nome di un backup, senza scriverlo.
pub async fn reserve_backup(
    ctx: &BackupCtx,
    kind: BackupKind,
) -> Result<ReservedBackup, BackupError> {
    let lock = BackupLock::try_acquire(&ctx.dir)?;
    let name = unique_name(ctx, kind).await;
    Ok(ReservedBackup { lock, kind, name })
}

/// Backup con il lucchetto già preso dal chiamante; registra l'esito.
async fn run_backup_locked(
    ctx: &BackupCtx,
    kind: BackupKind,
    _lock: &BackupLock,
    name: Option<String>,
) -> Result<FinishedBackup, BackupError> {
    let started = jiff::Timestamp::now();
    let clock = Instant::now();
    let result = write_backup(ctx, kind, started, name).await;
    let outcome = Outcome {
        at: started,
        riuscito: result.is_ok(),
        durata_ms: u64::try_from(clock.elapsed().as_millis()).unwrap_or(u64::MAX),
        dimensione: result.as_ref().ok().map(|done| done.size),
        file: result.as_ref().ok().map(|done| done.name.clone()),
        errore: result.as_ref().err().map(ToString::to_string),
    };
    if let Err(error) = settings::record_outcome(&ctx.mongo.control(), &outcome).await {
        tracing::warn!("esito del backup non registrato: {error}");
    }
    match &result {
        Ok(done) => tracing::info!(file = %done.name, dimensione = done.size, "backup riuscito"),
        Err(error) => tracing::error!("backup fallito: {error}"),
    }
    result
}

/// Cancella i file temporanei lasciati da un backup interrotto.
fn remove_leftovers(dir: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.ends_with(".yggbak.part") || name.ends_with(".yggbak.json.part") {
            tracing::info!(
                file = name,
                "file temporaneo di un backup interrotto cancellato"
            );
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// Nomi validi dei backup nella cartella, dal più recente.
fn backup_names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| is_valid_name(name))
        .collect();
    // Prefisso e data a lunghezza fissa: l'ordine dei nomi è quello del tempo.
    names.sort_by(|a, b| b.cmp(a));
    Ok(names)
}

/// Spazio libero nel file system di `dir`, in byte; `override_free` (per le
/// prove) prende il posto della misura. Usato anche dalla libreria dei
/// firmware.
pub(crate) fn free_space(dir: &Path, override_free: Option<u64>) -> io::Result<u64> {
    if let Some(free) = override_free {
        return Ok(free);
    }
    let stat = rustix::fs::statvfs(dir).map_err(io::Error::from)?;
    Ok(stat.f_bavail.saturating_mul(stat.f_frsize))
}

/// Il doppio dell'ultimo backup, o 100 MiB se non ce n'è uno.
fn check_space(ctx: &BackupCtx) -> Result<(), BackupError> {
    let last = backup_names(&ctx.dir)?
        .first()
        .and_then(|name| std::fs::metadata(ctx.dir.join(name)).ok())
        .map(|meta| meta.len());
    let need = last.map_or(MIN_FREE_WITHOUT_BACKUPS, |size| size.saturating_mul(2));
    let free = free_space(&ctx.dir, ctx.free_space_override)?;
    if free < need {
        return Err(BackupError::NoSpace { need, free });
    }
    Ok(())
}

/// Nome libero per il backup: se esiste già (stesso secondo) si aspetta il
/// secondo dopo.
async fn unique_name(ctx: &BackupCtx, kind: BackupKind) -> String {
    let mut name = file_name(kind, jiff::Timestamp::now());
    for _ in 0..3 {
        if !ctx.dir.join(&name).exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
        name = file_name(kind, jiff::Timestamp::now());
    }
    name
}

async fn write_backup(
    ctx: &BackupCtx,
    kind: BackupKind,
    started: jiff::Timestamp,
    name: Option<String>,
) -> Result<FinishedBackup, BackupError> {
    blocking(|| remove_leftovers(&ctx.dir))?;
    check_space(ctx)?;
    let (backup_settings, _) = settings::load(&ctx.mongo.control())
        .await
        .map_err(|e| BackupError::Settings(e.to_string()))?;
    let name = match name {
        Some(name) => name,
        None => unique_name(ctx, kind).await,
    };
    let mut writer = ArchiveWriter::create(&ctx.dir, &name, ctx.keys.recipient())?;
    let part = ctx.dir.join(format!("{name}.part"));

    // Il backup «prima del ripristino» contiene sempre le segreterie: il
    // ritorno indietro deve poter rimettere i messaggi di adesso anche se le
    // impostazioni le escludono e il backup ripristinato le contiene.
    let voicemail = kind == BackupKind::PreRestore || backup_settings.includi_segreterie;
    let filled = fill(ctx, &mut writer, voicemail).await;
    let databases = match filled {
        Ok(databases) => databases,
        Err(error) => {
            drop(writer);
            let _ = std::fs::remove_file(&part);
            return Err(error);
        }
    };
    let manifest = Manifest {
        formato: FORMAT,
        versione: env!("CARGO_PKG_VERSION").to_string(),
        creato: started,
        tipo: kind,
        segreterie: voicemail,
        databases,
        members: Vec::new(),
    };
    let finished = match blocking(|| writer.finish(manifest)) {
        Ok(finished) => finished,
        Err(error) => {
            let _ = std::fs::remove_file(&part);
            return Err(error.into());
        }
    };
    // §5.5: si rilegge, si decifra, si controllano impronte e documenti.
    if let Err(error) = blocking(|| check_written(&finished.path, &ctx.keys, &finished.manifest)) {
        let _ = std::fs::remove_file(&finished.path);
        let _ = std::fs::remove_file(summary_path(&ctx.dir, &name));
        return Err(BackupError::Verify(error.to_string()));
    }
    if kind == BackupKind::Scheduled {
        rotate(&ctx.dir, &ctx.mongo).await;
    }
    Ok(FinishedBackup {
        name,
        size: finished.size,
    })
}

/// Riempie l'archivio: database di controllo, database dei tenant, audio e
/// (se richiesto) segreterie. Restituisce le voci dei database.
async fn fill(
    ctx: &BackupCtx,
    writer: &mut ArchiveWriter,
    voicemail: bool,
) -> Result<Vec<DbEntry>, BackupError> {
    let mut databases = vec![dump_one(&ctx.mongo.control(), DbKind::Control, None, writer).await?];
    let slugs = yggdrasil_db::list_tenant_slugs(&ctx.mongo).await?;
    for slug in &slugs {
        let parsed = TenantSlug::parse(slug)?;
        let db = ctx.mongo.tenant(&parsed);
        databases.push(dump_one(&db, DbKind::Tenant, Some(slug.clone()), writer).await?);
    }
    blocking(|| super::vault::add_key(writer, &ctx.vault_dir))?;
    for slug in &slugs {
        let sounds = ctx.sounds_dir(slug);
        blocking(|| add_tree(writer, &sounds, &format!("files/sounds/{slug}")))?;
        if voicemail {
            let spool = ctx.voicemail_dir(slug);
            blocking(|| add_tree(writer, &spool, &format!("files/voicemail/{slug}")))?;
        }
    }
    Ok(databases)
}

/// Dump di un database nell'archivio: i blocchi dello stesso membro si
/// concatenano in memoria e diventano un membro solo.
async fn dump_one(
    db: &mongodb::Database,
    kind: DbKind,
    tenant: Option<String>,
    writer: &mut ArchiveWriter,
) -> Result<DbEntry, BackupError> {
    let mut pending: Option<(String, Vec<u8>)> = None;
    let collections = {
        let mut sink = |path: &str, bytes: Vec<u8>| -> Result<(), BackupDbError> {
            match &mut pending {
                Some((current, buffer)) if current == path => buffer.extend_from_slice(&bytes),
                _ => {
                    if let Some((done, buffer)) = pending.take() {
                        writer
                            .add_bytes(&done, &buffer)
                            .map_err(|e| BackupDbError::Sink(e.to_string()))?;
                    }
                    pending = Some((path.to_string(), bytes));
                }
            }
            Ok(())
        };
        dump_database(db, kind, &mut sink).await?
    };
    if let Some((done, buffer)) = pending.take() {
        writer.add_bytes(&done, &buffer)?;
    }
    Ok(DbEntry {
        name: db.name().to_string(),
        tenant,
        migrations: migrations_of(db).await?,
        collections,
    })
}

/// Aggiunge i file regolari sotto `root` come `<prefix>/<percorso relativo>`,
/// in ordine. Si saltano i nomi che iniziano con un punto (temporanei), i
/// collegamenti simbolici e i file spariti nel frattempo.
fn add_tree(writer: &mut ArchiveWriter, root: &Path, prefix: &str) -> Result<(), BackupError> {
    let mut entries = match std::fs::read_dir(root) {
        Ok(entries) => entries.collect::<Result<Vec<_>, _>>()?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let Ok(name) = entry.file_name().into_string() else {
            tracing::warn!(cartella = %root.display(), "file con nome non UTF-8 escluso dal backup");
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let member = format!("{prefix}/{name}");
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            add_tree(writer, &path, &member)?;
        } else if meta.is_file() {
            match writer.add_file(&member, &path) {
                Ok(()) => {}
                Err(ArchiveError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {
                    tracing::warn!(file = %path.display(), "file sparito durante il backup");
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(())
}

/// Percorso del riepilogo in chiaro di un backup.
fn summary_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.json"))
}

/// Conta i documenti BSON concatenati di un flusso.
fn count_documents(reader: &mut dyn Read) -> io::Result<u64> {
    let mut count = 0u64;
    loop {
        let mut len = [0u8; 4];
        let mut filled = 0;
        while filled < 4 {
            let n = reader.read(&mut len[filled..])?;
            if n == 0 {
                if filled == 0 {
                    return Ok(count);
                }
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            filled += n;
        }
        let len = u64::from(u32::from_le_bytes(len));
        if len < 5 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let skipped = io::copy(&mut reader.take(len - 4), &mut io::sink())?;
        if skipped != len - 4 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        count += 1;
    }
}

/// Verifica completa del file scritto: impronte del manifesto (`verify`),
/// manifesto uguale a quello scritto e numero di documenti di ogni
/// collezione.
fn check_written(path: &Path, keys: &KeyRing, written: &Manifest) -> Result<(), BackupError> {
    let manifest = verify(path, keys)?;
    if manifest.databases != written.databases {
        return Err(BackupError::Verify(
            "il manifesto riletto non coincide".into(),
        ));
    }
    let expected: HashMap<String, u64> = manifest
        .databases
        .iter()
        .flat_map(|db| {
            db.collections
                .iter()
                .filter(|c| !c.only_indexes)
                .map(move |c| (format!("mongo/{}/{}.bson", db.name, c.name), c.documents))
        })
        .collect();
    let mut seen = 0usize;
    for_each_member(path, keys, &manifest, |member, reader| {
        if let Some(documents) = expected.get(member) {
            let found = count_documents(reader).map_err(|_| ArchiveError::Corrupt {
                member: member.to_string(),
            })?;
            if found != *documents {
                return Err(ArchiveError::Corrupt {
                    member: member.to_string(),
                });
            }
            seen += 1;
        }
        Ok(())
    })?;
    if seen != expected.len() {
        return Err(BackupError::Verify(
            "collezioni mancanti nell'archivio".into(),
        ));
    }
    Ok(())
}

/// Tiene solo gli ultimi `conserva` backup pianificati.
async fn rotate(dir: &Path, mongo: &MongoContext) {
    let keep = match settings::load(&mongo.control()).await {
        Ok((settings, _)) => settings.conserva as usize,
        Err(error) => {
            tracing::warn!("rotazione dei backup saltata: {error}");
            return;
        }
    };
    let names = match backup_names(dir) {
        Ok(names) => names,
        Err(error) => {
            tracing::warn!("rotazione dei backup saltata: {error}");
            return;
        }
    };
    let scheduled = names
        .iter()
        .filter(|name| name.ends_with("-pianificato.yggbak"));
    for old in scheduled.skip(keep.max(1)) {
        match delete_backup(dir, old) {
            Ok(()) => tracing::info!(file = %old, "backup pianificato vecchio cancellato"),
            Err(error) => tracing::warn!(file = %old, "backup vecchio non cancellato: {error}"),
        }
    }
}

// ------------------------------------------------------- elenco e cancellazione

/// Un backup della cartella.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing {
    pub name: String,
    /// Dal riepilogo in chiaro o, se manca, dal manifesto decifrato.
    pub summary: Option<Summary>,
    /// Falso se il riepilogo manca e il file non si decifra.
    pub leggibile: bool,
}

fn read_summary(dir: &Path, name: &str) -> Option<Summary> {
    let bytes = std::fs::read(summary_path(dir, name)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Elenca i backup con nome valido, dal più recente. Senza riepilogo il file
/// si decifra; se non si apre è `leggibile: false`.
pub fn list_backups(dir: &Path, keys: &KeyRing) -> Vec<Listing> {
    let names = match backup_names(dir) {
        Ok(names) => names,
        Err(error) => {
            tracing::warn!("elenco dei backup non letto: {error}");
            return Vec::new();
        }
    };
    names
        .into_iter()
        .map(|name| {
            if let Some(summary) = read_summary(dir, &name) {
                return Listing {
                    name,
                    summary: Some(summary),
                    leggibile: true,
                };
            }
            let path = dir.join(&name);
            match blocking(|| verify(&path, keys)) {
                Ok(manifest) => {
                    let dimensione = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    Listing {
                        summary: Some(Summary {
                            tipo: manifest.tipo,
                            creato: manifest.creato,
                            versione: manifest.versione,
                            dimensione,
                            tenants: manifest
                                .databases
                                .iter()
                                .filter_map(|d| d.tenant.clone())
                                .collect(),
                            segreterie: manifest.segreterie,
                        }),
                        name,
                        leggibile: true,
                    }
                }
                Err(error) => {
                    tracing::warn!(file = %name, "backup illeggibile: {error}");
                    Listing {
                        name,
                        summary: None,
                        leggibile: false,
                    }
                }
            }
        })
        .collect()
}

/// Cancella un backup e il suo riepilogo.
pub fn delete_backup(dir: &Path, name: &str) -> Result<(), BackupError> {
    if !is_valid_name(name) {
        return Err(BackupError::InvalidName);
    }
    match std::fs::remove_file(dir.join(name)) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(BackupError::NotFound),
        Err(e) => return Err(e.into()),
    }
    match std::fs::remove_file(summary_path(dir, name)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

// --------------------------------------------------------------- ripristino

/// Futuro restituito da [`Regenerate::regenerate_after_restore`].
pub type RegenFuture<'a> = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;

/// Migrazioni del tenant, rigenerazione della configurazione di Asterisk e
/// reload, dopo lo scambio dei dati. Gli hash dei PIN del tenant sono già
/// vuoti: l'import da `voicemail.conf` non tocca le sue caselle.
pub trait Regenerate: Send + Sync {
    fn regenerate_after_restore<'a>(&'a self, slug: &'a str) -> RegenFuture<'a>;

    /// Il portafoglio del servizio in esecuzione, se c'è: il ripristino gli
    /// consegna la chiave dell'archivio quando la macchina non ne ha una.
    fn vault(&self) -> Option<&yggdrasil_vault::Vault> {
        None
    }
}

impl Regenerate for crate::tenant::AppState {
    fn vault(&self) -> Option<&yggdrasil_vault::Vault> {
        Some(&self.vault)
    }

    fn regenerate_after_restore<'a>(&'a self, slug: &'a str) -> RegenFuture<'a> {
        Box::pin(async move {
            let parsed = TenantSlug::parse(slug).map_err(|e| e.to_string())?;
            let db = self.mongo.tenant(&parsed);
            for set in crate::tenant_migrations::TENANT_MIGRATIONS {
                yggdrasil_db::apply_pending(&db, set)
                    .await
                    .map_err(|e| format!("migrazioni del tenant: {e}"))?;
            }
            crate::services::regenerate_and_reload(self)
                .await
                .map_err(|_| "rigenerazione della configurazione di Asterisk fallita".to_string())
        })
    }
}

/// Esito di un ripristino riuscito.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreReport {
    /// Backup «prima del ripristino» fatto all'inizio.
    pub safety_backup: String,
    /// Avvisi per l'amministratore: il ripristino è riuscito, ma qualcosa va
    /// sistemato (per esempio [`TLS_OFF_WARNING`]).
    pub warnings: Vec<String>,
    /// Segreti del portafoglio che la chiave dell'archivio non decifra: sono
    /// rimasti com'erano (spec §10).
    pub vault_undecryptable: u64,
}

/// Avviso del ripristino di un tenant che usa il SIP cifrato su una
/// piattaforma che lo ha spento (spec del SIP su TLS, §7.6): la generazione
/// degrada e `check-security` dà errore.
pub const TLS_OFF_WARNING: &str = "Il tenant usa il SIP cifrato ma la piattaforma lo ha spento";

/// Avvisi del ripristino riuscito di `slug`. Una lettura fallita resta nel
/// log: il ripristino è già fatto.
async fn restore_warnings(ctx: &BackupCtx, slug: &TenantSlug) -> Vec<String> {
    let control = ctx.mongo.control();
    let enabled = match yggdrasil_telephony::sip_tls::load_sip_tls(&control).await {
        Ok(config) => config.enabled,
        Err(error) => {
            tracing::warn!("ripristino: stato del SIP cifrato non letto: {error}");
            return Vec::new();
        }
    };
    if enabled {
        return Vec::new();
    }
    match yggdrasil_telephony::sip_tls::tls_references(control.client()).await {
        Ok(references) if references.iter().any(|r| r.tenant == slug.as_str()) => {
            tracing::warn!(tenant = slug.as_str(), "{TLS_OFF_WARNING}");
            vec![TLS_OFF_WARNING.to_string()]
        }
        Ok(_) => Vec::new(),
        Err(error) => {
            tracing::warn!("ripristino: usi del SIP cifrato non letti: {error}");
            Vec::new()
        }
    }
}

/// Dati di un backup pronti per lo scambio: collezioni nel database
/// temporaneo, file nelle cartelle di appoggio.
struct Staged {
    /// Collezioni del tenant nel backup.
    collections: Vec<String>,
    /// Collezioni escluse dal backup, di cui si ricreano solo gli indici.
    index_only: Vec<CollectionEntry>,
    /// Documento del tenant in `tenants` del backup, per crearlo se manca.
    tenant_doc: Option<TenantDocument>,
    /// Le segreterie sono nel backup (e quindi si scambiano).
    voicemail: bool,
    /// Contenuto di `vault/master.key` dell'archivio, solo in memoria.
    vault_key: Option<zeroize::Zeroizing<Vec<u8>>>,
}

/// Riconcilia la chiave del portafoglio dell'archivio con quella della
/// macchina (spec §10) dopo un ripristino riuscito. Un errore non annulla il
/// ripristino: va negli avvisi, senza segreti.
async fn restore_vault(
    ctx: &BackupCtx,
    regen: &dyn Regenerate,
    slug: &TenantSlug,
    archive_key: Option<zeroize::Zeroizing<Vec<u8>>>,
    warnings: &mut Vec<String>,
) -> u64 {
    // La chiave dell'archivio resta in memoria: non tocca mai il disco.
    let Some(archive_key) = archive_key else {
        return 0;
    };
    let archive_key = match yggdrasil_vault::keyfile::parse_key(&archive_key) {
        Ok(key) => key,
        Err(_) => {
            tracing::error!(
                tenant = slug.as_str(),
                "ripristino del portafoglio: chiave dell'archivio non valida"
            );
            warnings.push(
                "Portafoglio credenziali non riconciliato: la chiave nell'archivio non è valida"
                    .to_string(),
            );
            return 0;
        }
    };
    let local = match regen.vault() {
        Some(vault) => vault.key_path().to_path_buf(),
        None => yggdrasil_vault::keyfile::key_path(&ctx.vault_dir),
    };
    let slugs = [slug.as_str().to_string()];
    match super::vault::reconcile(
        &ctx.mongo,
        &slugs,
        &archive_key,
        &local,
        regen.vault(),
        warnings,
    )
    .await
    {
        Ok(0) => 0,
        Ok(count) => {
            warnings.push(super::vault::undecryptable_message(count));
            count
        }
        Err(error) => {
            tracing::error!(
                tenant = slug.as_str(),
                "ripristino del portafoglio: {error}"
            );
            warnings.push(format!("Portafoglio credenziali non riconciliato: {error}"));
            0
        }
    }
}

/// Database temporaneo del ripristino: `tenant_<slug>__ripristino`.
fn temp_db_name(ctx: &BackupCtx, slug: &TenantSlug) -> String {
    format!("{}{TEMP_DB_SUFFIX}", ctx.mongo.tenant(slug).name())
}

/// Cartella di appoggio accanto a `target`: `.<nome><suffisso>`.
fn sibling(target: &Path, suffix: &str) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    target.with_file_name(format!(".{name}{suffix}"))
}

pub(crate) fn remove_dir_if_exists(path: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Scrive un membro in un file nuovo sotto `root`.
pub(crate) fn extract_to(root: &Path, rel: &str, reader: &mut dyn Read) -> io::Result<()> {
    let dest = root.join(rel);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest)?;
    io::copy(reader, &mut file)?;
    file.sync_all()
}

/// Passo 4: database temporaneo e cartelle di appoggio. Non tocca il tenant.
async fn stage(
    ctx: &BackupCtx,
    path: &Path,
    manifest: &Manifest,
    slug: &TenantSlug,
) -> Result<Staged, String> {
    let entry = manifest
        .databases
        .iter()
        .find(|d| d.tenant.as_deref() == Some(slug.as_str()))
        .ok_or_else(|| RestoreError::TenantNotInBackup.to_string())?;
    let client = ctx.mongo.control().client().clone();
    let temp_name = temp_db_name(ctx, slug);
    drop_temp_database(&client, &temp_name)
        .await
        .map_err(|e| e.to_string())?;

    let sounds = sibling(&ctx.sounds_dir(slug.as_str()), STAGING_SUFFIX);
    let voicemail = sibling(&ctx.voicemail_dir(slug.as_str()), STAGING_SUFFIX);
    let db_prefix = format!("mongo/{}/", entry.name);
    let tenants_member = "mongo/yggdrasil_control/tenants.bson";
    let sounds_prefix = format!("files/sounds/{}/", slug.as_str());
    let voicemail_prefix = format!("files/voicemail/{}/", slug.as_str());
    let mut vault_key: Option<zeroize::Zeroizing<Vec<u8>>> = None;

    let mut collections: HashMap<String, Vec<u8>> = HashMap::new();
    let mut tenants_bytes: Vec<u8> = Vec::new();
    blocking(|| -> Result<(), String> {
        remove_dir_if_exists(&sounds).map_err(|e| e.to_string())?;
        remove_dir_if_exists(&voicemail).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&sounds).map_err(|e| e.to_string())?;
        if manifest.segreterie {
            std::fs::create_dir_all(&voicemail).map_err(|e| e.to_string())?;
        }
        // Il contratto di `for_each_member`: nulla è definitivo finché non
        // ritorna `Ok` per tutto l'archivio; qui si scrive solo in appoggio.
        for_each_member(path, &ctx.keys, manifest, |member, reader| {
            if let Some(rest) = member.strip_prefix(&db_prefix) {
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes)?;
                if let Some(name) = rest.strip_suffix(".bson") {
                    collections.insert(name.to_string(), bytes);
                }
            } else if member == tenants_member {
                reader.read_to_end(&mut tenants_bytes)?;
            } else if member == super::vault::KEY_MEMBER {
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes)?;
                vault_key = Some(zeroize::Zeroizing::new(bytes));
            } else if let Some(rel) = member.strip_prefix(&sounds_prefix) {
                extract_to(&sounds, rel, reader)?;
            } else if let Some(rel) = member.strip_prefix(&voicemail_prefix)
                && manifest.segreterie
            {
                extract_to(&voicemail, rel, reader)?;
            }
            Ok(())
        })
        .map_err(|e| e.to_string())
    })?;

    let temp = client.database(&temp_name);
    for collection in entry.collections.iter().filter(|c| !c.only_indexes) {
        let bytes = collections
            .remove(&collection.name)
            .ok_or_else(|| format!("collezione {} assente dall'archivio", collection.name))?;
        write_collection(&temp, collection, &mut io::Cursor::new(bytes))
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(Staged {
        collections: entry
            .collections
            .iter()
            .filter(|c| !c.only_indexes)
            .map(|c| c.name.clone())
            .collect(),
        index_only: entry
            .collections
            .iter()
            .filter(|c| c.only_indexes)
            .cloned()
            .collect(),
        tenant_doc: tenant_document(&tenants_bytes, slug.as_str()),
        voicemail: manifest.segreterie,
        vault_key,
    })
}

/// Il documento del tenant fra i documenti BSON concatenati di `tenants`.
fn tenant_document(bytes: &[u8], slug: &str) -> Option<TenantDocument> {
    let mut rest = bytes;
    while rest.len() >= 4 {
        let len = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        if len < 5 || len > rest.len() {
            return None;
        }
        let (one, tail) = rest.split_at(len);
        rest = tail;
        let Ok(raw) = RawDocumentBuf::from_bytes(one.to_vec()) else {
            return None;
        };
        let Ok(document) = raw.to_document() else {
            continue;
        };
        if document.get_str("_id") == Ok(slug) {
            return mongodb::bson::from_document(document).ok();
        }
    }
    None
}

/// Sostituisce `target` con `staged`; la versione di prima resta in
/// `.<nome>.prima` fino alla pulizia finale.
fn swap_dir(target: &Path, staged: &Path) -> io::Result<()> {
    let aside = sibling(target, ASIDE_SUFFIX);
    remove_dir_if_exists(&aside)?;
    match std::fs::rename(target, &aside) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
        }
        Err(e) => return Err(e),
    }
    std::fs::rename(staged, target)
}

/// Passi 5-8 fino al rilascio del lucchetto della generazione (che tiene il
/// chiamante): tenant sospeso (o creato sospeso), scambio delle collezioni e
/// dei file, hash dei PIN svuotati, tenant di nuovo nello stato `final_status`
/// (quello che aveva prima del ripristino). Errore: il tenant può essere
/// rimasto sospeso e a metà.
async fn swap(
    ctx: &BackupCtx,
    staged: &Staged,
    slug: &TenantSlug,
    final_status: TenantStatus,
) -> Result<(), String> {
    let mongo = &ctx.mongo;
    let suspended = set_tenant_status(mongo, slug, TenantStatus::Active, TenantStatus::Suspended)
        .await
        .map_err(|e| e.to_string())?
        || set_tenant_status(
            mongo,
            slug,
            TenantStatus::Suspended,
            TenantStatus::Suspended,
        )
        .await
        .map_err(|e| e.to_string())?;
    if !suspended {
        if yggdrasil_db::get_tenant(mongo, slug)
            .await
            .map_err(|e| e.to_string())?
            .is_some()
        {
            return Err("il tenant è in provisioning: ripristino rifiutato".into());
        }
        // Tenant nel backup ma non nel sistema: si crea, sospeso.
        let mut document = staged.tenant_doc.clone().unwrap_or(TenantDocument {
            slug: slug.as_str().to_string(),
            display_name: slug.as_str().to_string(),
            status: TenantStatus::Suspended,
            created_at: mongodb::bson::DateTime::now(),
        });
        document.slug = slug.as_str().to_string();
        document.status = TenantStatus::Suspended;
        mongo
            .control()
            .collection::<TenantDocument>("tenants")
            .insert_one(document)
            .await
            .map_err(|e| e.to_string())?;
    }

    let client = mongo.control().client().clone();
    let temp_name = temp_db_name(ctx, slug);
    let target_name = mongo.tenant(slug).name().to_string();
    for (index, name) in staged.collections.iter().enumerate() {
        injected(ctx, FailPoint::CollectionSwap(index))?;
        swap_collection(&client, &temp_name, &target_name, name)
            .await
            .map_err(|e| format!("scambio della collezione {name}: {e}"))?;
    }
    let target_db = mongo.tenant(slug);
    for collection in &staged.index_only {
        ensure_indexes(&target_db, collection)
            .await
            .map_err(|e| format!("indici di {}: {e}", collection.name))?;
    }

    let sounds = ctx.sounds_dir(slug.as_str());
    let voicemail = ctx.voicemail_dir(slug.as_str());
    let voicemail_staged = staged.voicemail;
    blocking(|| swap_dir(&sounds, &sibling(&sounds, STAGING_SUFFIX)))
        .map_err(|e| format!("scambio degli audio: {e}"))?;
    injected(ctx, FailPoint::FileSwap)?;
    if voicemail_staged {
        blocking(|| swap_dir(&voicemail, &sibling(&voicemail, STAGING_SUFFIX)))
            .map_err(|e| format!("scambio delle segreterie: {e}"))?;
    }

    // §7.4: senza hash l'import da `voicemail.conf` non tocca le caselle del
    // tenant, che restano quelle del backup.
    mongo
        .tenant(slug)
        .collection::<Document>(yggdrasil_telephony::voicemail::VOICEMAIL_WRITTEN_PINS_COLLECTION)
        .delete_many(doc! {})
        .await
        .map_err(|e| e.to_string())?;

    if !set_tenant_status(mongo, slug, TenantStatus::Suspended, final_status)
        .await
        .map_err(|e| e.to_string())?
    {
        return Err("il tenant non era più sospeso".into());
    }
    Ok(())
}

/// Passi 8 (dopo il lucchetto) e 9: migrazioni, rigenerazione e reload,
/// sessioni web invalidate.
async fn after_swap(
    ctx: &BackupCtx,
    regen: &dyn Regenerate,
    slug: &TenantSlug,
) -> Result<(), String> {
    regen.regenerate_after_restore(slug.as_str()).await?;
    yggdrasil_auth::session::delete_all_sessions(&ctx.mongo.tenant(slug))
        .await
        .map_err(|e| format!("sessioni web non invalidate: {e}"))?;
    Ok(())
}

/// Passo 10 e pulizia: database temporaneo e cartelle di appoggio.
async fn cleanup(ctx: &BackupCtx, slug: &TenantSlug) {
    let client = ctx.mongo.control().client().clone();
    if let Err(error) = drop_temp_database(&client, &temp_db_name(ctx, slug)).await {
        tracing::warn!("database temporaneo del ripristino non cancellato: {error}");
    }
    for target in [
        ctx.sounds_dir(slug.as_str()),
        ctx.voicemail_dir(slug.as_str()),
    ] {
        for suffix in [STAGING_SUFFIX, ASIDE_SUFFIX] {
            if let Err(error) = remove_dir_if_exists(&sibling(&target, suffix)) {
                tracing::warn!("cartella di appoggio del ripristino non cancellata: {error}");
            }
        }
    }
}

/// Lucchetto della generazione della configurazione di Asterisk.
type GenerationGuard = tokio::sync::MutexGuard<'static, ()>;

/// Dove si è fermato un ripristino.
enum ApplyError {
    /// Prima di sospendere il tenant: nulla è cambiato.
    Untouched(String),
    /// Dopo: il tenant va riportato com'era. Se lo scambio si è fermato a
    /// metà il tenant è ancora sospeso e il lucchetto della generazione
    /// resta preso, per il ritorno indietro.
    Touched(String, Option<GenerationGuard>),
}

/// Passi 4-9 con un file già verificato. `held`: il lucchetto della
/// generazione, se il chiamante lo tiene già (ritorno indietro con il
/// tenant ancora sospeso). `final_status`: lo stato da rimettere alla fine.
async fn apply(
    ctx: &BackupCtx,
    regen: &dyn Regenerate,
    path: &Path,
    manifest: &Manifest,
    slug: &TenantSlug,
    held: Option<GenerationGuard>,
    final_status: TenantStatus,
) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, ApplyError> {
    let mut staged = match stage(ctx, path, manifest, slug).await {
        Ok(staged) => staged,
        // Con il lucchetto già preso il tenant è a metà: non è «intatto».
        Err(cause) if held.is_some() => return Err(ApplyError::Touched(cause, held)),
        Err(cause) => return Err(ApplyError::Untouched(cause)),
    };
    // Nessuna rigenerazione mentre il tenant è sospeso: lo toglierebbe
    // dalla configurazione di Asterisk.
    let generation = match held {
        Some(guard) => guard,
        None => yggdrasil_telephony::config_gen::lock_generation().await,
    };
    if let Err(cause) = swap(ctx, &staged, slug, final_status).await {
        return Err(ApplyError::Touched(cause, Some(generation)));
    }
    drop(generation);
    after_swap(ctx, regen, slug)
        .await
        .map_err(|cause| ApplyError::Touched(cause, None))?;
    Ok(staged.vault_key.take())
}

/// Controlli sul manifesto prima di toccare qualsiasi cosa.
fn check_restorable(manifest: &Manifest, slug: &TenantSlug) -> Result<(), RestoreError> {
    let entry = manifest
        .databases
        .iter()
        .find(|d| d.tenant.as_deref() == Some(slug.as_str()))
        .ok_or(RestoreError::TenantNotInBackup)?;
    let unknown = unknown_migrations(&entry.migrations, &known_migrations());
    if !unknown.is_empty() {
        return Err(RestoreError::UnknownMigrations(unknown));
    }
    Ok(())
}

/// Ripristino a caldo di un tenant (§7.2): verifica del file, backup di
/// sicurezza, database temporaneo, scambio sotto il lucchetto della
/// generazione, rigenerazione e sessioni invalidate. Se un passo dopo la
/// sospensione fallisce, il tenant torna com'era dal backup di sicurezza.
pub async fn restore_tenant(
    ctx: &BackupCtx,
    regen: &dyn Regenerate,
    name: &str,
    slug: &str,
) -> Result<RestoreReport, RestoreError> {
    if !is_valid_name(name) {
        return Err(RestoreError::InvalidName);
    }
    let slug = TenantSlug::parse(slug).map_err(|_| RestoreError::InvalidSlug)?;
    let lock = BackupLock::try_acquire(&ctx.dir).map_err(|e| match e {
        LockError::Busy => RestoreError::Busy,
        LockError::Io(e) => RestoreError::Failed(e.to_string()),
    })?;
    let path = ctx.dir.join(name);
    if !path.is_file() {
        return Err(RestoreError::NotFound);
    }
    // Passo 3 (anticipato): il file si apre e torna tutto, prima del backup
    // di sicurezza e di qualsiasi modifica.
    let manifest = blocking(|| verify(&path, &ctx.keys))?;
    check_restorable(&manifest, &slug)?;
    // Stato di partenza: il ripristino (e il ritorno indietro) lo rimette
    // alla fine; un tenant sospeso dall'amministratore resta sospeso. Un
    // tenant assente si crea attivo.
    let initial = yggdrasil_db::get_tenant(&ctx.mongo, &slug)
        .await
        .map_err(|e| RestoreError::Failed(e.to_string()))?
        .map(|tenant| tenant.status);
    let existed = initial.is_some();
    let final_status = match initial {
        Some(TenantStatus::Suspended) => TenantStatus::Suspended,
        _ => TenantStatus::Active,
    };

    // Passo 2: backup di sicurezza dell'intero sistema.
    let safety = run_backup_locked(ctx, BackupKind::PreRestore, &lock, None)
        .await
        .map_err(|e| match e {
            BackupError::NoSpace { need, free } => RestoreError::NoSpace { need, free },
            other => RestoreError::SafetyBackup(other.to_string()),
        })?
        .name;

    let result = apply(ctx, regen, &path, &manifest, &slug, None, final_status).await;
    let outcome = match result {
        Ok(archive_key) => {
            tracing::info!(tenant = slug.as_str(), file = name, "tenant ripristinato");
            let mut warnings = restore_warnings(ctx, &slug).await;
            let vault_undecryptable =
                restore_vault(ctx, regen, &slug, archive_key, &mut warnings).await;
            Ok(RestoreReport {
                safety_backup: safety,
                warnings,
                vault_undecryptable,
            })
        }
        Err(ApplyError::Untouched(cause)) => Err(RestoreError::Failed(cause)),
        Err(ApplyError::Touched(cause, held)) => {
            tracing::error!(
                tenant = slug.as_str(),
                file = name,
                "ripristino fallito, ritorno al backup di sicurezza: {cause}"
            );
            let rollback = RollBack {
                existed,
                final_status,
                held,
            };
            Err(roll_back(ctx, regen, &slug, rollback, cause, safety).await)
        }
    };
    cleanup(ctx, &slug).await;
    drop(lock);
    outcome
}

/// Cosa serve al ritorno indietro oltre al backup di sicurezza.
struct RollBack {
    /// Il tenant esisteva prima del ripristino.
    existed: bool,
    /// Stato del tenant prima del ripristino.
    final_status: TenantStatus,
    /// Lucchetto della generazione, se lo scambio si è fermato a metà.
    held: Option<GenerationGuard>,
}

/// Riporta il tenant com'era: dal backup di sicurezza con la stessa
/// procedura o, se prima non esisteva, togliendolo. Se non riesce lo lascia
/// sospeso.
async fn roll_back(
    ctx: &BackupCtx,
    regen: &dyn Regenerate,
    slug: &TenantSlug,
    rollback: RollBack,
    cause: String,
    safety_backup: String,
) -> RestoreError {
    let RollBack {
        existed,
        final_status,
        held,
    } = rollback;
    let result = if existed {
        let path = ctx.dir.join(&safety_backup);
        match blocking(|| verify(&path, &ctx.keys)) {
            Ok(manifest) => apply(ctx, regen, &path, &manifest, slug, held, final_status)
                .await
                .map(|_| ())
                .map_err(|e| match e {
                    ApplyError::Untouched(e) | ApplyError::Touched(e, _) => e,
                }),
            Err(e) => Err(e.to_string()),
        }
    } else {
        remove_new_tenant(ctx, slug, held).await
    };
    match result {
        Ok(()) => RestoreError::RolledBack {
            cause,
            safety_backup,
        },
        Err(rollback_error) => {
            tracing::error!(
                tenant = slug.as_str(),
                "ritorno al backup di sicurezza fallito: {rollback_error}"
            );
            // Lo stato può essere attivo (rigenerazione fallita): si sospende.
            if let Err(error) = set_tenant_status(
                &ctx.mongo,
                slug,
                TenantStatus::Active,
                TenantStatus::Suspended,
            )
            .await
            {
                tracing::error!("tenant non sospeso dopo il ripristino fallito: {error}");
            }
            RestoreError::StuckSuspended {
                cause,
                safety_backup,
            }
        }
    }
}

/// Toglie un tenant creato dal ripristino: documento e collezioni; le
/// cartelle dei file messe da parte dallo scambio tornano al loro posto.
async fn remove_new_tenant(
    ctx: &BackupCtx,
    slug: &TenantSlug,
    held: Option<GenerationGuard>,
) -> Result<(), String> {
    let _generation = match held {
        Some(guard) => guard,
        None => yggdrasil_telephony::config_gen::lock_generation().await,
    };
    let client = ctx.mongo.control().client().clone();
    drop_temp_database(&client, ctx.mongo.tenant(slug).name())
        .await
        .map_err(|e| e.to_string())?;
    ctx.mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .delete_one(doc! { "_id": slug.as_str() })
        .await
        .map_err(|e| e.to_string())?;
    // Una cartella senza la versione messa da parte resta: senza tenant non
    // è servita a nessuno, e non si sa se c'era già.
    for target in [
        ctx.sounds_dir(slug.as_str()),
        ctx.voicemail_dir(slug.as_str()),
    ] {
        let aside = sibling(&target, ASIDE_SUFFIX);
        if aside.exists() {
            remove_dir_if_exists(&target).map_err(|e| e.to_string())?;
            std::fs::rename(&aside, &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
