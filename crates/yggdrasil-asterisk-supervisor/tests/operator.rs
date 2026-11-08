//! Avvio e arresto di Asterisk su comando dell'operatore: il supervisore
//! uccide il processo e non lo rilancia finché non arriva `Running`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, watch};
use yggdrasil_asterisk_supervisor::{
    AsteriskDesired, AsteriskState, AsteriskStatus, BackoffConfig, SupervisorConfig,
    control_channel, run, status_channel,
};

const WAIT: Duration = Duration::from_secs(10);
const HEALTH_INTERVAL: Duration = Duration::from_millis(100);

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

fn test_config(data_dir: PathBuf, backoff: Duration) -> SupervisorConfig {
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
        health_check_interval: HEALTH_INTERVAL,
        // Soglia alta: un fake lento sotto carico non deve sembrare un crash.
        max_consecutive_health_check_failures: 20,
        restart_backoff: BackoffConfig {
            initial_delay: backoff,
            max_delay: backoff,
            multiplier: 1.0,
        },
        log_file: None,
    }
}

fn starts(config_dir: &Path) -> usize {
    std::fs::read_to_string(config_dir.join(".fake_asterisk_starts"))
        .unwrap_or_default()
        .lines()
        .count()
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

/// Lascia passare tre intervalli di health check.
async fn three_health_checks() {
    tokio::time::sleep(HEALTH_INTERVAL * 3 + Duration::from_millis(100)).await;
}

struct Harness {
    config_dir: PathBuf,
    ari_port: u16,
    reload: Arc<Notify>,
    status: watch::Receiver<AsteriskStatus>,
    control: watch::Sender<AsteriskDesired>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    handle: tokio::task::JoinHandle<Result<(), yggdrasil_asterisk_supervisor::SupervisorError>>,
    _tmp: tempfile::TempDir,
}

impl Harness {
    /// Avvia il supervisore sul fake. `before` prepara la directory di
    /// configurazione (per esempio il marker del crash).
    async fn spawn(backoff: Duration, before: impl FnOnce(&Path)) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let config = test_config(tmp.path().to_path_buf(), backoff);
        std::fs::create_dir_all(&config.config_dir).unwrap();
        yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
        let config_dir = config.config_dir.clone();
        let ari_port = config.ari_port;
        before(&config_dir);

        let (status_tx, status) = status_channel();
        let (control, control_rx) = control_channel();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let reload = Arc::new(Notify::new());
        let reload_for_run = reload.clone();
        let binary = PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk"));
        let handle = tokio::spawn(async move {
            run(
                config,
                Some(binary),
                async move {
                    let _ = shutdown_rx.await;
                },
                reload_for_run,
                status_tx,
                control_rx,
            )
            .await
        });
        Self {
            config_dir,
            ari_port,
            reload,
            status,
            control,
            shutdown: Some(shutdown_tx),
            handle,
            _tmp: tmp,
        }
    }

    async fn running(backoff: Duration) -> Self {
        let mut harness = Self::spawn(backoff, |_| {}).await;
        wait_status(&mut harness.status, "Running", |s| {
            s.state == AsteriskState::Running
        })
        .await;
        harness
    }

    async fn stop_asterisk(&mut self) -> AsteriskStatus {
        self.control.send_replace(AsteriskDesired::Stopped);
        wait_status(&mut self.status, "StoppedByOperator", |s| {
            s.state == AsteriskState::StoppedByOperator
        })
        .await
    }

    async fn finish(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        let _ = tokio::time::timeout(WAIT, self.handle).await;
    }
}

async fn ari_port_is_closed(port: u16) -> bool {
    tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_err()
}

#[tokio::test]
async fn stop_kills_the_process_and_nothing_is_relaunched() {
    let mut harness = Harness::running(Duration::from_millis(100)).await;
    assert_eq!(starts(&harness.config_dir), 1);

    let stopped = harness.stop_asterisk().await;
    assert_eq!(stopped.restarts, 0);

    three_health_checks().await;
    assert_eq!(
        harness.status.borrow().state,
        AsteriskState::StoppedByOperator
    );
    assert_eq!(starts(&harness.config_dir), 1, "nessun rilancio");
    assert!(ari_port_is_closed(harness.ari_port).await, "processo vivo");
    harness.finish().await;
}

