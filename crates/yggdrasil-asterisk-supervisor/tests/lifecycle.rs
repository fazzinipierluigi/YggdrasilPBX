use std::time::Duration;
use yggdrasil_asterisk_supervisor::{BackoffConfig, SupervisorConfig, run};

fn fake_asterisk_path() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk"))
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn test_config(data_dir: std::path::PathBuf, ari_port: u16) -> SupervisorConfig {
    SupervisorConfig {
        data_dir: data_dir.clone(),
        config_dir: data_dir.join("etc"),
        download_url: "http://example.invalid/unused".to_string(),
        public_keys: vec![],
        version: "22.0.1".to_string(),
        ari_port,
        ari_username: "yggdrasil".to_string(),
        ari_password: "changeme".to_string(),
        health_check_interval: Duration::from_millis(200),
        max_consecutive_health_check_failures: 2,
        restart_backoff: BackoffConfig {
            initial_delay: Duration::from_millis(100),
            max_delay: Duration::from_secs(2),
            multiplier: 2.0,
        },
    }
}

#[tokio::test]
async fn run_starts_the_process_and_stops_on_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = test_config(tmp.path().to_path_buf(), port);
    std::fs::create_dir_all(&config.config_dir).unwrap();

    // SAFETY: mutazione di variabili d'ambiente di processo — sound solo se
    // nessun altro thread le legge/scrive concorrentemente. Questo file va
    // eseguito con `--test-threads=1` (vedi nota nel brief), quindi i due
    // test di questo binario girano in sequenza e non c'è concorrenza reale.
    unsafe {
        std::env::set_var("FAKE_ASTERISK_PORT", port.to_string());
        std::env::set_var("FAKE_ASTERISK_ARI_USER", &config.ari_username);
        std::env::set_var("FAKE_ASTERISK_ARI_PASS", &config.ari_password);
        std::env::remove_var("FAKE_ASTERISK_EXIT_AFTER_MS");
    }

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let binary = fake_asterisk_path();

    let handle = tokio::spawn(async move {
        run(config, Some(binary), async move {
            let _ = shutdown_rx.await;
        })
        .await
    });

    // dà tempo al processo di avviarsi e superare almeno un health check
    tokio::time::sleep(Duration::from_millis(500)).await;

    let _ = shutdown_tx.send(());
    let result = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run() non è terminato entro il timeout")
        .unwrap();

    assert!(result.is_ok());
}

#[tokio::test]
async fn run_restarts_the_process_after_a_crash() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let mut config = test_config(tmp.path().to_path_buf(), port);
    config.health_check_interval = Duration::from_millis(100);
    std::fs::create_dir_all(&config.config_dir).unwrap();

    // SAFETY: vedi nota nel test precedente — sound perché il file è
    // eseguito con `--test-threads=1`.
    unsafe {
        std::env::set_var("FAKE_ASTERISK_PORT", port.to_string());
        std::env::set_var("FAKE_ASTERISK_ARI_USER", &config.ari_username);
        std::env::set_var("FAKE_ASTERISK_ARI_PASS", &config.ari_password);
        // il processo va in crash dopo 300ms dal primo avvio; ai riavvii successivi
        // non ricrea la variabile, quindi resta vivo (evita crash-loop infinito nel test)
        std::env::set_var("FAKE_ASTERISK_EXIT_AFTER_MS", "300");
    }

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let binary = fake_asterisk_path();

    let handle = tokio::spawn(async move {
        run(config, Some(binary), async move {
            let _ = shutdown_rx.await;
        })
        .await
    });

    // aspetta più a lungo del crash simulato + almeno un ciclo di health check
    // dopo il riavvio, per dare tempo al supervisor di rilevare il crash e
    // rilanciare il processo con successo
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let ari = yggdrasil_ari::AriClient::new(
        format!("http://127.0.0.1:{port}/ari"),
        "yggdrasil",
        "changeme",
    );
    let post_restart_ping = ari.ping().await;

    let _ = shutdown_tx.send(());
    let _ = tokio::time::timeout(Duration::from_secs(5), handle).await;

    assert!(
        post_restart_ping.is_ok(),
        "il processo dovrebbe essere stato riavviato ed essere di nuovo raggiungibile"
    );
}
