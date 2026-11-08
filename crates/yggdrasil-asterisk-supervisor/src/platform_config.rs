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

#[derive(Deserialize)]
struct RawSupervisorConfig {
    data_dir: String,
    config_dir: String,
    download_url: String,
    public_keys: Vec<String>,
    version: String,
    ari_port: u16,
    ari_username: String,
    ari_password: String,
    /// Assenti nei documenti scritti prima dell'AMI (Fase 2): `load_config`
    /// li sceglie (porta libera, credenziali generate) e li salva.
    #[serde(default)]
    ami_port: Option<u16>,
    #[serde(default)]
    ami_username: Option<String>,
    #[serde(default)]
    ami_password: Option<String>,
    health_check_interval_secs: u64,
    max_consecutive_health_check_failures: u32,
    restart_backoff: RawBackoffConfig,
}

impl std::fmt::Debug for RawSupervisorConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawSupervisorConfig")
            .field("data_dir", &self.data_dir)
            .field("config_dir", &self.config_dir)
            .field("download_url", &self.download_url)
            .field("public_keys", &self.public_keys)
            .field("version", &self.version)
            .field("ari_port", &self.ari_port)
            .field("ari_username", &self.ari_username)
            .field("ari_password", &"***REDATTO***")
            .field("ami_port", &self.ami_port)
            .field("ami_username", &self.ami_username)
            .field(
                "ami_password",
                &self.ami_password.as_ref().map(|_| "***REDATTO***"),
            )
            .field(
                "health_check_interval_secs",
                &self.health_check_interval_secs,
            )
            .field(
                "max_consecutive_health_check_failures",
                &self.max_consecutive_health_check_failures,
            )
            .field("restart_backoff", &self.restart_backoff)
            .finish()
    }
}

/// Valida una chiave pubblica con la stessa logica usata da `load_config`.
pub fn validate_public_key(encoded: &str) -> Result<(), SupervisorError> {
    decode_public_key(encoded).map(|_| ())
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

/// Porta dell'AMI se `platform_config` non la indica: quella standard di
/// Asterisk, diversa dalla porta HTTP predefinita di ARI (8088) e da quella
/// SIP (5060).
pub const DEFAULT_AMI_PORT: u16 = 5038;

/// Porta dei trasporti SIP del `pjsip.conf` generato (UDP e TCP).
const SIP_PORT: u16 = 5060;

/// Porta dell'AMI quando `platform_config` non la indica:
/// [`DEFAULT_AMI_PORT`], o la successiva libera se ARI usa già quella.
fn default_ami_port(ari_port: u16) -> u16 {
    (DEFAULT_AMI_PORT..u16::MAX)
        .find(|port| *port != ari_port && *port != SIP_PORT)
        .unwrap_or(DEFAULT_AMI_PORT)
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

    // Campi AMI assenti (documenti scritti prima dell'AMI): si scelgono qui
    // e si salvano nel documento, così restano gli stessi a ogni avvio.
    let mut generated = mongodb::bson::Document::new();
    let ami_port = match raw.ami_port {
        Some(port) => {
            if port == raw.ari_port || port == SIP_PORT || port == 0 {
                return Err(SupervisorError::PlatformConfigInvalid(format!(
                    "ami_port {port}: deve essere diversa dalla porta di ARI ({}) e da quella SIP ({SIP_PORT})",
                    raw.ari_port
                )));
            }
            port
        }
        None => {
            let port = default_ami_port(raw.ari_port);
            generated.insert("ami_port", i32::from(port));
            port
        }
    };
    // Credenziali proprie, generate come quelle di ARI in setup: mai quelle
    // di ARI.
    let ami_username = raw.ami_username.unwrap_or_else(|| {
        let value = uuid::Uuid::new_v4().to_string();
        generated.insert("ami_username", value.clone());
        value
    });
    let ami_password = raw.ami_password.unwrap_or_else(|| {
        let value = uuid::Uuid::new_v4().to_string();
        generated.insert("ami_password", value.clone());
        value
    });
    crate::asterisk_config::check_ami_credential(&ami_username, "ami_username")?;
    crate::asterisk_config::check_ami_credential(&ami_password, "ami_password")?;
    if !generated.is_empty() {
        coll.update_one(doc! { "_id": "asterisk" }, doc! { "$set": generated })
            .await?;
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
        ami_port,
        ami_username,
        ami_password,
        health_check_interval: Duration::from_secs(raw.health_check_interval_secs),
        max_consecutive_health_check_failures: raw.max_consecutive_health_check_failures,
        restart_backoff: BackoffConfig {
            initial_delay: Duration::from_secs(raw.restart_backoff.initial_delay_secs),
            max_delay: Duration::from_secs(raw.restart_backoff.max_delay_secs),
            multiplier: raw.restart_backoff.multiplier,
        },
        log_file: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_ZERO: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    /// 32 byte (0x02 seguito da zeri): y = 2 non e' un punto della curva, quindi
    /// `VerifyingKey::from_bytes` li rifiuta pur essendo base64 e 32 byte validi.
    const KEY_NOT_ON_CURVE: &str = "AgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

    #[test]
    fn validate_public_key_accepts_a_valid_key() {
        assert!(validate_public_key(KEY_ZERO).is_ok());
    }

    #[test]
    fn validate_public_key_rejects_invalid_keys() {
        assert!(validate_public_key("non-base64!").is_err());
        assert!(validate_public_key("AAAA").is_err());
        assert!(validate_public_key(KEY_NOT_ON_CURVE).is_err());
    }

    fn sample_raw_config() -> RawSupervisorConfig {
        RawSupervisorConfig {
            data_dir: "/var/lib/yggdrasil".to_string(),
            config_dir: "/etc/yggdrasil/asterisk".to_string(),
            download_url: "https://example.invalid/asterisk".to_string(),
            public_keys: vec![],
            version: "22.0.1".to_string(),
            ari_port: 8088,
            ari_username: "svc-ari".to_string(),
            ari_password: "super-segreta".to_string(),
            ami_port: Some(5038),
            ami_username: Some("svc-ami".to_string()),
            ami_password: Some("segreta-ami".to_string()),
            health_check_interval_secs: 5,
            max_consecutive_health_check_failures: 3,
            restart_backoff: RawBackoffConfig {
                initial_delay_secs: 1,
                max_delay_secs: 30,
                multiplier: 2.0,
            },
        }
    }

    #[test]
    fn debug_format_redacts_ari_password_but_keeps_other_fields() {
        let formatted = format!("{:?}", sample_raw_config());

        assert!(
            !formatted.contains("super-segreta"),
            "la password non deve apparire nel Debug: {formatted}"
        );
        assert!(
            formatted.contains("ari_username: \"svc-ari\""),
            "ari_username deve restare visibile sulla sua riga: {formatted}"
        );
        assert!(
            !formatted.contains("segreta-ami"),
            "la password AMI non deve apparire nel Debug: {formatted}"
        );
    }
}
