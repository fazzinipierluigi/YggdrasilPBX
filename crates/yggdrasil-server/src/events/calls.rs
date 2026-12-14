//! Inseguitore delle chiamate: dagli eventi ARI ai segnali del ciclo di vita
//! (`call.started`, `call.ringing`, ...). È puro: nessun I/O.
//!
//! Tiene un [`Collector`] suo, uguale a quello del registro chiamate e
//! alimentato dagli stessi eventi. Dopo ogni evento confronta l'istantanea
//! ([`Collector::peek`]) delle sole chiamate toccate dai canali dell'evento
//! con quella vista prima: chiave nuova → `Started`, passo `ring` o
//! `transfer` nuovo (identità `(kind, at_ms, subject)`) → `Ringing` o
//! `Transferred`, `answered_ms` che compare → `Answered`. `ChannelHold` e
//! `ChannelUnhold` di un canale di una chiamata aperta danno `Held` e
//! `Resumed` (solo ai cambi: nessun `Resumed` per un canale mai messo in
//! attesa); ogni chiamata conclusa dal collettore dà `Ended`.
//!
//! Una chiamata assorbita da un'altra (consultazione di un trasferimento
//! assistito) sparisce senza `Ended`: [`CallTracker::take_merged`] ne dà le
//! chiavi a chi tiene l'istantanea.
//!
//! Comandi sulle chiamate (Fase 4, pezzo 5, spec §10.2): i marcatori
//! `api_hold` e `api_resume` del server danno `Held` e `Resumed` con la
//! parte `party` (chi mette in attesa, come dal telefono); il passo
//! `transfer` del marcatore `api_transfer` dà `Transferred`, con consultazione
//! se `mode` è `attended`.

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};

use yggdrasil_ari::{AriCallEvent, AriChannel, CallEvent, device_of, endpoint_of, identifier_of};
use yggdrasil_telephony::config_gen::{
    MARKER_API_HOLD, MARKER_API_RESUME, MARKER_API_TRANSFER, STEP_EVENT,
};

use crate::cdr::collector::{Collector, CompletedCall, StepKind};

/// Tipo di segnale; `step` è l'indice del passo nel `steps` dell'istantanea.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalKind {
    Started,
    Ringing {
        step: usize,
    },
    Answered,
    /// `endpoint`: la parte che mette in attesa: l'endpoint del canale in
    /// attesa (`acme-100`) o, per un marcatore `api_hold`, il numero
    /// dell'interno `party` (`100`, senza `-`), a cui `resolve` dà lo slug
    /// del record.
    Held {
        endpoint: String,
    },
    Resumed {
        endpoint: String,
    },
    Transferred {
        step: usize,
        attended: bool,
    },
    Ended,
}

/// Un segnale con l'istante e l'istantanea della chiamata (la chiamata
/// conclusa per `Ended`).
#[derive(Debug, Clone, PartialEq)]
pub struct CallSignal {
    pub kind: SignalKind,
    pub at_ms: i64,
    pub call: CompletedCall,
}

/// Quello che l'inseguitore ha già segnalato di una chiamata aperta.
#[derive(Debug, Default)]
struct Seen {
    /// Passi `ring` e `transfer` già segnalati: `(kind, at_ms, subject)`.
    steps: HashSet<(StepKind, i64, String)>,
    answered: bool,
    /// Parti in attesa (identificatore dell'endpoint o `party` del
    /// marcatore): `Resumed` solo per queste, `Held` una volta.
    held: HashSet<String>,
    /// Versione della chiamata ([`Collector::version`]) dell'ultima
    /// istantanea confrontata: a versione uguale non c'è nulla di nuovo.
    version: Option<u64>,
}

/// Inseguitore delle chiamate aperte.
#[derive(Debug, Default)]
pub struct CallTracker {
    collector: Collector,
    seen: HashMap<String, Seen>,
    merged: Vec<String>,
    /// Solo per le prove: l'istantanea a ogni evento, senza il salto per
    /// versione.
    #[cfg(test)]
    peek_every_event: bool,
    /// Solo per le prove: istantanee saltate.
    #[cfg(test)]
    skipped_peeks: usize,
}

/// Segnali di un evento, per categoria: escono in quest'ordine.
#[derive(Default)]
struct Batch {
    started: Vec<CallSignal>,
    ringing: Vec<CallSignal>,
    answered: Vec<CallSignal>,
    transferred: Vec<CallSignal>,
    hold: Vec<CallSignal>,
    ended: Vec<CallSignal>,
}

