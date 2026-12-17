//! Riga di comando dei backup (§7.3 e §8.1 della spec): `yggdrasil backup`,
//! `yggdrasil backup chiave` e `yggdrasil restore`, il ripristino completo a
//! freddo con il servizio fermo.
//!
//! Uscite: 0 riuscito, 1 errore, 64 uso sbagliato (come `check-security`).

use std::collections::{BTreeSet, HashMap};
use std::fs::OpenOptions;
use std::io::{self, BufRead, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use age::secrecy::ExposeSecret;
use mongodb::Database;
use mongodb::bson::{Document, doc};
use yggdrasil_db::{MongoContext, TenantSlug};
use zeroize::Zeroizing;

use super::archive::{ArchiveError, KeyRing, for_each_member, verify};
use super::manifest::{BackupKind, DbEntry, Manifest, Summary};
use super::mongo::{
    drop_temp_database, ensure_indexes, known_migrations, swap_collection, unknown_migrations,
    write_collection,
};
use super::ops::{
    BACKUP_DIR, BackupCtx, BackupError, BackupLock, LockError, blocking, extract_to,
    remove_dir_if_exists, run_backup,
};
use super::settings::SETTINGS_ID;

/// Uscita di un comando riuscito.
pub const EXIT_OK: u8 = 0;
/// Uscita di un comando fallito.
pub const EXIT_ERROR: u8 = 1;
/// Uscita per argomenti sbagliati.
pub const EXIT_USAGE: u8 = 64;

/// Configurazione predefinita, come per il servizio.
const DEFAULT_CONFIG: &str = "/etc/yggdrasil/config.toml";
/// Suffisso dei database temporanei del ripristino completo.
const TEMP_DB_SUFFIX: &str = "__ripristino";
/// Cartella di appoggio dei file estratti, dentro la cartella dei backup.
const STAGING_DIR: &str = ".ripristino-completo";
/// Quanto aspettare il socket della TUI.
const SOCKET_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
/// Quanto aspettare MongoDB prima di dichiararlo irraggiungibile.
const MONGO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

const BACKUP_USAGE: &str = "Uso: yggdrasil backup [--config PERCORSO] [--uscita CARTELLA]\n     yggdrasil backup chiave [--config PERCORSO]";
const RESTORE_USAGE: &str =
    "Uso: yggdrasil restore FILE [--chiave FILE_IDENTITÀ] [--config PERCORSO] [--si]";

// ------------------------------------------------------------------ argomenti

/// Argomenti sbagliati: uscita 64.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct UsageError(pub String);

/// Comando `yggdrasil backup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupCommand {
    /// Backup manuale, copiato anche in `uscita` se c'è.
    Run {
        config: PathBuf,
        uscita: Option<PathBuf>,
    },
    /// Stampa l'identità privata (chiave di recupero).
    Key { config: PathBuf },
}

/// Argomenti di `yggdrasil restore`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreArgs {
    /// File di backup da ripristinare.
    pub file: PathBuf,
    /// File con l'identità che apre il backup; senza, le chiavi della
    /// cartella dei backup.
    pub chiave: Option<PathBuf>,
    pub config: PathBuf,
    /// Niente conferma interattiva (per gli script).
    pub si: bool,
}

fn value(iter: &mut std::slice::Iter<'_, String>, flag: &str) -> Result<PathBuf, UsageError> {
    iter.next()
        .map(PathBuf::from)
        .ok_or_else(|| UsageError(format!("{flag} richiede un percorso")))
}

/// Argomenti dopo la parola `backup`.
pub fn parse_backup_args(args: &[String]) -> Result<BackupCommand, UsageError> {
    let (key, rest) = match args.first().map(String::as_str) {
        Some("chiave") => (true, &args[1..]),
        _ => (false, args),
    };
    let mut config = PathBuf::from(DEFAULT_CONFIG);
    let mut uscita = None;
    let mut iter = rest.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--config" => config = value(&mut iter, "--config")?,
            "--uscita" if !key => uscita = Some(value(&mut iter, "--uscita")?),
            other => return Err(UsageError(format!("argomento sconosciuto: {other}"))),
        }
    }
    Ok(if key {
        BackupCommand::Key { config }
    } else {
        BackupCommand::Run { config, uscita }
    })
}

/// Argomenti dopo la parola `restore`.
pub fn parse_restore_args(args: &[String]) -> Result<RestoreArgs, UsageError> {
    let mut file: Option<PathBuf> = None;
    let mut chiave = None;
    let mut config = PathBuf::from(DEFAULT_CONFIG);
    let mut si = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--config" => config = value(&mut iter, "--config")?,
            "--chiave" => chiave = Some(value(&mut iter, "--chiave")?),
            "--si" => si = true,
            other if other.starts_with('-') => {
                return Err(UsageError(format!("argomento sconosciuto: {other}")));
            }
            other => {
                if file.is_some() {
                    return Err(UsageError(format!("argomento in più: {other}")));
                }
                file = Some(PathBuf::from(other));
            }
        }
    }
    let file = file.ok_or_else(|| UsageError("manca il file di backup".to_string()))?;
    Ok(RestoreArgs {
        file,
        chiave,
        config,
        si,
    })
}

