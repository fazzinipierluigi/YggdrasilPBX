//! Directory per i telefoni (Fase 3, pezzo 8): tipi, nomi dei formati,
//! impostazioni del tenant e accesso registrato sul telefono. Gli elenchi si
//! costruiscono in [`store`] (rubrica e personali solo con `ContactStore`),
//! le funzioni pure in [`content`], i formati dei produttori in [`formats`].

pub mod content;
pub mod formats;
pub mod store;

use std::fmt;

use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};

use super::catalog::{FetchScheme, Vendor};
use super::{Mac, mask_url};

/// `_id` del documento delle impostazioni nella collezione `provisioning`.
pub const DIRECTORY_SETTINGS_ID: &str = "directory";

/// Voci al massimo, predefinito e limiti (spec §10.1).
pub const MAX_ENTRIES_DEFAULT: u32 = 1000;
pub const MAX_ENTRIES_MIN: u32 = 50;
pub const MAX_ENTRIES_MAX: u32 = 5000;
/// Minuti fra due scaricamenti, predefinito e limiti (spec §10.1).
pub const REFRESH_MIN_DEFAULT: u32 = 60;
pub const REFRESH_MIN_MIN: u32 = 15;
pub const REFRESH_MIN_MAX: u32 = 1440;
/// Cifre al massimo del prefisso per l'esterno.
pub const OUTSIDE_PREFIX_MAX: usize = 4;
/// Risultati di una ricerca, per elenco (minibrowser Snom e JSON).
pub const SEARCH_RESULTS: usize = 50;
/// Voci per pagina del minibrowser Snom.
pub const SNOM_PAGE: usize = 20;
/// Voci per pagina del JSON.
pub const JSON_PAGE: usize = 200;
/// Caratteri al massimo di `q` (oltre: elenco vuoto).
pub const MAX_QUERY: usize = 100;
/// Pagina più alta ammessa (oltre: 404).
pub const MAX_PAGE: u16 = 999;
/// Caratteri al massimo del nome di una voce.
pub const MAX_NAME: usize = 64;
/// Costruzioni di directory insieme, per processo (oltre, dopo 3 s: 503).
pub const BUILD_PERMITS: usize = 8;
/// Secondi di attesa di un permesso di costruzione.
pub const BUILD_WAIT_S: u64 = 3;
/// Richieste di directory al minuto per telefono (tenant, MAC).
pub const PER_PHONE_PER_MIN: u32 = 120;
/// Telefoni al massimo nel secchiello in memoria (via il meno recente).
pub const PHONE_BUCKET_CAP: usize = 10_000;

/// Tetti per formato (Task 1, `docs/progress/tasks/2026-12-07-prova-directory.md`).
pub const YEALINK_CAP: u32 = 1000;
pub const SNOM_TBOOK_CAP: u32 = 1000;
pub const GRANDSTREAM_CAP: u32 = 1000;
pub const FANVIL_CAP: u32 = 500;
/// **[ASSUNZIONE]** del Task 1.
pub const POLY_CAP: u32 = 500;

/// Uno dei tre elenchi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DirectoryList {
    Interni,
    Rubrica,
    Personali,
}

impl DirectoryList {
    pub const ALL: [DirectoryList; 3] = [Self::Interni, Self::Rubrica, Self::Personali];

    /// Nome negli URL e nel JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Interni => "interni",
            Self::Rubrica => "rubrica",
            Self::Personali => "personali",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|list| list.as_str() == text)
    }

    /// Nome mostrato sul telefono.
    pub fn title(self) -> &'static str {
        match self {
            Self::Interni => "Interni",
            Self::Rubrica => "Rubrica",
            Self::Personali => "I miei contatti",
        }
    }
}

/// Elenco chiesto al JSON (`list=`): uno dei tre o tutti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JsonList {
    Interni,
    Rubrica,
    Personali,
    #[default]
    Tutte,
}

impl JsonList {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "tutte" => Some(Self::Tutte),
            other => DirectoryList::parse(other).map(Self::from),
        }
    }

    /// L'elenco singolo; `None` per `tutte`.
    pub fn single(self) -> Option<DirectoryList> {
        match self {
            Self::Interni => Some(DirectoryList::Interni),
            Self::Rubrica => Some(DirectoryList::Rubrica),
            Self::Personali => Some(DirectoryList::Personali),
            Self::Tutte => None,
        }
    }
}

