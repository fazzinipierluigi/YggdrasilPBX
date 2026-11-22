//! Sezione Impostazioni: conservazione del registro chiamate, censura dei
//! nomi esterni, Paese predefinito e fuso orario del tenant, come la
//! pagina web. Con `Cdr: Scrittura` `Invio` apre il modulo (che `Invio`
//! salva) e `f` quello del fuso orario (`tenant_timezone_set`, come la sua
//! scheda nella web) e `l` quello della lingua dei messaggi di sistema
//! (`tenant_language_set`); senza, i valori sono in sola lettura.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::settings::{
    COUNTRY_HINT, MASK_HINT, RETENTION_HINT, TIMEZONE_DESCRIPTION, TIMEZONE_HINT,
};
use yggdrasil_ui::routing::TIMEZONE_SAVED;
use yggdrasil_ui::server::{
    ACCESS_DENIED, AccessLevel, INVALID_RETENTION, ManageError, TenantSettingsForm,
};

use crate::protocol::Op;
use crate::ui::app::{Action, Ctx, Effects, FormOverlay, Overlay, Purpose, Submit, decode};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style, wrapped};
use crate::ui::manage::{heading, item, permissions};

#[derive(Debug, Clone)]
pub struct SettingsView {
    settings: Option<TenantSettingsForm>,
    error: Option<String>,
    /// Fuso orario IANA, letto a parte come nella web.
    timezone: Option<String>,
    timezone_error: Option<String>,
    /// Lingua dei messaggi di sistema (`it`, `en`).
    language: Option<String>,
    language_error: Option<String>,
    load: bool,
}

impl Default for SettingsView {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsView {
    pub fn new() -> Self {
        Self {
            settings: None,
            error: None,
            timezone: None,
            timezone_error: None,
            language: None,
            language_error: None,
            load: true,
        }
    }

    pub fn tick(&mut self) -> Vec<Action> {
        if !std::mem::take(&mut self.load) {
            return Vec::new();
        }
        vec![
            Action::Call {
                purpose: Purpose::Settings,
                op: Op::TenantSettingsGet,
            },
            Action::Call {
                purpose: Purpose::Timezone,
                op: Op::TenantTimezoneGet,
            },
            Action::Call {
                purpose: Purpose::Language,
                op: Op::TenantLanguageGet,
            },
        ]
    }

    pub fn refresh(&mut self) {
        self.load = true;
    }

    pub fn on_reply(&mut self, result: Result<Value, ManageError>) {
        match result.and_then(decode::<TenantSettingsForm>) {
            Ok(settings) => {
                self.settings = Some(settings);
                self.error = None;
            }
            Err(error) => {
                if error.message == ACCESS_DENIED {
                    self.settings = None;
                }
                self.error = Some(error.message);
            }
        }
    }

    pub fn on_timezone(&mut self, result: Result<Value, ManageError>) {
        match result.and_then(decode::<String>) {
            Ok(timezone) => {
                self.timezone = Some(timezone);
                self.timezone_error = None;
            }
            Err(error) => {
                if error.message == ACCESS_DENIED {
                    self.timezone = None;
                }
                self.timezone_error = Some(error.message);
            }
        }
    }

    pub fn on_language(&mut self, result: Result<Value, ManageError>) {
        match result.and_then(decode::<String>) {
            Ok(language) => {
                self.language = Some(language);
                self.language_error = None;
            }
            Err(error) => {
                if error.message == ACCESS_DENIED {
                    self.language = None;
                }
                self.language_error = Some(error.message);
            }
        }
    }

    fn can_write(ctx: &Ctx) -> bool {
        permissions(ctx).cdr >= AccessLevel::Scrittura
    }