#[tokio::test]
async fn reload_while_stopped_does_nothing() {
    let mut harness = Harness::running(Duration::from_millis(100)).await;
    harness.stop_asterisk().await;

    harness.reload.notify_one();
    three_health_checks().await;

    let status = harness.status.borrow().clone();
    assert_eq!(status.state, AsteriskState::StoppedByOperator);
    assert_eq!(status.reloads, 0);
    assert_eq!(status.restarts, 0);
    assert_eq!(starts(&harness.config_dir), 1);
    assert!(ari_port_is_closed(harness.ari_port).await);

    // Il permesso è stato consumato: l'avvio non produce un reload.
    harness.control.send_replace(AsteriskDesired::Running);
    wait_status(&mut harness.status, "Running", |s| {
        s.state == AsteriskState::Running
    })
    .await;
    three_health_checks().await;
    assert_eq!(harness.status.borrow().reloads, 0);
    harness.finish().await;
}

#[tokio::test]
async fn start_after_stop_runs_again_without_counting_a_restart() {
    let mut harness = Harness::running(Duration::from_secs(30)).await;
    harness.stop_asterisk().await;

    harness.control.send_replace(AsteriskDesired::Running);
    let running = wait_status(&mut harness.status, "Running", |s| {
        s.state == AsteriskState::Running
    })
    .await;

    assert_eq!(running.restarts, 0);
    assert_eq!(starts(&harness.config_dir), 2);
    harness.finish().await;
}

#[tokio::test]
async fn crash_after_operator_start_is_relaunched_with_backoff() {
    let mut harness = Harness::running(Duration::from_millis(200)).await;
    harness.stop_asterisk().await;
    // Il finto cade 400 ms dopo il prossimo avvio (una sola volta).
    std::fs::write(
        harness.config_dir.join(".fake_asterisk_exit_after_ms"),
        "400",
    )
    .unwrap();

    harness.control.send_replace(AsteriskDesired::Running);
    wait_status(&mut harness.status, "riavvio dopo il crash", |s| {
        s.restarts == 1
    })
    .await;
    wait_status(&mut harness.status, "Running dopo il crash", |s| {
        s.state == AsteriskState::Running && s.restarts == 1
    })
    .await;
    assert_eq!(starts(&harness.config_dir), 3);
    harness.finish().await;
}

#[tokio::test]
async fn stop_during_backoff_cancels_the_relaunch() {
    // Backoff da 30 s: se l'arresto non lo interrompesse il test scadrebbe.
    let mut harness = Harness::spawn(Duration::from_secs(30), |config_dir| {
        std::fs::write(config_dir.join(".fake_asterisk_exit_after_ms"), "100").unwrap();
    })
    .await;
    wait_status(&mut harness.status, "crash e backoff", |s| {
        s.restarts == 1 && s.state == AsteriskState::Restarting
    })
    .await;

    harness.stop_asterisk().await;

    three_health_checks().await;
    assert_eq!(
        harness.status.borrow().state,
        AsteriskState::StoppedByOperator
    );
    assert_eq!(starts(&harness.config_dir), 1);
    harness.finish().await;
}

#[tokio::test]
async fn shutdown_while_stopped_ends_stopped() {
    let mut harness = Harness::running(Duration::from_millis(100)).await;
    harness.stop_asterisk().await;
    let mut status = harness.status.clone();

    harness.finish().await;

    wait_status(&mut status, "Stopped", |s| {
        s.state == AsteriskState::Stopped
    })
    .await;
}

