//! Sezione Telefoni del tenant (Fase 3, pezzo 1): tre schede come la pagina
//! web (Telefoni, Sconosciuti, Impostazioni), il dettaglio del telefono con
//! l'anteprima mascherata della configurazione e la rotazione dell'URL del
//! provisioning (si conferma scrivendo lo slug del tenant).
//!
//! Pezzo 2: la scheda «Modelli dei tasti», la vista «Tasti» del telefono
//! (`ui/phone_keys.rs`), le linee in più («Portatile N» per una base DECT),
//! i moduli di espansione e le impostazioni proprie del telefono, il fuso,
//! il formato dell'ora e la suoneria del tenant. Il catalogo dei modelli
//! viene dal servizio (`PhoneModels`); la modifica di un telefono rilegge
//! il telefono dal server prima di aprire il modulo, e i campi che il
//! modulo non mostra restano come sono.
//!
//! Pezzo 3: le schede «File personalizzati» e «Firmware», la sorgente in
//! sola lettura e, nel dettaglio, il firmware e il file personalizzato del
//! telefono (`ui/phone_files.rs`).
//!
//! Pezzo 8: la scheda «Rubrica» (rubrica sui telefoni del tenant, come la
//! card della scheda Impostazioni del pannello: valori, avvisi, URL
//! d'esempio e modulo con `m`) e, nel dettaglio del telefono, l'ultimo
//! scaricamento della rubrica. Nessun dato dei contatti personali.
//!
//! Testi, etichette e validazioni sono quelli di `yggdrasil_ui::phones`. La
//! password SIP e il token non passano mai di qui: l'URL col token lo manda
//! il servizio solo a chi ha `Phones: Scrittura`.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde::Deserialize;
use serde_json::Value;

use yggdrasil_ui::backup::{NO, RESTORE_SLUG_LABEL, SLUG_MISMATCH, YES, restore_confirmed};
use yggdrasil_ui::phones::{
    COUNT_LABEL, DHCP_GUIDE_DESCRIPTION, DHCP_GUIDE_TITLE, DHCP_NO_GUIDE, DHCP_OPTION_LABEL,
    EFFECTIVE_LABEL, EFFECTIVE_LINES_LABEL, EXPANSION_LABEL, EXTENSION_LABEL, EXTRA_LINES_LABEL,
    FIRST_SEEN_LABEL, HOW_TO_CONNECT, INHERIT_FROM_TENANT, IP_LABEL, KEYS_COUNT_LABEL,
    KEYS_SOURCE_LABEL, KEYS_SOURCES, LABEL_LABEL, LAN_CARD_DESCRIPTION, LAN_CARD_TITLE,
    LANGUAGE_LABEL, LANGUAGES, LAST_FETCH_LABEL, LAST_REFUSED_LABEL, LAST_SEEN_LABEL,
    LINE_PORT_LABEL, LINE_SRTP_LABEL, MAC_LABEL, MODEL_LABEL, NETWORKS_LABEL, NEVER, NO_EXTENSION,
    NO_PHONES, NO_TEMPLATES, NO_UNKNOWN, NOT_CONFIGURED, NOT_MANAGED, OVERRIDES_LABEL, PAGE_TITLE,
    PHONE_DELETED, PHONE_LANGUAGE_LABEL, PHONE_SAVED, PHONE_TIMEZONE_LABEL, PREVIEW_LABEL,
    PREVIEW_WITHOUT_TEMPLATE, PREVIOUS_UNTIL_LABEL, READING, RESYNC_LABEL, RINGTONE_LABEL,
    RINGTONES, ROTATE_CONFIRM, ROTATE_IMMEDIATE, ROTATE_IMMEDIATE_WARNING, SCHEMES, SETTINGS_SAVED,
    SIP_HOST_LABEL, SRTP_LEVELS, TAB_FILES, TAB_FIRMWARE, TAB_KEYS, TAB_PHONES, TAB_SETTINGS,
    TAB_TEMPLATES, TAB_UNKNOWN, TEMPLATE_DELETED, TEMPLATE_PHONES_LABEL, TFTP_OFF_NOTE,
    TFTP_URL_LABEL, TFTP_URL_MASKED_NOTE, TIME_FORMAT_LABEL, TIME_FORMATS, TIMEZONE_LABEL,
    TO_VERIFY, TRANSPORT_LABEL, TRANSPORTS, UNKNOWN_DELETED, URL_LABEL, URL_ROTATED,
    USER_AGENT_LABEL, VENDORS, delete_phone_question, delete_template_question, dhcp_vendors_label,
    firmware_missing_text, format_mac, label_of, line_label, parse_mac, parse_networks,
    refused_reason_label, remove_unknown_question, settings_notes, time_format_label,
    validate_label, validate_resync, warning_label,
};
use yggdrasil_ui::phones::{
    DIRECTORY_CARD, DIRECTORY_CARD_DESCRIPTION, DIRECTORY_ENABLE, DIRECTORY_ENABLE_HINT,
    DIRECTORY_FANVIL_NOTE, DIRECTORY_FORMAT_NAMES, DIRECTORY_FORMATS, DIRECTORY_LAST,
    DIRECTORY_LIST_EXTENSIONS, DIRECTORY_LIST_PERSONAL, DIRECTORY_LIST_PERSONAL_HINT,
    DIRECTORY_LIST_SHARED, DIRECTORY_LISTS, DIRECTORY_MAX_ENTRIES, DIRECTORY_MAX_ENTRIES_HINT,
    DIRECTORY_NEVER, DIRECTORY_OUTSIDE_PREFIX, DIRECTORY_OUTSIDE_PREFIX_HINT, DIRECTORY_PHONE_CARD,
    DIRECTORY_PLAIN_HTTP_DETAIL, DIRECTORY_PLAIN_HTTP_WARNING, DIRECTORY_PROVISIONING_OFF,
    DIRECTORY_REFRESH, DIRECTORY_REFRESH_HINT, DIRECTORY_SAVED, DIRECTORY_SEARCH,
    DIRECTORY_SNOM_TBOOK_WARNING, DIRECTORY_TOKEN_MASKED, DIRECTORY_TRUNCATED, DIRECTORY_UNCHANGED,
    directory_vendor_label,
};
use yggdrasil_ui::server::phones::{mask_prov_url, mask_tftp_url};
use yggdrasil_ui::server::{
    AccessLevel, DhcpHintView, DirectoryForm, DirectorySettingsView, ExtraLineRow, ManageError,
    OverridesForm, PhoneForm, ProvisioningForm,
};

use crate::protocol::{Identity, Op};
use crate::ui::app::{Action, Effects, FormOverlay, Notice, Overlay, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style, wrapped};
use crate::ui::manage::form_overlay;
use crate::ui::phone_files::{
    FileLine, FileRowItem, FileView, FirmwareRowItem, PhoneFirmwareItem, choice_form, file_lines,
    files_lines, firmware_lines, reset_confirm,
};
use crate::ui::phone_keys::{KeyWarningItem, KeysView, ModelItem, TemplateRowItem, find_model};
use crate::ui::poll::Poll;
use crate::ui::shell::Ctx;

// --- Risposte del servizio ---------------------------------------------------

/// Riga dell'elenco: la forma di `PhonesList`. Le date sono RFC 3339.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PhoneItem {
    pub mac: String,
    pub vendor: String,
    pub model: String,
    #[serde(default)]
    pub extension: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub last_fetch_at: Option<String>,
    #[serde(default)]
    pub last_fetch_ip: Option<String>,
    #[serde(default)]
    pub last_fetch_scheme: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FetchItem {
    #[serde(default)]
    pub at: Option<String>,
    pub ip: String,
    pub file: String,
    pub user_agent: String,
    pub scheme: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RefusedItem {
    #[serde(default)]
    pub at: Option<String>,
    pub ip: String,
    /// Motivo (`plain_http`, `secure_config_over_http`).
    #[serde(default)]
    pub reason: Option<String>,
}

/// Linea effettiva: trasporto, porta e SRTP che il file scrive.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LineItem {
    pub line: u8,
    pub extension: String,
    pub transport: String,
    pub port: u16,
    pub srtp: String,
}

/// Avviso del dettaglio: un nome (pezzo 1) o un avviso dei tasti con la
/// posizione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailWarning {
    Name(String),
    Key(KeyWarningItem),
    /// `firmware_mancante` con la versione desiderata (pezzo 3).
    FirmwareMissing(String),
}

impl DetailWarning {
    fn text(&self) -> String {
        match self {
            Self::Name(name) => warning_label(name),
            Self::Key(warning) => warning.text(),
            Self::FirmwareMissing(version) => firmware_missing_text(version),
        }
    }
}