    pub fn handle_key(&mut self, key: KeyEvent, ctx: &Ctx) -> Effects {
        match key.code {
            KeyCode::Char('r') => {
                self.refresh();
                Effects::default()
            }
            KeyCode::Enter if Self::can_write(ctx) => match &self.settings {
                Some(settings) => Effects::overlay(Overlay::Form(FormOverlay {
                    intro: vec!["Le modifiche valgono da subito.".to_string()],
                    form: form(settings),
                    submit: Submit::Settings,
                    busy: false,
                    editor: None,
                })),
                None => Effects::default(),
            },
            KeyCode::Char('f') if Self::can_write(ctx) => match &self.timezone {
                Some(timezone) => Effects::overlay(Overlay::Form(FormOverlay {
                    intro: vec![TIMEZONE_DESCRIPTION.to_string()],
                    form: Form::new(
                        "Fuso orario",
                        vec![
                            Field::text("timezone", "Fuso orario")
                                .with_value(timezone.clone())
                                .max_chars(64)
                                .hint(TIMEZONE_HINT),
                        ],
                    ),
                    submit: Submit::Timezone,
                    busy: false,
                    editor: None,
                })),
                None => Effects::default(),
            },
            KeyCode::Char('l') if Self::can_write(ctx) => match &self.language {
                Some(language) => Effects::overlay(Overlay::Form(FormOverlay {
                    intro: vec![LANGUAGE_DESCRIPTION.to_string()],
                    form: Form::new(
                        "Lingua dei messaggi di sistema",
                        vec![
                            Field::select(
                                "language",
                                "Lingua",
                                LANGUAGES
                                    .iter()
                                    .map(|(code, name)| ((*code).to_string(), (*name).to_string()))
                                    .collect(),
                            )
                            .with_value(language.clone()),
                        ],
                    ),
                    submit: Submit::Language,
                    busy: false,
                    editor: None,
                })),
                None => Effects::default(),
            },
            _ => Effects::default(),
        }
    }

