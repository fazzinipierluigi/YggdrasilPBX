//! Sezione «SIP cifrato» della piattaforma (Fase 3, pezzo 4): stato del
//! TLS (porta 5061) e dell'SRTP, certificato attivo, ultimo errore, tenant
//! che lo usano, accensione, spegnimento e «Ricarica ora».
//!
//! Spegnere riavvia Asterisk (le chiamate in corso cadono): la TUI chiede
//! sempre la conferma e manda `restart: true` solo dopo. Finché un tenant
//! usa il SIP cifrato lo spegnimento non parte: la conferma diventa un
//! avviso con i tenant e i loro conteggi, come il 409 della REST. Mai la
//! chiave né il PEM: solo i dati pubblici del certificato. Testi, etichette
//! e conferme sono quelli di `yggdrasil_ui::security`.

use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use yggdrasil_ui::pages::dashboard::format_restart;
use yggdrasil_ui::security::{
    CA_BUNDLE_MISSING, CERT_TITLE, CONFIRM_DISABLE, CONFIRM_DISABLE_BUTTON, CONFIRM_RESTART,
    DISABLED_TOAST, ENABLED_TOAST, EXPIRY_WARN_DAYS, EXTENSIONS_LABEL, FINGERPRINT_LABEL,
    INSTALLED_LABEL, ISSUER_LABEL, LAST_ERROR_TITLE, NEXT_CHECK_LABEL, NO_CERT, NO_REFERENCES,
    NO_SOURCE, NO_SOURCE_HELP, NO_SOURCE_TITLE, PHONES_LABEL, REFERENCES_NOTE, REFERENCES_TITLE,
    RELOADED_TOAST, RESTART_PENDING_TEXT, RESTART_PENDING_TITLE, SANS_LABEL, SIP_TLS_IN_USE,
    SIP_TLS_SUBTITLE, SIP_TLS_TITLE, SOURCE_LABEL, SOURCES, STATE_LABEL, STATE_OFF, STATE_ON,
    SUBJECT_LABEL, TENANT_LABEL, TRUNKS_LABEL, VALIDITY_LABEL, expiry_label,
};
use yggdrasil_ui::server::{ManageError, SipTlsView, TenantTlsUse};

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, Notice, Overlay, Poll, Purpose, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::layout::{KeyHint, error_style, muted_style, ok_style, wrapped};

/// Lo stato si rilegge da solo: un controllo o un riavvio finiti compaiono
/// senza premere nulla.
const STATUS_PERIOD: Duration = Duration::from_secs(10);

const KEY_TOGGLE_ON: &str = "accendi";
const KEY_TOGGLE_OFF: &str = "spegni";
const KEY_RELOAD: &str = "ricarica ora";
const KEY_REFRESH: &str = "aggiorna";
const READING: &str = "Lettura in corso…";

#[derive(Debug, Clone)]
pub struct SipTlsPage {
    status: Option<SipTlsView>,
    error: Option<String>,
    poll: Poll,
}

impl Default for SipTlsPage {
    fn default() -> Self {
        Self::new()
    }
}

impl SipTlsPage {
    pub fn new() -> Self {
        Self {
            status: None,
            error: None,
            poll: Poll::every(STATUS_PERIOD),
        }
    }

    pub fn tick(&mut self, ctx: &Ctx) -> Vec<crate::ui::app::Action> {
        if !self.poll.due(ctx.now) {
            return Vec::new();
        }
        vec![crate::ui::app::Action::Call {
            purpose: Purpose::SipTls,
            op: Op::SipTlsGet,
        }]
    }

    pub fn refresh(&mut self) {
        self.poll.force();
    }

