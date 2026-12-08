//! Blocchi, recidive, scadenza, risoluzione dei trunk e segnalazione dei
//! login falliti. Con MongoDB: uno alla volta, sotto `flock`.

use crate::common;

use axum::Router;
use axum::http::{StatusCode, header};
use axum::routing::post;
use mongodb::bson::DateTime;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_auth::platform_admin::create_platform_admin;
use yggdrasil_auth::user::create_user;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::login::tenant_login;
use yggdrasil_server::platform_auth::platform_login;
use yggdrasil_server::security::acl_refresh::run_acl_refresh;
use yggdrasil_server::security::trunk_dns::refresh_trunk_ips;
use yggdrasil_server::security::{
    Observation, Outcome, SecEvent, SecEventKind, apply_ban, lift_ban, rebuild_snapshot,
    run_ban_expiry,
};
use yggdrasil_server::{AppState, ClientAddr, mount_with_tenant_prefix, resolve_tenant, ui};
use yggdrasil_telephony::config_gen::ResolvedHosts;
use yggdrasil_telephony::security::{
    Ban, BanRule, BanScope, Cidr, NetworkEntry, SecuritySettings, Zone, active_bans, insert_ban,
    save_settings,
};

const PASSWORD: &str = "password123";

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

struct Fixture {
    _mongo: common::TestMongo,
    state: AppState,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn pjsip(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("pjsip.conf")).unwrap_or_default()
    }
}

fn state_for(
    ctx: yggdrasil_db::MongoContext,
    config: &Path,
    security: yggdrasil_server::security::SecurityShared,
) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security,
        backup: Default::default(),
        asterisk_config_dir: config.to_path_buf(),
        asterisk_data_dir: config.to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    }
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let state = state_for(ctx, dir.path(), Default::default());
    Fixture {
        _mongo: mongo,
        state,
        dir,
    }
}

fn millis(date: DateTime) -> i64 {
    date.timestamp_millis()
}

async fn ban_web(state: &AppState, address: &str, now: DateTime) -> Ban {
    apply_ban(
        state,
        ip(address),
        BanRule::WebLogin,
        BanScope::Web,
        None,
        None,
        now,
    )
    .await
    .unwrap()
    .expect("blocco creato")
}

fn after(date: DateTime, seconds: i64) -> DateTime {
    DateTime::from_millis(millis(date) + seconds * 1000)
}

// ------------------------------------------------------- recidive ----

