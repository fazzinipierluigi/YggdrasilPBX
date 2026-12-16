//! Sezione Conferenze del tenant: elenco delle sale e vista dal vivo di chi
//! è in sala, che si aggiorna da sola come la vista dal vivo del parcheggio.
//! Si vede con `Conferences: Elenco`; con `Conferences: Scrittura` si
//! silenzia, riattiva ed espelle un partecipante (espelli chiede conferma) e
//! si blocca, sblocca o chiude la sala (chiudi chiede conferma).
//!
//! Il numero di chi è in sala arriva già censurato dal server per chi non ha
//! `PersonalData: Lettura`. Sale e PIN si gestiscono dal pannello web: la
//! TUI non li mostra e non li accetta. Se il runtime delle chiamate è giù i
//! comandi rispondono col messaggio del server (503).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::seconds_label;
use yggdrasil_ui::server::{AccessLevel, ManageError, Permissions};

use crate::protocol::{Op, ParticipantAction, RecordOptionsView, RecordTarget, RoomAction};
use crate::ui::app::{Ctx, Effects, FormOverlay, Overlay};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::layout::{KeyHint, muted_style};
use crate::ui::manage::{DetailKey, Kind, Opened, PERIOD, fit, heading, item};
use crate::ui::recordings;
use crate::ui::shell::Section;
use yggdrasil_wire::conferences::{ConferenceLive, ConferenceRoomView, LiveParticipant, Role};

#[derive(Debug, Clone)]
pub struct Conferences;

const EDIT_ELSEWHERE: &str =
    "Le sale e i loro PIN si gestiscono dal pannello web: qui si comanda la sala dal vivo.";

fn role_label(role: Role) -> &'static str {
    match role {
        Role::Admin => "Moderatore",
        Role::User => "Partecipante",
    }
}

fn caller_label(participant: &LiveParticipant) -> String {
    participant
        .caller
        .as_deref()
        .filter(|caller| !caller.is_empty())
        .unwrap_or("—")
        .to_string()
}

fn participant_line(participant: &LiveParticipant) -> Line<'static> {
    Line::raw(format!(
        "{} {} {} {}",
        fit(&caller_label(participant), 20),
        fit(role_label(participant.role), 13),
        fit(
            if participant.muted {
                "Silenziato"
            } else {
                "Attivo"
            },
            11
        ),
        seconds_label(participant.joined_s)
    ))
}

/// Opzioni di registrazione lette con il dettaglio.
fn record_view(opened: &Opened<Conferences>) -> Option<RecordOptionsView> {
    recordings::view(opened.more.first()?.clone())
}

/// Il partecipante scelto.
fn chosen<'a>(opened: &'a Opened<Conferences>) -> Option<&'a LiveParticipant> {
    opened.detail.participants.get(opened.cursor?)
}

fn participant_op(opened: &Opened<Conferences>, action: ParticipantAction) -> Option<Op> {
    Some(Op::ConferenceParticipant {
        number: opened.key.to_string(),
        channel: chosen(opened)?.channel.clone(),
        action,
    })
}

fn room_op(opened: &Opened<Conferences>, action: RoomAction) -> Op {
    Op::ConferenceRoomAction {
        number: opened.key.to_string(),
        action,
    }
}

fn save(op: Op, done: &str, cursor: usize) -> DetailKey {
    DetailKey::Save {
        op: Box::new(op),
        done: done.to_string(),
        cursor,
    }
}

fn confirm(title: String, lines: Vec<&str>, yes: &'static str, op: Op, done: String) -> DetailKey {
    DetailKey::Effects(Box::new(Effects::overlay(Overlay::Confirm(Confirm::new(
        title,
        lines.into_iter().map(str::to_string).collect(),
        yes,
        Then::Call {
            op: Box::new(op),
            done,
        },
    )))))
}

impl Kind for Conferences {
    type List = Vec<ConferenceRoomView>;
    type Row = ConferenceRoomView;
    type Detail = ConferenceLive;
    type Extra = ();

