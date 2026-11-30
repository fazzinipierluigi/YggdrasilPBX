//! Sezione Registrazioni del tenant: elenco con i metadati (data, durata,
//! origine, parti della chiamata, dimensione), spazio usato, conservazione e
//! avviso sull'audio dell'avviso; dettaglio e cancellazione (con conferma).
//! Si vede con `CallRecordings: Lettura`; con `Scrittura` si cancella.
//!
//! Nessuna riproduzione né download: la TUI non porta l'audio, che sta nel
//! pannello web e nell'API REST. I numeri esterni arrivano già mascherati
//! dal server per chi non ha `PersonalData: Lettura`.
//!
//! Qui stanno anche i campi «Registra» dei moduli di rotte, code e interni
//! (e il tasto della sala): ogni salvataggio porta i valori attuali, così un
//! modulo non spegne mai la registrazione per sbaglio.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;
use serde_json::Value;

use yggdrasil_ui::call_apps::seconds_label;
use yggdrasil_ui::server::{AccessLevel, ManageError, Permissions};

use crate::protocol::{
    Identity, Op, RecordOptions, RecordOptionsView, RecordTarget, RecordingRow, RecordingsOverview,
};
use crate::ui::app::{Ctx, Effects, FormOverlay, Overlay};
use crate::ui::confirm::{Confirm, Then};
use crate::ui::destination::toggle_field;
use crate::ui::form::{Field, Form};
use crate::ui::layout::{KeyHint, error_style, muted_style};
use crate::ui::manage::{DetailKey, Kind, Opened, fit, heading, item};
use crate::ui::shell::Section;
use crate::ui::voicemail::received_label;

#[derive(Debug, Clone)]
pub struct Recordings;

/// Senza l'audio scelto l'avviso è un bip (spec §3): lo dicono la pagina e
/// ogni regola con l'avviso acceso.
pub const MISSING_ANNOUNCE_SOUND: &str = "Nessun audio dell'avviso scelto: dove l'avviso è acceso si sente un bip. Scegli l'audio dalle impostazioni delle registrazioni nel pannello web.";
/// Nota accanto all'opzione «può registrare a richiesta» (spec §2).
pub const ON_DEMAND_NOTE: &str = "Con *1 acceso, chi digita *1 verso un risponditore esterno (per esempio un menu bancario) avvia la registrazione invece di mandare le cifre.";
/// Lettura delle opzioni fallita: il modulo salva solo l'oggetto.
pub const UNAVAILABLE: &str =
    "Opzioni di registrazione non disponibili: il salvataggio non le tocca.";
const EDIT_ELSEWHERE: &str = "Le registrazioni si ascoltano e si scaricano dal pannello web o dall'API REST: la TUI mostra solo l'elenco e cancella.";
const MORE_RECORDINGS: &str =
    "Ci sono altre registrazioni oltre queste: per vederle usa i filtri del pannello web.";
const DELETE_WARNING: &str = "Il file e i dati della registrazione spariscono. Il registro chiamate non cambia. L'operazione non si può annullare.";

/// Livello dell'utente sulle registrazioni: sta nell'identità, non nei
/// permessi condivisi con il pannello.
fn recordings_level(identity: &Identity) -> AccessLevel {
    match identity {
        Identity::Tenant { recordings, .. } => *recordings,
        Identity::Platform { .. } => AccessLevel::Nessuno,
    }
}

/// «1,2 MB», con la virgola.
pub fn size_label(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let value = bytes as f64;
    let (number, unit) = if value >= KB * KB * KB {
        (value / (KB * KB * KB), "GB")
    } else if value >= KB * KB {
        (value / (KB * KB), "MB")
    } else if value >= KB {
        (value / KB, "KB")
    } else {
        return format!("{bytes} B");
    };
    format!("{number:.1} {unit}").replace('.', ",")
}

/// Descrizione dell'origine («Coda Vendite», «Tasto *1 (interno 201)»).
pub fn origin_label(origin: &Value) -> String {
    let text = |key: &str| origin.get(key).and_then(Value::as_str).unwrap_or("");
    match text("kind") {
        "inbound_route" => format!("Rotta in entrata {}", text("name")),
        "outbound_route" => format!("Rotta in uscita {}", text("name")),
        "queue" => format!("Coda {}", text("name")),
        "extension" => format!("Interno {}", text("number")),
        "on_demand" => format!("Tasto *1 (interno {})", text("extension")),
        "conference" => format!("Sala {}", text("name")),
        _ => "—".to_string(),
    }
    .trim_end()
    .to_string()
}

