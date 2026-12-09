//! Ingresso Bearer della v1 (Fase 4, pezzo 2, Task 4; spec §9): token
//! creati con i servizi delle applicazioni e rotte reali della v1. Permessi
//! dell'applicazione, codici dei rifiuti, segnalazione dei soli token
//! sbagliati al rilevatore, nessuna cache dell'esito, perimetro (`me`,
//! piattaforma, server function, query string), limiti di frequenza e
//! ultimo uso. Con MongoDB: sotto `flock`.

use crate::api_v1_users::cookie_of;
use crate::users_service::{Fx, actor, add_user, fixture};

use axum::http::{HeaderMap, Request, StatusCode, header};
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module};
use yggdrasil_auth::app_token::{APP_TOKENS_COLLECTION, APPLICATIONS_COLLECTION};
use yggdrasil_db::TenantDocument;
use yggdrasil_server::services::applications::{self, ApplicationPatch, NewApplication, NewToken};

/// IP del client delle richieste di prova.
pub(crate) const CLIENT_IP: [u8; 4] = [203, 0, 113, 7];

/// Risposta: stato, intestazioni e corpo JSON (`Null` se vuoto).
pub(crate) struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Reply {
    pub fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or("")
    }
}

/// Richiesta alla v1 con il router di produzione e l'IP del client.
pub(crate) async fn send(fx: &Fx, mut request: Request<axum::body::Body>) -> Reply {
    request
        .extensions_mut()
        .insert(yggdrasil_server::ClientAddr(IpAddr::from(CLIENT_IP)));
    let response = yggdrasil_server::api_v1::router(fx.state.clone())
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .unwrap();
    Reply {
        status,
        headers,
        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}

/// Richiesta con il solo Bearer (e il corpo JSON, se c'è).
pub(crate) async fn bearer(
    fx: &Fx,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> Reply {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            axum::body::Body::from(body.to_string())
        }
        None => axum::body::Body::empty(),
    };
    send(fx, request.body(body).unwrap()).await
}

/// Applicazione con `grants` e un suo token, create con i servizi da un
/// amministratore con anche i dati personali. Restituisce l'id
/// dell'applicazione, l'id del token e il valore.
pub(crate) async fn app_with_token(
    fx: &Fx,
    name: &str,
    grants: &[(Module, Level)],
) -> (String, String, String) {
    let admin = add_user(
        fx,
        &format!("adm-{}", uuid::Uuid::new_v4().simple()),
        &["tenant-admin", "privacy-admin"],
    )
    .await;
    let actor = actor(fx, &admin).await;
    let app = applications::create_application(
        &fx.state,
        &fx.tenant,
        &actor,
        NewApplication {
            name: name.to_string(),
            description: None,
            grants: grants
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
                .collect(),
        },
    )
    .await
    .unwrap();
    let created =
        applications::create_token(&fx.state, &fx.tenant, &actor, &app.id, NewToken::default())
            .await
            .unwrap();
    (app.id, created.token.id, created.value)
}

/// Eventi della sorgente `api` nel rilevatore.
fn api_events(fx: &Fx) -> usize {
    fx.state
        .security
        .recent_events()
        .iter()
        .filter(|row| row.source == "api")
        .count()
}

/// Attende (al più due secondi) che il rilevatore abbia `count` eventi
/// `api`: la segnalazione gira in un task.
async fn wait_api_events(fx: &Fx, count: usize) {
    for _ in 0..200 {
        if api_events(fx) >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("eventi api: {} invece di {count}", api_events(fx));
}

/// Lascia girare i task di segnalazione già lanciati.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(200)).await;
}

