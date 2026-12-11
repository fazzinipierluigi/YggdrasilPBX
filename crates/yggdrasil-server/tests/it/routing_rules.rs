//! API v1 delle regole delle rotte (`…/rules` e `…/rules/order` delle rotte
//! in entrata e in uscita, modulo `Routes`) e di listino e limite di canali
//! dei trunk (`…/tariff` e `max_channels` del `PATCH`, modulo `Trunks`): validazione con i messaggi del dominio, riordino che non
//! mescola mai due elenchi, rigenerazione a ogni scrittura, isolamento fra
//! tenant. Stesso stile di `tests/classes.rs`.

use crate::common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, PermissionDeclaration, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_telephony::route::{Destination, DestinationKind, NOT_A_PERMUTATION, TrunkGroup};

const JSON: &str = "application/json";

async fn state(mongo: &common::TestMongo, config_dir: &std::path::Path) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(
            yggdrasil_db::MongoContext::connect(&mongo.uri)
                .await
                .unwrap(),
        ),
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
        asterisk_config_dir: config_dir.to_path_buf(),
        asterisk_data_dir: config_dir.to_path_buf(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    }
}

async fn setup_tenant(state: &AppState, tenant: &str, user_id: &str, grants: Vec<GrantEntry>) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: tenant.to_string(),
            display_name: tenant.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(tenant).unwrap();
    let db = state.mongo.tenant(&slug);
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    add_user(state, tenant, user_id, grants).await;
}

/// Utente con un ruolo suo, con i permessi indicati.
async fn add_user(state: &AppState, tenant: &str, user_id: &str, grants: Vec<GrantEntry>) {
    let slug = TenantSlug::parse(tenant).unwrap();
    let db = state.mongo.tenant(&slug);
    let role = format!("role-{user_id}");
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: role.clone(),
            name: role.clone(),
            description: None,
            priority: 10,
            is_system: false,
            grants,
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, user_id, vec![role])
        .await
        .unwrap();
}

fn grant(module: Module, level: Level) -> GrantEntry {
    GrantEntry { module, level }
}

async fn login_session_cookie(state: &AppState, tenant: &str, user_id: &str) -> String {
    let slug = TenantSlug::parse(tenant).unwrap();
    common::ensure_user(&state.mongo.tenant(&slug), user_id).await;
    let session = yggdrasil_auth::session::create_session(
        &state.mongo.tenant(&slug),
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone()).add(
        axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            yggdrasil_auth::session::session_cookie_value(&slug, &session.token),
        ),
    );
    use axum::response::IntoResponse;
    jar.into_response()
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn app(state: AppState) -> Router {
    yggdrasil_server::api_v1::router(state)
}

/// Richiesta con il corpo facoltativo e il suo tipo (`JSON`).
async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    body: Option<(&str, &str)>,
) -> (StatusCode, String) {
    let mut request = axum::http::Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        request = request.header(axum::http::header::COOKIE, cookie);
    }
    let request = match body {
        Some((content_type, body)) => request
            .header(axum::http::header::CONTENT_TYPE, content_type)
            .body(axum::body::Body::from(body.to_string())),
        None => request.body(axum::body::Body::empty()),
    }
    .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).to_string())
}

fn json(body: &str) -> serde_json::Value {
    serde_json::from_str(body).unwrap_or(serde_json::Value::Null)
}

async fn reload_notified(state: &AppState) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(200),
        state.asterisk_reload.notified(),
    )
    .await
    .is_ok()
}

