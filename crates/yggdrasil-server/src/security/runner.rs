//! Collega rilevatore, blocchi e fonti: login web, token della v1,
//! `security.log`, avvio dei task.

use super::detector::ProvScanNote;
use super::{Observation, Outcome, SecEvent, acl_refresh, bans, seclog, trunk_dns};
use crate::tenant::AppState;
use mongodb::bson::DateTime;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Instant;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use yggdrasil_telephony::security::canonical_ip;

/// Eventi SIP in coda fra lettore e rilevatore.
const SIP_QUEUE: usize = 1024;

/// Registra `obs` nel rilevatore e, se la soglia è raggiunta, mette il
/// blocco. Non fallisce: un errore resta nel log.
pub async fn handle_observation(state: &AppState, obs: Observation) {
    let snap = state.security.snapshot();
    let ip = canonical_ip(obs.ip());
    let outcome = state.security.observe(obs, Instant::now(), &snap);
    let Outcome::Ban { rule, scope } = outcome else {
        return;
    };
    match bans::apply_ban(state, ip, rule, scope, None, None, DateTime::now()).await {
        Ok(Some(ban)) => {
            // Il contatore riparte da zero solo a blocco messo: se il DB
            // fallisce, la prossima osservazione riprova.
            state.security.clear_counters(ip);
            tracing::warn!(
                "IP {ip} bloccato per {rule:?} (ambito {scope:?}, recidiva {})",
                ban.recidive
            );
        }
        Ok(None) => state.security.clear_counters(ip),
        Err(error) => tracing::error!("blocco di {ip} non applicato: {error:?}"),
    }
}

/// Segnala un login web fallito (solo credenziali non valide) dall'IP del
/// client. Non fallisce mai il login: il chiamante lo lancia in un task.
pub async fn report_login_failure(state: &AppState, ip: IpAddr) {
    handle_observation(state, Observation::WebLogin(ip)).await;
}

/// Lancia [`report_login_failure`] senza attendere. Senza IP (richiesta
/// senza `ClientAddr`) non fa niente.
pub(crate) fn spawn_login_failure(state: &AppState, ip: Option<IpAddr>) {
    let Some(ip) = ip else {
        return;
    };
    let state = state.clone();
    tokio::spawn(async move { report_login_failure(&state, ip).await });
}

/// Segnala un Bearer della v1 rifiutato con `unauthenticated` dall'IP del
/// client (regola `WebLogin`, sorgente `api`). Non fallisce mai la risposta:
/// il chiamante la lancia in un task.
pub async fn report_api_token_failure(state: &AppState, ip: IpAddr) {
    handle_observation(state, Observation::ApiToken(ip)).await;
}

/// Lancia [`report_api_token_failure`] senza attendere. Senza IP (richiesta
/// senza `ClientAddr`) non fa niente.
#[expect(
    dead_code,
    reason = "contratto per l'ingresso Bearer della v1, che la userà (Task 4)"
)]
pub(crate) fn spawn_api_token_failure(state: &AppState, ip: Option<IpAddr>) {
    let Some(ip) = ip else {
        return;
    };
    let state = state.clone();
    tokio::spawn(async move { report_api_token_failure(&state, ip).await });
}

/// Segnala una richiesta di provisioning respinta (404/403) dall'IP del
/// client. Non fallisce mai la risposta: il chiamante la lancia in un task.
pub async fn report_prov_scan(state: &AppState, ip: IpAddr, note: ProvScanNote) {
    handle_observation(state, Observation::ProvScan { ip, note }).await;
}

/// Lancia [`report_prov_scan`] senza attendere.
pub(crate) fn spawn_prov_scan(state: &AppState, ip: IpAddr, note: ProvScanNote) {
    let state = state.clone();
    tokio::spawn(async move { report_prov_scan(&state, ip, note).await });
}

/// Inoltra al rilevatore gli eventi letti dal log.
async fn run_sip_consumer(
    state: AppState,
    mut events: mpsc::Receiver<SecEvent>,
    cancel: CancellationToken,
) {
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            event = events.recv() => match event {
                Some(event) => handle_observation(&state, Observation::Sip(event)).await,
                None => return,
            }
        }
    }
}

/// Avvia i task della sicurezza: rigenerazione dell'ACL, scadenza dei
/// blocchi, risoluzione dei trunk e, con `log_path` (modo normale con
/// Asterisk configurato), lettore del log di sicurezza e rilevatore SIP.
/// Si fermano con `state.shutdown`.
pub fn spawn_security_tasks(state: &AppState, log_path: Option<PathBuf>) -> Vec<JoinHandle<()>> {
    let cancel = state.shutdown.clone();
    let mut tasks = vec![
        tokio::spawn(acl_refresh::run_acl_refresh(state.clone(), cancel.clone())),
        tokio::spawn(bans::run_ban_expiry(state.clone(), cancel.clone())),
        tokio::spawn(trunk_dns::run_trunk_dns(state.clone(), cancel.clone())),
    ];
    if let Some(path) = log_path {
        let (tx, rx) = mpsc::channel(SIP_QUEUE);
        tasks.push(tokio::spawn(seclog::run_security_log_reader(
            path,
            tx,
            state.security.clone(),
            cancel.clone(),
        )));
        tasks.push(tokio::spawn(run_sip_consumer(state.clone(), rx, cancel)));
    }
    state
        .security
        .update_runtime(|runtime| runtime.detector_running = true);
    tasks
}
