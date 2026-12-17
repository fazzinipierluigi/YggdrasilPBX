//! Pezzi comuni delle pagine di gestione (interni, code e le altre che le
//! seguono): caricamento con aggiornamento periodico, ricerca e ordinamento
//! degli elenchi, stati vuoti, errori accanto ai campi, conferma di
//! eliminazione e credenziali SIP mostrate una sola volta.
//!
//! Le pagine di gestione si renderizzano sul server in modalità `Async`
//! (`app.rs`): i dati arrivano prima dell'HTML, così dialoghi e moduli sono
//! nell'albero prodotto dal server (gli id e gli script dei dialoghi del
//! registro rust-ui funzionano solo lì). I dati che si aggiornano dal client
//! (stato di registrazione, chiamate, elenchi) non contengono dialoghi.

use crate::components::hooks::use_pagination::PaginationContext;
use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonClass, ButtonSize, ButtonVariant};
use crate::components::ui::card::{
    Card, CardContent, CardDescription, CardHeader, CardSize, CardTitle,
};
use crate::components::ui::collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger};
pub use crate::components::ui::data_grid::SortDirection;
use crate::components::ui::data_grid::{
    DataGridToolbar, Grid, GridBody, GridCell, GridCellContent, GridCellWrapper, GridHeaderCell,
    GridWrapper,
};
use crate::components::ui::dropdown_menu::{
    DropdownMenu, DropdownMenuAction, DropdownMenuAlign, DropdownMenuContent, DropdownMenuGroup,
    DropdownMenuItem, DropdownMenuLink, DropdownMenuTrigger,
};
use crate::components::ui::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use crate::components::ui::field::{
    Field, FieldContent, FieldDescription, FieldError, FieldLabel, FieldVariant,
};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::input_group::{
    InputGroup, InputGroupAddon, InputGroupAddonAlign, InputGroupInput,
};
use crate::components::ui::pagination::{
    PageDirection, PaginationItem, PaginationLink, PaginationList, PaginationNav,
    PaginationNavButton,
};
use crate::components::ui::select_native::SelectNative;
use crate::components::ui::skeleton::Skeleton;
use crate::components::ui::sonner::SonnerTrigger;
use crate::components::ui::switch::Switch;
use crate::pages::dashboard::refresh_every;
use crate::server::{
    ACCESS_DENIED, ManageError, RegistrationState, SESSION_MISSING, SipCredentials,
};
use icons::{
    ArrowDown, ArrowDownWideNarrow, ArrowUp, ArrowUpDown, ArrowUpNarrowWide, Check, ChevronDown,
    ChevronRight, Columns3, EyeOff, PanelLeft, PanelLeftClose, Pencil, Plus,
};
use leptos::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::cmp::Ordering;
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::fmt::Debug;
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tw_merge::IntoTailwindClass;

/// Ogni quanti secondi gli elenchi e gli stati si aggiornano dal client.
pub const POLL_SECONDS: u64 = 5;

// --- Funzioni pure ---------------------------------------------------------

/// `query` corrisponde a uno dei `fields`: ogni parola della ricerca (senza
/// distinzione fra maiuscole e minuscole) compare in almeno un campo. Una
/// ricerca vuota corrisponde a tutto.
pub fn matches_search(query: &str, fields: &[&str]) -> bool {
    let fields: Vec<String> = fields.iter().map(|field| field.to_lowercase()).collect();
    query
        .split_whitespace()
        .map(str::to_lowercase)
        .all(|word| fields.iter().any(|field| field.contains(&word)))
}

/// Ordine dei numeri di interni e code: prima i numeri fatti solo di cifre,
/// in ordine numerico (`9` prima di `10`), poi gli altri in ordine
/// alfabetico senza distinzione fra maiuscole e minuscole.
pub fn compare_numbers(a: &str, b: &str) -> Ordering {
    let numeric = |value: &str| !value.is_empty() && value.chars().all(|c| c.is_ascii_digit());
    match (numeric(a), numeric(b)) {
        (true, true) => {
            let trim = |value: &str| value.trim_start_matches('0').to_string();
            let (ta, tb) = (trim(a), trim(b));
            ta.len()
                .cmp(&tb.len())
                .then_with(|| ta.cmp(&tb))
                .then_with(|| a.len().cmp(&b.len()))
        }
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => compare_text(a, b),
    }
}

/// Ordine alfabetico senza distinzione fra maiuscole e minuscole.
pub fn compare_text(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// "1 interno", "3 interni".
pub fn count_label(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

/// Conteggio di un elenco filtrato: "3 interni" senza filtro, "2 di 3
/// interni" con la ricerca.
pub fn shown_label(shown: usize, total: usize, singular: &str, plural: &str) -> String {
    if shown == total {
        count_label(total, singular, plural)
    } else {
        format!("{shown} di {}", count_label(total, singular, plural))
    }
}

/// Valore di un parametro dell'URL mostrato in un avviso ("Interno 100
/// eliminato"): solo un identificatore (lettere ASCII, cifre e `_`, al più
/// 64 caratteri), altrimenti niente avviso. L'URL lo può scrivere chiunque.
pub fn notice_identifier(value: Option<String>) -> Option<String> {
    value.filter(|value| {
        !value.is_empty()
            && value.len() <= 64
            && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// Ordinamento di un elenco: colonna e verso.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub column: SortColumn,
    pub descending: bool,
}

/// Colonna dell'ordinamento.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Number,
    Name,
}

impl Sort {
    /// Dal parametro `ordine` dell'URL (`numero`, `numero-desc`, `nome`,
    /// `nome-desc`); predefinito: numero crescente.
    pub fn from_query(value: Option<&str>) -> Self {
        let (column, descending) = match value {
            Some("numero-desc") => (SortColumn::Number, true),
            Some("nome") => (SortColumn::Name, false),
            Some("nome-desc") => (SortColumn::Name, true),
            _ => (SortColumn::Number, false),
        };
        Self { column, descending }
    }

    /// Inverso di [`Sort::from_query`].
    pub fn query_value(self) -> &'static str {
        match (self.column, self.descending) {
            (SortColumn::Number, false) => "numero",
            (SortColumn::Number, true) => "numero-desc",
            (SortColumn::Name, false) => "nome",
            (SortColumn::Name, true) => "nome-desc",
        }
    }

    /// Ordinamento dopo un clic sull'intestazione di `column`: la stessa
    /// colonna inverte il verso, un'altra parte in ordine crescente.
    pub fn toggled(self, column: SortColumn) -> Self {
        if self.column == column {
            Self {
                column,
                descending: !self.descending,
            }
        } else {
            Self {
                column,
                descending: false,
            }
        }
    }

    /// Confronto di due righe dati numero e nome.
    pub fn compare(self, a: (&str, &str), b: (&str, &str)) -> Ordering {
        let ordering = match self.column {
            SortColumn::Number => compare_numbers(a.0, b.0),
            SortColumn::Name => compare_text(a.1, b.1).then_with(|| compare_numbers(a.0, b.0)),
        };
        if self.descending {
            ordering.reverse()
        } else {
            ordering
        }
    }
}

/// Errore che ripetere non risolve: sessione assente o accesso negato.
pub fn is_session_error(error: &ManageError) -> bool {
    error.message == SESSION_MISSING || error.message == ACCESS_DENIED
}

/// Errore del modulo per il campo `field`.
pub fn field_error(error: Option<ManageError>, field: &str) -> Option<String> {
    error
        .map(|error| error.sanitized())
        .filter(|error| error.field.as_deref() == Some(field))
        .map(|error| error.message)
}

/// Errore del modulo da mostrare in cima: senza campo o con un campo che il
/// modulo non ha (`fields`).
pub fn general_error(error: Option<ManageError>, fields: &[&str]) -> Option<ManageError> {
    error
        .map(|error| error.sanitized())
        .filter(|error| match &error.field {
            Some(field) => !fields.contains(&field.as_str()),
            None => true,
        })
}

// --- Caricamento -----------------------------------------------------------

/// Vero dopo l'idratazione (gli effetti girano solo nel browser): i
/// pulsanti delle azioni che servono JavaScript restano disabilitati prima.
pub fn use_hydrated() -> ReadSignal<bool> {
    let (hydrated, set_hydrated) = signal(false);
    Effect::new(move |_| set_hydrated.set(true));
    hydrated
}

/// Dati caricati sul server con la pagina e aggiornati dal client ogni
/// [`POLL_SECONDS`] secondi; `last_valid` conserva l'ultimo esito riuscito
/// da mostrare quando un aggiornamento fallisce. L'aggiornamento si ferma
/// con la sessione scaduta o l'accesso negato.
pub struct Polled<T: Send + Sync + 'static> {
    pub resource: Resource<Result<T, ManageError>>,
    pub last_valid: RwSignal<Option<T>>,
    /// Giri di aggiornamento: 0 è la lettura con la pagina.
    refresh: RwSignal<u32>,
}

impl<T: Send + Sync + 'static> Clone for Polled<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync + 'static> Copy for Polled<T> {}

impl<T: Clone + Send + Sync + 'static> Polled<T> {
    /// Il valore da mostrare: l'ultimo arrivato o, se l'aggiornamento è
    /// fallito, l'ultimo valido.
    pub fn current(&self) -> Signal<Option<T>> {
        let (resource, last_valid) = (self.resource, self.last_valid);
        Signal::derive(move || {
            resource
                .with(|outcome| match outcome {
                    Some(Ok(value)) => Some(value.clone()),
                    _ => None,
                })
                .or_else(|| last_valid.get())
        })
    }

    /// Rilegge subito (dopo un'azione), come un giro dell'aggiornamento.
    pub fn reload(&self) {
        self.refresh.update(|round| *round = round.wrapping_add(1));
    }
}

impl<T: Clone + Send + Sync + 'static> Polled<Option<T>> {
    /// Come [`Polled::current`], per i dati che possono mancare (un interno
    /// eliminato): un `None` appena arrivato non copre l'ultimo valore
    /// valido.
    ///
    /// Legge solo `last_valid`, mai la risorsa: serve alle pagine che
    /// mostrano questi dati dentro la propria `Suspense`, con il valore
    /// della pagina come ripiego (`None` sul server e prima del primo giro).
    /// Una risorsa letta lì legherebbe a sé la `Suspense`, e ogni giro
    /// dell'aggiornamento rimetterebbe il fallback: la pagina staccata e
    /// riattaccata, l'altezza che crolla e lo scorrimento riportato in cima.
    pub fn current_some(&self) -> Signal<Option<T>> {
        let last_valid = self.last_valid;
        Signal::derive(move || last_valid.get().flatten())
    }
}

