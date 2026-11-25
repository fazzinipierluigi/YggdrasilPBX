//! Parcheggio nell'applicazione `yggdrasil-services` (spec §3). Argomenti
//! di `Stasis()` scritti dal dialplan (`config_gen_services.rs`):
//! - `park,{slug},{lotto},,blind` / `park,{slug},{lotto},{slot},blind`:
//!   trasferimento cieco; la chiamata prende lo slot richiesto se libero,
//!   altrimenti il primo libero, e con il lotto pieno va alla riserva;
//! - `park,{slug},{lotto},,direct`: chiamata diretta al numero del lotto, cioè
//!   la consultazione di un trasferimento assistito. Lo slot è `Reserved` e
//!   annunciato; la consultazione resta da sola in Stasis con la musica
//!   d'attesa, **fuori da ogni bridge** (vincolo 1 della prova: in un bridge
//!   il trasferimento assistito consegna un `Local`). Quando arriva il canale
//!   che la sostituisce (`Transfer`) quello è la chiamata parcheggiata; se la
//!   consultazione riaggancia senza trasferire lo slot torna libero;
//! - `retrieve,{slug},{lotto},{slot}`: un interno riprende lo slot.
//!
//! Ogni chiamata parcheggiata ha un timer nella sua sessione: alla scadenza
//! chiama `expire_parked`, e **solo la sua riuscita** autorizza a spostare la
//! chiamata (`YGG_PARKER` dal record, poi `continue` a `timeout`). La ripresa
//! porta il record a `Connected` con `take_parked`: fra ripresa, scadenza e
//! seconda ripresa vince un solo aggiornamento atomico. La conversazione
//! ripresa vive in un bridge `mixing`; il riaggancio di una parte chiude
//! l'altra e libera lo slot. Lo stato BLF dello slot
//! (`Custom:ygg-{slug}-park-{slot}`) è `INUSE` finché lo slot ha un record.

use super::{ServicesAri, Session, SessionEvent, tenant_db, to_fallback};
use mongodb::Database;
use mongodb::bson::DateTime;
use std::time::Duration;
use tokio::time::Instant;
use yggdrasil_ari::StasisEvent;
use yggdrasil_db::TenantSlug;
use yggdrasil_telephony::config_gen::{
    PARK_FALLBACK_EXTEN, PARK_LIMIT_MARGIN_S, PARK_STEP_VAR, PARK_TIMEOUT_EXTEN, PARKER_VAR,
    park_context, slot_device,
};
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::parking::{
    ParkState, ParkedCall, ParkingLot, claim_slot, expire_parked, find_lot, list_parked,
    park_reserved, pick_slot, release_slot, replace_channel, take_parked,
};

/// Prefisso del bridge di una conversazione ripresa; il resto è un id
/// casuale. Il registro chiamate lo riconosce per unire la chiamata di chi
/// riprende a quella parcheggiata.
pub const PARK_BRIDGE_PREFIX: &str = "ygg-park-";
/// Messaggio di uno slot vuoto (o già ripreso da un altro).
pub const EMPTY_SLOT_SOUND: &str = "sound:pbx-invalidpark";
/// Attesa massima della fine di un messaggio o dell'annuncio dello slot.
const MESSAGE_WAIT: Duration = Duration::from_secs(10);
/// Tentativi di liberare uno slot con MongoDB in errore.
const RELEASE_ATTEMPTS: u32 = 30;
/// Nuovo tentativo dopo un errore di MongoDB alla scadenza.
const RETRY: Duration = Duration::from_secs(1);
/// Variabile di canale con il numero di chi chiama.
const CALLER_VAR: &str = "CALLERID(num)";
/// Limite assoluto di Asterisk sul canale.
const LIMIT_VAR: &str = "TIMEOUT(absolute)";

/// Tenant e lotto di una sessione, solo dagli argomenti.
pub(super) struct Target {
    pub slug: TenantSlug,
    pub db: Database,
    pub lot: ParkingLot,
}