// ---------------------------------------------------------------- utente

/// Errore se l'utente `euid` non è il proprietario di `dir`, con il comando
/// da usare (`runuser`, o `su` su Alpine).
pub fn check_owner_as(dir: &Path, euid: u32, command: &str, alpine: bool) -> Result<(), String> {
    let hint = if alpine {
        format!(
            "su -s /bin/sh yggdrasil -c {}",
            yggdrasil_tui::shell_quote(command)
        )
    } else {
        format!("runuser -u yggdrasil -- {command}")
    };
    let refuse = || {
        format!(
            "questo comando va eseguito come proprietario di {} (l'utente yggdrasil): {hint}",
            dir.display()
        )
    };
    match std::fs::metadata(dir) {
        Ok(meta) if meta.uid() == euid => Ok(()),
        Ok(_) => Err(refuse()),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Err(refuse()),
        // Backup interni spenti di default: su una macchina nuova la cartella
        // manca. La crea (0700) solo chi possiede la cartella padre.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let parent_owned = dir
                .parent()
                .and_then(|parent| std::fs::metadata(parent).ok())
                .is_some_and(|meta| meta.uid() == euid);
            if !parent_owned {
                return Err(refuse());
            }
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .map_err(|e| format!("cartella dei backup {} non creata: {e}", dir.display()))
        }
        Err(e) => Err(format!(
            "cartella dei backup {} non leggibile: {e}",
            dir.display()
        )),
    }
}

/// [`check_owner_as`] con l'utente effettivo del processo.
pub fn check_owner(dir: &Path, command: &str) -> Result<(), String> {
    let euid = rustix::process::geteuid().as_raw();
    let alpine = Path::new("/etc/alpine-release").exists();
    check_owner_as(dir, euid, command, alpine)
}

/// Il comando lanciato, pronto per la shell (`argv[0]` com'è: il binario
/// installato non è nel `PATH`).
fn launched_command() -> String {
    std::env::args()
        .map(|arg| yggdrasil_tui::shell_quote(&arg))
        .collect::<Vec<_>>()
        .join(" ")
}

// ------------------------------------------------------------------ backup

/// Backup manuale; con `uscita` il file si copia anche lì (0600) e si
/// verifica la copia. Restituisce il file da indicare e la dimensione.
pub async fn run_cli_backup(
    ctx: &BackupCtx,
    uscita: Option<&Path>,
) -> Result<(PathBuf, u64), BackupError> {
    let done = run_backup(ctx, BackupKind::Manual).await?;
    let source = ctx.dir.join(&done.name);
    let Some(out) = uscita else {
        return Ok((source, done.size));
    };
    let dest = out.join(&done.name);
    blocking(|| -> Result<(), BackupError> {
        let copied = copy_private(&source, &dest)
            .map_err(BackupError::from)
            .and_then(|()| verify(&dest, &ctx.keys).map(|_| ()).map_err(Into::into));
        if copied.is_err() {
            let _ = std::fs::remove_file(&dest);
        }
        copied
    })?;
    Ok((dest, done.size))
}

/// Copia `source` in un file nuovo 0600.
fn copy_private(source: &Path, dest: &Path) -> io::Result<()> {
    let mut input = std::fs::File::open(source)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dest)?;
    io::copy(&mut input, &mut output)?;
    output.sync_all()
}

// ------------------------------------------------------------- ripristino

/// Esito del ripristino completo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullRestoreReport {
    /// Database di tenant non presenti nel backup: restano, ma il loro
    /// tenant non è più registrato.
    pub orphan_tenant_dbs: Vec<String>,
    /// L'identità di `--chiave` è stata aggiunta in cima al file delle chiavi.
    pub identity_added: bool,
    /// Segreti del portafoglio che la chiave dell'archivio non decifra: sono
    /// rimasti com'erano (spec §10).
    pub vault_undecryptable: u64,
}

/// Errori del ripristino completo. Nessun segreto nei messaggi.
#[derive(Debug, thiserror::Error)]
pub enum FullRestoreError {
    #[error("configurazione non leggibile: {0}")]
    Config(String),
    #[error(
        "il servizio è acceso (risponde su {}): fermarlo prima del ripristino completo",
        .0.display()
    )]
    ServiceRunning(PathBuf),
    #[error("backup o ripristino già in corso")]
    Busy,
    #[error("file di backup non trovato: {}", .0.display())]
    NotFound(PathBuf),
    #[error("file della chiave non leggibile ({}): {message}", path.display())]
    Key { path: PathBuf, message: String },
    #[error("backup illeggibile: {0}")]
    Archive(#[from] ArchiveError),
    #[error(
        "il backup è di una versione più nuova: migrazioni sconosciute {}",
        .0.join(", ")
    )]
    UnknownMigrations(Vec<String>),
    #[error("ripristino annullato")]
    Cancelled,
    #[error("ripristino non riuscito, nulla è stato toccato: {0}")]
    Failed(String),
    #[error("ripristino completo interrotto a metà ({0}): ripetere il comando con lo stesso file")]
    Partial(String),
}

