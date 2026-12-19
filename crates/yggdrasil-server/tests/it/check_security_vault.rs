//! Controllo 18 di `check-security`, portafoglio credenziali (Fase 5, pezzo
//! 1, spec §13): un caso per ogni riga della spec.

use crate::common;

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;

use mongodb::bson::{Binary, DateTime, Document, doc, oid::ObjectId, spec::BinarySubtype};
use yggdrasil_db::{MongoContext, TenantSlug, provision_tenant};
use yggdrasil_server::Mode;
use yggdrasil_server::security::RuntimeStatus;
use yggdrasil_server::security::check::{
    BackupCheckInput, CheckInput, CheckLevel, CheckResult, FirmwareCheckInput,
    ProvisioningCheckInput, SipTlsCheckInput, TftpCheckInput, VaultCheckInput, VaultKeyFile,
    check_vault, gather_scripts, gather_vault,
};
use yggdrasil_telephony::security::SecuritySettings;
use yggdrasil_vault::crypto::{KEY_LEN, MasterKey, seal};
use yggdrasil_vault::keyfile::{key_path, write_key};

fn now() -> jiff::Timestamp {
    jiff::Timestamp::from_second(1_800_000_000).unwrap()
}

fn hours_ago(hours: i64) -> jiff::Timestamp {
    jiff::Timestamp::from_second(now().as_second() - hours * 3600).unwrap()
}

/// Istantanea senza alcun problema, con il portafoglio da compilare.
fn base(vault: VaultCheckInput) -> CheckInput {
    CheckInput {
        mode: Mode::BehindProxy,
        bind_addr: "127.0.0.1".parse::<IpAddr>().unwrap(),
        trusted_proxies_custom: false,
        http_conf_bindaddr: Some("127.0.0.1".to_string()),
        manager_enabled: Some(false),
        logger_security_json: Some(true),
        file_modes: vec![(PathBuf::from("/etc/yggdrasil/config.toml"), Some(0o640))],
        asterisk_running: true,
        runtime: Some(RuntimeStatus {
            detector_running: true,
            security_log_read_at: Some(now()),
            security_module_loaded: Some(true),
            ..RuntimeStatus::default()
        }),
        runtime_age_s: Some(10),
        settings: SecuritySettings::default(),
        weak_passwords: Vec::new(),
        platform_initialized: true,
        no_new_privs: Some(true),
        uid: Some(998),
        acl_truncated: false,
        unresolved_trunks: Vec::new(),
        unverifiable: Vec::new(),
        backup: BackupCheckInput {
            scheduled: true,
            has_backups: true,
            last_success: Some(hours_ago(1)),
            last_failed: false,
            key_saved: true,
            dir_mode: Some(0o700),
        },
        provisioning: ProvisioningCheckInput::default(),
        firmware: FirmwareCheckInput::default(),
        sip_tls: SipTlsCheckInput::default(),
        tftp: TftpCheckInput::default(),
        vault,
        scripts: yggdrasil_server::security::check::ScriptsCheckInput {
            muspell_present: true,
            ..Default::default()
        },
        now: now(),
    }
}

fn key_file(mode: u32, modified: jiff::Timestamp) -> VaultKeyFile {
    VaultKeyFile {
        mode,
        owner: 998,
        modified: Some(modified),
    }
}

fn run(vault: VaultCheckInput) -> CheckResult {
    check_vault(&base(vault))
}

#[test]
fn ok_without_secrets_with_or_without_key() {
    for key in [None, Some(key_file(0o600, hours_ago(5)))] {
        let result = run(VaultCheckInput {
            key,
            key_invalid: false,
            tenants: vec![("acme".to_string(), 0, 0)],
        });
        assert_eq!(result.id, 18);
        assert_eq!(result.title, "Portafoglio credenziali");
        assert_eq!(result.level, CheckLevel::Ok);
        assert_eq!(result.remedy, "");
    }
    assert_eq!(run(VaultCheckInput::default()).level, CheckLevel::Ok);
}

#[test]
fn ok_with_everything_in_order() {
    let result = run(VaultCheckInput {
        key: Some(key_file(0o600, hours_ago(5))),
        key_invalid: false,
        tenants: vec![("acme".to_string(), 3, 0), ("beta".to_string(), 1, 0)],
    });
    assert_eq!(result.level, CheckLevel::Ok);
}

