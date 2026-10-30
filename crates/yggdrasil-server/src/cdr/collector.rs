//! Collettore del registro chiamate: trasforma gli eventi ARI
//! ([`CallEvent`]) in chiamate concluse ([`CompletedCall`]) con il percorso
//! ordinato dei passaggi ([`RawStep`]).
//!
//! È puro: nessun I/O e nessun accesso al database. Tenant, nomi degli
//! interni e natura definitiva dei numeri li risolve chi riceve le chiamate
//! concluse, a partire dai dati grezzi dei canali ([`ChannelInfo`]).
//!
//! **Raggruppamento.** Una chiamata è l'insieme dei canali con lo stesso
//! `linkedid` (`channelvars["CHANNEL(linkedid)"]`, richiesto in `ari.conf`).
//! Un canale già visto resta nella sua chiamata anche se Asterisk gliene
//! cambia il `linkedid` entrando in un bridge. Ripiego se il `linkedid`
//! manca: il `peer` di un `Dial` si unisce alla chiamata del suo `caller`;
//! ogni altro canale fa chiamata a sé con il proprio id come `linkedid`.
//!
//! **Chiusura.** Una chiamata si chiude quando l'ultimo suo canale è
//! distrutto. Alla perdita della sessione ARI (`Disconnected`) le chiamate
//! aperte diventano incomplete; alla sessione successiva (`Connected`) quelle
//! senza più canali nell'istantanea si chiudono come `Interrupted`, e i
//! canali sconosciuti dell'istantanea aprono una chiamata già incompleta.
//! [`Collector::shutdown`] chiude tutte le aperte come `Interrupted`. Una
//! chiamata interrotta non riceve passaggi inventati: niente uscita dalla
//! coda né chiusura di squilli rimasti aperti.
//!
//! **Trasferimenti.** Il cieco è un passaggio `transfer` della stessa
//! chiamata. Con consultazione, i canali della chiamata di consultazione
//! passano alla chiamata del chiamante originale (quella del `transferee`),
//! che riceve un solo passaggio `transfer`; la consultazione non produce
//! record e i suoi passaggi non entrano nel percorso.
//!
//! I log riportano solo id dei canali e `linkedid`: mai numeri né nomi.

use std::collections::{HashMap, HashSet};

use yggdrasil_ari::{AriCallEvent, AriChannel, CallEvent, parse_ari_time_ms};
use yggdrasil_telephony::cdr::record::{Direction, OutcomeKind};

/// Nome dei `UserEvent` scritti nel dialplan generato.
const MARKER_EVENT: &str = "YggStep";
/// Prefisso del context in cui nasce una chiamata in entrata da un trunk.
const TRUNK_CONTEXT_PREFIX: &str = "from-trunk-";
/// Stati intermedi di un `Dial`: lo squillo resta aperto.
const DIAL_PROGRESS: [&str; 3] = ["RINGING", "PROGRESS", "PROCEEDING"];
/// Cause Q.850 di una chiusura regolare: normale, occupato, nessuna
/// risposta, rifiutata.
const REGULAR_CAUSES: [i32; 4] = [16, 17, 19, 21];

/// Dati grezzi di un canale della chiamata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelInfo {
    pub id: String,
    /// Nome del canale, per esempio `PJSIP/acme-100-00000001`.
    pub name: String,
    /// Endpoint del canale (`acme-100`), dal nome.
    pub endpoint: String,
    /// Context e exten del dialplan alla prima apparizione del canale.
    pub context: String,
    pub exten: String,
    /// CallerID alla prima apparizione (il dialplan in uscita lo cambia).
    pub caller_number: String,
    pub caller_name: String,
    /// Ultima linea connessa nota.
    pub connected_number: String,
    pub connected_name: String,
}

/// Passaggio del percorso, con l'istante assoluto in millisecondi Unix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawStep {
    pub at_ms: i64,
    pub kind: String,
    pub subject: String,
    /// `subject` è un numero esterno (da censurare). Per i trasferimenti è
    /// una stima del collettore: chi conosce gli interni del tenant la
    /// corregge.
    pub subject_external: bool,
    pub outcome: Option<String>,
    pub duration_ms: Option<i64>,
    pub detail: Option<String>,
}

/// Chiamata conclusa, pronta per diventare un record.
#[derive(Debug, Clone, PartialEq)]
pub struct CompletedCall {
    pub linkedid: String,
    pub channels: Vec<ChannelInfo>,
    pub started_ms: i64,
    pub answered_ms: Option<i64>,
    pub ended_ms: i64,
    pub direction: Direction,
    /// CallerID del primo canale.
    pub caller_number: String,
    pub caller_name: String,
    /// In entrata il DID e il nome della rotta; altrimenti il numero
    /// composto dal primo canale e nessun nome.
    pub callee_number: String,
    pub callee_name: String,
    pub outcome: OutcomeKind,
    /// Interno (senza slug) che ha risposto per primo.
    pub answered_by: Option<String>,
    pub incomplete: bool,
    pub steps: Vec<RawStep>,
}

/// Stato di un canale dentro una chiamata aperta.
#[derive(Debug)]
struct ChannelState {
    info: ChannelInfo,
    /// Canale verso o da un trunk (entrata da `from-trunk-…` o squillo
    /// verso `…@{slug}-{trunk}`).
    trunk: bool,
    live: bool,
    /// Primo `ChannelHangupRequest`: istante e causa.
    hangup_request: Option<(i64, Option<i32>)>,
    /// `ChannelDestroyed`: istante, causa e testo.
    destroyed: Option<(i64, i32, String)>,
}

/// Coda in cui il chiamante sta aspettando.
#[derive(Debug)]
struct OpenQueue {
    number: String,
    entered_ms: i64,
    /// Canale che ha incontrato il marcatore (il chiamante in coda).
    channel: String,
}

#[derive(Debug)]
struct OpenCall {
    linkedid: String,
    /// Chiamata aperta senza `linkedid` (vedi il ripiego nel modulo).
    without_linkedid: bool,
    channels: Vec<ChannelState>,
    started_ms: i64,
    last_ms: i64,
    answered_ms: Option<i64>,
    answered_by: Option<String>,
    incomplete: bool,
    steps: Vec<RawStep>,
    /// Squilli aperti: peer → indice del passaggio.
    open_rings: HashMap<String, usize>,
    /// Soggetto di ogni squillo: peer → (soggetto, esterno).
    ring_subjects: HashMap<String, (String, bool)>,
    /// Stato finale di ogni squillo chiuso dal `Dial`: peer → `dialstatus`.
    ring_status: HashMap<String, String>,
    /// Peer dell'ultimo squillo iniziato.
    last_ring_peer: Option<String>,
    any_dial: bool,
    queue: Option<OpenQueue>,
    queue_entered: bool,
    outbound: bool,
    inbound_route: Option<String>,
    did: Option<String>,
    /// Canali che hanno risposto (squillo con `ANSWER` o destinatario di un
    /// trasferimento con consultazione).
    answered_peers: Vec<String>,
    /// Canali che hanno trasferito: la loro uscita non è la chiusura.
    transferers: HashSet<String>,
}

