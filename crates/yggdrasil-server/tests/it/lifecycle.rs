use axum::{Router, routing::get};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use tracing::level_filters::LevelFilter;
use yggdrasil_asterisk_supervisor::{BackoffConfig, SupervisorConfig};
use yggdrasil_server::{Config, LoggingConfig, Mode, run_with_asterisk};

/// Porta libera mai consegnata prima in questo processo di test. Il kernel
/// può riassegnare una porta appena rilasciata: senza il registro due test
/// in parallelo possono ricevere la stessa porta. `BTreeSet` perché
/// `HashSet::new` non è `const`.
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
        asterisk_release: None,
        tui_socket: PathBuf::from("/nonexistent/tui.sock"),
        sip_tls: None,
        trusted_proxies: Vec::new(),
    }
}

/// MongoDB non raggiungibile: il driver si collega alla prima operazione e
/// questi test non ne fanno (nessun evento di chiamata).
async fn lazy_mongo() -> std::sync::Arc<yggdrasil_db::MongoContext> {
    std::sync::Arc::new(
        yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/")
            .await
            .unwrap(),
    )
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
        log_file: None,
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
            Router::new(),
            asterisk_config,
            Some(nonexistent_binary),
            async move {
                let _ = shutdown_rx.await;
            },
            std::sync::Arc::new(tokio::sync::Notify::new()),
            yggdrasil_asterisk_supervisor::status_channel().0,
            tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).0,
            yggdrasil_asterisk_supervisor::control_channel().1,
            lazy_mongo().await,
            None,
            Default::default(),
            Default::default(),
            None,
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
    // Un binario che esiste sempre e resta vivo indefinitamente: il fake legge
    // porta e credenziali dai file scritti qui sotto da `generate_minimal_config`.
    let fake_asterisk = PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk_lifecycle_test"));
    let app = Router::new().route("/ping", get(|| async { "pong" }));
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    yggdrasil_asterisk_supervisor::generate_minimal_config(&asterisk_config).unwrap();

    // Valori ARI copiati prima dello spawn, perché `asterisk_config` viene mosso.
    let ari_port = asterisk_config.ari_port;
    let ari_username = asterisk_config.ari_username.clone();
    let ari_password = asterisk_config.ari_password.clone();

    let (status_tx, mut status_rx) = yggdrasil_asterisk_supervisor::status_channel();

    let handle = tokio::spawn(run_with_asterisk(
        test_http_config(http_port),
        app,
        Router::new(),
        asterisk_config,
        Some(fake_asterisk),
        async move {
            let _ = shutdown_rx.await;
        },
        std::sync::Arc::new(tokio::sync::Notify::new()),
        status_tx,
        tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).0,
        yggdrasil_asterisk_supervisor::control_channel().1,
        lazy_mongo().await,
        None,
        Default::default(),
        Default::default(),
        None,
    ));

    // Prima dello shutdown, entrambi i sottosistemi devono essere operativi.
    // I tempi di avvio non sono prevedibili con test in parallelo: ogni probe
    // riprova per al massimo 5 s, con timeout di 1 s per richiesta.
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(1))
        .build()
        .unwrap();

    let ping_url = format!("http://127.0.0.1:{http_port}/ping");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let http_response = loop {
        let outcome = match client.get(&ping_url).send().await {
            Ok(response) if response.status() == reqwest::StatusCode::OK => break response,
            Ok(response) => format!("status {}", response.status()),
            Err(error) => format!("errore di connessione: {error}"),
        };
        assert!(
            tokio::time::Instant::now() < deadline,
            "HTTP /ping non risponde 200 prima dello shutdown (ultimo esito: {outcome})"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(
        http_response.text().await.unwrap(),
        "pong",
        "body di HTTP /ping inatteso prima dello shutdown"
    );

    // Il probe ARI usa `/ari/asterisk/info`, lo stesso endpoint del supervisor
    // e l'unico servito dal fake asterisk.
    let ari_url = format!("http://127.0.0.1:{ari_port}/ari/asterisk/info");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut ari_ok = false;
    let mut last_ari_outcome = String::from("nessun tentativo");
    while tokio::time::Instant::now() < deadline {
        match client
            .get(&ari_url)
            .basic_auth(&ari_username, Some(&ari_password))
            .send()
            .await
        {
            Ok(response) if response.status() == reqwest::StatusCode::OK => {
                ari_ok = true;
                break;
            }
            Ok(response) => last_ari_outcome = format!("status {}", response.status()),
            Err(error) => last_ari_outcome = format!("errore di connessione: {error}"),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        ari_ok,
        "ARI non risponde 200 prima dello shutdown (ultimo esito: {last_ari_outcome})"
    );

    // Il supervisore pubblica lo stato sul canale ricevuto da `run_with_asterisk`.
    let running = tokio::time::timeout(
        Duration::from_secs(5),
        status_rx.wait_for(|status| {
            status.state == yggdrasil_asterisk_supervisor::AsteriskState::Running
        }),
    )
    .await
    .expect("lo stato Running non è stato pubblicato entro il timeout")
    .expect("canale di stato chiuso")
    .clone();
    assert_eq!(running.last_health_ok, Some(true));

    let _ = shutdown_tx.send(());

    let result = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("run_with_asterisk non è tornato entro il timeout")
        .unwrap();

    assert!(result.is_ok());
    assert_eq!(
        status_rx.borrow().state,
        yggdrasil_asterisk_supervisor::AsteriskState::Stopped
    );
}
