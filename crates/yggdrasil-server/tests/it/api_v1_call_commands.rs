//! Comandi sulle chiamate nella v1 (Fase 4, pezzo 5, Task 8, spec §9):
//! rotte `CallControl` con sessione e applicazioni, 401 e 403, errori del
//! §9.5, 503 senza `yggdrasil-calls`, `Location` del click-to-call, elenco a
//! cursore con i numeri mascherati, `GET /api/v1/calls/active` invariato. La
//! coda dei comandi va al dispatcher finto di [`crate::call_control_service`];
//! MongoDB è reale (sotto `flock`).

use crate::api_v1_bearer::app_with_token;
use crate::api_v1_personal_bearer::personal_token;
use crate::api_v1_users::cookie_of;
use crate::call_control_service::{
    CALL, EXTERNAL, FakeDispatcher, attach, extensions, handle, register, snapshot,
};
use crate::users_service::{Fx, actor, add_role, add_user, fixture};

use axum::Router;
use axum::http::{HeaderMap, Request, StatusCode, header};
use serde_json::{Value, json};
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::calls::{CallOrigin, Command, CommandError, ControlState};

/// Credenziale di una richiesta.
#[derive(Clone)]
enum Auth {
    None,
    Cookie(String),
    Bearer(String),
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Reply {
    fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or("")
    }

    fn field(&self) -> &str {
        self.body["error"]["field"].as_str().unwrap_or("")
    }
}

fn router(fx: &Fx) -> Router {
    yggdrasil_server::api_v1::router(fx.state.clone())
}

async fn send(router: &Router, method: &str, uri: &str, auth: &Auth, body: Option<Value>) -> Reply {
    send_raw(router, method, uri, auth, body.map(|body| body.to_string())).await
}

/// Come [`send`], con il corpo JSON così com'è (anche rotto).
async fn send_raw(
    router: &Router,
    method: &str,
    uri: &str,
    auth: &Auth,
    body: Option<String>,
) -> Reply {
    let mut request = Request::builder().method(method).uri(uri);
    match auth {
        Auth::None => {}
        Auth::Cookie(cookie) => request = request.header(header::COOKIE, cookie),
        Auth::Bearer(token) => {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"))
        }
    }
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            axum::body::Body::from(body)
        }
        None => axum::body::Body::empty(),
    };
    let response = router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Reply {
        status,
        headers,
        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}

/// Sessione di un amministratore del tenant (`tenant-admin`).
async fn admin(fx: &Fx) -> Auth {
    let id = add_user(fx, "amministratore", &["tenant-admin"]).await;
    Auth::Cookie(cookie_of(fx, &id).await)
}

async fn app(fx: &Fx, name: &str, grants: &[(Module, Level)]) -> Auth {
    let (_, _, token) = app_with_token(fx, name, grants).await;
    Auth::Bearer(token)
}

/// Una rotta dei comandi: metodo, percorso, corpo, stato atteso e livello
/// chiesto dalla guardia.
struct Route {
    method: &'static str,
    path: String,
    body: Option<Value>,
    status: StatusCode,
    level: Level,
}

fn routes() -> Vec<Route> {
    let party = || Some(json!({"extension": "100"}));
    let call = |suffix: &str| format!("/api/v1/calls/{CALL}{suffix}");
    vec![
        Route {
            method: "POST",
            path: "/api/v1/calls".to_string(),
            body: Some(json!({"extension": "100", "to": EXTERNAL})),
            status: StatusCode::ACCEPTED,
            level: Level::Scrittura,
        },
        Route {
            method: "GET",
            path: "/api/v1/calls".to_string(),
            body: None,
            status: StatusCode::OK,
            level: Level::Elenco,
        },
        Route {
            method: "GET",
            path: call(""),
            body: None,
            status: StatusCode::OK,
            level: Level::Lettura,
        },
        Route {
            method: "DELETE",
            path: call(""),
            body: None,
            status: StatusCode::NO_CONTENT,
            level: Level::Scrittura,
        },
        Route {
            method: "POST",
            path: call("/hold"),
            body: party(),
            status: StatusCode::OK,
            level: Level::Scrittura,
        },
        Route {
            method: "POST",
            path: call("/resume"),
            body: party(),
            status: StatusCode::OK,
            level: Level::Scrittura,
        },
        Route {
            method: "POST",
            path: call("/transfer"),
            body: Some(json!({"extension": "100", "to": "101", "mode": "blind"})),
            status: StatusCode::ACCEPTED,
            level: Level::Scrittura,
        },
        Route {
            method: "POST",
            path: call("/transfer/complete"),
            body: None,
            status: StatusCode::OK,
            level: Level::Scrittura,
        },
        Route {
            method: "POST",
            path: call("/transfer/cancel"),
            body: None,
            status: StatusCode::OK,
            level: Level::Scrittura,
        },
    ]
}

