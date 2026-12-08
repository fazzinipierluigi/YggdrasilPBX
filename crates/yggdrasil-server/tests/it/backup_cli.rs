//! Riga di comando dei backup con MongoDB reale: `yggdrasil backup` con
//! `--uscita`, controllo del proprietario della cartella e ripristino
//! completo a freddo (§7.3 e §8.1 della spec del backup).

use crate::common;

use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::TryStreamExt;
use mongodb::bson::{Document, doc};
use yggdrasil_db::{MongoContext, TenantSlug, provision_tenant};
use yggdrasil_server::backup::archive::{KEYS_FILE, KeyRing, verify};
use yggdrasil_server::backup::catalog::TENANT_INCLUDED;
use yggdrasil_server::backup::cli::{
    FullRestoreError, RestoreArgs, check_owner_as, full_restore, run_cli_backup,
};
use yggdrasil_server::backup::manifest::{BackupKind, Summary};
use yggdrasil_server::backup::ops::{BackupCtx, run_backup};
use yggdrasil_server::backup::settings::{self, BackupSettings, Outcome};
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::voicemail::{Secret, VoicemailBox, set_box};

const TENANT_SETS: [&yggdrasil_db::MigrationSet; 3] = [
    &yggdrasil_acl::SEED_MIGRATIONS,
    &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
    &yggdrasil_auth::user::USER_MIGRATIONS,
];

const BASE_CONFIG: &str = r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"
"#;

struct Env {
    _mongo: common::TestMongo,
    tmp: tempfile::TempDir,
    mongo: Arc<MongoContext>,
    ctx: BackupCtx,
    data_dir: PathBuf,
    config: PathBuf,
    socket: PathBuf,
}

