//! Operazioni dei backup con MongoDB reale: backup, elenco, rotazione,
//! lucchetto, spazio libero e ripristino a caldo di un tenant (§6 e §7.2
//! della spec del backup).

use crate::common;

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use futures::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus, provision_tenant};
use yggdrasil_server::AppState;
use yggdrasil_server::backup::archive::{KeyRing, verify};
use yggdrasil_server::backup::catalog::TENANT_INCLUDED;
use yggdrasil_server::backup::manifest::BackupKind;
use yggdrasil_server::backup::ops::{
    BackupCtx, BackupError, BackupLock, FailPoint, RegenFuture, Regenerate, RestoreError,
    delete_backup, list_backups, restore_tenant, run_backup,
};
use yggdrasil_server::backup::settings::{self, BackupSettings};
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::voicemail::{Secret, VoicemailBox, get_box, set_box};

const TENANT_SETS: [&yggdrasil_db::MigrationSet; 3] = [
    &yggdrasil_acl::SEED_MIGRATIONS,
    &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
    &yggdrasil_auth::user::USER_MIGRATIONS,
];

struct Env {
    _mongo: common::TestMongo,
    _tmp: tempfile::TempDir,
    mongo: Arc<MongoContext>,
    ctx: BackupCtx,
    data_dir: PathBuf,
    config_dir: PathBuf,
}

fn asterisk_document(data_dir: &Path, config_dir: &Path) -> Document {
    let key_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [0u8; 32]);
    doc! {
        "_id": "asterisk",
        "data_dir": data_dir.to_str().unwrap(),
        "config_dir": config_dir.to_str().unwrap(),
        "download_url": "https://example.invalid/asterisk.tar.gz",
        "public_keys": [key_b64],
        "version": "22.0.1",
        "ari_port": 8088i32,
        "ari_username": "yggdrasil",
        "ari_password": "changeme",
        "health_check_interval_secs": 5i64,
        "max_consecutive_health_check_failures": 3i32,
        "restart_backoff": {
            "initial_delay_secs": 1i64,
            "max_delay_secs": 30i64,
            "multiplier": 2.0,
        },
    }
}

fn active_box(extension: &str, pin: &str) -> VoicemailBox {
    let mut mailbox = VoicemailBox::new(extension);
    mailbox.enabled = true;
    mailbox.pin = Secret::new(pin);
    mailbox
}

/// Tenant con migrazioni vere, interni 100 e 101, casella 100 con `pin`, un
/// audio e un messaggio di segreteria.
async fn add_tenant(env_mongo: &MongoContext, data_dir: &Path, slug: &str, pin: &str) {
    provision_tenant(
        env_mongo,
        TenantSlug::parse(slug).unwrap(),
        &format!("Tenant {slug}"),
        &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS,
        &TENANT_SETS,
    )
    .await
    .unwrap();
    let db = tenant_db(env_mongo, slug);
    for number in ["100", "101"] {
        create_extension(&db, number, "Mario Rossi", slug)
            .await
            .unwrap();
    }
    set_box(&db, &active_box("100", pin)).await.unwrap();
    let sounds = data_dir.join("sounds").join(slug);
    std::fs::create_dir_all(&sounds).unwrap();
    std::fs::write(sounds.join("benvenuto.wav"), format!("audio di {slug}")).unwrap();
    let inbox = voicemail_dir(data_dir, slug).join("100").join("INBOX");
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::write(inbox.join("msg0000.txt"), "[message]\norigtime=1\n").unwrap();
    std::fs::write(inbox.join("msg0000.wav"), "voce").unwrap();
}

fn voicemail_dir(data_dir: &Path, slug: &str) -> PathBuf {
    yggdrasil_asterisk_supervisor::voicemail_spool_dir(data_dir).join(format!("tenant-{slug}"))
}

fn tenant_db(mongo: &MongoContext, slug: &str) -> mongodb::Database {
    mongo.tenant(&TenantSlug::parse(slug).unwrap())
}

async fn env() -> Env {
    let test_mongo = common::start().await;
    let mongo = Arc::new(MongoContext::connect(&test_mongo.uri).await.unwrap());
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let config_dir = tmp.path().join("config");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::create_dir_all(&config_dir).unwrap();
    let control = mongo.control();
    yggdrasil_db::apply_pending(
        &control,
        &yggdrasil_telephony::security::SECURITY_MIGRATIONS,
    )
    .await
    .unwrap();
    yggdrasil_db::apply_pending(
        &control,
        &yggdrasil_telephony::provisioning::FIRMWARE_MIGRATIONS,
    )
    .await
    .unwrap();
    control
        .collection::<Document>("platform_config")
        .insert_one(asterisk_document(&data_dir, &config_dir))
        .await
        .unwrap();
    add_tenant(&mongo, &data_dir, "acme", "4711").await;
    add_tenant(&mongo, &data_dir, "beta", "2222").await;
    let ctx = BackupCtx::from_platform(mongo.clone(), tmp.path().join("backups"))
        .await
        .unwrap();
    Env {
        _mongo: test_mongo,
        _tmp: tmp,
        mongo,
        ctx,
        data_dir,
        config_dir,
    }
}

/// Stato dell'applicazione sugli stessi MongoDB e cartelle: la sua
/// rigenerazione è quella vera.
fn app_state(env: &Env) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        mongo: env.mongo.clone(),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: yggdrasil_server::services::astdb::HotDesk::new(None),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: env.config_dir.clone(),
        asterisk_data_dir: env.data_dir.clone(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    }
}

/// Rigenerazione finta: conta le chiamate, registra se ha visto il tenant
/// sospeso e fallisce le prime `fail` volte.
struct FakeRegen {
    mongo: Arc<MongoContext>,
    fail: AtomicUsize,
    calls: AtomicUsize,
    saw_suspended: AtomicBool,
}

impl FakeRegen {
    fn new(mongo: &Arc<MongoContext>, fail: usize) -> Self {
        Self {
            mongo: mongo.clone(),
            fail: AtomicUsize::new(fail),
            calls: AtomicUsize::new(0),
            saw_suspended: AtomicBool::new(false),
        }
    }
}

impl Regenerate for FakeRegen {
    fn regenerate_after_restore<'a>(&'a self, slug: &'a str) -> RegenFuture<'a> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let tenant = status(&self.mongo, slug).await;
            if tenant == Some(TenantStatus::Suspended) {
                self.saw_suspended.store(true, Ordering::SeqCst);
            }
            // Il lucchetto della generazione è libero.
            let _free = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                yggdrasil_telephony::config_gen::lock_generation(),
            )
            .await
            .map_err(|_| "lucchetto della generazione ancora preso".to_string())?;
            if self
                .fail
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok()
            {
                return Err("rigenerazione finta fallita".to_string());
            }
            Ok(())
        })
    }
}