/// Avvisi del dettaglio: stringhe (pezzo 1) o oggetti con `type` (tasti);
/// una forma sconosciuta si salta.
fn detail_warnings<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<DetailWarning>, D::Error> {
    let values = Vec::<Value>::deserialize(d)?;
    Ok(values
        .into_iter()
        .filter_map(|value| match value {
            Value::String(name) => Some(DetailWarning::Name(name)),
            Value::Object(object)
                if object.get("type").and_then(Value::as_str) == Some("firmware_mancante") =>
            {
                object
                    .get("version")
                    .and_then(Value::as_str)
                    .map(|version| DetailWarning::FirmwareMissing(version.to_string()))
            }
            other => serde_json::from_value(other).ok().map(DetailWarning::Key),
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExtraLineItem {
    pub line: u8,
    pub extension: String,
}

/// Impostazioni proprie del telefono: assente vuol dire «Come il tenant».
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct OverridesItem {
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub time_format: Option<String>,
    #[serde(default)]
    pub ringtone: Option<String>,
}

/// Impostazioni che il file scrive.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EffectiveSettingsItem {
    pub language: String,
    pub timezone: String,
    #[serde(default)]
    pub time_format: Option<String>,
    pub ringtone: String,
}

/// Risposta di `PhoneGet`: mai la password SIP né il token.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DetailItem {
    pub phone: PhoneItem,
    pub transport: String,
    /// Linee con un interno, con trasporto, porta e SRTP effettivi.
    #[serde(default)]
    pub lines: Vec<LineItem>,
    #[serde(default)]
    pub last_fetch: Option<FetchItem>,
    #[serde(default)]
    pub last_refused: Option<RefusedItem>,
    #[serde(default, deserialize_with = "detail_warnings")]
    pub warnings: Vec<DetailWarning>,
    /// Anteprima mascherata (password `********`, token `<token>`).
    #[serde(default)]
    pub preview: String,
    #[serde(default)]
    pub extra_lines: Vec<ExtraLineItem>,
    #[serde(default)]
    pub expansion_modules: u8,
    #[serde(default)]
    pub overrides: OverridesItem,
    #[serde(default)]
    pub effective: Option<EffectiveSettingsItem>,
    /// `template`, `custom` o `none`.
    #[serde(default)]
    pub keys_source: Option<String>,
    /// File personalizzato del modello: `none`, `extra` o `replace`.
    #[serde(default)]
    pub file_template: Option<String>,
    /// L'anteprima è il file generato senza il file personalizzato attivo
    /// (solo `Phones: Lettura`, Ruling 14).
    #[serde(default)]
    pub preview_without_template: bool,
    /// Firmware desiderato, attuale e stato.
    #[serde(default)]
    pub firmware: Option<PhoneFirmwareItem>,
    /// Ultimo scaricamento della rubrica (pezzo 8): mai i contatti
    /// personali.
    #[serde(default)]
    pub last_directory: Option<DirectoryFetchItem>,
    /// Formati della rubrica serviti al telefono; `None` con la rubrica
    /// spenta.
    #[serde(default)]
    pub directory: Option<PhoneDirectoryItem>,
}

/// Ultimo scaricamento della rubrica del telefono.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DirectoryFetchItem {
    #[serde(default)]
    pub at: Option<String>,
    pub ip: String,
    pub format: String,
    pub scheme: String,
    pub entries: u32,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub search: bool,
    #[serde(default)]
    pub unchanged: bool,
}

/// URL della rubrica serviti al telefono, con il token `<token>`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PhoneDirectoryItem {
    #[serde(default)]
    pub formats: Vec<DirectoryUrlItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DirectoryUrlItem {
    pub name: String,
    pub url: String,
}

/// Risposta di `ProvisioningGet`. `Debug` è scritto a mano: mai il token
/// nei log.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct SettingsItem {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub url_masked: bool,
    pub enabled: bool,
    #[serde(default)]
    pub previous_until: Option<String>,
    #[serde(default)]
    pub sip_host: Option<String>,
    pub resync_min: u32,
    pub language: String,
    #[serde(default)]
    pub networks: Vec<String>,
    /// Fuso dei telefoni; `None`: quello del tenant.
    #[serde(default)]
    pub timezone: Option<String>,
    /// `h24`, `h12`; `None`: non gestito.
    #[serde(default)]
    pub time_format: Option<String>,
    #[serde(default)]
    pub ringtone: Option<String>,
    /// `tftp://host:porta/<token>/` (token mascherato senza `Scrittura`);
    /// `None` con il TFTP o il provisioning spenti.
    #[serde(default)]
    pub tftp_url: Option<String>,
    /// Guida DHCP; vuota con il provisioning spento.
    #[serde(default)]
    pub dhcp: Vec<DhcpHintView>,
}

impl std::fmt::Debug for SettingsItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsItem")
            .field("url", &self.url.as_deref().map(mask_prov_url))
            .field("url_masked", &self.url_masked)
            .field("enabled", &self.enabled)
            .field("previous_until", &self.previous_until)
            .field("sip_host", &self.sip_host)
            .field("resync_min", &self.resync_min)
            .field("language", &self.language)
            .field("networks", &self.networks)
            .field("timezone", &self.timezone)
            .field("time_format", &self.time_format)
            .field("ringtone", &self.ringtone)
            .field("tftp_url", &self.tftp_url.as_deref().map(mask_tftp_url))
            .field("dhcp", &self.dhcp)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UnknownItem {
    pub mac: String,
    #[serde(default)]
    pub vendor_hint: Option<String>,
    #[serde(default)]
    pub model_hint: Option<String>,
    pub ip: String,
    pub user_agent: String,
    #[serde(default)]
    pub first_seen: Option<String>,
    #[serde(default)]
    pub last_seen: Option<String>,
    pub count: u32,
}

/// `2026-12-04T10:15:00Z` → `2026-12-04 10:15` (UTC, come il servizio).
pub fn when(date: Option<&str>) -> String {
    date.and_then(|text| {
        let (day, time) = text.split_once('T')?;
        Some(format!("{day} {}", time.get(..5)?))
    })
    .unwrap_or_else(|| NEVER.to_string())
}

// --- Schede ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhonesTab {
    Phones,
    Unknown,
    Settings,
    Templates,
    Files,
    Firmware,
    /// Rubrica sui telefoni (pezzo 8).
    Directory,
}

impl PhonesTab {
    const ALL: [Self; 7] = [
        Self::Phones,
        Self::Unknown,
        Self::Settings,
        Self::Templates,
        Self::Files,
        Self::Firmware,
        Self::Directory,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Phones => TAB_PHONES,
            Self::Unknown => TAB_UNKNOWN,
            Self::Settings => TAB_SETTINGS,
            Self::Templates => TAB_TEMPLATES,
            Self::Files => TAB_FILES,
            Self::Firmware => TAB_FIRMWARE,
            Self::Directory => DIRECTORY_PHONE_CARD,
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// A che cosa serve una chiamata della sezione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhonesCall {
    List,
    Detail,
    Unknown,
    Settings,
    /// Catalogo dei modelli (una volta).
    Models,
    /// Scheda «Modelli dei tasti».
    Templates,
    /// Tasti della vista «Tasti» aperta (telefono o modello dei tasti).
    Keys,
    /// Telefono riletto per il modulo di modifica.
    Edit,
    /// Tasti riletti per togliere quello in questa posizione.
    RemoveKey {
        module: u8,
        index: u16,
    },
    /// Tasti salvati da «Personalizza partendo dal modello» (modo `copy`).
    CopyTemplate,
    /// Scheda «File personalizzati».
    Files,
    /// Sorgente del file personalizzato aperto.
    FileSource,
    /// Anteprima del file personalizzato aperto.
    FilePreview,
    /// Scheda «Firmware».
    Firmware,
    /// Rubrica sui telefoni della scheda Impostazioni (pezzo 8).
    Directory,
}

/// Modulo del telefono: nuovo, o modifica del MAC dato.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhoneSave {
    Create,
    Update(String),
}

#[derive(Debug, Clone)]
pub struct PhonesView {
    tab: PhonesTab,
    phones: Option<Vec<PhoneItem>>,
    unknown: Option<Vec<UnknownItem>>,
    settings: Option<SettingsItem>,
    /// Rubrica sui telefoni (pezzo 8).
    directory: Option<DirectorySettingsView>,
    directory_error: Option<String>,
    /// Catalogo dei modelli, dal servizio.
    models: Option<Vec<ModelItem>>,
    templates: Option<Vec<TemplateRowItem>>,
    /// Dettaglio aperto (MAC, poi la risposta).
    detail_mac: Option<String>,
    detail: Option<DetailItem>,
    /// Vista «Tasti» aperta, sopra il dettaglio o la scheda dei modelli.
    keys: Option<KeysView>,
    files: Option<Vec<FileRowItem>>,
    firmware: Option<Vec<FirmwareRowItem>>,
    /// Sorgente aperta di un file personalizzato.
    file: Option<FileView>,
    /// `Phones: Scrittura`: sorgente, ripristino e scelta del firmware.
    can_write: bool,
    error: Option<String>,
    settings_error: Option<String>,
    poll: Poll,
    selected: usize,
}

impl Default for PhonesView {
    fn default() -> Self {
        Self::new()
    }
}

impl PhonesView {
    pub fn new() -> Self {
        Self {
            tab: PhonesTab::Phones,
            phones: None,
            unknown: None,
            settings: None,
            directory: None,
            directory_error: None,
            models: None,
            templates: None,
            detail_mac: None,
            detail: None,
            keys: None,
            files: None,
            firmware: None,
            file: None,
            can_write: false,
            error: None,
            settings_error: None,
            poll: Poll::once(),
            selected: 0,
        }
    }

    fn call(call: PhonesCall, op: Op) -> Action {
        Action::Call {
            purpose: Purpose::Phones(call),
            op,
        }
    }

