//! Chiamate attive nella v1 (spec Fase 4 §11.4): `GET /api/v1/calls/active`
//! (`ActiveCalls: Elenco`, solo i canali del tenant, numeri esterni
//! mascherati senza `PersonalData: Lettura`) e
//! `GET /api/v1/platform/calls/active` (sessione della piattaforma, tutti i
//! canali con il loro tenant). Lo stato arriva da un canale `watch` di
//! prova, come lo pubblicherebbe `yggdrasil_ari::run_events`. Convertiti dai
//! casi della REST di prima (`active_calls`): `calls` → `items`. Con
//! MongoDB: sotto `flock`.

use crate::api_v1_bearer::app_with_token;
use crate::api_v1_users::{cookie_of, signed};
use crate::common;
use crate::users_service::{Fx, add_role, add_user, fixture};

use axum::Router;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, PermissionDeclaration, Role, assign_roles};
use yggdrasil_ari::{ActiveCall, ActiveCalls};
use yggdrasil_auth::platform_admin::create_platform_admin;
use yggdrasil_auth::session::{PLATFORM_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;

const TENANT_ROUTE: &str = "/api/v1/calls/active";
const PLATFORM_ROUTE: &str = "/api/v1/platform/calls/active";

/// Fixture con le chiamate `calls` e i tenant in più `others` (attivi).
async fn fixture_with(calls: ActiveCalls, others: &[&str]) -> Fx {
    let mut fx = fixture().await;
    fx.state.active_calls = tokio::sync::watch::channel(calls).1;
    for slug in others {
        insert_tenant(&fx, slug, TenantStatus::Active).await;
    }
    fx
}

async fn insert_tenant(fx: &Fx, slug: &str, status: TenantStatus) {
    fx.state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
}

/// Cookie v1 di un utente di `acme` con i soli permessi `grants`.
async fn user_with(fx: &Fx, name: &str, grants: &[(Module, Level)]) -> String {
    let role = format!("ruolo-{name}");
    add_role(fx, &role, 10, grants).await;
    let id = add_user(fx, name, &[role.as_str()]).await;
    cookie_of(fx, &id).await
}

/// Cookie v1 di un utente di un altro tenant con i permessi `grants`.
async fn user_in(fx: &Fx, tenant: &str, user: &str, grants: &[(Module, Level)]) -> String {
    let slug = TenantSlug::parse(tenant).unwrap();
    let db = fx.state.mongo.tenant(&slug);
    let role = format!("role-{user}");
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: role.clone(),
            name: role.clone(),
            description: None,
            priority: 10,
            is_system: false,
            grants: grants
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
        })
        .await
        .unwrap();
    assign_roles(&fx.state.mongo, &slug, user, vec![role])
        .await
        .unwrap();
    common::ensure_user(&db, user).await;
    let session = yggdrasil_auth::session::create_session(
        &db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed(
        fx,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        yggdrasil_auth::session::session_cookie_value(&slug, &session.token),
    )
}

async fn platform_cookie(fx: &Fx) -> String {
    let control = fx.state.mongo.control();
    let admin = create_platform_admin(&control, "Root", "root", None, "password123")
        .await
        .unwrap();
    let session = create_session(
        &control,
        PLATFORM_SESSIONS_COLLECTION,
        &admin.admin_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed(fx, PLATFORM_SESSION_COOKIE_NAME, session.token)
}

fn router(fx: &Fx) -> Router {
    yggdrasil_server::api_v1::router(fx.state.clone())
}

async fn get_with(
    router: &Router,
    uri: &str,
    headers: &[(header::HeaderName, String)],
) -> (StatusCode, Value) {
    let mut request = Request::builder().method("GET").uri(uri);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let response = router
        .clone()
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn get(router: &Router, uri: &str, cookie: Option<&str>) -> (StatusCode, Value) {
    let headers: Vec<_> = cookie
        .map(|cookie| (header::COOKIE, cookie.to_string()))
        .into_iter()
        .collect();
    get_with(router, uri, &headers).await
}

async fn bearer(router: &Router, uri: &str, token: &str) -> (StatusCode, Value) {
    get_with(
        router,
        uri,
        &[(header::AUTHORIZATION, format!("Bearer {token}"))],
    )
    .await
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or("")
}

fn call(id: &str, name: &str) -> ActiveCall {
    let endpoint = name
        .split_once('/')
        .map(|(_, rest)| rest.rsplit_once('-').map_or(rest, |(endpoint, _)| endpoint))
        .unwrap_or_default()
        .to_string();
    ActiveCall {
        channel_id: id.to_string(),
        name: name.to_string(),
        endpoint,
        caller: "100".to_string(),
        connected: "101".to_string(),
        state: "Up".to_string(),
        since_unix: 1_760_000_000,
    }
}

/// Canali di `acme`, di `acme-two` (slug che ha `acme` come prefisso), di
/// `beta` e due senza tenant (un endpoint sconosciuto e un canale `Local`).
fn mixed_calls() -> ActiveCalls {
    ActiveCalls::Known(vec![
        call("1.1", "PJSIP/acme-100-00000001"),
        call("1.2", "PJSIP/acme-two-100-00000002"),
        call("1.3", "PJSIP/beta-200-00000003"),
        call("1.4", "PJSIP/sconosciuto-00000004"),
        call("1.5", "Local/100@tenant-acme-00000005;1"),
    ])
}

fn ids(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call["channel_id"].as_str().unwrap().to_string())
        .collect()
}

fn tenants(body: &Value) -> Vec<Value> {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call["tenant"].clone())
        .collect()
}