impl From<DirectoryList> for JsonList {
    fn from(list: DirectoryList) -> Self {
        match list {
            DirectoryList::Interni => Self::Interni,
            DirectoryList::Rubrica => Self::Rubrica,
            DirectoryList::Personali => Self::Personali,
        }
    }
}

/// Formato servito: dal nome sotto `dir/` ([`DirectoryFormat::parse`]) o,
/// per Poly, dal nome `<mac>-directory.xml` della rotta principale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DirectoryFormat {
    YealinkList(DirectoryList),
    SnomTbook,
    SnomMenu,
    SnomDir(DirectoryList),
    SnomSearch(DirectoryList),
    Grandstream,
    Fanvil,
    Poly,
    Json,
}

impl DirectoryFormat {
    /// Nomi fissi sotto `dir/`, maiuscole e minuscole distinte; ogni altro
    /// nome è `None` (404 senza evento). Poly non ha un nome qui.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "snom-tbook.xml" => return Some(Self::SnomTbook),
            "snom-menu.xml" => return Some(Self::SnomMenu),
            "phonebook.xml" => return Some(Self::Grandstream),
            "fanvil.xml" => return Some(Self::Fanvil),
            "directory.json" => return Some(Self::Json),
            _ => {}
        }
        let stem = name.strip_suffix(".xml")?;
        if let Some(list) = stem.strip_prefix("yealink-") {
            return DirectoryList::parse(list).map(Self::YealinkList);
        }
        if let Some(list) = stem.strip_prefix("snom-dir-") {
            return DirectoryList::parse(list).map(Self::SnomDir);
        }
        if let Some(list) = stem.strip_prefix("snom-search-") {
            return DirectoryList::parse(list).map(Self::SnomSearch);
        }
        None
    }

    /// Il nome sotto `dir/`, inverso di [`Self::parse`]; `None` per Poly.
    pub fn file_name(self) -> Option<String> {
        Some(match self {
            Self::YealinkList(list) => format!("yealink-{}.xml", list.as_str()),
            Self::SnomTbook => "snom-tbook.xml".into(),
            Self::SnomMenu => "snom-menu.xml".into(),
            Self::SnomDir(list) => format!("snom-dir-{}.xml", list.as_str()),
            Self::SnomSearch(list) => format!("snom-search-{}.xml", list.as_str()),
            Self::Grandstream => "phonebook.xml".into(),
            Self::Fanvil => "fanvil.xml".into(),
            Self::Poly => return None,
            Self::Json => "directory.json".into(),
        })
    }

    /// Produttore a cui si serve; `None` per il JSON (a tutti).
    pub fn vendor(self) -> Option<Vendor> {
        match self {
            Self::YealinkList(_) => Some(Vendor::Yealink),
            Self::SnomTbook | Self::SnomMenu | Self::SnomDir(_) | Self::SnomSearch(_) => {
                Some(Vendor::Snom)
            }
            Self::Grandstream => Some(Vendor::Grandstream),
            Self::Fanvil => Some(Vendor::Fanvil),
            Self::Poly => Some(Vendor::Poly),
            Self::Json => None,
        }
    }

    /// Nome del formato in `last_directory.format` e nei log.
    pub fn log_name(self) -> &'static str {
        match self {
            Self::YealinkList(_) => "yealink",
            Self::SnomTbook => "snom_tbook",
            Self::SnomMenu | Self::SnomDir(_) | Self::SnomSearch(_) => "snom_minibrowser",
            Self::Grandstream => "grandstream",
            Self::Fanvil => "fanvil",
            Self::Poly => "poly",
            Self::Json => "json",
        }
    }

    /// Tetto di voci del formato (vale il minore con `max_entries`);
    /// `None`: solo `max_entries` (minibrowser e JSON, a pagine).
    pub fn cap(self) -> Option<u32> {
        match self {
            Self::YealinkList(_) => Some(YEALINK_CAP),
            Self::SnomTbook => Some(SNOM_TBOOK_CAP),
            Self::Grandstream => Some(GRANDSTREAM_CAP),
            Self::Fanvil => Some(FANVIL_CAP),
            Self::Poly => Some(POLY_CAP),
            Self::SnomMenu | Self::SnomDir(_) | Self::SnomSearch(_) | Self::Json => None,
        }
    }
}

/// Tipo di un numero: `interno` più i tipi della rubrica (pezzo 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NumberKind {
    Interno,
    Ufficio,
    Cellulare,
    Casa,
    Fax,
    Altro,
}

