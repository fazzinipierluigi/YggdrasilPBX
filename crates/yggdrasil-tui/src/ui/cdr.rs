//! Sezione CDR: registro delle chiamate del tenant, una pagina per volta,
//! con filtri, percorso di ogni chiamata (linea del tempo o tabella) e
//! scelta della vista salvata sull'utente, come la pagina web. I dati
//! arrivano già censurati dal servizio; frasi e colonne del percorso sono
//! quelle condivise con la web (`step_sentence`, `step_columns`).

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use serde_json::Value;

use yggdrasil_ui::pages::cdr::is_recorded;
use yggdrasil_ui::server::{
    ACCESS_DENIED, CdrPage, CdrPartyRow, CdrQuery, CdrRow, DIRECTIONS, ManageError, OUTCOMES,
    PathViewChoice, format_duration, format_offset, step_columns, step_sentence,
};

use crate::protocol::Op;
use crate::ui::app::{Action, Effects, Notice, Purpose, decode};
use crate::ui::form::{Field, Form, FormEvent};
use crate::ui::layout::{KeyHint, error_style, muted_style, wrapped};
use crate::ui::manage::{clip, fit};

/// Che cosa chiede la sezione (con [`Purpose::Cdr`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdrFetch {
    /// Pagina del registro, con il numero della richiesta: una risposta
    /// superata da una più recente si scarta.
    Search(u32),
    /// Salvataggio della vista scelta.
    SetView(PathViewChoice),
}

const NUMBER_HINT: &str = "Senza il permesso sui dati personali si cercano solo gli interni.";
const DATE_HINT: &str = "Data nel formato AAAA-MM-GG, giorno compreso.";

/// Riquadro dei filtri, aperto con `/`.
#[derive(Debug, Clone)]
struct FilterBox {
    form: Form,
    busy: bool,
}

#[derive(Debug, Clone)]
pub struct CdrView {
    /// Filtri applicati (con la pagina mostrata).
    query: CdrQuery,
    /// Filtri della richiesta in volo.
    pending: CdrQuery,
    seq: u32,
    page: Option<CdrPage>,
    view: PathViewChoice,
    error: Option<String>,
    load: bool,
    selected: usize,
    /// Chiamata col percorso aperto.
    expanded: Option<String>,
    filter: Option<FilterBox>,
}

