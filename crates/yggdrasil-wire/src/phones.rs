//! Telefoni e provisioning del tenant: le viste che il servizio dei telefoni
//! manda alla REST v1, alle pagine e alla TUI, e i tipi di telephony che
//! portano (produttore, trasporto, impostazioni dei telefoni).
//!
//! Le date sono [`Timestamp`]: nel JSON lo stesso testo RFC 3339 di prima.
//! La TUI decodifica questi stessi tipi; dove il tipo non è un corpo della
//! REST (`ToSchema`) i campi che la TUI riceveva come facoltativi hanno
//! `#[serde(default)]`, che agisce solo in lettura.

use serde::{Deserialize, Deserializer, Serialize};

use crate::Timestamp;
use crate::phone_files::{FirmwareDetail, FirmwareWarning};
use crate::phone_keys::KeyWarning;

// ------------------------------------------------------------- telephony ----

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Vendor {
    Yealink,
    Snom,
    Grandstream,
    Fanvil,
    Poly,
    Gigaset,
}

crate::wire_names!(Vendor {
    Yealink => "yealink",
    Snom => "snom",
    Grandstream => "grandstream",
    Fanvil => "fanvil",
    Poly => "poly",
    Gigaset => "gigaset",
});

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    #[default]
    Udp,
    Tcp,
    Tls,
}

crate::wire_names!(Transport {
    Udp => "udp",
    Tcp => "tcp",
    Tls => "tls",
});

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FetchScheme {
    #[serde(rename = "http")]
    Http,
    #[serde(rename = "https")]
    Https,
    #[serde(rename = "tftp")]
    Tftp,
}

crate::wire_names!(FetchScheme {
    Http => "http",
    Https => "https",
    Tftp => "tftp",
});

/// Perché una richiesta è stata rifiutata.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusedReason {
    PlainHttp,
    SecureConfigOverHttp,
    SecureConfigOverTftp,
}

crate::wire_names!(RefusedReason {
    PlainHttp => "plain_http",
    SecureConfigOverHttp => "secure_config_over_http",
    SecureConfigOverTftp => "secure_config_over_tftp",
});

/// Linea in più di un telefono: la linea 2… del modello con il suo interno
/// (per una base DECT, il portatile N).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraLine {
    pub line: u8,
    pub extension: String,
}

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProvLanguage {
    #[default]
    It,
    En,
}

crate::wire_names!(ProvLanguage {
    It => "it",
    En => "en",
});

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeFormat {
    H24,
    H12,
}

crate::wire_names!(TimeFormat {
    H24 => "h24",
    H12 => "h12",
});

/// `Default`: il file non scrive la suoneria e il telefono tiene la sua.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ringtone {
    #[default]
    Default,
    Ring1,
    Ring2,
    Ring3,
    Ring4,
    Ring5,
}

crate::wire_names!(Ringtone {
    Default => "default",
    Ring1 => "ring1",
    Ring2 => "ring2",
    Ring3 => "ring3",
    Ring4 => "ring4",
    Ring5 => "ring5",
});

/// Valori propri del telefono; ogni campo assente vuol dire «come il tenant».
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneOverrides {
    #[serde(default)]
    pub language: Option<ProvLanguage>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub time_format: Option<TimeFormat>,
    #[serde(default)]
    pub ringtone: Option<Ringtone>,
}

/// Impostazioni che i generatori scrivono nel file (e che il dettaglio del
/// telefono mostra).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveSettings {
    pub language: ProvLanguage,
    pub timezone: String,
    /// `None`: il file non scrive il formato dell'ora.
    pub time_format: Option<TimeFormat>,
    pub ringtone: Ringtone,
}

/// Una riga della guida: opzione, produttori, valore e nota.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DhcpHint {
    pub option: u8,
    pub vendors: Vec<Vendor>,
    pub value: String,
    pub note: String,
    /// Il valore è un'assunzione non confermata dalla documentazione del
    /// produttore.
    pub assumption: bool,
}

