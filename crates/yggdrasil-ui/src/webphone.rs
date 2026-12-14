//! Telefono nel browser (Fase 4, pezzo 12b): costanti e testi, funzioni
//! pure, stato del telefono e contesto Leptos [`WebPhone`].
//!
//! Le costanti di questo modulo sono l'elenco chiuso dei testi che il client
//! mostra (spec §16 e §20, più i Valori del piano): mai testo di JsSIP, del
//! browser, di serde o del server. `texts_match_spec` le confronta con la
//! spec carattere per carattere.
//!
//! Il contesto [`WebPhone`] vive nel guscio del tenant (`TenantShell`) per
//! chi ha `WebCti: Scrittura`. Nel browser, dopo l'idratazione, è l'unico
//! codice Rust che parla con lo strato `webphone.js` (`window.YggWebPhone`),
//! con `js_sys::Reflect`: carica gli script solo all'attivazione o con la
//! chiave «on» in `localStorage`, tiene il telefono in una sola scheda
//! (Web Locks) e lo mostra nelle altre in specchio (`BroadcastChannel`,
//! Ruling 2 del piano). Nel browser non arrivano mai la password del
//! dispositivo né il realm: il proxy firma il digest e JsSIP manda `-`.

/// Versione di JsSIP vendorizzata in `assets/webphone/` (file `VERSION`).
pub const JSSIP_VERSION: &str = "3.10.10";
/// Percorso del bundle di JsSIP, servito dal prefisso `/webphone/`.
pub const JSSIP_SCRIPT: &str = "/webphone/jssip-3.10.10.min.js";
/// Percorso dello strato nostro, accanto al bundle.
pub const WEBPHONE_SCRIPT: &str = "/webphone/webphone.js";
/// Durata in secondi della registrazione SIP del browser (`register_expires`).
pub const REGISTER_EXPIRES: u32 = 120;
/// Attesa in millisecondi fra due `REGISTER` dopo un rifiuto (401/403 mentre
/// il centralino ricarica la configurazione).
pub const REGISTER_RETRY_MS: u32 = 3000;
/// Numero di nuovi `REGISTER` prima di dichiarare `failed`: 10 ogni 3 s sono
/// 30 s, la finestra del ricaricamento di Asterisk (Ruling PF8 del 12b).
pub const REGISTER_RETRIES: u32 = 10;

// Spec §20: casi in cui il telefono non c'è.
/// Nessun interno collegato all'utente.
pub const UNAVAILABLE_NO_EXTENSION: &str = "Nessun interno collegato al tuo utente.";
/// L'interno non ha il telefono nel browser attivo.
pub const UNAVAILABLE_NOT_ENABLED: &str = "Il telefono nel browser non è attivo per il tuo interno: lo attiva l'amministratore nella pagina dell'interno.";
/// Postazione condivisa o numero con lettere.
pub const UNAVAILABLE_NOT_ELIGIBLE: &str = "Il tuo interno non può avere il telefono nel browser.";
/// Pannello non in HTTPS.
pub const UNAVAILABLE_NOT_SECURE: &str =
    "Il telefono nel browser funziona solo con il pannello in HTTPS.";
/// Rete non ammessa dall'interno.
pub const UNAVAILABLE_NETWORK: &str = "Il tuo interno non accetta telefoni da questa rete.";
/// Il browser non ha WebRTC o le API che servono.
pub const UNSUPPORTED_BROWSER: &str = "Questo browser non supporta il telefono nel browser: usa una versione recente di Firefox, Chrome, Edge o Safari.";

// Spec §20 e §15.7: microfono e suoneria.
/// Permesso del microfono negato.
pub const MIC_DENIED: &str = "Il browser non dà l'accesso al microfono: consentilo nelle impostazioni del sito e premi «Riprova».";
/// Nessun microfono.
pub const MIC_MISSING: &str = "Nessun microfono trovato: collegane uno e premi «Riprova».";
/// Suoneria bloccata dal browser fino al primo clic.
pub const RINGER_BLOCKED: &str = "Fai clic in un punto della pagina per sentire la suoneria.";

// Spec §20 e §15.6: collegamento.
/// Chiusura di rete: JsSIP ritenta.
pub const DISCONNECTED: &str = "Telefono nel browser scollegato: nuovo tentativo in corso.";
/// Chiusura 4403.
pub const FORBIDDEN: &str = "Non hai più accesso alla Web CTI.";
/// Chiusura 4409.
pub const REPLACED: &str = "Il telefono nel browser è passato a un'altra finestra.";
/// Chiusura 1008.
pub const BROKEN: &str = "Il telefono nel browser si è fermato per un errore: ricarica la pagina.";

// Spec §20: chiamate.
/// Una chiamata nel browser è già aperta.
pub const ALREADY_IN_CALL: &str = "Sei già in chiamata nel browser: riaggancia prima.";
/// Esito `busy`.
pub const ENDED_BUSY: &str = "Il numero è occupato.";
/// Esito `rejected`.
pub const ENDED_REJECTED: &str = "La chiamata è stata rifiutata.";
/// Esito `unavailable`.
pub const ENDED_UNAVAILABLE: &str = "Il numero non è raggiungibile.";
/// Esito `not_found`.
pub const ENDED_NOT_FOUND: &str = "Numero inesistente.";
/// Esito `failed`.
pub const ENDED_FAILED: &str = "La chiamata non è partita: riprova fra poco.";
/// ICE fallito dopo la risposta (evento `media`).
pub const AUDIO_FAILED: &str = "Il collegamento audio non è riuscito: la rete fra il browser e il centralino potrebbe essere bloccata.";

// Spec §16: etichette di `WebPhoneCard`, `PhoneBar` e righe.
/// Titolo della `Card`.
pub const CARD_TITLE: &str = "Telefono nel browser";
/// Descrizione con il telefono spento.
pub const CARD_DESCRIPTION: &str =
    "Rispondi e chiama dal browser, con le cuffie o il microfono del computer.";
/// Accensione.
pub const ACTIVATE: &str = "Attiva il telefono nel browser";
/// Collegamento in corso.
pub const CONNECTING: &str = "Collegamento al centralino…";
/// Stato pronto.
pub const READY: &str = "Pronto";
/// Spegnimento.
pub const STOP: &str = "Spegni";
/// Risposta a una chiamata in arrivo.
pub const ANSWER: &str = "Rispondi";
/// Rifiuto di una chiamata in arrivo.
pub const REJECT: &str = "Rifiuta";
/// Chiamata in uscita: `{}` è il numero.
pub const OUTGOING: &str = "Chiamata a {}…";
/// Riaggancio.
pub const HANGUP: &str = "Riaggancia";
/// Muto.
pub const MUTE: &str = "Muto";
/// Fine del muto.
pub const UNMUTE: &str = "Riattiva microfono";
/// Stato con il muto attivo.
pub const MIC_MUTED: &str = "Microfono spento";
/// Tastiera DTMF.
pub const KEYPAD: &str = "Tastiera";
/// Scelta del microfono.
pub const MICROPHONE: &str = "Microfono";
/// Azione dopo la chiusura 4409.
pub const USE_THIS_WINDOW: &str = "Usa questa finestra";
/// Azione dopo un errore del microfono.
pub const RETRY: &str = "Riprova";
/// Collegamento della barra del telefono.
pub const OPEN_PHONE: &str = "Apri Il mio telefono";
/// Riga «Browser» di «Il mio interno».
pub const BROWSER_ROW: &str = "Browser";

// Spec §16.5: notifiche.
/// Telefono acceso.
pub const TOAST_ON: &str = "Telefono nel browser attivo.";
/// Telefono spento.
pub const TOAST_OFF: &str = "Telefono nel browser spento.";
/// Chiamata partita dal browser.
pub const TOAST_CALL_STARTED: &str = "Chiamata avviata dal browser.";

/// Titolo della scheda mentre squilla: `{}` è il numero.
pub const INCOMING_TITLE: &str = "Chiamata in arrivo · {}";
/// Testo nuovo (Ruling 2 e 12 del piano): il telefono è in un'altra scheda.
pub const MIRROR: &str = "Il telefono nel browser è attivo in un'altra finestra.";

// ----------------------------------------------------- funzioni pure ----

use crate::cti::fill;
use crate::server::{WebPhoneConfigView, WebPhoneSetup, WebPhoneUnavailable};
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Chiave di `localStorage`, nome del lock Web Locks e del `BroadcastChannel`
/// (spec §15.2): `ygg-webphone:{tenant}:{user_id}`.
pub fn storage_key(tenant: &str, user_id: &str) -> String {
    format!("ygg-webphone:{tenant}:{user_id}")
}

/// Valore della chiave di `localStorage` (Ruling 13 del piano): telefono
/// acceso e microfono scelto, nient'altro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredPhone {
    pub on: bool,
    /// Id del dispositivo (`deviceId`) del microfono scelto.
    pub mic: Option<String>,
}

/// Il valore letto da `localStorage`; `None` se non ha la forma di
/// [`StoredPhone`] (anche con un campo in più).
pub fn parse_stored(raw: &str) -> Option<StoredPhone> {
    serde_json::from_str(raw).ok()
}

/// Il valore da scrivere in `localStorage`: `{"on":…,"mic":…}`.
pub fn stored_value(stored: &StoredPhone) -> String {
    serde_json::to_string(stored).unwrap_or_default()
}

/// URL del proxy SIP dalla pagina: `wss://` in HTTPS, `ws://` altrimenti
/// (il loopback, l'unico ammesso senza TLS).
pub fn ws_url(page_protocol: &str, host: &str, ws_path: &str) -> String {
    let scheme = if page_protocol == "https:" {
        "wss"
    } else {
        "ws"
    };
    format!("{scheme}://{host}{ws_path}")
}

/// URI SIP del dispositivo: `sip:{user}@{host}`.
pub fn sip_uri(user: &str, host: &str) -> String {
    format!("sip:{user}@{host}")
}

/// `Contact` del `REGISTER`: l'utente del dispositivo su un host `.invalid`
/// casuale (Ruling T5-a del 12a).
pub fn contact_uri(user: &str, token: &str) -> String {
    format!("sip:{user}@{token}.invalid;transport=ws")
}

/// Permesso del microfono dalla Permissions API; `Unknown` se la query
/// manca o fallisce (Firefox, Dubbio J5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicPermission {
    Granted,
    Denied,
    Prompt,
    Unknown,
}

/// Avvio automatico dopo una ricarica (spec §15.2 punto 5, Ruling 10 del
/// piano): chiave «on» e permesso `granted` o non leggibile.
pub fn autostart(stored: Option<&StoredPhone>, permission: MicPermission) -> bool {
    stored.is_some_and(|stored| stored.on)
        && matches!(permission, MicPermission::Granted | MicPermission::Unknown)
}

/// Cosa fare alla chiusura del WebSocket con `code` (spec §15.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Rete o server: JsSIP ritenta.
    Retry,
    /// 4401: al login del tenant.
    Login,
    /// 4403: permesso perso.
    Forbidden,
    /// 4409: il telefono è passato a un'altra finestra.
    Replaced,
    /// 4410: il dispositivo non c'è più (motivo da `ui_webrtc_config`).
    DeviceGone,
    /// 1008: messaggio rifiutato dal proxy.
    Broken,
}

pub fn close_action(code: u16) -> CloseAction {
    match code {
        4401 => CloseAction::Login,
        4403 => CloseAction::Forbidden,
        4409 => CloseAction::Replaced,
        4410 => CloseAction::DeviceGone,
        1008 => CloseAction::Broken,
        _ => CloseAction::Retry,
    }
}

