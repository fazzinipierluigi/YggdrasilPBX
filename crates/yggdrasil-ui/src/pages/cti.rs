//! «Il mio telefono» (`/{t}/admin/me/phone`, Fase 4, pezzo 11, spec §8):
//! la Web CTI dell'utente per il proprio interno, con `WebCti: Scrittura`.
//!
//! Dall'alto: `PageHeader` con l'interno, l'avviso del collegamento in tempo
//! reale (§10.6), «Il mio interno» e «Presenza», «Chiamate in corso» con la
//! composizione, poi le schede «Contatti», «Storico» e «Segreteria». Ogni
//! sezione è un componente (§16: il pezzo 12 ne aggiunge uno). Senza interno
//! la pagina mostra solo l'intestazione e lo stato vuoto del §8.9.
//!
//! I dati iniziali vengono da `ui_cti_overview` con la pagina (SSR
//! `Async`); dopo l'idratazione il client WebSocket di `/{t}/cti/events`
//! dice quando rileggerli (nessun dato nei messaggi). I componenti di
//! rust-ui che si aprono con uno script (`Dialog`, `AlertDialog`, `Select`,
//! `DropdownMenu`) nascono con la pagina dal server e non si ricreano:
//! i dialoghi sono uno per pagina e si aprono col loro `DialogTrigger`
//! nascosto; solo i menu delle righe della segreteria nascono nel client e
//! i loro script si avviano con [`arm_scripts`].
//!
//! Pezzo 12b (spec 12 §16): la prima riga ha anche la `Card` «Telefono nel
//! browser» ([`WebPhoneCard`]), letta con la pagina da `ui_webrtc_config`;
//! «Il mio interno» ha la riga «Browser»; ogni «Chiama» passa da
//! [`Cti::place_call`], che usa il telefono nel browser se è pronto.

use crate::components::ui::alert::AlertDescription;
use crate::components::ui::alert_dialog::{
    AlertDialog, AlertDialogBody, AlertDialogClose, AlertDialogContent, AlertDialogFooter,
    AlertDialogHeader, AlertDialogTitle,
};
use crate::components::ui::badge::{Badge, BadgeVariant};
use crate::components::ui::button::{Button, ButtonSize, ButtonVariant};
use crate::components::ui::dialog::{
    Dialog, DialogBody, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader,
    DialogTitle, use_dialog_trigger_id,
};
use crate::components::ui::dropdown_menu::{
    DropdownMenu, DropdownMenuAction, DropdownMenuActionVariant, DropdownMenuAlign,
    DropdownMenuContent, DropdownMenuGroup, DropdownMenuItem, DropdownMenuTrigger,
};
use crate::components::ui::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle,
};
use crate::components::ui::field::{
    Field, FieldContent, FieldDescription, FieldLabel, FieldVariant,
};
use crate::components::ui::input::Input;
use crate::components::ui::input_group::{InputGroup, InputGroupAddon, InputGroupAddonAlign};
use crate::components::ui::radio_button::{RadioGroup, RadioGroupItem};
use crate::components::ui::select::{
    Select, SelectContent, SelectGroup, SelectOption, SelectTrigger,
};
use crate::components::ui::spinner::Spinner;
use crate::components::ui::status::{Status, StatusIndactorVariant};
use crate::components::ui::switch::Switch;
use crate::components::ui::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
use crate::components::ui::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use crate::components::ui::tooltip::{Tooltip, TooltipContent};
use crate::cti::{self as texts, fill};
use crate::pages::manage::{DestructiveAlert, WarningAlert};
use crate::pages::manage::{
    ErrorAlert, Loading, SectionCard, Toast, link_button_class, use_hydrated,
};
use crate::pages::presence::PRESENCE_STATUSES;
use crate::pages::sounds::ListenButton;
use crate::pages::users::RowDialogKey;
use crate::pages::webphone::WebPhoneCard;
use crate::pages::{PageHeader, TenantPhoneShell, arm_scripts, go, path_param};
use crate::server::{
    ACCESS_DENIED, CtiCallView, CtiContactRow, CtiContactsView, CtiHistoryRowView, CtiHistoryView,
    CtiMessageView, CtiOverviewView, CtiPresenceView, CtiVoicemailView, ManageError, OUTCOMES,
    SESSION_MISSING, WebPhoneConfigView, outcome_label, ui_cti_contacts, ui_cti_dial,
    ui_cti_hangup, ui_cti_history, ui_cti_hold, ui_cti_overview, ui_cti_resume, ui_cti_set_dnd,
    ui_cti_set_status, ui_cti_transfer, ui_cti_transfer_cancel, ui_cti_transfer_complete,
    ui_cti_voicemail, ui_cti_voicemail_delete, ui_cti_voicemail_mark, ui_webrtc_config,
};
use crate::webphone::{self as phone_texts, PhoneState, Route, route, use_web_phone};
use icons::{Delete, EllipsisVertical, Phone};
use leptos::leptos_dom::helpers::{
    IntervalHandle, TimeoutHandle, request_animation_frame, set_interval_with_handle,
    set_timeout_with_handle,
};
use leptos::prelude::*;
use std::collections::HashMap;
use std::time::Duration;

/// Chiave del dialogo «Trasferisci la chiamata» (`RowDialogKey`).
const TRANSFER_DIALOG: &str = "cti-transfer";
/// Chiave della conferma «Cancella» di un messaggio.
const DELETE_DIALOG: &str = "cti-voicemail-delete";
/// Attesa che raccoglie gli avvisi vicini prima di rileggere la panoramica
/// (§10.3).
const REFRESH_DELAY: Duration = Duration::from_millis(150);
/// Attesa dopo l'ultimo tasto nelle ricerche (§8.7).
const SEARCH_DELAY: Duration = Duration::from_millis(300);
/// Rilettura di sicurezza con il WebSocket aperto e da chiuso (§10.6).
const POLL_OPEN: Duration = Duration::from_secs(60);
const POLL_CLOSED: Duration = Duration::from_secs(10);
/// Senza alcun messaggio per questo tempo la connessione si dà per chiusa.
const IDLE_LIMIT: Duration = Duration::from_secs(60);
/// Lunghezza massima di un numero nella composizione e nel trasferimento.
const NUMBER_MAX: &str = "40";
/// Lunghezza massima delle ricerche di contatti e storico: oltre, il server
/// risponde «Filtro non valido.» (`services::cti::MAX_SEARCH`).
const SEARCH_MAX: &str = "40";

/// Periodi dello storico: valore della server function ed etichetta.
const PERIODS: [(&str, &str); 4] = [
    ("7d", texts::PERIOD_7D),
    ("30d", texts::PERIOD_30D),
    ("90d", texts::PERIOD_90D),
    ("all", texts::PERIOD_ALL),
];
/// Direzioni dello storico (come la pagina «Registro chiamate»).
const DIRECTIONS: [(&str, &str); 4] = [
    ("", texts::DIRECTION_FILTER_ALL),
    ("inbound", texts::DIRECTION_FILTER_INBOUND),
    ("outbound", texts::DIRECTION_FILTER_OUTBOUND),
    ("internal", texts::DIRECTION_FILTER_INTERNAL),
];

// ------------------------------------------------------------ browser ----

/// L'ora del browser in RFC 3339 con il suo fuso (solo nel browser).
fn browser_now() -> String {
    let date = js_sys::Date::new_0();
    let unix = (date.get_time() / 1000.0).floor() as i64;
    let offset = -(date.get_timezone_offset() as i64) * 60;
    texts::rfc3339_at(unix, offset)
}

/// Ricarica la pagina (l'interno legato è cambiato: §8.9).
fn reload() {
    if let Some(window) = web_sys::window() {
        let _ = window.location().reload();
    }
}

/// Apre il dialogo della pagina con la chiave `key` (il suo
/// `DialogTrigger` nascosto, [`RowDialogKey`]).
fn open_dialog(key: &str) {
    use wasm_bindgen::JsCast;
    let selector = format!("[data-row-dialog=\"{key}\"]");
    if let Some(trigger) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector(&selector).ok().flatten())
        .and_then(|trigger| trigger.dyn_into::<web_sys::HtmlElement>().ok())
    {
        trigger.click();
    }
}

// ------------------------------------------------------------ contesto ----

/// Stato del collegamento in tempo reale (§10.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// Aperto (o non ancora provato): nessun avviso.
    Open,
    /// Chiuso: nuovo tentativo fra questi secondi.
    Closed(u32),
    /// Troppe finestre (429): nessun nuovo tentativo.
    TooMany,
    /// Permesso perso (4403): la pagina mostra solo l'avviso.
    Forbidden,
}

/// Notifica (`sonner`) da mostrare: il numero la rende nuova anche con lo
/// stesso testo.
type Notice = Option<(u32, String)>;

/// Mostra `message` con sonner: il numero la rende nuova anche con lo
/// stesso testo.
fn bump(notice: RwSignal<Notice>, message: &str) {
    notice.update(|notice| {
        *notice = Some((
            notice.as_ref().map_or(0, |(n, _)| n + 1),
            message.to_string(),
        ))
    });
}

/// Dove è andata una chiamata chiesta con [`Cti::place_call`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placed {
    /// Dal telefono nel browser.
    Browser,
    /// Con `ui_cti_dial` (l'esito arriva da `Cti::dial`).
    Server,
    /// Rifiutata nel browser (già in chiamata, numero non componibile).
    Refused,
}

/// Stato condiviso dalle sezioni della pagina.
#[derive(Clone, Copy)]
struct Cti {
    tenant: StoredValue<String>,
    overview: RwSignal<CtiOverviewView>,
    link: RwSignal<Link>,
    notice: RwSignal<Notice>,
    /// Ora del browser (RFC 3339), `None` sul server e all'idratazione.
    now: Memo<Option<String>>,
    /// Rilettura della panoramica fra [`REFRESH_DELAY`].
    refresh: Callback<()>,
    /// Click-to-call del centralino (`ui_cti_dial`): `pending()` e
    /// `value()` disattivano i bottoni e danno l'esito.
    dial: Action<String, Result<(), ManageError>>,
    /// Ogni «Chiama» (composizione, contatti, storico, segreteria) passa da
    /// qui (spec 12 §15.4, PF1): telefono nel browser pronto e libero →
    /// chiamata dal browser; in squillo o in chiamata → rifiuto; altrimenti
    /// [`Self::dial`].
    place_call: Callback<String, Placed>,
    /// Cresce a ogni avviso `calls`: la segreteria si rilegge.
    voicemail_reload: RwSignal<u32>,
    hydrated: ReadSignal<bool>,
}