/// URL di provisioning con il token mascherato (`/_prov/***/`), per i log
/// e per i `Debug` delle viste che portano l'URL.
pub fn mask_url(url: &str) -> String {
    match url.split_once("/_prov/") {
        Some((head, rest)) => {
            let tail = rest.split_once('/').map_or("", |(_, t)| t);
            format!("{head}/_prov/***/{tail}")
        }
        None => url.to_string(),
    }
}

// ------------------------------------------------------------- servizio ----

/// Riga dell'elenco dei telefoni.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneRow {
    /// `80:5e:c0:aa:16:01`.
    pub mac: String,
    pub vendor: Vendor,
    pub model: String,
    pub extension: Option<String>,
    pub label: Option<String>,
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub last_fetch_at: Option<Timestamp>,
    pub last_fetch_ip: Option<String>,
    pub last_fetch_scheme: Option<FetchScheme>,
    /// Ultimo scaricamento della directory (pezzo 8).
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub last_directory_at: Option<Timestamp>,
}

/// Avviso della pagina del telefono. Quelli del pezzo 1 sono stringhe nel
/// JSON; quelli dei tasti ([`KeyWarning`]) oggetti con `type`, posizione e
/// motivo (`tasto_orfano`, `linea_senza_interno`, `modulo_non_montato`,
/// `codice_coda_senza_code`).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhoneWarning {
    /// La piattaforma non ha configurato il provisioning (o manca l'host SIP).
    #[serde(rename = "provisioning_spento")]
    ProvisioningOff,
    /// L'ultimo scaricamento è arrivato in HTTP in chiaro.
    #[serde(rename = "scaricato_in_http")]
    FetchedOverHttp,
    /// L'ultimo scaricamento viene da un IP fuori dalle «Reti ammesse»
    /// dell'interno: il telefono non potrà registrarsi.
    #[serde(rename = "fuori_reti_ammesse")]
    OutsideAllowedNetworks,
    /// Il telefono non ha ancora scaricato la configurazione.
    #[serde(rename = "mai_scaricato")]
    NeverFetched,
    /// Il file personalizzato del modello non funziona per questo telefono:
    /// riceve il file generato (spec §8.7). Il messaggio non c'è: chi ha
    /// solo `Lettura` non vede la sorgente.
    #[serde(rename = "file_personalizzato_non_valido")]
    TemplateInvalid,
    /// Il file del telefono (con TLS o SRTP) è stato rifiutato in HTTP in
    /// chiaro e non c'è uno scaricamento HTTPS più recente (spec §11).
    #[serde(rename = "cifrato_rifiutato_in_chiaro")]
    SecureConfigRefused,
    /// Nessun SAN del certificato attivo copre l'host SIP di una linea
    /// `tls`: il telefono rifiuterà il server (spec §10.3).
    #[serde(rename = "certificato_non_copre_host")]
    CertificateHostMismatch,
    /// L'ultimo scaricamento della directory era tagliato dal limite
    /// (pezzo 8, spec §11).
    #[serde(rename = "rubrica_tagliata")]
    DirectoryTruncated,
    /// Directory accesa e configurazione scaricata dopo l'accensione, ma
    /// la directory mai: formato non supportato dal firmware o URL bloccato.
    #[serde(rename = "rubrica_mai_scaricata")]
    DirectoryNeverFetched,
    /// Un tasto saltato (o un codice di coda senza code) nella risoluzione.
    #[serde(untagged)]
    Key(KeyWarning),
    /// La versione desiderata del firmware non è nella libreria
    /// (`{"type": "firmware_mancante", "version": …}`).
    #[serde(untagged)]
    Firmware(FirmwareWarning),
}