/// Vero se qualcuno ascolta sul socket della TUI (il servizio è acceso). Un
/// socket che non si può aprire per i permessi conta come acceso.
async fn service_answers(socket: &Path) -> bool {
    match tokio::time::timeout(SOCKET_TIMEOUT, tokio::net::UnixStream::connect(socket)).await {
        Ok(Ok(_)) => true,
        Ok(Err(e)) => e.kind() == io::ErrorKind::PermissionDenied,
        // Nessuna risposta in tempo: un processo c'è, ma bloccato.
        Err(_) => true,
    }
}

/// Le chiavi che aprono il backup e, con `--chiave`, l'identità usata.
fn open_backup(
    ctx: &BackupCtx,
    args: &RestoreArgs,
) -> Result<(Manifest, Option<KeyRing>, Option<String>), FullRestoreError> {
    let Some(key_path) = &args.chiave else {
        return Ok((blocking(|| verify(&args.file, &ctx.keys))?, None, None));
    };
    let text = std::fs::read_to_string(key_path).map_err(|e| FullRestoreError::Key {
        path: key_path.clone(),
        message: e.to_string(),
    })?;
    let ring = KeyRing::from_text(&text).map_err(|e| FullRestoreError::Key {
        path: key_path.clone(),
        message: e.to_string(),
    })?;
    for secret in ring.secrets() {
        let single = KeyRing::from_text(secret.expose_secret())?;
        match blocking(|| verify(&args.file, &single)) {
            Ok(manifest) => {
                let identity = secret.expose_secret().to_string();
                return Ok((manifest, Some(single), Some(identity)));
            }
            Err(ArchiveError::WrongKey) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(ArchiveError::WrongKey.into())
}

/// Il database del backup è il controllo o il DB del suo tenant: un backup
/// non può scrivere in altri database.
fn check_db_names(mongo: &MongoContext, manifest: &Manifest) -> Result<(), FullRestoreError> {
    let control = mongo.control().name().to_string();
    let mut has_control = false;
    for entry in &manifest.databases {
        let allowed = match &entry.tenant {
            None => {
                has_control |= entry.name == control;
                entry.name == control
            }
            Some(slug) => TenantSlug::parse(slug)
                .map(|slug| mongo.tenant(&slug).name() == entry.name)
                .unwrap_or(false),
        };
        if !allowed {
            return Err(FullRestoreError::Failed(format!(
                "database non ammesso nel backup: {}",
                entry.name
            )));
        }
    }
    if !has_control {
        return Err(FullRestoreError::Failed(
            "il backup non contiene il database di controllo".to_string(),
        ));
    }
    Ok(())
}

fn check_migrations(manifest: &Manifest) -> Result<(), FullRestoreError> {
    let known = known_migrations();
    let unknown: BTreeSet<String> = manifest
        .databases
        .iter()
        .flat_map(|entry| unknown_migrations(&entry.migrations, &known))
        .collect();
    if !unknown.is_empty() {
        return Err(FullRestoreError::UnknownMigrations(
            unknown.into_iter().collect(),
        ));
    }
    Ok(())
}

fn summary_of(manifest: &Manifest, file: &Path) -> Summary {
    Summary {
        tipo: manifest.tipo,
        creato: manifest.creato,
        versione: manifest.versione.clone(),
        dimensione: std::fs::metadata(file).map(|m| m.len()).unwrap_or(0),
        tenants: tenants_of(manifest),
        segreterie: manifest.segreterie,
    }
}

fn tenants_of(manifest: &Manifest) -> Vec<String> {
    manifest
        .databases
        .iter()
        .filter_map(|d| d.tenant.clone())
        .collect()
}

fn temp_name(entry: &DbEntry) -> String {
    format!("{}{TEMP_DB_SUFFIX}", entry.name)
}

/// Collezioni del backup (per database e collezione) e chiave del portafoglio.
type Members = (
    HashMap<(String, String), Vec<u8>>,
    Option<Zeroizing<Vec<u8>>>,
);

/// Collezioni del backup in memoria (per database e collezione) e file
/// estratti in `staging/sounds/<slug>/…` e `staging/voicemail/<slug>/…`.
fn read_members(
    path: &Path,
    keys: &KeyRing,
    manifest: &Manifest,
    staging: &Path,
) -> Result<Members, String> {
    let mut collections = HashMap::new();
    // La chiave del portafoglio dell'archivio resta in memoria (spec §10).
    let mut vault_key: Option<Zeroizing<Vec<u8>>> = None;
    remove_dir_if_exists(staging).map_err(|e| e.to_string())?;
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(staging)
        .map_err(|e| e.to_string())?;
    let tenants = tenants_of(manifest);
    // Il contratto di `for_each_member`: nulla è definitivo finché non
    // ritorna `Ok` per tutto l'archivio; qui si scrive solo in appoggio.
    for_each_member(path, keys, manifest, |member, reader| {
        if let Some(rest) = member.strip_prefix("mongo/")
            && let Some((db, file)) = rest.split_once('/')
            && let Some(name) = file.strip_suffix(".bson")
        {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes)?;
            collections.insert((db.to_string(), name.to_string()), bytes);
            return Ok(());
        }
        if member == super::vault::KEY_MEMBER {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes)?;
            vault_key = Some(Zeroizing::new(bytes));
            return Ok(());
        }
        for (prefix, kind) in [
            ("files/sounds/", "sounds"),
            ("files/voicemail/", "voicemail"),
        ] {
            if let Some(rest) = member.strip_prefix(prefix)
                && let Some((slug, rel)) = rest.split_once('/')
                && tenants.iter().any(|t| t == slug)
                && (kind == "sounds" || manifest.segreterie)
            {
                extract_to(&staging.join(kind).join(slug), rel, reader)?;
            }
        }
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    Ok((collections, vault_key))
}

/// Scrive ogni database del backup nel suo database temporaneo, con gli
/// indici.
async fn stage_databases(
    client: &mongodb::Client,
    manifest: &Manifest,
    mut collections: HashMap<(String, String), Vec<u8>>,
) -> Result<(), String> {
    for entry in &manifest.databases {
        let temp_name = temp_name(entry);
        drop_temp_database(client, &temp_name)
            .await
            .map_err(|e| e.to_string())?;
        let temp = client.database(&temp_name);
        for collection in entry.collections.iter().filter(|c| !c.only_indexes) {
            let bytes = collections
                .remove(&(entry.name.clone(), collection.name.clone()))
                .ok_or_else(|| {
                    format!(
                        "collezione {}.{} assente dall'archivio",
                        entry.name, collection.name
                    )
                })?;
            write_collection(&temp, collection, &mut io::Cursor::new(bytes))
                .await
                .map_err(|e| format!("{}.{}: {e}", entry.name, collection.name))?;
        }
    }
    Ok(())
}

/// Regole di `platform_config` per `_id` (§4.1), applicate alla copia
/// temporanea prima dello scambio: `asterisk` e `security_runtime` della
/// destinazione restano se ci sono; di `backup` si prendono le impostazioni
/// del backup ma `ultimo_esito` e `chiave_salvata` della destinazione.
async fn keep_target_platform_config(target: &Database, temp: &Database) -> Result<(), String> {
    let target = target.collection::<Document>("platform_config");
    let temp = temp.collection::<Document>("platform_config");
    for id in ["asterisk", "security_runtime"] {
        if let Some(document) = target
            .find_one(doc! { "_id": id })
            .await
            .map_err(|e| e.to_string())?
        {
            temp.replace_one(doc! { "_id": id }, document)
                .upsert(true)
                .await
                .map_err(|e| e.to_string())?;
        }
    }
    let state = target
        .find_one(doc! { "_id": SETTINGS_ID })
        .await
        .map_err(|e| e.to_string())?;
    let mut set = Document::new();
    let mut unset = Document::new();
    for field in ["chiave_salvata", "ultimo_esito"] {
        match state.as_ref().and_then(|d| d.get(field)) {
            Some(value) => {
                set.insert(field, value.clone());
            }
            None => {
                unset.insert(field, "");
            }
        }
    }
    let upsert = !set.is_empty();
    let mut update = Document::new();
    if !set.is_empty() {
        update.insert("$set", set);
    }
    if !unset.is_empty() {
        update.insert("$unset", unset);
    }
    temp.update_one(doc! { "_id": SETTINGS_ID }, update)
        .upsert(upsert)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Database `tenant_*` presenti ma non nel backup, in ordine.
async fn orphan_tenant_dbs(
    client: &mongodb::Client,
    manifest: &Manifest,
) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = client
        .list_database_names()
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|name| name.starts_with("tenant_") && !name.ends_with(TEMP_DB_SUFFIX))
        .filter(|name| !manifest.databases.iter().any(|d| &d.name == name))
        .collect();
    names.sort();
    Ok(names)
}

/// Cartella dei dati di Asterisk dopo la scrittura dei database: quella di
/// `platform_config` `asterisk` (della destinazione o, se mancava, del
/// backup), altrimenti quella del contesto.
async fn effective_data_dir(ctx: &BackupCtx) -> PathBuf {
    let found = ctx
        .mongo
        .control()
        .collection::<Document>("platform_config")
        .find_one(doc! { "_id": "asterisk" })
        .await;
    match found {
        Ok(Some(document)) => match document.get_str("data_dir") {
            Ok(dir) => PathBuf::from(dir),
            Err(_) => ctx.data_dir.clone(),
        },
        _ => ctx.data_dir.clone(),
    }
}

/// Sposta `from` in `to` (rinomina; copia se sono su file system diversi).
fn move_tree(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            copy_tree(from, to)?;
            std::fs::remove_dir_all(from)
        }
        Err(e) => Err(e),
    }
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Passo 4: le cartelle dei tenant del backup prendono il contenuto del
/// backup (audio sempre, segreterie se nel backup).
fn place_files(manifest: &Manifest, staging: &Path, data_dir: &Path) -> io::Result<()> {
    let sounds = yggdrasil_asterisk_supervisor::sounds_base_dir(data_dir);
    let spool = yggdrasil_asterisk_supervisor::voicemail_spool_dir(data_dir);
    for slug in tenants_of(manifest) {
        let mut targets = vec![(staging.join("sounds").join(&slug), sounds.join(&slug))];
        if manifest.segreterie {
            targets.push((
                staging.join("voicemail").join(&slug),
                spool.join(format!("tenant-{slug}")),
            ));
        }
        for (staged, target) in targets {
            remove_dir_if_exists(&target)?;
            if staged.exists() {
                move_tree(&staged, &target)?;
            }
        }
    }
    Ok(())
}

