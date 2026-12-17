//! Runner di una sessione: esegue le [`Action`] di [`CallSession`] con
//! [`ServicesAri`] e trasforma le risposte in [`Input`], secondo il
//! contratto scritto in testa a [`super::session`]:
//! - le azioni semplici sono passi: alla prima che fallisce il runner si
//!   ferma e manda `AriFailed`;
//! - un lotto [`Action::Close`] gira sempre per intero; gli errori vanno nel
//!   log e non diventano `AriFailed`. I `Close` annidati (la sessione non li
//!   emette) si aprono a ogni livello e le loro azioni girano in linea, in
//!   ordine.
//!
//! Scelte del runner:
//! - `ClearGuard`: 404 o 409 → `GuardFailed` (canale già uscito per la
//!   guardia, prova V2); ogni altro errore → `AriFailed`, mai ritentato.
//! - `CheckTenant`: tenant attivo letto come i servizi
//!   ([`tenant_db`]) e, per un canale `PJSIP/…`, `tenant_of` sul nome letto
//!   con `CHANNEL(name)` (il dispatcher non lo conosce all'ingresso).
//! - `Answer` fallito non ferma `Register`: dopo la risposta della gamba
//!   Asterisk ha già risposto a chi chiama (prova del Task 1) e la sessione
//!   ignora comunque `AriFailed` in `Talking`; se chi chiama è uscito, la
//!   sua fine arriva come evento.
//! - `Register` prende il `linkedid` da `CHANNEL(linkedid)` di chi chiama
//!   (gli eventi di `yggdrasil-calls` non lo portano); senza, l'`uniqueid`.
//! - `Continue` ([`continue_caller`]): 404 o 409 vuol dire che il canale non
//!   è più in Stasis e non c'è altro da fare; un altro errore si riprova una
//!   volta e, se resta, si riarma la guardia con `TIMEOUT(absolute)=1`:
//!   l'estensione `T` di `sys_dial` porta al `Dial()` classico. Solo se
//!   anche questa scrittura fallisce il canale viene chiuso (sarebbe rimasto
//!   in Stasis senza guardia per sempre).
//! - `Reconnected`: le parti uscite durante la disconnessione valgono come
//!   uscite adesso; una gamba `Up` mentre la sessione squilla vale come
//!   risposta.
//! - `RemoveFromBridge` tollera 404 e 422, `DestroyBridge` 404.
//! - `AddToBridge` riprova solo il 422 (canale appena creato non ancora in
//!   Stasis), fino a 20 volte ogni 50 ms; poi `AriFailed` come ogni errore.
//!
//! Comandi (pezzo 5, ADR-0006):
//! - un comando scaduto in coda si scarta senza chiamate ARI e riceve
//!   `Unavailable`;
//! - l'`extension` del comando si risolve in un lato ([`resolve_party`],
//!   spec §6.1): nessun lato → `NotAParty` senza toccare la sessione; su
//!   entrambi i lati vale chi chiama. Ogni azione del comando passa da
//!   [`Action::with_actor`] con quell'interno; i marcatori automatici
//!   (completamento o annullamento senza comando) prendono l'interno che
//!   aveva messo in attesa o, se manca, quello del canale uscito;
//! - la risposta parte quando tutte le azioni dell'ingresso sono finite;
//! - `Register` e `UpdateRegistry` scrivono la chiamata intera nel
//!   registro (stato, attesa, consultazione); il `linkedid` è l'id del
//!   click-to-call o `CHANNEL(linkedid)` di chi chiama;
//! - `MoveToHold`: fuori dal principale (422 tollerato), bridge d'attesa
//!   creato la prima volta, dentro l'attesa. `MoveToMain`: fuori
//!   dall'attesa (404 e 422 tollerati: il lato può non esserci già più),
//!   dentro il principale con i tentativi del 422 (409: già dentro, riuscito);
//! - `Complete` e `Cancel` agiscono per conto di chi ha aperto la
//!   consultazione, qualunque sia l'`extension` (che vale solo per
//!   `not_a_party`);
//! - `StopHoldMusic` tratta 404 e 409 come riusciti (V3: il bridge d'attesa
//!   vuoto ha già fermato la musica); `StopRingTone` tollera il 404 (tono
//!   già finito); il marcatore prova i canali vivi della chiamata e passa
//!   al successivo sul 422 (V4: sorgente sparita);
//! - le variabili dei marcatori passano da [`marker_vars`]: solo nomi noti,
//!   interni risolti e il modo del trasferimento, mai numeri esterni.

use super::session::{
    Action, BRIDGE_TYPE, C2C_ARG, C2C_PREFIX, CallSession, Command, CommandError, ControlState,
    EXTENSION_VAR, FROM_VAR, HOLD_BRIDGE_TYPE, Input, MODE_VAR, PARTY_VAR, RESULT_VAR, RING_TONE,
    Side, State, TransferMode, parse_result,
};
use super::{
    CallEvent, CallHandle, CallOrigin, CallSessions, Control, ControlRequest, OriginateRequest,
    Sender, Shared,
};
use crate::call_services::{ServicesAri, ServicesContext, tenant_db};
use crate::services::astdb::AstDb;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, MutexGuard};
use tokio::sync::mpsc::{UnboundedReceiver, WeakUnboundedSender};
use yggdrasil_ari::{
    AriChannel, AriError, Device, StasisEvent, device_of, endpoint_identifier, endpoint_of,
    tenant_of,
};
use yggdrasil_telephony::config_gen::STEP_EVENT;
use yggdrasil_telephony::context_names::{self, ContextKind};

