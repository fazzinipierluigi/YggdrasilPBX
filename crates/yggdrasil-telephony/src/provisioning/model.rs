//! Telefono, impostazioni del tenant e della piattaforma, profilo per i generatori.

use std::fmt;
use std::net::IpAddr;

use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};

use super::catalog::{FetchScheme, ModelInfo, Transport, Vendor, find_model};
use super::directory::{DirectoryLinks, LastDirectory, LastPersonal};
use super::firmware::FirmwareRef;
use super::keys::{Key, ResolvedKey};
use super::mac::Mac;
use super::settings::{EffectiveSettings, PhoneOverrides, Ringtone, TimeFormat, validate_timezone};
use crate::TelephonyError;
use crate::security::Cidr;
use crate::sip_tls::{Encryption, SIP_TLS_PORT, Srtp};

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
    /// Assente nei documenti vecchi: `None` (il 403 del HTTP in chiaro).
    #[serde(default)]
    pub reason: Option<RefusedReason>,
}

/// Perché una richiesta è stata rifiutata.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusedReason {
    PlainHttp,
    SecureConfigOverHttp,
    SecureConfigOverTftp,
}

/// Linea in più di un telefono: la linea 2… del modello con il suo interno
/// (per una base DECT, il portatile N).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraLine {
    pub line: u8,
    pub extension: String,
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
    /// Linee oltre la prima. Assente nei documenti del pezzo 1: vuoto.
    #[serde(default)]
    pub extra_lines: Vec<ExtraLine>,
    /// Moduli di espansione montati. Assente: 0.
    #[serde(default)]
    pub expansion_modules: u8,
    /// Impostazioni proprie del telefono. Assente: tutte ereditate.
    #[serde(default)]
    pub overrides: PhoneOverrides,
    /// `None`: usa il modello dei tasti del tenant; elenco (anche vuoto): tasti propri.
    #[serde(default)]
    pub keys: Option<Vec<Key>>,
    /// Il telefono ha ricevuto almeno una volta un file con TLS o SRTP: da
    /// allora i generatori scrivono anche i valori di «spento», perché il
    /// telefono tiene quelli provisionati che il file non riscrive. Assente
    /// (telefoni mai cifrati): falso, e il documento non lo scrive.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secure_provisioned: bool,
    /// Ultimo scaricamento della directory (pezzo 8). Assente: mai.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_directory: Option<LastDirectory>,
    /// Ultimo scaricamento dei contatti personali: solo per `GET /me`
    /// dell'utente, mai nella REST dei telefoni. Assente: mai.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_personal: Option<LastPersonal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhoneInput {
    pub mac: String,
    pub vendor: Vendor,
    pub model: String,
    pub extension: Option<String>,
    pub transport: Transport,
    pub label: Option<String>,
    /// Assente: tiene le linee salvate (nessuna per un telefono nuovo).
    #[serde(default)]
    pub extra_lines: Option<Vec<ExtraLine>>,
    /// Assente: tiene il valore salvato (0 per un telefono nuovo).
    #[serde(default)]
    pub expansion_modules: Option<u8>,
    /// Assente: tiene gli override salvati (nessuno per un telefono nuovo).
    #[serde(default)]
    pub overrides: Option<PhoneOverrides>,
}

impl PhoneInput {
    /// Controlli di forma; il MAC normalizzato. Gli interni si verificano
    /// contro l'archivio, non qui.
    pub fn validate(&self) -> Result<Mac, TelephonyError> {
        let mac = Mac::parse(&self.mac)?;
        let Some(model) = find_model(self.vendor, &self.model) else {
            return Err(invalid(format!(
                "modello non in catalogo per questo produttore: {}",
                super::clean_user_agent(&self.model)
            )));
        };
        self.validate_lines(model)?;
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
        if let Some(overrides) = &self.overrides {
            overrides.validate()?;
        }
        Ok(mac)
    }

