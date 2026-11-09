//! Parti comuni delle sezioni di gestione del tenant (interni, code, trunk,
//! rotte), con il comportamento delle pagine web: elenco con ricerca e
//! stato vuoto, dettaglio (solo con `Lettura`), moduli di creazione e
//! modifica e conferma d'eliminazione con i blocchi (solo con
//! `Scrittura`). Ogni sezione descrive i propri dati con un [`Kind`].

use std::cell::Cell;
use std::fmt;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde::de::DeserializeOwned;
use serde_json::Value;

use yggdrasil_ui::pages::manage::{
    DELETE_IRREVERSIBLE, POLL_SECONDS, default_blocked_description, hidden_routes_label,
    shown_label,
};
use yggdrasil_ui::server::{
    ACCESS_DENIED, AccessLevel, Permissions, RegistrationState, RouteTrunkState,
};

use crate::protocol::{Identity, ManageError, Op};
use crate::ui::app::{Action, Ctx, Effects, FormOverlay, Notice, Overlay, Poll, Purpose, decode};
use crate::ui::classes::Classes;
use crate::ui::confirm::{Confirm, Then};
use crate::ui::extensions::Extensions;
use crate::ui::form::{Form, wrapped_rows};
use crate::ui::inbound_routes::InboundRoutes;
use crate::ui::layout::{KeyHint, error_style, muted_style, status_spans, wrapped};
use crate::ui::outbound_routes::OutboundRoutes;
use crate::ui::queues::Queues;
use crate::ui::shell::Section;
use crate::ui::trunks::Trunks;

/// Cadenza degli elenchi e dei dettagli che si aggiornano da soli (come le
/// pagine web).
pub const PERIOD: Duration = Duration::from_secs(POLL_SECONDS);

/// Che cosa chiede una sezione di gestione (con [`Purpose::Manage`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    List,
    /// Dettaglio, con il numero dell'apertura: la risposta per un dettaglio
    /// già chiuso (o per un altro elemento) si scarta.
    Detail(u32),
    /// Blocchi dell'eliminazione, per la conferma.
    Blockers,
    /// Dati del modulo di creazione.
    NewForm,
    /// Dati del modulo di modifica.
    EditForm,
    /// Dati di un modulo aperto dal dettaglio (chi far entrare in una
    /// postazione).
    DetailForm,
}

/// Creazione o modifica (con la chiave dell'elemento) di un modulo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Save {
    Create,
    Update(String),
}

/// Permessi della sessione (nessuno per la piattaforma, che non ha queste
/// sezioni).
pub fn permissions(ctx: &Ctx) -> Permissions {
    match ctx.identity {
        Identity::Tenant { permissions, .. } => *permissions,
        Identity::Platform { .. } => Permissions::default(),
    }
}

/// `text` in esattamente `width` caratteri: tagliato con "…" o completato
/// con spazi (per caratteri, mai a metà di uno).
pub fn fit(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count <= width {
        let mut out = text.to_string();
        out.extend(std::iter::repeat_n(' ', width - count));
        return out;
    }
    if width == 0 {
        return String::new();
    }
    let mut out: String = text.chars().take(width - 1).collect();
    out.push('…');
    out
}

/// `text` tagliato con "…" oltre `width` caratteri (senza spazi in coda).
pub fn clip(text: &str, width: usize) -> String {
    fit(text, width).trim_end().to_string()
}

/// Pallino e stato di registrazione in `width` colonne (0: senza
/// allineare).
pub fn registration_spans(state: RegistrationState, width: usize) -> Vec<Span<'static>> {
    let ok = match state {
        RegistrationState::Registered => Some(true),
        RegistrationState::NotRegistered => Some(false),
        RegistrationState::Unknown | RegistrationState::Unavailable => None,
    };
    let mut spans = status_spans(state.label(), ok);
    if width == 0 {
        return spans;
    }
    if let Some(label) = spans.get_mut(1) {
        *label = Span::raw(fit(&format!(" {}", state.label()), width.saturating_sub(1)));
    }
    spans
}

/// Riga "Etichetta: valore" del dettaglio.
pub fn item(label: &str, value: impl Into<String>) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label}: "), muted_style()),
        Span::raw(value.into()),
    ])
}