impl Cti {
    fn notify(self, message: &str) {
        bump(self.notice, message);
    }

    /// Un errore di sessione o di permesso cambia la pagina; `true` se lo
    /// era.
    fn session_error(self, error: &ManageError) -> bool {
        if error.message == SESSION_MISSING {
            go(&format!("/{}/login", self.tenant.get_value()));
            true
        } else if error.message == ACCESS_DENIED {
            self.link.set(Link::Forbidden);
            true
        } else {
            false
        }
    }

    /// Quando, rispetto all'ora del browser (sul server rispetto alla data
    /// stessa: «oggi …» fino all'idratazione).
    fn when(self, ts: &str) -> String {
        let now = self.now.get();
        texts::relative_day(ts, now.as_deref().unwrap_or(ts))
    }
}

// --------------------------------------------------------------- pagina ----

/// Pagina «Il mio telefono».
#[component]
pub fn CtiPage() -> impl IntoView {
    let tenant = path_param("tenant");
    let data = {
        let tenant = tenant.clone();
        OnceResource::new({
            async move {
                let overview = ui_cti_overview(tenant.clone()).await?;
                let phone = ui_webrtc_config(tenant).await?;
                Ok::<_, ManageError>((overview, phone))
            }
        })
    };
    view! {
        <TenantPhoneShell>
            <div class="flex w-full min-w-0 flex-col gap-3" data-name="CtiPage">
                <Suspense fallback=Loading>
                    {move || {
                        let tenant = tenant.clone();
                        Suspend::new(async move {
                            match data.await {
                                Ok((view, phone)) => {
                                    view! { <CtiBody initial=view tenant=tenant phone=phone /> }.into_any()
                                }
                                Err(error) => {
                                    view! {
                                        <PageHeader title=texts::PAGE_TITLE />
                                        <ErrorAlert error=error tenant=tenant />
                                    }
                                        .into_any()
                                }
                            }
                        })
                    }}
                </Suspense>
            </div>
        </TenantPhoneShell>
    }
    .into_any()
}

/// Il corpo della pagina con i dati iniziali e la risposta di
/// `ui_webrtc_config` (`phone`); avvia (nel browser) l'orologio, la
/// rilettura e il client WebSocket.
#[component]
pub fn CtiBody(
    initial: CtiOverviewView,
    tenant: String,
    phone: WebPhoneConfigView,
) -> impl IntoView {
    let hydrated = use_hydrated();
    let shown_extension = initial.extension.as_ref().map(|ext| ext.number.clone());
    let overview = RwSignal::new(initial.clone());
    let link = RwSignal::new(Link::Open);
    let notice = RwSignal::new(None::<(u32, String)>);
    let voicemail_reload = RwSignal::new(0u32);
    // Orologio: fermo a zero sul server e all'idratazione, poi ogni secondo.
    let tick = RwSignal::new(0u32);
    let now = Memo::new(move |_| (tick.get() > 0).then(browser_now));
    let tenant_value = StoredValue::new(tenant);

    let fetch = Action::new(move |_: &()| ui_cti_overview(tenant_value.get_value()));
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let refresh = Callback::new(move |_: ()| {
        if let Some(handle) = timer.get_value() {
            handle.clear();
        }
        let handle = set_timeout_with_handle(
            move || {
                fetch.dispatch(());
            },
            REFRESH_DELAY,
        );
        timer.set_value(handle.ok());
    });
    let dial = Action::new(move |to: &String| ui_cti_dial(tenant_value.get_value(), to.clone()));
    let web_phone = use_web_phone();
    let place_call = Callback::new(move |to: String| {
        let way = web_phone.map_or(Route::Server, |web_phone| {
            route(&web_phone.state.get_untracked(), &to)
        });
        match (way, web_phone) {
            // Pronto e libero, anche in una scheda specchio. «Chiamata
            // avviata dal browser.» la notifica il telefono quando la
            // chiamata parte davvero.
            (Route::Browser(number), Some(web_phone)) => {
                web_phone.call(&number);
                Placed::Browser
            }
            (Route::Busy, _) => {
                bump(notice, phone_texts::ALREADY_IN_CALL);
                Placed::Refused
            }
            (Route::Invalid, _) => {
                bump(notice, texts::ERR_INVALID_NUMBER);
                Placed::Refused
            }
            _ => {
                dial.dispatch(to);
                Placed::Server
            }
        }
    });
    let cti = Cti {
        tenant: tenant_value,
        overview,
        link,
        notice,
        now,
        refresh,
        dial,
        place_call,
        voicemail_reload,
        hydrated,
    };
    {
        let shown = shown_extension.clone();
        Effect::new(move |_| match fetch.value().get() {
            Some(Ok(view)) => {
                // Interno collegato o cambiato: la pagina si rifà dal server.
                if view.extension.as_ref().map(|ext| &ext.number) != shown.as_ref() {
                    reload();
                } else {
                    // Una chiamata chiusa può aver lasciato un messaggio
                    // (§14.3): solo allora la segreteria si rilegge.
                    let closed = overview.with_untracked(|old| {
                        old.calls
                            .iter()
                            .any(|call| view.calls.iter().all(|now| now.id != call.id))
                    });
                    overview.set(view);
                    if closed {
                        cti.voicemail_reload.update(|n| *n = n.wrapping_add(1));
                    }
                }
            }
            Some(Err(error)) => {
                cti.session_error(&error);
            }
            None => {}
        });
    }
    Effect::new(move |_| {
        if let Some(result) = dial.value().get() {
            match result {
                Ok(()) => {
                    cti.notify(texts::DIAL_STARTED);
                    refresh.run(());
                }
                Err(error) => {
                    cti.session_error(&error);
                }
            }
        }
    });
    start_browser_side(cti, tick, shown_extension);

    let forbidden = Memo::new(move |_| link.get() == Link::Forbidden);
    let description = match &initial.extension {
        Some(ext) => texts::other_label("extension", Some(&ext.number), Some(&ext.name)),
        None => texts::NO_EXTENSION_SUBTITLE.to_string(),
    };
    let with_extension = initial.extension.is_some();
    view! {
        <PageHeader title=texts::PAGE_TITLE description=description />
        <LinkAlert cti=cti />
        {move || {
            notice
                .get()
                .map(|(_, message)| view! { <Toast message=message /> })
        }}
        <Show
            when=move || !forbidden.get()
            fallback=|| {
                view! {
                    <DestructiveAlert attr:role="alert" attr:data-name="CtiForbidden">
                        <AlertDescription>{texts::ERR_NO_ACCESS}</AlertDescription>
                    </DestructiveAlert>
                }
            }
        >
            <CtiContent cti=cti with_extension=with_extension phone=phone.clone() />
        </Show>
    }
    .into_any()
}

/// Le sezioni della pagina (§8.2) o, senza interno, lo stato vuoto (§8.9).
#[component]
fn CtiContent(cti: Cti, with_extension: bool, phone: WebPhoneConfigView) -> impl IntoView {
    if with_extension {
        view! {
            <div class="grid w-full min-w-0 items-start gap-3 lg:grid-cols-[22rem_minmax(0,1fr)]" data-name="CtiLayout">
                <div class="flex w-full min-w-0 flex-col gap-3" data-name="CtiPhoneColumn">
                    <DialPad cti=cti />
                    <WebPhoneCard phone=phone keypad=false />
                </div>
                <div class="flex w-full min-w-0 flex-col gap-3" data-name="CtiSideColumn">
                    <div class="grid w-full min-w-0 gap-3 md:grid-cols-2">
                        <MyExtensionCard cti=cti />
                        <PresenceCard cti=cti />
                    </div>
                    <CallsCard cti=cti />
                    <CtiTabs cti=cti />
                </div>
            </div>
        }
        .into_any()
    } else {
        view! {
            <div data-name="CtiNoExtension">
                <Empty class="gap-3 p-6">
                    <EmptyHeader>
                        <EmptyTitle class="text-base">{texts::NO_EXTENSION_TITLE}</EmptyTitle>
                        <EmptyDescription class="max-w-prose">
                            {texts::NO_EXTENSION_DESCRIPTION}
                        </EmptyDescription>
                    </EmptyHeader>
                </Empty>
            </div>
        }
        .into_any()
    }
}

/// Avviso del collegamento in tempo reale, solo quando serve (§10.6).
#[component]
fn LinkAlert(cti: Cti) -> impl IntoView {
    move || {
        let text = match cti.link.get() {
            Link::Closed(seconds) => fill(texts::REALTIME_LOST, &[&seconds.to_string()]),
            Link::TooMany => texts::TOO_MANY_WINDOWS.to_string(),
            Link::Open | Link::Forbidden => return None,
        };
        Some(view! {
            <WarningAlert attr:role="status" attr:data-name="CtiLinkAlert">
                <AlertDescription>{text}</AlertDescription>
            </WarningAlert>
        })
    }
}

// ------------------------------------------------------- lato browser ----

/// Orologio, rilettura periodica e client WebSocket: solo nel browser, dopo
/// l'idratazione, fermati quando si lascia la pagina. Sul server non fa
/// nulla (vedi `refresh_every`: un `on_cleanup` dell'SSR girerebbe in un
/// altro thread).
fn start_browser_side(cti: Cti, tick: RwSignal<u32>, shown: Option<String>) {
    if !cfg!(target_arch = "wasm32") {
        return;
    }
    let clock: StoredValue<Option<IntervalHandle>, LocalStorage> = StoredValue::new_local(None);
    let client: StoredValue<Option<realtime::Client>, LocalStorage> = StoredValue::new_local(None);
    Effect::new(move |_| {
        tick.update(|count| *count = count.wrapping_add(1));
        if clock.get_value().is_none()
            && let Ok(handle) = set_interval_with_handle(
                move || tick.update(|count| *count = count.wrapping_add(1)),
                Duration::from_secs(1),
            )
        {
            clock.set_value(Some(handle));
        }
        if client.with_value(Option::is_none) {
            client.set_value(Some(realtime::Client::start(cti, shown.clone())));
        }
    });
    on_cleanup(move || {
        if let Some(handle) = clock.try_get_value().flatten() {
            handle.clear();
        }
        if let Some(client) = client.try_get_value().flatten() {
            client.stop();
        }
    });
}

/// Il client WebSocket degli avvisi (§10.3, §10.6).
mod realtime {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::Closure;
    use web_sys::{CloseEvent, MessageEvent, WebSocket, XmlHttpRequest};

