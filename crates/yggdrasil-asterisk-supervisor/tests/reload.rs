//! Reload della configurazione via ARI: dopo una notifica il supervisor
//! ricarica i moduli (`PUT /ari/asterisk/modules/{modulo}`) senza riavviare
//! il processo; solo se un reload fallisce ripiega sul riavvio.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, watch};
use yggdrasil_asterisk_supervisor::{
    AsteriskState, AsteriskStatus, BackoffConfig, SupervisorConfig, run, status_channel,
};

const WAIT: Duration = Duration::from_secs(10);

/// Moduli ricaricati, nell'ordine richiesto.
const EXPECTED_RELOADS: [&str; 3] = ["res_pjsip.so", "pbx_config.so", "app_queue.so"];

fn free_port() -> u16 {
    static HANDED_OUT: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        if HANDED_OUT.lock().unwrap().insert(port) {
            return port;
        }
    }
}

fn test_config(data_dir: std::path::PathBuf) -> SupervisorConfig {
    SupervisorConfig {
        data_dir: data_dir.clone(),
        config_dir: data_dir.join("etc"),
        download_url: "http://example.invalid/unused".to_string(),
        public_keys: vec![],
        version: "22.0.1".to_string(),
        ari_port: free_port(),
        ari_username: "yggdrasil".to_string(),
        ari_password: "changeme".to_string(),
        health_check_interval: Duration::from_millis(200),
        // Soglia alta: un fake lento sotto carico non deve essere scambiato
        // per un crash, gli unici riavvii ammessi sono quelli del reload.
        max_consecutive_health_check_failures: 20,
        restart_backoff: BackoffConfig {
            initial_delay: Duration::from_secs(30),
            max_delay: Duration::from_secs(30),
            multiplier: 2.0,
        },
    }
}

fn fake_asterisk_path() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk"))
}

fn lines(config_dir: &Path, file: &str) -> Vec<String> {
    std::fs::read_to_string(config_dir.join(file))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

async fn wait_status(
    rx: &mut watch::Receiver<AsteriskStatus>,
    what: &str,
    predicate: impl FnMut(&AsteriskStatus) -> bool,
) -> AsteriskStatus {
    tokio::time::timeout(WAIT, rx.wait_for(predicate))
        .await
        .unwrap_or_else(|_| panic!("scadenza in attesa di: {what}"))
        .unwrap_or_else(|_| panic!("canale chiuso in attesa di: {what}"))
        .clone()
}

struct Running {
    config_dir: std::path::PathBuf,
    reload: Arc<Notify>,
    status: watch::Receiver<AsteriskStatus>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    handle: tokio::task::JoinHandle<Result<(), yggdrasil_asterisk_supervisor::SupervisorError>>,
    _tmp: tempfile::TempDir,
}

/// Avvia il supervisor sul fake e attende il primo health check superato.
/// `reload_fails`: crea il marker che fa rispondere 500 ai reload.
async fn start(reload_fails: bool) -> Running {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path().to_path_buf());
    std::fs::create_dir_all(&config.config_dir).unwrap();
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
    let config_dir = config.config_dir.clone();
    if reload_fails {
        std::fs::write(config_dir.join(".fake_asterisk_reload_fails"), "").unwrap();
    }

    let (status_tx, mut status) = status_channel();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let reload = Arc::new(Notify::new());
    let reload_for_run = reload.clone();
    let binary = fake_asterisk_path();
    let handle = tokio::spawn(async move {
        run(
            config,
            Some(binary),
            async move {
                let _ = shutdown_rx.await;
            },
            reload_for_run,
            status_tx,
        )
        .await
    });
    wait_status(&mut status, "Running", |s| {
        s.state == AsteriskState::Running
    })
    .await;

    Running {
        config_dir,
        reload,
        status,
        shutdown: Some(shutdown_tx),
        handle,
        _tmp: tmp,
    }
}

impl Running {
    async fn stop(mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        tokio::time::timeout(WAIT, &mut self.handle)
            .await
            .expect("run() non è terminato")
            .unwrap()
            .unwrap();
    }
}

#[tokio::test]
async fn reload_uses_ari_and_does_not_restart() {
    let mut running = start(false).await;

    running.reload.notify_one();
    let after = wait_status(&mut running.status, "esito del reload", |s| {
        s.last_reload.is_some()
    })
    .await;
    // Assestamento: un riavvio (sbagliato) avrebbe il tempo di comparire.
    tokio::time::sleep(Duration::from_secs(1)).await;

    assert_eq!(
        lines(&running.config_dir, ".fake_asterisk_reloads"),
        EXPECTED_RELOADS
    );
    assert_eq!(lines(&running.config_dir, ".fake_asterisk_starts").len(), 1);
    let outcome = after.last_reload.unwrap();
    assert!(outcome.ok);
    assert!(outcome.at_unix > 0);
    assert_eq!(after.reloads, 1);
    let now = running.status.borrow().clone();
    assert_eq!(now.restarts, 0);
    assert_eq!(now.state, AsteriskState::Running);
    running.stop().await;
}

#[tokio::test]
async fn burst_of_notifications_reloads_once() {
    let mut running = start(false).await;

    for _ in 0..10 {
        running.reload.notify_one();
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    wait_status(&mut running.status, "esito del reload", |s| {
        s.last_reload.is_some()
    })
    .await;
    // Una seconda raffica di reload, se ci fosse, arriverebbe qui.
    tokio::time::sleep(Duration::from_millis(1500)).await;

    assert_eq!(
        lines(&running.config_dir, ".fake_asterisk_reloads"),
        EXPECTED_RELOADS
    );
    let now = running.status.borrow().clone();
    assert_eq!(now.reloads, 1);
    assert_eq!(now.restarts, 0);
    assert_eq!(lines(&running.config_dir, ".fake_asterisk_starts").len(), 1);
    running.stop().await;
}

#[tokio::test]
async fn failed_reload_falls_back_to_restart() {
    let mut running = start(true).await;

    running.reload.notify_one();
    let after = wait_status(&mut running.status, "riavvio di ripiego", |s| {
        s.restarts == 1 && s.last_reload.is_some()
    })
    .await;
    let deadline = tokio::time::Instant::now() + WAIT;
    while lines(&running.config_dir, ".fake_asterisk_starts").len() < 2
        && tokio::time::Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    assert_eq!(lines(&running.config_dir, ".fake_asterisk_starts").len(), 2);
    assert!(!after.last_reload.unwrap().ok);
    assert_eq!(after.reloads, 1);
    assert!(after.last_restart_unix.is_some());
    running.stop().await;
}
