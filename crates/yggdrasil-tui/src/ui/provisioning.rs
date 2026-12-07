//! Sezione Provisioning della piattaforma (Fase 3, pezzo 1): URL pubblico,
//! host SIP e HTTP in chiaro, come la pagina web. Attivare l'HTTP in chiaro
//! chiede una conferma con l'avviso del pannello.
//!
//! Sotto c'è la sezione TFTP (Fase 3, pezzo 5): stato del listener,
//! accensione e porta, con la guida per reindirizzare la 69.
//!
//! Dalla TUI non c'è IP: l'audit di piattaforma parte senza. Testi,
//! etichette e validazioni sono quelli di `yggdrasil_ui::phones`.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde::Deserialize;
use serde_json::Value;
use yggdrasil_ui::pages::dashboard::format_restart;

use yggdrasil_ui::backup::{NO, YES};
use yggdrasil_ui::phones::{
    ALLOW_PLAIN_HTTP, HOW_TO_CONNECT, LISTENER_ERROR, MULTI_ADDRESS_NOTE, NOT_CONFIGURED,
    PLAIN_HTTP_LABEL, PLAIN_HTTP_WARNING, PLATFORM_SAVED, PLATFORM_TITLE, PORT_69_TITLE,
    PUBLIC_URL_LABEL, READING, SIP_HOST_LABEL, TFTP_DESCRIPTION, TFTP_ENABLE_LABEL,
    TFTP_ERROR_TITLE, TFTP_NO_ENCRYPTED_NOTE, TFTP_PORT_HINT, TFTP_PORT_LABEL, TFTP_REFUSED_LABEL,
    TFTP_SAVED, TFTP_SINCE_LABEL, TFTP_STATE_LABEL, TFTP_TITLE, TFTP_TRANSFERS_LABEL,
    TOKEN_IN_LAN_NOTE, listener_label, parse_tftp_port, port_69_help,
};
use yggdrasil_ui::server::{ManageError, PlatformProvisioningForm, TftpSettingsView};

use crate::protocol::Op;
use crate::ui::app::{Action, Effects, FormOverlay, Overlay, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style, ok_style, wrapped};
use crate::ui::manage::form_overlay;
use crate::ui::poll::Poll;

/// Risposta di `PlatformProvisioningGet`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PlatformItem {
    #[serde(default)]
    pub public_url: Option<String>,
    #[serde(default)]
    pub sip_host: Option<String>,
    #[serde(default)]
    pub allow_plain_http: bool,
}

#[derive(Debug, Clone)]
pub struct ProvisioningView {
    item: Option<PlatformItem>,
    error: Option<String>,
    tftp: Option<TftpSettingsView>,
    tftp_error: Option<String>,
    poll: Poll,
}

impl Default for ProvisioningView {
    fn default() -> Self {
        Self::new()
    }
}

impl ProvisioningView {
    pub fn new() -> Self {
        Self {
            item: None,
            error: None,
            tftp: None,
            tftp_error: None,
            poll: Poll::once(),
        }
    }

    pub fn tick(&mut self) -> Vec<Action> {
        if !self.poll.due(std::time::Instant::now()) {
            return Vec::new();
        }
        vec![
            Action::Call {
                purpose: Purpose::Provisioning,
                op: Op::PlatformProvisioningGet,
            },
            Action::Call {
                purpose: Purpose::Tftp,
                op: Op::TftpGet,
            },
        ]
    }

    pub fn refresh(&mut self) {
        self.poll.force();
    }

    pub fn on_reply(&mut self, result: Result<Value, ManageError>) {
        self.poll.done();
        match result.and_then(decode::<PlatformItem>) {
            Ok(item) => {
                self.item = Some(item);
                self.error = None;
            }
            Err(error) => self.error = Some(error.message),
        }
    }