/// Variabile della guardia scritta dal dialplan prima di `Stasis()`.
pub const GUARD_VAR: &str = "TIMEOUT(absolute)";
/// Guardia riarmata quando `continue` non riesce: fra un secondo `T`.
pub const LAST_RESORT_GUARD: &str = "1";
/// Tentativi di `addChannel` quando Asterisk risponde 422 (canale non
/// ancora in Stasis), e attesa fra l'uno e l'altro: al più un secondo.
pub const ADD_ATTEMPTS: u32 = 20;
pub const ADD_RETRY: std::time::Duration = std::time::Duration::from_millis(50);
/// Funzione letta per il nome del canale di chi chiama.
pub const NAME_VAR: &str = "CHANNEL(name)";
/// Funzione letta per il `linkedid` della chiamata.
pub const LINKEDID_VAR: &str = "CHANNEL(linkedid)";
/// Variabile del `;2` con il canale dall'altra parte del suo bridge.
pub const PEER_VAR: &str = "BRIDGEPEER";
/// Letture di `BRIDGEPEER` al più, per risolvere una parte (spec §6.1).
pub const MAX_PEER_STEPS: usize = 4;

/// Stato HTTP di un errore ARI, se è una risposta.
pub(crate) fn status(error: &AriError) -> Option<u16> {
    match error {
        AriError::UnexpectedStatus(code) => Some(*code),
        _ => None,
    }
}

/// Testo di un errore per i log: senza URL (porta endpoint e variabili).
pub(crate) fn describe(error: AriError) -> String {
    error.without_url().to_string()
}

/// Riporta `channel` nel dialplan alla priorità successiva (contesto,
/// exten e priorità vuoti: quelli correnti; spec §6.2 passo 10). Vedi il
/// commento del modulo per gli errori.
pub(crate) async fn continue_caller(ari: &dyn ServicesAri, channel: &str) {
    for attempt in 1..=2 {
        match ari.continue_in_dialplan(channel, "", "", 0).await {
            Ok(()) => return,
            Err(error) if matches!(status(&error), Some(404 | 409)) => {
                tracing::info!(
                    "chiamate: {channel} già fuori da Stasis ({}); nulla da riprendere",
                    describe(error)
                );
                return;
            }
            Err(error) => tracing::error!(
                "chiamate: continue di {channel} non riuscito (tentativo {attempt}): {}",
                describe(error)
            ),
        }
    }
    // Ultima risorsa senza rifiuto: la guardia riarmata fa scattare `T` di
    // `sys_dial`, che porta al `Dial()` classico (`plain`).
    match ari
        .set_variable(channel, GUARD_VAR, LAST_RESORT_GUARD)
        .await
    {
        Ok(()) => {
            tracing::error!(
                "chiamate: {channel} resterebbe in Stasis; guardia riarmata ({LAST_RESORT_GUARD} s)"
            );
            return;
        }
        Err(error) => tracing::error!(
            "chiamate: guardia di {channel} non riarmata: {}",
            describe(error)
        ),
    }
    tracing::error!("chiamate: {channel} resterebbe in Stasis senza guardia; chiuso");
    if let Err(error) = ari.hangup(channel).await {
        tracing::error!(
            "chiamate: chiusura di {channel} non riuscita: {}",
            describe(error)
        );
    }
}

/// Esito di un passo.
enum Outcome {
    Done,
    Reply(Input),
    Failed,
}

/// Parte (interno) dietro il canale `channel` di un lato della sessione
/// (spec §6.1, al più [`MAX_PEER_STEPS`] letture di `BRIDGEPEER`):
/// 1. `PJSIP/{slug}-{n}-…` con `n` di sole cifre: `n`, o l'occupante se
///    `n` è una postazione occupata (`ygg/{slug}/hotdesk/{n}` confermato da
///    `ygg/{slug}/at/{occupante}`); una postazione con l'occupazione non
///    confermata non è nessuno;
/// 2. `PJSIP/…` di un trunk (identificatore non di sole cifre) o di un
///    altro tenant: nessuno;
/// 3. gamba d'anello `ygg-c2c-…`: l'interno del click-to-call della
///    sessione;
/// 4. `Local/…@tenant-{slug}-mob_{n}-…`: `n`;
/// 5. ogni altro `Local/…;1`: si legge `BRIDGEPEER` del `;2` gemello (stesso
///    nome con `;2`, cercato in `GET /channels`) e si ricomincia dal canale
///    trovato. Vuoto, 404 (variabile mai scritta), un canale della stessa
///    sessione (il `;2` che squilla ha il `BRIDGEPEER` copiato dal `;1`,
///    V5) o un canale che non c'è più: nessuno.
///
/// Nessun log: i nomi dei canali contengono interni e numeri.
pub async fn resolve_party(
    ari: &dyn ServicesAri,
    astdb: Option<&dyn AstDb>,
    slug: &str,
    channel: &str,
    session: &CallSession,
) -> Option<String> {
    if channel.starts_with(C2C_PREFIX)
        && !channel.ends_with("-2")
        && let Some(extension) = session.click_to_call()
    {
        return Some(extension.to_string());
    }
    let channels = ari.channels().await.ok()?;
    let own: HashSet<&str> = session
        .channels()
        .iter()
        .filter_map(|id| channels.iter().find(|c| &c.id == id))
        .map(|c| c.name.as_str())
        .collect();
    let mut name = channels.iter().find(|c| c.id == channel)?.name.clone();
    let mut steps = 0;
    loop {
        if let Some(rest) = name.strip_prefix("PJSIP/") {
            return pjsip_party(astdb, slug, rest).await;
        }
        if !name.starts_with("Local/") {
            return None;
        }
        if let Some(extension) = mobile_party(&name, slug) {
            return Some(extension);
        }
        let twin_name = format!("{};2", name.strip_suffix(";1")?);
        if steps == MAX_PEER_STEPS {
            return None;
        }
        steps += 1;
        let twin = channels.iter().find(|c| c.name == twin_name)?;
        let peer = match ari.get_variable(&twin.id, PEER_VAR).await {
            Ok(Some(peer)) if !peer.is_empty() => peer,
            // Vuoto, 404 o errore: il lato squilla ancora o non si sa.
            _ => return None,
        };
        if own.contains(peer.as_str()) || !channels.iter().any(|c| c.name == peer) {
            return None;
        }
        name = peer;
    }
}