/// Ripristino completo a freddo (§7.3): rifiuta se il servizio risponde sul
/// socket della TUI; decifra e verifica; chiede conferma con il riepilogo;
/// scrive ogni database del backup (prima in un database temporaneo, poi
/// scambiando le collezioni) con le regole di `platform_config`; elenca i DB
/// dei tenant non nel backup senza cancellarli; scrive l'audit; estrae i
/// file; aggiunge in cima l'identità di `--chiave` se nuova; svuota gli hash
/// dei PIN dei tenant ripristinati.
pub async fn full_restore(
    ctx: &BackupCtx,
    args: &RestoreArgs,
    confirm: &mut dyn FnMut(&Summary) -> bool,
) -> Result<FullRestoreReport, FullRestoreError> {
    let config = crate::load_config(&args.config)
        .map_err(|e| FullRestoreError::Config(format!("{}: {e}", args.config.display())))?;
    if service_answers(&config.tui_socket).await {
        return Err(FullRestoreError::ServiceRunning(config.tui_socket));
    }
    let lock = BackupLock::try_acquire(&ctx.dir).map_err(|e| match e {
        LockError::Busy => FullRestoreError::Busy,
        LockError::Io(e) => FullRestoreError::Failed(e.to_string()),
    })?;
    if !args.file.is_file() {
        return Err(FullRestoreError::NotFound(args.file.clone()));
    }

    // Passo 1: decifratura e verifica completa.
    let (manifest, own_keys, identity) = open_backup(ctx, args)?;
    let keys = own_keys.as_ref().unwrap_or(&ctx.keys);
    check_db_names(&ctx.mongo, &manifest)?;
    check_migrations(&manifest)?;

    // Passo 2: riepilogo e conferma.
    if !confirm(&summary_of(&manifest, &args.file)) {
        return Err(FullRestoreError::Cancelled);
    }

    let staging = ctx.dir.join(STAGING_DIR);
    let result = apply(ctx, args, &manifest, keys, &staging, identity).await;
    if let Err(error) = remove_dir_if_exists(&staging) {
        tracing::warn!("cartella di appoggio del ripristino non cancellata: {error}");
    }
    drop(lock);
    result
}

