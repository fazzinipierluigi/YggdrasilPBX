//! Firewall HTTP: l'IP del client contro l'istantanea in memoria. Salvo
//! `snapshot_is_rebuilt_after_a_change`, i test non usano MongoDB.

use crate::common;

use axum::{Router, middleware, routing::get};
use mongodb::bson::{DateTime, oid::ObjectId};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use yggdrasil_server::security::{
    FirewallSnapshot, NETWORK_FORBIDDEN, http_firewall, rebuild_snapshot,
};
use yggdrasil_server::{AppState, ClientInfoConfig, client_addr_layer};
use yggdrasil_telephony::security::{
    Access, Ban, BanRule, BanScope, Cidr, NetworkEntry, SecuritySettings, Zone, insert_ban,
    save_settings,
};

/// Stato con MongoDB non raggiungibile: il driver si collega alla prima
/// operazione e il firewall non ne fa.
async fn lazy_state() -> AppState {
    state_on("mongodb://127.0.0.1:1/").await
}

async fn state_on(uri: &str) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(yggdrasil_db::MongoContext::connect(uri).await.unwrap()),
        key: axum_extra::extract::cookie::Key::generate(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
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

fn network(cidr: &str, zone: Zone) -> NetworkEntry {
    NetworkEntry {
        network: Cidr::parse(cidr).unwrap(),
        zone,
        note: None,
    }
}

fn ban(address: &str, scope: BanScope) -> Ban {
    Ban {
        id: ObjectId::new(),
        ip: address.to_string(),
        rule: BanRule::Manual,
        scope,
        start: DateTime::now(),
        end: DateTime::from_millis(DateTime::now().timestamp_millis() + 3_600_000),
        purge_at: DateTime::now(),
        recidive: 0,
        by: Some("test".to_string()),
    }
}

fn install(state: &AppState, settings: &SecuritySettings, bans: &[Ban]) {
    state
        .security
        .replace(FirewallSnapshot::build(settings, bans, &[]));
}

/// Server con le stesse due fasce di `main`: il firewall dentro lo strato di
/// `ClientAddr`. Il peer è 127.0.0.1, fidato come proxy: l'IP del client lo
/// scrive il test in `X-Forwarded-For`.
async fn start(state: AppState) -> String {
    let ok = || async { "ok" };
    let app = Router::new()
        .route("/acme/login", get(ok))
        .route("/platform/login", get(ok))
        .route("/api/platform_login", get(ok))
        .route("/setup", get(ok))
        .route("/healthz", get(ok))
        .route("/pkg/app.js", get(ok))
        .route("/fonts/a.woff2", get(ok))
        .route("/app_components/sonner.js", get(ok))
        .route("/brand/logo.svg", get(ok))
        .route("/webphone/jssip-3.10.10.min.js", get(ok))
        .layer(middleware::from_fn_with_state(state, http_firewall))
        .layer(middleware::from_fn_with_state(
            Arc::new(ClientInfoConfig {
                trusted_proxies: vec![Cidr::parse("127.0.0.1/32").unwrap()],
                tls_listener: false,
            }),
            client_addr_layer,
        ));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    format!("http://{addr}")
}

async fn get_as(base: &str, path: &str, client: &str) -> (u16, String) {
    let response = reqwest::Client::new()
        .get(format!("{base}{path}"))
        .header("X-Forwarded-For", client)
        .send()
        .await
        .unwrap();
    (response.status().as_u16(), response.text().await.unwrap())
}

#[tokio::test]
async fn everyone_passes_with_the_default_snapshot() {
    let base = start(lazy_state().await).await;

    assert_eq!(get_as(&base, "/acme/login", "198.51.100.9").await.0, 200);
    assert_eq!(
        get_as(&base, "/platform/login", "198.51.100.9").await.0,
        200
    );
}

#[tokio::test]
async fn blocked_network_gets_403_with_the_generic_text() {
    let state = lazy_state().await;
    let settings = SecuritySettings {
        networks: vec![network("198.51.100.0/24", Zone::Blocked)],
        ..SecuritySettings::default()
    };
    install(&state, &settings, &[]);
    let base = start(state).await;

    let (status, body) = get_as(&base, "/acme/login", "198.51.100.9").await;
    assert_eq!(status, 403);
    assert_eq!(body, NETWORK_FORBIDDEN);
    assert_eq!(body, "Accesso non consentito da questa rete");

    // Stessa risposta per il servizio della piattaforma, e per un IPv4
    // dentro IPv6; un altro IP passa.
    assert_eq!(
        get_as(&base, "/platform/login", "198.51.100.9").await.0,
        403
    );
    assert_eq!(
        get_as(&base, "/acme/login", "::ffff:198.51.100.9").await.0,
        403
    );
    assert_eq!(get_as(&base, "/acme/login", "203.0.113.7").await.0, 200);
}

#[tokio::test]
async fn web_ban_blocks_http_but_sip_ban_does_not() {
    let state = lazy_state().await;
    install(
        &state,
        &SecuritySettings::default(),
        &[
            ban("198.51.100.1", BanScope::Web),
            ban("198.51.100.2", BanScope::All),
            ban("198.51.100.3", BanScope::Sip),
        ],
    );
    let base = start(state).await;

    assert_eq!(get_as(&base, "/acme/login", "198.51.100.1").await.0, 403);
    assert_eq!(get_as(&base, "/acme/login", "198.51.100.2").await.0, 403);
    assert_eq!(get_as(&base, "/acme/login", "198.51.100.3").await.0, 200);
    assert_eq!(get_as(&base, "/acme/login", "198.51.100.4").await.0, 200);
}

#[tokio::test]
async fn a_trusted_network_is_never_blocked_by_a_ban() {
    let state = lazy_state().await;
    let settings = SecuritySettings {
        networks: vec![network("198.51.100.0/24", Zone::Trusted)],
        ..SecuritySettings::default()
    };
    install(&state, &settings, &[ban("198.51.100.1", BanScope::All)]);
    let base = start(state).await;

    assert_eq!(get_as(&base, "/acme/login", "198.51.100.1").await.0, 200);
}

fn platform_trusted_only() -> SecuritySettings {
    let mut settings = SecuritySettings {
        networks: vec![network("192.0.2.0/24", Zone::Trusted)],
        ..SecuritySettings::default()
    };
    settings.access.web_platform = Access::TrustedOnly;
    settings
}

#[tokio::test]
async fn trusted_only_platform_admits_trusted_and_refuses_others() {
    let state = lazy_state().await;
    install(&state, &platform_trusted_only(), &[]);
    let base = start(state).await;

    // Rete fidata e loopback entrano; gli altri no, il tenant resta aperto.
    assert_eq!(get_as(&base, "/platform/login", "192.0.2.9").await.0, 200);
    assert_eq!(get_as(&base, "/platform/login", "127.0.0.1").await.0, 200);
    assert_eq!(get_as(&base, "/setup", "192.0.2.9").await.0, 200);
    let (status, body) = get_as(&base, "/platform/login", "198.51.100.9").await;
    assert_eq!((status, body.as_str()), (403, NETWORK_FORBIDDEN));
    assert_eq!(get_as(&base, "/setup", "198.51.100.9").await.0, 403);
    assert_eq!(get_as(&base, "/acme/login", "198.51.100.9").await.0, 200);
}

#[tokio::test]
async fn platform_server_fns_count_as_platform() {
    let state = lazy_state().await;
    install(&state, &platform_trusted_only(), &[]);
    let base = start(state).await;

    assert_eq!(
        get_as(&base, "/api/platform_login", "198.51.100.9").await.0,
        403
    );
    assert_eq!(
        get_as(&base, "/api/platform_login", "192.0.2.9").await.0,
        200
    );
}

#[tokio::test]
async fn health_and_assets_stay_reachable_when_trusted_only() {
    let state = lazy_state().await;
    let mut settings = SecuritySettings {
        networks: vec![network("198.51.100.0/24", Zone::Blocked)],
        ..SecuritySettings::default()
    };
    settings.access.web_tenant = Access::TrustedOnly;
    settings.access.web_platform = Access::TrustedOnly;
    install(&state, &settings, &[ban("198.51.100.9", BanScope::All)]);
    let base = start(state).await;

    for path in [
        "/healthz",
        "/pkg/app.js",
        "/fonts/a.woff2",
        "/app_components/sonner.js",
        "/brand/logo.svg",
    ] {
        assert_eq!(get_as(&base, path, "198.51.100.9").await.0, 200, "{path}");
    }
    assert_eq!(get_as(&base, "/acme/login", "198.51.100.9").await.0, 403);
}

#[tokio::test]
async fn an_unreadable_xff_from_a_trusted_proxy_is_refused() {
    let base = start(lazy_state().await).await;

    // Anche con lo snapshot di default (tutti ammessi): client sconosciuto,
    // 403 e non il loopback del proxy.
    for header in ["unknown", "[2001:db8::1]:443", "203.0.113.7, unknown"] {
        let (status, body) = get_as(&base, "/acme/login", header).await;
        assert_eq!(
            (status, body.as_str()),
            (403, NETWORK_FORBIDDEN),
            "{header}"
        );
    }
    let response = reqwest::Client::new()
        .get(format!("{base}/acme/login"))
        .header(
            "X-Forwarded-For",
            reqwest::header::HeaderValue::from_bytes(b"\xff").unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 403);

    // Health e asset restano raggiungibili.
    assert_eq!(get_as(&base, "/healthz", "unknown").await.0, 200);
}

#[tokio::test]
async fn a_second_xff_line_cannot_hide_a_blocked_client() {
    let state = lazy_state().await;
    install(
        &state,
        &SecuritySettings::default(),
        &[ban("198.51.100.9", BanScope::Web)],
    );
    let base = start(state).await;

    // Il client scrive 203.0.113.7 e il proxy accoda l'IP vero in una
    // seconda riga: vale la seconda.
    let response = reqwest::Client::new()
        .get(format!("{base}/acme/login"))
        .header("X-Forwarded-For", "203.0.113.7")
        .header("X-Forwarded-For", "198.51.100.9")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 403);
}