/// Titolo in grassetto di un gruppo del dettaglio.
pub fn heading(text: &str) -> Line<'static> {
    Line::styled(text.to_string(), Style::new().add_modifier(Modifier::BOLD))
}

/// Testo dei blocchi e della conferma d'eliminazione.
pub struct DeleteInfo {
    /// "Eliminare l'interno 100?".
    pub question: String,
    /// Conseguenze dell'eliminazione.
    pub description: &'static str,
    /// "l'interno": per la spiegazione predefinita del blocco.
    pub subject: &'static str,
    /// Rotte in entrata che bloccano.
    pub inbound: Vec<String>,
    /// Rotte in uscita che bloccano (per un trunk).
    pub outbound: Vec<String>,
    /// Rotte che bloccano ma che l'utente non vede.
    pub hidden: u32,
    /// Spiegazione del blocco al posto di quella predefinita.
    pub blocked_description: Option<&'static str>,
    /// Avviso che non blocca (code di cui l'interno è membro).
    pub warning: Option<String>,
    pub op: Op,
    /// Avviso dopo l'eliminazione riuscita.
    pub done: String,
}

/// Conferma d'eliminazione come il dialogo della web: con blocchi solo
/// "Chiudi" e l'elenco delle rotte (o quante sono, se non si vedono).
pub fn delete_confirm(info: DeleteInfo) -> Confirm {
    let blocked = !info.inbound.is_empty() || !info.outbound.is_empty() || info.hidden > 0;
    if blocked {
        let both = !info.outbound.is_empty();
        let mut lines = vec![
            info.blocked_description
                .map_or_else(|| default_blocked_description(info.subject), str::to_string),
        ];
        let kind = |label: &str| {
            if both {
                format!(" ({label})")
            } else {
                String::new()
            }
        };
        lines.extend(
            info.outbound
                .iter()
                .map(|route| format!("  • {route}{}", kind("in uscita"))),
        );
        lines.extend(
            info.inbound
                .iter()
                .map(|route| format!("  • {route}{}", kind("in entrata"))),
        );
        if info.hidden > 0 {
            lines.push(format!(
                "  • {}: chiedi a chi gestisce le rotte",
                hidden_routes_label(info.hidden)
            ));
        }
        return Confirm::notice(info.question, lines);
    }
    let mut lines = vec![
        info.description.to_string(),
        DELETE_IRREVERSIBLE.to_string(),
    ];
    lines.extend(info.warning);
    Confirm::new(
        info.question,
        lines,
        "elimina",
        Then::Call {
            op: Box::new(info.op),
            done: info.done,
        },
    )
}

/// Modulo in una finestra, da inviare con `submit`.
pub fn form_overlay(intro: Vec<String>, form: Form, submit: crate::ui::app::Submit) -> FormOverlay {
    FormOverlay {
        intro,
        form,
        submit,
        busy: false,
    }
}

/// Una sezione di gestione: tipi delle risposte, operazioni, testi e
/// disegno delle righe.
pub trait Kind: Clone + fmt::Debug {
    type List: Clone + fmt::Debug + DeserializeOwned;
    type Row: Clone + fmt::Debug;
    type Detail: Clone + fmt::Debug + DeserializeOwned;

    const SECTION: Section;
    /// L'elenco si aggiorna da solo (stato di registrazione).
    const LIST_PERIOD: Option<Duration> = None;
    /// Il dettaglio si aggiorna da solo.
    const DETAIL_PERIOD: Option<Duration> = None;
    /// Nome al singolare e al plurale ("interno", "interni").
    const NOUN: (&'static str, &'static str);
    /// "Nessun interno".
    const EMPTY_TITLE: &'static str;
    /// Stato vuoto per chi può creare e per chi no.
    const EMPTY_WRITE: &'static str;
    const EMPTY_READ: &'static str;

