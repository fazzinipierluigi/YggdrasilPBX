//! Sezione Stato: stato di Asterisk e MongoDB, conteggi della dashboard;
//! per la piattaforma avvio e arresto di Asterisk e arresto del servizio.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use yggdrasil_ui::pages::dashboard::{
    PLATFORM_CALLS_DETAIL, TENANT_CALLS_DETAIL, asterisk_state_label, extensions_detail,
    health_label, last_restart_label, mongo_label, platform_trunks_detail, routes_detail,
    trunks_detail,
};
use yggdrasil_ui::server::{
    ACCESS_DENIED, AsteriskState, CallsSnapshot, Counted, PlatformCounts, TenantCounts,
};

use crate::protocol::{ManageError, Op};
use crate::service::ServiceAction;
use crate::ui::app::{Action, Ctx, Effects, Overlay, Poll, Purpose, STATUS_PERIOD, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::layout::{KeyHint, error_style, muted_style, status_spans, wrapped};

#[derive(Debug, Clone)]
enum Counts {
    Platform(PlatformCounts),
    Tenant(TenantCounts),
}

#[derive(Debug, Clone)]
pub struct StatusView {
    counts: Option<Counts>,
    error: Option<String>,
    poll: Poll,
    /// Conteggio per la conferma d'arresto già chiesto: `s` non ne chiede
    /// un altro (né apre una seconda conferma).
    stop_pending: bool,
}

impl Default for StatusView {
    fn default() -> Self {
        Self::new()
    }
}

impl StatusView {
    pub fn new() -> Self {
        Self {
            counts: None,
            error: None,
            poll: Poll::every(STATUS_PERIOD),
            stop_pending: false,
        }
    }

    pub fn tick(&mut self, ctx: &Ctx) -> Vec<Action> {
        if !self.poll.due(ctx.now) {
            return Vec::new();
        }
        let op = if ctx.platform() {
            Op::PlatformDashboardCounts
        } else {
            Op::TenantDashboardCounts
        };
        vec![Action::Call {
            purpose: Purpose::DashboardCounts,
            op,
        }]
    }

    pub fn stop_count_done(&mut self) {
        self.stop_pending = false;
    }

    pub fn refresh(&mut self) {
        self.poll.force();
    }

    pub fn on_counts(&mut self, result: Result<Value, ManageError>, ctx: &Ctx) {
        self.poll.done();
        let counts = result.and_then(|value| {
            if ctx.platform() {
                decode::<PlatformCounts>(value).map(Counts::Platform)
            } else {
                decode::<TenantCounts>(value).map(Counts::Tenant)
            }
        });
        match counts {
            Ok(counts) => {
                self.counts = Some(counts);
                self.error = None;
            }
            Err(error) => {
                if error.message == ACCESS_DENIED {
                    self.poll.stop();
                    self.counts = None;
                }
                self.error = Some(error.message);
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, ctx: &Ctx) -> Effects {
        let platform = ctx.platform();
        match key.code {
            KeyCode::Char('s') if platform && !self.stop_pending => {
                self.stop_pending = true;
                Effects::actions(vec![Action::Call {
                    purpose: Purpose::StopCount,
                    op: Op::PlatformActiveCalls,
                }])
            }
            KeyCode::Char('a') if platform => Effects::overlay(Overlay::Confirm(Confirm::new(
                "Avviare Asterisk?",
                vec!["Il supervisore avvia Asterisk e le chiamate tornano possibili.".to_string()],
                "avvia",
                Then::Call {
                    op: Box::new(Op::AsteriskStart),
                    done: "Avvio di Asterisk richiesto".to_string(),
                },
            ))),
            KeyCode::Char('S') if platform && ctx.can_stop_service => {
                Effects::overlay(Overlay::Confirm(Confirm::new(
                    "Arrestare il servizio Yggdrasil?",
                    vec![
                        "Si fermano Yggdrasil e Asterisk: tutte le chiamate in corso vengono interrotte e la UI web non risponde.".to_string(),
                        "La TUI torna alla schermata del servizio fermo, da cui si può riavviare.".to_string(),
                    ],
                    "arresta",
                    Then::Service(ServiceAction::Stop),
                )))
            }
            KeyCode::Char('u') => {
                self.poll.force();
                Effects::default()
            }
            _ => Effects::default(),
        }
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, ctx: &Ctx) {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let mut lines: Vec<Line> = Vec::new();
        if let Some(error) = &ctx.system.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        match &ctx.system.status {
            Some(status) => {
                let asterisk = &status.asterisk;
                let (label, ok) = asterisk_state_label(&asterisk.state);
                let mut spans = vec![Span::styled("Asterisk   ", bold)];
                spans.extend(status_spans(label, ok));
                lines.push(Line::from(spans));
                if asterisk.state == AsteriskState::Running {
                    lines.push(Line::raw(format!(
                        "  Verifica ARI: {}",
                        health_label(asterisk.last_health_ok)
                    )));
                }
                lines.push(Line::raw(format!(
                    "  Ultimo riavvio: {}",
                    last_restart_label(asterisk.last_restart_unix)
                )));
                lines.push(Line::raw(format!("  Riavvii: {}", asterisk.restarts)));
                let mut spans = vec![Span::styled("MongoDB    ", bold)];
                spans.extend(status_spans(
                    mongo_label(status.mongo_ok),
                    Some(status.mongo_ok),
                ));
                lines.push(Line::from(spans));
            }
            None if ctx.system.enabled => {
                lines.push(Line::styled("Lettura dello stato…", muted_style()));
            }
            None => {}
        }
        lines.push(Line::raw(""));
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        match &self.counts {
            Some(Counts::Platform(counts)) => {
                let trunks = match counts.ip_trunks {
                    Counted::Known(trunks) => tile(
                        trunks.pending.to_string(),
                        Some(platform_trunks_detail(&trunks)),
                    ),
                    Counted::Unavailable => unavailable(),
                };
                lines.push(count_line("Richieste di trunk IP", trunks));
                lines.push(count_line(
                    "Chiamate in corso",
                    calls_tile(counts.calls, PLATFORM_CALLS_DETAIL),
                ));
            }
            Some(Counts::Tenant(counts)) => {
                if let Some(counted) = counts.extensions {
                    let text = match counted {
                        Counted::Known(c) => tile(c.total.to_string(), Some(extensions_detail(&c))),
                        Counted::Unavailable => unavailable(),
                    };
                    lines.push(count_line("Interni", text));
                }
                if let Some(counted) = counts.queues {
                    let text = match counted {
                        Counted::Known(c) => tile(c.to_string(), None),
                        Counted::Unavailable => unavailable(),
                    };
                    lines.push(count_line("Code", text));
                }
                if let Some(counted) = counts.trunks {
                    let text = match counted {
                        Counted::Known(c) => tile(c.total.to_string(), trunks_detail(&c)),
                        Counted::Unavailable => unavailable(),
                    };
                    lines.push(count_line("Trunk", text));
                }
                if let Some(counted) = counts.routes {
                    let text = match counted {
                        Counted::Known(c) => tile(
                            (c.outbound + c.inbound).to_string(),
                            Some(routes_detail(&c)),
                        ),
                        Counted::Unavailable => unavailable(),
                    };
                    lines.push(count_line("Rotte", text));
                }
                if let Some(counted) = counts.calls {
                    lines.push(count_line(
                        "Chiamate in corso",
                        calls_tile(counted, TENANT_CALLS_DETAIL),
                    ));
                }
            }
            None => {}
        }
        frame.render_widget(wrapped(lines), area);
    }
}

fn tile(value: String, detail: Option<String>) -> String {
    match detail {
        Some(detail) => format!("{value} · {detail}"),
        None => value,
    }
}

fn unavailable() -> String {
    "Non disponibile".to_string()
}

fn calls_tile(counted: Counted<u32>, detail: &str) -> String {
    match counted {
        Counted::Known(count) => tile(count.to_string(), Some(detail.to_string())),
        Counted::Unavailable => unavailable(),
    }
}

fn count_line(title: &str, text: String) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("{title}: "),
            Style::new().add_modifier(Modifier::BOLD),
        ),
        Span::raw(text),
    ])
}

pub fn keys(ctx: &Ctx) -> Vec<KeyHint> {
    let mut keys = Vec::new();
    if ctx.platform() {
        keys.push(("s", "arresta Asterisk"));
        keys.push(("a", "avvia Asterisk"));
        if ctx.can_stop_service {
            keys.push(("S", "arresta servizio"));
        }
    }
    keys.push(("u", "aggiorna"));
    keys
}

/// Conferma d'arresto di Asterisk con le chiamate che verranno interrotte.
pub fn stop_confirm(snapshot: &CallsSnapshot) -> Confirm {
    let calls = if snapshot.available {
        format!(
            "Chiamate attive che verranno interrotte: {}",
            snapshot.calls.len()
        )
    } else {
        "Chiamate attive non disponibili: Asterisk non risponde.".to_string()
    };
    Confirm::new(
        "Arrestare Asterisk?",
        vec![
            calls,
            "Asterisk resta fermo finché non lo si avvia di nuovo (tasto a); Yggdrasil resta acceso."
                .to_string(),
        ],
        "arresta",
        Then::Call {
            op: Box::new(Op::AsteriskStop),
            done: "Arresto di Asterisk richiesto".to_string(),
        },
    )
}
