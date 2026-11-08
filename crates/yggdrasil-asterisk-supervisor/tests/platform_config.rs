mod common;

use mongodb::bson::doc;
use yggdrasil_asterisk_supervisor::{SupervisorError, load_config};

fn valid_document() -> mongodb::bson::Document {
    // Chiave ed25519 di test valida (32 byte a zero, encoded in base64) — non
    // deve essere una chiave "vera" per questo test: solo un valore che superi
    // la decodifica base64 e la validazione di lunghezza/formato.
    let key_bytes = [0u8; 32];
    let key_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, key_bytes);

    doc! {
        "_id": "asterisk",
        "data_dir": "/var/lib/yggdrasil",
        "config_dir": "/etc/yggdrasil/asterisk",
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

#[tokio::test]
async fn loads_a_valid_document() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    db.collection::<mongodb::bson::Document>("platform_config")
        .insert_one(valid_document())
        .await
        .unwrap();

    let config = load_config(&db).await.unwrap();

    assert_eq!(
        config.download_url,
        "https://example.invalid/asterisk.tar.gz"
    );
    assert_eq!(config.version, "22.0.1");
    assert_eq!(config.ari_port, 8088);
    assert_eq!(config.public_keys.len(), 1);
    assert_eq!(config.public_keys[0].as_bytes(), &[0u8; 32]);
}

#[tokio::test]
async fn missing_document_gives_a_clear_error() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();

    let err = load_config(&db).await.unwrap_err();

    assert!(matches!(err, SupervisorError::PlatformConfigMissing));
}

#[tokio::test]
async fn invalid_base64_public_key_gives_a_clear_error() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    let mut document = valid_document();
    document.insert("public_keys", vec!["not valid base64!!"]);
    db.collection::<mongodb::bson::Document>("platform_config")
        .insert_one(document)
        .await
        .unwrap();

    let err = load_config(&db).await.unwrap_err();

    assert!(matches!(err, SupervisorError::PlatformConfigInvalid(_)));
}

#[tokio::test]
async fn wrong_length_public_key_gives_a_clear_error() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    let mut document = valid_document();
    let short_key_b64 =
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [0u8; 16]);
    document.insert("public_keys", vec![short_key_b64]);
    db.collection::<mongodb::bson::Document>("platform_config")
        .insert_one(document)
        .await
        .unwrap();

    let err = load_config(&db).await.unwrap_err();

    assert!(matches!(err, SupervisorError::PlatformConfigInvalid(_)));
}

/// Un documento scritto prima dell'AMI (senza `ami_*`) resta valido: porta
/// 5038 e credenziali AMI proprie, generate al primo avvio e salvate in
/// `platform_config` (non quelle di ARI).
#[tokio::test]
async fn document_without_ami_fields_gets_generated_credentials_saved() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    db.collection::<mongodb::bson::Document>("platform_config")
        .insert_one(valid_document())
        .await
        .unwrap();

    let config = load_config(&db).await.unwrap();

    assert_eq!(config.ami_port, 5038);
    assert!(!config.ami_username.is_empty());
    assert!(config.ami_password.len() >= 16);
    assert_ne!(config.ami_username, "yggdrasil");
    assert_ne!(config.ami_password, "changeme");

    let stored = db
        .collection::<mongodb::bson::Document>("platform_config")
        .find_one(doc! { "_id": "asterisk" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.get_i32("ami_port").unwrap(), 5038);
    assert_eq!(stored.get_str("ami_username").unwrap(), config.ami_username);
    assert_eq!(stored.get_str("ami_password").unwrap(), config.ami_password);

    let again = load_config(&db).await.unwrap();
    assert_eq!(again.ami_username, config.ami_username);
    assert_eq!(again.ami_password, config.ami_password);
}

/// Senza `ami_port` e con ARI sulla porta predefinita dell'AMI, l'AMI ne
/// prende un'altra libera invece di fallire.
#[tokio::test]
async fn default_ami_port_moves_when_ari_uses_it() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    let mut document = valid_document();
    document.insert("ari_port", 5038i32);
    db.collection::<mongodb::bson::Document>("platform_config")
        .insert_one(document)
        .await
        .unwrap();

    let config = load_config(&db).await.unwrap();

    assert_ne!(config.ami_port, 5038);
    assert_ne!(config.ami_port, 5060);
    assert_ne!(config.ami_port, 0);
}

#[tokio::test]
async fn ami_credentials_that_break_manager_conf_are_refused() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    let mut document = valid_document();
    document.insert("ami_username", "svc]ami");
    document.insert("ami_password", "segreta-ami");
    db.collection::<mongodb::bson::Document>("platform_config")
        .insert_one(document)
        .await
        .unwrap();

    let err = load_config(&db).await.unwrap_err();

    assert!(
        matches!(&err, SupervisorError::PlatformConfigInvalid(message) if message.contains("ami_username")),
        "{err:?}"
    );
}

#[tokio::test]
async fn ami_fields_are_read_when_present() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    let mut document = valid_document();
    document.insert("ami_port", 15038i32);
    document.insert("ami_username", "svc-ami");
    document.insert("ami_password", "segreta-ami");
    db.collection::<mongodb::bson::Document>("platform_config")
        .insert_one(document)
        .await
        .unwrap();

    let config = load_config(&db).await.unwrap();

    assert_eq!(config.ami_port, 15038);
    assert_eq!(config.ami_username, "svc-ami");
    assert_eq!(config.ami_password, "segreta-ami");
}

/// La porta dell'AMI non può coincidere con quella di ARI né con quella SIP.
#[tokio::test]
async fn ami_port_colliding_with_ari_or_sip_is_refused() {
    for port in [8088i32, 5060] {
        let mongo = common::start().await;
        let db = mongo.ctx.control();
        let mut document = valid_document();
        document.insert("ami_port", port);
        db.collection::<mongodb::bson::Document>("platform_config")
            .insert_one(document)
            .await
            .unwrap();

        let err = load_config(&db).await.unwrap_err();

        assert!(
            matches!(&err, SupervisorError::PlatformConfigInvalid(message) if message.contains("ami_port")),
            "porta {port}: {err:?}"
        );
    }
}
