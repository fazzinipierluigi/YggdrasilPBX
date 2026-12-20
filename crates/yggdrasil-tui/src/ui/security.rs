//! Sezione Sicurezza della piattaforma (Fase 2, pezzo 7): sei schede
//! come la pagina web: Reti (con l'accesso ai tre servizi), Blocchi (con
//! sblocco, blocco manuale e impostazioni del rilevamento), Eventi (sola
//! lettura), Controllo dell'hardening, dalla Fase 4 le reti interne
//! raggiungibili dai webhook e, dalla Fase 5 (pezzo 6, P12), gli indirizzi
//! non pubblici ammessi per i database degli script, con le porte. I due
//! elenchi si sostituiscono interi, come nel pannello.
//!
//! Dalla TUI non c'è il controllo anti-chiusura fuori (il server non ha un
//! IP): resta la via di recupero se una regola chiude l'accesso al pannello.
//! Testi, etichette e validazioni sono quelli di `yggdrasil_ui::security`.

use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use yggdrasil_ui::pages::dashboard::format_restart;
use yggdrasil_ui::security::{
    ACCESS, BAN_BASE_LABEL, BAN_MAX_LABEL, CHECK_LEVELS, CHECK_TEXTS, CONFIRM_TRUSTED_ONLY,
    OUTCOMES, RECIDIVE_LABEL, RULES, SCOPES, SERVICES, THRESHOLD_LABEL, WINDOW_LABEL, ZONES,
    duration_label, label_of, parse_ban_duration, parse_ip, parse_network,
};
use yggdrasil_ui::server::{
    AccessView, BanRow, BansView, CheckRow, DetectionSettings, EventView, INVALID_VALUE,
    ManageError, NetworkInput, NetworkRow, NetworksView, RuleSettings, WebhookNetworkRow,
};
use yggdrasil_ui::webhooks as webhook_texts;
use yggdrasil_wire::security::ScriptDbNetworkRow;

use crate::protocol::Op;
use crate::ui::app::{Action, Ctx, Effects, FormOverlay, Overlay, Poll, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style, ok_style, wrapped};
use crate::ui::manage::form_overlay;

/// Scheda della sezione; anche il «perché» di una chiamata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecurityTab {
    Networks,
    Bans,
    Events,
    Check,
    /// Reti interne aperte ai webhook.
    WebhookNetworks,
    /// Indirizzi non pubblici ammessi per i database degli script, subito
    /// dopo i webhook (P12).
    ScriptDbNetworks,
}

