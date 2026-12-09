//! Rotte v1 della piattaforma per gli utenti dei tenant (spec Fase 4
//! §10.3): sessione dell'amministratore, ruoli senza scalata, reimpostazione
//! con chiusura delle sessioni, audit su entrambi i lati, ultimo gestore.
//! Con MongoDB: sotto `flock`.

use crate::api_v1_users::{call, cookie_of, signed};
use crate::users_service::{Fx, add_user, fixture};

use axum::http::StatusCode;
use serde_json::{Value, json};
use yggdrasil_auth::platform_admin::create_platform_admin;
use yggdrasil_auth::session::{PLATFORM_SESSIONS_COLLECTION, create_session};
use yggdrasil_server::api_v1::V1_ROUTES;
use yggdrasil_server::platform_auth::PLATFORM_SESSION_COOKIE_NAME;
use yggdrasil_server::services::{audit, platform_audit};

/// Amministratore della piattaforma con il suo cookie; restituisce anche l'id.
async fn platform_cookie(fx: &Fx) -> (String, String) {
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
    (
        admin.admin_id,
        signed(fx, PLATFORM_SESSION_COOKIE_NAME, session.token),
    )
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or("")
}

#[tokio::test]
async fn platform_creates_user_with_roles() {
    let fx = fixture().await;
    let (_, cookie) = platform_cookie(&fx).await;

    let (status, body) = call(
        &fx,
        "POST",
        "/api/v1/platform/tenants/acme/users",
        Some(&cookie),
        Some(json!({"username": "capo", "display_name": "Capo", "roles": ["tenant-admin"]})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["user"]["roles"], json!(["tenant-admin"]));
    assert_eq!(
        body["generated_password"].as_str().unwrap().chars().count(),
        20
    );

    let (status, body) = call(
        &fx,
        "GET",
        "/api/v1/platform/tenants/acme/users",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"][0]["username"], "capo");
    assert!(body["next_cursor"].is_null());

    let (status, body) = call(
        &fx,
        "GET",
        "/api/v1/platform/tenants/acme/roles",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|role| role["slug"] == "privacy-admin")
    );

    let (status, body) = call(
        &fx,
        "GET",
        "/api/v1/platform/tenants/inesistente/users",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "not_found"));
}

#[tokio::test]
async fn platform_assigns_privacy_admin_then_tenant_admin_cannot_touch() {
    let fx = fixture().await;
    let (_, cookie) = platform_cookie(&fx).await;
    let boss = add_user(&fx, "boss", &["tenant-admin"]).await;
    let boss_cookie = cookie_of(&fx, &boss).await;
    let target = add_user(&fx, "privacy1", &[]).await;

    let (status, body) = call(
        &fx,
        "PUT",
        &format!("/api/v1/platform/tenants/acme/users/{target}/roles"),
        Some(&cookie),
        Some(json!({"roles": ["privacy-admin"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["roles"], json!(["privacy-admin"]));

    // Il gestore del tenant non tocca chi ha il ruolo.
    for (method, path, body) in [
        (
            "PUT",
            format!("/api/v1/users/{target}/roles"),
            Some(json!({"roles": []})),
        ),
        (
            "PATCH",
            format!("/api/v1/users/{target}"),
            Some(json!({"active": false})),
        ),
        ("DELETE", format!("/api/v1/users/{target}"), None),
        (
            "POST",
            format!("/api/v1/users/{target}/password-reset"),
            None,
        ),
    ] {
        let (status, body) = call(&fx, method, &path, Some(&boss_cookie), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {body}");
        assert_eq!(code(&body), "forbidden");
    }
}

#[tokio::test]
async fn platform_reset_closes_sessions() {
    let fx = fixture().await;
    let (_, cookie) = platform_cookie(&fx).await;
    let user = add_user(&fx, "mario", &[]).await;
    let user_cookie = cookie_of(&fx, &user).await;
    let (status, _) = call(&fx, "GET", "/api/v1/me", Some(&user_cookie), None).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call(
        &fx,
        "POST",
        &format!("/api/v1/platform/tenants/acme/users/{user}/password-reset"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["generated_password"].as_str().unwrap().chars().count(),
        20
    );
    assert_eq!(body["user"]["must_change_password"], true);

    let (status, body) = call(&fx, "GET", "/api/v1/me", Some(&user_cookie), None).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNAUTHORIZED, "unauthenticated")
    );
}

#[tokio::test]
async fn platform_routes_refuse_tenant_cookie() {
    let fx = fixture().await;
    let boss = add_user(&fx, "boss", &["tenant-admin"]).await;
    let boss_cookie = cookie_of(&fx, &boss).await;
    let routes: Vec<_> = V1_ROUTES
        .iter()
        .filter(|route| route.path.starts_with("/api/v1/platform/"))
        .collect();
    assert_eq!(routes.len(), 6);
    for cookie in [Some(boss_cookie.as_str()), None] {
        for route in &routes {
            let path = route.path.replace("{slug}", "acme").replace("{id}", "x");
            let (status, body) = call(&fx, route.method, &path, cookie, Some(json!({}))).await;
            assert_eq!(
                status,
                StatusCode::UNAUTHORIZED,
                "{} {path}: {body}",
                route.method
            );
            assert_eq!(code(&body), "unauthenticated", "{} {path}", route.method);
        }
    }
}

#[tokio::test]
async fn platform_audit_both_sides() {
    let fx = fixture().await;
    let (admin_id, cookie) = platform_cookie(&fx).await;
    let (status, body) = call(
        &fx,
        "POST",
        "/api/v1/platform/tenants/acme/users",
        Some(&cookie),
        Some(json!({"username": "capo", "display_name": "Capo", "roles": ["tenant-admin"]})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let generated = body["generated_password"].as_str().unwrap().to_string();

    let tenant_entries = audit::list(&fx.tenant.db).await.unwrap();
    let wanted = format!("piattaforma:{admin_id}");
    assert!(
        tenant_entries
            .iter()
            .any(|entry| entry.action == audit::USER_CREATE && entry.user == wanted),
        "{tenant_entries:?}"
    );
    let control = platform_audit::list(&fx.state.mongo.control())
        .await
        .unwrap();
    assert!(
        control
            .iter()
            .any(|entry| entry.action == platform_audit::TENANT_USER_CREATE
                && entry.subject == "acme/capo: nessuno → tenant-admin"),
        "{control:?}"
    );
    // Nessuna password in nessuna delle due voci.
    assert!(!format!("{tenant_entries:?}{control:?}").contains(&generated));
}

#[tokio::test]
async fn platform_last_manager_guard() {
    let fx = fixture().await;
    let (_, cookie) = platform_cookie(&fx).await;
    let only = add_user(&fx, "unico", &["tenant-admin"]).await;
    let (status, body) = call(
        &fx,
        "PUT",
        &format!("/api/v1/platform/tenants/acme/users/{only}/roles"),
        Some(&cookie),
        Some(json!({"roles": []})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "last_user_manager");
}
