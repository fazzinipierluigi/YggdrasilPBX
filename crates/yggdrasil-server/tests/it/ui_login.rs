//! Login e logout della UI tramite le server function (`/api/tenant_login`,
//! `/api/tenant_logout`, `/api/platform_login`, `/api/platform_logout`),
//! chiamate attraverso `ui::router` come farebbe il browser:
//!
//! - "senza JavaScript": POST del form HTML (`Accept: text/html`, `Referer`
//!   della pagina di login), la risposta è un redirect;
//! - "dal client": chiamata del client delle server function (senza
//!   `text/html`), la risposta porta l'header `serverfnredirect`.
//!
//! Il cookie impostato deve essere firmato con la stessa chiave di `AppState`:
//! la catena login → pagina protetta lo dimostra.

use crate::common;

use axum::http::{HeaderMap, StatusCode, header};
use std::time::{Duration, Instant};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{PLATFORM_SESSIONS_COLLECTION, Session, TENANT_SESSIONS_COLLECTION};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::ui;

const PASSWORD: &str = "password123";
const LOGIN_PAGE: &str = "https://pbx.example/acme/login";
const PLATFORM_LOGIN_PAGE: &str = "https://pbx.example/platform/login";

fn app_state(ctx: yggdrasil_db::MongoContext) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(ctx),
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
    }
}

/// Tenant `acme` attivo, con l'utente `mrossi` (ruolo con `Stato: Lettura`),
/// e l'amministratore della piattaforma `root`.
async fn fixture() -> (common::TestMongo, AppState) {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let state = app_state(ctx);
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "osservatore".to_string(),
            name: "Osservatore".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Stato,
                level: Level::Lettura,
            }],
        })
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, "Mario Rossi", "mrossi", None, PASSWORD)
        .await
        .unwrap();
    assign_roles(
        &state.mongo,
        &slug,
        &user.user_id,
        vec!["osservatore".into()],
    )
    .await
    .unwrap();
    yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        "Amministratore",
        "root",
        None,
        PASSWORD,
    )
    .await
    .unwrap();
    (mongo, state)
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Reply {
    fn location(&self) -> Option<&str> {
        self.headers
            .get(header::LOCATION)
            .map(|value| value.to_str().unwrap())
    }

    fn set_cookies(&self) -> Vec<String> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap().to_string())
            .collect()
    }

    /// `nome=valore` del cookie `name` impostato dalla risposta.
    fn cookie_pair(&self, name: &str) -> String {
        self.set_cookies()
            .iter()
            .find(|cookie| cookie.starts_with(&format!("{name}=")))
            .unwrap_or_else(|| panic!("nessun Set-Cookie {name}: {:?}", self.set_cookies()))
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }
}

async fn send(state: &AppState, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = ui::router(state.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        headers,
        body: String::from_utf8_lossy(&body).to_string(),
    }
}

