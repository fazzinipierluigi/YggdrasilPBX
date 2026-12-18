//! Parti comuni delle sezioni di gestione del tenant (interni, code, trunk,
//! rotte), con il comportamento delle pagine web: elenco con ricerca e
//! stato vuoto, dettaglio (solo con `Lettura`), moduli di creazione e
//! modifica e conferma d'eliminazione con i blocchi (solo con
//! `Scrittura`). Ogni sezione descrive i propri dati con un [`Kind`].

use std::cell::Cell;
use std::fmt;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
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
use crate::ui::actuators::Actuators;
use crate::ui::app::{Action, Ctx, Effects, FormOverlay, Notice, Overlay, Poll, Purpose, decode};
use crate::ui::applications::Applications;
use crate::ui::classes::Classes;
use crate::ui::conferences::Conferences;
use crate::ui::confirm::{Confirm, Then};
use crate::ui::dynamic_routes::DynamicRoutes;
use crate::ui::extensions::Extensions;
use crate::ui::form::{Form, wrapped_rows};
use crate::ui::inbound_routes::InboundRoutes;
use crate::ui::ivrs::Ivrs;
use crate::ui::layout::{KeyHint, error_style, muted_style, status_spans, wrapped};
use crate::ui::outbound_routes::OutboundRoutes;
use crate::ui::paging::Paging;
use crate::ui::parking::Parking;
use crate::ui::personal_tokens::{MyTokens, PersonalTokens};
use crate::ui::queues::Queues;
use crate::ui::recordings::Recordings;
use crate::ui::ring_groups::RingGroups;
use crate::ui::roles::Roles;
use crate::ui::schedules::Schedules;
use crate::ui::script_approvals::ScriptApprovals;
use crate::ui::scripts::Scripts;
use crate::ui::shell::Section;
use crate::ui::sounds::Sounds;
use crate::ui::trunks::Trunks;
use crate::ui::users::Users;
use crate::ui::vault::Vault;
use crate::ui::voicemail::Voicemail;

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
    /// Dati in più del dettaglio ([`Kind::extra_op`]), con il numero
    /// dell'apertura.
    Extra(u32),
    /// Scrittura chiesta da un tasto del dettaglio ([`DetailKey::Save`]),
    /// con il numero dell'apertura.
    DetailSave(u32),
    /// Una delle letture in più del dettaglio ([`Kind::more_ops`]), con il
    /// numero dell'apertura e la posizione.
    More(u32, usize),
    /// Lettura in più dell'elenco ([`Kind::list_more_op`]).
    ListMore,
}

/// Filtro dell'elenco che si manda al server: un tasto lo fa scorrere fra
/// le opzioni (la prima è «tutti», con valore vuoto).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// Tasto che cambia l'opzione («u»).
    pub key: &'static str,
    /// Nome del filtro sopra l'elenco («Utente»).
    pub label: &'static str,
    /// Testo del tasto nella barra («utente»).
    pub hint: &'static str,
    /// Valore e testo di ogni opzione.
    pub options: Vec<(String, String)>,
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
        editor: None,
    }
}

/// Una sezione di gestione: tipi delle risposte, operazioni, testi e
/// disegno delle righe.
pub trait Kind: Clone + fmt::Debug {
    type List: Clone + fmt::Debug + DeserializeOwned;
    type Row: Clone + fmt::Debug;
    type Detail: Clone + fmt::Debug + DeserializeOwned;
    /// Dati in più del dettaglio, chiesti insieme al dettaglio con
    /// [`Kind::extra_op`] (regole di una rotta, listino di un trunk,
    /// anteprima di un orario); `()` per chi non ne ha.
    type Extra: Clone + fmt::Debug + DeserializeOwned;

    const SECTION: Section;
    /// L'elenco si aggiorna da solo (stato di registrazione).
    const LIST_PERIOD: Option<Duration> = None;
    /// Il dettaglio si aggiorna da solo.
    const DETAIL_PERIOD: Option<Duration> = None;
    /// I dati riletti per un modulo del dettaglio possono essere più nuovi
    /// di quelli a video: il dettaglio si rilegge.
    const REREAD_AFTER_FORM: bool = false;
    /// Nome al singolare e al plurale ("interno", "interni").
    const NOUN: (&'static str, &'static str);
    /// "Nessun interno".
    const EMPTY_TITLE: &'static str;
    /// Stato vuoto per chi può creare e per chi no.
    const EMPTY_WRITE: &'static str;
    const EMPTY_READ: &'static str;