fn www_authenticate(reply: &Reply) -> &str {
    reply
        .headers
        .get(header::WWW_AUTHENTICATE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
}

#[tokio::test]
async fn bearer_ok_and_permissions() {
    let fx = fixture().await;
    let (app_id, token_id, value) =
        app_with_token(&fx, "Centralino", &[(Module::Cdr, Level::Lettura)]).await;

    let reply = bearer(&fx, "GET", "/api/v1/users", &value, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.code(), "forbidden");

    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["kind"], "application");
    assert_eq!(reply.body["application"]["id"], app_id.as_str());
    assert_eq!(reply.body["application"]["name"], "Centralino");
    assert_eq!(reply.body["token"]["id"], token_id.as_str());
    assert_eq!(
        reply.body["token"]["prefix"],
        format!("yggt_acme_{token_id}")
    );
    assert_eq!(reply.body["token"]["expires_at"], Value::Null);
    assert_eq!(reply.body["permissions"]["Cdr"], "Lettura");
    assert_eq!(reply.body["permissions"]["Users"], "Nessuno");
    assert_eq!(reply.body["permissions"]["Applications"], "Nessuno");
    assert_eq!(reply.body["permissions"]["Extensions"], "Nessuno");
    assert!(reply.body.get("user_id").is_none(), "{}", reply.body);
    assert!(!reply.body.to_string().contains(&value));
}

#[tokio::test]
async fn wrong_secret_reported_to_detector() {
    let fx = fixture().await;
    let (_, token_id, value) = app_with_token(&fx, "App", &[]).await;
    let secret = value.rsplit('_').next().unwrap();
    let wrong_secret = secret
        .chars()
        .map(|c| if c == 'a' { 'b' } else { 'a' })
        .collect::<String>();
    let wrong = format!("yggt_acme_{token_id}_{wrong_secret}");

    let reply = bearer(&fx, "GET", "/api/v1/credential", &wrong, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");
    assert!(
        www_authenticate(&reply).starts_with("Bearer"),
        "{:?}",
        reply.headers
    );
    wait_api_events(&fx, 1).await;
    let events = fx.state.security.recent_events();
    assert!(
        events
            .iter()
            .any(|row| row.source == "api" && row.ip == IpAddr::from(CLIENT_IP)),
        "{events:?}"
    );
}

#[tokio::test]
async fn malformed_bearer_401_reported() {
    let fx = fixture().await;
    for (index, raw) in ["abc", "yggt_acme_xyz", "yggt_nessuno_0123456789abcdef_x"]
        .into_iter()
        .enumerate()
    {
        let reply = bearer(&fx, "GET", "/api/v1/credential", raw, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{raw}");
        assert_eq!(reply.code(), "unauthenticated", "{raw}");
        wait_api_events(&fx, index + 1).await;
    }
}

#[tokio::test]
async fn expired_or_revoked_not_reported() {
    let fx = fixture().await;
    let tokens = fx.tenant.db.collection::<Document>(APP_TOKENS_COLLECTION);

    let (_, expired_id, expired) = app_with_token(&fx, "Scaduta", &[]).await;
    tokens
        .update_one(
            doc! { "_id": &expired_id },
            doc! { "$set": { "expires_at": DateTime::from_millis(1) } },
        )
        .await
        .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &expired, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "token_expired");
    assert!(www_authenticate(&reply).starts_with("Bearer"));

    let (_, revoked_id, revoked) = app_with_token(&fx, "Revocata", &[]).await;
    tokens
        .update_one(
            doc! { "_id": &revoked_id },
            doc! { "$set": { "revoked_at": DateTime::now(), "revoked_by": "x" } },
        )
        .await
        .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &revoked, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "token_revoked");

    let (app_id, _, disabled) = app_with_token(&fx, "Sospesa", &[]).await;
    fx.tenant
        .db
        .collection::<Document>(APPLICATIONS_COLLECTION)
        .update_one(
            doc! { "_id": &app_id },
            doc! { "$set": { "active": false } },
        )
        .await
        .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &disabled, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "application_disabled");

    settle().await;
    assert_eq!(api_events(&fx), 0);
}

