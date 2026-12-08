//! Wizard di setup in Leptos (`/setup`) e le sue server function
//! (`/setup/api/*`), sul router completo della modalità setup
//! ([`yggdrasil_server::setup::setup_app`]) con la MongoDB della suite.

use crate::common;

use axum::Router;
use axum::http::{StatusCode, header};
use tower::ServiceExt;
use yggdrasil_db::TenantSlug;
use yggdrasil_server::AppState;
use yggdrasil_server::setup::setup_app;

const PLATFORM_ADMIN_FN: &str = "/setup/api/setup_create_platform_admin";
const TENANT_FN: &str = "/setup/api/setup_create_tenant";
const CONFIG_FN: &str = "/setup/api/setup_save_config";

const PLATFORM_ADMIN_BODY: &str = "display_name=Ops+Root&username=root&email=&password=password123";
const TENANT_BODY: &str = "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&email=&password=password123";

const STEP_COMPLETED: &str = "questo step del wizard è già stato completato";

struct Fixture {
    _mongo: common::TestMongo,
    state: AppState,
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let state = AppState {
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
    };
    Fixture {
        _mongo: mongo,
        state,
    }
}

/// Come arriva la chiamata di una server function.
#[derive(Clone, Copy, Debug)]
enum Caller {
    /// Client WASM (`Accept` non HTML).
    Client,
    /// Form HTML senza JavaScript.
    Form,
}

struct Reply {
    status: StatusCode,
    location: Option<String>,
    set_cookie: bool,
    redirect_header: bool,
    body: String,
}

async fn send(router: Router, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|value| value.to_str().unwrap().to_string());
    let set_cookie = response.headers().get(header::SET_COOKIE).is_some();
    let redirect_header = response.headers().get("serverfnredirect").is_some();
    let body = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        location,
        set_cookie,
        redirect_header,
        body: String::from_utf8_lossy(&body).to_string(),
    }
}

