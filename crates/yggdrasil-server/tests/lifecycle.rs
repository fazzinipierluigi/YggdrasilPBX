//! NOTA DI CORREZIONE rispetto al brief: `std::env::set_var`/`remove_var`
//! sono `unsafe fn` in edition 2024 (non lo erano quando il codice del brief
//! è stato scritto) — il codice del brief preso alla lettera non compila.
//! Li racchiudiamo in un blocco `unsafe` con commento SAFETY, seguendo lo
//! stesso pattern già adottato in
//! `crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs`. Questo file va
//! quindi eseguito con `--test-threads=1` (nessun altro test in questo
//! binario legge/scrive le stesse variabili concorrentemente, ma
//! `Command::spawn` nel primo test legge l'ambiente del processo, quindi per
//! evitare qualunque race va comunque eseguito in sequenza).
use axum::{Router, routing::get};
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::time::Duration;
use tracing::level_filters::LevelFilter;
use yggdrasil_asterisk_supervisor::{BackoffConfig, SupervisorConfig};
use yggdrasil_server::{Config, LoggingConfig, Mode, run_with_asterisk};

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn test_http_config(port: u16) -> Config {
    Config {
        mode: Mode::DirectHttp,
        bind_addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
        http_port: port,
        domain: None,
        logging: LoggingConfig {
            path: PathBuf::from("/tmp/test.log"),
            level: LevelFilter::INFO,
        },
    }
}

fn test_asterisk_config(tmp: &std::path::Path) -> SupervisorConfig {
    SupervisorConfig {
        data_dir: tmp.join("data"),
        config_dir: tmp.join("etc"),
        download_url: "http://example.invalid/unused".to_string(),
        public_keys: vec![],
        version: "22.0.1".to_string(),
        ari_port: free_port(),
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
async fn asterisk_startup_failure_also_stops_the_http_server() {
    let http_port = free_port();
    let tmp = tempfile::tempdir().unwrap();
    let asterisk_config = test_asterisk_config(tmp.path());
    let nonexistent_binary = PathBuf::from("/nonexistent/asterisk-binary");
    let app = Router::new().route("/ping", get(|| async { "pong" }));
    let (_shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    yggdrasil_asterisk_supervisor::generate_minimal_config(&asterisk_config).unwrap();

    let result = tokio::time::timeout(
        Duration::from_secs(5),
        run_with_asterisk(
            test_http_config(http_port),
            app,
            asterisk_config,
            Some(nonexistent_binary),
            async move {
                let _ = shutdown_rx.await;
            },
            std::sync::Arc::new(tokio::sync::Notify::new()),
        ),
    )
    .await
    .expect("run_with_asterisk non è tornato entro il timeout");

    assert!(result.is_err());

    // Il listener HTTP deve essere stato chiuso insieme al fallimento Asterisk:
    // un tentativo di connessione alla stessa porta ora fallisce.
    let connect_result = tokio::time::timeout(
        Duration::from_millis(500),
        tokio::net::TcpStream::connect(("127.0.0.1", http_port)),
    )
    .await;
    assert!(
        connect_result.is_err() || connect_result.unwrap().is_err(),
        "la porta HTTP risulta ancora in ascolto dopo il fallimento di Asterisk"
    );
}

#[tokio::test]
async fn clean_shutdown_stops_both_subsystems_successfully() {
    let http_port = free_port();
    let tmp = tempfile::tempdir().unwrap();
    let asterisk_config = test_asterisk_config(tmp.path());
    // Un binario che esiste sempre e resta vivo indefinitamente: usiamo lo
    // stesso binario fittizio già usato dai test di yggdrasil-asterisk-supervisor.
    let fake_asterisk = PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk_lifecycle_test"));
    let app = Router::new().route("/ping", get(|| async { "pong" }));
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    // SAFETY: mutazione di variabili d'ambiente di processo — sound solo se
    // nessun altro thread le legge/scrive concorrentemente. Questo file va
    // eseguito con `--test-threads=1` (vedi nota in cima al file).
    unsafe {
        std::env::set_var("FAKE_ASTERISK_PORT", asterisk_config.ari_port.to_string());
        std::env::set_var("FAKE_ASTERISK_ARI_USER", &asterisk_config.ari_username);
        std::env::set_var("FAKE_ASTERISK_ARI_PASS", &asterisk_config.ari_password);
        std::env::remove_var("FAKE_ASTERISK_EXIT_AFTER_MS");
    }

    yggdrasil_asterisk_supervisor::generate_minimal_config(&asterisk_config).unwrap();

    // Valori ARI copiati prima dello spawn, perché `asterisk_config` viene mosso.
    let ari_port = asterisk_config.ari_port;
    let ari_username = asterisk_config.ari_username.clone();
    let ari_password = asterisk_config.ari_password.clone();

    let handle = tokio::spawn(run_with_asterisk(
        test_http_config(http_port),
        app,
        asterisk_config,
        Some(fake_asterisk),
        async move {
            let _ = shutdown_rx.await;
        },
        std::sync::Arc::new(tokio::sync::Notify::new()),
    ));

    tokio::time::sleep(Duration::from_millis(300)).await;

    // Prima dello shutdown, entrambi i sottosistemi devono essere operativi.
    let http_response = reqwest::get(format!("http://127.0.0.1:{http_port}/ping"))
        .await
        .expect("HTTP /ping non raggiungibile prima dello shutdown");
    assert_eq!(
        http_response.status(),
        reqwest::StatusCode::OK,
        "HTTP /ping non risponde 200 prima dello shutdown"
    );
    assert_eq!(
        http_response.text().await.unwrap(),
        "pong",
        "body di HTTP /ping inatteso prima dello shutdown"
    );

    // Il probe ARI usa `/ari/asterisk/info`, lo stesso endpoint del supervisor
    // e l'unico servito dal fake asterisk. Il fake impiega un po' ad avviarsi:
    // riproviamo per al massimo 5 s.
    let ari_client = reqwest::Client::new();
    let ari_url = format!("http://127.0.0.1:{ari_port}/ari/asterisk/info");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut last_ari_status = None;
    while tokio::time::Instant::now() < deadline {
        if let Ok(resp) = ari_client
            .get(&ari_url)
            .basic_auth(&ari_username, Some(&ari_password))
            .send()
            .await
        {
            last_ari_status = Some(resp.status());
            if resp.status() == reqwest::StatusCode::OK {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        last_ari_status,
        Some(reqwest::StatusCode::OK),
        "ARI non risponde prima dello shutdown"
    );

    let _ = shutdown_tx.send(());

    let result = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run_with_asterisk non è tornato entro il timeout")
        .unwrap();

    assert!(result.is_ok());
}
