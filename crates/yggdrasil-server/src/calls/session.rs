//! Macchina a stati pura di una chiamata in Stasis (spec §8.2 del pezzo 4,
//! §7, §8 e §11.2 del pezzo 5): riceve gli ingressi ([`Input`]) dal
//! dispatcher e dal runner e restituisce le azioni ([`Action`]) da eseguire
//! con ARI, in ordine. Nessun I/O e nessun orologio: le risposte di ARI
//! tornano come ingressi.
//!
//! Stati ([`State`]): `Guarding` (guardia da annullare) → `Checking`
//! (tenant da controllare) → `Ringing` (bridge e gamba richiesti, la gamba
//! squilla) → `Talking`; più `Resulting` (esito da applicare), `Abandoned` e
//! `Closed`. Il `Bridging` della spec coincide con `Ringing`: la macchina non
//! vede la fine delle richieste di bridge e gamba, e un `AriFailed` arriva
//! solo da quelle finché la gamba non risponde o esce.
//!
//! Comandi (pezzo 5, ADR-0006): il click-to-call parte da `Idle` con
//! [`Input::Originate`] e passa da `Originating` (squilla l'interno) a
//! `Ringing` (squilla la destinazione) e `Talking`, senza guardia, esito né
//! `continue`. Dopo la risposta la chiamata ha due lati simmetrici
//! ([`Side`]): `Caller` (chi chiama del pezzo 4, o il `;1` d'anello del
//! click-to-call) e `Leg` (la gamba). `Talking` tiene l'attesa facoltativa
//! (il lato opposto a chi l'ha chiesta è nel bridge `holding`);
//! `Consulting` è il trasferimento assistito (il trasferito in attesa, la
//! consultazione nel bridge principale accanto a chi trasferisce);
//! `Transferring` è il trasferimento cieco (o l'assistito completato) con la
//! consultazione che squilla. Un trasferimento sostituisce il canale di un
//! lato, non il suo nome. I canali che la sessione ha chiuso o lasciato
//! andare (chi ha trasferito, la consultazione annullata) sono «in uscita»:
//! la loro fine non chiude nulla.
//!
//! La sessione non conosce gli interni: i marcatori portano `party` e
//! `from` vuoti e la consultazione un context senza il numero di chi agisce;
//! il runner li riempie con l'interno risolto ([`Action::with_actor`]).
//!
//! # Contratto del runner
//!
//! Le azioni di un ingresso sono di due classi:
//! - **passi**: le azioni semplici, eseguite in ordine; ognuna condiziona le
//!   successive, quindi alla prima che fallisce il runner si ferma e manda
//!   [`Input::AriFailed`];
//! - **lotti di chiusura** ([`Action::Close`]): il runner esegue sempre tutte
//!   le azioni del lotto, in ordine, anche se alcune falliscono; annota gli
//!   errori nel log e non manda `AriFailed`. Un lotto è l'ultima cosa che la
//!   sessione chiede in quello stato (pulizie, ripiego, esito): un errore a
//!   metà non deve saltare il `DestroyBridge` o il `Continue` che seguono.
//!   Il fallimento di un lotto non ferma i passi che lo seguono nello
//!   stesso ingresso. I lotti non si annidano.
//!
//! `Hangup` e `DestroyBridge` di una risorsa mai creata o già sparita non
//! fanno danni (ARI risponde 404, tollerato).
//!
//! `ClearGuard`: solo un 404 o un 409 (canale già uscito per la guardia,
//! prova V2) vale [`Input::GuardFailed`]. Un timeout, un errore di rete o un
//! 5xx vale `AriFailed`: la scrittura potrebbe essere arrivata e il canale
//! essere ancora in Stasis senza guardia, quindi la sessione tenta il
//! ripiego (`Continue`); se il canale era già uscito, il `Continue` fallisce
//! senza danni. Il runner non deve ritentare `ClearGuard`.
//!
//! Comandi: i passi di un comando finiscono sempre con [`Action::Reply`];
//! se un passo fallisce, l'`AriFailed` che segue riporta la sessione allo
//! stato di prima (il lato spostato torna nel bridge principale, la
//! consultazione si chiude) e risponde [`CommandError::Unavailable`]; se
//! anche il ritorno fallisce, o se il comando aveva già chiuso una parte
//! (cieco, completamento), la chiamata si chiude con un lotto: meglio una
//! chiamata chiusa che una parte isolata per sempre. Ogni comando riceve
//! una sola risposta. Le azioni di contorno (tono, musica da fermare,
//! marcatore del click-to-call) sono lotti: un loro errore non tocca la
//! chiamata.

use std::collections::BTreeMap;
use yggdrasil_ari::{AppCreate, AppOriginate};
use yggdrasil_telephony::config_gen::{
    C2C_RING_TIMEOUT_S, C2C_TO_VAR, CALLS_APP, DIAL_CAUSE_VAR, MARKER_API_HOLD, MARKER_API_RESUME,
    MARKER_API_TRANSFER, MARKER_CLICK_TO_CALL, SC_HANDLED_VAR, c2c_ring_context, cmdas_context,
    cmdtr_context, dial_leg_context,
};

/// Primo argomento di `Stasis()` per chi chiama.
pub const DIAL_ARG: &str = "dial";
/// Primo argomento di `Stasis()` per la gamba.
pub const LEG_ARG: &str = "leg";
/// Primo argomento di `Stasis()` per la gamba d'anello del click-to-call.
pub const C2C_ARG: &str = "c2c";
/// Prefisso dell'id della gamba d'anello del click-to-call: `ygg-c2c-{k}`.
pub const C2C_PREFIX: &str = "ygg-c2c-";
/// Tipo del bridge della chiamata.
pub const BRIDGE_TYPE: &str = "mixing";
/// Tipo del bridge d'attesa.
pub const HOLD_BRIDGE_TYPE: &str = "holding";
/// Formati delle gambe dei comandi (gamba d'anello, gamba verso la
/// destinazione del click-to-call, consultazione): i codec degli endpoint
/// generati. Senza, un `Local` nasce in `slin192` e la voce passa
/// ricampionata e attenuata (prova V1 del pezzo 5).
pub const COMMAND_FORMATS: &str = "alaw,ulaw";
/// Tono di chiamata suonato dal server su un lato già risposto mentre la
/// gamba squilla: lo squillo italiano scritto per esteso, che non dipende da
/// `indications.conf` (prova V2 del pezzo 5).
pub const RING_TONE: &str = "tone:425/1000,0/4000";
/// Variabili dei marcatori dei comandi (spec §10.1).
pub const EXTENSION_VAR: &str = "extension";
pub const PARTY_VAR: &str = "party";
pub const FROM_VAR: &str = "from";
pub const MODE_VAR: &str = "mode";
/// Variabile del `Dial` letta dal dialplan dopo la subroutine.
pub const DIALSTATUS_VAR: &str = "DIALSTATUS";
/// `DIALSTATUS` di una gamba che aveva risposto: la conversazione è finita e
/// chi chiama si chiude, come dopo il `Dial()` classico senza `g`.
pub const ANSWER_STATUS: &str = "ANSWER";
/// `DIALSTATUS` scritto quando l'esito della gamba manca o è illeggibile.
pub const UNREADABLE_STATUS: &str = "CHANUNAVAIL";
/// Esito della gamba su chi chiama: `SHARED(YGG_SC_RESULT)`, letto dopo la
/// gamba e azzerato a ogni ingresso.
pub const RESULT_VAR: &str = "SHARED(YGG_SC_RESULT)";
/// `YGG_DIALCAUSE` scritto quando l'esito della gamba manca o è illeggibile:
/// vuota, perché su Asterisk 22.11 `Hangup(0)` scrive un avviso nel log e
/// chiude comunque con 16, mentre `Hangup()` con la variabile vuota chiude
/// con 16 senza avviso (ruling del coordinatore, Task 2).
pub const UNREADABLE_CAUSE: &str = "";

/// Esito scritto su chi chiama alla risposta della gamba.
pub const ANSWERED_RESULT: &str = "ANSWER,16";

/// Lotto che scrive [`ANSWERED_RESULT`] in `SHARED(YGG_SC_RESULT)` di chi
/// chiama. Se la chiamata finisce senza che il `;2` scriva il suo esito (il
/// chiamato trasferisce alla cieca e il trasferito finisce mentre il server
/// è giù), la riconciliazione trova `ANSWER` e chiude chi chiama invece di
/// richiamare la destinazione. In un lotto: se fallisce non c'è ripiego.
pub fn answered_result() -> Action {
    Action::Close(vec![Action::SetVar {
        name: RESULT_VAR,
        value: ANSWERED_RESULT.to_string(),
    }])
}

/// Id del bridge della chiamata: `ygg-call-{uniqueid}`.
pub fn bridge_id(uniqueid: &str) -> String {
    format!("ygg-call-{uniqueid}")
}

/// Id del bridge d'attesa: `ygg-hold-{uniqueid}`.
pub fn hold_bridge_id(uniqueid: &str) -> String {
    format!("ygg-hold-{uniqueid}")
}

/// Id del `;1` della gamba: `ygg-leg-{uniqueid}`.
pub fn leg_id(uniqueid: &str) -> String {
    format!("ygg-leg-{uniqueid}")
}

/// Id della gamba d'anello del click-to-call: `ygg-c2c-{k}`.
pub fn c2c_id(k: &str) -> String {
    format!("{C2C_PREFIX}{k}")
}

/// Id della `j`-esima consultazione della chiamata: `ygg-cns-{uniqueid}-{j}`.
pub fn consult_id(uniqueid: &str, j: u32) -> String {
    format!("ygg-cns-{uniqueid}-{j}")
}

/// Richiesta `POST /channels/create` della gamba di chi chiama (`caller_id`,
/// id del suo canale, e `uniqueid`) nel tenant `slug`: `Local` verso
/// `tenant-{slug}-sys_dleg` con exten l'`uniqueid`, argomenti `leg,{slug}`,
/// figlia di chi chiama (stesso `linkedid`).
pub fn leg_request(slug: &str, caller_id: &str, uniqueid: &str) -> AppCreate {
    let leg = leg_id(uniqueid);
    AppCreate {
        endpoint: format!("Local/{uniqueid}@{}/n", dial_leg_context(slug)),
        app: CALLS_APP.to_string(),
        app_args: vec![LEG_ARG.to_string(), slug.to_string()],
        other_channel_id: format!("{leg}-2"),
        channel_id: leg,
        originator: Some(caller_id.to_string()),
        formats: None,
    }
}

