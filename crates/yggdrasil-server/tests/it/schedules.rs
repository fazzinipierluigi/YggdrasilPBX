//! API degli orari e del fuso orario del tenant nella v1: CRUD sotto
//! `/api/v1/schedules` con i permessi del
//! modulo `Routes` (`Elenco` per vederli, `Scrittura` per modificarli),
//! anteprima, «Crea festività italiane», cancellazione bloccata dagli
//! utilizzatori, fuso orario con il permesso delle impostazioni del tenant
//! (`Cdr`) e rigenerazione della configurazione a ogni scrittura. Stesso
//! stile di `tests/classes.rs`.

use crate::common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, PermissionDeclaration, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::ServiceError;
use yggdrasil_server::{AppState, TenantContext};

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

fn office() -> serde_json::Value {
    let weekdays: Vec<_> = ["mon", "tue", "wed", "thu", "fri"]
        .map(|day| serde_json::json!({"day": day}))
        .to_vec();
    serde_json::json!({
        "name": "Ufficio",
        "description": "Orario d'ufficio",
        "rules": [{
            "weekdays": weekdays,
            "times": [
                {"start": "09:00", "end": "13:00"},
                {"start": "14:00", "end": "18:00"},
            ],
        }],
    })
}

async fn reload_notified(state: &AppState) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(200),
        state.asterisk_reload.notified(),
    )
    .await
    .is_ok()
}