    const SECTION: Section = Section::Conferences;
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Elenco;
    /// Chi entra e chi esce cambia: come la pagina web, ogni pochi secondi.
    const DETAIL_PERIOD: Option<std::time::Duration> = Some(PERIOD);
    const EDITABLE: bool = false;
    const NOUN: (&'static str, &'static str) = ("sala", "sale");
    const EMPTY_TITLE: &'static str = "Nessuna sala di conferenza";
    const EMPTY_WRITE: &'static str = "Le sale si creano dal pannello web.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora sale di conferenza. Chiedi a un amministratore di crearle.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.conferences
    }

    fn list_op() -> Op {
        Op::ConferenceRoomsList
    }

    fn detail_op(key: &str) -> Op {
        Op::ConferenceLive {
            number: key.to_string(),
        }
    }

    fn rows(list: &Vec<ConferenceRoomView>) -> &[ConferenceRoomView] {
        list
    }

    fn visible(list: &Vec<ConferenceRoomView>, query: &str) -> Vec<ConferenceRoomView> {
        let query = query.trim().to_lowercase();
        let mut rows: Vec<ConferenceRoomView> = list
            .iter()
            .filter(|room| {
                room.number.contains(&query) || room.name.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();
        rows.sort_by(|a, b| a.number.cmp(&b.number));
        rows
    }

    fn key(row: &ConferenceRoomView) -> &str {
        &row.number
    }

    fn header(_list: &Vec<ConferenceRoomView>) -> String {
        format!(
            "{} {} {} Note",
            fit("Numero", 8),
            fit("Nome", 20),
            fit("Posti", 6)
        )
    }

    fn row_line(row: &ConferenceRoomView, _list: &Vec<ConferenceRoomView>) -> Line<'static> {
        let mut notes = Vec::new();
        if row.wait_for_admin {
            notes.push("attende il moderatore");
        }
        if row.muted_on_join {
            notes.push("muto all'ingresso");
        }
        Line::raw(format!(
            "{} {} {} {}",
            fit(&row.number, 8),
            fit(&row.name, 20),
            fit(&row.max_members.to_string(), 6),
            notes.join(", ")
        ))
    }

    fn detail_title(key: &str) -> String {
        format!("Sala {key}")
    }

    fn detail_lines(detail: &ConferenceLive, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![
            item("Nome", detail.name.clone()),
            item("Stato", if detail.locked { "bloccata" } else { "aperta" }),
            item("In sala", detail.participants.len().to_string()),
        ];
        if detail.participants.is_empty() {
            lines.push(Line::raw("Nessuno è in sala."));
        } else {
            lines.push(Line::raw(""));
            lines.push(heading("Partecipanti"));
            lines.push(Line::styled(
                format!(
                    "  {} {} {} In sala da",
                    fit("Numero", 20),
                    fit("Ruolo", 13),
                    fit("Microfono", 11)
                ),
                muted_style(),
            ));
        }
        lines
    }

    fn more_ops(key: &str) -> Vec<Op> {
        vec![recordings::options_op(RecordTarget::Room, key)]
    }

    fn extra_lines(opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        recordings::room_lines(record_view(opened).as_ref())
    }

    fn items(opened: &Opened<Self>) -> Vec<Line<'static>> {
        opened
            .detail
            .participants
            .iter()
            .map(participant_line)
            .collect()
    }

    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return None;
        }
        let number = opened.key;
        match (key.code, chosen(opened)) {
            (KeyCode::Char('m'), Some(participant)) if !participant.muted => Some(save(
                participant_op(opened, ParticipantAction::Mute)?,
                "Partecipante silenziato",
                opened.cursor?,
            )),
            (KeyCode::Char('u'), Some(participant)) if participant.muted => Some(save(
                participant_op(opened, ParticipantAction::Unmute)?,
                "Partecipante riattivato",
                opened.cursor?,
            )),
            (KeyCode::Char('x'), Some(participant)) => Some(confirm(
                format!(
                    "Espellere {} dalla sala {number}?",
                    caller_label(participant)
                ),
                vec!["Il partecipante esce dalla conferenza e la sua chiamata finisce."],
                "espelli",
                participant_op(opened, ParticipantAction::Kick)?,
                "Partecipante espulso".to_string(),
            )),
            (KeyCode::Char('b'), _) => {
                let (action, done) = if opened.detail.locked {
                    (RoomAction::Unlock, "Sala sbloccata")
                } else {
                    (RoomAction::Lock, "Sala bloccata")
                };
                Some(save(
                    room_op(opened, action),
                    done,
                    opened.cursor.unwrap_or(0),
                ))
            }
            (KeyCode::Char('r'), _) => {
                let view = record_view(opened)?;
                let (op, done) = recordings::room_toggle(number, &view);
                Some(save(op, &done, opened.cursor.unwrap_or(0)))
            }
            (KeyCode::Char('c'), _) => Some(confirm(
                format!("Chiudere la sala {number}?"),
                vec![
                    "Tutti i partecipanti escono dalla conferenza.",
                    "L'operazione non si può annullare.",
                ],
                "chiudi",
                room_op(opened, RoomAction::End),
                format!("Sala {number} chiusa"),
            )),
            _ => None,
        }
    }

    fn detail_hints(opened: &Opened<Self>) -> Vec<KeyHint> {
        let mut hints = Vec::new();
        if let Some(participant) = chosen(opened) {
            hints.push(if participant.muted {
                ("u", "riattiva")
            } else {
                ("m", "silenzia")
            });
            hints.push(("x", "espelli"));
        }
        hints.push((
            "b",
            if opened.detail.locked {
                "sblocca"
            } else {
                "blocca"
            },
        ));
        if let Some(view) = record_view(opened) {
            hints.push((
                "r",
                if view.options.enabled {
                    "spegni registrazione"
                } else {
                    "registra"
                },
            ));
        }
        hints.push(("c", "chiudi sala"));
        hints
    }

    // Le sale si gestiscono dal pannello: i tre metodi non sono
    // raggiungibili (`EDITABLE` è falso) e rispondono comunque con il motivo.
    fn delete_confirm(_key: &str, _blockers: Option<Value>) -> Confirm {
        Confirm::notice(
            "Sala non eliminabile da qui",
            vec![EDIT_ELSEWHERE.to_string()],
        )
    }

    fn new_form(_fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        Err(ManageError::general(EDIT_ELSEWHERE))
    }

    fn edit_form(
        _row: &ConferenceRoomView,
        _fetched: Vec<Value>,
    ) -> Result<FormOverlay, ManageError> {
        Err(ManageError::general(EDIT_ELSEWHERE))
    }
}