/// Regola 1 (e 2) di [`resolve_party`] su `rest` = `{slug}-{n}-{id}`. Il
/// browser dell'interno (`{slug}-{n}.web-{id}`) è l'interno `n`, senza le
/// postazioni: una postazione non ha il browser (spec 12 §8.2).
async fn pjsip_party(astdb: Option<&dyn AstDb>, slug: &str, rest: &str) -> Option<String> {
    let endpoint = endpoint_of(rest);
    let (number, device) = device_of(endpoint_identifier(&endpoint, slug)?);
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if device == Device::Browser {
        return Some(number.to_string());
    }
    let Some(astdb) = astdb else {
        return Some(number.to_string());
    };
    match astdb
        .get(&yggdrasil_telephony::astdb::family_hotdesk(slug), number)
        .await
    {
        Ok(Some(occupant)) if !occupant.is_empty() => {
            let at = astdb
                .get(&yggdrasil_telephony::astdb::family_at(slug), &occupant)
                .await;
            matches!(at, Ok(Some(ref desk)) if desk == number).then_some(occupant)
        }
        // Non è una postazione occupata (o AstDB non risponde): il numero
        // stesso, che una postazione libera non condivide con un interno.
        _ => Some(number.to_string()),
    }
}

/// Regola 4 di [`resolve_party`]: `Local/…@tenant-{slug}-mob_{n}-…`.
/// Il context si decodifica con [`context_names::parse`]: il suffisso del
/// canale Local (`-{id};{n}`) resta in coda all'`app` e si scarta.
fn mobile_party(name: &str, slug: &str) -> Option<String> {
    let (_, target) = name.split_once('@')?;
    let context = target.split([';', '/']).next()?;
    let ContextKind::App {
        slug: owner, app, ..
    } = context_names::parse(context)?
    else {
        return None;
    };
    if owner != slug {
        return None;
    }
    let number = app.strip_prefix("mob_")?.split('-').next()?;
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then(|| number.to_string())
}