/// Vedi [`Polled`].
pub fn polled<T, Fut>(fetch: impl Fn() -> Fut + Send + Sync + 'static) -> Polled<T>
where
    T: Clone + Send + Sync + Serialize + DeserializeOwned + 'static,
    Fut: Future<Output = Result<T, ManageError>> + Send + 'static,
{
    polled_every(fetch, Duration::from_secs(POLL_SECONDS))
}

/// Come [`polled`], con un intervallo diverso (le chiamate attive ogni 2 s).
pub fn polled_every<T, Fut>(
    fetch: impl Fn() -> Fut + Send + Sync + 'static,
    period: Duration,
) -> Polled<T>
where
    T: Clone + Send + Sync + Serialize + DeserializeOwned + 'static,
    Fut: Future<Output = Result<T, ManageError>> + Send + 'static,
{
    polled_rounds(move |_| fetch(), period)
}

/// Come [`polled`], ma `fetch` riceve il giro: 0 è la lettura con la
/// pagina (che può riusare dati già letti), gli altri sono gli
/// aggiornamenti e le riletture di [`Polled::reload`].
pub fn polled_from<T, Fut>(fetch: impl Fn(u32) -> Fut + Send + Sync + 'static) -> Polled<T>
where
    T: Clone + Send + Sync + Serialize + DeserializeOwned + 'static,
    Fut: Future<Output = Result<T, ManageError>> + Send + 'static,
{
    polled_rounds(fetch, Duration::from_secs(POLL_SECONDS))
}

/// Come [`polled_from`], con un intervallo diverso.
pub fn polled_from_every<T, Fut>(
    fetch: impl Fn(u32) -> Fut + Send + Sync + 'static,
    period: Duration,
) -> Polled<T>
where
    T: Clone + Send + Sync + Serialize + DeserializeOwned + 'static,
    Fut: Future<Output = Result<T, ManageError>> + Send + 'static,
{
    polled_rounds(fetch, period)
}

fn polled_rounds<T, Fut>(
    fetch: impl Fn(u32) -> Fut + Send + Sync + 'static,
    period: Duration,
) -> Polled<T>
where
    T: Clone + Send + Sync + Serialize + DeserializeOwned + 'static,
    Fut: Future<Output = Result<T, ManageError>> + Send + 'static,
{
    let refresh = RwSignal::new(0u32);
    let stopped = RwSignal::new(false);
    let last_valid: RwSignal<Option<T>> = RwSignal::new(None);
    let resource = Resource::new(move || refresh.get(), fetch);
    Effect::new(move |_| {
        // Una sola copia del valore, quella che resta in `last_valid`.
        let (fresh, session_ended) = resource.with(|outcome| match outcome {
            Some(Ok(value)) => (Some(value.clone()), false),
            Some(Err(error)) => (None, is_session_error(error)),
            None => (None, false),
        });
        if let Some(value) = fresh {
            last_valid.set(Some(value));
        }
        if session_ended {
            stopped.set(true);
        }
    });
    refresh_every(refresh, stopped, period);
    Polled {
        resource,
        last_valid,
        refresh,
    }
}

/// Righe ripetibili di un editor (passi, membri, opzioni, regole): ogni
/// riga ha un id stabile per il `<For>`, assegnato in ordine dalla prima.
/// `T` è la riga con i suoi segnali; la sua serializzazione è quella che va
/// al server.
pub struct RowList<T: Send + Sync + 'static> {
    rows: RwSignal<Vec<(usize, T)>>,
    next: StoredValue<usize>,
    initial: StoredValue<String>,
}

impl<T: Send + Sync + 'static> Clone for RowList<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync + 'static> Copy for RowList<T> {}

impl<T: Clone + Serialize + Send + Sync + 'static> RowList<T> {
    /// Le righe di partenza, con gli id da 0.
    pub fn new(initial: Vec<T>) -> Self {
        let next = initial.len();
        let payload = untrack(|| to_payload(initial.iter()));
        Self {
            rows: RwSignal::new(initial.into_iter().enumerate().collect()),
            next: StoredValue::new(next),
            initial: StoredValue::new(payload),
        }
    }

    /// Aggiunge `row` in fondo, con l'id successivo.
    pub fn add(&self, row: T) {
        let id = self.next.get_value();
        self.next.set_value(id + 1);
        self.rows.update(|rows| rows.push((id, row)));
    }

    /// Toglie la riga `id`.
    pub fn remove(&self, id: usize) {
        self.rows
            .update(|rows| rows.retain(|(other, _)| *other != id));
    }

    /// Posizione della riga `id` da 1 (0 se non c'è più).
    pub fn number(&self, id: usize) -> usize {
        self.rows
            .with(|rows| rows.iter().position(|(other, _)| *other == id))
            .map_or(0, |index| index + 1)
    }

    /// Gli id, nell'ordine delle righe.
    pub fn ids(&self) -> Vec<usize> {
        self.rows
            .with(|rows| rows.iter().map(|(id, _)| *id).collect())
    }

    /// Nessuna riga.
    pub fn is_empty(&self) -> bool {
        self.rows.with(Vec::is_empty)
    }

    /// Le righe con il loro id, nell'ordine.
    pub fn rows(&self) -> Vec<(usize, T)> {
        self.rows.get()
    }

    /// Le righe, nell'ordine.
    pub fn values(&self) -> Vec<T> {
        self.rows
            .with(|rows| rows.iter().map(|(_, row)| row.clone()).collect())
    }

    /// Le righe come JSON (un array).
    pub fn payload(&self) -> String {
        self.rows
            .with(|rows| to_payload(rows.iter().map(|(_, row)| row)))
    }

    /// Le righe sono cambiate rispetto a quelle di partenza (valori, numero
    /// o ordine).
    pub fn changed(&self) -> Signal<bool> {
        let list = *self;
        Signal::derive(move || {
            list.initial
                .with_value(|initial| list.payload() != *initial)
        })
    }
}

/// Le righe `rows` come array JSON.
fn to_payload<'a, T: Serialize + 'a>(rows: impl Iterator<Item = &'a T>) -> String {
    serde_json::to_string(&rows.collect::<Vec<_>>()).unwrap_or_default()
}

/// Le righe di `list`, una per id: `row` riceve l'id e la riga.
#[component]
pub fn RepeatableRows<T, F, V>(list: RowList<T>, row: F) -> impl IntoView
where
    T: Clone + Serialize + Send + Sync + 'static,
    F: Fn(usize, T) -> V + Clone + Send + Sync + 'static,
    V: IntoView + 'static,
{
    view! {
        <For
            each=move || list.rows()
            key=|(id, _)| *id
            children=move |(id, item)| row(id, item)
        />
    }
}

// --- Componenti ------------------------------------------------------------

/// Caricamento (solo nel client: la pagina arriva dal server con i dati):
/// tre righe di `Skeleton` e il testo per chi usa un lettore di schermo.
#[component]
pub fn Loading() -> impl IntoView {
    view! {
        <div role="status" class="flex flex-col gap-2">
            <span class="sr-only">"Caricamento…"</span>
            <Skeleton class="h-8 w-full" />
            <Skeleton class="h-8 w-full" />
            <Skeleton class="h-8 w-2/3" />
        </div>
    }
    .into_any()
}

/// Avviso d'errore di un'operazione (messaggio dall'elenco chiuso); con la
/// sessione scaduta anche il collegamento al login del tenant.
#[component]
pub fn ErrorAlert(error: ManageError, #[prop(into)] tenant: String) -> impl IntoView {
    let error = error.sanitized();
    let login = (error.message == SESSION_MISSING).then(|| format!("/{tenant}/login"));
    // Chi blocca l'operazione (la credenziale usata da attuatori…): un
    // elenco, una voce per riga, non il testo del messaggio.
    let users = (!error.users.is_empty()).then(|| {
        let items = error
            .users
            .iter()
            .map(|user| view! { <li>{user.clone()}</li> })
            .collect_view();
        view! {
            <span class="mt-1 block text-xs font-medium">{crate::vault::IN_USE_LIST}</span>
            <ul class="mt-1 flex list-disc flex-col gap-0.5 pl-5" data-name="InUseList">{items}</ul>
        }
    });
    view! {
        <DestructiveAlert attr:role="alert">
            <AlertDescription>
                {error.message}
                {login
                    .map(|href| {
                        view! {
                            " "
                            <a class="font-medium underline underline-offset-4" href=href rel="external">
                                "Accedi di nuovo"
                            </a>
                        }
                    })}
                {users}
            </AlertDescription>
        </DestructiveAlert>
    }
    .into_any()
}

/// Avviso di un'operazione riuscita, in pagina e come toast (Sonner).
#[component]
pub fn SuccessNotice(#[prop(into)] message: String) -> impl IntoView {
    let shown = message.clone();
    view! {
        <Alert class="border-green-600/40 text-green-700 dark:text-green-400" attr:role="status">
            <AlertDescription>{shown}</AlertDescription>
        </Alert>
        <Toast message=message />
    }
    .into_any()
}

/// Tentativi (ogni 100 ms, 15 s in tutto) di [`show_toast`] mentre il
/// contenitore dei toast (montato da `AppShell` dopo l'idratazione) o il
/// caricatore di Sonner non ci sono ancora.
const TOAST_ATTEMPTS: u32 = 150;

/// Mostra il toast del `SonnerTrigger` `trigger` come il sito di rust-ui:
/// carica Sonner con `window.LazySonner.load()` (lazy_load_sonner.js; sonner.js
/// è un modulo e non espone funzioni) e simula il clic sul trigger, da cui
/// sonner.js legge titolo e variante (`data-toast-*`). Nessun codice costruito
/// a runtime: il testo resta un dato. Senza Sonner, nessun toast (resta
/// l'avviso in pagina).
fn show_toast(trigger: web_sys::HtmlElement, attempts: u32) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    let Some(window) = web_sys::window() else {
        return;
    };
    let toaster = window
        .document()
        .and_then(|document| {
            document
                .query_selector("[data-name=SonnerList]")
                .ok()
                .flatten()
        })
        .is_some();
    let loader = js_sys::Reflect::get(&window, &"LazySonner".into())
        .ok()
        .filter(|loader| loader.is_object());
    let load = loader.as_ref().and_then(|loader| {
        js_sys::Reflect::get(loader, &"load".into())
            .ok()
            .and_then(|load| load.dyn_into::<js_sys::Function>().ok())
    });
    match (toaster, loader, load) {
        (true, Some(loader), Some(load)) => {
            let Ok(promise) = load
                .call0(&loader)
                .and_then(|value| value.dyn_into::<js_sys::Promise>())
            else {
                return;
            };
            let click = Closure::once(move |_: wasm_bindgen::JsValue| trigger.click());
            let _ = promise.then(&click);
            // La promessa chiama la chiusura una volta sola, più tardi.
            click.forget();
        }
        _ if attempts < TOAST_ATTEMPTS => {
            set_timeout(
                move || show_toast(trigger, attempts + 1),
                Duration::from_millis(100),
            );
        }
        _ => {}
    }
}

/// Toast (Sonner, variante predefinita) con `message`, mostrato una volta
/// quando il componente arriva nella pagina: un effetto (solo nel browser,
/// sia dopo l'idratazione sia quando il client lo crea dopo un'azione)
/// chiama Sonner ([`show_toast`]). Nessuno script inline: quelli creati dal
/// client non si eseguono.
#[component]
pub fn Toast(#[prop(into)] message: String) -> impl IntoView {
    let holder = NodeRef::<leptos::html::Span>::new();
    Effect::new(move |_| {
        use wasm_bindgen::JsCast;
        if let Some(trigger) = holder
            .get()
            .and_then(|span| span.first_element_child())
            .and_then(|trigger| trigger.dyn_into::<web_sys::HtmlElement>().ok())
        {
            show_toast(trigger, 0);
        }
    });
    // sonner.js inserisce il titolo come HTML: il testo arriva già escapato.
    view! {
        <span node_ref=holder class="hidden">
            <SonnerTrigger
                title=escape_html(&message)
                description=""
                class="hidden"
                attr:r#type="button"
                attr:aria-hidden="true"
                attr:tabindex="-1"
            >
                ""
            </SonnerTrigger>
        </span>
    }
    .into_any()
}

/// Testo con `&`, `<`, `>`, `"` e `'` come entità HTML.
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Avviso neutro (informazioni, dati non disponibili).
#[component]
pub fn InfoNotice(#[prop(into)] message: String) -> impl IntoView {
    view! {
        <Alert class="text-muted-foreground" attr:role="status">
            <AlertDescription>{message}</AlertDescription>
        </Alert>
    }
    .into_any()
}

/// Classi dell'`Alert` di avvertimento (ambra).
pub const WARNING_ALERT_CLASS: &str = "border-amber-500/60 text-amber-800 dark:text-amber-300";

/// Classi dell'`Alert` di errore o pericolo.
pub const DESTRUCTIVE_ALERT_CLASS: &str = "border-destructive/60 text-destructive";

/// `Alert` di avvertimento (ambra). Ruolo e `data-name` si passano con
/// `attr:`, come all'`Alert`.
#[component]
pub fn WarningAlert(#[prop(optional, into)] class: String, children: Children) -> impl IntoView {
    let class = tw_merge::tw_merge!(WARNING_ALERT_CLASS, class);
    view! { <Alert class=class>{children()}</Alert> }
}