impl Target {
    pub(super) async fn find(session: &Session, slug: &str, lot: &str) -> Option<Target> {
        let (slug, db) = tenant_db(&session.context, slug).await?;
        let lot = match find_lot(&db, lot).await {
            Ok(lot) => lot?,
            Err(error) => {
                tracing::warn!("parcheggio: lotto non letto: {error}");
                return None;
            }
        };
        Some(Target { slug, db, lot })
    }

    fn context(&self) -> String {
        park_context(self.slug.as_str(), &self.lot.name)
    }
}

/// Stato BLF dello slot.
pub(super) async fn set_blf(ari: &dyn ServicesAri, slug: &TenantSlug, slot: u32, in_use: bool) {
    let state = if in_use { "INUSE" } else { "NOT_INUSE" };
    if let Err(error) = ari
        .set_device_state(&slot_device(slug.as_str(), slot), state)
        .await
    {
        tracing::warn!("parcheggio: stato BLF dello slot {slot} non scritto: {error}");
    }
}

/// Libera il BLF dello slot dallo stato in DB: scrive libero, poi rilegge
/// lo slot e, se un nuovo parcheggio lo ha già preso nel frattempo, riscrive
/// occupato.
pub(super) async fn free_blf(ari: &dyn ServicesAri, target: &Target, slot: u32) {
    set_blf(ari, &target.slug, slot, false).await;
    match list_parked(&target.db, None).await {
        Ok(calls) if calls.iter().any(|call| call.slot == slot) => {
            set_blf(ari, &target.slug, slot, true).await;
        }
        Ok(_) => {}
        Err(error) => tracing::warn!("parcheggio: slot non riletto per il BLF: {error}"),
    }
}

/// Toglie il record dello slot ritentando ogni [`RETRY`] se MongoDB è in
/// errore, così non resta un record orfano. `true` se l'ha tolto questa
/// chiamata.
async fn release_with_retry(db: &Database, lot: &str, slot: u32, channel: &str) -> bool {
    for _ in 0..RELEASE_ATTEMPTS {
        match release_slot(db, lot, slot, channel).await {
            Ok(released) => return released,
            Err(error) => {
                tracing::warn!("parcheggio: slot non liberato: {error}; nuovo tentativo");
                tokio::time::sleep(RETRY).await;
            }
        }
    }
    false
}

/// Valore non vuoto di una variabile di canale.
async fn variable(ari: &dyn ServicesAri, channel: &str, name: &str) -> Option<String> {
    ari.get_variable(channel, name)
        .await
        .ok()
        .flatten()
        .filter(|value| !value.is_empty())
}

/// Dice al registro chiamate che `channel` ha preso (`parked`) o ha lasciato
/// per timeout (`timeout`) lo slot: un `ChannelVarset` che il collettore
/// legge. Un errore non ferma il servizio, il registro resta senza il
/// passaggio.
async fn log_step(ari: &dyn ServicesAri, channel: &str, step: &str, lot: &str, slot: u32) {
    if let Err(error) = ari
        .set_variable(channel, PARK_STEP_VAR, &format!("{step}:{lot}:{slot}"))
        .await
    {
        tracing::debug!("parcheggio: passaggio del registro non scritto: {error}");
    }
}

fn after_seconds(seconds: u32) -> DateTime {
    DateTime::from_millis(DateTime::now().timestamp_millis() + i64::from(seconds) * 1000)
}

/// Istante del timer per una scadenza di MongoDB.
fn instant_of(deadline: DateTime) -> Instant {
    let left = deadline.timestamp_millis() - DateTime::now().timestamp_millis();
    Instant::now() + Duration::from_millis(u64::try_from(left).unwrap_or(0))
}

/// Manda il canale a un exten del context del lotto; se non si può, lo chiude.
async fn continue_to(ari: &dyn ServicesAri, channel: &str, target: &Target, exten: &str) {
    if let Err(error) = ari
        .continue_in_dialplan(channel, &target.context(), exten, 1)
        .await
    {
        tracing::warn!("parcheggio: uscita {exten} non raggiunta: {error}; chiuso");
        let _ = ari.hangup(channel).await;
    }
}