    pub fn tick(&mut self, ctx: &Ctx) -> Vec<Action> {
        self.can_write = can_write(ctx);
        if !self.poll.due(std::time::Instant::now()) {
            return Vec::new();
        }
        let mut actions = match self.tab {
            // Lo stato del provisioning serve anche all'avviso «non
            // configurato» dell'elenco.
            PhonesTab::Phones => vec![
                Self::call(PhonesCall::List, Op::PhonesList),
                Self::call(PhonesCall::Settings, Op::ProvisioningGet),
            ],
            PhonesTab::Unknown => {
                vec![Self::call(PhonesCall::Unknown, Op::ProvisioningUnknownList)]
            }
            PhonesTab::Settings => {
                vec![Self::call(PhonesCall::Settings, Op::ProvisioningGet)]
            }
            PhonesTab::Directory => {
                vec![Self::call(PhonesCall::Directory, Op::DirectorySettingsGet)]
            }
            PhonesTab::Templates => {
                vec![Self::call(PhonesCall::Templates, Op::PhoneTemplatesList)]
            }
            // I modelli in uso vengono dall'elenco dei telefoni.
            PhonesTab::Files => vec![
                Self::call(PhonesCall::Files, Op::PhoneFilesList),
                Self::call(PhonesCall::List, Op::PhonesList),
            ],
            PhonesTab::Firmware => vec![Self::call(PhonesCall::Firmware, Op::FirmwareList)],
        };
        if self.models.is_none() {
            actions.push(Self::call(PhonesCall::Models, Op::PhoneModels));
        }
        if let Some(mac) = &self.detail_mac {
            actions.push(Self::call(
                PhonesCall::Detail,
                Op::PhoneGet { mac: mac.clone() },
            ));
        }
        if let Some(fetch) = self.keys.as_ref().and_then(KeysView::fetch) {
            actions.push(fetch);
        }
        if let Some(file) = &self.file {
            actions.push(file.fetch());
        }
        actions
    }

    pub fn refresh(&mut self) {
        self.poll.force();
    }

    /// Il dettaglio e la vista dei tasti hanno il loro `Esc`.
    pub fn handles_esc(&self) -> bool {
        self.detail_mac.is_some() || self.keys.is_some() || self.file.is_some()
    }

    fn open_tab(&mut self, tab: PhonesTab) {
        if tab != self.tab {
            self.tab = tab;
            self.selected = 0;
            self.error = None;
            self.poll = Poll::once();
        }
    }

    /// Modelli fissi del catalogo: le righe della scheda «Modelli dei tasti».
    fn desk_models(&self) -> Vec<&ModelItem> {
        self.models
            .iter()
            .flatten()
            .filter(|model| !model.dect())
            .collect()
    }

    fn len(&self) -> usize {
        match self.tab {
            PhonesTab::Phones => self.phones.as_ref().map_or(0, Vec::len),
            PhonesTab::Unknown => self.unknown.as_ref().map_or(0, Vec::len),
            PhonesTab::Settings | PhonesTab::Directory => 0,
            PhonesTab::Templates => self.desk_models().len(),
            PhonesTab::Files => self.file_rows().len(),
            PhonesTab::Firmware => self.firmware.as_ref().map_or(0, Vec::len),
        }
    }

    /// Righe della scheda «File personalizzati».
    fn file_rows(&self) -> Vec<FileLine> {
        file_lines(
            self.files.as_deref().unwrap_or_default(),
            self.phones.as_deref().unwrap_or_default(),
        )
    }

    fn selected_file(&self) -> Option<FileLine> {
        self.file_rows().into_iter().nth(self.selected)
    }

    fn selected_firmware(&self) -> Option<&FirmwareRowItem> {
        self.firmware.as_ref()?.get(self.selected)
    }

    fn model_of(&self, vendor: &str, model: &str) -> Option<&ModelItem> {
        find_model(self.models.as_deref().unwrap_or_default(), vendor, model)
    }

    pub fn on_reply(&mut self, call: PhonesCall, result: Result<Value, ManageError>) -> Effects {
        match call {
            PhonesCall::Directory => {
                if self.tab == PhonesTab::Directory {
                    self.poll.done();
                }
                match result.and_then(decode::<DirectorySettingsView>) {
                    Ok(directory) => {
                        self.directory = Some(directory);
                        self.directory_error = None;
                    }
                    Err(error) => self.directory_error = Some(error.message),
                }
            }
            PhonesCall::Settings => {
                match result.and_then(decode::<SettingsItem>) {
                    Ok(settings) => {
                        self.settings = Some(settings);
                        self.settings_error = None;
                    }
                    Err(error) => self.settings_error = Some(error.message),
                }
                if self.tab == PhonesTab::Settings {
                    self.poll.done();
                }
            }
            PhonesCall::Models => match result.and_then(decode::<Vec<ModelItem>>) {
                Ok(models) => self.models = Some(models),
                Err(error) => self.error = Some(error.message),
            },
            PhonesCall::Templates => {
                if self.tab == PhonesTab::Templates {
                    self.poll.done();
                }
                match result.and_then(decode::<Vec<TemplateRowItem>>) {
                    Ok(rows) => {
                        self.templates = Some(rows);
                        if self.tab == PhonesTab::Templates {
                            self.error = None;
                            self.selected = self.selected.min(self.len().saturating_sub(1));
                        }
                    }
                    Err(error) => self.error = Some(error.message),
                }
            }
            PhonesCall::Keys => {
                if let Some(keys) = &mut self.keys {
                    keys.on_reply(result);
                }
            }
            PhonesCall::Files | PhonesCall::Firmware => {
                let tab = if call == PhonesCall::Files {
                    PhonesTab::Files
                } else {
                    PhonesTab::Firmware
                };
                if self.tab == tab {
                    self.poll.done();
                }
                let outcome = if call == PhonesCall::Files {
                    result
                        .and_then(decode::<Vec<FileRowItem>>)
                        .map(|rows| self.files = Some(rows))
                } else {
                    result
                        .and_then(decode::<Vec<FirmwareRowItem>>)
                        .map(|rows| self.firmware = Some(rows))
                };
                if self.tab == tab {
                    match outcome {
                        Ok(()) => {
                            self.error = None;
                            self.selected = self.selected.min(self.len().saturating_sub(1));
                        }
                        Err(error) => self.error = Some(error.message),
                    }
                }
            }
            PhonesCall::FileSource => {
                if let Some(file) = &mut self.file {
                    file.on_source(result);
                }
            }
            PhonesCall::FilePreview => {
                if let Some(file) = &mut self.file {
                    file.on_preview(result);
                }
            }
            PhonesCall::CopyTemplate => {
                return self
                    .keys
                    .as_mut()
                    .map_or_else(Effects::default, |keys| keys.on_copied(result));
            }
            PhonesCall::RemoveKey { .. } => {
                return self
                    .keys
                    .as_ref()
                    .map_or_else(Effects::default, |keys| keys.on_fresh(call, result));
            }
            PhonesCall::Edit => {
                return match result.and_then(decode::<DetailItem>) {
                    Ok(detail) => Effects::overlay(Overlay::Form(phone_form(
                        PhoneSave::Update(detail.phone.mac.clone()),
                        Some(&detail),
                        None,
                        self.models.as_deref().unwrap_or_default(),
                    ))),
                    Err(error) => Effects::notice(Notice::error(error.message)),
                };
            }
            PhonesCall::Detail => match result.and_then(decode::<DetailItem>) {
                Ok(detail) => {
                    if self.detail_mac.as_deref() == Some(detail.phone.mac.as_str()) {
                        self.detail = Some(detail);
                    }
                    self.error = None;
                }
                Err(error) => {
                    // Il telefono non c'è più: si torna all'elenco.
                    self.detail_mac = None;
                    self.detail = None;
                    self.keys = None;
                    self.error = Some(error.message);
                }
            },
            PhonesCall::List | PhonesCall::Unknown => {
                let current = (call == PhonesCall::List) == (self.tab == PhonesTab::Phones);
                if current {
                    self.poll.done();
                }
                let outcome = if call == PhonesCall::List {
                    result
                        .and_then(decode::<Vec<PhoneItem>>)
                        .map(|rows| self.phones = Some(rows))
                } else {
                    result
                        .and_then(decode::<Vec<UnknownItem>>)
                        .map(|rows| self.unknown = Some(rows))
                };
                if !current {
                    return Effects::default();
                }
                match outcome {
                    Ok(()) => {
                        self.error = None;
                        self.selected = self.selected.min(self.len().saturating_sub(1));
                    }
                    Err(error) => self.error = Some(error.message),
                }
            }
        }
        Effects::default()
    }

    fn selected_phone(&self) -> Option<&PhoneItem> {
        self.phones.as_ref()?.get(self.selected)
    }

    fn selected_unknown(&self) -> Option<&UnknownItem> {
        self.unknown.as_ref()?.get(self.selected)
    }

    fn selected_model(&self) -> Option<&ModelItem> {
        self.desk_models().get(self.selected).copied()
    }

    /// Il modello scelto ha un modello dei tasti salvato.
    fn selected_template(&self) -> Option<&ModelItem> {
        let model = self.selected_model()?;
        self.templates
            .iter()
            .flatten()
            .any(|row| row.vendor == model.vendor && row.model == model.model)
            .then_some(model)
    }