impl Batch {
    fn into_vec(self) -> Vec<CallSignal> {
        [
            self.started,
            self.ringing,
            self.answered,
            self.transferred,
            self.hold,
            self.ended,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// Attesa o ripresa di un evento: dal canale (`ChannelHold`,
/// `ChannelUnhold`) o dal marcatore `api_hold`/`api_resume` del server.
struct Hold {
    held: bool,
    at_ms: i64,
    /// Canale dell'evento: dà la chiamata.
    channel: String,
    /// Valore del segnale: l'endpoint del canale o il numero `party` del
    /// marcatore.
    endpoint: String,
    /// Chiave dei cambi: il numero della parte (`101` per i canali
    /// `PJSIP/acme-101-…` e `PJSIP/acme-101.web-…` e per il marcatore con
    /// `party` 101), così un'attesa dal telefono si riprende anche dall'API
    /// e viceversa.
    party: String,
}

/// Attesa o ripresa portata dall'evento, se c'è.
fn hold_of(event: &CallEvent) -> Option<Hold> {
    let CallEvent::Event { at_ms, event } = event else {
        return None;
    };
    let at_ms = *at_ms;
    match event {
        AriCallEvent::ChannelHold(c) | AriCallEvent::ChannelUnhold(c) => {
            let endpoint = endpoint_of(&c.name);
            // Il numero dell'interno, anche dal browser (`acme-166.web` →
            // `166`): telefono, browser e API mettono e riprendono la
            // stessa attesa.
            let party = device_of(identifier_of(&endpoint)).0.to_string();
            Some(Hold {
                held: matches!(event, AriCallEvent::ChannelHold(_)),
                at_ms,
                channel: c.id.clone(),
                endpoint,
                party,
            })
        }
        AriCallEvent::ChannelUserevent {
            channel,
            eventname,
            userevent,
        } if eventname == STEP_EVENT => {
            let held = match userevent.get("kind").map(String::as_str) {
                Some(MARKER_API_HOLD) => true,
                Some(MARKER_API_RESUME) => false,
                _ => return None,
            };
            let party = userevent.get("party")?;
            is_party_number(party).then(|| Hold {
                held,
                at_ms,
                channel: channel.id.clone(),
                endpoint: party.clone(),
                party: party.clone(),
            })
        }
        _ => None,
    }
}

/// Numero di un interno come lo scrive il marcatore del server: solo cifre,
/// al più 32. Un endpoint `{slug}-{id}` non lo è mai (ha il `-`).
pub fn is_party_number(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32 && value.bytes().all(|b| b.is_ascii_digit())
}

/// `true` per il marcatore `api_transfer` con `mode` `attended`.
fn api_attended(event: &CallEvent) -> bool {
    matches!(
        event,
        CallEvent::Event {
            event: AriCallEvent::ChannelUserevent { eventname, userevent, .. },
            ..
        } if eventname == STEP_EVENT
            && userevent.get("kind").map(String::as_str) == Some(MARKER_API_TRANSFER)
            && userevent.get("mode").map(String::as_str) == Some("attended")
    )
}

/// Id dei canali citati da un evento.
fn channel_ids<'a>(event: &'a CallEvent) -> Vec<&'a str> {
    let mut ids: Vec<&'a str> = Vec::new();
    match event {
        CallEvent::Connected { channels } => ids.extend(channels.iter().map(|c| c.id.as_str())),
        CallEvent::Disconnected => {}
        CallEvent::Event { event, .. } => {
            let mut push = |c: &'a AriChannel| ids.push(c.id.as_str());
            match event {
                AriCallEvent::ChannelCreated(c)
                | AriCallEvent::ChannelStateChange(c)
                | AriCallEvent::ChannelHold(c)
                | AriCallEvent::ChannelUnhold(c)
                | AriCallEvent::ChannelHangupRequest { channel: c, .. }
                | AriCallEvent::ChannelDestroyed { channel: c, .. }
                | AriCallEvent::ChannelUserevent { channel: c, .. }
                | AriCallEvent::ChannelEnteredBridge { channel: c, .. }
                | AriCallEvent::ChannelLeftBridge { channel: c, .. }
                | AriCallEvent::ChannelVarset {
                    channel: Some(c), ..
                } => push(c),
                AriCallEvent::ChannelVarset { channel: None, .. }
                | AriCallEvent::EndpointStateChange(_) => {}
                AriCallEvent::Dial { caller, peer, .. } => {
                    caller.iter().for_each(&mut push);
                    push(peer);
                }
                AriCallEvent::BridgeBlindTransfer {
                    channel,
                    transferee,
                    ..
                } => {
                    push(channel);
                    transferee.iter().for_each(&mut push);
                }
                AriCallEvent::BridgeAttendedTransfer {
                    transferer_first_leg,
                    transferer_second_leg,
                    transferee,
                    transfer_target,
                    ..
                } => {
                    push(transferer_first_leg);
                    push(transferer_second_leg);
                    transferee.iter().for_each(&mut push);
                    transfer_target.iter().for_each(&mut push);
                }
            }
        }
    }
    ids
}

impl CallTracker {
    /// Applica un evento; restituisce i segnali che produce, nell'ordine
    /// `Started`, `Ringing`, `Answered`, `Transferred`, `Held`/`Resumed`,
    /// `Ended`.
    /// L'evento si legge per riferimento (`&CallEvent`, `Arc<CallEvent>` o
    /// `CallEvent`): nessuna copia dell'evento intero.
    pub fn apply(&mut self, event: impl Borrow<CallEvent>) -> Vec<CallSignal> {
        let event = event.borrow();
        let ids: Vec<String> = channel_ids(event).into_iter().map(str::to_string).collect();
        let before: HashSet<String> = ids
            .iter()
            .filter_map(|id| self.collector.call_of_channel(id))
            .map(str::to_string)
            .collect();
        let attended = matches!(
            event,
            CallEvent::Event {
                event: AriCallEvent::BridgeAttendedTransfer { .. },
                ..
            }
        ) || api_attended(event);
        let hold = hold_of(event);

        let completed = self.collector.apply(event);
        let mut batch = Batch::default();

        // Chiamate toccate ancora aperte, nell'ordine dei canali
        // dell'evento: una sola istantanea per chiamata.
        let mut after: Vec<String> = Vec::new();
        for id in &ids {
            if let Some(key) = self.collector.call_of_channel(id)
                && !after.iter().any(|k| k == key)
            {
                after.push(key.to_string());
            }
        }
        // Una chiamata con la versione già confrontata ha la stessa
        // istantanea: il confronto non darebbe segnali, `peek` si salta.
        for key in &after {
            let version = self.collector.version(key);
            if self.skips_peek(key, version) {
                #[cfg(test)]
                {
                    self.skipped_peeks += 1;
                }
                continue;
            }
            let Some(call) = self.collector.peek(key) else {
                continue;
            };
            self.compare(key, &call, attended, &mut batch);
            if let Some(seen) = self.seen.get_mut(key) {
                seen.version = version;
            }
        }

        // Il marcatore vale per la parte che ha scritto, non per il canale
        // che lo porta: la chiave dei cambi è la parte.
        if let Some(Hold {
            held,
            at_ms,
            channel,
            endpoint,
            party,
        }) = hold
            && let Some(key) = self.collector.call_of_channel(&channel)
            && let Some(call) = self.collector.peek(key)
            && let Some(seen) = self.seen.get_mut(key)
            // Solo i cambi veri: Asterisk manda anche ChannelUnhold a un
            // canale mai messo in attesa (chi trasferisce alla cieca).
            && (if held {
                seen.held.insert(party)
            } else {
                seen.held.remove(&party)
            })
        {
            let kind = if held {
                SignalKind::Held { endpoint }
            } else {
                SignalKind::Resumed { endpoint }
            };
            batch.hold.push(CallSignal { kind, at_ms, call });
        }

        let closed: HashSet<&str> = completed.iter().map(|c| c.linkedid.as_str()).collect();
        for key in &before {
            if !closed.contains(key.as_str())
                && !self.collector.is_open(key)
                && self.seen.remove(key).is_some()
            {
                self.merged.push(key.clone());
            }
        }

        for call in completed {
            // Una chiamata nata e chiusa nello stesso evento (o mai
            // confrontata) riceve prima i segnali che le mancano.
            self.compare(&call.linkedid, &call, attended, &mut batch);
            self.seen.remove(&call.linkedid);
            batch.ended.push(CallSignal {
                kind: SignalKind::Ended,
                at_ms: call.ended_ms,
                call,
            });
        }
        batch.into_vec()
    }