    /// Linee in più (da 2 a `lines` del modello, senza doppioni, interni
    /// diversi fra loro e dalla linea 1) e moduli (fino a `max_modules`).
    pub fn validate_lines(&self, model: &ModelInfo) -> Result<(), TelephonyError> {
        let mut lines = Vec::new();
        let mut extensions: Vec<&str> = self.extension.as_deref().into_iter().collect();
        for extra in self.extra_lines.iter().flatten() {
            if extra.line < 2 || extra.line > model.lines {
                return Err(invalid(if model.lines < 2 {
                    format!("il {} ha una sola linea", model.model)
                } else {
                    format!(
                        "la linea {} non esiste sul {} (linee in più da 2 a {})",
                        extra.line, model.model, model.lines
                    )
                }));
            }
            if lines.contains(&extra.line) {
                return Err(invalid(format!(
                    "la linea {} compare due volte",
                    extra.line
                )));
            }
            lines.push(extra.line);
            let number = extra.extension.trim();
            if number.is_empty() {
                return Err(invalid(format!(
                    "la linea {} non ha un interno",
                    extra.line
                )));
            }
            if extensions.contains(&number) {
                return Err(invalid(format!(
                    "l'interno {} è già su un'altra linea del telefono",
                    super::clean_user_agent(number)
                )));
            }
            extensions.push(number);
        }
        let max = model.expansion.map_or(0, |e| e.max_modules);
        if let Some(modules) = self.expansion_modules
            && modules > max
        {
            return Err(invalid(if max == 0 {
                format!("il {} non ha moduli di espansione", model.model)
            } else {
                format!(
                    "il {} accetta al massimo {max} moduli di espansione",
                    model.model
                )
            }));
        }
        Ok(())
    }