async fn status(mongo: &MongoContext, slug: &str) -> Option<TenantStatus> {
    mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .find_one(doc! { "_id": slug })
        .await
        .unwrap()
        .map(|t| t.status)
}

async fn docs(db: &mongodb::Database, name: &str) -> Vec<Document> {
    db.collection::<Document>(name)
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

async fn index_names(db: &mongodb::Database, name: &str) -> Vec<String> {
    let mut names = db
        .collection::<Document>(name)
        .list_index_names()
        .await
        .unwrap_or_default();
    names.sort();
    names
}

/// Crea (se mancano) indici unici su collezioni escluse dal backup.
async fn add_excluded_indexes(db: &mongodb::Database) {
    for (name, keys) in [
        ("parked_calls", doc! { "prova": 1 }),
        ("recordings", doc! { "prova": 1 }),
        ("voicemail_notifications", doc! { "prova": 1 }),
    ] {
        db.run_command(doc! { "createIndexes": name, "indexes": [
            { "key": keys, "name": format!("{}_uq", name), "unique": true }
        ] })
        .await
        .unwrap();
    }
}

async fn is_unique(db: &mongodb::Database, coll: &str, index: &str) -> bool {
    let specs: Vec<mongodb::IndexModel> = db
        .collection::<Document>(coll)
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    specs.iter().any(|m| {
        m.options.as_ref().and_then(|o| o.name.as_deref()) == Some(index)
            && m.options.as_ref().and_then(|o| o.unique) == Some(true)
    })
}

/// Documenti e indici di tutte le collezioni incluse del tenant.
async fn snapshot(
    mongo: &MongoContext,
    slug: &str,
) -> BTreeMap<String, (Vec<Document>, Vec<String>)> {
    let db = tenant_db(mongo, slug);
    let mut out = BTreeMap::new();
    for name in TENANT_INCLUDED {
        out.insert(
            name.to_string(),
            (docs(&db, name).await, index_names(&db, name).await),
        );
    }
    out
}

fn files_under(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    walk(root, root, &mut out);
    out
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

async fn extension_name(mongo: &MongoContext, slug: &str, number: &str) -> Option<String> {
    tenant_db(mongo, slug)
        .collection::<Document>("extensions")
        .find_one(doc! { "_id": number })
        .await
        .unwrap()
        .and_then(|d| d.get_str("display_name").ok().map(str::to_string))
}

async fn rename_extension(mongo: &MongoContext, slug: &str, number: &str, name: &str) {
    let result = tenant_db(mongo, slug)
        .collection::<Document>("extensions")
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "display_name": name } },
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1, "interno {number} di {slug}");
}

// ------------------------------------------------------------------ backup

#[tokio::test]
async fn backup_contains_control_tenants_sounds_and_voicemail() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    assert!(done.name.ends_with("-manuale.yggbak"), "{}", done.name);
    let path = env.ctx.dir.join(&done.name);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), done.size);
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(&env.ctx.dir)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );

    let keys = KeyRing::load_or_create(&env.ctx.dir).unwrap();
    let manifest = verify(&path, &keys).unwrap();
    let names: Vec<&str> = manifest.databases.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["yggdrasil_control", "tenant_acme", "tenant_beta"]);
    assert!(manifest.segreterie);
    let members: Vec<&str> = manifest.members.iter().map(|m| m.path.as_str()).collect();
    for expected in [
        "mongo/yggdrasil_control/tenants.bson",
        "mongo/tenant_acme/extensions.bson",
        "mongo/tenant_beta/voicemail_boxes.bson",
        "files/sounds/acme/benvenuto.wav",
        "files/sounds/beta/benvenuto.wav",
        "files/voicemail/acme/100/INBOX/msg0000.txt",
        "files/voicemail/acme/100/INBOX/msg0000.wav",
    ] {
        assert!(members.contains(&expected), "{expected} manca: {members:?}");
    }
    assert!(
        !members
            .iter()
            .any(|m| m.contains("sessions") || m.contains("audit"))
    );

    // Riepilogo in chiaro ed esito registrato.
    let summary = env.ctx.dir.join(format!("{}.json", done.name));
    assert_eq!(
        std::fs::metadata(&summary).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let (_, state) = settings::load(&env.mongo.control()).await.unwrap();
    let outcome = state.ultimo_esito.unwrap();
    assert!(outcome.riuscito);
    assert_eq!(outcome.file.as_deref(), Some(done.name.as_str()));
    assert_eq!(outcome.dimensione, Some(done.size));
    assert_eq!(outcome.errore, None);

    let listing = list_backups(&env.ctx.dir, &keys);
    assert_eq!(listing.len(), 1);
    let summary = listing[0].summary.as_ref().unwrap();
    assert_eq!(summary.tenants, ["acme", "beta"]);
    assert_eq!(summary.tipo, BackupKind::Manual);
}

#[tokio::test]
async fn backup_without_voicemail_when_disabled() {
    let env = env().await;
    settings::save_settings(
        &env.mongo.control(),
        &BackupSettings {
            includi_segreterie: false,
            ..BackupSettings::default()
        },
    )
    .await
    .unwrap();
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    let manifest = verify(&env.ctx.dir.join(&done.name), &env.ctx.keys).unwrap();
    assert!(!manifest.segreterie);
    assert!(
        !manifest
            .members
            .iter()
            .any(|m| m.path.starts_with("files/voicemail/"))
    );
    assert!(
        manifest
            .members
            .iter()
            .any(|m| m.path == "files/sounds/acme/benvenuto.wav")
    );
}

/// Un file finto con nome valido (non decifrabile) e il suo riepilogo.
fn fake_backup(dir: &Path, name: &str) {
    std::fs::write(dir.join(name), b"finto").unwrap();
    std::fs::write(dir.join(format!("{name}.json")), b"{}").unwrap();
}

#[tokio::test]
async fn scheduler_with_backups_disabled_creates_no_folder_or_key() {
    let env = env().await;
    // Impostazioni di default: pianificato spento.
    let dir = env._tmp.path().join("pianificatore-spento");
    let shutdown = tokio_util::sync::CancellationToken::new();
    let task = tokio::spawn(yggdrasil_server::backup::schedule::run_backup_scheduler(
        yggdrasil_server::backup::ops::BackupShared::new(dir.clone()),
        env.mongo.clone(),
        shutdown.clone(),
    ));
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    shutdown.cancel();
    task.await.unwrap();
    assert!(!dir.exists(), "la cartella non va creata da spenti");
}

