//! Backup e ripristino del portafoglio credenziali (Fase 5, pezzo 1, spec
//! §10): la chiave maestra nell'archivio, i tre casi del ripristino e il
//! conteggio dei segreti non decifrabili.

use crate::common;
use crate::common::ui::tenant_db_of;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mongodb::bson::spec::BinarySubtype;
use mongodb::bson::{Binary, DateTime, Document, doc, oid::ObjectId};
use yggdrasil_db::{MongoContext, TenantSlug, provision_tenant};
use yggdrasil_server::backup::archive::{KeyRing, verify};
use yggdrasil_server::backup::cli::{FullRestoreError, RestoreArgs, full_restore};
use yggdrasil_server::backup::manifest::{BackupKind, Summary};
use yggdrasil_server::backup::ops::{
    BackupCtx, RegenFuture, Regenerate, RestoreReport, restore_tenant, run_backup,
};
use yggdrasil_vault::crypto::{KEY_LEN, MasterKey, seal};
use yggdrasil_vault::keyfile::{key_path, read_key, write_key};
use yggdrasil_vault::{VAULT_MIGRATIONS, Vault};

const TENANT_SETS: [&yggdrasil_db::MigrationSet; 4] = [
    &yggdrasil_acl::SEED_MIGRATIONS,
    &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
    &yggdrasil_auth::user::USER_MIGRATIONS,
    &VAULT_MIGRATIONS,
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
}

fn key(byte: u8) -> MasterKey {
    MasterKey::from_bytes([byte; KEY_LEN])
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
    let key_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [0u8; 32]);
    control
        .collection::<Document>("platform_config")
        .insert_one(doc! {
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
        })
        .await
        .unwrap();
    for slug in ["acme", "beta"] {
        provision_tenant(
            &mongo,
            TenantSlug::parse(slug).unwrap(),
            &format!("Tenant {slug}"),
            &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS,
            &TENANT_SETS,
        )
        .await
        .unwrap();
    }
    let ctx = BackupCtx {
        vault_dir: data_dir.clone(),
        ..BackupCtx::from_platform(mongo.clone(), tmp.path().join("backups"))
            .await
            .unwrap()
    };
    Env {
        _mongo: test_mongo,
        tmp,
        mongo,
        ctx,
        data_dir,
    }
}

/// Rigenerazione finta che porta il portafoglio del «server in esecuzione».
struct VaultRegen {
    vault: Vault,
}

impl Regenerate for VaultRegen {
    fn regenerate_after_restore<'a>(&'a self, _slug: &'a str) -> RegenFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn vault(&self) -> Option<&Vault> {
        Some(&self.vault)
    }
}

/// Inserisce un segreto cifrato con `master` e ne restituisce l'id.
async fn insert_secret(
    mongo: &MongoContext,
    slug: &str,
    master: &MasterKey,
    name: &str,
    plain: &str,
) -> ObjectId {
    let id = ObjectId::new();
    let sealed = seal(master, slug, &id.to_hex(), plain.as_bytes()).unwrap();
    let binary = |bytes: &[u8]| Binary {
        subtype: BinarySubtype::Generic,
        bytes: bytes.to_vec(),
    };
    let now = DateTime::now();
    tenant_db_of(mongo, slug)
        .collection::<Document>("vault_secrets")
        .insert_one(doc! {
            "_id": id,
            "name": name,
            "name_lower": name.to_lowercase(),
            "description": "",
            "kind": "token",
            "value": {
                "v": i64::from(sealed.v),
                "key_version": i64::from(sealed.key_version),
                "nonce": binary(&sealed.nonce),
                "ciphertext": binary(&sealed.ciphertext),
            },
            "value_hint": "",
            "value_updated_at": now,
            "created_at": now,
            "updated_at": now,
        })
        .await
        .unwrap();
    id
}

/// Il valore in chiaro del segreto, decifrato con `master`.
async fn resolve(
    mongo: &MongoContext,
    slug: &str,
    master: &MasterKey,
    id: ObjectId,
) -> Option<String> {
    let vault = Vault::without_key(Path::new("/nonexistent"));
    vault.install_key(master.clone());
    vault
        .resolve(&tenant_db_of(mongo, slug), slug, &id.to_hex())
        .await
        .ok()
        .map(|secret| secret.value.to_string())
}