/// `Alert` di errore o pericolo. Ruolo e `data-name` si passano con
/// `attr:`, come all'`Alert`.
#[component]
pub fn DestructiveAlert(
    #[prop(optional, into)] class: String,
    children: Children,
) -> impl IntoView {
    let class = tw_merge::tw_merge!(DESTRUCTIVE_ALERT_CLASS, class);
    view! { <Alert class=class>{children()}</Alert> }
}

/// Avviso per chi ha JavaScript disattivato: le modifiche lo richiedono.
#[component]
pub fn NoScriptNotice() -> impl IntoView {
    view! {
        <noscript>
            <p class="rounded-md border border-destructive/50 px-4 py-3 text-sm text-destructive">
                "Per creare, modificare ed eliminare serve JavaScript attivo nel browser."
            </p>
        </noscript>
    }
    .into_any()
}

/// Stato vuoto di un elenco (`Empty`): icona facoltativa, titolo,
/// spiegazione e azione (per esempio "Nuovo interno").
#[component]
pub fn EmptyState(
    title: &'static str,
    #[prop(into)] description: String,
    #[prop(optional_no_strip)] action: Option<AnyView>,
    #[prop(optional)] icon: Option<AnyView>,
) -> impl IntoView {
    view! {
        <Empty class="gap-3 p-6">
            <EmptyHeader>
                {icon.map(|icon| view! { <EmptyMedia variant=EmptyMediaVariant::Icon>{icon}</EmptyMedia> })}
                <EmptyTitle class="text-base">{title}</EmptyTitle>
                <EmptyDescription class="max-w-prose">{description}</EmptyDescription>
            </EmptyHeader>
            {action.map(|action| view! { <EmptyContent>{action}</EmptyContent> })}
        </Empty>
    }
    .into_any()
}

/// Casella di ricerca di un elenco: con JavaScript filtra mentre si scrive,
/// senza ricarica la pagina con `?q=` (il server filtra allo stesso modo).
#[component]
pub fn SearchBox(
    search: RwSignal<String>,
    /// Ordine corrente: senza JavaScript la ricerca lo conserva. Assente
    /// negli elenchi con un ordine fisso (rotte in uscita).
    #[prop(optional)]
    sort: Option<RwSignal<Sort>>,
    placeholder: &'static str,
    /// Invio (Enter) che ricarica la pagina con `?q=`: per gli elenchi che
    /// cercano sul server (paginati). Il filtro mentre si scrive resta.
    #[prop(optional)]
    submit: bool,
) -> impl IntoView {
    view! {
        <form
            method="get"
            role="search"
            class="w-full max-w-sm"
            on:submit=move |event| {
                if !submit {
                    event.prevent_default();
                }
            }
        >
            <label for="search" class="sr-only">
                "Cerca"
            </label>
            <Input
                id="search"
                name="q"
                r#type=InputType::Search
                placeholder=placeholder
                autocomplete="off"
                bind_value=search
                attr:value=search.get_untracked()
            />
            {sort
                .map(|sort| {
                    view! {
                        <input type="hidden"
                            name="ordine"
                            value=sort.get_untracked().query_value()
                            prop:value=move || sort.get().query_value()
                        />
                    }
                })}
        </form>
    }
    .into_any()
}

/// `href` dell'elenco con la ricerca `query` e l'ordine `sort`.
pub fn sort_href(query: &str, sort: Sort) -> String {
    if query.trim().is_empty() {
        format!("?ordine={}", sort.query_value())
    } else {
        format!(
            "?q={}&ordine={}",
            encode_query(query.trim()),
            sort.query_value()
        )
    }
}

/// Ordinamento del server per una colonna di [`ListGrid`] (interni, code,
/// trunk): `href` GET `?ordine=…` (con la ricerca) e, con JavaScript, il
/// cambio d'ordine senza ricaricare.
pub fn grid_sort(sort: RwSignal<Sort>, search: RwSignal<String>, column: SortColumn) -> GridSort {
    let descending = |direction: SortDirection| direction == SortDirection::Desc;
    GridSort {
        direction: Signal::derive(move || {
            let current = sort.get();
            match (current.column == column, current.descending) {
                (false, _) => SortDirection::None,
                (true, false) => SortDirection::Asc,
                (true, true) => SortDirection::Desc,
            }
        }),
        href: Callback::new(move |direction: SortDirection| {
            sort_href(
                &search.get(),
                Sort {
                    column,
                    descending: descending(direction),
                },
            )
        }),
        select: Some(Callback::new(move |direction: SortDirection| {
            sort.set(Sort {
                column,
                descending: descending(direction),
            })
        })),
    }
}

/// `href` di "Cancella la ricerca": l'elenco senza ricerca, nello stesso
/// ordine.
pub fn clear_search_href(sort: Sort) -> String {
    format!("?ordine={}", sort.query_value())
}