/// `park,{slug},{lotto},{slot o vuoto},{blind|direct}`.
pub async fn park(session: Session, args: &[String]) {
    let parsed = match args {
        [_, slug, lot, slot, mode] => {
            let requested = if slot.is_empty() {
                Ok(None)
            } else {
                slot.parse::<u32>().map(Some)
            };
            match (requested, mode.as_str()) {
                (Ok(requested), "blind") => Some((slug, lot, requested, true)),
                (Ok(None), "direct") => Some((slug, lot, None, false)),
                _ => None,
            }
        }
        _ => None,
    };
    let target = match parsed {
        Some((slug, lot, _, _)) => Target::find(&session, slug, lot).await,
        None => None,
    };
    let (Some(target), Some((_, _, requested, blind))) = (target, parsed) else {
        tracing::warn!("parcheggio: argomenti non validi; ramo di riserva");
        to_fallback(session.ari.as_ref(), &session.channel).await;
        return;
    };
    if blind {
        park_blind(session, target, requested).await;
    } else {
        consultation(session, target).await;
    }
}

/// Occupa uno slot (quello richiesto se libero, altrimenti il primo libero)
/// con `call`; `None` con il lotto pieno o MongoDB in errore.
async fn claim(target: &Target, requested: Option<u32>, mut call: ParkedCall) -> Option<u32> {
    // Un tentativo per slot: chi perde una gara riprova con lo slot dopo.
    for _ in 0..=target.lot.slot_count {
        let occupied = match list_parked(&target.db, Some(&target.lot.name)).await {
            Ok(calls) => calls.into_iter().map(|call| call.slot).collect(),
            Err(error) => {
                tracing::warn!("parcheggio: slot non letti: {error}");
                return None;
            }
        };
        let slot = pick_slot(&target.lot, requested, &occupied)?;
        call.slot = slot;
        match claim_slot(&target.db, &call).await {
            Ok(true) => return Some(slot),
            Ok(false) => continue,
            Err(error) => {
                tracing::warn!("parcheggio: slot non occupato: {error}");
                return None;
            }
        }
    }
    None
}

fn new_call(
    target: &Target,
    channel: &str,
    state: ParkState,
    parker: Option<String>,
) -> ParkedCall {
    ParkedCall {
        lot: target.lot.name.clone(),
        slot: 0,
        channel: channel.to_string(),
        state,
        parked_by: parker,
        caller: String::new(),
        parked_at: DateTime::now(),
        deadline: after_seconds(target.lot.timeout_s),
        bridge: None,
    }
}

async fn park_blind(session: Session, target: Target, requested: Option<u32>) {
    let ari = session.ari.clone();
    let channel = session.channel.clone();
    let parker = variable(ari.as_ref(), &channel, PARKER_VAR).await;
    let mut call = new_call(&target, &channel, ParkState::Parked, parker);
    call.caller = variable(ari.as_ref(), &channel, CALLER_VAR)
        .await
        .unwrap_or_default();
    let Some(slot) = claim(&target, requested, call).await else {
        continue_to(ari.as_ref(), &channel, &target, PARK_FALLBACK_EXTEN).await;
        return;
    };
    if let Err(error) = ari.answer(&channel).await {
        tracing::debug!("parcheggio: risposta: {error}");
    }
    if let Err(error) = ari
        .start_moh(&channel, target.lot.music_class.as_deref())
        .await
    {
        tracing::warn!("parcheggio: musica d'attesa non avviata: {error}");
    }
    set_blf(ari.as_ref(), &target.slug, slot, true).await;
    log_step(ari.as_ref(), &channel, "parked", &target.lot.name, slot).await;
    let deadline = after_seconds(target.lot.timeout_s);
    parked(session, target, slot, channel, deadline).await;
}