/// Testo dell'esito di una chiamata in uscita (spec §15.4, §20); `None` per
/// `canceled` e `bye`. Una causa fuori elenco vale `failed`.
pub fn end_text(cause: &str) -> Option<&'static str> {
    match cause {
        "canceled" | "bye" => None,
        "busy" => Some(ENDED_BUSY),
        "rejected" => Some(ENDED_REJECTED),
        "unavailable" => Some(ENDED_UNAVAILABLE),
        "not_found" => Some(ENDED_NOT_FOUND),
        _ => Some(ENDED_FAILED),
    }
}

/// Testo del motivo per cui il telefono nel browser non c'è (§20).
pub fn unavailable_text(reason: WebPhoneUnavailable) -> &'static str {
    match reason {
        WebPhoneUnavailable::NoExtension => UNAVAILABLE_NO_EXTENSION,
        WebPhoneUnavailable::Desk | WebPhoneUnavailable::NotNumeric => UNAVAILABLE_NOT_ELIGIBLE,
        WebPhoneUnavailable::NotEnabled => UNAVAILABLE_NOT_ENABLED,
        WebPhoneUnavailable::NotSecure => UNAVAILABLE_NOT_SECURE,
        WebPhoneUnavailable::Network => UNAVAILABLE_NETWORK,
    }
}

/// Titolo della scheda mentre il browser squilla.
pub fn incoming_title(number: &str) -> String {
    fill(INCOMING_TITLE, &[number])
}

/// Un clic su un collegamento va aperto in una nuova scheda (Ruling 2 del
/// piano, PF5): il telefono squilla o è in una chiamata (anche in uscita),
/// `href` (l'attributo com'è) è della stessa origine e il collegamento non ha
/// già un `target` diverso da `_self`. Ancore (`#…`) e altri schemi no.
pub fn keep_page(state: &PhoneState, href: &str, target: Option<&str>, origin: &str) -> bool {
    let busy = matches!(
        state,
        PhoneState::Incoming { .. } | PhoneState::Outgoing { .. } | PhoneState::InCall { .. }
    );
    let own_target = target.is_none_or(|target| target.is_empty() || target == "_self");
    busy && own_target && same_origin(href, origin)
}

fn same_origin(href: &str, origin: &str) -> bool {
    if href.is_empty() || href.starts_with('#') || href.starts_with("//") {
        return false;
    }
    if href.starts_with('/') {
        return true;
    }
    match href.find(':') {
        // Uno schema prima di ogni `/`, `?` o `#`: assoluto.
        Some(colon) if !href[..colon].contains(['/', '?', '#']) => href
            .strip_prefix(origin)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#'])),
        // Relativo alla pagina.
        _ => true,
    }
}

// ---------------------------------------------------- stato ed eventi ----

/// Perché il telefono si è fermato.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhoneError {
    MicDenied,
    MicMissing,
    /// 4403.
    Forbidden,
    /// 4409: un'altra finestra ha il telefono.
    Replaced,
    /// 4410, con il motivo letto da `ui_webrtc_config`.
    DeviceGone(WebPhoneUnavailable),
    /// 1008.
    Broken,
    /// Registrazione rifiutata dopo tutti i tentativi.
    Failed,
}

/// Stato del telefono nel browser (anche nelle schede specchio, dove arriva
/// serializzato sul canale).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PhoneState {
    Unavailable(WebPhoneUnavailable),
    /// Browser senza le API che servono (§14.4).
    Unsupported,
    Off,
    Connecting,
    Ready,
    Incoming {
        number: String,
        name: String,
    },
    Outgoing {
        number: String,
    },
    InCall {
        number: String,
        name: String,
        /// `Date.now()` della risposta.
        answered_at_ms: f64,
        muted: bool,
    },
    Error(PhoneError),
}

impl PhoneState {
    /// Una chiamata del browser è aperta (squilla, in uscita o risposta).
    pub fn busy(&self) -> bool {
        matches!(
            self,
            Self::Incoming { .. } | Self::Outgoing { .. } | Self::InCall { .. }
        )
    }
}

/// Stato del collegamento negli eventi `state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    Connecting,
    Registered,
    Unregistered,
    Failed,
}

/// Esito della richiesta del microfono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MicState {
    Granted,
    Denied,
    Missing,
}

/// Suoneria muta finché la pagina non riceve un clic (autoplay).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RingerState {
    Blocked,
    Ready,
}

/// Collegamento audio (ICE) dopo la risposta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaState {
    Failed,
}

/// Eventi di `webphone.js` (`onEvent`, spec §14.3 e Ruling 3 del piano).
/// Un evento fuori contratto non si legge e si ignora.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PhoneEvent {
    /// `code`: la chiusura del WebSocket che l'ha causato.
    State {
        state: LinkState,
        #[serde(default)]
        code: Option<u16>,
    },
    /// Un `INVITE` da rispondere: numero e nome dal `From`.
    Incoming {
        number: String,
        #[serde(default)]
        name: String,
    },
    /// La chiamata in uscita squilla.
    Ringing,
    /// Risposta; `at` è `Date.now()` dello strato.
    Accepted {
        #[serde(default)]
        at: f64,
    },
    /// Fine: `busy`, `rejected`, `unavailable`, `not_found`, `canceled`,
    /// `failed` o `bye`.
    Ended {
        cause: String,
    },
    Mic {
        state: MicState,
    },
    Ringer {
        state: RingerState,
    },
    Media {
        state: MediaState,
    },
}

/// Lo stato dopo un evento dello strato JS.
pub fn reduce(state: &PhoneState, event: &PhoneEvent) -> PhoneState {
    use PhoneState as S;
    match event {
        PhoneEvent::State { state: link, code } => match link {
            LinkState::Connecting => S::Connecting,
            // Il rinnovo della registrazione non tocca una chiamata.
            LinkState::Registered if state.busy() => state.clone(),
            LinkState::Registered => S::Ready,
            LinkState::Unregistered => S::Off,
            LinkState::Failed => match code.map(close_action) {
                Some(CloseAction::Login) => S::Off,
                Some(CloseAction::Forbidden) => S::Error(PhoneError::Forbidden),
                Some(CloseAction::Replaced) => S::Error(PhoneError::Replaced),
                Some(CloseAction::DeviceGone) => {
                    S::Error(PhoneError::DeviceGone(WebPhoneUnavailable::NotEnabled))
                }
                Some(CloseAction::Broken) => S::Error(PhoneError::Broken),
                Some(CloseAction::Retry) | None => S::Error(PhoneError::Failed),
            },
        },
        // Una chiamata per volta: lo strato risponde 486 alla seconda.
        PhoneEvent::Incoming { number, name } if *state == S::Ready => S::Incoming {
            number: number.clone(),
            name: name.clone(),
        },
        PhoneEvent::Accepted { at } => match state {
            S::Incoming { number, name } => S::InCall {
                number: number.clone(),
                name: name.clone(),
                answered_at_ms: *at,
                muted: false,
            },
            S::Outgoing { number } => S::InCall {
                number: number.clone(),
                name: String::new(),
                answered_at_ms: *at,
                muted: false,
            },
            _ => state.clone(),
        },
        PhoneEvent::Ended { .. } if state.busy() => S::Ready,
        PhoneEvent::Mic {
            state: MicState::Denied,
        } => S::Error(PhoneError::MicDenied),
        PhoneEvent::Mic {
            state: MicState::Missing,
        } => S::Error(PhoneError::MicMissing),
        _ => state.clone(),
    }
}

/// Un passo della scheda con il telefono dopo un evento `state: failed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailStep {
    /// `handle.stop()`: nessun evento in più dallo strato.
    StopHandle,
    /// Al login del tenant (4401).
    Login,
    /// Chiave «on» tolta: una scheda in attesa del lock non lo riaccende.
    TurnOff,
    /// Lo stato nuovo alle schede specchio (solo da chi ha il lock).
    Publish,
    ReleaseLock,
    /// Rilettura di `ui_webrtc_config` per il motivo del 4410; pubblica e
    /// rilascia il lock dopo.
    Recheck,
}

/// I passi, nell'ordine, dopo un `state: failed` con `code`.
pub(crate) fn fail_steps(code: Option<u16>) -> Vec<FailStep> {
    use FailStep::*;
    match code.map(close_action) {
        Some(CloseAction::Login) => vec![StopHandle, Login],
        // Lo stato esce prima del rilascio: senza lock `set_state` non
        // pubblica più e le schede specchio resterebbero allo stato vecchio.
        Some(CloseAction::DeviceGone) => vec![StopHandle, TurnOff, Publish, Recheck],
        Some(CloseAction::Retry) | None => vec![StopHandle, Publish, ReleaseLock],
        Some(_) => vec![StopHandle, TurnOff, Publish, ReleaseLock],
    }
}

/// I passi dopo un evento `mic`. Negato o mancante (anche su «Rispondi» o
/// «Chiama»): lo strato si ferma, così nessun `INVITE` squilla con la UI in
/// errore, e l'errore va alle specchio. Lock e chiave «on» restano:
/// «Riprova» riparte da questa scheda.
pub(crate) fn mic_steps(state: MicState) -> Vec<FailStep> {
    match state {
        MicState::Granted => Vec::new(),
        MicState::Denied | MicState::Missing => vec![FailStep::StopHandle, FailStep::Publish],
    }
}

/// Dove va un «Chiama» della Web CTI (spec §15.4, PF1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Dal telefono nel browser, pronto e libero: il numero già pulito.
    Browser(String),
    /// Il browser squilla o è in chiamata: «Sei già in chiamata…».
    Busy,
    /// Telefono pronto ma numero non componibile.
    Invalid,
    /// `ui_cti_dial`: telefono nel browser spento o non pronto.
    Server,
}

/// L'instradamento di un «Chiama» verso `to` con il telefono in `state`
/// (anche in una scheda specchio).
pub fn route(state: &PhoneState, to: &str) -> Route {
    if state.busy() {
        Route::Busy
    } else if *state == PhoneState::Ready {
        crate::cti::dialable(to).map_or(Route::Invalid, Route::Browser)
    } else {
        Route::Server
    }
}

/// Una scheda specchio è tale finché il telefono è acceso altrove.
fn mirrors(state: &PhoneState) -> bool {
    !matches!(
        state,
        PhoneState::Off | PhoneState::Unavailable(_) | PhoneState::Unsupported
    )
}

/// Il messaggio alle specchio quando la scheda si chiude (`pagehide`): solo
/// dalla scheda con il telefono, che con la pagina si spegne.
fn pagehide_message(leader: bool) -> Option<ChannelMessage> {
    leader.then_some(ChannelMessage::State {
        state: PhoneState::Off,
    })
}

/// Una specchio che ha chiesto una chiamata, all'arrivo di uno stato.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Echo {
    /// La chiamata è partita: «Chiamata avviata dal browser.».
    Started,
    /// Ancora nessuna risposta.
    Wait,
    /// Non partirà più: nessuna notifica.
    Gone,
}

fn call_echo(number: &str, state: &PhoneState) -> Echo {
    match state {
        PhoneState::Outgoing { number: out } if out == number => Echo::Started,
        PhoneState::Ready => Echo::Wait,
        _ => Echo::Gone,
    }
}

/// La risposta di `ui_webrtc_config` letta dal browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConfigAnswer {
    Setup,
    Unavailable(WebPhoneUnavailable),
    /// Sessione scaduta: al login.
    Login,
    /// Accesso alla Web CTI tolto.
    Denied,
    /// Un altro errore (rete, server).
    Failed,
}

