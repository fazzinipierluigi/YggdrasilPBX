use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
};
use std::sync::Arc;
use tokio::net::TcpListener;
use yggdrasil_ari::{AriClient, AriError};

struct Expected {
    auth_header: String,
    mode: Mode,
}

#[derive(Clone, Copy)]
enum Mode {
    Ok,
    MalformedBody,
}

async fn info_handler(
    headers: HeaderMap,
    State(expected): State<Arc<Expected>>,
) -> impl IntoResponse {
    let provided = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();

    if provided != expected.auth_header {
        return (StatusCode::UNAUTHORIZED, "").into_response();
    }

    match expected.mode {
        Mode::Ok => (StatusCode::OK, axum::Json(real_asterisk_info_body())).into_response(),
        Mode::MalformedBody => (StatusCode::OK, "non è json valido").into_response(),
    }
}

/// Corpo di `GET /ari/asterisk/info` nella forma di un Asterisk 22 reale
/// (modelli `AsteriskInfo`, `BuildInfo`, `SystemInfo`, `ConfigInfo`,
/// `StatusInfo` di `rest-api/asterisk.json`): `build` non ha `version`, la
/// versione è in `system`.
fn real_asterisk_info_body() -> serde_json::Value {
    serde_json::json!({
        "build": {
            "os": "Linux",
            "kernel": "6.1.0-28-amd64",
            "machine": "x86_64",
            "options": "OPTIONAL_API",
            "date": "2026-10-04 18:00:00 UTC",
            "user": "root"
        },
        "system": {
            "version": "22.11.0",
            "entity_id": "02:42:ac:11:00:02"
        },
        "config": {
            "name": "",
            "default_language": "en",
            "max_channels": 0,
            "setid": { "user": "", "group": "" }
        },
        "status": {
            "startup_time": "2026-10-04T18:00:01.000+0000",
            "last_reload_time": "2026-10-04T18:00:01.000+0000"
        }
    })
}

async fn start_server(expected: Expected) -> String {
    let state = Arc::new(expected);
    let app = Router::new()
        .route("/ari/asterisk/info", get(info_handler))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/ari")
}

fn basic_auth_header(user: &str, pass: &str) -> String {
    use base64::Engine;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"))
    )
}

#[tokio::test]
async fn ping_reads_version_from_system_in_real_asterisk_body() {
    let base_url = start_server(Expected {
        auth_header: basic_auth_header("ari-user", "ari-pass"),
        mode: Mode::Ok,
    })
    .await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");

    let info = client
        .ping()
        .await
        .expect("ping deve riuscire con il body di un Asterisk reale");

    assert_eq!(info.system.version, "22.11.0");
    assert_eq!(info.system.entity_id, "02:42:ac:11:00:02");
    let build = info.build.expect("il body reale contiene `build`");
    assert_eq!(build.machine, "x86_64");
}

#[tokio::test]
async fn ping_fails_with_wrong_credentials() {
    let base_url = start_server(Expected {
        auth_header: basic_auth_header("ari-user", "ari-pass"),
        mode: Mode::Ok,
    })
    .await;
    let client = AriClient::new(base_url, "ari-user", "wrong-pass");

    let result = client.ping().await;

    assert!(matches!(result, Err(AriError::Unauthorized)));
}

#[tokio::test]
async fn ping_fails_on_malformed_body() {
    let base_url = start_server(Expected {
        auth_header: basic_auth_header("ari-user", "ari-pass"),
        mode: Mode::MalformedBody,
    })
    .await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");

    let result = client.ping().await;

    assert!(matches!(result, Err(AriError::Http(_))));
}

/// Un Asterisk che accetta la connessione TCP ma non risponde mai non deve
/// bloccare `ping` a tempo indeterminato: l'health check del supervisor lo
/// attende dentro un ramo del proprio `select!`.
#[tokio::test]
async fn ping_times_out_when_server_accepts_but_never_responds() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        // Tiene aperte le connessioni accettate senza mai scrivere nulla.
        let mut held = Vec::new();
        loop {
            if let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        }
    });
    let client = AriClient::new(format!("http://{addr}/ari"), "ari-user", "ari-pass");

    let result = tokio::time::timeout(std::time::Duration::from_secs(4), client.ping())
        .await
        .expect("ping deve terminare da solo entro 4 s, senza il timeout esterno del test");

    assert!(matches!(result, Err(AriError::Http(ref e)) if e.is_timeout()));
}

/// Server di prova per `PUT /ari/asterisk/modules/{module}`: risponde sempre
/// con `status` e registra metodo e percorso di ogni richiesta ricevuta.
async fn start_modules_server(status: StatusCode) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let seen: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let seen_by_handler = seen.clone();
    let app = Router::new().route(
        "/ari/asterisk/modules/{module}",
        axum::routing::any(
            move |method: axum::http::Method,
                  axum::extract::Path(module): axum::extract::Path<String>| {
                let seen = seen_by_handler.clone();
                async move {
                    seen.lock().unwrap().push(format!("{method} {module}"));
                    status
                }
            },
        ),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}/ari"), seen)
}

#[tokio::test]
async fn reload_module_sends_put_and_succeeds_on_204() {
    let (base_url, seen) = start_modules_server(StatusCode::NO_CONTENT).await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");

    let result = client.reload_module("res_pjsip.so").await;

    assert!(result.is_ok(), "{result:?}");
    assert_eq!(*seen.lock().unwrap(), vec!["PUT res_pjsip.so".to_string()]);
}