/// Consultazione: slot `Reserved`, annuncio, attesa del trasferimento.
async fn consultation(session: Session, target: Target) {
    let ari = session.ari.clone();
    let channel = session.channel.clone();
    let parker = variable(ari.as_ref(), &channel, PARKER_VAR).await;
    let call = new_call(&target, &channel, ParkState::Reserved, parker);
    let Some(slot) = claim(&target, None, call).await else {
        continue_to(ari.as_ref(), &channel, &target, PARK_FALLBACK_EXTEN).await;
        return;
    };
    if let Err(error) = ari.answer(&channel).await {
        tracing::debug!("parcheggio: risposta: {error}");
    }
    set_blf(ari.as_ref(), &target.slug, slot, true).await;
    let mut announcing = None;
    if target.lot.announce_slot {
        let id = format!("ygg-park-{}", uuid::Uuid::new_v4().simple());
        match ari.play(&channel, &id, &[format!("digits:{slot}")]).await {
            Ok(()) => announcing = Some(id),
            Err(error) => tracing::warn!("parcheggio: annuncio dello slot non riprodotto: {error}"),
        }
    }
    if announcing.is_none() {
        start_moh(ari.as_ref(), &channel, &target).await;
    }
    reserved(session, target, slot, announcing).await;
}

async fn start_moh(ari: &dyn ServicesAri, channel: &str, target: &Target) {
    if let Err(error) = ari
        .start_moh(channel, target.lot.music_class.as_deref())
        .await
    {
        tracing::warn!("parcheggio: musica d'attesa non avviata: {error}");
    }
}

/// Attesa della consultazione sullo slot prenotato; `announcing` è l'id
/// dell'annuncio in corso, dopo il quale parte la musica d'attesa.
pub(super) async fn reserved(
    mut session: Session,
    target: Target,
    slot: u32,
    mut announcing: Option<String>,
) {
    let ari = session.ari.clone();
    let consult = session.channel.clone();
    let mut announce_until = announcing.as_ref().map(|_| Instant::now() + MESSAGE_WAIT);
    loop {
        let event = match announce_until {
            Some(until) => tokio::select! {
                event = session.next() => event,
                () = tokio::time::sleep_until(until) => {
                    announcing = None;
                    announce_until = None;
                    start_moh(ari.as_ref(), &consult, &target).await;
                    continue;
                }
            },
            None => session.next().await,
        };
        match event {
            Some(SessionEvent::Stasis(StasisEvent::PlaybackFinished { id }))
                if announcing.as_deref() == Some(id.as_str()) =>
            {
                announcing = None;
                announce_until = None;
                start_moh(ari.as_ref(), &consult, &target).await;
            }
            Some(SessionEvent::Stasis(StasisEvent::Transfer {
                channel,
                replaced: Some(replaced),
            })) if replaced == consult => {
                let caller = variable(ari.as_ref(), &channel, CALLER_VAR)
                    .await
                    .unwrap_or_default();
                let deadline = after_seconds(target.lot.timeout_s);
                match park_reserved(
                    &target.db,
                    &target.lot.name,
                    slot,
                    &consult,
                    &channel,
                    &caller,
                    deadline,
                )
                .await
                {
                    Ok(true) => {
                        // La musica avviata sulla consultazione passa al canale
                        // nuovo (prova a1); si riavvia comunque, per il caso
                        // del trasferimento durante l'annuncio.
                        start_moh(ari.as_ref(), &channel, &target).await;
                        // Il limite armato all'ingresso della consultazione
                        // passa a B (prova a3): riparte da adesso.
                        renew_limit(ari.as_ref(), &channel, deadline).await;
                        log_step(ari.as_ref(), &channel, "parked", &target.lot.name, slot).await;
                        parked(session, target, slot, channel, deadline).await;
                    }
                    Ok(false) => {
                        tracing::warn!("parcheggio: slot {slot} non più prenotato; riserva");
                        continue_to(ari.as_ref(), &channel, &target, PARK_FALLBACK_EXTEN).await;
                    }
                    Err(error) => {
                        // La prenotazione non deve restare: si prova a
                        // toglierla, e la chiamata va comunque alla riserva.
                        tracing::warn!("parcheggio: slot {slot} non parcheggiato: {error}");
                        if release_with_retry(&target.db, &target.lot.name, slot, &consult).await {
                            free_blf(ari.as_ref(), &target, slot).await;
                        }
                        continue_to(ari.as_ref(), &channel, &target, PARK_FALLBACK_EXTEN).await;
                    }
                }
                return;
            }
            Some(SessionEvent::Stasis(
                StasisEvent::End { channel } | StasisEvent::Destroyed { channel, .. },
            )) if channel == consult => {
                if release_with_retry(&target.db, &target.lot.name, slot, &consult).await {
                    free_blf(ari.as_ref(), &target, slot).await;
                }
                return;
            }
            Some(SessionEvent::Stop) | None => return,
            Some(_) => {}
        }
    }
}

