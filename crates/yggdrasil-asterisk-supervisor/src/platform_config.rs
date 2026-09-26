use crate::config::{BackoffConfig, SupervisorConfig};
use crate::error::SupervisorError;
use mongodb::bson::doc;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;
use zipsign_api::VerifyingKey;

#[derive(Debug, Deserialize)]
struct RawBackoffConfig {
    initial_delay_secs: u64,
    max_delay_secs: u64,
    multiplier: f64,
}

#[derive(Debug, Deserialize)]
struct RawSupervisorConfig {
    data_dir: String,
    config_dir: String,
    download_url: String,
    public_keys: Vec<String>,
    version: String,
    ari_port: u16,
    ari_username: String,
    ari_password: String,
    health_check_interval_secs: u64,
    max_consecutive_health_check_failures: u32,
    restart_backoff: RawBackoffConfig,
}

fn decode_public_key(encoded: &str) -> Result<VerifyingKey, SupervisorError> {
    use base64::Engine;

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| {
            SupervisorError::PlatformConfigInvalid(format!(
                "chiave pubblica non valida (base64): {error}"
            ))
        })?;

    let bytes: [u8; 32] = bytes.try_into().map_err(|bytes: Vec<u8>| {
        SupervisorError::PlatformConfigInvalid(format!(
            "chiave pubblica non valida: attesi 32 byte, trovati {}",
            bytes.len()
        ))
    })?;

    VerifyingKey::from_bytes(&bytes).map_err(|error| {
        SupervisorError::PlatformConfigInvalid(format!("chiave pubblica non valida: {error}"))
    })
}

pub async fn load_config(db: &mongodb::Database) -> Result<SupervisorConfig, SupervisorError> {
    let coll = db.collection::<RawSupervisorConfig>("platform_config");
    let raw = coll
        .find_one(doc! { "_id": "asterisk" })
        .await?
        .ok_or(SupervisorError::PlatformConfigMissing)?;

    let mut public_keys = Vec::with_capacity(raw.public_keys.len());
    for encoded in &raw.public_keys {
        public_keys.push(decode_public_key(encoded)?);
    }

    Ok(SupervisorConfig {
        data_dir: PathBuf::from(raw.data_dir),
        config_dir: PathBuf::from(raw.config_dir),
        download_url: raw.download_url,
        public_keys,
        version: raw.version,
        ari_port: raw.ari_port,
        ari_username: raw.ari_username,
        ari_password: raw.ari_password,
        health_check_interval: Duration::from_secs(raw.health_check_interval_secs),
        max_consecutive_health_check_failures: raw.max_consecutive_health_check_failures,
        restart_backoff: BackoffConfig {
            initial_delay: Duration::from_secs(raw.restart_backoff.initial_delay_secs),
            max_delay: Duration::from_secs(raw.restart_backoff.max_delay_secs),
            multiplier: raw.restart_backoff.multiplier,
        },
    })
}