/// Originate della gamba d'anello del click-to-call (spec §7.1 passo 2):
/// `Local/{extension}@tenant-{slug}-sys_c2cring/n` con id `ygg-c2c-{k}` e
/// `-2`, argomenti `c2c,{slug}`, CallerID il numero da chiamare (il
/// telefono dell'interno vede chi sta per chiamare), squillo di
/// [`C2C_RING_TIMEOUT_S`] secondi e `_YGG_C2C_TO` ereditato dal solo `;2`.
pub fn c2c_request(slug: &str, extension: &str, to: &str, k: &str) -> AppOriginate {
    let id = c2c_id(k);
    AppOriginate {
        endpoint: format!("Local/{extension}@{}/n", c2c_ring_context(slug)),
        app: CALLS_APP.to_string(),
        app_args: vec![C2C_ARG.to_string(), slug.to_string()],
        other_channel_id: Some(format!("{id}-2")),
        channel_id: Some(id),
        originator: None,
        caller_id: Some(to.to_string()),
        formats: Some(COMMAND_FORMATS.to_string()),
        timeout_s: C2C_RING_TIMEOUT_S,
        variables: BTreeMap::from([(format!("_{C2C_TO_VAR}"), to.to_string())]),
    }
}

/// Gamba del click-to-call verso `to`, chiamata come l'interno `extension`
/// (spec §7.1 passo 5): `Local/{to}@tenant-{slug}-sys_cmdas_{extension}/n`,
/// id `ygg-leg-{id}` e `-2`, figlia della gamba d'anello `id`.
pub fn c2c_leg_request(slug: &str, extension: &str, to: &str, id: &str) -> AppCreate {
    let leg = leg_id(id);
    AppCreate {
        endpoint: format!("Local/{to}@{}/n", cmdas_context(slug, extension)),
        app: CALLS_APP.to_string(),
        app_args: vec![LEG_ARG.to_string(), slug.to_string()],
        other_channel_id: format!("{leg}-2"),
        channel_id: leg,
        originator: Some(id.to_string()),
        // Con `originator` il formato è già ereditato: Asterisk rifiuta con
        // 400 `originator` e `formats` insieme.
        formats: None,
    }
}

/// Consultazione `j` della chiamata `uniqueid` verso `to`, per conto
/// dell'interno `actor` (spec §8.3 e §8.4): `sys_cmdtr_{actor}` per il
/// cieco, `sys_cmdas_{actor}` per l'assistito; figlia di `originator`.
/// La sessione la chiede con `actor` vuoto e il runner lo riempie
/// ([`Action::with_actor`]).
pub fn consult_request(
    slug: &str,
    actor: &str,
    to: &str,
    uniqueid: &str,
    j: u32,
    mode: TransferMode,
    originator: &str,
) -> AppCreate {
    let context = match mode {
        TransferMode::Blind => cmdtr_context(slug, actor),
        TransferMode::Attended => cmdas_context(slug, actor),
    };
    let id = consult_id(uniqueid, j);
    AppCreate {
        endpoint: format!("Local/{to}@{context}/n"),
        app: CALLS_APP.to_string(),
        app_args: vec![LEG_ARG.to_string(), slug.to_string()],
        other_channel_id: format!("{id}-2"),
        channel_id: id,
        originator: Some(originator.to_string()),
        // Vedi `c2c_leg_request`: con `originator` niente `formats`.
        formats: None,
    }
}

/// Valore di `YGG_DIALCAUSE` per la causa `cause` dell'esito: `0` diventa
/// vuota, come fa il dialplan dopo il `Dial()` classico, perché su Asterisk
/// 22.11 `Hangup(0)` scrive un avviso e chiude comunque con 16, mentre
/// `Hangup()` con la variabile vuota chiude con 16 senza avviso.
pub fn dial_cause(cause: &str) -> String {
    if cause == "0" {
        String::new()
    } else {
        cause.to_string()
    }
}

/// Esito `<DIALSTATUS>,<HANGUPCAUSE>` letto da `SHARED(YGG_SC_RESULT)`.
/// `None` se il valore è vuoto, se manca la virgola o se una delle due parti
/// non ha la forma attesa (stato in maiuscole, causa numerica): il server
/// scrive in `DIALSTATUS` solo valori che il `Dial()` stesso scriverebbe.
pub fn parse_result(raw: &str) -> Option<(String, String)> {
    let (status, cause) = raw.trim().split_once(',')?;
    let status_ok = !status.is_empty() && status.bytes().all(|b| b.is_ascii_uppercase());
    let cause_ok = !cause.is_empty() && cause.bytes().all(|b| b.is_ascii_digit());
    (status_ok && cause_ok).then(|| (status.to_string(), cause.to_string()))
}

/// Lato del bridge principale dopo la risposta. Un trasferimento cambia il
/// canale di un lato, non il suo nome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Chi chiama del pezzo 4, o il `;1` d'anello del click-to-call.
    Caller,
    /// La gamba (del pezzo 4 o verso la destinazione del click-to-call).
    Leg,
}

impl Side {
    pub fn other(self) -> Side {
        match self {
            Side::Caller => Side::Leg,
            Side::Leg => Side::Caller,
        }
    }
}

/// Modo di un trasferimento.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferMode {
    Blind,
    Attended,
}

impl TransferMode {
    /// Valore di `mode` nel marcatore `api_transfer`.
    pub fn as_str(self) -> &'static str {
        match self {
            TransferMode::Blind => "blind",
            TransferMode::Attended => "attended",
        }
    }
}

/// Comando su una chiamata (spec §8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Hold,
    Resume,
    Transfer { to: String, mode: TransferMode },
    Complete,
    Cancel,
    Hangup,
}

/// Rifiuto di un comando (spec §9.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandError {
    NotAnswered,
    NotAParty,
    AlreadyHeld,
    NotHeld,
    TransferInProgress,
    NoTransfer,
    Unavailable,
    /// Nessuna chiamata con quell'`id` nel tenant (la sessione non lo
    /// emette: lo dà il dispatcher).
    NotFound,
}

impl CommandError {
    /// `code` dell'errore della v1.
    pub fn code(self) -> &'static str {
        match self {
            CommandError::NotAnswered => "call_not_answered",
            CommandError::NotAParty => "not_a_party",
            CommandError::AlreadyHeld => "already_held",
            CommandError::NotHeld => "not_held",
            CommandError::TransferInProgress => "transfer_in_progress",
            CommandError::NoTransfer => "no_transfer",
            CommandError::Unavailable => "call_control_unavailable",
            CommandError::NotFound => "not_found",
        }
    }
}

/// Stato di una chiamata per i comandi (`CallRegistry.state`, spec §9.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlState {
    Ringing,
    Talking,
    Consulting,
    Transferring,
}

/// Ingressi della sessione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// `StasisStart` di un canale in `yggdrasil-calls`: `caller` è l'id del
    /// canale, `args` gli argomenti di `Stasis()`.
    Start {
        caller: String,
        uniqueid: String,
        args: Vec<String>,
    },
    /// `TIMEOUT(absolute)=0` scritto (204).
    GuardCleared,
    /// `TIMEOUT(absolute)=0` rifiutato (404, 409): il canale è già uscito.
    GuardFailed,
    /// Esito del controllo del tenant (`active`: esiste e non è sospeso).
    TenantChecked { active: bool },
    /// Un'azione ARI della sessione è fallita.
    AriFailed,
    /// La gamba ha risposto.
    LegAnswered,
    /// La gamba è uscita (`ChannelDestroyed` o `StasisEnd`).
    LegDestroyed,
    /// Chi chiama è uscito (`ChannelDestroyed` o `StasisEnd`).
    CallerDestroyed,
    /// Esito della gamba letto da chi chiama ([`parse_result`]); `None` se
    /// manca o è illeggibile.
    Result(Option<(String, String)>),
    /// `StasisStart` di `channel` con `replace_channel` = `replaced`: un
    /// trasferimento ha messo `channel` nel bridge al posto di `replaced`.
    Transfer { channel: String, replaced: String },
    /// Click-to-call dell'interno `extension` verso `to` nel tenant `slug`,
    /// con id `ygg-c2c-{k}` già legato alla sessione dal dispatcher.
    Originate {
        slug: String,
        extension: String,
        to: String,
        id: String,
    },
    /// L'originate della gamba d'anello è stato rifiutato.
    OriginateFailed,
    /// `StasisStart` del `;1` d'anello: l'interno ha risposto.
    C2cAnswered,
    /// Comando per conto dell'interno sul lato `side`, risolto dal runner
    /// (`None` per `Hangup`, `Complete` e `Cancel`, o se l'interno non è una
    /// parte). Il runner scarta prima un comando scaduto.
    Command {
        command: Command,
        side: Option<Side>,
    },
    /// Fine di un canale della sessione ([`CallSession::end_of`]).
    PartyGone { channel: String },
    /// La consultazione ha risposto.
    ConsultAnswered,
    /// Evento `Dial` con `dialstatus` `PROGRESS` o `ANSWER` del `;1` di una
    /// gamba o consultazione: il tono del server si ferma.
    LegProgress { channel: String },
    /// Risposta di [`Action::Proceed`]: il primo passo di un comando è
    /// riuscito e la sessione chiede il resto.
    Proceed,
}

