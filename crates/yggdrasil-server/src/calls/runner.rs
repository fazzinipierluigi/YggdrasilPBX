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

use super::session::{Action, BRIDGE_TYPE, CallSession, Input, RESULT_VAR, State, parse_result};
use super::{CallEvent, CallHandle, CallSessions, Sender, Shared};
use crate::call_services::{ServicesAri, ServicesContext, tenant_db};
use std::collections::HashSet;
use tokio::sync::mpsc::{UnboundedReceiver, WeakUnboundedSender};
use yggdrasil_ari::{AriError, StasisEvent, tenant_of};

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

/// Task di una sessione: esegue `first` (se c'è) e poi gli eventi dei suoi
/// canali, finché la sessione non finisce o il dispatcher non la scioglie.
pub(crate) async fn run_session(
    sessions: CallSessions,
    me: WeakUnboundedSender<CallEvent>,
    mut session: CallSession,
    first: Option<Input>,
    mut events: UnboundedReceiver<CallEvent>,
) {
    let runner = Runner { sessions, me };
    if let Some(input) = first {
        runner.drive(&mut session, input).await;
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
                    runner.drive(&mut session, input).await;
                }
            }
            CallEvent::Stasis(StasisEvent::Answered { channel })
                if !session.leg().is_empty() && channel == session.leg() =>
            {
                runner.drive(&mut session, Input::LegAnswered).await;
            }
            CallEvent::Stasis(StasisEvent::Transfer {
                channel,
                replaced: Some(replaced),
            }) => {
                tracing::info!("chiamate: {channel} entra al posto di {replaced}");
                runner
                    .drive(&mut session, Input::Transfer { channel, replaced })
                    .await;
                runner.shared().registry.update_channels(
                    &session.bridge(),
                    session.caller(),
                    session.leg(),
                );
            }
            CallEvent::Reconnected => runner.recheck(&mut session).await,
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

struct Runner {
    sessions: CallSessions,
    /// Coda della sessione, debole: quando il dispatcher scioglie i legami
    /// la sessione esce.
    me: WeakUnboundedSender<CallEvent>,
}

impl Runner {
    fn shared(&self) -> &Shared {
        self.sessions.shared()
    }

    fn ari(&self) -> &dyn ServicesAri {
        self.shared().ari.as_ref()
    }

    /// Lega `key` a questa sessione.
    fn bind(&self, key: &str) {
        if let Some(sender) = self.me.upgrade() {
            let sender: Sender = sender;
            self.sessions.bind(key, &sender);
        }
    }

    /// Applica `input` e le risposte che ne seguono.
    async fn drive(&self, session: &mut CallSession, input: Input) {
        let mut next = Some(input);
        while let Some(input) = next.take() {
            for action in session.on(input) {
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
            Action::CreateLeg(request) => {
                // Legata prima di crearla: nessun evento della gamba va perso.
                self.bind(&request.channel_id);
                ari.create_channel(request).await.map(|_| ())
            }
            Action::DialLeg => ari.dial(session.leg(), Some(caller)).await,
            Action::Answer => {
                if let Err(error) = ari.answer(caller).await {
                    tracing::warn!("chiamate: risposta a {caller}: {}", describe(error));
                }
                Ok(())
            }
            // Fino al registro dei comandi (Task 7) la chiamata si registra
            // solo alla risposta, come nel pezzo 4: la sessione chiede
            // `Register` allo squillo e `UpdateRegistry` alla risposta.
            Action::Register if session.state() != State::Talking => Ok(()),
            Action::Register | Action::UpdateRegistry => {
                let linkedid = ari
                    .get_variable(caller, LINKEDID_VAR)
                    .await
                    .ok()
                    .flatten()
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| session.uniqueid().to_string());
                tracing::info!(
                    "chiamate: {bridge} risposta (tenant {}, linkedid {linkedid})",
                    session.slug()
                );
                self.shared().registry.register(CallHandle {
                    tenant: session.slug().to_string(),
                    linkedid,
                    bridge_id: bridge.clone(),
                    caller_channel: caller.to_string(),
                    leg_channel: session.leg().to_string(),
                    answered: true,
                });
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
            Action::DestroyBridge => match ari.destroy_bridge(&bridge).await {
                Err(error) if status(&error) == Some(404) => Ok(()),
                other => other,
            },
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
            // Azioni dei comandi (pezzo 5): le esegue il runner del Task 7.
            // Il runner di oggi non manda alla sessione gli ingressi che le
            // producono (comandi, click-to-call); se ne arrivasse una, vale
            // come fallita.
            Action::DestroyHoldBridge
            | Action::Originate(_)
            | Action::MoveToHold { .. }
            | Action::MoveToMain { .. }
            | Action::StartHoldMusic
            | Action::StopHoldMusic
            | Action::Marker { .. }
            | Action::CreateConsult(_)
            | Action::DialConsult { .. }
            | Action::StartRingTone { .. }
            | Action::StopRingTone
            | Action::Reply(_) => {
                tracing::warn!(
                    "chiamate: {} non ancora eseguita per {caller}",
                    action_name(action)
                );
                return Outcome::Failed;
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
        let channels = match self.ari().channels().await {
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
            self.drive(session, Input::LegAnswered).await;
        }
        for channel in [session.caller().to_string(), session.leg().to_string()] {
            if session.is_finished() {
                break;
            }
            if channel.is_empty() || live.contains(&channel) {
                continue;
            }
            if let Some(input) = session.end_of(&channel) {
                tracing::info!("chiamate: {channel} uscito durante la disconnessione");
                self.drive(session, input).await;
            }
        }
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
