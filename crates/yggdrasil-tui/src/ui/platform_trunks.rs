//! Sezione Trunk IP della piattaforma: richieste in attesa (approva,
//! rifiuta), approvati (revoca) e rifiutati (approva), con conferme.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::dashboard::format_restart;
use yggdrasil_ui::pages::platform_trunks::{platform_notice, visible_platform_trunks};
use yggdrasil_ui::server::{IpApproval, MAX_REASON_CHARS, PlatformTrunkRow, PlatformTrunkTarget};

use crate::protocol::{ManageError, Op};
use crate::ui::app::{Action, Ctx, Effects, FormOverlay, Overlay, Poll, Purpose, Submit, decode};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style, wrapped};

const GROUPS: [(IpApproval, &str, &str); 3] = [
    (
        IpApproval::Pending,
        "Richieste in attesa",
        "Nessuna richiesta in attesa",
    ),
    (IpApproval::Approved, "Approvati", "Nessun trunk approvato"),
    (IpApproval::Rejected, "Rifiutati", "Nessun trunk rifiutato"),
];

/// Avviso dell'esito come nella pagina web.
pub fn outcome(kind: &str, target: &PlatformTrunkTarget) -> String {
    platform_notice(
        Some(kind.to_string()),
        Some(target.tenant.clone()),
        Some(target.name.clone()),
    )
    .unwrap_or_else(|| format!("Trunk {} di {} {kind}", target.name, target.tenant))
}