#[tokio::test]
async fn scheduled_backups_rotate_and_manual_ones_stay() {
    let env = env().await;
    settings::save_settings(
        &env.mongo.control(),
        &BackupSettings {
            conserva: 2,
            ..BackupSettings::default()
        },
    )
    .await
    .unwrap();
    let dir = &env.ctx.dir;
    fake_backup(dir, "yggdrasil-20200101-000000-pianificato.yggbak");
    fake_backup(dir, "yggdrasil-20200102-000000-pianificato.yggbak");
    fake_backup(dir, "yggdrasil-20190101-000000-manuale.yggbak");
    fake_backup(dir, "yggdrasil-20190102-000000-prima_del_ripristino.yggbak");

    let done = run_backup(&env.ctx, BackupKind::Scheduled).await.unwrap();
    let names = names_in(dir);
    assert!(!names.contains(&"yggdrasil-20200101-000000-pianificato.yggbak".to_string()));
    assert!(!names.contains(&"yggdrasil-20200101-000000-pianificato.yggbak.json".to_string()));
    for kept in [
        "yggdrasil-20200102-000000-pianificato.yggbak",
        "yggdrasil-20190101-000000-manuale.yggbak",
        "yggdrasil-20190102-000000-prima_del_ripristino.yggbak",
        done.name.as_str(),
    ] {
        assert!(names.contains(&kept.to_string()), "{kept}: {names:?}");
    }

    // Un manuale non fa ruotare nulla.
    run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    assert!(names_in(dir).contains(&"yggdrasil-20200102-000000-pianificato.yggbak".to_string()));
}

#[tokio::test]
async fn leftover_part_is_removed_and_not_listed() {
    let env = env().await;
    let dir = &env.ctx.dir;
    let part = "yggdrasil-20200101-000000-manuale.yggbak.part";
    std::fs::write(dir.join(part), b"mezzo backup").unwrap();
    std::fs::write(
        dir.join("yggdrasil-20200101-000000-manuale.yggbak.json.part"),
        b"{",
    )
    .unwrap();
    assert!(list_backups(dir, &env.ctx.keys).is_empty());

    run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    let names = names_in(dir);
    assert!(!names.iter().any(|n| n.ends_with(".part")), "{names:?}");
    assert_eq!(list_backups(dir, &env.ctx.keys).len(), 1);
}

#[tokio::test]
async fn second_backup_while_locked_is_busy() {
    let env = env().await;
    let lock = BackupLock::try_acquire(&env.ctx.dir).unwrap();
    assert!(matches!(
        run_backup(&env.ctx, BackupKind::Manual).await,
        Err(BackupError::Busy)
    ));
    assert!(BackupLock::try_acquire(&env.ctx.dir).is_err());
    let regen = FakeRegen::new(&env.mongo, 0);
    assert!(matches!(
        restore_tenant(
            &env.ctx,
            &regen,
            "yggdrasil-20200101-000000-manuale.yggbak",
            "acme"
        )
        .await,
        Err(RestoreError::Busy)
    ));
    drop(lock);
    run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
}

#[tokio::test]
async fn not_enough_space_fails_cleanly() {
    let mut env = env().await;
    env.ctx.free_space_override = Some(1024);
    let err = run_backup(&env.ctx, BackupKind::Manual).await.unwrap_err();
    match &err {
        BackupError::NoSpace { need, free } => {
            assert_eq!(*need, 100 * 1024 * 1024);
            assert_eq!(*free, 1024);
        }
        other => panic!("atteso NoSpace, trovato {other:?}"),
    }
    assert!(err.to_string().contains("spazio"), "{err}");
    let names = names_in(&env.ctx.dir);
    assert!(!names.iter().any(|n| n.contains(".yggbak")), "{names:?}");
    let (_, state) = settings::load(&env.mongo.control()).await.unwrap();
    let outcome = state.ultimo_esito.unwrap();
    assert!(!outcome.riuscito);
    assert!(outcome.errore.unwrap().contains("spazio"));

    // Con lo spazio: il doppio dell'ultimo backup.
    env.ctx.free_space_override = None;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    env.ctx.free_space_override = Some(2 * done.size - 1);
    match run_backup(&env.ctx, BackupKind::Scheduled).await {
        Err(BackupError::NoSpace { need, .. }) => assert_eq!(need, 2 * done.size),
        other => panic!("atteso NoSpace, trovato {other:?}"),
    }
}

#[tokio::test]
async fn listing_handles_missing_summary_truncated_file_and_bad_names() {
    let env = env().await;
    let dir = &env.ctx.dir;
    let first = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    // Senza riepilogo: si decifra.
    std::fs::remove_file(dir.join(format!("{}.json", first.name))).unwrap();
    // Una copia troncata, senza riepilogo, più recente.
    let bytes = std::fs::read(dir.join(&first.name)).unwrap();
    let truncated = "yggdrasil-29990101-000000-manuale.yggbak";
    std::fs::write(dir.join(truncated), &bytes[..bytes.len() / 2]).unwrap();
    // Nomi non ammessi: ignorati.
    std::fs::write(dir.join("altro.yggbak"), &bytes).unwrap();
    std::fs::write(dir.join("yggdrasil-20200101-000000-altro.yggbak"), &bytes).unwrap();

    let listing = list_backups(dir, &env.ctx.keys);
    let names: Vec<&str> = listing.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, [truncated, first.name.as_str()]);
    assert!(!listing[0].leggibile);
    assert!(listing[0].summary.is_none());
    assert!(listing[1].leggibile);
    let summary = listing[1].summary.as_ref().unwrap();
    assert_eq!(summary.dimensione, first.size);
    assert_eq!(summary.tenants, ["acme", "beta"]);

    // Cancellazione: file e riepilogo; nomi non validi rifiutati.
    delete_backup(dir, truncated).unwrap();
    assert!(!dir.join(truncated).exists());
    assert!(matches!(
        delete_backup(dir, "../chiavi.age-identity"),
        Err(BackupError::InvalidName)
    ));
    assert!(matches!(
        delete_backup(dir, truncated),
        Err(BackupError::NotFound)
    ));
}

// --------------------------------------------------------------- ripristino