    pub fn on_tftp_reply(&mut self, result: Result<Value, ManageError>) {
        match result.and_then(decode::<TftpSettingsView>) {
            Ok(view) => {
                self.tftp = Some(view);
                self.tftp_error = None;
            }
            Err(error) => self.tftp_error = Some(error.message),
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effects {
        match key.code {
            KeyCode::Char('u') => {
                self.poll.force();
                Effects::default()
            }
            KeyCode::Char('m') => self.item.as_ref().map_or_else(Effects::default, |item| {
                Effects::overlay(Overlay::Form(form(item)))
            }),
            KeyCode::Char('t') => self.tftp.as_ref().map_or_else(Effects::default, |tftp| {
                Effects::overlay(Overlay::Form(tftp_form(tftp)))
            }),
            _ => Effects::default(),
        }
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        vec![("m", "modifica"), ("t", "TFTP"), ("u", "aggiorna")]
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = vec![Line::styled(
            PLATFORM_TITLE,
            Style::new().add_modifier(Modifier::BOLD),
        )];
        lines.push(Line::raw(""));
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        match &self.item {
            Some(item) => {
                if item.public_url.is_none() {
                    lines.push(Line::styled(
                        NOT_CONFIGURED,
                        Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                    ));
                    lines.push(Line::raw(""));
                }
                let none = || "—".to_string();
                lines.push(Line::raw(format!(
                    "{PUBLIC_URL_LABEL}: {}",
                    item.public_url.clone().unwrap_or_else(none)
                )));
                lines.push(Line::raw(format!(
                    "{SIP_HOST_LABEL}: {}",
                    item.sip_host.clone().unwrap_or_else(none)
                )));
                lines.push(Line::raw(format!(
                    "{PLAIN_HTTP_LABEL}: {}",
                    if item.allow_plain_http { YES } else { NO }
                )));
                lines.push(Line::raw(""));
                lines.push(Line::styled(HOW_TO_CONNECT, muted_style()));
            }
            None if self.error.is_none() => {
                lines.push(Line::styled(READING, muted_style()));
            }
            None => {}
        }
        lines.push(Line::raw(""));
        tftp_lines(self.tftp.as_ref(), self.tftp_error.as_deref(), &mut lines);
        frame.render_widget(wrapped(lines), area);
    }
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

/// Sezione TFTP: stato del listener, contatori, note e guida della 69.
fn tftp_lines(
    tftp: Option<&TftpSettingsView>,
    error: Option<&str>,
    lines: &mut Vec<Line<'static>>,
) {
    lines.push(Line::styled(TFTP_TITLE, bold()));
    lines.push(Line::styled(TFTP_DESCRIPTION, muted_style()));
    if let Some(error) = error {
        lines.push(Line::styled(error.to_string(), error_style()));
    }
    let Some(tftp) = tftp else {
        if error.is_none() {
            lines.push(Line::styled(READING, muted_style()));
        }
        return;
    };
    let status = &tftp.status;
    let label = listener_label(status);
    let style = if status.listening {
        ok_style()
    } else if status.error.is_some() {
        error_style()
    } else {
        muted_style()
    };
    lines.push(Line::from(vec![
        Span::styled(format!("{TFTP_STATE_LABEL}: "), bold()),
        Span::styled(label, style),
    ]));
    lines.push(Line::raw(format!("{TFTP_PORT_LABEL}: {}", tftp.port)));
    if let Some(since) = status.since_unix.filter(|_| status.listening) {
        lines.push(Line::raw(format!(
            "{TFTP_SINCE_LABEL}: {}",
            format_restart(since)
        )));
    }
    if tftp.enabled {
        lines.push(Line::raw(format!(
            "{TFTP_TRANSFERS_LABEL}: {}",
            status.transfers
        )));
        lines.push(Line::raw(format!(
            "{TFTP_REFUSED_LABEL}: {}",
            status.refused_untrusted
        )));
    }
    if let Some(error) = &status.error {
        lines.push(Line::styled(
            format!("{TFTP_ERROR_TITLE} ({LISTENER_ERROR})"),
            error_style(),
        ));
        lines.push(Line::styled(error.clone(), error_style()));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(PORT_69_TITLE, bold()));
    for line in port_69_help(tftp.port).lines() {
        lines.push(Line::raw(line.to_string()));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(TOKEN_IN_LAN_NOTE, muted_style()));
    lines.push(Line::styled(TFTP_NO_ENCRYPTED_NOTE, muted_style()));
    lines.push(Line::styled(MULTI_ADDRESS_NOTE, muted_style()));
}

fn tftp_form(tftp: &TftpSettingsView) -> FormOverlay {
    let form = Form::new(
        TFTP_TITLE,
        vec![
            Field::select(
                "enabled",
                TFTP_ENABLE_LABEL,
                vec![("false".into(), NO.into()), ("true".into(), YES.into())],
            )
            .with_value(tftp.enabled.to_string()),
            Field::text("port", TFTP_PORT_LABEL).with_value(tftp.port.to_string()),
        ],
    );
    form_overlay(vec![TFTP_PORT_HINT.to_string()], form, Submit::Tftp)
}

/// Operazione dal modulo del TFTP, con la convalida e i messaggi del
/// pannello (la porta vuota tiene quella corrente).
pub fn tftp_op(form: &Form) -> Result<Op, ManageError> {
    let port = match form.value("port").trim() {
        "" => None,
        text => Some(parse_tftp_port(text).map_err(|message| ManageError::at("port", message))?),
    };
    Ok(Op::TftpSet {
        enabled: form.value("enabled") == "true",
        port,
    })
}

pub fn tftp_done() -> String {
    TFTP_SAVED.to_string()
}

fn form(item: &PlatformItem) -> FormOverlay {
    let form = Form::new(
        PLATFORM_TITLE,
        vec![
            Field::text("public_url", PUBLIC_URL_LABEL)
                .with_value(item.public_url.clone().unwrap_or_default()),
            Field::text("sip_host", SIP_HOST_LABEL)
                .with_value(item.sip_host.clone().unwrap_or_default()),
            Field::select(
                "allow_plain_http",
                PLAIN_HTTP_LABEL,
                vec![("false".into(), NO.into()), ("true".into(), YES.into())],
            )
            .with_value(item.allow_plain_http.to_string()),
        ],
    );
    form_overlay(Vec::new(), form, Submit::PlatformProvisioning)
}

pub fn op(form: &Form) -> Op {
    Op::PlatformProvisioningSet {
        input: PlatformProvisioningForm {
            public_url: form.value("public_url").trim().to_string(),
            sip_host: form.value("sip_host").trim().to_string(),
            allow_plain_http: form.value("allow_plain_http").to_string(),
        },
    }
}

/// Salvataggio con l'HTTP in chiaro attivo: prima si rilegge dal server
/// com'è adesso (non dal modulo, che può essere vecchio), per chiedere la
/// conferma se era spento.
pub fn plain_http_check(op: &Op) -> Option<Op> {
    match op {
        Op::PlatformProvisioningSet { input } if input.allow_plain_http == "true" => {
            Some(Op::PlatformProvisioningGet)
        }
        _ => None,
    }
}

/// L'HTTP in chiaro è già attivo sul server (risposta di
/// [`plain_http_check`]).
pub fn plain_http_on(result: Result<Value, ManageError>) -> Result<bool, ManageError> {
    result
        .and_then(decode::<PlatformItem>)
        .map(|item| item.allow_plain_http)
}

/// Conferma, con l'avviso del pannello, dell'HTTP in chiaro che sul server
/// era spento.
pub fn confirm(op: &Op) -> Confirm {
    Confirm::new(
        PLAIN_HTTP_LABEL,
        vec![PLAIN_HTTP_WARNING.to_string()],
        ALLOW_PLAIN_HTTP,
        Then::Call {
            op: Box::new(op.clone()),
            done: done(),
        },
    )
}

pub fn done() -> String {
    PLATFORM_SAVED.to_string()
}