    fn level(permissions: &Permissions) -> AccessLevel;
    /// Livello dell'utente sulla sezione.
    fn access(ctx: &Ctx) -> AccessLevel {
        Self::level(&permissions(ctx))
    }
    /// Creare, modificare ed eliminare le righe si fa da qui. Falso per le
    /// sezioni che la TUI mostra soltanto (le caselle e le sale si
    /// modificano dal pannello): senza `n`, `e`, `d` e senza i loro tasti.
    const EDITABLE: bool = true;
    /// Con [`Kind::EDITABLE`]: si crea con `n`. Falso per le sezioni che
    /// si vedono e si revocano soltanto (i token degli altri utenti).
    const CREATABLE: bool = true;
    /// Con [`Kind::EDITABLE`]: si modifica con `e`. Falso per le sezioni i
    /// cui elementi non cambiano (i token personali: si creano e si
    /// revocano).
    const MODIFIABLE: bool = true;
    /// Testo del tasto `d` nella barra («elimina», «revoca»).
    const DELETE_HINT: &'static str = "elimina";
    /// L'ultima lettura di [`Kind::edit_fetch`] è facoltativa: se fallisce il
    /// modulo si apre lo stesso e `edit_form` riceve `null` al suo posto
    /// (le opzioni «Registra»).
    const EDIT_LAST_OPTIONAL: bool = false;
    /// Livello che apre il dettaglio (le classi si vedono con `Elenco`).
    const DETAIL_LEVEL: AccessLevel = AccessLevel::Lettura;
    fn list_op() -> Op;
    /// Filtri dell'elenco lato server (le opzioni vengono dalla risposta).
    fn filters(_list: &Self::List) -> Vec<Filter> {
        Vec::new()
    }
    /// Richiesta dell'elenco alla pagina dopo il cursore `after` (vuoto: la
    /// prima) con i valori dei filtri, nell'ordine di [`Kind::filters`].
    fn list_op_for(_after: &str, _filters: &[String]) -> Op {
        Self::list_op()
    }
    /// Cursore della pagina successiva: `m` la apre, `p` torna indietro.
    fn next_after(_list: &Self::List) -> Option<String> {
        None
    }
    /// L'elenco letto permette di creare (`n`).
    fn can_create(_list: &Self::List) -> bool {
        true
    }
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
    /// Tasti dell'elenco che non agiscono su una riga (solo con
    /// `Scrittura`): valgono anche con l'elenco vuoto.
    fn list_key(_code: KeyCode) -> Option<Effects> {
        None
    }
    fn list_hints() -> Vec<KeyHint> {
        Vec::new()
    }
    /// Richiesta dei dati in più del dettaglio `key`.
    fn extra_op(_key: &str) -> Option<Op> {
        None
    }
    /// Altre letture del dettaglio, ognuna con la sua risposta in
    /// [`Opened::more`] (vista dal vivo di una coda, follow-me di un
    /// interno, uscite rifiutate di una rotta).
    fn more_ops(_key: &str) -> Vec<Op> {
        Vec::new()
    }
    /// [`Kind::more_ops`] secondo i permessi della sessione: una lettura
    /// che l'utente non può fare non si chiede (darebbe un errore nel
    /// dettaglio).
    fn more_ops_for(key: &str, _permissions: &Permissions) -> Vec<Op> {
        Self::more_ops(key)
    }
    /// Lettura in più dell'elenco, chiesta con l'elenco (la presenza degli
    /// interni), secondo i permessi della sessione.
    fn list_more_op(_permissions: &Permissions) -> Option<Op> {
        None
    }
    /// [`Kind::header`] con la lettura in più dell'elenco.
    fn header_more(list: &Self::List, _more: Option<&Value>) -> String {
        Self::header(list)
    }
    /// [`Kind::row_line`] con la lettura in più dell'elenco.
    fn row_line_more(row: &Self::Row, list: &Self::List, _more: Option<&Value>) -> Line<'static> {
        Self::row_line(row, list)
    }
    /// Righe dopo [`Kind::detail_lines`], prima degli elementi.
    fn extra_lines(_opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        Vec::new()
    }
    /// Elementi del dettaglio (regole, righe del listino), una riga
    /// ciascuno in fondo al dettaglio: con `Scrittura` si sceglie con ↑↓
    /// quello su cui agiscono i tasti del dettaglio.
    fn items(_opened: &Opened<Self>) -> Vec<Line<'static>> {
        Vec::new()
    }
    /// Righe dopo gli elementi.
    fn after_items(_opened: &Opened<Self>, _ctx: &Ctx) -> Vec<Line<'static>> {
        Vec::new()
    }
    /// Tasti del dettaglio letto (solo con `Scrittura`), con i modificatori
    /// (Maiusc+↑↓).
    fn detail_key(_key: KeyEvent, _opened: &Opened<Self>) -> Option<DetailKey> {
        None
    }
    fn detail_hints(_opened: &Opened<Self>) -> Vec<KeyHint> {
        Vec::new()
    }
    /// Tasti del dettaglio letto con un permesso diverso da quello della
    /// sezione (il non disturbare con `Presence: Scrittura`): la sezione
    /// controlla da sé `permissions`. Vengono prima di
    /// [`Kind::detail_key`] e del tasto `d` dell'elenco.
    fn own_detail_key(
        _key: KeyEvent,
        _opened: &Opened<Self>,
        _permissions: &Permissions,
    ) -> Option<DetailKey> {
        None
    }
    fn own_detail_hints(_opened: &Opened<Self>, _permissions: &Permissions) -> Vec<KeyHint> {
        Vec::new()
    }
    /// Risposte della richiesta di un [`DetailKey::Fetch`] del tasto `code`,
    /// nell'ordine delle operazioni; `opened.cursor` è l'elemento scelto
    /// quando il tasto è stato premuto.
    fn detail_fetched(_code: KeyCode, _opened: &Opened<Self>, _fetched: Vec<Value>) -> Effects {
        Effects::default()
    }
}

