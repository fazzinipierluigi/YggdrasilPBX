//! Ingresso della v1 con un token personale (pezzo 10, Task 3; spec §11):
//! token creati con il servizio del Task 2 e rotte reali della v1.
//! Credenziale corrente, rotte `me` con e senza `me_access`, perimetro della
//! sola sessione (Review Focus 1), codici dei rifiuti e rilevamento, prefissi
//! che non scambiano collezione (Review Focus 2), secchiello `personal:<id>`,
//! tenant atteso, permessi che seguono i ruoli, attore dell'audit e nessun
//! valore nei log (Review Focus 5). Con MongoDB: sotto `flock`.

use crate::api_v1_bearer::{CLIENT_IP, Reply, app_with_token, bearer, send};
use crate::api_v1_users::cookie_of;
use crate::config_v1::capture_logs;
use crate::users_service::{Fx, actor, add_role, add_user, fixture};

use axum::http::{Request, StatusCode, header};
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::time::{Duration, Instant, SystemTime};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, assign_roles};
use yggdrasil_auth::app_token::APP_TOKENS_COLLECTION;
use yggdrasil_auth::personal_token::PERSONAL_TOKENS_COLLECTION;
use yggdrasil_server::services::actor::Actor;
use yggdrasil_server::services::api_limits::ApiLimits;
use yggdrasil_server::services::audit;
use yggdrasil_server::services::personal_tokens::{
    self, CreatedPersonalToken, NewPersonalToken, limit_key,
};

/// Ruolo che apre i token personali, con qualche modulo in più (e `Users`,
/// che a un token non arriva mai).
pub(crate) const TOKEN_ROLE: &str = "tokens";

/// Il ruolo [`TOKEN_ROLE`], se non c'è già.
pub(crate) async fn token_role(fx: &Fx) {
    let exists = fx
        .tenant
        .db
        .collection::<Document>("roles")
        .find_one(doc! { "_id": TOKEN_ROLE })
        .await
        .unwrap()
        .is_some();
    if !exists {
        add_role(
            fx,
            TOKEN_ROLE,
            10,
            &[
                (Module::PersonalTokens, Level::Scrittura),
                (Module::Contacts, Level::Scrittura),
                (Module::Cdr, Level::Lettura),
                (Module::Extensions, Level::Scrittura),
                (Module::ActiveCalls, Level::Elenco),
                (Module::PersonalData, Level::Lettura),
                (Module::Users, Level::Lettura),
            ],
        )
        .await;
    }
}

/// Utente con il ruolo [`TOKEN_ROLE`]: id e attore.
pub(crate) async fn token_user(fx: &Fx, username: &str) -> (String, Actor) {
    token_role(fx).await;
    let id = add_user(fx, username, &[TOKEN_ROLE]).await;
    let actor = actor(fx, &id).await;
    (id, actor)
}

fn in_secs(secs: u64) -> DateTime {
    DateTime::from_system_time(SystemTime::now() + Duration::from_secs(secs))
}

/// Token personale creato con il servizio: `grants` `None` = tutti i
/// permessi dell'utente.
pub(crate) async fn personal_token(
    fx: &Fx,
    actor: &Actor,
    grants: Option<&[(Module, Level)]>,
    me_access: bool,
) -> CreatedPersonalToken {
    personal_tokens::create_token(
        &fx.state,
        &fx.tenant,
        actor,
        NewPersonalToken {
            label: Some("prova".to_string()),
            expires_at: in_secs(30 * 86_400),
            grants: grants.map(|grants| {
                grants
                    .iter()
                    .map(|(module, level)| GrantEntry {
                        module: *module,
                        level: *level,
                    })
                    .collect()
            }),
            me_access,
        },
    )
    .await
    .unwrap()
}

/// Amministratore del tenant (con i dati personali) come attore.
async fn admin_actor(fx: &Fx) -> Actor {
    let id = add_user(
        fx,
        &format!("adm-{}", uuid::Uuid::new_v4().simple()),
        &["tenant-admin", "privacy-admin"],
    )
    .await;
    actor(fx, &id).await
}

