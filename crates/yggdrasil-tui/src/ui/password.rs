//! Cambio della propria password (Fase 4, pezzo 1): sezione «Cambia
//! password» del tenant, la sola aperta quando la password è temporanea
//! (`must_change_password`). Il modulo è una finestra come gli altri; testi
//! e messaggi sono quelli condivisi di `yggdrasil_ui::users`.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;

use yggdrasil_ui::server::ManageError;
use yggdrasil_ui::users as text;

use crate::protocol::{Identity, Op, Secret};
use crate::ui::app::{Effects, FormOverlay, Overlay, Submit};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, muted_style, wrapped};
use crate::ui::manage::{form_overlay, heading};

/// Password minima (la stessa del servizio).
pub const MIN_PASSWORD_CHARS: usize = 8;

/// La sessione deve cambiare la password prima di fare altro.
pub fn must_change(identity: &Identity) -> bool {
    matches!(
        identity,
        Identity::Tenant {
            must_change_password: true,
            ..
        }
    )
}

#[derive(Debug, Clone, Default)]
pub struct PasswordView;

impl PasswordView {
    pub fn new() -> Self {
        Self
    }

    /// Il modulo da aprire (anche da solo, dopo il login limitato).
    pub fn overlay(forced: bool) -> Overlay {
        Overlay::Form(form_overlay_for(forced))
    }

    pub fn handle_key(&mut self, key: KeyEvent, forced: bool) -> Effects {
        match key.code {
            KeyCode::Enter => Effects::overlay(Self::overlay(forced)),
            _ => Effects::default(),
        }
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        vec![("Invio", "cambia password")]
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, forced: bool) {
        let description = if forced {
            text::PASSWORD_FORCED_DESCRIPTION
        } else {
            text::PASSWORD_DESCRIPTION
        };
        frame.render_widget(
            wrapped(vec![
                heading(text::PASSWORD_TITLE),
                Line::raw(description),
                Line::raw(""),
                Line::styled("Invio apre il modulo.", muted_style()),
            ]),
            area,
        );
    }
}

fn form_overlay_for(forced: bool) -> FormOverlay {
    let intro = if forced {
        text::PASSWORD_FORCED_DESCRIPTION
    } else {
        text::PASSWORD_DESCRIPTION
    };
    form_overlay(vec![intro.to_string()], form(), Submit::PasswordChange)
}

pub fn form() -> Form {
    Form::new(
        text::PASSWORD_TITLE,
        vec![
            Field::password("current_password", text::FIELD_CURRENT_PASSWORD),
            Field::password("new_password", text::FIELD_NEW_PASSWORD),
            Field::password("confirm_password", text::FIELD_CONFIRM_PASSWORD),
        ],
    )
}

/// Password scelta valida (almeno 8 caratteri) per il campo `field`.
pub fn check_password(field: &str, value: &str) -> Result<(), ManageError> {
    if value.chars().count() < MIN_PASSWORD_CHARS {
        return Err(ManageError::at(field, text::WEAK_PASSWORD));
    }
    Ok(())
}

pub fn op(form: &Form) -> Result<Op, ManageError> {
    let current = form.value("current_password");
    let new = form.value("new_password");
    if current.is_empty() {
        return Err(ManageError::at(
            "current_password",
            text::WRONG_CURRENT_PASSWORD,
        ));
    }
    check_password("new_password", new)?;
    if new == current {
        return Err(ManageError::at("new_password", text::SAME_PASSWORD));
    }
    if form.value("confirm_password") != new {
        return Err(ManageError::at("confirm_password", text::PASSWORD_MISMATCH));
    }
    Ok(Op::PasswordChange {
        current_password: Secret(current.to_string()),
        new_password: Secret(new.to_string()),
    })
}

pub fn done() -> String {
    text::PASSWORD_CHANGED.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(current: &str, new: &str, confirm: &str) -> Form {
        let mut form = form();
        for (name, value) in [
            ("current_password", current),
            ("new_password", new),
            ("confirm_password", confirm),
        ] {
            if let Some(field) = form.field_mut(name) {
                field.value = value.to_string();
            }
        }
        form
    }

    #[test]
    fn password_rules_are_checked_before_sending() {
        let weak = op(&filled("vecchia-pass", "corta", "corta")).unwrap_err();
        assert_eq!(weak, ManageError::at("new_password", text::WEAK_PASSWORD));
        let same = op(&filled("stessa-pass", "stessa-pass", "stessa-pass")).unwrap_err();
        assert_eq!(same, ManageError::at("new_password", text::SAME_PASSWORD));
        let mismatch = op(&filled("vecchia-pass", "nuova-pass", "altra-pass")).unwrap_err();
        assert_eq!(
            mismatch,
            ManageError::at("confirm_password", text::PASSWORD_MISMATCH)
        );
        assert!(matches!(
            op(&filled("vecchia-pass", "nuova-pass", "nuova-pass")),
            Ok(Op::PasswordChange { .. })
        ));
    }

    #[test]
    fn limited_session_menu_has_only_the_change_screen() {
        let identity = Identity::Tenant {
            tenant: "acme".into(),
            username: "mario".into(),
            permissions: yggdrasil_ui::server::Permissions::all(
                yggdrasil_ui::server::AccessLevel::Scrittura,
            ),
            must_change_password: true,
        };
        assert!(must_change(&identity));
        assert_eq!(
            crate::ui::shell::menu_for(&identity),
            vec![crate::ui::shell::Section::Password]
        );
    }
}