/// Passi 3-6, dopo la conferma.
async fn apply(
    ctx: &BackupCtx,
    args: &RestoreArgs,
    manifest: &Manifest,
    keys: &KeyRing,
    staging: &Path,
    identity: Option<String>,
) -> Result<FullRestoreReport, FullRestoreError> {
    let client = ctx.mongo.control().client().clone();
    let control = ctx.mongo.control();

    // Tutto in appoggio prima di toccare qualsiasi cosa: errori di lettura,
    // di indice o di inserimento emergono qui.
    let mut archive_key: Option<Zeroizing<Vec<u8>>> = None;
    let staged = async {
        let (collections, key) = blocking(|| read_members(&args.file, keys, manifest, staging))?;
        archive_key = key;
        stage_databases(&client, manifest, collections).await?;
        let temp_control = client.database(&format!("{}{TEMP_DB_SUFFIX}", control.name()));
        keep_target_platform_config(&control, &temp_control).await?;
        orphan_tenant_dbs(&client, manifest).await
    }
    .await;
    let orphan_tenant_dbs = match staged {
        Ok(orphans) => orphans,
        Err(cause) => {
            drop_temp_databases(&client, manifest).await;
            return Err(FullRestoreError::Failed(cause));
        }
    };

    // Passo 3: scambio delle collezioni, database per database.
    for entry in &manifest.databases {
        let temp = temp_name(entry);
        for collection in entry.collections.iter().filter(|c| !c.only_indexes) {
            swap_collection(&client, &temp, &entry.name, &collection.name)
                .await
                .map_err(|e| {
                    FullRestoreError::Partial(format!(
                        "scambio di {}.{}: {e}",
                        entry.name, collection.name
                    ))
                })?;
        }
    }
    drop_temp_databases(&client, manifest).await;

    // Collezioni escluse dal backup: solo gli indici, senza toccare i dati.
    for entry in &manifest.databases {
        let db = client.database(&entry.name);
        for collection in entry.collections.iter().filter(|c| c.only_indexes) {
            ensure_indexes(&db, collection).await.map_err(|e| {
                FullRestoreError::Partial(format!(
                    "indici di {}.{}: {e}",
                    entry.name, collection.name
                ))
            })?;
        }
    }

    let file_name = args
        .file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Err(error) = crate::services::platform_audit::record(
        &control,
        "cli",
        crate::services::platform_audit::BACKUP_RESTORE_FULL,
        &file_name,
        None,
    )
    .await
    {
        tracing::warn!("audit del ripristino completo non scritto: {error:?}");
    }
    clear_sessions(ctx, manifest).await;

    // Passo 4: file nelle loro cartelle.
    let data_dir = effective_data_dir(ctx).await;
    // Senza cartella dei dati i percorsi sarebbero relativi alla cartella da
    // cui si lancia il comando: meglio fermarsi che scrivere lì.
    if data_dir.as_os_str().is_empty() {
        return Err(FullRestoreError::Partial(
            "cartella dei dati di Asterisk non impostata (platform_config asterisk)".to_string(),
        ));
    }
    blocking(|| place_files(manifest, staging, &data_dir))
        .map_err(|e| FullRestoreError::Partial(format!("estrazione dei file: {e}")))?;

    // Portafoglio credenziali (§10): la chiave dell'archivio si riconcilia con
    // quella della macchina; il servizio è fermo, scrivere il file basta.
    let vault_undecryptable = match archive_key {
        Some(bytes) => {
            let key = yggdrasil_vault::keyfile::parse_key(&bytes).map_err(|_| {
                FullRestoreError::Partial(
                    "portafoglio credenziali: la chiave nell'archivio non è valida".to_string(),
                )
            })?;
            let slugs = tenants_of(manifest);
            let local = yggdrasil_vault::keyfile::key_path(&ctx.vault_dir);
            super::vault::reconcile(&ctx.mongo, &slugs, &key, &local, None, &mut Vec::new())
                .await
                .map_err(|e| FullRestoreError::Partial(format!("portafoglio credenziali: {e}")))?
        }
        None => 0,
    };

    // Passo 5: l'identità usata in cima al file delle chiavi.
    let identity_added = match identity {
        Some(identity) => KeyRing::add_front(&ctx.dir, &identity).map_err(|e| {
            FullRestoreError::Partial(format!("chiave non aggiunta al file delle chiavi: {e}"))
        })?,
        None => false,
    };

    // Passo 6 (§7.4): senza hash l'import da `voicemail.conf` non tocca le
    // caselle, che restano quelle del backup.
    for slug in tenants_of(manifest) {
        let slug =
            TenantSlug::parse(&slug).map_err(|e| FullRestoreError::Partial(e.to_string()))?;
        ctx.mongo
            .tenant(&slug)
            .collection::<Document>(
                yggdrasil_telephony::voicemail::VOICEMAIL_WRITTEN_PINS_COLLECTION,
            )
            .delete_many(doc! {})
            .await
            .map_err(|e| FullRestoreError::Partial(format!("hash dei PIN: {e}")))?;
    }

    Ok(FullRestoreReport {
        orphan_tenant_dbs,
        identity_added,
        vault_undecryptable,
    })
}