/// Accumulatore delle chiamate aperte.
#[derive(Debug, Default)]
pub struct Collector {
    /// Chiamate aperte per chiave (il `linkedid` della chiamata).
    calls: HashMap<String, OpenCall>,
    /// Canale → chiave della chiamata.
    channel_call: HashMap<String, String>,
    /// `linkedid` di una chiamata unita a un'altra → chiave della seconda.
    aliases: HashMap<String, String>,
    /// Istante dell'ultimo evento visto.
    last_ms: i64,
}

impl Collector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applica un messaggio del flusso ARI; restituisce le chiamate che ha
    /// concluso.
    pub fn apply(&mut self, event: CallEvent) -> Vec<CompletedCall> {
        match event {
            CallEvent::Connected { channels } => self.connected(channels),
            CallEvent::Disconnected => {
                for call in self.calls.values_mut() {
                    call.incomplete = true;
                }
                tracing::debug!(
                    open = self.calls.len(),
                    "sessione ARI chiusa: chiamate aperte segnate incomplete"
                );
                Vec::new()
            }
            CallEvent::Event { at_ms, event } => {
                self.last_ms = self.last_ms.max(at_ms);
                self.event(at_ms, event)
            }
        }
    }

    /// Chiude tutte le chiamate aperte come `Interrupted` e incomplete.
    pub fn shutdown(&mut self) -> Vec<CompletedCall> {
        let keys: Vec<String> = self.calls.keys().cloned().collect();
        let mut done: Vec<CompletedCall> = keys
            .into_iter()
            .filter_map(|key| self.close(&key, true))
            .collect();
        sort_calls(&mut done);
        done
    }

    fn connected(&mut self, channels: Vec<AriChannel>) -> Vec<CompletedCall> {
        let present: HashSet<&str> = channels.iter().map(|c| c.id.as_str()).collect();
        let mut vanished = Vec::new();
        for (key, call) in &mut self.calls {
            for channel in call.channels.iter_mut().filter(|c| c.live) {
                if !present.contains(channel.info.id.as_str()) {
                    channel.live = false;
                    call.incomplete = true;
                }
            }
            if call.channels.iter().all(|c| !c.live) {
                vanished.push(key.clone());
            }
        }
        let mut done: Vec<CompletedCall> = vanished
            .iter()
            .filter_map(|key| self.close(key, true))
            .collect();
        sort_calls(&mut done);

        for channel in &channels {
            if !self.channel_call.contains_key(&channel.id) {
                let at_ms = parse_ari_time_ms(&channel.creationtime).unwrap_or(self.last_ms);
                let key = self.call_key(channel, at_ms, false, None);
                if let Some(call) = self.calls.get_mut(&key) {
                    call.incomplete = true;
                }
                tracing::debug!(
                    channel = channel.id.as_str(),
                    linkedid = key.as_str(),
                    "canale sconosciuto nell'istantanea ARI: chiamata incompleta"
                );
            }
        }
        done
    }

    fn event(&mut self, at_ms: i64, event: AriCallEvent) -> Vec<CompletedCall> {
        match event {
            AriCallEvent::ChannelCreated(channel) => {
                let key = self.call_key(&channel, at_ms, true, None);
                self.touch(&key, at_ms);
            }
            AriCallEvent::ChannelStateChange(channel)
            | AriCallEvent::ChannelEnteredBridge { channel, .. }
            | AriCallEvent::ChannelLeftBridge { channel, .. } => {
                let key = self.call_key(&channel, at_ms, false, None);
                self.touch(&key, at_ms);
            }
            AriCallEvent::ChannelHangupRequest { channel, cause } => {
                let key = self.call_key(&channel, at_ms, false, None);
                self.touch(&key, at_ms);
                if let Some(call) = self.calls.get_mut(&key) {
                    if let Some(state) = call.channel_mut(&channel.id)
                        && state.hangup_request.is_none()
                    {
                        state.hangup_request = Some((at_ms, cause));
                    }
                    call.caller_left_queue(&channel.id, at_ms);
                }
            }
            AriCallEvent::ChannelDestroyed {
                channel,
                cause,
                cause_txt,
            } => return self.destroyed(at_ms, &channel, cause, cause_txt),
            AriCallEvent::Dial {
                caller,
                peer,
                dialstring,
                dialstatus,
            } => self.dial(at_ms, caller.as_ref(), &peer, &dialstring, &dialstatus),
            AriCallEvent::ChannelUserevent {
                channel,
                eventname,
                userevent,
            } => {
                let key = self.call_key(&channel, at_ms, false, None);
                self.touch(&key, at_ms);
                if eventname == MARKER_EVENT
                    && let Some(call) = self.calls.get_mut(&key)
                {
                    let get = |k: &str| userevent.get(k).cloned().unwrap_or_default();
                    call.marker(at_ms, &channel.id, &get("kind"), get);
                }
            }
            AriCallEvent::ChannelVarset {
                channel: Some(channel),
                variable,
                ..
            } => {
                // Solo `QUEUESTATUS` interessa: nessuna chiamata nuova per
                // le altre variabili.
                if variable == "QUEUESTATUS" {
                    let key = self.call_key(&channel, at_ms, false, None);
                    self.touch(&key, at_ms);
                    if let Some(call) = self.calls.get_mut(&key) {
                        call.caller_left_queue(&channel.id, at_ms);
                    }
                }
            }
            AriCallEvent::ChannelVarset { channel: None, .. } => {}
            AriCallEvent::BridgeBlindTransfer {
                channel,
                exten,
                result,
                ..
            } => {
                let key = self.call_key(&channel, at_ms, false, None);
                self.touch(&key, at_ms);
                if let Some(call) = self.calls.get_mut(&key) {
                    call.transferers.insert(channel.id.clone());
                    let external = !call.is_extension_like(&exten);
                    call.steps.push(RawStep {
                        at_ms,
                        kind: "transfer".to_string(),
                        subject: exten,
                        subject_external: external,
                        outcome: non_empty(result),
                        duration_ms: None,
                        detail: Some("cieco".to_string()),
                    });
                }
            }
            AriCallEvent::BridgeAttendedTransfer {
                transferer_first_leg,
                transferer_second_leg,
                transferee,
                transfer_target,
                result,
            } => self.attended_transfer(
                at_ms,
                &transferer_first_leg,
                &transferer_second_leg,
                transferee.as_ref(),
                transfer_target.as_ref(),
                result,
            ),
        }
        Vec::new()
    }

    fn destroyed(
        &mut self,
        at_ms: i64,
        channel: &AriChannel,
        cause: i32,
        cause_txt: String,
    ) -> Vec<CompletedCall> {
        // Un canale mai visto e senza chiamata aperta: non c'è nulla da
        // ricostruire, nessuna chiamata nuova solo per chiuderla.
        let known = self.channel_call.contains_key(&channel.id)
            || channel
                .linkedid()
                .is_some_and(|l| self.calls.contains_key(self.resolve_alias(l)));
        if !known {
            tracing::debug!(
                channel = channel.id.as_str(),
                "canale distrutto mai visto: ignorato"
            );
            return Vec::new();
        }
        let key = self.call_key(channel, at_ms, false, None);
        self.touch(&key, at_ms);
        let Some(call) = self.calls.get_mut(&key) else {
            return Vec::new();
        };
        if let Some(state) = call.channel_mut(&channel.id) {
            state.live = false;
            state.destroyed = Some((at_ms, cause, cause_txt));
        }
        call.caller_left_queue(&channel.id, at_ms);
        // Squillo senza `Dial` finale: il peer se n'è andato senza
        // rispondere.
        if let Some(index) = call.open_rings.remove(&channel.id)
            && let Some(step) = call.steps.get_mut(index)
        {
            step.outcome = Some("nessuna risposta".to_string());
            step.duration_ms = Some(at_ms - step.at_ms);
        }
        if call.channels.iter().any(|c| c.live) {
            return Vec::new();
        }
        self.close(&key, false).into_iter().collect()
    }

    fn dial(
        &mut self,
        at_ms: i64,
        caller: Option<&AriChannel>,
        peer: &AriChannel,
        dialstring: &str,
        dialstatus: &str,
    ) {
        let caller_key = caller.map(|c| self.call_key(c, at_ms, false, None));
        let mut key = self.call_key(peer, at_ms, false, caller_key.clone());
        // Ripiego senza `linkedid`: il peer, nato come chiamata a sé, passa
        // alla chiamata del caller.
        if let Some(caller_key) = caller_key
            && caller_key != key
            && self.calls.get(&key).is_some_and(|c| {
                c.without_linkedid && c.linkedid == peer.id && c.channels.len() == 1
            })
        {
            self.merge(&caller_key, &key, true);
            key = caller_key;
        }
        self.touch(&key, at_ms);
        let Some(call) = self.calls.get_mut(&key) else {
            return;
        };
        call.any_dial = true;
        if dialstatus.is_empty() {
            if call.open_rings.contains_key(&peer.id) {
                return;
            }
            let (subject, external) = ring_subject(&peer.name, dialstring);
            if external && let Some(state) = call.channel_mut(&peer.id) {
                state.trunk = true;
            }
            call.ring_subjects
                .insert(peer.id.clone(), (subject.clone(), external));
            call.open_rings.insert(peer.id.clone(), call.steps.len());
            call.last_ring_peer = Some(peer.id.clone());
            call.steps.push(RawStep {
                at_ms,
                kind: "ring".to_string(),
                subject,
                subject_external: external,
                outcome: None,
                duration_ms: None,
                detail: None,
            });
            return;
        }
        if DIAL_PROGRESS.contains(&dialstatus) {
            return;
        }
        if let Some(index) = call.open_rings.remove(&peer.id)
            && let Some(step) = call.steps.get_mut(index)
        {
            step.outcome = Some(ring_outcome(dialstatus).to_string());
            step.duration_ms = Some(at_ms - step.at_ms);
        }
        call.ring_status
            .insert(peer.id.clone(), dialstatus.to_string());
        if dialstatus == "ANSWER" {
            call.answered_ms.get_or_insert(at_ms);
            let trunk = call.channel_mut(&peer.id).is_some_and(|c| c.trunk);
            if call.answered_by.is_none() && !trunk {
                call.answered_by = Some(identifier(&endpoint_of(&peer.name)).to_string());
            }
            call.answered_peers.push(peer.id.clone());
            if let Some(queue) = call.queue.take() {
                call.steps.push(queue_leave(queue, at_ms, "risposta"));
            }
        }
    }

    fn attended_transfer(
        &mut self,
        at_ms: i64,
        first_leg: &AriChannel,
        second_leg: &AriChannel,
        transferee: Option<&AriChannel>,
        target: Option<&AriChannel>,
        result: String,
    ) {
        let main = match transferee {
            Some(transferee) => self.call_key(transferee, at_ms, false, None),
            None => self.call_key(first_leg, at_ms, false, None),
        };
        let first_key = self.call_key(first_leg, at_ms, false, None);
        let other = self.call_key(second_leg, at_ms, false, None);
        let target_key = target.map(|t| self.call_key(t, at_ms, false, None));

        // Oggetto del passaggio: lo squillo verso il destinatario (nella
        // consultazione), altrimenti il numero composto per consultare.
        let ring = target.and_then(|t| {
            [&other, &main]
                .into_iter()
                .chain(target_key.as_ref())
                .filter_map(|k| self.calls.get(k))
                .find_map(|c| c.ring_subjects.get(&t.id).cloned())
        });
        let consulted = self
            .calls
            .get(&other)
            .and_then(|c| c.channels.iter().find(|s| s.info.id == second_leg.id))
            .map(|s| s.info.exten.clone());

        for key in [Some(first_key), Some(other), target_key]
            .into_iter()
            .flatten()
        {
            if key != main && self.calls.contains_key(&key) {
                self.merge(&main, &key, false);
            }
        }
        self.touch(&main, at_ms);
        let Some(call) = self.calls.get_mut(&main) else {
            return;
        };
        call.transferers.insert(first_leg.id.clone());
        call.transferers.insert(second_leg.id.clone());
        if let Some(target) = target {
            call.answered_peers.push(target.id.clone());
        }
        let (subject, external) = match (ring, target) {
            (Some(ring), _) => ring,
            (None, Some(target)) => {
                let trunk = call.channel_mut(&target.id).is_some_and(|c| c.trunk);
                (identifier(&endpoint_of(&target.name)).to_string(), trunk)
            }
            (None, None) => {
                let exten = consulted.unwrap_or_default();
                let external = !call.is_extension_like(&exten);
                (exten, external)
            }
        };
        call.steps.push(RawStep {
            at_ms,
            kind: "transfer".to_string(),
            subject,
            subject_external: external,
            outcome: non_empty(result),
            duration_ms: None,
            detail: Some("con consultazione".to_string()),
        });
    }

    fn resolve_alias<'a>(&'a self, linkedid: &'a str) -> &'a str {
        self.aliases.get(linkedid).map_or(linkedid, String::as_str)
    }

    /// Chiave della chiamata del canale; la apre se serve. `created`: il
    /// canale nasce ora (`ChannelCreated`); altrimenti una chiamata aperta
    /// qui è incompleta. `fallback`: chiave da usare senza `linkedid`.
    fn call_key(
        &mut self,
        channel: &AriChannel,
        at_ms: i64,
        created: bool,
        fallback: Option<String>,
    ) -> String {
        if let Some(key) = self.channel_call.get(&channel.id).cloned() {
            if let Some(state) = self
                .calls
                .get_mut(&key)
                .and_then(|c| c.channel_mut(&channel.id))
            {
                state.info.connected_number = channel.connected.number.clone();
                state.info.connected_name = channel.connected.name.clone();
            }
            return key;
        }
        let linkedid = channel.linkedid();
        let key = match linkedid {
            Some(linkedid) => self.resolve_alias(linkedid).to_string(),
            None => fallback
                .filter(|k| self.calls.contains_key(k))
                .unwrap_or_else(|| channel.id.clone()),
        };
        let call = self.calls.entry(key.clone()).or_insert_with(|| {
            let started_ms = if created {
                at_ms
            } else {
                parse_ari_time_ms(&channel.creationtime).unwrap_or(at_ms)
            };
            OpenCall::new(key.clone(), linkedid.is_none(), started_ms, !created)
        });
        call.attach(channel);
        self.channel_call.insert(channel.id.clone(), key.clone());
        key
    }

    fn touch(&mut self, key: &str, at_ms: i64) {
        if let Some(call) = self.calls.get_mut(key) {
            call.last_ms = call.last_ms.max(at_ms);
        }
    }

    /// Sposta i canali della chiamata `from` in `into`. `keep_steps`: i
    /// passaggi di `from` entrano nel percorso (ripiego senza `linkedid`);
    /// altrimenti (consultazione) restano fuori.
    fn merge(&mut self, into: &str, from: &str, keep_steps: bool) {
        let Some(other) = self.calls.remove(from) else {
            return;
        };
        for channel in &other.channels {
            self.channel_call
                .insert(channel.info.id.clone(), into.to_string());
        }
        for target in self.aliases.values_mut().filter(|t| t.as_str() == from) {
            *target = into.to_string();
        }
        self.aliases.insert(from.to_string(), into.to_string());
        tracing::debug!(into, from, "chiamate unite");
        let Some(call) = self.calls.get_mut(into) else {
            return;
        };
        call.incomplete |= other.incomplete;
        call.last_ms = call.last_ms.max(other.last_ms);
        call.ring_subjects.extend(other.ring_subjects);
        if keep_steps {
            let offset = call.steps.len();
            call.open_rings
                .extend(other.open_rings.into_iter().map(|(p, i)| (p, i + offset)));
            call.steps.extend(other.steps);
            call.ring_status.extend(other.ring_status);
            call.answered_peers.extend(other.answered_peers);
            call.any_dial |= other.any_dial;
        }
        call.channels.extend(other.channels);
    }

    /// Toglie la chiamata dalle aperte e la conclude.
    fn close(&mut self, key: &str, interrupted: bool) -> Option<CompletedCall> {
        let call = self.calls.remove(key)?;
        for channel in &call.channels {
            self.channel_call.remove(&channel.info.id);
        }
        self.aliases.retain(|_, target| target.as_str() != key);
        tracing::debug!(
            linkedid = call.linkedid.as_str(),
            channels = call.channels.len(),
            interrupted,
            incomplete = call.incomplete || interrupted,
            "chiamata conclusa"
        );
        Some(call.finish(interrupted))
    }
}