fn or_dash(value: &str) -> &str {
    if value.is_empty() { "—" } else { value }
}

fn row_line(row: &RecordingRow) -> Line<'static> {
    Line::raw(format!(
        "{} {} {} {} {}",
        fit(&received_label(row.started_ms), 11),
        fit(&seconds_label(u64::from(row.duration_s)), 5),
        fit(&origin_label(&row.origin), 20),
        fit(or_dash(&row.caller), 15),
        if row.missing { "mancante" } else { "" },
    ))
}

/// Il dettaglio può cancellare solo con `Scrittura`; il tasto è già
/// filtrato da `Manage`, qui basta costruire la conferma.
fn delete_confirm_for(row: &RecordingRow) -> Confirm {
    Confirm::new(
        format!(
            "Eliminare la registrazione del {}?",
            received_label(row.started_ms)
        ),
        vec![
            format!(
                "{}, durata {}, {}.",
                origin_label(&row.origin),
                seconds_label(u64::from(row.duration_s)),
                size_label(row.size_bytes)
            ),
            DELETE_WARNING.to_string(),
        ],
        "elimina",
        Then::Call {
            op: Box::new(Op::RecordingDelete { id: row.id.clone() }),
            done: "Registrazione eliminata".to_string(),
        },
    )
}

impl Kind for Recordings {
    type List = RecordingsOverview;
    type Row = RecordingRow;
    type Detail = RecordingRow;
    type Extra = ();

    const SECTION: Section = Section::Recordings;
    const EDITABLE: bool = false;
    const NOUN: (&'static str, &'static str) = ("registrazione", "registrazioni");
    const EMPTY_TITLE: &'static str = "Nessuna registrazione";
    const EMPTY_WRITE: &'static str =
        "Le registrazioni si attivano dalle opzioni «Registra» di rotte, code, interni e sale.";
    const EMPTY_READ: &'static str = "Non ci sono ancora registrazioni.";

    fn level(_permissions: &Permissions) -> AccessLevel {
        AccessLevel::Nessuno
    }

    fn access(ctx: &Ctx) -> AccessLevel {
        recordings_level(ctx.identity)
    }

    fn list_op() -> Op {
        Op::RecordingsList
    }

    fn detail_op(key: &str) -> Op {
        Op::RecordingGet {
            id: key.to_string(),
        }
    }

    fn rows(list: &RecordingsOverview) -> &[RecordingRow] {
        &list.recordings
    }