/// Dettaglio letto, come lo vedono i metodi di [`Kind`].
pub struct Opened<'a, K: Kind> {
    /// Chiave dell'elemento ("100", "centralino").
    pub key: &'a str,
    pub detail: &'a K::Detail,
    pub extra: Option<&'a K::Extra>,
    /// Risposte di [`Kind::more_ops`], nello stesso ordine (`None`: non
    /// ancora arrivata o fallita).
    pub more: &'a [Option<Value>],
    /// Errore dell'ultima lettura di ciascuna, nello stesso ordine.
    pub more_errors: &'a [Option<String>],
    /// Elemento scelto fra quelli di [`Kind::items`] (`None` se non ce ne
    /// sono o senza `Scrittura`).
    pub cursor: Option<usize>,
}

/// Maiusc+↑ (`Some(true)`) o Maiusc+↓ (`Some(false)`): lo spostamento di
/// un elemento del dettaglio.
pub fn shift_move(key: KeyEvent) -> Option<bool> {
    if !key.modifiers.contains(KeyModifiers::SHIFT) {
        return None;
    }
    match key.code {
        KeyCode::Up => Some(true),
        KeyCode::Down => Some(false),
        _ => None,
    }
}

/// Esito di un tasto del dettaglio.
pub enum DetailKey {
    Effects(Box<Effects>),
    /// Dati da chiedere prima di proseguire (con [`Kind::detail_fetched`]
    /// e il tasto `code`).
    Fetch {
        code: KeyCode,
        ops: Vec<Op>,
    },
    /// Scrittura subito, con l'avviso `done` se riesce, poi il dettaglio si
    /// rilegge (riuscita o no). Una alla volta: finché non arriva la
    /// risposta i tasti che scrivono si ignorano. `cursor` è l'elemento da
    /// scegliere (quello spostato).
    Save {
        op: Box<Op>,
        done: String,
        cursor: usize,
    },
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
    /// Tasto del dettaglio ed elemento scelto allora (per
    /// [`Kind::detail_fetched`]).
    code: KeyCode,
    cursor: Option<usize>,
}