    /// `PUT` parziale: i campi nuovi assenti prendono il valore salvato (o il
    /// predefinito per un telefono nuovo). Il risultato ha sempre `Some`.
    pub fn merge_into(&self, saved: Option<&Phone>) -> PhoneInput {
        PhoneInput {
            extra_lines: Some(
                self.extra_lines
                    .clone()
                    .unwrap_or_else(|| saved.map(|p| p.extra_lines.clone()).unwrap_or_default()),
            ),
            expansion_modules: Some(
                self.expansion_modules
                    .unwrap_or_else(|| saved.map_or(0, |p| p.expansion_modules)),
            ),
            overrides: Some(
                self.overrides
                    .clone()
                    .unwrap_or_else(|| saved.map(|p| p.overrides.clone()).unwrap_or_default()),
            ),
            ..self.clone()
        }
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

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProvLanguage {
    #[default]
    It,
    En,
}

crate::wire_name::wire_names!(ProvLanguage {
    It => "it",
    En => "en",
});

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
    /// Fuso IANA dei telefoni; assente: `TenantSettings.timezone`.
    #[serde(default)]
    pub timezone: Option<String>,
    /// Assente: il file non scrive il formato dell'ora.
    #[serde(default)]
    pub time_format: Option<TimeFormat>,
    #[serde(default)]
    pub ringtone: Ringtone,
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
            .field("timezone", &self.timezone)
            .field("time_format", &self.time_format)
            .field("ringtone", &self.ringtone)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsInput {
    pub sip_host: Option<String>,
    pub resync_min: u32,
    pub language: ProvLanguage,
    pub networks: Vec<String>,
    /// Assente: tiene il salvato; vuoto: torna al fuso del tenant.
    #[serde(default)]
    pub timezone: Option<String>,
    /// Assente: tiene il salvato.
    #[serde(default)]
    pub time_format: Option<TimeFormat>,
    /// Assente: tiene il salvato.
    #[serde(default)]
    pub ringtone: Option<Ringtone>,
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
        if let Some(zone) = self.timezone.as_deref().filter(|z| !z.is_empty()) {
            validate_timezone(zone).map_err(|error| at("timezone", error.to_string()))?;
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

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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

/// Account SIP di una linea del telefono (per una base DECT, del portatile `line`).
#[derive(Clone)]
pub struct LineAccount {
    pub line: u8,
    pub account: Account,
    pub transport: Transport,
    /// Porta del server SIP per questa linea.
    pub port: u16,
    pub srtp: Srtp,
}

// Mai la password nei log.
impl fmt::Debug for LineAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LineAccount")
            .field("line", &self.line)
            .field("number", &self.account.number)
            .field("display_name", &self.account.display_name)
            .field("sip_username", &self.account.sip_username)
            .field("sip_password", &"********")
            .field("transport", &self.transport)
            .field("port", &self.port)
            .field("srtp", &self.srtp)
            .finish()
    }
}

#[derive(Clone)]
pub struct PhoneProfile {
    pub mac: Mac,
    pub model: &'static ModelInfo,
    /// Linee con un interno, la linea 1 per prima; vuoto: file senza account.
    pub accounts: Vec<LineAccount>,
    pub sip_host: String,
    pub sip_port: u16,
    pub provisioning_url: String,
    pub settings: EffectiveSettings,
    pub resync_min: u32,
    /// `None`: il telefono non ha tasti gestiti e il file non ne scrive.
    pub keys: Option<Vec<ResolvedKey>>,
    pub expansion_modules: u8,
    /// Firmware effettivo; `None`: il file è identico a quello dei pezzi 1 e 2.
    pub firmware: Option<FirmwareRef>,
    /// Il telefono ha già ricevuto TLS o SRTP ([`Phone::secure_provisioned`]):
    /// le linee senza sicurezza scrivono i valori espliciti di «spento».
    pub secure_provisioned: bool,
    /// URL della directory (pezzo 8); `None` con la directory spenta e per
    /// Gigaset: il file è identico a quello del pezzo 7.
    pub directory: Option<DirectoryLinks>,
}

impl LineAccount {
    /// Porta del server SIP: quella della linea con `tls`, altrimenti quella del telefono
    /// (l'uscita di udp/tcp resta com'era).
    pub fn server_port(&self, sip_port: u16) -> u16 {
        if self.transport == Transport::Tls {
            self.port
        } else {
            sip_port
        }
    }

    /// La linea chiede TLS o SRTP: solo allora i generatori scrivono le chiavi di sicurezza.
    pub fn is_secure(&self) -> bool {
        self.transport == Transport::Tls || self.srtp != Srtp::Off
    }
}

/// Trasporto, porta e SRTP effettivi di una linea (spec §10.1): `tls` (porta 5061) se
/// l'interno ha una cifratura diversa da `nessuna`, altrimenti il trasporto del telefono
/// (porta 5060).
pub fn effective_line(
    phone_transport: Transport,
    encryption: Encryption,
) -> (Transport, u16, Srtp) {
    if encryption.requires_tls() {
        (Transport::Tls, SIP_TLS_PORT, Srtp::from(encryption))
    } else {
        (phone_transport, 5060, Srtp::Off)
    }
}

impl PhoneProfile {
    /// Una linea ha trasporto `tls` o SRTP diverso da `Off`: il file non si serve in HTTP in
    /// chiaro (spec §11).
    pub fn needs_secure_channel(&self) -> bool {
        self.accounts.iter().any(LineAccount::is_secure)
    }

    /// I generatori scrivono le chiavi SRTP/TLS della linea: se è sicura, o
    /// (con i valori di «spento») se il telefono è già stato cifrato.
    pub fn writes_security(&self, line: &LineAccount) -> bool {
        line.is_secure() || self.secure_provisioned
    }

    /// Come [`Self::writes_security`] per le chiavi per telefono (Poly, Gigaset).
    pub fn writes_phone_security(&self) -> bool {
        self.needs_secure_channel() || self.secure_provisioned
    }

    /// Una linea è su `tls`.
    pub fn any_tls(&self) -> bool {
        self.accounts.iter().any(|l| l.transport == Transport::Tls)
    }

    /// SRTP per telefono (Poly, Gigaset): vale la linea più stretta.
    pub fn strictest_srtp(&self) -> Srtp {
        self.accounts
            .iter()
            .map(|l| l.srtp)
            .fold(Srtp::Off, |acc, s| match (acc, s) {
                (Srtp::Mandatory, _) | (_, Srtp::Mandatory) => Srtp::Mandatory,
                (Srtp::Optional, _) | (_, Srtp::Optional) => Srtp::Optional,
                _ => Srtp::Off,
            })
    }
}

// Mai il token dell'URL né le password delle linee.
impl fmt::Debug for PhoneProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhoneProfile")
            .field("mac", &self.mac)
            .field("model", &self.model)
            .field("accounts", &self.accounts)
            .field("sip_host", &self.sip_host)
            .field("sip_port", &self.sip_port)
            .field("provisioning_url", &super::mask_url(&self.provisioning_url))
            .field("settings", &self.settings)
            .field("resync_min", &self.resync_min)
            .field("keys", &self.keys)
            .field("expansion_modules", &self.expansion_modules)
            .field("firmware", &self.firmware)
            .field("directory", &self.directory)
            .finish()
    }
}

#[derive(Clone)]
pub struct GeneratedFile {
    pub body: Vec<u8>,
    pub content_type: &'static str,
}

impl GeneratedFile {
    /// Tipo dei file XML dei produttori (Snom, Grandstream, Fanvil, Poly, Gigaset).
    pub const XML: &'static str = "application/xml; charset=utf-8";
    /// Tipo dei file di testo (Yealink).
    pub const TEXT: &'static str = "text/plain; charset=utf-8";