#[tokio::test]
async fn tenant_sees_only_its_own_channels() {
    let fx = fixture_with(mixed_calls(), &["acme-two", "beta"]).await;
    let cookie = user_with(&fx, "u1", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let router = router(&fx);

    let (status, body) = get(&router, TENANT_ROUTE, Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available"], true);
    assert_eq!(body["next_cursor"], Value::Null);
    assert_eq!(ids(&body), vec!["1.1"]);
    assert_eq!(
        body["items"][0],
        json!({
            "channel_id": "1.1",
            "endpoint": "acme-100",
            "caller": "100",
            "connected": "101",
            "state": "Up",
            "started_at": "2025-10-09T08:53:20Z",
        })
    );
}

#[tokio::test]
async fn active_calls_200_401_403() {
    let fx = fixture_with(mixed_calls(), &["acme-two", "beta"]).await;
    let none = user_with(&fx, "rotte", &[(Module::Routes, Level::Scrittura)]).await;
    let elenco = user_with(&fx, "elenco", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let (_, _, app_none) = app_with_token(&fx, "Altro", &[(Module::Cdr, Level::Lettura)]).await;
    let (_, _, app_calls) =
        app_with_token(&fx, "Wallboard", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let router = router(&fx);

    let (status, body) = get(&router, TENANT_ROUTE, None).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNAUTHORIZED, "unauthenticated")
    );
    let (status, body) = get(&router, TENANT_ROUTE, Some(&none)).await;
    assert_eq!((status, code(&body)), (StatusCode::FORBIDDEN, "forbidden"));
    let (status, body) = bearer(&router, TENANT_ROUTE, &app_none).await;
    assert_eq!((status, code(&body)), (StatusCode::FORBIDDEN, "forbidden"));
    let (status, body) = get(&router, TENANT_ROUTE, Some(&elenco)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec!["1.1"]);
    let (status, body) = bearer(&router, TENANT_ROUTE, &app_calls).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec!["1.1"]);

    // La rotta dichiara il suo permesso (nessuna rotta nuda).
    let _ = yggdrasil_server::api_v1::router;
    let route = "GET /api/v1/calls/active";
    let declaration = inventory::iter::<PermissionDeclaration>()
        .find(|declaration| declaration.route == route)
        .unwrap_or_else(|| panic!("nessuna PermissionDeclaration per {route}"));
    assert_eq!(declaration.module, Module::ActiveCalls);
    assert_eq!(declaration.level, Level::Elenco);
}

/// Un'applicazione senza `PersonalData` vede i numeri esterni mascherati
/// (interni e nomi no); con `PersonalData: Lettura` completi. La
/// piattaforma li vede sempre completi.
#[tokio::test]
async fn active_calls_masked_for_app() {
    let mut external = call("3.1", "PJSIP/acme-100-00000001");
    external.caller = "+39 333 1234567".to_string();
    external.connected = "0612345678".to_string();
    let mut internal = call("3.2", "PJSIP/acme-101-00000002");
    internal.caller = "Mario Rossi".to_string();
    let fx = fixture_with(ActiveCalls::Known(vec![external, internal]), &[]).await;
    let (_, _, masked) =
        app_with_token(&fx, "Wallboard", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let (_, _, full) = app_with_token(
        &fx,
        "Privacy",
        &[
            (Module::ActiveCalls, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let platform = platform_cookie(&fx).await;
    let router = router(&fx);

    let (status, body) = bearer(&router, TENANT_ROUTE, &masked).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let text = body.to_string();
    assert!(!text.contains("1234567"), "{text}");
    assert!(!text.contains("12345678"), "{text}");
    assert_eq!(body["items"][0]["caller"], "+39 333 ••• •567");
    assert_eq!(body["items"][1]["caller"], "Mario Rossi");
    assert_eq!(body["items"][1]["connected"], "101");

    let (status, body) = bearer(&router, TENANT_ROUTE, &full).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"][0]["caller"], "+39 333 1234567");
    assert_eq!(body["items"][0]["connected"], "0612345678");

    let (status, body) = get(&router, PLATFORM_ROUTE, Some(&platform)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"][0]["caller"], "+39 333 1234567");
}

#[tokio::test]
async fn active_calls_cursor_on_channel_id() {
    let calls = ActiveCalls::Known(vec![
        call("1.3", "PJSIP/acme-103-00000003"),
        call("1.1", "PJSIP/acme-101-00000001"),
        call("1.2", "PJSIP/acme-102-00000002"),
        call("9.9", "PJSIP/beta-200-00000009"),
    ]);
    let fx = fixture_with(calls, &["beta"]).await;
    let cookie = user_with(&fx, "u1", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let router = router(&fx);
    let (status, body) = get(&router, &format!("{TENANT_ROUTE}?limit=2"), Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec!["1.1", "1.2"]);
    let cursor = body["next_cursor"].as_str().unwrap().to_string();
    let (_, body) = get(
        &router,
        &format!("{TENANT_ROUTE}?limit=2&cursor={cursor}"),
        Some(&cookie),
    )
    .await;
    assert_eq!(ids(&body), vec!["1.3"]);
    assert_eq!(body["next_cursor"], Value::Null);
    let (status, body) = get(&router, &format!("{TENANT_ROUTE}?limit=0"), Some(&cookie)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["field"], "limit");
}

#[tokio::test]
async fn platform_sees_every_channel_with_its_tenant() {
    let fx = fixture_with(mixed_calls(), &["acme-two", "beta"]).await;
    let cookie = platform_cookie(&fx).await;
    let router = router(&fx);

    let (status, body) = get(&router, PLATFORM_ROUTE, Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available"], true);
    assert_eq!(ids(&body), vec!["1.1", "1.2", "1.3", "1.4", "1.5"]);
    assert_eq!(
        tenants(&body),
        vec![
            json!("acme"),
            json!("acme-two"),
            json!("beta"),
            Value::Null,
            Value::Null
        ]
    );
    assert_eq!(body["items"][0]["started_at"], "2025-10-09T08:53:20Z");
    // Cursore anche qui.
    let (_, body) = get(&router, &format!("{PLATFORM_ROUTE}?limit=4"), Some(&cookie)).await;
    assert_eq!(ids(&body).len(), 4);
    assert!(body["next_cursor"].is_string(), "{body}");
}

/// Solo la sessione della piattaforma: né una sessione del tenant, né un
/// Bearer, né nulla.
#[tokio::test]
async fn platform_calls_refuse_tenant_and_bearer() {
    let fx = fixture_with(mixed_calls(), &["acme-two", "beta"]).await;
    let tenant = user_with(&fx, "u1", &[(Module::ActiveCalls, Level::Scrittura)]).await;
    let (_, _, token) =
        app_with_token(&fx, "Wallboard", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let router = router(&fx);

    for (who, reply) in [
        ("nessuno", get(&router, PLATFORM_ROUTE, None).await),
        ("tenant", get(&router, PLATFORM_ROUTE, Some(&tenant)).await),
        ("bearer", bearer(&router, PLATFORM_ROUTE, &token).await),
    ] {
        assert_eq!(reply.0, StatusCode::UNAUTHORIZED, "{who}: {}", reply.1);
        assert_eq!(code(&reply.1), "unauthenticated", "{who}");
        assert!(reply.1.get("items").is_none(), "{who}");
    }

    let _ = yggdrasil_server::api_v1::router;
    assert!(
        inventory::iter::<yggdrasil_server::api_v1::PlatformRoute>()
            .any(|route| route.route == "GET /api/v1/platform/calls/active")
    );
}

/// Un tenant non attivo (sospeso) con chiamate ancora in corso: i suoi
/// canali `PJSIP/acme-two-…` non vanno attribuiti ad `acme`, il cui slug ne è
/// prefisso; la piattaforma li etichetta `acme-two`.
#[tokio::test]
async fn suspended_tenant_channels_are_not_attributed_to_a_prefix_tenant() {
    let fx = fixture_with(mixed_calls(), &["beta"]).await;
    insert_tenant(&fx, "acme-two", TenantStatus::Suspended).await;
    let tenant = user_with(&fx, "u1", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let platform = platform_cookie(&fx).await;
    let router = router(&fx);

    let (status, body) = get(&router, TENANT_ROUTE, Some(&tenant)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec!["1.1"]);

    let (status, body) = get(&router, PLATFORM_ROUTE, Some(&platform)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"][1]["channel_id"], "1.2");
    assert_eq!(body["items"][1]["tenant"], "acme-two");
}

/// Il tenant il cui slug ha un altro slug come prefisso vede solo i propri
/// canali.
#[tokio::test]
async fn tenant_with_a_prefixed_slug_sees_only_its_own_channels() {
    let fx = fixture_with(mixed_calls(), &["acme-two", "beta"]).await;
    let cookie = user_in(
        &fx,
        "acme-two",
        "user-2",
        &[(Module::ActiveCalls, Level::Elenco)],
    )
    .await;
    let router = router(&fx);

    let (status, body) = get(&router, TENANT_ROUTE, Some(&cookie)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec!["1.2"]);
}

/// Fix I1 (review finale): l'interno 100 e il trunk `two` di `acme`
/// accanto ai tenant `acme-100` e `acme-two`. Ogni canale va al tenant
/// dell'endpoint, non a quello con lo slug più lungo.
#[tokio::test]
async fn channels_are_attributed_by_endpoint_not_by_longest_slug() {
    let calls = ActiveCalls::Known(vec![
        call("2.1", "PJSIP/acme-100-00000001"),
        call("2.2", "PJSIP/acme-two-00000002"),
        call("2.3", "PJSIP/acme-two-100-00000003"),
        call("2.4", "PJSIP/acme-100-100-00000004"),
    ]);
    let fx = fixture_with(calls, &["acme-100", "acme-two"]).await;
    let tenant = user_with(&fx, "u1", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let platform = platform_cookie(&fx).await;
    let router = router(&fx);

    let (status, body) = get(&router, TENANT_ROUTE, Some(&tenant)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec!["2.1", "2.2"]);

    let (status, body) = get(&router, PLATFORM_ROUTE, Some(&platform)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        tenants(&body),
        vec![
            json!("acme"),
            json!("acme"),
            json!("acme-two"),
            json!("acme-100")
        ]
    );
}

/// Il tenant viene dalla credenziale: la sessione di `acme` che chiede
/// `beta` con `Yggdrasil-Tenant` è 403, e l'utente di `beta` vede solo i
/// canali di `beta`.
#[tokio::test]
async fn session_of_another_tenant_is_rejected() {
    let fx = fixture_with(mixed_calls(), &["acme-two", "beta"]).await;
    let acme = user_with(&fx, "u1", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let beta = user_in(&fx, "beta", "u2", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let router = router(&fx);

    let (status, body) = get_with(
        &router,
        TENANT_ROUTE,
        &[
            (header::COOKIE, acme),
            (
                header::HeaderName::from_static("yggdrasil-tenant"),
                "beta".to_string(),
            ),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(code(&body), "tenant_mismatch");
    assert!(body.get("items").is_none(), "{body}");

    let (status, body) = get(&router, TENANT_ROUTE, Some(&beta)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ids(&body), vec!["1.3"]);
}

/// ARI non raggiungibile: "non disponibile", non una lista vuota.
#[tokio::test]
async fn active_calls_unavailable() {
    let fx = fixture_with(ActiveCalls::Unavailable, &["acme-two", "beta"]).await;
    let tenant = user_with(&fx, "u1", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let (_, _, token) =
        app_with_token(&fx, "Wallboard", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let platform = platform_cookie(&fx).await;
    let router = router(&fx);

    for (uri, reply) in [
        ("tenant", get(&router, TENANT_ROUTE, Some(&tenant)).await),
        ("app", bearer(&router, TENANT_ROUTE, &token).await),
        (
            "platform",
            get(&router, PLATFORM_ROUTE, Some(&platform)).await,
        ),
    ] {
        assert_eq!(reply.0, StatusCode::OK, "{uri}");
        assert_eq!(
            reply.1,
            json!({ "available": false, "items": [], "next_cursor": null }),
            "{uri}"
        );
    }
}

/// Lo stato è letto a ogni richiesta: un aggiornamento del `watch` si vede
/// subito, senza ricostruire il router.
#[tokio::test]
async fn reads_the_latest_published_state() {
    let mut fx = fixture_with(ActiveCalls::Unavailable, &["beta"]).await;
    let (tx, rx) = tokio::sync::watch::channel(ActiveCalls::Unavailable);
    fx.state.active_calls = rx;
    let cookie = platform_cookie(&fx).await;
    let router = router(&fx);

    let (_, body) = get(&router, PLATFORM_ROUTE, Some(&cookie)).await;
    assert_eq!(body["available"], false);
    tx.send_replace(ActiveCalls::Known(vec![call(
        "2.1",
        "PJSIP/beta-200-00000009",
    )]));
    let (_, body) = get(&router, PLATFORM_ROUTE, Some(&cookie)).await;
    assert_eq!(body["available"], true);
    assert_eq!(ids(&body), vec!["2.1"]);
}