    /// Chiusura del server: sessione finita (§10.5).
    const SESSION_ENDED: u16 = 4401;
    /// Chiusura del server: permesso perso.
    const FORBIDDEN: u16 = 4403;

    struct State {
        cti: Cti,
        /// L'interno mostrato dalla pagina.
        shown: Option<String>,
        socket: Option<WebSocket>,
        /// La connessione corrente si è aperta.
        opened: bool,
        /// Tentativi falliti di fila.
        attempt: u32,
        retry: Option<TimeoutHandle>,
        idle: Option<TimeoutHandle>,
        poll: Option<IntervalHandle>,
        stopped: bool,
        on_open: Option<Closure<dyn FnMut()>>,
        on_message: Option<Closure<dyn FnMut(MessageEvent)>>,
        on_close: Option<Closure<dyn FnMut(CloseEvent)>>,
        probe: Option<(XmlHttpRequest, Closure<dyn FnMut()>)>,
    }

    /// Handle del client: [`Client::stop`] chiude il socket e i timer.
    #[derive(Clone)]
    pub(super) struct Client(Rc<RefCell<State>>);

    impl Client {
        pub(super) fn start(cti: Cti, shown: Option<String>) -> Self {
            let client = Self(Rc::new(RefCell::new(State {
                cti,
                shown,
                socket: None,
                opened: false,
                attempt: 0,
                retry: None,
                idle: None,
                poll: None,
                stopped: false,
                on_open: None,
                on_message: None,
                on_close: None,
                probe: None,
            })));
            // Le richiamate nascono una volta e servono ogni socket: nessuna
            // si libera mentre è in corso.
            let weak = Rc::downgrade(&client.0);
            let on_open = Closure::<dyn FnMut()>::new({
                let weak = weak.clone();
                move || {
                    if let Some(state) = weak.upgrade() {
                        Self(state).opened();
                    }
                }
            });
            let on_message = Closure::<dyn FnMut(MessageEvent)>::new({
                let weak = weak.clone();
                move |event: MessageEvent| {
                    if let Some(state) = weak.upgrade()
                        && let Some(text) = event.data().as_string()
                    {
                        Self(state).message(&text);
                    }
                }
            });
            let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |event: CloseEvent| {
                if let Some(state) = weak.upgrade() {
                    Self(state).closed(event.code());
                }
            });
            {
                let mut state = client.0.borrow_mut();
                state.on_open = Some(on_open);
                state.on_message = Some(on_message);
                state.on_close = Some(on_close);
            }
            client.poll_every(POLL_CLOSED);
            client.connect();
            client
        }

        /// Ferma tutto (la pagina si chiude).
        pub(super) fn stop(&self) {
            let mut state = self.0.borrow_mut();
            state.stopped = true;
            for handle in [state.retry.take(), state.idle.take()]
                .into_iter()
                .flatten()
            {
                handle.clear();
            }
            if let Some(handle) = state.poll.take() {
                handle.clear();
            }
            if let Some(socket) = state.socket.take() {
                detach(&socket);
                let _ = socket.close();
            }
            if let Some((request, _)) = state.probe.take() {
                request.set_onloadend(None);
                let _ = request.abort();
            }
            // Le richiamate restano: `stop` può arrivare da una di loro
            // (4403), che non si libera mentre gira.
        }

        fn cti(&self) -> Cti {
            self.0.borrow().cti
        }

        fn tenant(&self) -> String {
            self.cti().tenant.get_value()
        }

        /// Indirizzo `ws(s)://<host>/<tenant>/cti/events`.
        fn url(&self) -> Option<String> {
            let location = web_sys::window()?.location();
            let scheme = if location.protocol().ok()? == "https:" {
                "wss"
            } else {
                "ws"
            };
            let host = location.host().ok()?;
            Some(format!("{scheme}://{host}/{}/cti/events", self.tenant()))
        }

        fn connect(&self) {
            let Some(url) = self.url() else {
                return;
            };
            let mut state = self.0.borrow_mut();
            if state.stopped {
                return;
            }
            state.retry = None;
            state.opened = false;
            let Ok(socket) = WebSocket::new(&url) else {
                drop(state);
                self.schedule_retry();
                return;
            };
            if let Some(callback) = &state.on_open {
                socket.set_onopen(Some(callback.as_ref().unchecked_ref()));
            }
            if let Some(callback) = &state.on_message {
                socket.set_onmessage(Some(callback.as_ref().unchecked_ref()));
            }
            if let Some(callback) = &state.on_close {
                socket.set_onclose(Some(callback.as_ref().unchecked_ref()));
            }
            state.socket = Some(socket);
        }

        fn opened(&self) {
            let cti = {
                let mut state = self.0.borrow_mut();
                state.opened = true;
                state.attempt = 0;
                state.cti
            };
            cti.link.set(Link::Open);
            self.poll_every(POLL_OPEN);
            self.watch_idle();
            cti.refresh.run(());
        }

        fn message(&self, text: &str) {
            self.watch_idle();
            let (cti, shown) = {
                let state = self.0.borrow();
                (state.cti, state.shown.clone())
            };
            match texts::ws_message(text) {
                Some(texts::WsMessage::Hello(extension)) => {
                    if extension != shown {
                        reload();
                    } else {
                        cti.refresh.run(());
                    }
                }
                // La segreteria si rilegge quando la panoramica nuova
                // perde una chiamata (vedi `CtiBody`), non a ogni avviso.
                Some(texts::WsMessage::Changed(_)) | Some(texts::WsMessage::Resync) => {
                    cti.refresh.run(());
                }
                Some(texts::WsMessage::Heartbeat) | None => {}
            }
        }

        fn closed(&self, code: u16) {
            let (cti, opened) = {
                let mut state = self.0.borrow_mut();
                if state.stopped {
                    return;
                }
                if let Some(socket) = state.socket.take() {
                    detach(&socket);
                }
                if let Some(handle) = state.idle.take() {
                    handle.clear();
                }
                (state.cti, state.opened)
            };
            match code {
                SESSION_ENDED => go(&format!("/{}/login", self.tenant())),
                FORBIDDEN => {
                    cti.link.set(Link::Forbidden);
                    self.stop();
                }
                // L'apertura non è riuscita: il browser non dice lo stato
                // HTTP, lo chiede una richiesta normale alla stessa rotta.
                _ if !opened => self.probe(),
                _ => self.schedule_retry(),
            }
        }

        /// `GET` della rotta senza upgrade: 429 troppe finestre, 401 sessione
        /// finita, 403 permesso perso, altro un nuovo tentativo.
        fn probe(&self) {
            let Ok(request) = XmlHttpRequest::new() else {
                self.schedule_retry();
                return;
            };
            let path = format!("/{}/cti/events", self.tenant());
            let weak = Rc::downgrade(&self.0);
            let done = Closure::<dyn FnMut()>::new({
                let request = request.clone();
                move || {
                    let Some(state) = weak.upgrade() else {
                        return;
                    };
                    let client = Client(state);
                    // La richiamata si libera dopo, non mentre gira.
                    let probe = client.0.borrow_mut().probe.take();
                    let status = request.status().unwrap_or(0);
                    client.after_probe(status);
                    if let Some(probe) = probe {
                        let _ = set_timeout_with_handle(move || drop(probe), Duration::ZERO);
                    }
                }
            });
            request.set_onloadend(Some(done.as_ref().unchecked_ref()));
            if request.open("GET", &path).is_err() || request.send().is_err() {
                self.schedule_retry();
                return;
            }
            self.0.borrow_mut().probe = Some((request, done));
        }

        fn after_probe(&self, status: u16) {
            let cti = self.cti();
            match status {
                429 => {
                    cti.link.set(Link::TooMany);
                    self.poll_every(POLL_CLOSED);
                }
                401 => go(&format!("/{}/login", self.tenant())),
                403 => {
                    cti.link.set(Link::Forbidden);
                    self.stop();
                }
                _ => self.schedule_retry(),
            }
        }

        /// Nuovo tentativo dopo 1, 2, 4, 8, 15, 30 s (±20%), rilettura ogni
        /// 10 s nel frattempo.
        fn schedule_retry(&self) {
            let (cti, attempt) = {
                let mut state = self.0.borrow_mut();
                if state.stopped {
                    return;
                }
                let attempt = state.attempt;
                state.attempt = attempt.saturating_add(1);
                (state.cti, attempt)
            };
            let base = f64::from(texts::reconnect_delay_s(attempt));
            let delay = base * (0.8 + 0.4 * js_sys::Math::random());
            cti.link.set(Link::Closed(delay.round().max(1.0) as u32));
            self.poll_every(POLL_CLOSED);
            let client = self.clone();
            let handle = set_timeout_with_handle(
                move || client.connect(),
                Duration::from_millis((delay * 1000.0) as u64),
            );
            self.0.borrow_mut().retry = handle.ok();
        }

        /// 60 s senza messaggi (il server ne manda uno ogni 25 s): la
        /// connessione si dà per chiusa.
        fn watch_idle(&self) {
            if let Some(handle) = self.0.borrow_mut().idle.take() {
                handle.clear();
            }
            let client = self.clone();
            let handle = set_timeout_with_handle(
                move || {
                    let socket = client.0.borrow_mut().socket.take();
                    if let Some(socket) = socket {
                        detach(&socket);
                        let _ = socket.close();
                        client.schedule_retry();
                    }
                },
                IDLE_LIMIT,
            );
            self.0.borrow_mut().idle = handle.ok();
        }

        /// Rilettura della panoramica ogni `period`.
        fn poll_every(&self, period: Duration) {
            let mut state = self.0.borrow_mut();
            if state.stopped {
                return;
            }
            if let Some(handle) = state.poll.take() {
                handle.clear();
            }
            let refresh = state.cti.refresh;
            state.poll = set_interval_with_handle(move || refresh.run(()), period).ok();
        }
    }

    /// Toglie le richiamate da un socket che non serve più.
    fn detach(socket: &WebSocket) {
        socket.set_onopen(None);
        socket.set_onmessage(None);
        socket.set_onclose(None);
    }
}

// ------------------------------------------------------- «Il mio interno» ----

