use crate::common;

use base64::Engine;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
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

#[tokio::test]
async fn real_process_reopens_log_file_on_sighup() {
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
    let session_key = random_base64_session_key();

    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_yggdrasil"))
        .arg("--config")
        .arg(&config_path)
        .env("MONGODB_URI", &mongo.uri)
        .env("YGGDRASIL_SESSION_KEY", &session_key)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("avvio del processo figlio yggdrasil");

    let client = reqwest::Client::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut setup_status = None;
    while tokio::time::Instant::now() < deadline {
        match client
            .get(format!("http://127.0.0.1:{http_port}/setup"))
            .send()
            .await
        {
            Ok(response) => {
                setup_status = Some(response.status());
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    assert_eq!(
        setup_status,
        Some(reqwest::StatusCode::OK),
        "il processo deve essere avviato e rispondere prima di procedere col test"
    );

    // A questo punto il file di log esiste già: `ReopenableFileWriter::open`
    // lo crea immediatamente in fase di avvio (`OpenOptions::create(true)`),
    // prima ancora che venga scritta la prima riga — non c'è bisogno di
    // attendere un evento tracing specifico per questa asserzione.
    assert!(
        log_path.exists(),
        "il file di log deve esistere dopo l'avvio del servizio"
    );

    let rotated_path = log_dir.path().join("yggdrasil.log.1");
    std::fs::rename(&log_path, &rotated_path).unwrap();

    // SAFETY: invia SIGHUP a un processo figlio che possediamo (il suo pid
    // è quello appena restituito da spawn) — nessuna precondizione di libc
    // violata.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGHUP);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Prova che il servizio è ancora vivo e funzionante subito dopo il
    // reopen (il SIGHUP non deve disturbare le richieste in corso o
    // successive): una GET su /setup deve continuare a rispondere 200.
    let post_reopen_status = client
        .get(format!("http://127.0.0.1:{http_port}/setup"))
        .send()
        .await
        .ok()
        .map(|response| response.status());
    assert_eq!(
        post_reopen_status,
        Some(reqwest::StatusCode::OK),
        "il servizio deve continuare a rispondere dopo il reopen del file di log"
    );

    let rotated_size_after_reopen = std::fs::metadata(&rotated_path).unwrap().len();

    // A differenza del brief originale del piano, questo codebase non ha
    // (ancora) un middleware che logga ogni richiesta HTTP: una GET su un
    // path qualunque quindi non produce alcuna riga nel file di log, e
    // `new_file_size > 0` non sarebbe mai dimostrabile in quel modo. Per
    // generare una scrittura reale e deterministica nel NUOVO file dopo il
    // reopen, sfruttiamo invece lo shutdown graceful: `main.rs`, quando
    // `run()` ritorna con successo in setup mode, emette un
    // `tracing::info!("Setup completato. ...")` prima di terminare (vedi
    // `crates/yggdrasil-server/src/main.rs`). Inviare SIGINT (equivalente a
    // `tokio::signal::ctrl_c()`, già installato da `main.rs`) innesca
    // esattamente questo percorso.
    // SAFETY: invia SIGINT a un processo figlio che possediamo (il suo pid
    // è quello appena restituito da spawn) — nessuna precondizione di libc
    // violata.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGINT);
    }

    let wait_result = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::task::spawn_blocking(move || child.wait()),
    )
    .await;
    let status = wait_result
        .expect("il processo deve terminare entro il timeout dopo SIGINT (shutdown graceful)")
        .expect("join del task bloccante di wait()")
        .expect("wait() sul processo figlio");
    assert!(
        status.success(),
        "il servizio deve terminare con successo dopo lo shutdown graceful"
    );

    assert!(
        log_path.exists(),
        "dopo il SIGHUP deve esistere un nuovo file allo stesso path"
    );
    let new_file_content = std::fs::read_to_string(&log_path).unwrap();
    assert!(
        !new_file_content.is_empty(),
        "il nuovo file deve contenere almeno la riga di log dello shutdown graceful"
    );
    assert!(
        new_file_content.contains("Setup completato"),
        "il nuovo file deve contenere la riga di log emessa dopo il reopen: {new_file_content:?}"
    );

    assert_eq!(
        std::fs::metadata(&rotated_path).unwrap().len(),
        rotated_size_after_reopen,
        "il file rinominato non deve ricevere altre scritture dopo il reopen"
    );
}

#[tokio::test]
async fn service_refuses_to_start_when_log_directory_is_not_writable() {
    // SAFETY: geteuid() non ha precondizioni, legge solo lo stato del
    // processo corrente.
    if unsafe { libc::geteuid() } == 0 {
        // root ignora i permessi del filesystem — chmod 0o500 non negherebbe
        // comunque la scrittura, il test non potrebbe verificare nulla.
        // Ambiente di CI/dev containerizzato che gira come root: skip
        // esplicito invece di un falso positivo silenzioso.
        eprintln!("skip: test non significativo se eseguito come root");
        return;
    }

    let mongo = common::start().await;
    let http_port = free_port();
    let log_dir = tempfile::TempDir::new().unwrap();
    // Rende la directory non scrivibile (sola lettura+esecuzione): l'apertura
    // del file di log dentro di essa deve fallire, non la sua creazione
    // (la directory esiste già), verificando il percorso fail-closed.
    std::fs::set_permissions(log_dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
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
"#,
        log_path = log_path.display()
    )
    .unwrap();
    let config_path = config_file.into_temp_path();
    let session_key = random_base64_session_key();

    let status = std::process::Command::new(env!("CARGO_BIN_EXE_yggdrasil"))
        .arg("--config")
        .arg(&config_path)
        .env("MONGODB_URI", &mongo.uri)
        .env("YGGDRASIL_SESSION_KEY", &session_key)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("avvio del processo figlio yggdrasil");

    // Ripristina permessi scrivibili prima che `log_dir` venga droppato:
    // altrimenti la pulizia della tempdir fallirebbe silenziosamente.
    std::fs::set_permissions(log_dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();

    assert!(
        !status.success(),
        "il servizio deve rifiutarsi di avviarsi se il file di log non è apribile"
    );
}
