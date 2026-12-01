//! Rilevamento delle intrusioni: contatori a finestra scorrevole e decisioni.
//! Puro: non tocca il DB né la rete. Chi lo usa applica i blocchi
//! (`bans::apply_ban`).

use super::{FirewallSnapshot, SecEvent, SecEventKind};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::time::{Duration, Instant};
use yggdrasil_telephony::security::{
    BanRule, BanScope, RuleId, SecuritySettings, Verdict, canonical_ip, verdict,
};

/// Eventi conservati per la pagina «Eventi».
pub const MAX_EVENTS: usize = 500;
/// Per quanto un'autenticazione riuscita rende l'IP «noto».
const KNOWN_FOR: Duration = Duration::from_secs(24 * 60 * 60);
/// Moltiplicatore della soglia `sip_password` per un IP noto.
const KNOWN_MULTIPLIER: u32 = 4;
/// Oltre questo numero di chiavi, a ogni osservazione si ripuliscono le
/// finestre scadute.
const SWEEP_ABOVE: usize = 4096;

/// Che cosa si osserva.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
    Sip(SecEvent),
    /// Login web fallito dall'IP del client.
    WebLogin(IpAddr),
}

/// Decisione su un'osservazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Contata, soglia non raggiunta (o regola spenta).
    Counted,
    /// IP fidato: visibile fra gli eventi, mai contato né bloccato.
    IgnoredTrusted,
    /// `FailedACL` dell'ACL globale: non conta.
    IgnoredGlobalAcl,
    /// `SuccessfulAuth`: l'IP è ricordato per 24 ore (soglia ×4).
    Remembered,
    /// Soglia raggiunta: va messo il blocco.
    Ban { rule: BanRule, scope: BanScope },
}

/// Riga della pagina «Eventi».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow {
    pub at: jiff::Timestamp,
    /// `"sip"` o `"web"`.
    pub source: &'static str,
    pub rule: Option<RuleId>,
    pub ip: IpAddr,
    pub outcome: Outcome,
}

/// Elemento di una finestra: quando e quale account (hash).
type Hit = (Instant, u64);

/// Contatori e memoria degli IP noti.
#[derive(Debug, Default)]
pub struct Detector {
    windows: HashMap<(RuleId, IpAddr), VecDeque<Hit>>,
    known: HashMap<IpAddr, Instant>,
    events: VecDeque<EventRow>,
}

fn ban_rule(rule: RuleId) -> (BanRule, BanScope) {
    match rule {
        RuleId::SipPassword => (BanRule::SipPassword, BanScope::Sip),
        RuleId::SipScan => (BanRule::SipScan, BanScope::Sip),
        RuleId::WebLogin => (BanRule::WebLogin, BanScope::Web),
    }
}

impl Detector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registra un'osservazione e decide.
    pub fn observe(
        &mut self,
        obs: Observation,
        now: Instant,
        snap: &FirewallSnapshot,
        settings: &SecuritySettings,
    ) -> Outcome {
        let (source, ip, rule, hash) = match obs {
            Observation::Sip(event) => {
                let rule = match event.kind {
                    SecEventKind::BadPassword | SecEventKind::FailedAclEndpoint => {
                        Some(RuleId::SipPassword)
                    }
                    SecEventKind::UnknownAccount => Some(RuleId::SipScan),
                    SecEventKind::FailedAclGlobal | SecEventKind::SuccessfulAuth => None,
                };
                ("sip", canonical_ip(event.ip), rule, event.account_hash)
            }
            Observation::WebLogin(ip) => ("web", canonical_ip(ip), Some(RuleId::WebLogin), 0),
        };

        let outcome = match (obs, rule) {
            (Observation::Sip(event), _) if event.kind == SecEventKind::SuccessfulAuth => {
                self.known.insert(ip, now);
                Outcome::Remembered
            }
            (Observation::Sip(event), _) if event.kind == SecEventKind::FailedAclGlobal => {
                Outcome::IgnoredGlobalAcl
            }
            (_, Some(rule)) => self.count(rule, ip, hash, now, snap, settings),
            // Non si arriva qui: ogni altro tipo ha una regola.
            (_, None) => Outcome::Counted,
        };
        // Le autenticazioni riuscite sono troppe per la pagina: restano solo
        // nella memoria degli IP noti.
        if outcome != Outcome::Remembered {
            self.push_event(EventRow {
                at: jiff::Timestamp::now(),
                source,
                rule,
                ip,
                outcome,
            });
        }
        outcome
    }

    fn count(
        &mut self,
        rule: RuleId,
        ip: IpAddr,
        hash: u64,
        now: Instant,
        snap: &FirewallSnapshot,
        settings: &SecuritySettings,
    ) -> Outcome {
        if verdict(ip, &snap.networks, &snap.implicit_trusted_sip, false) == Verdict::Trusted {
            return Outcome::IgnoredTrusted;
        }
        let rule_settings = settings.rule(rule);
        if !rule_settings.enabled {
            return Outcome::Counted;
        }
        let window = Duration::from_secs(u64::from(rule_settings.window_min) * 60);
        let mut threshold = rule_settings.threshold as usize;
        if rule == RuleId::SipPassword && self.is_known(ip, now) {
            threshold = threshold.saturating_mul(KNOWN_MULTIPLIER as usize);
        }

        if self.windows.len() > SWEEP_ABOVE {
            self.sweep(now, window);
        }
        let hits = self.windows.entry((rule, ip)).or_default();
        while hits
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) > window)
        {
            hits.pop_front();
        }
        hits.push_back((now, hash));
        let count = if rule == RuleId::SipScan {
            hits.iter()
                .map(|(_, hash)| *hash)
                .collect::<HashSet<_>>()
                .len()
        } else {
            hits.len()
        };
        if count < threshold {
            return Outcome::Counted;
        }
        // Dopo un blocco il contatore dell'IP riparte da zero.
        self.windows.retain(|(_, key), _| *key != ip);
        let (rule, scope) = ban_rule(rule);
        Outcome::Ban { rule, scope }
    }

    fn is_known(&self, ip: IpAddr, now: Instant) -> bool {
        self.known
            .get(&ip)
            .is_some_and(|at| now.saturating_duration_since(*at) <= KNOWN_FOR)
    }

    /// Toglie finestre vuote o scadute e IP noti da più di 24 ore.
    fn sweep(&mut self, now: Instant, window: Duration) {
        // La finestra più lunga ammessa è un giorno: oltre, tutto è scaduto.
        let longest = window.max(Duration::from_secs(24 * 60 * 60));
        self.windows.retain(|_, hits| {
            hits.back()
                .is_some_and(|(at, _)| now.saturating_duration_since(*at) <= longest)
        });
        self.known
            .retain(|_, at| now.saturating_duration_since(*at) <= KNOWN_FOR);
    }

    fn push_event(&mut self, row: EventRow) {
        if self.events.len() >= MAX_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(row);
    }

    /// Gli ultimi eventi (al massimo [`MAX_EVENTS`]), dal più recente.
    pub fn recent_events(&self) -> Vec<EventRow> {
        self.events.iter().rev().cloned().collect()
    }
}