/// «Il mio interno» (§8.3): stato, registrazione, postazione, avviso del bus.
#[component]
fn MyExtensionCard(cti: Cti) -> impl IntoView {
    let state = move || {
        let overview = cti.overview.get();
        let (label, variant) = match &overview.state {
            Some(state) => {
                let label = texts::ext_status_label(&state.status, state.ringing);
                let variant = match label {
                    texts::STATUS_IDLE => StatusIndactorVariant::Active,
                    texts::STATUS_RINGING => StatusIndactorVariant::Normal,
                    texts::STATUS_BUSY => StatusIndactorVariant::Inactive,
                    _ => StatusIndactorVariant::Default,
                };
                (label, variant)
            }
            None => (texts::STATUS_OFFLINE, StatusIndactorVariant::Default),
        };
        // La riga «Telefono» è il solo telefono: il browser registrato non
        // la accende (spec 12 §13.10).
        let registered = overview
            .state
            .as_ref()
            .is_some_and(|state| state.devices.phone);
        // La riga «Browser» legge solo il telefono nel browser (spec 12
        // §16.2).
        let browser = overview
            .state
            .as_ref()
            .is_some_and(|state| state.devices.browser);
        let desk = overview
            .state
            .as_ref()
            .and_then(|state| state.desk.clone())
            .map(|desk| {
                view! { <p class="text-sm">{fill(texts::DESK_OCCUPIED, &[&desk])}</p> }
            });
        let stale = (!overview.available).then(|| {
            view! {
                <Tooltip attr:data-name="CtiStale">
                    <Badge variant=BadgeVariant::Warning>{texts::STALE_BADGE}</Badge>
                    <TooltipContent>{texts::STALE_TOOLTIP}</TooltipContent>
                </Tooltip>
            }
        });
        view! {
            <div class="flex flex-wrap items-center gap-3">
                <Status variant=variant class="w-fit" attr:data-name="CtiExtensionStatus">
                    <Badge variant=BadgeVariant::Outline class="px-3 py-1 text-sm">{label}</Badge>
                </Status>
                {stale}
            </div>
            <p class="text-sm">
                <span class="text-muted-foreground">{texts::PHONE_LABEL}": "</span>
                {if registered { texts::PHONE_REGISTERED } else { texts::PHONE_NOT_REGISTERED }}
            </p>
            <p class="text-sm">
                <span class="text-muted-foreground">{phone_texts::BROWSER_ROW}": "</span>
                {if browser { texts::PHONE_REGISTERED } else { texts::PHONE_NOT_REGISTERED }}
            </p>
            {desk}
        }
    };
    view! {
        <SectionCard title=texts::CARD_EXTENSION class="w-full">
            <div class="flex w-full min-w-0 flex-col gap-3" data-name="MyExtensionCard">
                {state}
            </div>
        </SectionCard>
    }
}

// ------------------------------------------------------------- «Presenza» ----

/// «Presenza» (§8.4): non disturbare e stato manuale. Durante la richiesta
/// il controllo è disabilitato; un errore rimette il valore di prima e
/// mostra il testo del §19.
#[component]
fn PresenceCard(cti: Cti) -> impl IntoView {
    let presence = Memo::new(move |_| cti.overview.get().presence.unwrap_or_default());
    let error = RwSignal::new(None::<ManageError>);
    // Valore scelto mentre la richiesta è in corso.
    let dnd_chosen = RwSignal::new(None::<bool>);
    let status_chosen = RwSignal::new(None::<String>);
    let set_dnd = Action::new(move |dnd: &bool| ui_cti_set_dnd(cti.tenant.get_value(), *dnd));
    let set_status = Action::new(move |status: &String| {
        ui_cti_set_status(cti.tenant.get_value(), status.clone())
    });
    let saved = move |result: Result<CtiPresenceView, ManageError>, done: &str| match result {
        Ok(view) => {
            cti.overview
                .update(|overview| overview.presence = Some(view));
            error.set(None);
            cti.notify(done);
        }
        Err(failure) => {
            if !cti.session_error(&failure) {
                error.set(Some(failure));
            }
        }
    };
    Effect::new(move |_| {
        if let Some(result) = set_dnd.value().get() {
            let on = dnd_chosen.get_untracked().unwrap_or(false);
            dnd_chosen.set(None);
            saved(result, if on { texts::DND_ON } else { texts::DND_OFF });
        }
    });
    Effect::new(move |_| {
        if let Some(result) = set_status.value().get() {
            status_chosen.set(None);
            saved(result, texts::STATUS_UPDATED);
        }
    });
    let dnd = Memo::new(move |_| dnd_chosen.get().unwrap_or_else(|| presence.get().dnd));
    let status = Memo::new(move |_| status_chosen.get().unwrap_or_else(|| presence.get().status));
    let busy = move || set_dnd.pending().get() || set_status.pending().get();
    let toggle = move |_| {
        if !cti.hydrated.get_untracked() || set_dnd.pending().get_untracked() {
            return;
        }
        let next = !dnd.get_untracked();
        dnd_chosen.set(Some(next));
        set_dnd.dispatch(next);
    };
    let choose = move |value: &'static str| {
        if !cti.hydrated.get_untracked()
            || set_status.pending().get_untracked()
            || status.get_untracked() == value
        {
            return;
        }
        status_chosen.set(Some(value.to_string()));
        set_status.dispatch(value.to_string());
    };
    // Lo Switch tiene il proprio stato: si rifà a ogni cambio del valore,
    // così un errore lo rimette com'era.
    let switch = move || {
        let checked = dnd.get();
        view! {
            <Switch
                id="cti-dnd"
                checked=checked
                aria_label=texts::DND_LABEL
                attr:disabled=move || set_dnd.pending().get()
            />
        }
    };
    let changed = move || {
        let presence = presence.get();
        let (at, source) = (presence.dnd_changed_at?, presence.dnd_source?);
        let text = fill(
            texts::CHANGED_BY,
            &[&cti.when(&at), texts::source_label(&source)],
        );
        Some(view! { <FieldDescription class="text-xs">{text}</FieldDescription> })
    };
    // Le opzioni leggono il contesto del `Select`: si creano dentro di lui.
    let options = move || {
        PRESENCE_STATUSES
            .iter()
            .map(|(value, label)| {
                let value = *value;
                view! {
                    <SelectOption
                        aria_selected=Signal::derive(move || status.get() == value)
                        on:click=move |_| choose(value)
                    >
                        {*label}
                    </SelectOption>
                }
            })
            .collect_view()
    };
    let status_label = move || {
        let current = status.get();
        PRESENCE_STATUSES
            .iter()
            .find(|(value, _)| *value == current)
            .map_or(current.clone(), |(_, label)| (*label).to_string())
    };
    let alert_tenant = cti.tenant.get_value();
    view! {
        <SectionCard title=texts::CARD_PRESENCE class="w-full">
            <div class="flex w-full min-w-0 flex-col gap-4" data-name="PresenceCard">
                {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                <Field variant=FieldVariant::Horizontal class="items-start gap-3">
                    <span class="flex pt-0.5" on:click=toggle>{switch}</span>
                    <FieldContent>
                        <FieldLabel html_for="cti-dnd">{texts::DND_LABEL}</FieldLabel>
                        <FieldDescription class="text-xs">{texts::DND_DESCRIPTION}</FieldDescription>
                        {changed}
                    </FieldContent>
                </Field>
                <Field class="gap-2">
                    <FieldLabel html_for="cti-status">{texts::STATUS_FIELD}</FieldLabel>
                    <Select class="w-full max-w-64">
                        <SelectTrigger id="cti-status" attr:disabled=busy>
                            <span class="truncate">{status_label}</span>
                        </SelectTrigger>
                        <SelectContent class="w-64">
                            <SelectGroup aria_label=texts::STATUS_FIELD>{options()}</SelectGroup>
                        </SelectContent>
                    </Select>
                </Field>
            </div>
        </SectionCard>
    }
}

// ---------------------------------------------------------- «Tastierino» ----

/// I tasti del tastierino, in ordine di griglia.
const DIAL_KEYS: [char; 12] = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '*', '0', '#'];

/// Il numero dopo un tasto: la cifra in coda finché il numero ha meno di
/// [`NUMBER_MAX`] caratteri.
fn push_key(number: &str, key: char) -> Option<String> {
    let max: usize = NUMBER_MAX.parse().unwrap_or(40);
    (number.chars().count() < max).then(|| format!("{number}{key}"))
}