    /// Il telefono su cui agiscono modifica ed eliminazione: quello del
    /// dettaglio o, nell'elenco, quello scelto.
    fn target_phone(&self) -> Option<&PhoneItem> {
        match &self.detail {
            Some(detail) if self.detail_mac.is_some() => Some(&detail.phone),
            _ if self.detail_mac.is_some() => None,
            _ if self.tab == PhonesTab::Phones => self.selected_phone(),
            _ => None,
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, ctx: &Ctx) -> Effects {
        self.can_write = can_write(ctx);
        if let Some(file) = &mut self.file {
            return match key.code {
                KeyCode::Esc | KeyCode::Left => {
                    self.file = None;
                    Effects::default()
                }
                KeyCode::Char('u') => {
                    self.poll.force();
                    Effects::default()
                }
                _ => file.handle_key(key),
            };
        }
        if let Some(keys) = &mut self.keys {
            return match key.code {
                KeyCode::Esc => {
                    self.keys = None;
                    Effects::default()
                }
                KeyCode::Char('u') => {
                    self.poll.force();
                    Effects::default()
                }
                _ => keys.handle_key(key),
            };
        }
        if self.detail_mac.is_some() {
            return self.detail_key(key);
        }
        let len = self.len();
        match key.code {
            KeyCode::Left => {
                let index = self.tab.index().saturating_sub(1);
                self.open_tab(PhonesTab::ALL[index]);
                return Effects::default();
            }
            KeyCode::Right => {
                let index = (self.tab.index() + 1).min(PhonesTab::ALL.len() - 1);
                self.open_tab(PhonesTab::ALL[index]);
                return Effects::default();
            }
            KeyCode::Char(digit @ '1'..='7') => {
                self.open_tab(PhonesTab::ALL[usize::from(digit as u8 - b'1')]);
                return Effects::default();
            }
            KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
                return Effects::default();
            }
            KeyCode::Down => {
                if self.selected + 1 < len {
                    self.selected += 1;
                }
                return Effects::default();
            }
            KeyCode::Char('u') => {
                self.poll.force();
                return Effects::default();
            }
            _ => {}
        }
        match (self.tab, key.code) {
            (PhonesTab::Phones, KeyCode::Enter) => {
                if let Some(phone) = self.selected_phone() {
                    let mac = phone.mac.clone();
                    self.detail_mac = Some(mac.clone());
                    self.detail = None;
                    return Effects::actions(vec![Self::call(
                        PhonesCall::Detail,
                        Op::PhoneGet { mac },
                    )]);
                }
                Effects::default()
            }
            (PhonesTab::Phones, KeyCode::Char('n')) => match &self.models {
                Some(models) => Effects::overlay(Overlay::Form(phone_form(
                    PhoneSave::Create,
                    None,
                    None,
                    models,
                ))),
                None => Effects::default(),
            },
            (PhonesTab::Phones, KeyCode::Char('e')) => self.edit_effects(),
            (PhonesTab::Phones, KeyCode::Char('x')) => self.delete_effects(),
            (PhonesTab::Unknown, KeyCode::Char('a')) => {
                match (self.selected_unknown(), &self.models) {
                    (Some(row), Some(models)) => Effects::overlay(Overlay::Form(phone_form(
                        PhoneSave::Create,
                        None,
                        Some(row),
                        models,
                    ))),
                    _ => Effects::default(),
                }
            }
            (PhonesTab::Unknown, KeyCode::Char('x')) => self
                .selected_unknown()
                .map_or_else(Effects::default, |row| {
                    Effects::overlay(Overlay::Confirm(unknown_confirm(row)))
                }),
            (PhonesTab::Settings, KeyCode::Char('m')) => self
                .settings
                .as_ref()
                .map_or_else(Effects::default, |settings| {
                    Effects::overlay(Overlay::Form(settings_form(settings)))
                }),
            (PhonesTab::Directory, KeyCode::Char('m')) => self
                .directory
                .as_ref()
                .map_or_else(Effects::default, |directory| {
                    Effects::overlay(Overlay::Form(directory_form(directory)))
                }),
            (PhonesTab::Settings, KeyCode::Char('r')) => match ctx.identity {
                Identity::Tenant { .. } if self.settings.is_some() => {
                    Effects::overlay(Overlay::Form(rotate_form(tenant_slug(ctx))))
                }
                _ => Effects::default(),
            },
            (PhonesTab::Templates, KeyCode::Enter) => {
                let Some(model) = self.selected_model().cloned() else {
                    return Effects::default();
                };
                let view = KeysView::for_template(model);
                let fetch = view.fetch();
                self.keys = Some(view);
                Effects::actions(fetch.into_iter().collect())
            }
            (PhonesTab::Templates, KeyCode::Char('x')) => self
                .selected_template()
                .map_or_else(Effects::default, |model| {
                    Effects::overlay(Overlay::Confirm(template_confirm(model)))
                }),
            // Sorgente, ripristino e scelta del firmware solo con
            // `Scrittura`: con `Lettura` non parte nessuna chiamata.
            (PhonesTab::Files, KeyCode::Enter) if self.can_write => {
                let Some(row) = self.selected_file().filter(|row| row.mode.is_some()) else {
                    return Effects::default();
                };
                let macs = self
                    .phones
                    .iter()
                    .flatten()
                    .filter(|p| p.vendor == row.vendor && p.model == row.model)
                    .map(|p| p.mac.clone())
                    .collect();
                let view = FileView::new(row.vendor, row.model, macs);
                let fetch = view.fetch();
                self.file = Some(view);
                Effects::actions(vec![fetch])
            }
            (PhonesTab::Files, KeyCode::Char('x')) if self.can_write => self
                .selected_file()
                .filter(|row| row.mode.is_some())
                .map_or_else(Effects::default, |row| {
                    Effects::overlay(Overlay::Confirm(reset_confirm(&row)))
                }),
            (PhonesTab::Firmware, KeyCode::Char('m')) if self.can_write => self
                .selected_firmware()
                .map_or_else(Effects::default, |row| {
                    Effects::overlay(Overlay::Form(choice_form(row)))
                }),
            _ => Effects::default(),
        }
    }

    fn detail_key(&mut self, key: KeyEvent) -> Effects {
        match key.code {
            KeyCode::Esc | KeyCode::Left => {
                self.detail_mac = None;
                self.detail = None;
                Effects::default()
            }
            KeyCode::Char('u') => {
                self.poll.force();
                Effects::default()
            }
            KeyCode::Char('e') => self.edit_effects(),
            KeyCode::Char('x') => self.delete_effects(),
            KeyCode::Char('t') => {
                let Some(detail) = &self.detail else {
                    return Effects::default();
                };
                let model = self
                    .model_of(&detail.phone.vendor, &detail.phone.model)
                    .cloned();
                let view =
                    KeysView::for_phone(detail.phone.mac.clone(), model, detail.expansion_modules);
                let fetch = view.fetch();
                self.keys = Some(view);
                Effects::actions(fetch.into_iter().collect())
            }
            _ => Effects::default(),
        }
    }

    /// La modifica rilegge il telefono: il modulo parte dai valori del
    /// server, con linee in più e impostazioni proprie.
    fn edit_effects(&self) -> Effects {
        self.target_phone().map_or_else(Effects::default, |phone| {
            Effects::actions(vec![Self::call(
                PhonesCall::Edit,
                Op::PhoneGet {
                    mac: phone.mac.clone(),
                },
            )])
        })
    }