/// Chiamata `channel` parcheggiata sullo slot, con la scadenza `deadline`.
pub(super) async fn parked(
    mut session: Session,
    target: Target,
    slot: u32,
    channel: String,
    deadline: DateTime,
) {
    let ari = session.ari.clone();
    let lot = target.lot.name.clone();
    let mut timer = Some(instant_of(deadline));
    loop {
        let event = match timer {
            Some(at) => tokio::select! {
                event = session.next() => event,
                () = tokio::time::sleep_until(at) => {
                    match expire_parked(&target.db, &lot, slot, DateTime::now()).await {
                        // Solo questa riuscita sposta la chiamata.
                        Ok(Some(call)) => {
                            timeout_exit(ari.as_ref(), &target, &call).await;
                            return;
                        }
                        Ok(None) => timer = still_parked(&target, slot, &channel).await,
                        Err(error) => {
                            tracing::warn!("parcheggio: scadenza non letta: {error}");
                            timer = Some(Instant::now() + RETRY);
                        }
                    }
                    continue;
                }
            },
            None => session.next().await,
        };
        match event {
            Some(SessionEvent::Stasis(
                StasisEvent::End { channel: gone } | StasisEvent::Destroyed { channel: gone, .. },
            )) if gone == channel => {
                if release_with_retry(&target.db, &lot, slot, &channel).await {
                    free_blf(ari.as_ref(), &target, slot).await;
                }
                return;
            }
            Some(SessionEvent::Stop) | None => return,
            Some(_) => {}
        }
    }
}

/// Dopo una scadenza mancata: il nuovo timer se la chiamata è ancora
/// parcheggiata (scadenza non ancora raggiunta), nessuno se è stata ripresa
/// (arriverà `Stop`) o non c'è più; con MongoDB in errore, un nuovo
/// tentativo dopo [`RETRY`].
async fn still_parked(target: &Target, slot: u32, channel: &str) -> Option<Instant> {
    let calls = match list_parked(&target.db, Some(&target.lot.name)).await {
        Ok(calls) => calls,
        Err(error) => {
            // Si riprova: la scadenza resta l'unica uscita della chiamata.
            tracing::warn!("parcheggio: slot non letti: {error}");
            return Some(Instant::now() + RETRY);
        }
    };
    let call = calls
        .into_iter()
        .find(|call| call.slot == slot && call.channel == channel)?;
    (call.state == ParkState::Parked)
        .then(|| instant_of(call.deadline).max(Instant::now() + Duration::from_millis(100)))
}