    /// La chiamata `key` alla versione `version` è già stata confrontata.
    fn skips_peek(&self, key: &str, version: Option<u64>) -> bool {
        #[cfg(test)]
        if self.peek_every_event {
            return false;
        }
        version.is_some()
            && self
                .seen
                .get(key)
                .is_some_and(|seen| seen.version == version)
    }

    /// Chiavi delle chiamate assorbite da un'altra dall'ultima chiamata
    /// (nessun `Ended` per loro: escono dall'istantanea e basta).
    pub fn take_merged(&mut self) -> Vec<String> {
        std::mem::take(&mut self.merged)
    }

    fn compare(&mut self, key: &str, call: &CompletedCall, attended: bool, batch: &mut Batch) {
        let seen = match self.seen.get_mut(key) {
            Some(seen) => seen,
            None => {
                batch.started.push(CallSignal {
                    kind: SignalKind::Started,
                    at_ms: call.started_ms,
                    call: call.clone(),
                });
                self.seen.entry(key.to_string()).or_default()
            }
        };
        for (index, step) in call.steps.iter().enumerate() {
            if step.kind != StepKind::Ring && step.kind != StepKind::Transfer {
                continue;
            }
            let identity = (step.kind, step.at_ms, step.subject.clone());
            if !seen.steps.insert(identity) {
                continue;
            }
            let signal = |kind| CallSignal {
                kind,
                at_ms: step.at_ms,
                call: call.clone(),
            };
            if step.kind == StepKind::Ring {
                batch
                    .ringing
                    .push(signal(SignalKind::Ringing { step: index }));
            } else {
                batch.transferred.push(signal(SignalKind::Transferred {
                    step: index,
                    attended,
                }));
            }
        }
        if let Some(answered_ms) = call.answered_ms
            && !seen.answered
        {
            seen.answered = true;
            batch.answered.push(CallSignal {
                kind: SignalKind::Answered,
                at_ms: answered_ms,
                call: call.clone(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use yggdrasil_ari::parse_call_event;
    use yggdrasil_telephony::cdr::record::OutcomeKind;

    use super::*;

    const INTERNAL: &str = include_str!("../../tests/fixtures/cdr/internal_answered.jsonl");
    const BLIND: &str = include_str!("../../tests/fixtures/cdr/blind_transfer.jsonl");
    const ATTENDED: &str = include_str!("../../tests/fixtures/cdr/attended_transfer.jsonl");

    fn events(fixture: &str) -> Vec<CallEvent> {
        fixture
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| parse_call_event(l).unwrap())
            .collect()
    }

    fn feed(tracker: &mut CallTracker, events: Vec<CallEvent>) -> Vec<CallSignal> {
        events.into_iter().flat_map(|e| tracker.apply(e)).collect()
    }

    fn kinds(signals: &[CallSignal]) -> Vec<(&str, &str)> {
        signals
            .iter()
            .map(|s| {
                let kind = match &s.kind {
                    SignalKind::Started => "started",
                    SignalKind::Ringing { .. } => "ringing",
                    SignalKind::Answered => "answered",
                    SignalKind::Held { .. } => "held",
                    SignalKind::Resumed { .. } => "resumed",
                    SignalKind::Transferred { .. } => "transferred",
                    SignalKind::Ended => "ended",
                };
                (kind, s.call.linkedid.as_str())
            })
            .collect()
    }

    /// Canale ARI sintetico.
    fn channel(id: &str, endpoint: &str, linkedid: &str, number: &str, exten: &str) -> Value {
        json!({
            "id": id, "name": format!("PJSIP/{endpoint}-{id}"), "state": "Up",
            "caller": {"name": "", "number": number},
            "connected": {"name": "", "number": ""},
            "dialplan": {"context": "tenant-acme", "exten": exten, "priority": 1},
            "creationtime": "2026-10-30T09:10:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": linkedid}
        })
    }

    /// Evento ARI sintetico al secondo `second` dopo le 09:10.
    fn event(kind: &str, second: u32, mut fields: Value) -> CallEvent {
        fields["type"] = json!(kind);
        fields["timestamp"] = json!(format!("2026-10-30T09:10:{second:02}.000+0100"));
        parse_call_event(&fields.to_string()).unwrap()
    }

    fn caller() -> Value {
        channel("c1", "acme-100", "L1", "100", "101")
    }

    fn callee() -> Value {
        channel("c2", "acme-101", "L1", "101", "s")
    }

    fn dial(second: u32, status: &str) -> CallEvent {
        event(
            "Dial",
            second,
            json!({"caller": caller(), "peer": callee(),
                "dialstring": "acme-101", "dialstatus": status}),
        )
    }

    fn destroyed(second: u32, channel: Value) -> CallEvent {
        event(
            "ChannelDestroyed",
            second,
            json!({"channel": channel, "cause": 16, "cause_txt": "Normal Clearing"}),
        )
    }

    /// 100 chiama 101 e la chiamata è risposta.
    fn answered_call() -> Vec<CallEvent> {
        vec![
            event("ChannelCreated", 0, json!({"channel": caller()})),
            event("ChannelCreated", 1, json!({"channel": callee()})),
            dial(1, ""),
            dial(2, "RINGING"),
            dial(5, "ANSWER"),
        ]
    }

    #[test]
    fn internal_call_lifecycle() {
        let mut tracker = CallTracker::default();
        let signals = feed(&mut tracker, events(INTERNAL));
        let l = "1793347200.1";
        assert_eq!(
            kinds(&signals),
            [
                ("started", l),
                ("ringing", l),
                ("answered", l),
                ("ended", l)
            ]
        );
        let SignalKind::Ringing { step } = signals[1].kind else {
            panic!("{signals:?}")
        };
        let ring = &signals[1].call.steps[step];
        assert_eq!((ring.kind.as_str(), ring.subject.as_str()), ("ring", "101"));
        assert_eq!(signals[1].at_ms, ring.at_ms);
        assert_eq!(signals[0].at_ms, signals[0].call.started_ms);
        assert_eq!(Some(signals[2].at_ms), signals[2].call.answered_ms);
        assert!(signals[2].call.answered_ms.is_some());
        assert_eq!(signals[3].call.outcome, OutcomeKind::Answered);
        assert_eq!(signals[3].at_ms, signals[3].call.ended_ms);
        assert!(tracker.seen.is_empty());

        // Anche con gli eventi sintetici.
        let mut tracker = CallTracker::default();
        let mut all = answered_call();
        all.push(destroyed(9, callee()));
        all.push(destroyed(9, caller()));
        let signals = feed(&mut tracker, all);
        assert_eq!(
            kinds(&signals),
            [
                ("started", "L1"),
                ("ringing", "L1"),
                ("answered", "L1"),
                ("ended", "L1")
            ]
        );
    }

    #[test]
    fn born_and_closed_in_one_event_gets_missing_signals() {
        let mut tracker = CallTracker::default();
        // Il collettore vede la chiamata senza che l'inseguitore la
        // confronti: per l'inseguitore nasce e si chiude con l'ultimo evento.
        for event in answered_call() {
            tracker.collector.apply(event);
        }
        tracker.collector.apply(destroyed(9, callee()));
        let signals = tracker.apply(destroyed(9, caller()));
        assert_eq!(
            kinds(&signals),
            [
                ("started", "L1"),
                ("ringing", "L1"),
                ("answered", "L1"),
                ("ended", "L1")
            ]
        );
        assert!(tracker.seen.is_empty());
    }

    #[test]
    fn no_answer_then_voicemail() {
        let mut tracker = CallTracker::default();
        let marker = |second, kind: &str, extra: Value| {
            let mut userevent = json!({"kind": kind});
            for (k, v) in extra.as_object().unwrap() {
                userevent[k] = v.clone();
            }
            event(
                "ChannelUserevent",
                second,
                json!({"channel": caller(), "eventname": "YggStep", "userevent": userevent}),
            )
        };
        let all = vec![
            event("ChannelCreated", 0, json!({"channel": caller()})),
            event("ChannelCreated", 1, json!({"channel": callee()})),
            dial(1, ""),
            dial(2, "RINGING"),
            dial(20, "NOANSWER"),
            destroyed(20, callee()),
            marker(21, "voicemail", json!({"mailbox": "101"})),
            marker(40, "voicemail_end", json!({"status": "SUCCESS"})),
            destroyed(41, caller()),
        ];
        let signals = feed(&mut tracker, all);
        assert_eq!(
            kinds(&signals),
            [("started", "L1"), ("ringing", "L1"), ("ended", "L1")]
        );
        assert!(signals[2].call.answered_ms.is_none());
        assert!(signals[2].call.steps.iter().any(|s| s.kind == "voicemail"));
    }

    #[test]
    fn blind_transfer_signal() {
        let mut tracker = CallTracker::default();
        let signals = feed(&mut tracker, events(BLIND));
        let transfers: Vec<&CallSignal> = signals
            .iter()
            .filter(|s| matches!(s.kind, SignalKind::Transferred { .. }))
            .collect();
        assert_eq!(transfers.len(), 1, "{:?}", kinds(&signals));
        let SignalKind::Transferred { step, attended } = transfers[0].kind else {
            unreachable!()
        };
        assert!(!attended);
        let transfer = &transfers[0].call.steps[step];
        assert_eq!(
            (transfer.kind.as_str(), transfer.subject.as_str()),
            ("transfer", "102")
        );
        // Lo squillo verso 102 dopo il trasferimento è un nuovo `Ringing`.
        let rings = signals
            .iter()
            .filter(|s| matches!(s.kind, SignalKind::Ringing { .. }))
            .count();
        assert_eq!(rings, 2);
        assert_eq!(
            kinds(&signals).first().copied(),
            Some(("started", "1793348800.70"))
        );
        assert_eq!(
            kinds(&signals).last().copied(),
            Some(("ended", "1793348800.70"))
        );
        assert_eq!(
            signals
                .iter()
                .filter(|s| s.kind == SignalKind::Ended)
                .count(),
            1
        );
    }

    #[test]
    fn attended_transfer_signal() {
        let mut tracker = CallTracker::default();
        let all = events(ATTENDED);
        // L'unione avviene al `BridgeAttendedTransfer` (riga 17).
        let (before, after) = all.split_at(16);
        let first = feed(&mut tracker, before.to_vec());
        let consult = "1793349410.82";
        let main = "1793349400.80";
        assert!(kinds(&first).contains(&("started", consult)));
        assert!(tracker.take_merged().is_empty());

        let mut rest = after.iter().cloned();
        let merge = tracker.apply(rest.next().unwrap());
        assert_eq!(kinds(&merge), [("transferred", main)]);
        let SignalKind::Transferred { step, attended } = merge[0].kind else {
            unreachable!()
        };
        assert!(attended);
        assert_eq!(merge[0].call.steps[step].kind, "transfer");
        assert_eq!(tracker.take_merged(), [consult.to_string()]);
        assert!(tracker.take_merged().is_empty());

        let later = feed(&mut tracker, rest.collect());
        assert_eq!(kinds(&later), [("ended", main)]);
        let all_signals: Vec<CallSignal> = first.into_iter().chain(merge).chain(later).collect();
        assert_eq!(
            all_signals
                .iter()
                .filter(|s| matches!(s.kind, SignalKind::Transferred { .. }))
                .count(),
            1
        );
        assert!(
            !all_signals
                .iter()
                .any(|s| s.kind == SignalKind::Ended && s.call.linkedid == consult)
        );
    }

    #[test]
    fn hold_resume_signals() {
        let mut tracker = CallTracker::default();
        feed(&mut tracker, answered_call());
        let held = tracker.apply(event("ChannelHold", 6, json!({"channel": callee()})));
        assert_eq!(held.len(), 1);
        assert_eq!(
            held[0].kind,
            SignalKind::Held {
                endpoint: "acme-101".to_string()
            }
        );
        assert_eq!(held[0].call.linkedid, "L1");
        assert_eq!(held[0].at_ms, held[0].call.started_ms + 6_000);
        let resumed = tracker.apply(event("ChannelUnhold", 7, json!({"channel": callee()})));
        assert_eq!(
            resumed.iter().map(|s| s.kind.clone()).collect::<Vec<_>>(),
            [SignalKind::Resumed {
                endpoint: "acme-101".to_string()
            }]
        );

        let stranger = channel("x9", "acme-102", "X9", "102", "s");
        assert!(
            tracker
                .apply(event("ChannelHold", 8, json!({"channel": stranger})))
                .is_empty()
        );
        let stranger = channel("x9", "acme-102", "X9", "102", "s");
        assert!(
            tracker
                .apply(event("ChannelUnhold", 8, json!({"channel": stranger})))
                .is_empty()
        );
    }

    #[test]
    fn unhold_without_hold_is_ignored() {
        // Asterisk 22 manda ChannelUnhold al canale che trasferisce alla
        // cieca (REFER) anche se non era in attesa (prova f4c, caso 7):
        // nessun `Resumed` senza un `Held` prima, nessun `Held` doppio.
        let mut tracker = CallTracker::default();
        feed(&mut tracker, answered_call());
        assert!(
            tracker
                .apply(event("ChannelUnhold", 6, json!({"channel": callee()})))
                .is_empty()
        );
        let held = tracker.apply(event("ChannelHold", 7, json!({"channel": callee()})));
        assert_eq!(held.len(), 1);
        assert!(
            tracker
                .apply(event("ChannelHold", 8, json!({"channel": callee()})))
                .is_empty()
        );
        let resumed = tracker.apply(event("ChannelUnhold", 9, json!({"channel": callee()})));
        assert_eq!(resumed.len(), 1);
        assert!(matches!(resumed[0].kind, SignalKind::Resumed { .. }));
        assert!(
            tracker
                .apply(event("ChannelUnhold", 10, json!({"channel": callee()})))
                .is_empty()
        );
    }

    /// I marcatori `api_hold`/`api_resume` portano il numero della parte, e
    /// la chiave dei cambi è la stessa dell'attesa dal telefono: un'attesa
    /// dal telefono si riprende dall'API e viceversa, senza `Held` doppi.
    #[test]
    fn api_markers_share_the_hold_of_the_phone() {
        let marker = |second, kind: &str| {
            event(
                "ChannelUserevent",
                second,
                json!({"channel": caller(), "eventname": "YggStep",
                    "userevent": {"kind": kind, "party": "101", "eventname": "YggStep"}}),
            )
        };
        let kinds = |signals: Vec<CallSignal>| -> Vec<SignalKind> {
            signals.into_iter().map(|s| s.kind).collect()
        };
        let mut tracker = CallTracker::default();
        feed(&mut tracker, answered_call());
        let held = tracker.apply(event("ChannelHold", 6, json!({"channel": callee()})));
        assert_eq!(
            kinds(held),
            [SignalKind::Held {
                endpoint: "acme-101".to_string()
            }]
        );
        assert!(tracker.apply(marker(7, "api_hold")).is_empty());
        assert_eq!(
            kinds(tracker.apply(marker(8, "api_resume"))),
            [SignalKind::Resumed {
                endpoint: "101".to_string()
            }]
        );
        assert_eq!(
            kinds(tracker.apply(marker(9, "api_hold"))),
            [SignalKind::Held {
                endpoint: "101".to_string()
            }]
        );
        let resumed = tracker.apply(event("ChannelUnhold", 10, json!({"channel": callee()})));
        assert_eq!(resumed.len(), 1);
        assert!(tracker.apply(marker(11, "api_resume")).is_empty());
        // Un `party` che non è un numero non dà segnali.
        let odd = event(
            "ChannelUserevent",
            12,
            json!({"channel": caller(), "eventname": "YggStep",
                "userevent": {"kind": "api_hold", "party": "acme-101"}}),
        );
        assert!(tracker.apply(odd).is_empty());
    }

    /// Il canale del browser (`PJSIP/acme-166.web-…`) è l'interno 166 nelle
    /// viste delle chiamate: un solo squillo con il telefono, risposta,
    /// attesa (con la chiave del numero, condivisa con l'API) e trasferimento.
    #[test]
    fn calls_view_browser_party() {
        let caller = || channel("c1", "acme-100", "L1", "100", "166");
        let phone = || channel("c2", "acme-166", "L1", "166", "s");
        let browser = || channel("0000001a", "acme-166.web", "L1", "166", "s");
        let dial = |second, peer: Value, dialstring: &str, status: &str| {
            event(
                "Dial",
                second,
                json!({"caller": caller(), "peer": peer,
                    "dialstring": dialstring, "dialstatus": status}),
            )
        };
        let mut tracker = CallTracker::default();
        let signals = feed(
            &mut tracker,
            vec![
                event("ChannelCreated", 0, json!({"channel": caller()})),
                event("ChannelCreated", 1, json!({"channel": phone()})),
                event("ChannelCreated", 1, json!({"channel": browser()})),
                dial(1, phone(), "acme-166", ""),
                dial(1, browser(), "acme-166.web", ""),
                dial(2, phone(), "acme-166", "RINGING"),
                dial(2, browser(), "acme-166.web", "RINGING"),
                dial(5, browser(), "acme-166.web", "ANSWER"),
                dial(5, phone(), "acme-166", "CANCEL"),
                destroyed(5, phone()),
            ],
        );
        assert_eq!(
            kinds(&signals),
            [("started", "L1"), ("ringing", "L1"), ("answered", "L1")]
        );
        let call = &signals[2].call;
        assert_eq!(call.answered_by.as_deref(), Some("166"));
        let rings: Vec<&str> = call
            .steps
            .iter()
            .filter(|s| s.kind == "ring")
            .map(|s| s.subject.as_str())
            .collect();
        assert_eq!(rings, ["166"]);

        // Attesa dal browser, ripresa dall'API con il numero: stessa parte.
        let held = tracker.apply(event("ChannelHold", 6, json!({"channel": browser()})));
        assert_eq!(
            held.iter().map(|s| s.kind.clone()).collect::<Vec<_>>(),
            [SignalKind::Held {
                endpoint: "acme-166.web".to_string()
            }]
        );
        let api_resume = event(
            "ChannelUserevent",
            7,
            json!({"channel": caller(), "eventname": "YggStep",
                "userevent": {"kind": "api_resume", "party": "166", "eventname": "YggStep"}}),
        );
        assert_eq!(tracker.apply(api_resume).len(), 1);

        // Il browser trasferisce alla cieca: `from` è 166.
        let transfer = event(
            "BridgeBlindTransfer",
            8,
            json!({"channel": browser(), "transferee": caller(), "exten": "102",
                "context": "tenant-acme",
                "result": "Success", "is_external": false,
                "bridge": {"id": "b1", "technology": "simple_bridge", "bridge_type": "mixing",
                    "bridge_class": "basic", "channels": ["c1", "0000001a"]}}),
        );
        let transferred = tracker.apply(transfer);
        let SignalKind::Transferred { step, .. } = transferred
            .iter()
            .find(|s| matches!(s.kind, SignalKind::Transferred { .. }))
            .map(|s| s.kind.clone())
            .unwrap_or_else(|| panic!("{:?}", kinds(&transferred)))
        else {
            unreachable!()
        };
        let steps = &transferred[0].call.steps;
        assert_eq!(steps[step].from.as_deref(), Some("166"));
        assert!(
            steps.iter().all(|s| !s.subject.contains(".web")
                && !s.from.as_deref().unwrap_or("").contains(".web"))
        );
    }

    #[test]
    fn disconnect_then_vanished_call_ends_interrupted() {
        let mut tracker = CallTracker::default();
        feed(&mut tracker, answered_call());
        assert!(tracker.apply(CallEvent::Disconnected).is_empty());
        let signals = tracker.apply(CallEvent::Connected {
            channels: Vec::new(),
        });
        assert_eq!(kinds(&signals), [("ended", "L1")]);
        assert_eq!(signals[0].call.outcome, OutcomeKind::Interrupted);
        assert!(signals[0].call.incomplete);
        assert!(tracker.take_merged().is_empty());
    }

    #[test]
    fn repeated_event_no_duplicate_signal() {
        let mut tracker = CallTracker::default();
        let signals = feed(&mut tracker, answered_call());
        assert_eq!(
            kinds(&signals),
            [("started", "L1"), ("ringing", "L1"), ("answered", "L1")]
        );
        for repeated in answered_call() {
            let again = tracker.apply(repeated);
            assert!(again.is_empty(), "{:?}", kinds(&again));
        }
        // Una riconnessione con gli stessi canali non apre niente di nuovo.
        let channels: Vec<AriChannel> = [caller(), callee()]
            .into_iter()
            .map(|c| serde_json::from_value(c).unwrap())
            .collect();
        assert!(tracker.apply(CallEvent::Connected { channels }).is_empty());
    }

    #[test]
    fn astdb_channels_ignored() {
        let mut tracker = CallTracker::default();
        let astdb = json!({
            "id": "db1", "name": "Local/get@ygg-astdb-00000001;1", "state": "Up",
            "caller": {"name": "", "number": ""}, "connected": {"name": "", "number": ""},
            "dialplan": {"context": "ygg-astdb", "exten": "get", "priority": 1},
            "creationtime": "2026-10-30T09:10:00.000+0100",
            "channelvars": {"CHANNEL(linkedid)": "db1"}
        });
        let all = vec![
            event("ChannelCreated", 0, json!({"channel": astdb.clone()})),
            event("ChannelStateChange", 1, json!({"channel": astdb.clone()})),
            event("ChannelHold", 1, json!({"channel": astdb.clone()})),
            destroyed(2, astdb.clone()),
        ];
        assert!(feed(&mut tracker, all).is_empty());
        let channels = vec![serde_json::from_value(astdb).unwrap()];
        assert!(tracker.apply(CallEvent::Connected { channels }).is_empty());
        assert!(tracker.seen.is_empty());
    }

    /// File `.jsonl` sotto `dir`, in ordine, anche nelle sottocartelle.
    fn jsonl_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                jsonl_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "jsonl") {
                out.push(path);
            }
        }
    }