    fn delete_effects(&self) -> Effects {
        self.target_phone().map_or_else(Effects::default, |phone| {
            Effects::overlay(Overlay::Confirm(delete_confirm(phone)))
        })
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        if let Some(file) = &self.file {
            return file.hints();
        }
        if let Some(keys) = &self.keys {
            return keys.hints();
        }
        if self.detail_mac.is_some() {
            return vec![
                ("e", "modifica"),
                ("t", TAB_KEYS),
                ("x", "elimina"),
                ("u", "aggiorna"),
                ("Esc", "elenco"),
            ];
        }
        let mut keys = vec![("←→", "scheda"), ("↑↓", "scegli")];
        match self.tab {
            PhonesTab::Phones => {
                keys.push(("Invio", "dettaglio"));
                keys.push(("n", "aggiungi"));
                if self.selected_phone().is_some() {
                    keys.push(("e", "modifica"));
                    keys.push(("x", "elimina"));
                }
            }
            PhonesTab::Unknown => {
                if self.selected_unknown().is_some() {
                    keys.push(("a", "aggiungi"));
                    keys.push(("x", "togli"));
                }
            }
            PhonesTab::Settings => {
                keys.push(("m", "modifica"));
                keys.push(("r", "nuovo URL"));
            }
            PhonesTab::Directory => {
                if self.directory.is_some() {
                    keys.push(("m", "modifica"));
                }
            }
            PhonesTab::Templates => {
                if self.selected_model().is_some() {
                    keys.push(("Invio", TAB_KEYS));
                }
                if self.selected_template().is_some() {
                    keys.push(("x", "elimina"));
                }
            }
            PhonesTab::Files => {
                if self.can_write && self.selected_file().is_some_and(|row| row.mode.is_some()) {
                    keys.push(("Invio", "sorgente"));
                    keys.push(("x", "ripristina"));
                }
            }
            PhonesTab::Firmware => {
                if self.can_write && self.selected_firmware().is_some() {
                    keys.push(("m", "scelta"));
                }
            }
        }
        keys.push(("u", "aggiorna"));
        keys
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = vec![tab_bar(self.tab), Line::raw("")];
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        let mut selected_line = 0usize;
        if let Some(file) = &self.file {
            // Le schede restano in alto: scorre solo la sorgente.
            let mut body: Vec<Line> = Vec::new();
            file.lines(&mut body);
            let height = usize::from(area.height).saturating_sub(lines.len()).max(1);
            let skip = file.skip(body.len(), height);
            lines.extend(body.into_iter().skip(skip));
            frame.render_widget(wrapped(lines), area);
            return;
        }
        let loaded = if let Some(keys) = &self.keys {
            keys.lines(&mut lines, &mut selected_line);
            true
        } else if self.detail_mac.is_some() {
            self.detail
                .as_ref()
                .map(|detail| {
                    let model = self.model_of(&detail.phone.vendor, &detail.phone.model);
                    detail_lines(detail, model, &mut lines);
                })
                .is_some()
        } else {
            match self.tab {
                PhonesTab::Phones => self
                    .phones
                    .as_ref()
                    .map(|rows| {
                        if self.settings.as_ref().is_some_and(|s| !s.enabled) {
                            lines.push(Line::styled(NOT_CONFIGURED, warning_style()));
                            lines.push(Line::raw(""));
                        }
                        phones_lines(rows, self.selected, &mut lines, &mut selected_line);
                    })
                    .is_some(),
                PhonesTab::Unknown => self
                    .unknown
                    .as_ref()
                    .map(|rows| unknown_lines(rows, self.selected, &mut lines, &mut selected_line))
                    .is_some(),
                PhonesTab::Settings => {
                    if let Some(error) = &self.settings_error {
                        lines.push(Line::styled(error.clone(), error_style()));
                    }
                    self.settings
                        .as_ref()
                        .map(|settings| settings_lines(settings, &mut lines))
                        .is_some()
                }
                PhonesTab::Directory => {
                    if let Some(error) = &self.directory_error {
                        lines.push(Line::styled(error.clone(), error_style()));
                    }
                    self.directory
                        .as_ref()
                        .map(|directory| directory_lines(directory, &mut lines))
                        .is_some()
                }
                PhonesTab::Files => self
                    .files
                    .as_ref()
                    .map(|_| {
                        files_lines(
                            &self.file_rows(),
                            self.selected,
                            &mut lines,
                            &mut selected_line,
                        );
                    })
                    .is_some(),
                PhonesTab::Firmware => self
                    .firmware
                    .as_ref()
                    .map(|rows| {
                        firmware_lines(rows, self.selected, &mut lines, &mut selected_line);
                    })
                    .is_some(),
                PhonesTab::Templates => match (&self.models, &self.templates) {
                    (Some(_), Some(rows)) => {
                        templates_lines(
                            &self.desk_models(),
                            rows,
                            self.selected,
                            &mut lines,
                            &mut selected_line,
                        );
                        true
                    }
                    _ => false,
                },
            }
        };
        let failed =
            self.error.is_some() || self.settings_error.is_some() || self.directory_error.is_some();
        if !loaded && !failed {
            lines.push(Line::styled(READING, muted_style()));
        }
        // Scorre perché la riga scelta resti visibile.
        let height = usize::from(area.height).max(1);
        let skip = (selected_line + 2).saturating_sub(height);
        let lines: Vec<Line> = lines.into_iter().skip(skip).collect();
        frame.render_widget(wrapped(lines), area);
    }
}

/// `Phones: Scrittura` nella sessione del tenant.
fn can_write(ctx: &Ctx) -> bool {
    match ctx.identity {
        Identity::Tenant { permissions, .. } => permissions.phones >= AccessLevel::Scrittura,
        Identity::Platform { .. } => false,
    }
}

fn tenant_slug(ctx: &Ctx) -> String {
    match ctx.identity {
        Identity::Tenant { tenant, .. } => tenant.clone(),
        Identity::Platform { .. } => String::new(),
    }
}

fn warning_style() -> Style {
    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

fn row_style(selected: bool) -> Style {
    if selected {
        Style::new().add_modifier(Modifier::REVERSED)
    } else {
        Style::new()
    }
}

fn pointer(selected: bool) -> &'static str {
    if selected { "›" } else { " " }
}

fn tab_bar(current: PhonesTab) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = vec![Span::styled(format!("{PAGE_TITLE}  "), bold())];
    for tab in PhonesTab::ALL {
        let style = if tab == current {
            Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            muted_style()
        };
        spans.push(Span::styled(format!(" {} ", tab.label()), style));
        spans.push(Span::raw(" "));
    }
    Line::from(spans)
}

/// «Yealink T54W».
pub(crate) fn model_name(vendor: &str, model: &str) -> String {
    format!("{} {model}", label_of(&VENDORS, vendor))
}

fn phones_lines(
    rows: &[PhoneItem],
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    if rows.is_empty() {
        lines.push(Line::styled(NO_PHONES, muted_style()));
    }
    for (index, row) in rows.iter().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        let extension = row.extension.as_deref().unwrap_or(NO_EXTENSION);
        let label = row
            .label
            .as_deref()
            .map_or(String::new(), |label| format!("  {label}"));
        lines.push(Line::styled(
            format!(
                "{} {}  {}  {extension}{label}",
                pointer(is_selected),
                format_mac(&row.mac),
                model_name(&row.vendor, &row.model),
            ),
            row_style(is_selected),
        ));
        lines.push(Line::styled(
            format!(
                "    {LAST_FETCH_LABEL}: {}",
                when(row.last_fetch_at.as_deref())
            ),
            muted_style(),
        ));
    }
}

fn unknown_lines(
    rows: &[UnknownItem],
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    if rows.is_empty() {
        lines.push(Line::styled(NO_UNKNOWN, muted_style()));
    }
    for (index, row) in rows.iter().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        let hint = match (&row.vendor_hint, &row.model_hint) {
            (Some(vendor), Some(model)) => format!("  {}", model_name(vendor, model)),
            (Some(vendor), None) => format!("  {}", label_of(&VENDORS, vendor)),
            _ => String::new(),
        };
        lines.push(Line::styled(
            format!(
                "{} {}{hint}  {IP_LABEL} {}",
                pointer(is_selected),
                format_mac(&row.mac),
                row.ip
            ),
            row_style(is_selected),
        ));
        lines.push(Line::styled(
            format!("    {USER_AGENT_LABEL}: {}", row.user_agent),
            muted_style(),
        ));
        lines.push(Line::styled(
            format!(
                "    {FIRST_SEEN_LABEL}: {} · {LAST_SEEN_LABEL}: {} · {COUNT_LABEL}: {}",
                when(row.first_seen.as_deref()),
                when(row.last_seen.as_deref()),
                row.count
            ),
            muted_style(),
        ));
    }
}

fn settings_lines(settings: &SettingsItem, lines: &mut Vec<Line<'static>>) {
    if !settings.enabled {
        lines.push(Line::styled(NOT_CONFIGURED, warning_style()));
        lines.push(Line::raw(""));
    }
    let none = || "—".to_string();
    lines.push(Line::raw(format!(
        "{URL_LABEL}: {}",
        settings.url.clone().unwrap_or_else(none)
    )));
    if let Some(until) = &settings.previous_until {
        lines.push(Line::raw(format!(
            "{PREVIOUS_UNTIL_LABEL}: {}",
            when(Some(until))
        )));
    }
    lines.push(Line::raw(format!(
        "{SIP_HOST_LABEL}: {}",
        settings.sip_host.clone().unwrap_or_else(none)
    )));
    lines.push(Line::raw(format!(
        "{RESYNC_LABEL}: {}",
        settings.resync_min
    )));
    lines.push(Line::raw(format!(
        "{LANGUAGE_LABEL}: {}",
        label_of(&LANGUAGES, &settings.language)
    )));
    let networks = if settings.networks.is_empty() {
        none()
    } else {
        settings.networks.join(", ")
    };
    lines.push(Line::raw(format!("{NETWORKS_LABEL}: {networks}")));
    lines.push(Line::raw(format!(
        "{TIMEZONE_LABEL}: {}",
        settings
            .timezone
            .clone()
            .unwrap_or_else(|| INHERIT_FROM_TENANT.to_string())
    )));
    lines.push(Line::raw(format!(
        "{TIME_FORMAT_LABEL}: {}",
        time_format_label(settings.time_format.as_deref().unwrap_or_default())
    )));
    lines.push(Line::raw(format!(
        "{RINGTONE_LABEL}: {}",
        label_of(
            &RINGTONES,
            settings.ringtone.as_deref().unwrap_or("default")
        )
    )));
    lines.push(Line::raw(""));
    lines.push(Line::styled(HOW_TO_CONNECT, muted_style()));
    lan_lines(settings, lines);
}

/// Card «Rete locale»: URL TFTP e guida DHCP, con i testi condivisi. Le
/// righe che la documentazione del produttore non conferma portano «Da
/// verificare».
fn lan_lines(settings: &SettingsItem, lines: &mut Vec<Line<'static>>) {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    lines.push(Line::raw(""));
    lines.push(Line::styled(LAN_CARD_TITLE, bold));
    lines.push(Line::styled(LAN_CARD_DESCRIPTION, muted_style()));
    match &settings.tftp_url {
        Some(url) => {
            lines.push(Line::raw(format!("{TFTP_URL_LABEL}: {url}")));
            if settings.url_masked {
                lines.push(Line::styled(TFTP_URL_MASKED_NOTE, muted_style()));
            }
        }
        None if settings.enabled => lines.push(Line::styled(TFTP_OFF_NOTE, muted_style())),
        None => {}
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(DHCP_GUIDE_TITLE, bold));
    if settings.dhcp.is_empty() {
        lines.push(Line::styled(DHCP_NO_GUIDE, muted_style()));
        return;
    }
    lines.push(Line::styled(DHCP_GUIDE_DESCRIPTION, muted_style()));
    for hint in &settings.dhcp {
        let vendors = if hint.vendors.is_empty() {
            String::new()
        } else {
            format!(" ({})", dhcp_vendors_label(&hint.vendors))
        };
        let mut spans = vec![Span::styled(
            format!("{DHCP_OPTION_LABEL} {}{vendors}: ", hint.option),
            bold,
        )];
        spans.push(Span::raw(hint.value.clone()));
        if hint.assumption {
            spans.push(Span::styled(format!(" [{TO_VERIFY}]"), warning_style()));
        }
        lines.push(Line::from(spans));
        lines.push(Line::styled(format!("  {}", hint.note), muted_style()));
    }
}