impl SecurityTab {
    const ALL: [Self; 6] = [
        Self::Networks,
        Self::Bans,
        Self::Events,
        Self::Check,
        Self::WebhookNetworks,
        Self::ScriptDbNetworks,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Networks => "Reti",
            Self::Bans => "Blocchi",
            Self::Events => "Eventi",
            Self::Check => "Controllo",
            Self::WebhookNetworks => "Webhook",
            // «Database degli script» (P12), breve come «Webhook» perché la
            // barra stia in 80 colonne; il titolo della scheda è intero.
            Self::ScriptDbNetworks => "Database",
        }
    }

    fn op(self) -> Op {
        match self {
            Self::Networks => Op::PlatformSecurityNetworks,
            Self::Bans => Op::PlatformSecurityBans { history: true },
            Self::Events => Op::PlatformSecurityEvents,
            Self::Check => Op::PlatformSecurityCheck,
            Self::WebhookNetworks => Op::PlatformWebhookNetworksGet,
            Self::ScriptDbNetworks => Op::ScriptDbNetworksGet,
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    /// Gli eventi si rileggono da soli; le altre schede a richiesta.
    fn poll(self) -> Poll {
        match self {
            Self::Events => Poll::every(Duration::from_secs(5)),
            _ => Poll::once(),
        }
    }
}

/// Lunghezza massima della nota di una rete (come il dominio).
const MAX_NOTE_CHARS: usize = 200;

#[derive(Debug, Clone)]
pub struct SecurityView {
    tab: SecurityTab,
    networks: Option<NetworksView>,
    bans: Option<BansView>,
    events: Option<Vec<EventView>>,
    check: Option<Vec<CheckRow>>,
    webhook_networks: Option<Vec<WebhookNetworkRow>>,
    db_networks: Option<Vec<ScriptDbNetworkRow>>,
    error: Option<String>,
    poll: Poll,
    selected: usize,
}

impl Default for SecurityView {
    fn default() -> Self {
        Self::new()
    }
}

impl SecurityView {
    pub fn new() -> Self {
        Self {
            tab: SecurityTab::Networks,
            networks: None,
            bans: None,
            events: None,
            check: None,
            webhook_networks: None,
            db_networks: None,
            error: None,
            poll: SecurityTab::Networks.poll(),
            selected: 0,
        }
    }

    pub fn tick(&mut self, ctx: &Ctx) -> Vec<Action> {
        if !self.poll.due(ctx.now) {
            return Vec::new();
        }
        vec![Action::Call {
            purpose: Purpose::Security(self.tab),
            op: self.tab.op(),
        }]
    }

    pub fn refresh(&mut self) {
        self.poll.force();
    }

    fn open_tab(&mut self, tab: SecurityTab) {
        if tab != self.tab {
            self.tab = tab;
            self.selected = 0;
            self.error = None;
            self.poll = tab.poll();
        }
    }

    /// Righe scegliibili della scheda aperta.
    fn len(&self) -> usize {
        match self.tab {
            SecurityTab::Networks => self.networks.as_ref().map_or(0, |v| v.entries.len()),
            SecurityTab::Bans => self
                .bans
                .as_ref()
                .map_or(0, |v| v.active.len() + v.history.len()),
            SecurityTab::Events => self.events.as_ref().map_or(0, Vec::len),
            SecurityTab::Check => self.check.as_ref().map_or(0, Vec::len),
            SecurityTab::WebhookNetworks => self.webhook_networks.as_ref().map_or(0, Vec::len),
            SecurityTab::ScriptDbNetworks => self.db_networks.as_ref().map_or(0, Vec::len),
        }
    }

    pub fn on_reply(&mut self, tab: SecurityTab, result: Result<Value, ManageError>) {
        let current = tab == self.tab;
        if current {
            self.poll.done();
        }
        let outcome = match tab {
            SecurityTab::Networks => result
                .and_then(decode::<NetworksView>)
                .map(|v| self.networks = Some(v)),
            SecurityTab::Bans => result
                .and_then(decode::<BansView>)
                .map(|v| self.bans = Some(v)),
            SecurityTab::Events => result
                .and_then(decode::<Vec<EventView>>)
                .map(|v| self.events = Some(v)),
            SecurityTab::Check => result
                .and_then(decode::<Vec<CheckRow>>)
                .map(|v| self.check = Some(v)),
            SecurityTab::WebhookNetworks => result
                .and_then(decode::<Vec<WebhookNetworkRow>>)
                .map(|v| self.webhook_networks = Some(v)),
            SecurityTab::ScriptDbNetworks => result
                .and_then(decode::<Vec<ScriptDbNetworkRow>>)
                .map(|v| self.db_networks = Some(v)),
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

    fn selected_network(&self) -> Option<&NetworkRow> {
        self.networks.as_ref()?.entries.get(self.selected)
    }

    /// Il blocco attivo scelto (lo storico non si sblocca).
    fn selected_ban(&self) -> Option<&BanRow> {
        self.bans.as_ref()?.active.get(self.selected)
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effects {
        let len = self.len();
        match key.code {
            KeyCode::Left => {
                let index = self.tab.index().saturating_sub(1);
                self.open_tab(SecurityTab::ALL[index]);
                return Effects::default();
            }
            KeyCode::Right => {
                let index = (self.tab.index() + 1).min(SecurityTab::ALL.len() - 1);
                self.open_tab(SecurityTab::ALL[index]);
                return Effects::default();
            }
            KeyCode::Char(digit @ '1'..='6') => {
                let index = usize::from(digit as u8 - b'1');
                self.open_tab(SecurityTab::ALL[index]);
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
            (SecurityTab::Networks, KeyCode::Char('n')) => {
                Effects::overlay(Overlay::Form(network_form()))
            }
            (SecurityTab::Networks, KeyCode::Char('x')) => self
                .selected_network()
                .map_or_else(Effects::default, |row| {
                    Effects::overlay(Overlay::Confirm(remove_network_confirm(row)))
                }),
            (SecurityTab::Networks, KeyCode::Char('a')) => self
                .networks
                .as_ref()
                .map_or_else(Effects::default, |view| {
                    Effects::overlay(Overlay::Form(access_form(&view.access)))
                }),
            (SecurityTab::WebhookNetworks, KeyCode::Char('n')) => self
                .webhook_networks
                .as_ref()
                .map_or_else(Effects::default, |rows| {
                    Effects::overlay(Overlay::Form(webhook_network_form(rows)))
                }),
            (SecurityTab::WebhookNetworks, KeyCode::Char('x')) => self
                .webhook_networks
                .as_ref()
                .and_then(|rows| Some((rows, rows.get(self.selected)?)))
                .map_or_else(Effects::default, |(rows, row)| {
                    Effects::overlay(Overlay::Confirm(remove_webhook_network_confirm(rows, row)))
                }),
            (SecurityTab::ScriptDbNetworks, KeyCode::Char('n')) => self
                .db_networks
                .as_ref()
                .map_or_else(Effects::default, |rows| {
                    Effects::overlay(Overlay::Form(db_network_form(rows)))
                }),
            (SecurityTab::ScriptDbNetworks, KeyCode::Char('x')) => self
                .db_networks
                .as_ref()
                .and_then(|rows| Some((rows, rows.get(self.selected)?)))
                .map_or_else(Effects::default, |(rows, row)| {
                    Effects::overlay(Overlay::Confirm(remove_db_network_confirm(rows, row)))
                }),
            (SecurityTab::Bans, KeyCode::Char('b')) => Effects::overlay(Overlay::Form(ban_form())),
            (SecurityTab::Bans, KeyCode::Char('s')) => {
                self.selected_ban().map_or_else(Effects::default, |ban| {
                    Effects::overlay(Overlay::Confirm(unban_confirm(ban)))
                })
            }
            (SecurityTab::Bans, KeyCode::Char('i')) => {
                self.bans.as_ref().map_or_else(Effects::default, |view| {
                    Effects::overlay(Overlay::Form(settings_form(&view.settings)))
                })
            }
            _ => Effects::default(),
        }
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        let mut keys = vec![("←→", "scheda"), ("↑↓", "scegli")];
        match self.tab {
            SecurityTab::Networks => {
                keys.push(("n", "aggiungi rete"));
                if self.selected_network().is_some() {
                    keys.push(("x", "togli"));
                }
                keys.push(("a", "accesso"));
            }
            SecurityTab::Bans => {
                keys.push(("b", "blocca IP"));
                if self.selected_ban().is_some() {
                    keys.push(("s", "sblocca"));
                }
                keys.push(("i", "impostazioni"));
            }
            SecurityTab::WebhookNetworks => {
                keys.push(("n", "aggiungi rete"));
                if self.selected < self.len() {
                    keys.push(("x", "togli"));
                }
            }
            SecurityTab::ScriptDbNetworks => {
                keys.push(("n", "ammetti"));
                if self.selected < self.len() {
                    keys.push(("x", "togli"));
                }
            }
            SecurityTab::Events => {}
            SecurityTab::Check => {}
        }
        keys.push((
            "u",
            if self.tab == SecurityTab::Check {
                "ricontrolla"
            } else {
                "aggiorna"
            },
        ));
        keys
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = vec![tab_bar(self.tab), Line::raw("")];
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        let mut selected_line = 0usize;
        let loaded = match self.tab {
            SecurityTab::Networks => self
                .networks
                .as_ref()
                .map(|view| networks_lines(view, self.selected, &mut lines, &mut selected_line))
                .is_some(),
            SecurityTab::Bans => self
                .bans
                .as_ref()
                .map(|view| bans_lines(view, self.selected, &mut lines, &mut selected_line))
                .is_some(),
            SecurityTab::Events => self
                .events
                .as_ref()
                .map(|rows| events_lines(rows, self.selected, &mut lines, &mut selected_line))
                .is_some(),
            SecurityTab::Check => self
                .check
                .as_ref()
                .map(|rows| check_lines(rows, self.selected, &mut lines, &mut selected_line))
                .is_some(),
            SecurityTab::WebhookNetworks => self
                .webhook_networks
                .as_ref()
                .map(|rows| {
                    webhook_networks_lines(rows, self.selected, &mut lines, &mut selected_line);
                })
                .is_some(),
            SecurityTab::ScriptDbNetworks => self
                .db_networks
                .as_ref()
                .map(|rows| {
                    db_networks_lines(rows, self.selected, &mut lines, &mut selected_line);
                })
                .is_some(),
        };
        if !loaded && self.error.is_none() {
            lines.push(Line::styled("Lettura in corso…", muted_style()));
        }
        // Scorre perché la riga scelta resti visibile.
        let height = usize::from(area.height).max(1);
        let skip = (selected_line + 2).saturating_sub(height);
        let lines: Vec<Line> = lines.into_iter().skip(skip).collect();
        frame.render_widget(wrapped(lines), area);
    }
}

fn tab_bar(current: SecurityTab) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    for tab in SecurityTab::ALL {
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

fn networks_lines(
    view: &NetworksView,
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    lines.push(Line::styled(
        format!("Reti ({})", view.entries.len()),
        bold(),
    ));
    if view.entries.is_empty() {
        lines.push(Line::styled("  Nessuna rete configurata", muted_style()));
    }
    for (index, row) in view.entries.iter().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        let note = if row.note.is_empty() {
            String::new()
        } else {
            format!("  {}", row.note)
        };
        lines.push(Line::styled(
            format!(
                "{} {}  {}{}",
                pointer(is_selected),
                row.network,
                label_of(&ZONES, &row.zone),
                note
            ),
            row_style(is_selected),
        ));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled("Reti implicite (sola lettura)", bold()));
    for row in &view.implicit {
        lines.push(Line::styled(
            format!("  {}  {}", row.network, row.reason),
            muted_style(),
        ));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled("Accesso ai servizi", bold()));
    for (service, label) in SERVICES {
        let value = match service {
            "sip" => &view.access.sip,
            "web_tenant" => &view.access.web_tenant,
            _ => &view.access.web_piattaforma,
        };
        lines.push(Line::raw(format!(
            "  {label}: {}",
            label_of(&ACCESS, value)
        )));
    }
}

fn webhook_networks_lines(
    rows: &[WebhookNetworkRow],
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    lines.push(Line::styled(
        format!("{} ({})", webhook_texts::NETWORKS_TITLE, rows.len()),
        bold(),
    ));
    lines.push(Line::styled(
        webhook_texts::NETWORKS_DESCRIPTION,
        muted_style(),
    ));
    if rows.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::raw(format!("  {}", webhook_texts::NO_NETWORKS)));
        lines.push(Line::styled(
            format!("  {}", webhook_texts::NO_NETWORKS_HINT),
            muted_style(),
        ));
        return;
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        format!(
            "  {:<24} {}",
            webhook_texts::COL_NETWORK,
            webhook_texts::COL_TENANTS
        ),
        muted_style(),
    ));
    for (index, row) in rows.iter().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        lines.push(Line::styled(
            format!(
                "{} {:<24} {}",
                pointer(is_selected),
                row.network,
                webhook_texts::tenants_label(&row.tenants)
            ),
            row_style(is_selected),
        ));
    }
}

fn db_networks_lines(
    rows: &[ScriptDbNetworkRow],
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    lines.push(Line::styled(
        format!("{} ({})", webhook_texts::DB_NETWORKS_TITLE, rows.len()),
        bold(),
    ));
    lines.push(Line::styled(
        webhook_texts::DB_NETWORKS_DESCRIPTION,
        muted_style(),
    ));
    if rows.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::raw(format!("  {}", webhook_texts::NO_DB_NETWORKS)));
        lines.push(Line::styled(
            format!("  {}", webhook_texts::NO_DB_NETWORKS_HINT),
            muted_style(),
        ));
        return;
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        format!(
            "  {:<24} {:<20} {}",
            webhook_texts::COL_NETWORK,
            webhook_texts::COL_PORTS,
            webhook_texts::COL_TENANTS
        ),
        muted_style(),
    ));
    for (index, row) in rows.iter().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        lines.push(Line::styled(
            format!(
                "{} {:<24} {:<20} {}",
                pointer(is_selected),
                row.network,
                webhook_texts::ports_label(&row.ports),
                webhook_texts::tenants_label(&row.tenants)
            ),
            row_style(is_selected),
        ));
    }
}

