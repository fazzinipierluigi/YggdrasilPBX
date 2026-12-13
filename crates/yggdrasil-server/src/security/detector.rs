//! Rilevamento delle intrusioni: contatori a finestra scorrevole e decisioni.
//! Puro: non tocca il DB né la rete. Chi lo usa applica i blocchi
//! (`bans::apply_ban`).

use super::{FirewallSnapshot, SecEvent, SecEventKind};
use std::collections::{HashMap, VecDeque};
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
/// Ogni quanto si tolgono le finestre scadute.
const SWEEP_EVERY: Duration = Duration::from_secs(60);
/// Tetto alle chiavi dei contatori (e degli IP noti): oltre, si scartano le
/// più vecchie.
const MAX_KEYS: usize = 50_000;

/// Perché una richiesta di provisioning è stata respinta. Mai il valore del
/// token: nell'evento finisce solo il testo di [`ProvScanNote::detail`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvScanNote {
    /// Token con forma sbagliata.
    InvalidToken,
    /// Token ben formato ma non assegnato.
    UnknownToken,
    /// Token giusto, MAC che non appartengono a nessun telefono del tenant.
    UnknownMacs { tenant: String },
}

impl ProvScanNote {
    /// Testo mostrato nella pagina «Eventi».
    pub fn detail(&self) -> String {
        match self {
            ProvScanNote::InvalidToken => "token non valido".to_string(),
            ProvScanNote::UnknownToken => "token sconosciuto".to_string(),
            ProvScanNote::UnknownMacs { tenant } => format!("tenant {tenant}"),
        }
    }
}

/// Che cosa si osserva.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    Sip(SecEvent),
    /// Login web fallito dall'IP del client.
    WebLogin(IpAddr),
    /// Bearer della v1 rifiutato con `unauthenticated` (malformato,
    /// sconosciuto, segreto sbagliato): contato con la regola `WebLogin`.
    ApiToken(IpAddr),
    /// Richiesta di provisioning respinta (404/403).
    ProvScan {
        ip: IpAddr,
        note: ProvScanNote,
    },
}

impl Observation {
    /// IP dell'osservazione, così com'è arrivato.
    pub fn ip(&self) -> IpAddr {
        match self {
            Observation::Sip(event) => event.ip,
            Observation::WebLogin(ip) | Observation::ApiToken(ip) => *ip,
            Observation::ProvScan { ip, .. } => *ip,
        }
    }
}

/// Decisione su un'osservazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Contata, soglia non raggiunta.
    Counted,
    /// IP fidato: visibile fra gli eventi, mai contato né bloccato.
    IgnoredTrusted,
    /// Regola spenta: visibile fra gli eventi, non contata.
    IgnoredDisabled,
    /// `FailedACL` dell'ACL globale: non conta.
    IgnoredGlobalAcl,
    /// `SuccessfulAuth`: l'IP è ricordato per 24 ore (soglia ×4).
    Remembered,
    /// Soglia raggiunta: va messo il blocco.
    Ban { rule: BanRule, scope: BanScope },
}

impl Outcome {
    /// Nome stabile dell'esito, come lo mostrano la pagina «Eventi» e la v1
    /// (spec 8b §8.4).
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Counted => "contato",
            Outcome::IgnoredTrusted => "ignorato_fidato",
            Outcome::IgnoredDisabled => "ignorato_spento",
            Outcome::IgnoredGlobalAcl => "ignorato_acl",
            Outcome::Remembered => "ricordato",
            Outcome::Ban { .. } => "blocco",
        }
    }
}

/// Riga della pagina «Eventi».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow {
    /// Numero crescente dell'evento, assegnato dall'anello: parte da 1 e
    /// riparte con il processo (cursore degli eventi della v1, spec 8b §8.4).
    pub seq: u64,
    pub at: jiff::Timestamp,
    /// `"sip"`, `"web"`, `"api"` o `"provisioning"`.
    pub source: &'static str,
    pub rule: Option<RuleId>,
    pub ip: IpAddr,
    pub outcome: Outcome,
    /// Dettaglio per `prov_scan`: mai un token.
    pub detail: Option<String>,
}

/// Elemento di una finestra: quando e quale account (hash).
type Hit = (Instant, u64);

/// Contatori e memoria degli IP noti.
#[derive(Debug, Default)]
pub struct Detector {
    windows: HashMap<(RuleId, IpAddr), VecDeque<Hit>>,
    known: HashMap<IpAddr, Instant>,
    last_sweep: Option<Instant>,
    events: VecDeque<EventRow>,
    /// `seq` dell'ultimo evento entrato nell'anello (0: nessuno).
    last_seq: u64,
}