    fn level(permissions: &Permissions) -> AccessLevel;
    /// Livello che apre il dettaglio (le classi si vedono con `Elenco`).
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Lettura;
    fn list_op() -> Op;
    fn detail_op(key: &str) -> Op;
    fn rows(list: &Self::List) -> &[Self::Row];
    /// Righe che corrispondono alla ricerca, nell'ordine a video.
    fn visible(list: &Self::List, query: &str) -> Vec<Self::Row>;
    fn key(row: &Self::Row) -> &str;
    /// Righe fra il conteggio e la tabella (registrati, avvisi).
    fn summary(_list: &Self::List) -> Vec<Line<'static>> {
        Vec::new()
    }
    /// Intestazione delle colonne.
    fn header(list: &Self::List) -> String;
    /// Una riga della tabella, senza il segno della riga scelta.
    fn row_line(row: &Self::Row, list: &Self::List) -> Line<'static>;
    /// "Interno 100".
    fn detail_title(key: &str) -> String;
    fn detail_lines(detail: &Self::Detail, ctx: &Ctx) -> Vec<Line<'static>>;
    /// Operazione dei blocchi dell'eliminazione, se ce ne sono.
    fn blockers_op(_key: &str) -> Option<Op> {
        None
    }
    /// Conferma d'eliminazione; `blockers` è la risposta dei blocchi (o
    /// `None`: non chiesti o non letti, il server rifiuta comunque
    /// un'eliminazione bloccata).
    fn delete_confirm(key: &str, blockers: Option<Value>) -> Confirm;
    /// Dati da chiedere prima del modulo di creazione.
    fn new_fetch() -> Option<Op> {
        None
    }
    fn new_form(fetched: Option<Value>) -> Result<FormOverlay, ManageError>;
    /// Dati da chiedere prima del modulo di modifica: le risposte arrivano
    /// a [`Kind::edit_form`] nello stesso ordine.
    fn edit_fetch(_key: &str) -> Vec<Op> {
        Vec::new()
    }
    fn edit_form(row: &Self::Row, fetched: Vec<Value>) -> Result<FormOverlay, ManageError>;
    /// Tasti propri della sezione sulla riga scelta (solo con `Scrittura`);
    /// `filtered`: è attiva una ricerca (l'elenco a video non è completo).
    fn extra_key(
        _code: KeyCode,
        _row: &Self::Row,
        _list: &Self::List,
        _filtered: bool,
    ) -> Option<Effects> {
        None
    }
    fn extra_hints(_row: &Self::Row, _list: &Self::List, _filtered: bool) -> Vec<KeyHint> {
        Vec::new()
    }
    /// Tasti del dettaglio letto, per l'elemento `key` (solo con
    /// `Scrittura`).
    fn detail_key(_code: KeyCode, _key: &str, _detail: &Self::Detail) -> Option<DetailKey> {
        None
    }
    fn detail_hints(_detail: &Self::Detail) -> Vec<KeyHint> {
        Vec::new()
    }
    /// Risposta della richiesta di un [`DetailKey::Fetch`].
    fn detail_fetched(_key: &str, _detail: &Self::Detail, _fetched: Value) -> Effects {
        Effects::default()
    }
}

/// Esito di un tasto del dettaglio.
pub enum DetailKey {
    Effects(Box<Effects>),
    /// Dati da chiedere prima di proseguire (con [`Kind::detail_fetched`]).
    Fetch(Box<Op>),
}

/// Richiesta in attesa di risposta (dati di un modulo o blocchi), un tasto
/// alla volta.
#[derive(Debug, Clone)]
struct Pending {
    fetch: Fetch,
    key: String,
    /// Risposte attese in tutto e risposte arrivate, in ordine.
    expected: usize,
    got: Vec<Value>,
    /// Una risposta è stata un errore: le altre attese si scartano (la
    /// richiesta resta finché non sono arrivate tutte, così non contano
    /// per una richiesta nuova).
    failed: usize,
}

impl Pending {
    fn new(fetch: Fetch, key: String, expected: usize) -> Self {
        Self {
            fetch,
            key,
            expected,
            got: Vec::new(),
            failed: 0,
        }
    }

    fn received(&self) -> usize {
        self.got.len() + self.failed
    }
}

#[derive(Debug, Clone)]
struct Detail<K: Kind> {
    /// Numero dell'apertura, nelle richieste.
    id: u32,
    key: String,
    data: Option<K::Detail>,
    error: Option<String>,
    poll: Poll,
    /// Righe scorse (il dettaglio può essere più alto dell'area).
    scroll: u16,
    /// Righe che si possono scorrere, dall'ultimo disegno: l'ultima riga
    /// resta in fondo all'area.
    max_scroll: Cell<u16>,
}