#[test]
fn warning_when_no_backup_since_the_key() {
    // Ultimo backup riuscito un'ora fa, chiave creata due ore fa: ok.
    let mut vault = VaultCheckInput {
        key: Some(key_file(0o600, hours_ago(2))),
        key_invalid: false,
        tenants: vec![("acme".to_string(), 1, 0)],
    };
    assert_eq!(run(vault.clone()).level, CheckLevel::Ok);
    // Chiave creata mezz'ora fa: nessun backup la contiene.
    vault.key = Some(VaultKeyFile {
        modified: Some(jiff::Timestamp::from_second(hours_ago(1).as_second() + 1800).unwrap()),
        ..key_file(0o600, hours_ago(1))
    });
    let result = run(vault.clone());
    assert_eq!(result.level, CheckLevel::Warning);
    assert!(result.remedy.contains("backup"), "{}", result.remedy);
    // Nessun backup riuscito.
    let mut input = base(vault);
    input.backup.last_success = None;
    assert_eq!(check_vault(&input).level, CheckLevel::Warning);
}

#[test]
fn error_when_key_is_missing_with_secrets() {
    let result = run(VaultCheckInput {
        key: None,
        key_invalid: false,
        tenants: vec![("acme".to_string(), 2, 2)],
    });
    assert_eq!(result.level, CheckLevel::Error);
    assert!(result.remedy.contains("mancante"), "{}", result.remedy);
}

#[test]
fn error_when_key_file_is_invalid_with_secrets() {
    let result = run(VaultCheckInput {
        key: Some(key_file(0o600, hours_ago(5))),
        key_invalid: true,
        tenants: vec![("acme".to_string(), 2, 2)],
    });
    assert_eq!(result.level, CheckLevel::Error);
    assert!(result.remedy.contains("non è valido"), "{}", result.remedy);
}

#[test]
fn error_when_mode_is_wrong() {
    let result = run(VaultCheckInput {
        key: Some(key_file(0o644, hours_ago(5))),
        key_invalid: false,
        tenants: vec![("acme".to_string(), 1, 0)],
    });
    assert_eq!(result.level, CheckLevel::Error);
    assert!(result.remedy.contains("0644"), "{}", result.remedy);
}

#[test]
fn error_when_owner_is_wrong() {
    let result = run(VaultCheckInput {
        key: Some(VaultKeyFile {
            owner: 1000,
            ..key_file(0o600, hours_ago(5))
        }),
        key_invalid: false,
        tenants: vec![("acme".to_string(), 1, 0)],
    });
    assert_eq!(result.level, CheckLevel::Error);
    assert!(result.remedy.contains("proprietario"), "{}", result.remedy);
}

#[test]
fn owner_is_judged_against_the_service_uid_not_the_process() {
    // Il file è del servizio (998) e la CLI gira da root: nessun errore.
    let vault = VaultCheckInput {
        key: Some(key_file(0o600, hours_ago(5))),
        key_invalid: false,
        tenants: vec![("acme".to_string(), 1, 0)],
    };
    let mut input = base(vault.clone());
    input.uid = Some(998);
    assert_eq!(check_vault(&input).level, CheckLevel::Ok);
    // Uid del servizio sconosciuto: il proprietario non si giudica.
    let mut other = vault;
    other.key = Some(VaultKeyFile {
        owner: 1000,
        ..key_file(0o600, hours_ago(5))
    });
    let mut input = base(other);
    input.uid = None;
    assert_eq!(check_vault(&input).level, CheckLevel::Ok);
    input.uid = Some(998);
    assert_eq!(check_vault(&input).level, CheckLevel::Error);
}

#[test]
fn error_undecryptable_names_only_slug_and_number() {
    let result = run(VaultCheckInput {
        key: Some(key_file(0o600, hours_ago(5))),
        key_invalid: false,
        tenants: vec![("acme".to_string(), 5, 2), ("beta".to_string(), 1, 0)],
    });
    assert_eq!(result.level, CheckLevel::Error);
    assert!(result.remedy.contains("acme: 2"), "{}", result.remedy);
    assert!(!result.remedy.contains("beta: 0"), "{}", result.remedy);
}

// ------------------------------------------------------ raccolta (Mongo)