impl From<crate::contacts::NumberType> for NumberKind {
    fn from(kind: crate::contacts::NumberType) -> Self {
        use crate::contacts::NumberType;
        match kind {
            NumberType::Ufficio => Self::Ufficio,
            NumberType::Cellulare => Self::Cellulare,
            NumberType::Casa => Self::Casa,
            NumberType::Fax => Self::Fax,
            NumberType::Altro => Self::Altro,
        }
    }
}

/// Numero da comporre di una voce (spec §7.1: mai `+`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialNumber {
    #[serde(rename = "type")]
    pub kind: NumberKind,
    pub dial: String,
}

/// Una voce di un elenco, pronta per i formati.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryEntry {
    pub list: DirectoryList,
    /// Fino a [`MAX_NAME`] caratteri, senza caratteri di controllo.
    pub name: String,
    pub first_name: String,
    pub last_name: String,
    pub company: String,
    pub numbers: Vec<DialNumber>,
}

/// Impostazioni del tenant (`provisioning/_id: "directory"`, spec §10.1).
/// Documento assente o campi assenti: i predefiniti.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectorySettings {
    pub enabled: bool,
    pub extensions: bool,
    pub shared: bool,
    pub personal: bool,
    pub max_entries: u32,
    pub refresh_min: u32,
    pub outside_prefix: String,
    pub updated_at: Option<DateTime>,
    pub updated_by: Option<String>,
}

impl Default for DirectorySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            extensions: true,
            shared: true,
            personal: true,
            max_entries: MAX_ENTRIES_DEFAULT,
            refresh_min: REFRESH_MIN_DEFAULT,
            outside_prefix: String::new(),
            updated_at: None,
            updated_by: None,
        }
    }
}

impl DirectorySettings {
    /// L'elenco è acceso dal tenant.
    pub fn list_enabled(&self, list: DirectoryList) -> bool {
        match list {
            DirectoryList::Interni => self.extensions,
            DirectoryList::Rubrica => self.shared,
            DirectoryList::Personali => self.personal,
        }
    }
}

/// URL della directory nel profilo del telefono (spec §12.1), con il token
/// del provisioning: il `Debug` lo maschera.
#[derive(Clone, PartialEq, Eq)]
pub struct DirectoryLinks {
    /// Un URL per elenco attivo, per i formati che ne hanno uno per elenco.
    pub lists: Vec<(DirectoryList, String)>,
    /// URL del formato unico del produttore o del menu Snom.
    pub single: Option<String>,
    pub json_url: String,
    pub refresh_min: u32,
    pub https: bool,
}

impl DirectoryLinks {
    /// URL della directory per il produttore (spec §7.2, §12.1), dall'URL
    /// di provisioning (`…/_prov/<token>/`) e dagli elenchi presenti, in
    /// ordine interni, rubrica, personali: Yealink un URL per elenco; Snom
    /// gli elenchi del minibrowser e il menu; Grandstream, Fanvil e Poly un
    /// URL unico. `None` per Gigaset (nessuna rubrica remota).
    pub fn for_vendor(
        vendor: Vendor,
        provisioning_url: &str,
        mac: &Mac,
        lists: &[DirectoryList],
        refresh_min: u32,
    ) -> Option<Self> {
        let base = provisioning_url.trim_end_matches('/');
        let dir = format!("{base}/dir/{}", mac.as_str());
        let per_list = |prefix: &str| -> Vec<(DirectoryList, String)> {
            DirectoryList::ALL
                .into_iter()
                .filter(|list| lists.contains(list))
                .map(|list| (list, format!("{dir}/{prefix}{}.xml", list.as_str())))
                .collect()
        };
        let (lists, single) = match vendor {
            Vendor::Yealink => (per_list("yealink-"), None),
            Vendor::Snom => (per_list("snom-dir-"), Some(format!("{dir}/snom-menu.xml"))),
            Vendor::Grandstream => (Vec::new(), Some(format!("{dir}/phonebook.xml"))),
            Vendor::Fanvil => (Vec::new(), Some(format!("{dir}/fanvil.xml"))),
            Vendor::Poly => (
                Vec::new(),
                Some(format!("{base}/{}-directory.xml", mac.as_str())),
            ),
            Vendor::Gigaset => return None,
        };
        Some(Self {
            lists,
            single,
            json_url: format!("{dir}/directory.json"),
            refresh_min,
            https: base.starts_with("https://"),
        })
    }