#[tokio::test]
async fn recidive_doubles_within_memory_and_resets_after() {
    let fx = fixture().await;
    let state = &fx.state;
    let start = DateTime::now();

    let first = ban_web(state, "198.51.100.20", start).await;
    assert_eq!(first.recidive, 0);
    assert_eq!(millis(first.end) - millis(first.start), 3_600_000);
    assert!(
        state
            .security
            .snapshot()
            .web_bans
            .contains(&ip("198.51.100.20"))
    );

    // Riblocco entro 24 ore dalla fine del precedente: la durata raddoppia.
    let second = ban_web(state, "198.51.100.20", after(first.end, 60)).await;
    assert_eq!(second.recidive, 1);
    assert_eq!(millis(second.end) - millis(second.start), 7_200_000);

    // Dopo più di 24 ore dalla fine del precedente: si riparte da 0.
    let third = ban_web(state, "198.51.100.20", after(second.end, 86_400 + 60)).await;
    assert_eq!(third.recidive, 0);
    assert_eq!(millis(third.end) - millis(third.start), 3_600_000);

    // La recidiva è per ambito: lo stesso IP con ambito `sip` riparte da 0.
    let sip = apply_ban(
        state,
        ip("198.51.100.20"),
        BanRule::SipPassword,
        BanScope::Sip,
        None,
        None,
        after(second.end, 60),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(sip.recidive, 0);
}

/// Un blocco manuale su un IP con un blocco attivo nello stesso ambito non
/// crea una seconda riga: aggiorna fine e regola di quello attivo.
#[tokio::test]
async fn manual_ban_updates_the_active_ban_instead_of_duplicating() {
    let fx = fixture().await;
    let state = &fx.state;
    let now = DateTime::now();
    let auto = ban_web(state, "198.51.100.30", now).await;
    assert_eq!(auto.rule, BanRule::WebLogin);

    let manual = apply_ban(
        state,
        ip("198.51.100.30"),
        BanRule::Manual,
        BanScope::Web,
        Some(7200),
        Some("root".to_string()),
        after(now, 10),
    )
    .await
    .unwrap()
    .expect("blocco aggiornato");
    assert_eq!(manual.id, auto.id);
    assert_eq!(manual.rule, BanRule::Manual);
    assert_eq!(manual.by.as_deref(), Some("root"));
    assert_eq!(millis(manual.end), millis(after(now, 10 + 7200)));

    let active = active_bans(&state.mongo.control(), now).await.unwrap();
    assert_eq!(active.len(), 1, "{active:?}");
    assert_eq!(active[0].id, auto.id);
    assert_eq!(active[0].rule, BanRule::Manual);
    assert_eq!(millis(active[0].end), millis(manual.end));
    assert!(
        state
            .security
            .snapshot()
            .web_bans
            .contains(&ip("198.51.100.30"))
    );

    // Un altro ambito resta un blocco a parte.
    apply_ban(
        state,
        ip("198.51.100.30"),
        BanRule::Manual,
        BanScope::Sip,
        Some(3600),
        Some("root".to_string()),
        after(now, 20),
    )
    .await
    .unwrap()
    .unwrap();
    let active = active_bans(&state.mongo.control(), now).await.unwrap();
    assert_eq!(active.len(), 2, "{active:?}");
}

#[tokio::test]
async fn ban_duration_is_capped_at_max() {
    let fx = fixture().await;
    let state = &fx.state;
    save_settings(
        &state.mongo.control(),
        &SecuritySettings {
            ban_base_s: 3600,
            ban_max_s: 7200,
            ..SecuritySettings::default()
        },
    )
    .await
    .unwrap();

    let mut now = DateTime::now();
    let mut lengths = Vec::new();
    for _ in 0..4 {
        let ban = ban_web(state, "198.51.100.21", now).await;
        lengths.push((millis(ban.end) - millis(ban.start)) / 1000);
        now = after(ban.end, 10);
    }
    assert_eq!(lengths, [3600, 7200, 7200, 7200]);
}

// ----------------------------------------------------------- trunk ----

#[tokio::test]
async fn trunk_ip_is_never_banned_and_existing_auto_ban_is_lifted() {
    let fx = fixture().await;
    let state = &fx.state;
    let now = DateTime::now();

    // Un blocco automatico (SIP) e uno manuale già attivi sull'IP del trunk.
    let auto = apply_ban(
        state,
        ip("203.0.113.40"),
        BanRule::SipScan,
        BanScope::Sip,
        None,
        None,
        now,
    )
    .await
    .unwrap()
    .unwrap();
    let manual = apply_ban(
        state,
        ip("203.0.113.40"),
        BanRule::Manual,
        BanScope::Web,
        Some(600),
        Some("admin".to_string()),
        now,
    )
    .await
    .unwrap()
    .unwrap();

    // Il DNS dice che 203.0.113.40 è un host di trunk.
    let resolved = ResolvedHosts {
        ips: [ip("203.0.113.40")].into_iter().collect(),
        unresolved: vec!["manca.example.net".to_string()],
    };
    assert!(
        refresh_trunk_ips(state, resolved.clone(), true)
            .await
            .unwrap()
    );

    let runtime = state.security.runtime();
    assert_eq!(runtime.trunk_ips, [ip("203.0.113.40")]);
    assert_eq!(runtime.unresolved_trunks, ["manca.example.net"]);
    let active = active_bans(&state.mongo.control(), DateTime::now())
        .await
        .unwrap();
    let ids: Vec<_> = active.iter().map(|ban| ban.id).collect();
    assert!(!ids.contains(&auto.id), "il blocco automatico va tolto");
    assert!(ids.contains(&manual.id), "il blocco manuale resta");

    // Nuovi blocchi sull'IP del trunk non si creano.
    let none = apply_ban(
        state,
        ip("203.0.113.40"),
        BanRule::SipPassword,
        BanScope::Sip,
        None,
        None,
        DateTime::now(),
    )
    .await
    .unwrap();
    assert!(none.is_none());

    // Lo stesso risultato non cambia nulla e non chiede altro.
    assert!(!refresh_trunk_ips(state, resolved, true).await.unwrap());
}

#[tokio::test]
async fn trusted_networks_and_loopback_are_never_banned() {
    let fx = fixture().await;
    let state = &fx.state;
    save_settings(
        &state.mongo.control(),
        &SecuritySettings {
            networks: vec![NetworkEntry {
                network: Cidr::parse("192.0.2.0/24").unwrap(),
                zone: Zone::Trusted,
                note: None,
            }],
            ..SecuritySettings::default()
        },
    )
    .await
    .unwrap();
    for address in ["192.0.2.77", "127.0.0.1", "::1"] {
        let result = apply_ban(
            state,
            ip(address),
            BanRule::WebLogin,
            BanScope::Web,
            None,
            None,
            DateTime::now(),
        )
        .await
        .unwrap();
        assert!(result.is_none(), "{address}");
    }
}

// --------------------------------------------------------- riavvio ----

#[tokio::test]
async fn bans_survive_restart_and_expired_ones_are_skipped() {
    let fx = fixture().await;
    let control = fx.state.mongo.control();
    let now = DateTime::now();
    let make = |address: &str, start: i64, end: i64| Ban {
        id: mongodb::bson::oid::ObjectId::new(),
        ip: address.to_string(),
        rule: BanRule::Manual,
        scope: BanScope::All,
        start: after(now, start),
        end: after(now, end),
        purge_at: after(now, end + 86_400),
        recidive: 0,
        by: Some("admin".to_string()),
    };
    insert_ban(&control, &make("198.51.100.30", -60, 3600))
        .await
        .unwrap();
    insert_ban(&control, &make("198.51.100.31", -7200, -3600))
        .await
        .unwrap();

    // «Riavvio»: uno stato nuovo, con un'istantanea vuota, sullo stesso DB.
    let ctx = yggdrasil_db::MongoContext::connect(&fx._mongo.uri)
        .await
        .unwrap();
    let restarted = state_for(ctx, fx.dir.path(), Default::default());
    assert!(restarted.security.snapshot().web_bans.is_empty());
    rebuild_snapshot(&restarted).await.unwrap();

    let snapshot = restarted.security.snapshot();
    assert!(snapshot.web_bans.contains(&ip("198.51.100.30")));
    assert!(!snapshot.web_bans.contains(&ip("198.51.100.31")));

    // L'ACL generata all'avvio contiene solo il blocco attivo.
    yggdrasil_telephony::config_gen::generate_config(
        &restarted.mongo,
        fx.dir.path(),
        fx.dir.path(),
    )
    .await
    .unwrap();
    let pjsip = fx.pjsip();
    assert!(pjsip.contains("deny = 198.51.100.30/32"), "{pjsip}");
    assert!(!pjsip.contains("198.51.100.31"), "{pjsip}");
}

#[tokio::test]
async fn expiry_reopens_access_and_regenerates() {
    let fx = fixture().await;
    let state = fx.state.clone();
    let cancel = state.shutdown.clone();
    let refresh = tokio::spawn(run_acl_refresh(state.clone(), cancel.clone()));
    let expiry = tokio::spawn(run_ban_expiry(state.clone(), cancel.clone()));

    // Un blocco `tutti` di 2 secondi: web e SIP.
    let ban = apply_ban(
        &state,
        ip("198.51.100.32"),
        BanRule::Manual,
        BanScope::All,
        Some(2),
        Some("admin".to_string()),
        DateTime::now(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        state
            .security
            .snapshot()
            .web_bans
            .contains(&ip("198.51.100.32"))
    );
    wait_until("ACL con il blocco", || {
        fx.pjsip().contains("deny = 198.51.100.32/32")
    })
    .await;

    wait_until("blocco scaduto", || {
        !state.security.snapshot().web_bans.contains(&ban_ip(&ban))
    })
    .await;
    wait_until("ACL rigenerata senza il blocco", || {
        !fx.pjsip().contains("198.51.100.32")
    })
    .await;

    // Un blocco tolto a mano riapre l'accesso senza aspettare la fine.
    let manual = apply_ban(
        &state,
        ip("198.51.100.33"),
        BanRule::Manual,
        BanScope::Web,
        Some(3600),
        Some("admin".to_string()),
        DateTime::now(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        state
            .security
            .snapshot()
            .web_bans
            .contains(&ip("198.51.100.33"))
    );
    assert!(lift_ban(&state, manual.id).await.unwrap().is_some());
    assert!(
        !state
            .security
            .snapshot()
            .web_bans
            .contains(&ip("198.51.100.33"))
    );
    assert!(lift_ban(&state, manual.id).await.unwrap().is_none());

    cancel.cancel();
    refresh.await.unwrap();
    expiry.await.unwrap();
}

fn ban_ip(ban: &Ban) -> IpAddr {
    ban.ip.parse().unwrap()
}

#[tokio::test]
async fn a_ban_left_out_of_the_snapshot_is_applied_by_the_expiry_task() {
    // Blocco nel DB ma istantanea non ricostruita (come dopo un errore di
    // `rebuild_snapshot` in `apply_ban`): con il flag «sporco» la scadenza
    // la ricostruisce, e il blocco web si applica senza aspettare un'uscita.
    let fx = fixture().await;
    let state = fx.state.clone();
    let cancel = state.shutdown.clone();
    let now = DateTime::now();
    insert_ban(
        &state.mongo.control(),
        &Ban {
            id: mongodb::bson::oid::ObjectId::new(),
            ip: "198.51.100.34".to_string(),
            rule: BanRule::Manual,
            scope: BanScope::Web,
            start: now,
            end: after(now, 3600),
            purge_at: after(now, 3600 + 86_400),
            recidive: 0,
            by: Some("admin".to_string()),
        },
    )
    .await
    .unwrap();
    assert!(
        !state
            .security
            .snapshot()
            .web_bans
            .contains(&ip("198.51.100.34"))
    );
    state
        .security
        .snapshot_dirty
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let expiry = tokio::spawn(run_ban_expiry(state.clone(), cancel.clone()));
    state.security.ban_wake.notify_one();
    wait_until("blocco web nell'istantanea", || {
        state
            .security
            .snapshot()
            .web_bans
            .contains(&ip("198.51.100.34"))
    })
    .await;
    assert!(
        !state
            .security
            .snapshot_dirty
            .load(std::sync::atomic::Ordering::SeqCst)
    );
    cancel.cancel();
    expiry.await.unwrap();
}

async fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    for _ in 0..150 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("condizione non raggiunta entro 15 s: {what}");
}

// ---------------------------------------------------- login falliti ----

async fn login_fixture() -> Fixture {
    let fx = fixture().await;
    let state = &fx.state;
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_user(&db, "Mario Rossi", "mrossi", None, PASSWORD)
        .await
        .unwrap();
    create_platform_admin(
        &state.mongo.control(),
        "Amministratore",
        "root",
        None,
        PASSWORD,
    )
    .await
    .unwrap();
    fx
}

fn rest_router(state: AppState) -> Router {
    let tenant = mount_with_tenant_prefix(Router::new().route("/login", post(tenant_login))).layer(
        axum::middleware::from_fn_with_state(state.clone(), resolve_tenant),
    );
    Router::new()
        .merge(tenant)
        .route("/platform/login", post(platform_login))
        .with_state(state)
}

fn form_request(
    path: &str,
    body: &str,
    client: Option<&str>,
) -> axum::http::Request<axum::body::Body> {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ACCEPT, "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    if let Some(client) = client {
        request.extensions_mut().insert(ClientAddr(ip(client)));
    }
    request
}

async fn status_of(router: Router, request: axum::http::Request<axum::body::Body>) -> StatusCode {
    router.oneshot(request).await.unwrap().status()
}

/// Eventi web del rilevatore per `address`.
fn web_events(state: &AppState, address: &str) -> usize {
    state
        .security
        .recent_events()
        .iter()
        .filter(|row| row.source == "web" && row.ip == ip(address))
        .count()
}

async fn wait_for_web_events(state: &AppState, address: &str, expected: usize) {
    for _ in 0..100 {
        if web_events(state, address) >= expected {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(web_events(state, address), expected);
}

#[tokio::test]
async fn failed_logins_are_reported_with_the_client_ip() {
    let fx = login_fixture().await;
    let state = &fx.state;
    let client = "198.51.100.77";
    let rest = || rest_router(state.clone());
    let server_fn = |path: &str, body: &str| {
        let request = form_request(path, body, Some(client));
        let router = ui::router(state.clone());
        async move { status_of(router, request).await }
    };

    // Form dei tenant e della piattaforma (handler POST).
    let wrong_tenant = form_request(
        "/acme/login",
        "username=mrossi&password=sbagliata",
        Some(client),
    );
    assert_eq!(
        status_of(rest(), wrong_tenant).await,
        StatusCode::UNAUTHORIZED
    );
    wait_for_web_events(state, client, 1).await;
    let wrong_platform = form_request(
        "/platform/login",
        "username=root&password=sbagliata",
        Some(client),
    );
    assert_eq!(
        status_of(rest(), wrong_platform).await,
        StatusCode::UNAUTHORIZED
    );
    wait_for_web_events(state, client, 2).await;

    // Server function della UI: tenant, piattaforma e tenant inesistente.
    assert_eq!(
        server_fn(
            "/api/tenant_login",
            "tenant=acme&username=mrossi&password=sbagliata"
        )
        .await,
        StatusCode::UNAUTHORIZED
    );
    wait_for_web_events(state, client, 3).await;
    assert_eq!(
        server_fn("/api/platform_login", "username=root&password=sbagliata").await,
        StatusCode::UNAUTHORIZED
    );
    wait_for_web_events(state, client, 4).await;
    assert_eq!(
        server_fn(
            "/api/tenant_login",
            "tenant=nessuno&username=mrossi&password=sbagliata"
        )
        .await,
        StatusCode::UNAUTHORIZED
    );
    wait_for_web_events(state, client, 5).await;

    // Il login giusto non conta, e senza `ClientAddr` non c'è nessun IP.
    let right = form_request(
        "/acme/login",
        "username=mrossi&password=password123",
        Some(client),
    );
    assert_eq!(status_of(rest(), right).await, StatusCode::OK);
    let anonymous = form_request("/acme/login", "username=mrossi&password=sbagliata", None);
    assert_eq!(status_of(rest(), anonymous).await, StatusCode::UNAUTHORIZED);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(state.security.recent_events().len(), 5);
}

#[tokio::test]
async fn ten_failed_web_logins_ban_the_ip_for_web_only() {
    let fx = login_fixture().await;
    let state = &fx.state;
    let client = "198.51.100.78";
    for attempt in 1..=10 {
        let request = form_request(
            "/acme/login",
            "username=mrossi&password=sbagliata",
            Some(client),
        );
        assert_eq!(
            status_of(rest_router(state.clone()), request).await,
            StatusCode::UNAUTHORIZED
        );
        wait_for_web_events(state, client, attempt).await;
    }
    let ban_client = ip(client);
    for _ in 0..100 {
        if state.security.snapshot().web_bans.contains(&ban_client) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(state.security.snapshot().web_bans.contains(&ban_client));
    let active = active_bans(&state.mongo.control(), DateTime::now())
        .await
        .unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].rule, BanRule::WebLogin);
    assert_eq!(active[0].scope, BanScope::Web);
}

#[tokio::test]
async fn sip_events_ban_through_the_same_path() {
    let fx = fixture().await;
    let state = &fx.state;
    let address = ip("198.51.100.79");
    // Gli eventi del log arrivano al rilevatore come `Observation::Sip`.
    let event = |kind| SecEvent {
        kind,
        ip: address,
        account_hash: 7,
    };
    for _ in 0..5 {
        yggdrasil_server::security::runner::handle_observation(
            state,
            Observation::Sip(event(SecEventKind::BadPassword)),
        )
        .await;
    }
    let active = active_bans(&state.mongo.control(), DateTime::now())
        .await
        .unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].rule, BanRule::SipPassword);
    assert_eq!(active[0].scope, BanScope::Sip);
    // L'ambito SIP non tocca il firewall HTTP.
    assert!(!state.security.snapshot().web_bans.contains(&address));
    let outcome = state.security.recent_events();
    assert!(matches!(
        outcome[0].outcome,
        Outcome::Ban {
            rule: BanRule::SipPassword,
            scope: BanScope::Sip
        }
    ));
}