async fn tenants(names: &[&str]) -> (common::TestMongo, Arc<MongoContext>) {
    let test_mongo = common::start().await;
    let mongo = Arc::new(MongoContext::connect(&test_mongo.uri).await.unwrap());
    for slug in names {
        provision_tenant(
            &mongo,
            TenantSlug::parse(slug).unwrap(),
            &format!("Tenant {slug}"),
            &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS,
            &[&yggdrasil_vault::VAULT_MIGRATIONS],
        )
        .await
        .unwrap();
    }
    (test_mongo, mongo)
}

async fn secret(mongo: &MongoContext, slug: &str, master: &MasterKey, tamper: bool) {
    let id = ObjectId::new();
    let sealed = seal(master, slug, &id.to_hex(), b"valore").unwrap();
    let binary = |bytes: Vec<u8>| Binary {
        subtype: BinarySubtype::Generic,
        bytes,
    };
    let mut ciphertext = sealed.ciphertext.clone();
    if tamper {
        ciphertext[0] ^= 0xff;
    }
    let now = DateTime::now();
    mongo
        .tenant(&TenantSlug::parse(slug).unwrap())
        .collection::<Document>("vault_secrets")
        .insert_one(doc! {
            "_id": id, "name": id.to_hex(), "name_lower": id.to_hex(),
            "description": "", "kind": "token",
            "value": {
                "v": i64::from(sealed.v), "key_version": i64::from(sealed.key_version),
                "nonce": binary(sealed.nonce.to_vec()), "ciphertext": binary(ciphertext),
            },
            "value_hint": "", "value_updated_at": now, "created_at": now, "updated_at": now,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn gather_counts_secrets_and_undecryptable_per_tenant() {
    let (_guard, mongo) = tenants(&["acme", "beta"]).await;
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::from_bytes([3u8; KEY_LEN]);
    write_key(&key_path(dir.path()), &master).unwrap();
    secret(&mongo, "acme", &master, false).await;
    secret(&mongo, "acme", &master, true).await;
    secret(
        &mongo,
        "beta",
        &MasterKey::from_bytes([4u8; KEY_LEN]),
        false,
    )
    .await;

    let input = gather_vault(&mongo, &key_path(dir.path())).await.unwrap();
    assert_eq!(
        input.tenants,
        vec![("acme".to_string(), 2, 1), ("beta".to_string(), 1, 1)]
    );
    let key = input.key.unwrap();
    assert_eq!(key.mode, 0o600);
    assert_eq!(key.owner, rustix::process::geteuid().as_raw());
    assert!(key.modified.is_some());
    assert!(!input.key_invalid);
    let result = check_vault(&base(VaultCheckInput {
        key: Some(key),
        ..input
    }));
    assert_eq!(result.level, CheckLevel::Error);
    assert!(result.remedy.contains("acme: 1"), "{}", result.remedy);
    assert!(result.remedy.contains("beta: 1"), "{}", result.remedy);
}

#[tokio::test]
async fn gather_without_key_file_reports_none() {
    let (_guard, mongo) = tenants(&["acme"]).await;
    let dir = tempfile::tempdir().unwrap();
    secret(
        &mongo,
        "acme",
        &MasterKey::from_bytes([3u8; KEY_LEN]),
        false,
    )
    .await;
    let input = gather_vault(&mongo, &key_path(dir.path())).await.unwrap();
    assert!(input.key.is_none());
    assert_eq!(input.tenants, vec![("acme".to_string(), 1, 1)]);
    assert_eq!(check_vault(&base(input)).level, CheckLevel::Error);
}

/// Controllo 19: un tenant con lo slug non valido (o illeggibile) si salta
/// con un `warn`; i conteggi degli altri restano.
#[tokio::test]
async fn gather_scripts_skips_a_bad_tenant() {
    let (_guard, mongo) = tenants(&["acme"]).await;
    mongo
        .control()
        .collection::<Document>("tenants")
        .insert_one(doc! { "_id": "Non Valido!" })
        .await
        .unwrap();
    let draft = yggdrasil_heimdall::scripts::ScriptDraft {
        name: "uno".to_string(),
        description: String::new(),
        language: yggdrasil_wire::scripts::Language::Javascript,
        code: "function main(vars) { return {}; }".to_string(),
        network: Vec::new(),
        credentials: Vec::new(),
        exec: Vec::new(),
        databases: vec![],
        unchecked: false,
    };
    let db = mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_heimdall::scripts::create_script(&db, &draft, "test")
        .await
        .unwrap();
    assert_eq!(gather_scripts(&mongo).await, Some((1, 0)));
}