/// Stato di una sezione di gestione.
#[derive(Debug, Clone)]
pub struct Manage<K: Kind> {
    list: Option<K::List>,
    error: Option<String>,
    poll: Poll,
    query: String,
    searching: bool,
    selected: usize,
    /// Chiave da scegliere di nuovo quando arriva l'elenco (dopo uno
    /// spostamento).
    follow: Option<String>,
    detail: Option<Detail<K>>,
    /// Dati di un modulo o blocchi chiesti, con la chiave: un tasto alla
    /// volta.
    pending: Option<Pending>,
    /// Numero della prossima apertura di un dettaglio.
    next_detail: u32,
}

impl<K: Kind> Default for Manage<K> {
    fn default() -> Self {
        Self::new()
    }
}

/// Righe al più scorse in un dettaglio.
const MAX_SCROLL: u16 = 200;

fn poll_for(period: Option<Duration>) -> Poll {
    period.map_or_else(Poll::once, Poll::every)
}

impl<K: Kind> Manage<K> {
    pub fn new() -> Self {
        Self {
            list: None,
            error: None,
            poll: poll_for(K::LIST_PERIOD),
            query: String::new(),
            searching: false,
            selected: 0,
            follow: None,
            detail: None,
            pending: None,
            next_detail: 0,
        }
    }

    fn call(fetch: Fetch, op: Op) -> Action {
        Action::Call {
            purpose: Purpose::Manage(K::SECTION, fetch),
            op,
        }
    }

    fn visible(&self) -> Vec<K::Row> {
        self.list
            .as_ref()
            .map(|list| K::visible(list, &self.query))
            .unwrap_or_default()
    }

    fn row_by_key(&self, key: &str) -> Option<K::Row> {
        self.list
            .as_ref()
            .and_then(|list| K::rows(list).iter().find(|row| K::key(row) == key).cloned())
    }

    /// Riga su cui agiscono i tasti: quella del dettaglio aperto o quella
    /// scelta nell'elenco.
    fn current(&self) -> Option<K::Row> {
        match &self.detail {
            Some(detail) => self.row_by_key(&detail.key),
            None => self.visible().get(self.selected).cloned(),
        }
    }

    pub fn tick(&mut self, ctx: &Ctx) -> Vec<Action> {
        let mut actions = Vec::new();
        if self.poll.due(ctx.now) {
            actions.push(Self::call(Fetch::List, K::list_op()));
        }
        if let Some(detail) = &mut self.detail
            && detail.poll.due(ctx.now)
        {
            actions.push(Self::call(
                Fetch::Detail(detail.id),
                K::detail_op(&detail.key),
            ));
        }
        actions
    }

    pub fn refresh(&mut self) {
        self.poll.force();
        if let Some(detail) = &mut self.detail {
            detail.poll.force();
        }
    }

    /// Ricerca in corso: i tasti sono testo.
    pub fn captures_input(&self) -> bool {
        self.searching
    }

    /// `Esc` serve alla sezione (chiude il dettaglio o la ricerca).
    pub fn handles_esc(&self) -> bool {
        self.searching || self.detail.is_some() || !self.query.is_empty()
    }

