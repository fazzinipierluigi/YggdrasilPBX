use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use yggdrasil_asterisk_supervisor::{BackoffConfig, SupervisorConfig, run};

/// Scadenza e intervallo dei polling: i test girano in parallelo, quindi i
/// tempi di avvio del processo fake non sono prevedibili.
const POLL_DEADLINE: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

fn fake_asterisk_path() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_fake_asterisk"))
}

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
        ami_port: 5038,
        ami_username: "svc-ami".to_string(),
        ami_password: "changeme-ami".to_string(),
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

/// Numero di avvii del processo fake registrati nella directory di
/// configurazione (una riga per avvio).
fn start_count(config_dir: &Path) -> usize {
    std::fs::read_to_string(config_dir.join(".fake_asterisk_starts"))
        .unwrap_or_default()
        .lines()
        .count()
}

/// Attende che gli avvii registrati siano almeno `at_least`. Ritorna
/// l'ultimo conteggio osservato, anche se la scadenza è passata.
async fn wait_for_starts(config_dir: &Path, at_least: usize) -> usize {
    let deadline = tokio::time::Instant::now() + POLL_DEADLINE;
    loop {
        let count = start_count(config_dir);
        if count >= at_least || tokio::time::Instant::now() >= deadline {
            return count;
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// Attende che la porta accetti connessioni. `false` se la scadenza passa.
async fn wait_for_listening(port: u16) -> bool {
    let deadline = tokio::time::Instant::now() + POLL_DEADLINE;
    loop {
        let connect = tokio::time::timeout(
            Duration::from_millis(500),
            tokio::net::TcpStream::connect(("127.0.0.1", port)),
        )
        .await;
        if matches!(connect, Ok(Ok(_))) {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

#[tokio::test]
async fn run_starts_the_process_and_stops_on_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = test_config(tmp.path().to_path_buf(), port);
    std::fs::create_dir_all(&config.config_dir).unwrap();
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let binary = fake_asterisk_path();

    let handle = tokio::spawn(async move {
        run(
            config,
            Some(binary),
            async move {
                let _ = shutdown_rx.await;
            },
            std::sync::Arc::new(tokio::sync::Notify::new()),
            yggdrasil_asterisk_supervisor::status_channel().0,
            yggdrasil_asterisk_supervisor::control_channel().1,
        )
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
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
    let config_dir = config.config_dir.clone();

    // Il processo va in crash dopo 300 ms dal primo avvio. Il fake attiva il
    // crash una sola volta per directory, quindi dopo il riavvio resta vivo.
    std::fs::write(config_dir.join(".fake_asterisk_exit_after_ms"), "300").unwrap();

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
    let binary = fake_asterisk_path();

    let handle = tokio::spawn(async move {
        run(
            config,
            Some(binary),
            async move {
                let _ = shutdown_rx.await;
            },
            std::sync::Arc::new(tokio::sync::Notify::new()),
            yggdrasil_asterisk_supervisor::status_channel().0,
            yggdrasil_asterisk_supervisor::control_channel().1,
        )
        .await
    });

    // Due avvii registrati: il supervisor ha rilevato il crash e ha
    // rilanciato il processo.
    let starts = wait_for_starts(&config_dir, 2).await;

    let ari = yggdrasil_ari::AriClient::new(
        format!("http://127.0.0.1:{port}/ari"),
        "yggdrasil",
        "changeme",
    );
    let deadline = tokio::time::Instant::now() + POLL_DEADLINE;
    let mut post_restart_ping = ari.ping().await;
    while post_restart_ping.is_err() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(POLL_INTERVAL).await;
        post_restart_ping = ari.ping().await;
    }

    let _ = shutdown_tx.send(());
    let _ = tokio::time::timeout(Duration::from_secs(5), handle).await;

    assert!(
        starts >= 2,
        "il processo deve essere stato riavviato dopo il crash (avvii: {starts})"
    );
    assert!(
        post_restart_ping.is_ok(),
        "il processo dovrebbe essere stato riavviato ed essere di nuovo raggiungibile"
    );
}

/// Un reload via ARI fallito ripiega sul riavvio, immediato e senza backoff.
#[tokio::test]
async fn failed_reload_restarts_immediately_without_backoff() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let mut config = test_config(tmp.path().to_path_buf(), port);
    config.restart_backoff.initial_delay = Duration::from_secs(30); // deliberatamente alto:
    // se il reload rispettasse (per errore) il backoff, il test fallirebbe per timeout
    // L'health check non è l'oggetto di questo test: un intervallo lungo evita
    // che un avvio lento del fake sotto carico venga scambiato per un crash e
    // finisca nel backoff di 30 s. Il reload resta immediato: è un ramo
    // separato del `select!` del supervisor.
    config.health_check_interval = Duration::from_secs(10);
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
    let config_dir = config.config_dir.clone();
    // Il fake risponde 500 ai reload via ARI: il supervisor ripiega sul riavvio.
    std::fs::write(config_dir.join(".fake_asterisk_reload_fails"), "").unwrap();

    let (_shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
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
            yggdrasil_asterisk_supervisor::status_channel().0,
            yggdrasil_asterisk_supervisor::control_channel().1,
        )
        .await
    });

    let starts_before_reload = wait_for_starts(&config_dir, 1).await;
    assert_eq!(
        starts_before_reload, 1,
        "prima del reload il processo deve essere partito esattamente una volta"
    );

    reload.notify_one();

    // Dimostra un vero riavvio del processo (nuovo avvio), non solo la
    // sopravvivenza del vecchio processo. La scadenza del polling (5 s) è
    // molto sotto il backoff di 30 s configurato sopra: se il reload avesse
    // (erroneamente) applicato il backoff, il secondo avvio non arriverebbe
    // in tempo.
    let starts_after_reload = wait_for_starts(&config_dir, 2).await;
    assert!(
        starts_after_reload >= 2,
        "il processo deve essere stato riavviato entro 5 s dal reload, senza attendere il backoff di 30 s (avvii: {starts_after_reload})"
    );

    assert!(
        wait_for_listening(port).await,
        "il processo deve essere di nuovo in ascolto dopo il reload"
    );

    handle.abort();
}

#[tokio::test]
async fn shutdown_interrupts_restart_backoff() {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = test_config(tmp.path().to_path_buf(), free_port());
    config.health_check_interval = Duration::from_millis(10);
    config.restart_backoff = BackoffConfig {
        initial_delay: Duration::from_secs(60),
        max_delay: Duration::from_secs(60),
        multiplier: 2.0,
    };
    let reload = std::sync::Arc::new(tokio::sync::Notify::new());
    // /bin/false esce subito: il primo crash attiva il backoff da 60 s.
    let shutdown = async { tokio::time::sleep(Duration::from_millis(500)).await };

    let started = std::time::Instant::now();
    let result = run(
        config,
        Some(std::path::PathBuf::from("/bin/false")),
        shutdown,
        reload,
        yggdrasil_asterisk_supervisor::status_channel().0,
        yggdrasil_asterisk_supervisor::control_channel().1,
    )
    .await;

    assert!(result.is_ok());
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// Un reload notificato mentre il supervisor attende il backoff dopo un
/// crash deve interrompere il backoff e far ripartire il processo una sola
/// volta. Prima del fix il permesso del `Notify` restava in sospeso: il
/// processo ripartiva solo a backoff scaduto e veniva riavviato subito una
/// seconda volta.
#[tokio::test]
async fn reload_during_backoff_restarts_once_without_waiting() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let mut config = test_config(tmp.path().to_path_buf(), port);
    // Intervallo breve per rilevare presto il crash; soglia alta perché un
    // avvio lento del fake sotto carico non venga scambiato per un crash.
    config.health_check_interval = Duration::from_millis(250);
    config.max_consecutive_health_check_failures = 20;
    // Backoff deliberatamente lungo: se il reload non lo interrompesse, il
    // secondo avvio non arriverebbe entro la scadenza del polling (5 s).
    config.restart_backoff = BackoffConfig {
        initial_delay: Duration::from_secs(30),
        max_delay: Duration::from_secs(30),
        multiplier: 2.0,
    };
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
    let config_dir = config.config_dir.clone();
    std::fs::write(config_dir.join(".fake_asterisk_exit_after_ms"), "300").unwrap();

    let (_shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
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
            yggdrasil_asterisk_supervisor::status_channel().0,
            yggdrasil_asterisk_supervisor::control_channel().1,
        )
        .await
    });

    assert_eq!(
        wait_for_starts(&config_dir, 1).await,
        1,
        "il processo deve partire una volta prima del crash"
    );

    // Crash a 300 ms dall'avvio, rilevato entro un health check (250 ms):
    // dopo 1,5 s il supervisor è nel backoff di 30 s.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        start_count(&config_dir),
        1,
        "durante il backoff non deve esserci un secondo avvio"
    );

    reload.notify_one();

    let starts_after_reload = wait_for_starts(&config_dir, 2).await;
    assert_eq!(
        starts_after_reload, 2,
        "il reload deve interrompere il backoff di 30 s e far ripartire il processo entro 5 s"
    );
    assert!(
        wait_for_listening(port).await,
        "il processo deve essere di nuovo in ascolto dopo il reload"
    );

    // Assestamento: il permesso del reload è stato consumato dal backoff,
    // quindi non deve seguire un riavvio extra.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        start_count(&config_dir),
        2,
        "il reload notificato durante il backoff non deve causare un riavvio extra"
    );

    handle.abort();
}