impl OpenCall {
    fn new(linkedid: String, without_linkedid: bool, started_ms: i64, incomplete: bool) -> Self {
        Self {
            linkedid,
            without_linkedid,
            channels: Vec::new(),
            started_ms,
            last_ms: started_ms,
            answered_ms: None,
            answered_by: None,
            incomplete,
            steps: Vec::new(),
            open_rings: HashMap::new(),
            ring_subjects: HashMap::new(),
            ring_status: HashMap::new(),
            last_ring_peer: None,
            any_dial: false,
            queue: None,
            queue_entered: false,
            outbound: false,
            inbound_route: None,
            did: None,
            answered_peers: Vec::new(),
            transferers: HashSet::new(),
        }
    }

    fn channel_mut(&mut self, id: &str) -> Option<&mut ChannelState> {
        self.channels.iter_mut().find(|c| c.info.id == id)
    }

    fn attach(&mut self, channel: &AriChannel) {
        let (context, exten) = channel
            .dialplan
            .as_ref()
            .map(|d| (d.context.clone(), d.exten.clone()))
            .unwrap_or_default();
        let trunk_entry = context.strip_prefix(TRUNK_CONTEXT_PREFIX).map(|rest| {
            rest.rsplit_once('-')
                .map_or(rest, |(_, trunk)| trunk)
                .to_string()
        });
        if self.channels.is_empty()
            && let Some(trunk) = &trunk_entry
        {
            // Entrata dal trunk: il DID è l'exten iniziale, poi quello del
            // marcatore della rotta.
            self.steps.push(RawStep {
                at_ms: self.started_ms,
                kind: "inbound_trunk".to_string(),
                subject: trunk.clone(),
                subject_external: false,
                outcome: None,
                duration_ms: None,
                detail: non_empty(filter_did(&exten)),
            });
        }
        self.channels.push(ChannelState {
            info: ChannelInfo {
                id: channel.id.clone(),
                name: channel.name.clone(),
                endpoint: endpoint_of(&channel.name),
                context,
                exten,
                caller_number: channel.caller.number.clone(),
                caller_name: channel.caller.name.clone(),
                connected_number: channel.connected.number.clone(),
                connected_name: channel.connected.name.clone(),
            },
            trunk: trunk_entry.is_some(),
            live: true,
            hangup_request: None,
            destroyed: None,
        });
    }