/// Azioni da eseguire con ARI, in ordine. Quelle senza canale riguardano
/// chi chiama ([`CallSession::caller`]), la gamba ([`CallSession::leg`]),
/// la consultazione ([`CallSession::consultation`]), il bridge
/// ([`CallSession::bridge`]) o il bridge d'attesa
/// ([`CallSession::hold_bridge`]) della sessione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Scrive `TIMEOUT(absolute)=0` su chi chiama.
    ClearGuard,
    /// Controlla che il tenant `slug` sia attivo.
    CheckTenant { slug: String },
    /// Crea il bridge [`BRIDGE_TYPE`] `id`.
    CreateBridge { id: String },
    /// Aggiunge `channel` al bridge della chiamata.
    AddToBridge { channel: String },
    /// Crea la gamba.
    CreateLeg(AppCreate),
    /// `dial` della gamba con chi chiama come `caller`, senza `timeout`.
    DialLeg,
    /// Risponde a chi chiama (idempotente: 204 anche se già risposto). Il
    /// runner ne ignora il fallimento (solo un avviso nel log) e prosegue con
    /// `UpdateRegistry`: dopo la risposta della gamba Asterisk ha già
    /// risposto a chi chiama, e in `Talking` la sessione ignora comunque
    /// `AriFailed`.
    Answer,
    /// Registra la chiamata nel `CallRegistry`, non ancora risposta: una
    /// chiamata del pezzo 4 allo squillo della gamba, un click-to-call
    /// all'originate.
    Register,
    /// Aggiorna la chiamata nel `CallRegistry` (risposta, stato, attesa,
    /// consultazione, canali).
    UpdateRegistry,
    /// Toglie la chiamata dal `CallRegistry`.
    Unregister,
    /// Toglie `channel` dal bridge della chiamata. La sessione non la
    /// emette (distruggere il bridge basta); resta per la riconciliazione.
    RemoveFromBridge { channel: String },
    /// Distrugge il bridge della chiamata.
    DestroyBridge,
    /// Distrugge il bridge d'attesa.
    DestroyHoldBridge,
    /// Legge `SHARED(YGG_SC_RESULT)` da chi chiama e risponde con
    /// [`Input::Result`].
    ReadResult,
    /// Scrive una variabile su chi chiama.
    SetVar { name: &'static str, value: String },
    /// Riporta chi chiama nel dialplan, alla priorità successiva.
    Continue,
    /// Chiude `channel` con il motivo `normal`.
    Hangup { channel: String },
    /// La sessione finisce senza altre azioni.
    Abandon,
    /// Originate della gamba d'anello del click-to-call. Un rifiuto vale
    /// [`Input::OriginateFailed`].
    Originate(AppOriginate),
    /// Sposta `channel` dal bridge principale al bridge d'attesa
    /// [`HOLD_BRIDGE_TYPE`], che il runner crea la prima volta.
    MoveToHold { channel: String },
    /// Riporta `channel` nel bridge principale dal bridge d'attesa (anche se
    /// non c'è più: dopo uno spostamento fallito a metà).
    MoveToMain { channel: String },
    /// Musica d'attesa sul bridge d'attesa.
    StartHoldMusic,
    /// Ferma la musica d'attesa: sempre prima di togliere l'ultimo canale
    /// dal bridge d'attesa (V3).
    StopHoldMusic,
    /// Marcatore `YggStep` (evento utente ARI) con `kind` e `vars`; `party`
    /// e `from` vuoti li mette il runner.
    Marker {
        kind: &'static str,
        vars: Vec<(&'static str, String)>,
    },
    /// Crea la consultazione (con il numero di chi agisce messo dal runner).
    CreateConsult(AppCreate),
    /// `dial` della consultazione con `caller` come chiamante.
    DialConsult { caller: String },
    /// Suona [`RING_TONE`] su `channel` mentre squilla `ringing`, con un id
    /// di playback della sessione; sempre prima del `dial` (V2).
    StartRingTone { channel: String, ringing: String },
    /// Ferma il tono della sessione.
    StopRingTone,
    /// Risponde al comando in corso.
    Reply(Result<(), CommandError>),
    /// Nessuna chiamata ARI: il runner risponde subito con
    /// [`Input::Proceed`]. Chiude i passi di un comando il cui primo passo
    /// (`Hangup` di chi trasferisce) va confermato prima di cambiare lo
    /// stato.
    Proceed,
    /// Lotto di chiusura: il runner esegue tutte le azioni, in ordine,
    /// anche se qualcuna fallisce, e non manda `AriFailed` (vedi il
    /// contratto del runner nella documentazione del modulo). Non contiene
    /// altri `Close`.
    Close(Vec<Action>),
}

impl Action {
    /// L'azione con l'interno `actor` che agisce: `party` e `from` vuoti
    /// dei marcatori e il context di una consultazione (`…_/n` →
    /// `…_{actor}/n`). Le altre azioni restano come sono.
    pub fn with_actor(self, actor: &str) -> Action {
        match self {
            Action::Marker { kind, vars } => Action::Marker {
                kind,
                vars: vars
                    .into_iter()
                    .map(|(name, value)| {
                        if (name == PARTY_VAR || name == FROM_VAR) && value.is_empty() {
                            (name, actor.to_string())
                        } else {
                            (name, value)
                        }
                    })
                    .collect(),
            },
            Action::Close(lot) => {
                Action::Close(lot.into_iter().map(|a| a.with_actor(actor)).collect())
            }
            Action::CreateConsult(mut request) => {
                if let Some(base) = request.endpoint.strip_suffix("_/n") {
                    request.endpoint = format!("{base}_{actor}/n");
                }
                Action::CreateConsult(request)
            }
            other => other,
        }
    }
}

/// Marcatore di un comando, in un lotto: un marcatore fallito (V4: 422 se
/// il canale sorgente non c'è più) non disfa un comando riuscito.
fn marker(kind: &'static str, vars: &[(&'static str, &str)]) -> Action {
    Action::Close(vec![Action::Marker {
        kind,
        vars: vars
            .iter()
            .map(|(name, value)| (*name, value.to_string()))
            .collect(),
    }])
}

fn reply(error: CommandError) -> Vec<Action> {
    vec![Action::Reply(Err(error))]
}

/// Stato della sessione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Nessuna chiamata (prima di `Start`, o `Start` della gamba).
    Idle,
    /// `TIMEOUT(absolute)=0` richiesto.
    Guarding,
    /// Tenant in controllo.
    Checking,
    /// Click-to-call: originate richiesto, squilla l'interno.
    Originating,
    /// Bridge e gamba richiesti; la gamba squilla.
    Ringing,
    /// La gamba ha risposto; un lato può essere in attesa.
    Talking,
    /// Trasferimento assistito: il trasferito in attesa, la consultazione
    /// accanto a chi trasferisce.
    Consulting,
    /// Trasferimento cieco (o assistito completato) con la consultazione che
    /// squilla.
    Transferring,
    /// La gamba è uscita senza risposta; esito da leggere.
    Resulting,
    /// Guardia scaduta: il canale è uscito da Stasis da solo.
    Abandoned,
    /// Chiamata finita (anche con il ripiego).
    Closed,
}

#[derive(Debug, Clone)]
struct ClickToCall {
    extension: String,
    to: String,
}

#[derive(Debug, Clone)]
struct Consultation {
    channel: String,
    answered: bool,
}

#[derive(Debug, Clone)]
struct RingTone {
    channel: String,
    ringing: String,
}

/// Cosa fare se un passo del comando appena chiesto fallisce.
#[derive(Debug, Clone, Copy)]
enum Recovery {
    /// Riportare il lato `held` nel bridge principale, chiudere la
    /// consultazione; `reply`: rispondere `Unavailable`; `announced`:
    /// l'`api_hold` è già stato mandato, il ritorno manda `api_resume`.
    Restore {
        held: Side,
        reply: bool,
        announced: bool,
    },
    /// Chiudere la chiamata.
    CloseAll { reply: bool },
    /// Chiudere la consultazione e lasciare l'attesa com'era (assistito
    /// partito da un'attesa già in corso).
    DropConsult,
    /// Niente da disfare: il primo passo è fallito e lo stato non è
    /// cambiato.
    Unchanged,
}

/// Resto di un comando, chiesto con [`Action::Proceed`].
#[derive(Debug, Clone)]
enum Pending {
    Blind { actor: Side, to: String },
    Complete,
}

/// Sessione di una chiamata: una per canale di chi chiama, o per
/// click-to-call.
#[derive(Debug, Clone)]
pub struct CallSession {
    state: State,
    caller: String,
    uniqueid: String,
    slug: String,
    /// Id del `;1` della gamba, una volta richiesta.
    leg: Option<String>,
    /// Interno e destinazione del click-to-call.
    c2c: Option<ClickToCall>,
    /// Lato che ha chiesto l'attesa: l'altro è nel bridge d'attesa.
    holder: Option<Side>,
    /// Il bridge d'attesa è stato richiesto almeno una volta.
    hold_created: bool,
    consult: Option<Consultation>,
    /// Consultazioni chieste finora (il `j` dell'ultima).
    consults: u32,
    /// Canali chiusi o lasciati andare dalla sessione: la loro fine è attesa.
    leaving: Vec<String>,
    tone: Option<RingTone>,
    /// Ripiego dei passi dell'ultimo ingresso; vale solo per l'`AriFailed`
    /// che li segue.
    recovery: Option<Recovery>,
    /// Resto del comando in corso, fino a [`Input::Proceed`].
    pending: Option<Pending>,
}

impl Default for CallSession {
    fn default() -> Self {
        Self::new()
    }
}

impl CallSession {
    pub fn new() -> Self {
        Self {
            state: State::Idle,
            caller: String::new(),
            uniqueid: String::new(),
            slug: String::new(),
            leg: None,
            c2c: None,
            holder: None,
            hold_created: false,
            consult: None,
            consults: 0,
            leaving: Vec::new(),
            tone: None,
            recovery: None,
            pending: None,
        }
    }