async fn backup(env: &Env) -> String {
    run_backup(&env.ctx, BackupKind::Manual).await.unwrap().name
}

fn members(env: &Env, name: &str) -> Vec<String> {
    let keys = KeyRing::load_or_create(&env.ctx.dir).unwrap();
    verify(&env.ctx.dir.join(name), &keys)
        .unwrap()
        .members
        .into_iter()
        .map(|m| m.path)
        .collect()
}

async fn restore(env: &Env, vault: &Vault, name: &str, slug: &str) -> RestoreReport {
    let regen = VaultRegen {
        vault: vault.clone(),
    };
    restore_tenant(&env.ctx, &regen, name, slug).await.unwrap()
}

#[tokio::test]
async fn backup_contains_key_when_present() {
    let env = env().await;
    write_key(&key_path(&env.data_dir), &key(1)).unwrap();
    let name = backup(&env).await;
    assert!(members(&env, &name).contains(&"vault/master.key".to_string()));
}

#[tokio::test]
async fn backup_without_key_when_absent() {
    let env = env().await;
    let name = backup(&env).await;
    assert!(!members(&env, &name).iter().any(|m| m.starts_with("vault/")));
}

#[tokio::test]
async fn restore_on_fresh_machine_writes_key() {
    let env = env().await;
    write_key(&key_path(&env.data_dir), &key(1)).unwrap();
    let id = insert_secret(&env.mongo, "acme", &key(1), "api", "valore-uno").await;
    let name = backup(&env).await;

    // Macchina nuova: senza chiave, con il server che non ne ha una.
    std::fs::remove_dir_all(env.data_dir.join("vault")).unwrap();
    let vault = Vault::without_key(&env.data_dir);
    let report = restore(&env, &vault, &name, "acme").await;

    assert_eq!(report.vault_undecryptable, 0);
    let path = key_path(&env.data_dir);
    assert_eq!(
        read_key(&path).unwrap().unwrap().as_bytes(),
        key(1).as_bytes()
    );
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert!(vault.has_key(), "il servizio in esecuzione la tiene subito");
    assert_eq!(
        resolve(&env.mongo, "acme", &key(1), id).await.as_deref(),
        Some("valore-uno")
    );
}

#[tokio::test]
async fn restore_same_key_noop() {
    let env = env().await;
    write_key(&key_path(&env.data_dir), &key(1)).unwrap();
    let id = insert_secret(&env.mongo, "acme", &key(1), "api", "valore-uno").await;
    let name = backup(&env).await;
    let before = std::fs::read(key_path(&env.data_dir)).unwrap();
    let nonce_before = secret_value(&env.mongo, "acme", id).await;

    let vault = Vault::load(&env.data_dir).unwrap();
    let report = restore(&env, &vault, &name, "acme").await;

    assert_eq!(report.vault_undecryptable, 0);
    assert_eq!(std::fs::read(key_path(&env.data_dir)).unwrap(), before);
    assert_eq!(secret_value(&env.mongo, "acme", id).await, nonce_before);
    assert_eq!(
        resolve(&env.mongo, "acme", &key(1), id).await.as_deref(),
        Some("valore-uno")
    );
}

#[tokio::test]
async fn restore_reencrypts_with_local_key() {
    let env = env().await;
    write_key(&key_path(&env.data_dir), &key(1)).unwrap();
    let acme = insert_secret(&env.mongo, "acme", &key(1), "api", "valore-acme").await;
    let name = backup(&env).await;

    // La macchina ha un'altra chiave, con un segreto di un altro tenant.
    write_key(&key_path(&env.data_dir), &key(2)).unwrap();
    let beta = insert_secret(&env.mongo, "beta", &key(2), "altro", "valore-beta").await;
    let local = std::fs::read(key_path(&env.data_dir)).unwrap();
    let vault = Vault::load(&env.data_dir).unwrap();
    let report = restore(&env, &vault, &name, "acme").await;

    assert_eq!(report.vault_undecryptable, 0);
    assert_eq!(std::fs::read(key_path(&env.data_dir)).unwrap(), local);
    assert_eq!(
        resolve(&env.mongo, "acme", &key(2), acme).await.as_deref(),
        Some("valore-acme")
    );
    assert_eq!(resolve(&env.mongo, "acme", &key(1), acme).await, None);
    assert_eq!(
        resolve(&env.mongo, "beta", &key(2), beta).await.as_deref(),
        Some("valore-beta")
    );
}