async fn drop_temp_databases(client: &mongodb::Client, manifest: &Manifest) {
    for entry in &manifest.databases {
        if let Err(error) = drop_temp_database(client, &temp_name(entry)).await {
            tracing::warn!("database temporaneo del ripristino non cancellato: {error}");
        }
    }
}

/// Sessioni web di piattaforma e dei tenant ripristinati: utenti e ruoli
/// possono essere cambiati.
async fn clear_sessions(ctx: &BackupCtx, manifest: &Manifest) {
    if let Err(error) = ctx
        .mongo
        .control()
        .collection::<Document>(yggdrasil_auth::session::PLATFORM_SESSIONS_COLLECTION)
        .delete_many(doc! {})
        .await
    {
        tracing::warn!("sessioni di piattaforma non invalidate: {error}");
    }
    for slug in tenants_of(manifest) {
        let Ok(slug) = TenantSlug::parse(&slug) else {
            continue;
        };
        if let Err(error) =
            yggdrasil_auth::session::delete_all_sessions(&ctx.mongo.tenant(&slug)).await
        {
            tracing::warn!(
                tenant = slug.as_str(),
                "sessioni web non invalidate: {error}"
            );
        }
    }
}

// ------------------------------------------------------------------ comandi

/// MongoDB come per `check-security`: `MONGODB_URI` o `yggdrasil.env`
/// accanto a `config.toml`.
async fn connect_mongo(config: &Path) -> Result<Arc<MongoContext>, String> {
    let uri = crate::security::check::mongodb_uri(std::env::var("MONGODB_URI").ok(), config);
    let mongo = MongoContext::connect(&uri)
        .await
        .map_err(|e| format!("MongoDB non raggiungibile: {e}"))?;
    mongo
        .ping(MONGO_TIMEOUT)
        .await
        .map_err(|e| format!("MongoDB non raggiungibile: {e}"))?;
    Ok(Arc::new(mongo))
}