    /// Sessione ricostruita dalla riconciliazione (spec §8.4): un bridge
    /// `ygg-call-{uniqueid}` con due canali vivi e nessuna sessione.
    /// `Talking` se la gamba ha risposto (`answered`), altrimenti `Ringing`:
    /// la gamba squilla ancora e la mancata risposta deve dare l'esito a chi
    /// chiama.
    pub fn resumed(caller: &str, uniqueid: &str, slug: &str, leg: &str, answered: bool) -> Self {
        Self {
            state: if answered {
                State::Talking
            } else {
                State::Ringing
            },
            caller: caller.to_string(),
            uniqueid: uniqueid.to_string(),
            slug: slug.to_string(),
            leg: Some(leg.to_string()),
            ..Self::new()
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Stato per i comandi: `Ringing` fino alla risposta.
    pub fn control_state(&self) -> ControlState {
        match self.state {
            State::Talking => ControlState::Talking,
            State::Consulting => ControlState::Consulting,
            State::Transferring => ControlState::Transferring,
            _ => ControlState::Ringing,
        }
    }

    /// Lato che ha messo in attesa l'altro.
    pub fn held_by(&self) -> Option<Side> {
        self.holder
    }

    /// Ogni canale del server della sessione: la gamba, chi chiama (o chi lo
    /// ha sostituito) e la consultazione, senza i canali in uscita.
    pub fn channels(&self) -> Vec<String> {
        let mut channels: Vec<String> = Vec::new();
        let candidates = [
            self.leg.clone(),
            Some(self.caller.clone()),
            self.consult.as_ref().map(|c| c.channel.clone()),
        ];
        for channel in candidates.into_iter().flatten() {
            if !channel.is_empty() && !channels.contains(&channel) {
                channels.push(channel);
            }
        }
        channels
    }

    /// Id del canale di chi chiama; dopo un trasferimento, quello del canale
    /// che lo ha sostituito nel bridge.
    pub fn caller(&self) -> &str {
        &self.caller
    }

    /// Id del `;1` della gamba; vuoto prima della richiesta.
    pub fn leg(&self) -> &str {
        self.leg.as_deref().unwrap_or_default()
    }

    /// Id del `;1` della consultazione in corso; vuoto senza consultazione.
    pub fn consultation(&self) -> &str {
        self.consult
            .as_ref()
            .map(|c| c.channel.as_str())
            .unwrap_or_default()
    }

    /// La consultazione in corso ha risposto.
    pub fn consultation_answered(&self) -> bool {
        self.consult.as_ref().is_some_and(|c| c.answered)
    }

    /// Canale del lato `side`; vuoto per la gamba prima della richiesta.
    pub fn channel_of(&self, side: Side) -> String {
        self.side_channel(side)
    }

    /// Interno del click-to-call; `None` per una chiamata del pezzo 4.
    pub fn click_to_call(&self) -> Option<&str> {
        self.c2c.as_ref().map(|c| c.extension.as_str())
    }

    /// Id del bridge della chiamata; vuoto prima di `Start`.
    pub fn bridge(&self) -> String {
        if self.uniqueid.is_empty() {
            String::new()
        } else {
            bridge_id(&self.uniqueid)
        }
    }

    /// Id del bridge d'attesa; vuoto prima di `Start`.
    pub fn hold_bridge(&self) -> String {
        if self.uniqueid.is_empty() {
            String::new()
        } else {
            hold_bridge_id(&self.uniqueid)
        }
    }

    pub fn slug(&self) -> &str {
        &self.slug
    }

    /// `uniqueid` del canale di chi chiama all'ingresso in Stasis (l'id
    /// `ygg-c2c-{k}` per un click-to-call).
    pub fn uniqueid(&self) -> &str {
        &self.uniqueid
    }

    /// La sessione è finita e si può scartare.
    pub fn is_finished(&self) -> bool {
        matches!(self.state, State::Abandoned | State::Closed)
    }

    /// Ingresso che corrisponde alla fine di `channel`: `CallerDestroyed`
    /// per chi chiama (o chi lo ha sostituito), `LegDestroyed` per la gamba,
    /// `PartyGone` per la consultazione e per un canale in uscita, `None`
    /// per un altro canale, come quello sostituito da un trasferimento.
    pub fn end_of(&self, channel: &str) -> Option<Input> {
        if self.state == State::Idle || channel.is_empty() {
            return None;
        }
        if channel == self.caller {
            Some(Input::CallerDestroyed)
        } else if self.leg.as_deref() == Some(channel) {
            Some(Input::LegDestroyed)
        } else if self.consultation() == channel || self.leaving.iter().any(|c| c == channel) {
            Some(Input::PartyGone {
                channel: channel.to_string(),
            })
        } else {
            None
        }
    }

    /// Applica un ingresso e restituisce le azioni da eseguire, in ordine.
    /// Un ingresso che non vale nello stato corrente non fa nulla.
    pub fn on(&mut self, input: Input) -> Vec<Action> {
        let recovery = self.recovery.take();
        let pending = self.pending.take();
        if let (Input::AriFailed, Some(recovery)) = (&input, recovery) {
            return self.recover(recovery);
        }
        match (self.state, self.normalize(input)) {
            (
                State::Idle,
                Input::Start {
                    caller,
                    uniqueid,
                    args,
                },
            ) => self.start(caller, uniqueid, &args),
            (
                State::Idle,
                Input::Originate {
                    slug,
                    extension,
                    to,
                    id,
                },
            ) => self.originate(slug, extension, to, &id),
            (_, Input::Command { command, side }) => self.command(command, side),
            (_, Input::LegProgress { channel }) => self.progress(&channel),
            (_, Input::Proceed) => match pending {
                Some(Pending::Blind { actor, to }) => self.blind_rest(actor, &to),
                Some(Pending::Complete) => self.complete_rest(true),
                None => Vec::new(),
            },
            (State::Guarding, Input::GuardCleared) => self.guard_cleared(),
            (State::Guarding, Input::GuardFailed) => {
                self.state = State::Abandoned;
                vec![Action::Abandon]
            }
            // Esito della scrittura incerto (timeout, rete, 5xx): ripiego.
            (State::Guarding, Input::AriFailed) => self.fall_back(),
            (State::Checking, Input::TenantChecked { active: true }) => self.bridge_and_dial(),
            (State::Checking, Input::TenantChecked { active: false } | Input::AriFailed) => {
                self.fall_back()
            }
            (State::Guarding | State::Checking, Input::CallerDestroyed) => {
                self.state = State::Closed;
                Vec::new()
            }
            // Originate rifiutato o incerto: il `;1` si chiude se c'è.
            (State::Originating, Input::OriginateFailed | Input::AriFailed) => {
                self.state = State::Closed;
                vec![
                    Action::Close(vec![
                        Action::Hangup {
                            channel: self.caller.clone(),
                        },
                        Action::Unregister,
                    ]),
                    Action::Reply(Err(CommandError::Unavailable)),
                ]
            }
            (State::Originating, Input::C2cAnswered) => self.c2c_answered(),
            // Click-to-call: nessun `continue` per il `;1` d'anello.
            (State::Ringing, Input::AriFailed) if self.c2c.is_some() => vec![self.close_all()],
            (State::Ringing, Input::AriFailed) => {
                self.state = State::Closed;
                vec![Action::Close(vec![
                    self.hangup_leg(),
                    Action::DestroyBridge,
                    Action::Continue,
                ])]
            }
            (State::Ringing, Input::LegAnswered) if self.c2c.is_some() => {
                self.state = State::Talking;
                let mut actions = self.stop_tone();
                actions.push(Action::UpdateRegistry);
                actions
            }
            (State::Ringing, Input::LegAnswered) => {
                self.state = State::Talking;
                vec![Action::Answer, Action::UpdateRegistry, answered_result()]
            }
            // Click-to-call: la destinazione non ha risposto, si chiude
            // l'interno.
            (State::Ringing, Input::LegDestroyed) if self.c2c.is_some() => {
                let caller = self.caller.clone();
                self.close_with(caller)
            }
            (State::Ringing, Input::LegDestroyed) => {
                // Distruggere il bridge basta a toglierne chi chiama, che
                // resta nell'applicazione: niente `RemoveFromBridge`, che
                // con chi chiama già uscito darebbe un 404 da gestire. Il
                // lotto non ferma la lettura dell'esito.
                self.state = State::Resulting;
                vec![
                    Action::Close(vec![Action::DestroyBridge, Action::Unregister]),
                    Action::ReadResult,
                ]
            }
            (State::Ringing, Input::CallerDestroyed) => {
                let leg = self.leg().to_string();
                self.close_with(leg)
            }
            (State::Resulting, Input::Result(result)) => self.apply_result(result),
            (State::Resulting, Input::AriFailed) => self.apply_result(None),
            // La chiamata è già fuori dal registro: solo il bridge, nel caso
            // la distruzione di `LegDestroyed` sia fallita.
            (State::Resulting, Input::CallerDestroyed) => {
                self.state = State::Closed;
                vec![Action::Close(vec![Action::DestroyBridge])]
            }
            (State::Consulting, Input::ConsultAnswered) => {
                if let Some(consult) = self.consult.as_mut() {
                    consult.answered = true;
                }
                let mut actions = self.stop_tone();
                actions.push(Action::UpdateRegistry);
                actions
            }
            (State::Transferring, Input::ConsultAnswered) => {
                self.consult = None;
                self.state = State::Talking;
                let mut actions = self.stop_tone();
                actions.push(Action::UpdateRegistry);
                actions
            }
            (
                State::Originating | State::Talking | State::Consulting | State::Transferring,
                Input::PartyGone { channel },
            ) => self.gone(channel),
            (
                State::Talking | State::Consulting | State::Transferring,
                Input::Transfer { channel, replaced },
            ) => self.replace(channel, replaced),
            _ => Vec::new(),
        }
    }

    /// Dopo la risposta (e per il `;1` d'anello che squilla) le fini di chi
    /// chiama e della gamba valgono come quelle di un lato; prima, la fine
    /// di un lato vale come quella di chi chiama o della gamba del pezzo 4.
    fn normalize(&self, input: Input) -> Input {
        let by_channel = matches!(
            self.state,
            State::Originating | State::Talking | State::Consulting | State::Transferring
        );
        match input {
            Input::CallerDestroyed if by_channel => Input::PartyGone {
                channel: self.caller.clone(),
            },
            Input::LegDestroyed if by_channel && self.leg.is_some() => Input::PartyGone {
                channel: self.leg().to_string(),
            },
            Input::PartyGone { channel } if !by_channel => {
                if !channel.is_empty() && channel == self.caller {
                    Input::CallerDestroyed
                } else if self.leg.as_deref() == Some(channel.as_str()) {
                    Input::LegDestroyed
                } else {
                    Input::PartyGone { channel }
                }
            }
            other => other,
        }
    }

    fn start(&mut self, caller: String, uniqueid: String, args: &[String]) -> Vec<Action> {
        self.caller = caller;
        self.uniqueid = uniqueid;
        match args {
            [kind, slug] if kind == DIAL_ARG && !slug.is_empty() => {
                self.slug = slug.clone();
                self.state = State::Guarding;
                vec![Action::ClearGuard]
            }
            // La gamba non apre una sessione: il dispatcher l'ha legata alla
            // sessione di chi chiama prima di crearla.
            [kind, ..] if kind == LEG_ARG => {
                *self = Self::new();
                Vec::new()
            }
            _ => self.fall_back(),
        }
    }

    /// Guardia annullata: si azzera l'esito di un `Dial` precedente dello
    /// stesso canale (`SHARED(YGG_SC_RESULT)`, che il dialplan non azzera) e
    /// si controlla il tenant. Il controllo del canale `PJSIP/…`
    /// (`tenant_of`) è nel runner, insieme a quello del tenant attivo: il nome
    /// del canale non arriva con lo `StasisStart`. Se l'azzeramento fallisce,
    /// `AriFailed` in `Checking` dà il ripiego.
    fn guard_cleared(&mut self) -> Vec<Action> {
        self.state = State::Checking;
        vec![
            Action::SetVar {
                name: RESULT_VAR,
                value: String::new(),
            },
            Action::CheckTenant {
                slug: self.slug.clone(),
            },
        ]
    }

    /// Bridge, gamba e `dial`; la chiamata si registra allo squillo (non
    /// risposta), così si può riagganciare anche mentre squilla.
    fn bridge_and_dial(&mut self) -> Vec<Action> {
        let request = leg_request(&self.slug, &self.caller, &self.uniqueid);
        let leg = request.channel_id.clone();
        self.leg = Some(leg.clone());
        self.state = State::Ringing;
        vec![
            Action::CreateBridge { id: self.bridge() },
            Action::AddToBridge {
                channel: self.caller.clone(),
            },
            Action::CreateLeg(request),
            Action::AddToBridge { channel: leg },
            Action::DialLeg,
            Action::Register,
        ]
    }

    /// Click-to-call (spec §7.1 passi 2 e 3). Il marcatore è in un lotto:
    /// con un numero senza strada il `;1` sparisce subito e il marcatore
    /// fallisce (422), ma la chiamata resta avviata (V4).
    fn originate(&mut self, slug: String, extension: String, to: String, id: &str) -> Vec<Action> {
        let k = id.strip_prefix(C2C_PREFIX).unwrap_or(id);
        let request = c2c_request(&slug, &extension, &to, k);
        let channel = c2c_id(k);
        self.caller = channel.clone();
        self.uniqueid = channel;
        self.slug = slug;
        let marker = Action::Marker {
            kind: MARKER_CLICK_TO_CALL,
            vars: vec![(EXTENSION_VAR, extension.clone())],
        };
        self.c2c = Some(ClickToCall { extension, to });
        self.state = State::Originating;
        vec![
            Action::Originate(request),
            Action::Close(vec![marker]),
            Action::Register,
            Action::Reply(Ok(())),
        ]
    }

    /// L'interno ha risposto (spec §7.1 passo 5): bridge, gamba verso la
    /// destinazione e `dial`, con il tono sul `;1` prima del `dial` (V2).
    fn c2c_answered(&mut self) -> Vec<Action> {
        let Some(c2c) = self.c2c.clone() else {
            return Vec::new();
        };
        let request = c2c_leg_request(&self.slug, &c2c.extension, &c2c.to, &self.uniqueid);
        let leg = request.channel_id.clone();
        self.leg = Some(leg.clone());
        self.state = State::Ringing;
        let tone = self.start_tone(self.caller.clone(), leg.clone());
        vec![
            Action::CreateBridge { id: self.bridge() },
            Action::AddToBridge {
                channel: self.caller.clone(),
            },
            Action::CreateLeg(request),
            Action::AddToBridge { channel: leg },
            tone,
            Action::DialLeg,
        ]
    }

    /// Ripiego: `continue` senza `YGG_SC_HANDLED`, la subroutine fa il
    /// `Dial()` classico.
    fn fall_back(&mut self) -> Vec<Action> {
        self.state = State::Closed;
        vec![Action::Close(vec![Action::Continue])]
    }

    fn hangup_leg(&self) -> Action {
        Action::Hangup {
            channel: self.leg().to_string(),
        }
    }

    fn side_channel(&self, side: Side) -> String {
        match side {
            Side::Caller => self.caller.clone(),
            Side::Leg => self.leg().to_string(),
        }
    }

    fn set_side(&mut self, side: Side, channel: String) {
        match side {
            Side::Caller => self.caller = channel,
            Side::Leg => self.leg = Some(channel),
        }
    }

    fn side_of(&self, channel: &str) -> Option<Side> {
        if channel.is_empty() {
            None
        } else if channel == self.caller {
            Some(Side::Caller)
        } else if self.leg.as_deref() == Some(channel) {
            Some(Side::Leg)
        } else {
            None
        }
    }

    /// Avvia il tono su `channel` mentre squilla `ringing`, in un lotto: un
    /// tono mancato non tocca la chiamata.
    fn start_tone(&mut self, channel: String, ringing: String) -> Action {
        self.tone = Some(RingTone {
            channel: channel.clone(),
            ringing: ringing.clone(),
        });
        Action::Close(vec![Action::StartRingTone { channel, ringing }])
    }

    /// `StopRingTone` in un lotto, se il tono è acceso.
    fn stop_tone(&mut self) -> Vec<Action> {
        self.tone
            .take()
            .map(|_| vec![Action::Close(vec![Action::StopRingTone])])
            .unwrap_or_default()
    }

    fn progress(&mut self, channel: &str) -> Vec<Action> {
        if self.tone.as_ref().is_some_and(|t| t.ringing == channel) {
            self.stop_tone()
        } else {
            Vec::new()
        }
    }

    /// Una parte è uscita: si chiude `other` con i bridge e la chiamata
    /// esce dal registro.
    fn close_with(&mut self, other: String) -> Vec<Action> {
        self.state = State::Closed;
        let mut lot = Vec::new();
        if self.tone.take().is_some() {
            lot.push(Action::StopRingTone);
        }
        lot.push(Action::Hangup { channel: other });
        lot.push(Action::DestroyBridge);
        if self.hold_created {
            lot.push(Action::DestroyHoldBridge);
        }
        lot.push(Action::Unregister);
        vec![Action::Close(lot)]
    }

    /// Lotto che chiude ogni canale della sessione (anche quelli in uscita)
    /// e i suoi bridge, e toglie la chiamata dal registro.
    fn close_all(&mut self) -> Action {
        let mut lot = Vec::new();
        if self.tone.take().is_some() {
            lot.push(Action::StopRingTone);
        }
        let mut channels = self.channels();
        for channel in std::mem::take(&mut self.leaving) {
            if !channels.contains(&channel) {
                channels.push(channel);
            }
        }
        lot.extend(
            channels
                .into_iter()
                .map(|channel| Action::Hangup { channel }),
        );
        if self.state != State::Originating {
            lot.push(Action::DestroyBridge);
        }
        if self.hold_created {
            lot.push(Action::DestroyHoldBridge);
        }
        lot.push(Action::Unregister);
        self.state = State::Closed;
        Action::Close(lot)
    }

    /// Un passo dell'ultimo comando è fallito.
    fn recover(&mut self, recovery: Recovery) -> Vec<Action> {
        match recovery {
            Recovery::Restore {
                held,
                reply,
                announced,
            } => {
                let channel = self.side_channel(held);
                let mut lot = Vec::new();
                if self.tone.take().is_some() {
                    lot.push(Action::StopRingTone);
                }
                if let Some(consult) = self.consult.take() {
                    // Non in uscita: la consultazione può non essere mai
                    // nata, e la sua fine non riguarda più la sessione.
                    lot.push(Action::Hangup {
                        channel: consult.channel,
                    });
                }
                self.holder = None;
                self.state = State::Talking;
                self.recovery = Some(Recovery::CloseAll { reply });
                let mut actions = Vec::new();
                if !lot.is_empty() {
                    actions.push(Action::Close(lot));
                }
                actions.extend([
                    Action::Close(vec![Action::StopHoldMusic]),
                    Action::MoveToMain { channel },
                ]);
                // Storico ed eventi hanno visto l'attesa: vedono anche il
                // ritorno.
                if announced {
                    actions.push(marker(MARKER_API_RESUME, &[(PARTY_VAR, "")]));
                }
                actions.push(Action::UpdateRegistry);
                if reply {
                    actions.push(Action::Reply(Err(CommandError::Unavailable)));
                }
                actions
            }
            Recovery::DropConsult => {
                let mut lot = Vec::new();
                if self.tone.take().is_some() {
                    lot.push(Action::StopRingTone);
                }
                if let Some(consult) = self.consult.take() {
                    lot.push(Action::Hangup {
                        channel: consult.channel,
                    });
                }
                self.state = State::Talking;
                vec![
                    Action::Close(lot),
                    Action::UpdateRegistry,
                    Action::Reply(Err(CommandError::Unavailable)),
                ]
            }
            Recovery::Unchanged => vec![Action::Reply(Err(CommandError::Unavailable))],
            Recovery::CloseAll { reply } => {
                let mut actions = vec![self.close_all()];
                if reply {
                    actions.push(Action::Reply(Err(CommandError::Unavailable)));
                }
                actions
            }
        }
    }

    fn command(&mut self, command: Command, side: Option<Side>) -> Vec<Action> {
        if matches!(self.state, State::Idle | State::Closed | State::Abandoned) {
            return reply(CommandError::Unavailable);
        }
        if command == Command::Hangup {
            return vec![self.close_all(), Action::Reply(Ok(()))];
        }
        match (self.state, command) {
            (State::Talking, Command::Hold) => self.hold(side),
            (State::Talking, Command::Resume) => self.resume(side),
            (State::Talking, Command::Transfer { to, mode }) => self.transfer(side, to, mode),
            (State::Consulting, Command::Complete) => self.complete(true),
            (State::Consulting, Command::Cancel) => self.cancel(true),
            (_, Command::Complete | Command::Cancel) => reply(CommandError::NoTransfer),
            (State::Consulting | State::Transferring, _) => reply(CommandError::TransferInProgress),
            _ => reply(CommandError::NotAnswered),
        }
    }

    /// Attesa per conto del lato `side`: il lato opposto va nel bridge
    /// d'attesa con la musica (spec §8.2).
    fn hold(&mut self, side: Option<Side>) -> Vec<Action> {
        let Some(actor) = side else {
            return reply(CommandError::NotAParty);
        };
        match self.holder {
            Some(holder) if holder == actor => vec![Action::Reply(Ok(()))],
            Some(_) => reply(CommandError::AlreadyHeld),
            None => {
                let held = actor.other();
                self.holder = Some(actor);
                self.hold_created = true;
                // L'`api_hold` segue i passi che possono fallire.
                self.recovery = Some(Recovery::Restore {
                    held,
                    reply: true,
                    announced: false,
                });
                vec![
                    Action::MoveToHold {
                        channel: self.side_channel(held),
                    },
                    Action::StartHoldMusic,
                    marker(MARKER_API_HOLD, &[(PARTY_VAR, "")]),
                    Action::UpdateRegistry,
                    Action::Reply(Ok(())),
                ]
            }
        }
    }

    /// Ripresa, da uno dei due lati: la musica si ferma prima che il lato in
    /// attesa lasci il bridge d'attesa (V3).
    fn resume(&mut self, side: Option<Side>) -> Vec<Action> {
        if side.is_none() {
            return reply(CommandError::NotAParty);
        }
        let Some(holder) = self.holder.take() else {
            return reply(CommandError::NotHeld);
        };
        let held = holder.other();
        // L'attesa è stata annunciata dal comando che l'ha chiesta.
        self.recovery = Some(Recovery::Restore {
            held,
            reply: true,
            announced: true,
        });
        vec![
            Action::Close(vec![Action::StopHoldMusic]),
            Action::MoveToMain {
                channel: self.side_channel(held),
            },
            marker(MARKER_API_RESUME, &[(PARTY_VAR, "")]),
            Action::UpdateRegistry,
            Action::Reply(Ok(())),
        ]
    }

    fn transfer(&mut self, side: Option<Side>, to: String, mode: TransferMode) -> Vec<Action> {
        let Some(actor) = side else {
            return reply(CommandError::NotAParty);
        };
        // Chi è in attesa non trasferisce.
        if self.holder.is_some_and(|holder| holder != actor) {
            return reply(CommandError::AlreadyHeld);
        }
        match mode {
            TransferMode::Blind => self.blind(actor, &to),
            TransferMode::Attended => self.attended(actor, &to),
        }
    }

    /// Trasferimento cieco (spec §8.3): chi agisce si chiude, il trasferito
    /// torna dall'attesa, sente il tono e la consultazione prende il posto
    /// di chi agisce. Un errore a metà chiude la chiamata: chi agisce
    /// potrebbe essere già chiuso.
    fn blind(&mut self, actor: Side, to: &str) -> Vec<Action> {
        // Se la chiusura di chi agisce fallisce non è cambiato nulla.
        self.pending = Some(Pending::Blind {
            actor,
            to: to.to_string(),
        });
        self.recovery = Some(Recovery::Unchanged);
        vec![
            Action::Hangup {
                channel: self.side_channel(actor),
            },
            Action::Proceed,
        ]
    }

    /// Resto del cieco, dopo la chiusura di chi agisce.
    fn blind_rest(&mut self, actor: Side, to: &str) -> Vec<Action> {
        self.consults += 1;
        let held = actor.other();
        let leaving = self.side_channel(actor);
        let transferee = self.side_channel(held);
        let request = consult_request(
            &self.slug,
            "",
            to,
            &self.uniqueid,
            self.consults,
            TransferMode::Blind,
            &transferee,
        );
        let consult = request.channel_id.clone();
        let mut actions = Vec::new();
        if self.holder.take().is_some() {
            actions.push(Action::Close(vec![Action::StopHoldMusic]));
            actions.push(Action::MoveToMain {
                channel: transferee.clone(),
            });
        }
        let tone = self.start_tone(transferee.clone(), consult.clone());
        actions.extend([
            Action::CreateConsult(request),
            Action::AddToBridge {
                channel: consult.clone(),
            },
            // Il marcatore prima del `dial`: storico ed eventi vedono il
            // trasferimento prima dello squillo, come dal telefono.
            marker(
                MARKER_API_TRANSFER,
                &[(FROM_VAR, ""), (MODE_VAR, TransferMode::Blind.as_str())],
            ),
            tone,
            Action::DialConsult { caller: transferee },
            Action::UpdateRegistry,
            Action::Reply(Ok(())),
        ]);
        self.leaving.push(leaving);
        self.set_side(actor, consult.clone());
        self.consult = Some(Consultation {
            channel: consult,
            answered: false,
        });
        self.state = State::Transferring;
        self.recovery = Some(Recovery::CloseAll { reply: true });
        actions
    }

    /// Trasferimento assistito (spec §8.4 punto 1): il trasferito va in
    /// attesa (se non c'è già), la consultazione entra accanto a chi agisce,
    /// che sente il tono. Un errore a metà riporta il trasferito e chiude la
    /// consultazione.
    fn attended(&mut self, actor: Side, to: &str) -> Vec<Action> {
        self.consults += 1;
        let held = actor.other();
        let actor_channel = self.side_channel(actor);
        let was_held = self.holder.is_some();
        let mut actions = Vec::new();
        if !was_held {
            actions.extend([
                Action::MoveToHold {
                    channel: self.side_channel(held),
                },
                Action::StartHoldMusic,
                marker(MARKER_API_HOLD, &[(PARTY_VAR, "")]),
            ]);
            self.holder = Some(actor);
            self.hold_created = true;
        }
        let request = consult_request(
            &self.slug,
            "",
            to,
            &self.uniqueid,
            self.consults,
            TransferMode::Attended,
            &actor_channel,
        );
        let consult = request.channel_id.clone();
        let tone = self.start_tone(actor_channel.clone(), consult.clone());
        actions.extend([
            Action::CreateConsult(request),
            Action::AddToBridge {
                channel: consult.clone(),
            },
            tone,
            Action::DialConsult {
                caller: actor_channel,
            },
            Action::UpdateRegistry,
            Action::Reply(Ok(())),
        ]);
        self.consult = Some(Consultation {
            channel: consult,
            answered: false,
        });
        self.state = State::Consulting;
        // Partito da un'attesa già in corso, il ritorno lascia l'attesa.
        self.recovery = Some(if was_held {
            Recovery::DropConsult
        } else {
            // Un fallimento dopo i primi due passi segue l'`api_hold`;
            // prima, un `api_resume` senza attesa non conta (gli eventi lo
            // ignorano, lo storico non ne fa un passo).
            Recovery::Restore {
                held,
                reply: true,
                announced: true,
            }
        });
        actions
    }

    /// Completamento (spec §8.4 punto 2), con il comando o alla fine di chi
    /// agisce (punto 5): il trasferito torna nel bridge principale con la
    /// consultazione, che prende il posto di chi agisce. Se la consultazione
    /// squilla ancora il tono passa al trasferito (`Transferring`).
    fn complete(&mut self, command: bool) -> Vec<Action> {
        let (Some(actor), Some(_)) = (self.holder, self.consult.as_ref()) else {
            return self.reply_if(command, CommandError::NoTransfer);
        };
        if !command {
            return self.complete_rest(false);
        }
        // Se la chiusura di chi agisce fallisce non è cambiato nulla.
        self.pending = Some(Pending::Complete);
        self.recovery = Some(Recovery::Unchanged);
        vec![
            Action::Hangup {
                channel: self.side_channel(actor),
            },
            Action::Proceed,
        ]
    }

    /// Resto del completamento; `command`: chi agisce è stato chiuso dalla
    /// sessione (altrimenti è uscito da solo).
    fn complete_rest(&mut self, command: bool) -> Vec<Action> {
        let (Some(actor), Some(consult)) = (self.holder, self.consult.clone()) else {
            return self.reply_if(command, CommandError::NoTransfer);
        };
        let held = actor.other();
        let actor_channel = self.side_channel(actor);
        let transferee = self.side_channel(held);
        let mut actions = Vec::new();
        if command {
            self.leaving.push(actor_channel);
        }
        actions.extend(self.stop_tone());
        actions.push(Action::Close(vec![Action::StopHoldMusic]));
        actions.push(Action::MoveToMain {
            channel: transferee.clone(),
        });
        self.holder = None;
        self.set_side(actor, consult.channel.clone());
        if consult.answered {
            self.consult = None;
            self.state = State::Talking;
        } else {
            actions.push(self.start_tone(transferee, consult.channel));
            self.state = State::Transferring;
        }
        actions.extend([
            marker(MARKER_API_RESUME, &[(PARTY_VAR, "")]),
            marker(
                MARKER_API_TRANSFER,
                &[(FROM_VAR, ""), (MODE_VAR, TransferMode::Attended.as_str())],
            ),
            Action::UpdateRegistry,
        ]);
        if command {
            actions.push(Action::Reply(Ok(())));
        }
        self.recovery = Some(Recovery::CloseAll { reply: command });
        actions
    }

    /// Annullamento (spec §8.4 punto 3), con il comando o alla fine della
    /// consultazione (punto 4): la consultazione si chiude e il trasferito
    /// torna.
    fn cancel(&mut self, command: bool) -> Vec<Action> {
        let (Some(actor), Some(consult)) = (self.holder, self.consult.take()) else {
            return self.reply_if(command, CommandError::NoTransfer);
        };
        let held = actor.other();
        let mut lot = Vec::new();
        if self.tone.take().is_some() {
            lot.push(Action::StopRingTone);
        }
        lot.push(Action::Hangup {
            channel: consult.channel.clone(),
        });
        if command {
            self.leaving.push(consult.channel);
        }
        self.holder = None;
        self.state = State::Talking;
        self.recovery = Some(Recovery::Restore {
            held,
            reply: command,
            announced: true,
        });
        let mut actions = vec![
            Action::Close(lot),
            Action::Close(vec![Action::StopHoldMusic]),
            Action::MoveToMain {
                channel: self.side_channel(held),
            },
            marker(MARKER_API_RESUME, &[(PARTY_VAR, "")]),
            Action::UpdateRegistry,
        ];
        if command {
            actions.push(Action::Reply(Ok(())));
        }
        actions
    }

    /// Il trasferito è uscito durante la consultazione (spec §8.4 punto 6):
    /// la consultazione diventa il suo lato; se squilla ancora chi agisce
    /// aspetta la risposta (`Transferring`).
    fn transferee_gone(&mut self) -> Vec<Action> {
        let (Some(actor), Some(consult)) = (self.holder.take(), self.consult.clone()) else {
            return Vec::new();
        };
        self.set_side(actor.other(), consult.channel);
        if consult.answered {
            self.consult = None;
            self.state = State::Talking;
        } else {
            self.state = State::Transferring;
        }
        vec![
            Action::Close(vec![Action::StopHoldMusic]),
            Action::UpdateRegistry,
        ]
    }

    fn reply_if(&self, command: bool, error: CommandError) -> Vec<Action> {
        if command { reply(error) } else { Vec::new() }
    }

    /// Fine di un canale della sessione dopo l'originate o la risposta.
    fn gone(&mut self, channel: String) -> Vec<Action> {
        if let Some(index) = self.leaving.iter().position(|c| *c == channel) {
            self.leaving.remove(index);
            return Vec::new();
        }
        let side = self.side_of(&channel);
        match self.state {
            // L'interno non ha risposto: il `;1` sparisce senza Stasis.
            State::Originating if side == Some(Side::Caller) => {
                self.state = State::Closed;
                vec![Action::Close(vec![Action::Unregister])]
            }
            State::Consulting if self.consultation() == channel => self.cancel(false),
            State::Consulting => match side {
                Some(side) if Some(side) == self.holder => self.complete(false),
                Some(_) => self.transferee_gone(),
                None => Vec::new(),
            },
            // In `Transferring` la consultazione è il lato di chi ha
            // trasferito: la fine di un lato chiude l'altro, come in
            // `Talking`.
            State::Talking | State::Transferring => match side {
                Some(side) => {
                    let other = self.side_channel(side.other());
                    self.close_with(other)
                }
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// `channel` entra nel bridge al posto di `replaced` (REFER dal
    /// telefono): prende il suo ruolo (lato, lato in attesa, consultazione).
    /// Chi chiama sostituito resta in Stasis, fermo in `sys_dial`, senza
    /// `StasisEnd` né `ChannelDestroyed` (f4d, Asterisk 22.11): lo si chiude
    /// come fa il `Dial()` classico, in un lotto (il telefono può aver già
    /// mandato il BYE). Il `;1` di una gamba è un `Local` senza REFER: un
    /// trasferimento non lo sostituisce mai davvero; se succede, basta
    /// seguirlo.
    fn replace(&mut self, channel: String, replaced: String) -> Vec<Action> {
        let was_caller = replaced == self.caller;
        if was_caller {
            self.caller = channel.clone();
        }
        if self.leg.as_deref() == Some(replaced.as_str()) {
            self.leg = Some(channel.clone());
        }
        if let Some(consult) = self.consult.as_mut()
            && consult.channel == replaced
        {
            consult.channel = channel.clone();
        }
        if let Some(tone) = self.tone.as_mut() {
            if tone.channel == replaced {
                tone.channel = channel.clone();
            }
            if tone.ringing == replaced {
                tone.ringing = channel;
            }
        }
        if was_caller {
            vec![Action::Close(vec![Action::Hangup { channel: replaced }])]
        } else {
            Vec::new()
        }
    }

    /// Copia l'esito della gamba su chi chiama e lo riporta nel dialplan.
    /// Con `ANSWER` (risposta persa, per esempio durante una disconnessione)
    /// chi chiama si chiude invece di tornare al dialplan: un `continue`
    /// richiamerebbe il membro successivo di un ring group in ordine.
    fn apply_result(&mut self, result: Option<(String, String)>) -> Vec<Action> {
        self.state = State::Closed;
        if result
            .as_ref()
            .is_some_and(|(status, _)| status == ANSWER_STATUS)
        {
            return vec![Action::Close(vec![Action::Hangup {
                channel: self.caller.clone(),
            }])];
        }
        let (status, cause) =
            result.unwrap_or_else(|| (UNREADABLE_STATUS.to_string(), UNREADABLE_CAUSE.to_string()));
        vec![Action::Close(vec![
            Action::SetVar {
                name: DIALSTATUS_VAR,
                value: status,
            },
            Action::SetVar {
                name: DIAL_CAUSE_VAR,
                value: dial_cause(&cause),
            },
            Action::SetVar {
                name: SC_HANDLED_VAR,
                value: "1".to_string(),
            },
            Action::Continue,
        ])]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UID: &str = "1795506737.1";
    const LEG: &str = "ygg-leg-1795506737.1";

    fn start_input(args: &[&str]) -> Input {
        Input::Start {
            caller: UID.to_string(),
            uniqueid: UID.to_string(),
            args: args.iter().map(|a| a.to_string()).collect(),
        }
    }

    fn started() -> CallSession {
        let mut session = CallSession::new();
        session.on(start_input(&["dial", "acme"]));
        session
    }

    fn ringing() -> CallSession {
        let mut session = started();
        session.on(Input::GuardCleared);
        session.on(Input::TenantChecked { active: true });
        session
    }

    fn talking() -> CallSession {
        let mut session = ringing();
        session.on(Input::LegAnswered);
        session
    }

    fn resulting() -> CallSession {
        let mut session = ringing();
        session.on(Input::LegDestroyed);
        session
    }

    fn set(name: &'static str, value: &str) -> Action {
        Action::SetVar {
            name,
            value: value.to_string(),
        }
    }

    fn close(actions: Vec<Action>) -> Vec<Action> {
        vec![Action::Close(actions)]
    }

    /// Azioni semplici, con quelle dei lotti di chiusura in fila.
    fn flat(actions: &[Action]) -> Vec<Action> {
        actions
            .iter()
            .flat_map(|a| match a {
                Action::Close(lot) => lot.clone(),
                other => vec![other.clone()],
            })
            .collect()
    }

    fn sets_handled(actions: &[Action]) -> bool {
        flat(actions)
            .iter()
            .any(|a| matches!(a, Action::SetVar { name, .. } if *name == "YGG_SC_HANDLED"))
    }

    /// Runner di prova che segue il contratto del modulo: i passi si fermano
    /// al primo che fallisce e mandano `AriFailed`; i lotti di chiusura
    /// girano per intero e non mandano nulla. `fails` dice quali azioni
    /// falliscono; `ReadResult` risponde con `result`. Restituisce le azioni
    /// tentate, in ordine.
    fn drive(
        session: &mut CallSession,
        input: Input,
        fails: impl Fn(&Action) -> bool,
        result: Option<(String, String)>,
    ) -> Vec<Action> {
        let mut attempted = Vec::new();
        let mut next = Some(input);
        while let Some(input) = next.take() {
            for action in session.on(input) {
                match action {
                    Action::Close(lot) => attempted.extend(lot),
                    step => {
                        attempted.push(step.clone());
                        if fails(&step) {
                            next = Some(Input::AriFailed);
                            break;
                        }
                        if step == Action::ReadResult {
                            next = Some(Input::Result(result.clone()));
                        }
                    }
                }
            }
        }
        attempted
    }

    fn hangup(channel: &str) -> Action {
        Action::Hangup {
            channel: channel.to_string(),
        }
    }

    #[test]
    fn guard_cleared_before_any_ari_call() {
        let mut session = CallSession::new();
        let actions = session.on(start_input(&["dial", "acme"]));
        assert_eq!(actions, [Action::ClearGuard]);
        assert_eq!(session.state(), State::Guarding);
    }

    #[test]
    fn guard_cleared_checks_tenant() {
        let mut session = started();
        let actions = session.on(Input::GuardCleared);
        assert_eq!(
            actions,
            [
                set("SHARED(YGG_SC_RESULT)", ""),
                Action::CheckTenant {
                    slug: "acme".to_string()
                }
            ]
        );
        assert_eq!(session.state(), State::Checking);
    }

    #[test]
    fn tenant_active_bridges_and_dials() {
        let mut session = started();
        session.on(Input::GuardCleared);
        let actions = session.on(Input::TenantChecked { active: true });
        assert_eq!(
            actions,
            [
                Action::CreateBridge {
                    id: "ygg-call-1795506737.1".to_string()
                },
                Action::AddToBridge {
                    channel: UID.to_string()
                },
                Action::CreateLeg(leg_request("acme", UID, UID)),
                Action::AddToBridge {
                    channel: LEG.to_string()
                },
                Action::DialLeg,
                Action::Register,
            ]
        );
        assert_eq!(session.state(), State::Ringing);
        assert_eq!(session.bridge(), "ygg-call-1795506737.1");
        assert_eq!(session.leg(), LEG);
        assert_eq!(session.caller(), UID);
        assert_eq!(session.slug(), "acme");
        assert_eq!(session.uniqueid(), UID);
    }

    #[test]
    fn guard_failed_abandons() {
        let mut session = started();
        assert_eq!(session.on(Input::GuardFailed), [Action::Abandon]);
        assert_eq!(session.state(), State::Abandoned);
        assert!(session.is_finished());
        // Nessuna azione dopo l'abbandono.
        assert!(session.on(Input::GuardCleared).is_empty());
        assert!(session.on(Input::TenantChecked { active: true }).is_empty());
    }

    #[test]
    fn ari_failure_of_the_guard_falls_back() {
        // Timeout o 5xx di `TIMEOUT(absolute)=0`: la scrittura può essere
        // arrivata, quindi si tenta il ripiego invece di abbandonare.
        let mut session = started();
        let actions = session.on(Input::AriFailed);
        assert_eq!(actions, close(vec![Action::Continue]));
        assert!(!sets_handled(&actions));
        assert_eq!(session.state(), State::Closed);
    }

    #[test]
    fn tenant_mismatch_falls_back() {
        // Tenant non attivo.
        let mut session = started();
        session.on(Input::GuardCleared);
        let actions = session.on(Input::TenantChecked { active: false });
        assert_eq!(actions, close(vec![Action::Continue]));
        assert!(!sets_handled(&actions));
        assert_eq!(session.state(), State::Closed);
    }

    #[test]
    fn tenant_check_failure_falls_back() {
        let mut session = started();
        session.on(Input::GuardCleared);
        assert_eq!(session.on(Input::AriFailed), close(vec![Action::Continue]));
        assert_eq!(session.state(), State::Closed);
    }

    #[test]
    fn create_leg_failure_falls_back() {
        let mut session = ringing();
        let actions = session.on(Input::AriFailed);
        assert_eq!(
            actions,
            close(vec![hangup(LEG), Action::DestroyBridge, Action::Continue])
        );
        assert!(!sets_handled(&actions));
        assert_eq!(session.state(), State::Closed);
        // La fine della gamba dopo il ripiego non fa nulla.
        assert!(session.on(Input::LegDestroyed).is_empty());
    }

    #[test]
    fn answer_registers() {
        let mut session = ringing();
        assert_eq!(
            session.on(Input::LegAnswered),
            [Action::Answer, Action::UpdateRegistry, answered_result()]
        );
        assert_eq!(session.state(), State::Talking);
    }

    #[test]
    fn leg_destroyed_while_ringing_reads_result() {
        let mut session = ringing();
        assert_eq!(
            session.on(Input::LegDestroyed),
            [
                Action::Close(vec![Action::DestroyBridge, Action::Unregister]),
                Action::ReadResult,
            ]
        );
        assert_eq!(session.state(), State::Resulting);
    }

    #[test]
    fn no_answer_sets_status_and_continues() {
        let mut session = resulting();
        let actions = session.on(Input::Result(Some(("BUSY".to_string(), "17".to_string()))));
        assert_eq!(
            actions,
            close(vec![
                set("DIALSTATUS", "BUSY"),
                set("YGG_DIALCAUSE", "17"),
                set("YGG_SC_HANDLED", "1"),
                Action::Continue,
            ])
        );
        assert_eq!(session.state(), State::Closed);
        assert!(session.is_finished());
    }

    #[test]
    fn result_unreadable_is_chanunavail() {
        let expected = close(vec![
            set("DIALSTATUS", "CHANUNAVAIL"),
            set("YGG_DIALCAUSE", ""),
            set("YGG_SC_HANDLED", "1"),
            Action::Continue,
        ]);
        let mut session = resulting();
        assert_eq!(session.on(Input::Result(None)), expected);
        // Lettura dell'esito fallita: stesso ripiego.
        let mut session = resulting();
        assert_eq!(session.on(Input::AriFailed), expected);
    }

    #[test]
    fn caller_gone_before_result() {
        let mut session = resulting();
        // Solo il bridge, se la distruzione di `LegDestroyed` è fallita; la
        // chiamata non era registrata.
        assert_eq!(
            session.on(Input::CallerDestroyed),
            close(vec![Action::DestroyBridge])
        );
        assert!(session.is_finished());
        let actions = session.on(Input::Result(Some(("BUSY".to_string(), "17".to_string()))));
        assert!(!flat(&actions).contains(&Action::Continue), "{actions:?}");
        assert!(actions.is_empty());
    }

    #[test]
    fn caller_hangup_while_ringing() {
        let mut session = ringing();
        assert_eq!(
            session.on(Input::CallerDestroyed),
            close(vec![hangup(LEG), Action::DestroyBridge, Action::Unregister])
        );
        assert!(session.is_finished());
    }

    #[test]
    fn caller_hangup_before_bridge() {
        // Prima del bridge e della gamba non c'è nulla da chiudere.
        let mut session = started();
        assert!(session.on(Input::CallerDestroyed).is_empty());
        assert!(session.is_finished());

        let mut session = started();
        session.on(Input::GuardCleared);
        assert!(session.on(Input::CallerDestroyed).is_empty());
        assert!(session.is_finished());
        assert!(session.on(Input::TenantChecked { active: true }).is_empty());
    }

    #[test]
    fn talking_hangup_closes_other_side() {
        let mut session = talking();
        assert_eq!(
            session.on(Input::LegDestroyed),
            close(vec![hangup(UID), Action::DestroyBridge, Action::Unregister])
        );
        assert!(session.is_finished());

        let mut session = talking();
        assert_eq!(
            session.on(Input::CallerDestroyed),
            close(vec![hangup(LEG), Action::DestroyBridge, Action::Unregister])
        );
        assert!(session.is_finished());
        // Un'altra fine dopo la chiusura non fa nulla.
        assert!(session.on(Input::LegDestroyed).is_empty());
    }

    #[test]
    fn transfer_replaces_caller() {
        let mut session = talking();
        let actions = session.on(Input::Transfer {
            channel: "1795506737.9".to_string(),
            replaced: UID.to_string(),
        });
        // Chi ha trasferito si chiude; gamba e bridge restano.
        assert_eq!(actions, close(vec![hangup(UID)]));
        assert_eq!(session.state(), State::Talking);
        assert_eq!(session.caller(), "1795506737.9");

        // La fine del canale sostituito non è una fine della chiamata.
        assert_eq!(session.end_of(UID), None);
        assert_eq!(session.state(), State::Talking);

        // Il canale nuovo conta come chi chiama.
        assert_eq!(session.end_of("1795506737.9"), Some(Input::CallerDestroyed));
        assert_eq!(session.end_of(LEG), Some(Input::LegDestroyed));
        assert_eq!(
            session.on(Input::LegDestroyed),
            close(vec![
                hangup("1795506737.9"),
                Action::DestroyBridge,
                Action::Unregister,
            ])
        );
    }

    #[test]
    fn transfer_of_an_unknown_channel_is_ignored() {
        let mut session = talking();
        assert!(
            session
                .on(Input::Transfer {
                    channel: "x".to_string(),
                    replaced: "y".to_string(),
                })
                .is_empty()
        );
        assert_eq!(session.caller(), UID);
        assert_eq!(session.end_of("x"), None);
    }

    #[test]
    fn end_of_before_and_after_the_leg() {
        let session = started();
        assert_eq!(session.end_of(UID), Some(Input::CallerDestroyed));
        // Prima della gamba nessun altro canale è della sessione.
        assert_eq!(session.end_of(LEG), None);
        assert_eq!(ringing().end_of(LEG), Some(Input::LegDestroyed));
    }

    #[test]
    fn leg_start_not_a_session() {
        let mut session = CallSession::new();
        assert!(session.on(start_input(&["leg", "acme"])).is_empty());
        assert_eq!(session.state(), State::Idle);
        assert!(!session.is_finished());
    }

    #[test]
    fn unknown_args_fall_back() {
        for args in [&[][..], &["dial"], &["dial", ""], &["park", "acme"]] {
            let mut session = CallSession::new();
            let actions = session.on(start_input(args));
            assert_eq!(actions, close(vec![Action::Continue]), "{args:?}");
            assert!(session.is_finished());
        }
    }

    #[test]
    fn inputs_out_of_order_are_ignored() {
        let mut session = CallSession::new();
        assert!(session.on(Input::LegAnswered).is_empty());
        assert!(session.on(Input::GuardCleared).is_empty());
        assert_eq!(session.state(), State::Idle);

        let mut session = started();
        // Un secondo `Start` non riapre la sessione.
        assert!(session.on(start_input(&["dial", "acme"])).is_empty());
        assert!(session.on(Input::LegAnswered).is_empty());
        assert!(session.on(Input::Result(None)).is_empty());
        assert_eq!(session.state(), State::Guarding);

        let mut session = talking();
        assert!(session.on(Input::LegAnswered).is_empty());
        assert!(session.on(Input::AriFailed).is_empty());
        assert_eq!(session.state(), State::Talking);
    }

    fn busy() -> Option<(String, String)> {
        Some(("BUSY".to_string(), "17".to_string()))
    }

    #[test]
    fn ringing_close_survives_a_failed_hangup() {
        // Chi chiama riaggancia mentre squilla e la chiusura della gamba
        // fallisce: il bridge si distrugge lo stesso.
        let mut session = ringing();
        let attempted = drive(
            &mut session,
            Input::CallerDestroyed,
            |a| matches!(a, Action::Hangup { .. }),
            None,
        );
        assert_eq!(
            attempted,
            [hangup(LEG), Action::DestroyBridge, Action::Unregister]
        );

        // Ripiego dopo un errore di `CreateLeg`, con anche la chiusura della
        // gamba fallita: bridge distrutto e `Continue` tentati.
        let mut session = started();
        session.on(Input::GuardCleared);
        let attempted = drive(
            &mut session,
            Input::TenantChecked { active: true },
            |a| matches!(a, Action::CreateLeg(_) | Action::Hangup { .. }),
            None,
        );
        assert_eq!(
            attempted[attempted.len() - 3..],
            [hangup(LEG), Action::DestroyBridge, Action::Continue]
        );
        assert!(!attempted.contains(&Action::DialLeg));
        assert!(!sets_handled(&attempted));
        assert!(session.is_finished());
    }

    #[test]
    fn result_close_survives_a_failed_set_var() {
        let mut session = resulting();
        let attempted = drive(
            &mut session,
            Input::Result(busy()),
            |a| matches!(a, Action::SetVar { name, .. } if *name == "DIALSTATUS"),
            None,
        );
        assert_eq!(
            attempted,
            [
                set("DIALSTATUS", "BUSY"),
                set("YGG_DIALCAUSE", "17"),
                set("YGG_SC_HANDLED", "1"),
                Action::Continue,
            ]
        );
        assert!(session.is_finished());
    }

    #[test]
    fn failed_bridge_destroy_still_reads_the_result() {
        // `DestroyBridge` fallito dopo la fine della gamba: l'esito si legge
        // e si applica lo stesso, con i valori veri.
        let mut session = ringing();
        let attempted = drive(
            &mut session,
            Input::LegDestroyed,
            |a| *a == Action::DestroyBridge,
            busy(),
        );
        assert_eq!(
            attempted,
            [
                Action::DestroyBridge,
                Action::Unregister,
                Action::ReadResult,
                set("DIALSTATUS", "BUSY"),
                set("YGG_DIALCAUSE", "17"),
                set("YGG_SC_HANDLED", "1"),
                Action::Continue,
            ]
        );
        // Chi chiama esce prima dell'esito: il bridge si riprova, anche se
        // fallisce di nuovo.
        let mut session = resulting();
        let attempted = drive(&mut session, Input::CallerDestroyed, |_| true, None);
        assert_eq!(attempted, [Action::DestroyBridge]);
        assert!(session.is_finished());
    }

    #[test]
    fn talking_close_survives_a_failed_hangup() {
        let mut session = talking();
        let attempted = drive(
            &mut session,
            Input::LegDestroyed,
            |a| matches!(a, Action::Hangup { .. }),
            None,
        );
        assert_eq!(
            attempted,
            [hangup(UID), Action::DestroyBridge, Action::Unregister]
        );
        // Anche con ogni azione fallita.
        let mut session = talking();
        let attempted = drive(&mut session, Input::CallerDestroyed, |_| true, None);
        assert_eq!(
            attempted,
            [hangup(LEG), Action::DestroyBridge, Action::Unregister]
        );
        assert!(session.is_finished());
    }

    #[test]
    fn parse_result_cases() {
        let ok = |s: &str, c: &str| Some((s.to_string(), c.to_string()));
        assert_eq!(parse_result("BUSY,17"), ok("BUSY", "17"));
        assert_eq!(parse_result("NOANSWER,19"), ok("NOANSWER", "19"));
        assert_eq!(parse_result("CHANUNAVAIL,0"), ok("CHANUNAVAIL", "0"));
        assert_eq!(parse_result(" CONGESTION,34\n"), ok("CONGESTION", "34"));
        assert_eq!(parse_result(""), None);
        assert_eq!(parse_result("BUSY"), None);
        assert_eq!(parse_result("BUSY,"), None);
        assert_eq!(parse_result(",17"), None);
        assert_eq!(parse_result("BUSY,abc"), None);
        assert_eq!(parse_result("busy;x,17"), None);
        assert_eq!(parse_result("BUSY,17,1"), None);
    }

    #[test]
    fn leg_request_values() {
        assert_eq!(
            leg_request("acme", "1795506737.1", "1795506737.1"),
            AppCreate {
                endpoint: "Local/1795506737.1@tenant-acme-sys_dleg/n".to_string(),
                app: "yggdrasil-calls".to_string(),
                app_args: vec!["leg".to_string(), "acme".to_string()],
                channel_id: "ygg-leg-1795506737.1".to_string(),
                other_channel_id: "ygg-leg-1795506737.1-2".to_string(),
                originator: Some("1795506737.1".to_string()),
                formats: None,
            }
        );
        assert_eq!(bridge_id("1.2"), "ygg-call-1.2");
        assert_eq!(leg_id("1.2"), "ygg-leg-1.2");
    }

    #[test]
    fn resumed_session_closes_like_talking() {
        let mut session = CallSession::resumed(UID, UID, "acme", LEG, true);
        assert_eq!(session.state(), State::Talking);
        assert_eq!(session.bridge(), "ygg-call-1795506737.1");
        assert_eq!(session.end_of(LEG), Some(Input::LegDestroyed));
        assert_eq!(
            session.on(Input::LegDestroyed),
            close(vec![hangup(UID), Action::DestroyBridge, Action::Unregister])
        );
        assert!(session.is_finished());
    }

    #[test]
    fn resumed_ringing_session_reads_the_result() {
        let mut session = CallSession::resumed(UID, UID, "acme", LEG, false);
        assert_eq!(session.state(), State::Ringing);
        assert_eq!(
            session.on(Input::LegDestroyed),
            [
                Action::Close(vec![Action::DestroyBridge, Action::Unregister]),
                Action::ReadResult
            ]
        );
        let mut session = CallSession::resumed(UID, UID, "acme", LEG, false);
        assert_eq!(
            session.on(Input::LegAnswered),
            [Action::Answer, Action::UpdateRegistry, answered_result()]
        );
    }

    #[test]
    fn result_var_is_the_shared_result() {
        assert_eq!(
            RESULT_VAR,
            format!("SHARED({})", yggdrasil_telephony::config_gen::SC_RESULT_VAR)
        );
    }

    #[test]
    fn guard_reset_failure_falls_back() {
        // L'azzeramento dell'esito fallisce: `AriFailed` in `Checking`.
        let mut session = started();
        let attempted = drive(
            &mut session,
            Input::GuardCleared,
            |a| matches!(a, Action::SetVar { name, .. } if *name == RESULT_VAR),
            None,
        );
        assert_eq!(attempted.last(), Some(&Action::Continue));
        assert!(session.is_finished());
    }

    #[test]
    fn zero_cause_becomes_empty() {
        let mut session = resulting();
        let actions = session.on(Input::Result(Some((
            "CHANUNAVAIL".to_string(),
            "0".to_string(),
        ))));
        assert_eq!(
            actions,
            close(vec![
                set("DIALSTATUS", "CHANUNAVAIL"),
                set("YGG_DIALCAUSE", ""),
                set("YGG_SC_HANDLED", "1"),
                Action::Continue,
            ])
        );
        assert_eq!(dial_cause("17"), "17");
    }

    #[test]
    fn answer_result_closes_the_caller() {
        let mut session = resulting();
        let actions = session.on(Input::Result(Some((
            "ANSWER".to_string(),
            "16".to_string(),
        ))));
        assert_eq!(actions, close(vec![hangup(UID)]));
        assert!(session.is_finished());
    }
}

#[cfg(test)]
mod command_tests;
