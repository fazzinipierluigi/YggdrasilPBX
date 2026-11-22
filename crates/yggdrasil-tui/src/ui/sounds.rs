//! Sezione Audio del tenant: elenco, dettaglio con chi usa l'audio e il
//! codice per registrarlo dal telefono, voce nuova, modifica, caricamento da
//! un percorso sul server (la TUI gira sul server; niente ascolto) ed
//! eliminazione, bloccata se l'audio è in uso. Si vede con `Sounds: Elenco`
//! e si gestisce con `Sounds: Scrittura`.

use crossterm::event::KeyCode;
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::{duration_label, phone_record_instructions, sound_file_error};
use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::pages::sounds::visible_sounds;
use yggdrasil_ui::server::{AccessLevel, ManageError, Permissions, SoundRow, SoundState};

use crate::protocol::Op;
use crate::ui::app::{Ctx, Effects, FormOverlay, Overlay, Submit, decode};
use crate::ui::confirm::Confirm;
use crate::ui::destination::used_by_lines;
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, muted_style};
use crate::ui::manage::{DeleteInfo, Kind, delete_confirm, fit, form_overlay, item};
use crate::ui::shell::Section;

#[derive(Debug, Clone)]
pub struct Sounds;

const NAME_HINT: &str = "Lettere, cifre e _, al massimo 64 caratteri. Non si potrà cambiare.";
const CODE_HINT: &str = "Da 1 a 4 cifre: serve per registrare l'audio dal telefono con *77.";
const PATH_HINT: &str = "Percorso completo di un file WAV o MP3 sul server, al massimo 20 MB e 10 minuti, leggibile dall'utente yggdrasil. Non in /tmp né in /home, che il servizio non vede: per esempio /srv/audio/benvenuto.mp3.";
const PATH_MISSING: &str = "Scrivi il percorso del file sul server.";
const DELETE_DESCRIPTION: &str = "L'audio e i suoi file vengono cancellati.";
const BLOCKED_DESCRIPTION: &str = "L'audio è in uso: togli prima questi riferimenti.";
const NO_CODE: &str =
    "Dai un codice telefono all'audio per registrarlo da un interno autorizzato con *77.";

/// Che cosa salva un modulo della sezione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SoundSave {
    Create,
    Update(String),
    /// File da un percorso sul server per l'audio.
    Upload(String),
}

fn upload_form(name: &str) -> FormOverlay {
    form_overlay(
        Vec::new(),
        Form::new(
            &format!("Carica il file dell'audio {name}"),
            vec![
                Field::text("path", "Percorso sul server")
                    .max_chars(400)
                    .hint(PATH_HINT),
            ],
        ),
        Submit::Sound(SoundSave::Upload(name.to_string())),
    )
}

fn duration(row: &SoundRow) -> String {
    if row.state == SoundState::Pending {
        "—".to_string()
    } else {
        duration_label(row.duration_ms)
    }
}

impl Kind for Sounds {
    type List = Vec<SoundRow>;
    type Row = SoundRow;
    type Detail = SoundRow;
    type Extra = ();

    const SECTION: Section = Section::Sounds;
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Elenco;
    const NOUN: (&'static str, &'static str) = ("audio", "audio");
    const EMPTY_TITLE: &'static str = "Nessun audio";
    const EMPTY_WRITE: &'static str =
        "Crea il primo audio (tasto n), poi caricane il file (tasto c) o registralo dal telefono.";
    const EMPTY_READ: &'static str =
        "Non ci sono ancora audio. Chiedi a un amministratore di crearli.";

    fn level(permissions: &Permissions) -> AccessLevel {
        permissions.sounds
    }

    fn list_op() -> Op {
        Op::SoundsList
    }

    fn detail_op(key: &str) -> Op {
        Op::SoundGet {
            name: key.to_string(),
        }
    }

    fn rows(list: &Vec<SoundRow>) -> &[SoundRow] {
        list
    }

    fn visible(list: &Vec<SoundRow>, query: &str) -> Vec<SoundRow> {
        visible_sounds(list, query, Sort::from_query(None))
    }

    fn key(row: &SoundRow) -> &str {
        &row.name
    }

    fn header(_list: &Vec<SoundRow>) -> String {
        format!(
            "{} {} {} Stato",
            fit("Nome", 16),
            fit("Descrizione", 18),
            fit("Durata", 7)
        )
    }