/// Righe della scheda «Modelli dei tasti»: ogni modello fisso del catalogo,
/// con i tasti del modello del tenant e i telefoni che lo seguono.
fn templates_lines(
    models: &[&ModelItem],
    rows: &[TemplateRowItem],
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    if models.is_empty() {
        lines.push(Line::styled(NO_TEMPLATES, muted_style()));
    }
    for (index, model) in models.iter().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        let (keys, phones) = rows
            .iter()
            .find(|row| row.vendor == model.vendor && row.model == model.model)
            .map_or((0, 0), |row| (row.keys, row.phones));
        lines.push(Line::styled(
            format!(
                "{} {}  {KEYS_COUNT_LABEL}: {keys} · {TEMPLATE_PHONES_LABEL}: {phones}",
                pointer(is_selected),
                model_name(&model.vendor, &model.model),
            ),
            row_style(is_selected),
        ));
    }
}

fn detail_lines(detail: &DetailItem, model: Option<&ModelItem>, lines: &mut Vec<Line<'static>>) {
    let phone = &detail.phone;
    lines.push(Line::styled(
        format!("{MAC_LABEL}: {}", format_mac(&phone.mac)),
        bold(),
    ));
    lines.push(Line::raw(format!(
        "{MODEL_LABEL}: {}",
        model_name(&phone.vendor, &phone.model)
    )));
    lines.push(Line::raw(format!(
        "{EXTENSION_LABEL}: {}",
        phone.extension.as_deref().unwrap_or(NO_EXTENSION)
    )));
    lines.push(Line::raw(format!(
        "{TRANSPORT_LABEL}: {}",
        label_of(&TRANSPORTS, &detail.transport)
    )));
    if let Some(label) = &phone.label {
        lines.push(Line::raw(format!("{LABEL_LABEL}: {label}")));
    }
    match &detail.last_fetch {
        Some(fetch) => lines.push(Line::raw(format!(
            "{LAST_FETCH_LABEL}: {} · {} · {} · {}",
            when(fetch.at.as_deref()),
            fetch.ip,
            label_of(&SCHEMES, &fetch.scheme),
            fetch.file
        ))),
        None => lines.push(Line::raw(format!("{LAST_FETCH_LABEL}: {NEVER}"))),
    }
    if let Some(refused) = &detail.last_refused {
        let reason = refused
            .reason
            .as_deref()
            .map_or_else(String::new, |reason| {
                format!(" · {}", refused_reason_label(reason))
            });
        lines.push(Line::raw(format!(
            "{LAST_REFUSED_LABEL}: {} · {}{reason}",
            when(refused.at.as_deref()),
            refused.ip
        )));
    }
    directory_fetch_lines(detail, lines);
    if !detail.lines.is_empty() {
        lines.push(Line::raw(format!("{EFFECTIVE_LINES_LABEL}:")));
        let dect = model.is_some_and(ModelItem::dect);
        for line in &detail.lines {
            lines.push(Line::raw(format!(
                "  {} · {}: {} · {} {} · {LINE_PORT_LABEL} {} · {LINE_SRTP_LABEL} {}",
                line_label(dect, line.line),
                EXTENSION_LABEL,
                line.extension,
                TRANSPORT_LABEL,
                label_of(&TRANSPORTS, &line.transport),
                line.port,
                label_of(&SRTP_LEVELS, &line.srtp),
            )));
        }
    }
    for warning in &detail.warnings {
        lines.push(Line::styled(
            format!("! {}", warning.text()),
            warning_style(),
        ));
    }
    let dect = model.is_some_and(ModelItem::dect);
    if !detail.extra_lines.is_empty() {
        lines.push(Line::raw(format!("{EXTRA_LINES_LABEL}:")));
        for line in &detail.extra_lines {
            lines.push(Line::raw(format!(
                "  {}: {}",
                line_label(dect, line.line),
                line.extension
            )));
        }
    }
    if model.is_some_and(|m| m.expansion.is_some()) {
        lines.push(Line::raw(format!(
            "{EXPANSION_LABEL}: {}",
            detail.expansion_modules
        )));
    }
    if let Some(source) = &detail.keys_source {
        lines.push(Line::raw(format!(
            "{KEYS_SOURCE_LABEL}: {}",
            label_of(&KEYS_SOURCES, source)
        )));
    }
    crate::ui::phone_files::detail_lines(
        detail.file_template.as_deref(),
        detail.firmware.as_ref(),
        lines,
    );
    if let Some(effective) = &detail.effective {
        // Il valore scritto nel file e, fra parentesi, quello proprio del
        // telefono («Come il tenant» se non c'è).
        let own = |value: &Option<String>, shown: &dyn Fn(&str) -> String| {
            let value = value
                .as_deref()
                .map_or_else(|| INHERIT_FROM_TENANT.to_string(), shown);
            format!("{OVERRIDES_LABEL}: {value}")
        };
        let overrides = &detail.overrides;
        lines.push(Line::raw(""));
        lines.push(Line::styled(EFFECTIVE_LABEL, bold()));
        lines.push(Line::raw(format!(
            "  {PHONE_LANGUAGE_LABEL}: {} ({})",
            label_of(&LANGUAGES, &effective.language),
            own(&overrides.language, &|v| label_of(&LANGUAGES, v))
        )));
        lines.push(Line::raw(format!(
            "  {PHONE_TIMEZONE_LABEL}: {} ({})",
            effective.timezone,
            own(&overrides.timezone, &str::to_string)
        )));
        lines.push(Line::raw(format!(
            "  {TIME_FORMAT_LABEL}: {} ({})",
            time_format_label(effective.time_format.as_deref().unwrap_or_default()),
            own(&overrides.time_format, &time_format_label)
        )));
        lines.push(Line::raw(format!(
            "  {RINGTONE_LABEL}: {} ({})",
            label_of(&RINGTONES, &effective.ringtone),
            own(&overrides.ringtone, &|v| label_of(&RINGTONES, v))
        )));
        for note in settings_notes(&detail.phone.vendor, dect) {
            lines.push(Line::styled(format!("  {note}"), muted_style()));
        }
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(PREVIEW_LABEL, bold()));
    if detail.preview_without_template {
        lines.push(Line::styled(
            format!("  {PREVIEW_WITHOUT_TEMPLATE}"),
            warning_style(),
        ));
    }
    for line in detail.preview.lines() {
        lines.push(Line::styled(format!("  {line}"), muted_style()));
    }
}

// --- Moduli e conferme ------------------------------------------------------

fn options_of(table: &[(&str, &str)]) -> Vec<(String, String)> {
    table
        .iter()
        .map(|(value, label)| ((*value).to_string(), (*label).to_string()))
        .collect()
}

/// Il modello è un solo campo («yealink:T54W»): il produttore segue. Il
/// catalogo viene dal servizio.
fn model_options(models: &[ModelItem]) -> Vec<(String, String)> {
    models
        .iter()
        .map(|m| {
            (
                format!("{}:{}", m.vendor, m.model),
                model_name(&m.vendor, &m.model),
            )
        })
        .collect()
}

/// Nomi dei campi delle linee in più: `line_N` per la linea N (da 2 a
/// 100, il massimo del catalogo).
const LINE_FIELDS: [&str; 99] = [
    "line_2", "line_3", "line_4", "line_5", "line_6", "line_7", "line_8", "line_9", "line_10",
    "line_11", "line_12", "line_13", "line_14", "line_15", "line_16", "line_17", "line_18",
    "line_19", "line_20", "line_21", "line_22", "line_23", "line_24", "line_25", "line_26",
    "line_27", "line_28", "line_29", "line_30", "line_31", "line_32", "line_33", "line_34",
    "line_35", "line_36", "line_37", "line_38", "line_39", "line_40", "line_41", "line_42",
    "line_43", "line_44", "line_45", "line_46", "line_47", "line_48", "line_49", "line_50",
    "line_51", "line_52", "line_53", "line_54", "line_55", "line_56", "line_57", "line_58",
    "line_59", "line_60", "line_61", "line_62", "line_63", "line_64", "line_65", "line_66",
    "line_67", "line_68", "line_69", "line_70", "line_71", "line_72", "line_73", "line_74",
    "line_75", "line_76", "line_77", "line_78", "line_79", "line_80", "line_81", "line_82",
    "line_83", "line_84", "line_85", "line_86", "line_87", "line_88", "line_89", "line_90",
    "line_91", "line_92", "line_93", "line_94", "line_95", "line_96", "line_97", "line_98",
    "line_99", "line_100",
];

fn line_field(line: u8) -> Option<&'static str> {
    LINE_FIELDS.get(usize::from(line).checked_sub(2)?).copied()
}

/// Opzioni di un'impostazione propria: «Come il tenant» (vuoto), poi i
/// valori.
fn own_options(table: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut options = vec![(String::new(), INHERIT_FROM_TENANT.to_string())];
    options.extend(options_of(table));
    options
}