    fn visible(list: &RecordingsOverview, query: &str) -> Vec<RecordingRow> {
        let query = query.trim().to_lowercase();
        list.recordings
            .iter()
            .filter(|row| {
                query.is_empty()
                    || [
                        origin_label(&row.origin),
                        row.caller.clone(),
                        row.called.clone(),
                        row.extensions.join(" "),
                        received_label(row.started_ms),
                    ]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&query))
            })
            .cloned()
            .collect()
    }

    fn key(row: &RecordingRow) -> &str {
        &row.id
    }

    fn summary(list: &RecordingsOverview) -> Vec<Line<'static>> {
        let mut lines = vec![Line::styled(
            format!(
                "Spazio usato: {} · conservazione: {} giorni",
                size_label(list.used_bytes),
                list.retention_days
            ),
            muted_style(),
        )];
        if list.announce_sound.as_deref().is_none_or(str::is_empty) {
            lines.push(Line::styled(MISSING_ANNOUNCE_SOUND, error_style()));
        }
        if list.has_more {
            lines.push(Line::styled(MORE_RECORDINGS, muted_style()));
        }
        lines
    }

    fn header(_list: &RecordingsOverview) -> String {
        format!(
            "{} {} {} {} File",
            fit("Data UTC", 11),
            fit("Durata", 5),
            fit("Origine", 20),
            fit("Chiamante", 15),
        )
    }

    fn row_line(row: &RecordingRow, _list: &RecordingsOverview) -> Line<'static> {
        row_line(row)
    }

    fn detail_title(_key: &str) -> String {
        "Registrazione".to_string()
    }

    fn detail_lines(detail: &RecordingRow, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut lines = vec![
            item("Data (UTC)", received_label(detail.started_ms)),
            item("Durata", seconds_label(u64::from(detail.duration_s))),
            item("Dimensione", size_label(detail.size_bytes)),
            item("Origine", origin_label(&detail.origin)),
            item("Chiamante", or_dash(&detail.caller)),
            item("Chiamato", or_dash(&detail.called)),
            item(
                "Interni coinvolti",
                if detail.extensions.is_empty() {
                    "—".to_string()
                } else {
                    detail.extensions.join(", ")
                },
            ),
        ];
        if detail.missing {
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                "File mancante: il file non c'è più sul disco. Resta nell'elenco finché scade la conservazione.",
                error_style(),
            ));
        }
        lines.push(Line::raw(""));
        lines.push(heading("Ascolto e download"));
        lines.push(Line::styled(EDIT_ELSEWHERE, muted_style()));
        lines
    }

    fn detail_key(key: KeyEvent, opened: &Opened<Self>) -> Option<DetailKey> {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return None;
        }
        match key.code {
            KeyCode::Char('d') => Some(DetailKey::Effects(Box::new(Effects::overlay(
                Overlay::Confirm(delete_confirm_for(opened.detail)),
            )))),
            _ => None,
        }
    }

    fn detail_hints(_opened: &Opened<Self>) -> Vec<KeyHint> {
        vec![("d", "elimina")]
    }

    // Le registrazioni non si creano né si modificano da qui: i tre metodi
    // non sono raggiungibili (`EDITABLE` è falso).
    fn delete_confirm(_key: &str, _blockers: Option<Value>) -> Confirm {
        Confirm::notice(
            "Registrazione non eliminabile da qui",
            vec!["Apri la registrazione e premi d.".to_string()],
        )
    }

    fn new_form(_fetched: Option<Value>) -> Result<FormOverlay, ManageError> {
        Err(ManageError::general(EDIT_ELSEWHERE))
    }

    fn edit_form(_row: &RecordingRow, _fetched: Vec<Value>) -> Result<FormOverlay, ManageError> {
        Err(ManageError::general(EDIT_ELSEWHERE))
    }
}

// --- Opzioni «Registra» nei moduli di rotte, code, interni e sale ---------

/// Operazione che legge le opzioni di `target`.
pub fn options_op(target: RecordTarget, key: &str) -> Op {
    Op::RecordOptionsGet {
        target,
        key: key.to_string(),
    }
}

/// Le opzioni lette (l'ultima risposta di un modulo di modifica). Una
/// risposta che manca o non si legge: nessun campo (il modulo salva come
/// prima, le opzioni restano quelle salvate).
pub fn view(fetched: Option<Value>) -> Option<RecordOptionsView> {
    fetched.and_then(|value| serde_json::from_value(value).ok())
}

const MODES: [(&str, &str); 4] = [
    ("none", "Nessuna"),
    ("inbound", "Chiamate in entrata"),
    ("outbound", "Chiamate in uscita"),
    ("all", "Tutte le chiamate"),
];

/// Campi «Registra» di un oggetto, con i valori attuali. L'interno ha la
/// regola e «può registrare a richiesta»; gli altri l'interruttore,
/// l'avviso e l'audio dell'avviso.
pub fn fields(target: RecordTarget, view: &RecordOptionsView) -> Vec<Field> {
    let options = &view.options;
    if target == RecordTarget::Extension {
        return vec![
            Field::select(
                "record_mode",
                "Registra",
                MODES
                    .iter()
                    .map(|(value, label)| (value.to_string(), label.to_string()))
                    .collect(),
            )
            .with_value(options.mode.clone())
            .hint("Quali chiamate dell'interno si registrano; vale anche per le chiamate fra interni."),
            toggle_field(
                "record_on_demand",
                "Può registrare a richiesta",
                options.on_demand,
                ON_DEMAND_NOTE,
            ),
        ];
    }
    let mut fields = vec![toggle_field(
        "record",
        "Registra",
        options.enabled,
        "Registra la conversazione. Il permesso di vedere la rotta non dà accesso ai file.",
    )];
    if target != RecordTarget::Room {
        fields.push(toggle_field(
            "record_announce",
            "Avviso della registrazione",
            options.announce,
            "Prima di collegare la chiamata parte l'audio dell'avviso (una sola volta per chiamata).",
        ));
    }
    fields.push(
        Field::text("record_announce_sound", "Audio dell'avviso")
            .with_value(options.announce_sound.clone())
            .max_chars(64)
            .hint("Nome di un audio della libreria. Vuoto: quello del tenant."),
    );
    fields
}

