//! File personalizzati dei telefoni: modi, formati, richiesta di rendering
//! per il processo figlio, variabili, controllo dell'uscita e pulizia dei
//! messaggi d'errore (spec §8). Il motore arriva nel Task 3: qui i tipi e le
//! firme stabili.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::catalog::{ModelInfo, Vendor};
use super::model::PhoneProfile;

/// Sorgente al massimo 64 KiB.
pub const MAX_SOURCE: usize = 64 * 1024;
/// Uscita al massimo 1 MiB.
pub const MAX_OUTPUT: usize = 1024 * 1024;
/// `fuel` del motore (Task 1, V2: un template realistico ne usa l'8,3%).
pub const FUEL: u64 = 150_000;
/// Limite di ricorsione del motore.
pub const RECURSION: usize = 16;

/// `extra` = «Aggiunte», `replace` = «File intero».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateMode {
    Extra,
    Replace,
}

/// Formato del file, dal produttore: escape e controllo dell'uscita.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileFormat {
    Cfg,
    Xml,
}

/// `Cfg` per Yealink, `Xml` per gli altri.
pub fn format_of(vendor: Vendor) -> FileFormat {
    match vendor {
        Vendor::Yealink => FileFormat::Cfg,
        Vendor::Snom | Vendor::Grandstream | Vendor::Fanvil | Vendor::Poly | Vendor::Gigaset => {
            FileFormat::Xml
        }
    }
}

/// Errore del template: riga (se nota) e messaggio, mai con i valori delle
/// variabili dopo [`redact`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateError {
    pub line: Option<u32>,
    pub message: String,
}

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "riga {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for TemplateError {}

fn template_error(message: &str) -> TemplateError {
    TemplateError {
        line: None,
        message: message.to_string(),
    }
}

/// Ingresso del processo figlio `yggdrasil render-template` (JSON su stdin).
#[derive(Clone, Serialize, Deserialize)]
pub struct RenderRequest {
    pub format: FileFormat,
    pub mode: TemplateMode,
    pub source: String,
    pub vars: serde_json::Value,
    /// File generato da YggdrasilPBX (variabile `generated`).
    pub generated: String,
}

// Sorgente, variabili e file generato portano password e token: nei log
// solo formato, modo e lunghezze.
impl fmt::Debug for RenderRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderRequest")
            .field("format", &self.format)
            .field("mode", &self.mode)
            .field("source_len", &self.source.len())
            .field("generated_len", &self.generated.len())
            .finish_non_exhaustive()
    }
}

/// Rende il template in processo (la funzione pura che il processo figlio
/// chiama). Task 3.
pub fn render(req: &RenderRequest) -> Result<String, TemplateError> {
    let _ = req;
    Err(template_error("motore dei template non ancora disponibile"))
}

/// Variabili del template (spec §8.3) dal profilo del telefono. Task 3.
pub fn template_vars(
    profile: &PhoneProfile,
    tenant_slug: &str,
    tenant_name: &str,
    label: Option<&str>,
) -> serde_json::Value {
    let _ = (profile, tenant_slug, tenant_name, label);
    serde_json::Value::Object(serde_json::Map::new())
}

/// Profilo d'esempio del modello per la validazione al salvataggio. Task 3.
pub fn sample_profile(model: &'static ModelInfo, base: &PhoneProfile) -> PhoneProfile {
    let mut profile = base.clone();
    profile.model = model;
    profile
}

/// Controllo dell'uscita del template nel formato del produttore. Task 3.
pub fn check_output(vendor: Vendor, mode: TemplateMode, text: &str) -> Result<(), TemplateError> {
    let _ = (vendor, mode, text);
    Ok(())
}

/// Unisce il file generato e il template reso secondo il modo (spec §8.5).
/// Task 3.
pub fn apply(
    vendor: Vendor,
    mode: TemplateMode,
    generated: &str,
    rendered: &str,
) -> Result<String, TemplateError> {
    let _ = (vendor, mode, rendered);
    Ok(generated.to_string())
}