fn ban_line(
    row: &BanRow,
    is_selected: bool,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    if is_selected {
        *selected_line = lines.len();
    }
    lines.push(Line::styled(
        format!(
            "{} {}  {}",
            pointer(is_selected),
            row.ip,
            label_of(&RULES, &row.rule)
        ),
        row_style(is_selected),
    ));
    let by = row
        .by
        .as_deref()
        .map_or(String::new(), |by| format!(" · da {by}"));
    lines.push(Line::styled(
        format!(
            "    {} · fino al {} · recidive {}{by}",
            label_of(&SCOPES, &row.scope),
            format_restart(row.end_unix),
            row.recidive
        ),
        muted_style(),
    ));
}

fn bans_lines(
    view: &BansView,
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    lines.push(Line::styled(
        format!("Blocchi attivi ({})", view.active.len()),
        bold(),
    ));
    if view.active.is_empty() {
        lines.push(Line::styled("  Nessun blocco attivo", muted_style()));
    }
    for (index, row) in view.active.iter().enumerate() {
        ban_line(row, index == selected, lines, selected_line);
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        format!("Storico, ultimi 30 giorni ({})", view.history.len()),
        bold(),
    ));
    for (index, row) in view.history.iter().enumerate() {
        ban_line(
            row,
            view.active.len() + index == selected,
            lines,
            selected_line,
        );
    }
}

