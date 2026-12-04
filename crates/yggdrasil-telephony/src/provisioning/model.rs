//! Telefono, impostazioni del tenant e della piattaforma, profilo per i generatori.

use std::fmt;
use std::net::IpAddr;

use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};

use super::catalog::{FetchScheme, ModelInfo, Transport, Vendor, find_model};
use super::mac::Mac;
use crate::TelephonyError;
use crate::security::Cidr;

fn invalid(msg: impl Into<String>) -> TelephonyError {
    TelephonyError::InvalidValue(msg.into())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastFetch {
    pub at: DateTime,
    pub ip: String,
    pub file: String,
    pub user_agent: String,
    pub scheme: FetchScheme,
}

/// Richiesta arrivata da fuori dalle reti del tenant (§9.3).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefusedFetch {
    pub at: DateTime,
    pub ip: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Phone {
    #[serde(rename = "_id")]
    pub mac: Mac,
    pub vendor: Vendor,
    pub model: String,
    pub extension: Option<String>,
    #[serde(default)]
    pub transport: Transport,
    pub label: Option<String>,
    pub created_at: DateTime,
    #[serde(default)]
    pub last_fetch: Option<LastFetch>,
    #[serde(default)]
    pub last_refused: Option<RefusedFetch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhoneInput {
    pub mac: String,
    pub vendor: Vendor,
    pub model: String,
    pub extension: Option<String>,
    pub transport: Transport,
    pub label: Option<String>,
}

impl PhoneInput {
    /// Controlli di forma; il MAC normalizzato. L'interno si verifica
    /// contro l'archivio, non qui.
    pub fn validate(&self) -> Result<Mac, TelephonyError> {
        let mac = Mac::parse(&self.mac)?;
        if find_model(self.vendor, &self.model).is_none() {
            return Err(invalid(format!(
                "modello non in catalogo per questo produttore: {}",
                super::clean_user_agent(&self.model)
            )));
        }
        if let Some(label) = &self.label {
            if label.trim().chars().count() > 100 {
                return Err(invalid("etichetta troppo lunga (al massimo 100 caratteri)"));
            }
            if label.chars().any(char::is_control) {
                return Err(invalid(
                    "l'etichetta non può contenere caratteri di controllo",
                ));
            }
        }
        Ok(mac)
    }

    /// Etichetta vuota o di soli spazi: `None`.
    pub fn clean_label(&self) -> Option<String> {
        self.label
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProvLanguage {
    #[default]
    It,
    En,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ProvisioningSettings {
    pub token: String,
    #[serde(default)]
    pub previous_token: Option<String>,
    #[serde(default)]
    pub previous_until: Option<DateTime>,
    #[serde(default)]
    pub sip_host: Option<String>,
    pub resync_min: u32,
    #[serde(default)]
    pub language: ProvLanguage,
    #[serde(default)]
    pub networks: Vec<String>,
}

// Mai i token nei log.
impl fmt::Debug for ProvisioningSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProvisioningSettings")
            .field("token", &"***")
            .field(
                "previous_token",
                &self.previous_token.as_ref().map(|_| "***"),
            )
            .field("previous_until", &self.previous_until)
            .field("sip_host", &self.sip_host)
            .field("resync_min", &self.resync_min)
            .field("language", &self.language)
            .field("networks", &self.networks)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsInput {
    pub sip_host: Option<String>,
    pub resync_min: u32,
    pub language: ProvLanguage,
    pub networks: Vec<String>,
}

/// Impostazione del tenant non valida: il campo (`resync_min`, `networks`,
/// `sip_host`, come nell'input) e il messaggio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidSetting {
    pub field: &'static str,
    pub message: String,
}

impl SettingsInput {
    pub fn validate(&self) -> Result<(), TelephonyError> {
        self.check().map_err(|error| invalid(error.message))
    }

    /// Come [`SettingsInput::validate`], con il campo responsabile.
    pub fn check(&self) -> Result<(), InvalidSetting> {
        let at = |field, message: String| InvalidSetting { field, message };
        if !(15..=1440).contains(&self.resync_min) {
            return Err(at(
                "resync_min",
                "la risincronizzazione va da 15 a 1440 minuti".to_string(),
            ));
        }
        if self.networks.len() > 20 {
            return Err(at("networks", "al massimo 20 reti".to_string()));
        }
        for net in &self.networks {
            Cidr::parse(net).map_err(|_| {
                at(
                    "networks",
                    format!("rete non valida: {}", super::clean_user_agent(net)),
                )
            })?;
        }
        if let Some(host) = &self.sip_host {
            validate_sip_host(host).map_err(|error| {
                at(
                    "sip_host",
                    match error {
                        TelephonyError::InvalidValue(message) => message,
                        other => other.to_string(),
                    },
                )
            })?;
        }
        Ok(())
    }
}

fn is_dns_name(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// Nome DNS (etichette `[A-Za-z0-9-]`, al massimo 253 caratteri) o IP, senza porta.
fn validate_sip_host(host: &str) -> Result<(), TelephonyError> {
    if host.parse::<IpAddr>().is_ok() || is_dns_name(host) {
        Ok(())
    } else {
        Err(invalid(format!(
            "indirizzo SIP non valido (nome o IP, senza porta): {}",
            super::clean_user_agent(host)
        )))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlatformProvisioning {
    #[serde(default)]
    pub public_url: Option<String>,
    #[serde(default)]
    pub sip_host: Option<String>,
    #[serde(default)]
    pub allow_plain_http: bool,
}

impl PlatformProvisioning {
    pub fn validate(&self) -> Result<(), TelephonyError> {
        if let Some(url) = &self.public_url {
            let rest = if let Some(r) = url.strip_prefix("https://") {
                r
            } else if let Some(r) = url.strip_prefix("http://") {
                if !self.allow_plain_http {
                    return Err(invalid("http:// richiede il permesso per l'HTTP in chiaro"));
                }
                r
            } else {
                return Err(invalid("l'URL pubblico deve essere https://host[:porta]"));
            };
            let (host, port) = match rest.split_once(':') {
                Some((h, p)) => (h, Some(p)),
                None => (rest, None),
            };
            let port_ok = port.is_none_or(|p| {
                !p.is_empty()
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && p.parse::<u16>().is_ok_and(|n| n > 0)
            });
            if !port_ok || !(is_dns_name(host) || host.parse::<std::net::Ipv4Addr>().is_ok()) {
                return Err(invalid(
                    "l'URL pubblico deve essere https://host[:porta], senza percorso né query",
                ));
            }
        }
        if let Some(host) = &self.sip_host {
            validate_sip_host(host)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effective {
    pub public_url: String,
    pub sip_host: String,
}

/// `None`: provisioning spento. L'indirizzo SIP del tenant prevale su quello di piattaforma.
pub fn effective(
    platform: &PlatformProvisioning,
    tenant: &ProvisioningSettings,
) -> Option<Effective> {
    let public_url = platform.public_url.clone().filter(|u| !u.is_empty())?;
    let sip_host = tenant
        .sip_host
        .clone()
        .filter(|h| !h.is_empty())
        .or_else(|| platform.sip_host.clone().filter(|h| !h.is_empty()))?;
    Some(Effective {
        public_url,
        sip_host,
    })
}

/// `<public_url>/_prov/<token>/`.
pub fn provisioning_url(public_url: &str, token: &str) -> String {
    format!("{}/_prov/{token}/", public_url.trim_end_matches('/'))
}

#[derive(Clone)]
pub struct Account {
    pub number: String,
    pub display_name: String,
    pub sip_username: String,
    pub sip_password: String,
}

// Mai la password nei log.
impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("number", &self.number)
            .field("display_name", &self.display_name)
            .field("sip_username", &self.sip_username)
            .field("sip_password", &"***")
            .finish()
    }
}

#[derive(Clone)]
pub struct PhoneProfile {
    pub mac: Mac,
    pub model: &'static ModelInfo,
    pub account: Option<Account>,
    pub sip_host: String,
    pub sip_port: u16,
    pub transport: Transport,
    pub provisioning_url: String,
    pub timezone: String,
    pub language: ProvLanguage,
    pub resync_min: u32,
}

// Mai il token dell'URL né la password (questa è già mascherata da `Account`).
impl fmt::Debug for PhoneProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhoneProfile")
            .field("mac", &self.mac)
            .field("model", &self.model)
            .field("account", &self.account)
            .field("sip_host", &self.sip_host)
            .field("sip_port", &self.sip_port)
            .field("transport", &self.transport)
            .field("provisioning_url", &super::mask_url(&self.provisioning_url))
            .field("timezone", &self.timezone)
            .field("language", &self.language)
            .field("resync_min", &self.resync_min)
            .finish()
    }
}

#[derive(Clone)]
pub struct GeneratedFile {
    pub body: Vec<u8>,
    pub content_type: &'static str,
}

// Il corpo contiene la password SIP: mai nei log.
impl fmt::Debug for GeneratedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeneratedFile")
            .field("content_type", &self.content_type)
            .field("body_len", &self.body.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> PhoneInput {
        PhoneInput {
            mac: "80:5E:C0:AA:16:01".into(),
            vendor: Vendor::Yealink,
            model: "T54W".into(),
            extension: Some("101".into()),
            transport: Transport::Udp,
            label: Some("Reception".into()),
        }
    }

    #[test]
    fn phone_input_validation() {
        assert_eq!(input().validate().unwrap().as_str(), "805ec0aa1601");
        let mut other_vendor = input();
        other_vendor.vendor = Vendor::Snom;
        assert!(other_vendor.validate().is_err());
        let mut long = input();
        long.label = Some("x".repeat(101));
        assert!(long.validate().is_err());
        long.label = Some("x".repeat(100));
        assert!(long.validate().is_ok());
        long.label = Some(format!("  {}  ", "x".repeat(100)));
        assert!(long.validate().is_ok());
        let mut ctrl = input();
        ctrl.label = Some("a\nb".into());
        assert!(ctrl.validate().is_err());
        let mut empty = input();
        empty.label = Some("   ".into());
        assert!(empty.validate().is_ok());
        assert_eq!(empty.clean_label(), None);
        assert_eq!(input().clean_label().as_deref(), Some("Reception"));
        let mut bad_mac = input();
        bad_mac.mac = "xyz".into();
        assert!(bad_mac.validate().is_err());
    }

    fn settings_input() -> SettingsInput {
        SettingsInput {
            sip_host: None,
            resync_min: 60,
            language: ProvLanguage::It,
            networks: vec![],
        }
    }

    #[test]
    fn settings_input_limits() {
        assert!(settings_input().validate().is_ok());
        for (min, ok) in [(14, false), (15, true), (1440, true), (1441, false)] {
            let mut s = settings_input();
            s.resync_min = min;
            assert_eq!(s.validate().is_ok(), ok, "{min}");
        }
        let mut s = settings_input();
        s.networks = (0..20).map(|i| format!("10.0.{i}.0/24")).collect();
        assert!(s.validate().is_ok());
        s.networks.push("10.1.0.0/24".into());
        assert!(s.validate().is_err());
        s.networks = vec!["10.0.0.0/33".into()];
        assert!(s.validate().is_err());
        s.networks = vec!["pippo".into()];
        assert!(s.validate().is_err());
        let mut s = settings_input();
        s.sip_host = Some("pbx.example.it:5060".into());
        assert!(s.validate().is_err());
        s.sip_host = Some("pbx.example.it".into());
        assert!(s.validate().is_ok());
    }

    #[test]
    fn settings_check_names_the_field() {
        let field = |s: SettingsInput| s.check().unwrap_err().field;
        let mut s = settings_input();
        s.resync_min = 5;
        assert_eq!(field(s), "resync_min");
        let mut s = settings_input();
        s.networks = vec!["pippo".into()];
        assert_eq!(field(s), "networks");
        let mut s = settings_input();
        s.networks = (0..21).map(|i| format!("10.0.{i}.0/24")).collect();
        assert_eq!(field(s), "networks");
        let mut s = settings_input();
        s.sip_host = Some("x:1".into());
        assert_eq!(field(s), "sip_host");
    }

    #[test]
    fn platform_validation() {
        let p = |url: &str, sip: Option<&str>, plain: bool| PlatformProvisioning {
            public_url: Some(url.into()),
            sip_host: sip.map(Into::into),
            allow_plain_http: plain,
        };
        assert!(
            p("https://pbx.example.it:8443", None, false)
                .validate()
                .is_ok()
        );
        assert!(
            p("https://pbx.example.it", Some("192.0.2.10"), false)
                .validate()
                .is_ok()
        );
        assert!(p("https://x/percorso", None, false).validate().is_err());
        assert!(p("https://x/", None, false).validate().is_err());
        assert!(p("https://x?a=b", None, false).validate().is_err());
        assert!(p("https://x:0", None, false).validate().is_err());
        assert!(p("ftp://x", None, false).validate().is_err());
        assert!(p("http://x", None, false).validate().is_err());
        assert!(p("http://x", None, true).validate().is_ok());
        assert!(
            p("https://x", Some("pbx.example.it:5060"), false)
                .validate()
                .is_err()
        );
        assert!(p("https://x", Some("a..b"), false).validate().is_err());
        assert!(PlatformProvisioning::default().validate().is_ok());
    }

    fn tenant(sip: Option<&str>) -> ProvisioningSettings {
        ProvisioningSettings {
            token: "t".repeat(32),
            previous_token: None,
            previous_until: None,
            sip_host: sip.map(Into::into),
            resync_min: 60,
            language: ProvLanguage::It,
            networks: vec![],
        }
    }

    #[test]
    fn effective_is_none_until_platform_is_configured() {
        let mut platform = PlatformProvisioning::default();
        assert!(effective(&platform, &tenant(None)).is_none());
        platform.sip_host = Some("sip.example.it".into());
        assert!(effective(&platform, &tenant(None)).is_none());
        platform.public_url = Some("https://pbx.example.it".into());
        let e = effective(&platform, &tenant(None)).unwrap();
        assert_eq!(e.sip_host, "sip.example.it");
        let e = effective(&platform, &tenant(Some("t.example.it"))).unwrap();
        assert_eq!(e.sip_host, "t.example.it");
        // Solo il sip_host del tenant, con public_url.
        platform.sip_host = None;
        assert!(effective(&platform, &tenant(None)).is_none());
        assert!(effective(&platform, &tenant(Some("t.example.it"))).is_some());
        // Senza public_url resta spento.
        platform.public_url = None;
        assert!(effective(&platform, &tenant(Some("t.example.it"))).is_none());
        assert_eq!(
            provisioning_url("https://pbx.example.it", "TOK"),
            "https://pbx.example.it/_prov/TOK/"
        );
    }

    #[test]
    fn secrets_are_not_in_debug_output() {
        let s = format!("{:?}", tenant(None));
        assert!(!s.contains(&"t".repeat(32)));
        let a = Account {
            number: "101".into(),
            display_name: "A".into(),
            sip_username: "101".into(),
            sip_password: "segretissima".into(),
        };
        assert!(!format!("{a:?}").contains("segretissima"));
        let file = GeneratedFile {
            body: b"account.1.password = segreta123".to_vec(),
            content_type: "text/plain; charset=utf-8",
        };
        assert!(!format!("{file:?}").contains("segreta123"));
    }

    #[test]
    fn phone_roundtrips_through_bson() {
        let phone = Phone {
            mac: Mac::parse("805ec0aa1601").unwrap(),
            vendor: Vendor::Snom,
            model: "D785".into(),
            extension: None,
            transport: Transport::Tcp,
            label: None,
            created_at: DateTime::now(),
            last_fetch: None,
            last_refused: None,
        };
        let doc = mongodb::bson::to_document(&phone).unwrap();
        assert_eq!(doc.get_str("_id").unwrap(), "805ec0aa1601");
        assert_eq!(doc.get_str("vendor").unwrap(), "snom");
        assert_eq!(doc.get_str("transport").unwrap(), "tcp");
        let back: Phone = mongodb::bson::from_document(doc).unwrap();
        assert_eq!(back.mac, phone.mac);
    }
}