/// Toglie dal messaggio le password delle linee e il token di provisioning
/// (`********`), prima di log, pagina e `last_error`.
pub fn redact(message: &str, profile: &PhoneProfile) -> String {
    let mut secrets: Vec<&str> = profile
        .accounts
        .iter()
        .map(|line| line.account.sip_password.as_str())
        .collect();
    if let Some((_, rest)) = profile.provisioning_url.split_once("/_prov/") {
        secrets.push(rest.split_once('/').map_or(rest, |(token, _)| token));
    }
    // Prima i più lunghi: una password contenuta in un'altra non lascia pezzi.
    secrets.retain(|secret| !secret.is_empty());
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    secrets
        .into_iter()
        .fold(message.to_string(), |text, secret| {
            text.replace(secret, "********")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_request_debug_hides_values() {
        let request = RenderRequest {
            format: FileFormat::Cfg,
            mode: TemplateMode::Extra,
            source: "account.1.password = {{ lines[0].password }} # sorgente-segreta".into(),
            vars: serde_json::json!({"lines": [{"password": "Segreta-Linea-1"}]}),
            generated: "account.1.password = Segreta-Generata\n".into(),
        };
        for text in [format!("{request:?}"), format!("{request:#?}")] {
            for secret in ["sorgente-segreta", "Segreta-Linea-1", "Segreta-Generata"] {
                assert!(!text.contains(secret), "{text}");
            }
            assert!(text.contains("Cfg") && text.contains("Extra"), "{text}");
        }
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json["format"], "cfg");
        assert_eq!(json["mode"], "extra");
        let back: RenderRequest = serde_json::from_value(json).unwrap();
        assert_eq!(back.source, request.source);
    }

    #[test]
    fn redact_hides_passwords_and_token() {
        use crate::provisioning::{
            Account, EffectiveSettings, LineAccount, Mac, ProvLanguage, Ringtone, Transport,
            Vendor, find_model,
        };
        let token = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
        let line = |n: u8, password: &str| LineAccount {
            line: n,
            account: Account {
                number: format!("10{n}"),
                display_name: String::new(),
                sip_username: format!("u10{n}"),
                sip_password: password.into(),
            },
            transport: Transport::Udp,
        };
        let profile = PhoneProfile {
            mac: Mac::parse("805ec0aa1601").unwrap(),
            model: find_model(Vendor::Yealink, "T54W").unwrap(),
            accounts: vec![line(1, "Segreta"), line(2, "Segreta-Lunga"), line(3, "")],
            sip_host: "pbx.example.it".into(),
            sip_port: 5060,
            provisioning_url: format!("https://pbx.example.it/_prov/{token}/"),
            settings: EffectiveSettings {
                language: ProvLanguage::It,
                timezone: "Europe/Rome".into(),
                time_format: None,
                ringtone: Ringtone::Default,
            },
            resync_min: 60,
            keys: None,
            expansion_modules: 0,
            firmware: None,
        };
        let message = format!("cannot convert Segreta-Lunga and Segreta; url /_prov/{token}/x");
        let clean = redact(&message, &profile);
        assert_eq!(
            clean,
            "cannot convert ******** and ********; url /_prov/********/x"
        );
    }

    #[test]
    fn formats_and_limits() {
        use crate::provisioning::Vendor;
        assert_eq!(format_of(Vendor::Yealink), FileFormat::Cfg);
        for vendor in [
            Vendor::Snom,
            Vendor::Grandstream,
            Vendor::Fanvil,
            Vendor::Poly,
            Vendor::Gigaset,
        ] {
            assert_eq!(format_of(vendor), FileFormat::Xml, "{vendor:?}");
        }
        assert_eq!(MAX_SOURCE, 64 * 1024);
        assert_eq!(MAX_OUTPUT, 1024 * 1024);
        assert_eq!(FUEL, 150_000);
        assert_eq!(RECURSION, 16);
        assert_eq!(
            serde_json::to_value(TemplateMode::Replace).unwrap(),
            "replace"
        );
    }
}