/// Aggiunge in fondo al modulo di modifica i campi «Registra» con i valori
/// letti, e sopra l'avviso del bip se serve. Senza opzioni lette il modulo
/// resta com'è e il salvataggio non le tocca.
pub fn extend_overlay(
    overlay: &mut FormOverlay,
    target: RecordTarget,
    view: Option<&RecordOptionsView>,
) {
    let Some(view) = view else {
        overlay.intro.push(UNAVAILABLE.to_string());
        return;
    };
    overlay.intro.extend(intro(target, view));
    for field in fields(target, view) {
        let anchor = overlay.form.fields().last().map_or("", |last| last.name);
        overlay.form.set_after(anchor, field.name, Some(field));
    }
}

/// Riga di avviso sopra il modulo: l'avviso è acceso (o la sala registra) e
/// il tenant non ha scelto l'audio.
pub fn intro(target: RecordTarget, view: &RecordOptionsView) -> Option<String> {
    let options = &view.options;
    let on = match target {
        RecordTarget::Extension => options.mode != "none",
        RecordTarget::Room => options.enabled,
        _ => options.enabled && options.announce,
    };
    (on && view.announce_missing && options.announce_sound.is_empty())
        .then(|| MISSING_ANNOUNCE_SOUND.to_string())
}

/// Le opzioni dai campi del modulo; `None` se il modulo non le ha (non
/// lette: il salvataggio non le tocca).
pub fn read(target: RecordTarget, form: &Form) -> Option<RecordOptions> {
    let mut options = RecordOptions::default();
    if target == RecordTarget::Extension {
        form.field("record_mode")?;
        options.mode = form.value("record_mode").to_string();
        options.on_demand = form.value("record_on_demand") == "true";
        return Some(options);
    }
    form.field("record")?;
    options.enabled = form.value("record") == "true";
    if form.field("record_announce").is_some() {
        options.announce = form.value("record_announce") == "true";
    }
    options.announce_sound = form.value("record_announce_sound").trim().to_string();
    Some(options)
}

/// `op` insieme alle opzioni dei campi «Registra» del modulo (se ci
/// sono): salva l'oggetto e poi le opzioni, sempre con i valori del modulo.
pub fn with_options(op: Op, target: RecordTarget, key: &str, form: &Form) -> Op {
    match read(target, form) {
        Some(options) => Op::RecordedSave {
            save: Box::new(op),
            target,
            key: key.to_string(),
            options,
        },
        None => op,
    }
}

// --- Sala: tasto «r» nella vista dal vivo ---------------------------------

/// Righe «Registrazione» del dettaglio di una sala.
pub fn room_lines(view: Option<&RecordOptionsView>) -> Vec<Line<'static>> {
    let Some(view) = view else {
        return Vec::new();
    };
    let mut lines = vec![item(
        "Registrazione",
        if view.options.enabled {
            "accesa"
        } else {
            "spenta"
        },
    )];
    if let Some(warning) = intro(RecordTarget::Room, view) {
        lines.push(Line::styled(warning, error_style()));
    }
    lines
}

/// Operazione e avviso del tasto che accende o spegne la registrazione
/// della sala `number`: il resto delle opzioni (audio dell'avviso) resta
/// com'è.
pub fn room_toggle(number: &str, view: &RecordOptionsView) -> (Op, String) {
    let mut options = view.options.clone();
    options.enabled = !options.enabled;
    let done = if options.enabled {
        format!("Sala {number}: registrazione accesa")
    } else {
        format!("Sala {number}: registrazione spenta")
    };
    (
        Op::RecordOptionsSet {
            target: RecordTarget::Room,
            key: number.to_string(),
            options,
        },
        done,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_is_human_with_a_comma() {
        assert_eq!(size_label(512), "512 B");
        assert_eq!(size_label(1_572_864), "1,5 MB");
    }

    #[test]
    fn origin_names_the_object() {
        let origin = serde_json::json!({"kind": "queue", "id": "q", "name": "Vendite"});
        assert_eq!(origin_label(&origin), "Coda Vendite");
        let origin = serde_json::json!({"kind": "on_demand", "extension": "201"});
        assert_eq!(origin_label(&origin), "Tasto *1 (interno 201)");
    }
}