/// «Tastierino»: display del numero, 12 tasti e «Chiama» (la composizione
/// del §8.6, sempre visibile). Durante una chiamata del telefono nel
/// browser i tasti mandano i toni (DTMF) e non scrivono nel display.
#[component]
fn DialPad(cti: Cti) -> impl IntoView {
    let number = RwSignal::new(String::new());
    let error = RwSignal::new(None::<ManageError>);
    let tones = RwSignal::new(String::new());
    let phone = use_web_phone();
    let in_call = Signal::derive(move || {
        phone.is_some_and(|phone| matches!(phone.state.get(), PhoneState::InCall { .. }))
    });
    // I toni si azzerano a fine chiamata.
    Effect::new(move |_| {
        if !in_call.get() {
            tones.set(String::new());
        }
    });
    // La composizione si svuota solo dopo una chiamata partita da lei
    // (§8.6): un click-to-call da contatti, storico o segreteria lascia il
    // numero che si stava scrivendo.
    let from_dial_box = StoredValue::new(false);
    Effect::new(move |_| match cti.dial.value().get() {
        Some(Ok(())) => {
            if from_dial_box.get_value() {
                number.set(String::new());
            }
            from_dial_box.set_value(false);
            error.set(None);
        }
        Some(Err(failure)) => {
            from_dial_box.set_value(false);
            if failure.message != SESSION_MISSING && failure.message != ACCESS_DENIED {
                error.set(Some(failure));
            }
        }
        None => {}
    });
    let dialing = cti.dial.pending();
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let to = number.get_untracked().trim().to_string();
        if to.is_empty() || !cti.hydrated.get_untracked() || dialing.get_untracked() {
            return;
        }
        from_dial_box.set_value(true);
        match cti.place_call.run(to) {
            // Partita dal browser: la composizione si svuota come dopo
            // `ui_cti_dial`.
            Placed::Browser => {
                from_dial_box.set_value(false);
                number.set(String::new());
                error.set(None);
            }
            Placed::Refused => from_dial_box.set_value(false),
            Placed::Server => {}
        }
    };
    let press = move |key: char| {
        if !cti.hydrated.get_untracked() {
            return;
        }
        if in_call.get_untracked() {
            if let Some(phone) = phone {
                phone.dtmf(key);
                tones.update(|tones| tones.push(key));
            }
        } else if let Some(next) = number.with_untracked(|number| push_key(number, key)) {
            number.set(next);
        }
    };
    let delete = move |_| {
        number.update(|number| {
            number.pop();
        });
    };
    let keys = DIAL_KEYS
        .iter()
        .map(|key| {
            let key = *key;
            view! {
                <Button
                    variant=ButtonVariant::Outline
                    class="h-12 w-full text-lg font-mono"
                    attr:r#type="button"
                    attr:data-key=key.to_string()
                    attr:disabled=move || !cti.hydrated.get()
                    on:click=move |_| press(key)
                >
                    {key.to_string()}
                </Button>
            }
        })
        .collect_view();
    let sent = move || {
        let tones = tones.get();
        (!tones.is_empty()).then(|| {
            view! {
                <p class="font-mono text-sm text-muted-foreground" data-name="CtiTones">
                    {fill(texts::DTMF_SENT, &[&tones])}
                </p>
            }
        })
    };
    let alert_tenant = cti.tenant.get_value();
    view! {
        <SectionCard title=texts::CARD_DIAL class="w-full">
            <form class="flex w-full min-w-0 flex-col gap-3" on:submit=submit data-name="CtiDialPad">
                <InputGroup class="h-12">
                    <Input
                        class="h-12 flex-1 rounded-none border-0 bg-transparent font-mono text-lg shadow-none focus-visible:ring-0 dark:bg-transparent"
                        attr:data-slot="input-group-control"
                        id="cti-dial"
                        placeholder=texts::DIAL_PLACEHOLDER
                        autocomplete="off"
                        bind_value=number
                        attr:inputmode="tel"
                        attr:maxlength=NUMBER_MAX
                        attr:aria-label=texts::DIAL_PLACEHOLDER
                    />
                    <InputGroupAddon align=InputGroupAddonAlign::InlineEnd>
                        <Button
                            variant=ButtonVariant::Ghost
                            size=ButtonSize::Icon
                            attr:r#type="button"
                            attr:aria-label=texts::DIAL_DELETE
                            attr:title=texts::DIAL_DELETE
                            attr:data-name="CtiDialDelete"
                            attr:disabled=move || !cti.hydrated.get() || number.with(String::is_empty)
                            on:click=delete
                        >
                            <Delete />
                        </Button>
                    </InputGroupAddon>
                </InputGroup>
                {sent}
                <div class="grid grid-cols-3 gap-2" data-name="CtiDialKeys">{keys}</div>
                <Button
                    size=ButtonSize::Lg
                    class="w-full"
                    attr:r#type="submit"
                    attr:disabled=move || !cti.hydrated.get() || dialing.get()
                >
                    {move || if dialing.get() { view! { <Spinner /> }.into_any() } else { view! { <Phone /> }.into_any() }}
                    {texts::DIAL_BUTTON}
                </Button>
                {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            </form>
        </SectionCard>
    }
}

// ---------------------------------------------------- «Chiamate in corso» ----

/// Comando su una chiamata (§12.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Hangup,
    Hold,
    Resume,
    Complete,
    Cancel,
}

/// «Chiamate in corso» (§8.5) con il dialogo «Trasferisci la chiamata»
/// (§12.2). La composizione (§8.6) è nel [`DialPad`].
#[component]
fn CallsCard(cti: Cti) -> impl IntoView {
    let error = RwSignal::new(None::<ManageError>);
    let command = Action::new(move |(command, id): &(Command, String)| {
        let (tenant, id, command) = (cti.tenant.get_value(), id.clone(), *command);
        async move {
            match command {
                Command::Hangup => ui_cti_hangup(tenant, id).await,
                Command::Hold => ui_cti_hold(tenant, id).await,
                Command::Resume => ui_cti_resume(tenant, id).await,
                Command::Complete => ui_cti_transfer_complete(tenant, id).await,
                Command::Cancel => ui_cti_transfer_cancel(tenant, id).await,
            }
        }
    });
    let transfer = Action::new(move |(id, to, mode): &(String, String, String)| {
        ui_cti_transfer(cti.tenant.get_value(), id.clone(), to.clone(), mode.clone())
    });
    let done = move |result: Option<Result<(), ManageError>>| match result {
        Some(Ok(())) => {
            error.set(None);
            cti.refresh.run(());
        }
        Some(Err(failure)) => {
            if !cti.session_error(&failure) {
                error.set(Some(failure));
            }
            cti.refresh.run(());
        }
        None => {}
    };
    Effect::new(move |_| done(command.value().get()));
    Effect::new(move |_| done(transfer.value().get()));
    // L'errore di `ui_cti_dial` lo mostra il tastierino.
    let transfer_call = RwSignal::new(String::new());
    let busy = Signal::derive(move || command.pending().get() || transfer.pending().get());
    let rows = move || {
        let mut calls = cti.overview.get().calls;
        if calls.is_empty() {
            return view! {
                <Empty class="gap-3 p-6" attr:data-name="CtiNoCalls">
                    <EmptyHeader>
                        <EmptyTitle class="text-base">{texts::NO_CALLS_TITLE}</EmptyTitle>
                        <EmptyDescription class="max-w-prose">{texts::NO_CALLS_DESCRIPTION}</EmptyDescription>
                    </EmptyHeader>
                </Empty>
            }
            .into_any();
        }
        calls.sort_by(|a, b| a.started_at.cmp(&b.started_at));
        let rows = calls
            .into_iter()
            .map(|call| view! { <CallRow call=call cti=cti command=command transfer_call=transfer_call busy=busy /> })
            .collect_view();
        view! {
            <Table attr:data-name="CtiCalls">
                <TableHeader>
                    <TableRow>
                        <TableHead>{texts::COL_WITH}</TableHead>
                        <TableHead>{texts::COL_DIRECTION}</TableHead>
                        <TableHead>{texts::COL_STATE}</TableHead>
                        <TableHead>{texts::COL_DURATION}</TableHead>
                        <TableHead>{texts::COL_ACTIONS}</TableHead>
                    </TableRow>
                </TableHeader>
                <TableBody>{rows}</TableBody>
            </Table>
        }
        .into_any()
    };
    let alert_tenant = cti.tenant.get_value();
    view! {
        <SectionCard title=texts::CARD_CALLS class="w-full">
            <div class="flex w-full min-w-0 flex-col gap-4" data-name="CallsCard">
                {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
                {rows}
                <TransferDialog cti=cti call=transfer_call transfer=transfer />
            </div>
        </SectionCard>
    }
}

/// Una riga di «Chiamate in corso».
#[component]
fn CallRow(
    call: CtiCallView,
    cti: Cti,
    command: Action<(Command, String), Result<(), ManageError>>,
    transfer_call: RwSignal<String>,
    busy: Signal<bool>,
) -> impl IntoView {
    let other = texts::other_label(
        &call.other.kind,
        call.other.number.as_deref(),
        call.other.name.as_deref(),
    );
    let consultation = call.consultation.as_ref().map(|consultation| {
        let mut text = fill(texts::CONSULTATION_WITH, &[&consultation.to]);
        if consultation.answered {
            text.push_str(" · ");
            text.push_str(texts::CONSULTATION_ANSWERED);
        }
        view! { <p class="text-xs text-muted-foreground">{text}</p> }
    });
    let direction = if call.direction == "in" {
        texts::DIRECTION_IN
    } else {
        texts::DIRECTION_OUT
    };
    let state = texts::call_state_label(&call.state);
    let not_controllable = (!call.controllable).then(|| {
        view! {
            <Tooltip attr:data-name="CtiNotControllable">
                <Badge variant=BadgeVariant::Outline>{texts::NOT_CONTROLLABLE_BADGE}</Badge>
                <TooltipContent>{texts::ERR_NOT_CONTROLLABLE}</TooltipContent>
            </Tooltip>
        }
    });
    // «Rispondi» (spec 12 §16.4): la riga squilla in arrivo e il browser
    // squilla con lo stesso numero dell'altra parte.
    let web_phone = use_web_phone();
    let ringing_from = (call.direction == "in" && call.state == "ringing")
        .then(|| call.other.number.clone())
        .flatten();
    let answer = move || {
        let web_phone = web_phone?;
        let from = ringing_from.as_deref()?;
        let matches = web_phone
            .state
            .with(|state| matches!(state, PhoneState::Incoming { number, .. } if number == from));
        matches.then(|| {
            view! {
                <Button
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    attr:disabled=move || !cti.hydrated.get()
                    on:click=move |_| web_phone.answer()
                >
                    {phone_texts::ANSWER}
                </Button>
            }
        })
    };
    let answered_at = call.answered_at.clone();
    let duration = move || {
        let now = cti.now.get();
        let seconds = answered_at
            .as_deref()
            .zip(now.as_deref())
            .and_then(|(from, to)| texts::seconds_between(from, to));
        texts::format_duration(seconds)
    };
    let actions = call.controllable.then(|| {
        let id = call.id.clone();
        let button = move |label: &'static str, which: Command, variant: ButtonVariant| {
            let id = id.clone();
            view! {
                <Button
                    variant=variant
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    attr:disabled=move || !cti.hydrated.get() || busy.get()
                    on:click=move |_| {
                        command.dispatch((which, id.clone()));
                    }
                >
                    {label}
                </Button>
            }
        };
        let consulting = call.state == "consulting" && call.consultation.is_some();
        let talking = call.state == "talking";
        let held = call.state == "held";
        let open_id = call.id.clone();
        let transfer = (talking || held).then(|| {
            view! {
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    attr:r#type="button"
                    attr:disabled=move || !cti.hydrated.get() || busy.get()
                    on:click=move |_| {
                        transfer_call.set(open_id.clone());
                        open_dialog(TRANSFER_DIALOG);
                    }
                >
                    {texts::ACTION_TRANSFER}
                </Button>
            }
        });
        view! {
            <div class="flex flex-wrap items-center gap-1.5">
                {talking.then(|| button(texts::ACTION_HOLD, Command::Hold, ButtonVariant::Outline))}
                {(held && call.held_by_me).then(|| button(texts::ACTION_RESUME, Command::Resume, ButtonVariant::Outline))}
                {transfer}
                {consulting.then(|| button(texts::ACTION_TRANSFER_COMPLETE, Command::Complete, ButtonVariant::Outline))}
                {consulting.then(|| button(texts::ACTION_TRANSFER_CANCEL, Command::Cancel, ButtonVariant::Ghost))}
                {button(texts::ACTION_HANGUP, Command::Hangup, ButtonVariant::Destructive)}
            </div>
        }
    });
    view! {
        <TableRow attr:data-call=call.id.clone()>
            <TableCell class="p-2">
                <p class="font-medium">{other}</p>
                {consultation}
            </TableCell>
            <TableCell class="p-2">{direction}</TableCell>
            <TableCell class="p-2">
                <div class="flex flex-wrap items-center gap-1.5">
                    <Badge variant=BadgeVariant::Secondary>{state}</Badge>
                    {not_controllable}
                </div>
            </TableCell>
            <TableCell class="p-2 font-mono tabular-nums">{duration}</TableCell>
            <TableCell class="p-2">
                <div class="flex flex-wrap items-center gap-1.5">
                    {answer}
                    {actions}
                </div>
            </TableCell>
        </TableRow>
    }
}