#[tokio::test]
async fn reload_module_fails_with_unauthorized_on_401() {
    let (base_url, _seen) = start_modules_server(StatusCode::UNAUTHORIZED).await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");

    let result = client.reload_module("pbx_config.so").await;

    assert!(matches!(result, Err(AriError::Unauthorized)), "{result:?}");
}

#[tokio::test]
async fn reload_module_fails_with_unexpected_status_on_404() {
    let (base_url, _seen) = start_modules_server(StatusCode::NOT_FOUND).await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");

    let result = client.reload_module("app_queue.so").await;

    assert!(
        matches!(result, Err(AriError::UnexpectedStatus(404))),
        "{result:?}"
    );
}

#[tokio::test]
async fn reload_module_fails_with_unexpected_status_on_500() {
    let (base_url, _seen) = start_modules_server(StatusCode::INTERNAL_SERVER_ERROR).await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");

    let result = client.reload_module("app_queue.so").await;

    assert!(
        matches!(result, Err(AriError::UnexpectedStatus(500))),
        "{result:?}"
    );
}

/// `GET /ari/asterisk/modules/{module}`: 200 modulo caricato, 404 no, altri
/// esiti errore.
#[tokio::test]
async fn module_loaded_maps_404_to_false() {
    let (base_url, seen) = start_modules_server(StatusCode::OK).await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");
    assert!(client.module_loaded("res_security_log.so").await.unwrap());
    assert_eq!(
        *seen.lock().unwrap(),
        vec!["GET res_security_log.so".to_string()]
    );

    let (base_url, _seen) = start_modules_server(StatusCode::NOT_FOUND).await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");
    assert!(!client.module_loaded("res_security_log.so").await.unwrap());

    let (base_url, _seen) = start_modules_server(StatusCode::UNAUTHORIZED).await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");
    let result = client.module_loaded("res_security_log.so").await;
    assert!(matches!(result, Err(AriError::Unauthorized)), "{result:?}");

    let (base_url, _seen) = start_modules_server(StatusCode::INTERNAL_SERVER_ERROR).await;
    let client = AriClient::new(base_url, "ari-user", "ari-pass");
    let result = client.module_loaded("res_security_log.so").await;
    assert!(
        matches!(result, Err(AriError::UnexpectedStatus(500))),
        "{result:?}"
    );
}

/// Il reload di `res_pjsip.so` è sincrono e può durare più dei 2 s di
/// `ping` (molti endpoint, identify su hostname da risolvere): un reload
/// che risponde dopo 3 s deve riuscire, non scadere.
#[tokio::test]
async fn reload_module_waits_longer_than_the_ping_timeout() {
    let app = Router::new().route(
        "/ari/asterisk/modules/{module}",
        axum::routing::put(|| async {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            StatusCode::NO_CONTENT
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let client = AriClient::new(format!("http://{addr}/ari"), "ari-user", "ari-pass");

    let result = client.reload_module("res_pjsip.so").await;

    assert!(result.is_ok(), "{result:?}");
}

/// `GET /ari/endpoints/PJSIP` nella forma di un Asterisk reale (modello
/// `Endpoint` di `rest-api/endpoints.json`): i campi non letti si ignorano.
#[tokio::test]
async fn endpoints_reads_technology_resource_and_state() {
    let app = Router::new().route(
        "/ari/endpoints/PJSIP",
        axum::routing::get(|headers: HeaderMap| async move {
            let provided = headers
                .get(axum::http::header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string();
            if provided != basic_auth_header("ari-user", "ari-pass") {
                return StatusCode::UNAUTHORIZED.into_response();
            }
            axum::Json(serde_json::json!([
                {"technology": "PJSIP", "resource": "acme-100", "state": "online",
                 "channel_ids": ["1700000000.1"]},
                {"technology": "PJSIP", "resource": "acme-101", "state": "offline",
                 "channel_ids": []},
                {"technology": "PJSIP", "resource": "acme-trunk1", "state": "unknown",
                 "channel_ids": []}
            ]))
            .into_response()
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let client = AriClient::new(format!("http://{addr}/ari"), "ari-user", "ari-pass");
    let endpoints = client.endpoints().await.unwrap();
    assert_eq!(endpoints.len(), 3);
    assert_eq!(endpoints[0].technology, "PJSIP");
    assert_eq!(endpoints[0].resource, "acme-100");
    assert_eq!(endpoints[0].state.as_deref(), Some("online"));
    assert_eq!(endpoints[2].state.as_deref(), Some("unknown"));

    let wrong = AriClient::new(format!("http://{addr}/ari"), "ari-user", "sbagliata");
    assert!(matches!(
        wrong.endpoints().await,
        Err(AriError::Unauthorized)
    ));
}

/// Un endpoint senza `state` (null) non rompe la lettura dell'elenco.
#[tokio::test]
async fn endpoints_accepts_a_missing_state() {
    let app = Router::new().route(
        "/ari/endpoints/PJSIP",
        axum::routing::get(|| async {
            axum::Json(serde_json::json!([
                {"technology": "PJSIP", "resource": "acme-100", "state": null,
                 "channel_ids": []}
            ]))
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let client = AriClient::new(format!("http://{addr}/ari"), "u", "p");
    let endpoints = client.endpoints().await.unwrap();
    assert_eq!(endpoints[0].state, None);
}

/// Una risposta che supera i 2 s di timeout è un errore, non un'attesa.
#[tokio::test]
async fn endpoints_times_out_after_two_seconds() {
    let app = Router::new().route(
        "/ari/endpoints/PJSIP",
        axum::routing::get(|| async {
            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            axum::Json(serde_json::json!([]))
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let client = AriClient::new(format!("http://{addr}/ari"), "u", "p");
    let started = std::time::Instant::now();
    assert!(client.endpoints().await.is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
}