/// `yggdrasil backup` e `yggdrasil backup chiave` (argomenti dopo `backup`).
/// Restituisce il codice d'uscita.
pub async fn backup_main(args: &[String]) -> u8 {
    let command = match parse_backup_args(args) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("{error}");
            eprintln!("{BACKUP_USAGE}");
            return EXIT_USAGE;
        }
    };
    let dir = PathBuf::from(BACKUP_DIR);
    if let Err(message) = check_owner(&dir, &launched_command()) {
        eprintln!("{message}");
        return EXIT_ERROR;
    }
    match command {
        BackupCommand::Key { .. } => match KeyRing::load_or_create(&dir) {
            Ok(keys) => {
                // Solo l'identità su stdout: si può redirigere in un file.
                println!("{}", keys.primary_secret().expose_secret());
                EXIT_OK
            }
            Err(error) => {
                eprintln!("chiave dei backup non leggibile: {error}");
                EXIT_ERROR
            }
        },
        BackupCommand::Run { config, uscita } => {
            let mongo = match connect_mongo(&config).await {
                Ok(mongo) => mongo,
                Err(message) => {
                    eprintln!("{message}");
                    return EXIT_ERROR;
                }
            };
            let ctx = match BackupCtx::from_platform(mongo, dir).await {
                Ok(ctx) => ctx,
                Err(error) => {
                    eprintln!("backup non disponibili: {error}");
                    return EXIT_ERROR;
                }
            };
            match run_cli_backup(&ctx, uscita.as_deref()).await {
                Ok((path, size)) => {
                    println!("{} ({size} byte)", path.display());
                    EXIT_OK
                }
                Err(error) => {
                    eprintln!("backup non riuscito: {error}");
                    EXIT_ERROR
                }
            }
        }
    }
}

/// Riepilogo mostrato prima della conferma.
fn render_summary(file: &Path, summary: &Summary) -> String {
    let tipo = match summary.tipo {
        BackupKind::Scheduled => "pianificato",
        BackupKind::Manual => "manuale",
        BackupKind::PreRestore => "prima del ripristino",
    };
    let tenants = if summary.tenants.is_empty() {
        "nessuno".to_string()
    } else {
        summary.tenants.join(", ")
    };
    format!(
        "Backup: {}\nCreato: {} (UTC)\nTipo: {tipo}\nVersione: {}\nTenant: {tenants}\nSegreterie: {}\nDimensione: {} byte\n",
        file.display(),
        summary.creato.strftime("%Y-%m-%d %H:%M:%S"),
        summary.versione,
        if summary.segreterie { "sì" } else { "no" },
        summary.dimensione,
    )
}

/// Chiede conferma su stdin: vale solo «sì» (o «si»).
fn ask(file: &Path, summary: &Summary) -> bool {
    print!(
        "{}\nIl ripristino completo sostituisce la configurazione di tutta la macchina con quella del backup.\nScrivere «sì» per continuare: ",
        render_summary(file, summary)
    );
    let _ = io::stdout().flush();
    let mut line = String::new();
    if io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_lowercase().as_str(), "sì" | "si")
}