fn rule_window(settings: &SecuritySettings, rule: RuleId) -> Duration {
    Duration::from_secs(u64::from(settings.rule(rule).window_min) * 60)
}

fn ban_rule(rule: RuleId) -> (BanRule, BanScope) {
    match rule {
        RuleId::SipPassword => (BanRule::SipPassword, BanScope::Sip),
        RuleId::SipScan => (BanRule::SipScan, BanScope::Sip),
        RuleId::WebLogin => (BanRule::WebLogin, BanScope::Web),
        RuleId::ProvScan => (BanRule::ProvScan, BanScope::Web),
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
        let mut detail = None;
        let (source, ip, rule, hash) = match &obs {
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
            Observation::WebLogin(ip) => ("web", canonical_ip(*ip), Some(RuleId::WebLogin), 0),
            Observation::ApiToken(ip) => ("api", canonical_ip(*ip), Some(RuleId::WebLogin), 0),
            Observation::ProvScan { ip, note } => {
                detail = Some(note.detail());
                ("provisioning", canonical_ip(*ip), Some(RuleId::ProvScan), 0)
            }
        };

        let outcome = match (&obs, rule) {
            (Observation::Sip(event), _) if event.kind == SecEventKind::SuccessfulAuth => {
                self.known.insert(ip, now);
                // Anche la memoria degli IP noti passa da pulizia e tetto,
                // pure se arrivano solo autenticazioni riuscite.
                self.maintain(now, settings);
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
                seq: 0,
                at: jiff::Timestamp::now(),
                source,
                rule,
                ip,
                outcome,
                detail,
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
            return Outcome::IgnoredDisabled;
        }
        self.maintain(now, settings);
        let window = rule_window(settings, rule);
        let mut threshold = rule_settings.threshold as usize;
        if rule == RuleId::SipPassword && self.is_known(ip, now) {
            threshold = threshold.saturating_mul(KNOWN_MULTIPLIER as usize);
        }

        let hits = self.windows.entry((rule, ip)).or_default();
        while hits
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) > window)
        {
            hits.pop_front();
        }
        if rule == RuleId::SipScan {
            // Si contano gli account distinti: lo stesso account ripetuto
            // aggiorna solo il suo istante.
            hits.retain(|(_, seen)| *seen != hash);
        }
        hits.push_back((now, hash));
        // Per decidere bastano le ultime `threshold` voci: il resto non
        // può cambiare l'esito e non va tenuto.
        while hits.len() > threshold.max(1) {
            hits.pop_front();
        }
        if hits.len() < threshold {
            return Outcome::Counted;
        }
        let (rule, scope) = ban_rule(rule);
        Outcome::Ban { rule, scope }
    }

    /// Azzera i contatori di `ip`: dopo un blocco messo davvero.
    pub fn clear_ip(&mut self, ip: IpAddr) {
        let ip = canonical_ip(ip);
        self.windows.retain(|(_, key), _| *key != ip);
    }

    /// Chiavi dei contatori in memoria.
    pub fn tracked_keys(&self) -> usize {
        self.windows.len() + self.known.len()
    }

    fn is_known(&self, ip: IpAddr, now: Instant) -> bool {
        self.known
            .get(&ip)
            .is_some_and(|at| now.saturating_duration_since(*at) <= KNOWN_FOR)
    }

    /// Pulizia a intervallo e tetto alle chiavi.
    fn maintain(&mut self, now: Instant, settings: &SecuritySettings) {
        let due = self
            .last_sweep
            .is_none_or(|last| now.saturating_duration_since(last) >= SWEEP_EVERY);
        if due {
            self.last_sweep = Some(now);
            self.windows.retain(|(rule, _), hits| {
                let window = rule_window(settings, *rule);
                hits.back()
                    .is_some_and(|(at, _)| now.saturating_duration_since(*at) <= window)
            });
            self.known
                .retain(|_, at| now.saturating_duration_since(*at) <= KNOWN_FOR);
        }
        if self.windows.len() > MAX_KEYS {
            let mut by_age: Vec<_> = self
                .windows
                .iter()
                .filter_map(|(key, hits)| hits.back().map(|(at, _)| (*at, *key)))
                .collect();
            by_age.sort_by_key(|(at, _)| *at);
            let drop = by_age.len() / 10 + 1;
            for (_, key) in by_age.into_iter().take(drop) {
                self.windows.remove(&key);
            }
            tracing::warn!("rilevatore: troppe chiavi di conteggio, scartate le più vecchie");
        }
        if self.known.len() > MAX_KEYS {
            let mut by_age: Vec<_> = self.known.iter().map(|(ip, at)| (*at, *ip)).collect();
            by_age.sort_by_key(|(at, _)| *at);
            for (_, ip) in by_age.into_iter().take(self.known.len() / 10 + 1) {
                self.known.remove(&ip);
            }
        }
    }

    /// Mette l'evento nell'anello con il `seq` successivo; oltre
    /// [`MAX_EVENTS`] esce il più vecchio.
    fn push_event(&mut self, mut row: EventRow) {
        self.last_seq = self.last_seq.saturating_add(1);
        row.seq = self.last_seq;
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

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_telephony::security::{Cidr, NetworkEntry, Zone};

    /// I token sbagliati della v1 contano con la regola `WebLogin`: alla
    /// soglia, blocco del web; l'evento ha la sorgente `"api"`. Un IP fidato
    /// non conta mai.
    #[test]
    fn api_token_counts_as_web_login() {
        let settings = SecuritySettings::default();
        let snap = FirewallSnapshot::default();
        let mut detector = Detector::new();
        let now = Instant::now();
        let ip: IpAddr = "198.51.100.40".parse().unwrap();
        let threshold = settings.rule(RuleId::WebLogin).threshold;
        for _ in 1..threshold {
            assert_eq!(
                detector.observe(Observation::ApiToken(ip), now, &snap, &settings),
                Outcome::Counted
            );
        }
        assert_eq!(
            detector.observe(Observation::ApiToken(ip), now, &snap, &settings),
            Outcome::Ban {
                rule: BanRule::WebLogin,
                scope: BanScope::Web
            }
        );
        let events = detector.recent_events();
        assert!(!events.is_empty());
        assert!(events.iter().all(|row| row.source == "api"), "{events:?}");
        assert!(events.iter().all(|row| row.rule == Some(RuleId::WebLogin)));
        assert_eq!(Observation::ApiToken(ip).ip(), ip);

        let trusted = SecuritySettings {
            networks: vec![NetworkEntry {
                network: Cidr::parse("192.0.2.0/24").unwrap(),
                zone: Zone::Trusted,
                note: None,
            }],
            ..SecuritySettings::default()
        };
        let snap = FirewallSnapshot::build(&trusted, &[], &[]);
        let ip: IpAddr = "192.0.2.9".parse().unwrap();
        for _ in 0..threshold * 2 {
            assert_eq!(
                detector.observe(Observation::ApiToken(ip), now, &snap, &trusted),
                Outcome::IgnoredTrusted
            );
        }
    }

    /// I nomi degli esiti sono quelli della pagina «Eventi» e della v1
    /// (spec 8b §8.4): non cambiano.
    #[test]
    fn outcome_names_are_stable() {
        let ban = Outcome::Ban {
            rule: BanRule::WebLogin,
            scope: BanScope::Web,
        };
        assert_eq!(Outcome::Counted.name(), "contato");
        assert_eq!(Outcome::IgnoredTrusted.name(), "ignorato_fidato");
        assert_eq!(Outcome::IgnoredDisabled.name(), "ignorato_spento");
        assert_eq!(Outcome::IgnoredGlobalAcl.name(), "ignorato_acl");
        assert_eq!(Outcome::Remembered.name(), "ricordato");
        assert_eq!(ban.name(), "blocco");
    }

    /// Ogni evento dell'anello ha un `seq` crescente che parte da 1; quando
    /// l'anello è pieno il più vecchio esce e la numerazione continua.
    #[test]
    fn event_seq_increases() {
        let settings = SecuritySettings::default();
        let snap = FirewallSnapshot::default();
        let mut detector = Detector::new();
        let now = Instant::now();
        let ip: IpAddr = "198.51.100.41".parse().unwrap();
        for _ in 0..3 {
            detector.observe(Observation::WebLogin(ip), now, &snap, &settings);
        }
        let seqs: Vec<u64> = detector.recent_events().iter().map(|row| row.seq).collect();
        assert_eq!(seqs, vec![3, 2, 1]);

        // Oltre `MAX_EVENTS` il più vecchio esce; `seq` non riparte.
        for _ in 0..MAX_EVENTS {
            detector.observe(Observation::WebLogin(ip), now, &snap, &settings);
        }
        let events = detector.recent_events();
        let total = u64::try_from(MAX_EVENTS).unwrap() + 3;
        assert_eq!(events.len(), MAX_EVENTS);
        assert_eq!(events.first().map(|row| row.seq), Some(total));
        assert_eq!(events.last().map(|row| row.seq), Some(4));
    }
}