#[tokio::test]
async fn restore_reports_undecryptable() {
    let env = env().await;
    write_key(&key_path(&env.data_dir), &key(1)).unwrap();
    let good = insert_secret(&env.mongo, "acme", &key(1), "buono", "valore-buono").await;
    let bad = insert_secret(&env.mongo, "acme", &key(1), "rotto", "valore-rotto").await;
    // Documento manomesso: l'impronta del cifrato non torna.
    tenant_db_of(&env.mongo, "acme")
        .collection::<Document>("vault_secrets")
        .update_one(
            doc! { "_id": bad },
            doc! { "$set": { "value.ciphertext": Binary {
                subtype: BinarySubtype::Generic,
                bytes: vec![7u8; 24],
            } } },
        )
        .await
        .unwrap();
    let name = backup(&env).await;
    write_key(&key_path(&env.data_dir), &key(2)).unwrap();

    let vault = Vault::load(&env.data_dir).unwrap();
    let report = restore(&env, &vault, &name, "acme").await;

    assert_eq!(report.vault_undecryptable, 1);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("1 segreto del portafoglio non decifrabile")),
        "{:?}",
        report.warnings
    );
    assert!(
        report.warnings.iter().all(|w| !w.contains("rotto")),
        "il nome del segreto non compare"
    );
    assert_eq!(
        resolve(&env.mongo, "acme", &key(2), good).await.as_deref(),
        Some("valore-buono")
    );
    assert_eq!(resolve(&env.mongo, "acme", &key(2), bad).await, None);
}

#[tokio::test]
async fn hot_restore_with_missing_file_rewrites_in_memory_key() {
    let env = env().await;
    write_key(&key_path(&env.data_dir), &key(1)).unwrap();
    let id = insert_secret(&env.mongo, "acme", &key(1), "api", "valore-uno").await;
    let name = backup(&env).await;

    // Il servizio ha in memoria un'altra chiave e il file è sparito.
    write_key(&key_path(&env.data_dir), &key(2)).unwrap();
    let vault = Vault::load(&env.data_dir).unwrap();
    std::fs::remove_dir_all(env.data_dir.join("vault")).unwrap();
    let report = restore(&env, &vault, &name, "acme").await;

    assert_eq!(report.vault_undecryptable, 0);
    assert_eq!(
        read_key(&key_path(&env.data_dir))
            .unwrap()
            .unwrap()
            .as_bytes(),
        key(2).as_bytes(),
        "si riscrive la chiave in uso, non quella dell'archivio"
    );
    assert_eq!(
        resolve(&env.mongo, "acme", &key(2), id).await.as_deref(),
        Some("valore-uno")
    );
}

#[tokio::test]
async fn hot_restore_with_file_different_from_memory_warns() {
    let env = env().await;
    write_key(&key_path(&env.data_dir), &key(1)).unwrap();
    let id = insert_secret(&env.mongo, "acme", &key(1), "api", "valore-uno").await;
    let name = backup(&env).await;

    // In memoria la chiave 2, sul file la 3: nessuna ricifratura.
    write_key(&key_path(&env.data_dir), &key(2)).unwrap();
    let vault = Vault::load(&env.data_dir).unwrap();
    write_key(&key_path(&env.data_dir), &key(3)).unwrap();
    let local = std::fs::read(key_path(&env.data_dir)).unwrap();
    let report = restore(&env, &vault, &name, "acme").await;

    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("riavvia il servizio")),
        "{:?}",
        report.warnings
    );
    assert_eq!(std::fs::read(key_path(&env.data_dir)).unwrap(), local);
    assert_eq!(
        resolve(&env.mongo, "acme", &key(1), id).await.as_deref(),
        Some("valore-uno"),
        "il segreto resta come nell'archivio"
    );
}