/// Amministratore del tenant come attore dei servizi.
async fn admin_actor(fx: &Fx) -> yggdrasil_server::services::actor::Actor {
    let id = add_user(
        fx,
        &format!("ta-{}", uuid::Uuid::new_v4().simple()),
        &["tenant-admin"],
    )
    .await;
    actor(fx, &id).await
}

#[tokio::test]
async fn revoked_token_refused_next_request() {
    let fx = fixture().await;
    let (app_id, token_id, value) = app_with_token(&fx, "App", &[]).await;
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    let admin = admin_actor(&fx).await;
    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app_id, &token_id)
        .await
        .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "token_revoked");
}

#[tokio::test]
async fn disabled_app_refused_next_request() {
    let fx = fixture().await;
    let (app_id, _, value) = app_with_token(&fx, "App", &[]).await;
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    let admin = admin_actor(&fx).await;
    applications::update_application(
        &fx.state,
        &fx.tenant,
        &admin,
        &app_id,
        ApplicationPatch {
            active: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "application_disabled");
}

#[tokio::test]
async fn deleted_app_refused() {
    let fx = fixture().await;
    let (app_id, _, value) = app_with_token(&fx, "App", &[]).await;
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    let admin = admin_actor(&fx).await;
    applications::delete_application(&fx.state, &fx.tenant, &admin, &app_id)
        .await
        .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");
}

#[tokio::test]
async fn suspended_tenant_bearer_401() {
    let fx = fixture().await;
    let (_, _, value) = app_with_token(&fx, "App", &[]).await;
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    fx.state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .update_one(
            doc! { "_id": "acme" },
            doc! { "$set": { "status": "suspended" } },
        )
        .await
        .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");
}

#[tokio::test]
async fn expired_token_401() {
    let fx = fixture().await;
    let (_, token_id, value) = app_with_token(&fx, "App", &[]).await;
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    // La scadenza arriva fra una richiesta e l'altra.
    fx.tenant
        .db
        .collection::<Document>(APP_TOKENS_COLLECTION)
        .update_one(
            doc! { "_id": &token_id },
            doc! { "$set": { "expires_at": DateTime::from_millis(DateTime::now().timestamp_millis() - 1) } },
        )
        .await
        .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "token_expired");
}

#[tokio::test]
async fn bearer_wins_over_cookie() {
    let fx = fixture().await;
    let user = add_user(&fx, "admin", &["tenant-admin"]).await;
    let cookie = cookie_of(&fx, &user).await;
    let request = |auth: Option<&str>| {
        let mut request = Request::builder()
            .uri("/api/v1/credential")
            .header(header::COOKIE, &cookie);
        if let Some(auth) = auth {
            request = request.header(header::AUTHORIZATION, auth);
        }
        request.body(axum::body::Body::empty()).unwrap()
    };
    let reply = send(&fx, request(None)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["kind"], "session");

    let reply = send(
        &fx,
        request(Some("Bearer yggt_acme_0123456789abcdef_sbagliato")),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");
    // Uno schema diverso da Bearer: 401, niente ripiego sul cookie.
    let reply = send(&fx, request(Some("Basic YWRtaW46eA=="))).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");
}

#[tokio::test]
async fn tenant_header_mismatch_bearer() {
    let fx = fixture().await;
    let (_, _, value) = app_with_token(&fx, "App", &[]).await;
    let request = |tenant: &str| {
        Request::builder()
            .uri("/api/v1/credential")
            .header(header::AUTHORIZATION, format!("Bearer {value}"))
            .header("Yggdrasil-Tenant", tenant)
            .body(axum::body::Body::empty())
            .unwrap()
    };
    let reply = send(&fx, request("altro")).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "tenant_mismatch");
    let reply = send(&fx, request("acme")).await;
    assert_eq!(reply.status, StatusCode::OK);
}