#[tokio::test]
async fn snapshot_is_rebuilt_after_a_change() {
    let mongo = common::start().await;
    let state = state_on(&mongo.uri).await;
    let control = state.mongo.control();
    let base = start(state.clone()).await;

    rebuild_snapshot(&state).await.unwrap();
    assert_eq!(get_as(&base, "/acme/login", "198.51.100.9").await.0, 200);

    // Un blocco nuovo e una rete bloccata: la richiesta dopo la ricostruzione
    // li vede.
    insert_ban(&control, &ban("198.51.100.9", BanScope::Web))
        .await
        .unwrap();
    save_settings(
        &control,
        &SecuritySettings {
            networks: vec![network("203.0.113.0/24", Zone::Blocked)],
            ..SecuritySettings::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(get_as(&base, "/acme/login", "198.51.100.9").await.0, 200);

    rebuild_snapshot(&state).await.unwrap();
    assert_eq!(get_as(&base, "/acme/login", "198.51.100.9").await.0, 403);
    assert_eq!(get_as(&base, "/acme/login", "203.0.113.7").await.0, 403);
    assert_eq!(get_as(&base, "/acme/login", "198.51.100.10").await.0, 200);

    // Un blocco SIP non tocca l'HTTP.
    insert_ban(&control, &ban("198.51.100.10", BanScope::Sip))
        .await
        .unwrap();
    rebuild_snapshot(&state).await.unwrap();
    assert_eq!(get_as(&base, "/acme/login", "198.51.100.10").await.0, 200);
}

/// Il listener HTTP di `direct_tls` serve `provisioning::plain_app`, che
/// monta il firewall: un IP bloccato riceve il 403 generico anche lì,
/// prima della rotta del provisioning. Lo strato di `ClientAddr` è quello
/// di `run_with_plain` sul listener HTTP (nessun proxy fidato, schema
/// `Http`); il peer è scritto a mano, come lo scrive `ConnectInfo`.
#[tokio::test]
async fn a_blocked_ip_is_refused_on_the_http_listener_too() {
    use axum::body::{Body, to_bytes};
    use axum::extract::ConnectInfo;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let state = lazy_state().await;
    install(
        &state,
        &SecuritySettings::default(),
        &[ban("198.51.100.1", BanScope::Web)],
    );
    let app = yggdrasil_server::provisioning::plain_app(state).layer(
        middleware::from_fn_with_state(Arc::new(ClientInfoConfig::default()), client_addr_layer),
    );
    let mut request = Request::builder()
        .uri("/_prov/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA/805ec0aa1601.cfg")
        .body(Body::empty())
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "198.51.100.1:40000".parse::<SocketAddr>().unwrap(),
    ));
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(&body[..], NETWORK_FORBIDDEN.as_bytes());
}

/// Con «solo fidate» sul web del tenant i file del telefono nel browser
/// restano raggiungibili da un IP non fidato (codice libero e strato nostro),
/// le pagine del tenant no.
#[tokio::test]
async fn webphone_reachable_trusted_only() {
    let state = lazy_state().await;
    let mut settings = SecuritySettings {
        networks: vec![network("192.0.2.0/24", Zone::Trusted)],
        ..SecuritySettings::default()
    };
    settings.access.web_tenant = Access::TrustedOnly;
    install(&state, &settings, &[]);
    let base = start(state).await;

    assert_eq!(
        get_as(&base, "/webphone/jssip-3.10.10.min.js", "198.51.100.9")
            .await
            .0,
        200
    );
    assert_eq!(get_as(&base, "/acme/login", "198.51.100.9").await.0, 403);
    assert_eq!(get_as(&base, "/acme/login", "192.0.2.9").await.0, 200);
}