    /// Marcatore `YggStep` del dialplan. I tipi sconosciuti (di versioni
    /// successive del dialplan) si ignorano.
    fn marker(&mut self, at_ms: i64, channel: &str, kind: &str, get: impl Fn(&str) -> String) {
        let step = |kind: &str, subject: String| RawStep {
            at_ms,
            kind: kind.to_string(),
            subject,
            subject_external: false,
            outcome: None,
            duration_ms: None,
            detail: None,
        };
        match kind {
            "inbound_route" => {
                let (route, trunk, did) = (get("route"), get("trunk"), get("did"));
                if !did.is_empty() {
                    self.did = Some(did.clone());
                }
                match self.steps.iter_mut().find(|s| s.kind == "inbound_trunk") {
                    Some(entry) => {
                        if !did.is_empty() {
                            entry.detail = Some(did);
                        }
                    }
                    None => self.steps.push(RawStep {
                        detail: non_empty(did),
                        ..step("inbound_trunk", trunk)
                    }),
                }
                self.inbound_route = Some(route.clone());
                self.steps.push(step("inbound_route", route));
            }
            "outbound_route" => {
                self.outbound = true;
                self.steps.push(step("outbound_route", get("route")));
                self.steps.push(step("outbound_trunk", get("trunk")));
            }
            "queue" => {
                let number = get("queue");
                self.queue_entered = true;
                self.queue = Some(OpenQueue {
                    number: number.clone(),
                    entered_ms: at_ms,
                    channel: channel.to_string(),
                });
                self.steps.push(step("queue_enter", number));
            }
            _ => {}
        }
    }

