//! Rotte v1 delle applicazioni e credenziale corrente (Fase 4, pezzo 2,
//! Task 4; spec §9.6, §10): CRUD, valore del token una volta sola, revoca,
//! permessi, regole del servizio come codici v1, catalogo dei moduli e
//! OpenAPI. Con MongoDB: sotto `flock`.

use crate::api_v1_bearer::bearer;
use crate::api_v1_users::{call, cookie_of};
use crate::users_service::{Fx, add_role, add_user, fixture};

use axum::http::StatusCode;
use serde_json::{Value, json};
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::api_v1::openapi;

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or("")
}

/// Amministratore del tenant con il suo cookie.
async fn admin(fx: &Fx) -> String {
    let id = add_user(fx, "admin", &["tenant-admin"]).await;
    cookie_of(fx, &id).await
}

/// Livello di `module` nei `grants` di una risorsa.
fn level_of(app: &Value, module: &str) -> String {
    app["grants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|grant| grant["module"] == module)
        .map(|grant| grant["level"].as_str().unwrap().to_string())
        .unwrap_or_default()
}

async fn create(fx: &Fx, cookie: &str, body: Value) -> (StatusCode, Value) {
    call(fx, "POST", "/api/v1/applications", Some(cookie), Some(body)).await
}

#[tokio::test]
async fn crud_roundtrip() {
    let fx = fixture().await;
    let cookie = admin(&fx).await;

    let (status, body) = create(
        &fx,
        &cookie,
        json!({"name": "Gestionale", "description": "CRM", "grants": [{"module": "Cdr", "level": "Lettura"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["name"], "Gestionale");
    assert_eq!(body["description"], "CRM");
    assert_eq!(body["active"], true);
    assert_eq!(level_of(&body, "Cdr"), "Lettura");
    assert_eq!(level_of(&body, "Extensions"), "Nessuno");
    assert_eq!(level_of(&body, "Users"), "", "{body}");
    assert_eq!(level_of(&body, "Applications"), "", "{body}");
    assert_eq!(body["active_tokens"], 0);
    let id = body["id"].as_str().unwrap().to_string();

    let (status, body) = call(&fx, "GET", "/api/v1/applications", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"][0]["id"], id.as_str());
    assert!(body["items"][0].get("tokens").is_none(), "{body}");

    let uri = format!("/api/v1/applications/{id}");
    let (status, body) = call(&fx, "GET", &uri, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tokens"], json!([]));

    // PATCH parziale.
    let (status, body) = call(
        &fx,
        "PATCH",
        &uri,
        Some(&cookie),
        Some(json!({"description": null, "active": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["name"], "Gestionale");
    assert_eq!(body["description"], Value::Null);
    assert_eq!(body["active"], false);
    assert_eq!(level_of(&body, "Cdr"), "Lettura");

    let (status, _) = call(&fx, "DELETE", &uri, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(&fx, "GET", &uri, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(code(&body), "not_found");
}

#[tokio::test]
async fn create_token_value_once() {
    let fx = fixture().await;
    let cookie = admin(&fx).await;
    let (_, app) = create(&fx, &cookie, json!({"name": "App", "grants": []})).await;
    let id = app["id"].as_str().unwrap();

    let (status, body) = call(
        &fx,
        "POST",
        &format!("/api/v1/applications/{id}/tokens"),
        Some(&cookie),
        Some(json!({"label": "server", "expires_at": "2999-01-01T00:00:00Z"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let value = body["value"].as_str().unwrap().to_string();
    let token_id = body["id"].as_str().unwrap().to_string();
    assert!(value.starts_with(&format!("yggt_acme_{token_id}_")));
    assert_eq!(body["prefix"], format!("yggt_acme_{token_id}"));
    assert_eq!(body["label"], "server");
    assert_eq!(body["status"], "active");
    assert!(
        body["expires_at"]
            .as_str()
            .unwrap()
            .starts_with("2999-01-01")
    );

    let (_, detail) = call(
        &fx,
        "GET",
        &format!("/api/v1/applications/{id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert!(!detail.to_string().contains(&value), "{detail}");
    assert_eq!(detail["tokens"][0]["id"], token_id.as_str());
    assert!(detail["tokens"][0].get("value").is_none());
    assert!(detail["tokens"][0].get("secret_hash").is_none());
    assert_eq!(detail["active_tokens"], 1);

    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["kind"], "application");

    // Scadenza illeggibile o passata: validation su `expires_at`.
    for expires_at in ["domani", "2000-01-01T00:00:00Z"] {
        let (status, body) = call(
            &fx,
            "POST",
            &format!("/api/v1/applications/{id}/tokens"),
            Some(&cookie),
            Some(json!({"expires_at": expires_at})),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{expires_at}: {body}"
        );
        assert_eq!(code(&body), "validation");
        assert_eq!(body["error"]["field"], "expires_at");
    }
}

#[tokio::test]
async fn revoke_then_listed_as_revoked() {
    let fx = fixture().await;
    let cookie = admin(&fx).await;
    let (_, app) = create(&fx, &cookie, json!({"name": "App", "grants": []})).await;
    let id = app["id"].as_str().unwrap();
    let (_, token) = call(
        &fx,
        "POST",
        &format!("/api/v1/applications/{id}/tokens"),
        Some(&cookie),
        Some(json!({})),
    )
    .await;
    let token_id = token["id"].as_str().unwrap();
    let uri = format!("/api/v1/applications/{id}/tokens/{token_id}");
    let (status, _) = call(&fx, "DELETE", &uri, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // Revocare di nuovo: 204.
    let (status, _) = call(&fx, "DELETE", &uri, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, detail) = call(
        &fx,
        "GET",
        &format!("/api/v1/applications/{id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(detail["tokens"][0]["status"], "revoked");
    assert!(detail["tokens"][0]["revoked_at"].is_string());
    assert_eq!(detail["active_tokens"], 0);
    let (status, body) = call(
        &fx,
        "DELETE",
        &format!("/api/v1/applications/{id}/tokens/ffffffffffffffff"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(code(&body), "not_found");
}

#[tokio::test]
async fn permissions_200_401_403() {
    let fx = fixture().await;
    let admin_cookie = admin(&fx).await;
    let (_, app) = create(&fx, &admin_cookie, json!({"name": "App", "grants": []})).await;
    let id = app["id"].as_str().unwrap().to_string();
    let (_, token) = call(
        &fx,
        "POST",
        &format!("/api/v1/applications/{id}/tokens"),
        Some(&admin_cookie),
        Some(json!({})),
    )
    .await;
    let token_id = token["id"].as_str().unwrap().to_string();
    let routes: Vec<(&str, String, Option<Value>)> = vec![
        ("GET", "/api/v1/applications".to_string(), None),
        (
            "POST",
            "/api/v1/applications".to_string(),
            Some(json!({"name": "Nuova", "grants": []})),
        ),
        ("GET", format!("/api/v1/applications/{id}"), None),
        (
            "PATCH",
            format!("/api/v1/applications/{id}"),
            Some(json!({"description": "x"})),
        ),
        (
            "POST",
            format!("/api/v1/applications/{id}/tokens"),
            Some(json!({})),
        ),
        (
            "DELETE",
            format!("/api/v1/applications/{id}/tokens/{token_id}"),
            None,
        ),
        ("DELETE", format!("/api/v1/applications/{id}"), None),
    ];

    // Senza credenziale: 401 ovunque.
    for (method, uri, body) in &routes {
        let (status, reply) = call(&fx, method, uri, None, body.clone()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        assert_eq!(code(&reply), "unauthenticated");
    }

    // Solo `Applications: Elenco`: l'elenco sì, il resto 403.
    add_role(
        &fx,
        "elenco-app",
        20,
        &[(Module::Applications, Level::Elenco)],
    )
    .await;
    let viewer = add_user(&fx, "viewer", &["elenco-app"]).await;
    let viewer = cookie_of(&fx, &viewer).await;
    for (method, uri, body) in &routes {
        let (status, reply) = call(&fx, method, uri, Some(&viewer), body.clone()).await;
        if *method == "GET" && uri == "/api/v1/applications" {
            assert_eq!(status, StatusCode::OK, "{reply}");
            assert_eq!(reply["items"][0]["id"], id.as_str());
        } else {
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {reply}");
            assert_eq!(code(&reply), "forbidden");
        }
    }

    // Un'applicazione non arriva mai qui: `Applications` non è concedibile.
    let (_, _, value) =
        crate::api_v1_bearer::app_with_token(&fx, "Robot", &[(Module::Cdr, Level::Lettura)]).await;
    for (method, uri, body) in &routes {
        let reply = bearer(&fx, method, uri, &value, body.clone()).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "forbidden");
    }

    // Con `Scrittura` (tenant-admin) tutte rispondono.
    for (method, uri, body) in &routes {
        let (status, reply) = call(&fx, method, uri, Some(&admin_cookie), body.clone()).await;
        assert!(status.is_success(), "{method} {uri}: {status} {reply}");
    }
}

#[tokio::test]
async fn service_rules_surface_as_v1_codes() {
    let fx = fixture().await;
    let cookie = admin(&fx).await;

    // Scalata: tenant-admin non ha i dati personali.
    let (status, body) = create(
        &fx,
        &cookie,
        json!({"name": "Privacy", "grants": [{"module": "PersonalData", "level": "Lettura"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(code(&body), "forbidden");

    // `Users` mai concedibile.
    let (status, body) = create(
        &fx,
        &cookie,
        json!({"name": "Utenti", "grants": [{"module": "Users", "level": "Elenco"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(code(&body), "validation");
    assert_eq!(body["error"]["field"], "grants");

    // Nome doppio.
    let (status, app) = create(&fx, &cookie, json!({"name": "App", "grants": []})).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = create(&fx, &cookie, json!({"name": "App", "grants": []})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "duplicate");
    assert_eq!(body["error"]["field"], "name");

    // Sesto token attivo.
    let id = app["id"].as_str().unwrap();
    let uri = format!("/api/v1/applications/{id}/tokens");
    for _ in 0..5 {
        let (status, body) = call(&fx, "POST", &uri, Some(&cookie), Some(json!({}))).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let (status, body) = call(&fx, "POST", &uri, Some(&cookie), Some(json!({}))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "limit_reached");
}

#[tokio::test]
async fn credential_for_session() {
    let fx = fixture().await;
    let elevated = add_user(&fx, "elevato", &[]).await;
    let plain = add_user(&fx, "semplice", &[]).await;
    yggdrasil_acl::activate_breakglass(
        &fx.state.mongo,
        yggdrasil_acl::BreakglassGrant {
            activated_by: "operatore".to_string(),
            elevated_user: elevated.clone(),
            scope: yggdrasil_acl::BreakglassScope::Tenant(fx.tenant.slug.clone()),
            reason: "prova".to_string(),
            expires_at: mongodb::bson::DateTime::from_system_time(
                std::time::SystemTime::now() + std::time::Duration::from_secs(3600),
            ),
        },
        false,
    )
    .await
    .unwrap();

    let cookie = cookie_of(&fx, &elevated).await;
    let (status, body) = call(&fx, "GET", "/api/v1/credential", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["kind"], "session");
    assert_eq!(body["user_id"], elevated.as_str());
    assert_eq!(body["username"], "elevato");
    assert!(body.get("application").is_none());
    assert!(body.get("token").is_none());
    let permissions = body["permissions"].as_object().unwrap();
    assert_eq!(permissions.len(), Module::ALL.len());
    assert!(
        permissions.values().all(|level| level == "Scrittura"),
        "{body}"
    );

    let cookie = cookie_of(&fx, &plain).await;
    let (status, body) = call(&fx, "GET", "/api/v1/credential", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["permissions"]["Users"], "Nessuno");

    let (status, body) = call(&fx, "GET", "/api/v1/credential", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(code(&body), "unauthenticated");
}

#[tokio::test]
async fn modules_catalog_flags_grantable() {
    let fx = fixture().await;
    let cookie = admin(&fx).await;
    let (status, body) = call(
        &fx,
        "GET",
        "/api/v1/permissions/modules",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), Module::ALL.len());
    for item in items {
        let module = item["module"].as_str().unwrap();
        let expected = !matches!(
            module,
            "Users" | "Applications" | "PersonalTokens" | "WebCti"
        );
        assert_eq!(item["grantable_to_applications"], expected, "{module}");
    }
}

#[test]
fn openapi_lists_applications_and_bearer() {
    let document = serde_json::to_value(openapi()).unwrap();
    for (method, path) in [
        ("get", "/api/v1/applications"),
        ("post", "/api/v1/applications"),
        ("get", "/api/v1/applications/{id}"),
        ("patch", "/api/v1/applications/{id}"),
        ("delete", "/api/v1/applications/{id}"),
        ("post", "/api/v1/applications/{id}/tokens"),
        ("delete", "/api/v1/applications/{id}/tokens/{token_id}"),
        ("get", "/api/v1/credential"),
    ] {
        assert!(
            document["paths"][path][method].is_object(),
            "{method} {path} assente"
        );
    }
    let bearer = &document["components"]["securitySchemes"]["bearer"];
    assert_eq!(bearer["type"], "http", "{bearer}");
    assert_eq!(bearer["scheme"], "bearer", "{bearer}");
    assert!(document["components"]["securitySchemes"]["session"].is_object());
}

/// Corpo della creazione di un token come `V1Json`: JSON sintatticamente
/// rotto 400, campo del tipo sbagliato 422.
#[tokio::test]
async fn token_body_syntax_400_data_422() {
    let fx = fixture().await;
    let cookie = admin(&fx).await;
    let (_, app) = create(&fx, &cookie, json!({"name": "App", "grants": []})).await;
    let uri = format!(
        "/api/v1/applications/{}/tokens",
        app["id"].as_str().unwrap()
    );
    let raw = |body: &'static str| {
        axum::http::Request::builder()
            .method("POST")
            .uri(&uri)
            .header(axum::http::header::COOKIE, &cookie)
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body))
            .unwrap()
    };
    let reply = crate::api_v1_bearer::send(&fx, raw("{\"label\": ")).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert_eq!(reply.code(), "validation");
    let reply = crate::api_v1_bearer::send(&fx, raw("{\"label\": 5}")).await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
}

/// Cursore illeggibile dell'elenco: 400 `validation` su `cursor`, sia non
/// base64url sia base64url valido con una chiave che non è un nome.
#[tokio::test]
async fn list_bad_cursor_400() {
    let fx = fixture().await;
    let cookie = admin(&fx).await;
    for uri in [
        // Non base64url.
        "/api/v1/applications?cursor=%21%21",
        // base64url valido, byte che non sono un nome (0xFF non è UTF-8).
        "/api/v1/applications?cursor=_w",
    ] {
        let (status, body) = call(&fx, "GET", uri, Some(&cookie), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
        assert_eq!(code(&body), "validation", "{uri}");
        assert_eq!(body["error"]["field"], "cursor", "{uri}");
    }
}