#[tokio::test]
async fn tui_login_failures_are_not_counted() {
    use tokio::net::UnixStream;
    use yggdrasil_tui::{
        ClientMsg, LogPaths, PROTOCOL_VERSION, ServerMsg, ServiceMode, read_frame, write_frame,
    };

    let fx = login_fixture().await;
    let state = fx.state.clone();
    let socket = fx.dir.path().join("tui.sock");
    let logs = LogPaths {
        yggdrasil: fx.dir.path().join("yggdrasil.log"),
        asterisk: fx.dir.path().join("asterisk.log"),
    };
    let stop = tokio_util::sync::CancellationToken::new();
    let token = stop.clone();
    let server = tokio::spawn(yggdrasil_server::tui_channel::serve_local_channel(
        socket.clone(),
        state.clone(),
        ServiceMode::Normal,
        logs,
        async move { token.cancelled().await },
    ));
    let stream = loop {
        match UnixStream::connect(&socket).await {
            Ok(stream) => break stream,
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    };
    let (read, mut write) = stream.into_split();
    let mut read = tokio::io::BufReader::new(read);
    write_frame(
        &mut write,
        &ClientMsg::Hello {
            version: PROTOCOL_VERSION,
        },
    )
    .await
    .unwrap();
    let hello: Option<ServerMsg> = read_frame(&mut read).await.unwrap();
    assert!(matches!(hello, Some(ServerMsg::Hello { .. })), "{hello:?}");

    for (tenant, username) in [
        (None, "root"),
        (Some("acme"), "mrossi"),
        (Some("nessuno"), "x"),
    ] {
        for _ in 0..12 {
            write_frame(
                &mut write,
                &ClientMsg::Login {
                    tenant: tenant.map(str::to_string),
                    username: username.to_string(),
                    password: "sbagliata".to_string(),
                },
            )
            .await
            .unwrap();
            let reply: Option<ServerMsg> = read_frame(&mut read).await.unwrap();
            assert!(
                matches!(reply, Some(ServerMsg::LoginFailed { .. })),
                "{reply:?}"
            );
        }
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(state.security.recent_events().is_empty());
    assert!(
        active_bans(&state.mongo.control(), DateTime::now())
            .await
            .unwrap()
            .is_empty()
    );
    stop.cancel();
    server.await.unwrap();
}

#[tokio::test]
async fn ban_reloads_through_apply_ban_are_at_least_5s_apart() {
    let fx = fixture().await;
    let state = fx.state.clone();
    let cancel = state.shutdown.clone();
    let refresh = tokio::spawn(run_acl_refresh(state.clone(), cancel.clone()));
    let sip_ban = |address: &'static str| {
        let state = state.clone();
        async move {
            apply_ban(
                &state,
                ip(address),
                BanRule::SipScan,
                BanScope::Sip,
                None,
                None,
                DateTime::now(),
            )
            .await
            .unwrap()
            .unwrap();
        }
    };

    // Il primo reload parte subito.
    sip_ban("198.51.100.41").await;
    wait_until("primo reload", || fx.pjsip().contains("198.51.100.41")).await;
    let first = std::time::Instant::now();

    // Due blocchi subito dopo: nessun reload prima di 5 s, poi uno solo
    // per tutti e due.
    sip_ban("198.51.100.42").await;
    sip_ban("198.51.100.43").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        !fx.pjsip().contains("198.51.100.42"),
        "reload troppo presto"
    );
    wait_until("secondo reload", || fx.pjsip().contains("198.51.100.43")).await;
    assert!(first.elapsed() >= Duration::from_secs(4));
    assert!(fx.pjsip().contains("198.51.100.42"));

    cancel.cancel();
    refresh.await.unwrap();
}