impl Pending {
    fn new(fetch: Fetch, key: String, expected: usize) -> Self {
        Self {
            fetch,
            key,
            expected,
            got: Vec::new(),
            failed: 0,
            code: KeyCode::Null,
            cursor: None,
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
    extra: Option<K::Extra>,
    extra_error: Option<String>,
    /// Risposte di [`Kind::more_ops`].
    more: Vec<Option<Value>>,
    /// Errore dell'ultima lettura di ciascuna: il suo valore è svuotato, mai
    /// mostrato né usato per agire come se fosse attuale.
    more_errors: Vec<Option<String>>,
    /// Elemento scelto fra quelli di [`Kind::items`].
    cursor: usize,
    /// Scrittura di un [`DetailKey::Save`] in attesa, con il suo avviso.
    saving: Option<String>,
    /// I dati in più sono di prima dell'ultima scrittura di un
    /// [`DetailKey::Save`]: finché non si rileggono, i tasti del dettaglio
    /// che scrivono si ignorano (scriverebbero l'ordine vecchio).
    stale: bool,
    poll: Poll,
    /// Righe scorse (il dettaglio può essere più alto dell'area).
    scroll: u16,
    /// Righe che si possono scorrere, dall'ultimo disegno: l'ultima riga
    /// resta in fondo all'area.
    max_scroll: Cell<u16>,
    /// Righe scorse nell'ultimo disegno (con un elemento scelto il
    /// dettaglio scorre per mostrarlo).
    shown: Cell<u16>,
    /// L'elemento scelto può uscire dall'area: ↑ sul primo e ↓ sull'ultimo
    /// scorrono il resto del dettaglio.
    free: bool,
}

/// Stato di una sezione di gestione.
#[derive(Debug, Clone)]
pub struct Manage<K: Kind> {
    list: Option<K::List>,
    /// Risposta di [`Kind::list_more_op`] (`None`: non chiesta, non ancora
    /// arrivata o fallita).
    list_more: Option<Value>,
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
    /// Cursori delle pagine aperte dopo la prima (l'ultimo è la pagina
    /// mostrata).
    cursors: Vec<String>,
    /// Opzione scelta di ogni filtro di [`Kind::filters`].
    chosen: Vec<usize>,
}

impl<K: Kind> Default for Manage<K> {
    fn default() -> Self {
        Self::new()
    }
}

/// Righe al più scorse in un dettaglio.
const MAX_SCROLL: u16 = 200;

impl<K: Kind> Detail<K> {
    /// Il dettaglio letto con l'elemento scelto (solo con `write`).
    fn opened(&self, write: bool) -> Option<Opened<'_, K>> {
        let detail = self.data.as_ref()?;
        let mut opened = Opened {
            key: &self.key,
            detail,
            extra: self.extra.as_ref(),
            more: &self.more,
            more_errors: &self.more_errors,
            cursor: None,
        };
        let len = K::items(&opened).len();
        if write && len > 0 {
            opened.cursor = Some(self.cursor.min(len - 1));
        }
        Some(opened)
    }
}

fn poll_for(period: Option<Duration>) -> Poll {
    period.map_or_else(Poll::once, Poll::every)
}

impl<K: Kind> Manage<K> {
    pub fn new() -> Self {
        Self {
            list: None,
            list_more: None,
            error: None,
            poll: poll_for(K::LIST_PERIOD),
            query: String::new(),
            searching: false,
            selected: 0,
            follow: None,
            detail: None,
            pending: None,
            next_detail: 0,
            cursors: Vec::new(),
            chosen: Vec::new(),
        }
    }

    /// Richiesta dell'elenco con la pagina e i filtri attuali.
    fn list_request(&self) -> Op {
        let after = self.cursors.last().map_or("", String::as_str);
        let values: Vec<String> = self.list.as_ref().map_or_else(Vec::new, |list| {
            K::filters(list)
                .iter()
                .enumerate()
                .map(|(index, filter)| {
                    let at = self.chosen.get(index).copied().unwrap_or(0);
                    filter
                        .options
                        .get(at)
                        .map(|(value, _)| value.clone())
                        .unwrap_or_default()
                })
                .collect()
        });
        K::list_op_for(after, &values)
    }

    /// Tasto di pagina o di filtro dell'elenco: cambia la richiesta e
    /// riparte da lì.
    fn list_navigation(&mut self, code: KeyCode) -> bool {
        let KeyCode::Char(c) = code else {
            return false;
        };
        let Some(list) = &self.list else {
            return false;
        };
        let changed = if c == 'm'
            && let Some(next) = K::next_after(list)
        {
            self.cursors.push(next);
            true
        } else if c == 'p' && !self.cursors.is_empty() {
            self.cursors.pop();
            true
        } else if let Some(index) = K::filters(list)
            .iter()
            .position(|filter| filter.key.starts_with(c))
        {
            let count = K::filters(list)[index].options.len().max(1);
            if self.chosen.len() <= index {
                self.chosen.resize(index + 1, 0);
            }
            self.chosen[index] = (self.chosen[index] + 1) % count;
            self.cursors.clear();
            true
        } else {
            false
        };
        if changed {
            self.selected = 0;
            self.poll.force();
        }
        changed
    }