fn events_lines(
    rows: &[EventView],
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    lines.push(Line::styled(
        format!("Ultimi eventi in memoria ({})", rows.len()),
        bold(),
    ));
    if rows.is_empty() {
        lines.push(Line::styled("  Nessun evento", muted_style()));
    }
    // I più recenti per primi.
    for (index, row) in rows.iter().rev().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        let source = if row.source == "sip" {
            "SIP"
        } else if row.source == yggdrasil_ui::security::API_SOURCE {
            yggdrasil_ui::security::API_SOURCE_LABEL
        } else {
            "Web"
        };
        let rule = row
            .rule
            .as_deref()
            .map_or_else(|| "—".to_string(), |rule| label_of(&RULES, rule));
        lines.push(Line::styled(
            format!(
                "{} {}  {source}  {}",
                pointer(is_selected),
                format_restart(row.at_unix),
                row.ip
            ),
            row_style(is_selected),
        ));
        let detail = row
            .detail
            .as_deref()
            .map_or(String::new(), |detail| format!(" · {detail}"));
        lines.push(Line::styled(
            format!("    {rule} · {}{detail}", label_of(&OUTCOMES, &row.outcome)),
            muted_style(),
        ));
    }
}

fn level_style(level: &str) -> Style {
    match level {
        "errore" => error_style(),
        "avviso" => Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        _ => ok_style(),
    }
}