/// «Trasferisci la chiamata» (§12.2): uno per pagina, aperto dalla riga con
/// l'id della chiamata in `call`.
#[component]
fn TransferDialog(
    cti: Cti,
    call: RwSignal<String>,
    transfer: Action<(String, String, String), Result<(), ManageError>>,
) -> impl IntoView {
    let to = RwSignal::new(String::new());
    let mode = RwSignal::new("blind".to_string());
    // Ogni apertura riparte vuota con «Subito».
    Effect::new(move |_| {
        call.track();
        to.set(String::new());
        mode.set("blind".to_string());
    });
    let send = move |_| {
        let target = to.get_untracked().trim().to_string();
        let id = call.get_untracked();
        if id.is_empty() || target.is_empty() || !cti.hydrated.get_untracked() {
            return;
        }
        transfer.dispatch((id, target, mode.get_untracked()));
    };
    view! {
        <div class="-mt-4 h-0" data-name="CtiTransferDialog">
            <Dialog>
                <RowDialogKey key=TRANSFER_DIALOG />
                <DialogContent class="max-w-md">
                    <DialogBody>
                        <DialogHeader>
                            <DialogTitle>{texts::TRANSFER_TITLE}</DialogTitle>
                            <DialogDescription>{texts::TRANSFER_DESCRIPTION}</DialogDescription>
                        </DialogHeader>
                        <Field class="gap-2">
                            <FieldLabel html_for="cti-transfer-to">{texts::TRANSFER_TO}</FieldLabel>
                            <Input
                                id="cti-transfer-to"
                                autocomplete="off"
                                bind_value=to
                                attr:inputmode="tel"
                                attr:maxlength=NUMBER_MAX
                            />
                        </Field>
                        <RadioGroup value=mode class="gap-2">
                            <Field variant=FieldVariant::Horizontal class="gap-2">
                                <RadioGroupItem value="blind" id="cti-transfer-blind" />
                                <FieldLabel html_for="cti-transfer-blind">{texts::TRANSFER_BLIND}</FieldLabel>
                            </Field>
                            <Field variant=FieldVariant::Horizontal class="gap-2">
                                <RadioGroupItem value="attended" id="cti-transfer-attended" />
                                <FieldLabel html_for="cti-transfer-attended">{texts::TRANSFER_ATTENDED}</FieldLabel>
                            </Field>
                        </RadioGroup>
                        <DialogFooter>
                            <DialogClose>{texts::CANCEL}</DialogClose>
                            <Button
                                attr:r#type="button"
                                attr:data-dialog-close=use_dialog_trigger_id()
                                attr:disabled=move || {
                                    !cti.hydrated.get() || transfer.pending().get() || to.with(|to| to.trim().is_empty())
                                }
                                on:click=send
                            >
                                {texts::ACTION_TRANSFER}
                            </Button>
                        </DialogFooter>
                    </DialogBody>
                </DialogContent>
            </Dialog>
        </div>
    }
}

// ------------------------------------------------------------- schede ----

/// Le tre schede (§8.2): ognuna legge i suoi dati alla prima apertura.
#[component]
fn CtiTabs(cti: Cti) -> impl IntoView {
    let history_open = RwSignal::new(false);
    let voicemail_open = RwSignal::new(false);
    let new_messages = move || {
        let count = cti.overview.get().voicemail_new;
        (count > 0).then(|| {
            view! {
                <Badge variant=BadgeVariant::Default class="ml-1" attr:data-name="CtiVoicemailNew">
                    {count.to_string()}
                </Badge>
            }
        })
    };
    view! {
        <Tabs default_value="contatti" class="w-full gap-3">
            <TabsList variant=TabsVariant::Line class="w-full flex-wrap justify-start">
                <TabsTrigger value="contatti">{texts::TAB_CONTACTS}</TabsTrigger>
                <TabsTrigger value="storico" on:click=move |_| history_open.set(true)>
                    {texts::TAB_HISTORY}
                </TabsTrigger>
                <TabsTrigger value="segreteria" on:click=move |_| voicemail_open.set(true)>
                    {texts::TAB_VOICEMAIL}
                    {new_messages}
                </TabsTrigger>
            </TabsList>
            <TabsContent value="contatti" class="w-full">
                <ContactsTab cti=cti />
            </TabsContent>
            <TabsContent value="storico" class="w-full">
                <HistoryTab cti=cti open=history_open />
            </TabsContent>
            <TabsContent value="segreteria" class="w-full">
                <VoicemailTab cti=cti open=voicemail_open />
            </TabsContent>
        </Tabs>
    }
}

/// Testo digitato `typed` applicato a `applied` dopo [`SEARCH_DELAY`]
/// dall'ultimo tasto (solo nel browser).
fn debounce(typed: RwSignal<String>, applied: RwSignal<String>) {
    let timer = StoredValue::new(None::<TimeoutHandle>);
    Effect::new(move |previous: Option<()>| {
        let value = typed.get();
        if previous.is_none() {
            return;
        }
        if let Some(handle) = timer.get_value() {
            handle.clear();
        }
        let handle = set_timeout_with_handle(
            move || {
                if applied.get_untracked() != value {
                    applied.set(value.clone());
                }
            },
            SEARCH_DELAY,
        );
        timer.set_value(handle.ok());
    });
}

/// Un numero componibile: `Button` `ghost` piccolo con l'icona del
/// telefono; un clic = click-to-call.
#[component]
fn DialButton(cti: Cti, #[prop(into)] label: String, number: String) -> impl IntoView {
    view! {
        <Button
            variant=ButtonVariant::Ghost
            size=ButtonSize::Sm
            class="h-7 px-2 font-mono"
            attr:r#type="button"
            attr:disabled=move || !cti.hydrated.get() || cti.dial.pending().get()
            on:click=move |_| {
                cti.place_call.run(number.clone());
            }
        >
            <Phone />
            {label}
        </Button>
    }
}

/// Stato vuoto di una scheda: titolo, spiegazione e azione facoltative.
fn empty(title: String, description: Option<&'static str>, action: Option<AnyView>) -> AnyView {
    view! {
        <Empty class="gap-3 p-6">
            <EmptyHeader>
                <EmptyTitle class="text-base">{title}</EmptyTitle>
                {description.map(|text| view! { <EmptyDescription class="max-w-prose">{text}</EmptyDescription> })}
            </EmptyHeader>
            {action.map(|action| view! { <EmptyContent>{action}</EmptyContent> })}
        </Empty>
    }
    .into_any()
}

/// «Contatti» (§8.7): rubrica aziendale e contatti personali in due schede
/// interne, con la ricerca comune.
#[component]
fn ContactsTab(cti: Cti) -> impl IntoView {
    let typed = RwSignal::new(String::new());
    let search = RwSignal::new(String::new());
    debounce(typed, search);
    let personal_open = RwSignal::new(false);
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="ContactsTab">
            <Input
                class="max-w-md"
                placeholder=texts::SEARCH_CONTACTS
                autocomplete="off"
                bind_value=typed
                attr:aria-label=texts::SEARCH_CONTACTS
                attr:maxlength=SEARCH_MAX
            />
            <Tabs default_value="shared" class="w-full gap-2">
                <TabsList>
                    <TabsTrigger value="shared">{texts::CONTACTS_SHARED}</TabsTrigger>
                    <TabsTrigger value="personal" on:click=move |_| personal_open.set(true)>
                        {texts::CONTACTS_PERSONAL}
                    </TabsTrigger>
                </TabsList>
                <TabsContent value="shared" class="w-full">
                    <ContactList cti=cti source="shared" search=search open=Signal::derive(move || cti.hydrated.get()) />
                </TabsContent>
                <TabsContent value="personal" class="w-full">
                    <ContactList cti=cti source="personal" search=search open=personal_open.into() />
                </TabsContent>
            </Tabs>
        </div>
    }
}

/// Un elenco di contatti (`source` `shared` o `personal`), letto alla prima
/// apertura e a ogni ricerca, 50 per volta.
#[component]
fn ContactList(
    cti: Cti,
    source: &'static str,
    search: RwSignal<String>,
    open: Signal<bool>,
) -> impl IntoView {
    let items = RwSignal::new(Vec::<CtiContactRow>::new());
    let next = RwSignal::new(None::<String>);
    let available = RwSignal::new(true);
    let loaded = RwSignal::new(false);
    let error = RwSignal::new(None::<ManageError>);
    let load = Action::new(move |(query, after): &(String, String)| {
        let (tenant, query, after) = (cti.tenant.get_value(), query.clone(), after.clone());
        async move {
            let append = !after.is_empty();
            let result: Result<CtiContactsView, ManageError> =
                ui_cti_contacts(tenant, source.to_string(), query, after).await;
            (append, result)
        }
    });
    Effect::new(move |_| {
        if open.get() {
            load.dispatch((search.get(), String::new()));
        }
    });
    Effect::new(move |_| {
        let Some((append, result)) = load.value().get() else {
            return;
        };
        match result {
            Ok(view) => {
                available.set(view.available);
                next.set(view.next_after);
                if append {
                    items.update(|items| items.extend(view.items));
                } else {
                    items.set(view.items);
                }
                error.set(None);
                loaded.set(true);
            }
            Err(failure) => {
                if !cti.session_error(&failure) {
                    error.set(Some(failure));
                }
            }
        }
    });
    let more = move |_| {
        if let Some(after) = next.get_untracked() {
            load.dispatch((search.get_untracked(), after));
        }
    };
    let alert_tenant = cti.tenant.get_value();
    let tenant = cti.tenant.get_value();
    let body = move || {
        if !loaded.get() {
            return None;
        }
        let rows = items.get();
        if !available.get() {
            return Some(empty(texts::SHARED_NOT_PUBLISHED.to_string(), None, None));
        }
        if rows.is_empty() {
            let query = search.get();
            return Some(if !query.is_empty() {
                empty(fill(texts::NO_CONTACTS_MATCH, &[&query]), None, None)
            } else if source == "personal" {
                let link = view! {
                    <a class=link_button_class(ButtonVariant::Outline) href=format!("/{tenant}/admin/me/contacts") rel="external">
                        {texts::GO_TO_PERSONAL}
                    </a>
                }
                .into_any();
                empty(texts::NO_PERSONAL_CONTACTS.to_string(), None, Some(link))
            } else {
                empty(texts::NO_SHARED_CONTACTS.to_string(), None, None)
            });
        }
        let rows = rows
            .into_iter()
            .map(|row| {
                let numbers = row
                    .numbers
                    .into_iter()
                    .map(|number| match number.dialable {
                        Some(dialable) => view! {
                            <span title=number.label>
                                <DialButton cti=cti label=number.number number=dialable />
                            </span>
                        }
                        .into_any(),
                        None => view! {
                            <span class="px-2 font-mono text-sm" title=number.label>{number.number}</span>
                        }
                        .into_any(),
                    })
                    .collect_view();
                view! {
                    <TableRow>
                        <TableCell class="p-2 font-medium">{row.name}</TableCell>
                        <TableCell class="p-2">{row.company}</TableCell>
                        <TableCell class="p-2">
                            <div class="flex flex-wrap items-center gap-1">{numbers}</div>
                        </TableCell>
                    </TableRow>
                }
            })
            .collect_view();
        Some(
            view! {
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{texts::COL_NAME}</TableHead>
                            <TableHead>{texts::COL_COMPANY}</TableHead>
                            <TableHead>{texts::COL_NUMBERS}</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{rows}</TableBody>
                </Table>
            }
            .into_any(),
        )
    };
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="ContactList" data-source=source>
            {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            {body}
            {move || load.pending().get().then(|| view! { <Spinner /> })}
            {move || {
                next.get().map(|_| {
                    view! {
                        <div>
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button"
                                attr:disabled=move || load.pending().get()
                                on:click=more>
                                {texts::LOAD_MORE}
                            </Button>
                        </div>
                    }
                })
            }}
        </div>
    }
}