    pub fn on_reply(&mut self, result: Result<Value, ManageError>) {
        self.poll.done();
        match result.and_then(decode::<SipTlsView>) {
            Ok(status) => {
                self.status = Some(status);
                self.error = None;
            }
            Err(error) => self.error = Some(error.message),
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effects {
        match key.code {
            KeyCode::Char('u') => self.poll.force(),
            KeyCode::Char('a') => {
                if let Some(status) = &self.status {
                    return toggle(status);
                }
            }
            KeyCode::Char('r') => {
                if let Some(status) = &self.status {
                    if status.source.is_none() {
                        return Effects::notice(Notice::error(NO_SOURCE));
                    }
                    return Effects::command(Op::SipTlsReload, RELOADED_TOAST);
                }
            }
            _ => {}
        }
        Effects::default()
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        let mut keys = Vec::new();
        if let Some(status) = &self.status {
            keys.push((
                "a",
                if status.enabled {
                    KEY_TOGGLE_OFF
                } else {
                    KEY_TOGGLE_ON
                },
            ));
            if status.source.is_some() {
                keys.push(("r", KEY_RELOAD));
            }
        }
        keys.push(("u", KEY_REFRESH));
        keys
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = Vec::new();
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        match &self.status {
            Some(status) => status_lines(status, &mut lines),
            None if self.error.is_none() => lines.push(Line::styled(READING, muted_style())),
            None => {}
        }
        frame.render_widget(wrapped(lines), area);
    }
}

/// Accende subito (la ricarica non ferma nulla); spegne solo dopo la
/// conferma del riavvio di Asterisk. Senza fonte non si accende.
fn toggle(status: &SipTlsView) -> Effects {
    if status.enabled {
        return Effects::overlay(Overlay::Confirm(disable_confirm(&status.references)));
    }
    if status.source.is_none() {
        return Effects::notice(Notice::error(NO_SOURCE));
    }
    Effects::command(
        Op::SipTlsSet {
            enabled: true,
            restart: false,
        },
        ENABLED_TOAST,
    )
}

/// Un tenant: «acme: 3 interni, 1 telefono, 0 trunk».
pub fn use_line(row: &TenantTlsUse) -> String {
    format!(
        "{}: {} {}, {} {}, {} {}",
        row.tenant,
        row.extensions,
        EXTENSIONS_LABEL.to_lowercase(),
        row.phones,
        PHONES_LABEL.to_lowercase(),
        row.trunks,
        TRUNKS_LABEL.to_lowercase(),
    )
}

/// Conferma dello spegnimento. Con tenant che lo usano è un avviso senza
/// «spegni» (il servizio risponderebbe 409): il messaggio e un tenant per
/// riga. Senza, la conferma del riavvio di Asterisk.
pub fn disable_confirm(references: &[TenantTlsUse]) -> Confirm {
    if !references.is_empty() {
        let mut lines = vec![SIP_TLS_IN_USE.to_string(), REFERENCES_NOTE.to_string()];
        lines.extend(references.iter().map(use_line));
        return Confirm::notice(SIP_TLS_TITLE, lines);
    }
    Confirm::new(
        CONFIRM_DISABLE,
        vec![CONFIRM_RESTART.to_string()],
        CONFIRM_DISABLE_BUTTON,
        Then::Call {
            op: Box::new(Op::SipTlsSet {
                enabled: false,
                restart: true,
            }),
            done: DISABLED_TOAST.to_string(),
        },
    )
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

fn warning_style() -> Style {
    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)
}

fn labeled(label: &str, value: impl Into<String>) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label}: "), bold()),
        Span::raw(value.into()),
    ])
}

fn source_label(source: &str) -> String {
    SOURCES
        .iter()
        .find(|(value, _)| *value == source)
        .map_or_else(|| source.to_string(), |(_, label)| (*label).to_string())
}

fn status_lines(status: &SipTlsView, lines: &mut Vec<Line<'static>>) {
    lines.push(Line::styled(SIP_TLS_SUBTITLE, muted_style()));
    let (state, style) = if status.enabled {
        (STATE_ON, ok_style())
    } else {
        (STATE_OFF, muted_style())
    };
    lines.push(Line::from(vec![
        Span::styled(format!("{STATE_LABEL}: "), bold()),
        Span::styled(state, style),
    ]));
    match &status.source {
        Some(source) => lines.push(labeled(SOURCE_LABEL, source_label(source))),
        None => {
            lines.push(Line::styled(NO_SOURCE_TITLE, warning_style()));
            lines.push(Line::raw(NO_SOURCE_HELP));
        }
    }
    if status.restart_pending {
        lines.push(Line::raw(""));
        lines.push(Line::styled(RESTART_PENDING_TITLE, warning_style()));
        lines.push(Line::raw(RESTART_PENDING_TEXT));
    }
    if let Some(error) = &status.last_error {
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            format!("{LAST_ERROR_TITLE} · {}", format_restart(error.at_unix)),
            error_style(),
        ));
        lines.push(Line::styled(error.message.clone(), error_style()));
    }
    if !status.ca_bundle {
        lines.push(Line::styled(CA_BUNDLE_MISSING, warning_style()));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(CERT_TITLE, bold()));
    match &status.active {
        Some(cert) => {
            lines.push(labeled(SUBJECT_LABEL, cert.subject.clone()));
            lines.push(labeled(ISSUER_LABEL, cert.issuer.clone()));
            lines.push(labeled(SANS_LABEL, cert.sans.join(", ")));
            let expiry_style = if cert.days_left <= EXPIRY_WARN_DAYS {
                warning_style()
            } else {
                Style::new()
            };
            lines.push(Line::from(vec![
                Span::styled(format!("{VALIDITY_LABEL}: "), bold()),
                Span::raw(format!(
                    "{} – {} ",
                    format_restart(cert.not_before_unix),
                    format_restart(cert.not_after_unix)
                )),
                Span::styled(format!("({})", expiry_label(cert.days_left)), expiry_style),
            ]));
            lines.push(labeled(FINGERPRINT_LABEL, cert.short.clone()));
            lines.push(labeled(
                INSTALLED_LABEL,
                format_restart(cert.installed_unix),
            ));
        }
        None => lines.push(Line::styled(NO_CERT, muted_style())),
    }
    if let Some(next) = status.next_check_unix {
        lines.push(labeled(NEXT_CHECK_LABEL, format_restart(next)));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(REFERENCES_TITLE, bold()));
    if status.references.is_empty() {
        lines.push(Line::styled(format!("  {NO_REFERENCES}"), muted_style()));
    } else {
        lines.push(Line::styled(REFERENCES_NOTE, muted_style()));
        lines.push(Line::styled(format!("  {TENANT_LABEL}"), muted_style()));
        for row in &status.references {
            lines.push(Line::raw(format!("  {}", use_line(row))));
        }
    }
}