#[tokio::test]
async fn restore_tenant_recreates_excluded_indexes_and_keeps_their_data() {
    let env = env().await;
    let db = tenant_db(&env.mongo, "acme");
    add_excluded_indexes(&db).await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    // Dopo il backup: documenti nelle escluse e un indice perso.
    db.collection::<Document>("recordings")
        .insert_one(doc! { "_id": "r1", "file": "a.wav" })
        .await
        .unwrap();
    db.collection::<Document>("cdr")
        .insert_one(doc! { "_id": "c1" })
        .await
        .unwrap();
    db.collection::<Document>("recordings")
        .drop_index("recordings_uq")
        .await
        .unwrap();
    db.collection::<Document>("parked_calls")
        .drop_index("parked_calls_uq")
        .await
        .unwrap();
    let regen = FakeRegen::new(&env.mongo, 0);
    restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap();
    assert_eq!(docs(&db, "recordings").await.len(), 1);
    assert_eq!(docs(&db, "cdr").await.len(), 1);
    assert!(is_unique(&db, "recordings", "recordings_uq").await);
    assert!(is_unique(&db, "parked_calls", "parked_calls_uq").await);
    assert!(is_unique(&db, "voicemail_notifications", "voicemail_notifications_uq").await);
}

#[tokio::test]
async fn restore_tenant_brings_back_config_files_and_indexes() {
    let env = env().await;
    let before = snapshot(&env.mongo, "acme").await;
    let sounds_before = files_under(&env.data_dir.join("sounds/acme"));
    let voicemail_before = files_under(&voicemail_dir(&env.data_dir, "acme"));
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();

    // Modifiche dopo il backup: configurazione, file e un indice.
    let db = tenant_db(&env.mongo, "acme");
    rename_extension(&env.mongo, "acme", "100", "Cambiato").await;
    db.collection::<Document>("extensions")
        .delete_one(doc! { "_id": "101" })
        .await
        .unwrap();
    // Indice unico della priorità delle rotte in uscita.
    assert!(
        before["outbound_routes"]
            .1
            .contains(&"priority_1".to_string())
    );
    db.collection::<Document>("outbound_routes")
        .drop_index("priority_1")
        .await
        .unwrap();
    std::fs::remove_file(env.data_dir.join("sounds/acme/benvenuto.wav")).unwrap();
    std::fs::write(env.data_dir.join("sounds/acme/nuovo.wav"), "nuovo").unwrap();
    std::fs::remove_dir_all(voicemail_dir(&env.data_dir, "acme").join("100")).unwrap();

    let regen = FakeRegen::new(&env.mongo, 0);
    let report = restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap();
    assert!(
        report
            .safety_backup
            .ends_with("-prima_del_ripristino.yggbak")
    );
    assert_eq!(snapshot(&env.mongo, "acme").await, before);
    assert_eq!(
        files_under(&env.data_dir.join("sounds/acme")),
        sounds_before
    );
    assert_eq!(
        files_under(&voicemail_dir(&env.data_dir, "acme")),
        voicemail_before
    );
    assert_eq!(status(&env.mongo, "acme").await, Some(TenantStatus::Active));
    assert_eq!(regen.calls.load(Ordering::SeqCst), 1);
    assert!(!regen.saw_suspended.load(Ordering::SeqCst));
    // Il DB temporaneo e le cartelle di appoggio non restano.
    let dbs = env
        .mongo
        .control()
        .client()
        .list_database_names()
        .await
        .unwrap();
    assert!(!dbs.iter().any(|d| d.contains("__ripristino")), "{dbs:?}");
    let sounds_names = names_in(&env.data_dir.join("sounds"));
    assert_eq!(sounds_names, ["acme", "beta"]);
}

#[tokio::test]
async fn restore_tenant_leaves_other_tenants_and_platform_untouched() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    rename_extension(&env.mongo, "beta", "100", "Beta dopo").await;
    std::fs::write(env.data_dir.join("sounds/beta/dopo.wav"), "dopo").unwrap();
    env.mongo
        .control()
        .collection::<Document>("platform_config")
        .insert_one(doc! { "_id": "prova", "valore": 1 })
        .await
        .unwrap();
    let beta_before = snapshot(&env.mongo, "beta").await;

    let regen = FakeRegen::new(&env.mongo, 0);
    restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap();
    assert_eq!(snapshot(&env.mongo, "beta").await, beta_before);
    assert!(env.data_dir.join("sounds/beta/dopo.wav").exists());
    assert!(
        env.mongo
            .control()
            .collection::<Document>("platform_config")
            .find_one(doc! { "_id": "prova" })
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn restore_tenant_keeps_excluded_collections() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    let db = tenant_db(&env.mongo, "acme");
    for name in ["cdr", "audit_log", "recordings"] {
        db.collection::<Document>(name)
            .insert_one(doc! { "_id": "dopo il backup" })
            .await
            .unwrap();
    }
    let regen = FakeRegen::new(&env.mongo, 0);
    restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap();
    for name in ["cdr", "audit_log", "recordings"] {
        assert_eq!(docs(&db, name).await.len(), 1, "{name}");
    }
}

#[tokio::test]
async fn restore_tenant_clears_web_sessions() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    let session = |db: mongodb::Database| async move {
        yggdrasil_auth::session::create_session(
            &db,
            yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
            "admin",
            std::time::Duration::from_secs(3600),
        )
        .await
        .unwrap()
    };
    session(tenant_db(&env.mongo, "acme")).await;
    session(tenant_db(&env.mongo, "beta")).await;
    let regen = FakeRegen::new(&env.mongo, 0);
    restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap();
    assert!(
        docs(&tenant_db(&env.mongo, "acme"), "sessions")
            .await
            .is_empty()
    );
    assert_eq!(
        docs(&tenant_db(&env.mongo, "beta"), "sessions").await.len(),
        1
    );
}

#[tokio::test]
async fn restore_tenant_makes_a_safety_backup_first() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    rename_extension(&env.mongo, "acme", "100", "Prima del ripristino").await;
    let regen = FakeRegen::new(&env.mongo, 0);
    let report = restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap();
    let safety = env.ctx.dir.join(&report.safety_backup);
    let manifest = verify(&safety, &env.ctx.keys).unwrap();
    assert_eq!(manifest.tipo, BackupKind::PreRestore);
    assert_eq!(
        extension_name(&env.mongo, "acme", "100").await.as_deref(),
        Some("Mario Rossi")
    );
    // Ripristinando il backup di sicurezza torna la modifica.
    restore_tenant(&env.ctx, &regen, &report.safety_backup, "acme")
        .await
        .unwrap();
    assert_eq!(
        extension_name(&env.mongo, "acme", "100").await.as_deref(),
        Some("Prima del ripristino")
    );
}