    fn row_line(row: &SoundRow, _list: &Vec<SoundRow>) -> Line<'static> {
        Line::raw(format!(
            "{} {} {} {}",
            fit(&row.name, 16),
            fit(&row.description, 18),
            fit(&duration(row), 7),
            fit(row.state.label(), 16),
        ))
    }

    fn detail_title(key: &str) -> String {
        format!("Audio {key}")
    }

    fn detail_lines(row: &SoundRow, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![
            item("Nome", row.name.clone()),
            item("Descrizione", row.description.clone()),
            item("Stato", row.state.label()),
            item("Durata", duration(row)),
            item("Codice telefono", row.phone_code.clone()),
            Line::styled(
                if row.phone_code.is_empty() {
                    NO_CODE.to_string()
                } else {
                    phone_record_instructions(&row.phone_code)
                },
                muted_style(),
            ),
        ];
        lines.extend(used_by_lines(&row.used_by));
        lines
    }

    fn blockers_op(key: &str) -> Option<Op> {
        Some(Self::detail_op(key))
    }

    /// Senza la risposta su chi lo usa niente conferma: direbbe che nulla
    /// blocca l'eliminazione.
    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm {
        let question = format!("Eliminare l'audio {key}?");
        let row = match blockers.map(decode::<Option<SoundRow>>) {
            Some(Ok(Some(row))) => row,
            Some(Ok(None)) => {
                return Confirm::notice(question, vec![format!("L'audio {key} non esiste più.")]);
            }
            Some(Err(error)) => return Confirm::notice(question, vec![error.message]),
            None => {
                return Confirm::notice(
                    question,
                    vec!["Non è stato possibile leggere chi usa l'audio: riprova.".to_string()],
                );
            }
        };
        delete_confirm(DeleteInfo {
            question,
            description: DELETE_DESCRIPTION,
            subject: "l'audio",
            inbound: row.used_by,
            outbound: Vec::new(),
            hidden: 0,
            blocked_description: Some(BLOCKED_DESCRIPTION),
            warning: None,
            op: Op::SoundDelete {
                name: key.to_string(),
            },
            done: format!("Audio {key} eliminato"),
        })
    }

    fn new_form(_fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        Ok(form_overlay(
            vec!["Il file si carica poi dall'elenco (tasto c) o si registra dal telefono.".into()],
            Form::new(
                "Nuovo audio",
                vec![
                    Field::text("name", "Nome").max_chars(64).hint(NAME_HINT),
                    Field::text("description", "Descrizione").max_chars(200),
                    Field::text("phone_code", "Codice telefono")
                        .max_chars(4)
                        .hint(CODE_HINT),
                ],
            ),
            Submit::Sound(SoundSave::Create),
        ))
    }

    fn edit_form(row: &SoundRow, _fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        Ok(form_overlay(
            Vec::new(),
            Form::new(
                &format!("Modifica audio {}", row.name),
                vec![
                    Field::text("description", "Descrizione")
                        .with_value(row.description.clone())
                        .max_chars(200),
                    Field::text("phone_code", "Codice telefono")
                        .with_value(row.phone_code.clone())
                        .max_chars(4)
                        .hint(CODE_HINT),
                ],
            ),
            Submit::Sound(SoundSave::Update(row.name.clone())),
        ))
    }

    fn extra_key(
        code: KeyCode,
        row: &SoundRow,
        _list: &Vec<SoundRow>,
        _filtered: bool,
    ) -> Option<Effects> {
        (code == KeyCode::Char('c'))
            .then(|| Effects::overlay(Overlay::Form(upload_form(&row.name))))
    }

    fn extra_hints(_row: &SoundRow, _list: &Vec<SoundRow>, _filtered: bool) -> Vec<KeyHint> {
        vec![("c", "carica il file")]
    }
}

/// Operazione di un modulo della sezione. Il percorso si controlla qui per
/// il tipo di file; il resto lo controlla il servizio, che legge il file.
pub fn op(save: &SoundSave, form: &Form) -> Result<Op, ManageError> {
    let text = |name: &str| form.value(name).trim().to_string();
    Ok(match save {
        SoundSave::Create => Op::SoundCreate {
            name: text("name"),
            description: text("description"),
            phone_code: text("phone_code"),
        },
        SoundSave::Update(name) => Op::SoundUpdate {
            name: name.clone(),
            description: text("description"),
            phone_code: text("phone_code"),
        },
        SoundSave::Upload(name) => {
            let path = text("path");
            if path.is_empty() {
                return Err(ManageError::at("path", PATH_MISSING));
            }
            if let Some(problem) = sound_file_error(&path, 0) {
                return Err(ManageError::at("path", problem));
            }
            Op::SoundUploadPath {
                name: name.clone(),
                path,
            }
        }
    })
}

pub fn done(save: &SoundSave, form: &Form) -> String {
    match save {
        SoundSave::Create => format!("Audio {} creato", form.value("name").trim()),
        SoundSave::Update(name) => format!("Audio {name}: modifiche salvate"),
        SoundSave::Upload(name) => format!("Audio {name}: file caricato e convertito"),
    }
}