/// Un `Select` di rust-ui guidato dal segnale `value`: il testo del bottone
/// e la spunta seguono il segnale, la scelta lo cambia.
#[component]
fn ChoiceSelect(
    id: &'static str,
    label: &'static str,
    options: Vec<(&'static str, String)>,
    value: RwSignal<String>,
) -> impl IntoView {
    let shown = {
        let options = options.clone();
        move || {
            let current = value.get();
            options
                .iter()
                .find(|(option, _)| *option == current)
                .map_or(current.clone(), |(_, text)| text.clone())
        }
    };
    // Le opzioni leggono il contesto del `Select`: si creano dentro di lui.
    let items = move || {
        options
            .clone()
            .into_iter()
            .map(|(option, text)| {
                view! {
                    <SelectOption
                        aria_selected=Signal::derive(move || value.get() == option)
                        on:click=move |_| value.set(option.to_string())
                    >
                        {text}
                    </SelectOption>
                }
            })
            .collect_view()
    };
    view! {
        <Field class="w-auto gap-1.5">
            <FieldLabel html_for=id class="text-xs text-muted-foreground">{label}</FieldLabel>
            <Select class="w-48">
                <SelectTrigger id=id>
                    <span class="truncate">{shown}</span>
                </SelectTrigger>
                <SelectContent class="w-48">
                    <SelectGroup aria_label=label>{items()}</SelectGroup>
                </SelectContent>
            </Select>
        </Field>
    }
}

/// «Storico» (§13.4): filtri, chiamate del proprio interno, «Richiama» e
/// «Carica altri»; al cambio di un filtro l'elenco riparte.
#[component]
fn HistoryTab(cti: Cti, open: RwSignal<bool>) -> impl IntoView {
    let period = RwSignal::new("7d".to_string());
    let direction = RwSignal::new(String::new());
    let outcome = RwSignal::new(String::new());
    let typed = RwSignal::new(String::new());
    let search = RwSignal::new(String::new());
    debounce(typed, search);
    let items = RwSignal::new(Vec::<CtiHistoryRowView>::new());
    let next = RwSignal::new(None::<String>);
    let loaded = RwSignal::new(false);
    let error = RwSignal::new(None::<ManageError>);
    let filters = move || (period.get(), direction.get(), outcome.get(), search.get());
    let load = Action::new(
        move |(filters, after): &((String, String, String, String), String)| {
            let tenant = cti.tenant.get_value();
            let (period, direction, outcome, search) = filters.clone();
            let after = after.clone();
            async move {
                let append = !after.is_empty();
                let result: Result<CtiHistoryView, ManageError> =
                    ui_cti_history(tenant, period, direction, outcome, search, after).await;
                (append, result)
            }
        },
    );
    Effect::new(move |_| {
        let filters = filters();
        if open.get() {
            load.dispatch((filters, String::new()));
        }
    });
    Effect::new(move |_| {
        let Some((append, result)) = load.value().get() else {
            return;
        };
        match result {
            Ok(view) => {
                next.set(view.next);
                if append {
                    items.update(|items| items.extend(view.items));
                } else {
                    items.set(view.items);
                }
                error.set(None);
                loaded.set(true);
            }
            Err(failure) => {
                if !cti.session_error(&failure) {
                    error.set(Some(failure));
                }
            }
        }
    });
    let more = move |_| {
        if let Some(after) = next.get_untracked() {
            load.dispatch((filters(), after));
        }
    };
    let mut outcomes = vec![("", texts::OUTCOME_FILTER_ALL.to_string())];
    outcomes.extend(
        OUTCOMES
            .iter()
            .map(|(value, label)| (*value, (*label).to_string())),
    );
    let owned = |table: &[(&'static str, &'static str)]| -> Vec<(&'static str, String)> {
        table
            .iter()
            .map(|(value, label)| (*value, (*label).to_string()))
            .collect()
    };
    let body = move || {
        if !loaded.get() {
            return None;
        }
        let rows = items.get();
        if rows.is_empty() {
            let filtered = !direction.get().is_empty()
                || !outcome.get().is_empty()
                || !search.get().is_empty();
            let text = if filtered {
                texts::NO_HISTORY_MATCH
            } else {
                texts::NO_HISTORY
            };
            return Some(empty(text.to_string(), None, None));
        }
        let rows = rows
            .into_iter()
            .map(|row| {
                let started = row.started_at.clone();
                let when = move || cti.when(&started);
                let verso = if row.direction_for_me == "in" {
                    texts::HISTORY_RECEIVED
                } else {
                    texts::HISTORY_MADE
                };
                let other = texts::other_label(
                    &row.other.kind,
                    row.other.number.as_deref(),
                    row.other.name.as_deref(),
                );
                let (variant, outcome) = match row.outcome.as_str() {
                    "answered" => (BadgeVariant::Secondary, outcome_label(&row.outcome)),
                    "no_answer" => (
                        BadgeVariant::Destructive,
                        texts::OUTCOME_NO_ANSWER.to_string(),
                    ),
                    _ => (BadgeVariant::Outline, outcome_label(&row.outcome)),
                };
                let call_back = row.dialable.map(|number| {
                    view! { <DialButton cti=cti label=texts::CALL_BACK number=number /> }
                });
                view! {
                    <TableRow>
                        <TableCell class="p-2 tabular-nums">{when}</TableCell>
                        <TableCell class="p-2">{verso}</TableCell>
                        <TableCell class="p-2">{other}</TableCell>
                        <TableCell class="p-2">
                            <Badge variant=variant>{outcome}</Badge>
                        </TableCell>
                        <TableCell class="p-2 font-mono tabular-nums">
                            {texts::format_duration(Some(i64::from(row.talk_s)))}
                        </TableCell>
                        <TableCell class="p-2">{call_back}</TableCell>
                    </TableRow>
                }
            })
            .collect_view();
        Some(
            view! {
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{texts::COL_WHEN}</TableHead>
                            <TableHead>{texts::COL_DIRECTION}</TableHead>
                            <TableHead>{texts::COL_WITH}</TableHead>
                            <TableHead>{texts::COL_OUTCOME}</TableHead>
                            <TableHead>{texts::COL_DURATION}</TableHead>
                            <TableHead>{texts::COL_ACTIONS}</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{rows}</TableBody>
                </Table>
            }
            .into_any(),
        )
    };
    let alert_tenant = cti.tenant.get_value();
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="HistoryTab">
            <div class="flex flex-wrap items-end gap-3">
                <ChoiceSelect id="cti-history-period" label=texts::FILTER_PERIOD options=owned(&PERIODS) value=period />
                <ChoiceSelect id="cti-history-direction" label=texts::FILTER_DIRECTION options=owned(&DIRECTIONS) value=direction />
                <ChoiceSelect id="cti-history-outcome" label=texts::COL_OUTCOME options=outcomes value=outcome />
                <Input
                    class="max-w-64"
                    placeholder=texts::SEARCH_HISTORY
                    autocomplete="off"
                    bind_value=typed
                    attr:aria-label=texts::SEARCH_HISTORY
                    attr:inputmode="tel"
                    attr:maxlength=SEARCH_MAX
                />
            </div>
            {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            {body}
            {move || load.pending().get().then(|| view! { <Spinner /> })}
            {move || {
                next.get().map(|_| {
                    view! {
                        <div>
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Sm attr:r#type="button"
                                attr:disabled=move || load.pending().get()
                                on:click=more>
                                {texts::LOAD_MORE}
                            </Button>
                        </div>
                    }
                })
            }}
        </div>
    }
}

/// Azione su un messaggio della segreteria.
#[derive(Debug, Clone, PartialEq, Eq)]
enum MessageAction {
    /// «Segna come ascoltato» (`true`) o «Segna come nuovo».
    Mark(String, bool),
    /// Ascolto avviato di un messaggio nuovo: segnato come ascoltato senza
    /// rifare l'elenco (il lettore della riga continua a suonare).
    Listened(String),
    Delete(String),
}

/// Che cosa ha fatto un'azione su un messaggio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Done {
    Marked,
    Listened,
    Deleted,
}