impl PhoneWarning {
    /// Il nome nel JSON degli avvisi senza dati (`mai_scaricato`…); `None`
    /// per quelli dei tasti e del firmware, che sono oggetti.
    pub fn name(&self) -> Option<&'static str> {
        Some(match self {
            PhoneWarning::ProvisioningOff => "provisioning_spento",
            PhoneWarning::FetchedOverHttp => "scaricato_in_http",
            PhoneWarning::OutsideAllowedNetworks => "fuori_reti_ammesse",
            PhoneWarning::NeverFetched => "mai_scaricato",
            PhoneWarning::TemplateInvalid => "file_personalizzato_non_valido",
            PhoneWarning::SecureConfigRefused => "cifrato_rifiutato_in_chiaro",
            PhoneWarning::CertificateHostMismatch => "certificato_non_copre_host",
            PhoneWarning::DirectoryTruncated => "rubrica_tagliata",
            PhoneWarning::DirectoryNeverFetched => "rubrica_mai_scaricata",
            PhoneWarning::Key(_) | PhoneWarning::Firmware(_) => return None,
        })
    }
}

/// Avvisi del dettaglio in lettura: un avviso che questa versione non
/// conosce (servizio più nuovo della TUI) si scarta, come facevano le copie
/// della TUI.
fn known_warnings<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<PhoneWarning>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Read {
        Known(PhoneWarning),
        Unknown(serde::de::IgnoredAny),
    }
    Ok(Vec::<Read>::deserialize(d)?
        .into_iter()
        .filter_map(|warning| match warning {
            Read::Known(warning) => Some(warning),
            Read::Unknown(_) => None,
        })
        .collect())
}

/// File personalizzato del modello del telefono.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileTemplateKind {
    None,
    Extra,
    Replace,
}

crate::wire_names!(FileTemplateKind {
    None => "none",
    Extra => "extra",
    Replace => "replace",
});

/// Da dove vengono i tasti del telefono.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeysSource {
    /// Il modello dei tasti del tenant.
    Template,
    /// I tasti propri del telefono.
    Custom,
    /// Nessun tasto gestito: il file non ne scrive.
    None,
}

crate::wire_names!(KeysSource {
    Template => "template",
    Custom => "custom",
    None => "none",
});

/// Ultimo scaricamento come lo mostra il dettaglio.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchView {
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub at: Option<Timestamp>,
    pub ip: String,
    pub file: String,
    pub user_agent: String,
    pub scheme: FetchScheme,
}

/// Ultima richiesta rifiutata: fuori dalle reti del tenant (`reason`
/// assente) o configurazione cifrata in HTTP in chiaro
/// (`secure_config_over_http`).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedView {
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub at: Option<Timestamp>,
    pub ip: String,
    pub reason: Option<RefusedReason>,
}

/// SRTP di una linea come nel JSON (`off`, `optional`, `mandatory`).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SrtpView {
    Off,
    Optional,
    Mandatory,
}

crate::wire_names!(SrtpView {
    Off => "off",
    Optional => "optional",
    Mandatory => "mandatory",
});

/// Linea con un interno come la scrive il file del telefono: trasporto,
/// porta e SRTP effettivi (spec §10.1).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineView {
    pub line: u8,
    pub extension: String,
    pub transport: Transport,
    pub port: u16,
    pub srtp: SrtpView,
}

/// Ultimo scaricamento della directory come lo mostra il dettaglio (pezzo
/// 8): mai il testo cercato, nomi o numeri; mai `last_personal`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryFetchView {
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub at: Option<Timestamp>,
    pub ip: String,
    /// `yealink`, `snom_tbook`, `snom_minibrowser`, `grandstream`, `fanvil`,
    /// `poly`, `json`.
    pub format: String,
    pub scheme: FetchScheme,
    /// Voci degli elenchi interni e rubrica.
    pub entries: u32,
    pub truncated: bool,
    pub search: bool,
    pub unchanged: bool,
}

/// Un URL della directory servito al telefono, con il token a `<token>`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryUrlView {
    /// Nome del file (`yealink-rubrica.xml`, `directory.json`…).
    pub name: String,
    pub url: String,
}

/// Directory del telefono: i formati che riceve (spec §13.1).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneDirectoryView {
    pub formats: Vec<DirectoryUrlView>,
}