fn target(row: &PlatformTrunkRow) -> PlatformTrunkTarget {
    PlatformTrunkTarget {
        tenant: row.tenant.clone(),
        name: row.name.clone(),
        host: row.host.clone(),
        port: row.port.to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct TrunksView {
    rows: Option<Vec<PlatformTrunkRow>>,
    error: Option<String>,
    poll: Poll,
    selected: usize,
}

impl Default for TrunksView {
    fn default() -> Self {
        Self::new()
    }
}

impl TrunksView {
    pub fn new() -> Self {
        Self {
            rows: None,
            error: None,
            poll: Poll::once(),
            selected: 0,
        }
    }

    /// Righe nell'ordine a video: attesa, approvati, rifiutati.
    fn ordered(&self) -> Vec<PlatformTrunkRow> {
        let rows = self.rows.as_deref().unwrap_or_default();
        GROUPS
            .iter()
            .flat_map(|(approval, _, _)| visible_platform_trunks(rows, "", *approval))
            .collect()
    }

    fn current(&self) -> Option<PlatformTrunkRow> {
        self.ordered().get(self.selected).cloned()
    }

    pub fn tick(&mut self, ctx: &Ctx) -> Vec<Action> {
        if !self.poll.due(ctx.now) {
            return Vec::new();
        }
        vec![Action::Call {
            purpose: Purpose::PlatformTrunks,
            op: Op::PlatformIpTrunks,
        }]
    }

    pub fn refresh(&mut self) {
        self.poll.force();
    }

    pub fn on_reply(&mut self, result: Result<Value, ManageError>) {
        self.poll.done();
        match result.and_then(decode::<Vec<PlatformTrunkRow>>) {
            Ok(rows) => {
                self.rows = Some(rows);
                self.error = None;
                let len = self.ordered().len();
                self.selected = self.selected.min(len.saturating_sub(1));
            }
            Err(error) => self.error = Some(error.message),
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effects {
        let len = self.ordered().len();
        match key.code {
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down if self.selected + 1 < len => self.selected += 1,
            KeyCode::Char('u') => self.poll.force(),
            KeyCode::Char('a') => {
                if let Some(row) = self.current()
                    && row.approval != IpApproval::Approved
                {
                    return Effects::overlay(Overlay::Confirm(approve_confirm(&row)));
                }
            }
            KeyCode::Char('r') => {
                if let Some(row) = self.current()
                    && row.approval == IpApproval::Pending
                {
                    return Effects::overlay(reason_form(&row, false));
                }
            }
            KeyCode::Char('v') => {
                if let Some(row) = self.current()
                    && row.approval == IpApproval::Approved
                {
                    return Effects::overlay(reason_form(&row, true));
                }
            }
            _ => {}
        }
        Effects::default()
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        let mut keys = vec![("↑↓", "scegli")];
        match self.current().map(|row| row.approval) {
            Some(IpApproval::Pending) => {
                keys.push(("a", "approva"));
                keys.push(("r", "rifiuta"));
            }
            Some(IpApproval::Approved) => keys.push(("v", "revoca")),
            Some(IpApproval::Rejected) => keys.push(("a", "approva")),
            None => {}
        }
        keys.push(("u", "aggiorna"));
        keys
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        let mut lines: Vec<Line> = Vec::new();
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        let Some(rows) = &self.rows else {
            if self.error.is_none() {
                lines.push(Line::styled("Lettura dei trunk…", muted_style()));
            }
            frame.render_widget(wrapped(lines), area);
            return;
        };
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let mut index = 0usize;
        let mut selected_line = 0usize;
        for (approval, title, empty) in GROUPS {
            let group = visible_platform_trunks(rows, "", approval);
            if !lines.is_empty() {
                lines.push(Line::raw(""));
            }
            lines.push(Line::styled(format!("{title} ({})", group.len()), bold));
            if group.is_empty() {
                lines.push(Line::styled(format!("  {empty}"), muted_style()));
            }
            for row in group {
                let selected = index == self.selected;
                if selected {
                    selected_line = lines.len();
                }
                let pointer = if selected { "›" } else { " " };
                let style = if selected {
                    Style::new().add_modifier(Modifier::REVERSED)
                } else {
                    Style::new()
                };
                lines.push(Line::styled(
                    format!(
                        "{pointer} {}/{}  {}  {}:{}",
                        row.tenant, row.name, row.display_name, row.host, row.port,
                    ),
                    style,
                ));
                lines.push(Line::styled(
                    format!("    Creato il {}", format_restart(row.created_unix)),
                    muted_style(),
                ));
                if approval == IpApproval::Rejected {
                    let reason = row
                        .reason
                        .clone()
                        .unwrap_or_else(|| "Nessun motivo indicato".to_string());
                    lines.push(Line::styled(format!("    Motivo: {reason}"), muted_style()));
                }
                if !row.holders.is_empty() {
                    lines.push(Line::styled(
                        format!("    Host già usato da: {}", row.holders.join(", ")),
                        error_style(),
                    ));
                }
                index += 1;
            }
        }
        // Scorre perché la riga scelta resti visibile.
        let height = usize::from(area.height).max(1);
        let skip = (selected_line + 2).saturating_sub(height);
        let lines: Vec<Line> = lines.into_iter().skip(skip).collect();
        frame.render_widget(wrapped(lines), area);
    }
}

/// "Approva", o la spiegazione se l'host è già occupato.
fn approve_confirm(row: &PlatformTrunkRow) -> Confirm {
    let question = format!("Approvare il trunk {} di {}?", row.name, row.tenant);
    if !row.holders.is_empty() {
        let mut lines = vec![format!(
            "Non si può approvare: l'host {} è già usato da questi trunk attivi. Due trunk non possono condividere l'host se uno dei due è per indirizzo IP: revoca o fai cambiare prima quei trunk.",
            row.host
        )];
        lines.extend(row.holders.iter().map(|holder| format!("  • {holder}")));
        return Confirm::notice(question, lines);
    }
    let target = target(row);
    Confirm::new(
        question,
        vec![format!(
            "Il centralino accetterà come chiamate del tenant {} quelle che arrivano da {}:{}, senza password, e le rotte del tenant potranno usare il trunk. Approva solo se l'indirizzo è davvero quello del provider del tenant.",
            row.tenant, row.host, row.port
        )],
        "approva",
        Then::Call {
            done: outcome("approvato", &target),
            op: Box::new(Op::PlatformTrunkApprove { target }),
        },
    )
}

/// Rifiuto o revoca con il motivo facoltativo.
fn reason_form(row: &PlatformTrunkRow, revoke: bool) -> Overlay {
    let target = target(row);
    let (title, intro, submit) = if revoke {
        (
            format!(
                "Revocare l'approvazione del trunk {} di {}?",
                row.name, row.tenant
            ),
            "Il trunk esce subito dalla configurazione: le chiamate in arrivo dal suo host non sono più accettate e le rotte che lo usano smettono di instradare. Il tenant lo vedrà rifiutato e potrà chiedere una nuova verifica.",
            Submit::RevokeTrunk(target),
        )
    } else {
        (
            format!("Rifiutare il trunk {} di {}?", row.name, row.tenant),
            "Il trunk resta fuori dalla configurazione: non riceve né invia chiamate. Il tenant vedrà il rifiuto nella pagina del trunk e potrà correggerlo e chiedere una nuova verifica.",
            Submit::RejectTrunk(target),
        )
    };
    Overlay::Form(FormOverlay {
        intro: vec![
            intro.to_string(),
            format!(
                "Motivo facoltativo: il tenant lo leggerà nella pagina del trunk. Al massimo {MAX_REASON_CHARS} caratteri."
            ),
        ],
        form: Form::new(
            &title,
            vec![Field::text("reason", "Motivo").max_chars(MAX_REASON_CHARS)],
        ),
        submit,
        busy: false,
        editor: None,
    })
}