fn tenant(state: &AppState, slug: &str) -> TenantContext {
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

#[tokio::test]
async fn schedule_crud_and_preview() {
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
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, body) = send(
        &router,
        "POST",
        "/api/v1/schedules",
        Some(&cookie),
        Some((JSON, &office().to_string())),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(json(&body)["name"], "Ufficio");
    assert_eq!(json(&body)["description"], "Orario d'ufficio");
    assert!(reload_notified(&state).await, "la creazione rigenera");

    let (status, body) = send(&router, "GET", "/api/v1/schedules", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list = json(&body)["items"].clone();
    assert_eq!(list.as_array().map(Vec::len), Some(1), "{body}");
    assert_eq!(list[0]["rules"][0]["times"][1]["end"], "18:00");

    // Lunedì 9 novembre 2026: lunedì–venerdì con le due fasce, sabato e
    // domenica senza.
    let (status, body) = send(
        &router,
        "GET",
        "/api/v1/schedules/Ufficio/preview?from=2026-11-09&days=7",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let two = serde_json::json!([
        {"start": "09:00", "end": "13:00"},
        {"start": "14:00", "end": "18:00"},
    ]);
    let none = serde_json::json!([]);
    let expected: Vec<serde_json::Value> = (9..=15)
        .map(|day| {
            let times = if day <= 13 { &two } else { &none };
            serde_json::json!({"date": format!("2026-11-{day:02}"), "times": times})
        })
        .collect();
    assert_eq!(
        json(&body)["days"],
        serde_json::Value::Array(expected),
        "{body}"
    );

    // La stessa anteprima dal servizio.
    let days = yggdrasil_server::services::schedules::preview_from(
        &state,
        &tenant(&state, "acme"),
        "Ufficio",
        jiff::civil::date(2026, 11, 9),
        7,
    )
    .await
    .unwrap();
    assert_eq!(days.len(), 7);
    assert_eq!(days[0].0, jiff::civil::date(2026, 11, 9));
    assert_eq!(days[0].1.len(), 2);
    assert!(days[5].1.is_empty() && days[6].1.is_empty());

    let (status, body) = send(
        &router,
        "PATCH",
        "/api/v1/schedules/Ufficio",
        Some(&cookie),
        Some((JSON, r#"{"description": "", "rules": []}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(reload_notified(&state).await, "la modifica rigenera");
    let (_, body) = send(
        &router,
        "GET",
        "/api/v1/schedules/Ufficio",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(
        json(&body),
        serde_json::json!({"name": "Ufficio", "description": null, "rules": []})
    );

    let (status, body) = send(
        &router,
        "DELETE",
        "/api/v1/schedules/Ufficio",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(reload_notified(&state).await, "la cancellazione rigenera");
    let (status, _) = send(
        &router,
        "GET",
        "/api/v1/schedules/Ufficio",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn schedule_validation_in_italian() {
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
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());
    let post = |body: serde_json::Value| {
        let router = router.clone();
        let cookie = cookie.clone();
        async move {
            send(
                &router,
                "POST",
                "/api/v1/schedules",
                Some(&cookie),
                Some((JSON, &body.to_string())),
            )
            .await
        }
    };

    let (status, body) = post(serde_json::json!({
        "name": "Notte",
        "rules": [{"times": [{"start": "25:00", "end": "06:00"}]}],
    }))
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("fascia oraria non valida"), "{body}");

    for name in ["new", "con-trattino", ""] {
        let (status, body) = post(serde_json::json!({"name": name, "rules": []})).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{name}: {body}");
    }

    let (status, body) = post(serde_json::json!({
        "name": "Sera",
        "rules": [{"schedule_ref": "Manca"}],
    }))
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("l'orario 'Manca' non esiste"), "{body}");

    let (status, _) = post(office()).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = post(office()).await;
    assert_eq!(status, StatusCode::CONFLICT, "nome già usato");

    // Riferimento circolare: Sera → Ufficio → Sera.
    let (status, _) = post(serde_json::json!({
        "name": "Sera",
        "rules": [{"schedule_ref": "Ufficio"}],
    }))
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = send(
        &router,
        "PATCH",
        "/api/v1/schedules/Ufficio",
        Some(&cookie),
        Some((JSON, r#"{"rules": [{"schedule_ref": "Sera"}]}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("riferimento circolare"), "{body}");

    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/schedules/Manca",
        Some(&cookie),
        Some((JSON, r#"{"rules": []}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/schedules/Manca",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &router,
        "GET",
        "/api/v1/schedules/Manca/preview",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    for query in ["days=0", "days=367", "from=09-11-2026"] {
        let (status, body) = send(
            &router,
            "GET",
            &format!("/api/v1/schedules/Ufficio/preview?{query}"),
            Some(&cookie),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{query}: {body}");
        assert!(!body.is_empty(), "{query}: messaggio atteso");
    }
}

#[tokio::test]
async fn italian_holidays_are_created_once() {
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
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, body) = send(
        &router,
        "POST",
        "/api/v1/schedules/italian-holidays",
        Some(&cookie),
        Some((JSON, r#"{"name": "Festivita"}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(reload_notified(&state).await);
    let expected = serde_json::to_value(yggdrasil_telephony::schedule::italian_holidays()).unwrap();
    assert_eq!(json(&body)["rules"], expected, "{body}");

    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/schedules/italian-holidays",
        Some(&cookie),
        Some((JSON, r#"{"name": "Festivita"}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "nome già usato");
    let (status, body) = send(
        &router,
        "POST",
        "/api/v1/schedules/italian-holidays",
        Some(&cookie),
        Some((JSON, r#"{"name": "new"}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // Natale e Santo Stefano tutto il giorno, la vigilia no.
    let (status, body) = send(
        &router,
        "GET",
        "/api/v1/schedules/Festivita/preview?from=2026-12-24&days=3",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let all_day = serde_json::json!([{"start": "00:00", "end": "24:00"}]);
    assert_eq!(
        json(&body)["days"],
        serde_json::json!([
            {"date": "2026-12-24", "times": []},
            {"date": "2026-12-25", "times": all_day},
            {"date": "2026-12-26", "times": all_day},
        ])
    );
}

/// L'anteprima segue il fuso del tenant e il cambio d'ora: il 29 marzo
/// 2026 a Roma le 02:00–03:00 non esistono.
#[tokio::test]
async fn preview_follows_the_daylight_saving_change() {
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
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/schedules",
        Some(&cookie),
        Some((
            JSON,
            r#"{"name": "Notte", "rules": [{"times": [{"start": "01:00", "end": "04:00"}]}]}"#,
        )),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = send(
        &router,
        "GET",
        "/api/v1/schedules/Notte/preview?from=2026-03-29&days=1",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        json(&body)["days"][0]["times"],
        serde_json::json!([
            {"start": "01:00", "end": "02:00"},
            {"start": "03:00", "end": "04:00"},
        ])
    );
}

#[tokio::test]
async fn deleting_a_schedule_in_use_lists_its_users() {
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
    use yggdrasil_telephony::route::{
        Destination, DestinationKind, InboundRule, OutboundConditions, OutboundRule, TrunkGroup,
    };
    use yggdrasil_telephony::schedule::{ScheduleRule, create_schedule};
    create_schedule(&db, "Festivita", None, &[ScheduleRule::default()])
        .await
        .unwrap();
    create_schedule(
        &db,
        "Ufficio",
        None,
        &[ScheduleRule {
            exclude: true,
            schedule_ref: Some("Festivita".to_string()),
            ..ScheduleRule::default()
        }],
    )
    .await
    .unwrap();
    yggdrasil_telephony::trunk::create_trunk(&db, "prov", "P", "sip.provider.test", 5060, "u", "p")
        .await
        .unwrap();
    yggdrasil_telephony::extension::create_extension(&db, "201", "Anna", "acme")
        .await
        .unwrap();
    let destination = Destination {
        kind: DestinationKind::Extension,
        number: "201".to_string(),
        priority: None,
        greeting: None,
    };
    yggdrasil_telephony::route::create_inbound_route(&db, "entrata", "prov", "any", &destination)
        .await
        .unwrap();
    yggdrasil_telephony::route::set_inbound_rules(
        &db,
        "entrata",
        &[InboundRule {
            schedule: "Ufficio".to_string(),
            destination: destination.clone(),
        }],
    )
    .await
    .unwrap();
    yggdrasil_telephony::route::create_outbound_route(
        &db,
        "uscita",
        10,
        "_0X.",
        0,
        "",
        &TrunkGroup::single("prov"),
        None,
    )
    .await
    .unwrap();
    yggdrasil_telephony::route::set_outbound_rules(
        &db,
        "uscita",
        &[OutboundRule {
            conditions: OutboundConditions {
                schedule: Some("Ufficio".to_string()),
                ..OutboundConditions::default()
            },
            group: TrunkGroup::single("prov"),
        }],
    )
    .await
    .unwrap();
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = app(state.clone());

    let (status, body) = send(
        &router,
        "DELETE",
        "/api/v1/schedules/Ufficio",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(json(&body)["error"]["code"], "in_use", "{body}");
    assert_eq!(
        json(&body)["error"]["users"],
        serde_json::json!(["entrata", "uscita"])
    );
    let (status, body) = send(
        &router,
        "DELETE",
        "/api/v1/schedules/Festivita",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(json(&body)["error"]["code"], "in_use", "{body}");
    assert_eq!(
        json(&body)["error"]["users"],
        serde_json::json!(["Ufficio"])
    );
    // Nulla è stato cancellato.
    let (_, body) = send(&router, "GET", "/api/v1/schedules", Some(&cookie), None).await;
    assert_eq!(json(&body)["items"].as_array().map(Vec::len), Some(2));
}

/// `Routes: Elenco` vede orari e anteprima ma non li modifica; senza
/// `Routes` non li vede nemmeno.
#[tokio::test]
async fn schedule_permissions_follow_the_routes_module() {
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
        "outsider",
        vec![grant(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_telephony::schedule::create_schedule(&db, "Ufficio", None, &[])
        .await
        .unwrap();
    let viewer = login_session_cookie(&state, "acme", "viewer").await;
    let outsider = login_session_cookie(&state, "acme", "outsider").await;
    let router = app(state.clone());

    for uri in [
        "/api/v1/schedules",
        "/api/v1/schedules/Ufficio",
        "/api/v1/schedules/Ufficio/preview",
    ] {
        let (status, body) = send(&router, "GET", uri, Some(&viewer), None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        let (status, body) = send(&router, "GET", uri, Some(&outsider), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        assert_eq!(json(&body)["error"]["code"], "forbidden", "{uri}: {body}");
    }
    let office = office().to_string();
    for (method, uri, body) in [
        ("POST", "/api/v1/schedules", Some((JSON, office.as_str()))),
        (
            "POST",
            "/api/v1/schedules/italian-holidays",
            Some((JSON, r#"{"name": "Festivita"}"#)),
        ),
        (
            "PATCH",
            "/api/v1/schedules/Ufficio",
            Some((JSON, r#"{"rules": []}"#)),
        ),
        ("DELETE", "/api/v1/schedules/Ufficio", None),
    ] {
        let (status, _) = send(&router, method, uri, Some(&viewer), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    let (status, _) = send(&router, "GET", "/api/v1/schedules", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// Il fuso orario si legge (`GET /api/v1/settings`) con `Cdr: Lettura` e si
/// cambia (`PATCH`) con `Cdr: Scrittura` (il permesso delle impostazioni del
/// tenant); un fuso
/// sconosciuto è un errore del campo `timezone`; il cambio rigenera.
#[tokio::test]
async fn changing_the_tenant_timezone_regenerates() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "admin",
        vec![
            grant(Module::Cdr, Level::Scrittura),
            grant(Module::Routes, Level::Scrittura),
        ],
    )
    .await;
    add_user(
        &state,
        "acme",
        "reader",
        vec![grant(Module::Cdr, Level::Lettura)],
    )
    .await;
    add_user(
        &state,
        "acme",
        "router",
        vec![grant(Module::Routes, Level::Scrittura)],
    )
    .await;
    let admin = login_session_cookie(&state, "acme", "admin").await;
    let reader = login_session_cookie(&state, "acme", "reader").await;
    let routes_only = login_session_cookie(&state, "acme", "router").await;
    let router = app(state.clone());
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/schedules",
        Some(&admin),
        Some((JSON, &office().to_string())),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(reload_notified(&state).await);
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("Europe/Rome"), "{dialplan}");

    let (status, body) = send(&router, "GET", "/api/v1/settings", Some(&reader), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(json(&body)["timezone"], "Europe/Rome", "{body}");
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/settings",
        Some(&reader),
        Some((JSON, r#"{"timezone": "America/New_York"}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for (method, body) in [
        ("GET", None),
        ("PATCH", Some((JSON, r#"{"timezone": "America/New_York"}"#))),
    ] {
        let (status, _) = send(
            &router,
            method,
            "/api/v1/settings",
            Some(&routes_only),
            body,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method}");
    }

    let (status, body) = send(
        &router,
        "PATCH",
        "/api/v1/settings",
        Some(&admin),
        Some((JSON, r#"{"timezone": "Marte/Olimpo"}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body.contains("fuso orario sconosciuto"), "{body}");
    let result = yggdrasil_server::services::cdr::set_timezone(
        &state,
        &tenant(&state, "acme"),
        "Marte/Olimpo",
    )
    .await;
    assert!(
        matches!(
            result,
            Err(ServiceError::Invalid {
                field: "timezone",
                ..
            })
        ),
        "{result:?}"
    );

    // Il nome si accetta anche minuscolo e si salva canonico.
    let (status, body) = send(
        &router,
        "PATCH",
        "/api/v1/settings",
        Some(&admin),
        Some((JSON, r#"{"timezone": "america/new_york"}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(reload_notified(&state).await, "il cambio del fuso rigenera");
    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("America/New_York"), "{dialplan}");
    let (_, body) = send(&router, "GET", "/api/v1/settings", Some(&admin), None).await;
    assert_eq!(json(&body)["timezone"], "America/New_York", "{body}");
    // Le altre impostazioni non cambiano.
    let settings = yggdrasil_telephony::settings::get_settings(&tenant(&state, "acme").db)
        .await
        .unwrap();
    assert_eq!(settings.default_country, "IT");
}

#[tokio::test]
async fn schedules_are_isolated_between_tenants() {
    let tmp = tempfile::tempdir().unwrap();
    let mongo = common::start().await;
    let state = state(&mongo, tmp.path()).await;
    setup_tenant(
        &state,
        "acme",
        "user-a",
        vec![grant(Module::Routes, Level::Scrittura)],
    )
    .await;
    setup_tenant(
        &state,
        "beta",
        "user-b",
        vec![grant(Module::Routes, Level::Scrittura)],
    )
    .await;
    let acme = login_session_cookie(&state, "acme", "user-a").await;
    let beta = login_session_cookie(&state, "beta", "user-b").await;
    let router = app(state.clone());
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/schedules",
        Some(&acme),
        Some((JSON, &office().to_string())),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, body) = send(&router, "GET", "/api/v1/schedules", Some(&beta), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json(&body)["items"], serde_json::json!([]));
    for uri in [
        "/api/v1/schedules/Ufficio",
        "/api/v1/schedules/Ufficio/preview",
    ] {
        let (status, _) = send(&router, "GET", uri, Some(&beta), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let (status, _) = send(
        &router,
        "DELETE",
        "/api/v1/schedules/Ufficio",
        Some(&beta),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Un orario di beta non può richiamare quello di acme.
    let (status, body) = send(
        &router,
        "POST",
        "/api/v1/schedules",
        Some(&beta),
        Some((
            JSON,
            r#"{"name": "Sera", "rules": [{"schedule_ref": "Ufficio"}]}"#,
        )),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // La sessione di beta non vale su acme: il tenant chiesto con
    // `Yggdrasil-Tenant` è diverso da quello della sessione.
    let request = axum::http::Request::builder()
        .uri("/api/v1/schedules")
        .header(axum::http::header::COOKIE, &beta)
        .header("Yggdrasil-Tenant", "acme")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let (_, body) = send(&router, "GET", "/api/v1/schedules", Some(&acme), None).await;
    assert_eq!(json(&body)["items"].as_array().map(Vec::len), Some(1));
}

#[test]
fn every_schedule_endpoint_declares_its_permission() {
    for (route, module, level) in [
        ("GET /api/v1/schedules", Module::Routes, Level::Elenco),
        (
            "GET /api/v1/schedules/{name}",
            Module::Routes,
            Level::Elenco,
        ),
        (
            "GET /api/v1/schedules/{name}/preview",
            Module::Routes,
            Level::Elenco,
        ),
        ("POST /api/v1/schedules", Module::Routes, Level::Scrittura),
        (
            "POST /api/v1/schedules/italian-holidays",
            Module::Routes,
            Level::Scrittura,
        ),
        (
            "PATCH /api/v1/schedules/{name}",
            Module::Routes,
            Level::Scrittura,
        ),
        (
            "DELETE /api/v1/schedules/{name}",
            Module::Routes,
            Level::Scrittura,
        ),
        ("GET /api/v1/settings", Module::Cdr, Level::Lettura),
        ("PATCH /api/v1/settings", Module::Cdr, Level::Scrittura),
    ] {
        let declaration = inventory::iter::<PermissionDeclaration>()
            .find(|declaration| declaration.route == route)
            .unwrap_or_else(|| panic!("nessuna PermissionDeclaration per {route}"));
        assert_eq!(declaration.module, module, "{route}");
        assert_eq!(declaration.level, level, "{route}");
    }
}
