//! Sicurezza di rete: IP del client, istantanea delle reti e dei blocchi,
//! firewall HTTP.

pub mod acl_refresh;
pub mod bans;
pub mod check;
pub mod client_ip;
pub mod detector;
pub mod firewall;
pub mod runner;
pub mod seclog;
pub mod snapshot;
pub mod trunk_dns;

pub use acl_refresh::AclRefresher;
pub use bans::{apply_ban, lift_ban, run_ban_expiry};
pub use client_ip::{client_ip, is_trusted_proxy};
pub use detector::{Detector, EventRow, Observation, Outcome};
pub use firewall::{http_firewall, service_of};
pub use runner::{report_login_failure, spawn_security_tasks};
pub use seclog::{SecEvent, SecEventKind, parse_security_line, run_security_log_reader};
pub use snapshot::{FirewallSnapshot, rebuild_snapshot};
pub use trunk_dns::run_trunk_dns;

use std::net::IpAddr;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;
use yggdrasil_telephony::security::Cidr;

/// Risposta del firewall HTTP: non dice se è un blocco o una regola.
// TODO(Task 8): il testo vive in `yggdrasil_ui::security::NETWORK_FORBIDDEN`,
// che il Task 8 scrive; il valore è lo stesso, da sostituire con quel riferimento.
pub const NETWORK_FORBIDDEN: &str = "Accesso non consentito da questa rete";

/// Stato osservato a runtime, scritto dai task di rilevamento e di lettura
/// del log (Task 3-5) e letto dal controllo dell'hardening.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeStatus {
    /// Il rilevatore delle intrusioni sta girando.
    pub detector_running: bool,
    /// Ultima lettura riuscita di `security.log`.
    pub security_log_read_at: Option<jiff::Timestamp>,
    /// `res_security_log` caricato in Asterisk; `None` se non si sa.
    pub security_module_loaded: Option<bool>,
    /// L'ACL SIP generata ha lasciato fuori dei blocchi (oltre il massimo).
    pub acl_truncated: bool,
    /// Host dei trunk che non si risolvono.
    pub unresolved_trunks: Vec<String>,
    /// IP dei trunk approvati (letterali e risolti): zone implicite fidate.
    pub trunk_ips: Vec<IpAddr>,
}

/// Scrive lo stato osservato nel documento `security_runtime` di
/// `platform_config` (letto da `yggdrasil check-security`).
pub async fn write_runtime(state: &crate::AppState) -> Result<(), mongodb::error::Error> {
    check::write_runtime_doc(state).await
}

/// Ogni quanto si riscrive `security_runtime`: al massimo una volta al minuto.
pub const RUNTIME_WRITE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

/// Scrive `security_runtime` subito e poi ogni minuto, fino allo spegnimento.
/// Un errore si scrive nel log e non ferma il servizio.
pub async fn run_runtime_writer(state: crate::AppState) {
    let mut ticker = tokio::time::interval(RUNTIME_WRITE_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = state.shutdown.cancelled() => return,
            _ = ticker.tick() => {
                if let Err(error) = write_runtime(&state).await {
                    tracing::warn!("scrittura di security_runtime non riuscita: {error}");
                }
            }
        }
    }
}

/// Stato condiviso della sicurezza, dentro `AppState`.
#[derive(Clone)]
pub struct SecurityShared {
    snapshot: Arc<RwLock<Arc<FirewallSnapshot>>>,
    pub runtime: Arc<Mutex<RuntimeStatus>>,
    pub trusted_proxies: Arc<Vec<Cidr>>,
    /// Contatori e ultimi eventi del rilevamento.
    pub detector: Arc<Mutex<Detector>>,
    /// Rigenerazione distanziata dell'ACL SIP.
    pub acl_refresh: AclRefresher,
    /// Sveglia la scadenza dei blocchi a ogni blocco nuovo o tolto.
    pub ban_wake: Arc<tokio::sync::Notify>,
}

impl SecurityShared {
    pub fn new(trusted_proxies: Vec<Cidr>) -> Self {
        Self {
            snapshot: Arc::new(RwLock::new(Arc::new(FirewallSnapshot::default()))),
            runtime: Arc::new(Mutex::new(RuntimeStatus::default())),
            trusted_proxies: Arc::new(trusted_proxies),
            detector: Arc::new(Mutex::new(Detector::new())),
            acl_refresh: AclRefresher::new(),
            ban_wake: Arc::new(tokio::sync::Notify::new()),
        }
    }

    /// Istantanea corrente (una copia dell'`Arc`, senza tenere il lucchetto).
    pub fn snapshot(&self) -> Arc<FirewallSnapshot> {
        match self.snapshot.read() {
            Ok(guard) => guard.clone(),
            // Il lucchetto avvelenato contiene comunque un valore intero: si
            // scrive solo sostituendo l'`Arc`.
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Sostituisce l'istantanea.
    pub fn replace(&self, snapshot: FirewallSnapshot) {
        let snapshot = Arc::new(snapshot);
        match self.snapshot.write() {
            Ok(mut guard) => *guard = snapshot,
            Err(poisoned) => *poisoned.into_inner() = snapshot,
        }
    }

    /// Copia dello stato osservato.
    pub fn runtime(&self) -> RuntimeStatus {
        match self.runtime.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Modifica lo stato osservato.
    pub fn update_runtime(&self, change: impl FnOnce(&mut RuntimeStatus)) {
        match self.runtime.lock() {
            Ok(mut guard) => change(&mut guard),
            Err(poisoned) => change(&mut poisoned.into_inner()),
        }
    }

    /// Annota che `security.log` è stato letto adesso.
    pub fn mark_security_log_read(&self) {
        self.update_runtime(|runtime| runtime.security_log_read_at = Some(jiff::Timestamp::now()));
    }

    /// Registra un'osservazione nel rilevatore, con le regole dell'istantanea.
    pub fn observe(&self, obs: Observation, now: Instant, snap: &FirewallSnapshot) -> Outcome {
        match self.detector.lock() {
            Ok(mut guard) => guard.observe(obs, now, snap, &snap.settings),
            Err(poisoned) => poisoned
                .into_inner()
                .observe(obs, now, snap, &snap.settings),
        }
    }

    /// Ultimi eventi del rilevamento (al massimo 500), dal più recente.
    pub fn recent_events(&self) -> Vec<EventRow> {
        match self.detector.lock() {
            Ok(guard) => guard.recent_events(),
            Err(poisoned) => poisoned.into_inner().recent_events(),
        }
    }

    /// IP dei trunk approvati.
    pub fn trunk_ips(&self) -> Vec<IpAddr> {
        self.runtime().trunk_ips
    }
}

impl Default for SecurityShared {
    /// Proxy fidati: il loopback.
    fn default() -> Self {
        Self::new(
            crate::config::DEFAULT_TRUSTED_PROXIES
                .iter()
                .filter_map(|value| Cidr::parse(value).ok())
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_is_seen_by_every_clone() {
        let shared = SecurityShared::default();
        let other = shared.clone();
        let ip: IpAddr = "198.51.100.1".parse().unwrap();
        assert!(shared.snapshot().web_bans.is_empty());

        let mut snapshot = FirewallSnapshot::default();
        snapshot.web_bans.insert(ip);
        other.replace(snapshot);

        assert!(shared.snapshot().web_bans.contains(&ip));
    }

    #[test]
    fn default_trusts_the_loopback_proxies() {
        let shared = SecurityShared::default();
        assert_eq!(shared.trusted_proxies.len(), 2);
    }
}
