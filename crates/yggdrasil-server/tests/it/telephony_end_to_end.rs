use crate::common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_auth::user::create_user;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;

/// Replica la composizione REALE di `placeholder_app` in
/// `crates/yggdrasil-server/src/main.rs`: monta `/healthz` alla radice (fuori da
/// `resolve_tenant`), login/logout di tenant, login/logout di piattaforma e i tre router di dominio
/// (extensions/trunks/queues) in un UNICO router. `placeholder_app` è privata
/// dentro `main.rs` e quindi irraggiungibile da `tests/`, per cui la teniamo
/// sincronizzata qui a mano (stesso pattern già usato in
/// `tests/end_to_end_auth.rs::full_router`).
///
/// Il punto delicato (rischio principale del Task 13) è la risoluzione di
/// tipo: `extensions::router`/`trunks::router`/`queues::router` chiamano
/// ciascuno `.with_state(state)` internamente e ritornano quindi già
/// `Router<()>`, mentre `tenant_routes`/`platform_routes` sono ancora
/// `Router<AppState>` a questo punto. Per mergerli bisogna prima risolvere
/// anche questi ultimi in `Router<()>` con un `.with_state()` intermedio, poi
/// mergere tutti i pezzi (ormai omogenei in `Router<()>`) tra loro.
fn full_router(state: AppState) -> Router {
    let tenant_public = Router::new()
        .route(
            "/login",
            axum::routing::post(yggdrasil_server::login::tenant_login),
        )
        .route(
            "/logout",
            axum::routing::post(yggdrasil_server::login::tenant_logout),
        );
    let tenant_routes = yggdrasil_server::mount_with_tenant_prefix(tenant_public).layer(
        axum::middleware::from_fn_with_state(state.clone(), yggdrasil_server::resolve_tenant),
    );

    let platform_routes = Router::new()
        .route(
            "/platform/login",
            axum::routing::post(yggdrasil_server::platform_auth::platform_login),
        )
        .route(
            "/platform/logout",
            axum::routing::post(yggdrasil_server::platform_auth::platform_logout),
        );

    let tenant_and_platform_routes = Router::new()
        .merge(tenant_routes)
        .merge(platform_routes)
        .with_state(state.clone());

    tenant_and_platform_routes
        .merge(yggdrasil_server::health_router())
        .merge(yggdrasil_server::extensions::router(state.clone()))
        .merge(yggdrasil_server::trunks::router(state.clone()))
        .merge(yggdrasil_server::queues::router(state))
}

#[tokio::test]
async fn create_two_extensions_generates_config_for_a_call_between_them() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };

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
    let tenant_db = state.mongo.tenant(&slug);
    tenant_db
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Extensions,
                level: Level::Scrittura,
            }],
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, "user-1", vec!["test-role".to_string()])
        .await
        .unwrap();
    common::ensure_user(&tenant_db, "user-1").await;
    let session = create_session(
        &tenant_db,
        TENANT_SESSIONS_COLLECTION,
        "user-1",
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            session.token,
        ),
    );
    use axum::response::IntoResponse;
    let cookie = jar
        .into_response()
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let router: Router = yggdrasil_server::extensions::router(state.clone());

    let create_100 = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("number=100&display_name=Uno"))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create_100).await.unwrap().status(),
        StatusCode::CREATED
    );

    let create_101 = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("number=101&display_name=Due"))
        .unwrap();
    assert_eq!(
        router.oneshot(create_101).await.unwrap().status(),
        StatusCode::CREATED
    );

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("[acme-101]"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains(
        "exten => 100,1,GotoIf($[\"${DB(ygg/acme/dnd/100)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,,,${CONTEXT},${EXTEN}))"
    ));
    assert!(dialplan.contains(
        "exten => 101,1,GotoIf($[\"${DB(ygg/acme/dnd/101)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-101,,,${CONTEXT},${EXTEN}))"
    ));
}

/// Copre il rischio principale del Task 13: che il merge di tutte le
/// famiglie di rotte reali (health, login/logout tenant, login/logout
/// piattaforma, extensions/trunks/queues) dentro `placeholder_app` in
/// `main.rs` continui a funzionare come un unico router coerente, e non solo
/// `extensions::router` isolato come nel test sopra. Usa `full_router`, che
/// replica esattamente quella composizione.
#[tokio::test]
async fn full_router_serves_health_login_and_extension_creation_together() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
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
        asterisk_config_dir: tmp.path().to_path_buf(),
        asterisk_data_dir: tmp.path().to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };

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
    let tenant_db = state.mongo.tenant(&slug);
    tenant_db
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            description: None,
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry {
                module: Module::Extensions,
                level: Level::Scrittura,
            }],
        })
        .await
        .unwrap();
    let user = create_user(&tenant_db, "Mario Rossi", "mrossi", None, "password123")
        .await
        .unwrap();
    assign_roles(
        &state.mongo,
        &slug,
        &user.user_id,
        vec!["test-role".to_string()],
    )
    .await
    .unwrap();

    let router = full_router(state.clone());

    // 1. /healthz raggiungibile alla radice, fuori dalla risoluzione tenant.
    let healthz = axum::http::Request::builder()
        .uri("/healthz")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().oneshot(healthz).await.unwrap().status(),
        StatusCode::OK
    );

    // 2. Login HTTP reale: il cookie usato più sotto viene dalla risposta di
    // /acme/login, non costruito a mano con create_session.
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
    let login_response = router.clone().oneshot(login).await.unwrap();
    assert_eq!(login_response.status(), StatusCode::OK);
    let cookie = login_response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // 3. Due creazioni di interni reali, autenticate con il cookie del login.
    let create_100 = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("number=100&display_name=Uno"))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create_100).await.unwrap().status(),
        StatusCode::CREATED
    );

    let create_101 = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from("number=101&display_name=Due"))
        .unwrap();
    assert_eq!(
        router.clone().oneshot(create_101).await.unwrap().status(),
        StatusCode::CREATED
    );

    // 4. Config Asterisk rigenerata correttamente per entrambi gli interni.
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("[acme-101]"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains(
        "exten => 100,1,GotoIf($[\"${DB(ygg/acme/dnd/100)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-100,,,${CONTEXT},${EXTEN}))"
    ));
    assert!(dialplan.contains(
        "exten => 101,1,GotoIf($[\"${DB(ygg/acme/dnd/101)}\"=\"1\"]?dnd)\nsame => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-101,,,${CONTEXT},${EXTEN}))"
    ));

    // 5. Le rotte di piattaforma coesistono nello stesso router: credenziali
    // sbagliate raggiungono comunque l'handler (401, non 404).
    let platform_login = axum::http::Request::builder()
        .method("POST")
        .uri("/platform/login")
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(axum::body::Body::from(
            "username=nonexistent&password=wrong",
        ))
        .unwrap();
    assert_eq!(
        router.oneshot(platform_login).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
}