/// Trunk `a` e `b`, interni 201–203, orari `Ufficio` e `Sera`, rotta in
/// entrata `entrata` (→ 201) e in uscita `uscita` (→ `[a]`).
async fn fixture(db: &mongodb::Database, tenant: &str) {
    use yggdrasil_telephony::schedule::{ScheduleRule, create_schedule};
    for name in ["a", "b"] {
        yggdrasil_telephony::trunk::create_trunk(
            db,
            name,
            name,
            &format!("sip.{name}.{tenant}.test"),
            5060,
            "u",
            "p",
        )
        .await
        .unwrap();
    }
    for number in ["201", "202", "203"] {
        yggdrasil_telephony::extension::create_extension(db, number, number, tenant)
            .await
            .unwrap();
    }
    for name in ["Ufficio", "Sera"] {
        create_schedule(db, name, None, &[ScheduleRule::default()])
            .await
            .unwrap();
    }
    yggdrasil_telephony::route::create_inbound_route(
        db,
        "entrata",
        "a",
        "any",
        &Destination {
            kind: DestinationKind::Extension,
            number: "201".to_string(),
            priority: None,
            greeting: None,
        },
    )
    .await
    .unwrap();
    yggdrasil_telephony::route::create_outbound_route(
        db,
        "uscita",
        10,
        "_0X.",
        0,
        "",
        &TrunkGroup::single("a"),
        None,
    )
    .await
    .unwrap();
}

fn inbound_rule(schedule: &str, number: &str) -> serde_json::Value {
    serde_json::json!({
        "schedule": schedule,
        "destination": {"kind": "extension", "number": number},
    })
}

fn outbound_rule(prefix: &str, trunks: &[&str], strategy: &str) -> serde_json::Value {
    serde_json::json!({
        "conditions": {"prefixes": [prefix]},
        "group": {"trunks": trunks, "strategy": strategy},
    })
}

fn rules(rules: &[serde_json::Value]) -> String {
    serde_json::json!({ "rules": rules }).to_string()
}