/// Variabili di un marcatore come le manda il runner: `kind`, poi solo
/// `party`, `from` ed `extension` con un interno fra `known` (o vuoti) e
/// `mode` con `blind` o `attended`. Ogni altro valore si scarta (con un
/// errore nel log, senza il valore): nei marcatori non entrano mai numeri
/// esterni né CallerID (spec §10.1).
pub fn marker_vars(
    kind: &str,
    vars: &[(&'static str, String)],
    known: &[&str],
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::from([("kind".to_string(), kind.to_string())]);
    for (name, value) in vars {
        match *name {
            PARTY_VAR | FROM_VAR | EXTENSION_VAR => {
                let known_value =
                    value.is_empty() || known.iter().any(|k| !k.is_empty() && k == value);
                if !known_value {
                    tracing::error!("chiamate: valore di {name} del marcatore {kind} scartato");
                }
                let value = if known_value {
                    value.clone()
                } else {
                    String::new()
                };
                out.insert((*name).to_string(), value);
            }
            MODE_VAR
                if value == TransferMode::Blind.as_str()
                    || value == TransferMode::Attended.as_str() =>
            {
                out.insert((*name).to_string(), value.clone());
            }
            _ => tracing::error!("chiamate: variabile {name} del marcatore {kind} scartata"),
        }
    }
    out
}

/// Nome di un comando per i log (senza la destinazione).
fn command_name(command: &Command) -> &'static str {
    match command {
        Command::Hold => "attesa",
        Command::Resume => "ripresa",
        Command::Transfer {
            mode: TransferMode::Blind,
            ..
        } => "trasferimento cieco",
        Command::Transfer {
            mode: TransferMode::Attended,
            ..
        } => "trasferimento assistito",
        Command::Complete => "completamento",
        Command::Cancel => "annullamento",
        Command::Hangup => "riaggancio",
    }
}

/// Task di una sessione: esegue `first` (se c'è) e poi gli eventi dei suoi
/// canali e i comandi, finché la sessione non finisce o il dispatcher non la
/// scioglie.
pub(crate) async fn run_session(
    sessions: CallSessions,
    me: WeakUnboundedSender<CallEvent>,
    mut session: CallSession,
    first: Option<Input>,
    mut events: UnboundedReceiver<CallEvent>,
) {
    let runner = Runner {
        sessions,
        me,
        state: Mutex::default(),
    };
    if let Some(input) = first {
        runner.drive(&mut session, input, "").await;
    }
    while !session.is_finished() {
        let Some(event) = events.recv().await else {
            break;
        };
        match event {
            CallEvent::Stasis(
                StasisEvent::Destroyed { channel, .. } | StasisEvent::End { channel },
            ) => {
                if let Some(input) = session.end_of(&channel) {
                    runner.drive_gone(&mut session, input, &channel).await;
                }
            }
            CallEvent::Stasis(StasisEvent::Start { channel, args, .. })
                if args.first().map(String::as_str) == Some(C2C_ARG)
                    && channel == session.caller() =>
            {
                runner.drive(&mut session, Input::C2cAnswered, "").await;
            }
            CallEvent::Stasis(StasisEvent::Answered { channel })
                if !session.consultation().is_empty() && channel == session.consultation() =>
            {
                runner.drive(&mut session, Input::ConsultAnswered, "").await;
            }
            CallEvent::Stasis(StasisEvent::Answered { channel })
                if !session.leg().is_empty() && channel == session.leg() =>
            {
                runner.drive(&mut session, Input::LegAnswered, "").await;
            }
            CallEvent::Stasis(StasisEvent::Progress { channel }) => {
                runner
                    .drive(&mut session, Input::LegProgress { channel }, "")
                    .await;
            }
            CallEvent::Stasis(StasisEvent::Transfer {
                channel,
                replaced: Some(replaced),
            }) => {
                tracing::info!("chiamate: {channel} entra al posto di {replaced}");
                runner
                    .drive(&mut session, Input::Transfer { channel, replaced }, "")
                    .await;
                runner.refresh_registry(&session, false).await;
            }
            CallEvent::Reconnected => runner.recheck(&mut session).await,
            CallEvent::Control(Control::Command(request)) => {
                runner.command(&mut session, request).await;
            }
            CallEvent::Control(Control::Originate { request, id }) => {
                runner.originate(&mut session, request, id).await;
                if session.state() == State::Idle {
                    break;
                }
            }
            CallEvent::Stasis(_) => {}
        }
    }
    tracing::debug!(
        "chiamate: sessione di {} finita ({:?})",
        session.caller(),
        session.state()
    );
    if let Some(sender) = runner.me.upgrade() {
        runner.sessions.release(&sender);
    }
}

/// Stato del runner accanto alla sessione: quello che la macchina pura non
/// sa (interni, id del tono, `linkedid`).
#[derive(Default)]
struct RunnerState {
    /// `linkedid` della chiamata registrata.
    linkedid: Option<String>,
    /// Bridge d'attesa già creato da questo runner.
    hold_created: bool,
    /// Interno che ha messo in attesa (finché la sessione ha un'attesa).
    held_by: Option<String>,
    /// Destinazione della consultazione dell'assistito.
    consult_to: Option<String>,
    /// Id del playback del tono acceso, e quanti toni finora.
    tone: Option<String>,
    tones: u32,
    /// Interno e lato che agiscono nell'ingresso in corso.
    actor: String,
    actor_side: Option<Side>,
    /// Risposta del comando in corso, mandata a fine ingresso.
    reply: Option<Result<(), CommandError>>,
}

struct Runner {
    sessions: CallSessions,
    /// Coda della sessione, debole: quando il dispatcher scioglie i legami
    /// la sessione esce.
    me: WeakUnboundedSender<CallEvent>,
    state: Mutex<RunnerState>,
}

impl Runner {
    fn shared(&self) -> &Shared {
        self.sessions.shared()
    }

    fn ari(&self) -> &dyn ServicesAri {
        self.shared().ari.as_ref()
    }

    fn state(&self) -> MutexGuard<'_, RunnerState> {
        crate::util::lock_unpoisoned(&self.state)
    }

    /// Lega `key` a questa sessione.
    fn bind(&self, key: &str) {
        if let Some(sender) = self.me.upgrade() {
            let sender: Sender = sender;
            self.sessions.bind(key, &sender);
        }
    }

    async fn resolve(&self, session: &CallSession, channel: &str) -> Option<String> {
        resolve_party(
            self.ari(),
            self.shared().astdb.as_deref(),
            session.slug(),
            channel,
            session,
        )
        .await
    }

    /// Lato dell'interno `extension`: chi chiama prima della gamba.
    async fn side_of(&self, session: &CallSession, extension: &str) -> Option<Side> {
        for side in [Side::Caller, Side::Leg] {
            let channel = session.channel_of(side);
            if channel.is_empty() {
                continue;
            }
            if self.resolve(session, &channel).await.as_deref() == Some(extension) {
                return Some(side);
            }
        }
        None
    }

    /// Esegue un comando (vedi il commento del modulo).
    async fn command(&self, session: &mut CallSession, request: ControlRequest) {
        let ControlRequest {
            extension,
            command,
            deadline,
            reply,
            ..
        } = request;
        let name = command_name(&command);
        if deadline <= tokio::time::Instant::now() {
            tracing::info!(
                "chiamate: {name} su {} scaduto in coda; scartato",
                session.bridge()
            );
            let _ = reply.send(Err(CommandError::Unavailable));
            return;
        }
        let (side, actor) = match extension {
            Some(extension) => match self.side_of(session, &extension).await {
                Some(side) => (Some(side), extension),
                None => {
                    tracing::info!(
                        "chiamate: {name} su {}: {extension} non è una parte",
                        session.bridge()
                    );
                    let _ = reply.send(Err(CommandError::NotAParty));
                    return;
                }
            },
            None => (None, String::new()),
        };
        // Completamento e annullamento agiscono sempre per conto di chi ha
        // aperto la consultazione (spec §9.3): `extension` vale solo per
        // `not_a_party`.
        let (actor, actor_side) = match (&command, self.state().held_by.clone()) {
            (Command::Complete | Command::Cancel, Some(holder)) => (holder, session.held_by()),
            _ => (actor, side),
        };
        if let Command::Transfer {
            to,
            mode: TransferMode::Attended,
        } = &command
            && session.state() == State::Talking
        {
            self.state().consult_to = Some(to.clone());
        }
        tracing::info!(
            "chiamate: {name} su {} per conto di {} ({:?})",
            session.bridge(),
            if actor.is_empty() { "-" } else { &actor },
            side
        );
        {
            let mut state = self.state();
            state.reply = None;
            state.actor_side = actor_side;
        }
        self.drive(session, Input::Command { command, side }, &actor)
            .await;
        let result = {
            let mut state = self.state();
            state.actor_side = None;
            state.reply.take()
        }
        .unwrap_or(Err(CommandError::Unavailable));
        if let Err(error) = result {
            tracing::info!("chiamate: {name} su {}: {}", session.bridge(), error.code());
        }
        let _ = reply.send(result);
    }

    /// Avvia un click-to-call con l'id `id` già legato.
    async fn originate(&self, session: &mut CallSession, request: OriginateRequest, id: String) {
        let OriginateRequest {
            tenant,
            extension,
            to,
            deadline,
            reply,
        } = request;
        if deadline <= tokio::time::Instant::now() {
            tracing::info!("chiamate: click-to-call {id} scaduto in coda; scartato");
            let _ = reply.send(Err(CommandError::Unavailable));
            return;
        }
        self.state().reply = None;
        let input = Input::Originate {
            slug: tenant,
            extension: extension.clone(),
            to,
            id: id.clone(),
        };
        self.drive(session, input, &extension).await;
        let result = self
            .state()
            .reply
            .take()
            .unwrap_or(Err(CommandError::Unavailable));
        let _ = reply.send(result.map(|()| id));
    }

    /// La fine di `channel` (`input`): i marcatori automatici prendono
    /// l'interno che aveva messo in attesa o, se manca, quello del canale
    /// uscito, se si risolve ancora.
    async fn drive_gone(&self, session: &mut CallSession, input: Input, channel: &str) {
        let mut actor = self.state().held_by.clone().unwrap_or_default();
        if actor.is_empty() && session.held_by().is_some() {
            actor = self.resolve(session, channel).await.unwrap_or_default();
        }
        self.drive(session, input, &actor).await;
    }

    /// Applica `input` e le risposte che ne seguono; ogni azione con
    /// l'interno `actor` ([`Action::with_actor`]).
    async fn drive(&self, session: &mut CallSession, input: Input, actor: &str) {
        self.state().actor = actor.to_string();
        let mut next = Some(input);
        while let Some(input) = next.take() {
            let actions: Vec<Action> = session
                .on(input)
                .into_iter()
                .map(|action| action.with_actor(actor))
                .collect();
            for action in actions {
                match action {
                    Action::Close(lot) => {
                        if let Some(reply) = self.close(session, lot).await {
                            next = Some(reply);
                        }
                    }
                    step => match self.step(session, &step).await {
                        Outcome::Done => {}
                        Outcome::Reply(reply) => next = Some(reply),
                        Outcome::Failed => {
                            next = Some(Input::AriFailed);
                            break;
                        }
                    },
                }
            }
        }
    }

    /// Esegue un lotto di chiusura per intero; restituisce l'ultima risposta
    /// (la sessione non mette nei lotti azioni che rispondono).
    async fn close(&self, session: &CallSession, lot: Vec<Action>) -> Option<Input> {
        let mut reply = None;
        for action in flatten(lot) {
            match self.step(session, &action).await {
                Outcome::Done => {}
                Outcome::Reply(input) => reply = Some(input),
                // Già nel log del passo; il lotto prosegue.
                Outcome::Failed => {}
            }
        }
        reply
    }

    async fn step(&self, session: &CallSession, action: &Action) -> Outcome {
        let ari = self.ari();
        let caller = session.caller();
        let bridge = session.bridge();
        let result = match action {
            Action::ClearGuard => {
                return match ari.set_variable(caller, GUARD_VAR, "0").await {
                    Ok(()) => Outcome::Reply(Input::GuardCleared),
                    Err(error) if matches!(status(&error), Some(404 | 409)) => {
                        tracing::info!(
                            "chiamate: guardia di {caller} già scaduta ({}); abbandono",
                            describe(error)
                        );
                        Outcome::Reply(Input::GuardFailed)
                    }
                    Err(error) => {
                        tracing::warn!(
                            "chiamate: guardia di {caller} non annullata: {}",
                            describe(error)
                        );
                        Outcome::Failed
                    }
                };
            }
            Action::CheckTenant { slug } => return self.check_tenant(caller, slug).await,
            Action::CreateBridge { id } => {
                self.bind(id);
                ari.create_bridge(id, BRIDGE_TYPE).await
            }
            Action::AddToBridge { channel } => self.add_to_bridge(&bridge, channel).await,
            Action::CreateLeg(request) | Action::CreateConsult(request) => {
                // Legata prima di crearla: nessun evento della gamba va perso.
                self.bind(&request.channel_id);
                ari.create_channel(request).await.map(|_| ())
            }
            Action::DialLeg => ari.dial(session.leg(), Some(caller)).await,
            Action::DialConsult { caller } => ari.dial(session.consultation(), Some(caller)).await,
            Action::Answer => {
                if let Err(error) = ari.answer(caller).await {
                    tracing::warn!("chiamate: risposta a {caller}: {}", describe(error));
                }
                Ok(())
            }
            Action::Register => {
                self.refresh_registry(session, true).await;
                Ok(())
            }
            Action::UpdateRegistry => {
                self.refresh_registry(session, false).await;
                Ok(())
            }
            Action::Unregister => {
                self.shared().registry.unregister(&bridge);
                Ok(())
            }
            Action::RemoveFromBridge { channel } => {
                match ari.remove_from_bridge(&bridge, channel).await {
                    Err(error) if matches!(status(&error), Some(404 | 422)) => Ok(()),
                    other => other,
                }
            }
            Action::DestroyBridge => tolerate(ari.destroy_bridge(&bridge).await, &[404]),
            Action::DestroyHoldBridge => {
                tolerate(ari.destroy_bridge(&session.hold_bridge()).await, &[404])
            }
            Action::ReadResult => {
                return match ari.get_variable(caller, RESULT_VAR).await {
                    Ok(value) => {
                        Outcome::Reply(Input::Result(value.as_deref().and_then(parse_result)))
                    }
                    Err(error) => {
                        tracing::warn!(
                            "chiamate: esito della gamba di {caller} non letto: {}",
                            describe(error)
                        );
                        Outcome::Failed
                    }
                };
            }
            Action::SetVar { name, value } => ari.set_variable(caller, name, value).await,
            Action::Continue => {
                continue_caller(ari, caller).await;
                Ok(())
            }
            Action::Hangup { channel } if channel.is_empty() => Ok(()),
            Action::Hangup { channel } => ari.hangup(channel).await,
            Action::Abandon => Ok(()),
            Action::Proceed => return Outcome::Reply(Input::Proceed),
            // Un passo non è mai un lotto: `drive` e `close` li aprono prima.
            Action::Close(_) => Ok(()),
            Action::Originate(request) => {
                // Un rifiuto vale `AriFailed`, che in `Originating` la
                // sessione tratta come `OriginateFailed`: i passi dopo
                // l'originate non devono girare.
                return match ari.originate_to_app(request).await {
                    Ok(_) => Outcome::Done,
                    Err(error) => {
                        tracing::warn!(
                            "chiamate: originate di {caller} non riuscito: {}",
                            describe(error)
                        );
                        Outcome::Failed
                    }
                };
            }
            Action::MoveToHold { channel } => self.move_to_hold(session, channel).await,
            Action::MoveToMain { channel } => {
                match ari
                    .remove_from_bridge(&session.hold_bridge(), channel)
                    .await
                {
                    Err(error) if !matches!(status(&error), Some(404 | 422)) => Err(error),
                    // 409: il canale è già nel principale.
                    _ => tolerate(self.add_to_bridge(&bridge, channel).await, &[409]),
                }
            }
            // Classe predefinita di Asterisk, come l'attesa dal telefono: la
            // classe del tenant (spec §8.2) quando esisterà.
            Action::StartHoldMusic => ari.start_bridge_moh(&session.hold_bridge(), None).await,
            Action::StopHoldMusic => tolerate(
                ari.stop_bridge_moh(&session.hold_bridge()).await,
                &[404, 409],
            ),
            Action::Marker { kind, vars } => self.marker(session, kind, vars).await,
            Action::StartRingTone { channel, .. } => {
                let id = {
                    let mut state = self.state();
                    state.tones += 1;
                    let id = format!("ygg-tone-{}-{}", session.uniqueid(), state.tones);
                    state.tone = Some(id.clone());
                    id
                };
                ari.play(channel, &id, &[RING_TONE.to_string()]).await
            }
            Action::StopRingTone => {
                let tone = self.state().tone.take();
                match tone {
                    Some(id) => tolerate(ari.stop_playback(&id).await, &[404]),
                    None => Ok(()),
                }
            }
            Action::Reply(result) => {
                self.state().reply = Some(*result);
                Ok(())
            }
        };
        match result {
            Ok(()) => Outcome::Done,
            Err(error) => {
                tracing::warn!(
                    "chiamate: {} non riuscita per {caller} ({:?}): {}",
                    action_name(action),
                    session.state(),
                    describe(error)
                );
                Outcome::Failed
            }
        }
    }

    /// `channel` dal bridge principale al bridge d'attesa, creato la prima
    /// volta (spec §8.2).
    async fn move_to_hold(&self, session: &CallSession, channel: &str) -> Result<(), AriError> {
        let ari = self.ari();
        let hold = session.hold_bridge();
        tolerate(
            ari.remove_from_bridge(&session.bridge(), channel).await,
            &[422],
        )?;
        if !self.state().hold_created {
            self.bind(&hold);
            ari.create_bridge(&hold, HOLD_BRIDGE_TYPE).await?;
            self.state().hold_created = true;
        }
        self.add_to_bridge(&hold, channel).await
    }

    /// Marcatore `YggStep` all'applicazione degli eventi, con sorgente un
    /// canale vivo della chiamata: prima il lato opposto a chi agisce, poi
    /// gli altri; sul 422 (sorgente sparita, V4) si prova il successivo.
    async fn marker(
        &self,
        session: &CallSession,
        kind: &str,
        vars: &[(&'static str, String)],
    ) -> Result<(), AriError> {
        let (actor, held_by, side) = {
            let state = self.state();
            (
                state.actor.clone(),
                state.held_by.clone().unwrap_or_default(),
                state.actor_side,
            )
        };
        let c2c = session.click_to_call().unwrap_or_default();
        let variables = marker_vars(kind, vars, &[&actor, &held_by, c2c]);
        let mut sources: Vec<String> = Vec::new();
        let preferred = side.map(|side| session.channel_of(side.other()));
        for channel in preferred.into_iter().chain([
            session.caller().to_string(),
            session.leg().to_string(),
            session.consultation().to_string(),
        ]) {
            if !channel.is_empty() && !sources.contains(&channel) {
                sources.push(channel);
            }
        }
        let app = self.shared().events_app.as_str();
        let mut last = Ok(());
        for source in &sources {
            match self
                .ari()
                .user_event(STEP_EVENT, app, source, &variables)
                .await
            {
                Ok(()) => {
                    tracing::info!("chiamate: marcatore {kind} su {source}");
                    return Ok(());
                }
                Err(error) if status(&error) == Some(422) => last = Err(error),
                Err(error) => return Err(error),
            }
        }
        last
    }

    /// Scrive la chiamata nel registro: sempre con `register`, altrimenti
    /// solo se c'è già (o se la sessione ha già risposto).
    async fn refresh_registry(&self, session: &CallSession, register: bool) {
        let bridge = session.bridge();
        if bridge.is_empty() {
            return;
        }
        let registry = &self.shared().registry;
        let existing = registry.get(&bridge);
        let control = session.control_state();
        if !register && existing.is_none() && control == ControlState::Ringing {
            return;
        }
        let known = self
            .state()
            .linkedid
            .clone()
            .or_else(|| existing.map(|call| call.linkedid));
        let linkedid = match known {
            Some(linkedid) => linkedid,
            None => self.linkedid(session).await,
        };
        let click_to_call =
            session.click_to_call().is_some() || session.uniqueid().starts_with(C2C_PREFIX);
        let handle = {
            let mut state = self.state();
            state.linkedid = Some(linkedid.clone());
            if session.held_by().is_none() {
                state.held_by = None;
            } else if state.held_by.is_none() && !state.actor.is_empty() {
                state.held_by = Some(state.actor.clone());
            }
            CallHandle {
                tenant: session.slug().to_string(),
                linkedid,
                bridge_id: bridge.clone(),
                caller_channel: session.caller().to_string(),
                leg_channel: session.leg().to_string(),
                answered: control != ControlState::Ringing,
                origin: if click_to_call {
                    CallOrigin::ClickToCall
                } else {
                    CallOrigin::Phone
                },
                state: control,
                held_by: state.held_by.clone(),
                consultation: (control == ControlState::Consulting)
                    .then(|| state.consult_to.clone())
                    .flatten()
                    .map(|to| (to, session.consultation_answered())),
            }
        };
        // Il bridge porta alla sessione i comandi della chiamata (anche il
        // click-to-call, registrato prima di avere il bridge).
        self.bind(&bridge);
        tracing::info!(
            "chiamate: {bridge} nel registro (tenant {}, linkedid {}, {:?})",
            handle.tenant,
            handle.linkedid,
            handle.state
        );
        registry.register(handle);
    }

    /// `linkedid` della chiamata: l'id del click-to-call, o
    /// `CHANNEL(linkedid)` di chi chiama (gli eventi di `yggdrasil-calls`
    /// non lo portano); senza, l'`uniqueid`.
    async fn linkedid(&self, session: &CallSession) -> String {
        if session.click_to_call().is_some() {
            return session.uniqueid().to_string();
        }
        self.ari()
            .get_variable(session.caller(), LINKEDID_VAR)
            .await
            .ok()
            .flatten()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| session.uniqueid().to_string())
    }

    /// `addChannel` con i tentativi per il 422: `POST /channels/create`
    /// risponde prima che la gamba sia entrata nell'applicazione, e per un
    /// attimo Asterisk la rifiuta («Channel not in Stasis application», visto
    /// dal vivo nella f4d, una chiamata su sei). Solo il 422 si riprova, al
    /// più [`ADD_ATTEMPTS`] volte ogni [`ADD_RETRY`]; 404, 409 e gli altri
    /// errori tornano subito. Lo spegnimento (il dispatcher scioglie la
    /// sessione) interrompe l'attesa.
    async fn add_to_bridge(&self, bridge: &str, channel: &str) -> Result<(), AriError> {
        let mut attempt = 1;
        loop {
            match self.ari().add_to_bridge(bridge, channel, None, false).await {
                Err(error) if status(&error) == Some(422) && attempt < ADD_ATTEMPTS => {
                    if self.me.upgrade().is_none() {
                        return Err(error);
                    }
                    tracing::debug!(
                        "chiamate: {channel} non ancora in Stasis (tentativo {attempt}); riprovo"
                    );
                    tokio::time::sleep(ADD_RETRY).await;
                    attempt += 1;
                }
                other => return other,
            }
        }
    }

    /// Tenant attivo e, per un canale PJSIP, dello stesso tenant.
    async fn check_tenant(&self, caller: &str, slug: &str) -> Outcome {
        let context = ServicesContext::new(self.shared().mongo.clone());
        if tenant_db(&context, slug).await.is_none() {
            tracing::info!("chiamate: tenant {slug} non attivo per {caller}; ripiego");
            return Outcome::Reply(Input::TenantChecked { active: false });
        }
        let name = match self.ari().get_variable(caller, NAME_VAR).await {
            Ok(Some(name)) => name,
            Ok(None) => {
                tracing::info!("chiamate: {caller} senza nome (uscito?)");
                return Outcome::Failed;
            }
            Err(error) => {
                tracing::warn!("chiamate: nome di {caller} non letto: {}", describe(error));
                return Outcome::Failed;
            }
        };
        let same = !name.starts_with("PJSIP/")
            || tenant_of(&name, std::slice::from_ref(&slug.to_string())).is_some();
        if !same {
            tracing::warn!("chiamate: {caller} non è un canale del tenant {slug}; ripiego");
        }
        Outcome::Reply(Input::TenantChecked { active: same })
    }

    /// Dopo una riconnessione: le parti uscite mentre il WebSocket era giù
    /// (eventi persi) valgono come uscite adesso.
    async fn recheck(&self, session: &mut CallSession) {
        let channels: Vec<AriChannel> = match self.ari().channels().await {
            Ok(channels) => channels,
            Err(error) => {
                tracing::warn!(
                    "chiamate: canali non letti per {}: {}",
                    session.caller(),
                    describe(error)
                );
                return;
            }
        };
        let live: HashSet<String> = channels.iter().map(|channel| channel.id.clone()).collect();
        // La gamba ha risposto durante la disconnessione.
        let leg_up = channels
            .iter()
            .any(|channel| channel.id == session.leg() && channel.state == "Up");
        if leg_up && session.state() == State::Ringing {
            tracing::info!(
                "chiamate: {} ha risposto durante la disconnessione",
                session.leg()
            );
            self.drive(session, Input::LegAnswered, "").await;
        }
        let watched = [
            session.caller().to_string(),
            session.leg().to_string(),
            session.consultation().to_string(),
        ];
        for channel in watched {
            if session.is_finished() {
                break;
            }
            if channel.is_empty() || live.contains(&channel) {
                continue;
            }
            if let Some(input) = session.end_of(&channel) {
                tracing::info!("chiamate: {channel} uscito durante la disconnessione");
                self.drive_gone(session, input, &channel).await;
            }
        }
    }
}

/// `result`, con gli stati HTTP di `ok` trattati come riusciti.
fn tolerate(result: Result<(), AriError>, ok: &[u16]) -> Result<(), AriError> {
    match result {
        Err(error) if status(&error).is_some_and(|code| ok.contains(&code)) => Ok(()),
        other => other,
    }
}

/// Azioni di un lotto con i lotti annidati aperti, a ogni livello, in ordine.
fn flatten(lot: Vec<Action>) -> Vec<Action> {
    lot.into_iter()
        .flat_map(|action| match action {
            Action::Close(inner) => flatten(inner),
            other => vec![other],
        })
        .collect()
}

/// Nome di un'azione per i log (senza valori).
fn action_name(action: &Action) -> &'static str {
    match action {
        Action::ClearGuard => "guardia",
        Action::CheckTenant { .. } => "controllo del tenant",
        Action::CreateBridge { .. } => "creazione del bridge",
        Action::AddToBridge { .. } => "aggiunta al bridge",
        Action::CreateLeg(_) => "creazione della gamba",
        Action::DialLeg => "dial della gamba",
        Action::Answer => "risposta",
        Action::Register => "registrazione",
        Action::Unregister => "cancellazione dal registro",
        Action::RemoveFromBridge { .. } => "uscita dal bridge",
        Action::DestroyBridge => "distruzione del bridge",
        Action::ReadResult => "lettura dell'esito",
        Action::SetVar { .. } => "scrittura di una variabile",
        Action::Continue => "continue",
        Action::Hangup { .. } => "chiusura",
        Action::Abandon => "abbandono",
        Action::Close(_) => "lotto",
        Action::UpdateRegistry => "aggiornamento del registro",
        Action::DestroyHoldBridge => "distruzione del bridge d'attesa",
        Action::Originate(_) => "originate del click-to-call",
        Action::MoveToHold { .. } => "spostamento in attesa",
        Action::MoveToMain { .. } => "ritorno dall'attesa",
        Action::StartHoldMusic => "avvio della musica d'attesa",
        Action::StopHoldMusic => "arresto della musica d'attesa",
        Action::Marker { .. } => "marcatore",
        Action::CreateConsult(_) => "creazione della consultazione",
        Action::DialConsult { .. } => "dial della consultazione",
        Action::StartRingTone { .. } => "avvio del tono",
        Action::StopRingTone => "arresto del tono",
        Action::Reply(_) => "risposta al comando",
        Action::Proceed => "prosecuzione del comando",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::services::astdb::{AstDb, AstDbError, AstDbFuture};

    /// Il numero del cellulare dal canale Local del context `mob_` del
    /// tenant, e solo da quello.
    #[test]
    fn mobile_party_reads_the_mob_context() {
        let party = |name: &str, slug: &str| mobile_party(name, slug);
        assert_eq!(
            party("Local/0612345679@tenant-acme-mob_101-00000016;1", "acme").as_deref(),
            Some("101")
        );
        assert_eq!(
            party("Local/1@tenant-acme-due-mob_7-0000001a;2", "acme-due").as_deref(),
            Some("7")
        );
        assert_eq!(
            party("Local/1@tenant-acme-mob_101", "acme").as_deref(),
            Some("101")
        );
        assert_eq!(party("Local/1@tenant-acme-due-mob_7-1;1", "acme"), None);
        assert_eq!(party("Local/1@tenant-acme-rg_vendite-1;1", "acme"), None);
        assert_eq!(party("Local/1@tenant-acme-mob_10a-1;1", "acme"), None);
        assert_eq!(party("Local/1@tenant-acme-mob_-1;1", "acme"), None);
        assert_eq!(party("PJSIP/101-00000001", "acme"), None);
    }

    /// AstDB in memoria con la sola lettura.
    #[derive(Default)]
    struct Memory(HashMap<(String, String), String>);

    impl AstDb for Memory {
        fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
            let value = self.0.get(&(family.to_string(), key.to_string())).cloned();
            Box::pin(async move { Ok(value) })
        }
        fn put<'a>(&'a self, _: &'a str, _: &'a str, _: &'a str) -> AstDbFuture<'a, ()> {
            Box::pin(async { Err(AstDbError::Failed) })
        }
        fn del<'a>(&'a self, _: &'a str, _: &'a str) -> AstDbFuture<'a, bool> {
            Box::pin(async { Err(AstDbError::Failed) })
        }
        fn del_if<'a>(&'a self, _: &'a str, _: &'a str, _: &'a str) -> AstDbFuture<'a, bool> {
            Box::pin(async { Err(AstDbError::Failed) })
        }
        fn tree<'a>(&'a self, _: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
            Box::pin(async { Err(AstDbError::Failed) })
        }
    }

    /// Il canale del browser è il suo interno (numero di sole cifre), senza
    /// passare dalle postazioni: anche se il numero risultasse una
    /// postazione occupata, il browser resta l'interno.
    #[tokio::test]
    async fn pjsip_party_browser() {
        let mut astdb = Memory::default();
        for (family, key, value) in [
            ("ygg/acme/hotdesk", "190", "166"),
            ("ygg/acme/at", "166", "190"),
        ] {
            astdb
                .0
                .insert((family.to_string(), key.to_string()), value.to_string());
        }
        let astdb = Some(&astdb as &dyn AstDb);
        let party = |rest: &'static str| pjsip_party(astdb, "acme", rest);
        assert_eq!(party("acme-166.web-0000001a").await.as_deref(), Some("166"));
        assert_eq!(
            pjsip_party(None, "acme", "acme-166.web-0000001a")
                .await
                .as_deref(),
            Some("166")
        );
        // La postazione dal telefono è l'occupante; dal browser (che una
        // postazione non può avere) resterebbe il numero.
        assert_eq!(party("acme-190-00000001").await.as_deref(), Some("166"));
        assert_eq!(party("acme-190.web-00000002").await.as_deref(), Some("190"));
        // Trunk e browser di un identificatore con lettere: nessuno.
        assert_eq!(party("acme-trunk1.web-00000003").await, None);
        assert_eq!(party("beta-166.web-00000004").await, None);
    }
}
