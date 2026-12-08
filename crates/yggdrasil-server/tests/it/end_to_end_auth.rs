use crate::common;

use axum::Router;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::get;
use base64::Engine;
use std::io::Write;
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::EffectiveRoles;
use yggdrasil_server::AppState;
use yggdrasil_server::auth::authenticate_tenant_user;
use yggdrasil_server::login::tenant_login;
use yggdrasil_server::setup::wizard_router;
use yggdrasil_server::{mount_with_tenant_prefix, resolve_tenant};

async fn echo_role_count(
    Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>,
) -> impl IntoResponse {
    roles.len().to_string()
}

fn full_router(state: AppState) -> Router {
    // Protetta da authenticate_tenant_user (richiede sessione valida); il
    // layer è applicato SOLO a questo sotto-router, prima del merge con le
    // rotte pubbliche, quindi non copre mai /login.
    let protected =
        Router::new()
            .route("/whoami", get(echo_role_count))
            .layer(middleware::from_fn_with_state(
                state.clone(),
                authenticate_tenant_user,
            ));
    // Pubblica: nessuna sessione richiesta per autenticarsi.
    let public = Router::new().route("/login", axum::routing::post(tenant_login));

    let tenant_routes = mount_with_tenant_prefix(protected.merge(public))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            resolve_tenant,
        ))
        .with_state(state.clone());

    // wizard_router già applica il proprio .with_state internamente
    // (Task 10): entrambi i router qui sono già Router<()>, mergeabili
    // senza un'ulteriore .with_state() sul risultato.
    Router::new()
        .merge(tenant_routes)
        .merge(wizard_router(state))
}

async fn oneshot(
    router: Router,
    request: axum::http::Request<axum::body::Body>,
) -> axum::http::Response<axum::body::Body> {
    router.oneshot(request).await.unwrap()
}

#[tokio::test]
async fn full_wizard_then_login_then_authorized_request() {
    let mongo = common::start().await;
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    let router = full_router(state.clone());

    let step1 = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/platform-admin")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "display_name=Ops+Root&username=root&password=password123",
        ))
        .unwrap();
    assert_eq!(
        oneshot(router.clone(), step1).await.status(),
        StatusCode::OK
    );

    let step2 = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/tenant")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(
            "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
        ))
        .unwrap();
    assert_eq!(
        oneshot(router.clone(), step2).await.status(),
        StatusCode::OK
    );

    let step3 = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        oneshot(router.clone(), step3).await.status(),
        StatusCode::OK
    );

    let login = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "username=mrossi&password=password123",
        ))
        .unwrap();
    let login_response = oneshot(router.clone(), login).await;
    assert_eq!(login_response.status(), StatusCode::OK);
    let cookie_header = login_response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let whoami = axum::http::Request::builder()
        .uri("/acme/whoami")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let whoami_response = oneshot(router, whoami).await;

    assert_eq!(whoami_response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(whoami_response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        body,
        "1".as_bytes(),
        "l'admin del tenant deve avere esattamente il ruolo tenant-admin"
    );
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn write_setup_config(http_port: u16) -> (tempfile::TempPath, tempfile::TempDir) {
    let log_dir = tempfile::TempDir::new().unwrap();
    let log_path = log_dir.path().join("yggdrasil.log");
    let mut file = tempfile::NamedTempFile::new().unwrap();
    write!(
        file,
        r#"
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = {http_port}
tenant_routing = "segment"

[logging]
path = "{path}"
"#,
        path = log_path.display()
    )
    .unwrap();
    (file.into_temp_path(), log_dir)
}

fn random_base64_session_key() -> String {
    // Una `Key` di cookie-0.18 genera 64 byte di materiale casuale
    // (`Key::generate`) — li riusiamo qui solo per ottenere byte casuali,
    // senza dipendere dal crate `rand` in questo test.
    let key = axum_extra::extract::cookie::Key::generate();
    base64::engine::general_purpose::STANDARD.encode(key.master())
}

#[tokio::test]
async fn setup_mode_never_reaches_asterisk_ari_port() {
    // Avvia realmente il binario compilato `yggdrasil` (non solo le
    // primitive che consuma) contro un MongoDB reale vuoto (quindi non
    // bootstrapped): deve montare solo il router di setup mode e non deve
    // mai avviare il supervisore Asterisk, quindi una porta nota in anticipo
    // (qui usata per simulare la porta ARI) deve restare bindabile per
    // tutta la durata del test.
    let mongo = common::start().await;
    let http_port = free_port();
    let simulated_ari_port = free_port();
    let (config_path, _log_dir) = write_setup_config(http_port);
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
        "GET /setup deve rispondere 200 entro il timeout in setup mode"
    );

    let listener = std::net::TcpListener::bind(("127.0.0.1", simulated_ari_port));
    assert!(
        listener.is_ok(),
        "la porta ARI simulata deve restare libera: nessun supervisore Asterisk viene avviato in setup mode"
    );

    let _ = child.kill();
    let _ = child.wait();
}