#[tokio::test]
async fn bearer_on_me_403_user_required() {
    let fx = fixture().await;
    let (_, _, value) = app_with_token(&fx, "App", &[]).await;
    let reply = bearer(&fx, "GET", "/api/v1/me", &value, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "user_required");
    let reply = bearer(
        &fx,
        "POST",
        "/api/v1/me/password",
        &value,
        Some(json!({"current_password": "a", "new_password": "b"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "user_required");
}

#[tokio::test]
async fn bearer_on_platform_401() {
    let fx = fixture().await;
    let (_, _, value) = app_with_token(&fx, "App", &[]).await;
    for (method, uri) in [
        ("GET", "/api/v1/platform/tenants/acme/users"),
        ("GET", "/api/v1/platform/tenants/acme/roles"),
    ] {
        let reply = bearer(&fx, method, uri, &value, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(reply.code(), "unauthenticated", "{uri}");
    }
}

#[tokio::test]
async fn bearer_on_server_fn_ignored() {
    let fx = fixture().await;
    // Il token ha `Cdr: Scrittura`: la ricerca dello storico del pannello
    // (`Cdr: Lettura`) gli sarebbe concessa se il Bearer contasse.
    let (_, _, value) = app_with_token(&fx, "App", &[(Module::Cdr, Level::Scrittura)]).await;
    let call = |auth: Option<String>| {
        let mut request = Request::builder()
            .method("POST")
            .uri("/api/cdr_search")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::HOST, "pbx.example.it:8443");
        if let Some(auth) = auth {
            request = request.header(header::AUTHORIZATION, auth);
        }
        request
            .body(axum::body::Body::from(
                "tenant=acme&number=&from=&to=&direction=&outcome=&page=1",
            ))
            .unwrap()
    };
    let run = |request: Request<axum::body::Body>| {
        let state = fx.state.clone();
        async move {
            let mut request = request;
            request
                .extensions_mut()
                .insert(yggdrasil_server::ClientAddr(IpAddr::from(CLIENT_IP)));
            let response = yggdrasil_server::app_router(state)
                .oneshot(request)
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
                .await
                .unwrap();
            (status, bytes)
        }
    };
    let without = run(call(None)).await;
    let with = run(call(Some(format!("Bearer {value}")))).await;
    assert!(!without.0.is_success(), "{:?}", without.0);
    assert_eq!(with.0, without.0);
    assert_eq!(with.1, without.1);
}

#[tokio::test]
async fn token_in_query_ignored() {
    let fx = fixture().await;
    let (_, _, value) = app_with_token(&fx, "App", &[]).await;
    let reply = send(
        &fx,
        Request::builder()
            .uri(format!("/api/v1/credential?access_token={value}"))
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");
}

#[tokio::test]
async fn no_origin_check_for_bearer() {
    let fx = fixture().await;
    let (_, _, value) = app_with_token(&fx, "App", &[]).await;
    // Con il Bearer la richiesta arriva alla rotta, che la rifiuta perché
    // è solo per gli utenti: il controllo d'origine non c'entra.
    let reply = send(
        &fx,
        Request::builder()
            .method("POST")
            .uri("/api/v1/me/password")
            .header(header::AUTHORIZATION, format!("Bearer {value}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("Sec-Fetch-Site", "cross-site")
            .body(axum::body::Body::from(
                json!({"current_password": "a", "new_password": "b"}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(reply.code(), "user_required", "{}", reply.body);

    // La sessione invece resta soggetta al controllo d'origine.
    let user = add_user(&fx, "admin", &["tenant-admin"]).await;
    let cookie = cookie_of(&fx, &user).await;
    let reply = send(
        &fx,
        Request::builder()
            .method("POST")
            .uri("/api/v1/me/password")
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .header("Sec-Fetch-Site", "cross-site")
            .body(axum::body::Body::from(
                json!({"current_password": "a", "new_password": "b"}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "forbidden");
}

#[tokio::test]
async fn rate_limited_429_retry_after() {
    let fx = fixture().await;
    let (_, _, value) = app_with_token(&fx, "App", &[]).await;
    // Il secchiello parte pieno (60): le prime 60 passano. Durante il giro
    // ne rientrano 10 al secondo, quindi il 429 arriva alla 61ª o poco dopo.
    for index in 0..60 {
        let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
        assert_eq!(reply.status, StatusCode::OK, "richiesta {}", index + 1);
    }
    let mut limited = None;
    for _ in 0..200 {
        let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
        if reply.status == StatusCode::TOO_MANY_REQUESTS {
            limited = Some(reply);
            break;
        }
    }
    let reply = limited.expect("nessun 429");
    assert_eq!(reply.code(), "rate_limited");
    let retry: u64 = reply
        .headers
        .get(header::RETRY_AFTER)
        .unwrap()
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(retry >= 1);
    // Un 429 non conta per il blocco.
    settle().await;
    assert_eq!(api_events(&fx), 0);
}

#[tokio::test]
async fn unknown_tokens_not_tracked_by_limits() {
    let fx = fixture().await;
    let tracked = || fx.state.security.api_limits.lock().unwrap().tracked();
    for index in 0..20 {
        let raw = format!("yggt_acme_{index:016x}_{}", "x".repeat(43));
        let reply = bearer(&fx, "GET", "/api/v1/credential", &raw, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(tracked(), 0);
    let (_, _, value) = app_with_token(&fx, "App", &[]).await;
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(tracked(), 1);
}

/// I rifiuti con il segreto giusto passano dal secchiello: un token
/// revocato o con il tenant sbagliato non aggira il limite, e a secchiello
/// vuoto la risposta è 429 prima del rifiuto di stato o di tenant.
#[tokio::test]
async fn refused_known_tokens_rate_limited() {
    let fx = fixture().await;
    let drain = |token_id: &str| {
        let mut limits = fx.state.security.api_limits.lock().unwrap();
        while limits.check(token_id, std::time::Instant::now()).is_ok() {}
    };

    // Tenant diverso: prima 403, a secchiello vuoto 429.
    let (_, token_id, value) = app_with_token(&fx, "App", &[]).await;
    let mismatch = || {
        Request::builder()
            .uri("/api/v1/credential")
            .header(header::AUTHORIZATION, format!("Bearer {value}"))
            .header("Yggdrasil-Tenant", "altro")
            .body(axum::body::Body::empty())
            .unwrap()
    };
    let reply = send(&fx, mismatch()).await;
    assert_eq!(reply.code(), "tenant_mismatch");
    drain(&token_id);
    let reply = send(&fx, mismatch()).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(reply.code(), "rate_limited");

    // Token revocato: la richiesta consuma un gettone e, a secchiello
    // vuoto, dà 429.
    let (app_id, token_id, value) = app_with_token(&fx, "Altra", &[]).await;
    let admin = admin_actor(&fx).await;
    applications::revoke_token(&fx.state, &fx.tenant, &admin, &app_id, &token_id)
        .await
        .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.code(), "token_revoked");
    drain(&token_id);
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(reply.code(), "rate_limited");
    settle().await;
    assert_eq!(api_events(&fx), 0);
}

#[tokio::test]
async fn last_used_updated_once() {
    let fx = fixture().await;
    let (_, token_id, value) = app_with_token(&fx, "App", &[]).await;
    let last_used = || async {
        fx.tenant
            .db
            .collection::<Document>(APP_TOKENS_COLLECTION)
            .find_one(doc! { "_id": &token_id })
            .await
            .unwrap()
            .unwrap()
            .get_datetime("last_used_at")
            .ok()
            .copied()
    };
    assert_eq!(last_used().await, None);
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    let first = last_used().await.expect("last_used_at scritto alla prima");
    tokio::time::sleep(Duration::from_millis(20)).await;
    let reply = bearer(&fx, "GET", "/api/v1/credential", &value, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(last_used().await, Some(first));
}