/// Prepara `acme` con gli interni 100 e 101, il dispatcher finto e la
/// chiamata `CALL` registrata.
async fn setup() -> (Fx, FakeDispatcher, Router) {
    let fx = fixture().await;
    extensions(&fx, &["100", "101"]).await;
    let fake = attach(&fx);
    register(&fx, handle("acme", CALL, CallOrigin::Phone));
    let router = router(&fx);
    (fx, fake, router)
}

/// Ogni rotta risponde 2xx alla sessione dell'amministratore e a
/// un'applicazione `CallControl: Scrittura`; 401 senza credenziale; 403 a
/// un'applicazione senza `CallControl` e, sulle scritture, con `CallControl:
/// Elenco`.
#[tokio::test]
async fn routes_permissions() {
    let (fx, _fake, router) = setup().await;
    let callers = [
        admin(&fx).await,
        app(&fx, "crm", &[(Module::CallControl, Level::Scrittura)]).await,
    ];
    let without = app(&fx, "senza", &[(Module::Contacts, Level::Scrittura)]).await;
    let lister = app(&fx, "elenco", &[(Module::CallControl, Level::Elenco)]).await;
    for route in routes() {
        for caller in &callers {
            // Ogni giro con la chiamata registrata e nessun click-to-call
            // in corso di avvio.
            register(&fx, handle("acme", CALL, CallOrigin::Phone));
            for call in fx.state.services.calls().calls_of("acme") {
                if call.origin == CallOrigin::ClickToCall {
                    fx.state.services.calls().unregister(&call.bridge_id);
                }
            }
            let reply = send(
                &router,
                route.method,
                &route.path,
                caller,
                route.body.clone(),
            )
            .await;
            assert_eq!(
                reply.status, route.status,
                "{} {}: {}",
                route.method, route.path, reply.body
            );
        }
        let reply = send(
            &router,
            route.method,
            &route.path,
            &Auth::None,
            route.body.clone(),
        )
        .await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", route.path);
        let reply = send(
            &router,
            route.method,
            &route.path,
            &without,
            route.body.clone(),
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", route.path);
        assert_eq!(reply.code(), "forbidden");
        let reply = send(
            &router,
            route.method,
            &route.path,
            &lister,
            route.body.clone(),
        )
        .await;
        if route.level == Level::Elenco {
            assert_eq!(reply.status, StatusCode::OK, "{}", route.path);
        } else {
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", route.path);
        }
    }
}

/// Click-to-call: 202 con `Location` verso la chiamata, che si legge.
#[tokio::test]
async fn click_to_call_location() {
    let (fx, fake, router) = setup().await;
    let caller = app(&fx, "crm", &[(Module::CallControl, Level::Scrittura)]).await;
    let reply = send(
        &router,
        "POST",
        "/api/v1/calls",
        &caller,
        Some(json!({"extension": "100", "to": EXTERNAL})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    let id = reply.body["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("ygg-c2c-"), "{id}");
    assert_eq!(reply.body["origin"], "click_to_call");
    assert_eq!(reply.body["state"], "ringing");
    assert_eq!(reply.body["held_by"], Value::Null);
    let location = reply.headers[header::LOCATION]
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(location, format!("/api/v1/calls/{id}"));
    let read = send(&router, "GET", &location, &caller, None).await;
    assert_eq!(read.status, StatusCode::OK);
    assert_eq!(read.body["id"], id);
    assert_eq!(
        *fake.originated.lock().unwrap(),
        [("100".to_string(), id.clone())]
    );
    // Trasferimento: 202 con la chiamata, il comando con interno, numero e
    // modo.
    let reply = send(
        &router,
        "POST",
        &format!("/api/v1/calls/{CALL}/transfer"),
        &caller,
        Some(json!({"extension": "100", "to": EXTERNAL, "mode": "attended"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    assert_eq!(reply.body["id"], CALL);
    let last = fake.received().pop().unwrap();
    assert_eq!(last.extension.as_deref(), Some("100"));
    assert_eq!(
        last.command,
        Command::Transfer {
            to: EXTERNAL.to_string(),
            mode: yggdrasil_server::calls::TransferMode::Attended
        }
    );
}

/// Una chiamata di un altro tenant (anche con uno slug che ha `acme` come
/// prefisso) non c'è: 404, e nessun comando parte.
#[tokio::test]
async fn foreign_call_404() {
    let (fx, fake, router) = setup().await;
    register(&fx, handle("acme-100", "1795506737.7", CallOrigin::Phone));
    register(&fx, handle("beta", "1795506737.8", CallOrigin::Phone));
    let caller = admin(&fx).await;
    for id in ["1795506737.7", "1795506737.8"] {
        let reply = send(
            &router,
            "GET",
            &format!("/api/v1/calls/{id}"),
            &caller,
            None,
        )
        .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
        assert_eq!(reply.code(), "not_found");
        let reply = send(
            &router,
            "DELETE",
            &format!("/api/v1/calls/{id}"),
            &caller,
            None,
        )
        .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
        let reply = send(
            &router,
            "POST",
            &format!("/api/v1/calls/{id}/hold"),
            &caller,
            Some(json!({"extension": "100"})),
        )
        .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
    }
    let list = send(&router, "GET", "/api/v1/calls", &caller, None).await;
    let ids: Vec<&str> = list.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [CALL]);
    assert!(fake.received().is_empty());
}

/// I 409 del §9.5, con il loro `code`.
#[tokio::test]
async fn conflicts() {
    let (fx, fake, router) = setup().await;
    let caller = admin(&fx).await;
    let hold = format!("/api/v1/calls/{CALL}/hold");
    for error in [
        CommandError::NotAnswered,
        CommandError::NotAParty,
        CommandError::AlreadyHeld,
        CommandError::NotHeld,
        CommandError::TransferInProgress,
        CommandError::NoTransfer,
    ] {
        fake.fail_next(error);
        let reply = send(
            &router,
            "POST",
            &hold,
            &caller,
            Some(json!({"extension": "100"})),
        )
        .await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{error:?}");
        assert_eq!(reply.code(), error.code());
    }
    // Nell'istantanea degli eventi ma non nel registro.
    snapshot(
        &fx,
        "1795506737.5",
        ("extension", "100"),
        ("external", EXTERNAL),
    );
    let reply = send(
        &router,
        "POST",
        "/api/v1/calls/1795506737.5/hold",
        &caller,
        Some(json!({"extension": "100"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "call_not_controllable");
    // Secondo click-to-call dallo stesso interno.
    let c2c = json!({"extension": "101", "to": EXTERNAL});
    let reply = send(&router, "POST", "/api/v1/calls", &caller, Some(c2c.clone())).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED);
    let reply = send(&router, "POST", "/api/v1/calls", &caller, Some(c2c)).await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "click_to_call_pending");
}

/// 422 su `to` (virgola, lettere, `@`, spazi, troppo lungo) e su
/// `extension` (inesistente o assente con l'ambito di tutto il tenant); 400
/// o 422 `validation` per un corpo sbagliato. Nessun comando parte.
#[tokio::test]
async fn validation_errors() {
    let (fx, fake, router) = setup().await;
    let caller = admin(&fx).await;
    let long = "1".repeat(33);
    for to in [
        "06,12",
        "06a12",
        "abc",
        "06@x",
        "06 12",
        "06&12",
        "",
        long.as_str(),
    ] {
        let reply = send(
            &router,
            "POST",
            "/api/v1/calls",
            &caller,
            Some(json!({"extension": "100", "to": to})),
        )
        .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{to:?}");
        assert_eq!(reply.code(), "validation");
        assert_eq!(reply.field(), "to");
        let reply = send(
            &router,
            "POST",
            &format!("/api/v1/calls/{CALL}/transfer"),
            &caller,
            Some(json!({"extension": "100", "to": to, "mode": "blind"})),
        )
        .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{to:?}");
        assert_eq!(reply.field(), "to");
    }
    for body in [
        json!({"extension": "999", "to": EXTERNAL}),
        json!({"to": EXTERNAL}),
    ] {
        let reply = send(&router, "POST", "/api/v1/calls", &caller, Some(body)).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(reply.field(), "extension");
    }
    let hold = format!("/api/v1/calls/{CALL}/hold");
    let reply = send(&router, "POST", &hold, &caller, Some(json!({}))).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), "extension");
    let reply = send(
        &router,
        "POST",
        &hold,
        &caller,
        Some(json!({"extension": "999"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), "extension");
    // Campo sconosciuto, modo sconosciuto, JSON rotto.
    let reply = send(
        &router,
        "POST",
        &hold,
        &caller,
        Some(json!({"extension": "100", "party": "x"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    let reply = send(
        &router,
        "POST",
        &format!("/api/v1/calls/{CALL}/transfer"),
        &caller,
        Some(json!({"extension": "100", "to": "101", "mode": "parcheggio"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), "mode");
    // Una stringa JSON valida al posto dell'oggetto: 422.
    let reply = send(&router, "POST", &hold, &caller, Some(json!("{"))).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    // JSON rotto, il corpo grezzo `{`: 400.
    for uri in [
        hold.clone(),
        "/api/v1/calls".to_string(),
        format!("/api/v1/calls/{CALL}/transfer"),
    ] {
        let reply = send_raw(&router, "POST", &uri, &caller, Some("{".to_string())).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{uri}");
    }
    assert!(fake.received().is_empty());
    assert!(fake.originated.lock().unwrap().is_empty());
}

/// Senza `yggdrasil-calls` (nessuna coda): i comandi danno 503
/// `call_control_unavailable`, l'elenco è vuoto.
#[tokio::test]
async fn unavailable_without_calls_app() {
    let fx = fixture().await;
    extensions(&fx, &["100"]).await;
    let router = router(&fx);
    let caller = admin(&fx).await;
    let reply = send(
        &router,
        "POST",
        "/api/v1/calls",
        &caller,
        Some(json!({"extension": "100", "to": EXTERNAL})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(reply.code(), "call_control_unavailable");
    for (method, path, body) in [
        ("DELETE", format!("/api/v1/calls/{CALL}"), None),
        (
            "POST",
            format!("/api/v1/calls/{CALL}/hold"),
            Some(json!({"extension": "100"})),
        ),
        (
            "POST",
            format!("/api/v1/calls/{CALL}/transfer/cancel"),
            None,
        ),
    ] {
        let reply = send(&router, method, &path, &caller, body).await;
        assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
        assert_eq!(reply.code(), "call_control_unavailable");
    }
    let list = send(&router, "GET", "/api/v1/calls", &caller, None).await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.body, json!({"items": [], "next_cursor": null}));
}

/// `GET /api/v1/calls/active` resta la rotta delle chiamate attive
/// (`ActiveCalls: Elenco`), non il dettaglio di una chiamata `active`.
#[tokio::test]
async fn active_route_unchanged() {
    let (fx, _fake, router) = setup().await;
    let caller = admin(&fx).await;
    let reply = send(&router, "GET", "/api/v1/calls/active", &caller, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["available"], false);
    let only_control = app(&fx, "crm", &[(Module::CallControl, Level::Scrittura)]).await;
    let reply = send(&router, "GET", "/api/v1/calls/active", &only_control, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

/// Elenco a cursore sull'`id`; `consultation.to` e `call` mascherati senza
/// `PersonalData: Lettura`, in chiaro con.
#[tokio::test]
async fn list_cursor_and_numbers_visible() {
    let (fx, _fake, router) = setup().await;
    let mut consulting = handle("acme", "1795506737.2", CallOrigin::Phone);
    consulting.state = ControlState::Consulting;
    consulting.held_by = Some("100".to_string());
    consulting.consultation = Some((EXTERNAL.to_string(), false));
    register(&fx, consulting);
    register(&fx, handle("acme", "1795506737.3", CallOrigin::Phone));
    snapshot(
        &fx,
        "1795506737.2",
        ("extension", "100"),
        ("external", EXTERNAL),
    );
    let masked = app(&fx, "crm", &[(Module::CallControl, Level::Elenco)]).await;
    let clear = app(
        &fx,
        "crm-dati",
        &[
            (Module::CallControl, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;

    let first = send(&router, "GET", "/api/v1/calls?limit=2", &masked, None).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    let items = first.body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], CALL);
    assert_eq!(items[0]["consultation"], Value::Null);
    assert_eq!(items[0]["call"], Value::Null);
    let consult = &items[1];
    assert_eq!(consult["state"], "consulting");
    assert_eq!(consult["held_by"], "100");
    assert_eq!(consult["consultation"]["answered"], false);
    let to = consult["consultation"]["to"].as_str().unwrap();
    assert_ne!(to, EXTERNAL);
    assert!(!to.contains("0699887"), "{to}");
    assert_eq!(consult["call"]["callee"]["number"], "06 ••• ••• 756");
    let cursor = first.body["next_cursor"].as_str().unwrap();
    let second = send(
        &router,
        "GET",
        &format!("/api/v1/calls?limit=2&cursor={cursor}"),
        &masked,
        None,
    )
    .await;
    let items = second.body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], "1795506737.3");
    assert_eq!(second.body["next_cursor"], Value::Null);

    let read = send(&router, "GET", "/api/v1/calls/1795506737.2", &clear, None).await;
    assert_eq!(
        read.status,
        StatusCode::FORBIDDEN,
        "Elenco non basta per il dettaglio"
    );
    let full = send(&router, "GET", "/api/v1/calls", &clear, None).await;
    let consult = &full.body["items"][1];
    assert_eq!(consult["consultation"]["to"], EXTERNAL);
    assert_eq!(consult["call"]["callee"]["number"], EXTERNAL);
}

/// La sessione di un utente con il solo ruolo `privacy-admin` (seed 11:
/// `CallControl: Nessuno`) non comanda le chiamate.
#[tokio::test]
async fn privacy_admin_cannot_control() {
    let (fx, _fake, router) = setup().await;
    let id = add_user(&fx, "privacy", &["privacy-admin"]).await;
    let caller = Auth::Cookie(cookie_of(&fx, &id).await);
    let reply = send(&router, "GET", "/api/v1/calls", &caller, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    add_role(
        &fx,
        "centralino",
        10,
        &[(Module::CallControl, Level::Scrittura)],
    )
    .await;
    let id = add_user(&fx, "centralinista", &["centralino"]).await;
    let caller = Auth::Cookie(cookie_of(&fx, &id).await);
    let reply = send(
        &router,
        "POST",
        &format!("/api/v1/calls/{CALL}/hold"),
        &caller,
        Some(json!({"extension": "100"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["id"], CALL);
}

// ------------------------------------------- token personali (pezzo 10)

/// Token personale di un utente nuovo con `CallControl` al livello `level`
/// (tutti i permessi dell'utente, `PersonalTokens` per crearlo) e, se c'è,
/// l'interno `extension` legato.
async fn personal(fx: &Fx, username: &str, level: Level, extension: Option<&str>) -> Auth {
    let role = format!("chiamate-{username}");
    add_role(
        fx,
        &role,
        10,
        &[
            (Module::PersonalTokens, Level::Scrittura),
            (Module::CallControl, level),
        ],
    )
    .await;
    let id = add_user(fx, username, &[role.as_str()]).await;
    if let Some(number) = extension {
        fx.tenant
            .db
            .collection::<mongodb::bson::Document>("extensions")
            .update_one(
                mongodb::bson::doc! {"_id": number},
                mongodb::bson::doc! {"$set": {"user_id": &id}},
            )
            .await
            .unwrap();
    }
    let actor = actor(fx, &id).await;
    Auth::Bearer(personal_token(fx, &actor, None, false).await.value)
}

fn ids_of(reply: &Reply) -> Vec<String> {
    reply.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call["id"].as_str().unwrap().to_string())
        .collect()
}

/// Spec §10.1: il click-to-call parte dal proprio interno (anche senza
/// `extension`), un altro interno è 403 `extension_not_allowed`, i comandi
/// sulle chiamate di un altro interno sono 404 e non partono.
#[tokio::test]
async fn personal_click_to_call_own_extension() {
    let (fx, fake, router) = setup().await;
    snapshot(&fx, CALL, ("extension", "100"), ("external", EXTERNAL));
    let caller = personal(&fx, "mario", Level::Scrittura, Some("100")).await;

    let reply = send(
        &router,
        "POST",
        "/api/v1/calls",
        &caller,
        Some(json!({"to": EXTERNAL})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    let id = reply.body["id"].as_str().unwrap().to_string();
    assert_eq!(*fake.originated.lock().unwrap(), [("100".to_string(), id)]);

    let reply = send(
        &router,
        "POST",
        "/api/v1/calls",
        &caller,
        Some(json!({"extension": "101", "to": EXTERNAL})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.code(), "extension_not_allowed");
    let reply = send(
        &router,
        "POST",
        &format!("/api/v1/calls/{CALL}/hold"),
        &caller,
        Some(json!({"extension": "101"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.code(), "extension_not_allowed");
    assert_eq!(fake.originated.lock().unwrap().len(), 1);
    assert!(
        fake.received().is_empty(),
        "i 403 non arrivano alla sessione"
    );

    // La propria chiamata: il comando parte per conto di 100.
    let reply = send(
        &router,
        "POST",
        &format!("/api/v1/calls/{CALL}/hold"),
        &caller,
        Some(json!({})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        fake.received().pop().unwrap().extension.as_deref(),
        Some("100")
    );

    // Chiamate di 101: registrata (la sessione risponde `not_a_party`) e
    // solo nell'istantanea.
    let foreign = "1795506737.9";
    register(&fx, handle("acme", foreign, CallOrigin::Phone));
    snapshot(&fx, foreign, ("extension", "101"), ("external", EXTERNAL));
    snapshot(
        &fx,
        "1795506737.5",
        ("external", EXTERNAL),
        ("extension", "101"),
    );
    let before = fake.received().len();
    fake.fail_next(CommandError::NotAParty);
    let reply = send(
        &router,
        "DELETE",
        &format!("/api/v1/calls/{foreign}"),
        &caller,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    assert_eq!(reply.code(), "not_found");
    assert_eq!(
        fake.received()[before].extension.as_deref(),
        Some("100"),
        "il riaggancio va alla sessione per conto di 100"
    );
    for path in [
        "/api/v1/calls/1795506737.5/hold",
        "/api/v1/calls/1795506737.5/resume",
    ] {
        let reply = send(&router, "POST", path, &caller, Some(json!({}))).await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{path}: {}",
            reply.body
        );
    }
    let reply = send(
        &router,
        "DELETE",
        "/api/v1/calls/1795506737.5",
        &caller,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    assert_eq!(fake.received().len(), before + 1, "nessun altro comando");
}

/// Spec §10.1: elenco e dettaglio con un token personale vedono solo le
/// chiamate di cui il proprio interno è parte (o che ha messo in attesa);
/// le altre, anche registrate, sono 404.
#[tokio::test]
async fn personal_list_and_detail_filtered() {
    let (fx, _fake, router) = setup().await;
    snapshot(&fx, CALL, ("extension", "100"), ("external", EXTERNAL));
    let foreign = "1795506737.9";
    register(&fx, handle("acme", foreign, CallOrigin::Phone));
    snapshot(&fx, foreign, ("extension", "101"), ("external", EXTERNAL));
    // Registrata ma non ancora nell'istantanea: invisibile con `Only`.
    let unknown = "1795506737.3";
    register(&fx, handle("acme", unknown, CallOrigin::Phone));
    // Messa in attesa da 100: è fra le sue.
    let mut held = handle("acme", "1795506737.4", CallOrigin::Phone);
    held.held_by = Some("100".to_string());
    register(&fx, held);

    let lister = personal(&fx, "mario", Level::Elenco, Some("100")).await;
    let reply = send(&router, "GET", "/api/v1/calls", &lister, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(ids_of(&reply), [CALL, "1795506737.4"]);

    let reader = personal(&fx, "luigi", Level::Lettura, Some("101")).await;
    let reply = send(&router, "GET", "/api/v1/calls", &reader, None).await;
    assert_eq!(ids_of(&reply), [foreign]);
    let reply = send(
        &router,
        "GET",
        &format!("/api/v1/calls/{foreign}"),
        &reader,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["id"], foreign);
    for id in [CALL, unknown, "1795506737.4", "1795506737.77"] {
        let reply = send(
            &router,
            "GET",
            &format!("/api/v1/calls/{id}"),
            &reader,
            None,
        )
        .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{id}: {}", reply.body);
        assert_eq!(reply.code(), "not_found");
    }
}

/// Spec §10.1: un token personale senza interno legato riceve 403
/// `extension_required` su ognuna delle 9 rotte (comandi, elenco e
/// dettaglio), e nessun comando parte.
#[tokio::test]
async fn personal_without_extension() {
    let (fx, fake, router) = setup().await;
    snapshot(&fx, CALL, ("extension", "100"), ("external", EXTERNAL));
    let caller = personal(&fx, "mario", Level::Scrittura, None).await;
    for route in routes() {
        let reply = send(&router, route.method, &route.path, &caller, route.body).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{} {}: {}",
            route.method,
            route.path,
            reply.body
        );
        assert_eq!(
            reply.code(),
            "extension_required",
            "{} {}",
            route.method,
            route.path
        );
        assert_eq!(
            reply.body["error"]["message"], "Nessun interno legato all'utente.",
            "{} {}",
            route.method, route.path
        );
    }
    assert!(fake.received().is_empty());
    assert!(fake.originated.lock().unwrap().is_empty());
    // Sotto il livello resta `forbidden`, anche senza interno.
    let lister = personal(&fx, "luigi", Level::Elenco, None).await;
    let reply = send(
        &router,
        "POST",
        &format!("/api/v1/calls/{CALL}/hold"),
        &lister,
        Some(json!({})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "forbidden");
}

/// Sessione e applicazioni restano `All` (spec §10.1): vedono ogni
/// chiamata del tenant, anche quelle che l'istantanea non conosce, agiscono
/// per l'interno del corpo e senza `extension` ricevono 422.
#[tokio::test]
async fn session_and_application_still_all() {
    let (fx, fake, router) = setup().await;
    snapshot(&fx, CALL, ("extension", "100"), ("external", EXTERNAL));
    let foreign = "1795506737.9";
    register(&fx, handle("acme", foreign, CallOrigin::Phone));
    let session = admin(&fx).await;
    let lister = app(&fx, "crm-elenco", &[(Module::CallControl, Level::Lettura)]).await;
    let writer = app(&fx, "crm", &[(Module::CallControl, Level::Scrittura)]).await;
    for caller in [&session, &lister, &writer] {
        let reply = send(&router, "GET", "/api/v1/calls", caller, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert_eq!(ids_of(&reply), [CALL, foreign]);
        let reply = send(
            &router,
            "GET",
            &format!("/api/v1/calls/{foreign}"),
            caller,
            None,
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }
    for caller in [&session, &writer] {
        let reply = send(
            &router,
            "POST",
            &format!("/api/v1/calls/{CALL}/hold"),
            caller,
            Some(json!({"extension": "101"})),
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert_eq!(
            fake.received().pop().unwrap().extension.as_deref(),
            Some("101")
        );
        let reply = send(
            &router,
            "POST",
            &format!("/api/v1/calls/{CALL}/hold"),
            caller,
            Some(json!({})),
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            reply.body
        );
        assert_eq!(reply.field(), "extension");
    }
}

// ------------------------------------------------- Web CTI (pezzo 11)

/// Token personale di un utente nuovo con il solo `WebCti: Scrittura`
/// (più `PersonalTokens` per crearlo) e, se c'è, l'interno `extension`.
async fn web_cti_personal(fx: &Fx, username: &str, extension: Option<&str>) -> Auth {
    let role = format!("web-cti-{username}");
    add_role(
        fx,
        &role,
        10,
        &[
            (Module::PersonalTokens, Level::Scrittura),
            (Module::WebCti, Level::Scrittura),
        ],
    )
    .await;
    let id = add_user(fx, username, &[role.as_str()]).await;
    if let Some(number) = extension {
        fx.tenant
            .db
            .collection::<mongodb::bson::Document>("extensions")
            .update_one(
                mongodb::bson::doc! {"_id": number},
                mongodb::bson::doc! {"$set": {"user_id": &id}},
            )
            .await
            .unwrap();
    }
    let actor = actor(fx, &id).await;
    Auth::Bearer(personal_token(fx, &actor, None, false).await.value)
}

/// Spec §15: un token personale con il solo `WebCti: Scrittura` fa
/// click-to-call dal proprio interno, vede solo le proprie chiamate e sulle
/// altre ottiene i codici di oggi (Ruling P10): riaggancio e dettaglio 404;
/// attesa, ripresa, trasferimento, completamento e annullamento di una
/// chiamata registrata 409 `not_a_party`; una chiamata solo nell'istantanea
/// 404. Senza interno legato 403 `extension_required`.
#[tokio::test]
async fn personal_web_cti_only_own() {
    let (fx, fake, router) = setup().await;
    snapshot(&fx, CALL, ("extension", "100"), ("external", EXTERNAL));
    let foreign = "1795506737.9";
    register(&fx, handle("acme", foreign, CallOrigin::Phone));
    snapshot(&fx, foreign, ("extension", "101"), ("external", EXTERNAL));
    let snapshot_only = "1795506737.5";
    snapshot(
        &fx,
        snapshot_only,
        ("external", EXTERNAL),
        ("extension", "101"),
    );
    let caller = web_cti_personal(&fx, "mario", Some("100")).await;

    // Click-to-call senza `extension`: parte dal proprio interno.
    let reply = send(
        &router,
        "POST",
        "/api/v1/calls",
        &caller,
        Some(json!({"to": EXTERNAL})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    let id = reply.body["id"].as_str().unwrap().to_string();
    assert_eq!(*fake.originated.lock().unwrap(), [("100".to_string(), id)]);
    // Con l'interno di un altro: 403 `extension_not_allowed`.
    let reply = send(
        &router,
        "POST",
        "/api/v1/calls",
        &caller,
        Some(json!({"extension": "101", "to": EXTERNAL})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.code(), "extension_not_allowed");
    assert_eq!(fake.originated.lock().unwrap().len(), 1);

    // Elenco: le sole chiamate di A; dettaglio di una di B: 404.
    let reply = send(&router, "GET", "/api/v1/calls", &caller, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(ids_of(&reply), [CALL]);
    let reply = send(
        &router,
        "GET",
        &format!("/api/v1/calls/{foreign}"),
        &caller,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    assert_eq!(reply.code(), "not_found");
    let reply = send(
        &router,
        "GET",
        &format!("/api/v1/calls/{CALL}"),
        &caller,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // Comandi su una chiamata registrata di B: riaggancio 404, gli altri
    // 409 `not_a_party` (la sessione rifiuta, `run_command` li traduce).
    fake.fail_next(CommandError::NotAParty);
    let reply = send(
        &router,
        "DELETE",
        &format!("/api/v1/calls/{foreign}"),
        &caller,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    for (suffix, body) in [
        ("/hold", Some(json!({}))),
        ("/resume", Some(json!({}))),
        ("/transfer", Some(json!({"to": "102", "mode": "blind"}))),
        ("/transfer/complete", None),
        ("/transfer/cancel", None),
    ] {
        fake.fail_next(CommandError::NotAParty);
        let reply = send(
            &router,
            "POST",
            &format!("/api/v1/calls/{foreign}{suffix}"),
            &caller,
            body,
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::CONFLICT,
            "{suffix}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "not_a_party", "{suffix}");
    }
    // Una chiamata solo nell'istantanea: 404 a ogni comando.
    for (method, suffix, body) in [
        ("DELETE", "", None),
        ("POST", "/hold", Some(json!({}))),
        ("POST", "/resume", Some(json!({}))),
    ] {
        let reply = send(
            &router,
            method,
            &format!("/api/v1/calls/{snapshot_only}{suffix}"),
            &caller,
            body,
        )
        .await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{method} {suffix}: {}",
            reply.body
        );
    }

    // Senza interno legato: 403 `extension_required`.
    let unlinked = web_cti_personal(&fx, "luigi", None).await;
    let reply = send(
        &router,
        "POST",
        "/api/v1/calls",
        &unlinked,
        Some(json!({"to": EXTERNAL})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.code(), "extension_required");
    let reply = send(&router, "GET", "/api/v1/calls", &unlinked, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.code(), "extension_required");
}

/// Spec §15: `WebCti` da solo non apre nulla alla sessione del pannello:
/// ognuna delle 9 rotte è 403 `forbidden` e nessun comando parte.
#[tokio::test]
async fn session_with_only_web_cti_forbidden() {
    let (fx, fake, router) = setup().await;
    snapshot(&fx, CALL, ("extension", "100"), ("external", EXTERNAL));
    add_role(
        &fx,
        "solo-web-cti",
        10,
        &[(Module::WebCti, Level::Scrittura)],
    )
    .await;
    let id = add_user(&fx, "sessione-cti", &["solo-web-cti"]).await;
    let caller = Auth::Cookie(cookie_of(&fx, &id).await);
    for route in routes() {
        let reply = send(&router, route.method, &route.path, &caller, route.body).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{} {}: {}",
            route.method,
            route.path,
            reply.body
        );
        assert_eq!(reply.code(), "forbidden", "{} {}", route.method, route.path);
    }
    assert!(fake.received().is_empty());
    assert!(fake.originated.lock().unwrap().is_empty());
}

/// Spec §15: un token personale con il solo `WebCti: Scrittura` (più
/// `PersonalTokens` per crearlo) apre soltanto le 10 rotte del proprio
/// interno. Le altre rotte v1 di chiamate, CDR, segreteria, interni e
/// contatti restano 403 `forbidden`, anche sul proprio interno, e il
/// WebSocket v1 nega ogni tipo di evento.
#[tokio::test]
async fn personal_web_cti_opens_nothing_else() {
    let (fx, _fake, router) = setup().await;
    let caller = web_cti_personal(&fx, "solo-cti", Some("100")).await;
    for path in [
        "/api/v1/calls/active",
        "/api/v1/cdr",
        "/api/v1/voicemail-boxes",
        "/api/v1/voicemail-boxes/100/messages",
        "/api/v1/extensions",
        "/api/v1/extensions/100",
        "/api/v1/contacts",
    ] {
        let reply = send(&router, "GET", path, &caller, None).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{path}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "forbidden", "{path}");
    }

    let Auth::Bearer(token) = &caller else {
        unreachable!("token personale")
    };
    let addr = crate::common::ws_server(fx.state.clone()).await;
    let bearer = format!("Bearer {token}");
    let mut ws = crate::common::ws_open(addr, "/api/v1/events", &[("authorization", &bearer)])
        .await
        .expect("apertura con il token personale");
    crate::common::ws_send(&mut ws, json!({"type": "subscribe", "events": ["*"]})).await;
    let subscribed = crate::common::ws_recv(&mut ws).await;
    assert_eq!(subscribed["type"], "subscribed", "{subscribed}");
    assert_eq!(subscribed["events"], json!([]), "{subscribed}");
    let denied = subscribed["denied"].as_array().expect("denied");
    assert!(!denied.is_empty(), "{subscribed}");
    assert!(
        denied.iter().all(|kind| kind["code"] == "forbidden"),
        "{subscribed}"
    );
}