/// Percent-encoding dei caratteri che non sono sicuri in un parametro.
fn encoded(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b':' => {
                char::from(byte).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

/// Giorni del mese `month` dell'anno `year`.
fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `AAAA-MM-GG` più `days` (0 o 1) giorni, come mezzanotte UTC in RFC 3339;
/// un valore che non è una data resta com'è (l'API lo rifiuta sul campo).
fn day_instant(value: &str, days: u32) -> String {
    let parts: Vec<&str> = value.split('-').collect();
    let parsed = match parts.as_slice() {
        [y, m, d] if y.len() == 4 && m.len() == 2 && d.len() == 2 => {
            match (y.parse::<u32>(), m.parse::<u32>(), d.parse::<u32>()) {
                (Ok(y), Ok(m), Ok(d))
                    if (1..=12).contains(&m) && (1..=days_in_month(y, m)).contains(&d) =>
                {
                    Some((y, m, d))
                }
                _ => None,
            }
        }
        _ => None,
    };
    let Some((mut year, mut month, mut day)) = parsed else {
        return value.to_string();
    };
    day += days;
    if day > days_in_month(year, month) {
        day = 1;
        month += 1;
        if month > 12 {
            month = 1;
            year += 1;
        }
    }
    format!("{year:04}-{month:02}-{day:02}T00:00:00Z")
}

/// Richiesta dell'API v1 che esporta in CSV la ricerca corrente: stessi
/// filtri della pagina (numero, date, direzione, esito), senza la pagina.
/// Le date diventano istanti RFC 3339 a mezzanotte UTC; `to` della v1 è
/// escluso, quindi il giorno dopo quello scelto.
pub fn export_command(query: &CdrQuery) -> String {
    let from = (!query.from.is_empty()).then(|| day_instant(&query.from, 0));
    let to = (!query.to.is_empty()).then(|| day_instant(&query.to, 1));
    let params: Vec<String> = [
        ("number", Some(query.number.clone())),
        ("from", from),
        ("to", to),
        ("direction", Some(query.direction.clone())),
        ("outcome", Some(query.outcome.clone())),
    ]
    .into_iter()
    .filter_map(|(name, value)| value.filter(|value| !value.is_empty()).map(|v| (name, v)))
    .map(|(name, value)| format!("{name}={}", encoded(&value)))
    .collect();
    let query = if params.is_empty() {
        String::new()
    } else {
        format!("?{}", params.join("&"))
    };
    format!("Esporta in CSV (API v1): GET /api/v1/cdr/export{query}")
}

impl Default for CdrView {
    fn default() -> Self {
        Self::new()
    }
}

impl CdrView {
    pub fn new() -> Self {
        Self {
            query: CdrQuery::default(),
            pending: CdrQuery::default(),
            seq: 0,
            page: None,
            view: PathViewChoice::default(),
            error: None,
            load: true,
            selected: 0,
            expanded: None,
            filter: None,
        }
    }

    fn request(&mut self, query: CdrQuery) -> Action {
        self.seq = self.seq.wrapping_add(1);
        self.pending = query.clone();
        Action::Call {
            purpose: Purpose::Cdr(CdrFetch::Search(self.seq)),
            op: Op::CdrSearch { query },
        }
    }

    pub fn tick(&mut self) -> Vec<Action> {
        if !std::mem::take(&mut self.load) {
            return Vec::new();
        }
        let query = self.query.clone();
        vec![self.request(query)]
    }

    pub fn refresh(&mut self) {
        self.load = true;
    }

    /// Il riquadro dei filtri riceve testo: tutti i tasti vanno a lui.
    pub fn captures_input(&self) -> bool {
        self.filter.is_some()
    }

    /// `Esc` chiude il percorso aperto.
    pub fn handles_esc(&self) -> bool {
        self.expanded.is_some()
    }

    pub fn on_reply(&mut self, fetch: CdrFetch, result: Result<Value, ManageError>) -> Effects {
        match fetch {
            CdrFetch::Search(seq) => {
                if seq != self.seq {
                    return Effects::default();
                }
                match result.and_then(decode::<CdrPage>) {
                    Ok(page) => {
                        self.query = self.pending.clone();
                        self.view = page.view;
                        self.error = None;
                        self.filter = None;
                        self.selected = 0;
                        self.expanded = None;
                        self.page = Some(page);
                    }
                    Err(error) => match &mut self.filter {
                        Some(filter) => {
                            filter.busy = false;
                            filter.form.apply_error(&error);
                        }
                        None => {
                            if error.message == ACCESS_DENIED {
                                self.page = None;
                            }
                            self.error = Some(error.message);
                        }
                    },
                }
                Effects::default()
            }
            CdrFetch::SetView(choice) => match result {
                Ok(_) => {
                    self.view = choice;
                    Effects::default()
                }
                Err(error) => Effects::notice(Notice::error(error.message)),
            },
        }
    }

    fn rows(&self) -> &[CdrRow] {
        self.page.as_ref().map_or(&[], |page| page.rows.as_slice())
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Effects {
        if self.filter.is_some() {
            return self.filter_key(key);
        }
        match key.code {
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                if self.selected + 1 < self.rows().len() {
                    self.selected += 1;
                }
            }
            KeyCode::Enter => {
                let id = self.rows().get(self.selected).map(|row| row.id.clone());
                self.expanded = match (&self.expanded, id) {
                    (Some(open), Some(id)) if *open == id => None,
                    (_, id) => id,
                };
            }
            KeyCode::Esc => self.expanded = None,
            KeyCode::Char('/') => self.open_filter(),
            KeyCode::Char('v') => {
                let choice = match self.view {
                    PathViewChoice::Timeline => PathViewChoice::Table,
                    PathViewChoice::Table => PathViewChoice::Timeline,
                };
                return Effects::actions(vec![Action::Call {
                    purpose: Purpose::Cdr(CdrFetch::SetView(choice)),
                    op: Op::CdrSetView { view: choice },
                }]);
            }
            KeyCode::PageDown => {
                if self.page.as_ref().is_some_and(|page| page.has_more) {
                    let query = CdrQuery {
                        page: self.query.page.saturating_add(1),
                        ..self.query.clone()
                    };
                    return Effects::actions(vec![self.request(query)]);
                }
            }
            KeyCode::PageUp => {
                if self.query.page > 0 {
                    let query = CdrQuery {
                        page: self.query.page - 1,
                        ..self.query.clone()
                    };
                    return Effects::actions(vec![self.request(query)]);
                }
            }
            KeyCode::Char('r') => {
                let query = self.query.clone();
                return Effects::actions(vec![self.request(query)]);
            }
            _ => {}
        }
        Effects::default()
    }

    fn open_filter(&mut self) {
        let query = &self.query;
        let choices = |all: &str, table: &[(&str, &str)]| -> Vec<(String, String)> {
            std::iter::once((String::new(), all.to_string()))
                .chain(table.iter().map(|(v, l)| (v.to_string(), l.to_string())))
                .collect()
        };
        let mut number = Field::text("number", "Numero").with_value(query.number.clone());
        if self.page.as_ref().is_some_and(|page| !page.numbers_visible) {
            number = number.hint(NUMBER_HINT);
        }
        let form = Form::new(
            "Filtri",
            vec![
                number,
                Field::text("from", "Dal")
                    .with_value(query.from.clone())
                    .hint(DATE_HINT),
                Field::text("to", "Al")
                    .with_value(query.to.clone())
                    .hint(DATE_HINT),
                Field::select("direction", "Direzione", choices("Tutte", &DIRECTIONS))
                    .with_value(query.direction.clone()),
                Field::select("outcome", "Esito", choices("Tutti", &OUTCOMES))
                    .with_value(query.outcome.clone()),
            ],
        );
        self.filter = Some(FilterBox { form, busy: false });
    }

    fn filter_key(&mut self, key: KeyEvent) -> Effects {
        let Some(filter) = &mut self.filter else {
            return Effects::default();
        };
        if filter.busy {
            return Effects::default();
        }
        match filter.form.handle_key(key) {
            FormEvent::None => Effects::default(),
            FormEvent::Cancel => {
                self.filter = None;
                Effects::default()
            }
            FormEvent::Submit => {
                filter.form.clear_errors();
                filter.busy = true;
                let form = &filter.form;
                let query = CdrQuery {
                    number: form.value("number").trim().to_string(),
                    from: form.value("from").trim().to_string(),
                    to: form.value("to").trim().to_string(),
                    direction: form.value("direction").to_string(),
                    outcome: form.value("outcome").to_string(),
                    page: 0,
                };
                Effects::actions(vec![self.request(query)])
            }
        }
    }

    pub fn keys(&self) -> Vec<KeyHint> {
        if self.filter.is_some() {
            return vec![("Invio", "cerca"), ("Tab", "campo"), ("Esc", "chiudi")];
        }
        vec![
            ("↑↓", "scegli"),
            ("Invio", "percorso"),
            ("/", "filtri"),
            ("v", "vista"),
            ("PgSu PgGiù", "pagina"),
            ("r", "ricarica"),
        ]
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        // Con un elenco già letto l'errore sta su una riga a parte e il
        // riepilogo della pagina resta.
        let stale = self.error.is_some() && self.page.is_some();
        let [top, body] = Layout::vertical([
            Constraint::Length(2 + u16::from(stale)),
            Constraint::Fill(1),
        ])
        .areas(area);
        let width = usize::from(area.width);
        let mut head: Vec<Line> = Vec::new();
        if let Some(page) = &self.page {
            head.push(Line::styled(
                clip(&self.summary(page), width),
                muted_style(),
            ));
        }
        // La TUI non scarica file: dice la richiesta dell'API v1 che esporta
        // la ricerca corrente (spec §8; Fase 4, pezzo 2, §12).
        head.push(Line::styled(
            clip(&export_command(&self.query), width),
            muted_style(),
        ));
        if let Some(error) = &self.error {
            let text = if stale {
                format!("Elenco non aggiornato: {error}")
            } else {
                error.clone()
            };
            head.push(Line::styled(clip(&text, width), error_style()));
        }
        frame.render_widget(Paragraph::new(head), top);
        if let Some(filter) = &self.filter {
            self.render_filter(frame, body, filter);
            return;
        }
        let Some(page) = &self.page else {
            if self.error.is_none() {
                frame.render_widget(
                    Paragraph::new(Line::styled("Lettura del registro…", muted_style())),
                    body,
                );
            }
            return;
        };
        if page.rows.is_empty() {
            let text = if self.query == CdrQuery::default() {
                "Le chiamate compaiono qui appena terminano."
            } else {
                "Nessuna chiamata corrisponde ai filtri."
            };
            frame.render_widget(
                wrapped(vec![
                    Line::styled(
                        "Nessuna chiamata",
                        Style::new().add_modifier(Modifier::BOLD),
                    ),
                    Line::styled(text, muted_style()),
                ]),
                body,
            );
            return;
        }
        self.render_list(frame, body, page);
    }

    fn summary(&self, page: &CdrPage) -> String {
        let view = match self.view {
            PathViewChoice::Timeline => "linea del tempo",
            PathViewChoice::Table => "tabella",
        };
        let filters = if self.query == CdrQuery::default() {
            ""
        } else {
            " · filtri attivi"
        };
        let more = if page.has_more { " · altre dopo" } else { "" };
        format!("Pagina {} · {view}{filters}{more}", page.page + 1)
    }

    fn render_filter(&self, frame: &mut Frame, area: Rect, filter: &FilterBox) {
        let hint = filter.form.focused_hint();
        let hint_rows = u16::from(hint.is_some()) * 2;
        let [fields, hint_area] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(hint_rows)]).areas(area);
        filter.form.render(frame, fields);
        if let Some(hint) = hint {
            frame.render_widget(
                wrapped(vec![
                    Line::raw(""),
                    Line::styled(hint.to_string(), muted_style()),
                ]),
                hint_area,
            );
        }
    }

    fn render_list(&self, frame: &mut Frame, area: Rect, page: &CdrPage) {
        let [header_area, list_area] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
        let cols = Columns::for_width(usize::from(area.width));
        let bold = Style::new().add_modifier(Modifier::BOLD);
        frame.render_widget(
            Paragraph::new(Line::styled(
                cols.line(
                    "  ",
                    ["Inizio", "Da", "A", "Paese", "Durata", "Reg.", "Esito"],
                ),
                bold,
            )),
            header_area,
        );
        let width = usize::from(area.width);
        let mut lines: Vec<Line> = Vec::new();
        let (mut start, mut end) = (0, 0);
        let selected = self.selected.min(page.rows.len().saturating_sub(1));
        for (index, row) in page.rows.iter().enumerate() {
            let is_selected = index == selected;
            if is_selected {
                start = lines.len();
            }
            let marker = if is_selected { "› " } else { "  " };
            let style = if is_selected {
                bold.add_modifier(Modifier::REVERSED)
            } else {
                Style::new()
            };
            let country = row.country.as_ref().map_or("—", |(code, _)| code.as_str());
            lines.push(Line::styled(
                cols.line(
                    marker,
                    [
                        row.started.chars().skip(5).collect::<String>().as_str(),
                        fit_left(&row.caller.number, cols.0[1]).as_str(),
                        fit_left(&row.callee.number, cols.0[2]).as_str(),
                        country,
                        format_duration(row.talk_ms).as_str(),
                        if is_recorded(row) { "●" } else { "" },
                        row.outcome.as_str(),
                    ],
                ),
                style,
            ));
            if self.expanded.as_deref() == Some(row.id.as_str()) {
                lines.extend(self.path_lines(row, width));
            }
            if is_selected {
                end = lines.len();
            }
        }
        // Scorre perché la chiamata scelta, con il suo percorso, resti
        // visibile.
        let height = usize::from(list_area.height);
        let offset = end.saturating_sub(height).min(start);
        let offset = u16::try_from(offset).unwrap_or(u16::MAX);
        frame.render_widget(Paragraph::new(lines).scroll((offset, 0)), list_area);
    }

    /// Righe del percorso di una chiamata aperta.
    fn path_lines(&self, row: &CdrRow, width: usize) -> Vec<Line<'static>> {
        let muted = muted_style();
        let mut lines = vec![Line::styled(
            clip(
                &format!(
                    "  Da {} a {}",
                    party_label(&row.caller),
                    party_label(&row.callee)
                ),
                width,
            ),
            muted,
        )];
        let mut facts = vec![row.direction.clone()];
        if let Some(by) = &row.answered_by {
            facts.push(format!("risposta di {by}"));
        }
        if row.incomplete {
            facts.push("percorso incompleto".to_string());
        }
        lines.push(Line::styled(
            clip(&format!("  {}", facts.join(" · ")), width),
            muted,
        ));
        match self.view {
            PathViewChoice::Timeline => {
                for step in &row.steps {
                    lines.push(Line::raw(clip(
                        &format!(
                            "  {}  {}",
                            format_offset(step.offset_ms),
                            step_sentence(step)
                        ),
                        width,
                    )));
                }
            }
            PathViewChoice::Table => {
                let table = StepColumns::for_width(width);
                lines.push(Line::styled(
                    table.line(["Tempo", "Passaggio", "Oggetto", "Esito", "Durata"]),
                    muted,
                ));
                for step in &row.steps {
                    lines.push(Line::raw(table.line(step_columns(step))));
                }
            }
        }
        lines.push(Line::raw(""));
        lines
    }
}

