//! Presenza nel dettaglio di un interno (Fase 4, pezzo 6, spec §13), come
//! la scheda «Presenza» della web: righe «Non disturbare» e «Stato» con
//! `Presence: Lettura`; con `Presence: Scrittura` `d` inverte il non
//! disturbare e `p` sceglie lo stato manuale. Nell'elenco degli interni la
//! colonna «DND» con `Presence: Elenco`. Mai per una postazione (il
//! servizio risponde `null`).

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::pages::presence::{
    DND_COLUMN, DND_LABEL, PRESENCE_CODES, PRESENCE_STATUSES, PRESENCE_TITLE, STATUS_LABEL,
    dnd_change_label, dnd_state_label, status_change_label, status_label,
};
use yggdrasil_ui::server::{AccessLevel, Permissions, PresenceRow, PresenceView};

use crate::protocol::Op;
use crate::ui::app::{Effects, Overlay, Submit, decode};
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, muted_style};
use crate::ui::manage::{DetailKey, fit, form_overlay, heading, item};

/// Posizione della lettura della presenza fra quelle in più del dettaglio
/// dell'interno (dopo follow-me e filtro segretaria).
pub const MORE_INDEX: usize = 2;

/// Lettura della presenza dell'interno `number`, solo con `Presence:
/// Lettura`.
pub fn op(number: &str, permissions: &Permissions) -> Option<Op> {
    (permissions.presence >= AccessLevel::Lettura).then(|| Op::PresenceGet {
        number: number.to_string(),
    })
}

/// Elenco della presenza per la colonna «DND», solo con `Presence: Elenco`.
pub fn list_op(permissions: &Permissions) -> Option<Op> {
    (permissions.presence >= AccessLevel::Elenco).then_some(Op::PresenceList)
}

/// La presenza letta (`None`: non chiesta, non arrivata, postazione).
pub fn view(more: &[Option<Value>]) -> Option<PresenceView> {
    more.get(MORE_INDEX)?
        .clone()
        .and_then(|value| decode::<Option<PresenceView>>(value).ok())
        .flatten()
}

/// Interni in non disturbare dall'elenco della presenza; `None` senza.
pub fn dnd_list(more: Option<&Value>) -> Option<Vec<String>> {
    let rows: Vec<PresenceRow> = decode(more?.clone()).ok()?;
    Some(
        rows.into_iter()
            .filter(|row| row.dnd)
            .map(|row| row.extension)
            .collect(),
    )
}

/// Intestazione della colonna, con la presenza letta.
pub fn header(more: Option<&Value>) -> Option<String> {
    dnd_list(more).map(|_| format!(" {DND_COLUMN}"))
}

/// Cella della colonna: «sì» per un interno in non disturbare.
pub fn cell(number: &str, more: Option<&Value>) -> Option<String> {
    dnd_list(more).map(|dnd| {
        let on = dnd.iter().any(|candidate| candidate == number);
        format!(" {}", fit(if on { "sì" } else { "—" }, 3))
    })
}

/// Righe della presenza nel dettaglio.
pub fn lines(view: Option<&PresenceView>, can_write: bool) -> Vec<Line<'static>> {
    let Some(view) = view else {
        return Vec::new();
    };
    let mut lines = vec![Line::raw(""), heading(PRESENCE_TITLE)];
    let mut dnd = dnd_state_label(view.dnd).to_lowercase();
    if let Some(change) = dnd_change_label(view) {
        dnd = format!("{dnd} · {}", change.to_lowercase());
    }
    lines.push(item(DND_LABEL, dnd));
    let mut status = status_label(&view.status);
    if let Some(change) = status_change_label(view) {
        status = format!("{status} · {}", change.to_lowercase());
    }
    lines.push(item(STATUS_LABEL, status));
    lines.push(Line::styled(PRESENCE_CODES, muted_style()));
    if can_write {
        // Qui `d` non elimina l'interno: lo si elimina dall'elenco.
        lines.push(Line::styled(
            "d inverte il non disturbare, p sceglie lo stato; l'interno si elimina con d dall'elenco.",
            muted_style(),
        ));
    }
    lines
}

/// Scrittura della presenza: la presenza è letta e l'utente ha `Presence:
/// Scrittura`.
pub fn writable(view: Option<&PresenceView>, permissions: &Permissions) -> bool {
    view.is_some() && permissions.presence >= AccessLevel::Scrittura
}

/// `d` e `p` con `Presence: Scrittura`; il resto a chi segue.
pub fn key(
    event: KeyEvent,
    number: &str,
    view: Option<&PresenceView>,
    permissions: &Permissions,
    cursor: Option<usize>,
) -> Option<DetailKey> {
    if !writable(view, permissions) {
        return None;
    }
    let view = view?;
    match event.code {
        KeyCode::Char('d') => {
            let dnd = !view.dnd;
            Some(DetailKey::Save {
                op: Box::new(Op::PresenceSetDnd {
                    number: number.to_string(),
                    dnd,
                }),
                done: if dnd {
                    format!("Non disturbare attivato per l'interno {number}")
                } else {
                    format!("Non disturbare disattivato per l'interno {number}")
                },
                cursor: cursor.unwrap_or(0),
            })
        }
        KeyCode::Char('p') => Some(DetailKey::Effects(Box::new(Effects::overlay(
            Overlay::Form(status_form(number, &view.status)),
        )))),
        _ => None,
    }
}

pub fn hints(view: Option<&PresenceView>, permissions: &Permissions) -> Vec<KeyHint> {
    if !writable(view, permissions) {
        return Vec::new();
    }
    vec![("d", "non disturbare"), ("p", "stato")]
}

fn status_form(number: &str, current: &str) -> crate::ui::app::FormOverlay {
    let options = PRESENCE_STATUSES
        .iter()
        .map(|(value, label)| ((*value).to_string(), (*label).to_string()))
        .collect();
    form_overlay(
        vec!["Lo stato è solo informativo: non cambia dove squillano le chiamate.".to_string()],
        Form::new(
            &format!("Stato dell'interno {number}"),
            vec![
                Field::select("status", STATUS_LABEL, options)
                    .with_value(current)
                    .hint("←→ per scegliere lo stato."),
            ],
        ),
        Submit::PresenceStatus(number.to_string()),
    )
}

/// Operazione del modulo dello stato.
pub fn status_op(number: &str, form: &Form) -> Op {
    Op::PresenceSetStatus {
        number: number.to_string(),
        status: form.value("status").to_string(),
    }
}

/// Avviso dopo il cambio dello stato.
pub fn status_done(number: &str, form: &Form) -> String {
    format!(
        "Stato dell'interno {number}: {}",
        status_label(form.value("status")).to_lowercase()
    )
}