/// Modulo del telefono. Nella modifica il MAC non cambia (è l'identità
/// del telefono) e `detail` è il telefono appena riletto, con le linee in
/// più («Portatile N» per una base DECT), i moduli e le impostazioni
/// proprie; `unknown` precompila la creazione da uno sconosciuto.
fn phone_form(
    save: PhoneSave,
    detail: Option<&DetailItem>,
    unknown: Option<&UnknownItem>,
    models: &[ModelItem],
) -> FormOverlay {
    let current = detail.map(|d| &d.phone);
    let mut fields: Vec<Field> = Vec::new();
    let mut intro = Vec::new();
    match &save {
        PhoneSave::Create => {
            let mac = unknown.map_or_else(String::new, |row| format_mac(&row.mac));
            fields.push(Field::text("mac", MAC_LABEL).with_value(mac));
        }
        PhoneSave::Update(mac) => intro.push(format!("{MAC_LABEL}: {}", format_mac(mac))),
    }
    let options = model_options(models);
    let model = match (current, unknown) {
        (Some(phone), _) => Some(format!("{}:{}", phone.vendor, phone.model)),
        (None, Some(row)) => row
            .vendor_hint
            .as_ref()
            .zip(row.model_hint.as_ref())
            .map(|(vendor, model)| format!("{vendor}:{model}"))
            .filter(|value| options.iter().any(|(key, _)| key == value)),
        _ => None,
    };
    let mut model_field = Field::select("model", MODEL_LABEL, options);
    if let Some(model) = model {
        model_field = model_field.with_value(model);
    }
    fields.push(model_field);
    fields.push(
        Field::text("extension", EXTENSION_LABEL)
            .with_value(
                current
                    .and_then(|phone| phone.extension.clone())
                    .unwrap_or_default(),
            )
            .hint(NO_EXTENSION),
    );
    fields.push(
        Field::select("transport", TRANSPORT_LABEL, options_of(&TRANSPORTS))
            .with_value(detail.map_or("udp", |d| d.transport.as_str())),
    );
    fields.push(
        Field::text("label", LABEL_LABEL).with_value(
            current
                .and_then(|phone| phone.label.clone())
                .unwrap_or_default(),
        ),
    );
    if let Some(detail) = detail {
        let info = find_model(models, &detail.phone.vendor, &detail.phone.model);
        if let Some(info) = info {
            for line in 2..=info.lines {
                let Some(name) = line_field(line) else {
                    continue;
                };
                let extension = detail
                    .extra_lines
                    .iter()
                    .find(|row| row.line == line)
                    .map_or("", |row| row.extension.as_str());
                fields.push(
                    Field::text(name, &line_label(info.dect(), line))
                        .with_value(extension)
                        .hint(NO_EXTENSION),
                );
            }
            if info.expansion.is_some() {
                fields.push(
                    Field::text("expansion_modules", EXPANSION_LABEL)
                        .with_value(detail.expansion_modules.to_string()),
                );
            }
            intro.extend(
                settings_notes(&info.vendor, info.dect())
                    .into_iter()
                    .map(str::to_string),
            );
        }
        let own = &detail.overrides;
        fields.push(
            Field::select("language", PHONE_LANGUAGE_LABEL, own_options(&LANGUAGES))
                .with_value(own.language.clone().unwrap_or_default()),
        );
        fields.push(
            Field::text("timezone", PHONE_TIMEZONE_LABEL)
                .with_value(own.timezone.clone().unwrap_or_default())
                .hint(INHERIT_FROM_TENANT),
        );
        fields.push(
            Field::select("time_format", TIME_FORMAT_LABEL, own_options(&TIME_FORMATS))
                .with_value(own.time_format.clone().unwrap_or_default()),
        );
        fields.push(
            Field::select("ringtone", RINGTONE_LABEL, own_options(&RINGTONES))
                .with_value(own.ringtone.clone().unwrap_or_default()),
        );
    }
    let title = match save {
        PhoneSave::Create => format!("{PAGE_TITLE}: nuovo"),
        PhoneSave::Update(_) => format!("{PAGE_TITLE}: modifica"),
    };
    form_overlay(intro, Form::new(&title, fields), Submit::Phone(save))
}

/// Operazione dal modulo del telefono, con le validazioni condivise. Linee
/// in più, moduli e impostazioni proprie partono solo se il modulo li
/// mostra: altrimenti il servizio tiene quelli salvati.
pub fn phone_op(save: &PhoneSave, form: &Form) -> Result<Op, ManageError> {
    let (vendor, model) = form
        .value("model")
        .split_once(':')
        .ok_or_else(|| ManageError::at("model", yggdrasil_ui::phones::INVALID_MODEL))?;
    validate_label(form.value("label")).map_err(|message| ManageError::at("label", message))?;
    let has_lines = LINE_FIELDS.iter().any(|name| form.field(name).is_some());
    let extra_lines = has_lines.then(|| {
        (2..=100u8)
            .filter_map(|line| {
                let value = form.field(line_field(line)?)?.value.trim();
                (!value.is_empty()).then(|| ExtraLineRow {
                    line,
                    extension: value.to_string(),
                })
            })
            .collect()
    });
    let overrides = form.field("ringtone").map(|_| {
        Box::new(OverridesForm {
            language: form.value("language").to_string(),
            timezone: form.value("timezone").trim().to_string(),
            time_format: form.value("time_format").to_string(),
            ringtone: form.value("ringtone").to_string(),
        })
    });
    let input = |mac: String| PhoneForm {
        mac,
        vendor: vendor.to_string(),
        model: model.to_string(),
        extension: form.value("extension").trim().to_string(),
        transport: form.value("transport").to_string(),
        label: form.value("label").trim().to_string(),
        extra_lines: extra_lines.clone(),
        expansion_modules: form
            .field("expansion_modules")
            .map(|field| field.value.trim().to_string()),
        overrides: overrides.clone(),
    };
    match save {
        PhoneSave::Create => {
            let mac =
                parse_mac(form.value("mac")).map_err(|message| ManageError::at("mac", message))?;
            Ok(Op::PhoneCreate { input: input(mac) })
        }
        PhoneSave::Update(mac) => Ok(Op::PhoneUpdate {
            mac: mac.clone(),
            input: input(mac.clone()),
        }),
    }
}

pub fn phone_done() -> String {
    PHONE_SAVED.to_string()
}

fn delete_confirm(phone: &PhoneItem) -> Confirm {
    let mac = format_mac(&phone.mac);
    Confirm::new(
        delete_phone_question(&mac),
        vec![format!(
            "{}: {}",
            MODEL_LABEL,
            model_name(&phone.vendor, &phone.model)
        )],
        "elimina",
        Then::Call {
            done: PHONE_DELETED.to_string(),
            op: Box::new(Op::PhoneDelete {
                mac: phone.mac.clone(),
            }),
        },
    )
}

fn unknown_confirm(row: &UnknownItem) -> Confirm {
    let mac = format_mac(&row.mac);
    Confirm::new(
        remove_unknown_question(&mac),
        vec![format!("{IP_LABEL}: {}", row.ip)],
        "togli",
        Then::Call {
            done: UNKNOWN_DELETED.to_string(),
            op: Box::new(Op::ProvisioningUnknownDelete {
                mac: row.mac.clone(),
            }),
        },
    )
}

fn settings_form(settings: &SettingsItem) -> FormOverlay {
    let form = Form::new(
        TAB_SETTINGS,
        vec![
            Field::text("sip_host", SIP_HOST_LABEL)
                .with_value(settings.sip_host.clone().unwrap_or_default()),
            Field::text("resync_min", RESYNC_LABEL).with_value(settings.resync_min.to_string()),
            Field::select("language", LANGUAGE_LABEL, options_of(&LANGUAGES))
                .with_value(settings.language.clone()),
            Field::text("networks", NETWORKS_LABEL).with_value(settings.networks.join(", ")),
            Field::text("timezone", TIMEZONE_LABEL)
                .with_value(settings.timezone.clone().unwrap_or_default())
                .hint(INHERIT_FROM_TENANT),
            time_format_field(settings.time_format.as_deref()),
            Field::select("ringtone", RINGTONE_LABEL, options_of(&RINGTONES))
                .with_value(settings.ringtone.as_deref().unwrap_or("default")),
        ],
    );
    form_overlay(Vec::new(), form, Submit::ProvisioningSettings)
}

/// Formato dell'ora del tenant: una volta scelto non torna «Non gestito»
/// (il servizio tiene il salvato), quindi l'opzione c'è solo finché non è
/// impostato.
fn time_format_field(current: Option<&str>) -> Field {
    let mut options = Vec::new();
    if current.is_none() {
        options.push((String::new(), NOT_MANAGED.to_string()));
    }
    options.extend(options_of(&TIME_FORMATS));
    Field::select("time_format", TIME_FORMAT_LABEL, options).with_value(current.unwrap_or_default())
}

pub fn settings_op(form: &Form) -> Result<Op, ManageError> {
    validate_resync(form.value("resync_min"))
        .map_err(|message| ManageError::at("resync_min", message))?;
    parse_networks(form.value("networks"))
        .map_err(|message| ManageError::at("networks", message))?;
    Ok(Op::ProvisioningSet {
        input: ProvisioningForm {
            sip_host: form.value("sip_host").trim().to_string(),
            resync_min: form.value("resync_min").trim().to_string(),
            language: form.value("language").to_string(),
            networks: form.value("networks").to_string(),
            timezone: Some(form.value("timezone").trim().to_string()),
            time_format: Some(form.value("time_format").to_string()),
            ringtone: Some(form.value("ringtone").to_string()),
        },
    })
}