#[tokio::test]
async fn inbound_rules_are_set_and_validated() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-1",
        vec![grant(Module::Routes, Level::Scrittura)],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    fixture(&db, "acme").await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());
    let put = |uri: &'static str, body: String| {
        let router = router.clone();
        let cookie = cookie.clone();
        async move { send(&router, "PUT", uri, Some(&cookie), Some((JSON, &body))).await }
    };

    let set = vec![inbound_rule("Ufficio", "202"), inbound_rule("Sera", "203")];
    let (status, body) = put("/api/v1/inbound-routes/entrata/rules", rules(&set)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(reload_notified(&state).await, "le regole rigenerano");
    let (_, body) = send(
        &router,
        "GET",
        "/api/v1/inbound-routes/entrata",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(json(&body)["rules"], serde_json::json!(set), "{body}");
    assert_eq!(json(&body)["destination"]["number"], "201", "{body}");

    let (status, body) = put(
        "/api/v1/inbound-routes/entrata/rules",
        rules(&[inbound_rule("Manca", "202")]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("l'orario 'Manca' non esiste"), "{body}");
    let (status, body) = put(
        "/api/v1/inbound-routes/entrata/rules",
        rules(&[inbound_rule("Ufficio", "299")]),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("l'interno '299' non esiste"), "{body}");
    let too_many: Vec<_> = (0..101).map(|_| inbound_rule("Ufficio", "202")).collect();
    let (status, body) = put("/api/v1/inbound-routes/entrata/rules", rules(&too_many)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("al massimo 100"), "{body}");
    let (status, _) = put("/api/v1/inbound-routes/manca/rules", rules(&[])).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = put("/api/v1/inbound-routes/manca/rules/order", rules(&[])).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Le regole salvate non sono cambiate.
    let (_, body) = send(
        &router,
        "GET",
        "/api/v1/inbound-routes",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(
        json(&body)["items"][0]["rules"],
        serde_json::json!(set),
        "{body}"
    );
}

#[tokio::test]
async fn outbound_rules_are_set_and_validated() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-1",
        vec![grant(Module::Routes, Level::Scrittura)],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    fixture(&db, "acme").await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());
    let put = |body: String| {
        let router = router.clone();
        let cookie = cookie.clone();
        async move {
            send(
                &router,
                "PUT",
                "/api/v1/outbound-routes/uscita/rules",
                Some(&cookie),
                Some((JSON, &body)),
            )
            .await
        }
    };

    let set = vec![
        serde_json::json!({
            "conditions": {
                "schedule": "Ufficio",
                "classes": [],
                "extensions": ["201"],
                "prefixes": ["3"],
            },
            "group": {"trunks": ["b", "a"], "strategy": "cost"},
        }),
        outbound_rule("00", &["a"], "ordered"),
    ];
    let (status, body) = put(rules(&set)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(reload_notified(&state).await, "le regole rigenerano");
    let (_, body) = send(
        &router,
        "GET",
        "/api/v1/outbound-routes/uscita",
        Some(&cookie),
        None,
    )
    .await;
    let route = json(&body);
    assert_eq!(route["rules"][0]["group"]["strategy"], "cost", "{body}");
    assert_eq!(
        route["rules"][0]["conditions"]["prefixes"],
        serde_json::json!(["3"])
    );
    assert_eq!(
        route["rules"][1]["conditions"]["prefixes"],
        serde_json::json!(["00"])
    );
    assert_eq!(
        route["fallback"],
        serde_json::json!({"trunks": ["a"], "strategy": "ordered"})
    );
    assert_eq!(route["trunk"], "a", "il campo di prima resta");

    for (bad, message) in [
        (outbound_rule("3a", &["a"], "ordered"), "solo cifre"),
        (
            outbound_rule("3", &["manca"], "ordered"),
            "il trunk 'manca' non esiste",
        ),
        (outbound_rule("3", &[], "ordered"), "almeno un trunk"),
        (outbound_rule("3", &["a", "a"], "ordered"), "ripetuto"),
    ] {
        let (status, body) = put(rules(&[bad])).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{message}: {body}"
        );
        assert!(body.contains(message), "{message}: {body}");
    }
    let (status, body) =
        put(r#"{"rules": [{"group": {"trunks": ["a"], "strategy": "a caso"}}]}"#.to_string()).await;
    assert!(status.is_client_error(), "{status}: {body}");
    let (status, _) = send(
        &router,
        "PUT",
        "/api/v1/outbound-routes/manca/rules",
        Some(&cookie),
        Some((JSON, &rules(&[]))),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn reorder_needs_exactly_the_saved_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-1",
        vec![grant(Module::Routes, Level::Scrittura)],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    fixture(&db, "acme").await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let r1 = inbound_rule("Ufficio", "201");
    let r2 = inbound_rule("Sera", "202");
    let r3 = inbound_rule("Ufficio", "203");
    let (status, _) = send(
        &router,
        "PUT",
        "/api/v1/inbound-routes/entrata/rules",
        Some(&cookie),
        Some((JSON, &rules(&[r1.clone(), r2.clone(), r3.clone()]))),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(reload_notified(&state).await);

    let order = [r3.clone(), r1.clone(), r2.clone()];
    let (status, body) = send(
        &router,
        "PUT",
        "/api/v1/inbound-routes/entrata/rules/order",
        Some(&cookie),
        Some((JSON, &rules(&order))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(reload_notified(&state).await, "il riordino rigenera");
    let (_, body) = send(
        &router,
        "GET",
        "/api/v1/inbound-routes/entrata",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(json(&body)["rules"], serde_json::json!(order));

    // Incompleto, con una regola in più o con una regola diversa: 422.
    for wrong in [
        vec![r3.clone(), r1.clone()],
        vec![r3.clone(), r1.clone(), r2.clone(), r2.clone()],
        vec![r3.clone(), r1.clone(), inbound_rule("Sera", "203")],
    ] {
        let (status, body) = send(
            &router,
            "PUT",
            "/api/v1/inbound-routes/entrata/rules/order",
            Some(&cookie),
            Some((JSON, &rules(&wrong))),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(json(&body)["error"]["message"], NOT_A_PERMUTATION);
    }

    let o1 = outbound_rule("3", &["a"], "ordered");
    let o2 = outbound_rule("00", &["b"], "ordered");
    let (status, _) = send(
        &router,
        "PUT",
        "/api/v1/outbound-routes/uscita/rules",
        Some(&cookie),
        Some((JSON, &rules(&[o1.clone(), o2.clone()]))),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = send(
        &router,
        "PUT",
        "/api/v1/outbound-routes/uscita/rules/order",
        Some(&cookie),
        Some((JSON, &rules(std::slice::from_ref(&o2)))),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(json(&body)["error"]["message"], NOT_A_PERMUTATION);
    let (status, body) = send(
        &router,
        "PUT",
        "/api/v1/outbound-routes/uscita/rules/order",
        Some(&cookie),
        Some((JSON, &rules(&[o2.clone(), o1.clone()]))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = send(
        &router,
        "GET",
        "/api/v1/outbound-routes/uscita",
        Some(&cookie),
        None,
    )
    .await;
    // Le condizioni tornano con i campi vuoti espliciti: si confronta
    // l'ordine dei prefissi.
    let prefixes: Vec<_> = json(&body)["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| rule["conditions"]["prefixes"].clone())
        .collect();
    assert_eq!(
        prefixes,
        [o2, o1].map(|rule| rule["conditions"]["prefixes"].clone())
    );
}

/// Review Focus 5: due riordini concorrenti con permutazioni diverse
/// lasciano una delle due, intera; quello che perde riceve 409 da
/// rileggere, mai un misto.
#[tokio::test]
async fn concurrent_reorders_never_mix() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-1",
        vec![grant(Module::Routes, Level::Scrittura)],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    fixture(&db, "acme").await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let saved: Vec<_> = (0..6)
        .map(|index| {
            inbound_rule(
                if index % 2 == 0 { "Ufficio" } else { "Sera" },
                ["201", "202", "203"][index % 3],
            )
        })
        .collect();
    let first: Vec<_> = saved.iter().rev().cloned().collect();
    let second: Vec<_> = [1, 0, 3, 2, 5, 4].map(|i| saved[i].clone()).to_vec();
    let (first_body, second_body) = (rules(&first), rules(&second));
    for round in 0..10 {
        let (status, _) = send(
            &router,
            "PUT",
            "/api/v1/inbound-routes/entrata/rules",
            Some(&cookie),
            Some((JSON, &rules(&saved))),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (a, b) = tokio::join!(
            send(
                &router,
                "PUT",
                "/api/v1/inbound-routes/entrata/rules/order",
                Some(&cookie),
                Some((JSON, &first_body)),
            ),
            send(
                &router,
                "PUT",
                "/api/v1/inbound-routes/entrata/rules/order",
                Some(&cookie),
                Some((JSON, &second_body)),
            ),
        );
        for (status, body) in [&a, &b] {
            assert!(
                [StatusCode::OK, StatusCode::CONFLICT].contains(status),
                "giro {round}: {status} {body}"
            );
        }
        assert!(
            a.0 == StatusCode::OK || b.0 == StatusCode::OK,
            "giro {round}: almeno uno dei due riordini riesce ({a:?}, {b:?})"
        );
        let (_, body) = send(
            &router,
            "GET",
            "/api/v1/inbound-routes/entrata",
            Some(&cookie),
            None,
        )
        .await;
        let stored = json(&body)["rules"].clone();
        let expected = match (a.0, b.0) {
            (StatusCode::OK, StatusCode::OK) => None,
            (StatusCode::OK, _) => Some(serde_json::json!(first)),
            _ => Some(serde_json::json!(second)),
        };
        match expected {
            Some(expected) => assert_eq!(stored, expected, "giro {round}"),
            None => assert!(
                stored == serde_json::json!(first) || stored == serde_json::json!(second),
                "giro {round}: ordine misto {stored}"
            ),
        }
    }
}

#[tokio::test]
async fn tariff_and_limit_of_a_trunk() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-1",
        vec![grant(Module::Trunks, Level::Scrittura)],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    fixture(&db, "acme").await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let tariff = serde_json::json!({"tariff": [
        {"prefix": "39", "per_minute": 150, "setup": 0},
        {"prefix": "393", "per_minute": 900, "setup": 100},
    ]});
    let (status, body) = send(
        &router,
        "PUT",
        "/api/v1/trunks/a/tariff",
        Some(&cookie),
        Some((JSON, &tariff.to_string())),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(reload_notified(&state).await, "il listino rigenera");
    let (status, body) = send(
        &router,
        "PATCH",
        "/api/v1/trunks/a",
        Some(&cookie),
        Some((JSON, r#"{"max_channels": 10}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(reload_notified(&state).await, "il limite rigenera");
    let (_, body) = send(&router, "GET", "/api/v1/trunks/a", Some(&cookie), None).await;
    assert_eq!(json(&body)["tariff"], tariff["tariff"], "{body}");
    assert_eq!(json(&body)["max_channels"], 10, "{body}");

    for (body, message) in [
        (
            r#"{"tariff": [{"prefix": "39a", "per_minute": 1, "setup": 0}]}"#,
            "solo cifre",
        ),
        (
            r#"{"tariff": [{"prefix": "39", "per_minute": 1, "setup": 0}, {"prefix": "39", "per_minute": 2, "setup": 0}]}"#,
            "ripetuto nel listino",
        ),
        (
            r#"{"tariff": [{"prefix": "39", "per_minute": 10000001, "setup": 0}]}"#,
            "al massimo 10000000",
        ),
    ] {
        let (status, reply) = send(
            &router,
            "PUT",
            "/api/v1/trunks/a/tariff",
            Some(&cookie),
            Some((JSON, body)),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{reply}");
        assert!(reply.contains(message), "{message}: {reply}");
    }
    for limit in ["0", "1001"] {
        let (status, reply) = send(
            &router,
            "PATCH",
            "/api/v1/trunks/a",
            Some(&cookie),
            Some((JSON, &format!(r#"{{"max_channels": {limit}}}"#))),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{limit}: {reply}");
        assert!(reply.contains("da 1 a 1000"), "{reply}");
    }
    // Vuoto: limite tolto.
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/trunks/a",
        Some(&cookie),
        Some((JSON, r#"{"max_channels": null}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, body) = send(&router, "GET", "/api/v1/trunks/a", Some(&cookie), None).await;
    assert_eq!(
        json(&body)["max_channels"],
        serde_json::Value::Null,
        "{body}"
    );
    assert_eq!(json(&body)["tariff"], tariff["tariff"], "{body}");

    for (method, uri, body) in [
        ("PUT", "/api/v1/trunks/manca/tariff", r#"{"tariff": []}"#),
        ("PATCH", "/api/v1/trunks/manca", r#"{"max_channels": 5}"#),
    ] {
        let (status, _) = send(&router, method, uri, Some(&cookie), Some((JSON, body))).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
}

/// Regole con `Routes` (Elenco vede, Scrittura modifica), listino e limite
/// con `Trunks: Scrittura`.
#[tokio::test]
async fn rules_and_tariffs_follow_their_modules() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "viewer",
        vec![grant(Module::Routes, Level::Elenco)],
    )
    .await;
    add_user(
        &state,
        "acme",
        "router",
        vec![
            grant(Module::Routes, Level::Scrittura),
            grant(Module::Trunks, Level::Lettura),
        ],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    fixture(&db, "acme").await;
    let viewer = login_session_cookie(&state, "acme", "viewer").await;
    let routes_writer = login_session_cookie(&state, "acme", "router").await;
    let router = app(state.clone());

    let inbound = rules(&[inbound_rule("Ufficio", "202")]);
    let outbound = rules(&[outbound_rule("3", &["a"], "ordered")]);
    for uri in ["/api/v1/inbound-routes", "/api/v1/outbound-routes"] {
        let (status, body) = send(&router, "GET", uri, Some(&viewer), None).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(
            json(&body)["items"][0]["rules"],
            serde_json::json!([]),
            "{body}"
        );
    }
    for (uri, body) in [
        ("/api/v1/inbound-routes/entrata/rules", &inbound),
        ("/api/v1/inbound-routes/entrata/rules/order", &inbound),
        ("/api/v1/outbound-routes/uscita/rules", &outbound),
        ("/api/v1/outbound-routes/uscita/rules/order", &outbound),
    ] {
        let (status, reply) = send(&router, "PUT", uri, Some(&viewer), Some((JSON, body))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        assert_eq!(json(&reply)["error"]["code"], "forbidden", "{uri}: {reply}");
        let (status, reply) = send(
            &router,
            "PUT",
            uri,
            Some(&routes_writer),
            Some((JSON, body)),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{uri}: {reply}");
    }
    for (method, uri, body) in [
        (
            "PUT",
            "/api/v1/trunks/a/tariff",
            (JSON, r#"{"tariff": []}"#),
        ),
        (
            "PATCH",
            "/api/v1/trunks/a",
            (JSON, r#"{"max_channels": 5}"#),
        ),
    ] {
        for cookie in [&viewer, &routes_writer] {
            let (status, _) = send(&router, method, uri, Some(cookie), Some(body)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        }
        let (status, _) = send(&router, method, uri, None, Some(body)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
}

#[tokio::test]
async fn rules_cannot_reach_another_tenant() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-a",
        vec![
            grant(Module::Routes, Level::Scrittura),
            grant(Module::Trunks, Level::Scrittura),
        ],
    )
    .await;
    setup_tenant(
        &state,
        "beta",
        "user-b",
        vec![
            grant(Module::Routes, Level::Scrittura),
            grant(Module::Trunks, Level::Scrittura),
        ],
    )
    .await;
    let acme_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    fixture(&acme_db, "acme").await;
    let beta_db = state.mongo.tenant(&TenantSlug::parse("beta").unwrap());
    yggdrasil_telephony::trunk::create_trunk(&beta_db, "c", "c", "sip.c.beta.test", 5060, "u", "p")
        .await
        .unwrap();
    yggdrasil_telephony::extension::create_extension(&beta_db, "301", "301", "beta")
        .await
        .unwrap();
    yggdrasil_telephony::route::create_inbound_route(
        &beta_db,
        "entrata",
        "c",
        "any",
        &Destination {
            kind: DestinationKind::Extension,
            number: "301".to_string(),
            priority: None,
            greeting: None,
        },
    )
    .await
    .unwrap();
    yggdrasil_telephony::route::create_outbound_route(
        &beta_db,
        "uscita",
        10,
        "_0X.",
        0,
        "",
        &TrunkGroup::single("c"),
        None,
    )
    .await
    .unwrap();
    let beta = login_session_cookie(&state, "beta", "user-b").await;
    let router = app(state.clone());

    // Orario, interno e trunk di acme non esistono per beta.
    for (uri, body, message) in [
        (
            "/api/v1/inbound-routes/entrata/rules",
            rules(&[inbound_rule("Ufficio", "301")]),
            "l'orario 'Ufficio' non esiste",
        ),
        (
            "/api/v1/outbound-routes/uscita/rules",
            rules(&[outbound_rule("3", &["a"], "ordered")]),
            "il trunk 'a' non esiste",
        ),
    ] {
        let (status, reply) = send(&router, "PUT", uri, Some(&beta), Some((JSON, &body))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}: {reply}");
        assert!(reply.contains(message), "{uri}: {reply}");
    }
    let (status, _) = send(
        &router,
        "PUT",
        "/api/v1/trunks/a/tariff",
        Some(&beta),
        Some((JSON, r#"{"tariff": []}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // La sessione di beta non vale su acme: il tenant chiesto con
    // `Yggdrasil-Tenant` è diverso da quello della sessione.
    let request = axum::http::Request::builder()
        .method("PUT")
        .uri("/api/v1/inbound-routes/entrata/rules")
        .header(axum::http::header::COOKIE, &beta)
        .header("Yggdrasil-Tenant", "acme")
        .header(axum::http::header::CONTENT_TYPE, JSON)
        .body(axum::body::Body::from(rules(&[])))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let route = yggdrasil_telephony::route::find_inbound_route(&acme_db, "entrata")
        .await
        .unwrap()
        .unwrap();
    assert!(route.rules.is_empty());
}

/// Gruppo «altrimenti» intero delle rotte in uscita: più trunk e strategia,
/// con `Routes: Scrittura`; il `trunk` dell'aggiornamento della rotta
/// sostituisce solo il primo trunk e lascia gli altri e la strategia.
#[tokio::test]
async fn outbound_fallback_group_is_set_and_validated() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-1",
        vec![grant(Module::Routes, Level::Scrittura)],
    )
    .await;
    add_user(
        &state,
        "acme",
        "viewer",
        vec![grant(Module::Routes, Level::Lettura)],
    )
    .await;
    setup_tenant(
        &state,
        "beta",
        "user-b",
        vec![grant(Module::Routes, Level::Scrittura)],
    )
    .await;
    let acme_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    fixture(&acme_db, "acme").await;
    let beta_db = state.mongo.tenant(&TenantSlug::parse("beta").unwrap());
    yggdrasil_telephony::trunk::create_trunk(&beta_db, "c", "c", "sip.c.beta.test", 5060, "u", "p")
        .await
        .unwrap();
    yggdrasil_telephony::route::create_outbound_route(
        &beta_db,
        "uscita",
        10,
        "_0X.",
        0,
        "",
        &TrunkGroup::single("c"),
        None,
    )
    .await
    .unwrap();
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let viewer = login_session_cookie(&state, "acme", "viewer").await;
    let beta = login_session_cookie(&state, "beta", "user-b").await;
    let router = app(state.clone());
    let put = |uri: &'static str, cookie: String, body: &'static str| {
        let router = router.clone();
        async move { send(&router, "PUT", uri, Some(&cookie), Some((JSON, body))).await }
    };
    const URI: &str = "/api/v1/outbound-routes/uscita/fallback";

    let (status, body) = put(
        URI,
        cookie.clone(),
        r#"{"trunks": ["b", "a"], "strategy": "cost"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        reload_notified(&state).await,
        "il gruppo «altrimenti» rigenera"
    );
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(
        dialplan.contains("acme-b"),
        "trunk b nel dialplan: {dialplan}"
    );
    let (_, body) = send(
        &router,
        "GET",
        "/api/v1/outbound-routes/uscita",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(
        json(&body)["fallback"],
        serde_json::json!({"trunks": ["b", "a"], "strategy": "cost"}),
        "{body}"
    );
    assert_eq!(json(&body)["trunk"], "b", "{body}");

    for (bad, message) in [
        (
            r#"{"trunks": [], "strategy": "ordered"}"#,
            "almeno un trunk",
        ),
        (
            r#"{"trunks": ["a", "manca"], "strategy": "ordered"}"#,
            "il trunk 'manca' non esiste",
        ),
        (
            r#"{"trunks": ["a", "a"], "strategy": "ordered"}"#,
            "ripetuto",
        ),
    ] {
        let (status, reply) = put(URI, cookie.clone(), bad).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {reply}");
        assert!(reply.contains(message), "{bad}: {reply}");
    }
    let (status, reply) = put(
        URI,
        cookie.clone(),
        r#"{"trunks": ["a"], "strategy": "a caso"}"#,
    )
    .await;
    assert!(status.is_client_error(), "{status}: {reply}");
    let (status, _) = put(
        "/api/v1/outbound-routes/manca/fallback",
        cookie.clone(),
        r#"{"trunks": ["a"], "strategy": "ordered"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, reply) = put(
        URI,
        viewer.clone(),
        r#"{"trunks": ["a"], "strategy": "ordered"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(json(&reply)["error"]["code"], "forbidden", "{reply}");
    // Il trunk `a` di acme non esiste per beta.
    let (status, reply) = put(
        "/api/v1/outbound-routes/uscita/fallback",
        beta.clone(),
        r#"{"trunks": ["c", "a"], "strategy": "ordered"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{reply}");
    assert!(reply.contains("il trunk 'a' non esiste"), "{reply}");

    // Dal servizio: il campo responsabile è `fallback`.
    let tenant = yggdrasil_server::TenantContext {
        slug: TenantSlug::parse("acme").unwrap(),
        db: acme_db.clone(),
    };
    use yggdrasil_server::services::{ServiceError, routes::set_outbound_fallback};
    let empty = TrunkGroup {
        trunks: vec![],
        strategy: yggdrasil_telephony::route::TrunkStrategy::Ordered,
    };
    assert!(matches!(
        set_outbound_fallback(&state, &tenant, "uscita", &empty).await,
        Err(ServiceError::Invalid {
            field: "fallback",
            ..
        })
    ));
    assert!(matches!(
        set_outbound_fallback(&state, &tenant, "uscita", &TrunkGroup::single("manca")).await,
        Err(ServiceError::ReferenceMissing {
            field: "fallback",
            ..
        })
    ));
    assert_eq!(
        set_outbound_fallback(&state, &tenant, "manca", &empty).await,
        Err(ServiceError::NotFound)
    );

    // Il `trunk` dell'aggiornamento della rotta cambia solo il primo trunk.
    let (status, reply) = send(
        &router,
        "PATCH",
        "/api/v1/outbound-routes/uscita",
        Some(&cookie),
        Some((JSON, r#"{"priority":10,"pattern":"_0X.","trunk":"a","strip":0,"prepend":"","caller_id":null}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let route = yggdrasil_telephony::route::find_outbound_route(&acme_db, "uscita")
        .await
        .unwrap()
        .unwrap();
    // `[b, a]` con `trunk=a`: `b` sostituito da `a`, il doppione tolto,
    // la strategia resta.
    assert_eq!(route.fallback.trunks, vec!["a".to_string()], "{route:?}");
    assert_eq!(
        route.fallback.strategy,
        yggdrasil_telephony::route::TrunkStrategy::Cost
    );
}

#[test]
fn every_rules_endpoint_declares_its_permission() {
    for (route, module) in [
        ("PUT /api/v1/inbound-routes/{name}/rules", Module::Routes),
        (
            "PUT /api/v1/inbound-routes/{name}/rules/order",
            Module::Routes,
        ),
        ("PUT /api/v1/outbound-routes/{name}/rules", Module::Routes),
        (
            "PUT /api/v1/outbound-routes/{name}/rules/order",
            Module::Routes,
        ),
        (
            "PUT /api/v1/outbound-routes/{name}/fallback",
            Module::Routes,
        ),
        ("PUT /api/v1/trunks/{name}/tariff", Module::Trunks),
        // Il limite di canali è il campo `max_channels` del `PATCH`.
        ("PATCH /api/v1/trunks/{name}", Module::Trunks),
    ] {
        let declaration = inventory::iter::<PermissionDeclaration>()
            .find(|declaration| declaration.route == route)
            .unwrap_or_else(|| panic!("nessuna PermissionDeclaration per {route}"));
        assert_eq!(declaration.module, module, "{route}");
        assert_eq!(declaration.level, Level::Scrittura, "{route}");
    }
}