#[tokio::test]
async fn restore_tenant_failure_rolls_back() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    rename_extension(&env.mongo, "acme", "100", "Dopo il backup").await;
    std::fs::write(env.data_dir.join("sounds/acme/dopo.wav"), "dopo").unwrap();
    let before = snapshot(&env.mongo, "acme").await;
    let sounds_before = files_under(&env.data_dir.join("sounds/acme"));

    let regen = FakeRegen::new(&env.mongo, 1);
    let err = restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap_err();
    let RestoreError::RolledBack {
        cause,
        safety_backup,
    } = &err
    else {
        panic!("atteso RolledBack, trovato {err:?}");
    };
    assert!(cause.contains("rigenerazione finta fallita"), "{cause}");
    assert!(env.ctx.dir.join(safety_backup).exists());
    assert_eq!(regen.calls.load(Ordering::SeqCst), 2);
    assert_eq!(snapshot(&env.mongo, "acme").await, before);
    assert_eq!(
        files_under(&env.data_dir.join("sounds/acme")),
        sounds_before
    );
    assert_eq!(status(&env.mongo, "acme").await, Some(TenantStatus::Active));

    // Se fallisce anche il ritorno indietro il tenant resta sospeso e
    // l'errore nomina il file da usare.
    let regen = FakeRegen::new(&env.mongo, 2);
    let err = restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap_err();
    let RestoreError::StuckSuspended { safety_backup, .. } = &err else {
        panic!("atteso StuckSuspended, trovato {err:?}");
    };
    assert!(err.to_string().contains(safety_backup.as_str()), "{err}");
    assert_eq!(
        status(&env.mongo, "acme").await,
        Some(TenantStatus::Suspended)
    );
}

#[tokio::test]
async fn restore_tenant_refuses_unknown_migrations() {
    let env = env().await;
    let db = tenant_db(&env.mongo, "acme");
    db.collection::<Document>("_schema_migrations")
        .insert_one(doc! { "_id": "telephony:9999", "applied_at": DateTime::now() })
        .await
        .unwrap();
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    db.collection::<Document>("_schema_migrations")
        .delete_one(doc! { "_id": "telephony:9999" })
        .await
        .unwrap();
    rename_extension(&env.mongo, "acme", "100", "Dopo").await;
    let before_files = names_in(&env.ctx.dir);

    let regen = FakeRegen::new(&env.mongo, 0);
    let err = restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap_err();
    match &err {
        RestoreError::UnknownMigrations(names) => assert_eq!(names, &["telephony:9999"]),
        other => panic!("atteso UnknownMigrations, trovato {other:?}"),
    }
    assert!(err.to_string().contains("telephony:9999"));
    // Niente toccato, niente backup di sicurezza.
    assert_eq!(names_in(&env.ctx.dir), before_files);
    assert_eq!(
        extension_name(&env.mongo, "acme", "100").await.as_deref(),
        Some("Dopo")
    );
    assert_eq!(regen.calls.load(Ordering::SeqCst), 0);
    // Un tenant che non è nel backup.
    assert!(matches!(
        restore_tenant(&env.ctx, &regen, &done.name, "gamma").await,
        Err(RestoreError::TenantNotInBackup)
    ));
    assert!(matches!(
        restore_tenant(
            &env.ctx,
            &regen,
            "yggdrasil-20200101-000000-manuale.yggbak",
            "acme"
        )
        .await,
        Err(RestoreError::NotFound)
    ));
}

#[tokio::test]
async fn restore_tenant_creates_a_missing_tenant() {
    let env = env().await;
    let before = snapshot(&env.mongo, "beta").await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    // Il tenant sparisce: documento, collezioni e file.
    env.mongo
        .control()
        .collection::<Document>("tenants")
        .delete_one(doc! { "_id": "beta" })
        .await
        .unwrap();
    let db = tenant_db(&env.mongo, "beta");
    for name in db.list_collection_names().await.unwrap() {
        db.collection::<Document>(&name).drop().await.unwrap();
    }
    std::fs::remove_dir_all(env.data_dir.join("sounds/beta")).unwrap();

    let regen = FakeRegen::new(&env.mongo, 0);
    restore_tenant(&env.ctx, &regen, &done.name, "beta")
        .await
        .unwrap();
    let tenant = env
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .find_one(doc! { "_id": "beta" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tenant.status, TenantStatus::Active);
    assert_eq!(tenant.display_name, "Tenant beta");
    assert_eq!(snapshot(&env.mongo, "beta").await, before);
    assert!(env.data_dir.join("sounds/beta/benvenuto.wav").exists());
}

#[tokio::test]
async fn restore_tenant_pins_come_from_the_backup() {
    let env = env().await;
    let state = app_state(&env);
    let conf = env
        .config_dir
        .join(yggdrasil_telephony::config_gen::VOICEMAIL_CONF);
    yggdrasil_telephony::config_gen::generate_config(&env.mongo, &env.config_dir, &env.data_dir)
        .await
        .unwrap();
    assert!(
        std::fs::read_to_string(&conf)
            .unwrap()
            .contains("100 => 4711,")
    );
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();

    // PIN cambiato dal pannello dopo il backup, poi dal telefono.
    let db = tenant_db(&env.mongo, "acme");
    set_box(&db, &active_box("100", "1111")).await.unwrap();
    yggdrasil_telephony::config_gen::generate_config(&env.mongo, &env.config_dir, &env.data_dir)
        .await
        .unwrap();
    let text = std::fs::read_to_string(&conf).unwrap();
    std::fs::write(&conf, text.replace("100 => 1111,", "100 => 5678,")).unwrap();

    restore_tenant(&env.ctx, &state, &done.name, "acme")
        .await
        .unwrap();
    assert_eq!(
        get_box(&db, "100").await.unwrap().unwrap().pin.expose(),
        "4711"
    );
    let text = std::fs::read_to_string(&conf).unwrap();
    assert!(text.contains("100 => 4711,"), "{text}");
    assert!(!text.contains("100 => 5678,"), "{text}");
}

#[tokio::test]
async fn restore_tenant_keeps_other_tenants_phone_changed_pins() {
    let env = env().await;
    let state = app_state(&env);
    let conf = env
        .config_dir
        .join(yggdrasil_telephony::config_gen::VOICEMAIL_CONF);
    yggdrasil_telephony::config_gen::generate_config(&env.mongo, &env.config_dir, &env.data_dir)
        .await
        .unwrap();
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    // Il telefono di beta cambia il PIN; nessuno lo ha ancora importato.
    let text = std::fs::read_to_string(&conf).unwrap();
    assert!(text.contains("100 => 2222,"), "{text}");
    std::fs::write(&conf, text.replace("100 => 2222,", "100 => 3333,")).unwrap();

    restore_tenant(&env.ctx, &state, &done.name, "acme")
        .await
        .unwrap();
    let beta = tenant_db(&env.mongo, "beta");
    assert_eq!(
        get_box(&beta, "100").await.unwrap().unwrap().pin.expose(),
        "3333"
    );
    let text = std::fs::read_to_string(&conf).unwrap();
    assert!(text.contains("100 => 3333,"), "{text}");
    assert!(text.contains("100 => 4711,"), "{text}");
}

/// Ogni generazione prende il lucchetto: chi lo ottiene non deve mai trovare
/// il tenant sospeso.
#[tokio::test]
async fn no_regeneration_runs_while_the_tenant_is_suspended() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let mongo = env.mongo.clone();
    let poller = {
        let stop = stop.clone();
        tokio::spawn(async move {
            let mut rounds = 0u32;
            let mut suspended_seen = 0u32;
            while !stop.load(Ordering::SeqCst) {
                let guard = yggdrasil_telephony::config_gen::lock_generation().await;
                if status(&mongo, "acme").await == Some(TenantStatus::Suspended) {
                    suspended_seen += 1;
                }
                drop(guard);
                rounds += 1;
                tokio::task::yield_now().await;
            }
            (rounds, suspended_seen)
        })
    };
    let regen = FakeRegen::new(&env.mongo, 0);
    restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap();
    stop.store(true, Ordering::SeqCst);
    let (rounds, suspended_seen) = poller.await.unwrap();
    assert!(rounds > 0);
    assert_eq!(suspended_seen, 0);
    assert!(!regen.saw_suspended.load(Ordering::SeqCst));
}