/// Lo shutdown deve interrompere anche l'installazione iniziale di Asterisk
/// (`binary_override: None`): il download ha un timeout di 300 s e, senza
/// questa garanzia, uno stop del servizio durante il primo avvio resterebbe
/// bloccato fino alla fine del download.
#[tokio::test]
async fn shutdown_interrupts_asterisk_installation() {
    // Server che accetta la connessione e non risponde mai: il download
    // resta appeso fino al proprio timeout.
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
    let mut config = test_config(tmp.path().to_path_buf(), free_port());
    config.download_url = format!("http://{addr}/asterisk.tar.gz");
    let reload = std::sync::Arc::new(tokio::sync::Notify::new());
    let shutdown = async { tokio::time::sleep(Duration::from_millis(300)).await };

    let result = tokio::time::timeout(
        Duration::from_secs(5),
        run(
            config,
            None,
            shutdown,
            reload,
            yggdrasil_asterisk_supervisor::status_channel().0,
            yggdrasil_asterisk_supervisor::control_channel().1,
        ),
    )
    .await
    .expect("run() deve tornare entro 5 s dallo shutdown, senza attendere la fine del download");

    assert!(result.is_ok());
    assert!(
        !tmp.path()
            .join("etc")
            .join(".fake_asterisk_starts")
            .exists(),
        "nessun processo deve essere stato avviato"
    );
}
