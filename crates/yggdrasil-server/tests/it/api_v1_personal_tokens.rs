//! Rotte v1 dei token personali (pezzo 10, Task 5; spec §8, §12, §13, §21,
//! §22): le quattro rotte `me/tokens` della sessione e le tre
//! dell'amministratore. Accessi, valore del token una volta sola,
//! validazione, dettaglio, revoca, filtri e cursore, OpenAPI. Con MongoDB:
//! sotto `flock`.

use crate::api_v1_bearer::{Reply, app_with_token, bearer, send};
use crate::api_v1_personal_bearer::{personal_token, token_user};
use crate::api_v1_users::cookie_of;
use crate::users_service::{Fx, add_role, add_user, fixture};

use axum::http::{Request, StatusCode, header};
use mongodb::bson::DateTime;
use serde_json::{Value, json};
use std::time::{Duration, SystemTime};
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::api_v1::openapi;

/// RFC 3339 di adesso più `days` giorni.
fn in_days(days: u64) -> String {
    DateTime::from_system_time(SystemTime::now() + Duration::from_secs(days * 86_400))
        .try_to_rfc3339_string()
        .unwrap()
}

/// Richiesta con il cookie di sessione, corpo JSON se c'è.
async fn req(fx: &Fx, method: &str, uri: &str, cookie: &str, body: Option<Value>) -> Reply {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie);
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            axum::body::Body::from(body.to_string())
        }
        None => axum::body::Body::empty(),
    };
    send(fx, request.body(body).unwrap()).await
}

/// Come [`req`] con un corpo grezzo (per il JSON rotto).
async fn raw(fx: &Fx, uri: &str, cookie: &str, body: &'static str) -> Reply {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body))
        .unwrap();
    send(fx, request).await
}

/// Utente `username` (ruolo dei token) con il suo cookie.
async fn user(fx: &Fx, username: &str) -> (String, String) {
    let (id, _) = token_user(fx, username).await;
    let cookie = cookie_of(fx, &id).await;
    (id, cookie)
}

/// Amministratore con `Users` e i dati personali, come i test dell'ingresso.
async fn admin(fx: &Fx, username: &str) -> (String, String) {
    let id = add_user(fx, username, &["tenant-admin", "privacy-admin"]).await;
    let cookie = cookie_of(fx, &id).await;
    (id, cookie)
}