/// Un log oltre i 10 MiB viene copiato in `<nome>.1` e svuotato sul posto
/// prima dell'avvio di Asterisk.
#[tokio::test]
async fn oversized_log_is_rotated_before_start() {
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("asterisk.log");
    std::fs::File::create(&log)
        .unwrap()
        .set_len(10 * 1024 * 1024 + 1)
        .unwrap();
    let mut config = test_config(tmp.path().to_path_buf(), Duration::from_millis(100));
    config.log_file = Some(log.clone());
    std::fs::create_dir_all(&config.config_dir).unwrap();
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();

    let (status_tx, mut status) = status_channel();
    let (_control, control_rx) = control_channel();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk"));
    let handle = tokio::spawn(async move {
        run(
            config,
            Some(binary),
            async move {
                let _ = shutdown_rx.await;
            },
            Arc::new(Notify::new()),
            status_tx,
            control_rx,
        )
        .await
    });

    wait_status(&mut status, "Running", |s| {
        s.state == AsteriskState::Running
    })
    .await;

    assert_eq!(std::fs::metadata(&log).unwrap().len(), 0);
    assert_eq!(
        std::fs::metadata(tmp.path().join("asterisk.log.1"))
            .unwrap()
            .len(),
        10 * 1024 * 1024 + 1
    );
    let _ = shutdown_tx.send(());
    let _ = tokio::time::timeout(WAIT, handle).await;
}

/// Con Asterisk in esecuzione il log gonfio viene ruotato a un health check:
/// `asterisk.log` resta (svuotato), `.1` ha il contenuto vecchio, due file.
#[tokio::test]
async fn oversized_log_is_rotated_while_running_on_a_health_tick() {
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("asterisk.log");
    let mut config = test_config(tmp.path().to_path_buf(), Duration::from_millis(100));
    config.log_file = Some(log.clone());
    std::fs::create_dir_all(&config.config_dir).unwrap();
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();

    let (status_tx, mut status) = status_channel();
    let (_control, control_rx) = control_channel();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk"));
    let handle = tokio::spawn(async move {
        run(
            config,
            Some(binary),
            async move {
                let _ = shutdown_rx.await;
            },
            Arc::new(Notify::new()),
            status_tx,
            control_rx,
        )
        .await
    });
    wait_status(&mut status, "Running", |s| {
        s.state == AsteriskState::Running
    })
    .await;

    // Il log cresce mentre Asterisk gira.
    std::fs::write(&log, b"vecchio").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&log)
        .unwrap()
        .set_len(10 * 1024 * 1024 + 1)
        .unwrap();
    let previous = tmp.path().join("asterisk.log.1");
    let deadline = tokio::time::Instant::now() + WAIT;
    while !previous.exists() || std::fs::metadata(&log).map(|m| m.len()).unwrap_or(1) != 0 {
        assert!(tokio::time::Instant::now() < deadline, "log non ruotato");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    assert!(std::fs::read(&previous).unwrap().starts_with(b"vecchio"));
    let files = std::fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("asterisk.log"))
        .count();
    assert_eq!(files, 2);
    assert_eq!(starts(&config_dir_of(tmp.path())), 1);
    let _ = shutdown_tx.send(());
    let _ = tokio::time::timeout(WAIT, handle).await;
}

fn config_dir_of(data_dir: &Path) -> PathBuf {
    data_dir.join("etc")
}

/// Un reload notificato insieme al comando di avvio non deve arrivare al
/// processo appena lanciato (il permesso in sospeso viene scartato).
#[tokio::test]
async fn pending_reload_is_dropped_on_operator_start() {
    let mut harness = Harness::running(Duration::from_millis(100)).await;
    for _ in 0..10 {
        harness.stop_asterisk().await;
        harness.control.send_replace(AsteriskDesired::Running);
        harness.reload.notify_one();
        wait_status(&mut harness.status, "Running", |s| {
            s.state == AsteriskState::Running
        })
        .await;
    }
    three_health_checks().await;

    let status = harness.status.borrow().clone();
    assert_eq!(status.reloads, 0);
    assert_eq!(status.restarts, 0);
    harness.finish().await;
}