    /// Il salto di `peek` per le chiamate con la versione già vista non
    /// cambia nulla: su ogni fixture JSONL del registro chiamate i segnali e
    /// le chiamate assorbite sono gli stessi dell'istantanea a ogni evento.
    #[test]
    fn peek_skipped_signals_equal() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cdr");
        let mut files = Vec::new();
        jsonl_files(&root, &mut files);
        assert!(files.len() >= 12, "{files:?}");
        let mut skipped = 0;
        for file in files {
            let fixture = std::fs::read_to_string(&file).unwrap();
            let mut skipping = CallTracker::default();
            let mut every = CallTracker {
                peek_every_event: true,
                ..CallTracker::default()
            };
            let mut signals = 0;
            // Le righe che il flusso ARI non trasforma in eventi si saltano.
            let parsed = fixture
                .lines()
                .enumerate()
                .filter_map(|(line, text)| parse_call_event(text).map(|event| (line, event)));
            for (line, event) in parsed {
                let fast = skipping.apply(event.clone());
                let slow = every.apply(event);
                assert_eq!(fast, slow, "{}:{}", file.display(), line + 1);
                assert_eq!(
                    skipping.take_merged(),
                    every.take_merged(),
                    "{}:{}",
                    file.display(),
                    line + 1
                );
                signals += fast.len();
            }
            assert!(signals > 0, "{}", file.display());
            assert_eq!(every.skipped_peeks, 0);
            skipped += skipping.skipped_peeks;
        }
        // Il salto c'è davvero (eventi che non cambiano la chiamata).
        assert!(skipped > 0);
    }
}