/// Uscita al timeout: il record è già tolto da `expire_parked`, lo slot è
/// libero. `YGG_PARKER` è chi ha parcheggiato, se è ancora un interno del
/// tenant, altrimenti vuoto (il dialplan va alla riserva del lotto).
async fn timeout_exit(ari: &dyn ServicesAri, target: &Target, call: &ParkedCall) {
    let mut parker = String::new();
    if let Some(number) = &call.parked_by
        && let Ok(Some(_)) = find_extension(&target.db, number).await
    {
        parker = number.clone();
    }
    if let Err(error) = ari.set_variable(&call.channel, PARKER_VAR, &parker).await {
        tracing::warn!("parcheggio: chi ha parcheggiato non scritto: {error}");
    }
    if let Err(error) = ari.stop_moh(&call.channel).await {
        tracing::debug!("parcheggio: musica d'attesa: {error}");
    }
    free_blf(ari, target, call.slot).await;
    log_step(ari, &call.channel, "timeout", &target.lot.name, call.slot).await;
    continue_to(ari, &call.channel, target, PARK_TIMEOUT_EXTEN).await;
}

/// Rinnova il limite assoluto di Asterisk: tempo residuo più il margine.
pub(super) async fn renew_limit(ari: &dyn ServicesAri, channel: &str, deadline: DateTime) {
    let left = (deadline.timestamp_millis() - DateTime::now().timestamp_millis()).max(0);
    let seconds = u32::try_from((left + 999) / 1000).unwrap_or(u32::MAX);
    let limit = seconds.saturating_add(PARK_LIMIT_MARGIN_S).to_string();
    if let Err(error) = ari.set_variable(channel, LIMIT_VAR, &limit).await {
        tracing::warn!("parcheggio: limite assoluto non rinnovato: {error}");
    }
}

/// `retrieve,{slug},{lotto},{slot}`.
pub async fn retrieve(session: Session, args: &[String]) {
    let parsed = match args {
        [_, slug, lot, slot] => slot.parse::<u32>().ok().map(|slot| (slug, lot, slot)),
        _ => None,
    };
    let target = match parsed {
        Some((slug, lot, _)) => Target::find(&session, slug, lot).await,
        None => None,
    };
    let (Some(target), Some((_, _, slot))) = (target, parsed) else {
        tracing::warn!("ripresa: argomenti non validi; ramo di riserva");
        to_fallback(session.ari.as_ref(), &session.channel).await;
        return;
    };
    let bridge = format!("{PARK_BRIDGE_PREFIX}{}", uuid::Uuid::new_v4().simple());
    match take_parked(
        &target.db,
        &target.lot.name,
        slot,
        ParkState::Connected,
        Some(&bridge),
    )
    .await
    {
        Ok(Some(call)) => connect(session, target, call, bridge).await,
        Ok(None) => refuse(session).await,
        Err(error) => {
            tracing::warn!("ripresa: slot non letto: {error}");
            refuse(session).await;
        }
    }
}

/// Slot vuoto o ripreso da un altro: messaggio e chiusura.
async fn refuse(mut session: Session) {
    let ari = session.ari.clone();
    let channel = session.channel.clone();
    if let Err(error) = ari.answer(&channel).await {
        tracing::debug!("ripresa: risposta: {error}");
    }
    let id = format!("ygg-park-{}", uuid::Uuid::new_v4().simple());
    if ari
        .play(&channel, &id, &[EMPTY_SLOT_SOUND.to_string()])
        .await
        .is_ok()
    {
        let finished = async {
            loop {
                match session.next().await {
                    Some(SessionEvent::Stasis(StasisEvent::PlaybackFinished { id: done }))
                        if done == id =>
                    {
                        return true;
                    }
                    Some(SessionEvent::Stasis(StasisEvent::End { .. }))
                    | Some(SessionEvent::Stop)
                    | None => return false,
                    Some(_) => {}
                }
            }
        };
        // Scaduta l'attesa si chiude comunque.
        if !tokio::time::timeout(MESSAGE_WAIT, finished)
            .await
            .unwrap_or(true)
        {
            return;
        }
    }
    if let Err(error) = ari.hangup(&channel).await {
        tracing::debug!("riaggancio: {error}");
    }
}