    /// Riga con i filtri scelti e la pagina, sopra l'elenco.
    fn navigation_line(&self, list: &K::List) -> Option<Line<'static>> {
        let filters = K::filters(list);
        if filters.is_empty() && self.cursors.is_empty() {
            return None;
        }
        let mut parts: Vec<String> = filters
            .iter()
            .enumerate()
            .map(|(index, filter)| {
                let at = self.chosen.get(index).copied().unwrap_or(0);
                let shown = filter
                    .options
                    .get(at)
                    .map_or("", |(_, label)| label.as_str());
                format!("{}: {shown}", filter.label)
            })
            .collect();
        if !self.cursors.is_empty() {
            parts.push(format!("Pagina {}", self.cursors.len() + 1));
        }
        Some(Line::styled(parts.join("   "), muted_style()))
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
        let permissions = permissions(ctx);
        if self.poll.due(ctx.now) {
            actions.push(Self::call(Fetch::List, self.list_request()));
            if let Some(op) = K::list_more_op(&permissions) {
                actions.push(Self::call(Fetch::ListMore, op));
            }
        }
        if let Some(detail) = &mut self.detail
            && detail.poll.due(ctx.now)
        {
            actions.push(Self::call(
                Fetch::Detail(detail.id),
                K::detail_op(&detail.key),
            ));
            if let Some(op) = K::extra_op(&detail.key) {
                actions.push(Self::call(Fetch::Extra(detail.id), op));
            }
            for (index, op) in K::more_ops_for(&detail.key, &permissions)
                .into_iter()
                .enumerate()
            {
                actions.push(Self::call(Fetch::More(detail.id, index), op));
            }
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
        let level = K::access(ctx);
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
            let opened = detail.opened(can_write);
            let cursor = opened.as_ref().and_then(|opened| opened.cursor);
            // Tutti i tasti del dettaglio scrivono (o aprono un modulo che
            // scrive): mai con una scrittura in attesa o dati da rileggere.
            let busy = detail.saving.is_some() || detail.stale;
            let own = opened
                .as_ref()
                .and_then(|opened| K::own_detail_key(key, opened, &permissions(ctx)));
            let outcome = own.or_else(|| {
                opened
                    .filter(|_| can_write)
                    .and_then(|opened| K::detail_key(key, &opened))
            });
            if busy && outcome.is_some() {
                return Effects::default();
            }
            if let Some(outcome) = outcome {
                return match outcome {
                    DetailKey::Effects(effects) => *effects,
                    DetailKey::Fetch { code, ops } => {
                        if self.pending.is_some() || ops.is_empty() {
                            return Effects::default();
                        }
                        let mut pending =
                            Pending::new(Fetch::DetailForm, detail.key.clone(), ops.len());
                        pending.code = code;
                        pending.cursor = cursor;
                        self.pending = Some(pending);
                        Effects::actions(
                            ops.into_iter()
                                .map(|op| Self::call(Fetch::DetailForm, op))
                                .collect(),
                        )
                    }
                    DetailKey::Save { op, done, cursor } => {
                        detail.saving = Some(done);
                        detail.cursor = cursor;
                        Effects::actions(vec![Self::call(Fetch::DetailSave(detail.id), *op)])
                    }
                };
            }
            // Con elementi da scegliere ↑↓ sceglie (il dettaglio scorre per
            // mostrarlo); oltre il primo e l'ultimo scorre il resto.
            let last = detail
                .opened(can_write)
                .map_or(0, |opened| K::items(&opened).len().saturating_sub(1));
            // Righe scorse ora: quelle del disegno, o quelle scelte se
            // l'elemento è già fuori dall'area (più tasti senza disegno).
            let shown = if detail.free {
                detail.scroll
            } else {
                detail.shown.get()
            };
            match (key.code, cursor) {
                (KeyCode::Up, Some(0)) => {
                    detail.free = true;
                    detail.scroll = shown.saturating_sub(1);
                    return Effects::default();
                }
                (KeyCode::Up, Some(cursor)) => {
                    detail.cursor = cursor - 1;
                    detail.free = false;
                    return Effects::default();
                }
                (KeyCode::Down, Some(cursor)) if cursor >= last => {
                    detail.free = true;
                    detail.scroll = shown.saturating_add(1).min(detail.max_scroll.get());
                    return Effects::default();
                }
                (KeyCode::Down, Some(cursor)) => {
                    detail.cursor = cursor + 1;
                    detail.free = false;
                    return Effects::default();
                }
                (KeyCode::Up, None) => {
                    detail.scroll = detail.scroll.saturating_sub(1);
                    return Effects::default();
                }
                (KeyCode::Down, None) => {
                    detail.scroll = detail.scroll.saturating_add(1).min(detail.max_scroll.get());
                    return Effects::default();
                }
                _ => {}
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
                        extra: None,
                        extra_error: None,
                        more: vec![None; K::more_ops_for(K::key(&row), &permissions(ctx)).len()],
                        more_errors: vec![
                            None;
                            K::more_ops_for(K::key(&row), &permissions(ctx)).len()
                        ],
                        cursor: 0,
                        saving: None,
                        stale: false,
                        poll: poll_for(K::DETAIL_PERIOD),
                        scroll: 0,
                        max_scroll: Cell::new(MAX_SCROLL),
                        shown: Cell::new(0),
                        free: false,
                    });
                    return Effects::actions(self.tick(ctx));
                }
                code if self.list_navigation(code) => return Effects::default(),
                KeyCode::Char('n')
                    if can_write
                        && K::EDITABLE
                        && K::CREATABLE
                        && self.list.as_ref().is_none_or(K::can_create) =>
                {
                    return self.open_new();
                }
                code if can_write => {
                    if let Some(effects) = K::list_key(code) {
                        return effects;
                    }
                }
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
            KeyCode::Char('e' | 'd') if !K::EDITABLE => Effects::default(),
            KeyCode::Char('e') if !K::MODIFIABLE => Effects::default(),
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
            Fetch::ListMore => {
                self.list_more = result.ok();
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
            Fetch::Extra(id) => {
                let Some(detail) = self.detail.as_mut().filter(|detail| detail.id == id) else {
                    return Effects::default();
                };
                match result.and_then(decode::<K::Extra>) {
                    Ok(extra) => {
                        detail.extra = Some(extra);
                        detail.extra_error = None;
                        detail.stale = false;
                    }
                    Err(error) => {
                        if error.message == ACCESS_DENIED {
                            detail.poll.stop();
                        }
                        detail.extra_error = Some(error.message);
                    }
                }
                Effects::default()
            }
            Fetch::More(id, index) => {
                let Some(detail) = self.detail.as_mut().filter(|detail| detail.id == id) else {
                    return Effects::default();
                };
                let (value, failure) = match result {
                    Ok(value) => (Some(value), None),
                    Err(error) => (None, Some(error.message)),
                };
                if let (Some(slot), Some(error)) = (
                    detail.more.get_mut(index),
                    detail.more_errors.get_mut(index),
                ) {
                    *slot = value;
                    *error = failure;
                }
                Effects::default()
            }
            Fetch::DetailSave(id) => {
                // Riuscita o no, dettaglio ed elenco si rileggono: un errore
                // (elenco cambiato nel frattempo) mostra lo stato salvato.
                self.poll.force();
                let done = match self.detail.as_mut().filter(|detail| detail.id == id) {
                    Some(detail) => {
                        detail.poll.force();
                        detail.stale = K::extra_op(&detail.key).is_some();
                        detail.saving.take()
                    }
                    None => None,
                };
                match result {
                    Ok(_) => Effects::notice(Notice::ok(done.unwrap_or_default())),
                    Err(error) => Effects::notice(Notice::error(error.message)),
                }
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
                    Err(_)
                        if fetch == Fetch::EditForm
                            && K::EDIT_LAST_OPTIONAL
                            && pending.failed == 0
                            && pending.received() + 1 == pending.expected =>
                    {
                        pending.got.push(Value::Null);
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
                let Pending {
                    key,
                    got,
                    code,
                    cursor,
                    ..
                } = pending;
                match fetch {
                    Fetch::NewForm => form_effects(K::new_form(got.into_iter().next())),
                    Fetch::EditForm => match self.row_by_key(&key) {
                        Some(row) => form_effects(K::edit_form(&row, got)),
                        None => Effects::default(),
                    },
                    _ => {
                        let effects = match self
                            .detail
                            .as_ref()
                            .filter(|detail| detail.key == key)
                            .and_then(|detail| detail.opened(false))
                        {
                            Some(mut opened) => {
                                opened.cursor = cursor;
                                K::detail_fetched(code, &opened, got)
                            }
                            None => Effects::default(),
                        };
                        if K::REREAD_AFTER_FORM {
                            self.refresh();
                        }
                        effects
                    }
                }
            }
        }
    }