async fn get(router: Router, uri: &str) -> Reply {
    send(
        router,
        axum::http::Request::builder()
            .uri(uri)
            .header(header::ACCEPT, "text/html")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
}

async fn call(
    router: Router,
    path: &str,
    body: &'static str,
    caller: Caller,
    headers: &[(&str, &str)],
) -> Reply {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    if let Caller::Form = caller {
        request = request.header(header::ACCEPT, "text/html,*/*;q=0.8");
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    send(router, request.body(axum::body::Body::from(body)).unwrap()).await
}

async fn count(state: &AppState, collection: &str) -> u64 {
    state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>(collection)
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap()
}

async fn tenant_users(state: &AppState) -> u64 {
    state
        .mongo
        .tenant(&TenantSlug::parse("acme").unwrap())
        .collection::<mongodb::bson::Document>("users")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap()
}

/// In modalità setup tutto ciò che non è il wizard rimanda a `/setup`,
/// comprese pagine e server function della UI normale; gli asset no.
#[tokio::test]
async fn setup_mode_redirects_everything_but_the_wizard_and_the_assets() {
    let fixture = fixture().await;
    let app = setup_app(fixture.state.clone(), None);

    for uri in [
        "/",
        "/acme/login",
        "/acme/",
        "/platform/login",
        "/platform/",
    ] {
        let reply = get(app.clone(), uri).await;
        assert_eq!(reply.status, StatusCode::TEMPORARY_REDIRECT, "{uri}");
        assert_eq!(reply.location.as_deref(), Some("/setup"), "{uri}");
    }
    for path in [
        "/api/tenant_login",
        "/api/platform_login",
        "/api/platform_logout",
        "/api/tenant_system_status",
    ] {
        let reply = call(
            app.clone(),
            path,
            "tenant=acme&username=a&password=b",
            Caller::Client,
            &[],
        )
        .await;
        assert_eq!(reply.status, StatusCode::TEMPORARY_REDIRECT, "{path}");
        assert_eq!(reply.location.as_deref(), Some("/setup"), "{path}");
        assert!(!reply.set_cookie, "{path}");
    }
    for uri in ["/pkg/yggdrasil.css", "/fonts/InterVariable.woff2"] {
        assert_eq!(get(app.clone(), uri).await.status, StatusCode::OK, "{uri}");
    }
}

/// `GET /setup` è la pagina di Leptos con il passo corrente: documento
/// temato (CSS del sito, script del tema, idratazione) e scheda rust-ui con
/// il form del passo 1.
#[tokio::test]
async fn setup_page_shows_the_first_step_with_the_themed_ui() {
    let fixture = fixture().await;
    let app = setup_app(fixture.state.clone(), None);

    let reply = get(app, "/setup").await;
    assert_eq!(reply.status, StatusCode::OK);
    let html = reply.body;
    assert!(html.contains("<html lang=\"it\""), "{html}");
    assert!(html.contains("/pkg/yggdrasil.css"), "{html}");
    assert!(html.contains("yggdrasil-tema"), "script del tema: {html}");
    assert!(html.contains("/pkg/yggdrasil.js"), "idratazione: {html}");
    assert!(html.contains("data-name=\"Card\""), "{html}");
    assert!(html.contains("Amministratore della piattaforma"), "{html}");
    assert!(
        html.contains(&format!("action=\"{PLATFORM_ADMIN_FN}\"")),
        "{html}"
    );
    for field in ["display_name", "username", "email", "password"] {
        assert!(
            html.contains(&format!("name=\"{field}\"")),
            "{field}: {html}"
        );
    }
    assert!(!html.contains("name=\"tenant_slug\""), "{html}");
    // Lo spazio dei nomi SVG delle icone è un identificatore, non una risorsa.
    let external = html.replace("xmlns=\"http://www.w3.org/2000/svg\"", "");
    assert!(
        !external.contains("http://") && !external.contains("https://"),
        "risorsa esterna: {html}"
    );
}

/// I tre passi tramite server function (dal client) portano allo stato
/// finale degli handler attuali: amministratore della piattaforma, tenant
/// attivo con amministratore `tenant-admin`, `platform_config`, token di
/// shutdown cancellato, piattaforma bootstrapped.
#[tokio::test]
async fn the_three_steps_via_server_functions_bootstrap_the_platform() {
    let fixture = fixture().await;
    let state = fixture.state.clone();
    let app = setup_app(state.clone(), None);

    let reply = call(
        app.clone(),
        PLATFORM_ADMIN_FN,
        PLATFORM_ADMIN_BODY,
        Caller::Client,
        &[],
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.location.as_deref(), Some("/setup"));
    assert!(reply.redirect_header);
    let admin = yggdrasil_auth::platform_admin::find_platform_admin_by_username(
        &state.mongo.control(),
        "root",
    )
    .await
    .unwrap()
    .expect("amministratore creato");
    assert_eq!(admin.email, None);

    let page = get(app.clone(), "/setup").await.body;
    assert!(page.contains(&format!("action=\"{TENANT_FN}\"")), "{page}");
    assert!(page.contains("name=\"tenant_slug\""), "{page}");

    let reply = call(app.clone(), TENANT_FN, TENANT_BODY, Caller::Client, &[]).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.location.as_deref(), Some("/setup"));
    let slug = TenantSlug::parse("acme").unwrap();
    let user = yggdrasil_auth::user::find_user_by_username(&state.mongo.tenant(&slug), "mrossi")
        .await
        .unwrap()
        .expect("amministratore del tenant creato");
    let roles = yggdrasil_acl::resolve_effective_roles(&state.mongo, &slug, &user.user_id)
        .await
        .unwrap();
    assert!(roles.iter().any(|role| role.slug == "tenant-admin"));

    let page = get(app.clone(), "/setup").await.body;
    assert!(page.contains(&format!("action=\"{CONFIG_FN}\"")), "{page}");
    assert!(!state.shutdown.is_cancelled());

    let reply = call(app, CONFIG_FN, "", Caller::Client, &[]).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("ManualUpdate"), "{}", reply.body);
    let config = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .find_one(mongodb::bson::doc! { "_id": "asterisk" })
        .await
        .unwrap()
        .expect("platform_config scritto");
    assert_eq!(config.get_str("download_url").unwrap(), "");
    assert!(state.shutdown.is_cancelled());
    assert!(
        yggdrasil_auth::bootstrap::is_platform_bootstrapped(&state.mongo)
            .await
            .unwrap()
    );
}