    pub fn keys(&self, ctx: &Ctx) -> Vec<KeyHint> {
        let mut keys = Vec::new();
        if Self::can_write(ctx) {
            keys.push(("Invio", "modifica"));
            keys.push(("f", "fuso orario"));
            keys.push(("l", "lingua"));
        }
        keys.push(("r", "ricarica"));
        keys
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, ctx: &Ctx) {
        let mut lines: Vec<Line> = Vec::new();
        if let Some(error) = &self.error {
            lines.push(Line::styled(error.clone(), error_style()));
            lines.push(Line::raw(""));
        }
        let Some(settings) = &self.settings else {
            if self.error.is_none() {
                lines.push(Line::styled("Lettura delle impostazioni…", muted_style()));
            }
            frame.render_widget(wrapped(lines), area);
            return;
        };
        lines.push(heading("Registro chiamate"));
        if !Self::can_write(ctx) {
            lines.push(Line::styled(
                "Impostazioni in sola lettura: per cambiarle serve il permesso di \
                 scrittura sul registro chiamate.",
                muted_style(),
            ));
        }
        lines.push(Line::raw(""));
        lines.push(item(
            "Conservazione",
            format!("{} mesi", settings.retention_months),
        ));
        lines.push(item(
            "Censura del nome degli esterni",
            if settings.mask_external_names {
                "Attiva"
            } else {
                "Non attiva"
            },
        ));
        lines.push(item("Paese predefinito", country_name(settings)));
        lines.push(Line::raw(""));
        lines.push(heading("Fuso orario"));
        lines.push(Line::styled(TIMEZONE_DESCRIPTION, muted_style()));
        if let Some(error) = &self.timezone_error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        if let Some(timezone) = &self.timezone {
            lines.push(item("Fuso orario", timezone.clone()));
        }
        lines.push(Line::raw(""));
        lines.push(heading("Lingua dei messaggi di sistema"));
        if let Some(error) = &self.language_error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        if let Some(language) = &self.language {
            lines.push(item("Lingua", language_name(language)));
        }
        frame.render_widget(wrapped(lines), area);
    }
}

const LANGUAGES: [(&str, &str); 2] = [("it", "Italiano"), ("en", "English")];
const LANGUAGE_DESCRIPTION: &str =
    "La lingua dei messaggi che Asterisk fa sentire a chi chiama e agli interni.";

fn language_name(code: &str) -> String {
    LANGUAGES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or_else(|| code.to_string(), |(_, name)| (*name).to_string())
}

/// Nome del Paese predefinito (il codice se non è nell'elenco).
fn country_name(settings: &TenantSettingsForm) -> String {
    settings
        .countries
        .iter()
        .find(|(code, _)| *code == settings.default_country)
        .map_or_else(
            || settings.default_country.clone(),
            |(_, name)| name.clone(),
        )
}

/// Modulo con i valori attuali.
fn form(settings: &TenantSettingsForm) -> Form {
    let mask = if settings.mask_external_names {
        "true"
    } else {
        "false"
    };
    Form::new(
        "Impostazioni",
        vec![
            Field::text("retention_months", "Conservazione (mesi)")
                .with_value(settings.retention_months.to_string())
                .max_chars(2)
                .hint(RETENTION_HINT),
            Field::select(
                "mask_external_names",
                "Censura nomi esterni",
                vec![
                    ("false".to_string(), "No".to_string()),
                    ("true".to_string(), "Sì".to_string()),
                ],
            )
            .with_value(mask)
            .hint(MASK_HINT),
            Field::select(
                "default_country",
                "Paese predefinito",
                settings.countries.clone(),
            )
            .with_value(settings.default_country.clone())
            .hint(COUNTRY_HINT),
        ],
    )
}

/// Operazione dai valori del modulo. Un numero di mesi che non è un numero
/// è fuori intervallo, come per la web.
pub fn op(form: &Form) -> Result<Op, ManageError> {
    let retention_months =
        form.value("retention_months")
            .trim()
            .parse()
            .map_err(|_| ManageError {
                field: Some("retention_months".to_string()),
                message: INVALID_RETENTION.to_string(),
            })?;
    Ok(Op::TenantSettingsUpdate {
        input: TenantSettingsForm {
            retention_months,
            mask_external_names: form.value("mask_external_names") == "true",
            default_country: form.value("default_country").to_string(),
            countries: Vec::new(),
        },
    })
}

pub fn done() -> String {
    "Impostazioni salvate".to_string()
}

/// Operazione del modulo del fuso orario (il servizio lo valida).
pub fn timezone_op(form: &Form) -> Op {
    Op::TenantTimezoneSet {
        timezone: form.value("timezone").trim().to_string(),
    }
}

pub fn timezone_done() -> String {
    TIMEZONE_SAVED.to_string()
}

/// Operazione del modulo della lingua.
pub fn language_op(form: &Form) -> Op {
    Op::TenantLanguageSet {
        language: form.value("language").to_string(),
    }
}

pub fn language_done() -> String {
    "Lingua dei messaggi salvata".to_string()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use crossterm::event::{KeyEventKind, KeyEventState, KeyModifiers};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use serde_json::to_value;

    use super::*;
    use crate::protocol::{Identity, Permissions};
    use crate::ui::app::STATUS_PERIOD;
    use crate::ui::poll::Poll;
    use crate::ui::shell::SystemPanel;

    /// Il menu offre le impostazioni solo con `Cdr: Scrittura`, come la
    /// web; la sezione resta comunque in sola lettura per chi ha solo
    /// `Cdr: Lettura`.
    #[test]
    fn settings_are_read_only_without_write_permission() {
        let identity = Identity::Tenant {
            tenant: "acme".into(),
            username: "mario".into(),
            permissions: Permissions {
                cdr: AccessLevel::Lettura,
                ..Permissions::default()
            },
        };
        let system = SystemPanel {
            status: None,
            error: None,
            enabled: false,
            poll: Poll::every(STATUS_PERIOD),
        };
        let ctx = Ctx {
            identity: &identity,
            now: Instant::now(),
            can_stop_service: false,
            system: &system,
        };
        let mut view = SettingsView::new();
        view.on_reply(Ok(to_value(TenantSettingsForm {
            retention_months: 12,
            mask_external_names: true,
            default_country: "IT".into(),
            countries: vec![("IT".into(), "Italia".into())],
        })
        .unwrap()));

        let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
        terminal
            .draw(|frame| view.render(frame, frame.area(), &ctx))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer[(x, y)].symbol());
            }
            out.push('\n');
        }
        assert!(out.contains("12 mesi"), "{out}");
        assert!(out.contains("Attiva"), "{out}");
        assert!(out.contains("Italia"), "{out}");
        assert!(out.contains("sola lettura"), "{out}");

        let enter = KeyEvent {
            code: KeyCode::Enter,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        };
        let effects = view.handle_key(enter, &ctx);
        assert!(effects.overlay.is_none());
        assert!(effects.actions.is_empty());
        assert!(
            !view
                .keys(&ctx)
                .iter()
                .any(|(_, label)| *label == "modifica")
        );
    }
}