/// POST di un form HTML senza JavaScript, dalla pagina `referer`.
async fn form_post(
    state: &AppState,
    path: &str,
    body: &str,
    referer: &str,
    cookie: Option<&str>,
) -> Reply {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(
            header::ACCEPT,
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .header(header::REFERER, referer);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    send(
        state,
        request
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

/// Chiamata del client delle server function (WASM): niente `text/html`.
async fn client_call(state: &AppState, path: &str, body: &str, cookie: Option<&str>) -> Reply {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ACCEPT, "application/json");
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    send(
        state,
        request
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn get(state: &AppState, path: &str, cookie: Option<&str>) -> Reply {
    let mut request = axum::http::Request::builder().uri(path);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    send(state, request.body(axum::body::Body::empty()).unwrap()).await
}

/// Nome mostrato nel menu utente della sidebar (`<span data-name="CurrentUser">`).
fn current_user(html: &str) -> Option<&str> {
    let rest = &html[html.find("data-name=\"CurrentUser\"")?..];
    let open = rest.find('>')?;
    let close = rest.find("</span>")?;
    rest.get(open + 1..close)
}

fn assert_session_cookie_attributes(set_cookie: &str) {
    let attributes: Vec<String> = set_cookie
        .split(';')
        .skip(1)
        .map(|attribute| attribute.trim().to_ascii_lowercase())
        .collect();
    for expected in ["httponly", "secure", "samesite=strict", "path=/"] {
        assert!(
            attributes.iter().any(|attribute| attribute == expected),
            "{expected} mancante: {set_cookie}"
        );
    }
}

async fn tenant_sessions(state: &AppState) -> u64 {
    let slug = TenantSlug::parse("acme").unwrap();
    state
        .mongo
        .tenant(&slug)
        .collection::<Session>(TENANT_SESSIONS_COLLECTION)
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap()
}

async fn platform_sessions(state: &AppState) -> u64 {
    state
        .mongo
        .control()
        .collection::<Session>(PLATFORM_SESSIONS_COLLECTION)
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap()
}

/// Senza JavaScript: 303 verso `/acme/`, cookie `ygg_session` con
/// `HttpOnly`, `Secure`, `SameSite=Strict`, `Path=/`, firmato con la chiave
/// di `AppState` (la dashboard lo accetta).
#[tokio::test]
async fn tenant_login_form_sets_the_cookie_and_redirects() {
    let (_mongo, state) = fixture().await;
    let reply = form_post(
        &state,
        "/api/tenant_login",
        "tenant=acme&username=mrossi&password=password123",
        LOGIN_PAGE,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert_eq!(reply.location(), Some("/acme/"));
    let set_cookie = reply
        .set_cookies()
        .into_iter()
        .find(|cookie| cookie.starts_with("ygg_session="))
        .unwrap();
    assert_session_cookie_attributes(&set_cookie);
    assert_eq!(tenant_sessions(&state).await, 1);

    let cookie = reply.cookie_pair("ygg_session");
    let dashboard = get(&state, "/acme/", Some(&cookie)).await;
    assert_eq!(dashboard.status, StatusCode::OK, "{}", dashboard.body);
    assert_eq!(
        current_user(&dashboard.body),
        Some("mrossi"),
        "{}",
        dashboard.body
    );
}

/// Dal client: 200 con l'header `serverfnredirect` e `Location` (il client
/// naviga), stesso cookie.
#[tokio::test]
async fn tenant_login_from_the_client_redirects_with_the_header() {
    let (_mongo, state) = fixture().await;
    let reply = client_call(
        &state,
        "/api/tenant_login",
        "tenant=acme&username=mrossi&password=password123",
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.headers.contains_key("serverfnredirect"));
    assert_eq!(reply.location(), Some("/acme/"));
    let set_cookie = reply
        .set_cookies()
        .into_iter()
        .find(|cookie| cookie.starts_with("ygg_session="))
        .unwrap();
    assert_session_cookie_attributes(&set_cookie);
    let cookie = reply.cookie_pair("ygg_session");
    assert_eq!(
        get(&state, "/acme/", Some(&cookie)).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn wrong_password_gives_the_generic_message_and_no_cookie() {
    let (_mongo, state) = fixture().await;
    let reply = client_call(
        &state,
        "/api/tenant_login",
        "tenant=acme&username=mrossi&password=sbagliata",
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert!(
        reply.body.contains("Nome utente o password non validi"),
        "{}",
        reply.body
    );
    assert!(reply.set_cookies().is_empty(), "{:?}", reply.set_cookies());
    assert_eq!(tenant_sessions(&state).await, 0);

    // Senza JavaScript: 303 alla pagina di login del tenant (non al
    // `Referer`, fix round 1) con l'errore nell'URL, che la pagina mostra.
    let reply = form_post(
        &state,
        "/api/tenant_login",
        "tenant=acme&username=mrossi&password=sbagliata",
        "https://pbx.example/acme/altra-pagina",
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(reply.set_cookies().is_empty(), "{:?}", reply.set_cookies());
    let location = reply.location().unwrap().to_string();
    assert!(location.starts_with("/acme/login?"), "{location}");
    assert!(location.contains("__err="), "{location}");
    let page = get(&state, &location, None).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(
        page.body.contains("Nome utente o password non validi"),
        "{}",
        page.body
    );
}

/// Durata minima di `attempts` chiamate di login con `body`.
async fn fastest_login(state: &AppState, body: &str, attempts: usize) -> Duration {
    let mut fastest = Duration::MAX;
    for _ in 0..attempts {
        let started = Instant::now();
        let reply = client_call(state, "/api/tenant_login", body, None).await;
        fastest = fastest.min(started.elapsed());
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{body}");
        assert!(
            reply.body.contains("Nome utente o password non validi"),
            "{body}: {}",
            reply.body
        );
        assert!(reply.set_cookies().is_empty(), "{body}");
    }
    fastest
}

/// Utente o tenant inesistente: stesso messaggio e stessa verifica fittizia
/// della password (Argon2 su `DUMMY_PASSWORD_HASH`), quindi un tempo dello
/// stesso ordine di una password sbagliata: senza la verifica fittizia la
/// risposta arriverebbe in pochi millisecondi (solo la query).
#[tokio::test]
async fn unknown_user_gets_the_same_message_and_the_dummy_verification() {
    let (_mongo, state) = fixture().await;
    let wrong_password =
        fastest_login(&state, "tenant=acme&username=mrossi&password=sbagliata", 3).await;
    let unknown_user =
        fastest_login(&state, "tenant=acme&username=nessuno&password=sbagliata", 3).await;
    let unknown_tenant = fastest_login(
        &state,
        "tenant=ignoto&username=mrossi&password=sbagliata",
        3,
    )
    .await;
    assert!(
        unknown_user * 2 >= wrong_password,
        "utente inesistente {unknown_user:?}, password sbagliata {wrong_password:?}"
    );
    assert!(
        unknown_tenant * 2 >= wrong_password,
        "tenant inesistente {unknown_tenant:?}, password sbagliata {wrong_password:?}"
    );
}

/// MongoDB non raggiungibile: messaggio leggibile, nessun dettaglio interno,
/// nessun cookie.
#[tokio::test]
async fn unreachable_mongodb_gives_a_readable_message() {
    let ctx =
        yggdrasil_db::MongoContext::connect("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=300")
            .await
            .unwrap();
    let state = app_state(ctx);
    for (path, body) in [
        (
            "/api/tenant_login",
            "tenant=acme&username=mrossi&password=password123",
        ),
        ("/api/platform_login", "username=root&password=password123"),
    ] {
        let started = Instant::now();
        let reply = client_call(&state, path, body, None).await;
        assert!(started.elapsed() < Duration::from_secs(10), "{path}");
        assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
        assert!(
            reply.body.contains("Servizio non disponibile, riprovare"),
            "{path}: {}",
            reply.body
        );
        for detail in ["127.0.0.1", "mongodb", "selection", "Kind"] {
            assert!(!reply.body.contains(detail), "{path}: {}", reply.body);
        }
        assert!(reply.set_cookies().is_empty(), "{path}");
    }
}

/// Logout: sessione cancellata, cookie rimosso, redirect al login; il
/// vecchio cookie non vale più.
#[tokio::test]
async fn tenant_logout_removes_the_cookie_and_the_session() {
    let (_mongo, state) = fixture().await;
    let login = form_post(
        &state,
        "/api/tenant_login",
        "tenant=acme&username=mrossi&password=password123",
        LOGIN_PAGE,
        None,
    )
    .await;
    let cookie = login.cookie_pair("ygg_session");
    assert_eq!(tenant_sessions(&state).await, 1);

    let reply = form_post(
        &state,
        "/api/tenant_logout",
        "tenant=acme",
        "https://pbx.example/acme/",
        Some(&cookie),
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert_eq!(reply.location(), Some("/acme/login"));
    let removal = reply
        .set_cookies()
        .into_iter()
        .find(|cookie| cookie.starts_with("ygg_session="))
        .unwrap();
    assert!(
        removal.to_ascii_lowercase().contains("max-age=0"),
        "{removal}"
    );
    assert!(removal.to_ascii_lowercase().contains("path=/"), "{removal}");
    assert_eq!(tenant_sessions(&state).await, 0);

    let dashboard = get(&state, "/acme/", Some(&cookie)).await;
    assert_eq!(dashboard.status, StatusCode::SEE_OTHER);
    assert_eq!(dashboard.location(), Some("/acme/login"));
}

/// Logout senza sessione: 401 dal client, nessuna sessione toccata.
#[tokio::test]
async fn tenant_logout_requires_a_session_of_that_tenant() {
    let (_mongo, state) = fixture().await;
    let reply = client_call(&state, "/api/tenant_logout", "tenant=acme", None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert!(!reply.headers.contains_key("serverfnredirect"));
}

#[tokio::test]
async fn platform_login_and_logout() {
    let (_mongo, state) = fixture().await;
    let wrong = client_call(
        &state,
        "/api/platform_login",
        "username=root&password=sbagliata",
        None,
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert!(wrong.body.contains("Nome utente o password non validi"));
    assert!(wrong.set_cookies().is_empty());

    let login = form_post(
        &state,
        "/api/platform_login",
        "username=root&password=password123",
        PLATFORM_LOGIN_PAGE,
        None,
    )
    .await;
    assert_eq!(login.status, StatusCode::SEE_OTHER, "{}", login.body);
    assert_eq!(login.location(), Some("/platform/"));
    let set_cookie = login
        .set_cookies()
        .into_iter()
        .find(|cookie| cookie.starts_with("ygg_platform_session="))
        .unwrap();
    assert_session_cookie_attributes(&set_cookie);
    let cookie = login.cookie_pair("ygg_platform_session");
    let dashboard = get(&state, "/platform/", Some(&cookie)).await;
    assert_eq!(dashboard.status, StatusCode::OK);
    // Il nome nella barra superiore (la parola "root" compare anche negli
    // script di idratazione).
    assert_eq!(
        current_user(&dashboard.body),
        Some("root"),
        "{}",
        dashboard.body
    );
    assert_eq!(platform_sessions(&state).await, 1);

    let logout = form_post(
        &state,
        "/api/platform_logout",
        "",
        "https://pbx.example/platform/",
        Some(&cookie),
    )
    .await;
    assert_eq!(logout.status, StatusCode::SEE_OTHER, "{}", logout.body);
    assert_eq!(logout.location(), Some("/platform/login"));
    let removal = logout
        .set_cookies()
        .into_iter()
        .find(|cookie| cookie.starts_with("ygg_platform_session="))
        .unwrap();
    assert!(
        removal.to_ascii_lowercase().contains("max-age=0"),
        "{removal}"
    );
    assert_eq!(platform_sessions(&state).await, 0);
    assert_eq!(
        get(&state, "/platform/", Some(&cookie)).await.status,
        StatusCode::SEE_OTHER
    );
}

/// Logout della piattaforma senza sessione da un form senza JavaScript: la
/// guardia rimanda al login invece di un 401 vuoto.
#[tokio::test]
async fn platform_logout_form_without_session_goes_to_the_login() {
    let (_mongo, state) = fixture().await;
    let reply = form_post(
        &state,
        "/api/platform_logout",
        "",
        "https://pbx.example/platform/",
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let location = reply.location().unwrap().to_string();
    assert!(location.starts_with("/platform/login?"), "{location}");
    assert!(location.contains("__err="), "{location}");
    let page = get(&state, &location, None).await;
    assert!(
        page.body.contains("Sessione assente o scaduta"),
        "{}",
        page.body
    );
    let reply = client_call(&state, "/api/platform_logout", "", None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
}

/// Percorso sconosciuto: 404 con la pagina temata (guscio visivo e
/// componenti rust-ui), senza idratazione.
#[tokio::test]
async fn unknown_path_gets_the_themed_404() {
    let (_mongo, state) = fixture().await;
    let reply = get(&state, "/acme/sconosciuta", None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert!(reply.body.contains("Pagina non trovata"), "{}", reply.body);
    assert!(reply.body.contains("data-name=\"Empty\""), "{}", reply.body);
    assert!(
        reply.body.contains("prefers-color-scheme"),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("yggdrasil.wasm"), "{}", reply.body);
}

/// POST di un form senza JavaScript con intestazioni a scelta (nessun
/// `Referer` se non è fra queste).
async fn form_post_with(state: &AppState, path: &str, body: &str, extra: &[(&str, &str)]) -> Reply {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ACCEPT, "text/html,*/*;q=0.8");
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    send(
        state,
        request
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

const GOOD_LOGIN: &str = "tenant=acme&username=mrossi&password=password123";

/// CSRF sul login: un form di un altro sito che invia le credenziali
/// dell'attaccante non deve far memorizzare il suo cookie alla vittima.
#[tokio::test]
async fn cross_site_server_fn_posts_are_rejected() {
    let (_mongo, state) = fixture().await;
    for (case, headers) in [
        (
            "Origin di un altro sito",
            vec![("host", "pbx.example"), ("origin", "https://evil.example")],
        ),
        (
            "Origin con un'altra porta",
            vec![
                ("host", "pbx.example"),
                ("origin", "https://pbx.example:8443"),
            ],
        ),
        (
            "Origin null",
            vec![("host", "pbx.example"), ("origin", "null")],
        ),
        (
            "Sec-Fetch-Site cross-site",
            vec![("host", "pbx.example"), ("sec-fetch-site", "cross-site")],
        ),
        (
            "Sec-Fetch-Site same-site",
            vec![("host", "pbx.example"), ("sec-fetch-site", "same-site")],
        ),
        (
            "Origin giusto ma Sec-Fetch-Site cross-site",
            vec![
                ("host", "pbx.example"),
                ("origin", "https://pbx.example"),
                ("sec-fetch-site", "cross-site"),
            ],
        ),
    ] {
        let reply = form_post_with(&state, "/api/tenant_login", GOOD_LOGIN, &headers).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{case}");
        assert!(reply.set_cookies().is_empty(), "{case}");
        assert!(reply.location().is_none(), "{case}");
        let reply = form_post_with(
            &state,
            "/api/platform_login",
            "username=root&password=password123",
            &headers,
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "piattaforma, {case}");
        assert!(reply.set_cookies().is_empty(), "piattaforma, {case}");
    }
    assert_eq!(tenant_sessions(&state).await, 0);
    assert_eq!(platform_sessions(&state).await, 0);
}

/// Stessa origine (o navigazione diretta, `none`) passa.
#[tokio::test]
async fn same_origin_server_fn_posts_pass() {
    let (_mongo, state) = fixture().await;
    for (case, headers) in [
        (
            "same-origin con Origin uguale all'host",
            vec![
                ("host", "pbx.example"),
                ("origin", "https://pbx.example"),
                ("sec-fetch-site", "same-origin"),
            ],
        ),
        (
            "host con porta",
            vec![
                ("host", "pbx.example:8443"),
                ("origin", "https://pbx.example:8443"),
            ],
        ),
        ("Sec-Fetch-Site none", vec![("sec-fetch-site", "none")]),
    ] {
        let reply = form_post_with(&state, "/api/tenant_login", GOOD_LOGIN, &headers).await;
        assert_eq!(
            reply.status,
            StatusCode::SEE_OTHER,
            "{case}: {}",
            reply.body
        );
        assert_eq!(reply.location(), Some("/acme/"), "{case}");
        reply.cookie_pair("ygg_session");
    }
}

/// Errore di un form senza JavaScript e senza `Referer`: il redirect va al
/// login (del tenant o della piattaforma) con l'errore nell'URL, che la
/// pagina mostra.
#[tokio::test]
async fn form_errors_go_to_the_login_page_without_referer() {
    let (_mongo, state) = fixture().await;
    for (path, body, login) in [
        (
            "/api/tenant_login",
            "tenant=acme&username=mrossi&password=sbagliata",
            "/acme/login?",
        ),
        (
            "/api/platform_login",
            "username=root&password=sbagliata",
            "/platform/login?",
        ),
    ] {
        let reply = form_post_with(&state, path, body, &[]).await;
        assert_eq!(reply.status, StatusCode::SEE_OTHER, "{path}");
        assert!(reply.set_cookies().is_empty(), "{path}");
        let location = reply.location().unwrap().to_string();
        assert!(location.starts_with(login), "{path}: {location}");
        assert!(location.contains("__err="), "{path}: {location}");
        let page = get(&state, &location, None).await;
        assert_eq!(page.status, StatusCode::OK, "{path}");
        assert!(
            page.body.contains("Nome utente o password non validi"),
            "{path}: {}",
            page.body
        );
    }

    // Logout di un tenant senza sessione: al login di quel tenant.
    let reply = form_post_with(&state, "/api/tenant_logout", "tenant=acme", &[]).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(
        reply.location().unwrap().starts_with("/acme/login?"),
        "{:?}",
        reply.location()
    );
}

/// Sessione di piattaforma di un amministratore che non esiste più: la
/// dashboard rimanda al login.
#[tokio::test]
async fn platform_session_of_a_deleted_admin_goes_to_the_login() {
    let (_mongo, state) = fixture().await;
    let login = client_call(
        &state,
        "/api/platform_login",
        "username=root&password=password123",
        None,
    )
    .await;
    let cookie = login.cookie_pair("ygg_platform_session");
    assert_eq!(
        get(&state, "/platform/", Some(&cookie)).await.status,
        StatusCode::OK
    );
    state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>(
            yggdrasil_auth::platform_admin::PLATFORM_ADMINS_COLLECTION,
        )
        .delete_many(mongodb::bson::doc! {})
        .await
        .unwrap();
    let reply = get(&state, "/platform/", Some(&cookie)).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.location(), Some("/platform/login"));
}

/// Dove atterra l'utente (pezzo 11, spec §8.1): con `Stato: Lettura` la
/// dashboard; senza, con `WebCti: Scrittura` la pagina «Il mio telefono»; in
/// ogni altro caso «I miei contatti». Contano i livelli, non il solo modulo.
#[tokio::test]
async fn landing_path_three_cases() {
    use crate::users_service::{add_role, add_user, fixture};

    let fx = fixture().await;
    add_role(&fx, "r-stato", 10, &[(Module::Stato, Level::Lettura)]).await;
    add_role(
        &fx,
        "r-stato-cti",
        10,
        &[
            (Module::Stato, Level::Lettura),
            (Module::WebCti, Level::Scrittura),
        ],
    )
    .await;
    add_role(&fx, "r-cti", 10, &[(Module::WebCti, Level::Scrittura)]).await;
    add_role(
        &fx,
        "r-cti-elenco",
        10,
        &[
            (Module::Stato, Level::Elenco),
            (Module::WebCti, Level::Scrittura),
        ],
    )
    .await;
    add_role(
        &fx,
        "r-cti-lettura",
        10,
        &[(Module::WebCti, Level::Lettura)],
    )
    .await;
    let landing = |roles: Vec<&'static str>, name: &'static str| {
        let fx = &fx;
        async move {
            let id = add_user(fx, name, &roles).await;
            yggdrasil_server::login::landing_path(&fx.state.mongo, &fx.tenant.slug, &id).await
        }
    };
    // `Stato: Lettura` vince su tutto, anche con `WebCti`.
    assert_eq!(landing(vec!["r-stato"], "u1").await, "/acme/");
    assert_eq!(landing(vec!["r-stato-cti"], "u2").await, "/acme/");
    // Senza `Stato: Lettura`: `WebCti: Scrittura` porta al telefono.
    assert_eq!(landing(vec!["r-cti"], "u3").await, "/acme/admin/me/phone");
    assert_eq!(
        landing(vec!["r-cti-elenco"], "u4").await,
        "/acme/admin/me/phone"
    );
    // Né l'uno né l'altro (o `WebCti` sotto `Scrittura`): i contatti.
    assert_eq!(landing(vec![], "u5").await, "/acme/admin/me/contacts");
    assert_eq!(
        landing(vec!["r-cti-lettura"], "u6").await,
        "/acme/admin/me/contacts"
    );
}
