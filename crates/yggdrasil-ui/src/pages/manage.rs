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

use crate::components::ui::alert::{Alert, AlertDescription, AlertTitle};
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogDescription,
    AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::card::{Card, CardContent, CardDescription, CardHeader, CardTitle};
use crate::components::ui::input::{Input, InputType};
use crate::components::ui::label::Label;
use crate::pages::dashboard::refresh_every;
use crate::server::{
    ACCESS_DENIED, ManageError, RegistrationState, SESSION_MISSING, SipCredentials,
};
use leptos::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::cmp::Ordering;
use std::future::Future;
use std::time::Duration;

/// Nome o numero di una riga di un elenco: collegamento al dettaglio solo
/// se `link` (con `Lettura` sul modulo; con solo `Elenco` il dettaglio
/// risponderebbe "Accesso negato"), altrimenti testo semplice.
pub fn detail_link(link: bool, href: String, text: String) -> AnyView {
    if link {
        view! {
            <a class="underline-offset-4 hover:underline" href=href rel="external">
                {text}
            </a>
        }
        .into_any()
    } else {
        view! { <span>{text}</span> }.into_any()
    }
}

/// Ogni quanti secondi gli elenchi e gli stati si aggiornano dal client.
pub const POLL_SECONDS: u64 = 5;

/// Classi di un `<select>` nativo con l'aspetto di `Input` (il `select` del
/// registro non è un controllo di form: non invia valori).
pub const NATIVE_SELECT_CLASS: &str = "border-input dark:bg-input/30 flex h-9 w-full rounded-md border bg-transparent px-3 py-1 text-base shadow-xs outline-none focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50 md:text-sm";

/// Classi di una casella di spunta nativa.
pub const NATIVE_CHECKBOX_CLASS: &str = "size-4 shrink-0 rounded border-input accent-primary";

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
}

impl<T: Send + Sync + 'static> Clone for Polled<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync + 'static> Copy for Polled<T> {}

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
    let refresh = RwSignal::new(0u32);
    let stopped = RwSignal::new(false);
    let last_valid: RwSignal<Option<T>> = RwSignal::new(None);
    let resource = Resource::new(move || refresh.get(), move |_| fetch());
    Effect::new(move |_| match resource.get() {
        Some(Ok(value)) => last_valid.set(Some(value)),
        Some(Err(error)) if is_session_error(&error) => stopped.set(true),
        _ => {}
    });
    refresh_every(refresh, stopped, period);
    Polled {
        resource,
        last_valid,
    }
}

// --- Componenti ------------------------------------------------------------

/// Testo mostrato durante il caricamento (solo nel client: la pagina arriva
/// dal server con i dati).
#[component]
pub fn Loading() -> impl IntoView {
    view! { <p class="text-sm text-muted-foreground">"Caricamento…"</p> }
}

/// Avviso d'errore di un'operazione (messaggio dall'elenco chiuso); con la
/// sessione scaduta anche il collegamento al login del tenant.
#[component]
pub fn ErrorAlert(error: ManageError, #[prop(into)] tenant: String) -> impl IntoView {
    let error = error.sanitized();
    let login = (error.message == SESSION_MISSING).then(|| format!("/{tenant}/login"));
    view! {
        <Alert class="border-destructive/50 text-destructive" attr:role="alert">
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
            </AlertDescription>
        </Alert>
    }
    .into_any()
}

