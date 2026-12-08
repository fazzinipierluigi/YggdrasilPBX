//! Shutdown ordinato del binario reale su SIGTERM (`systemctl stop`) e
//! SIGINT. Il processo gira in setup mode, l'unica modalità avviabile senza
//! un Asterisk installato: il percorso dei segnali è lo stesso della
//! modalità normale (`yggdrasil_server::shutdown_signal`).

use crate::common;

use base64::Engine;
use std::io::Write;
use std::time::Duration;

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn random_base64_session_key() -> String {
    let key = axum_extra::extract::cookie::Key::generate();
    base64::engine::general_purpose::STANDARD.encode(key.master())
}

async fn assert_exits_cleanly_on(signal: libc::c_int, signal_name: &str) {
    let mongo = common::start().await;
    let http_port = free_port();
    let log_dir = tempfile::TempDir::new().unwrap();
    let log_path = log_dir.path().join("yggdrasil.log");

    let mut config_file = tempfile::NamedTempFile::new().unwrap();
    write!(
        config_file,
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = {http_port}
tenant_routing = "segment"

[logging]
path = "{log_path}"
level = "info"
"#,
        log_path = log_path.display()
    )
    .unwrap();
    let config_path = config_file.into_temp_path();

    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_yggdrasil"))
        .arg("--config")
        .arg(&config_path)
        .env("MONGODB_URI", &mongo.uri)
        .env("YGGDRASIL_SESSION_KEY", random_base64_session_key())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("avvio del processo figlio yggdrasil");
    let pid = child.id() as libc::pid_t;

    // Il processo è pronto quando la liveness risponde.
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(1))
        .build()
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut health = None;
    while tokio::time::Instant::now() < deadline {
        if let Ok(response) = client
            .get(format!("http://127.0.0.1:{http_port}/healthz"))
            .send()
            .await
        {
            health = Some((response.status(), response.text().await.unwrap_or_default()));
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if health != Some((reqwest::StatusCode::OK, "ok".to_string())) {
        let _ = child.kill();
        let _ = child.wait();
        panic!(
            "/healthz deve rispondere 200 `ok` in setup mode prima del test (osservato: {health:?})"
        );
    }

    // SAFETY: invia un segnale a un processo figlio che possediamo (il pid è
    // quello appena restituito da spawn) — nessuna precondizione di libc violata.
    unsafe {
        libc::kill(pid, signal);
    }

    let wait_result = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || child.wait()),
    )
    .await;
    let status = match wait_result {
        Ok(joined) => joined.unwrap().unwrap(),
        Err(_) => {
            // SAFETY: stesso pid del figlio; evita di lasciare un processo orfano.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
            panic!("il processo non è terminato entro 5 s da {signal_name}");
        }
    };

    assert!(
        status.success(),
        "{signal_name} deve produrre uno shutdown ordinato con codice 0 (osservato: {status:?})"
    );
}

#[tokio::test]
async fn real_process_shuts_down_cleanly_on_sigterm() {
    assert_exits_cleanly_on(libc::SIGTERM, "SIGTERM").await;
}

#[tokio::test]
async fn real_process_shuts_down_cleanly_on_sigint() {
    assert_exits_cleanly_on(libc::SIGINT, "SIGINT").await;
}