/// Titolo e rimedio di un controllo: quelli del server, o i testi condivisi
/// se mancano.
fn check_texts(row: &CheckRow) -> (String, String) {
    let shared = CHECK_TEXTS.iter().find(|(id, _, _)| *id == row.id);
    let title = if row.title.is_empty() {
        shared.map_or_else(String::new, |(_, title, _)| (*title).to_string())
    } else {
        row.title.clone()
    };
    let remedy = if row.remedy.is_empty() && row.level != "ok" {
        shared.map_or_else(String::new, |(_, _, remedy)| (*remedy).to_string())
    } else {
        row.remedy.clone()
    };
    (title, remedy)
}

fn check_lines(
    rows: &[CheckRow],
    selected: usize,
    lines: &mut Vec<Line<'static>>,
    selected_line: &mut usize,
) {
    for (index, row) in rows.iter().enumerate() {
        let is_selected = index == selected;
        if is_selected {
            *selected_line = lines.len();
        }
        let (title, remedy) = check_texts(row);
        lines.push(Line::from(vec![
            Span::raw(format!("{} ", pointer(is_selected))),
            Span::styled(
                format!("[{}]", label_of(&CHECK_LEVELS, &row.level)),
                level_style(&row.level),
            ),
            Span::styled(format!(" {title}"), row_style(is_selected)),
        ]));
        if row.level != "ok" && !remedy.is_empty() {
            lines.push(Line::styled(format!("    {remedy}"), muted_style()));
        }
    }
}

// --- Moduli e conferme ------------------------------------------------------

fn options(table: &[(&str, &str)]) -> Vec<(String, String)> {
    table
        .iter()
        .map(|(value, label)| ((*value).to_string(), (*label).to_string()))
        .collect()
}

fn network_form() -> FormOverlay {
    let form = Form::new(
        "Aggiungi una rete",
        vec![
            Field::text("network", "Rete o IP").hint(
                "Un indirizzo IP o una rete CIDR, per esempio 192.168.1.0/24.",
            ),
            Field::select("zone", "Zona", options(&ZONES)).hint(
                "Fidata: ignora i blocchi automatici e ammessa con «solo fidate». Bloccata: sempre rifiutata.",
            ),
            Field::text("note", "Nota")
                .max_chars(MAX_NOTE_CHARS)
                .hint("Facoltativa, al massimo 200 caratteri."),
        ],
    );
    form_overlay(Vec::new(), form, Submit::SecurityNetwork)
}

/// Operazione dal modulo della rete: la rete si normalizza come nel
/// dominio.
pub fn network_op(form: &Form) -> Result<Op, ManageError> {
    let network = parse_network(form.value("network"))
        .map_err(|message| ManageError::at("network", message))?;
    Ok(Op::PlatformSecurityNetworkAdd {
        entry: NetworkInput {
            network,
            zone: form.value("zone").to_string(),
            note: form.value("note").trim().to_string(),
        },
    })
}

pub fn network_done(form: &Form) -> String {
    let network = parse_network(form.value("network")).unwrap_or_default();
    format!("Rete {network} aggiunta")
}

fn remove_network_confirm(row: &NetworkRow) -> Confirm {
    let consequence = if row.zone == "fidata" {
        "Chi sta in questa rete non sarà più fidato: con «solo fidate» non potrà più usare i servizi limitati. Dalla TUI non c'è il controllo anti-chiusura."
    } else {
        "La rete non sarà più rifiutata."
    };
    Confirm::new(
        format!("Togliere la rete {}?", row.network),
        vec![consequence.to_string()],
        "togli",
        Then::Call {
            done: format!("Rete {} tolta", row.network),
            op: Box::new(Op::PlatformSecurityNetworkRemove {
                network: row.network.clone(),
            }),
        },
    )
}

