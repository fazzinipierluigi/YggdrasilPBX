//! Sezione Segreteria del tenant: caselle vocali con i messaggi nuovi e
//! vecchi, e i messaggi di una casella. Si vede con `Voicemail: Elenco`; con
//! `Voicemail: Scrittura` si segna un messaggio come letto e lo si elimina
//! (con conferma).
//!
//! Nessun audio: la TUI non riproduce né scarica i messaggi. Il chiamante
//! arriva già censurato dal server per chi non ha `PersonalData: Lettura`:
//! qui si mostra com'è. Le caselle e i loro PIN si gestiscono dal pannello
//! web: la TUI non li mostra e non li accetta.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::seconds_label;
use yggdrasil_ui::server::{AccessLevel, ManageError, Permissions};

use crate::protocol::{MessageRef, Op};
use crate::ui::app::{Ctx, Effects, FormOverlay};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::layout::{KeyHint, muted_style};
use crate::ui::manage::{DetailKey, Kind, Opened, PERIOD, fit, heading, item};
use crate::ui::shell::Section;
use yggdrasil_wire::voicemail::{Folder, MessageRow, VoicemailBoxRow};

#[derive(Debug, Clone)]
pub struct Voicemail;

/// Avviso quando la casella è cambiata fra la lettura e l'azione (il
/// server risponde con un conflitto): lo stesso testo del canale locale.
pub const LIST_CHANGED: &str = "L'elenco è cambiato: aggiorna";

const EDIT_ELSEWHERE: &str =
    "Le caselle e i loro PIN si gestiscono dal pannello web: qui si leggono i messaggi.";

/// Giorno e ora (UTC) di un istante in millisecondi Unix, "25/11 09:30".
pub(crate) fn received_label(ms: i64) -> String {
    let seconds = ms.div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    // Data civile dai giorni dal 1970-01-01 (algoritmo di Hinnant).
    let z = days + 719_468;
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    format!(
        "{day:02}/{month:02} {:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60
    )
}

fn or_dash(value: Option<&str>) -> String {
    value
        .filter(|value| !value.is_empty())
        .unwrap_or("—")
        .to_string()
}

fn caller_label(message: &MessageRow) -> String {
    match (message.caller.as_deref(), message.caller_name.as_deref()) {
        (Some(number), Some(name)) if !name.is_empty() => format!("{number} ({name})"),
        (number, _) => or_dash(number),
    }
}

fn folder_label(folder: Folder) -> &'static str {
    match folder {
        Folder::Inbox => "Nuovo",
        Folder::Old => "Letto",
    }
}

fn message_line(message: &MessageRow) -> Line<'static> {
    Line::raw(format!(
        "{} {} {} {}",
        fit(folder_label(message.folder), 6),
        fit(&received_label(message.received_ms), 12),
        fit(&caller_label(message), 30),
        seconds_label(u64::from(message.duration_s)),
    ))
}

/// Il riferimento con cui si agisce sul messaggio.
fn reference(message: &MessageRow) -> MessageRef {
    MessageRef {
        folder: message.folder,
        index: message.index,
        id: message.id.clone(),
    }
}

/// Il messaggio scelto e il suo riferimento.
fn chosen<'a>(opened: &'a Opened<Voicemail>) -> Option<&'a MessageRow> {
    opened.detail.get(opened.cursor?)
}

impl Kind for Voicemail {
    type List = Vec<VoicemailBoxRow>;
    type Row = VoicemailBoxRow;
    type Detail = Vec<MessageRow>;
    type Extra = ();

