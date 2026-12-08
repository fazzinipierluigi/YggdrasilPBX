use crate::common;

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