    pub fn handle_key(&mut self, key: KeyEvent, ctx: &Ctx) -> Effects {
        if self.searching {
            match key.code {
                KeyCode::Char(c) => {
                    self.query.push(c);
                    self.selected = 0;
                }
                KeyCode::Backspace => {
                    self.query.pop();
                    self.selected = 0;
                }
                KeyCode::Enter => self.searching = false,
                KeyCode::Esc => {
                    self.searching = false;
                    self.query.clear();
                    self.selected = 0;
                }
                _ => {}
            }
            return Effects::default();
        }
        let level = K::level(&permissions(ctx));
        let can_read = level >= K::DETAIL_LEVEL;
        let can_write = level >= AccessLevel::Scrittura;
        match key.code {
            KeyCode::Esc if self.detail.is_some() => {
                self.detail = None;
                return Effects::default();
            }
            KeyCode::Esc if !self.query.is_empty() => {
                self.query.clear();
                self.selected = 0;
                return Effects::default();
            }
            _ => {}
        }
        if let Some(detail) = &mut self.detail {
            match key.code {
                KeyCode::Up => {
                    detail.scroll = detail.scroll.saturating_sub(1);
                    return Effects::default();
                }
                KeyCode::Down => {
                    detail.scroll = detail.scroll.saturating_add(1).min(detail.max_scroll.get());
                    return Effects::default();
                }
                _ => {}
            }
            if can_write
                && let Some(data) = &detail.data
                && let Some(outcome) = K::detail_key(key.code, &detail.key, data)
            {
                return match outcome {
                    DetailKey::Effects(effects) => *effects,
                    DetailKey::Fetch(op) => {
                        let op = *op;
                        if self.pending.is_some() {
                            return Effects::default();
                        }
                        self.pending = Some(Pending::new(Fetch::DetailForm, detail.key.clone(), 1));
                        Effects::actions(vec![Self::call(Fetch::DetailForm, op)])
                    }
                };
            }
        }
        if self.detail.is_none() {
            let len = self.visible().len();
            match key.code {
                KeyCode::Up => {
                    self.selected = self.selected.saturating_sub(1);
                    return Effects::default();
                }
                KeyCode::Down => {
                    if self.selected + 1 < len {
                        self.selected += 1;
                    }
                    return Effects::default();
                }
                KeyCode::Char('/') => {
                    self.searching = true;
                    return Effects::default();
                }
                KeyCode::Enter if can_read => {
                    let Some(row) = self.current() else {
                        return Effects::default();
                    };
                    let id = self.next_detail;
                    self.next_detail = self.next_detail.wrapping_add(1);
                    self.detail = Some(Detail {
                        id,
                        key: K::key(&row).to_string(),
                        data: None,
                        error: None,
                        poll: poll_for(K::DETAIL_PERIOD),
                        scroll: 0,
                        max_scroll: Cell::new(MAX_SCROLL),
                    });
                    return Effects::actions(self.tick(ctx));
                }
                KeyCode::Char('n') if can_write => return self.open_new(),
                _ => {}
            }
        }
        if !can_write {
            return Effects::default();
        }
        let Some(row) = self.current() else {
            return Effects::default();
        };
        let row_key = K::key(&row).to_string();
        match key.code {
            KeyCode::Char('e') => self.open_edit(&row, row_key),
            KeyCode::Char('d') => {
                if self.pending.is_some() {
                    return Effects::default();
                }
                match K::blockers_op(&row_key) {
                    Some(op) => {
                        self.pending = Some(Pending::new(Fetch::Blockers, row_key, 1));
                        Effects::actions(vec![Self::call(Fetch::Blockers, op)])
                    }
                    None => Effects::overlay(Overlay::Confirm(K::delete_confirm(&row_key, None))),
                }
            }
            code => {
                let Some(list) = &self.list else {
                    return Effects::default();
                };
                match K::extra_key(code, &row, list, !self.query.is_empty()) {
                    Some(effects) => {
                        self.follow = Some(row_key);
                        effects
                    }
                    None => Effects::default(),
                }
            }
        }
    }

    fn open_new(&mut self) -> Effects {
        if self.pending.is_some() {
            return Effects::default();
        }
        match K::new_fetch() {
            Some(op) => {
                self.pending = Some(Pending::new(Fetch::NewForm, String::new(), 1));
                Effects::actions(vec![Self::call(Fetch::NewForm, op)])
            }
            None => form_effects(K::new_form(None)),
        }
    }

    fn open_edit(&mut self, row: &K::Row, key: String) -> Effects {
        if self.pending.is_some() {
            return Effects::default();
        }
        let ops = K::edit_fetch(&key);
        if ops.is_empty() {
            return form_effects(K::edit_form(row, Vec::new()));
        }
        self.pending = Some(Pending::new(Fetch::EditForm, key, ops.len()));
        Effects::actions(
            ops.into_iter()
                .map(|op| Self::call(Fetch::EditForm, op))
                .collect(),
        )
    }