/// `text` in al più `width` caratteri, tagliato a sinistra con "…": di un
/// numero resta visibile la coda.
fn fit_left(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count <= width || width == 0 {
        return text.to_string();
    }
    let tail: String = text.chars().skip(count - (width - 1)).collect();
    format!("…{tail}")
}

/// Numero e, se c'è, il nome.
fn party_label(party: &CdrPartyRow) -> String {
    match &party.name {
        Some(name) => format!("{} ({name})", party.number),
        None => party.number.clone(),
    }
}

/// Larghezze delle colonne dell'elenco (`MM-GG hh:mm:ss`, due numeri,
/// Paese, durata, «registrata», esito), separate da uno spazio.
struct Columns([usize; 7]);

impl Columns {
    fn for_width(width: usize) -> Self {
        const FIXED: usize = 2 + 14 + 5 + 6 + 4 + 6;
        let rest = width.saturating_sub(FIXED);
        let outcome = (rest / 3).clamp(8, 13).min(rest);
        let from = (rest - outcome) / 2;
        let to = rest - outcome - from;
        Self([14, from, to, 5, 6, 4, outcome])
    }

    fn line<S: AsRef<str>>(&self, marker: &str, cells: [S; 7]) -> String {
        let cells: Vec<String> = cells
            .iter()
            .zip(self.0)
            .map(|(cell, width)| fit(cell.as_ref(), width))
            .collect();
        format!("{marker}{}", cells.join(" "))
            .trim_end()
            .to_string()
    }
}

/// Larghezze delle colonne della tabella dei passaggi.
struct StepColumns([usize; 5]);

impl StepColumns {
    fn for_width(width: usize) -> Self {
        // Rientro 2 e quattro spazi; Tempo, Passaggio e Durata fissi.
        const FIXED: usize = 2 + 6 + 17 + 6 + 4;
        let flexible = width.saturating_sub(FIXED);
        let outcome = (flexible * 2 / 5).min(flexible);
        Self([6, 17, flexible - outcome, outcome, 6])
    }

    fn line<S: AsRef<str>>(&self, cells: [S; 5]) -> String {
        let cells: Vec<String> = cells
            .iter()
            .zip(self.0)
            .map(|(cell, width)| fit(cell.as_ref(), width))
            .collect();
        format!("  {}", cells.join(" ")).trim_end().to_string()
    }
}