#[tokio::test]
async fn platform_stays_bootstrapped_with_the_only_tenant_suspended() {
    let test_mongo = common::start().await;
    let mongo = &test_mongo.ctx;
    let tmp = tempfile::tempdir().unwrap();
    add_tenant(mongo, tmp.path(), "acme", "4711").await;
    let acme = tenant_db(mongo, "acme");
    yggdrasil_auth::user::create_user(&acme, "Admin", "admin", None, "password123")
        .await
        .unwrap();
    let control = mongo.control();
    yggdrasil_auth::platform_admin::create_platform_admin(
        &control,
        "Root",
        "root",
        None,
        "password123",
    )
    .await
    .unwrap();
    control
        .collection::<Document>("platform_config")
        .insert_one(asterisk_document(tmp.path(), tmp.path()))
        .await
        .unwrap();
    assert!(
        yggdrasil_auth::bootstrap::is_platform_bootstrapped(mongo)
            .await
            .unwrap()
    );
    let slug = TenantSlug::parse("acme").unwrap();
    assert!(
        yggdrasil_db::set_tenant_status(
            mongo,
            &slug,
            TenantStatus::Active,
            TenantStatus::Suspended
        )
        .await
        .unwrap()
    );
    // Confronto e scambio: dallo stato sbagliato non cambia nulla.
    assert!(
        !yggdrasil_db::set_tenant_status(
            mongo,
            &slug,
            TenantStatus::Active,
            TenantStatus::Suspended
        )
        .await
        .unwrap()
    );
    assert!(
        yggdrasil_auth::bootstrap::is_platform_bootstrapped(mongo)
            .await
            .unwrap()
    );
}

// ------------------------------------------------- guasti durante lo scambio

/// Generazioni finte che prendono il lucchetto e contano le volte in cui
/// trovano `slug` sospeso; si fermano con il flag restituito.
fn spawn_poller(
    mongo: &Arc<MongoContext>,
    slug: &'static str,
) -> (Arc<AtomicBool>, tokio::task::JoinHandle<(u32, u32)>) {
    let stop = Arc::new(AtomicBool::new(false));
    let mongo = mongo.clone();
    let flag = stop.clone();
    let task = tokio::spawn(async move {
        let mut rounds = 0u32;
        let mut suspended_seen = 0u32;
        while !flag.load(Ordering::SeqCst) {
            let guard = yggdrasil_telephony::config_gen::lock_generation().await;
            if status(&mongo, slug).await == Some(TenantStatus::Suspended) {
                suspended_seen += 1;
            }
            drop(guard);
            rounds += 1;
            tokio::task::yield_now().await;
        }
        (rounds, suspended_seen)
    });
    (stop, task)
}

fn fail_at(env: &Env, point: FailPoint) {
    *env.ctx.fail_at.lock().unwrap() = Some(point);
}

#[tokio::test]
async fn restore_tenant_rollback_keeps_todays_voicemail_when_settings_exclude_it() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    assert!(
        verify(&env.ctx.dir.join(&done.name), &env.ctx.keys)
            .unwrap()
            .segreterie
    );
    settings::save_settings(
        &env.mongo.control(),
        &BackupSettings {
            includi_segreterie: false,
            ..BackupSettings::default()
        },
    )
    .await
    .unwrap();
    // Un messaggio arrivato dopo il backup.
    let inbox = voicemail_dir(&env.data_dir, "acme")
        .join("100")
        .join("INBOX");
    std::fs::write(inbox.join("msg0001.txt"), "[message]\norigtime=2\n").unwrap();
    std::fs::write(inbox.join("msg0001.wav"), "voce di oggi").unwrap();
    let voicemail_before = files_under(&voicemail_dir(&env.data_dir, "acme"));

    let regen = FakeRegen::new(&env.mongo, 1);
    let err = restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap_err();
    let RestoreError::RolledBack { safety_backup, .. } = &err else {
        panic!("atteso RolledBack, trovato {err:?}");
    };
    // Il backup di sicurezza ha le segreterie nonostante le impostazioni.
    assert!(
        verify(&env.ctx.dir.join(safety_backup), &env.ctx.keys)
            .unwrap()
            .segreterie
    );
    assert_eq!(
        files_under(&voicemail_dir(&env.data_dir, "acme")),
        voicemail_before
    );
    assert_eq!(status(&env.mongo, "acme").await, Some(TenantStatus::Active));
}