/// Dettaglio del telefono: la riga, il trasporto, l'ultimo scaricamento
/// completo, l'ultimo rifiuto per le reti del tenant e gli avvisi (in
/// quest'ordine: spento, HTTP, reti ammesse, mai scaricato, poi quelli dei
/// tasti); linee in più, moduli, override, impostazioni effettive e origine
/// dei tasti.
///
/// Non è un corpo della REST (lo è `PhoneView`, che ne deriva): i
/// `#[serde(default)]` servono alla TUI in lettura e non toccano il JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneDetail {
    pub phone: PhoneRow,
    pub transport: Transport,
    #[serde(default)]
    pub last_fetch: Option<FetchView>,
    #[serde(default)]
    pub last_refused: Option<RefusedView>,
    #[serde(default, deserialize_with = "known_warnings")]
    pub warnings: Vec<PhoneWarning>,
    /// Linee con un interno, la linea 1 per prima, con trasporto, porta e
    /// SRTP effettivi.
    #[serde(default)]
    pub lines: Vec<LineView>,
    #[serde(default)]
    pub extra_lines: Vec<ExtraLine>,
    #[serde(default)]
    pub expansion_modules: u8,
    #[serde(default)]
    pub overrides: PhoneOverrides,
    /// Impostazioni che il file scrive: override, poi tenant, poi predefinito.
    pub effective: EffectiveSettings,
    pub keys_source: KeysSource,
    /// File personalizzato del modello (`none`, `extra`, `replace`).
    pub file_template: FileTemplateKind,
    pub firmware: FirmwareDetail,
    /// Ultimo scaricamento della directory (pezzo 8); mai `last_personal`.
    #[serde(default)]
    pub last_directory: Option<DirectoryFetchView>,
    /// Formati della directory serviti al telefono; `None` con la directory
    /// spenta (e per Gigaset).
    #[serde(default)]
    pub directory: Option<PhoneDirectoryView>,
}

/// Risposta di `PhoneGet` sul canale della TUI: il dettaglio con
/// l'anteprima mascherata della configurazione (password `********`, token
/// `<token>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneDetailWithPreview {
    #[serde(flatten)]
    pub detail: PhoneDetail,
    #[serde(default)]
    pub preview: String,
    /// L'anteprima è il file generato senza il file personalizzato attivo
    /// (solo `Phones: Lettura`, Ruling 14).
    #[serde(default)]
    pub preview_without_template: bool,
}

/// Impostazioni del provisioning del tenant come le vede la pagina.
/// `Debug` è scritto a mano: mai il token nei log (spec §4 e §9.6).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvisioningView {
    /// `<public_url>/_prov/<token>/`, con il token a [`MASKED_TOKEN`] senza
    /// `Phones: Scrittura`; `None` con il provisioning spento.
    pub url: Option<String>,
    pub url_masked: bool,
    /// `tftp://<sip_host effettivo>:<porta>/<token>/`, con il token mascherato
    /// come `url`; `None` con il TFTP spento o il provisioning spento.
    pub tftp_url: Option<String>,
    /// Guida DHCP (spec §11) con gli stessi URL, mascherati come `url`;
    /// vuota con il provisioning spento.
    pub dhcp: Vec<DhcpHint>,
    pub enabled: bool,
    /// Fine della validità del token precedente, se è ancora valido.
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub previous_until: Option<Timestamp>,
    /// Host SIP del tenant (prevale su quello di piattaforma).
    pub sip_host: Option<String>,
    pub resync_min: u32,
    pub language: ProvLanguage,
    pub networks: Vec<String>,
    /// Fuso dei telefoni; `None`: quello del tenant.
    pub timezone: Option<String>,
    /// `None`: il file non scrive il formato dell'ora.
    pub time_format: Option<TimeFormat>,
    pub ringtone: Ringtone,
}

