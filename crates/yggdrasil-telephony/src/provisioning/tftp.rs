//! TFTP integrato (Fase 3, pezzo 5): documento di piattaforma `_id: "tftp"`
//! in `platform_config` (database di controllo) e lettura del nome chiesto
//! dal telefono (spec §8.3, §9.1).

use std::borrow::Cow;

use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};

use crate::TelephonyError;
use crate::settings::PLATFORM_CONFIG_COLLECTION;

/// `_id` del documento in `platform_config`.
pub const PLATFORM_TFTP_ID: &str = "tftp";
/// Porta di ascolto predefinita (la 69 la reindirizza l'amministratore).
pub const TFTP_DEFAULT_PORT: u16 = 6969;

fn default_port() -> u16 {
    TFTP_DEFAULT_PORT
}

/// Configurazione del TFTP; il documento assente vale `Default`: spento,
/// porta 6969.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TftpConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub updated_at: Option<DateTime>,
    #[serde(default)]
    pub updated_by: Option<String>,
}

impl Default for TftpConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: TFTP_DEFAULT_PORT,
            updated_at: None,
            updated_by: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct StoredTftp {
    #[serde(rename = "_id")]
    id: String,
    #[serde(flatten)]
    config: TftpConfig,
}

/// Documento salvato; [`TftpConfig::default`] se manca.
pub async fn load_tftp(control: &Database) -> Result<TftpConfig, TelephonyError> {
    let stored = control
        .collection::<StoredTftp>(PLATFORM_CONFIG_COLLECTION)
        .find_one(doc! { "_id": PLATFORM_TFTP_ID })
        .await?;
    Ok(stored.map(|s| s.config).unwrap_or_default())
}

/// Salva il documento così com'è: la validazione ([`validate_tftp`]) è di
/// chi lo chiama.
pub async fn save_tftp(control: &Database, config: &TftpConfig) -> Result<(), TelephonyError> {
    let stored = StoredTftp {
        id: PLATFORM_TFTP_ID.to_string(),
        config: config.clone(),
    };
    control
        .collection::<StoredTftp>(PLATFORM_CONFIG_COLLECTION)
        .replace_one(doc! { "_id": PLATFORM_TFTP_ID }, &stored)
        .upsert(true)
        .await?;
    Ok(())
}

/// Regole della configurazione (spec §9.1): porta da 1024 a 65535, diversa
/// da 5060 e 5061 (le porte del SIP).
pub fn validate_tftp(config: &TftpConfig) -> Result<(), TelephonyError> {
    let port = config.port;
    if port < 1024 {
        return Err(TelephonyError::InvalidValue(format!(
            "porta TFTP {port} non valida: da 1024 a 65535 (la 69 si reindirizza sull'host)"
        )));
    }
    if port == 5060 || port == 5061 {
        return Err(TelephonyError::InvalidValue(format!(
            "porta TFTP {port} non valida: è una porta del SIP"
        )));
    }
    Ok(())
}

/// Divide il nome di un RRQ in token e file (spec §8.3): `<token>/<file>` o
/// `/<token>/<file>`, e la sola forma con un segmento in più
/// `<token>/snom<tipo>/snom<tipo>-firmware.htm` (stesso `<tipo>`), letta
/// come `snom<tipo>-firmware.htm`. Ogni altra forma (`..`, segmenti vuoti,
/// più separatori) è `None`; la validità di token e file la controlla il
/// chiamante.
pub fn split_tftp_name(name: &str) -> Option<(&str, Cow<'_, str>)> {
    let name = name.strip_prefix('/').unwrap_or(name);
    let parts: Vec<&str> = name.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return None;
    }
    match parts.as_slice() {
        [token, file] => Some((token, Cow::Borrowed(file))),
        [token, dir, file] => {
            let kind = dir.strip_prefix("snom").filter(|kind| !kind.is_empty())?;
            let rest = file.strip_prefix("snom")?.strip_prefix(kind)?;
            (rest == "-firmware.htm").then_some((*token, Cow::Borrowed(*file)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tftp_config_absent_is_disabled_on_6969() {
        let config = TftpConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.port, 6969);
        assert!(config.updated_at.is_none() && config.updated_by.is_none());
        // Un documento con soli campi parziali riprende i predefiniti.
        let parsed: TftpConfig = mongodb::bson::from_document(doc! {}).unwrap();
        assert_eq!(parsed, config);
    }

    #[test]
    fn validate_tftp_port_rules() {
        let with = |port| TftpConfig {
            port,
            ..TftpConfig::default()
        };
        for ok in [1024, 6969, 65535] {
            assert!(validate_tftp(&with(ok)).is_ok(), "{ok}");
        }
        for bad in [0, 69, 1023, 5060, 5061] {
            assert!(validate_tftp(&with(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn split_tftp_name_rules() {
        let split = |n| split_tftp_name(n).map(|(t, f)| (t.to_string(), f.into_owned()));
        let ok = |t: &str, f: &str| Some((t.to_string(), f.to_string()));
        assert_eq!(split("tok/f.cfg"), ok("tok", "f.cfg"));
        assert_eq!(split("/tok/f.cfg"), ok("tok", "f.cfg"));
        // Forma Snom: stesso tipo nei due segmenti.
        assert_eq!(
            split("tok/snom715/snom715-firmware.htm"),
            ok("tok", "snom715-firmware.htm")
        );
        assert_eq!(
            split("/tok/snom715/snom715-firmware.htm"),
            ok("tok", "snom715-firmware.htm")
        );
        assert_eq!(split("tok/snom715/snom720-firmware.htm"), None);
        assert_eq!(split("tok/snom715/snom715.htm"), None);
        assert_eq!(split("tok/other/snom715-firmware.htm"), None);
        assert_eq!(split("tok/snom/snom-firmware.htm"), None);
        // Traversal, separatori in più, segmenti vuoti.
        assert_eq!(split("tok/../f.cfg"), None);
        assert_eq!(split("../f.cfg"), None);
        assert_eq!(split("tok/.."), None);
        assert_eq!(split("tok//f.cfg"), None);
        assert_eq!(split("//tok/f.cfg"), None);
        assert_eq!(split("tok/a/b/c"), None);
        assert_eq!(split("tok/f.cfg/"), None);
        assert_eq!(split("f.cfg"), None);
        assert_eq!(split(""), None);
        assert_eq!(split("/"), None);
    }
}