/// Ripresa vinta: bridge con la chiamata parcheggiata e chi riprende.
async fn connect(session: Session, target: Target, call: ParkedCall, bridge: String) {
    let ari = session.ari.clone();
    let retriever = session.channel.clone();
    let parked_channel = call.channel.clone();
    // La sessione del parcheggio riceve `Stop`: i canali sono di questa.
    session.bind(&parked_channel);
    if let Err(error) = ari.answer(&retriever).await {
        tracing::debug!("ripresa: risposta: {error}");
    }
    let joined = async {
        ari.create_bridge(&bridge, "mixing").await?;
        if let Err(error) = ari.stop_moh(&parked_channel).await {
            tracing::debug!("ripresa: musica d'attesa: {error}");
        }
        // La conversazione non ha più il limite del parcheggio.
        ari.set_variable(&parked_channel, LIMIT_VAR, "0").await?;
        ari.add_to_bridge(&bridge, &parked_channel, None, false)
            .await?;
        ari.add_to_bridge(&bridge, &retriever, None, false).await
    };
    if let Err(error) = joined.await {
        tracing::warn!("ripresa: collegamento non riuscito: {error}");
        let _ = ari.hangup(&retriever).await;
        let _ = ari.destroy_bridge(&bridge).await;
        // Il record (ora `Connected`) si toglie e la chiamata esce come allo
        // scadere del timeout: non resta mai senza uscita. `take_parked` ha
        // dato a questa sessione l'autorità sulla chiamata; solo `Ok(false)`
        // (la chiamata ha riagganciato e il record è già tolto) la toglie.
        match release_slot(&target.db, &target.lot.name, call.slot, &parked_channel).await {
            Ok(false) => {}
            Ok(true) => timeout_exit(ari.as_ref(), &target, &call).await,
            Err(error) => {
                tracing::warn!("ripresa: slot non liberato: {error}; uscita di timeout");
                timeout_exit(ari.as_ref(), &target, &call).await;
            }
        }
        return;
    }
    conversation(
        session,
        target,
        call.slot,
        bridge,
        vec![parked_channel.clone(), retriever],
        parked_channel,
    )
    .await;
}

/// Conversazione ripresa: `parties` sono i canali nel bridge, `recorded` il
/// canale del record dello slot. Un trasferimento di una parte mette il
/// canale nuovo al suo posto (vincolo 3 della prova: può essere un `Local`);
/// il riaggancio di una parte chiude le altre e libera lo slot.
pub(super) async fn conversation(
    mut session: Session,
    target: Target,
    slot: u32,
    bridge: String,
    mut parties: Vec<String>,
    mut recorded: String,
) {
    let ari = session.ari.clone();
    let lot = target.lot.name.clone();
    loop {
        match session.next().await {
            Some(SessionEvent::Stasis(StasisEvent::Transfer {
                channel,
                replaced: Some(replaced),
            })) if parties.contains(&replaced) => {
                for party in parties.iter_mut().filter(|party| **party == replaced) {
                    *party = channel.clone();
                }
                if replaced == recorded {
                    match replace_channel(&target.db, &lot, slot, &replaced, &channel).await {
                        Ok(_) => recorded = channel,
                        Err(error) => {
                            tracing::warn!("ripresa: canale dello slot non aggiornato: {error}");
                        }
                    }
                }
            }
            Some(SessionEvent::Stasis(
                StasisEvent::End { channel } | StasisEvent::Destroyed { channel, .. },
            )) if parties.contains(&channel) => {
                for party in parties.iter().filter(|party| **party != channel) {
                    if let Err(error) = ari.hangup(party).await {
                        tracing::debug!("riaggancio: {error}");
                    }
                }
                if let Err(error) = ari.destroy_bridge(&bridge).await {
                    tracing::debug!("ripresa: bridge: {error}");
                }
                if release_with_retry(&target.db, &lot, slot, &recorded).await {
                    free_blf(ari.as_ref(), &target, slot).await;
                }
                return;
            }
            Some(SessionEvent::Stop) | None => return,
            Some(_) => {}
        }
    }
}