#[tokio::test]
async fn restore_tenant_failure_inside_collection_swap_rolls_back() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    rename_extension(&env.mongo, "acme", "100", "Dopo il backup").await;
    rename_extension(&env.mongo, "acme", "101", "Anche questo").await;
    std::fs::write(env.data_dir.join("sounds/acme/dopo.wav"), "dopo").unwrap();
    let before = snapshot(&env.mongo, "acme").await;
    let sounds_before = files_under(&env.data_dir.join("sounds/acme"));
    let voicemail_before = files_under(&voicemail_dir(&env.data_dir, "acme"));

    // Alcune collezioni già scambiate, il tenant sospeso.
    fail_at(&env, FailPoint::CollectionSwap(5));
    let (stop, poller) = spawn_poller(&env.mongo, "acme");
    let regen = FakeRegen::new(&env.mongo, 0);
    let err = restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap_err();
    stop.store(true, Ordering::SeqCst);
    let (rounds, suspended_seen) = poller.await.unwrap();
    let RestoreError::RolledBack { cause, .. } = &err else {
        panic!("atteso RolledBack, trovato {err:?}");
    };
    assert!(cause.contains("guasto simulato"), "{cause}");
    assert_eq!(snapshot(&env.mongo, "acme").await, before);
    assert_eq!(
        files_under(&env.data_dir.join("sounds/acme")),
        sounds_before
    );
    assert_eq!(
        files_under(&voicemail_dir(&env.data_dir, "acme")),
        voicemail_before
    );
    assert_eq!(status(&env.mongo, "acme").await, Some(TenantStatus::Active));
    // Solo la rigenerazione del ritorno indietro, mai con il tenant sospeso.
    assert_eq!(regen.calls.load(Ordering::SeqCst), 1);
    assert!(!regen.saw_suspended.load(Ordering::SeqCst));
    assert!(rounds > 0);
    assert_eq!(suspended_seen, 0);
    let dbs = env
        .mongo
        .control()
        .client()
        .list_database_names()
        .await
        .unwrap();
    assert!(!dbs.iter().any(|d| d.contains("__ripristino")), "{dbs:?}");
}

#[tokio::test]
async fn restore_tenant_failure_inside_file_swap_rolls_back() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    rename_extension(&env.mongo, "acme", "100", "Dopo il backup").await;
    std::fs::remove_file(env.data_dir.join("sounds/acme/benvenuto.wav")).unwrap();
    std::fs::write(env.data_dir.join("sounds/acme/dopo.wav"), "dopo").unwrap();
    let inbox = voicemail_dir(&env.data_dir, "acme")
        .join("100")
        .join("INBOX");
    std::fs::write(inbox.join("msg0001.wav"), "voce di oggi").unwrap();
    let before = snapshot(&env.mongo, "acme").await;
    let sounds_before = files_under(&env.data_dir.join("sounds/acme"));
    let voicemail_before = files_under(&voicemail_dir(&env.data_dir, "acme"));

    // Audio già scambiati, segreterie no.
    fail_at(&env, FailPoint::FileSwap);
    let (stop, poller) = spawn_poller(&env.mongo, "acme");
    let regen = FakeRegen::new(&env.mongo, 0);
    let err = restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap_err();
    stop.store(true, Ordering::SeqCst);
    let (_, suspended_seen) = poller.await.unwrap();
    assert!(matches!(err, RestoreError::RolledBack { .. }), "{err:?}");
    assert_eq!(snapshot(&env.mongo, "acme").await, before);
    assert_eq!(
        files_under(&env.data_dir.join("sounds/acme")),
        sounds_before
    );
    assert_eq!(
        files_under(&voicemail_dir(&env.data_dir, "acme")),
        voicemail_before
    );
    assert_eq!(status(&env.mongo, "acme").await, Some(TenantStatus::Active));
    assert_eq!(suspended_seen, 0);
    assert!(!regen.saw_suspended.load(Ordering::SeqCst));
    assert_eq!(names_in(&env.data_dir.join("sounds")), ["acme", "beta"]);
}

