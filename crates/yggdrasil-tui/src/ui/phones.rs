//! Sezione Telefoni del tenant (Fase 3, pezzo 1): tre schede come la pagina
//! web (Telefoni, Sconosciuti, Impostazioni), il dettaglio del telefono con
//! l'anteprima mascherata della configurazione e la rotazione dell'URL del
//! provisioning (si conferma scrivendo lo slug del tenant).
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
    COUNT_LABEL, EXTENSION_LABEL, FIRST_SEEN_LABEL, HOW_TO_CONNECT, IP_LABEL, LABEL_LABEL,
    LANGUAGE_LABEL, LANGUAGES, LAST_FETCH_LABEL, LAST_REFUSED_LABEL, LAST_SEEN_LABEL, MAC_LABEL,
    MODEL_LABEL, MODELS, NETWORKS_LABEL, NEVER, NO_EXTENSION, NO_PHONES, NO_UNKNOWN,
    NOT_CONFIGURED, PAGE_TITLE, PHONE_DELETED, PHONE_SAVED, PREVIEW_LABEL, PREVIOUS_UNTIL_LABEL,
    READING, RESYNC_LABEL, ROTATE_CONFIRM, ROTATE_IMMEDIATE, ROTATE_IMMEDIATE_WARNING, SCHEMES,
    SETTINGS_SAVED, SIP_HOST_LABEL, TAB_PHONES, TAB_SETTINGS, TAB_UNKNOWN, TRANSPORT_LABEL,
    TRANSPORTS, UNKNOWN_DELETED, URL_LABEL, URL_ROTATED, USER_AGENT_LABEL, VENDORS,
    delete_phone_question, format_mac, label_of, parse_mac, parse_networks,
    remove_unknown_question, validate_label, validate_resync, warning_label,
};
use yggdrasil_ui::server::phones::mask_prov_url;
use yggdrasil_ui::server::{ManageError, PhoneForm, ProvisioningForm};

use crate::protocol::{Identity, Op};
use crate::ui::app::{Action, Effects, FormOverlay, Overlay, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style, wrapped};
use crate::ui::manage::form_overlay;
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
}