/// Avviso di un'operazione riuscita.
#[component]
pub fn SuccessNotice(#[prop(into)] message: String) -> impl IntoView {
    view! {
        <Alert class="border-green-600/40 text-green-700 dark:text-green-400" attr:role="status">
            <AlertDescription>{message}</AlertDescription>
        </Alert>
    }
    .into_any()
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

/// Collegamento di ritorno all'elenco.
#[component]
pub fn BackLink(#[prop(into)] href: String, label: &'static str) -> impl IntoView {
    view! {
        <a
            href=href
            rel="external"
            class="w-fit text-sm text-muted-foreground underline-offset-4 hover:text-foreground hover:underline"
        >
            "← "
            {label}
        </a>
    }
    .into_any()
}

/// Stato vuoto di un elenco: titolo, spiegazione e azione (per esempio
/// "Nuovo interno").
#[component]
pub fn EmptyState(
    title: &'static str,
    #[prop(into)] description: String,
    #[prop(optional_no_strip)] action: Option<AnyView>,
) -> impl IntoView {
    view! {
        <div
            data-name="EmptyState"
            class="flex flex-col items-center gap-3 rounded-lg border border-dashed px-6 py-10 text-center"
        >
            <p class="text-base font-semibold">{title}</p>
            <p class="max-w-prose text-sm text-muted-foreground">{description}</p>
            {action}
        </div>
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
) -> impl IntoView {
    view! {
        <form
            method="get"
            role="search"
            class="w-full max-w-sm"
            on:submit=|event| event.prevent_default()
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
                        <input
                            type="hidden"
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

/// Intestazione di colonna che ordina l'elenco: un collegamento
/// (`?ordine=…`, funziona anche senza JavaScript) che con JavaScript cambia
/// l'ordine senza ricaricare.
#[component]
pub fn SortHeader(
    label: &'static str,
    column: SortColumn,
    sort: RwSignal<Sort>,
    search: RwSignal<String>,
) -> impl IntoView {
    let href = move || {
        let next = sort.get().toggled(column);
        let query = search.get();
        if query.trim().is_empty() {
            format!("?ordine={}", next.query_value())
        } else {
            format!(
                "?q={}&ordine={}",
                encode_query(query.trim()),
                next.query_value()
            )
        }
    };
    let indicator = move || {
        let current = sort.get();
        match (current.column == column, current.descending) {
            (true, false) => "↑",
            (true, true) => "↓",
            (false, _) => "",
        }
    };
    view! {
        <a
            href=href
            class="inline-flex items-center gap-1 hover:text-foreground"
            on:click=move |event| {
                event.prevent_default();
                sort.update(|current| *current = current.toggled(column));
            }
        >
            {label}
            <span aria-hidden="true">{indicator}</span>
        </a>
    }
    .into_any()
}

/// Valore di `aria-sort` per l'intestazione (`<th>`) della colonna `column`.
pub fn aria_sort(sort: RwSignal<Sort>, column: SortColumn) -> impl Fn() -> &'static str + Copy {
    move || {
        let current = sort.get();
        match (current.column == column, current.descending) {
            (true, false) => "ascending",
            (true, true) => "descending",
            (false, _) => "none",
        }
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

/// Etichetta colorata dello stato di registrazione.
#[component]
pub fn RegistrationBadge(state: RegistrationState) -> impl IntoView {
    let dot = match state {
        RegistrationState::Registered => "bg-green-500",
        RegistrationState::NotRegistered => "bg-destructive",
        RegistrationState::Unknown | RegistrationState::Unavailable => "bg-muted-foreground",
    };
    view! {
        <span data-name="RegistrationBadge" class="inline-flex items-center gap-2 text-sm">
            <span class=format!("inline-block size-2 rounded-full {dot}") aria-hidden="true"></span>
            <span>{state.label()}</span>
        </span>
    }
    .into_any()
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
        <div class="flex flex-col gap-2">
            <Label html_for=id.clone()>
                {label}
                {move || {
                    (!required.get().unwrap_or(false))
                        .then(|| {
                            view! { <span class="font-normal text-muted-foreground">"(facoltativo)"</span> }
                        })
                }}
            </Label>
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
                    view! {
                        <p id=hint_id class="text-xs text-muted-foreground">
                            {hint}
                        </p>
                    }
                })}
            {move || {
                message()
                    .map(|message| {
                        view! {
                            <p id=error_id.clone() class="text-sm text-destructive" role="alert">
                                {message}
                            </p>
                        }
                    })
            }}
        </div>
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
    view! {
        <div class="flex flex-col gap-1">
            <span class="text-sm font-medium">{label}</span>
            <span class="font-mono text-sm">{value}</span>
            <span class="text-xs text-muted-foreground">{hint}</span>
        </div>
    }
    .into_any()
}

/// Coppia etichetta-valore di una scheda di sola lettura.
#[component]
pub fn DetailItem(label: &'static str, children: Children) -> impl IntoView {
    view! {
        <div class="flex flex-col gap-1">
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
    let blocked = !blockers.is_empty() || !outbound_blockers.is_empty() || hidden_blockers > 0;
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
        <Card class="border-destructive/40">
            <CardHeader>
                <CardTitle>{title}</CardTitle>
                <CardDescription>{description}</CardDescription>
            </CardHeader>
            <CardContent>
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
/// `data-copy-target` (API degli appunti, o `execCommand` dove manca, per
/// esempio su HTTP non locale) e per un istante mostra "Copiato".
pub const COPY_SCRIPT: &str = "var b=this,t=document.getElementById(b.getAttribute('data-copy-target'));if(!t){return;}var v=t.textContent;var done=function(){var o=b.getAttribute('data-label')||b.textContent;b.setAttribute('data-label',o);b.textContent='Copiato';setTimeout(function(){b.textContent=o;},1500);};var fallback=function(){var a=document.createElement('textarea');a.value=v;a.setAttribute('readonly','');a.style.position='fixed';a.style.opacity='0';document.body.appendChild(a);a.select();try{if(document.execCommand('copy')){done();}}catch(e){}document.body.removeChild(a);};if(navigator.clipboard&&window.isSecureContext){navigator.clipboard.writeText(v).then(done,fallback);}else{fallback();}";

/// Pulsante che copia il testo dell'elemento con id `target`.
#[component]
pub fn CopyButton(#[prop(into)] target: String, label: &'static str) -> impl IntoView {
    view! {
        <Button
            variant=ButtonVariant::Outline
            size=ButtonSize::Sm
            attr:r#type="button"
            attr:data-copy-target=target
            attr:onclick=COPY_SCRIPT
        >
            {label}
        </Button>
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
        <div data-name="SipCredentials" class="flex flex-col gap-4">
            <Alert class="border-amber-500/60 text-amber-800 dark:text-amber-300" attr:role="alert">
                <AlertTitle>"Copia ora la password"</AlertTitle>
                <AlertDescription>
                    "La password SIP non verrà più mostrata. Se la perdi dovrai rigenerarla, e il telefono andrà riconfigurato."
                </AlertDescription>
            </Alert>
            <dl class="grid gap-3 sm:grid-cols-[auto_1fr_auto] sm:items-center">
                <CredentialRow label="Server (dominio SIP)" id="sip-server" value=server copy=credentials.sip_server.is_some() />
                <CredentialRow label="Porta" id="sip-port" value=format!("{port} (UDP o TCP)") copy=false />
                <CredentialRow label="Nome utente" id="sip-username" value=credentials.sip_username.clone() copy=true />
                <CredentialRow label="Password" id="sip-password" value=credentials.sip_password.clone() copy=true />
            </dl>
            <pre id="sip-all" class="hidden">{all}</pre>
            <div class="flex flex-wrap gap-2">
                <CopyButton target="sip-all" label="Copia tutte le credenziali" />
            </div>
            <p class="text-xs text-muted-foreground">
                "Nel telefono o nel softphone usa il nome utente anche come utente di autenticazione. Il server è l'indirizzo con cui apri questa pagina: se i telefoni sono in un'altra rete potrebbe servirne un altro."
            </p>
        </div>
    }
    .into_any()
}

#[component]
fn CredentialRow(
    label: &'static str,
    id: &'static str,
    #[prop(into)] value: String,
    copy: bool,
) -> impl IntoView {
    view! {
        <dt class="text-sm text-muted-foreground">{label}</dt>
        <dd id=id class="break-all font-mono text-sm">
            {value}
        </dd>
        <dd>{copy.then(|| view! { <CopyButton target=id label="Copia" /> })}</dd>
    }
    .into_any()
}