fn webhook_network_form(current: &[WebhookNetworkRow]) -> FormOverlay {
    let form = Form::new(
        "Apri una rete ai webhook",
        vec![
            Field::text("network", webhook_texts::FIELD_NETWORK)
                .hint(webhook_texts::FIELD_NETWORK_HINT),
            Field::text("tenants", webhook_texts::FIELD_NETWORK_TENANTS)
                .hint("Slug dei tenant separati da virgola; vuoto: tutti i tenant."),
        ],
    );
    form_overlay(
        vec![webhook_texts::NETWORKS_DESCRIPTION.to_string()],
        form,
        Submit::WebhookNetwork(current.to_vec()),
    )
}

/// Operazione dal modulo: l'elenco com'era con la rete in più (il servizio
/// sostituisce l'elenco intero e controlla le reti).
pub fn webhook_network_op(current: &[WebhookNetworkRow], form: &Form) -> Result<Op, ManageError> {
    let network = form.value("network").trim().to_string();
    if network.is_empty() {
        return Err(ManageError::at("network", webhook_texts::INVALID_NETWORKS));
    }
    let tenants: Vec<String> = form
        .value("tenants")
        .split(',')
        .map(str::trim)
        .filter(|tenant| !tenant.is_empty())
        .map(str::to_string)
        .collect();
    let mut networks = current.to_vec();
    networks.push(WebhookNetworkRow {
        network,
        tenants: (!tenants.is_empty()).then_some(tenants),
    });
    Ok(Op::PlatformWebhookNetworksSet { networks })
}

pub fn webhook_network_done() -> String {
    webhook_texts::NETWORKS_SAVED.to_string()
}

fn remove_webhook_network_confirm(
    current: &[WebhookNetworkRow],
    row: &WebhookNetworkRow,
) -> Confirm {
    let networks = current
        .iter()
        .filter(|other| other.network != row.network)
        .cloned()
        .collect();
    Confirm::new(
        format!("Chiudere la rete {} ai webhook?", row.network),
        vec![webhook_texts::REMOVE_NETWORK_DESCRIPTION.to_string()],
        "togli",
        Then::Call {
            done: webhook_texts::NETWORKS_SAVED.to_string(),
            op: Box::new(Op::PlatformWebhookNetworksSet { networks }),
        },
    )
}

fn db_network_form(current: &[ScriptDbNetworkRow]) -> FormOverlay {
    let form = Form::new(
        "Ammetti una rete per i database degli script",
        vec![
            Field::text("network", webhook_texts::FIELD_DB_NETWORK)
                .hint(webhook_texts::FIELD_DB_NETWORK_HINT),
            Field::text("ports", webhook_texts::FIELD_DB_PORTS)
                .hint(webhook_texts::FIELD_DB_PORTS_HINT),
            Field::text("tenants", webhook_texts::FIELD_NETWORK_TENANTS)
                .hint("Slug dei tenant separati da virgola; vuoto: tutti i tenant."),
        ],
    );
    form_overlay(
        vec![webhook_texts::DB_NETWORKS_DESCRIPTION.to_string()],
        form,
        Submit::ScriptDbNetwork(current.to_vec()),
    )
}

/// Le porte scritte nel campo («5432, 1433»); `None` se una non è un
/// numero fra 0 e 65535 (le altre regole le controlla il servizio).
fn ports_of(text: &str) -> Option<Vec<u16>> {
    text.split(',')
        .map(str::trim)
        .filter(|port| !port.is_empty())
        .map(|port| port.parse::<u16>().ok())
        .collect()
}

/// Operazione dal modulo: l'elenco com'era con la voce in più (il servizio
/// sostituisce l'elenco intero e controlla rete, porte e tenant). La
/// conferma con rete e porte la chiede [`db_network_confirm`].
pub fn db_network_op(current: &[ScriptDbNetworkRow], form: &Form) -> Result<Op, ManageError> {
    let network = form.value("network").trim().to_string();
    if network.is_empty() {
        return Err(ManageError::at(
            "network",
            webhook_texts::DB_NETWORKS_INVALID,
        ));
    }
    let ports = ports_of(form.value("ports"))
        .filter(|ports| !ports.is_empty())
        .ok_or_else(|| {
            ManageError::at(
                "ports",
                &webhook_texts::DB_NETWORK_PORTS_TEMPLATE.replace("{}", &network),
            )
        })?;
    let tenants: Vec<String> = form
        .value("tenants")
        .split(',')
        .map(str::trim)
        .filter(|tenant| !tenant.is_empty())
        .map(str::to_string)
        .collect();
    let mut networks = current.to_vec();
    networks.push(ScriptDbNetworkRow {
        network,
        ports,
        tenants: (!tenants.is_empty()).then_some(tenants),
    });
    Ok(Op::ScriptDbNetworksSet { networks })
}