    pub fn keys(&self, ctx: &Ctx) -> Vec<KeyHint> {
        if self.searching {
            return vec![("Invio", "conferma la ricerca"), ("Esc", "cancella")];
        }
        let level = K::access(ctx);
        let can_read = level >= K::DETAIL_LEVEL;
        let can_write = level >= AccessLevel::Scrittura;
        let current = self.current();
        let mut keys: Vec<KeyHint> = Vec::new();
        if let Some(detail) = &self.detail {
            keys.push(("Esc", "elenco"));
            let opened = detail.opened(can_write);
            let choosing = opened
                .as_ref()
                .is_some_and(|opened| opened.cursor.is_some());
            keys.push(("↑↓", if choosing { "scegli" } else { "scorri" }));
            // Prima di quelli della riga: la barra in basso si taglia.
            if let Some(opened) = &opened {
                keys.extend(K::own_detail_hints(opened, &permissions(ctx)));
            }
            if can_write && let Some(opened) = &opened {
                keys.extend(K::detail_hints(opened));
            }
        } else {
            keys.push(("/", "cerca"));
            if can_read && current.is_some() {
                keys.push(("Invio", "apri"));
            }
            if let Some(list) = &self.list {
                if K::next_after(list).is_some() {
                    keys.push(("m", "altri"));
                }
                if !self.cursors.is_empty() {
                    keys.push(("p", "precedenti"));
                }
                keys.extend(K::filters(list).iter().map(|f| (f.key, f.hint)));
            }
            if can_write
                && K::EDITABLE
                && K::CREATABLE
                && self.list.as_ref().is_none_or(K::can_create)
            {
                keys.push(("n", "nuovo"));
                keys.extend(K::list_hints());
            }
        }
        if can_write && let Some(row) = &current {
            if K::EDITABLE {
                if K::MODIFIABLE {
                    keys.push(("e", "modifica"));
                }
                // Nel dettaglio `d` può essere già di un tasto proprio.
                if !keys.iter().any(|(key, _)| *key == "d") {
                    keys.push(("d", K::DELETE_HINT));
                }
            }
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
        let can_write = K::access(ctx) >= AccessLevel::Scrittura;
        // Riga dell'elemento scelto.
        let mut chosen: Option<usize> = None;
        match detail.opened(can_write) {
            Some(opened) => {
                lines.extend(K::detail_lines(opened.detail, ctx));
                if let Some(error) = &detail.extra_error {
                    lines.push(Line::styled(error.clone(), error_style()));
                }
                for error in detail.more_errors.iter().flatten() {
                    lines.push(Line::styled(error.clone(), error_style()));
                }
                lines.extend(K::extra_lines(&opened, ctx));
                for (index, item) in K::items(&opened).into_iter().enumerate() {
                    let selected = opened.cursor == Some(index);
                    let mut spans = vec![Span::raw(if selected { "› " } else { "  " })];
                    spans.extend(item.spans);
                    let mut line = Line::from(spans);
                    if selected {
                        chosen = Some(lines.len());
                        line = line.style(Style::new().add_modifier(Modifier::REVERSED));
                    }
                    lines.push(line);
                }
                lines.extend(K::after_items(&opened, ctx));
            }
            None if detail.error.is_none() => {
                lines.push(Line::styled("Lettura…", muted_style()));
            }
            None => {}
        }
        let width = usize::from(area.width);
        let height = usize::from(area.height);
        let rows_of = |lines: &[Line]| -> usize {
            lines
                .iter()
                .map(|line| wrapped_rows(&line.to_string(), width))
                .sum()
        };
        let rows = rows_of(&lines);
        let max = rows.saturating_sub(height);
        let max = u16::try_from(max).unwrap_or(MAX_SCROLL).min(MAX_SCROLL);
        detail.max_scroll.set(max);
        // Con un elemento scelto il dettaglio mostra il fondo (gli elementi
        // stanno lì), salvo che l'elemento resti sopra: allora è in cima.
        // ↑ sul primo elemento scorre verso l'inizio (`free`).
        let scroll = match chosen {
            Some(index) if !detail.free => u16::try_from(rows_of(&lines[..index]))
                .unwrap_or(MAX_SCROLL)
                .min(max),
            _ => detail.scroll.min(max),
        };
        detail.shown.set(scroll);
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
            let can_write = K::access(ctx) >= AccessLevel::Scrittura;
            lines.extend(self.navigation_line(list));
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
        lines.extend(self.navigation_line(list));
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
            format!("  {}", K::header_more(list, self.list_more.as_ref())),
            Style::new().add_modifier(Modifier::BOLD),
        ));
        let top = lines.len();
        for (index, row) in visible.iter().enumerate() {
            let selected = index == self.selected;
            let mut spans = vec![Span::raw(if selected { "› " } else { "  " })];
            spans.extend(K::row_line_more(row, list, self.list_more.as_ref()).spans);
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
    Sounds(Manage<Sounds>),
    Ivrs(Manage<Ivrs>),
    RingGroups(Manage<RingGroups>),
    Parking(Manage<Parking>),
    Paging(Manage<Paging>),
    Voicemail(Manage<Voicemail>),
    Conferences(Manage<Conferences>),
    Recordings(Manage<Recordings>),
    Trunks(Manage<Trunks>),
    OutboundRoutes(Manage<OutboundRoutes>),
    InboundRoutes(Manage<InboundRoutes>),
    Schedules(Manage<Schedules>),
    Classes(Manage<Classes>),
    Users(Manage<Users>),
    Roles(Manage<Roles>),
    Applications(Manage<Applications>),
    Vault(Manage<Vault>),
    Actuators(Manage<Actuators>),
    /// In una scatola: l'elenco porta le scelte del ripiego, più grandi
    /// delle altre sezioni.
    DynamicRoutes(Box<Manage<DynamicRoutes>>),
    /// In una scatola: la scheda porta il codice e le scelte dell'editor.
    Scripts(Box<Manage<Scripts>>),
    /// In una scatola: la scheda porta il codice dello script.
    ScriptApprovals(Box<Manage<ScriptApprovals>>),
    MyTokens(Manage<MyTokens>),
    PersonalTokens(Manage<PersonalTokens>),
}

/// Lo stesso codice per ogni sezione.
macro_rules! each {
    ($view:expr, $inner:ident => $body:expr) => {
        match $view {
            ManageView::Extensions($inner) => $body,
            ManageView::Queues($inner) => $body,
            ManageView::Sounds($inner) => $body,
            ManageView::Ivrs($inner) => $body,
            ManageView::RingGroups($inner) => $body,
            ManageView::Parking($inner) => $body,
            ManageView::Paging($inner) => $body,
            ManageView::Voicemail($inner) => $body,
            ManageView::Conferences($inner) => $body,
            ManageView::Recordings($inner) => $body,
            ManageView::Trunks($inner) => $body,
            ManageView::OutboundRoutes($inner) => $body,
            ManageView::InboundRoutes($inner) => $body,
            ManageView::Schedules($inner) => $body,
            ManageView::Classes($inner) => $body,
            ManageView::Users($inner) => $body,
            ManageView::Roles($inner) => $body,
            ManageView::Applications($inner) => $body,
            ManageView::Vault($inner) => $body,
            ManageView::Actuators($inner) => $body,
            ManageView::DynamicRoutes($inner) => $body,
            ManageView::Scripts($inner) => $body,
            ManageView::ScriptApprovals($inner) => $body,
            ManageView::MyTokens($inner) => $body,
            ManageView::PersonalTokens($inner) => $body,
        }
    };
}

impl ManageView {
    /// La sezione, se è di gestione.
    pub fn open(section: Section) -> Option<Self> {
        Some(match section {
            Section::Extensions => Self::Extensions(Manage::new()),
            Section::Queues => Self::Queues(Manage::new()),
            Section::Sounds => Self::Sounds(Manage::new()),
            Section::Ivrs => Self::Ivrs(Manage::new()),
            Section::RingGroups => Self::RingGroups(Manage::new()),
            Section::Parking => Self::Parking(Manage::new()),
            Section::Paging => Self::Paging(Manage::new()),
            Section::Voicemail => Self::Voicemail(Manage::new()),
            Section::Conferences => Self::Conferences(Manage::new()),
            Section::Recordings => Self::Recordings(Manage::new()),
            Section::Trunks => Self::Trunks(Manage::new()),
            Section::OutboundRoutes => Self::OutboundRoutes(Manage::new()),
            Section::InboundRoutes => Self::InboundRoutes(Manage::new()),
            Section::Schedules => Self::Schedules(Manage::new()),
            Section::Classes => Self::Classes(Manage::new()),
            Section::Users => Self::Users(Manage::new()),
            Section::Roles => Self::Roles(Manage::new()),
            Section::Applications => Self::Applications(Manage::new()),
            Section::Vault => Self::Vault(Manage::new()),
            Section::Actuators => Self::Actuators(Manage::new()),
            Section::DynamicRoutes => Self::DynamicRoutes(Box::default()),
            Section::Scripts => Self::Scripts(Box::default()),
            Section::ScriptApprovals => Self::ScriptApprovals(Box::default()),
            Section::MyTokens => Self::MyTokens(Manage::new()),
            Section::PersonalTokens => Self::PersonalTokens(Manage::new()),
            _ => return None,
        })
    }