    pub fn on_reply(&mut self, fetch: Fetch, result: Result<Value, ManageError>) -> Effects {
        match fetch {
            Fetch::List => {
                self.poll.done();
                match result.and_then(decode::<K::List>) {
                    Ok(list) => {
                        self.list = Some(list);
                        self.error = None;
                        let visible = self.visible();
                        if let Some(key) = self.follow.take()
                            && let Some(index) = visible.iter().position(|r| K::key(r) == key)
                        {
                            self.selected = index;
                        }
                        self.selected = self.selected.min(visible.len().saturating_sub(1));
                    }
                    Err(error) => {
                        if error.message == ACCESS_DENIED {
                            self.poll.stop();
                        }
                        self.error = Some(error.message);
                    }
                }
                Effects::default()
            }
            Fetch::Detail(id) => {
                // Solo la risposta per il dettaglio aperto ora.
                let Some(detail) = self.detail.as_mut().filter(|detail| detail.id == id) else {
                    return Effects::default();
                };
                detail.poll.done();
                match result.and_then(decode::<Option<K::Detail>>) {
                    Ok(Some(data)) => {
                        detail.data = Some(data);
                        detail.error = None;
                    }
                    // Eliminato (anche da qui): si torna all'elenco.
                    Ok(None) => self.detail = None,
                    Err(error) => {
                        if error.message == ACCESS_DENIED {
                            detail.poll.stop();
                        }
                        detail.error = Some(error.message);
                    }
                }
                Effects::default()
            }
            Fetch::Blockers | Fetch::NewForm | Fetch::EditForm | Fetch::DetailForm => {
                let Some(mut pending) = self.pending.take() else {
                    return Effects::default();
                };
                if pending.fetch != fetch {
                    self.pending = Some(pending);
                    return Effects::default();
                }
                if fetch == Fetch::Blockers {
                    return Effects::overlay(Overlay::Confirm(K::delete_confirm(
                        &pending.key,
                        result.ok(),
                    )));
                }
                // Dopo un errore le risposte che restano si scartano; la
                // richiesta si chiude quando sono arrivate tutte.
                let first_error = pending.failed == 0;
                let effects = match result {
                    Ok(value) if pending.failed == 0 => {
                        pending.got.push(value);
                        Effects::default()
                    }
                    Ok(_) => {
                        pending.failed += 1;
                        Effects::default()
                    }
                    Err(error) => {
                        pending.failed += 1;
                        if first_error {
                            Effects::notice(Notice::error(error.message))
                        } else {
                            Effects::default()
                        }
                    }
                };
                if pending.received() < pending.expected {
                    self.pending = Some(pending);
                    return effects;
                }
                if pending.failed > 0 {
                    return effects;
                }
                let Pending { key, got, .. } = pending;
                match fetch {
                    Fetch::NewForm => form_effects(K::new_form(got.into_iter().next())),
                    Fetch::EditForm => match self.row_by_key(&key) {
                        Some(row) => form_effects(K::edit_form(&row, got)),
                        None => Effects::default(),
                    },
                    _ => match self
                        .detail
                        .as_ref()
                        .filter(|detail| detail.key == key)
                        .and_then(|detail| detail.data.as_ref())
                    {
                        Some(data) => match got.into_iter().next() {
                            Some(value) => K::detail_fetched(&key, data, value),
                            None => Effects::default(),
                        },
                        None => Effects::default(),
                    },
                }
            }
        }
    }

    pub fn keys(&self, ctx: &Ctx) -> Vec<KeyHint> {
        if self.searching {
            return vec![("Invio", "conferma la ricerca"), ("Esc", "cancella")];
        }
        let level = K::level(&permissions(ctx));
        let can_read = level >= K::DETAIL_LEVEL;
        let can_write = level >= AccessLevel::Scrittura;
        let current = self.current();
        let mut keys: Vec<KeyHint> = Vec::new();
        if let Some(detail) = &self.detail {
            keys.push(("Esc", "elenco"));
            keys.push(("↑↓", "scorri"));
            // Prima di quelli della riga: la barra in basso si taglia.
            if can_write && let Some(data) = &detail.data {
                keys.extend(K::detail_hints(data));
            }
        } else {
            keys.push(("/", "cerca"));
            if can_read && current.is_some() {
                keys.push(("Invio", "apri"));
            }
            if can_write {
                keys.push(("n", "nuovo"));
            }
        }
        if can_write && let Some(row) = &current {
            keys.push(("e", "modifica"));
            keys.push(("d", "elimina"));
            if let Some(list) = &self.list {
                keys.extend(K::extra_hints(row, list, !self.query.is_empty()));
            }
        }
        keys
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, ctx: &Ctx) {
        match &self.detail {
            Some(detail) => self.render_detail(frame, area, detail, ctx),
            None => self.render_list(frame, area, ctx),
        }
    }