    /// File XML di un produttore.
    pub fn xml(body: String) -> Self {
        Self {
            body: body.into_bytes(),
            content_type: Self::XML,
        }
    }

    /// File di testo di un produttore.
    pub fn text(body: String) -> Self {
        Self {
            body: body.into_bytes(),
            content_type: Self::TEXT,
        }
    }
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

    #[test]
    fn refused_reason_tftp_serde() {
        assert_eq!(
            serde_json::to_string(&RefusedReason::SecureConfigOverTftp).unwrap(),
            "\"secure_config_over_tftp\""
        );
        let new = mongodb::bson::doc! {
            "at": DateTime::from_millis(0), "ip": "10.0.0.1", "reason": "secure_config_over_tftp"
        };
        let r: RefusedFetch = mongodb::bson::from_document(new).unwrap();
        assert_eq!(r.reason, Some(RefusedReason::SecureConfigOverTftp));
    }

    #[test]
    fn refused_fetch_without_reason_reads_as_none() {
        let old = mongodb::bson::doc! { "at": DateTime::from_millis(0), "ip": "10.0.0.1" };
        let r: RefusedFetch = mongodb::bson::from_document(old).unwrap();
        assert_eq!(r.reason, None);
        let new = mongodb::bson::doc! {
            "at": DateTime::from_millis(0), "ip": "10.0.0.1", "reason": "secure_config_over_http"
        };
        let r: RefusedFetch = mongodb::bson::from_document(new).unwrap();
        assert_eq!(r.reason, Some(RefusedReason::SecureConfigOverHttp));
    }

    fn input() -> PhoneInput {
        PhoneInput {
            mac: "80:5E:C0:AA:16:01".into(),
            vendor: Vendor::Yealink,
            model: "T54W".into(),
            extension: Some("101".into()),
            transport: Transport::Udp,
            label: Some("Reception".into()),
            extra_lines: None,
            expansion_modules: None,
            overrides: None,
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
            timezone: None,
            time_format: None,
            ringtone: None,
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
        let mut s = settings_input();
        s.timezone = Some("Europe/Rome".into());
        assert!(s.validate().is_ok());
        s.timezone = Some(String::new());
        assert!(s.validate().is_ok());
        s.timezone = Some("Europe/Atlantide".into());
        assert_eq!(s.check().unwrap_err().field, "timezone");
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
            timezone: None,
            time_format: None,
            ringtone: Ringtone::Default,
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
            extra_lines: vec![],
            expansion_modules: 0,
            overrides: PhoneOverrides::default(),
            keys: None,
            secure_provisioned: false,
            last_directory: None,
            last_personal: None,
        };
        let doc = mongodb::bson::to_document(&phone).unwrap();
        assert_eq!(doc.get_str("_id").unwrap(), "805ec0aa1601");
        assert_eq!(doc.get_str("vendor").unwrap(), "snom");
        assert_eq!(doc.get_str("transport").unwrap(), "tcp");
        let back: Phone = mongodb::bson::from_document(doc).unwrap();
        assert_eq!(back.mac, phone.mac);
    }
    fn line(line: u8, extension: &str) -> ExtraLine {
        ExtraLine {
            line,
            extension: extension.into(),
        }
    }

    #[test]
    fn extra_lines_validation() {
        let with = |lines: Vec<ExtraLine>| PhoneInput {
            extra_lines: Some(lines),
            ..input()
        };
        assert!(
            with(vec![line(2, "102"), line(16, "116")])
                .validate()
                .is_ok()
        );
        for (bad, why) in [
            (vec![line(1, "102")], "linea 1"),
            (vec![line(17, "102")], "oltre il modello"),
            (vec![line(2, "102"), line(2, "103")], "linea doppia"),
            (vec![line(2, "101")], "stesso interno della linea 1"),
            (vec![line(2, "102"), line(3, "102")], "interno doppio"),
            (vec![line(2, "  ")], "interno vuoto"),
        ] {
            assert!(with(bad).validate().is_err(), "{why}");
        }
        // Moduli: fino a `max_modules` del modello, nessuno senza espansione.
        let modules = |model: &str, n: u8| PhoneInput {
            model: model.into(),
            expansion_modules: Some(n),
            ..input()
        };
        assert!(modules("T54W", 3).validate().is_ok());
        assert!(modules("T54W", 4).validate().is_err());
        assert!(modules("T31G", 0).validate().is_ok());
        assert!(modules("T31G", 1).validate().is_err());
        // Override con un fuso sconosciuto.
        let bad_zone = PhoneInput {
            overrides: Some(PhoneOverrides {
                timezone: Some("Europe/Atlantide".into()),
                ..PhoneOverrides::default()
            }),
            ..input()
        };
        assert!(bad_zone.validate().is_err());
    }