/// Crea con la sessione un token di scadenza 30 giorni; restituisce il corpo
/// del 201.
async fn create(fx: &Fx, cookie: &str, body: Value) -> Value {
    let reply = req(fx, "POST", "/api/v1/me/tokens", cookie, Some(body)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    reply.body
}

fn simple(label: &str) -> Value {
    json!({"label": label, "expires_at": in_days(30)})
}

/// Elenco `/me/tokens` come lista di id.
fn ids(body: &Value) -> Vec<&str> {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect()
}

// ------------------------------------------------------------- accessi

/// Le sette rotte: senza credenziale 401; con un Bearer d'applicazione 403;
/// con un token personale 403 `forbidden` sul `POST` e sulle tre
/// dell'amministratore, 403 `session_required` sulle altre tre `me`; senza
/// `Users: Elenco` 403 sulle letture dell'amministratore.
#[tokio::test]
async fn every_route_401_403() {
    let fx = fixture().await;
    let (id, cookie) = user(&fx, "mario").await;
    let (_, actor) = token_user(&fx, "luigi").await;
    let token = create(&fx, &cookie, simple("uno")).await;
    let tid = token["id"].as_str().unwrap();
    let personal = personal_token(&fx, &actor, None, true).await;
    let (_, _, app_value) = app_with_token(&fx, "app", &[(Module::Cdr, Level::Lettura)]).await;

    let me = format!("/api/v1/me/tokens/{tid}");
    let adm = format!("/api/v1/personal-tokens/{tid}");
    let routes: Vec<(&str, String, Option<Value>, &str, &str)> = vec![
        // metodo, percorso, corpo, codice con l'applicazione, con il token personale
        (
            "GET",
            "/api/v1/me/tokens".into(),
            None,
            "user_required",
            "session_required",
        ),
        (
            "POST",
            "/api/v1/me/tokens".into(),
            Some(simple("x")),
            "forbidden",
            "forbidden",
        ),
        ("GET", me.clone(), None, "user_required", "session_required"),
        ("DELETE", me, None, "user_required", "session_required"),
        (
            "GET",
            "/api/v1/personal-tokens".into(),
            None,
            "forbidden",
            "forbidden",
        ),
        ("GET", adm.clone(), None, "forbidden", "forbidden"),
        ("DELETE", adm, None, "forbidden", "forbidden"),
    ];
    // Un utente con il solo `PersonalTokens` (niente `Users`).
    add_role(
        &fx,
        "solo-token",
        5,
        &[(Module::PersonalTokens, Level::Scrittura)],
    )
    .await;
    let narrow = add_user(&fx, "stretto", &["solo-token"]).await;
    let narrow_cookie = cookie_of(&fx, &narrow).await;

    for (method, uri, body, app_code, personal_code) in &routes {
        let anonymous = {
            let mut request = Request::builder().method(*method).uri(uri.as_str());
            let payload = match body {
                Some(body) => {
                    request = request.header(header::CONTENT_TYPE, "application/json");
                    axum::body::Body::from(body.to_string())
                }
                None => axum::body::Body::empty(),
            };
            send(&fx, request.body(payload).unwrap()).await
        };
        assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        assert_eq!(anonymous.code(), "unauthenticated", "{method} {uri}");

        let reply = bearer(&fx, method, uri, &app_value, body.clone()).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "app {method} {uri}");
        assert_eq!(reply.code(), *app_code, "app {method} {uri}");

        let reply = bearer(&fx, method, uri, &personal.value, body.clone()).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "personale {method} {uri}"
        );
        assert_eq!(reply.code(), *personal_code, "personale {method} {uri}");
    }
    // Senza `Users` le tre dell'amministratore sono 403 per la sessione.
    for (method, uri) in [
        ("GET", "/api/v1/personal-tokens".to_string()),
        ("GET", format!("/api/v1/personal-tokens/{tid}")),
        ("DELETE", format!("/api/v1/personal-tokens/{tid}")),
    ] {
        let reply = req(&fx, method, &uri, &narrow_cookie, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "forbidden", "{method} {uri}");
    }
    // Il token creato non è stato toccato dai rifiuti.
    let reply = req(
        &fx,
        "GET",
        &format!("/api/v1/me/tokens/{tid}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["user"]["id"], id.as_str());
}

// ----------------------------------------------------------- creazione

/// `value` e `Location` solo nel 201; `grants` `null` e lista nell'ordine di
/// `Module::ALL`.
#[tokio::test]
async fn create_201_value_once() {
    let fx = fixture().await;
    let (id, cookie) = user(&fx, "mario").await;

    // Fuori ordine: Extensions viene dopo Cdr o prima, lo decide `Module::ALL`.
    let reply = req(
        &fx,
        "POST",
        "/api/v1/me/tokens",
        &cookie,
        Some(json!({
            "label": " CRM ",
            "expires_at": in_days(30),
            "grants": [
                {"module": "Extensions", "level": "Lettura"},
                {"module": "Cdr", "level": "Lettura"},
                {"module": "Contacts", "level": "Nessuno"},
            ],
            "me_access": false,
        })),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let body = &reply.body;
    let token_id = body["id"].as_str().unwrap();
    let value = body["value"].as_str().unwrap();
    assert!(
        value.starts_with(&format!("yggp_acme_{token_id}_")),
        "{value}"
    );
    assert_eq!(body["prefix"], format!("yggp_acme_{token_id}"));
    assert_eq!(
        reply.headers.get(header::LOCATION).unwrap(),
        format!("/api/v1/me/tokens/{token_id}").as_str()
    );
    assert_eq!(body["label"], "CRM");
    assert_eq!(body["status"], "active");
    assert_eq!(body["me_access"], false);
    assert_eq!(body["user"]["id"], id.as_str());
    assert_eq!(body["user"]["username"], "mario");
    assert_eq!(body["user"]["display_name"], "Nome mario");
    assert_eq!(body["last_used_at"], Value::Null);
    assert_eq!(body["revoked_at"], Value::Null);
    assert_eq!(body["revoked_by"], Value::Null);
    assert!(body.get("secret_hash").is_none(), "{body}");
    let position = |name: &str| {
        Module::ALL
            .iter()
            .position(|module| format!("{module:?}") == name)
            .unwrap()
    };
    let mut expected = vec!["Extensions", "Cdr"];
    expected.sort_by_key(|name| position(name));
    let modules: Vec<&str> = body["grants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|grant| grant["module"].as_str().unwrap())
        .collect();
    assert_eq!(modules, expected, "{body}");

    // Senza `grants` e `me_access`: tutti i permessi, dati personali aperti.
    let all = create(&fx, &cookie, simple("tutti")).await;
    assert_eq!(all["grants"], Value::Null);
    assert_eq!(all["me_access"], true);
    let also_null = create(
        &fx,
        &cookie,
        json!({"expires_at": in_days(30), "grants": null}),
    )
    .await;
    assert_eq!(also_null["grants"], Value::Null);
    assert_eq!(also_null["label"], Value::Null);

    // Il valore non esce più, da nessuna lettura.
    let (_, admin_cookie) = admin(&fx, "capo").await;
    for (uri, reader) in [
        ("/api/v1/me/tokens".to_string(), &cookie),
        (format!("/api/v1/me/tokens/{token_id}"), &cookie),
        ("/api/v1/personal-tokens".to_string(), &admin_cookie),
        (format!("/api/v1/personal-tokens/{token_id}"), &admin_cookie),
    ] {
        let reply = req(&fx, "GET", &uri, reader, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}: {}", reply.body);
        assert!(!reply.body.to_string().contains(value), "{uri}");
        assert!(!reply.body.to_string().contains("\"value\""), "{uri}");
    }
    let reply = req(
        &fx,
        "DELETE",
        &format!("/api/v1/me/tokens/{token_id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(reply.body, Value::Null);

    // Il valore funziona come Bearer finché il token è valido: il secondo
    // token non revocato lo prova.
    let reply = bearer(
        &fx,
        "GET",
        "/api/v1/credential",
        all["value"].as_str().unwrap(),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["kind"], "personal");
}

/// Ogni riga del §13 su `expires_at`, `label` e `grants`, il campo
/// sconosciuto, il JSON rotto, il limite e il solo breakglass.
#[tokio::test]
async fn create_validation() {
    let fx = fixture().await;
    let (_, cookie) = user(&fx, "mario").await;
    let long_label = "a".repeat(61);
    let rows: Vec<(Value, &str)> = vec![
        (json!({"label": "x"}), "expires_at"),
        (json!({"expires_at": "domani"}), "expires_at"),
        (json!({"expires_at": in_days(0)}), "expires_at"),
        (json!({"expires_at": "2001-01-01T00:00:00Z"}), "expires_at"),
        (json!({"expires_at": in_days(400)}), "expires_at"),
        (json!({"expires_at": in_days(30), "label": ""}), "label"),
        (json!({"expires_at": in_days(30), "label": "   "}), "label"),
        (
            json!({"expires_at": in_days(30), "label": long_label}),
            "label",
        ),
        (
            json!({"expires_at": in_days(30), "grants": [{"module": "Boh", "level": "Lettura"}]}),
            "grants",
        ),
        (
            json!({"expires_at": in_days(30), "grants": [{"module": "Cdr", "level": "Boh"}]}),
            "grants",
        ),
        (
            json!({"expires_at": in_days(30), "grants": [
                {"module": "Cdr", "level": "Elenco"}, {"module": "Cdr", "level": "Lettura"}
            ]}),
            "grants",
        ),
        // Moduli mai concessi a un token personale.
        (
            json!({"expires_at": in_days(30), "grants": [{"module": "Users", "level": "Lettura"}]}),
            "grants",
        ),
        (
            json!({"expires_at": in_days(30), "grants": [{"module": "Applications", "level": "Elenco"}]}),
            "grants",
        ),
        (
            json!({"expires_at": in_days(30), "grants": [{"module": "PersonalTokens", "level": "Scrittura"}]}),
            "grants",
        ),
        // Sopra i propri livelli (il ruolo ha `Cdr: Lettura`).
        (
            json!({"expires_at": in_days(30), "grants": [{"module": "Cdr", "level": "Scrittura"}]}),
            "grants",
        ),
        // Token inutile: nessuna voce sopra `Nessuno` e niente dati personali.
        (
            json!({"expires_at": in_days(30), "grants": [], "me_access": false}),
            "grants",
        ),
        (
            json!({"expires_at": in_days(30), "grants": [{"module": "Cdr", "level": "Nessuno"}], "me_access": false}),
            "grants",
        ),
    ];
    for (body, field) in rows {
        let reply = req(
            &fx,
            "POST",
            "/api/v1/me/tokens",
            &cookie,
            Some(body.clone()),
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation", "{body}");
        assert_eq!(
            reply.body["error"]["field"], field,
            "{body}: {}",
            reply.body
        );
    }
    // 366 giorni esatti passano (con il margine dell'orologio sotto il limite).
    let edge = req(
        &fx,
        "POST",
        "/api/v1/me/tokens",
        &cookie,
        Some(json!({"expires_at": in_days(365)})),
    )
    .await;
    assert_eq!(edge.status, StatusCode::CREATED, "{}", edge.body);
    // `grants: []` con `me_access` vero apre i dati personali: valido.
    let personal_only = req(
        &fx,
        "POST",
        "/api/v1/me/tokens",
        &cookie,
        Some(json!({"expires_at": in_days(30), "grants": []})),
    )
    .await;
    assert_eq!(
        personal_only.status,
        StatusCode::CREATED,
        "{}",
        personal_only.body
    );

    // Campo sconosciuto 422, JSON rotto 400.
    let reply = req(
        &fx,
        "POST",
        "/api/v1/me/tokens",
        &cookie,
        Some(json!({"expires_at": in_days(30), "extra": 1})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    let reply = raw(&fx, "/api/v1/me/tokens", &cookie, "{\"expires_at\": ").await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert_eq!(reply.code(), "validation");
    // Nessun testo di serde nei messaggi.
    assert!(!reply.body.to_string().contains("EOF"), "{}", reply.body);

    // Limite: il terzo e il quarto sono già creati (due sopra), ne servono
    // dieci attivi in tutto, l'undicesimo è 409.
    for n in 0..8 {
        create(&fx, &cookie, simple(&format!("t{n}"))).await;
    }
    let reply = req(
        &fx,
        "POST",
        "/api/v1/me/tokens",
        &cookie,
        Some(simple("undicesimo")),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "limit_reached");
    assert!(
        reply.body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("al massimo 10 token personali attivi"),
        "{}",
        reply.body
    );

    // Solo breakglass: 403 anche con un corpo che altrimenti sarebbe 422
    // (il permesso viene prima dei valori del corpo, Ruling P10; restano prima
    // solo gli errori di serde).
    let elevated = add_user(&fx, "elevato", &[]).await;
    yggdrasil_acl::activate_breakglass(
        &fx.state.mongo,
        yggdrasil_acl::BreakglassGrant {
            activated_by: "operatore".to_string(),
            elevated_user: elevated.clone(),
            scope: yggdrasil_acl::BreakglassScope::Tenant(fx.tenant.slug.clone()),
            reason: "prova".to_string(),
            expires_at: DateTime::from_system_time(SystemTime::now() + Duration::from_secs(3600)),
        },
        false,
    )
    .await
    .unwrap();
    let glass = cookie_of(&fx, &elevated).await;
    for body in [
        simple("x"),
        json!({"expires_at": "domani", "grants": [{"module": "Boh", "level": "x"}]}),
    ] {
        let reply = req(&fx, "POST", "/api/v1/me/tokens", &glass, Some(body)).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
        assert_eq!(reply.code(), "forbidden");
    }
}

// ----------------------------------------------------- dettaglio e revoca

/// Dettaglio con `usable`, `unusable_reason` e `permissions`; il token di un
/// altro utente, inesistente o malformato è 404.
#[tokio::test]
async fn me_detail_and_404s() {
    let fx = fixture().await;
    let (_, cookie) = user(&fx, "mario").await;
    let (_, other_cookie) = user(&fx, "luigi").await;
    let token = create(
        &fx,
        &cookie,
        json!({
            "label": "CRM",
            "expires_at": in_days(30),
            "grants": [{"module": "Cdr", "level": "Lettura"}],
        }),
    )
    .await;
    let tid = token["id"].as_str().unwrap();
    let uri = format!("/api/v1/me/tokens/{tid}");

    let reply = req(&fx, "GET", &uri, &cookie, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let detail = &reply.body;
    assert_eq!(detail["id"], tid);
    assert_eq!(detail["usable"], true);
    assert_eq!(detail["unusable_reason"], Value::Null);
    let permissions = detail["permissions"].as_object().unwrap();
    assert_eq!(permissions.len(), Module::ALL.len(), "{detail}");
    assert_eq!(permissions["Cdr"], "Lettura");
    assert_eq!(permissions["Extensions"], "Nessuno");
    assert_eq!(permissions["Users"], "Nessuno");
    assert_eq!(permissions["PersonalTokens"], "Nessuno");
    assert!(detail.get("value").is_none());

    // L'elenco non porta `usable` né `permissions`.
    let reply = req(&fx, "GET", "/api/v1/me/tokens", &cookie, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(ids(&reply.body), vec![tid]);
    assert!(reply.body["items"][0].get("usable").is_none());
    assert!(reply.body["items"][0].get("permissions").is_none());

    // Revocato: non usabile, con il motivo.
    let reply = req(&fx, "DELETE", &uri, &cookie, None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let reply = req(&fx, "GET", &uri, &cookie, None).await;
    assert_eq!(reply.body["usable"], false);
    assert_eq!(reply.body["unusable_reason"], "revoked");
    assert_eq!(reply.body["status"], "revoked");

    // 404: di un altro utente (GET e DELETE), inesistente, malformato.
    for (method, target) in [
        ("GET", uri.clone()),
        ("DELETE", uri.clone()),
        ("GET", "/api/v1/me/tokens/0123456789abcdef".to_string()),
        ("DELETE", "/api/v1/me/tokens/0123456789abcdef".to_string()),
        ("GET", "/api/v1/me/tokens/non-un-id".to_string()),
        ("DELETE", "/api/v1/me/tokens/non-un-id".to_string()),
    ] {
        let reply = req(&fx, method, &target, &other_cookie, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{method} {target}");
        assert_eq!(reply.code(), "not_found", "{method} {target}");
    }
    // Il token di mario non è stato toccato dai tentativi di luigi.
    let reply = req(&fx, "GET", "/api/v1/me/tokens", &other_cookie, None).await;
    assert_eq!(ids(&reply.body), Vec::<&str>::new());
}

/// Revoca dell'utente: 204, ancora 204 al secondo colpo, una sola voce
/// d'audit; il token revocato resta nell'elenco.
#[tokio::test]
async fn me_revoke_204_idempotent() {
    let fx = fixture().await;
    let (_, cookie) = user(&fx, "mario").await;
    let token = create(&fx, &cookie, simple("uno")).await;
    let tid = token["id"].as_str().unwrap();
    let value = token["value"].as_str().unwrap();
    let uri = format!("/api/v1/me/tokens/{tid}");

    for _ in 0..2 {
        let reply = req(&fx, "DELETE", &uri, &cookie, None).await;
        assert_eq!(reply.status, StatusCode::NO_CONTENT);
        assert_eq!(reply.body, Value::Null);
    }
    let revokes = fx
        .tenant
        .db
        .collection::<mongodb::bson::Document>("audit_log")
        .count_documents(mongodb::bson::doc! { "action": "personal_token.revoke" })
        .await
        .unwrap();
    assert_eq!(revokes, 1);

    let reply = req(
        &fx,
        "GET",
        "/api/v1/me/tokens?status=revoked",
        &cookie,
        None,
    )
    .await;
    assert_eq!(ids(&reply.body), vec![tid], "{}", reply.body);
    assert!(reply.body["items"][0]["revoked_at"].is_string());
    let reply = bearer(&fx, "GET", "/api/v1/credential", value, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "token_revoked");
}

// ------------------------------------------------------ amministratore

/// `GET /api/v1/personal-tokens` con la query `query`.
async fn list(fx: &Fx, cookie: &str, query: &str) -> Reply {
    req(
        fx,
        "GET",
        &format!("/api/v1/personal-tokens{query}"),
        cookie,
        None,
    )
    .await
}

/// Elenco del tenant: filtri `user_id` e `status`, stato sconosciuto 422,
/// `limit` e cursore, cursore illeggibile 400.
#[tokio::test]
async fn admin_list_filters_cursor() {
    let fx = fixture().await;
    let (mario, mario_cookie) = user(&fx, "mario").await;
    let (_, luigi_cookie) = user(&fx, "luigi").await;
    let (_, admin_cookie) = admin(&fx, "capo").await;

    let a = create(&fx, &mario_cookie, simple("a")).await;
    let b = create(&fx, &mario_cookie, simple("b")).await;
    let c = create(&fx, &luigi_cookie, simple("c")).await;
    let id_of = |token: &Value| token["id"].as_str().unwrap().to_string();
    // Revoco `a`.
    let reply = req(
        &fx,
        "DELETE",
        &format!("/api/v1/me/tokens/{}", id_of(&a)),
        &mario_cookie,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);

    // Dal più recente: c, b, a.
    let reply = list(&fx, &admin_cookie, "").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(ids(&reply.body), vec![id_of(&c), id_of(&b), id_of(&a)]);
    assert_eq!(reply.body["next_cursor"], Value::Null);
    assert_eq!(reply.body["items"][0]["user"]["username"], "luigi");

    let reply = list(&fx, &admin_cookie, &format!("?user_id={mario}")).await;
    assert_eq!(ids(&reply.body), vec![id_of(&b), id_of(&a)]);
    let reply = list(&fx, &admin_cookie, "?user_id=sconosciuto").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(ids(&reply.body), Vec::<&str>::new());
    let reply = list(&fx, &admin_cookie, "?status=revoked").await;
    assert_eq!(ids(&reply.body), vec![id_of(&a)]);
    let reply = list(&fx, &admin_cookie, "?status=active").await;
    assert_eq!(ids(&reply.body), vec![id_of(&c), id_of(&b)]);
    let reply = list(&fx, &admin_cookie, "?status=expired").await;
    assert_eq!(ids(&reply.body), Vec::<&str>::new());
    let reply = list(&fx, &admin_cookie, "?status=boh").await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.body["error"]["field"], "status");

    // Pagine da 2.
    let reply = list(&fx, &admin_cookie, "?limit=2").await;
    assert_eq!(ids(&reply.body), vec![id_of(&c), id_of(&b)]);
    let cursor = reply.body["next_cursor"].as_str().unwrap().to_string();
    let reply = req(
        &fx,
        "GET",
        &format!("/api/v1/personal-tokens?limit=2&cursor={cursor}"),
        &admin_cookie,
        None,
    )
    .await;
    assert_eq!(ids(&reply.body), vec![id_of(&a)]);
    assert_eq!(reply.body["next_cursor"], Value::Null);

    // Limiti e cursore illeggibile (non base64, e base64 di una chiave estranea).
    for (query, field) in [
        ("?limit=0", "limit"),
        ("?limit=201", "limit"),
        ("?cursor=!!!", "cursor"),
        ("?cursor=Zm9v", "cursor"),
    ] {
        let reply = list(&fx, &admin_cookie, query).await;
        assert_eq!(
            reply.status,
            StatusCode::BAD_REQUEST,
            "{query}: {}",
            reply.body
        );
        assert_eq!(reply.body["error"]["field"], field, "{query}");
    }

    // Dettaglio dell'amministratore: di qualunque utente, con `usable`.
    let reply = req(
        &fx,
        "GET",
        &format!("/api/v1/personal-tokens/{}", id_of(&c)),
        &admin_cookie,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["usable"], true);
    assert_eq!(reply.body["user"]["username"], "luigi");
    for target in ["0123456789abcdef", "non-un-id"] {
        let reply = req(
            &fx,
            "GET",
            &format!("/api/v1/personal-tokens/{target}"),
            &admin_cookie,
            None,
        )
        .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{target}");
        assert_eq!(reply.code(), "not_found");
    }
}

/// Revoca dell'amministratore: 204; proprietario più forte 403; token
/// inesistente 404 prima del 403; il token revocato dà 401 `token_revoked`.
#[tokio::test]
async fn admin_revoke_rules() {
    let fx = fixture().await;
    let (_, mario_cookie) = user(&fx, "mario").await;
    let (_, admin_cookie) = admin(&fx, "capo").await;
    // Gestore con il solo `Users: Scrittura`: il proprietario ha livelli
    // che lui non ha.
    add_role(&fx, "gestore", 5, &[(Module::Users, Level::Scrittura)]).await;
    let weak_id = add_user(&fx, "debole", &["gestore"]).await;
    let weak_cookie = cookie_of(&fx, &weak_id).await;
    // Uno con la sola lettura: 403 senza `Users: Scrittura` propria.
    add_role(&fx, "lettore", 5, &[(Module::Users, Level::Lettura)]).await;
    let reader_id = add_user(&fx, "lettore", &["lettore"]).await;
    let reader_cookie = cookie_of(&fx, &reader_id).await;

    let token = create(&fx, &mario_cookie, simple("uno")).await;
    let tid = token["id"].as_str().unwrap();
    let value = token["value"].as_str().unwrap();
    let uri = format!("/api/v1/personal-tokens/{tid}");

    let reply = req(&fx, "DELETE", &uri, &weak_cookie, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.code(), "forbidden");
    let reply = req(&fx, "DELETE", &uri, &reader_cookie, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.code(), "forbidden");
    // Inesistente: 404 anche per chi non potrebbe revocare nulla.
    let missing = "/api/v1/personal-tokens/0123456789abcdef";
    let reply = req(&fx, "DELETE", missing, &weak_cookie, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    assert_eq!(reply.code(), "not_found");
    // Il token è ancora valido.
    let reply = bearer(&fx, "GET", "/api/v1/credential", value, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    let reply = req(&fx, "DELETE", &uri, &admin_cookie, None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    // Ancora 204, senza nuova voce.
    let reply = req(&fx, "DELETE", &uri, &admin_cookie, None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let reply = req(&fx, "GET", &uri, &admin_cookie, None).await;
    assert_eq!(reply.body["status"], "revoked");
    assert!(reply.body["revoked_by"].is_string(), "{}", reply.body);
    assert_ne!(reply.body["revoked_by"], reply.body["user"]["id"]);
    let reply = bearer(&fx, "GET", "/api/v1/credential", value, None).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply.code(), "token_revoked");
}

// -------------------------------------------------------------- OpenAPI

#[test]
fn openapi_lists_routes_and_schemas() {
    let document = serde_json::to_value(openapi()).unwrap();
    for (method, path, tag) in [
        ("get", "/api/v1/me/tokens", "me"),
        ("post", "/api/v1/me/tokens", "me"),
        ("get", "/api/v1/me/tokens/{id}", "me"),
        ("delete", "/api/v1/me/tokens/{id}", "me"),
        ("get", "/api/v1/personal-tokens", "personal-tokens"),
        ("get", "/api/v1/personal-tokens/{id}", "personal-tokens"),
        ("delete", "/api/v1/personal-tokens/{id}", "personal-tokens"),
    ] {
        let operation = &document["paths"][path][method];
        assert!(operation.is_object(), "{method} {path} assente");
        assert_eq!(operation["tags"], json!([tag]), "{method} {path}");
        if path.contains("/me/tokens") {
            assert_eq!(
                operation["security"],
                json!([{"session": []}]),
                "{method} {path}"
            );
        }
    }
    let created = &document["paths"]["/api/v1/me/tokens"]["post"]["responses"];
    for status in ["201", "400", "401", "403", "409", "422", "429"] {
        assert!(created[status].is_object(), "POST me/tokens {status}");
    }
    let tags = document["tags"].as_array().unwrap();
    let tag = tags
        .iter()
        .find(|tag| tag["name"] == "personal-tokens")
        .expect("tag personal-tokens");
    assert!(
        tag["description"].as_str().unwrap().contains("yggp_"),
        "{tag}"
    );
    let schemas = document["components"]["schemas"].as_object().unwrap();
    for name in [
        "PersonalTokenBody",
        "PersonalTokenDetailBody",
        "PersonalTokenCreated",
        "NewPersonalTokenBody",
        "PersonalGrantBody",
        "PersonalTokenUserBody",
    ] {
        assert!(schemas.contains_key(name), "schema {name} assente");
    }
    let bearer = &document["components"]["securitySchemes"]["bearer"];
    let description = bearer["description"].as_str().unwrap_or_default();
    assert!(
        description.contains("yggt_") && description.contains("yggp_"),
        "{bearer}"
    );
}