    /// Il chiamante in coda se ne va senza risposta (riaggancio o
    /// `QUEUESTATUS`): uscita dalla coda "persa".
    fn caller_left_queue(&mut self, channel: &str, at_ms: i64) {
        if self.queue.as_ref().is_some_and(|q| q.channel == channel)
            && let Some(queue) = self.queue.take()
        {
            self.steps.push(queue_leave(queue, at_ms, "persa"));
        }
    }

    /// `true` se `number` ha il numero di cifre di un interno noto nella
    /// chiamata (endpoint `{slug}-{interno}` che non è un trunk).
    fn is_extension_like(&self, number: &str) -> bool {
        !number.is_empty()
            && self.channels.iter().any(|c| {
                let id = identifier(&c.info.endpoint);
                !c.trunk
                    && c.info.endpoint.contains('-')
                    && id.chars().all(|ch| ch.is_ascii_digit())
                    && id.len() == number.len()
            })
    }

    /// Canale che ha chiuso: fra il chiamante, chi ha risposto e chi ha
    /// rifiutato l'ultimo squillo (occupato o non raggiungibile), esclusi
    /// i canali che hanno trasferito, il primo con un `ChannelHangupRequest`
    /// o, se nessuno, il primo distrutto.
    fn closer(&self) -> Option<&ChannelState> {
        let first = self.channels.first()?;
        let mut relevant: Vec<&str> = vec![first.info.id.as_str()];
        relevant.extend(self.answered_peers.iter().map(String::as_str));
        if self.answered_ms.is_none()
            && let Some(peer) = &self.last_ring_peer
            && self
                .ring_status
                .get(peer)
                .is_some_and(|s| s != "NOANSWER" && s != "CANCEL")
        {
            relevant.push(peer.as_str());
        }
        let candidates: Vec<&ChannelState> = self
            .channels
            .iter()
            .filter(|c| relevant.contains(&c.info.id.as_str()))
            .filter(|c| !self.transferers.contains(&c.info.id))
            .collect();
        let earliest = |time: fn(&ChannelState) -> Option<i64>| {
            candidates
                .iter()
                .filter_map(|c| time(c).map(|t| (t, *c)))
                .fold(
                    None,
                    |best: Option<(i64, &ChannelState)>, (t, c)| match best {
                        Some((bt, _)) if bt <= t => best,
                        _ => Some((t, c)),
                    },
                )
                .map(|(_, c)| c)
        };
        earliest(|c| c.hangup_request.map(|(t, _)| t))
            .or_else(|| earliest(|c| c.destroyed.as_ref().map(|(t, _, _)| *t)))
    }

    fn finish(mut self, interrupted: bool) -> CompletedCall {
        let ended_ms = if interrupted {
            self.last_ms
        } else {
            self.channels
                .iter()
                .filter_map(|c| c.destroyed.as_ref().map(|(t, _, _)| *t))
                .max()
                .unwrap_or(self.last_ms)
        };
        if !interrupted && let Some(queue) = self.queue.take() {
            self.steps.push(queue_leave(queue, ended_ms, "persa"));
        }
        self.steps.sort_by_key(|s| s.at_ms);

        // Chiusura: chi e con quale causa.
        let closing = self.closer().map(|closer| {
            let is_caller = self
                .channels
                .first()
                .is_some_and(|c| c.info.id == closer.info.id);
            let at = closer
                .hangup_request
                .map(|(t, _)| t)
                .or(closer.destroyed.as_ref().map(|(t, _, _)| *t))
                .unwrap_or(ended_ms);
            let cause = match (&closer.destroyed, closer.hangup_request) {
                (Some((_, cause, text)), _) => Some((*cause, text.clone())),
                (None, Some((_, Some(cause)))) => Some((cause, String::new())),
                _ => None,
            };
            (at, is_caller, cause)
        });
        if let Some((at, is_caller, cause)) = &closing {
            self.steps.push(RawStep {
                at_ms: *at,
                kind: "hangup".to_string(),
                subject: if *is_caller { "chiamante" } else { "chiamato" }.to_string(),
                subject_external: false,
                outcome: None,
                duration_ms: None,
                detail: cause.as_ref().map(|(code, text)| {
                    if text.is_empty() {
                        code.to_string()
                    } else {
                        format!("{code} {text}")
                    }
                }),
            });
        }
        let closing_cause = closing.and_then(|(_, _, cause)| cause).map(|(c, _)| c);

        let last_ring = self
            .last_ring_peer
            .as_ref()
            .and_then(|p| self.ring_status.get(p))
            .map(String::as_str);
        let outcome = if interrupted {
            OutcomeKind::Interrupted
        } else if self.answered_ms.is_some() {
            OutcomeKind::Answered
        } else if self.queue_entered {
            OutcomeKind::LostInQueue
        } else if last_ring == Some("BUSY") {
            OutcomeKind::Busy
        } else if matches!(last_ring, Some("CONGESTION" | "CHANUNAVAIL"))
            || !self.any_dial
            || closing_cause.is_some_and(|c| !REGULAR_CAUSES.contains(&c))
        {
            OutcomeKind::Failed
        } else {
            OutcomeKind::NoAnswer
        };

        let first = self.channels.first().map(|c| &c.info);
        let inbound = first.is_some_and(|c| c.context.starts_with(TRUNK_CONTEXT_PREFIX));
        let direction = if inbound {
            Direction::Inbound
        } else if self.outbound {
            Direction::Outbound
        } else {
            Direction::Internal
        };
        let first_exten = first.map(|c| c.exten.clone()).unwrap_or_default();
        let (callee_number, callee_name) = if inbound {
            (
                self.did.clone().unwrap_or(first_exten),
                self.inbound_route.clone().unwrap_or_default(),
            )
        } else {
            (first_exten, String::new())
        };

        CompletedCall {
            linkedid: self.linkedid,
            caller_number: first.map(|c| c.caller_number.clone()).unwrap_or_default(),
            caller_name: first.map(|c| c.caller_name.clone()).unwrap_or_default(),
            channels: self.channels.into_iter().map(|c| c.info).collect(),
            started_ms: self.started_ms,
            answered_ms: self.answered_ms,
            ended_ms,
            direction,
            callee_number,
            callee_name,
            outcome,
            answered_by: self.answered_by,
            incomplete: self.incomplete || interrupted,
            steps: self.steps,
        }
    }
}