/// `yggdrasil restore` (argomenti dopo `restore`). Restituisce il codice
/// d'uscita.
pub async fn restore_main(args: &[String]) -> u8 {
    let args = match parse_restore_args(args) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            eprintln!("{RESTORE_USAGE}");
            return EXIT_USAGE;
        }
    };
    let dir = PathBuf::from(BACKUP_DIR);
    if let Err(message) = check_owner(&dir, &launched_command()) {
        eprintln!("{message}");
        return EXIT_ERROR;
    }
    let mongo = match connect_mongo(&args.config).await {
        Ok(mongo) => mongo,
        Err(message) => {
            eprintln!("{message}");
            return EXIT_ERROR;
        }
    };
    // Una macchina nuova può non avere ancora `platform_config` `asterisk`:
    // il ripristino prende i percorsi dal backup.
    let ctx = match BackupCtx::from_platform(mongo.clone(), dir.clone()).await {
        Ok(ctx) => Ok(ctx),
        Err(BackupError::PlatformConfig) => BackupCtx::without_platform(mongo, dir),
        Err(error) => Err(error),
    };
    let ctx = match ctx {
        Ok(ctx) => ctx,
        Err(error) => {
            eprintln!("backup non disponibili: {error}");
            return EXIT_ERROR;
        }
    };
    let si = args.si;
    let file = args.file.clone();
    let mut confirm = |summary: &Summary| {
        if si {
            print!("{}", render_summary(&file, summary));
            true
        } else {
            ask(&file, summary)
        }
    };
    match full_restore(&ctx, &args, &mut confirm).await {
        Ok(report) => {
            println!("Ripristino completo riuscito.");
            if !report.orphan_tenant_dbs.is_empty() {
                eprintln!(
                    "Avviso: database di tenant non presenti nel backup, lasciati al loro posto e non più registrati: {}",
                    report.orphan_tenant_dbs.join(", ")
                );
            }
            if report.vault_undecryptable > 0 {
                eprintln!(
                    "Avviso: {}; restano com'erano, sostituisci il loro valore.",
                    super::vault::undecryptable_message(report.vault_undecryptable)
                );
            }
            if report.identity_added {
                println!(
                    "La chiave usata è stata aggiunta in cima al file delle chiavi: i prossimi backup si cifrano con lei."
                );
            }
            println!(
                "All'avvio il servizio applica le migrazioni e rigenera la configurazione di Asterisk."
            );
            EXIT_OK
        }
        Err(error) => {
            eprintln!("{error}");
            EXIT_ERROR
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn backup_args() {
        assert_eq!(
            parse_backup_args(&args(&[])),
            Ok(BackupCommand::Run {
                config: PathBuf::from(DEFAULT_CONFIG),
                uscita: None
            })
        );
        assert_eq!(
            parse_backup_args(&args(&["--config", "/c.toml", "--uscita", "/mnt/usb"])),
            Ok(BackupCommand::Run {
                config: PathBuf::from("/c.toml"),
                uscita: Some(PathBuf::from("/mnt/usb"))
            })
        );
        assert_eq!(
            parse_backup_args(&args(&["chiave", "--config", "/c.toml"])),
            Ok(BackupCommand::Key {
                config: PathBuf::from("/c.toml")
            })
        );
        for bad in [
            &["--uscita"][..],
            &["--boh"],
            &["chiave", "--uscita", "/x"],
            &["chiave", "altro"],
            &["--config"],
        ] {
            assert!(parse_backup_args(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn restore_args() {
        assert_eq!(
            parse_restore_args(&args(&["/b/x.yggbak"])),
            Ok(RestoreArgs {
                file: PathBuf::from("/b/x.yggbak"),
                chiave: None,
                config: PathBuf::from(DEFAULT_CONFIG),
                si: false,
            })
        );
        assert_eq!(
            parse_restore_args(&args(&[
                "--si", "x.yggbak", "--chiave", "/k", "--config", "/c.toml"
            ])),
            Ok(RestoreArgs {
                file: PathBuf::from("x.yggbak"),
                chiave: Some(PathBuf::from("/k")),
                config: PathBuf::from("/c.toml"),
                si: true,
            })
        );
        for bad in [
            &[][..],
            &["--si"],
            &["a", "b"],
            &["a", "--chiave"],
            &["a", "--yes"],
            &["a", "--uscita", "/x"],
        ] {
            assert!(parse_restore_args(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[tokio::test]
    async fn wrong_arguments_exit_64() {
        assert_eq!(backup_main(&args(&["--boh"])).await, EXIT_USAGE);
        assert_eq!(
            backup_main(&args(&["chiave", "--uscita", "/x"])).await,
            EXIT_USAGE
        );
        assert_eq!(restore_main(&args(&[])).await, EXIT_USAGE);
        assert_eq!(restore_main(&args(&["a", "--forza"])).await, EXIT_USAGE);
    }

    #[test]
    fn summary_has_no_secrets_and_says_what_is_restored() {
        let summary = Summary {
            tipo: BackupKind::Manual,
            creato: "2026-12-02T02:30:00Z".parse().unwrap_or_default(),
            versione: "0.1.0".to_string(),
            dimensione: 1234,
            tenants: vec!["acme".to_string(), "beta".to_string()],
            segreterie: true,
        };
        let text = render_summary(Path::new("/b/x.yggbak"), &summary);
        assert!(text.contains("Tenant: acme, beta"), "{text}");
        assert!(text.contains("2026-12-02 02:30:00"), "{text}");
        assert!(text.contains("Segreterie: sì"), "{text}");
        assert!(text.contains("1234 byte"), "{text}");
    }
}