    fn saved_phone() -> Phone {
        Phone {
            mac: Mac::parse("805ec0aa1601").unwrap(),
            vendor: Vendor::Yealink,
            model: "T54W".into(),
            extension: Some("101".into()),
            transport: Transport::Udp,
            label: None,
            created_at: DateTime::now(),
            last_fetch: None,
            last_refused: None,
            extra_lines: vec![line(2, "102")],
            expansion_modules: 2,
            overrides: PhoneOverrides {
                ringtone: Some(Ringtone::Ring2),
                ..PhoneOverrides::default()
            },
            keys: None,
            secure_provisioned: false,
            last_directory: None,
            last_personal: None,
        }
    }

    #[test]
    fn put_merge_keeps_absent_fields() {
        let saved = saved_phone();
        let merged = input().merge_into(Some(&saved));
        assert_eq!(merged.extra_lines, Some(vec![line(2, "102")]));
        assert_eq!(merged.expansion_modules, Some(2));
        assert_eq!(merged.overrides, Some(saved.overrides.clone()));
        assert_eq!(merged.label.as_deref(), Some("Reception"));
        let explicit = PhoneInput {
            extra_lines: Some(vec![]),
            expansion_modules: Some(0),
            overrides: Some(PhoneOverrides::default()),
            ..input()
        };
        let merged = explicit.merge_into(Some(&saved));
        assert_eq!(merged.extra_lines, Some(vec![]));
        assert_eq!(merged.expansion_modules, Some(0));
        assert_eq!(merged.overrides, Some(PhoneOverrides::default()));
        let fresh = input().merge_into(None);
        assert_eq!(fresh.extra_lines, Some(vec![]));
        assert_eq!(fresh.expansion_modules, Some(0));
        assert_eq!(fresh.overrides, Some(PhoneOverrides::default()));
        // Assenti anche nel JSON del `PUT`.
        let json: PhoneInput = serde_json::from_str(
            r#"{"mac":"805ec0aa1601","vendor":"yealink","model":"T54W","extension":null,"transport":"udp","label":null}"#,
        )
        .unwrap();
        assert!(json.extra_lines.is_none() && json.expansion_modules.is_none());
        assert!(json.overrides.is_none());
    }

    #[test]
    fn old_phone_documents_still_deserialize() {
        // Documento del pezzo 1: nessun campo nuovo.
        let doc = mongodb::bson::doc! {
            "_id": "805ec0aa1601",
            "vendor": "yealink",
            "model": "T54W",
            "extension": "101",
            "transport": "tcp",
            "label": null,
            "created_at": DateTime::now(),
        };
        let phone: Phone = mongodb::bson::from_document(doc).unwrap();
        assert!(phone.extra_lines.is_empty());
        assert_eq!(phone.expansion_modules, 0);
        assert_eq!(phone.overrides, PhoneOverrides::default());
        assert!(phone.keys.is_none());
        let settings = mongodb::bson::doc! {
            "token": "t".repeat(32),
            "resync_min": 60,
            "language": "en",
        };
        let settings: ProvisioningSettings = mongodb::bson::from_document(settings).unwrap();
        assert_eq!(settings.timezone, None);
        assert_eq!(settings.time_format, None);
        assert_eq!(settings.ringtone, Ringtone::Default);
        // Tasti propri vuoti restano distinti da «eredita».
        let mut own = saved_phone();
        own.keys = Some(vec![]);
        let back: Phone =
            mongodb::bson::from_document(mongodb::bson::to_document(&own).unwrap()).unwrap();
        assert_eq!(back.keys, Some(vec![]));
    }

