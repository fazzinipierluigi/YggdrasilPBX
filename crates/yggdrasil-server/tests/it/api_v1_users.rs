//! Rotte v1 del tenant per utenti, ruoli e profilo (spec Fase 4 §10.2):
//! CRUD, password generata una volta, cursore, catalogo, sessione limitata,
//! regole del servizio come codici v1, permessi e OpenAPI. Con MongoDB:
//! sotto `flock`.

use crate::users_service::{Fx, add_role, add_user, fixture};

use axum::http::{Request, StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use serde_json::{Value, json};
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module};

/// Cookie firmato `name=value` pronto per l'intestazione `Cookie`.
pub(crate) fn signed(fx: &Fx, name: &str, value: String) -> String {
    SignedCookieJar::new(fx.state.key.clone())
        .add(Cookie::new(name.to_string(), value))
        .into_response()
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// Cookie `<slug>.<token>` di una nuova sessione del tenant `acme`.
pub(crate) async fn cookie_of(fx: &Fx, user_id: &str) -> String {
    let session = yggdrasil_auth::session::create_session(
        &fx.tenant.db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    signed(
        fx,
        yggdrasil_server::auth::SESSION_COOKIE_NAME,
        yggdrasil_auth::session::session_cookie_value(&fx.tenant.slug, &session.token),
    )
}

/// Richiesta alla v1 con il router di produzione; il corpo, se c'è, è JSON.
pub(crate) async fn call(
    fx: &Fx,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            axum::body::Body::from(body.to_string())
        }
        None => axum::body::Body::empty(),
    };
    let response = yggdrasil_server::api_v1::router(fx.state.clone())
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or("")
}

/// Amministratore del tenant con il suo cookie.
async fn admin(fx: &Fx) -> (String, String) {
    let id = add_user(fx, "admin", &["tenant-admin"]).await;
    let cookie = cookie_of(fx, &id).await;
    (id, cookie)
}