fn queue_leave(queue: OpenQueue, at_ms: i64, outcome: &str) -> RawStep {
    RawStep {
        at_ms,
        kind: "queue_leave".to_string(),
        subject: queue.number,
        subject_external: false,
        outcome: Some(outcome.to_string()),
        duration_ms: Some(at_ms - queue.entered_ms),
        detail: None,
    }
}

/// Esito di uno squillo dallo stato finale del `Dial`.
fn ring_outcome(dialstatus: &str) -> &'static str {
    match dialstatus {
        "ANSWER" => "risposto",
        "NOANSWER" | "CANCEL" => "nessuna risposta",
        "BUSY" => "occupato",
        _ => "non raggiungibile",
    }
}

/// Oggetto di uno squillo: il numero composto (esterno) per un `Dial` verso
/// `…@{slug}-{trunk}`, altrimenti l'interno del peer senza slug.
fn ring_subject(peer_name: &str, dialstring: &str) -> (String, bool) {
    match dialstring.split_once('@') {
        Some((number, _)) => {
            let number = number.rsplit_once('/').map_or(number, |(_, n)| n);
            (number.to_string(), true)
        }
        None => (identifier(&endpoint_of(peer_name)).to_string(), false),
    }
}

/// `PJSIP/acme-100-00000001` → `acme-100`.
fn endpoint_of(channel_name: &str) -> String {
    let rest = channel_name
        .split_once('/')
        .map_or(channel_name, |(_, rest)| rest);
    rest.rsplit_once('-')
        .map_or(rest, |(endpoint, _)| endpoint)
        .to_string()
}

/// `acme-100` → `100`: gli identificatori non contengono `-`.
fn identifier(endpoint: &str) -> &str {
    endpoint.rsplit_once('-').map_or(endpoint, |(_, id)| id)
}

/// Solo cifre e `+`, come `${FILTER(0-9+,…)}` del dialplan.
fn filter_did(exten: &str) -> String {
    exten
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '+')
        .collect()
}

fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