pub(crate) fn config_answer(
    result: &Result<WebPhoneConfigView, crate::server::ManageError>,
) -> ConfigAnswer {
    match result {
        Ok(WebPhoneConfigView::Ok(_)) => ConfigAnswer::Setup,
        Ok(WebPhoneConfigView::Unavailable { reason }) => ConfigAnswer::Unavailable(*reason),
        Err(error) if error.message == crate::server::SESSION_MISSING => ConfigAnswer::Login,
        Err(error) if error.message == crate::server::ACCESS_DENIED => ConfigAnswer::Denied,
        Err(_) => ConfigAnswer::Failed,
    }
}

/// Lo stato dopo un «Attiva» senza i dati del telefono: il motivo, mai lo
/// spento muto.
pub(crate) fn activate_miss(answer: &ConfigAnswer) -> PhoneState {
    match answer {
        ConfigAnswer::Unavailable(reason) => PhoneState::Unavailable(*reason),
        ConfigAnswer::Denied => PhoneState::Error(PhoneError::Forbidden),
        ConfigAnswer::Login => PhoneState::Off,
        ConfigAnswer::Setup | ConfigAnswer::Failed => PhoneState::Error(PhoneError::Failed),
    }
}

/// Lo stato finale dopo la rilettura prima di un nuovo tentativo o dopo un
/// 4410 (`gone`); `None`: il telefono resta com'è. Dopo un 4410 senza un
/// motivo nuovo l'errore generico, non il segnaposto del 4410.
pub(crate) fn recheck_state(answer: &ConfigAnswer, gone: bool) -> Option<PhoneState> {
    match answer {
        ConfigAnswer::Login => Some(PhoneState::Off),
        ConfigAnswer::Denied => Some(PhoneState::Error(PhoneError::Forbidden)),
        ConfigAnswer::Unavailable(reason) => {
            Some(PhoneState::Error(PhoneError::DeviceGone(*reason)))
        }
        ConfigAnswer::Setup | ConfigAnswer::Failed => {
            gone.then_some(PhoneState::Error(PhoneError::Failed))
        }
    }
}

// ---------------------------------------------------------- contesto ----

/// Il telefono nel browser della pagina (spec §15.1): nel contesto del
/// guscio del tenant per chi ha `WebCti: Scrittura`.
///
/// Nelle schede specchio (`mirror`) ogni metodo diventa un comando sul
/// canale verso la scheda che ha il telefono. Sul server i metodi non fanno
/// nulla.
#[derive(Clone, Copy)]
pub struct WebPhone {
    pub state: RwSignal<PhoneState>,
    /// Il telefono è in un'altra scheda: questa lo mostra e lo comanda.
    pub mirror: RwSignal<bool>,
    /// Suoneria muta fino al primo clic sulla pagina (§15.2 punto 5).
    pub ringer_blocked: RwSignal<bool>,
    /// Microfoni del browser: id e etichetta.
    pub mics: RwSignal<Vec<(String, String)>>,
    /// Microfono scelto (id), ricordato in `localStorage`.
    pub mic: RwSignal<Option<String>>,
    /// Collegamento perso: JsSIP ritenta («scollegato», §15.6).
    pub retrying: RwSignal<bool>,
    /// Testo da notificare (esito di una chiamata in uscita, audio non
    /// avviato): il numero lo rende nuovo anche con lo stesso testo.
    pub notice: RwSignal<Option<(u32, String)>>,
    tenant: StoredValue<String>,
    config: StoredValue<Option<WebPhoneConfigView>>,
}

/// Comandi di una scheda specchio verso quella con il telefono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Command {
    Answer,
    Reject,
    Hangup,
    Call,
    Dtmf,
    Mute,
    SetMic,
    Stop,
}

/// Messaggi del `BroadcastChannel`: solo lo stato serializzato e i comandi
/// (Review Focus 4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ChannelMessage {
    State {
        state: PhoneState,
    },
    Command {
        command: Command,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        arg: Option<String>,
    },
    Hello,
}

impl WebPhone {
    /// Accensione dal clic su «Attiva» (o «Riprova»): `AudioContext` della
    /// suoneria nel gestore del clic, script, lock con `steal`, `start`.
    pub fn activate(self) {
        if cfg!(target_arch = "wasm32") {
            browser::activate(self);
        }
    }

    /// «Usa questa finestra»: come [`Self::activate`].
    pub fn take_over(self) {
        self.activate();
    }

    /// «Spegni»: chiave «on» tolta, lock rilasciato.
    pub fn stop(self) {
        self.command(Command::Stop, None);
    }

    pub fn answer(self) {
        self.command(Command::Answer, None);
    }

    /// Rifiuto: `486` dal browser; il telefono fisico continua a squillare.
    pub fn reject(self) {
        self.command(Command::Reject, None);
    }

    pub fn hangup(self) {
        self.command(Command::Hangup, None);
    }

    /// Chiamata verso `to`, già pulito con [`crate::cti::dialable`].
    pub fn call(self, to: &str) {
        self.command(Command::Call, Some(to.to_string()));
    }

    /// DTMF RFC 4733: solo `0-9`, `*` e `#`.
    pub fn dtmf(self, tone: char) {
        if tone.is_ascii_digit() || matches!(tone, '*' | '#') {
            self.command(Command::Dtmf, Some(tone.to_string()));
        }
    }

    /// Muto solo locale (traccia disattivata).
    pub fn mute(self, on: bool) {
        self.command(
            Command::Mute,
            Some(if on { "on" } else { "off" }.to_string()),
        );
    }

    /// Microfono scelto, per le chiamate successive.
    pub fn set_mic(self, id: String) {
        self.command(Command::SetMic, Some(id));
    }

    /// La risposta di `ui_webrtc_config` letta dalla pagina (SSR `Async`,
    /// Ruling 6 del piano): il motivo per cui il telefono non c'è, oppure i
    /// dati per accenderlo.
    pub fn set_config(self, view: WebPhoneConfigView) {
        let state = self.state.get_untracked();
        match &view {
            WebPhoneConfigView::Unavailable { reason } => {
                if matches!(
                    state,
                    PhoneState::Off | PhoneState::Unavailable(_) | PhoneState::Unsupported
                ) {
                    self.state.set(PhoneState::Unavailable(*reason));
                }
            }
            WebPhoneConfigView::Ok(_) => {
                if matches!(state, PhoneState::Unavailable(_)) {
                    self.state.set(if browser::unsupported() {
                        PhoneState::Unsupported
                    } else {
                        PhoneState::Off
                    });
                }
            }
        }
        self.config.set_value(Some(view));
    }

    fn setup(self) -> Option<WebPhoneSetup> {
        match self.config.get_value() {
            Some(WebPhoneConfigView::Ok(setup)) => Some(setup),
            _ => None,
        }
    }

    /// Una notifica (`sonner`) da mostrare: la barra del telefono la rende
    /// in ogni pagina del tenant.
    pub fn notify(self, text: &str) {
        self.notice.update(|notice| {
            *notice = Some((
                notice.as_ref().map_or(0, |(n, _)| n.wrapping_add(1)),
                text.to_string(),
            ));
        });
    }

    fn command(self, command: Command, arg: Option<String>) {
        if cfg!(target_arch = "wasm32") {
            browser::command(self, command, arg);
        }
    }
}

/// Crea il contesto [`WebPhone`] (da `TenantShell` con `web_cti >=
/// Scrittura`). Nel browser, dopo l'idratazione: con la chiave «on» legge
/// `ui_webrtc_config`, carica gli script, apre il canale e, se
/// [`autostart`], chiede il lock senza `steal` (in attesa resta specchio).
pub fn provide_web_phone(tenant: String) {
    let phone = WebPhone {
        state: RwSignal::new(PhoneState::Off),
        mirror: RwSignal::new(false),
        ringer_blocked: RwSignal::new(false),
        mics: RwSignal::new(Vec::new()),
        mic: RwSignal::new(None),
        retrying: RwSignal::new(false),
        notice: RwSignal::new(None),
        tenant: StoredValue::new(tenant),
        config: StoredValue::new(None),
    };
    provide_context(phone);
    if cfg!(target_arch = "wasm32") {
        Effect::new(move |booted: Option<()>| {
            if booted.is_none() {
                browser::boot(phone);
            }
        });
    }
}

/// Il telefono nel browser della pagina; `None` fuori dal guscio del tenant
/// o senza `WebCti: Scrittura`.
pub fn use_web_phone() -> Option<WebPhone> {
    use_context::<WebPhone>()
}

/// Lato browser: binding con `js_sys::Reflect` verso `window.YggWebPhone`,
/// `localStorage`, lock e canale. Si compila ovunque ma gira solo in WASM
/// (ogni ingresso è dietro `cfg!(target_arch = "wasm32")`). Nessun prestito
/// del [`Runtime`] resta aperto mentre si chiama JavaScript: lo strato può
/// richiamare Rust.
mod browser {
    use super::*;
    use crate::server::ui_webrtc_config;
    use js_sys::{Array, Function, Reflect};
    use std::cell::RefCell;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::{Closure, JsValue};

    /// Script dello strato: caricati una volta per pagina.
    #[derive(Default)]
    enum Scripts {
        #[default]
        Missing,
        Loading(Vec<Box<dyn FnOnce(bool)>>),
        Ready,
    }

    #[derive(Default)]
    struct Runtime {
        phone: Option<WebPhone>,
        unsupported: bool,
        listening: bool,
        /// Chiave, lock e canale (stesso nome).
        key: Option<String>,
        scripts: Scripts,
        channel: Option<JsValue>,
        /// Richiesta del lock più recente; quelle vecchie si rilasciano.
        lock_id: u32,
        locks: Vec<(u32, JsValue)>,
        /// Il lock è di questa scheda: il telefono è qui.
        leader: bool,
        handle: Option<JsValue>,
        audio: Option<JsValue>,
        /// Titolo della scheda prima dello squillo.
        title: Option<String>,
        /// Numero chiesto da questa scheda specchio: «Chiamata avviata dal
        /// browser.» all'eco di `Outgoing`.
        calling: Option<String>,
        /// Richiamate vive per tutta la pagina.
        closures: Vec<Closure<dyn FnMut(JsValue)>>,
    }

    thread_local! {
        static RUNTIME: RefCell<Runtime> = RefCell::new(Runtime::default());
    }

    fn with<R>(f: impl FnOnce(&mut Runtime) -> R) -> R {
        RUNTIME.with(|runtime| f(&mut runtime.borrow_mut()))
    }

    pub(super) fn unsupported() -> bool {
        with(|rt| rt.unsupported)
    }

    // ------------------------------------------------------- Reflect ----

    fn global() -> JsValue {
        js_sys::global().into()
    }

    fn get(target: &JsValue, key: &str) -> Option<JsValue> {
        Reflect::get(target, &JsValue::from_str(key))
            .ok()
            .filter(|value| !value.is_undefined() && !value.is_null())
    }

    fn set(target: &JsValue, key: &str, value: &JsValue) {
        let _ = Reflect::set(target, &JsValue::from_str(key), value);
    }

    fn is_function(target: &JsValue, key: &str) -> bool {
        get(target, key).is_some_and(|value| value.is_function())
    }

    fn call(target: &JsValue, method: &str, args: &[JsValue]) -> Option<JsValue> {
        let function = get(target, method)?.dyn_into::<Function>().ok()?;
        let args: Array = args.iter().collect();
        function.apply(target, &args).ok()
    }

    /// `promise.then(ok, err)` con richiamate da usare una volta.
    fn then(
        promise: &JsValue,
        ok: impl FnOnce(JsValue) + 'static,
        err: impl FnOnce(JsValue) + 'static,
    ) {
        let ok = Closure::once_into_js(ok);
        let err = Closure::once_into_js(err);
        let _ = call(promise, "then", &[ok, err]);
    }