    #[test]
    fn phone_without_new_fields_reads_as_before() {
        // Documento del pezzo 7: niente `last_directory` né `last_personal`.
        let saved = saved_phone();
        let document = mongodb::bson::to_document(&saved).unwrap();
        assert!(!document.contains_key("last_directory"));
        assert!(!document.contains_key("last_personal"));
        let phone: Phone = mongodb::bson::from_document(document).unwrap();
        assert!(phone.last_directory.is_none() && phone.last_personal.is_none());

        // Con i campi: tornano uguali.
        let mut with = saved_phone();
        with.last_directory = Some(crate::provisioning::directory::LastDirectory {
            at: DateTime::from_millis(1_000),
            ip: "192.0.2.10".into(),
            format: "poly".into(),
            scheme: FetchScheme::Https,
            entries: 7,
            truncated: false,
            search: false,
            unchanged: false,
        });
        with.last_personal = Some(crate::provisioning::directory::LastPersonal {
            at: DateTime::from_millis(1_000),
            ip: "192.0.2.10".into(),
            user_id: "u1".into(),
            entries: 2,
        });
        let back: Phone =
            mongodb::bson::from_document(mongodb::bson::to_document(&with).unwrap()).unwrap();
        assert_eq!(back.last_directory, with.last_directory);
        assert_eq!(back.last_personal, with.last_personal);
    }

    fn account(number: &str, password: &str) -> Account {
        Account {
            number: number.into(),
            display_name: format!("Nome {number}"),
            sip_username: format!("u{number}"),
            sip_password: password.into(),
        }
    }

    #[test]
    fn profile_debug_hides_secrets() {
        let profile = PhoneProfile {
            mac: Mac::parse("805ec0aa1601").unwrap(),
            model: find_model(Vendor::Yealink, "T54W").unwrap(),
            accounts: (1..=3)
                .map(|n| LineAccount {
                    line: n,
                    account: account(&format!("10{n}"), &format!("segreta-linea-{n}")),
                    transport: Transport::Tcp,
                    port: 5060,
                    srtp: Srtp::Off,
                })
                .collect(),
            sip_host: "pbx.example.it".into(),
            sip_port: 5060,
            provisioning_url: "https://pbx.example.it/_prov/tok_segreto_123/".into(),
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
            secure_provisioned: false,
            directory: None,
        };
        let d = format!("{profile:?}");
        for n in 1..=3 {
            assert!(!d.contains(&format!("segreta-linea-{n}")), "{d}");
            assert!(d.contains(&format!("10{n}")), "{d}");
        }
        assert!(!d.contains("tok_segreto_123"), "{d}");
        assert!(d.contains("/_prov/***/"), "{d}");
        assert_eq!(d.matches("********").count(), 3, "{d}");
    }

    #[test]
    fn profile_debug_hides_firmware_token() {
        let token = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
        let url = format!("https://pbx.example.it/_prov/{token}/");
        let profile = PhoneProfile {
            mac: Mac::parse("805ec0aa1601").unwrap(),
            model: find_model(Vendor::Yealink, "T54W").unwrap(),
            accounts: vec![],
            sip_host: "pbx.example.it".into(),
            sip_port: 5060,
            provisioning_url: url.clone(),
            settings: EffectiveSettings {
                language: ProvLanguage::It,
                timezone: "Europe/Rome".into(),
                time_format: None,
                ringtone: Ringtone::Default,
            },
            resync_min: 60,
            keys: None,
            expansion_modules: 0,
            firmware: Some(FirmwareRef {
                short_id: "0123456789abcdef".into(),
                sha256: "0123456789abcdef".repeat(4),
                version: "96.86.0.70".into(),
                file_name: "T54W.rom".into(),
                url: format!("{url}fw-0123456789abcdef-T54W.rom"),
            }),
            secure_provisioned: false,
            directory: None,
        };
        for text in [format!("{profile:?}"), format!("{profile:#?}")] {
            assert!(!text.contains(token), "{text}");
            assert!(text.contains("fw-0123456789abcdef-T54W.rom"), "{text}");
            assert!(text.contains("96.86.0.70"), "{text}");
        }
    }

    #[test]
    fn line_account_debug_hides_secrets() {
        let line = LineAccount {
            line: 2,
            account: account("102", "segretissima"),
            transport: Transport::Udp,
            port: 5060,
            srtp: Srtp::Off,
        };
        let d = format!("{line:?}");
        assert!(!d.contains("segretissima"), "{d}");
        assert!(d.contains("********") && d.contains("u102"), "{d}");
    }

    #[test]
    fn settings_debug_hides_token() {
        let mut settings = tenant(None);
        settings.previous_token = Some("p".repeat(32));
        settings.timezone = Some("Europe/London".into());
        settings.time_format = Some(TimeFormat::H12);
        settings.ringtone = Ringtone::Ring4;
        let d = format!("{settings:?}");
        assert!(
            !d.contains(&"t".repeat(32)) && !d.contains(&"p".repeat(32)),
            "{d}"
        );
        assert!(
            d.contains("Europe/London") && d.contains("H12") && d.contains("Ring4"),
            "{d}"
        );
    }
}