    /// `{public_url}/_prov/{token}/dir/{mac}`, senza `/` finale.
    pub fn dir_url(&self) -> &str {
        self.json_url
            .strip_suffix("/directory.json")
            .unwrap_or(&self.json_url)
    }

    /// URL dell'elenco, se presente.
    pub fn list_url(&self, list: DirectoryList) -> Option<&str> {
        self.lists
            .iter()
            .find(|(l, _)| *l == list)
            .map(|(_, url)| url.as_str())
    }
}

// Mai il token nei log.
impl fmt::Debug for DirectoryLinks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lists: Vec<(DirectoryList, String)> = self
            .lists
            .iter()
            .map(|(list, url)| (*list, mask_url(url)))
            .collect();
        f.debug_struct("DirectoryLinks")
            .field("lists", &lists)
            .field("single", &self.single.as_deref().map(mask_url))
            .field("json_url", &mask_url(&self.json_url))
            .field("refresh_min", &self.refresh_min)
            .field("https", &self.https)
            .finish()
    }
}

/// Ultimo scaricamento della directory, sul documento del telefono (§11).
/// Mai il testo cercato né nomi o numeri.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastDirectory {
    pub at: DateTime,
    pub ip: String,
    /// [`DirectoryFormat::log_name`].
    pub format: String,
    pub scheme: FetchScheme,
    /// Voci servite degli elenchi interni e rubrica.
    pub entries: u32,
    pub truncated: bool,
    /// La richiesta aveva `q`.
    pub search: bool,
    /// 304 con `If-None-Match`.
    pub unchanged: bool,
}

/// Ultimo scaricamento dei contatti personali (§11): solo per `GET /me`
/// dell'utente `user_id`, mai nella REST dei telefoni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastPersonal {
    pub at: DateTime,
    pub ip: String,
    pub user_id: String,
    pub entries: u32,
}