    pub fn section(&self) -> Section {
        match self {
            Self::Extensions(_) => Extensions::SECTION,
            Self::Queues(_) => Queues::SECTION,
            Self::Sounds(_) => Sounds::SECTION,
            Self::Ivrs(_) => Ivrs::SECTION,
            Self::RingGroups(_) => RingGroups::SECTION,
            Self::Parking(_) => Parking::SECTION,
            Self::Paging(_) => Paging::SECTION,
            Self::Voicemail(_) => Voicemail::SECTION,
            Self::Conferences(_) => Conferences::SECTION,
            Self::Recordings(_) => Recordings::SECTION,
            Self::Trunks(_) => Trunks::SECTION,
            Self::OutboundRoutes(_) => OutboundRoutes::SECTION,
            Self::InboundRoutes(_) => InboundRoutes::SECTION,
            Self::Schedules(_) => Schedules::SECTION,
            Self::Classes(_) => Classes::SECTION,
            Self::Users(_) => Users::SECTION,
            Self::Roles(_) => Roles::SECTION,
            Self::Applications(_) => Applications::SECTION,
            Self::Vault(_) => Vault::SECTION,
            Self::Actuators(_) => Actuators::SECTION,
            Self::DynamicRoutes(_) => DynamicRoutes::SECTION,
            Self::Scripts(_) => Scripts::SECTION,
            Self::ScriptApprovals(_) => ScriptApprovals::SECTION,
            Self::MyTokens(_) => MyTokens::SECTION,
            Self::PersonalTokens(_) => PersonalTokens::SECTION,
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