#[tokio::test]
async fn repeated_restore_is_idempotent() {
    let env = env().await;
    write_key(&key_path(&env.data_dir), &key(1)).unwrap();
    let id = insert_secret(&env.mongo, "acme", &key(1), "api", "valore-uno").await;
    let name = backup(&env).await;
    write_key(&key_path(&env.data_dir), &key(2)).unwrap();
    let vault = Vault::load(&env.data_dir).unwrap();
    // Il secondo giro riparte da un tenant già ricifrato dal primo.
    let first = restore(&env, &vault, &name, "acme").await;
    assert_eq!(first.vault_undecryptable, 0);
    // Simula l'interruzione: il documento torna a com'era nell'archivio
    // solo a meta (un secondo segreto gia ricifrato).
    let id2 = insert_secret(&env.mongo, "acme", &key(2), "gia", "valore-due").await;
    let again = reconcile_again(&env, &name).await;
    assert_eq!(again, 0);
    assert_eq!(
        resolve(&env.mongo, "acme", &key(2), id).await.as_deref(),
        Some("valore-uno")
    );
    assert_eq!(
        resolve(&env.mongo, "acme", &key(2), id2).await.as_deref(),
        Some("valore-due")
    );
}

/// Riconcilia di nuovo la chiave dell'archivio con la locale sui dati attuali.
async fn reconcile_again(env: &Env, name: &str) -> u64 {
    let keys = KeyRing::load_or_create(&env.ctx.dir).unwrap();
    let _ = verify(&env.ctx.dir.join(name), &keys).unwrap();
    yggdrasil_server::backup::vault::reconcile(
        &env.mongo,
        &["acme".to_string()],
        &key(1),
        &key_path(&env.data_dir),
        None,
        &mut Vec::new(),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn old_backup_without_vault_untouched() {
    let env = env().await;
    // Backup di prima del portafoglio: né chiave né segreti.
    let name = backup(&env).await;
    assert!(!members(&env, &name).iter().any(|m| m.starts_with("vault/")));

    write_key(&key_path(&env.data_dir), &key(2)).unwrap();
    let beta = insert_secret(&env.mongo, "beta", &key(2), "altro", "valore-beta").await;
    let local = std::fs::read(key_path(&env.data_dir)).unwrap();
    let vault = Vault::load(&env.data_dir).unwrap();
    let report = restore(&env, &vault, &name, "acme").await;

    assert_eq!(report.vault_undecryptable, 0);
    assert_eq!(std::fs::read(key_path(&env.data_dir)).unwrap(), local);
    assert_eq!(
        resolve(&env.mongo, "beta", &key(2), beta).await.as_deref(),
        Some("valore-beta")
    );

    // Senza chiave locale un backup vecchio non ne crea una.
    std::fs::remove_dir_all(env.data_dir.join("vault")).unwrap();
    let vault = Vault::without_key(&env.data_dir);
    restore(&env, &vault, &name, "acme").await;
    assert!(!key_path(&env.data_dir).exists());
    assert!(!vault.has_key());
}

#[tokio::test]
async fn full_restore_writes_key_on_fresh_machine() {
    let env = env().await;
    write_key(&key_path(&env.data_dir), &key(1)).unwrap();
    let id = insert_secret(&env.mongo, "acme", &key(1), "api", "valore-uno").await;
    let name = backup(&env).await;
    std::fs::remove_dir_all(env.data_dir.join("vault")).unwrap();

    let socket = env.tmp.path().join("tui.sock");
    let config = env.tmp.path().join("config.toml");
    std::fs::write(
        &config,
        format!(
            "{BASE_CONFIG}\n[tui]\nsocket = \"{}\"\n",
            socket.to_str().unwrap()
        ),
    )
    .unwrap();
    let args = RestoreArgs {
        file: env.ctx.dir.join(&name),
        chiave: None,
        config,
        si: true,
    };
    let mut confirm = |_: &Summary| true;
    let report: Result<_, FullRestoreError> = full_restore(&env.ctx, &args, &mut confirm).await;
    let report = report.unwrap();

    assert_eq!(report.vault_undecryptable, 0);
    assert_eq!(
        read_key(&key_path(&env.data_dir))
            .unwrap()
            .unwrap()
            .as_bytes(),
        key(1).as_bytes()
    );
    assert_eq!(
        resolve(&env.mongo, "acme", &key(1), id).await.as_deref(),
        Some("valore-uno")
    );
}

/// Il campo `value` del documento, per confrontarlo prima e dopo.
async fn secret_value(mongo: &MongoContext, slug: &str, id: ObjectId) -> Document {
    tenant_db_of(mongo, slug)
        .collection::<Document>("vault_secrets")
        .find_one(doc! { "_id": id })
        .await
        .unwrap()
        .unwrap()
        .get_document("value")
        .unwrap()
        .clone()
}