// --- Rubrica sui telefoni (pezzo 8) --------------------------------------

fn yes_no(on: bool) -> &'static str {
    if on { YES } else { NO }
}

/// Sezione «Rubrica sui telefoni» della scheda Impostazioni: valori, avvisi
/// e URL d'esempio per produttore (token mascherato senza `Scrittura`).
pub fn directory_lines(directory: &DirectorySettingsView, lines: &mut Vec<Line<'static>>) {
    lines.push(Line::styled(DIRECTORY_CARD, bold()));
    lines.push(Line::styled(DIRECTORY_CARD_DESCRIPTION, muted_style()));
    if directory.plain_http {
        lines.push(Line::styled(
            format!("! {DIRECTORY_PLAIN_HTTP_WARNING}: {DIRECTORY_PLAIN_HTTP_DETAIL}"),
            error_style(),
        ));
    }
    lines.push(Line::styled(
        format!("! {DIRECTORY_SNOM_TBOOK_WARNING}"),
        warning_style(),
    ));
    lines.push(Line::raw(format!(
        "{DIRECTORY_ENABLE}: {}",
        yes_no(directory.enabled)
    )));
    lines.push(Line::raw(format!(
        "{DIRECTORY_LISTS}: {DIRECTORY_LIST_EXTENSIONS} {} · {DIRECTORY_LIST_SHARED} {} · {DIRECTORY_LIST_PERSONAL} {}",
        yes_no(directory.extensions),
        yes_no(directory.shared),
        yes_no(directory.personal)
    )));
    lines.push(Line::raw(format!(
        "{DIRECTORY_MAX_ENTRIES}: {}",
        directory.max_entries
    )));
    lines.push(Line::raw(format!(
        "{DIRECTORY_REFRESH}: {}",
        directory.refresh_min
    )));
    let prefix = if directory.outside_prefix.is_empty() {
        "—".to_string()
    } else {
        directory.outside_prefix.clone()
    };
    lines.push(Line::raw(format!("{DIRECTORY_OUTSIDE_PREFIX}: {prefix}")));
    if directory.formats.is_empty() {
        lines.push(Line::styled(DIRECTORY_PROVISIONING_OFF, muted_style()));
        return;
    }
    lines.push(Line::raw(format!("{DIRECTORY_FORMATS}:")));
    for format in &directory.formats {
        lines.push(Line::raw(format!(
            "  {}: {}",
            directory_vendor_label(format.vendor.as_deref()),
            format.url
        )));
    }
    lines.push(Line::styled(DIRECTORY_FANVIL_NOTE, muted_style()));
    if directory.url_masked {
        lines.push(Line::styled(DIRECTORY_TOKEN_MASKED, muted_style()));
    }
}

/// «Ultimo scaricamento della rubrica» nel dettaglio del telefono: data,
/// IP, schema, formato, voci e i segni «tagliata», «ricerca», «invariata»;
/// «Mai scaricata» con la rubrica accesa. Mai i contatti personali.
fn directory_fetch_lines(detail: &DetailItem, lines: &mut Vec<Line<'static>>) {
    match &detail.last_directory {
        Some(last) => {
            let mut marks: Vec<&str> = Vec::new();
            for (on, text) in [
                (last.truncated, DIRECTORY_TRUNCATED),
                (last.search, DIRECTORY_SEARCH),
                (last.unchanged, DIRECTORY_UNCHANGED),
            ] {
                if on {
                    marks.push(text);
                }
            }
            let marks = if marks.is_empty() {
                String::new()
            } else {
                format!(" · {}", marks.join(", "))
            };
            lines.push(Line::raw(format!(
                "{DIRECTORY_LAST}: {} · {} · {} · {} · {} voci{marks}",
                when(last.at.as_deref()),
                last.ip,
                label_of(&SCHEMES, &last.scheme),
                label_of(&DIRECTORY_FORMAT_NAMES, &last.format),
                last.entries,
            )));
        }
        None if detail.directory.is_some() => {
            lines.push(Line::raw(format!("{DIRECTORY_LAST}: {DIRECTORY_NEVER}")));
        }
        None => {}
    }
}

/// Modulo «Rubrica sui telefoni»: i quattro interruttori come Sì/No.
fn directory_form(directory: &DirectorySettingsView) -> FormOverlay {
    let switch = |name: &'static str, label: &str, on: bool| {
        Field::select(
            name,
            label,
            vec![
                ("true".to_string(), YES.to_string()),
                ("false".to_string(), NO.to_string()),
            ],
        )
        .with_value(if on { "true" } else { "false" })
    };
    let form = Form::new(
        DIRECTORY_CARD,
        vec![
            switch("enabled", DIRECTORY_ENABLE, directory.enabled).hint(DIRECTORY_ENABLE_HINT),
            switch(
                "extensions",
                DIRECTORY_LIST_EXTENSIONS,
                directory.extensions,
            ),
            switch("shared", DIRECTORY_LIST_SHARED, directory.shared),
            switch("personal", DIRECTORY_LIST_PERSONAL, directory.personal)
                .hint(DIRECTORY_LIST_PERSONAL_HINT),
            Field::text("max_entries", DIRECTORY_MAX_ENTRIES)
                .with_value(directory.max_entries.to_string())
                .hint(DIRECTORY_MAX_ENTRIES_HINT),
            Field::text("refresh_min", DIRECTORY_REFRESH)
                .with_value(directory.refresh_min.to_string())
                .hint(DIRECTORY_REFRESH_HINT),
            Field::text("outside_prefix", DIRECTORY_OUTSIDE_PREFIX)
                .with_value(directory.outside_prefix.clone())
                .max_chars(4)
                .hint(DIRECTORY_OUTSIDE_PREFIX_HINT),
        ],
    );
    form_overlay(
        vec![DIRECTORY_SNOM_TBOOK_WARNING.to_string()],
        form,
        Submit::DirectorySettings,
    )
}

/// Operazione del modulo della rubrica: il server convalida con gli stessi
/// testi del pannello.
pub fn directory_op(form: &Form) -> Result<Op, ManageError> {
    Ok(Op::DirectorySettingsSet {
        settings: DirectoryForm {
            enabled: form.value("enabled").to_string(),
            extensions: form.value("extensions").to_string(),
            shared: form.value("shared").to_string(),
            personal: form.value("personal").to_string(),
            max_entries: form.value("max_entries").trim().to_string(),
            refresh_min: form.value("refresh_min").trim().to_string(),
            outside_prefix: form.value("outside_prefix").trim().to_string(),
        },
    })
}

pub fn directory_done() -> String {
    DIRECTORY_SAVED.to_string()
}

/// Cancellazione del modello dei tasti di un modello di telefono.
fn template_confirm(model: &ModelItem) -> Confirm {
    Confirm::new(
        delete_template_question(&model.model),
        vec![model_name(&model.vendor, &model.model)],
        "elimina",
        Then::Call {
            done: TEMPLATE_DELETED.to_string(),
            op: Box::new(Op::PhoneTemplateDelete {
                vendor: model.vendor.clone(),
                model: model.model.clone(),
            }),
        },
    )
}

pub fn settings_done() -> String {
    SETTINGS_SAVED.to_string()
}

/// Rotazione dell'URL: spiega i 7 giorni di grazia e chiede lo slug del
/// tenant scritto per esteso.
fn rotate_form(slug: String) -> FormOverlay {
    let form = Form::new(
        URL_LABEL,
        vec![
            Field::select(
                "immediate",
                ROTATE_IMMEDIATE,
                vec![("false".into(), NO.into()), ("true".into(), YES.into())],
            )
            .with_value("false")
            .hint(ROTATE_IMMEDIATE_WARNING),
            Field::text("slug", RESTORE_SLUG_LABEL),
        ],
    );
    form_overlay(
        vec![ROTATE_CONFIRM.to_string()],
        form,
        Submit::ProvisioningRotate(slug),
    )
}

/// La rotazione parte solo con lo slug del tenant scritto uguale.
pub fn rotate_op(slug: &str, form: &Form) -> Result<Op, ManageError> {
    if !restore_confirmed(slug, form.value("slug")) {
        return Err(ManageError::at("slug", SLUG_MISMATCH));
    }
    Ok(Op::ProvisioningRotate {
        immediate: form.value("immediate") == "true",
    })
}

pub fn rotate_done() -> String {
    URL_ROTATED.to_string()
}

#[cfg(test)]
mod debug_tests {
    use super::SettingsItem;

    #[test]
    fn settings_item_debug_never_shows_the_token() {
        let token = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
        let item = SettingsItem {
            url: Some(format!("https://pbx.example.com/_prov/{token}/")),
            url_masked: false,
            enabled: true,
            previous_until: None,
            sip_host: None,
            resync_min: 60,
            language: "it".to_string(),
            networks: Vec::new(),
            timezone: None,
            time_format: None,
            ringtone: None,
            tftp_url: Some(format!("tftp://pbx.example.com:6969/{token}/")),
            dhcp: vec![super::DhcpHintView {
                option: 66,
                vendors: Vec::new(),
                value: format!("tftp://pbx.example.com:6969/{token}/"),
                note: String::new(),
                assumption: false,
            }],
        };
        let debug = format!("{item:?}");
        assert!(!debug.contains(token), "{debug}");
        assert!(debug.contains("/_prov/***/"), "{debug}");
    }
}