    fn to_js(value: &impl Serialize) -> Option<JsValue> {
        js_sys::JSON::parse(&serde_json::to_string(value).ok()?).ok()
    }

    fn from_js<T: serde::de::DeserializeOwned>(value: &JsValue) -> Option<T> {
        let text = js_sys::JSON::stringify(value).ok()?.as_string()?;
        serde_json::from_str(&text).ok()
    }

    fn api() -> Option<JsValue> {
        get(&global(), "YggWebPhone")
    }

    fn document() -> Option<JsValue> {
        get(&global(), "document")
    }

    fn location(key: &str) -> String {
        get(&global(), "location")
            .and_then(|location| get(&location, key))
            .and_then(|value| value.as_string())
            .unwrap_or_default()
    }

    fn go(url: &str) {
        if let Some(location) = get(&global(), "location") {
            let _ = call(&location, "assign", &[JsValue::from_str(url)]);
        }
    }

    // ------------------------------------------------------- browser ----

    /// Controllo «browser non adatto» (§14.4), prima di ogni script.
    fn supported() -> bool {
        let global = global();
        let navigator = get(&global, "navigator");
        let media = navigator
            .as_ref()
            .and_then(|navigator| get(navigator, "mediaDevices"));
        let locks = navigator
            .as_ref()
            .and_then(|navigator| get(navigator, "locks"));
        get(&global, "isSecureContext").is_some_and(|secure| secure.as_bool() == Some(true))
            && is_function(&global, "RTCPeerConnection")
            && media.is_some_and(|media| is_function(&media, "getUserMedia"))
            && locks.is_some_and(|locks| is_function(&locks, "request"))
            && is_function(&global, "BroadcastChannel")
    }

    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok().flatten()
    }

    fn read_stored(key: &str) -> Option<StoredPhone> {
        parse_stored(&storage()?.get_item(key).ok().flatten()?)
    }

    fn write_stored(key: &str, on: bool, mic: Option<String>) {
        if let Some(storage) = storage() {
            let _ = storage.set_item(key, &stored_value(&StoredPhone { on, mic }));
        }
    }

    /// Una chiave «on» del tenant, di qualunque utente del browser: l'id
    /// dell'utente arriva solo con `ui_webrtc_config`.
    fn any_on(tenant: &str) -> bool {
        let Some(storage) = storage() else {
            return false;
        };
        let prefix = format!("ygg-webphone:{tenant}:");
        (0..storage.length().unwrap_or(0))
            .filter_map(|index| storage.key(index).ok().flatten())
            .filter(|key| key.starts_with(&prefix))
            .any(|key| read_stored(&key).is_some_and(|stored| stored.on))
    }

    /// 8 caratteri casuali `[a-z0-9]` per l'host del `Contact`.
    fn token() -> String {
        const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
        (0..8)
            .map(|_| {
                let index = (js_sys::Math::random() * ALPHABET.len() as f64) as usize;
                char::from(ALPHABET[index.min(ALPHABET.len() - 1)])
            })
            .collect()
    }

    /// `AudioContext` della suoneria: creato nel gestore di un clic parte
    /// attivo, altrimenti resta sospeso fino al primo clic sulla pagina.
    fn ensure_audio() {
        if with(|rt| rt.audio.is_some()) {
            return;
        }
        let global = global();
        let Some(constructor) = get(&global, "AudioContext")
            .or_else(|| get(&global, "webkitAudioContext"))
            .and_then(|value| value.dyn_into::<Function>().ok())
        else {
            return;
        };
        if let Ok(audio) = Reflect::construct(&constructor, &Array::new()) {
            with(|rt| rt.audio = Some(audio));
        }
    }

    /// Carica JsSIP e lo strato (una volta), poi `done(riuscito)`.
    fn load_scripts(done: impl FnOnce(bool) + 'static) {
        if api().is_some() {
            done(true);
            return;
        }
        let first = with(|rt| match &mut rt.scripts {
            Scripts::Loading(waiting) => {
                waiting.push(Box::new(done));
                false
            }
            _ => {
                rt.scripts = Scripts::Loading(vec![Box::new(done)]);
                true
            }
        });
        if first {
            append_script(JSSIP_SCRIPT, |ok| {
                if ok {
                    append_script(WEBPHONE_SCRIPT, scripts_loaded);
                } else {
                    scripts_loaded(false);
                }
            });
        }
    }

    fn scripts_loaded(ok: bool) {
        let ok = ok && api().is_some();
        let waiting = with(|rt| {
            let waiting = match std::mem::take(&mut rt.scripts) {
                Scripts::Loading(waiting) => waiting,
                _ => Vec::new(),
            };
            rt.scripts = if ok { Scripts::Ready } else { Scripts::Missing };
            waiting
        });
        for done in waiting {
            done(ok);
        }
    }

    fn append_script(src: &'static str, done: impl FnOnce(bool) + 'static) {
        let Some(document) = document() else {
            done(false);
            return;
        };
        let Some(script) = call(&document, "createElement", &[JsValue::from_str("script")]) else {
            done(false);
            return;
        };
        let done = std::rc::Rc::new(RefCell::new(Some(done)));
        let on_load = done.clone();
        set(
            &script,
            "onload",
            &Closure::once_into_js(move |_: JsValue| {
                if let Some(done) = on_load.borrow_mut().take() {
                    done(true);
                }
            }),
        );
        set(
            &script,
            "onerror",
            &Closure::once_into_js(move |_: JsValue| {
                if let Some(done) = done.borrow_mut().take() {
                    done(false);
                }
            }),
        );
        set(&script, "src", &JsValue::from_str(src));
        if let Some(head) = get(&document, "head") {
            let _ = call(&head, "appendChild", &[script]);
        }
    }

    // -------------------------------------------------------- avvio ----

    pub(super) fn boot(phone: WebPhone) {
        with(|rt| rt.phone = Some(phone));
        if !supported() {
            with(|rt| rt.unsupported = true);
            if phone.state.get_untracked() == PhoneState::Off {
                phone.state.set(PhoneState::Unsupported);
            }
            return;
        }
        listen();
        let tenant = phone.tenant.get_value();
        if !any_on(&tenant) {
            return;
        }
        leptos::task::spawn_local(async move {
            let Ok(setup) = fetch_setup(phone).await else {
                return;
            };
            let key = storage_key(&tenant, &setup.user_id);
            let Some(stored) = read_stored(&key).filter(|stored| stored.on) else {
                return;
            };
            phone.mic.set(stored.mic);
            with(|rt| rt.key = Some(key.clone()));
            load_scripts(move |ok| {
                if !ok {
                    return;
                }
                open_channel();
                permission(move |permission| {
                    if autostart(read_stored(&key).as_ref(), permission) {
                        ensure_audio();
                        request_lock(false);
                    }
                });
            });
        });
    }

    /// I dati del telefono: quelli già letti dalla pagina o una lettura
    /// nuova di `ui_webrtc_config`; senza, la risposta (con la sessione
    /// scaduta la pagina va già al login).
    async fn fetch_setup(phone: WebPhone) -> Result<WebPhoneSetup, ConfigAnswer> {
        if let Some(setup) = phone.setup() {
            return Ok(setup);
        }
        let result = ui_webrtc_config(phone.tenant.get_value()).await;
        if let Ok(view) = &result {
            phone.set_config(view.clone());
        }
        if let Some(setup) = phone.setup() {
            return Ok(setup);
        }
        let answer = config_answer(&result);
        if answer == ConfigAnswer::Login {
            go(&format!("/{}/login", phone.tenant.get_value()));
        }
        Err(answer)
    }

    /// Permesso del microfono (Permissions API); `Unknown` se la query
    /// manca o fallisce (Dubbio J5).
    fn permission(done: impl FnOnce(MicPermission) + 'static) {
        let query = get(&global(), "navigator")
            .and_then(|navigator| get(&navigator, "permissions"))
            .and_then(|permissions| {
                let descriptor = js_sys::Object::new();
                set(&descriptor, "name", &JsValue::from_str("microphone"));
                call(&permissions, "query", &[descriptor.into()])
            });
        let Some(query) = query else {
            done(MicPermission::Unknown);
            return;
        };
        let done = std::rc::Rc::new(RefCell::new(Some(done)));
        let on_error = done.clone();
        then(
            &query,
            move |status| {
                let permission = match get(&status, "state").and_then(|state| state.as_string()) {
                    Some(state) if state == "granted" => MicPermission::Granted,
                    Some(state) if state == "denied" => MicPermission::Denied,
                    Some(state) if state == "prompt" => MicPermission::Prompt,
                    _ => MicPermission::Unknown,
                };
                if let Some(done) = done.borrow_mut().take() {
                    done(permission);
                }
            },
            move |_| {
                if let Some(done) = on_error.borrow_mut().take() {
                    done(MicPermission::Unknown);
                }
            },
        );
    }

    pub(super) fn activate(phone: WebPhone) {
        with(|rt| rt.phone = Some(phone));
        if unsupported() {
            return;
        }
        // Nel gestore del clic: la suoneria può suonare.
        ensure_audio();
        resume_audio();
        listen();
        phone.retrying.set(false);
        set_state(phone, PhoneState::Connecting);
        leptos::task::spawn_local(async move {
            let setup = match fetch_setup(phone).await {
                Ok(setup) => setup,
                Err(answer) => {
                    if phone.state.get_untracked() == PhoneState::Connecting {
                        set_state(phone, activate_miss(&answer));
                    }
                    return;
                }
            };
            let key = storage_key(&phone.tenant.get_value(), &setup.user_id);
            with(|rt| rt.key = Some(key.clone()));
            write_stored(&key, true, phone.mic.get_untracked());
            load_scripts(move |ok| {
                if !ok {
                    set_state(phone, PhoneState::Error(PhoneError::Failed));
                    return;
                }
                open_channel();
                if with(|rt| rt.leader) {
                    start_phone(phone);
                } else {
                    request_lock(true);
                }
            });
        });
    }

    // ------------------------------------------------- lock e canale ----

    /// `YggWebPhone.leader(key, steal)`: con il lock la scheda accende il
    /// telefono; rubato (`lost`), lo spegne e resta specchio senza
    /// richiederlo di nuovo.
    fn request_lock(steal: bool) {
        let Some(key) = with(|rt| rt.key.clone()) else {
            return;
        };
        let Some(api) = api() else {
            return;
        };
        let Some(lock) = call(
            &api,
            "leader",
            &[JsValue::from_str(&key), JsValue::from_bool(steal)],
        ) else {
            return;
        };
        let id = with(|rt| {
            rt.lock_id = rt.lock_id.wrapping_add(1);
            rt.locks.push((rt.lock_id, lock.clone()));
            rt.lock_id
        });
        if let Some(granted) = get(&lock, "granted") {
            then(&granted, move |_| lock_granted(id), |_| {});
        }
        if let Some(lost) = get(&lock, "lost") {
            then(&lost, move |_| lock_lost(id), |_| {});
        }
    }

    fn lock_granted(id: u32) {
        // La richiesta più recente e non già rilasciata.
        let (current, key, phone) = with(|rt| {
            (
                rt.lock_id == id && rt.locks.iter().any(|(lock, _)| *lock == id),
                rt.key.clone(),
                rt.phone,
            )
        });
        let on = key
            .as_deref()
            .and_then(read_stored)
            .is_some_and(|stored| stored.on);
        let Some(phone) = phone.filter(|_| current && on) else {
            // Richiesta vecchia o telefono spento nel frattempo.
            release_lock(Some(id));
            return;
        };
        with(|rt| rt.leader = true);
        phone.mirror.set(false);
        start_phone(phone);
    }

    fn lock_lost(id: u32) {
        let held = with(|rt| rt.leader && rt.locks.iter().any(|(lock, _)| *lock == id));
        if !held {
            return;
        }
        let (handle, phone) = with(|rt| {
            rt.leader = false;
            rt.locks.retain(|(lock, _)| *lock != id);
            (rt.handle.take(), rt.phone)
        });
        if let Some(handle) = handle {
            let _ = call(&handle, "stop", &[]);
        }
        if let Some(phone) = phone {
            phone.mirror.set(true);
            set_state(phone, PhoneState::Error(PhoneError::Replaced));
        }
    }

    /// Rilascia il lock `id`, o tutti con `None`.
    fn release_lock(id: Option<u32>) {
        let locks = with(|rt| {
            let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut rt.locks)
                .into_iter()
                .partition(|(lock, _)| id.is_none_or(|id| id == *lock));
            rt.locks = kept;
            if id.is_none() {
                rt.leader = false;
            }
            gone
        });
        for (_, lock) in locks {
            let _ = call(&lock, "release", &[]);
        }
    }

    fn open_channel() {
        if with(|rt| rt.channel.is_some()) {
            return;
        }
        let (Some(key), Some(api)) = (with(|rt| rt.key.clone()), api()) else {
            return;
        };
        let on_message = Closure::<dyn FnMut(JsValue)>::new(|message: JsValue| {
            if let Some(message) = from_js::<ChannelMessage>(&message) {
                channel_message(message);
            }
        });
        let channel = call(
            &api,
            "channel",
            &[
                JsValue::from_str(&key),
                on_message.as_ref().unchecked_ref::<JsValue>().clone(),
            ],
        );
        with(|rt| {
            rt.channel = channel;
            rt.closures.push(on_message);
        });
        post(&ChannelMessage::Hello);
    }

    fn post(message: &ChannelMessage) {
        let Some(channel) = with(|rt| rt.channel.clone()) else {
            return;
        };
        if let Some(message) = to_js(message) {
            let _ = call(&channel, "post", &[message]);
        }
    }

    fn channel_message(message: ChannelMessage) {
        let (leader, phone) = with(|rt| (rt.leader, rt.phone));
        let Some(phone) = phone else {
            return;
        };
        match message {
            ChannelMessage::Hello if leader => post(&ChannelMessage::State {
                state: phone.state.get_untracked(),
            }),
            ChannelMessage::State { state } if !leader => {
                phone.mirror.set(mirrors(&state));
                if let Some(number) = with(|rt| rt.calling.clone()) {
                    match call_echo(&number, &state) {
                        Echo::Started => {
                            with(|rt| rt.calling = None);
                            phone.notify(TOAST_CALL_STARTED);
                        }
                        Echo::Gone => with(|rt| rt.calling = None),
                        Echo::Wait => {}
                    }
                }
                set_state(phone, state);
            }
            ChannelMessage::Command { command, arg } if leader => {
                // L'avvio lo notifica la specchio che l'ha chiesto.
                let _ = run(phone, command, arg);
            }
            _ => {}
        }
    }

    // ------------------------------------------------------ telefono ----

    fn start_phone(phone: WebPhone) {
        let Some(setup) = phone.setup() else {
            return;
        };
        let Some(api) = api() else {
            return;
        };
        let (old, audio) = with(|rt| (rt.handle.take(), rt.audio.clone()));
        if let Some(old) = old {
            let _ = call(&old, "stop", &[]);
        }
        let config = js_sys::Object::new();
        let config: &JsValue = config.as_ref();
        let string = |value: &str| JsValue::from_str(value);
        set(
            config,
            "wsUrl",
            &string(&ws_url(
                &location("protocol"),
                &location("host"),
                &setup.ws_path,
            )),
        );
        set(
            config,
            "uri",
            &string(&sip_uri(&setup.user, &location("hostname"))),
        );
        set(
            config,
            "contactUri",
            &string(&contact_uri(&setup.user, &token())),
        );
        set(config, "user", &string(&setup.user));
        set(config, "displayName", &string(&setup.display_name));
        set(
            config,
            "registerExpires",
            &JsValue::from_f64(f64::from(setup.register_expires)),
        );
        if let Some(mic) = phone.mic.get_untracked() {
            set(config, "micDeviceId", &string(&mic));
        }
        if let Some(audio) = audio {
            set(config, "audioContext", &audio);
        }
        let on_event = Closure::<dyn FnMut(JsValue)>::new(|event: JsValue| {
            if let Some(event) = from_js::<PhoneEvent>(&event) {
                phone_event(event);
            }
        });
        let handle = call(
            &api,
            "start",
            &[
                config.clone(),
                on_event.as_ref().unchecked_ref::<JsValue>().clone(),
            ],
        );
        with(|rt| {
            rt.handle = handle;
            rt.closures.push(on_event);
        });
        phone.retrying.set(false);
        set_state(phone, PhoneState::Connecting);
    }

    fn phone_event(event: PhoneEvent) {
        let Some(phone) = with(|rt| rt.phone) else {
            return;
        };
        let before = phone.state.get_untracked();
        let after = reduce(&before, &event);
        match &event {
            PhoneEvent::State {
                state: LinkState::Registered,
                ..
            } => {
                phone.retrying.set(false);
                refresh_devices(phone);
            }
            PhoneEvent::State {
                state: LinkState::Connecting,
                code: Some(_),
            } => {
                phone.retrying.set(true);
                recheck(phone, false);
            }
            PhoneEvent::State {
                state: LinkState::Failed,
                code,
            } => {
                phone.retrying.set(false);
                failed(phone, *code, after);
                return;
            }
            PhoneEvent::Ended { cause } if matches!(before, PhoneState::Outgoing { .. }) => {
                if let Some(text) = end_text(cause) {
                    phone.notify(text);
                }
            }
            PhoneEvent::Media { .. } => phone.notify(AUDIO_FAILED),
            PhoneEvent::Ringer { state } => {
                phone.ringer_blocked.set(*state == RingerState::Blocked);
            }
            PhoneEvent::Mic { state } => {
                let steps = mic_steps(*state);
                if steps.is_empty() {
                    refresh_devices(phone);
                } else {
                    phone.retrying.set(false);
                    apply_steps(phone, &steps, after);
                    return;
                }
            }
            _ => {}
        }
        set_state(phone, after);
    }

    /// Chiusura di politica o registrazione fallita: lo strato ha già
    /// fermato JsSIP. Nessun nuovo tentativo automatico. I passi e il loro
    /// ordine vengono da [`fail_steps`].
    fn failed(phone: WebPhone, code: Option<u16>, state: PhoneState) {
        apply_steps(phone, &fail_steps(code), state);
    }

    /// I passi di [`fail_steps`] o [`mic_steps`], nell'ordine, con `state`
    /// come stato da pubblicare.
    fn apply_steps(phone: WebPhone, steps: &[FailStep], state: PhoneState) {
        for step in steps {
            match step {
                FailStep::StopHandle => {
                    if let Some(handle) = with(|rt| rt.handle.take()) {
                        let _ = call(&handle, "stop", &[]);
                    }
                }
                FailStep::Login => go(&format!("/{}/login", phone.tenant.get_value())),
                FailStep::TurnOff => {
                    if let Some(key) = with(|rt| rt.key.clone()) {
                        write_stored(&key, false, phone.mic.get_untracked());
                    }
                }
                FailStep::Publish => set_state(phone, state.clone()),
                FailStep::ReleaseLock => release_lock(None),
                FailStep::Recheck => recheck(phone, true),
            }
        }
    }

    /// Prima di ogni nuovo tentativo (§15.6) e dopo un 4410: rilegge
    /// `ui_webrtc_config` e ferma il telefono se non c'è più.
    /// Con `gone` (dopo un 4410) la scheda tiene ancora il lock: lo
    /// rilascia [`shutdown`], dopo aver pubblicato lo stato finale, qualunque
    /// sia la risposta.
    fn recheck(phone: WebPhone, gone: bool) {
        let tenant = phone.tenant.get_value();
        leptos::task::spawn_local(async move {
            let answer = config_answer(&ui_webrtc_config(tenant.clone()).await);
            // Dopo un 4410 senza un motivo nuovo (`Ok` o un errore) l'errore
            // generico al posto del segnaposto, e il lock rilasciato.
            if let Some(state) = recheck_state(&answer, gone) {
                shutdown(phone, state);
                if answer == ConfigAnswer::Login {
                    go(&format!("/{tenant}/login"));
                }
            }
        });
    }

    /// Ferma il telefono di questa scheda e lo lascia in `state`, con la
    /// chiave «on» tolta.
    fn shutdown(phone: WebPhone, state: PhoneState) {
        let (key, handle) = with(|rt| (rt.key.clone(), rt.handle.take()));
        if let Some(handle) = handle {
            let _ = call(&handle, "stop", &[]);
        }
        if let Some(key) = key {
            write_stored(&key, false, phone.mic.get_untracked());
        }
        phone.retrying.set(false);
        set_state(phone, state);
        release_lock(None);
    }

    fn refresh_devices(phone: WebPhone) {
        let Some(devices) = with(|rt| rt.handle.clone()).and_then(|h| call(&h, "devices", &[]))
        else {
            return;
        };
        then(
            &devices,
            move |list| {
                #[derive(Deserialize)]
                struct Device {
                    id: String,
                    #[serde(default)]
                    label: String,
                }
                if let Some(list) = from_js::<Vec<Device>>(&list) {
                    phone.mics.set(
                        list.into_iter()
                            .filter(|device| !device.id.is_empty())
                            .map(|device| (device.id, device.label))
                            .collect(),
                    );
                }
            },
            |_| {},
        );
    }

    /// Nuovo stato: titolo della scheda durante lo squillo e, dalla scheda
    /// con il telefono, lo stato alle specchio.
    fn set_state(phone: WebPhone, state: PhoneState) {
        if phone.state.get_untracked() != state {
            phone.state.set(state.clone());
        }
        title(&state);
        if with(|rt| rt.leader) {
            post(&ChannelMessage::State { state });
        }
    }

    fn title(state: &PhoneState) {
        let Some(document) = document() else {
            return;
        };
        if let PhoneState::Incoming { number, .. } = state {
            if with(|rt| rt.title.is_none()) {
                let before = get(&document, "title")
                    .and_then(|title| title.as_string())
                    .unwrap_or_default();
                with(|rt| rt.title = Some(before));
            }
            set(
                &document,
                "title",
                &JsValue::from_str(&incoming_title(number)),
            );
        } else if let Some(before) = with(|rt| rt.title.take()) {
            set(&document, "title", &JsValue::from_str(&before));
        }
    }

    /// Un metodo di [`WebPhone`]: eseguito qui con il telefono, inviato con
    /// il canale da una scheda specchio.
    pub(super) fn command(phone: WebPhone, command: Command, arg: Option<String>) {
        with(|rt| {
            if rt.phone.is_none() {
                rt.phone = Some(phone);
            }
        });
        let (leader, has_channel) = with(|rt| (rt.leader, rt.channel.is_some()));
        if leader {
            if run(phone, command, arg) {
                phone.notify(TOAST_CALL_STARTED);
            }
        } else if phone.mirror.get_untracked() && has_channel {
            match command {
                Command::SetMic => remember_mic(phone, arg.clone()),
                // La notifica all'eco dello stato: nessuno ascolta, nessuna
                // notifica.
                Command::Call => with(|rt| rt.calling = arg.clone()),
                _ => {}
            }
            post(&ChannelMessage::Command { command, arg });
        } else {
            match command {
                Command::Stop => shutdown(phone, PhoneState::Off),
                Command::SetMic => remember_mic(phone, arg),
                _ => {}
            }
        }
    }

    fn remember_mic(phone: WebPhone, mic: Option<String>) {
        phone.mic.set(mic.clone());
        if let Some(key) = with(|rt| rt.key.clone()) {
            let on = read_stored(&key).is_some_and(|stored| stored.on);
            write_stored(&key, on, mic);
        }
    }

    /// Esegue `command` con lo strato di questa scheda; `true` solo per una
    /// chiamata partita.
    fn run(phone: WebPhone, command: Command, arg: Option<String>) -> bool {
        if command == Command::Stop {
            shutdown(phone, PhoneState::Off);
            return false;
        }
        let Some(handle) = with(|rt| rt.handle.clone()) else {
            return false;
        };
        let state = phone.state.get_untracked();
        match command {
            Command::Answer => {
                resume_audio();
                let _ = call(&handle, "answer", &[]);
            }
            Command::Reject => {
                let _ = call(&handle, "reject", &[]);
            }
            Command::Hangup => {
                let _ = call(&handle, "hangup", &[]);
            }
            Command::Call => {
                let Some(to) = arg.filter(|_| state == PhoneState::Ready) else {
                    return false;
                };
                // Gli eventi dello strato arrivano sempre dopo il ritorno di
                // `call`: `Outgoing` li precede comunque.
                let started = call(&handle, "call", &[JsValue::from_str(&to)])
                    .and_then(|started| started.as_bool())
                    == Some(true);
                if started {
                    set_state(phone, PhoneState::Outgoing { number: to });
                } else {
                    phone.notify(ENDED_FAILED);
                }
                return started;
            }
            Command::Dtmf => {
                if let Some(tone) = arg {
                    let _ = call(&handle, "dtmf", &[JsValue::from_str(&tone)]);
                }
            }
            Command::Mute => {
                let on = arg.as_deref() == Some("on");
                let _ = call(&handle, "mute", &[JsValue::from_bool(on)]);
                if let PhoneState::InCall {
                    number,
                    name,
                    answered_at_ms,
                    ..
                } = state
                {
                    set_state(
                        phone,
                        PhoneState::InCall {
                            number,
                            name,
                            answered_at_ms,
                            muted: on,
                        },
                    );
                }
            }
            Command::SetMic => {
                remember_mic(phone, arg.clone());
                if let Some(mic) = arg {
                    let _ = call(&handle, "setMic", &[JsValue::from_str(&mic)]);
                }
            }
            Command::Stop => {}
        }
        false
    }

    // --------------------------------------------------- ascoltatori ----

    fn resume_audio() {
        if let Some(audio) = with(|rt| rt.audio.clone())
            && get(&audio, "state")
                .and_then(|state| state.as_string())
                .as_deref()
                == Some("suspended")
        {
            let _ = call(&audio, "resume", &[]);
        }
    }

    /// Clic sulla pagina (sblocco della suoneria e collegamenti da aprire
    /// in una nuova scheda) e conferma di F5 con il telefono in uso.
    fn listen() {
        if with(|rt| std::mem::replace(&mut rt.listening, true)) {
            return;
        }
        let global = global();
        let Some(document) = document() else {
            return;
        };
        let on_click = Closure::<dyn FnMut(JsValue)>::new(|event: JsValue| {
            resume_audio();
            guard_link(&event);
        });
        let on_unload = Closure::<dyn FnMut(JsValue)>::new(|event: JsValue| {
            let busy = with(|rt| {
                rt.leader
                    && rt
                        .phone
                        .is_some_and(|phone| phone.state.get_untracked().busy())
            });
            if busy {
                let _ = call(&event, "preventDefault", &[]);
                set(&event, "returnValue", &JsValue::from_str(""));
            }
        });
        let _ = call(
            &document,
            "addEventListener",
            &[
                JsValue::from_str("click"),
                on_click.as_ref().unchecked_ref::<JsValue>().clone(),
                JsValue::from_bool(true),
            ],
        );
        let _ = call(
            &global,
            "addEventListener",
            &[
                JsValue::from_str("beforeunload"),
                on_unload.as_ref().unchecked_ref::<JsValue>().clone(),
            ],
        );
        // La scheda con il telefono si chiude: le specchio non restano a
        // comandare un telefono che non c'è più.
        let on_hide = Closure::<dyn FnMut(JsValue)>::new(|_: JsValue| {
            if let Some(message) = pagehide_message(with(|rt| rt.leader)) {
                post(&message);
            }
        });
        let _ = call(
            &global,
            "addEventListener",
            &[
                JsValue::from_str("pagehide"),
                on_hide.as_ref().unchecked_ref::<JsValue>().clone(),
            ],
        );
        with(|rt| {
            rt.closures.push(on_click);
            rt.closures.push(on_unload);
            rt.closures.push(on_hide);
        });
    }

    /// Con il telefono in uso in questa scheda, un collegamento interno si
    /// apre in una nuova scheda (Ruling 2 del piano).
    fn guard_link(event: &JsValue) {
        let Some(state) =
            with(|rt| rt.phone.filter(|_| rt.leader)).map(|phone| phone.state.get_untracked())
        else {
            return;
        };
        if !state.busy() {
            return;
        }
        let flag = |key: &str| get(event, key).and_then(|value| value.as_bool()) == Some(true);
        let button = get(event, "button")
            .and_then(|value| value.as_f64())
            .unwrap_or(0.0);
        if flag("defaultPrevented")
            || button != 0.0
            || ["ctrlKey", "metaKey", "shiftKey", "altKey"]
                .into_iter()
                .any(flag)
        {
            return;
        }
        let Some(anchor) = get(event, "target")
            .and_then(|target| call(&target, "closest", &[JsValue::from_str("a[href]")]))
            .filter(|anchor| !anchor.is_null())
        else {
            return;
        };
        let attribute = |name: &str| {
            call(&anchor, "getAttribute", &[JsValue::from_str(name)])
                .and_then(|value| value.as_string())
        };
        let href = attribute("href").unwrap_or_default();
        let target = attribute("target");
        if keep_page(&state, &href, target.as_deref(), &location("origin")) {
            let _ = call(event, "preventDefault", &[]);
            let absolute = get(&anchor, "href")
                .and_then(|value| value.as_string())
                .unwrap_or(href);
            let _ = call(
                &global(),
                "open",
                &[JsValue::from_str(&absolute), JsValue::from_str("_blank")],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    fn assets() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/webphone")
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Costanti e testi del §16, del §20 e dei Valori del piano, carattere
    /// per carattere.
    #[test]
    fn texts_match_spec() {
        assert_eq!(JSSIP_VERSION, "3.10.10");
        assert_eq!(JSSIP_SCRIPT, "/webphone/jssip-3.10.10.min.js");
        assert_eq!(WEBPHONE_SCRIPT, "/webphone/webphone.js");
        assert_eq!(REGISTER_EXPIRES, 120);
        assert_eq!(REGISTER_RETRY_MS, 3000);
        // Ruling PF8: 10 tentativi ogni 3 s, la finestra del ricaricamento.
        assert_eq!(REGISTER_RETRIES, 10);

        // §20, dalla riga «nessun interno» a «audio non avviato».
        assert_eq!(
            UNAVAILABLE_NO_EXTENSION,
            "Nessun interno collegato al tuo utente."
        );
        assert_eq!(
            UNAVAILABLE_NOT_ENABLED,
            "Il telefono nel browser non è attivo per il tuo interno: lo attiva l'amministratore nella pagina dell'interno."
        );
        assert_eq!(
            UNAVAILABLE_NOT_ELIGIBLE,
            "Il tuo interno non può avere il telefono nel browser."
        );
        assert_eq!(
            UNAVAILABLE_NOT_SECURE,
            "Il telefono nel browser funziona solo con il pannello in HTTPS."
        );
        assert_eq!(
            UNAVAILABLE_NETWORK,
            "Il tuo interno non accetta telefoni da questa rete."
        );
        assert_eq!(
            UNSUPPORTED_BROWSER,
            "Questo browser non supporta il telefono nel browser: usa una versione recente di Firefox, Chrome, Edge o Safari."
        );
        assert_eq!(
            MIC_DENIED,
            "Il browser non dà l'accesso al microfono: consentilo nelle impostazioni del sito e premi «Riprova»."
        );
        assert_eq!(
            MIC_MISSING,
            "Nessun microfono trovato: collegane uno e premi «Riprova»."
        );
        assert_eq!(
            RINGER_BLOCKED,
            "Fai clic in un punto della pagina per sentire la suoneria."
        );
        assert_eq!(
            DISCONNECTED,
            "Telefono nel browser scollegato: nuovo tentativo in corso."
        );
        assert_eq!(FORBIDDEN, "Non hai più accesso alla Web CTI.");
        assert_eq!(
            REPLACED,
            "Il telefono nel browser è passato a un'altra finestra."
        );
        assert_eq!(
            BROKEN,
            "Il telefono nel browser si è fermato per un errore: ricarica la pagina."
        );
        assert_eq!(
            ALREADY_IN_CALL,
            "Sei già in chiamata nel browser: riaggancia prima."
        );
        assert_eq!(ENDED_BUSY, "Il numero è occupato.");
        assert_eq!(ENDED_REJECTED, "La chiamata è stata rifiutata.");
        assert_eq!(ENDED_UNAVAILABLE, "Il numero non è raggiungibile.");
        assert_eq!(ENDED_NOT_FOUND, "Numero inesistente.");
        assert_eq!(ENDED_FAILED, "La chiamata non è partita: riprova fra poco.");
        assert_eq!(
            AUDIO_FAILED,
            "Il collegamento audio non è riuscito: la rete fra il browser e il centralino potrebbe essere bloccata."
        );

        // §16: etichette della `Card`, della barra e delle righe.
        assert_eq!(CARD_TITLE, "Telefono nel browser");
        assert_eq!(
            CARD_DESCRIPTION,
            "Rispondi e chiama dal browser, con le cuffie o il microfono del computer."
        );
        assert_eq!(ACTIVATE, "Attiva il telefono nel browser");
        assert_eq!(CONNECTING, "Collegamento al centralino…");
        assert_eq!(READY, "Pronto");
        assert_eq!(STOP, "Spegni");
        assert_eq!(ANSWER, "Rispondi");
        assert_eq!(REJECT, "Rifiuta");
        assert_eq!(OUTGOING, "Chiamata a {}…");
        assert_eq!(HANGUP, "Riaggancia");
        assert_eq!(MUTE, "Muto");
        assert_eq!(UNMUTE, "Riattiva microfono");
        assert_eq!(MIC_MUTED, "Microfono spento");
        assert_eq!(KEYPAD, "Tastiera");
        assert_eq!(MICROPHONE, "Microfono");
        assert_eq!(USE_THIS_WINDOW, "Usa questa finestra");
        assert_eq!(RETRY, "Riprova");
        assert_eq!(OPEN_PHONE, "Apri Il mio telefono");
        assert_eq!(BROWSER_ROW, "Browser");

        // §16.5: notifiche.
        assert_eq!(TOAST_ON, "Telefono nel browser attivo.");
        assert_eq!(TOAST_OFF, "Telefono nel browser spento.");
        assert_eq!(TOAST_CALL_STARTED, "Chiamata avviata dal browser.");

        // Titolo della scheda e testo nuovo dei Valori (Ruling 2 e 12 del
        // piano).
        assert_eq!(INCOMING_TITLE, "Chiamata in arrivo · {}");
        assert_eq!(
            MIRROR,
            "Il telefono nel browser è attivo in un'altra finestra."
        );
    }

    #[test]
    fn storage_key_and_value() {
        assert_eq!(storage_key("acme", "u1"), "ygg-webphone:acme:u1");
        let on = StoredPhone {
            on: true,
            mic: Some("mic-1".to_string()),
        };
        assert_eq!(stored_value(&on), r#"{"on":true,"mic":"mic-1"}"#);
        assert_eq!(parse_stored(&stored_value(&on)), Some(on));
        let off = StoredPhone {
            on: false,
            mic: None,
        };
        assert_eq!(stored_value(&off), r#"{"on":false,"mic":null}"#);
        assert_eq!(parse_stored(&stored_value(&off)), Some(off));
    }

    /// In `localStorage` solo `on` e `mic` (Valori, Review Focus 4): un
    /// valore con altri campi o di un'altra forma non si legge.
    #[test]
    fn stored_value_shape() {
        assert_eq!(
            parse_stored(r#"{"on":true}"#),
            Some(StoredPhone {
                on: true,
                mic: None
            })
        );
        for raw in [
            r#"{"on":true,"mic":null,"password":"x"}"#,
            r#"{"on":true,"realm":"asterisk"}"#,
            r#"{"mic":"a"}"#,
            r#"{"on":"si"}"#,
            r#""on""#,
            "on",
            "",
            "[]",
        ] {
            assert_eq!(parse_stored(raw), None, "{raw}");
        }
    }

    #[test]
    fn ws_url_cases() {
        assert_eq!(
            ws_url("https:", "pbx.example.it:8443", "/acme/cti/sip"),
            "wss://pbx.example.it:8443/acme/cti/sip"
        );
        assert_eq!(
            ws_url("http:", "127.0.0.1:8090", "/acme/cti/sip"),
            "ws://127.0.0.1:8090/acme/cti/sip"
        );
    }

    #[test]
    fn uris_cases() {
        assert_eq!(
            sip_uri("acme-100.web", "pbx.example.it"),
            "sip:acme-100.web@pbx.example.it"
        );
        assert_eq!(
            contact_uri("acme-100.web", "k3j9x0ab"),
            "sip:acme-100.web@k3j9x0ab.invalid;transport=ws"
        );
    }

    /// Dubbio J5 e Ruling 10 del piano.
    #[test]
    fn autostart_rules() {
        let on = StoredPhone {
            on: true,
            mic: None,
        };
        let off = StoredPhone {
            on: false,
            mic: Some("m".to_string()),
        };
        for permission in [
            MicPermission::Granted,
            MicPermission::Denied,
            MicPermission::Prompt,
            MicPermission::Unknown,
        ] {
            assert!(!autostart(None, permission), "{permission:?}");
            assert!(!autostart(Some(&off), permission), "{permission:?}");
        }
        assert!(!autostart(Some(&on), MicPermission::Denied));
        assert!(!autostart(Some(&on), MicPermission::Prompt));
        assert!(autostart(Some(&on), MicPermission::Granted));
        assert!(autostart(Some(&on), MicPermission::Unknown));
    }

    #[test]
    fn close_action_table() {
        for code in [1000, 1001, 1006, 1011] {
            assert_eq!(close_action(code), CloseAction::Retry, "{code}");
        }
        assert_eq!(close_action(4401), CloseAction::Login);
        assert_eq!(close_action(4403), CloseAction::Forbidden);
        assert_eq!(close_action(4409), CloseAction::Replaced);
        assert_eq!(close_action(4410), CloseAction::DeviceGone);
        assert_eq!(close_action(1008), CloseAction::Broken);
    }

    #[test]
    fn end_text_table() {
        assert_eq!(end_text("busy"), Some(ENDED_BUSY));
        assert_eq!(end_text("rejected"), Some(ENDED_REJECTED));
        assert_eq!(end_text("unavailable"), Some(ENDED_UNAVAILABLE));
        assert_eq!(end_text("not_found"), Some(ENDED_NOT_FOUND));
        assert_eq!(end_text("failed"), Some(ENDED_FAILED));
        assert_eq!(end_text("canceled"), None);
        assert_eq!(end_text("bye"), None);
        // Una causa fuori elenco: il testo generico, mai il testo ricevuto.
        assert_eq!(end_text("Request Terminated"), Some(ENDED_FAILED));
    }

    #[test]
    fn unavailable_text_table() {
        use WebPhoneUnavailable::*;
        assert_eq!(unavailable_text(NoExtension), UNAVAILABLE_NO_EXTENSION);
        assert_eq!(unavailable_text(Desk), UNAVAILABLE_NOT_ELIGIBLE);
        assert_eq!(unavailable_text(NotNumeric), UNAVAILABLE_NOT_ELIGIBLE);
        assert_eq!(unavailable_text(NotEnabled), UNAVAILABLE_NOT_ENABLED);
        assert_eq!(unavailable_text(NotSecure), UNAVAILABLE_NOT_SECURE);
        assert_eq!(unavailable_text(Network), UNAVAILABLE_NETWORK);
    }

    fn event(json: &str) -> PhoneEvent {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{error}: {json}"))
    }

    #[test]
    fn reduce_transitions() {
        let mut state = PhoneState::Off;
        for (json, expected) in [
            (
                r#"{"type":"state","state":"connecting"}"#,
                PhoneState::Connecting,
            ),
            (
                r#"{"type":"state","state":"registered"}"#,
                PhoneState::Ready,
            ),
            (
                r#"{"type":"incoming","number":"3331234567","name":"Anna"}"#,
                PhoneState::Incoming {
                    number: "3331234567".to_string(),
                    name: "Anna".to_string(),
                },
            ),
            (
                r#"{"type":"accepted","at":1000.0}"#,
                PhoneState::InCall {
                    number: "3331234567".to_string(),
                    name: "Anna".to_string(),
                    answered_at_ms: 1000.0,
                    muted: false,
                },
            ),
        ] {
            state = reduce(&state, &event(json));
            assert_eq!(state, expected, "{json}");
        }
        // Una seconda chiamata durante quella aperta (486 dallo strato JS) e
        // il rinnovo della registrazione non toccano la chiamata.
        let in_call = state.clone();
        for json in [
            r#"{"type":"incoming","number":"101","name":""}"#,
            r#"{"type":"state","state":"registered"}"#,
            r#"{"type":"ringer","state":"blocked"}"#,
            r#"{"type":"media","state":"failed"}"#,
        ] {
            assert_eq!(reduce(&in_call, &event(json)), in_call, "{json}");
        }
        state = reduce(&state, &event(r#"{"type":"ended","cause":"bye"}"#));
        assert_eq!(state, PhoneState::Ready);

        // In uscita: squilla, poi occupato.
        let outgoing = PhoneState::Outgoing {
            number: "0612345".to_string(),
        };
        assert_eq!(reduce(&outgoing, &event(r#"{"type":"ringing"}"#)), outgoing);
        assert_eq!(
            reduce(&outgoing, &event(r#"{"type":"ended","cause":"busy"}"#)),
            PhoneState::Ready
        );
        assert_eq!(
            reduce(&outgoing, &event(r#"{"type":"accepted","at":5.0}"#)),
            PhoneState::InCall {
                number: "0612345".to_string(),
                name: String::new(),
                answered_at_ms: 5.0,
                muted: false,
            }
        );

        // Chiusure di politica e registrazione fallita.
        let ready = PhoneState::Ready;
        for (json, expected) in [
            (
                r#"{"type":"state","state":"failed","code":4409}"#,
                PhoneState::Error(PhoneError::Replaced),
            ),
            (
                r#"{"type":"state","state":"failed","code":4403}"#,
                PhoneState::Error(PhoneError::Forbidden),
            ),
            (
                r#"{"type":"state","state":"failed","code":1008}"#,
                PhoneState::Error(PhoneError::Broken),
            ),
            (
                r#"{"type":"state","state":"failed","code":4410}"#,
                PhoneState::Error(PhoneError::DeviceGone(WebPhoneUnavailable::NotEnabled)),
            ),
            (
                r#"{"type":"state","state":"failed"}"#,
                PhoneState::Error(PhoneError::Failed),
            ),
            (
                r#"{"type":"state","state":"failed","code":4401}"#,
                PhoneState::Off,
            ),
            (
                r#"{"type":"state","state":"unregistered"}"#,
                PhoneState::Off,
            ),
            (
                r#"{"type":"state","state":"connecting","code":1006}"#,
                PhoneState::Connecting,
            ),
            (
                r#"{"type":"mic","state":"denied"}"#,
                PhoneState::Error(PhoneError::MicDenied),
            ),
            (
                r#"{"type":"mic","state":"missing"}"#,
                PhoneState::Error(PhoneError::MicMissing),
            ),
            (r#"{"type":"mic","state":"granted"}"#, PhoneState::Ready),
        ] {
            assert_eq!(reduce(&ready, &event(json)), expected, "{json}");
        }

        // Eventi fuori contratto non si leggono.
        for json in [
            r#"{"type":"state","state":"strano"}"#,
            r#"{"type":"message","text":"x"}"#,
            r#"{"state":"registered"}"#,
        ] {
            assert!(serde_json::from_str::<PhoneEvent>(json).is_err(), "{json}");
        }
    }

    /// Ruling 2 e PF5: con il telefono in squillo o in chiamata i
    /// collegamenti interni si aprono in una nuova scheda.
    #[test]
    fn keep_page_rule() {
        let origin = "https://pbx.example.it:8443";
        let in_call = PhoneState::InCall {
            number: "101".to_string(),
            name: String::new(),
            answered_at_ms: 0.0,
            muted: false,
        };
        let incoming = PhoneState::Incoming {
            number: "101".to_string(),
            name: String::new(),
        };
        let outgoing = PhoneState::Outgoing {
            number: "101".to_string(),
        };
        for state in [&in_call, &incoming, &outgoing] {
            for href in [
                "/acme/admin/me/phone",
                "https://pbx.example.it:8443/acme/",
                "https://pbx.example.it:8443",
            ] {
                assert!(keep_page(state, href, None, origin), "{state:?} {href}");
                assert!(keep_page(state, href, Some(""), origin), "{href}");
                assert!(keep_page(state, href, Some("_self"), origin), "{href}");
            }
            // Esterni, ancore, altri schemi e collegamenti con un'altra
            // destinazione: nessun intervento.
            for href in [
                "https://example.com/acme/",
                "https://pbx.example.it:8443.evil.com/",
                "//example.com/x",
                "#chiamate",
                "mailto:a@example.com",
                "tel:101",
                "javascript:void(0)",
                "",
            ] {
                assert!(!keep_page(state, href, None, origin), "{href}");
            }
            assert!(!keep_page(state, "/acme/", Some("_blank"), origin));
        }
        for state in [
            PhoneState::Ready,
            PhoneState::Off,
            PhoneState::Connecting,
            PhoneState::Error(PhoneError::Broken),
        ] {
            assert!(!keep_page(&state, "/acme/", None, origin), "{state:?}");
        }
    }

    /// Revisione del Task 2, Important 1: dopo una chiusura di politica o
    /// un 4410 lo stato finale va alle schede specchio, quindi va pubblicato
    /// mentre la scheda tiene ancora il lock. Dopo un 4410 lo pubblica e
    /// rilascia il lock la rilettura (`shutdown`).
    #[test]
    fn fail_steps_publish_before_release() {
        use FailStep::*;
        for code in [Some(4403), Some(4409), Some(1008)] {
            assert_eq!(
                fail_steps(code),
                [StopHandle, TurnOff, Publish, ReleaseLock],
                "{code:?}"
            );
        }
        // Registrazione rifiutata (o una chiusura di rete in `failed`):
        // la chiave resta «on».
        for code in [None, Some(1006)] {
            assert_eq!(
                fail_steps(code),
                [StopHandle, Publish, ReleaseLock],
                "{code:?}"
            );
        }
        assert_eq!(
            fail_steps(Some(4410)),
            [StopHandle, TurnOff, Publish, Recheck]
        );
        assert_eq!(fail_steps(Some(4401)), [StopHandle, Login]);
        for code in [None, Some(4403), Some(4409), Some(4410), Some(1008)] {
            let steps = fail_steps(code);
            let publish = steps.iter().position(|step| *step == Publish);
            assert!(publish.is_some(), "{code:?}: stato mai pubblicato");
            if let Some(release) = steps.iter().position(|step| *step == ReleaseLock) {
                assert!(publish < Some(release), "{code:?}: lock rilasciato prima");
            }
        }
    }

    /// Revisione finale, I-2: un microfono negato o mancante su «Rispondi» o
    /// «Chiama» ferma lo strato (nessun nuovo `INVITE` squilla senza
    /// comandi) e pubblica l'errore; il lock resta, così «Riprova» riparte
    /// da `start_phone`.
    #[test]
    fn mic_error_stops_handle_keeps_lock() {
        use FailStep::*;
        for mic in [MicState::Denied, MicState::Missing] {
            assert_eq!(mic_steps(mic), [StopHandle, Publish], "{mic:?}");
        }
        assert_eq!(mic_steps(MicState::Granted), []);
        // L'errore esce anche da una chiamata aperta.
        let incoming = PhoneState::Incoming {
            number: "101".to_string(),
            name: String::new(),
        };
        let outgoing = PhoneState::Outgoing {
            number: "0612345".to_string(),
        };
        for state in [&incoming, &outgoing, &PhoneState::Ready] {
            assert_eq!(
                reduce(state, &event(r#"{"type":"mic","state":"missing"}"#)),
                PhoneState::Error(PhoneError::MicMissing),
                "{state:?}"
            );
        }
    }

    /// Revisione finale, minor 4 e M-3: la regola del §15.4 e di PF1 per
    /// ogni «Chiama» della Web CTI.
    #[test]
    fn route_rule() {
        let ready = PhoneState::Ready;
        assert_eq!(
            route(&ready, " 06 123-45 "),
            Route::Browser("0612345".to_string())
        );
        assert_eq!(
            route(&ready, "+39 333"),
            Route::Browser("+39333".to_string())
        );
        assert_eq!(route(&ready, "abc"), Route::Invalid);
        for busy in [
            PhoneState::Incoming {
                number: "101".to_string(),
                name: String::new(),
            },
            PhoneState::Outgoing {
                number: "101".to_string(),
            },
            PhoneState::InCall {
                number: "101".to_string(),
                name: String::new(),
                answered_at_ms: 0.0,
                muted: false,
            },
        ] {
            assert_eq!(route(&busy, "0612345"), Route::Busy, "{busy:?}");
            assert_eq!(route(&busy, "abc"), Route::Busy, "{busy:?}");
        }
        for other in [
            PhoneState::Off,
            PhoneState::Connecting,
            PhoneState::Unsupported,
            PhoneState::Unavailable(WebPhoneUnavailable::NotEnabled),
            PhoneState::Error(PhoneError::MicDenied),
        ] {
            assert_eq!(route(&other, "0612345"), Route::Server, "{other:?}");
            assert_eq!(route(&other, "abc"), Route::Server, "{other:?}");
        }
    }

    /// Revisione finale, I-3: la scheda con il telefono che si chiude manda
    /// `Off` alle specchio, che smettono di esserlo; una specchio notifica
    /// «Chiamata avviata dal browser.» solo all'eco di `Outgoing`.
    #[test]
    fn mirror_pagehide_and_call_echo() {
        assert_eq!(
            pagehide_message(true),
            Some(ChannelMessage::State {
                state: PhoneState::Off
            })
        );
        assert_eq!(pagehide_message(false), None);
        for state in [
            PhoneState::Off,
            PhoneState::Unsupported,
            PhoneState::Unavailable(WebPhoneUnavailable::Network),
        ] {
            assert!(!mirrors(&state), "{state:?}");
        }
        for state in [
            PhoneState::Ready,
            PhoneState::Connecting,
            PhoneState::Error(PhoneError::Replaced),
        ] {
            assert!(mirrors(&state), "{state:?}");
        }
        let outgoing = |number: &str| PhoneState::Outgoing {
            number: number.to_string(),
        };
        assert_eq!(call_echo("0612345", &outgoing("0612345")), Echo::Started);
        assert_eq!(call_echo("0612345", &PhoneState::Ready), Echo::Wait);
        for state in [
            outgoing("999"),
            PhoneState::Off,
            PhoneState::Connecting,
            PhoneState::Incoming {
                number: "101".to_string(),
                name: String::new(),
            },
            PhoneState::Error(PhoneError::Broken),
        ] {
            assert_eq!(call_echo("0612345", &state), Echo::Gone, "{state:?}");
        }
    }

    /// Revisione finale, M-2 e minor 2: la risposta di `ui_webrtc_config`
    /// all'accensione e alla rilettura dopo una chiusura.
    #[test]
    fn config_answer_states() {
        use crate::server::{ACCESS_DENIED, ManageError, SESSION_MISSING, WebPhoneSetup};
        let setup = WebPhoneConfigView::Ok(WebPhoneSetup {
            ws_path: "/acme/cti/sip".to_string(),
            user: "acme-166.web".to_string(),
            extension: "166".to_string(),
            display_name: "Mario".to_string(),
            register_expires: 120,
            user_id: "u1".to_string(),
        });
        let network = WebPhoneUnavailable::Network;
        let answers = [
            (Ok(setup), ConfigAnswer::Setup),
            (
                Ok(WebPhoneConfigView::Unavailable { reason: network }),
                ConfigAnswer::Unavailable(network),
            ),
            (
                Err(ManageError::general(SESSION_MISSING)),
                ConfigAnswer::Login,
            ),
            (
                Err(ManageError::general(ACCESS_DENIED)),
                ConfigAnswer::Denied,
            ),
            (
                Err(ManageError::general("errore di rete")),
                ConfigAnswer::Failed,
            ),
        ];
        for (result, expected) in &answers {
            assert_eq!(config_answer(result), *expected, "{result:?}");
        }
        // «Attiva» senza dati: il motivo, mai «Attiva» di nuovo senza testo.
        for (answer, expected) in [
            (
                ConfigAnswer::Unavailable(network),
                PhoneState::Unavailable(network),
            ),
            (
                ConfigAnswer::Denied,
                PhoneState::Error(PhoneError::Forbidden),
            ),
            (ConfigAnswer::Login, PhoneState::Off),
            (ConfigAnswer::Failed, PhoneState::Error(PhoneError::Failed)),
        ] {
            assert_eq!(activate_miss(&answer), expected, "{answer:?}");
        }
        // Rilettura: dopo un 4410 (`gone`) mai il segnaposto `NotEnabled`.
        for gone in [false, true] {
            assert_eq!(
                recheck_state(&ConfigAnswer::Login, gone),
                Some(PhoneState::Off)
            );
            assert_eq!(
                recheck_state(&ConfigAnswer::Denied, gone),
                Some(PhoneState::Error(PhoneError::Forbidden))
            );
            assert_eq!(
                recheck_state(&ConfigAnswer::Unavailable(network), gone),
                Some(PhoneState::Error(PhoneError::DeviceGone(network)))
            );
        }
        for answer in [ConfigAnswer::Setup, ConfigAnswer::Failed] {
            assert_eq!(recheck_state(&answer, false), None, "{answer:?}");
            assert_eq!(
                recheck_state(&answer, true),
                Some(PhoneState::Error(PhoneError::Failed)),
                "{answer:?}"
            );
        }
    }

    #[test]
    fn incoming_title_text() {
        assert_eq!(
            incoming_title("3331234567"),
            "Chiamata in arrivo · 3331234567"
        );
    }

    /// I file vendorizzati in `assets/webphone/`: versione, `package.json`,
    /// somme, host e importazioni dinamiche del bundle.
    #[test]
    fn jssip_vendored_files() {
        let dir = assets();
        let version = std::fs::read_to_string(dir.join("VERSION")).unwrap();
        assert_eq!(version.trim(), JSSIP_VERSION);
        assert_eq!(
            JSSIP_SCRIPT,
            format!("/webphone/jssip-{JSSIP_VERSION}.min.js")
        );

        let package = std::fs::read_to_string(dir.join("package.json")).unwrap();
        let package: serde_json::Value = serde_json::from_str(&package).unwrap();
        assert_eq!(package["name"], "jssip");
        assert_eq!(package["version"], JSSIP_VERSION);
        assert_eq!(package["license"], "MIT");

        let sums = std::fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
        let mut named = BTreeSet::new();
        for line in sums.lines().filter(|line| !line.trim().is_empty()) {
            let (sum, name) = line.split_once("  ").unwrap();
            let file = std::fs::read(dir.join(name)).unwrap();
            assert_eq!(sum, hex(&Sha256::digest(&file)), "{name}");
            named.insert(name.to_string());
        }
        let bundle_name = format!("jssip-{JSSIP_VERSION}.min.js");
        for name in [bundle_name.as_str(), "LICENSE-jssip", "package.json"] {
            assert!(named.contains(name), "{name} manca in SHA256SUMS");
        }

        let bundle = std::fs::read(dir.join(&bundle_name)).unwrap();
        let header = String::from_utf8_lossy(&bundle[..512]).into_owned();
        assert!(
            header.contains(&format!("JsSIP v{JSSIP_VERSION}")),
            "{header}"
        );
        assert!(header.contains("License: MIT"), "{header}");
        assert!(
            !bundle.windows(7).any(|window| window == b"import("),
            "importazione dinamica nel bundle"
        );

        let listed: BTreeSet<String> = std::fs::read_to_string(dir.join("EXTERNAL_HOSTS"))
            .unwrap()
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
            .map(|line| {
                let (host, reason) = line.split_once(' ').unwrap_or((line, ""));
                assert!(!reason.trim().is_empty(), "{host} senza motivo");
                host.to_string()
            })
            .collect();
        let found = bundle_hosts(&bundle);
        assert!(!found.is_empty());
        let missing: Vec<&String> = found.difference(&listed).collect();
        assert!(
            missing.is_empty(),
            "host del bundle fuori elenco: {missing:?}"
        );
    }

    /// Host di ogni `http(s)://<host>` del bundle (stessa estrazione dello
    /// script di vendoring).
    fn bundle_hosts(bundle: &[u8]) -> BTreeSet<String> {
        let mut hosts = BTreeSet::new();
        for scheme in [&b"http://"[..], &b"https://"[..]] {
            let mut at = 0;
            while let Some(found) = bundle[at..]
                .windows(scheme.len())
                .position(|window| window == scheme)
            {
                let start = at + found + scheme.len();
                let end = bundle[start..]
                    .iter()
                    .position(|c| !(c.is_ascii_alphanumeric() || *c == b'.' || *c == b'-'))
                    .map_or(bundle.len(), |len| start + len);
                if end > start {
                    hosts.insert(String::from_utf8_lossy(&bundle[start..end]).into_owned());
                }
                at = start;
            }
        }
        hosts
    }
}