/// «Segreteria» (§14.3): messaggi del proprio interno, prima i nuovi;
/// l'elenco si rilegge all'apertura, dopo ogni azione e quando una
/// chiamata si chiude. Le righe sono legate all'id del messaggio: una
/// rilettura non ricrea il `ListenButton` di un messaggio in ascolto.
#[component]
fn VoicemailTab(cti: Cti, open: RwSignal<bool>) -> impl IntoView {
    let data = RwSignal::new(None::<CtiVoicemailView>);
    let error = RwSignal::new(None::<ManageError>);
    let deleting = RwSignal::new(String::new());
    let load = Action::new(move |_: &()| ui_cti_voicemail(cti.tenant.get_value()));
    let act = Action::new(move |action: &MessageAction| {
        let (tenant, action) = (cti.tenant.get_value(), action.clone());
        async move {
            let kind = match &action {
                MessageAction::Mark(..) => Done::Marked,
                MessageAction::Listened(_) => Done::Listened,
                MessageAction::Delete(_) => Done::Deleted,
            };
            let result = match action {
                MessageAction::Mark(id, read) => ui_cti_voicemail_mark(tenant, id, read).await,
                MessageAction::Listened(id) => ui_cti_voicemail_mark(tenant, id, true).await,
                MessageAction::Delete(id) => ui_cti_voicemail_delete(tenant, id).await,
            };
            (kind, result)
        }
    });
    Effect::new(move |_| {
        cti.voicemail_reload.track();
        if open.get() {
            load.dispatch(());
        }
    });
    Effect::new(move |_| match load.value().get() {
        Some(Ok(view)) => {
            data.set(Some(view));
        }
        Some(Err(failure)) if !cti.session_error(&failure) => {
            error.set(Some(failure));
        }
        _ => {}
    });
    Effect::new(move |_| {
        let Some((kind, result)) = act.value().get() else {
            return;
        };
        let failed = result.is_err();
        match result {
            Ok(()) => {
                error.set(None);
                if kind == Done::Deleted {
                    cti.notify(texts::MESSAGE_DELETED);
                }
            }
            Err(failure) => {
                if !cti.session_error(&failure) {
                    error.set(Some(failure));
                }
            }
        }
        // Anche dopo un errore («Il messaggio è cambiato nel frattempo»);
        // dopo l'ascolto solo se non è andato.
        if kind != Done::Listened || failed {
            load.dispatch(());
        }
        cti.refresh.run(());
    });
    let tenant = cti.tenant.get_value();
    let table = NodeRef::<leptos::html::Div>::new();
    // I menu delle righe nascono nel client: i loro script si avviano qui.
    Effect::new(move |_| {
        data.track();
        if let Some(root) = table.get() {
            let root: web_sys::Element = root.into();
            request_animation_frame(move || arm_scripts(&root));
        }
    });
    // Solo il passaggio fra «spenta», «vuota» e «con messaggi» rifà il
    // contenuto; le righe seguono l'elenco per id (`For`).
    let shape = Memo::new(move |_| {
        data.with(|view| {
            view.as_ref()
                .map(|view| (view.enabled, view.messages.is_empty()))
        })
    });
    let messages = move || {
        data.with(|view| {
            view.as_ref()
                .map(|view| view.messages.clone())
                .unwrap_or_default()
        })
    };
    // «Nuovo» di ogni messaggio per id, calcolato una volta per lettura e
    // condiviso dalle righe. Ogni lettura avvisa le righe, anche se uguale
    // alla precedente: riallinea quelle cambiate solo nel client.
    let news: Memo<HashMap<String, bool>> = Memo::new_with_compare(
        move |_| {
            data.with(|view| {
                view.as_ref()
                    .map(|view| {
                        view.messages
                            .iter()
                            .map(|message| (message.id.clone(), message.new))
                            .collect()
                    })
                    .unwrap_or_default()
            })
        },
        |_, _| true,
    );
    let body = move || {
        let (enabled, is_empty) = shape.get()?;
        if !enabled {
            return Some(empty(
                texts::VOICEMAIL_OFF_TITLE.to_string(),
                Some(texts::VOICEMAIL_OFF_DESCRIPTION),
                None,
            ));
        }
        if is_empty {
            return Some(empty(texts::NO_MESSAGES.to_string(), None, None));
        }
        let tenant = tenant.clone();
        let rows = view! {
            <For
                each=messages
                key=|message| message.id.clone()
                children=move |message| {
                    view! { <MessageRow message=message cti=cti act=act deleting=deleting news=news tenant=tenant.clone() /> }
                }
            />
        };
        Some(
            view! {
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{texts::COL_STATE}</TableHead>
                            <TableHead>{texts::COL_FROM}</TableHead>
                            <TableHead>{texts::COL_RECEIVED}</TableHead>
                            <TableHead>{texts::COL_DURATION}</TableHead>
                            <TableHead>{texts::COL_ACTIONS}</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>{rows}</TableBody>
                </Table>
            }
            .into_any(),
        )
    };
    let confirm = move |_| {
        let id = deleting.get_untracked();
        if !id.is_empty() && cti.hydrated.get_untracked() {
            act.dispatch(MessageAction::Delete(id));
        }
    };
    let alert_tenant = cti.tenant.get_value();
    view! {
        <div class="flex w-full min-w-0 flex-col gap-3" data-name="VoicemailTab">
            {move || error.get().map(|error| view! { <ErrorAlert error=error tenant=alert_tenant.clone() /> })}
            <div node_ref=table class="w-full min-w-0">{body}</div>
            {move || load.pending().get().then(|| view! { <Spinner /> })}
            <div class="-mt-3 h-0" data-name="CtiDeleteDialog">
                <AlertDialog>
                    <RowDialogKey key=DELETE_DIALOG />
                    <AlertDialogContent class="max-w-md">
                        <AlertDialogBody>
                            <AlertDialogHeader>
                                <AlertDialogTitle>{texts::DELETE_CONFIRM}</AlertDialogTitle>
                            </AlertDialogHeader>
                            <AlertDialogFooter>
                                <AlertDialogClose>{texts::CANCEL}</AlertDialogClose>
                                <Button
                                    variant=ButtonVariant::Destructive
                                    attr:r#type="button"
                                    attr:data-dialog-close=use_dialog_trigger_id()
                                    attr:disabled=move || !cti.hydrated.get() || act.pending().get()
                                    on:click=confirm
                                >
                                    {texts::DELETE}
                                </Button>
                            </AlertDialogFooter>
                        </AlertDialogBody>
                    </AlertDialogContent>
                </AlertDialog>
            </div>
        </div>
    }
}

/// Una riga della segreteria: stato, chiamante, quando, durata, «Ascolta»
/// e il menu delle azioni.
#[component]
fn MessageRow(
    message: CtiMessageView,
    cti: Cti,
    act: Action<MessageAction, (Done, Result<(), ManageError>)>,
    deleting: RwSignal<String>,
    news: Memo<HashMap<String, bool>>,
    tenant: String,
) -> impl IntoView {
    let from = match &message.caller {
        Some(caller) => texts::other_label(
            &caller.kind,
            caller.number.as_deref(),
            caller.name.as_deref(),
        ),
        None => texts::HIDDEN_NUMBER.to_string(),
    };
    let received = message.received_at.clone();
    let when = move || cti.when(&received);
    let url = format!("/{tenant}/cti/voicemail/{}/audio", message.id);
    // «Nuovo» della riga: l'ascolto lo spegne senza rifare l'elenco; una
    // rilettura lo riallinea (la riga resta, legata all'id).
    let is_new = RwSignal::new(message.new);
    {
        let id = message.id.clone();
        Effect::new(move |_| {
            let current = news.with(|news| news.get(&id).copied());
            if let Some(current) = current {
                is_new.set(current);
            }
        });
    }
    // All'avvio dell'ascolto di un messaggio nuovo: segnato come ascoltato.
    let on_start = {
        let id = message.id.clone();
        Callback::new(move |_: ()| {
            if is_new.get_untracked() {
                is_new.set(false);
                act.dispatch(MessageAction::Listened(id.clone()));
            }
        })
    };
    let listen = view! { <ListenButton url=url on_start=on_start /> };
    let mark_label = move || {
        if is_new.get() {
            texts::MARK_READ
        } else {
            texts::MARK_NEW
        }
    };
    let mark_id = message.id.clone();
    let delete_id = message.id.clone();
    let call_back = message.dialable.clone();
    let status = move || {
        is_new
            .get()
            .then(|| view! { <Badge variant=BadgeVariant::Default>{texts::NEW_BADGE}</Badge> })
    };
    view! {
        <TableRow attr:data-message=message.id>
            <TableCell class="p-2">{status}</TableCell>
            <TableCell class="p-2">{from}</TableCell>
            <TableCell class="p-2 tabular-nums">{when}</TableCell>
            <TableCell class="p-2 font-mono tabular-nums">
                {texts::format_duration(Some(i64::from(message.duration_s)))}
            </TableCell>
            <TableCell class="p-2">
                <div class="flex flex-wrap items-center gap-1.5">
                    {listen}
                    <DropdownMenu align=DropdownMenuAlign::End>
                        <DropdownMenuTrigger class="h-8 px-2">
                            <EllipsisVertical />
                            <span class="sr-only">{texts::COL_ACTIONS}</span>
                        </DropdownMenuTrigger>
                        <DropdownMenuContent class="w-56">
                            <DropdownMenuGroup>
                                <DropdownMenuItem>
                                    <DropdownMenuAction on:click=move |_| {
                                        act.dispatch(MessageAction::Mark(mark_id.clone(), is_new.get_untracked()));
                                    }>
                                        {mark_label}
                                    </DropdownMenuAction>
                                </DropdownMenuItem>
                                {call_back.map(|number| {
                                    view! {
                                        <DropdownMenuItem>
                                            <DropdownMenuAction on:click=move |_| {
                                                cti.place_call.run(number.clone());
                                            }>
                                                <Phone />
                                                {texts::CALL_BACK}
                                            </DropdownMenuAction>
                                        </DropdownMenuItem>
                                    }
                                })}
                                <DropdownMenuItem>
                                    <DropdownMenuAction
                                        variant=DropdownMenuActionVariant::Destructive
                                        on:click=move |_| {
                                            deleting.set(delete_id.clone());
                                            open_dialog(DELETE_DIALOG);
                                        }
                                    >
                                        {texts::DELETE}
                                    </DropdownMenuAction>
                                </DropdownMenuItem>
                            </DropdownMenuGroup>
                        </DropdownMenuContent>
                    </DropdownMenu>
                </div>
            </TableCell>
        </TableRow>
    }
}

#[cfg(test)]
mod tests {
    use super::push_key;

    /// Il display si ferma a 40 caratteri.
    #[test]
    fn push_key_stops_at_max() {
        assert_eq!(push_key("", '1').as_deref(), Some("1"));
        assert_eq!(push_key("06", '#').as_deref(), Some("06#"));
        let full = "1".repeat(40);
        assert_eq!(push_key(&full, '2'), None);
        assert_eq!(push_key(&"1".repeat(39), '2').map(|n| n.len()), Some(40));
    }
}