/// Ordine stabile per i gruppi di chiamate concluse insieme.
fn sort_calls(calls: &mut [CompletedCall]) {
    calls.sort_by(|a, b| (a.started_ms, &a.linkedid).cmp(&(b.started_ms, &b.linkedid)));
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::{Value, json};
    use yggdrasil_ari::{AriCallEvent, AriChannel, CallEvent, parse_call_event};
    use yggdrasil_telephony::cdr::record::{Direction, OutcomeKind};

    use super::*;

    const INTERNAL: &str = include_str!("../../tests/fixtures/cdr/internal_answered.jsonl");
    const INBOUND_QUEUE: &str = include_str!(
        "../../tests/fixtures/cdr/inbound_queue_first_member_no_answer_second_answers.jsonl"
    );
    const OUTBOUND_BUSY: &str = include_str!("../../tests/fixtures/cdr/outbound_busy.jsonl");
    const LOST_HANGUP: &str =
        include_str!("../../tests/fixtures/cdr/lost_in_queue_caller_hangup.jsonl");
    const LOST_TIMEOUT: &str = include_str!("../../tests/fixtures/cdr/lost_in_queue_timeout.jsonl");
    const BLIND: &str = include_str!("../../tests/fixtures/cdr/blind_transfer.jsonl");
    const ATTENDED: &str = include_str!("../../tests/fixtures/cdr/attended_transfer.jsonl");
    const INTERLEAVED: &str = include_str!("../../tests/fixtures/cdr/interleaved_calls.jsonl");

    /// 2026-10-30T09:00:00+0100 in millisecondi Unix.
    const NINE: i64 = 1_793_347_200_000;

    type StepView<'a> = (
        i64,
        &'a str,
        &'a str,
        bool,
        Option<&'a str>,
        Option<i64>,
        Option<&'a str>,
    );

    fn lines(fixture: &str) -> Vec<&str> {
        fixture.lines().filter(|l| !l.trim().is_empty()).collect()
    }

    fn event(line: &str) -> CallEvent {
        parse_call_event(line).unwrap_or_else(|| panic!("riga non valida: {line}"))
    }

    fn feed(collector: &mut Collector, lines: &[&str]) -> Vec<CompletedCall> {
        lines
            .iter()
            .flat_map(|line| collector.apply(event(line)))
            .collect()
    }

    fn run(fixture: &str) -> Vec<CompletedCall> {
        let mut collector = Collector::new();
        let calls = feed(&mut collector, &lines(fixture));
        assert!(collector.shutdown().is_empty(), "chiamate rimaste aperte");
        calls
    }

    fn one(fixture: &str) -> CompletedCall {
        let mut calls = run(fixture);
        assert_eq!(calls.len(), 1, "{calls:#?}");
        calls.remove(0)
    }

    fn steps(call: &CompletedCall) -> Vec<StepView<'_>> {
        call.steps
            .iter()
            .map(|s| {
                (
                    s.at_ms - call.started_ms,
                    s.kind.as_str(),
                    s.subject.as_str(),
                    s.subject_external,
                    s.outcome.as_deref(),
                    s.duration_ms,
                    s.detail.as_deref(),
                )
            })
            .collect()
    }

    /// Indice della prima riga che contiene `needle`.
    fn index_of(lines: &[&str], needle: &str) -> usize {
        lines
            .iter()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("nessuna riga con {needle}"))
    }

    /// Ultimo stato noto di ogni canale negli eventi `lines`.
    fn live_channels(lines: &[&str]) -> Vec<AriChannel> {
        let mut channels: HashMap<String, AriChannel> = HashMap::new();
        let mut destroyed = Vec::new();
        for line in lines {
            let v: Value = serde_json::from_str(line).unwrap();
            for key in ["channel", "caller", "peer"] {
                if let Some(c) = v.get(key).filter(|c| c.is_object()) {
                    let c: AriChannel = serde_json::from_value(c.clone()).unwrap();
                    channels.insert(c.id.clone(), c);
                }
            }
            if let CallEvent::Event {
                event: AriCallEvent::ChannelDestroyed { channel, .. },
                ..
            } = event(line)
            {
                destroyed.push(channel.id);
            }
        }
        let mut live: Vec<AriChannel> = channels
            .into_values()
            .filter(|c| !destroyed.contains(&c.id))
            .collect();
        live.sort_by(|a, b| a.id.cmp(&b.id));
        live
    }

    #[test]
    fn internal_answered() {
        let call = one(INTERNAL);
        assert_eq!(call.linkedid, "1793347200.1");
        assert_eq!(call.started_ms, NINE + 600_000);
        assert_eq!(call.answered_ms, Some(NINE + 605_030));
        assert_eq!(call.ended_ms, NINE + 665_070);
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.caller_name, "Mario");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert!(!call.incomplete);
        assert_eq!(call.channels.len(), 2);
        assert_eq!(call.channels[0].name, "PJSIP/acme-100-00000001");
        assert_eq!(call.channels[0].endpoint, "acme-100");
        assert_eq!(call.channels[0].context, "tenant-acme");
        assert_eq!(call.channels[1].endpoint, "acme-101");
        assert_eq!(
            steps(&call),
            [
                (30, "ring", "101", false, Some("risposto"), Some(5000), None),
                (
                    65_030,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    /// I passaggi nell'ordine della bozza della spec.
    #[test]
    fn inbound_queue_first_member_no_answer_second_answers() {
        let call = one(INBOUND_QUEUE);
        assert_eq!(call.linkedid, "1793348042.10");
        assert_eq!(call.started_ms, 1_793_348_042_000);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.caller_number, "+393331234567");
        assert_eq!(call.caller_name, "Rossi");
        assert_eq!(call.callee_number, "0612345678");
        assert_eq!(call.callee_name, "Centralino");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("202"));
        assert_eq!(call.answered_ms, Some(call.started_ms + 51_110));
        assert_eq!(call.ended_ms, call.started_ms + 272_040);
        assert!(!call.incomplete);
        assert_eq!(call.channels[0].context, "from-trunk-acme-Telecom");
        assert_eq!(
            steps(&call),
            [
                (
                    0,
                    "inbound_trunk",
                    "Telecom",
                    false,
                    None,
                    None,
                    Some("0612345678")
                ),
                (10, "inbound_route", "Centralino", false, None, None, None),
                (9_000, "queue_enter", "600", false, None, None, None),
                (
                    9_060,
                    "ring",
                    "201",
                    false,
                    Some("nessuna risposta"),
                    Some(20_000),
                    None
                ),
                (
                    29_110,
                    "ring",
                    "202",
                    false,
                    Some("risposto"),
                    Some(22_000),
                    None
                ),
                (
                    51_110,
                    "queue_leave",
                    "600",
                    false,
                    Some("risposta"),
                    Some(42_110),
                    None
                ),
                (
                    272_000,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    #[test]
    fn outbound_busy() {
        let call = one(OUTBOUND_BUSY);
        assert_eq!(call.direction, Direction::Outbound);
        assert_eq!(call.caller_number, "201");
        assert_eq!(call.caller_name, "Mario");
        assert_eq!(call.callee_number, "00442071234912");
        assert_eq!(call.outcome, OutcomeKind::Busy);
        assert_eq!(call.answered_ms, None);
        assert_eq!(call.answered_by, None);
        assert_eq!(
            steps(&call),
            [
                (
                    10,
                    "outbound_route",
                    "Internazionali",
                    false,
                    None,
                    None,
                    None
                ),
                (10, "outbound_trunk", "Telecom", false, None, None, None),
                (
                    40,
                    "ring",
                    "00442071234912",
                    true,
                    Some("occupato"),
                    Some(2_010),
                    None
                ),
                (
                    2_040,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("17 User busy")
                ),
            ]
        );
    }

    #[test]
    fn lost_in_queue() {
        // Il chiamante chiude mentre è in coda.
        let call = one(LOST_HANGUP);
        assert_eq!(call.direction, Direction::Inbound);
        assert_eq!(call.callee_number, "0612345679");
        assert_eq!(call.outcome, OutcomeKind::LostInQueue);
        assert_eq!(call.answered_ms, None);
        assert_eq!(
            steps(&call),
            [
                (
                    0,
                    "inbound_trunk",
                    "Telecom",
                    false,
                    None,
                    None,
                    Some("0612345679")
                ),
                (10, "inbound_route", "Assistenza", false, None, None, None),
                (20, "queue_enter", "600", false, None, None, None),
                (
                    60,
                    "ring",
                    "201",
                    false,
                    Some("nessuna risposta"),
                    Some(29_970),
                    None
                ),
                (
                    30_020,
                    "queue_leave",
                    "600",
                    false,
                    Some("persa"),
                    Some(30_000),
                    None
                ),
                (
                    30_020,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );

        // La coda scade (`QUEUESTATUS`) e il dialplan chiude.
        let call = one(LOST_TIMEOUT);
        assert_eq!(call.outcome, OutcomeKind::LostInQueue);
        let view = steps(&call);
        assert_eq!(
            view[3],
            (
                60,
                "ring",
                "201",
                false,
                Some("nessuna risposta"),
                Some(15_000),
                None
            )
        );
        assert_eq!(
            view[4],
            (
                60_020,
                "queue_leave",
                "600",
                false,
                Some("persa"),
                Some(60_000),
                None
            )
        );
        assert_eq!(view[5].1, "hangup");
        assert_eq!(view.len(), 6);
    }

    #[test]
    fn blind_transfer_is_one_record() {
        let call = one(BLIND);
        assert_eq!(call.linkedid, "1793348800.70");
        assert_eq!(call.direction, Direction::Internal);
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.channels.len(), 3);
        assert_eq!(call.ended_ms, call.started_ms + 83_100);
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "101",
                    false,
                    Some("risposto"),
                    Some(4_000),
                    None
                ),
                (
                    20_000,
                    "transfer",
                    "102",
                    false,
                    Some("Success"),
                    None,
                    Some("cieco")
                ),
                (
                    20_060,
                    "ring",
                    "102",
                    false,
                    Some("risposto"),
                    Some(3_000),
                    None
                ),
                (
                    83_060,
                    "hangup",
                    "chiamato",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    #[test]
    fn blind_transfer_to_external_number_is_external() {
        let fixture = BLIND.replace("\"exten\":\"102\"", "\"exten\":\"0612345000\"");
        let call = one(&fixture);
        let transfer = call.steps.iter().find(|s| s.kind == "transfer").unwrap();
        assert_eq!(transfer.subject, "0612345000");
        assert!(transfer.subject_external);
    }

    #[test]
    fn attended_transfer_is_one_record() {
        let call = one(ATTENDED);
        assert_eq!(call.linkedid, "1793349400.80");
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.callee_number, "101");
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        assert_eq!(call.channels.len(), 4);
        assert_eq!(call.ended_ms, call.started_ms + 95_040);
        assert!(!call.incomplete);
        assert_eq!(
            steps(&call),
            [
                (
                    30,
                    "ring",
                    "101",
                    false,
                    Some("risposto"),
                    Some(3_000),
                    None
                ),
                (
                    25_000,
                    "transfer",
                    "102",
                    false,
                    Some("Success"),
                    None,
                    Some("con consultazione")
                ),
                (
                    95_000,
                    "hangup",
                    "chiamante",
                    false,
                    None,
                    None,
                    Some("16 Normal Clearing")
                ),
            ]
        );
    }

    #[test]
    fn interleaved_calls_stay_separate() {
        let calls = run(INTERLEAVED);
        assert_eq!(calls.len(), 2, "{calls:#?}");
        // La chiamata occupata finisce per prima.
        assert_eq!(calls[0].linkedid, "1793347200.60");
        assert_eq!(calls[1].linkedid, "1793347200.50");
        let busy = one(OUTBOUND_BUSY);
        let internal = one(INTERNAL);
        assert_eq!(steps(&calls[0]), steps(&busy));
        assert_eq!(steps(&calls[1]), steps(&internal));
        assert_eq!(calls[0].outcome, OutcomeKind::Busy);
        assert_eq!(calls[1].outcome, OutcomeKind::Answered);
        assert_eq!(calls[0].channels.len(), 2);
        assert_eq!(calls[1].channels.len(), 2);
    }

    #[test]
    fn missing_linkedid_groups_dial_peer_with_caller() {
        let fixture = INTERNAL.replace(
            r#""channelvars":{"CHANNEL(linkedid)":"1793347200.1"}"#,
            r#""channelvars":{}"#,
        );
        assert!(!fixture.contains("CHANNEL(linkedid)"));
        let call = one(&fixture);
        assert_eq!(call.linkedid, "1793347200.1");
        assert_eq!(call.channels.len(), 2);
        assert_eq!(steps(&call), steps(&one(INTERNAL)));
    }

    #[test]
    fn disconnect_marks_open_calls_incomplete() {
        let all = lines(INTERNAL);
        let split = index_of(&all, "\"ANSWER\"") + 1;
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..split]).is_empty());
        assert!(collector.apply(CallEvent::Disconnected).is_empty());
        let channels = live_channels(&all[..split]);
        assert_eq!(channels.len(), 2);
        assert!(
            collector
                .apply(CallEvent::Connected { channels })
                .is_empty()
        );
        let mut calls = feed(&mut collector, &all[split..]);
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert!(call.incomplete);
        assert_eq!(call.outcome, OutcomeKind::Answered);
        assert_eq!(steps(&call), steps(&one(INTERNAL)));
    }

    #[test]
    fn reconnect_closes_vanished_calls_as_interrupted() {
        let all = lines(INTERNAL);
        let split = index_of(&all, "\"ANSWER\"") + 1;
        let mut collector = Collector::new();
        feed(&mut collector, &all[..split]);
        assert!(collector.apply(CallEvent::Disconnected).is_empty());
        let mut calls = collector.apply(CallEvent::Connected { channels: vec![] });
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.linkedid, "1793347200.1");
        assert_eq!(call.outcome, OutcomeKind::Interrupted);
        assert!(call.incomplete);
        assert_eq!(call.answered_by.as_deref(), Some("101"));
        // Fine = ultimo evento visto (la risposta).
        assert_eq!(call.ended_ms, NINE + 605_030);
        assert!(call.steps.iter().all(|s| s.kind != "hangup"));
        assert!(collector.shutdown().is_empty());
    }

    fn snapshot_channel() -> AriChannel {
        serde_json::from_value(json!({
            "id": "1793347200.9",
            "name": "PJSIP/acme-100-00000009",
            "state": "Up",
            "caller": {"name": "Mario", "number": "100"},
            "connected": {"name": "", "number": "101"},
            "dialplan": {"context": "tenant-acme", "exten": "101", "priority": 1},
            "creationtime": "2026-10-30T09:00:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": "1793347200.9"}
        }))
        .unwrap()
    }

    #[test]
    fn unknown_channel_in_snapshot_opens_incomplete_call() {
        let mut collector = Collector::new();
        let channel = snapshot_channel();
        assert!(
            collector
                .apply(CallEvent::Connected {
                    channels: vec![channel.clone()]
                })
                .is_empty()
        );
        let mut calls = collector.apply(CallEvent::Event {
            at_ms: NINE + 30_000,
            event: AriCallEvent::ChannelDestroyed {
                channel,
                cause: 16,
                cause_txt: "Normal Clearing".to_string(),
            },
        });
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.linkedid, "1793347200.9");
        assert!(call.incomplete);
        assert_eq!(call.started_ms, NINE);
        assert_eq!(call.ended_ms, NINE + 30_000);
        assert_eq!(call.caller_number, "100");
        assert_eq!(call.channels[0].name, "PJSIP/acme-100-00000009");
        assert!(collector.shutdown().is_empty());
    }

    #[test]
    fn shutdown_closes_open_calls() {
        let all = lines(INBOUND_QUEUE);
        let split = index_of(&all, "\"RINGING\"") + 1;
        let mut collector = Collector::new();
        assert!(feed(&mut collector, &all[..split]).is_empty());
        let mut calls = collector.shutdown();
        assert_eq!(calls.len(), 1);
        let call = calls.remove(0);
        assert_eq!(call.outcome, OutcomeKind::Interrupted);
        assert!(call.incomplete);
        assert_eq!(call.direction, Direction::Inbound);
        let kinds: Vec<&str> = call.steps.iter().map(|s| s.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["inbound_trunk", "inbound_route", "queue_enter", "ring"]
        );
        assert!(collector.shutdown().is_empty());
    }
}