/// Risposta di `PhoneGet`: mai la password SIP né il token.
/// Avvisi del dettaglio: stringhe (pezzo 1) o oggetti con `type` (tasti).
fn warning_names<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let values = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(values
        .iter()
        .filter_map(|value| {
            value
                .as_str()
                .or_else(|| value.get("type").and_then(serde_json::Value::as_str))
                .map(str::to_string)
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DetailItem {
    pub phone: PhoneItem,
    pub transport: String,
    #[serde(default)]
    pub last_fetch: Option<FetchItem>,
    #[serde(default)]
    pub last_refused: Option<RefusedItem>,
    /// Nomi degli avvisi: quelli dei tasti arrivano come oggetti con `type`.
    #[serde(default, deserialize_with = "warning_names")]
    pub warnings: Vec<String>,
    /// Anteprima mascherata (password `********`, token `<token>`).
    #[serde(default)]
    pub preview: String,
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
}

impl PhonesTab {
    const ALL: [Self; 3] = [Self::Phones, Self::Unknown, Self::Settings];

    fn label(self) -> &'static str {
        match self {
            Self::Phones => TAB_PHONES,
            Self::Unknown => TAB_UNKNOWN,
            Self::Settings => TAB_SETTINGS,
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
    /// Dettaglio aperto (MAC, poi la risposta).
    detail_mac: Option<String>,
    detail: Option<DetailItem>,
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
            detail_mac: None,
            detail: None,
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

    pub fn tick(&mut self, _ctx: &Ctx) -> Vec<Action> {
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
        };
        if let Some(mac) = &self.detail_mac {
            actions.push(Self::call(
                PhonesCall::Detail,
                Op::PhoneGet { mac: mac.clone() },
            ));
        }
        actions
    }

    pub fn refresh(&mut self) {
        self.poll.force();
    }

    /// Il dettaglio ha il suo `Esc`.
    pub fn handles_esc(&self) -> bool {
        self.detail_mac.is_some()
    }

    fn open_tab(&mut self, tab: PhonesTab) {
        if tab != self.tab {
            self.tab = tab;
            self.selected = 0;
            self.error = None;
            self.poll = Poll::once();
        }
    }

    fn len(&self) -> usize {
        match self.tab {
            PhonesTab::Phones => self.phones.as_ref().map_or(0, Vec::len),
            PhonesTab::Unknown => self.unknown.as_ref().map_or(0, Vec::len),
            PhonesTab::Settings => 0,
        }
    }

    pub fn on_reply(&mut self, call: PhonesCall, result: Result<Value, ManageError>) {
        match call {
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
                    return;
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
    }

    fn selected_phone(&self) -> Option<&PhoneItem> {
        self.phones.as_ref()?.get(self.selected)
    }

    fn selected_unknown(&self) -> Option<&UnknownItem> {
        self.unknown.as_ref()?.get(self.selected)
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
            KeyCode::Char(digit @ '1'..='3') => {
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
            (PhonesTab::Phones, KeyCode::Char('n')) => {
                Effects::overlay(Overlay::Form(phone_form(PhoneSave::Create, None, None)))
            }
            (PhonesTab::Phones, KeyCode::Char('e')) => self.edit_effects(),
            (PhonesTab::Phones, KeyCode::Char('x')) => self.delete_effects(),
            (PhonesTab::Unknown, KeyCode::Char('a')) => {
                self.selected_unknown()
                    .map_or_else(Effects::default, |row| {
                        Effects::overlay(Overlay::Form(phone_form(
                            PhoneSave::Create,
                            None,
                            Some(row),
                        )))
                    })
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
            (PhonesTab::Settings, KeyCode::Char('r')) => match ctx.identity {
                Identity::Tenant { .. } if self.settings.is_some() => {
                    Effects::overlay(Overlay::Form(rotate_form(tenant_slug(ctx))))
                }
                _ => Effects::default(),
            },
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
            _ => Effects::default(),
        }
    }

    fn edit_effects(&self) -> Effects {
        self.target_phone().map_or_else(Effects::default, |phone| {
            Effects::overlay(Overlay::Form(phone_form(
                PhoneSave::Update(phone.mac.clone()),
                Some((phone, self.detail.as_ref().map(|d| d.transport.as_str()))),
                None,
            )))
        })
    }

    fn delete_effects(&self) -> Effects {
        self.target_phone().map_or_else(Effects::default, |phone| {
            Effects::overlay(Overlay::Confirm(delete_confirm(phone)))
        })
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        if self.detail_mac.is_some() {
            return vec![
                ("e", "modifica"),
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
        let loaded = if self.detail_mac.is_some() {
            self.detail
                .as_ref()
                .map(|detail| detail_lines(detail, &mut lines))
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
            }
        };
        let failed = self.error.is_some() || self.settings_error.is_some();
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

fn model_name(vendor: &str, model: &str) -> String {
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
    lines.push(Line::raw(""));
    lines.push(Line::styled(HOW_TO_CONNECT, muted_style()));
}

fn detail_lines(detail: &DetailItem, lines: &mut Vec<Line<'static>>) {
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
        lines.push(Line::raw(format!(
            "{LAST_REFUSED_LABEL}: {} · {}",
            when(refused.at.as_deref()),
            refused.ip
        )));
    }
    for warning in &detail.warnings {
        lines.push(Line::styled(
            format!("! {}", warning_label(warning)),
            warning_style(),
        ));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(PREVIEW_LABEL, bold()));
    for line in detail.preview.lines() {
        lines.push(Line::styled(format!("  {line}"), muted_style()));
    }
}

// --- Moduli e conferme ------------------------------------------------------

fn options(table: &[(&str, &str)]) -> Vec<(String, String)> {
    table
        .iter()
        .map(|(value, label)| ((*value).to_string(), (*label).to_string()))
        .collect()
}

/// Il modello è un solo campo («yealink:T54W»): il produttore segue.
fn model_options() -> Vec<(String, String)> {
    MODELS
        .iter()
        .map(|(vendor, model)| (format!("{vendor}:{model}"), model_name(vendor, model)))
        .collect()
}

/// Modulo del telefono. Nella modifica il MAC non cambia (è l'identità
/// del telefono); `current` porta il telefono e il suo trasporto, `unknown`
/// precompila la creazione da uno sconosciuto.
fn phone_form(
    save: PhoneSave,
    current: Option<(&PhoneItem, Option<&str>)>,
    unknown: Option<&UnknownItem>,
) -> FormOverlay {
    let mut fields: Vec<Field> = Vec::new();
    let mut intro = Vec::new();
    match &save {
        PhoneSave::Create => {
            let mac = unknown.map_or_else(String::new, |row| format_mac(&row.mac));
            fields.push(Field::text("mac", MAC_LABEL).with_value(mac));
        }
        PhoneSave::Update(mac) => intro.push(format!("{MAC_LABEL}: {}", format_mac(mac))),
    }
    let model = match (current, unknown) {
        (Some((phone, _)), _) => Some(format!("{}:{}", phone.vendor, phone.model)),
        (None, Some(row)) => row
            .vendor_hint
            .as_ref()
            .zip(row.model_hint.as_ref())
            .map(|(vendor, model)| format!("{vendor}:{model}"))
            .filter(|value| model_options().iter().any(|(key, _)| key == value)),
        _ => None,
    };
    let mut model_field = Field::select("model", MODEL_LABEL, model_options());
    if let Some(model) = model {
        model_field = model_field.with_value(model);
    }
    fields.push(model_field);
    fields.push(
        Field::text("extension", EXTENSION_LABEL)
            .with_value(
                current
                    .and_then(|(phone, _)| phone.extension.clone())
                    .unwrap_or_default(),
            )
            .hint(NO_EXTENSION),
    );
    fields.push(
        Field::select("transport", TRANSPORT_LABEL, options(&TRANSPORTS)).with_value(
            current
                .and_then(|(_, transport)| transport)
                .unwrap_or("udp"),
        ),
    );
    fields.push(
        Field::text("label", LABEL_LABEL).with_value(
            current
                .and_then(|(phone, _)| phone.label.clone())
                .unwrap_or_default(),
        ),
    );
    let title = match save {
        PhoneSave::Create => format!("{PAGE_TITLE}: nuovo"),
        PhoneSave::Update(_) => format!("{PAGE_TITLE}: modifica"),
    };
    form_overlay(intro, Form::new(&title, fields), Submit::Phone(save))
}

/// Operazione dal modulo del telefono, con le validazioni condivise.
pub fn phone_op(save: &PhoneSave, form: &Form) -> Result<Op, ManageError> {
    let (vendor, model) = form
        .value("model")
        .split_once(':')
        .ok_or_else(|| ManageError::at("model", yggdrasil_ui::phones::INVALID_MODEL))?;
    validate_label(form.value("label")).map_err(|message| ManageError::at("label", message))?;
    let input = |mac: String| PhoneForm {
        mac,
        vendor: vendor.to_string(),
        model: model.to_string(),
        extension: form.value("extension").trim().to_string(),
        transport: form.value("transport").to_string(),
        label: form.value("label").trim().to_string(),
        ..PhoneForm::default()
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
            Field::select("language", LANGUAGE_LABEL, options(&LANGUAGES))
                .with_value(settings.language.clone()),
            Field::text("networks", NETWORKS_LABEL).with_value(settings.networks.join(", ")),
        ],
    );
    form_overlay(Vec::new(), form, Submit::ProvisioningSettings)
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
            ..ProvisioningForm::default()
        },
    })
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
        };
        let debug = format!("{item:?}");
        assert!(!debug.contains(token), "{debug}");
        assert!(debug.contains("/_prov/***/"), "{debug}");
    }
}
