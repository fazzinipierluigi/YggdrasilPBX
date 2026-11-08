use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;
use yggdrasil_asterisk_supervisor::{
    AsteriskState, AsteriskStatus, BackoffConfig, SupervisorConfig, run, status_channel,
};

const WAIT: Duration = Duration::from_secs(10);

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
        health_check_interval: Duration::from_millis(100),
        max_consecutive_health_check_failures: 2,
        restart_backoff: BackoffConfig {
            initial_delay: Duration::from_millis(100),
            max_delay: Duration::from_secs(2),
            multiplier: 2.0,
        },
        log_file: None,
    }
}

fn fake_asterisk_path() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk"))
}

async fn wait_status(
    rx: &mut tokio::sync::watch::Receiver<AsteriskStatus>,
    what: &str,
    predicate: impl FnMut(&AsteriskStatus) -> bool,
) -> AsteriskStatus {
    tokio::time::timeout(WAIT, rx.wait_for(predicate))
        .await
        .unwrap_or_else(|_| panic!("scadenza in attesa di: {what}"))
        .unwrap_or_else(|_| panic!("canale chiuso in attesa di: {what}"))
        .clone()
}

#[test]
fn initial_status_is_starting() {
    let (_tx, rx) = status_channel();
    let status = rx.borrow().clone();
    assert_eq!(status.state, AsteriskState::Starting);
    assert_eq!(status.restarts, 0);
    assert_eq!(status.last_restart_unix, None);
    assert_eq!(status.last_health_ok, None);
    assert_eq!(status.reloads, 0);
    assert_eq!(status.last_reload, None);
}

#[tokio::test]
async fn status_follows_start_crash_and_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = test_config(tmp.path().to_path_buf());
    // `Restarting` dura quanto l'attesa prima del riavvio: con 100 ms il
    // `watch` poteva coalescere `Restarting` nel `Running` successivo e
    // l'attesa del test scadere. Con 2 s lo stato resta osservabile; il test
    // attende comunque una condizione (il contatore), non un tempo fisso.
    config.restart_backoff.initial_delay = Duration::from_secs(2);
    std::fs::create_dir_all(&config.config_dir).unwrap();
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
    // Crash del finto 600 ms dopo il primo avvio (una sola volta per directory).
    std::fs::write(
        config.config_dir.join(".fake_asterisk_exit_after_ms"),
        "600",
    )
    .unwrap();

    let (status_tx, mut status_rx) = status_channel();
    assert_eq!(status_rx.borrow().state, AsteriskState::Starting);
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let binary = fake_asterisk_path();
    let handle = tokio::spawn(async move {
        run(
            config,
            Some(binary),
            async move {
                let _ = shutdown_rx.await;
            },
            std::sync::Arc::new(tokio::sync::Notify::new()),
            status_tx,
            yggdrasil_asterisk_supervisor::control_channel().1,
        )
        .await
    });

    let running = wait_status(&mut status_rx, "Running", |s| {
        s.state == AsteriskState::Running
    })
    .await;
    assert_eq!(running.last_health_ok, Some(true));
    assert_eq!(running.restarts, 0);

    // Il contatore sale insieme al passaggio a `Restarting` (stessa
    // pubblicazione): si attende il contatore, poi si verifica lo stato.
    let restarting = wait_status(&mut status_rx, "primo riavvio", |s| s.restarts == 1).await;
    assert_eq!(restarting.state, AsteriskState::Restarting);
    assert!(restarting.last_restart_unix.is_some());

    // Dopo il riavvio il finto resta vivo: si torna a Running.
    let again = wait_status(&mut status_rx, "Running dopo il riavvio", |s| {
        s.state == AsteriskState::Running && s.restarts == 1
    })
    .await;
    assert_eq!(again.last_health_ok, Some(true));

    let _ = shutdown_tx.send(());
    tokio::time::timeout(WAIT, handle)
        .await
        .expect("run() non è terminato")
        .unwrap()
        .unwrap();
    wait_status(&mut status_rx, "Stopped", |s| {
        s.state == AsteriskState::Stopped
    })
    .await;
}

/// Un reload via ARI fallito ripiega sul riavvio, che conta come tale.
#[tokio::test]
async fn failed_reload_counts_as_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let config = test_config(tmp.path().to_path_buf());
    std::fs::create_dir_all(&config.config_dir).unwrap();
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
    std::fs::write(config.config_dir.join(".fake_asterisk_reload_fails"), "").unwrap();

    let (status_tx, mut status_rx) = status_channel();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let reload = std::sync::Arc::new(tokio::sync::Notify::new());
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

    wait_status(&mut status_rx, "Running", |s| {
        s.state == AsteriskState::Running
    })
    .await;
    reload.notify_one();
    let after = wait_status(&mut status_rx, "riavvio da reload", |s| s.restarts == 1).await;
    assert!(after.last_restart_unix.is_some());

    let _ = shutdown_tx.send(());
    let _ = tokio::time::timeout(WAIT, handle).await;
}

/// Lo stato `Installing` si vede davvero (installazione appesa su un server
/// che accetta la connessione e non risponde), e lo shutdown durante
/// l'installazione porta a `Stopped`.
#[tokio::test]
async fn shutdown_during_installation_ends_stopped() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        loop {
            if let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let mut config = test_config(tmp.path().to_path_buf());
    config.download_url = format!("http://{addr}/asterisk.tar.gz");
    let (status_tx, mut status_rx) = status_channel();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let handle = tokio::spawn(async move {
        run(
            config,
            None,
            async move {
                let _ = shutdown_rx.await;
            },
            std::sync::Arc::new(tokio::sync::Notify::new()),
            status_tx,
            yggdrasil_asterisk_supervisor::control_channel().1,
        )
        .await
    });
    let installing = wait_status(&mut status_rx, "Installing", |s| {
        s.state == AsteriskState::Installing
    })
    .await;
    assert_eq!(installing.restarts, 0);

    let _ = shutdown_tx.send(());
    tokio::time::timeout(WAIT, handle)
        .await
        .expect("run() non è terminato dopo lo shutdown")
        .unwrap()
        .unwrap();
    wait_status(&mut status_rx, "Stopped", |s| {
        s.state == AsteriskState::Stopped
    })
    .await;
}