#[tokio::test]
async fn restore_tenant_failure_while_creating_a_missing_tenant_removes_it() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    env.mongo
        .control()
        .collection::<Document>("tenants")
        .delete_one(doc! { "_id": "beta" })
        .await
        .unwrap();
    let db = tenant_db(&env.mongo, "beta");
    for name in db.list_collection_names().await.unwrap() {
        db.collection::<Document>(&name).drop().await.unwrap();
    }

    fail_at(&env, FailPoint::CollectionSwap(3));
    let regen = FakeRegen::new(&env.mongo, 0);
    let err = restore_tenant(&env.ctx, &regen, &done.name, "beta")
        .await
        .unwrap_err();
    assert!(matches!(err, RestoreError::RolledBack { .. }), "{err:?}");
    assert_eq!(status(&env.mongo, "beta").await, None);
    assert!(db.list_collection_names().await.unwrap().is_empty());
    assert_eq!(regen.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn restore_keeps_a_suspended_tenant_suspended() {
    let env = env().await;
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    assert!(
        yggdrasil_db::set_tenant_status(
            &env.mongo,
            &slug,
            TenantStatus::Active,
            TenantStatus::Suspended
        )
        .await
        .unwrap()
    );
    rename_extension(&env.mongo, "acme", "100", "Dopo il backup").await;

    // Riuscito: dati del backup, ancora sospeso.
    let regen = FakeRegen::new(&env.mongo, 0);
    restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap();
    assert_eq!(
        extension_name(&env.mongo, "acme", "100").await.as_deref(),
        Some("Mario Rossi")
    );
    assert_eq!(
        status(&env.mongo, "acme").await,
        Some(TenantStatus::Suspended)
    );

    // Rigenerazione fallita: ritorno indietro, ancora sospeso.
    rename_extension(&env.mongo, "acme", "100", "Di nuovo dopo").await;
    let regen = FakeRegen::new(&env.mongo, 1);
    let err = restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap_err();
    assert!(matches!(err, RestoreError::RolledBack { .. }), "{err:?}");
    assert_eq!(
        extension_name(&env.mongo, "acme", "100").await.as_deref(),
        Some("Di nuovo dopo")
    );
    assert_eq!(
        status(&env.mongo, "acme").await,
        Some(TenantStatus::Suspended)
    );

    // Guasto a metà scambio: idem.
    fail_at(&env, FailPoint::CollectionSwap(4));
    let regen = FakeRegen::new(&env.mongo, 0);
    let err = restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap_err();
    assert!(matches!(err, RestoreError::RolledBack { .. }), "{err:?}");
    assert_eq!(
        extension_name(&env.mongo, "acme", "100").await.as_deref(),
        Some("Di nuovo dopo")
    );
    assert_eq!(
        status(&env.mongo, "acme").await,
        Some(TenantStatus::Suspended)
    );
}

/// I campi nuovi di utenti e ruoli viaggiano nel backup del tenant: dopo il
/// ripristino `active`, `must_change_password`, `auth_source` degli utenti
/// e `description` dei ruoli sono quelli del momento del backup.
#[tokio::test]
async fn tenant_restore_keeps_user_fields() {
    let env = env().await;
    let db = tenant_db(&env.mongo, "acme");
    let user = yggdrasil_auth::user::create_user(&db, "Mario Rossi", "mrossi", None, "password123")
        .await
        .unwrap();
    let users = db.collection::<Document>("users");
    users
        .update_one(
            doc! { "_id": &user.user_id },
            doc! { "$set": { "active": false, "must_change_password": true } },
        )
        .await
        .unwrap();
    db.collection::<yggdrasil_acl::Role>("roles")
        .insert_one(yggdrasil_acl::Role {
            slug: "operatori".to_string(),
            name: "Operatori".to_string(),
            description: Some("Centralino del piano terra".to_string()),
            priority: 10,
            grants: vec![],
            is_system: false,
        })
        .await
        .unwrap();
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();

    users
        .update_one(
            doc! { "_id": &user.user_id },
            doc! {
                "$set": { "active": true, "must_change_password": false },
                "$unset": { "auth_source": "" },
            },
        )
        .await
        .unwrap();
    db.collection::<Document>("roles")
        .update_one(
            doc! { "_id": "operatori" },
            doc! { "$unset": { "description": "" } },
        )
        .await
        .unwrap();

    let regen = FakeRegen::new(&env.mongo, 0);
    restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap();

    let raw = users
        .find_one(doc! { "_id": &user.user_id })
        .await
        .unwrap()
        .unwrap();
    assert!(!raw.get_bool("active").unwrap(), "{raw:?}");
    assert!(raw.get_bool("must_change_password").unwrap(), "{raw:?}");
    assert_eq!(
        raw.get_document("auth_source")
            .unwrap()
            .get_str("kind")
            .unwrap(),
        "local"
    );
    let role = db
        .collection::<yggdrasil_acl::Role>("roles")
        .find_one(doc! { "_id": "operatori" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        role.description.as_deref(),
        Some("Centralino del piano terra")
    );
}

/// Applicazioni e token entrano nel backup del tenant, ma dei token solo
/// l'hash del segreto: l'archivio non contiene né il valore né il segreto.
/// Il ripristino rimette i due documenti uguali.
#[tokio::test]
async fn tenant_backup_has_token_hash_only() {
    use yggdrasil_auth::app_token::{
        APP_TOKENS_COLLECTION, APPLICATIONS_COLLECTION, AppTokenDoc, ApplicationDoc, generate_token,
    };
    use yggdrasil_server::backup::archive::for_each_member;

    let env = env().await;
    let slug = TenantSlug::parse("acme").unwrap();
    let db = tenant_db(&env.mongo, "acme");
    let now = DateTime::from_millis(1_800_000_000_000);
    let app = ApplicationDoc {
        id: "6f1c2a52-8b5e-4c1e-9a43-2f0d6c7e8a91".to_string(),
        name: "Gestionale".to_string(),
        description: Some("Sincronizza la rubrica".to_string()),
        grants: vec![yggdrasil_acl::GrantEntry {
            module: yggdrasil_acl::Module::Contacts,
            level: yggdrasil_acl::Level::Scrittura,
        }],
        active: true,
        created_at: now,
        updated_at: now,
        created_by: "u1".to_string(),
    };
    let token = generate_token(&slug);
    let secret = token.value.rsplit('_').next().unwrap().to_string();
    let token_doc = AppTokenDoc {
        id: token.id.clone(),
        app_id: app.id.clone(),
        label: Some("server".to_string()),
        secret_hash: token.secret_hash.clone(),
        created_at: now,
        created_by: "u1".to_string(),
        expires_at: None,
        last_used_at: None,
        revoked_at: None,
        revoked_by: None,
    };
    db.collection::<ApplicationDoc>(APPLICATIONS_COLLECTION)
        .insert_one(&app)
        .await
        .unwrap();
    db.collection::<AppTokenDoc>(APP_TOKENS_COLLECTION)
        .insert_one(&token_doc)
        .await
        .unwrap();
    let apps_before = docs(&db, APPLICATIONS_COLLECTION).await;
    let tokens_before = docs(&db, APP_TOKENS_COLLECTION).await;
    assert_eq!(apps_before.len(), 1);
    assert_eq!(tokens_before.len(), 1);

    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    let path = env.ctx.dir.join(&done.name);
    let keys = KeyRing::load_or_create(&env.ctx.dir).unwrap();
    let manifest = verify(&path, &keys).unwrap();
    let mut members: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for_each_member(&path, &keys, &manifest, |name, reader| {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(reader, &mut bytes).unwrap();
        members.insert(name.to_string(), bytes);
        Ok(())
    })
    .unwrap();
    let tokens_member = members
        .get("mongo/tenant_acme/app_tokens.bson")
        .unwrap_or_else(|| panic!("token assenti: {:?}", members.keys()));
    assert!(members.contains_key("mongo/tenant_acme/applications.bson"));
    let contains = |haystack: &[u8], needle: &str| {
        haystack
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
    };
    assert!(contains(tokens_member, &token.secret_hash));
    for (name, bytes) in &members {
        assert!(!contains(bytes, &secret), "segreto in {name}");
        assert!(!contains(bytes, &token.value), "valore in {name}");
    }

    db.collection::<Document>(APPLICATIONS_COLLECTION)
        .delete_many(doc! {})
        .await
        .unwrap();
    db.collection::<Document>(APP_TOKENS_COLLECTION)
        .delete_many(doc! {})
        .await
        .unwrap();
    let regen = FakeRegen::new(&env.mongo, 0);
    restore_tenant(&env.ctx, &regen, &done.name, "acme")
        .await
        .unwrap();
    assert_eq!(docs(&db, APPLICATIONS_COLLECTION).await, apps_before);
    assert_eq!(docs(&db, APP_TOKENS_COLLECTION).await, tokens_before);
}