#[tokio::test]
async fn create_trims_username() {
    let fx = fixture().await;
    let (_, cookie) = admin(&fx).await;
    let (status, body) = call(
        &fx,
        "POST",
        "/api/v1/users",
        Some(&cookie),
        Some(json!({"username": " mario", "display_name": "Mario", "password": "password123"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["user"]["username"], "mario");
}

#[tokio::test]
async fn crud_users_roundtrip() {
    let fx = fixture().await;
    let (_, cookie) = admin(&fx).await;

    let (status, body) = call(
        &fx,
        "POST",
        "/api/v1/users",
        Some(&cookie),
        Some(json!({"username": "mario", "display_name": "Mario", "password": "password123"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["user"]["username"], "mario");
    assert_eq!(body["user"]["active"], true);
    assert_eq!(body["user"]["auth_source"], json!({"kind": "local"}));
    assert!(body.get("generated_password").is_none(), "{body}");
    let id = body["user"]["id"].as_str().unwrap().to_string();

    let (status, body) = call(
        &fx,
        "GET",
        &format!("/api/v1/users/{id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["display_name"], "Mario");
    assert!(body.get("password_hash").is_none());

    // PATCH parziale: solo i campi presenti cambiano.
    let (status, body) = call(
        &fx,
        "PATCH",
        &format!("/api/v1/users/{id}"),
        Some(&cookie),
        Some(json!({"display_name": "Mario Rossi", "email": "mario@acme.it"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["display_name"], "Mario Rossi");
    assert_eq!(body["email"], "mario@acme.it");
    assert_eq!(body["username"], "mario");
    assert_eq!(body["active"], true);
    let (_, body) = call(
        &fx,
        "PATCH",
        &format!("/api/v1/users/{id}"),
        Some(&cookie),
        Some(json!({"email": null})),
    )
    .await;
    assert_eq!(body["email"], Value::Null);
    assert_eq!(body["display_name"], "Mario Rossi");

    // Il nome utente è immutabile; campo sconosciuto: validation.
    let (status, body) = call(
        &fx,
        "PATCH",
        &format!("/api/v1/users/{id}"),
        Some(&cookie),
        Some(json!({"username": "altro"})),
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    assert_eq!(code(&body), "validation");

    let (status, _) = call(
        &fx,
        "DELETE",
        &format!("/api/v1/users/{id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(
        &fx,
        "GET",
        &format!("/api/v1/users/{id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(code(&body), "not_found");
}

#[tokio::test]
async fn create_returns_generated_password_once() {
    let fx = fixture().await;
    let (_, cookie) = admin(&fx).await;

    let (status, body) = call(
        &fx,
        "POST",
        "/api/v1/users",
        Some(&cookie),
        Some(json!({"username": "luca", "display_name": "Luca"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let generated = body["generated_password"].as_str().unwrap();
    assert_eq!(generated.chars().count(), 20);
    assert_eq!(body["user"]["must_change_password"], true);
    let id = body["user"]["id"].as_str().unwrap().to_string();

    let (_, body) = call(
        &fx,
        "GET",
        &format!("/api/v1/users/{id}"),
        Some(&cookie),
        None,
    )
    .await;
    assert!(!body.to_string().contains(generated), "{body}");
    assert!(body.get("generated_password").is_none());

    // Reimpostazione: generata se il corpo manca, assente se scelta.
    let (status, body) = call(
        &fx,
        "POST",
        &format!("/api/v1/users/{id}/password-reset"),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["generated_password"].as_str().unwrap().chars().count(),
        20
    );
    assert_eq!(body["user"]["id"], id);
    let (status, body) = call(
        &fx,
        "POST",
        &format!("/api/v1/users/{id}/password-reset"),
        Some(&cookie),
        Some(json!({"password": "scelta-da-me-1"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("generated_password").is_none(), "{body}");
    // Password troppo corta: validation sul campo.
    let (status, body) = call(
        &fx,
        "POST",
        &format!("/api/v1/users/{id}/password-reset"),
        Some(&cookie),
        Some(json!({"password": "corta"})),
    )
    .await;
    assert!(status.is_client_error());
    assert_eq!(code(&body), "validation");
    assert_eq!(body["error"]["field"], "password");
}

#[tokio::test]
async fn list_with_cursor() {
    let fx = fixture().await;
    let (_, cookie) = admin(&fx).await;
    for name in ["anna", "bruno", "carla"] {
        add_user(&fx, name, &[]).await;
    }

    let mut seen = Vec::new();
    let mut uri = "/api/v1/users?limit=1".to_string();
    for _ in 0..10 {
        let (status, body) = call(&fx, "GET", &uri, Some(&cookie), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        seen.push(items[0]["username"].as_str().unwrap().to_string());
        match body["next_cursor"].as_str() {
            Some(cursor) => uri = format!("/api/v1/users?limit=1&cursor={cursor}"),
            None => {
                assert!(body["next_cursor"].is_null());
                break;
            }
        }
    }
    assert_eq!(seen, ["admin", "anna", "bruno", "carla"]);

    let (status, body) = call(&fx, "GET", "/api/v1/users?limit=201", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        (code(&body), body["error"]["field"].as_str()),
        ("validation", Some("limit"))
    );
    let (status, body) = call(&fx, "GET", "/api/v1/users?cursor=***", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["field"], "cursor");

    // Filtri.
    let (_, body) = call(&fx, "GET", "/api/v1/users?q=bru", Some(&cookie), None).await;
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    let (_, body) = call(
        &fx,
        "GET",
        "/api/v1/users?role=tenant-admin",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(body["items"][0]["username"], "admin");
}

#[tokio::test]
async fn roles_crud_and_catalog() {
    let fx = fixture().await;
    let (_, cookie) = admin(&fx).await;

    let (status, body) = call(
        &fx,
        "POST",
        "/api/v1/roles",
        Some(&cookie),
        Some(json!({
            "slug": "operatore",
            "name": "Operatore",
            "grants": [{"module": "Extensions", "level": "Lettura"}],
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["priority"], 10);
    assert_eq!(body["is_system"], false);
    assert_eq!(body["grants"].as_array().unwrap().len(), Module::ALL.len());
    assert!(
        body["grants"]
            .as_array()
            .unwrap()
            .contains(&json!({"module": "Extensions", "level": "Lettura"}))
    );

    let (status, body) = call(&fx, "GET", "/api/v1/roles/operatore", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["users"], 0);

    let (status, body) = call(
        &fx,
        "PATCH",
        "/api/v1/roles/operatore",
        Some(&cookie),
        Some(json!({"priority": 20, "description": "Turni di sera"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        (body["priority"].as_u64(), body["description"].as_str()),
        (Some(20), Some("Turni di sera"))
    );
    assert_eq!(body["name"], "Operatore");

    let (_, body) = call(&fx, "GET", "/api/v1/roles", Some(&cookie), None).await;
    let slugs: Vec<&str> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|role| role["slug"].as_str().unwrap())
        .collect();
    assert!(
        slugs.contains(&"operatore") && slugs.contains(&"tenant-admin"),
        "{slugs:?}"
    );

    let (status, body) = call(
        &fx,
        "GET",
        "/api/v1/permissions/modules",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let modules = body["items"].as_array().unwrap();
    assert_eq!(modules.len(), Module::ALL.len());
    let users = modules.iter().find(|m| m["module"] == "Users").unwrap();
    assert_eq!(users["label"], "Utenti e ruoli");
    assert_eq!(
        users["levels"],
        json!(["Nessuno", "Elenco", "Lettura", "Scrittura"])
    );

    let (status, _) = call(
        &fx,
        "DELETE",
        "/api/v1/roles/operatore",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = call(&fx, "GET", "/api/v1/roles/operatore", Some(&cookie), None).await;
    assert_eq!((status, code(&body)), (StatusCode::NOT_FOUND, "not_found"));
}

/// Il catalogo dei moduli dice quali si concedono a un token personale
/// (pezzo 10, spec §14): mai `Users`, `Applications`, `PersonalTokens`; e
/// `PersonalTokens` nemmeno a un'applicazione.
#[tokio::test]
async fn modules_carry_personal_token_flag() {
    let fx = fixture().await;
    let (_, cookie) = admin(&fx).await;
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
        let personal = !matches!(module, "Users" | "Applications" | "PersonalTokens");
        assert_eq!(item["grantable_to_personal_tokens"], personal, "{module}");
        // `WebCti` va ai token personali ma non alle applicazioni.
        let application = personal && module != "WebCti";
        assert_eq!(item["grantable_to_applications"], application, "{module}");
    }
    let tokens = items
        .iter()
        .find(|m| m["module"] == "PersonalTokens")
        .unwrap();
    assert_eq!(tokens["label"], "Token personali");
}

#[tokio::test]
async fn must_change_blocks_v1_except_password() {
    let fx = fixture().await;
    // Hash vero: il cambio password verifica la vecchia.
    let user =
        yggdrasil_auth::user::create_user(&fx.tenant.db, "Nuovo", "nuovo", None, "password123")
            .await
            .unwrap();
    yggdrasil_acl::assign_roles(
        &fx.state.mongo,
        &fx.tenant.slug,
        &user.user_id,
        vec!["tenant-admin".into()],
    )
    .await
    .unwrap();
    fx.tenant
        .db
        .collection::<mongodb::bson::Document>("users")
        .update_one(
            mongodb::bson::doc! { "_id": &user.user_id },
            mongodb::bson::doc! { "$set": { "must_change_password": true } },
        )
        .await
        .unwrap();
    let cookie = cookie_of(&fx, &user.user_id).await;

    let (status, body) = call(&fx, "GET", "/api/v1/users", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(code(&body), "password_change_required");

    let (status, body) = call(&fx, "GET", "/api/v1/me", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["must_change_password"], true);
    assert_eq!(body["username"], "nuovo");
    assert_eq!(body["permissions"]["Users"], "Scrittura");
    assert!(
        body["roles"]
            .as_array()
            .unwrap()
            .contains(&json!("tenant-admin"))
    );

    // Password attuale errata o nuova uguale: validation sul campo.
    let (status, body) = call(
        &fx,
        "POST",
        "/api/v1/me/password",
        Some(&cookie),
        Some(json!({"current_password": "sbagliata", "new_password": "nuovapass456"})),
    )
    .await;
    assert!(status.is_client_error());
    assert_eq!(body["error"]["field"], "current_password");

    let (status, _) = call(
        &fx,
        "POST",
        "/api/v1/me/password",
        Some(&cookie),
        Some(json!({"current_password": "password123", "new_password": "nuovapass456"})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, body) = call(&fx, "GET", "/api/v1/users", Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = call(&fx, "GET", "/api/v1/me", Some(&cookie), None).await;
    assert_eq!(body["must_change_password"], false);
}

#[tokio::test]
async fn service_rules_surface_as_v1_codes() {
    let fx = fixture().await;
    add_role(&fx, "gestore", 50, &[(Module::Users, Level::Scrittura)]).await;
    let manager = add_user(&fx, "gestore1", &["gestore"]).await;
    let cookie = cookie_of(&fx, &manager).await;

    // Scalata: dare un ruolo oltre i propri livelli.
    let (status, body) = call(
        &fx,
        "POST",
        "/api/v1/users",
        Some(&cookie),
        Some(json!({"username": "furbo", "display_name": "Furbo", "roles": ["tenant-admin"]})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(code(&body), "forbidden");

    // Ultimo gestore: togliere `Users: Scrittura` all'unico ruolo che lo dà.
    let (status, body) = call(
        &fx,
        "PATCH",
        "/api/v1/roles/gestore",
        Some(&cookie),
        Some(json!({"grants": [{"module": "Users", "level": "Nessuno"}]})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "last_user_manager");

    // Ruolo in uso: 409 con gli utenti.
    add_role(&fx, "contabile", 10, &[(Module::Users, Level::Elenco)]).await;
    add_user(&fx, "luca", &["contabile"]).await;
    let (status, body) = call(
        &fx,
        "DELETE",
        "/api/v1/roles/contabile",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "in_use");
    assert_eq!(body["error"]["users"], json!(["luca"]));

    // Nome utente doppio: duplicate sul campo.
    let (status, body) = call(
        &fx,
        "POST",
        "/api/v1/users",
        Some(&cookie),
        Some(json!({"username": "luca", "display_name": "Altro Luca"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        (code(&body), body["error"]["field"].as_str()),
        ("duplicate", Some("username"))
    );
}

#[tokio::test]
async fn permissions_200_403() {
    let fx = fixture().await;
    add_role(&fx, "elenco-utenti", 10, &[(Module::Users, Level::Elenco)]).await;
    let viewer = add_user(&fx, "vedo", &["elenco-utenti"]).await;
    let cookie = cookie_of(&fx, &viewer).await;

    for uri in [
        "/api/v1/users",
        "/api/v1/roles",
        "/api/v1/permissions/modules",
    ] {
        let (status, body) = call(&fx, "GET", uri, Some(&cookie), None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    }
    for (method, uri, body) in [
        ("GET", format!("/api/v1/users/{viewer}"), None),
        ("GET", "/api/v1/roles/elenco-utenti".to_string(), None),
        (
            "POST",
            "/api/v1/users".to_string(),
            Some(json!({"username": "nuovo1", "display_name": "N"})),
        ),
        (
            "PATCH",
            format!("/api/v1/users/{viewer}"),
            Some(json!({"active": false})),
        ),
        ("DELETE", format!("/api/v1/users/{viewer}"), None),
        (
            "PUT",
            format!("/api/v1/users/{viewer}/roles"),
            Some(json!({"roles": []})),
        ),
        (
            "POST",
            format!("/api/v1/users/{viewer}/password-reset"),
            None,
        ),
        (
            "POST",
            "/api/v1/roles".to_string(),
            Some(json!({"slug": "nuovo", "name": "Nuovo"})),
        ),
        (
            "PATCH",
            "/api/v1/roles/elenco-utenti".to_string(),
            Some(json!({"priority": 11})),
        ),
        ("DELETE", "/api/v1/roles/elenco-utenti".to_string(), None),
    ] {
        let (status, body) = call(&fx, method, &uri, Some(&cookie), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {body}");
        assert_eq!(code(&body), "forbidden", "{method} {uri}");
    }

    // Senza sessione: 401. Una sessione senza permessi vede comunque /me.
    let (status, body) = call(&fx, "GET", "/api/v1/users", None, None).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNAUTHORIZED, "unauthenticated")
    );
    let nobody = add_user(&fx, "nessuno", &[]).await;
    let nobody_cookie = cookie_of(&fx, &nobody).await;
    let (status, body) = call(&fx, "GET", "/api/v1/me", Some(&nobody_cookie), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["permissions"]["Users"], "Nessuno");
}

#[tokio::test]
async fn bad_bodies_are_validation_errors() {
    let fx = fixture().await;
    let (_, cookie) = admin(&fx).await;
    let (status, body) = call(
        &fx,
        "POST",
        "/api/v1/users",
        Some(&cookie),
        Some(json!({"display_name": "Senza nome utente"})),
    )
    .await;
    assert!(status.is_client_error());
    assert_eq!(
        (code(&body), body["error"]["field"].as_str()),
        ("validation", Some("username"))
    );
}

#[tokio::test]
async fn openapi_lists_users_roles_me() {
    let fx = fixture().await;
    let (status, document) = call(&fx, "GET", "/api/v1/openapi.json", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let paths = document["paths"].as_object().unwrap();
    for (path, methods) in [
        ("/api/v1/users", vec!["get", "post"]),
        ("/api/v1/users/{id}", vec!["get", "patch", "delete"]),
        ("/api/v1/users/{id}/roles", vec!["put"]),
        ("/api/v1/users/{id}/password-reset", vec!["post"]),
        ("/api/v1/roles", vec!["get", "post"]),
        ("/api/v1/roles/{slug}", vec!["get", "patch", "delete"]),
        ("/api/v1/permissions/modules", vec!["get"]),
        ("/api/v1/me", vec!["get"]),
        ("/api/v1/me/password", vec!["post"]),
    ] {
        for method in methods {
            assert!(paths[path].get(method).is_some(), "{method} {path}");
        }
    }
    let schemas = document["components"]["schemas"].as_object().unwrap();
    for name in ["UserBody", "RoleBody", "MeBody", "ErrorBody"] {
        assert!(
            schemas.contains_key(name),
            "schema {name}: {:?}",
            schemas.keys()
        );
    }
}

#[test]
fn debug_never_shows_passwords() {
    use yggdrasil_server::api_v1::users::{CreateUserBody, PasswordResetBody, UserWithPassword};
    let create: CreateUserBody = serde_json::from_value(
        json!({"username": "mario", "display_name": "M", "password": "segreta-uno-1"}),
    )
    .unwrap();
    assert!(!format!("{create:?}").contains("segreta-uno-1"));
    let reset: PasswordResetBody =
        serde_json::from_value(json!({"password": "segreta-due-2"})).unwrap();
    assert!(!format!("{reset:?}").contains("segreta-due-2"));
    use yggdrasil_server::api_v1::users::{AuthSourceBody, UserBody};
    let with_password = UserWithPassword {
        user: UserBody {
            id: "1".into(),
            username: "mario".into(),
            display_name: "M".into(),
            email: None,
            active: true,
            auth_source: AuthSourceBody {
                kind: "local".into(),
            },
            must_change_password: true,
            roles: vec![],
            extension: None,
            created_at: "x".into(),
            updated_at: None,
            last_login_at: None,
        },
        generated_password: Some("segreta-tre-3".into()),
    };
    assert!(!format!("{with_password:?}").contains("segreta-tre-3"));
}