    fn render_detail(&self, frame: &mut Frame, area: Rect, detail: &Detail<K>, ctx: &Ctx) {
        let mut lines = vec![heading(&K::detail_title(&detail.key)), Line::raw("")];
        if let Some(error) = &detail.error {
            lines.push(Line::styled(error.clone(), error_style()));
        }
        match &detail.data {
            Some(data) => lines.extend(K::detail_lines(data, ctx)),
            None if detail.error.is_none() => {
                lines.push(Line::styled("Lettura…", muted_style()));
            }
            None => {}
        }
        let width = usize::from(area.width);
        let rows: usize = lines
            .iter()
            .map(|line| wrapped_rows(&line.to_string(), width))
            .sum();
        let max = rows.saturating_sub(usize::from(area.height));
        let max = u16::try_from(max).unwrap_or(MAX_SCROLL).min(MAX_SCROLL);
        detail.max_scroll.set(max);
        let scroll = detail.scroll.min(max);
        frame.render_widget(wrapped(lines).scroll((scroll, 0)), area);
    }

    fn render_list(&self, frame: &mut Frame, area: Rect, ctx: &Ctx) {
        let mut lines: Vec<Line> = Vec::new();
        if let Some(error) = &self.error {
            lines.push(Line::styled(
                clip(error, usize::from(area.width)),
                error_style(),
            ));
        }
        let Some(list) = &self.list else {
            if self.error.is_none() {
                lines.push(Line::styled("Lettura…", muted_style()));
            }
            frame.render_widget(wrapped(lines), area);
            return;
        };
        let total = K::rows(list).len();
        if total == 0 {
            let can_write = K::level(&permissions(ctx)) >= AccessLevel::Scrittura;
            lines.push(heading(K::EMPTY_TITLE));
            lines.push(Line::raw(if can_write {
                K::EMPTY_WRITE
            } else {
                K::EMPTY_READ
            }));
            frame.render_widget(wrapped(lines), area);
            return;
        }
        let visible = K::visible(list, &self.query);
        let (singular, plural) = K::NOUN;
        let mut count = vec![Span::raw(shown_label(
            visible.len(),
            total,
            singular,
            plural,
        ))];
        if self.searching || !self.query.is_empty() {
            let cursor = if self.searching { "▏" } else { "" };
            count.push(Span::styled(
                format!("   Ricerca: {}{cursor}", self.query),
                muted_style(),
            ));
        }
        lines.push(Line::from(count));
        lines.extend(K::summary(list));
        if visible.is_empty() {
            lines.push(Line::raw(""));
            lines.push(Line::raw(format!(
                "{} corrisponde a «{}».",
                K::EMPTY_TITLE,
                self.query.trim()
            )));
            lines.push(Line::styled("Esc cancella la ricerca", muted_style()));
            frame.render_widget(wrapped(lines), area);
            return;
        }
        lines.push(Line::styled(
            format!("  {}", K::header(list)),
            Style::new().add_modifier(Modifier::BOLD),
        ));
        let top = lines.len();
        for (index, row) in visible.iter().enumerate() {
            let selected = index == self.selected;
            let mut spans = vec![Span::raw(if selected { "› " } else { "  " })];
            spans.extend(K::row_line(row, list).spans);
            let mut line = Line::from(spans);
            if selected {
                line = line.style(Style::new().add_modifier(Modifier::REVERSED));
            }
            lines.push(line);
        }
        // Scorre perché la riga scelta resti visibile: le righe sopra la
        // tabella (che possono andare a capo) restano, scorrono le righe.
        let width = usize::from(area.width).max(1);
        let height = usize::from(area.height).max(1);
        let head_rows: usize = lines
            .iter()
            .take(top)
            .map(|line| line.width().max(1).div_ceil(width))
            .sum();
        let room = height.saturating_sub(head_rows).max(1);
        let start = (self.selected + 1).saturating_sub(room);
        let lines: Vec<Line> = lines
            .iter()
            .take(top)
            .cloned()
            .chain(lines.iter().skip(top + start).cloned())
            .collect();
        frame.render_widget(wrapped(lines), area);
    }
}

