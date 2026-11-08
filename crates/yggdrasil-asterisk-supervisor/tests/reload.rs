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
        ami_port: 5038,
        ami_username: "svc-ami".to_string(),
        ami_password: "changeme-ami".to_string(),
        health_check_interval: Duration::from_millis(200),
        // Soglia alta: un fake lento sotto carico non deve essere scambiato
        // per un crash, gli unici riavvii ammessi sono quelli del reload.
        max_consecutive_health_check_failures: 20,
        restart_backoff: BackoffConfig {
            initial_delay: Duration::from_secs(30),
            max_delay: Duration::from_secs(30),
            multiplier: 2.0,
        },
        log_file: None,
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
    ari_port: u16,
    reload: Arc<Notify>,
    status: watch::Receiver<AsteriskStatus>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    handle: tokio::task::JoinHandle<Result<(), yggdrasil_asterisk_supervisor::SupervisorError>>,
    _tmp: tempfile::TempDir,
}

/// Avvia il supervisor sul fake e attende il primo health check superato.
/// `reload_fails`: crea il marker che fa rispondere 500 ai reload.
async fn start(reload_fails: bool) -> Running {
    let mut running = spawn(reload_fails, |_| {}).await;
    wait_status(&mut running.status, "Running", |s| {
        s.state == AsteriskState::Running
    })
    .await;
    running
}

/// Avvia il supervisor sul fake senza attendere nulla; `adjust` modifica la
/// configurazione di prova.
async fn spawn(reload_fails: bool, adjust: impl FnOnce(&mut SupervisorConfig)) -> Running {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = test_config(tmp.path().to_path_buf());
    adjust(&mut config);
    std::fs::create_dir_all(&config.config_dir).unwrap();
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
    let config_dir = config.config_dir.clone();
    let ari_port = config.ari_port;
    if reload_fails {
        std::fs::write(config_dir.join(".fake_asterisk_reload_fails"), "").unwrap();
    }

    let (status_tx, status) = status_channel();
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
            yggdrasil_asterisk_supervisor::control_channel().1,
        )
        .await
    });

    Running {
        config_dir,
        ari_port,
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

/// Un crash del processo durante il reload è un crash vero: riavvio con il
/// backoff (qui 30 s), non il riavvio immediato del ripiego.
#[tokio::test]
async fn crash_during_reload_restarts_with_backoff() {
    let mut running = start(false).await;
    std::fs::write(running.config_dir.join(".fake_asterisk_reload_crashes"), "").unwrap();

    running.reload.notify_one();
    let after = wait_status(&mut running.status, "riavvio dopo il crash", |s| {
        s.restarts == 1
    })
    .await;
    // Il ripiego immediato rilancerebbe il processo in pochi millisecondi;
    // con il backoff di 30 s il secondo avvio non arriva.
    tokio::time::sleep(Duration::from_millis(1500)).await;

    assert_eq!(after.state, AsteriskState::Restarting);
    assert_eq!(lines(&running.config_dir, ".fake_asterisk_starts").len(), 1);
    running.stop().await;
}

/// Reload riusciti più frequenti dell'intervallo dell'health check non lo
/// rimandano all'infinito: il primo health check (che porta a `Running`)
/// avviene comunque.
#[tokio::test]
async fn frequent_reloads_do_not_starve_the_health_check() {
    let mut running = spawn(false, |config| {
        config.health_check_interval = Duration::from_millis(1500);
    })
    .await;
    // Il fake deve essere in ascolto prima dei reload, altrimenti
    // fallirebbero e il supervisor ripiegherebbe sul riavvio.
    let ari = yggdrasil_ari::AriClient::new(
        format!("http://127.0.0.1:{}/ari", running.ari_port),
        "yggdrasil",
        "changeme",
    );
    let deadline = tokio::time::Instant::now() + WAIT;
    while ari.ping().await.is_err() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Una notifica ogni 200 ms per 5 s: ogni reload dura almeno la finestra
    // di accorpamento (500 ms), molto meno dell'intervallo di 1,5 s.
    let reload = running.reload.clone();
    let spam = tokio::spawn(async move {
        for _ in 0..25 {
            reload.notify_one();
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
    let reached = tokio::time::timeout(
        Duration::from_secs(4),
        running
            .status
            .wait_for(|s| s.state == AsteriskState::Running),
    )
    .await
    .is_ok_and(|seen| seen.is_ok());
    let _ = spam.await;

    assert!(
        reached,
        "l'health check deve avvenire anche durante reload continui"
    );
    let now = running.status.borrow().clone();
    assert!(now.reloads >= 2, "reload: {}", now.reloads);
    assert_eq!(now.restarts, 0);
    running.stop().await;
}

/// Uno shutdown durante la finestra di accorpamento (500 ms, arriva 100 ms
/// dopo la notifica) non la attende: soglia di 300 ms, che un'attesa del
/// resto della finestra (400 ms) supererebbe sempre (fix-wave T4-M-b; con
/// 1 s e lo shutdown insieme alla notifica non lo distingueva).
#[tokio::test]
async fn shutdown_right_after_a_reload_notification_stops_promptly() {
    let running = start(false).await;

    running.reload.notify_one();
    // Dentro la finestra: senza questa attesa lo shutdown può arrivare
    // insieme alla notifica e `select!` scegliere subito il suo ramo, e il
    // test non proverebbe nulla sulla finestra.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let started = std::time::Instant::now();
    running.stop().await;

    assert!(
        started.elapsed() < Duration::from_millis(300),
        "run() deve terminare senza attendere la finestra di 500 ms (impiegati {:?})",
        started.elapsed()
    );
}