/// Parametri della richiesta: `q` e `page` (minibrowser e JSON), `list`
/// (solo JSON).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DirectoryQuery {
    pub q: Option<String>,
    pub page: u16,
    pub list: JsonList,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provisioning::{FetchScheme, Vendor};
    use mongodb::bson::DateTime;

    #[test]
    fn directory_format_parse_names() {
        use DirectoryList::{Interni, Personali, Rubrica};
        let cases = [
            ("yealink-interni.xml", DirectoryFormat::YealinkList(Interni)),
            ("yealink-rubrica.xml", DirectoryFormat::YealinkList(Rubrica)),
            (
                "yealink-personali.xml",
                DirectoryFormat::YealinkList(Personali),
            ),
            ("snom-tbook.xml", DirectoryFormat::SnomTbook),
            ("snom-menu.xml", DirectoryFormat::SnomMenu),
            ("snom-dir-interni.xml", DirectoryFormat::SnomDir(Interni)),
            ("snom-dir-rubrica.xml", DirectoryFormat::SnomDir(Rubrica)),
            (
                "snom-dir-personali.xml",
                DirectoryFormat::SnomDir(Personali),
            ),
            (
                "snom-search-interni.xml",
                DirectoryFormat::SnomSearch(Interni),
            ),
            (
                "snom-search-rubrica.xml",
                DirectoryFormat::SnomSearch(Rubrica),
            ),
            (
                "snom-search-personali.xml",
                DirectoryFormat::SnomSearch(Personali),
            ),
            ("phonebook.xml", DirectoryFormat::Grandstream),
            ("fanvil.xml", DirectoryFormat::Fanvil),
            ("directory.json", DirectoryFormat::Json),
        ];
        for (name, format) in cases {
            assert_eq!(DirectoryFormat::parse(name), Some(format), "{name}");
            assert_eq!(format.file_name().as_deref(), Some(name), "{name}");
        }
        for name in [
            "YEALINK-INTERNI.XML",
            "Yealink-interni.xml",
            "PHONEBOOK.XML",
            "Directory.json",
            "snom-tbook.XML",
            "..",
            "../phonebook.xml",
            "phonebook.xml/..",
            "yealink-tutte.xml",
            "yealink-.xml",
            "snom-dir-tutte.xml",
            "snom-search-.xml",
            "snom-dir-rubrica.xml?q=x",
            "poly.xml",
            "000000000000-directory.xml",
            "805ec0aa1601-directory.xml",
            "directory.xml",
            "gigaset.xml",
            "",
        ] {
            assert_eq!(DirectoryFormat::parse(name), None, "{name}");
        }
        // Il formato di Poly non ha un nome sotto `dir/`.
        assert_eq!(DirectoryFormat::Poly.file_name(), None);
    }

    #[test]
    fn directory_format_vendor_and_log_name() {
        use DirectoryList::Rubrica;
        let cases = [
            (
                DirectoryFormat::YealinkList(Rubrica),
                Some(Vendor::Yealink),
                "yealink",
            ),
            (DirectoryFormat::SnomTbook, Some(Vendor::Snom), "snom_tbook"),
            (
                DirectoryFormat::SnomMenu,
                Some(Vendor::Snom),
                "snom_minibrowser",
            ),
            (
                DirectoryFormat::SnomDir(Rubrica),
                Some(Vendor::Snom),
                "snom_minibrowser",
            ),
            (
                DirectoryFormat::SnomSearch(Rubrica),
                Some(Vendor::Snom),
                "snom_minibrowser",
            ),
            (
                DirectoryFormat::Grandstream,
                Some(Vendor::Grandstream),
                "grandstream",
            ),
            (DirectoryFormat::Fanvil, Some(Vendor::Fanvil), "fanvil"),
            (DirectoryFormat::Poly, Some(Vendor::Poly), "poly"),
            (DirectoryFormat::Json, None, "json"),
        ];
        for (format, vendor, log) in cases {
            assert_eq!(format.vendor(), vendor, "{format:?}");
            assert_eq!(format.log_name(), log, "{format:?}");
        }
    }

    #[test]
    fn json_list_serde() {
        for (list, text) in [
            (JsonList::Interni, "\"interni\""),
            (JsonList::Rubrica, "\"rubrica\""),
            (JsonList::Personali, "\"personali\""),
            (JsonList::Tutte, "\"tutte\""),
        ] {
            assert_eq!(serde_json::to_string(&list).unwrap(), text);
            assert_eq!(serde_json::from_str::<JsonList>(text).unwrap(), list);
            let bare = text.trim_matches('"');
            assert_eq!(JsonList::parse(bare), Some(list));
        }
        assert_eq!(JsonList::default(), JsonList::Tutte);
        assert_eq!(JsonList::parse("TUTTE"), None);
        assert_eq!(JsonList::parse("altro"), None);
        assert!(serde_json::from_str::<JsonList>("\"Tutte\"").is_err());
        for (list, text) in [
            (DirectoryList::Interni, "\"interni\""),
            (DirectoryList::Rubrica, "\"rubrica\""),
            (DirectoryList::Personali, "\"personali\""),
        ] {
            assert_eq!(serde_json::to_string(&list).unwrap(), text);
            assert_eq!(serde_json::from_str::<DirectoryList>(text).unwrap(), list);
        }
        for (kind, text) in [
            (NumberKind::Interno, "\"interno\""),
            (NumberKind::Ufficio, "\"ufficio\""),
            (NumberKind::Cellulare, "\"cellulare\""),
            (NumberKind::Casa, "\"casa\""),
            (NumberKind::Fax, "\"fax\""),
            (NumberKind::Altro, "\"altro\""),
        ] {
            assert_eq!(serde_json::to_string(&kind).unwrap(), text);
        }
        let query = DirectoryQuery::default();
        assert_eq!(
            (query.q, query.page, query.list),
            (None, 0, JsonList::Tutte)
        );
    }

    #[test]
    fn directory_settings_defaults_and_serde() {
        let defaults = DirectorySettings::default();
        assert!(!defaults.enabled);
        assert!(defaults.extensions && defaults.shared && defaults.personal);
        assert_eq!(defaults.max_entries, MAX_ENTRIES_DEFAULT);
        assert_eq!(defaults.refresh_min, REFRESH_MIN_DEFAULT);
        assert_eq!(defaults.outside_prefix, "");
        assert!(defaults.updated_at.is_none() && defaults.updated_by.is_none());

        // Documento vuoto o parziale: i predefiniti.
        let empty: DirectorySettings =
            mongodb::bson::from_document(mongodb::bson::doc! {}).unwrap();
        assert_eq!(empty, defaults);
        let partial: DirectorySettings =
            mongodb::bson::from_document(mongodb::bson::doc! { "enabled": true, "shared": false })
                .unwrap();
        assert!(partial.enabled && !partial.shared && partial.extensions);
        assert_eq!(partial.max_entries, 1000);

        let saved = DirectorySettings {
            enabled: true,
            personal: false,
            max_entries: 200,
            refresh_min: 15,
            outside_prefix: "0".into(),
            updated_at: Some(DateTime::from_millis(1_000)),
            updated_by: Some("u1".into()),
            ..DirectorySettings::default()
        };
        let document = mongodb::bson::to_document(&saved).unwrap();
        for field in [
            "enabled",
            "extensions",
            "shared",
            "personal",
            "max_entries",
            "refresh_min",
            "outside_prefix",
            "updated_at",
            "updated_by",
        ] {
            assert!(document.contains_key(field), "{field}");
        }
        let back: DirectorySettings = mongodb::bson::from_document(document).unwrap();
        assert_eq!(back, saved);

        assert_eq!(
            (MAX_ENTRIES_DEFAULT, MAX_ENTRIES_MIN, MAX_ENTRIES_MAX),
            (1000, 50, 5000)
        );
        assert_eq!((REFRESH_MIN_MIN, REFRESH_MIN_MAX), (15, 1440));
        assert_eq!((SEARCH_RESULTS, SNOM_PAGE, JSON_PAGE), (50, 20, 200));
        assert_eq!((MAX_QUERY, MAX_PAGE), (100, 999));
        assert_eq!((BUILD_PERMITS, PER_PHONE_PER_MIN), (8, 120));
        assert_eq!(PHONE_BUCKET_CAP, 10_000);
        assert_eq!(DIRECTORY_SETTINGS_ID, "directory");
    }

    #[test]
    fn format_caps_follow_task1() {
        use DirectoryList::Rubrica;
        assert_eq!(DirectoryFormat::YealinkList(Rubrica).cap(), Some(1000));
        assert_eq!(DirectoryFormat::SnomTbook.cap(), Some(1000));
        assert_eq!(DirectoryFormat::Grandstream.cap(), Some(1000));
        assert_eq!(DirectoryFormat::Fanvil.cap(), Some(500));
        assert_eq!(DirectoryFormat::Poly.cap(), Some(500));
        assert_eq!(DirectoryFormat::Json.cap(), None);
        assert_eq!(DirectoryFormat::SnomDir(Rubrica).cap(), None);
    }

    #[test]
    fn last_directory_round_trip() {
        let last = LastDirectory {
            at: DateTime::from_millis(1_700_000_000_000),
            ip: "192.0.2.10".into(),
            format: "yealink".into(),
            scheme: FetchScheme::Https,
            entries: 42,
            truncated: true,
            search: false,
            unchanged: true,
        };
        let document = mongodb::bson::to_document(&last).unwrap();
        assert_eq!(document.get_str("format").unwrap(), "yealink");
        assert_eq!(document.get_str("scheme").unwrap(), "https");
        let back: LastDirectory = mongodb::bson::from_document(document).unwrap();
        assert_eq!(back, last);

        let personal = LastPersonal {
            at: DateTime::from_millis(1_700_000_000_000),
            ip: "192.0.2.10".into(),
            user_id: "u1".into(),
            entries: 3,
        };
        let document = mongodb::bson::to_document(&personal).unwrap();
        let back: LastPersonal = mongodb::bson::from_document(document).unwrap();
        assert_eq!(back, personal);
    }

    #[test]
    fn directory_links_debug_masks_token() {
        let token = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
        let base = format!("https://pbx.example.it/_prov/{token}/dir/805ec0aa1601");
        let links = DirectoryLinks {
            lists: vec![
                (
                    DirectoryList::Interni,
                    format!("{base}/yealink-interni.xml"),
                ),
                (
                    DirectoryList::Rubrica,
                    format!("{base}/yealink-rubrica.xml"),
                ),
            ],
            single: Some(format!("{base}/snom-menu.xml")),
            json_url: format!("{base}/directory.json"),
            refresh_min: 60,
            https: true,
        };
        for text in [format!("{links:?}"), format!("{links:#?}")] {
            assert!(!text.contains(token), "{text}");
            assert!(
                text.contains("/_prov/***/dir/805ec0aa1601/yealink-rubrica.xml"),
                "{text}"
            );
            assert!(
                text.contains("directory.json") && text.contains("snom-menu.xml"),
                "{text}"
            );
            assert!(text.contains("60"), "{text}");
        }
    }
}