    const SECTION: Section = Section::Voicemail;
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Elenco;
    /// Arrivano messaggi e si cancellano da altri: elenco e dettaglio si
    /// rileggono da soli, come la pagina web.
    const LIST_PERIOD: Option<std::time::Duration> = Some(PERIOD);
    const DETAIL_PERIOD: Option<std::time::Duration> = Some(PERIOD);
    const EDITABLE: bool = false;
    const NOUN: (&'static str, &'static str) = ("casella", "caselle");
    const EMPTY_TITLE: &'static str = "Nessuna casella vocale";
    const EMPTY_WRITE: &'static str =
        "Le caselle si attivano dal pannello web, nella scheda dell'interno.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora caselle vocali. Chiedi a un amministratore di attivarle.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.voicemail
    }

    fn list_op() -> Op {
        Op::VoicemailBoxesList
    }

    fn detail_op(key: &str) -> Op {
        Op::VoicemailMessages {
            number: key.to_string(),
        }
    }

    fn rows(list: &Vec<VoicemailBoxRow>) -> &[VoicemailBoxRow] {
        list
    }

    fn visible(list: &Vec<VoicemailBoxRow>, query: &str) -> Vec<VoicemailBoxRow> {
        let query = query.trim();
        let mut rows: Vec<VoicemailBoxRow> = list
            .iter()
            .filter(|row| row.extension.contains(query))
            .cloned()
            .collect();
        rows.sort_by(|a, b| a.extension.cmp(&b.extension));
        rows
    }

    fn key(row: &VoicemailBoxRow) -> &str {
        &row.extension
    }

    fn header(_list: &Vec<VoicemailBoxRow>) -> String {
        format!(
            "{} {} {} {}",
            fit("Interno", 10),
            fit("Stato", 12),
            fit("Nuovi", 6),
            "Vecchi"
        )
    }

    fn row_line(row: &VoicemailBoxRow, _list: &Vec<VoicemailBoxRow>) -> Line<'static> {
        Line::raw(format!(
            "{} {} {} {}",
            fit(&row.extension, 10),
            fit(if row.enabled { "Attiva" } else { "Disattivata" }, 12),
            fit(&row.new.to_string(), 6),
            row.old
        ))
    }

    fn detail_title(key: &str) -> String {
        format!("Casella {key}")
    }

    fn detail_lines(detail: &Vec<MessageRow>, _ctx: &Ctx) -> Vec<Line<'static>> {
        let new = detail
            .iter()
            .filter(|message| message.folder == Folder::Inbox)
            .count();
        let mut lines = vec![item(
            "Messaggi",
            format!("{new} nuovi, {} vecchi", detail.len() - new),
        )];
        if detail.is_empty() {
            lines.push(Line::raw("Nessun messaggio nella casella."));
        } else {
            lines.push(Line::raw(""));
            lines.push(heading("Messaggi"));
            lines.push(Line::styled(
                format!(
                    "  {} {} {} Durata",
                    fit("Stato", 6),
                    fit("Ricevuto", 12),
                    fit("Chiamante", 30)
                ),
                muted_style(),
            ));
        }
        lines
    }

    fn items(opened: &Opened<Self>) -> Vec<Line<'static>> {
        opened.detail.iter().map(message_line).collect()
    }

    fn after_items(_opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        vec![
            Line::raw(""),
            Line::styled(
                "Orari in UTC. Nessuna riproduzione da qui: l'audio è solo nel pannello web.",
                muted_style(),
            ),
        ]
    }

    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return None;
        }
        let message = chosen(opened)?;
        let number = opened.key.to_string();
        match key.code {
            KeyCode::Char('l') if message.folder == Folder::Inbox => Some(DetailKey::Save {
                op: Box::new(Op::VoicemailMarkRead {
                    number,
                    message: reference(message),
                }),
                done: "Messaggio segnato come letto".to_string(),
                cursor: opened.cursor?,
            }),
            KeyCode::Char('d') => Some(DetailKey::Effects(Box::new(Effects::overlay(
                crate::ui::app::Overlay::Confirm(Confirm::new(
                    format!("Eliminare il messaggio di {}?", caller_label(message)),
                    vec![
                        format!(
                            "Casella {number}, ricevuto {}.",
                            received_label(message.received_ms)
                        ),
                        "Il messaggio sparisce dalla casella.".to_string(),
                        "L'operazione non si può annullare.".to_string(),
                    ],
                    "elimina",
                    Then::Call {
                        op: Box::new(Op::VoicemailMessageDelete {
                            number,
                            message: reference(message),
                        }),
                        done: "Messaggio eliminato".to_string(),
                    },
                )),
            )))),
            _ => None,
        }
    }

    fn detail_hints(opened: &Opened<Self>) -> Vec<KeyHint> {
        let Some(message) = chosen(opened) else {
            return Vec::new();
        };
        let mut hints = Vec::new();
        if message.folder == Folder::Inbox {
            hints.push(("l", "segna letto"));
        }
        hints.push(("d", "elimina"));
        hints
    }

    // Le caselle si gestiscono dal pannello: i tre metodi non sono
    // raggiungibili (`EDITABLE` è falso) e rispondono comunque con il motivo.
    fn delete_confirm(_key: &str, _blockers: Option<Value>) -> Confirm {
        Confirm::notice(
            "Casella non eliminabile da qui",
            vec![EDIT_ELSEWHERE.to_string()],
        )
    }

    fn new_form(_fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        Err(ManageError::general(EDIT_ELSEWHERE))
    }

    fn edit_form(_row: &VoicemailBoxRow, _fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        Err(ManageError::general(EDIT_ELSEWHERE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn received_label_is_utc_day_and_time() {
        // 2025-11-24 16:00:00 UTC.
        assert_eq!(received_label(1_764_000_000_000), "24/11 16:00");
        assert_eq!(received_label(0), "01/01 00:00");
        // Anno bisestile: 2024-02-29 23:59:59 UTC.
        assert_eq!(received_label(1_709_251_199_000), "29/02 23:59");
    }
}