/// Codifica di un valore per la query dell'URL (caratteri non alfanumerici
/// come `%XX`).
pub fn encode_query(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// Query dell'URL (senza `?`) con i parametri non vuoti di `params`, nel
/// loro ordine e con i valori codificati; vuota se lo sono tutti.
pub fn query_string(params: &[(&str, &str)]) -> String {
    params
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| format!("{name}={}", encode_query(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Avviso dell'esito dall'URL (`?esito=…`): solo i valori di `table`, con
/// il loro testo fisso, perché l'URL lo può scrivere chiunque.
pub fn notice(outcome: Option<String>, table: &[(&str, &'static str)]) -> Option<&'static str> {
    let outcome = outcome?;
    table
        .iter()
        .find(|(value, _)| *value == outcome)
        .map(|(_, text)| *text)
}

/// La scheda dall'URL (`?scheda=…`) fra le `tabs` (valore dell'URL ed
/// etichetta) per cui `allowed` è vera; la prima se manca, non è nota o non
/// è permessa.
pub fn tab_of(
    tabs: &[(&'static str, &'static str)],
    value: Option<&str>,
    allowed: impl Fn(&str) -> bool,
) -> &'static str {
    let first = tabs.first().map_or("", |(tab, _)| *tab);
    value
        .and_then(|value| tabs.iter().find(|(tab, _)| *tab == value && allowed(tab)))
        .map_or(first, |(tab, _)| *tab)
}

/// Data e ora, o `never`.
pub fn when(unix: Option<i64>, never: &'static str) -> AnyView {
    match unix {
        Some(unix) => crate::pages::dashboard::format_restart(unix).into_any(),
        None => view! { <span class="text-muted-foreground">{never}</span> }.into_any(),
    }
}

/// `Badge` di un interruttore: `on_label` pieno se acceso, `off_label`
/// secondario se spento.
pub fn state_badge(on: bool, on_label: &'static str, off_label: &'static str) -> AnyView {
    let (variant, text) = if on {
        (BadgeVariant::Default, on_label)
    } else {
        (BadgeVariant::Secondary, off_label)
    };
    view! { <Badge variant=variant>{text}</Badge> }.into_any()
}

/// `Badge` dello stato di un'applicazione o di un token: secondario se
/// attivo, con il contorno altrimenti.
pub fn status_badge(active: bool, label: &'static str) -> AnyView {
    let variant = if active {
        BadgeVariant::Secondary
    } else {
        BadgeVariant::Outline
    };
    view! { <Badge variant=variant>{label}</Badge> }.into_any()
}

/// Campo di testo, con l'errore del campo `field` del server.
#[component]
pub fn TextInput(
    #[prop(into)] id: String,
    field: &'static str,
    label: &'static str,
    #[prop(optional)] hint: Option<&'static str>,
    #[prop(optional)] read_only: bool,
    value: RwSignal<String>,
    #[prop(into)] error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let message = move || field_error(error.get(), field);
    let invalid = move || if message().is_some() { "true" } else { "false" };
    view! {
        <Field class="gap-2" attr:data-invalid=invalid>
            <FieldLabel html_for=id.clone()>{label}</FieldLabel>
            <Input
                id=id
                readonly=read_only
                autocomplete="off"
                bind_value=value
                attr:aria-invalid=invalid
            />
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
            {move || message().map(|message| view! { <FieldError>{message}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Stato di registrazione come `Badge`: registrato, non registrato, non
/// noto o non disponibile.
#[component]
pub fn RegistrationBadge(state: RegistrationState) -> impl IntoView {
    // Il rosso pieno di `Destructive` su ogni telefono spento urla: per "non
    // registrato" il contorno col colore del tema.
    let (variant, class) = match state {
        RegistrationState::Registered => (BadgeVariant::Default, "font-medium"),
        RegistrationState::NotRegistered => (
            BadgeVariant::Outline,
            "font-medium border-destructive/50 text-destructive",
        ),
        RegistrationState::Unknown | RegistrationState::Unavailable => {
            (BadgeVariant::Muted, "font-medium")
        }
    };
    view! { <Badge variant=variant class=class>{state.label()}</Badge> }.into_any()
}

/// Campo di testo del modulo con etichetta, suggerimento ed errore del
/// server accanto. `pattern`/`maxlength` ripetono i limiti del dominio solo
/// come aiuto: l'autorità è il server.
#[component]
pub fn TextField(
    name: &'static str,
    label: &'static str,
    #[prop(into, optional)] value: String,
    #[prop(optional)] hint: Option<&'static str>,
    /// Obbligatorio (anche reattivo: per esempio solo in un modo del
    /// modulo); senza, l'etichetta dice "(facoltativo)".
    #[prop(into, optional)]
    required: MaybeProp<bool>,
    #[prop(optional)] pattern: Option<&'static str>,
    #[prop(optional)] maxlength: Option<u16>,
    #[prop(optional)] placeholder: Option<&'static str>,
    #[prop(optional)] autofocus: bool,
    /// Tipo del campo (testo se assente).
    #[prop(optional)]
    input_type: InputType,
    /// Segnale aggiornato a ogni modifica del campo (anteprime nel client).
    #[prop(optional)]
    bind: Option<RwSignal<String>>,
    /// `autocomplete` del campo; `off` se assente.
    #[prop(optional)]
    autocomplete: Option<&'static str>,
    #[prop(optional)] min: Option<&'static str>,
    #[prop(optional)] max: Option<&'static str>,
    #[prop(into)] error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let id = format!("field-{name}");
    let hint_id = format!("{id}-hint");
    let error_id = format!("{id}-error");
    let message = move || field_error(error.get(), name);
    let described_by = {
        let hint_id = hint_id.clone();
        let error_id = error_id.clone();
        move || {
            let mut ids = Vec::new();
            if hint.is_some() {
                ids.push(hint_id.clone());
            }
            if message().is_some() {
                ids.push(error_id.clone());
            }
            ids.join(" ")
        }
    };
    let invalid = move || if message().is_some() { "true" } else { "false" };
    view! {
        <Field class="gap-2" attr:data-invalid=invalid>
            <FieldLabel html_for=id.clone()>
                {label}
                {move || {
                    (!required.get().unwrap_or(false))
                        .then(|| {
                            view! { <span class="font-normal text-muted-foreground">"(facoltativo)"</span> }
                        })
                }}
            </FieldLabel>
            <Input
                id=id
                name=name
                r#type=input_type
                attr:required=move || required.get().unwrap_or(false)
                autofocus=autofocus
                autocomplete=autocomplete.unwrap_or("off")
                attr:min=min
                attr:max=max
                on:input=move |event| {
                    if let Some(bind) = bind {
                        bind.set(event_target_value(&event));
                    }
                }
                attr:value=value
                attr:pattern=pattern
                attr:maxlength=maxlength
                attr:placeholder=placeholder
                attr:title=hint
                attr:aria-invalid=invalid
                attr:aria-describedby=described_by
            />
            {hint
                .map(|hint| {
                    view! { <FieldDescription attr:id=hint_id class="text-xs">{hint}</FieldDescription> }
                })}
            {move || {
                message()
                    .map(|message| {
                        view! {
                            <div id=error_id.clone()>
                                <FieldError>{message}</FieldError>
                            </div>
                        }
                    })
            }}
        </Field>
    }
    .into_any()
}

/// Campo di sola lettura (numero di un elemento già creato).
#[component]
pub fn ReadOnlyField(
    label: &'static str,
    #[prop(into)] value: String,
    hint: &'static str,
) -> impl IntoView {
    let id = format!("field-ro-{}", slug(label));
    let hint_id = format!("{id}-hint");
    view! {
        <Field class="gap-2">
            <FieldLabel html_for=id.clone()>{label}</FieldLabel>
            <Input
                id=id
                readonly=true
                class="bg-muted/40 font-mono"
                attr:value=value
                attr:aria-describedby=hint_id.clone()
            />
            <FieldDescription attr:id=hint_id class="text-xs">{hint}</FieldDescription>
        </Field>
    }
    .into_any()
}

/// Identificatore da un'etichetta: lettere e cifre ASCII minuscole, il resto
/// come `-`.
fn slug(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

/// Menu a tendina del modulo (`SelectNative`) con etichetta, suggerimento ed
/// errore del server: `options` sono coppie valore-testo, `selected` il
/// valore scelto. Funziona anche senza JavaScript (`name` sul `<select>`).
#[component]
pub fn SelectField(
    name: &'static str,
    label: &'static str,
    options: Vec<(String, String)>,
    #[prop(into)] selected: String,
    #[prop(optional_no_strip)] error: Option<String>,
    #[prop(optional)] hint: Option<&'static str>,
    /// Segnale aggiornato a ogni scelta (parti del modulo che dipendono
    /// dalla scelta, nel client).
    #[prop(optional)]
    bind: Option<RwSignal<String>>,
) -> impl IntoView {
    let value = RwSignal::new(selected.clone()).read_only();
    let on_change = Callback::new(move |event: leptos::ev::Event| {
        if let Some(bind) = bind {
            bind.set(event_target_value(&event));
        }
    });
    let invalid = if error.is_some() { "true" } else { "false" };
    let options = options
        .into_iter()
        .map(|(option, text)| {
            let chosen = option == selected;
            view! {
                <option value=option selected=chosen>
                    {text}
                </option>
            }
        })
        .collect_view();
    view! {
        <Field class="gap-2" attr:data-invalid=invalid>
            <FieldLabel html_for=name>{label}</FieldLabel>
            <SelectNative id=name name=name value=value on_change=on_change>
                {options}
            </SelectNative>
            {hint.map(|hint| view! { <FieldDescription class="text-xs">{hint}</FieldDescription> })}
            {error.map(|error| view! { <FieldError>{error}</FieldError> })}
        </Field>
    }
    .into_any()
}

/// Interruttore del modulo (`Switch`) con etichetta e spiegazione; il valore
/// viaggia in un campo nascosto `name` (`true`/`false`). Cambiarlo richiede
/// JavaScript; senza, il modulo invia il valore iniziale.
#[component]
pub fn CheckField(
    name: &'static str,
    label: &'static str,
    #[prop(into)] description: String,
    checked: bool,
    /// Segnale con il valore corrente (parti del modulo che ne dipendono,
    /// nel client); senza, uno interno.
    #[prop(optional)]
    bind: Option<RwSignal<bool>>,
) -> impl IntoView {
    let id = format!("field-{name}");
    let value = bind.unwrap_or_else(|| RwSignal::new(checked));
    let text = move |checked: bool| if checked { "true" } else { "false" };
    // Il clic sull'etichetta arriva al pulsante dello Switch e da lì a questo
    // contenitore: un solo cambio per clic.
    view! {
        <Field variant=FieldVariant::Horizontal class="items-start gap-3">
            <span class="flex pt-0.5" on:click=move |_| value.update(|checked| *checked = !*checked)>
                <Switch id=id.clone() checked=checked aria_label=label />
            </span>
            <FieldContent>
                <FieldLabel html_for=id>{label}</FieldLabel>
                <FieldDescription class="text-xs">{description}</FieldDescription>
            </FieldContent>
            <input type="hidden" name=name value=text(checked) prop:value=move || text(value.get()) />
        </Field>
    }
    .into_any()
}

/// Paginazione (`Pagination` del registro) con "Pagina precedente", la
/// pagina prima, quella corrente, quella dopo (se `has_next`) e "Pagina
/// successiva". `page` è l'indice della pagina come nel server (0 = la
/// prima, mostrata come 1); `href(n)` è l'indirizzo della pagina di indice
/// `n`. I collegamenti ricaricano la pagina (`rel="external"`).
#[component]
pub fn PaginationBar(page: u32, has_next: bool, href: Rc<dyn Fn(u32) -> String>) -> impl IntoView {
    let current = page + 1;
    let mut numbers = Vec::new();
    if page > 0 {
        numbers.push(current - 1);
    }
    numbers.push(current);
    if has_next {
        numbers.push(current + 1);
    }
    let hrefs: Vec<(u32, String)> = numbers
        .iter()
        .map(|&number| (number, href(number - 1)))
        .collect();
    let prev_href = if page > 0 {
        href(page - 1)
    } else {
        "#".to_string()
    };
    let next_href = if has_next {
        href(page + 1)
    } else {
        "#".to_string()
    };
    provide_context(PaginationContext {
        current_page: Memo::new(move |_| current),
        page_href: Callback::new(move |number: u32| {
            hrefs
                .iter()
                .find(|(candidate, _)| *candidate == number)
                .map(|(_, href)| href.clone())
                .unwrap_or_else(|| "#".to_string())
        }),
        prev_href: Signal::stored(prev_href),
        next_href: Signal::stored(next_href),
        is_first_page: Signal::stored(page == 0),
        aria_current: Callback::new(move |number: u32| if number == current { "page" } else { "" }),
    });
    view! {
        <PaginationNav class="mx-0 w-auto justify-end" attr:aria-label="Pagine">
            <PaginationList>
                <PaginationItem>
                    <PaginationNavButton direction=PageDirection::Previous />
                </PaginationItem>
                {numbers
                    .into_iter()
                    .map(|number| view! { <PaginationItem><PaginationLink page=number /></PaginationItem> })
                    .collect_view()}
                {has_next
                    .then(|| {
                        view! {
                            <PaginationItem>
                                <PaginationNavButton direction=PageDirection::Next />
                            </PaginationItem>
                        }
                    })}
            </PaginationList>
        </PaginationNav>
    }
    .into_any()
}

/// Coppia etichetta-valore di una scheda di sola lettura.
#[component]
pub fn DetailItem(label: &'static str, children: Children) -> impl IntoView {
    view! {
        <div data-name="DetailItem" class="flex flex-col gap-1">
            <dt class="text-sm text-muted-foreground">{label}</dt>
            <dd class="text-sm">{children()}</dd>
        </div>
    }
    .into_any()
}

/// Conferma di eliminazione (dialogo del registro, renderizzato dal server
/// con la pagina): se `blockers` non è vuoto spiega che l'elemento non si
/// può eliminare ed elenca le rotte in entrata che lo usano, con il
/// collegamento a ciascuna; altrimenti chiede conferma e `confirm` (il
/// modulo dell'azione) elimina.
#[component]
pub fn DeleteCard(
    /// "Elimina interno".
    title: &'static str,
    /// Spiegazione delle conseguenze.
    #[prop(into)]
    description: String,
    /// Domanda del dialogo ("Eliminare l'interno 100?").
    #[prop(into)]
    question: String,
    /// Rotte in entrata che bloccano l'eliminazione.
    blockers: Vec<String>,
    /// Rotte in uscita che bloccano l'eliminazione (per un trunk).
    #[prop(optional)]
    outbound_blockers: Vec<String>,
    /// Rotte che bloccano l'eliminazione ma che l'utente non vede (senza
    /// `Routes: Elenco`): solo quante sono.
    #[prop(optional)]
    hidden_blockers: u32,
    /// Altri elementi che bloccano (IVR, ring group, code…), già in italiano.
    #[prop(optional)]
    other_blockers: Vec<String>,
    /// Altri elementi che bloccano ma che l'utente non vede: solo quanti.
    #[prop(optional)]
    hidden_others: u32,
    /// Spiegazione del blocco al posto di quella predefinita (destinazione
    /// di rotte in entrata).
    #[prop(optional_no_strip)]
    blocked_description: Option<String>,
    /// Con `Routes: Lettura` i nomi delle rotte sono collegamenti.
    link_routes: bool,
    /// Avviso che non blocca (per esempio le code di cui l'interno è
    /// membro), mostrato nel dialogo.
    #[prop(optional_no_strip)]
    warning: Option<String>,
    /// Tenant, per i collegamenti alle rotte.
    #[prop(into)]
    tenant: String,
    /// "l'interno", "la coda".
    subject: &'static str,
    /// Modulo con il pulsante di conferma (usato solo senza blocchi),
    /// costruito dentro il dialogo (`use_dialog_trigger_id`).
    #[prop(into)]
    confirm: ViewFnOnce,
    /// Errore dell'ultima eliminazione.
    #[prop(into)]
    error: Signal<Option<ManageError>>,
) -> impl IntoView {
    let blocked = !blockers.is_empty()
        || !outbound_blockers.is_empty()
        || hidden_blockers > 0
        || !other_blockers.is_empty()
        || hidden_others > 0;
    let others = other_blockers
        .into_iter()
        .map(|name| view! { <li>{name}</li> })
        .collect_view();
    let hidden_other = (hidden_others > 0).then(|| {
        view! { <li>{count_label(hidden_others as usize, "altro elemento che non puoi vedere", "altri elementi che non puoi vedere")}</li> }
    });
    // Con rotte dei due versi ogni nome dice di quale verso è.
    let both_kinds = !outbound_blockers.is_empty();
    let error_tenant = tenant.clone();
    let route_item = move |route: String, section: &'static str, kind: &'static str| {
        let kind = both_kinds.then(|| {
            view! { <span class="text-muted-foreground">{format!(" ({kind})")}</span> }
        });
        if !link_routes {
            return view! {
                <li>
                    <span class="font-mono">{route}</span>
                    {kind}
                </li>
            }
            .into_any();
        }
        let href = format!("/{tenant}/admin/{section}/{route}");
        view! {
            <li>
                <a class="font-mono underline underline-offset-4" href=href rel="external">
                    {route}
                </a>
                {kind}
            </li>
        }
        .into_any()
    };
    let routes = outbound_blockers
        .into_iter()
        .map(|route| route_item(route, "outbound-routes", "in uscita"))
        .chain(
            blockers
                .into_iter()
                .map(|route| route_item(route, "inbound-routes", "in entrata")),
        )
        .collect_view();
    let hidden = (hidden_blockers > 0).then(|| {
        view! {
            <li>
                {hidden_routes_label(hidden_blockers)}
                <span class="text-muted-foreground">
                    ": chiedi a chi gestisce le rotte"
                </span>
            </li>
        }
    });
    let dialog_description = if blocked {
        blocked_description.unwrap_or_else(|| default_blocked_description(subject))
    } else {
        DELETE_IRREVERSIBLE.to_string()
    };
    view! {
        <Card class="scroll-mt-16 gap-4 border-destructive/40 py-4" attr:id="elimina">
            <CardHeader class="px-4">
                <CardTitle>{title}</CardTitle>
                <CardDescription>{description}</CardDescription>
            </CardHeader>
            <CardContent class="px-4">
                <div class="flex flex-col gap-4">
                    {move || {
                        error
                            .get()
                            .map(|error| view! { <ErrorAlert error=error tenant=error_tenant.clone() /> })
                    }}
                    <AlertDialog>
                        <AlertDialogTrigger variant=ButtonVariant::Destructive>{title}</AlertDialogTrigger>
                        <AlertDialogContent class="max-w-lg">
                            <AlertDialogBody>
                                <AlertDialogHeader>
                                    <AlertDialogTitle>{question}</AlertDialogTitle>
                                    <AlertDialogDescription>{dialog_description}</AlertDialogDescription>
                                </AlertDialogHeader>
                                {warning
                                    .filter(|_| !blocked)
                                    .map(|warning| {
                                        view! {
                                            <p data-name="DeleteWarning" class="text-sm text-amber-700 dark:text-amber-400">
                                                {warning}
                                            </p>
                                        }
                                    })}
                                {blocked
                                    .then(|| {
                                        view! {
                                            <ul data-name="DeleteBlockers" class="flex list-disc flex-col gap-1 pl-6 text-sm">
                                                {routes}
                                                {hidden}
                                                {others}
                                                {hidden_other}
                                            </ul>
                                        }
                                    })}
                                <AlertDialogFooter>
                                    <AlertDialogClose>{if blocked { "Chiudi" } else { "Annulla" }}</AlertDialogClose>
                                    {(!blocked).then(|| confirm.run())}
                                </AlertDialogFooter>
                            </AlertDialogBody>
                        </AlertDialogContent>
                    </AlertDialog>
                </div>
            </CardContent>
        </Card>
    }
    .into_any()
}

/// Asterisk non risponde alla lettura degli stati di registrazione.
pub const REGISTRATION_UNAVAILABLE: &str =
    "Stato di registrazione non disponibile: Asterisk non risponde. Riprova tra poco.";

/// Avviso della conferma di un'eliminazione senza blocchi.
pub const DELETE_IRREVERSIBLE: &str = "L'operazione non si può annullare.";

/// Spiegazione predefinita di un'eliminazione bloccata (`subject`:
/// "l'interno", "la coda").
pub fn default_blocked_description(subject: &str) -> String {
    format!(
        "Non puoi eliminare {subject} finché è la destinazione di queste rotte in entrata: cambia prima la loro destinazione o eliminale."
    )
}

/// "1 rotta che non puoi vedere", "2 rotte che non puoi vedere".
pub fn hidden_routes_label(count: u32) -> String {
    if count == 1 {
        "1 rotta che non puoi vedere".to_string()
    } else {
        format!("{count} rotte che non puoi vedere")
    }
}

/// Script del pulsante "Copia": copia il testo dell'elemento indicato da
/// `data-copy-target` (il valore, se è un campo) con l'API degli appunti, o
/// con `execCommand` dove manca (per esempio su HTTP non locale), e per un
/// istante mostra "Copiato".
pub const COPY_SCRIPT: &str = "var b=this,t=document.getElementById(b.getAttribute('data-copy-target'));if(!t){return;}var v=t.tagName==='INPUT'?t.value:t.textContent;var done=function(){var o=b.getAttribute('data-label')||b.textContent;b.setAttribute('data-label',o);b.textContent='Copiato';setTimeout(function(){b.textContent=o;},1500);};var fallback=function(){var a=document.createElement('textarea');a.value=v;a.setAttribute('readonly','');a.style.position='fixed';a.style.opacity='0';document.body.appendChild(a);a.select();try{if(document.execCommand('copy')){done();}}catch(e){}document.body.removeChild(a);};if(navigator.clipboard&&window.isSecureContext){navigator.clipboard.writeText(v).then(done,fallback);}else{fallback();}";

/// Pulsante che copia il testo dell'elemento con id `target`. `inline`:
/// leggero, dentro un `InputGroupAddon` accanto al campo da copiare.
#[component]
pub fn CopyButton(
    #[prop(into)] target: String,
    label: &'static str,
    #[prop(optional)] inline: bool,
) -> impl IntoView {
    let (variant, class) = if inline {
        (ButtonVariant::Ghost, "h-7 px-2")
    } else {
        (ButtonVariant::Outline, "")
    };
    view! {
        <Button
            variant=variant
            size=ButtonSize::Sm
            class=class
            attr:r#type="button"
            attr:data-copy-target=target
            attr:onclick=COPY_SCRIPT
        >
            {label}
        </Button>
    }
    .into_any()
}

/// Valore di sola lettura da copiare (credenziali SIP): `Field` con
/// l'etichetta e un `InputGroup` col campo e, se `copy`, il pulsante "Copia".
#[component]
pub fn CopyField(
    label: &'static str,
    /// Id del campo, bersaglio del pulsante "Copia".
    id: &'static str,
    #[prop(into)] value: String,
    #[prop(default = true)] copy: bool,
) -> impl IntoView {
    view! {
        <Field class="gap-1.5">
            <FieldLabel html_for=id class="text-xs font-normal text-muted-foreground">{label}</FieldLabel>
            <InputGroup>
                <InputGroupInput id=id readonly=true class="font-mono read-only:bg-transparent" attr:value=value />
                {copy
                    .then(|| {
                        view! {
                            <InputGroupAddon align=InputGroupAddonAlign::InlineEnd>
                                <CopyButton target=id label="Copia" inline=true />
                            </InputGroupAddon>
                        }
                    })}
            </InputGroup>
        </Field>
    }
    .into_any()
}

/// Scheda compatta di una pagina di modifica (`Card` piccola): titolo,
/// descrizione facoltativa e contenuto.
#[component]
pub fn SectionCard(
    title: &'static str,
    #[prop(optional, into)] description: Option<String>,
    #[prop(optional, into)] class: String,
    children: Children,
) -> impl IntoView {
    view! {
        <Card size=CardSize::Sm class=class>
            <CardHeader>
                <CardTitle>{title}</CardTitle>
                {description.map(|text| view! { <CardDescription>{text}</CardDescription> })}
            </CardHeader>
            <CardContent>{children()}</CardContent>
        </Card>
    }
    .into_any()
}

/// Credenziali SIP appena create o rigenerate, mostrate una sola volta con
/// l'avviso, i pulsanti di copia e i dati per configurare il telefono.
/// Renderizzate solo nel client, con la risposta della server function:
/// non sono mai nell'HTML della pagina.
#[component]
pub fn CredentialsPanel(credentials: SipCredentials) -> impl IntoView {
    let server = credentials
        .sip_server
        .clone()
        .unwrap_or_else(|| "l'indirizzo di questo server".to_string());
    let port = credentials.sip_port.to_string();
    let all = format!(
        "Server: {server}\nPorta: {port} (UDP o TCP)\nNome utente: {}\nPassword: {}",
        credentials.sip_username, credentials.sip_password
    );
    view! {
        <div data-name="SipCredentials" class="@container flex flex-col gap-3">
            <WarningAlert attr:role="alert">
                <AlertTitle>"Copia ora la password"</AlertTitle>
                <AlertDescription>
                    "La password SIP non verrà più mostrata. Se la perdi dovrai rigenerarla, e il telefono andrà riconfigurato."
                </AlertDescription>
            </WarningAlert>
            // Due colonne solo se il contenitore è largo (anche nella colonna
            // stretta della pagina dell'interno).
            <div class="grid gap-3 @lg:grid-cols-2">
                <CopyField label="Nome utente" id="sip-username" value=credentials.sip_username.clone() />
                <CopyField label="Password" id="sip-password" value=credentials.sip_password.clone() />
                <CopyField label="Server (dominio SIP)" id="sip-server" value=server copy=credentials.sip_server.is_some() />
                <CopyField label="Porta" id="sip-port" value=format!("{port} (UDP o TCP)") copy=false />
            </div>
            <pre id="sip-all" class="hidden">{all}</pre>
            <div class="flex flex-wrap items-center gap-x-3 gap-y-2">
                <CopyButton target="sip-all" label="Copia tutte le credenziali" />
            </div>
            <p class="text-xs text-muted-foreground">
                "Nel telefono o nel softphone usa il nome utente anche come utente di autenticazione. Il server è l'indirizzo con cui apri questa pagina: se i telefoni sono in un'altra rete potrebbe servirne un altro."
            </p>
        </div>
    }
    .into_any()
}

/// Griglia dei campi di un modulo di modifica: due colonne dagli schermi
/// medi (campi brevi affiancati), una su quelli stretti.
pub const FORM_GRID: &str = "grid gap-4 md:grid-cols-2";

/// Classi di un pulsante piccolo del registro per un collegamento (`<a>`):
/// `Button` con `href` richiede il Router, che i componenti provati da soli
/// non hanno.
pub fn link_button_class(variant: ButtonVariant) -> String {
    ButtonClass {
        variant,
        size: ButtonSize::Sm,
    }
    .to_class()
}

// --- Intestazioni e pulsanti delle pagine ------------------------------------

/// Pulsante primario "Nuovo …" in alto a destra di un elenco (per
/// [`crate::pages::PageHeader`]) e nello stato vuoto: un collegamento alla pagina di
/// creazione con l'icona `Plus`.
#[component]
pub fn NewButton(#[prop(into)] href: String, label: &'static str) -> impl IntoView {
    let class = ButtonClass {
        variant: ButtonVariant::Default,
        size: ButtonSize::Sm,
    }
    .to_class();
    view! {
        <a data-name="NewButton" href=href rel="external" class=class>
            <Plus />
            {label}
        </a>
    }
    .into_any()
}

/// Intestazione di una pagina di modifica: titolo ("Modifica interno 100",
/// "Nuovo interno"), sottotitolo facoltativo accanto (il nome, che segue
/// l'ultimo salvataggio) e, sempre visibili (l'intestazione resta in cima
/// scorrendo), "Annulla" (torna a `cancel_href`) e "Salva" (primario, invia
/// il modulo con id `form`). `disabled` blocca il salvataggio (prima
/// dell'idratazione); `pending` mostra "Salvataggio…"; `done` toglie i
/// pulsanti (per esempio dopo la creazione, quando la pagina mostra l'esito).
#[component]
pub fn EditPageHeader(
    #[prop(into)] title: String,
    form: &'static str,
    #[prop(into)] cancel_href: String,
    #[prop(into)] pending: Signal<bool>,
    #[prop(into)] disabled: Signal<bool>,
    #[prop(optional, into)] subtitle: Option<Signal<String>>,
    #[prop(optional, into)] done: Signal<bool>,
) -> impl IntoView {
    let cancel_class = ButtonClass {
        variant: ButtonVariant::Outline,
        size: ButtonSize::Sm,
    }
    .to_class();
    let subtitle = subtitle.map(|subtitle| {
        view! {
            <p data-name="Subtitle" class="truncate text-sm text-muted-foreground">
                {move || subtitle.get()}
            </p>
        }
    });
    view! {
        <div
            data-name="EditPageHeader"
            class="sticky top-0 z-30 -mx-3 -mt-3 flex min-h-12 flex-wrap items-center justify-between gap-x-4 gap-y-2 border-b bg-background/95 px-3 py-2 backdrop-blur md:-mx-4 md:-mt-4 md:px-4"
        >
            <div class="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-0.5">
                <h1 class="text-xl font-semibold tracking-tight">{title}</h1>
                {subtitle}
            </div>
            <div class="flex items-center gap-2" class:hidden=move || done.get()>
                <a href=cancel_href rel="external" class=cancel_class>
                    "Annulla"
                </a>
                <Button
                    size=ButtonSize::Sm
                    attr:r#type="submit"
                    attr:form=form
                    attr:disabled=move || disabled.get() || pending.get()
                >
                    {move || if pending.get() { "Salvataggio…" } else { "Salva" }}
                </Button>
            </div>
        </div>
    }
    .into_any()
}

// --- Griglia degli elenchi (Data Grid) ---------------------------------------

/// Ordinamento del server di una colonna di [`ListGrid`].
#[derive(Clone, Copy)]
pub struct GridSort {
    /// Verso corrente (`None` se l'elenco è ordinato per un'altra colonna).
    pub direction: Signal<SortDirection>,
    /// Indirizzo GET dell'elenco ordinato per questa colonna nel verso dato
    /// (`Asc` o `Desc`): funziona anche senza JavaScript.
    pub href: Callback<SortDirection, String>,
    /// Con JavaScript: cambia l'ordine senza ricaricare (il clic sul
    /// collegamento non naviga). `None`: il collegamento ricarica la pagina.
    pub select: Option<Callback<SortDirection>>,
}

impl GridSort {
    /// Verso dopo un clic sull'intestazione: crescente, poi decrescente.
    fn next(self) -> SortDirection {
        if self.direction.get() == SortDirection::Asc {
            SortDirection::Desc
        } else {
            SortDirection::Asc
        }
    }
}

/// Colonna di una [`ListGrid`], dichiarata dalla pagina.
#[derive(Clone)]
pub struct GridColumn {
    /// Identificatore (lettere ASCII, cifre, `_`): nome delle variabili CSS
    /// della larghezza e valore passato a `cell`.
    pub key: &'static str,
    /// Titolo dell'intestazione.
    pub title: &'static str,
    /// Larghezza in pixel (minima se `grow`).
    pub width: u16,
    /// Prende lo spazio che avanza.
    pub grow: bool,
    /// Cella principale: collegamento alla pagina di modifica (`row_href`).
    pub primary: bool,
    /// Si può fissare a sinistra (resta visibile scorrendo in orizzontale).
    pub pinnable: bool,
    /// Fissata a sinistra all'inizio.
    pub pinned: bool,
    /// Si può nascondere (menu della colonna e menu "Colonne").
    pub hideable: bool,
    /// Ordinamento del server, dove c'è.
    pub sort: Option<GridSort>,
    /// Classi delle celle (per esempio `font-mono tabular-nums`).
    pub class: &'static str,
}

impl GridColumn {
    pub fn new(key: &'static str, title: &'static str, width: u16) -> Self {
        Self {
            key,
            title,
            width,
            grow: false,
            primary: false,
            pinnable: false,
            pinned: false,
            hideable: false,
            sort: None,
            class: "",
        }
    }

    pub fn grow(mut self) -> Self {
        self.grow = true;
        self
    }

    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    pub fn pinnable(mut self) -> Self {
        self.pinnable = true;
        self
    }

    /// Fissabile e fissata all'inizio.
    pub fn pinned(mut self) -> Self {
        self.pinnable = true;
        self.pinned = true;
        self
    }

    pub fn hideable(mut self) -> Self {
        self.hideable = true;
        self
    }

    pub fn sortable(mut self, sort: GridSort) -> Self {
        self.sort = Some(sort);
        self
    }

    pub fn class(mut self, class: &'static str) -> Self {
        self.class = class;
        self
    }
}

/// Funzione di una riga (chiave, collegamento, azioni).
pub type RowFn<R, T> = Arc<dyn Fn(&R) -> T + Send + Sync>;
/// Contenuto della cella di una riga per la colonna con quella `key`.
pub type CellFn<R> = Arc<dyn Fn(&R, &'static str) -> AnyView + Send + Sync>;

/// Colonne fissate e nascoste di una [`ListGrid`]. La griglia lo crea da sé;
/// una pagina lo crea e lo passa (`state`) se la griglia può essere
/// ricostruita e le scelte vanno conservate.
#[derive(Clone, Copy)]
pub struct GridState {
    pub pinned: RwSignal<HashSet<&'static str>>,
    pub hidden: RwSignal<HashSet<&'static str>>,
}

impl GridState {
    pub fn new(columns: &[GridColumn]) -> Self {
        Self {
            pinned: RwSignal::new(
                columns
                    .iter()
                    .filter(|column| column.pinned)
                    .map(|column| column.key)
                    .collect(),
            ),
            hidden: RwSignal::new(HashSet::new()),
        }
    }

    /// La colonna è visibile nel gruppo fissato (`pinned`) o in quello libero.
    fn shown(self, key: &'static str, pinned: bool) -> Signal<bool> {
        Signal::derive(move || {
            self.pinned.with(|set| set.contains(key)) == pinned
                && !self.hidden.with(|set| set.contains(key))
        })
    }
}

/// Altezza massima della griglia: scorre nel suo contenitore, con
/// l'intestazione ferma in cima.
const GRID_STYLE: &str = "max-height: calc(100dvh - 9rem);";

/// Larghezza della colonna delle azioni (pulsante "Modifica").
const ACTIONS_WIDTH: u16 = 48;

/// Larghezza della colonna della freccia delle righe espandibili.
const EXPAND_WIDTH: u16 = 40;

/// Il clic sulla riga la apre o la chiude, salvo che arrivi da un pulsante o
/// da un collegamento (la freccia ha già il suo) o chiuda una selezione di
/// testo (chi copia un numero non vuole aprire la riga).
fn toggles_row(event: &leptos::ev::MouseEvent) -> bool {
    use wasm_bindgen::JsCast;
    let on_control = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
        .and_then(|element| element.closest("button, a").ok().flatten())
        .is_some();
    let selecting = web_sys::window()
        .and_then(|window| js_sys::Reflect::get(&window, &"getSelection".into()).ok())
        .and_then(|get| get.dyn_into::<js_sys::Function>().ok())
        .and_then(|get| get.call0(&wasm_bindgen::JsValue::UNDEFINED).ok())
        .and_then(|selection| {
            js_sys::Reflect::get(&selection, &"isCollapsed".into())
                .ok()
                .and_then(|collapsed| collapsed.as_bool())
        })
        .is_some_and(|collapsed| !collapsed);
    !on_control && !selecting
}

/// Impronta del contenuto di una riga (l'hash dei suoi campi): una riga
/// cambiata si ridisegna, una uguale resta com'è agli aggiornamenti
/// periodici.
fn fingerprint<R: Hash>(row: &R) -> u64 {
    let mut hasher = DefaultHasher::new();
    row.hash(&mut hasher);
    hasher.finish()
}

/// Elenco come Data Grid del registro rust-ui (composizione di
/// `demo_data_grid`): intestazione ferma, colonne fissabili a sinistra e
/// nascondibili, ordinamento del server con collegamenti GET, cella
/// principale che apre la pagina di modifica, colonna finale delle azioni
/// (ferma a destra) e righe compatte (`h-10`, `px-3`). Tutto è nell'HTML del
/// server: senza JavaScript la griglia si legge e i collegamenti funzionano;
/// fissare e nascondere le colonne richiede l'idratazione.
///
/// `toolbar` va a sinistra sopra la griglia (ricerca, conteggi), il menu
/// "Colonne" a destra; `empty` è la riga mostrata quando `rows` è vuoto.
#[component]
pub fn ListGrid<R>(
    /// Nome accessibile della griglia ("Interni").
    label: &'static str,
    columns: Vec<GridColumn>,
    #[prop(into)] rows: Signal<Vec<R>>,
    /// Chiave unica della riga (attributo `data-key`).
    row_key: RowFn<R, String>,
    cell: CellFn<R>,
    /// Pagina di modifica della riga, o `None` senza il permesso di aprirla.
    row_href: RowFn<R, Option<String>>,
    /// Contenuto della colonna delle azioni (di solito [`RowEditButton`]);
    /// senza, la colonna non c'è. Niente menu nelle righe: ogni menu del
    /// registro porta uno script inline che nelle righe create dal client
    /// non partirebbe.
    #[prop(optional)]
    actions: Option<RowFn<R, AnyView>>,
    /// Larghezza in pixel della colonna delle azioni (più pulsanti).
    #[prop(default = ACTIONS_WIDTH)]
    actions_width: u16,
    /// Righe nascoste (non ricreate) se la funzione, letta in modo reattivo
    /// (per esempio con la ricerca), dice di sì: le righe con dialoghi del
    /// server restano quelle del server. Senza righe visibili compare `empty`.
    #[prop(optional)]
    row_hidden: Option<RowFn<R, bool>>,
    #[prop(optional, into)] toolbar: Option<ViewFn>,
    #[prop(into)] empty: ViewFn,
    #[prop(optional)] state: Option<GridState>,
    /// Righe espandibili (`Collapsible` del registro): contenuto della riga
    /// aperta, costruito solo all'apertura (cinquanta righe chiuse non
    /// portano il loro contenuto nell'HTML). Il pulsante con la freccia
    /// (`expand_label` per i lettori di schermo) sta in una prima colonna
    /// stretta; anche il clic sulla riga la apre e la chiude.
    #[prop(optional)]
    expand: Option<RowFn<R, AnyView>>,
    #[prop(default = "Mostra i dettagli")] expand_label: &'static str,
    /// Senza altezza massima: la griglia cresce con le righe e scorre la
    /// pagina (righe espandibili con contenuti alti, che in una griglia a
    /// scorrimento proprio si leggerebbero in una finestrella su mobile).
    #[prop(optional)]
    unbounded: bool,
) -> impl IntoView
where
    R: Clone + Hash + Send + Sync + 'static,
{
    let state = state.unwrap_or_else(|| GridState::new(&columns));
    let has_expand = expand.is_some();
    // La colonna della freccia, se c'è, è la prima: le altre scalano di uno.
    let shift = i32::from(has_expand);
    let mut sizes: String = columns
        .iter()
        .map(|column| {
            format!(
                "--col-{key}-size: {width}; --header-{key}-size: {width}; ",
                key = column.key,
                width = column.width
            )
        })
        .collect();
    sizes.push_str(&format!(
        "--col-actions-size: {actions_width}; --header-actions-size: {actions_width}; \
         --col-expand-size: {EXPAND_WIDTH}; --header-expand-size: {EXPAND_WIDTH};"
    ));
    let has_actions = actions.is_some();
    let colcount = i32::try_from(columns.len()).unwrap_or(0) + i32::from(has_actions) + shift;
    let rowcount = Signal::derive(move || i32::try_from(rows.with(Vec::len)).unwrap_or(0) + 1);
    let hideable: Vec<GridColumn> = columns
        .iter()
        .filter(|column| column.hideable)
        .cloned()
        .collect();
    let columns = Arc::new(columns);

    let header = {
        let pinned = columns
            .iter()
            .filter(|column| column.pinnable)
            .map(|column| {
                grid_header_cell(
                    column.clone(),
                    column_index(&columns, column.key) + shift,
                    state,
                    true,
                )
            })
            .collect_view();
        let free = columns
            .iter()
            .map(|column| {
                grid_header_cell(
                    column.clone(),
                    column_index(&columns, column.key) + shift,
                    state,
                    false,
                )
            })
            .collect_view();
        let actions_header = has_actions.then(|| {
            view! {
                <GridHeaderCell
                    colindex=colcount
                    column="actions"
                    class="sticky right-0 z-20 ml-auto border-r-0 border-l"
                >
                    <span class="sr-only">"Azioni"</span>
                </GridHeaderCell>
            }
        });
        let expand_header = has_expand.then(|| {
            view! {
                <GridHeaderCell colindex=1 column="expand">
                    <span class="sr-only">{expand_label}</span>
                </GridHeaderCell>
            }
        });
        view! {
            <div role="rowgroup" data-slot="grid-header" class="sticky top-0 z-30 grid border-b bg-background">
                <div role="row" aria-rowindex="1" data-slot="grid-header-row" class="flex w-max min-w-full">
                    <div data-slot="grid-pinned" class="sticky left-0 z-20 flex bg-background">
                        {expand_header}
                        {pinned}
                    </div>
                    {free}
                    {actions_header}
                </div>
            </div>
        }
    };

    let row_view = {
        let row_key = row_key.clone();
        let row_hidden = row_hidden.clone();
        move |row: R| {
            let href = row_href(&row);
            let body_cell = |column: &GridColumn, pinned: bool| {
                let content = cell(&row, column.key);
                let content = match (&href, column.primary) {
                    (Some(href), true) => view! {
                        <a href=href.clone() rel="external" class="font-medium underline-offset-4 hover:underline">
                            {content}
                        </a>
                    }
                    .into_any(),
                    _ => content,
                };
                let class = format!(
                    "{} {} select-text group-hover:bg-muted",
                    if column.grow { "grow" } else { "" },
                    column.class
                );
                view! {
                    <GridCell
                        colindex=column_index(&columns, column.key) + shift
                        column=column.key
                        class=class
                        visible=state.shown(column.key, pinned)
                    >
                        <GridCellWrapper class="flex items-center px-3 py-0">
                            <GridCellContent class="min-w-0">{content}</GridCellContent>
                        </GridCellWrapper>
                    </GridCell>
                }
            };
            let pinned = columns
                .iter()
                .filter(|column| column.pinnable)
                .map(|column| body_cell(column, true))
                .collect_view();
            let free = columns
                .iter()
                .map(|column| body_cell(column, false))
                .collect_view();
            let actions = actions.as_ref().map(|actions| {
                let content = actions(&row);
                view! {
                    <GridCell
                        colindex=colcount
                        column="actions"
                        class="sticky right-0 z-10 ml-auto border-r-0 border-l group-hover:bg-muted"
                    >
                        <div class="flex h-full items-center justify-end gap-0.5 px-1">{content}</div>
                    </GridCell>
                }
            });
            let key = row_key(&row);
            let hidden = row_hidden.clone().map(|hidden| {
                let row = row.clone();
                move || hidden(&row)
            });
            let Some(expand) = expand.clone() else {
                return view! {
                    <div
                        role="row"
                        data-slot="grid-row"
                        data-key=key
                        hidden=hidden
                        class="group relative flex h-10 w-max min-w-full border-b last:border-b-0"
                    >
                        <div data-slot="grid-pinned" class="sticky left-0 z-10 flex">
                            {pinned}
                        </div>
                        {free}
                        {actions}
                    </div>
                }
                .into_any();
            };
            // Riga espandibile: un segnale per riga, il contenuto nasce
            // all'apertura.
            let open = RwSignal::new(false);
            let content = move || open.get().then(|| expand(&row));
            view! {
                <Collapsible open=open class="border-b last:border-b-0">
                    <div
                        role="row"
                        data-slot="grid-row"
                        data-key=key
                        aria-expanded=move || open.get().to_string()
                        class="group relative flex h-10 w-max min-w-full cursor-pointer"
                        on:click=move |event| {
                            if toggles_row(&event) {
                                open.update(|open| *open = !*open);
                            }
                        }
                    >
                        <div data-slot="grid-pinned" class="sticky left-0 z-10 flex">
                            <GridCell colindex=1 column="expand" class="group-hover:bg-muted">
                                <div class="flex h-full items-center justify-center">
                                    <CollapsibleTrigger class="inline-flex size-7 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-accent-foreground data-[state=open]:[&_svg]:rotate-90 [&_svg]:size-4 [&_svg]:transition-transform">
                                        <ChevronRight />
                                        <span class="sr-only">{expand_label}</span>
                                    </CollapsibleTrigger>
                                </div>
                            </GridCell>
                            {pinned}
                        </div>
                        {free}
                        {actions}
                    </div>
                    <CollapsibleContent outer_class="sticky left-0 w-[calc(100cqw-2px)]">
                        {content}
                    </CollapsibleContent>
                </Collapsible>
            }
            .into_any()
        }
    };

    let empty_row = move || {
        let none = rows.with(|rows| match &row_hidden {
            Some(hidden) => rows.iter().all(|row| hidden(row)),
            None => rows.is_empty(),
        });
        none.then(|| {
            let empty = empty.clone();
            view! {
                <div role="row" data-slot="grid-row" class="flex w-full">
                    <GridCell colindex=1 column="empty" class="w-full border-r-0">
                        <div class="sticky left-0 px-3 py-3 text-sm text-muted-foreground">{empty.run()}</div>
                    </GridCell>
                </div>
            }
        })
    };

    let columns_menu = (!hideable.is_empty()).then(|| {
        let items = hideable
            .into_iter()
            .map(|column| {
                let key = column.key;
                let shown = move || !state.hidden.with(|set| set.contains(key));
                view! {
                    <DropdownMenuItem
                        class="group cursor-pointer"
                        attr:role="menuitemcheckbox"
                        attr:aria-checked=move || shown().to_string()
                        on:click=move |_| {
                            state
                                .hidden
                                .update(|set| {
                                    if !set.remove(key) {
                                        set.insert(key);
                                    }
                                })
                        }
                    >
                        <Check class="opacity-0 group-aria-checked:opacity-100" />
                        {column.title}
                    </DropdownMenuItem>
                }
            })
            .collect_view();
        view! {
            <DropdownMenu align=DropdownMenuAlign::End>
                <DropdownMenuTrigger class="h-9 gap-1.5 px-3">
                    <Columns3 />
                    "Colonne"
                </DropdownMenuTrigger>
                <DropdownMenuContent class="w-48">
                    <DropdownMenuGroup>{items}</DropdownMenuGroup>
                </DropdownMenuContent>
            </DropdownMenu>
        }
    });

    view! {
        <section data-name="ListGrid" aria-label=label class="flex min-w-0 flex-col gap-2">
            <DataGridToolbar class="mb-0 flex-wrap items-start gap-2">
                <div class="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-2">
                    {toolbar.map(|toolbar| toolbar.run())}
                </div>
                {columns_menu}
            </DataGridToolbar>
            <GridWrapper class="@container" attr:style=sizes>
                <Grid
                    rowcount=rowcount
                    colcount=colcount
                    style=if unbounded { "" } else { GRID_STYLE }
                    label=label
                >
                    {header}
                    <GridBody style=String::new()>
                        <For
                            each=move || rows.get()
                            key={
                                let row_key = row_key.clone();
                                move |row: &R| (row_key(row), fingerprint(row))
                            }
                            children=row_view
                        />
                        {empty_row}
                    </GridBody>
                </Grid>
            </GridWrapper>
        </section>
    }
    .into_any()
}

/// Indice (da 1) della colonna `key` per `aria-colindex`.
fn column_index(columns: &[GridColumn], key: &str) -> i32 {
    columns
        .iter()
        .position(|column| column.key == key)
        .and_then(|index| i32::try_from(index + 1).ok())
        .unwrap_or(1)
}

/// Intestazione di una colonna (copia del gruppo fissato o di quello libero):
/// titolo (collegamento dell'ordinamento, se c'è) e menu della colonna
/// (ordinamento, fissa/sblocca, nascondi).
fn grid_header_cell(column: GridColumn, colindex: i32, state: GridState, pinned: bool) -> AnyView {
    let key = column.key;
    let title = column.title;
    let sort = column.sort;
    let label = match sort {
        Some(sort) => view! {
            <a
                href=move || sort.href.run(sort.next())
                rel="external"
                class="inline-flex min-w-0 items-center gap-1 hover:text-foreground"
                on:click=move |event| {
                    if let Some(select) = sort.select {
                        event.prevent_default();
                        select.run(sort.next());
                    }
                }
            >
                <span class="truncate">{title}</span>
                {move || match sort.direction.get() {
                    SortDirection::Asc => view! { <ArrowUp class="size-3.5" /> }.into_any(),
                    SortDirection::Desc => view! { <ArrowDown class="size-3.5" /> }.into_any(),
                    SortDirection::None => view! { <ArrowUpDown class="size-3.5 opacity-40" /> }.into_any(),
                }}
            </a>
        }
        .into_any(),
        None => view! { <span class="truncate">{title}</span> }.into_any(),
    };
    let has_menu = sort.is_some() || column.pinnable || column.hideable;
    let menu = has_menu.then(|| {
        // Costruite dentro `DropdownMenu` (i figli dei componenti sono
        // chiusure): `DropdownMenuAction` ne vuole il contesto.
        let sort_items = move || sort.map(|sort| {
            let item = move |direction: SortDirection, text: &'static str| {
                let icon = if direction == SortDirection::Asc {
                    view! { <ArrowUpNarrowWide class="text-muted-foreground" /> }.into_any()
                } else {
                    view! { <ArrowDownWideNarrow class="text-muted-foreground" /> }.into_any()
                };
                view! {
                    <DropdownMenuItem on:click=move |event| {
                        if let Some(select) = sort.select {
                            event.prevent_default();
                            select.run(direction);
                        }
                    }>
                        <DropdownMenuLink
                            attr:href=move || sort.href.run(direction)
                            attr:rel="external"
                            attr:data-dropdown-close="true"
                        >
                            {icon}
                            {text}
                        </DropdownMenuLink>
                    </DropdownMenuItem>
                }
            };
            view! {
                {item(SortDirection::Asc, "Crescente")}
                {item(SortDirection::Desc, "Decrescente")}
            }
        });
        let pinnable = column.pinnable;
        let pin_item = move || pinnable.then(|| {
            let (icon, text) = if pinned {
                (view! { <PanelLeftClose class="text-muted-foreground" /> }.into_any(), "Sblocca")
            } else {
                (view! { <PanelLeft class="text-muted-foreground" /> }.into_any(), "Fissa a sinistra")
            };
            view! {
                <DropdownMenuItem on:click=move |_| {
                    state
                        .pinned
                        .update(|set| {
                            if pinned {
                                set.remove(key);
                            } else {
                                set.insert(key);
                            }
                        })
                }>
                    <DropdownMenuAction>{icon} {text}</DropdownMenuAction>
                </DropdownMenuItem>
            }
        });
        let hideable = column.hideable;
        let hide_item = move || hideable.then(|| {
            view! {
                <DropdownMenuItem on:click=move |_| {
                    state
                        .hidden
                        .update(|set| {
                            set.insert(key);
                        })
                }>
                    <DropdownMenuAction>
                        <EyeOff class="text-muted-foreground" />
                        "Nascondi colonna"
                    </DropdownMenuAction>
                </DropdownMenuItem>
            }
        });
        view! {
            <DropdownMenu>
                <DropdownMenuTrigger class="h-6 w-6 shrink-0 px-0 py-0 border-0 bg-transparent shadow-none text-muted-foreground hover:bg-accent hover:text-accent-foreground">
                    <ChevronDown class="size-3.5" />
                    <span class="sr-only">{format!("Opzioni della colonna {title}")}</span>
                </DropdownMenuTrigger>
                <DropdownMenuContent class="w-48">
                    <DropdownMenuGroup>{sort_items()} {pin_item()} {hide_item()}</DropdownMenuGroup>
                </DropdownMenuContent>
            </DropdownMenu>
        }
    });
    let aria_sort = Signal::derive(move || match sort.map(|sort| sort.direction.get()) {
        Some(SortDirection::Asc) => "ascending",
        Some(SortDirection::Desc) => "descending",
        _ => "none",
    });
    let class = if column.grow { "grow" } else { "" };
    view! {
        <GridHeaderCell
            colindex=colindex
            column=key
            class=class
            visible=state.shown(key, pinned)
            aria_sort=aria_sort
        >
            <div class="flex h-9 items-center justify-between gap-1 px-3 text-sm font-medium text-muted-foreground">
                {label}
                {menu}
            </div>
        </GridHeaderCell>
    }
    .into_any()
}

/// Pulsante "Modifica" di una riga: icona matita, apre la pagina di modifica.
#[component]
pub fn RowEditButton(#[prop(into)] href: String) -> impl IntoView {
    let class = ButtonClass {
        variant: ButtonVariant::Ghost,
        size: ButtonSize::IconSm,
    }
    .to_class();
    view! {
        <a data-name="RowEditButton" href=href rel="external" class=class title="Modifica">
            <Pencil />
            <span class="sr-only">"Modifica"</span>
        </a>
    }
    .into_any()
}

// --- Campo data ---------------------------------------------------------------

/// Nomi dei mesi nel titolo del calendario.
const MONTHS: [&str; 12] = [
    "gennaio",
    "febbraio",
    "marzo",
    "aprile",
    "maggio",
    "giugno",
    "luglio",
    "agosto",
    "settembre",
    "ottobre",
    "novembre",
    "dicembre",
];

/// Giorni della settimana (da lunedì, come `DatePickerState`): sigla e nome.
const WEEKDAYS: [(&str, &str); 7] = [
    ("Lu", "lunedì"),
    ("Ma", "martedì"),
    ("Me", "mercoledì"),
    ("Gi", "giovedì"),
    ("Ve", "venerdì"),
    ("Sa", "sabato"),
    ("Do", "domenica"),
];

/// Data `AAAA-MM-GG` del modulo; `None` se vuota o non valida.
pub fn parse_iso_date(value: &str) -> Option<time::Date> {
    crate::utils::date::DateUtils::parse_from_url(Some(value.trim().to_string()))
}

/// `AAAA-MM-GG` (valore del campo nascosto).
pub fn iso_date(date: time::Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

/// `GG/MM/AAAA` (testo del pulsante).
pub fn italian_date(date: time::Date) -> String {
    format!(
        "{:02}/{:02}/{:04}",
        date.day(),
        u8::from(date.month()),
        date.year()
    )
}

/// Oggi (UTC): il mese che il calendario mostra se il campo è vuoto.
fn today() -> time::Date {
    #[cfg(target_arch = "wasm32")]
    let days = (js_sys::Date::now() / 86_400_000.0).floor() as i32;
    #[cfg(not(target_arch = "wasm32"))]
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i32::try_from(elapsed.as_secs() / 86_400).ok())
        .unwrap_or(0);
    // 2440588 è il giorno giuliano del 1970-01-01.
    time::Date::from_julian_day(2_440_588 + days).unwrap_or(time::Date::MIN)
}

/// Primo giorno del mese precedente (`-1`) o successivo (`1`) a `date`.
fn shift_month(date: time::Date, step: i8) -> time::Date {
    use crate::utils::date::DateUtils;
    let (month, year) = if step < 0 {
        DateUtils::prev_month_year(date.month(), date.year())
    } else {
        DateUtils::next_month_year(date.month(), date.year())
    };
    time::Date::from_calendar_date(year, month, 1).unwrap_or(date)
}

/// Chiude il popover che contiene `node` (`hidePopover` del browser).
fn close_popover(node: Option<web_sys::HtmlDivElement>) {
    use wasm_bindgen::JsCast;
    let Some(popover) = node.and_then(|node| node.closest("[popover]").ok().flatten()) else {
        return;
    };
    if let Some(hide) = js_sys::Reflect::get(&popover, &"hidePopover".into())
        .ok()
        .and_then(|hide| hide.dyn_into::<js_sys::Function>().ok())
    {
        let _ = hide.call0(&popover);
    }
}

/// Campo data del modulo GET: pulsante `Outline` con l'icona del calendario
/// e la data `GG/MM/AAAA` (o "Scegli una data"), che apre un `Popover` con il
/// `DatePicker` del registro (composizione di `demo_date_picker`, un solo
/// giorno invece di un intervallo) e "Cancella". Il valore viaggia nel campo
/// nascosto `name` come `AAAA-MM-GG`, quello che il server si aspetta; un
/// valore non valido arrivato dall'URL resta com'è e lo segnala il server.
/// Scegliere la data richiede JavaScript; senza, il modulo invia il valore
/// iniziale.
#[component]
pub fn DateField(
    name: &'static str,
    label: &'static str,
    value: String,
    #[prop(optional_no_strip)] error: Option<String>,
    /// Segue la data scelta (`AAAA-MM-GG`, vuota se cancellata), per chi la
    /// manda con una server function invece che con il modulo.
    #[prop(optional)]
    bind: Option<RwSignal<String>>,
) -> impl IntoView {
    use crate::components::ui::date_picker::{
        DatePicker, DatePickerCell, DatePickerHeader, DatePickerNavButton, DatePickerRow,
        DatePickerTitle, DatePickerWeekDay,
    };
    use crate::components::ui::date_picker_state::DatePickerState;
    use crate::components::ui::popover::{Popover, PopoverAlign, PopoverContent, PopoverTrigger};
    use icons::{Calendar, ChevronLeft, ChevronRight};

    let id = format!("field-{name}");
    let initial = parse_iso_date(&value);
    // Il testo del campo nascosto: la data scelta, oppure il valore iniziale
    // finché l'utente non sceglie (anche se non è una data valida).
    let raw = RwSignal::new(value.clone());
    let chosen = RwSignal::new(initial);
    // `DatePickerCell` segna l'inizio e la fine di un intervallo: qui sono
    // lo stesso giorno (o nessuno, con `Date::MIN`).
    let start = RwSignal::new(initial.unwrap_or(time::Date::MIN));
    let end = RwSignal::new(initial.unwrap_or(time::Date::MIN));
    let shown = RwSignal::new(initial.unwrap_or_else(today));
    let content = NodeRef::<leptos::html::Div>::new();
    let set = move |date: Option<time::Date>| {
        chosen.set(date);
        raw.set(date.map(iso_date).unwrap_or_default());
        if let Some(bind) = bind {
            bind.set(date.map(iso_date).unwrap_or_default());
        }
        start.set(date.unwrap_or(time::Date::MIN));
        end.set(date.unwrap_or(time::Date::MIN));
        close_popover(content.get_untracked());
    };
    let pick = move |day: u8| {
        let month = shown.get_untracked();
        if let Ok(date) = time::Date::from_calendar_date(month.year(), month.month(), day) {
            set(Some(date));
        }
    };
    let trigger_class = format!(
        "{} w-full justify-start px-3 font-normal",
        ButtonClass {
            variant: ButtonVariant::Outline,
            size: ButtonSize::Default,
        }
        .to_class()
    );
    let invalid = if error.is_some() { "true" } else { "false" };
    let weekdays = WEEKDAYS
        .iter()
        .map(|(short, long)| {
            view! { <DatePickerWeekDay attr:aria-label=*long>{*short}</DatePickerWeekDay> }
        })
        .collect_view();
    view! {
        <Field class="gap-2" attr:data-invalid=invalid attr:data-name="DateField">
            <FieldLabel html_for=id.clone()>{label}</FieldLabel>
            <Popover align=PopoverAlign::Start>
                <PopoverTrigger class=trigger_class attr:id=id attr:aria-invalid=invalid>
                    <Calendar class="text-muted-foreground" />
                    {move || match chosen.get() {
                        Some(date) => view! { <span>{italian_date(date)}</span> }.into_any(),
                        None => {
                            view! { <span class="text-muted-foreground">"Scegli una data"</span> }
                                .into_any()
                        }
                    }}
                </PopoverTrigger>
                <PopoverContent class="w-auto min-h-0 p-0">
                    <div node_ref=content class="flex flex-col">
                        <DatePicker class="border-0 shadow-none">
                            <DatePickerHeader>
                                <DatePickerNavButton
                                    class="justify-self-start"
                                    attr:r#type="button"
                                    attr:aria-label="Mese precedente"
                                    on:click=move |_| shown.update(|date| *date = shift_month(*date, -1))
                                >
                                    <ChevronLeft />
                                </DatePickerNavButton>
                                <DatePickerTitle attr:role="presentation">
                                    {move || {
                                        let date = shown.get();
                                        let month = usize::from(u8::from(date.month())) - 1;
                                        format!("{} {}", MONTHS.get(month).copied().unwrap_or(""), date.year())
                                    }}
                                </DatePickerTitle>
                                <DatePickerNavButton
                                    class="justify-self-end"
                                    attr:r#type="button"
                                    attr:aria-label="Mese successivo"
                                    on:click=move |_| shown.update(|date| *date = shift_month(*date, 1))
                                >
                                    <ChevronRight />
                                </DatePickerNavButton>
                            </DatePickerHeader>
                            <table class="w-full border-collapse space-y-1" role="grid"> // rust-ui: assente nel registro (il blocco `date_picker` non ha un componente per la tabella dei giorni: la demo `demo_date_picker` la scrive a mano così)
                                <thead>
                                    <tr class="flex">{weekdays}</tr>
                                </thead>
                                <tbody>
                                    {move || {
                                        let date = shown.get();
                                        let (year, month) = (date.year(), date.month());
                                        DatePickerState::get_calendar_days(year, month)
                                            .chunks(7)
                                            .map(|week| {
                                                let cells = week
                                                    .iter()
                                                    .map(|day| {
                                                        view! {
                                                            <DatePickerCell
                                                                day=day.day
                                                                year=year
                                                                month=month
                                                                disabled=day.disabled
                                                                start_date=start
                                                                end_date=end
                                                                on_click=pick
                                                            />
                                                        }
                                                    })
                                                    .collect_view();
                                                view! { <DatePickerRow>{cells}</DatePickerRow> }
                                            })
                                            .collect_view()
                                    }}
                                </tbody>
                            </table>
                        </DatePicker>
                        <div class="flex justify-end border-t px-3 py-2">
                            <Button
                                variant=ButtonVariant::Ghost
                                size=ButtonSize::Sm
                                attr:r#type="button"
                                on:click=move |_| set(None)
                            >
                                "Cancella"
                            </Button>
                        </div>
                    </div>
                </PopoverContent>
            </Popover>
            <input type="hidden" name=name value=value prop:value=move || raw.get() />
            {error.map(|error| view! { <FieldError>{error}</FieldError> })}
        </Field>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Riga di prova: un campo a segnale, serializzato come il suo testo.
    #[derive(Clone, Copy)]
    struct Line {
        text: RwSignal<String>,
    }

    impl Serialize for Line {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            self.text.get().serialize(serializer)
        }
    }

    fn line(text: &str) -> Line {
        Line {
            text: RwSignal::new(text.to_string()),
        }
    }

    #[test]
    fn row_list_numbers_rows_and_keeps_ids_stable() {
        let owner = Owner::new();
        owner.set();
        let list = RowList::new(vec![line("a"), line("b")]);
        assert_eq!(list.ids(), vec![0, 1]);
        list.add(line("c"));
        assert_eq!(list.ids(), vec![0, 1, 2]);
        list.remove(1);
        assert_eq!(list.ids(), vec![0, 2]);
        assert_eq!(list.number(2), 2);
        assert_eq!(list.number(1), 0);
        list.add(line("d"));
        assert_eq!(list.ids(), vec![0, 2, 3]);
        assert!(!list.is_empty());
        assert_eq!(list.values().len(), 3);
    }

    #[test]
    fn row_list_payload_and_changed_follow_the_rows() {
        let owner = Owner::new();
        owner.set();
        let list = RowList::new(vec![line("a"), line("b")]);
        let changed = list.changed();
        assert_eq!(list.payload(), r#"["a","b"]"#);
        assert!(!changed.get_untracked());
        let first = list.values()[0];
        first.text.set("x".to_string());
        assert_eq!(list.payload(), r#"["x","b"]"#);
        assert!(changed.get_untracked());
        first.text.set("a".to_string());
        assert!(!changed.get_untracked());
        list.remove(0);
        assert_eq!(list.payload(), r#"["b"]"#);
        assert!(changed.get_untracked());
        list.remove(1);
        assert!(list.is_empty());
        assert_eq!(list.payload(), "[]");
    }

    const TABS: [(&str, &str); 3] = [("uno", "Uno"), ("due", "Due"), ("tre", "Tre")];

    #[test]
    fn query_string_keeps_only_filled_values_encoded_and_in_order() {
        assert_eq!(
            query_string(&[("q", "mario rossi"), ("vuoto", ""), ("page", "2")]),
            "q=mario%20rossi&page=2"
        );
        assert_eq!(query_string(&[("q", ""), ("page", "")]), "");
        assert_eq!(query_string(&[]), "");
    }

    #[test]
    fn notice_takes_only_known_outcomes() {
        let table = [("salvato", "Salvato."), ("eliminato", "Eliminato.")];
        assert_eq!(notice(Some("eliminato".into()), &table), Some("Eliminato."));
        assert_eq!(notice(Some("<b>x</b>".into()), &table), None);
        assert_eq!(notice(None, &table), None);
    }

    #[test]
    fn tab_of_falls_back_to_the_first_allowed_or_known_tab() {
        assert_eq!(tab_of(&TABS, Some("due"), |_| true), "due");
        assert_eq!(tab_of(&TABS, Some("altro"), |_| true), "uno");
        assert_eq!(tab_of(&TABS, None, |_| true), "uno");
        assert_eq!(tab_of(&TABS, Some("tre"), |tab| tab == "uno"), "uno");
        assert_eq!(tab_of(&[], Some("uno"), |_| true), "");
    }
}