fn asterisk_document(data_dir: &Path, config_dir: &Path, version: &str) -> Document {
    let key_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [0u8; 32]);
    doc! {
        "_id": "asterisk",
        "data_dir": data_dir.to_str().unwrap(),
        "config_dir": config_dir.to_str().unwrap(),
        "download_url": "https://example.invalid/asterisk.tar.gz",
        "public_keys": [key_b64],
        "version": version,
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

fn voicemail_dir(data_dir: &Path, slug: &str) -> PathBuf {
    yggdrasil_asterisk_supervisor::voicemail_spool_dir(data_dir).join(format!("tenant-{slug}"))
}

fn tenant_db(mongo: &MongoContext, slug: &str) -> mongodb::Database {
    mongo.tenant(&TenantSlug::parse(slug).unwrap())
}

/// Tenant con migrazioni vere, interni 100 e 101, casella 100, un audio e un
/// messaggio di segreteria.
async fn add_tenant(mongo: &MongoContext, data_dir: &Path, slug: &str) {
    provision_tenant(
        mongo,
        TenantSlug::parse(slug).unwrap(),
        &format!("Tenant {slug}"),
        &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS,
        &TENANT_SETS,
    )
    .await
    .unwrap();
    let db = tenant_db(mongo, slug);
    for number in ["100", "101"] {
        create_extension(&db, number, "Mario Rossi", slug)
            .await
            .unwrap();
    }
    let mut mailbox = VoicemailBox::new("100");
    mailbox.enabled = true;
    mailbox.pin = Secret::new("4711");
    set_box(&db, &mailbox).await.unwrap();
    let sounds = data_dir.join("sounds").join(slug);
    std::fs::create_dir_all(&sounds).unwrap();
    std::fs::write(sounds.join("benvenuto.wav"), format!("audio di {slug}")).unwrap();
    let inbox = voicemail_dir(data_dir, slug).join("100").join("INBOX");
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::write(inbox.join("msg0000.txt"), "[message]\norigtime=1\n").unwrap();
    std::fs::write(inbox.join("msg0000.wav"), "voce").unwrap();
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
    control
        .collection::<Document>("platform_config")
        .insert_one(asterisk_document(&data_dir, &config_dir, "22.0.1"))
        .await
        .unwrap();
    add_tenant(&mongo, &data_dir, "acme").await;
    add_tenant(&mongo, &data_dir, "beta").await;
    let ctx = BackupCtx::from_platform(mongo.clone(), tmp.path().join("backups"))
        .await
        .unwrap();
    let socket = tmp.path().join("tui.sock");
    let config = tmp.path().join("config.toml");
    std::fs::write(
        &config,
        format!(
            "{BASE_CONFIG}\n[tui]\nsocket = \"{}\"\n",
            socket.to_str().unwrap()
        ),
    )
    .unwrap();
    Env {
        _mongo: test_mongo,
        tmp,
        mongo,
        ctx,
        data_dir,
        config,
        socket,
    }
}

fn args(env: &Env, file: &Path, chiave: Option<PathBuf>) -> RestoreArgs {
    RestoreArgs {
        file: file.to_path_buf(),
        chiave,
        config: env.config.clone(),
        si: true,
    }
}

/// Conferma sempre, contando le chiamate.
fn yes(count: &mut usize) -> impl FnMut(&Summary) -> bool + '_ {
    move |_| {
        *count += 1;
        true
    }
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

async fn platform_config(mongo: &MongoContext, id: &str) -> Option<Document> {
    mongo
        .control()
        .collection::<Document>("platform_config")
        .find_one(doc! { "_id": id })
        .await
        .unwrap()
}

async fn backup_file(env: &Env) -> PathBuf {
    let done = run_backup(&env.ctx, BackupKind::Manual).await.unwrap();
    env.ctx.dir.join(done.name)
}

// ------------------------------------------------------------ ripristino

#[tokio::test]
async fn full_restore_rebuilds_dbs_indexes_and_files() {
    let env = env().await;
    let acme_before = snapshot(&env.mongo, "acme").await;
    let beta_before = snapshot(&env.mongo, "beta").await;
    let sounds_before = files_under(&env.data_dir.join("sounds"));
    let voicemail_before = files_under(&voicemail_dir(&env.data_dir, "acme"));
    let file = backup_file(&env).await;

    // Disastro: collezione cancellata (indici compresi), documenti cambiati,
    // file spariti o aggiunti, hash dei PIN scritti.
    let acme = tenant_db(&env.mongo, "acme");
    acme.collection::<Document>("extensions")
        .drop()
        .await
        .unwrap();
    tenant_db(&env.mongo, "beta")
        .collection::<Document>("users")
        .delete_many(doc! {})
        .await
        .unwrap();
    acme.collection::<Document>("voicemail_written_pins")
        .insert_one(doc! { "_id": "100", "hash": "vecchio" })
        .await
        .unwrap();
    std::fs::remove_dir_all(env.data_dir.join("sounds/beta")).unwrap();
    std::fs::write(env.data_dir.join("sounds/acme/nuovo.wav"), "nuovo").unwrap();
    std::fs::remove_dir_all(voicemail_dir(&env.data_dir, "acme").join("100")).unwrap();

    let mut asked = 0;
    let report = full_restore(&env.ctx, &args(&env, &file, None), &mut yes(&mut asked))
        .await
        .unwrap();
    assert_eq!(asked, 1);
    assert!(report.orphan_tenant_dbs.is_empty());
    assert_eq!(snapshot(&env.mongo, "acme").await, acme_before);
    assert_eq!(snapshot(&env.mongo, "beta").await, beta_before);
    assert_eq!(files_under(&env.data_dir.join("sounds")), sounds_before);
    assert_eq!(
        files_under(&voicemail_dir(&env.data_dir, "acme")),
        voicemail_before
    );
    // §7.4: gli hash dei PIN dei tenant ripristinati sono vuoti.
    assert!(docs(&acme, "voicemail_written_pins").await.is_empty());
    // Niente DB temporanei né cartelle di appoggio rimaste.
    let dbs = env
        .mongo
        .control()
        .client()
        .list_database_names()
        .await
        .unwrap();
    assert!(!dbs.iter().any(|d| d.contains("__ripristino")), "{dbs:?}");
    let leftovers: Vec<String> = std::fs::read_dir(&env.ctx.dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".ripristino"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[tokio::test]
async fn full_restore_on_empty_db_recreates_excluded_indexes() {
    let env = env().await;
    let acme = tenant_db(&env.mongo, "acme");
    add_excluded_indexes(&acme).await;
    // Una collezione esclusa con il solo indice `_id_`.
    acme.create_collection("audit_log").await.unwrap();
    let excluded = [
        "parked_calls",
        "recordings",
        "voicemail_notifications",
        "cdr",
        "audit_log",
    ];
    let mut before = Vec::new();
    for name in excluded {
        before.push(index_names(&acme, name).await);
    }
    let file = backup_file(&env).await;

    // Macchina nuova: nessuna collezione.
    for name in acme.list_collection_names().await.unwrap() {
        acme.collection::<Document>(&name).drop().await.unwrap();
    }
    let mut asked = 0;
    full_restore(&env.ctx, &args(&env, &file, None), &mut yes(&mut asked))
        .await
        .unwrap();
    for (name, names) in excluded.iter().zip(before) {
        assert_eq!(index_names(&acme, name).await, names, "{name}");
        assert!(docs(&acme, name).await.is_empty(), "{name}");
    }
    assert!(is_unique(&acme, "parked_calls", "parked_calls_uq").await);
    assert!(is_unique(&acme, "recordings", "recordings_uq").await);
    assert!(
        is_unique(
            &acme,
            "voicemail_notifications",
            "voicemail_notifications_uq"
        )
        .await
    );
}

#[tokio::test]
async fn full_restore_cancelled_touches_nothing() {
    let env = env().await;
    let file = backup_file(&env).await;
    let acme = tenant_db(&env.mongo, "acme");
    acme.collection::<Document>("extensions")
        .delete_one(doc! { "_id": "101" })
        .await
        .unwrap();
    let before = snapshot(&env.mongo, "acme").await;
    let mut seen: Option<Summary> = None;
    let mut refuse = |summary: &Summary| {
        seen = Some(summary.clone());
        false
    };
    let error = full_restore(&env.ctx, &args(&env, &file, None), &mut refuse)
        .await
        .unwrap_err();
    assert!(matches!(error, FullRestoreError::Cancelled), "{error}");
    let summary = seen.unwrap();
    assert_eq!(summary.tenants, ["acme", "beta"]);
    assert_eq!(summary.tipo, BackupKind::Manual);
    assert_eq!(snapshot(&env.mongo, "acme").await, before);
}

#[tokio::test]
async fn full_restore_keeps_target_asterisk_document() {
    let env = env().await;
    let file = backup_file(&env).await;
    let control = env.mongo.control();
    control
        .collection::<Document>("platform_config")
        .update_one(
            doc! { "_id": "asterisk" },
            doc! { "$set": { "version": "23.0.0", "ari_password": "nuova" } },
        )
        .await
        .unwrap();
    let mut asked = 0;
    full_restore(&env.ctx, &args(&env, &file, None), &mut yes(&mut asked))
        .await
        .unwrap();
    let asterisk = platform_config(&env.mongo, "asterisk").await.unwrap();
    assert_eq!(asterisk.get_str("version").unwrap(), "23.0.0");
    assert_eq!(asterisk.get_str("ari_password").unwrap(), "nuova");

    // Senza documento sulla destinazione si usa quello del backup.
    control
        .collection::<Document>("platform_config")
        .delete_one(doc! { "_id": "asterisk" })
        .await
        .unwrap();
    full_restore(&env.ctx, &args(&env, &file, None), &mut yes(&mut asked))
        .await
        .unwrap();
    let asterisk = platform_config(&env.mongo, "asterisk").await.unwrap();
    assert_eq!(asterisk.get_str("version").unwrap(), "22.0.1");
}

#[tokio::test]
async fn full_restore_restores_backup_settings_but_not_outcome() {
    let env = env().await;
    let control = env.mongo.control();
    let in_backup = BackupSettings {
        conserva: 3,
        ora: "04:15".to_string(),
        ..BackupSettings::default()
    };
    settings::save_settings(&control, &in_backup).await.unwrap();
    settings::set_key_saved(&control, true).await.unwrap();
    control
        .collection::<Document>("platform_config")
        .insert_one(doc! { "_id": "security_runtime", "stato": "di oggi" })
        .await
        .unwrap();
    let file = backup_file(&env).await;

    // Dopo il backup: impostazioni, chiave ed esito cambiano.
    let later = BackupSettings {
        conserva: 10,
        ..BackupSettings::default()
    };
    settings::save_settings(&control, &later).await.unwrap();
    settings::set_key_saved(&control, false).await.unwrap();
    let outcome = Outcome {
        at: jiff::Timestamp::now(),
        riuscito: true,
        durata_ms: 5,
        dimensione: Some(1),
        file: Some("dopo".to_string()),
        errore: None,
    };
    settings::record_outcome(&control, &outcome).await.unwrap();

    let mut asked = 0;
    full_restore(&env.ctx, &args(&env, &file, None), &mut yes(&mut asked))
        .await
        .unwrap();
    let (restored, state) = settings::load(&control).await.unwrap();
    assert_eq!(restored, in_backup);
    assert!(!state.chiave_salvata);
    assert_eq!(state.ultimo_esito, Some(outcome));
    // Lo stato in esecuzione della sicurezza resta quello della destinazione.
    let runtime = platform_config(&env.mongo, "security_runtime")
        .await
        .unwrap();
    assert_eq!(runtime.get_str("stato").unwrap(), "di oggi");
}

#[tokio::test]
async fn full_restore_restores_the_provisioning_platform_document() {
    use yggdrasil_telephony::provisioning::{
        PLATFORM_DOC_ID, PlatformProvisioning, load_platform, save_platform,
    };
    let env = env().await;
    let control = env.mongo.control();
    let in_backup = PlatformProvisioning {
        public_url: Some("https://pbx.example.it".to_string()),
        sip_host: Some("sip.example.it".to_string()),
        allow_plain_http: false,
    };
    save_platform(&control, &in_backup).await.unwrap();
    let file = backup_file(&env).await;

    // Dopo il backup il documento cambia, poi sparisce.
    let later = PlatformProvisioning {
        public_url: Some("https://altro.example.it:8443".to_string()),
        sip_host: None,
        allow_plain_http: false,
    };
    save_platform(&control, &later).await.unwrap();
    let mut asked = 0;
    full_restore(&env.ctx, &args(&env, &file, None), &mut yes(&mut asked))
        .await
        .unwrap();
    let restored = load_platform(&control).await.unwrap();
    assert_eq!(restored.public_url, in_backup.public_url);
    assert_eq!(restored.sip_host, in_backup.sip_host);

    control
        .collection::<Document>("platform_config")
        .delete_one(doc! { "_id": PLATFORM_DOC_ID })
        .await
        .unwrap();
    full_restore(&env.ctx, &args(&env, &file, None), &mut yes(&mut asked))
        .await
        .unwrap();
    assert!(platform_config(&env.mongo, PLATFORM_DOC_ID).await.is_some());
    assert_eq!(
        load_platform(&control).await.unwrap().public_url,
        in_backup.public_url
    );
}

#[tokio::test]
async fn full_restore_lists_orphan_tenant_dbs_without_dropping() {
    let env = env().await;
    let file = backup_file(&env).await;
    add_tenant(&env.mongo, &env.data_dir, "gamma").await;
    let mut asked = 0;
    let report = full_restore(&env.ctx, &args(&env, &file, None), &mut yes(&mut asked))
        .await
        .unwrap();
    assert_eq!(report.orphan_tenant_dbs, ["tenant_gamma"]);
    // Il DB resta, il tenant non è più registrato.
    let gamma = tenant_db(&env.mongo, "gamma");
    assert_eq!(docs(&gamma, "extensions").await.len(), 2);
    assert_eq!(
        yggdrasil_db::list_tenant_slugs(&env.mongo).await.unwrap(),
        ["acme", "beta"]
    );
}

#[tokio::test]
async fn full_restore_adds_the_used_identity_first() {
    let env = env().await;
    let file = backup_file(&env).await;
    let keys_path = env.ctx.dir.join(KEYS_FILE);
    let old_identity = std::fs::read_to_string(&keys_path).unwrap();

    // Macchina nuova: un'altra chiave nella cartella dei backup, la vecchia
    // in un file a parte (chiave di recupero salvata dall'amministratore).
    let recovery = env.tmp.path().join("recupero.age-identity");
    std::fs::write(&recovery, &old_identity).unwrap();
    std::fs::remove_file(&keys_path).unwrap();
    let new_ring = KeyRing::load_or_create(&env.ctx.dir).unwrap();
    let new_identity = std::fs::read_to_string(&keys_path).unwrap();
    assert_ne!(new_identity, old_identity);
    let ctx = BackupCtx {
        keys: new_ring,
        ..BackupCtx::from_platform(env.mongo.clone(), env.ctx.dir.clone())
            .await
            .unwrap()
    };

    // Con la sola chiave della macchina il backup non si apre.
    let mut asked = 0;
    let error = full_restore(&ctx, &args(&env, &file, None), &mut yes(&mut asked))
        .await
        .unwrap_err();
    assert!(matches!(error, FullRestoreError::Archive(_)), "{error}");

    let report = full_restore(
        &ctx,
        &args(&env, &file, Some(recovery.clone())),
        &mut yes(&mut asked),
    )
    .await
    .unwrap();
    assert!(report.identity_added);
    let lines: Vec<String> = std::fs::read_to_string(&keys_path)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines, [old_identity.trim(), new_identity.trim()]);
    assert_eq!(
        std::fs::metadata(&keys_path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // Una seconda volta la chiave c'è già: il file non cambia.
    let report = full_restore(
        &ctx,
        &args(&env, &file, Some(recovery)),
        &mut yes(&mut asked),
    )
    .await
    .unwrap();
    assert!(!report.identity_added);
    assert_eq!(
        std::fs::read_to_string(&keys_path).unwrap().lines().count(),
        2
    );
}

#[tokio::test]
async fn full_restore_refuses_when_service_socket_answers() {
    let env = env().await;
    let file = backup_file(&env).await;
    let acme = tenant_db(&env.mongo, "acme");
    acme.collection::<Document>("extensions")
        .delete_one(doc! { "_id": "101" })
        .await
        .unwrap();
    let before = snapshot(&env.mongo, "acme").await;
    let _listener = std::os::unix::net::UnixListener::bind(&env.socket).unwrap();
    let mut asked = 0;
    let error = full_restore(&env.ctx, &args(&env, &file, None), &mut yes(&mut asked))
        .await
        .unwrap_err();
    assert!(
        matches!(error, FullRestoreError::ServiceRunning(_)),
        "{error}"
    );
    assert_eq!(asked, 0);
    assert_eq!(snapshot(&env.mongo, "acme").await, before);
}

#[tokio::test]
async fn full_restore_writes_the_audit_entry() {
    let env = env().await;
    let file = backup_file(&env).await;
    let mut asked = 0;
    full_restore(&env.ctx, &args(&env, &file, None), &mut yes(&mut asked))
        .await
        .unwrap();
    let entries = docs(&env.mongo.control(), "platform_audit").await;
    let full: Vec<&Document> = entries
        .iter()
        .filter(|e| e.get_str("action") == Ok("backup.restore.full"))
        .collect();
    assert_eq!(full.len(), 1, "{entries:?}");
    assert_eq!(full[0].get_str("user").unwrap(), "cli");
    assert_eq!(
        full[0].get_str("subject").unwrap(),
        file.file_name().unwrap().to_str().unwrap()
    );
}

// ---------------------------------------------------------------- backup

#[tokio::test]
async fn backup_cli_output_dir_writes_a_verifiable_file() {
    let env = env().await;
    let out = env.tmp.path().join("chiavetta");
    std::fs::create_dir_all(&out).unwrap();
    let (path, size) = run_cli_backup(&env.ctx, Some(&out)).await.unwrap();
    assert_eq!(path.parent().unwrap(), out);
    let name = path.file_name().unwrap().to_str().unwrap();
    assert!(name.ends_with("-manuale.yggbak"), "{name}");
    let meta = std::fs::metadata(&path).unwrap();
    assert_eq!(meta.len(), size);
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let manifest = verify(&path, &env.ctx.keys).unwrap();
    assert_eq!(manifest.tipo, BackupKind::Manual);
    // Senza `--uscita` il file resta nella cartella dei backup.
    let (path, _) = run_cli_backup(&env.ctx, None).await.unwrap();
    assert_eq!(path.parent().unwrap(), env.ctx.dir);
}

#[test]
fn commands_refuse_a_different_user() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = std::fs::metadata(tmp.path()).unwrap().uid();
    let command = "/usr/bin/yggdrasil backup";
    assert_eq!(check_owner_as(tmp.path(), owner, command, false), Ok(()));
    let error = check_owner_as(tmp.path(), owner + 1, command, false).unwrap_err();
    assert!(
        error.contains("runuser -u yggdrasil -- /usr/bin/yggdrasil backup"),
        "{error}"
    );
    let error = check_owner_as(tmp.path(), owner + 1, command, true).unwrap_err();
    assert!(
        error.contains("su -s /bin/sh yggdrasil -c '/usr/bin/yggdrasil backup'"),
        "{error}"
    );
    // Cartella mancante: la crea (0700) solo il proprietario del padre.
    let missing = tmp.path().join("manca");
    let error = check_owner_as(&missing, owner + 1, command, false).unwrap_err();
    assert!(error.contains("runuser -u yggdrasil --"), "{error}");
    assert!(!missing.exists());
    assert_eq!(check_owner_as(&missing, owner, command, false), Ok(()));
    let mode = std::fs::metadata(&missing).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}