/// Sezione di gestione aperta.
#[derive(Debug, Clone)]
pub enum ManageView {
    Extensions(Manage<Extensions>),
    Queues(Manage<Queues>),
    Trunks(Manage<Trunks>),
    OutboundRoutes(Manage<OutboundRoutes>),
    InboundRoutes(Manage<InboundRoutes>),
    Classes(Manage<Classes>),
}

/// Lo stesso codice per ogni sezione.
macro_rules! each {
    ($view:expr, $inner:ident => $body:expr) => {
        match $view {
            ManageView::Extensions($inner) => $body,
            ManageView::Queues($inner) => $body,
            ManageView::Trunks($inner) => $body,
            ManageView::OutboundRoutes($inner) => $body,
            ManageView::InboundRoutes($inner) => $body,
            ManageView::Classes($inner) => $body,
        }
    };
}

impl ManageView {
    /// La sezione, se è di gestione.
    pub fn open(section: Section) -> Option<Self> {
        Some(match section {
            Section::Extensions => Self::Extensions(Manage::new()),
            Section::Queues => Self::Queues(Manage::new()),
            Section::Trunks => Self::Trunks(Manage::new()),
            Section::OutboundRoutes => Self::OutboundRoutes(Manage::new()),
            Section::InboundRoutes => Self::InboundRoutes(Manage::new()),
            Section::Classes => Self::Classes(Manage::new()),
            _ => return None,
        })
    }

    pub fn section(&self) -> Section {
        match self {
            Self::Extensions(_) => Extensions::SECTION,
            Self::Queues(_) => Queues::SECTION,
            Self::Trunks(_) => Trunks::SECTION,
            Self::OutboundRoutes(_) => OutboundRoutes::SECTION,
            Self::InboundRoutes(_) => InboundRoutes::SECTION,
            Self::Classes(_) => Classes::SECTION,
        }
    }

    pub fn tick(&mut self, ctx: &Ctx) -> Vec<Action> {
        each!(self, view => view.tick(ctx))
    }

    pub fn refresh(&mut self) {
        each!(self, view => view.refresh())
    }

    pub fn captures_input(&self) -> bool {
        each!(self, view => view.captures_input())
    }

    pub fn handles_esc(&self) -> bool {
        each!(self, view => view.handles_esc())
    }

    pub fn handle_key(&mut self, key: KeyEvent, ctx: &Ctx) -> Effects {
        each!(self, view => view.handle_key(key, ctx))
    }

    pub fn on_reply(&mut self, fetch: Fetch, result: Result<Value, ManageError>) -> Effects {
        each!(self, view => view.on_reply(fetch, result))
    }

    pub fn keys(&self, ctx: &Ctx) -> Vec<KeyHint> {
        each!(self, view => view.keys(ctx))
    }

    pub fn render(&self, frame: &mut Frame, area: Rect, ctx: &Ctx) {
        each!(self, view => view.render(frame, area, ctx))
    }
}

/// "sede (rifiutato)": il trunk di una rotta con lo stato, se la rotta non
/// instrada.
pub fn trunk_label(trunk: &str, state: Option<RouteTrunkState>) -> String {
    match state {
        Some(state) if state != RouteTrunkState::Active => format!("{trunk} ({})", state.label()),
        _ => trunk.to_string(),
    }
}

fn form_effects(result: Result<FormOverlay, ManageError>) -> Effects {
    match result {
        Ok(overlay) => Effects::overlay(Overlay::Form(overlay)),
        Err(error) => Effects::notice(Notice::error(error.message)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_cuts_on_char_boundaries_and_pads() {
        assert_eq!(fit("abc", 5), "abc  ");
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("perché sì", 7), "perché…");
        assert_eq!(fit("èèèè", 3), "èè…");
        assert_eq!(fit("x", 0), "");
        assert_eq!(clip("ab", 5), "ab");
    }
}