/// La conferma prima di ammettere: ripete rete e porte della voce nuova
/// (l'ultima dell'elenco mandato).
pub fn db_network_confirm(op: &Op) -> Option<Confirm> {
    let Op::ScriptDbNetworksSet { networks } = op else {
        return None;
    };
    let added = networks.last()?;
    Some(Confirm::new(
        webhook_texts::db_network_confirm_title(&added.network, &added.ports),
        vec![
            // I tenant anche qui: un campo vuoto ammette la rete per tutti.
            format!(
                "{}: {}",
                webhook_texts::COL_TENANTS,
                webhook_texts::tenants_label(&added.tenants)
            ),
            webhook_texts::DB_NETWORK_CONFIRM_DESCRIPTION.to_string(),
        ],
        "ammetti",
        Then::Call {
            done: webhook_texts::DB_NETWORKS_SAVED.to_string(),
            op: Box::new(op.clone()),
        },
    ))
}

pub fn db_network_done() -> String {
    webhook_texts::DB_NETWORKS_SAVED.to_string()
}

fn remove_db_network_confirm(current: &[ScriptDbNetworkRow], row: &ScriptDbNetworkRow) -> Confirm {
    let networks = current
        .iter()
        .filter(|other| *other != row)
        .cloned()
        .collect();
    Confirm::new(
        webhook_texts::db_network_remove_title(&row.network, &row.ports),
        vec![webhook_texts::REMOVE_DB_NETWORK_DESCRIPTION.to_string()],
        "togli",
        Then::Call {
            done: webhook_texts::DB_NETWORKS_SAVED.to_string(),
            op: Box::new(Op::ScriptDbNetworksSet { networks }),
        },
    )
}

fn access_form(access: &AccessView) -> FormOverlay {
    let current = |service: &str| match service {
        "sip" => access.sip.clone(),
        "web_tenant" => access.web_tenant.clone(),
        "provisioning" => access.provisioning.clone(),
        _ => access.web_piattaforma.clone(),
    };
    let fields = SERVICES
        .iter()
        .map(|&(service, label)| {
            Field::select(service, label, options(&ACCESS)).with_value(current(service))
        })
        .collect();
    form_overlay(
        Vec::new(),
        Form::new("Accesso ai servizi", fields),
        Submit::SecurityAccess(access.clone()),
    )
}

/// Conferma esplicita, con il testo della web, se un servizio passa a
/// «solo fidate».
pub fn access_confirm(before: &AccessView, access: &AccessView, op: &Op) -> Option<Confirm> {
    const ONLY: &str = "solo_fidate";
    let newly = (access.sip == ONLY && before.sip != ONLY)
        || (access.web_tenant == ONLY && before.web_tenant != ONLY)
        || (access.web_piattaforma == ONLY && before.web_piattaforma != ONLY)
        || (access.provisioning == ONLY && before.provisioning != ONLY);
    newly.then(|| {
        Confirm::new(
            "Limitare l'accesso alle sole reti fidate?",
            vec![CONFIRM_TRUSTED_ONLY.to_string()],
            "limita",
            Then::Call {
                op: Box::new(op.clone()),
                done: access_done(),
            },
        )
    })
}

pub fn access_op(form: &Form) -> Op {
    Op::PlatformSecurityAccessSet {
        access: AccessView {
            sip: form.value("sip").to_string(),
            web_tenant: form.value("web_tenant").to_string(),
            web_piattaforma: form.value("web_piattaforma").to_string(),
            provisioning: form.value("provisioning").to_string(),
        },
    }
}

pub fn access_done() -> String {
    "Accesso ai servizi aggiornato".to_string()
}

fn ban_form() -> FormOverlay {
    let form = Form::new(
        "Blocca un IP",
        vec![
            Field::text("ip", "IP"),
            Field::text("duration_s", "Durata (secondi)")
                .with_value("3600")
                .hint("Da 60 secondi (1 minuto) a 2592000 (30 giorni)."),
            Field::select("scope", "Ambito", options(&SCOPES)).with_value("tutti"),
        ],
    );
    form_overlay(Vec::new(), form, Submit::SecurityBan)
}

pub fn ban_op(form: &Form) -> Result<Op, ManageError> {
    let ip = parse_ip(form.value("ip")).map_err(|message| ManageError::at("ip", message))?;
    let duration_s = parse_ban_duration(form.value("duration_s"))
        .map_err(|message| ManageError::at("duration_s", message))?;
    Ok(Op::PlatformSecurityBanAdd {
        ip,
        duration_s,
        scope: form.value("scope").to_string(),
    })
}