/// Senza JavaScript: ogni passo risponde 303 verso `/setup`; l'ultimo verso
/// `/setup?esito=…`, che mostra il messaggio finale. Con la release
/// configurata il messaggio chiede solo il riavvio.
#[tokio::test]
async fn the_three_steps_work_as_plain_forms() {
    let fixture = fixture().await;
    let state = fixture.state.clone();
    let release = yggdrasil_server::AsteriskRelease {
        download_url: "https://esempio/asterisk.tar.gz".to_string(),
        version: "22.11.0".to_string(),
        public_keys: vec!["AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_string()],
    };
    let app = setup_app(state.clone(), Some(release));

    for (path, body) in [
        (PLATFORM_ADMIN_FN, PLATFORM_ADMIN_BODY),
        (TENANT_FN, TENANT_BODY),
    ] {
        let reply = call(app.clone(), path, body, Caller::Form, &[]).await;
        assert_eq!(
            reply.status,
            StatusCode::SEE_OTHER,
            "{path}: {}",
            reply.body
        );
        assert_eq!(reply.location.as_deref(), Some("/setup"), "{path}");
    }
    let reply = call(app.clone(), CONFIG_FN, "", Caller::Form, &[]).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let location = reply.location.unwrap();
    assert_eq!(location, "/setup?esito=riavvio");
    assert!(state.shutdown.is_cancelled());
    let config = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .find_one(mongodb::bson::doc! { "_id": "asterisk" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(config.get_str("version").unwrap(), "22.11.0");

    let page = get(app.clone(), &location).await.body;
    assert!(page.contains("Riavvia il servizio"), "{page}");
    assert!(!page.contains("aggiorna manualmente"), "{page}");

    let page = get(app, "/setup?esito=manuale").await.body;
    assert!(page.contains("aggiorna manualmente"), "{page}");
}

/// Un passo ripetuto riceve "questo step del wizard è già stato completato"
/// (409 dal client; dal form il messaggio arriva sulla pagina) e non crea
/// nulla.
#[tokio::test]
async fn a_repeated_step_is_rejected_with_the_wizard_message() {
    let fixture = fixture().await;
    let state = fixture.state.clone();
    let app = setup_app(state.clone(), None);

    let reply = call(
        app.clone(),
        PLATFORM_ADMIN_FN,
        PLATFORM_ADMIN_BODY,
        Caller::Client,
        &[],
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);

    let reply = call(
        app.clone(),
        PLATFORM_ADMIN_FN,
        "display_name=Altro&username=altro&email=&password=password123",
        Caller::Client,
        &[],
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert!(reply.body.contains(STEP_COMPLETED), "{}", reply.body);
    assert_eq!(count(&state, "platform_admins").await, 1);

    let reply = call(
        app.clone(),
        PLATFORM_ADMIN_FN,
        "display_name=Altro&username=altro&email=&password=password123",
        Caller::Form,
        &[],
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let location = reply.location.unwrap();
    assert!(location.starts_with("/setup?"), "{location}");
    assert!(location.contains("__err="), "{location}");
    let page = get(app, &location).await.body;
    assert!(page.contains(STEP_COMPLETED), "{page}");
    assert!(page.contains("role=\"alert\""), "{page}");
    assert_eq!(count(&state, "platform_admins").await, 1);
}

/// Errori di validazione: stessi messaggi degli handler (password corta,
/// slug non valido, username in uso), mostrati dalla pagina; un messaggio
/// forgiato nell'URL non compare.
#[tokio::test]
async fn validation_errors_use_the_wizard_messages() {
    let fixture = fixture().await;
    let state = fixture.state.clone();
    let app = setup_app(state.clone(), None);

    let reply = call(
        app.clone(),
        PLATFORM_ADMIN_FN,
        "display_name=Ops&username=root&email=&password=corta",
        Caller::Client,
        &[],
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert!(
        reply
            .body
            .contains("password troppo corta (minimo 8 caratteri)"),
        "{}",
        reply.body
    );
    assert_eq!(count(&state, "platform_admins").await, 0);

    call(
        app.clone(),
        PLATFORM_ADMIN_FN,
        PLATFORM_ADMIN_BODY,
        Caller::Client,
        &[],
    )
    .await;

    let reply = call(
        app.clone(),
        TENANT_FN,
        "tenant_slug=Non+Valido&tenant_name=X&display_name=Y&username=z&email=&password=password123",
        Caller::Form,
        &[],
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let page = get(app.clone(), &reply.location.unwrap()).await.body;
    assert!(page.contains("slug tenant non valido"), "{page}");

    let reply = call(
        app.clone(),
        TENANT_FN,
        "tenant_slug=acme&tenant_name=Acme&display_name=Y&username=z&email=&password=abc",
        Caller::Client,
        &[],
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert!(
        reply.body.contains("password troppo corta"),
        "{}",
        reply.body
    );
    assert_eq!(count(&state, "tenants").await, 0);

    let forged = "/setup?__path=%2Fsetup%2Fapi%2Fsetup_create_tenant&__err=Chiama+il+555+0100";
    let page = get(app, forged).await.body;
    assert!(!page.contains("555 0100"), "{page}");
}

/// Dopo il bootstrap le server function del wizard non creano un secondo
/// amministratore né un secondo tenant: in modalità setup le regole dei
/// passi ("già completato"); in modalità normale (`ui::router`) la guardia
/// le rifiuta e `/setup` rimanda alla pagina iniziale.
#[tokio::test]
async fn after_the_bootstrap_the_wizard_cannot_create_more_admins() {
    let fixture = fixture().await;
    let state = fixture.state.clone();
    let app = setup_app(state.clone(), None);
    call(
        app.clone(),
        PLATFORM_ADMIN_FN,
        PLATFORM_ADMIN_BODY,
        Caller::Client,
        &[],
    )
    .await;
    call(app.clone(), TENANT_FN, TENANT_BODY, Caller::Client, &[]).await;
    call(app.clone(), CONFIG_FN, "", Caller::Client, &[]).await;
    assert!(
        yggdrasil_auth::bootstrap::is_platform_bootstrapped(&state.mongo)
            .await
            .unwrap()
    );

    let second_admin = "display_name=Intruso&username=intruso&email=&password=password123";
    let second_tenant = "tenant_slug=beta&tenant_name=Beta&display_name=I&username=intruso&email=&password=password123";
    for (path, body) in [
        (PLATFORM_ADMIN_FN, second_admin),
        (TENANT_FN, second_tenant),
    ] {
        let reply = call(app.clone(), path, body, Caller::Client, &[]).await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{path}");
        assert!(
            reply.body.contains(STEP_COMPLETED),
            "{path}: {}",
            reply.body
        );
    }

    let normal = yggdrasil_server::ui::router(state.clone());
    for (path, body) in [
        (PLATFORM_ADMIN_FN, second_admin),
        (TENANT_FN, second_tenant),
    ] {
        let reply = call(normal.clone(), path, body, Caller::Client, &[]).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{path}: {}",
            reply.body
        );
    }
    let reply = call(normal.clone(), CONFIG_FN, "", Caller::Client, &[]).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = get(normal, "/setup").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.location.as_deref(), Some("/"));

    assert_eq!(count(&state, "platform_admins").await, 1);
    assert_eq!(count(&state, "tenants").await, 1);
    assert_eq!(tenant_users(&state).await, 1);
}

/// Controllo d'origine sulle server function del wizard: da un altro sito
/// 403 senza dati, cookie né effetti; dalla stessa origine passano.
#[tokio::test]
async fn cross_site_wizard_server_fn_calls_are_rejected() {
    let fixture = fixture().await;
    let state = fixture.state.clone();
    let app = setup_app(state.clone(), None);
    let evil: &[(&str, &str)] = &[("origin", "https://evil.example"), ("host", "localhost")];
    let same: &[(&str, &str)] = &[
        ("origin", "http://localhost"),
        ("host", "localhost"),
        ("sec-fetch-site", "same-origin"),
    ];

    for (path, body, collection) in [
        (PLATFORM_ADMIN_FN, PLATFORM_ADMIN_BODY, "platform_admins"),
        (TENANT_FN, TENANT_BODY, "tenants"),
        (CONFIG_FN, "", "platform_config"),
    ] {
        for caller in [Caller::Client, Caller::Form] {
            let reply = call(app.clone(), path, body, caller, evil).await;
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{path} {caller:?}");
            assert!(reply.location.is_none(), "{path} {caller:?}");
            assert!(!reply.set_cookie, "{path} {caller:?}");
            assert!(!reply.body.contains("ManualUpdate"), "{path} {caller:?}");
            assert_eq!(count(&state, collection).await, 0, "{path} {caller:?}");
        }
        let reply = call(app.clone(), path, body, Caller::Client, same).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}: {}", reply.body);
        assert_eq!(count(&state, collection).await, 1, "{path}");
    }
    assert!(state.shutdown.is_cancelled());
}

/// Anche senza `setup_mode_redirect` (solo `wizard_router`), la guardia del
/// wizard rimanda a `/setup` le altre pagine e server function che Leptos
/// monta insieme a `/setup`: in modalità setup si raggiunge solo il wizard.
#[tokio::test]
async fn the_wizard_guard_alone_keeps_out_the_other_ui_routes() {
    let fixture = fixture().await;
    let router = yggdrasil_server::setup::wizard_router(fixture.state.clone());
    for path in ["/api/tenant_login", "/api/platform_login"] {
        let reply = call(
            router.clone(),
            path,
            "tenant=acme&username=a&password=b",
            Caller::Client,
            &[],
        )
        .await;
        assert_eq!(reply.status, StatusCode::TEMPORARY_REDIRECT, "{path}");
        assert_eq!(reply.location.as_deref(), Some("/setup"), "{path}");
        assert!(!reply.set_cookie, "{path}");
    }
    let reply = call(router, "/setup", "", Caller::Form, &[]).await;
    assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
}