async fn set_doc(fx: &Fx, collection: &str, id: &str, update: Document) {
    fx.tenant
        .db
        .collection::<Document>(collection)
        .update_one(doc! { "_id": id }, update)
        .await
        .unwrap();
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

fn secret_of(value: &str) -> &str {
    value.rsplit('_').next().unwrap()
}

// ------------------------------------------------------------ credenziale

#[tokio::test]
async fn credential_personal_body() {
    let fx = fixture().await;
    let (id, actor) = token_user(&fx, "mario").await;
    fx.tenant
        .db
        .collection::<Document>("extensions")
        .insert_one(doc! { "_id": "201", "user_id": &id })
        .await
        .unwrap();

    // A: tutti i permessi dell'utente, interno legato.
    let all = personal_token(&fx, &actor, None, true).await;
    let reply = bearer(&fx, "GET", "/api/v1/credential", &all.value, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert_eq!(body["kind"], "personal");
    assert_eq!(body["user_id"], id.as_str());
    assert_eq!(body["username"], "mario");
    assert_eq!(body["token"]["id"], all.token.id.as_str());
    assert_eq!(
        body["token"]["prefix"],
        format!("yggp_acme_{}", all.token.id)
    );
    assert!(body["token"]["expires_at"].is_string(), "{body}");
    assert_eq!(body["me_access"], true);
    assert_eq!(body["extension"], "201");
    assert!(body.get("application").is_none(), "{body}");
    assert!(body.get("value").is_none(), "{body}");
    assert!(body["token"].get("value").is_none(), "{body}");
    assert_eq!(body["permissions"]["Contacts"], "Scrittura");
    assert_eq!(body["permissions"]["Cdr"], "Lettura");
    assert_eq!(body["permissions"]["Extensions"], "Scrittura");
    // Mai concessi a un token personale (§6.3).
    assert_eq!(body["permissions"]["Users"], "Nessuno");
    assert_eq!(body["permissions"]["Applications"], "Nessuno");
    assert_eq!(body["permissions"]["PersonalTokens"], "Nessuno");
    assert_eq!(body["permissions"]["Queues"], "Nessuno");
    let text = body.to_string();
    assert!(!text.contains(&all.value));
    assert!(!text.contains(secret_of(&all.value)));

    // B: sottoinsieme, senza dati personali, nessun interno legato.
    fx.tenant
        .db
        .collection::<Document>("extensions")
        .delete_one(doc! { "_id": "201" })
        .await
        .unwrap();
    let some = personal_token(&fx, &actor, Some(&[(Module::Cdr, Level::Elenco)]), false).await;
    let reply = bearer(&fx, "GET", "/api/v1/credential", &some.value, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert_eq!(body["me_access"], false);
    assert!(body.get("extension").is_some(), "{body}");
    assert_eq!(body["extension"], Value::Null);
    assert_eq!(body["permissions"]["Cdr"], "Elenco");
    assert_eq!(body["permissions"]["Contacts"], "Nessuno");

    // Sessione e applicazione senza i campi nuovi.
    let cookie = cookie_of(&fx, &id).await;
    let reply = send(
        &fx,
        Request::builder()
            .uri("/api/v1/credential")
            .header(header::COOKIE, cookie)
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(reply.body["kind"], "session");
    assert!(reply.body.get("me_access").is_none(), "{}", reply.body);
    assert!(reply.body.get("extension").is_none(), "{}", reply.body);
    let (_, _, app) = app_with_token(&fx, "App", &[]).await;
    let reply = bearer(&fx, "GET", "/api/v1/credential", &app, None).await;
    assert_eq!(reply.body["kind"], "application");
    assert!(reply.body.get("me_access").is_none(), "{}", reply.body);
    assert!(reply.body.get("extension").is_none(), "{}", reply.body);
}

// ------------------------------------------------------------------ me

#[tokio::test]
async fn me_with_and_without_me_access() {
    let fx = fixture().await;
    let (id, actor) = token_user(&fx, "mario").await;
    let full = personal_token(&fx, &actor, None, true).await;
    let narrow = personal_token(&fx, &actor, Some(&[(Module::Cdr, Level::Elenco)]), true).await;
    let closed = personal_token(&fx, &actor, Some(&[(Module::Cdr, Level::Lettura)]), false).await;

    let reply = bearer(&fx, "GET", "/api/v1/me", &full.value, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["id"], id.as_str());
    assert_eq!(reply.body["username"], "mario");
    assert_eq!(reply.body["permissions"]["Cdr"], "Lettura");
    assert_eq!(reply.body["permissions"]["Users"], "Nessuno");
    assert_eq!(reply.body["permissions"]["PersonalTokens"], "Nessuno");
    // I livelli del token, non quelli dell'utente.
    let reply = bearer(&fx, "GET", "/api/v1/me", &narrow.value, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["permissions"]["Cdr"], "Elenco");
    assert_eq!(reply.body["permissions"]["Contacts"], "Nessuno");
    for uri in ["/api/v1/me/contacts", "/api/v1/me/settings"] {
        let reply = bearer(&fx, "GET", uri, &full.value, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}: {}", reply.body);
    }
    let reply = bearer(
        &fx,
        "POST",
        "/api/v1/me/contacts",
        &full.value,
        Some(json!({"first_name": "Anna", "numbers": [{"type": "casa", "number": "+39 02 12345678"}]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);

    // Senza `me_access`: 403 `forbidden` su ogni rotta `me`.
    for (method, uri) in [
        ("GET", "/api/v1/me"),
        ("GET", "/api/v1/me/contacts"),
        ("GET", "/api/v1/me/settings"),
    ] {
        let reply = bearer(&fx, method, uri, &closed.value, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri}");
        assert_eq!(reply.code(), "forbidden", "{uri}");
    }

    // Applicazione: 403 `user_required`, come prima.
    let (_, _, app) = app_with_token(&fx, "App", &[(Module::Contacts, Level::Scrittura)]).await;
    for uri in ["/api/v1/me", "/api/v1/me/contacts", "/api/v1/me/settings"] {
        let reply = bearer(&fx, "GET", uri, &app, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri}");
        assert_eq!(reply.code(), "user_required", "{uri}");
    }

    // Sessione invariata: i livelli della sessione.
    let cookie = cookie_of(&fx, &id).await;
    let session = |uri: &str| {
        Request::builder()
            .uri(uri)
            .header(header::COOKIE, &cookie)
            .body(axum::body::Body::empty())
            .unwrap()
    };
    let reply = send(&fx, session("/api/v1/me")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["permissions"]["Users"], "Lettura");
    let reply = send(&fx, session("/api/v1/me/contacts")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    // Con l'obbligo di cambio password: solo `GET /api/v1/me`.
    set_doc(
        &fx,
        "users",
        &id,
        doc! { "$set": { "must_change_password": true } },
    )
    .await;
    let reply = send(&fx, session("/api/v1/me")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for uri in ["/api/v1/me/contacts", "/api/v1/me/settings"] {
        let reply = send(&fx, session(uri)).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{uri}");
        assert_eq!(reply.code(), "password_change_required", "{uri}");
    }
}

// ------------------------------------------------- perimetro della sessione

/// Review Focus 1. Regola: la guardia di rotta viene prima dell'estrattore
/// (spec §12.1, §24.4), quindi sulle rotte protette da un modulo mai
/// concesso a un token personale (`Users`, `Applications`, e i webhook che
/// stanno sotto `Applications`) la risposta è 403 `forbidden` della
/// guardia; sulle rotte della sola sessione senza guardia, o con una
/// guardia che il token supera (`Extensions: Scrittura`), è 403
/// `session_required` di `V1User`. Piattaforma e server function del
/// pannello non leggono il Bearer: 401. Nessuna scrittura.
#[tokio::test]
async fn personal_bearer_never_reaches_session_only() {
    let fx = fixture().await;
    let (id, actor) = token_user(&fx, "mario").await;
    let other = add_user(&fx, "luigi", &[]).await;
    fx.tenant
        .db
        .collection::<Document>("extensions")
        .insert_one(doc! { "_id": "201", "user_id": &id })
        .await
        .unwrap();
    let token = personal_token(&fx, &actor, None, true).await;
    let value = token.value.as_str();

    let session_required = [
        (
            "POST",
            "/api/v1/me/password",
            Some(json!({"current_password": "a", "new_password": "bbbbbbbbbbbbbbbb"})),
        ),
        (
            "PUT",
            "/api/v1/extensions/201/user",
            Some(json!({"user_id": other})),
        ),
        // Lo scollegamento è lo stesso `PUT` con `user_id: null`.
        (
            "PUT",
            "/api/v1/extensions/201/user",
            Some(json!({"user_id": null})),
        ),
    ];
    for (method, uri, body) in session_required {
        let reply = bearer(&fx, method, uri, value, body).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "session_required", "{method} {uri}");
    }
    let forbidden = [
        ("GET", "/api/v1/users", None),
        (
            "POST",
            "/api/v1/users",
            Some(json!({"username": "nuovo", "display_name": "Nuovo"})),
        ),
        ("POST", "/api/v1/applications", Some(json!({"name": "X"}))),
        ("GET", "/api/v1/applications", None),
        ("GET", "/api/v1/applications/a1/webhooks", None),
        (
            "POST",
            "/api/v1/applications/a1/webhooks",
            Some(json!({"url": "https://example.com/h", "events": ["*"]})),
        ),
    ];
    for (method, uri, body) in forbidden {
        let reply = bearer(&fx, method, uri, value, body).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "forbidden", "{method} {uri}");
    }
    for uri in [
        "/api/v1/platform/tenants/acme/users",
        "/api/v1/platform/tenants/acme/roles",
    ] {
        let reply = bearer(&fx, "GET", uri, value, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(reply.code(), "unauthenticated", "{uri}");
    }

    // Server function del pannello: il Bearer non conta, la risposta è
    // quella senza credenziale.
    let call = |auth: Option<String>| {
        let mut request = Request::builder()
            .method("POST")
            .uri("/api/personal_me")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::HOST, "pbx.example.it:8443");
        if let Some(auth) = auth {
            request = request.header(header::AUTHORIZATION, auth);
        }
        request.body(axum::body::Body::from("tenant=acme")).unwrap()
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
    assert_eq!(without.0, StatusCode::UNAUTHORIZED);
    assert_eq!(with.0, without.0);
    assert_eq!(with.1, without.1);

    // Nessuna scrittura: il legame e la password restano.
    let ext = fx
        .tenant
        .db
        .collection::<Document>("extensions")
        .find_one(doc! { "_id": "201" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ext.get_str("user_id").unwrap(), id);
    let reply = bearer(&fx, "GET", "/api/v1/credential", value, None).await;
    assert_eq!(reply.status, StatusCode::OK);
}

// --------------------------------------------------------------- rifiuti

#[tokio::test]
async fn rejection_codes() {
    let fx = fixture().await;
    token_role(&fx).await;
    add_role(
        &fx,
        "no-tokens",
        10,
        &[(Module::Contacts, Level::Scrittura)],
    )
    .await;
    let mut cases = Vec::new();
    for case in [
        "expired",
        "revoked",
        "disabled",
        "not_allowed",
        "must_change",
    ] {
        let (id, actor) = token_user(&fx, case).await;
        let token = personal_token(&fx, &actor, None, true).await;
        let ok = bearer(&fx, "GET", "/api/v1/credential", &token.value, None).await;
        assert_eq!(ok.status, StatusCode::OK, "{case}");
        match case {
            "expired" => {
                set_doc(
                    &fx,
                    PERSONAL_TOKENS_COLLECTION,
                    &token.token.id,
                    doc! { "$set": { "expires_at": DateTime::from_millis(1) } },
                )
                .await
            }
            "revoked" => {
                personal_tokens::revoke_own(&fx.state, &fx.tenant, &actor, &token.token.id)
                    .await
                    .unwrap()
            }
            "disabled" => set_doc(&fx, "users", &id, doc! { "$set": { "active": false } }).await,
            "not_allowed" => assign_roles(
                &fx.state.mongo,
                &fx.tenant.slug,
                &id,
                vec!["no-tokens".to_string()],
            )
            .await
            .unwrap(),
            _ => {
                set_doc(
                    &fx,
                    "users",
                    &id,
                    doc! { "$set": { "must_change_password": true } },
                )
                .await
            }
        }
        cases.push((case, token.token.id, token.value));
    }
    // Secchielli vuotati: quelli che ci saranno vengono dai rifiuti.
    *fx.state.security.api_limits.lock().unwrap() = ApiLimits::default();
    let expected = [
        ("expired", StatusCode::UNAUTHORIZED, "token_expired"),
        ("revoked", StatusCode::UNAUTHORIZED, "token_revoked"),
        ("disabled", StatusCode::UNAUTHORIZED, "user_disabled"),
        ("not_allowed", StatusCode::UNAUTHORIZED, "token_not_allowed"),
        (
            "must_change",
            StatusCode::FORBIDDEN,
            "password_change_required",
        ),
    ];
    for ((case, _, value), (name, status, code)) in cases.iter().zip(expected) {
        assert_eq!(*case, name);
        let reply = bearer(&fx, "GET", "/api/v1/credential", value, None).await;
        assert_eq!(reply.status, status, "{case}: {}", reply.body);
        assert_eq!(reply.code(), code, "{case}");
        if status == StatusCode::UNAUTHORIZED {
            assert!(www_authenticate(&reply).starts_with("Bearer"), "{case}");
        }
    }
    // I rifiuti dopo il segreto giusto non vanno al rilevamento.
    settle().await;
    assert_eq!(api_events(&fx), 0);
    // Consumano invece il secchiello `personal:<id>`: cinque chiavi, e un
    // gettone chiesto con la chiave di ciascun token non ne crea altre.
    {
        let mut limits = fx.state.security.api_limits.lock().unwrap();
        assert_eq!(limits.tracked(), cases.len());
        for (case, token_id, _) in &cases {
            assert!(
                limits.check(&limit_key(token_id), Instant::now()).is_ok(),
                "{case}"
            );
            assert_eq!(limits.tracked(), cases.len(), "{case}");
        }
    }

    // Utente cancellato (il documento del token resta) e segreto sbagliato:
    // `unauthenticated`, al rilevamento.
    let (id, actor) = token_user(&fx, "cancellato").await;
    let gone = personal_token(&fx, &actor, None, true).await;
    fx.tenant
        .db
        .collection::<Document>("users")
        .delete_one(doc! { "_id": &id })
        .await
        .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &gone.value, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");
    assert!(www_authenticate(&reply).starts_with("Bearer"));
    wait_api_events(&fx, 1).await;

    let (_, actor) = token_user(&fx, "sbagliato").await;
    let token = personal_token(&fx, &actor, None, true).await;
    let wrong = format!("yggp_acme_{}_{}", token.token.id, "a".repeat(43));
    let reply = bearer(&fx, "GET", "/api/v1/credential", &wrong, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "unauthenticated");
    assert!(www_authenticate(&reply).starts_with("Bearer"));
    wait_api_events(&fx, 2).await;
    settle().await;
    assert_eq!(api_events(&fx), 2);
}

/// Review Focus 2: il prefisso sceglie la collezione, un token con il
/// prefisso dell'altro tipo non si trova.
#[tokio::test]
async fn prefix_never_crosses_collections() {
    let fx = fixture().await;
    let (_, actor) = token_user(&fx, "mario").await;
    let personal = personal_token(&fx, &actor, None, true).await;
    let (_, app_id, app) = app_with_token(&fx, "App", &[(Module::Cdr, Level::Lettura)]).await;

    let swapped_personal = format!(
        "yggt_acme_{}_{}",
        personal.token.id,
        secret_of(&personal.value)
    );
    let swapped_app = format!("yggp_acme_{app_id}_{}", secret_of(&app));
    for (index, raw) in [swapped_personal, swapped_app].iter().enumerate() {
        let reply = bearer(&fx, "GET", "/api/v1/credential", raw, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{index}");
        assert_eq!(reply.code(), "unauthenticated", "{index}");
        wait_api_events(&fx, index + 1).await;
    }
    // Nessun secchiello per i token non riconosciuti.
    assert_eq!(fx.state.security.api_limits.lock().unwrap().tracked(), 0);
    // Gli originali funzionano, ciascuno nel suo secchiello.
    let reply = bearer(&fx, "GET", "/api/v1/credential", &personal.value, None).await;
    assert_eq!(reply.body["kind"], "personal");
    let reply = bearer(&fx, "GET", "/api/v1/credential", &app, None).await;
    assert_eq!(reply.body["kind"], "application");
    assert_eq!(fx.state.security.api_limits.lock().unwrap().tracked(), 2);
}

#[tokio::test]
async fn bucket_is_personal_key() {
    let fx = fixture().await;
    let (_, actor) = token_user(&fx, "mario").await;
    let personal = personal_token(&fx, &actor, None, true).await;
    let id = personal.token.id.clone();
    // Un token d'applicazione con lo stesso id: si sposta il suo documento.
    let (_, app_token_id, app) = app_with_token(&fx, "App", &[]).await;
    let tokens = fx.tenant.db.collection::<Document>(APP_TOKENS_COLLECTION);
    let mut moved = tokens
        .find_one(doc! { "_id": &app_token_id })
        .await
        .unwrap()
        .unwrap();
    moved.insert("_id", id.as_str());
    tokens.insert_one(moved).await.unwrap();
    tokens
        .delete_one(doc! { "_id": &app_token_id })
        .await
        .unwrap();
    let app = format!("yggt_acme_{id}_{}", secret_of(&app));
    let reply = bearer(&fx, "GET", "/api/v1/credential", &app, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // Il secchiello parte pieno (60): il 429 arriva alla 61ª o poco dopo.
    for index in 0..60 {
        let reply = bearer(&fx, "GET", "/api/v1/credential", &personal.value, None).await;
        assert_eq!(reply.status, StatusCode::OK, "richiesta {}", index + 1);
    }
    let mut limited = None;
    for _ in 0..200 {
        let reply = bearer(&fx, "GET", "/api/v1/credential", &personal.value, None).await;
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
    // L'applicazione con lo stesso id ha il suo secchiello (chiave nuda),
    // pieno: due chiavi distinte, `<id>` e `personal:<id>`.
    let reply = bearer(&fx, "GET", "/api/v1/credential", &app, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["kind"], "application");
    assert_eq!(fx.state.security.api_limits.lock().unwrap().tracked(), 2);
    assert_eq!(limit_key(&id), format!("personal:{id}"));
    settle().await;
    assert_eq!(api_events(&fx), 0);
}

#[tokio::test]
async fn tenant_mismatch_on_header() {
    let fx = fixture().await;
    let (_, actor) = token_user(&fx, "mario").await;
    let token = personal_token(&fx, &actor, None, true).await;
    let request = |tenant: &str| {
        Request::builder()
            .uri("/api/v1/credential")
            .header(header::AUTHORIZATION, format!("Bearer {}", token.value))
            .header("Yggdrasil-Tenant", tenant)
            .body(axum::body::Body::empty())
            .unwrap()
    };
    let reply = send(&fx, request("altro")).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "tenant_mismatch");
    let reply = send(&fx, request("acme")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["kind"], "personal");
}

// --------------------------------------------------------------- permessi

#[tokio::test]
async fn permissions_follow_roles() {
    let fx = fixture().await;
    let (id, actor) = token_user(&fx, "mario").await;
    let all = personal_token(&fx, &actor, None, true).await;
    let some = personal_token(
        &fx,
        &actor,
        Some(&[(Module::Contacts, Level::Elenco)]),
        true,
    )
    .await;
    for value in [&all.value, &some.value] {
        let reply = bearer(&fx, "GET", "/api/v1/contacts", value, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }

    // Ruolo tolto: dalla richiesta successiva.
    add_role(
        &fx,
        "solo-token",
        10,
        &[(Module::PersonalTokens, Level::Scrittura)],
    )
    .await;
    assign_roles(
        &fx.state.mongo,
        &fx.tenant.slug,
        &id,
        vec!["solo-token".to_string()],
    )
    .await
    .unwrap();
    for value in [&all.value, &some.value] {
        let reply = bearer(&fx, "GET", "/api/v1/contacts", value, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN);
        assert_eq!(reply.code(), "forbidden");
    }

    // Ruolo dato: compare solo nel token «tutti i miei permessi».
    add_role(
        &fx,
        "code",
        10,
        &[
            (Module::Contacts, Level::Elenco),
            (Module::Queues, Level::Lettura),
        ],
    )
    .await;
    assign_roles(
        &fx.state.mongo,
        &fx.tenant.slug,
        &id,
        vec!["solo-token".to_string(), "code".to_string()],
    )
    .await
    .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &all.value, None).await;
    assert_eq!(reply.body["permissions"]["Queues"], "Lettura");
    assert_eq!(reply.body["permissions"]["Contacts"], "Elenco");
    let reply = bearer(&fx, "GET", "/api/v1/credential", &some.value, None).await;
    assert_eq!(reply.body["permissions"]["Queues"], "Nessuno");
    assert_eq!(reply.body["permissions"]["Contacts"], "Elenco");

    // Breakglass attivo dell'utente: non conta per i token.
    yggdrasil_acl::activate_breakglass(
        &fx.state.mongo,
        yggdrasil_acl::BreakglassGrant {
            activated_by: "operatore".to_string(),
            elevated_user: id.clone(),
            scope: yggdrasil_acl::BreakglassScope::Tenant(fx.tenant.slug.clone()),
            reason: "prova".to_string(),
            expires_at: in_secs(3600),
        },
        false,
    )
    .await
    .unwrap();
    let reply = bearer(&fx, "GET", "/api/v1/credential", &all.value, None).await;
    assert_eq!(reply.body["permissions"]["Queues"], "Lettura");
    assert_eq!(reply.body["permissions"]["Cdr"], "Nessuno");
    assert_eq!(reply.body["permissions"]["Users"], "Nessuno");
    let reply = bearer(&fx, "GET", "/api/v1/cdr", &all.value, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = bearer(&fx, "GET", "/api/v1/me", &all.value, None).await;
    assert_eq!(reply.body["permissions"]["Cdr"], "Nessuno");
}

// ------------------------------------------------------------------ audit

#[tokio::test]
async fn audit_actor_personal() {
    let fx = fixture().await;
    let (id, actor) = token_user(&fx, "mario").await;
    let token = personal_token(&fx, &actor, None, true).await;
    let reply = bearer(
        &fx,
        "POST",
        "/api/v1/contacts",
        &token.value,
        Some(json!({"first_name": "Anna", "numbers": [{"type": "casa", "number": "+39 02 12345678"}]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let entries: Vec<_> = audit::list(&fx.tenant.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action == audit::CONTACT_CREATE)
        .collect();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(
        entries[0].user,
        audit::personal_token_actor(&id, &token.token.id)
    );
    assert_eq!(
        entries[0].user,
        format!("personale:{id}:{}", token.token.id)
    );
}

/// Spec §15 (Ruling T3-a): anche le scritture sui propri dati (contatti
/// personali, scelte, export) fatte con un token personale hanno l'attore
/// `personale:<user_id>:<token_id>`; con la sessione resta lo `user_id`.
#[tokio::test]
async fn audit_actor_personal_contacts() {
    let fx = fixture().await;
    let (id, actor) = token_user(&fx, "mario").await;
    let token = personal_token(&fx, &actor, None, true).await;
    let expected = audit::personal_token_actor(&id, &token.token.id);
    let contact =
        json!({"first_name": "Anna", "numbers": [{"type": "casa", "number": "+39 02 12345678"}]});

    let reply = bearer(
        &fx,
        "POST",
        "/api/v1/me/contacts",
        &token.value,
        Some(contact.clone()),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let contact_id = reply.body["id"].as_str().unwrap().to_string();
    let uri = format!("/api/v1/me/contacts/{contact_id}");
    let reply = bearer(
        &fx,
        "PATCH",
        &uri,
        &token.value,
        Some(json!({"notes": "x"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = bearer(
        &fx,
        "PATCH",
        "/api/v1/me/settings",
        &token.value,
        Some(json!({"caller_name": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = bearer(&fx, "GET", "/api/v1/me/contacts/export", &token.value, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = bearer(&fx, "DELETE", &uri, &token.value, None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);

    // Con la sessione: lo `user_id`, come prima.
    let cookie = cookie_of(&fx, &id).await;
    let reply = send(
        &fx,
        Request::builder()
            .method("POST")
            .uri("/api/v1/me/contacts")
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(contact.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);

    let entries = audit::list(&fx.tenant.db).await.unwrap();
    let actors = |action: &str| -> Vec<String> {
        entries
            .iter()
            .filter(|entry| entry.action == action)
            .map(|entry| entry.user.clone())
            .collect()
    };
    let mut created = actors(audit::PERSONAL_CONTACT_CREATE);
    created.sort();
    let mut wanted = vec![expected.clone(), id.clone()];
    wanted.sort();
    assert_eq!(created, wanted);
    for action in [
        audit::PERSONAL_CONTACT_UPDATE,
        audit::PERSONAL_SETTINGS_UPDATE,
        audit::PERSONAL_CONTACTS_EXPORT,
        audit::PERSONAL_CONTACT_DELETE,
    ] {
        assert_eq!(actors(action), std::slice::from_ref(&expected), "{action}");
    }
}

// ------------------------------------------------------------------ log

/// Review Focus 5: creazione, uso, segreto sbagliato, token revocato,
/// rilettura del WebSocket, revoca dell'amministratore: nessun valore,
/// segreto o hash nel log.
#[tokio::test]
async fn never_logs_token_value() {
    let logs = capture_logs();
    let fx = fixture().await;
    let (_, actor) = token_user(&fx, "mario").await;
    let token = personal_token(&fx, &actor, None, true).await;
    let secret = secret_of(&token.value).to_string();
    let hash = yggdrasil_auth::app_token::hash_secret(&secret);

    let reply = bearer(&fx, "GET", "/api/v1/credential", &token.value, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    let wrong = format!("{}x", token.value);
    let reply = bearer(&fx, "GET", "/api/v1/credential", &wrong, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);

    // WebSocket con rilettura frequente, poi revoca dell'amministratore.
    fx.state.services.events().set_protocol_timings(
        yggdrasil_server::events::ws::ProtocolTimings {
            recheck: Duration::from_millis(100),
            ..Default::default()
        },
    );
    let addr = crate::common::ws_server(fx.state.clone()).await;
    let mut ws = crate::common::ws_open(
        addr,
        "/api/v1/events",
        &[("authorization", &format!("Bearer {}", token.value))],
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let admin = admin_actor(&fx).await;
    personal_tokens::revoke_as_admin(&fx.state, &fx.tenant, &admin, &token.token.id)
        .await
        .unwrap();
    assert_eq!(
        crate::common::ws_close(&mut ws).await,
        (4401, "token_revoked".into())
    );
    let reply = bearer(&fx, "GET", "/api/v1/credential", &token.value, None).await;
    assert_eq!(reply.code(), "token_revoked");
    settle().await;

    let text = logs.text();
    assert!(!text.contains(&token.value));
    assert!(!text.contains(&secret));
    assert!(!text.contains(&hash));
    for entry in audit::list(&fx.tenant.db).await.unwrap() {
        let line = format!("{} {} {}", entry.user, entry.action, entry.subject);
        assert!(!line.contains(&secret), "{line}");
        assert!(!line.contains(&hash), "{line}");
    }
}