pub fn ban_done(form: &Form) -> String {
    let ip = parse_ip(form.value("ip")).unwrap_or_default();
    let seconds = parse_ban_duration(form.value("duration_s")).unwrap_or_default();
    format!("IP {ip} bloccato per {}", duration_label(seconds))
}

fn unban_confirm(ban: &BanRow) -> Confirm {
    Confirm::new(
        format!("Sbloccare {}?", ban.ip),
        vec![
            "L'IP torna subito a poter usare i servizi; se continua a sbagliare verrà bloccato di nuovo."
                .to_string(),
        ],
        "sblocca",
        Then::Call {
            done: format!("{} sbloccato", ban.ip),
            op: Box::new(Op::PlatformSecurityBanRemove { id: ban.id.clone() }),
        },
    )
}

/// Nomi dei campi di una regola: attiva, soglia, finestra.
const RULE_FIELDS: [(&str, [&str; 3]); 4] = [
    (
        "sip_password",
        [
            "sip_password_on",
            "sip_password_threshold",
            "sip_password_window",
        ],
    ),
    (
        "sip_scan",
        ["sip_scan_on", "sip_scan_threshold", "sip_scan_window"],
    ),
    (
        "web_login",
        ["web_login_on", "web_login_threshold", "web_login_window"],
    ),
    (
        "prov_scan",
        ["prov_scan_on", "prov_scan_threshold", "prov_scan_window"],
    ),
];

fn rule_view<'a>(settings: &'a DetectionSettings, rule: &str) -> &'a RuleSettings {
    match rule {
        "sip_password" => &settings.sip_password,
        "sip_scan" => &settings.sip_scan,
        "prov_scan" => &settings.prov_scan,
        _ => &settings.web_login,
    }
}

fn settings_form(settings: &DetectionSettings) -> FormOverlay {
    let mut fields: Vec<Field> = Vec::new();
    for (rule, [on, threshold, window]) in RULE_FIELDS {
        let label = label_of(&RULES, rule);
        let view = rule_view(settings, rule);
        fields.push(
            Field::select(
                on,
                &format!("{label}: attiva"),
                vec![("true".into(), "Sì".into()), ("false".into(), "No".into())],
            )
            .with_value(view.enabled.to_string()),
        );
        fields.push(
            Field::text(
                threshold,
                &format!("{label}: {}", THRESHOLD_LABEL.to_lowercase()),
            )
            .with_value(view.threshold.to_string())
            .hint("Eventi (o account diversi, per la scansione) che fanno scattare il blocco."),
        );
        fields.push(
            Field::text(window, &format!("{label}: {}", WINDOW_LABEL.to_lowercase()))
                .with_value(view.window_min.to_string()),
        );
    }
    // Le durate in minuti, come nella web; un campo non toccato il server
    // lo risalva con il valore originale in secondi.
    for (name, label, seconds) in [
        ("ban_base_min", BAN_BASE_LABEL, settings.ban_base_s),
        ("ban_max_min", BAN_MAX_LABEL, settings.ban_max_s),
        ("recidive_min", RECIDIVE_LABEL, settings.recidive_s),
    ] {
        fields.push(Field::text(name, label).with_value((seconds / 60).to_string()));
    }
    form_overlay(
        vec!["Soglie, finestre e durate del rilevamento delle intrusioni.".to_string()],
        Form::new("Impostazioni del rilevamento", fields),
        Submit::SecuritySettings,
    )
}

fn number<T: std::str::FromStr>(form: &Form, name: &'static str) -> Result<T, ManageError> {
    form.value(name)
        .trim()
        .parse()
        .map_err(|_| ManageError::at(name, INVALID_VALUE))
}

/// Secondi di un campo in minuti.
fn seconds_of(form: &Form, name: &'static str) -> Result<u64, ManageError> {
    number::<u64>(form, name)?
        .checked_mul(60)
        .ok_or_else(|| ManageError::at(name, INVALID_VALUE))
}

pub fn settings_op(form: &Form) -> Result<Op, ManageError> {
    let rule = |index: usize| -> Result<RuleSettings, ManageError> {
        let [on, threshold, window] = RULE_FIELDS[index].1;
        Ok(RuleSettings {
            enabled: form.value(on) == "true",
            threshold: number(form, threshold)?,
            window_min: number(form, window)?,
        })
    };
    Ok(Op::PlatformSecuritySettingsSet {
        input: DetectionSettings {
            sip_password: rule(0)?,
            sip_scan: rule(1)?,
            web_login: rule(2)?,
            prov_scan: rule(3)?,
            ban_base_s: seconds_of(form, "ban_base_min")?,
            ban_max_s: seconds_of(form, "ban_max_min")?,
            recidive_s: seconds_of(form, "recidive_min")?,
        },
    })
}

pub fn settings_done() -> String {
    "Impostazioni del rilevamento salvate".to_string()
}
