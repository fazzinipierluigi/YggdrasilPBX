//! Login: Tenant (vuoto = amministratore della piattaforma), Utente,
//! Password mascherata.

use crossterm::event::KeyEvent;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::text::Line;

use crate::ui::app::Action;
use crate::ui::form::{Field, Form, FormEvent};
use crate::ui::layout::{centered, muted_style, popup, render_key_line, wrapped};

#[derive(Debug, Clone)]
pub struct Login {
    form: Form,
    /// In attesa della risposta.
    busy: bool,
}

impl Login {
    /// `message`: perché si è qui (sessione scaduta, riconnessione).
    pub fn new(message: Option<String>) -> Self {
        let mut form = Form::new(
            "Accesso",
            vec![
                Field::text("tenant", "Tenant"),
                Field::text("username", "Utente"),
                Field::password("password", "Password"),
            ],
        );
        form.set_error(message);
        Self { form, busy: false }
    }

    /// Login rifiutato: messaggio in cima, password svuotata.
    pub fn fail(&mut self, message: String) {
        self.busy = false;
        self.form.set_error(Some(message));
        if let Some(password) = self.form.field_mut("password") {
            password.value.clear();
        }
        self.form.focus("password");
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Vec<Action> {
        if self.busy {
            return Vec::new();
        }
        match self.form.handle_key(key) {
            FormEvent::Submit => {
                let tenant = self.form.value("tenant").trim().to_string();
                let username = self.form.value("username").trim().to_string();
                if username.is_empty() {
                    self.form
                        .set_error(Some("Inserire il nome utente".to_string()));
                    self.form.focus("username");
                    return Vec::new();
                }
                self.busy = true;
                self.form.set_error(None);
                vec![Action::Login {
                    tenant: (!tenant.is_empty()).then_some(tenant),
                    username,
                    password: self.form.value("password").to_string(),
                }]
            }
            FormEvent::Cancel | FormEvent::None => Vec::new(),
        }
    }

    pub fn render(&self, frame: &mut Frame) {
        let [body, keys] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(frame.area());
        let area = centered(body, 64, 14);
        let inner = popup(frame, area, "Yggdrasil PBX ─ accesso");
        let [intro, fields, status] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(inner);
        frame.render_widget(
            wrapped(Line::styled(
                "Tenant vuoto: amministratore della piattaforma.",
                muted_style(),
            )),
            intro,
        );
        self.form.render(frame, fields);
        if self.busy {
            frame.render_widget(wrapped(Line::raw("Accesso in corso…")), status);
        }
        render_key_line(
            frame,
            keys,
            &[("Invio", "accedi"), ("Tab ↑↓", "campo")],
            &[("Ctrl+C", "esci")],
        );
    }
}