/// URL TFTP senza il percorso (`tftp://host:porta/***/`), per i `Debug`.
pub fn mask_tftp_url(url: &str) -> String {
    match url
        .split_once("://")
        .map(|(scheme, rest)| (scheme, rest.split('/').next()))
    {
        Some((scheme, Some(authority))) => format!("{scheme}://{authority}/***/"),
        _ => "***".to_string(),
    }
}

impl std::fmt::Debug for ProvisioningView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProvisioningView")
            .field("url", &self.url.as_deref().map(mask_url))
            .field("url_masked", &self.url_masked)
            .field("tftp_url", &self.tftp_url.as_deref().map(mask_tftp_url))
            .field(
                "dhcp",
                &self.dhcp.iter().map(|h| h.option).collect::<Vec<_>>(),
            )
            .field("enabled", &self.enabled)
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

/// Telefono sconosciuto, con i suggerimenti per il form «Aggiungi».
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnknownRow {
    /// `80:5e:c0:aa:16:01`.
    pub mac: String,
    /// Dal nome del file chiesto (o dal modello dello User-Agent): un
    /// suggerimento, non una prova.
    pub vendor_hint: Option<Vendor>,
    pub model_hint: Option<String>,
    pub ip: String,
    pub user_agent: String,
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub first_seen: Option<Timestamp>,
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>, format = DateTime))]
    pub last_seen: Option<Timestamp>,
    pub count: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    type Outcome = Result<(), serde_json::Error>;

    /// `as_str()` coincide con serde e `FromStr` torna indietro.
    fn assert_names<T>(variants: &[T], as_str: fn(T) -> &'static str)
    where
        T: Copy + std::fmt::Debug + PartialEq + Serialize + std::str::FromStr,
    {
        for &variant in variants {
            let name = as_str(variant);
            assert_eq!(
                serde_json::to_value(variant).ok(),
                Some(serde_json::Value::String(name.to_string())),
                "{variant:?}"
            );
            assert!(name.parse::<T>().ok() == Some(variant), "{variant:?}");
        }
        assert!("senza-nome".parse::<T>().is_err());
    }

    #[test]
    fn as_str_matches_serde() {
        assert_names(Vendor::WIRE_VARIANTS, Vendor::as_str);
        assert_names(Transport::WIRE_VARIANTS, Transport::as_str);
        assert_names(FetchScheme::WIRE_VARIANTS, FetchScheme::as_str);
        assert_names(RefusedReason::WIRE_VARIANTS, RefusedReason::as_str);
        assert_names(ProvLanguage::WIRE_VARIANTS, ProvLanguage::as_str);
        assert_names(TimeFormat::WIRE_VARIANTS, TimeFormat::as_str);
        assert_names(Ringtone::WIRE_VARIANTS, Ringtone::as_str);
        assert_names(FileTemplateKind::WIRE_VARIANTS, FileTemplateKind::as_str);
        assert_names(KeysSource::WIRE_VARIANTS, KeysSource::as_str);
        assert_names(SrtpView::WIRE_VARIANTS, SrtpView::as_str);
    }

    #[test]
    fn warning_name_matches_serde() -> Outcome {
        let named = [
            PhoneWarning::ProvisioningOff,
            PhoneWarning::FetchedOverHttp,
            PhoneWarning::OutsideAllowedNetworks,
            PhoneWarning::NeverFetched,
            PhoneWarning::TemplateInvalid,
            PhoneWarning::SecureConfigRefused,
            PhoneWarning::CertificateHostMismatch,
            PhoneWarning::DirectoryTruncated,
            PhoneWarning::DirectoryNeverFetched,
        ];
        for warning in named {
            let text = serde_json::to_value(&warning)?;
            assert_eq!(text.as_str(), warning.name(), "{warning:?}");
            assert_eq!(serde_json::from_value::<PhoneWarning>(text)?, warning);
        }
        let key = PhoneWarning::Key(KeyWarning::ModuleNotMounted { module: 1 });
        assert_eq!(key.name(), None);
        assert_eq!(
            serde_json::from_value::<PhoneWarning>(serde_json::to_value(&key)?)?,
            key
        );
        let firmware = PhoneWarning::Firmware(FirmwareWarning::Missing {
            version: "1.2".into(),
        });
        assert_eq!(firmware.name(), None);
        assert_eq!(
            serde_json::from_value::<PhoneWarning>(serde_json::to_value(&firmware)?)?,
            firmware
        );
        Ok(())
    }

    fn detail_json(warnings: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "phone": {"mac": "80:5e:c0:aa:16:01", "vendor": "yealink", "model": "T54W",
                      "extension": null, "label": null, "last_fetch_at": null,
                      "last_fetch_ip": null, "last_fetch_scheme": null,
                      "last_directory_at": null},
            "transport": "udp",
            "warnings": warnings,
            "effective": {"language": "it", "timezone": "Europe/Rome", "time_format": null,
                          "ringtone": "default"},
            "keys_source": "none",
            "file_template": "none",
            "firmware": {"desired": null, "source": "none", "current": null,
                         "status": "sconosciuto"},
            "preview": "account.1.password = ********"
        })
    }

    /// Un avviso che questa versione non conosce si scarta, gli altri
    /// restano; i campi facoltativi assenti prendono il valore vuoto.
    #[test]
    fn detail_skips_unknown_warnings() -> Outcome {
        let reply: PhoneDetailWithPreview =
            serde_json::from_value(detail_json(serde_json::json!([
                "mai_scaricato",
                "avviso_futuro",
                {"type": "tasto_futuro", "index": 3},
                {"type": "firmware_mancante", "version": "1.2"}
            ])))?;
        assert_eq!(
            reply.detail.warnings,
            vec![
                PhoneWarning::NeverFetched,
                PhoneWarning::Firmware(FirmwareWarning::Missing {
                    version: "1.2".into()
                }),
            ]
        );
        assert_eq!(reply.preview, "account.1.password = ********");
        assert!(!reply.preview_without_template);
        assert!(reply.detail.lines.is_empty());
        assert_eq!(reply.detail.overrides, PhoneOverrides::default());
        Ok(())
    }

    /// Il dettaglio con l'anteprima ha i campi del dettaglio allo stesso
    /// livello, più `preview` e `preview_without_template`.
    #[test]
    fn detail_with_preview_round_trips() -> Outcome {
        let reply: PhoneDetailWithPreview =
            serde_json::from_value(detail_json(serde_json::json!(["mai_scaricato"])))?;
        let value = serde_json::to_value(&reply)?;
        assert_eq!(value["preview"], "account.1.password = ********");
        assert_eq!(value["preview_without_template"], false);
        assert_eq!(value["phone"]["mac"], "80:5e:c0:aa:16:01");
        assert_eq!(
            serde_json::from_value::<PhoneDetailWithPreview>(value)?,
            reply
        );
        Ok(())
    }

    #[test]
    fn provisioning_debug_never_shows_the_token() {
        let token = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
        let view = ProvisioningView {
            url: Some(format!("https://pbx.example.com/_prov/{token}/")),
            url_masked: false,
            tftp_url: Some(format!("tftp://pbx.example.com:6969/{token}/")),
            dhcp: vec![DhcpHint {
                option: 66,
                vendors: vec![Vendor::Snom],
                value: format!("https://pbx.example.com/_prov/{token}/"),
                note: String::new(),
                assumption: false,
            }],
            enabled: true,
            previous_until: None,
            sip_host: None,
            resync_min: 60,
            language: ProvLanguage::It,
            networks: Vec::new(),
            timezone: None,
            time_format: None,
            ringtone: Ringtone::Default,
        };
        for debug in [format!("{view:?}"), format!("{view:#?}")] {
            assert!(!debug.contains(token), "{debug}");
            assert!(debug.contains("/_prov/***/"), "{debug}");
            assert!(
                debug.contains("tftp://pbx.example.com:6969/***/"),
                "{debug}"
            );
        }
    }
}
