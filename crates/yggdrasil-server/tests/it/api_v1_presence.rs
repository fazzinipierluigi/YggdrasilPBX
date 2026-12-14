//! Presenza nella v1 (Fase 4, pezzo 6, Task 9, spec §9): le tre rotte
//! `Presence` con sessione e applicazioni, 401 e 403, 404 per interno
//! inesistente, postazione e interno di un altro tenant, 422 del §9.5, 503
//! `presence_unavailable` senza Asterisk, elenco a cursore con i filtri,
//! campo `state` dal tracciatore degli eventi, audit dopo un `PATCH` e
//! OpenAPI. AstDB è un finto in memoria che risponde come `ygg-dnd`; MongoDB
//! è reale (sotto `flock`).

use crate::api_v1_bearer::app_with_token;
use crate::api_v1_personal_bearer::personal_token;
use crate::api_v1_users::cookie_of;
use crate::users_service::{Fx, actor, add_role, add_user, fixture};

use axum::Router;
use axum::http::{Request, StatusCode, header};
use mongodb::bson::doc;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module};
use yggdrasil_db::TenantSlug;
use yggdrasil_server::events::bus::SnapshotChange;
use yggdrasil_server::events::model::{ExtensionDevices, ExtensionStateData, ExtensionStatus};
use yggdrasil_server::services::astdb::{AstDb, AstDbFuture, DndOp, DndReply};
use yggdrasil_server::services::audit;
use yggdrasil_telephony::extension::{EXTENSIONS_COLLECTION, create_extension};

/// AstDB finto: solo le chiavi del non disturbare, con le regole di
/// `ygg-dnd` (`prev` dalla chiave); le richieste si contano.
#[derive(Default)]
struct Fake {
    keys: Mutex<BTreeMap<String, bool>>,
    requests: Mutex<Vec<(String, &'static str, String)>>,
}

impl Fake {
    fn requests(&self) -> Vec<(String, &'static str, String)> {
        self.requests.lock().unwrap().clone()
    }
}

impl AstDb for Fake {
    fn get<'a>(&'a self, _family: &'a str, _key: &'a str) -> AstDbFuture<'a, Option<String>> {
        Box::pin(async { Ok(None) })
    }

    fn put<'a>(&'a self, _family: &'a str, _key: &'a str, _value: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn del<'a>(&'a self, _family: &'a str, _key: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    fn del_if<'a>(
        &'a self,
        _family: &'a str,
        _key: &'a str,
        _expected: &'a str,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    fn tree<'a>(&'a self, _family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn dnd<'a>(
        &'a self,
        slug: &'a str,
        extension: &'a str,
        op: DndOp,
        source: &'a str,
    ) -> AstDbFuture<'a, DndReply> {
        Box::pin(async move {
            let (name, dnd) = match op {
                DndOp::On => ("on", true),
                DndOp::Off => ("off", false),
                DndOp::Seed => ("seed", true),
                DndOp::Clear => ("clear", false),
            };
            let mut requests = self.requests.lock().unwrap();
            requests.push((extension.to_string(), name, source.to_string()));
            let req = format!("r{}", requests.len());
            drop(requests);
            let key = format!("{slug}/{extension}");
            let prev = self.keys.lock().unwrap().insert(key, dnd).unwrap_or(false);
            Ok(DndReply { req, dnd, prev })
        })
    }

    fn dnd_desk<'a>(&'a self, _slug: &'a str, _desk: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// Credenziale di una richiesta.
#[derive(Clone)]
enum Auth {
    None,
    Cookie(String),
    Bearer(String),
}

struct Reply {
    status: StatusCode,
    body: Value,
}

impl Reply {
    fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or("")
    }

    fn field(&self) -> Option<&str> {
        self.body["error"]["field"].as_str()
    }
}

async fn send(router: &Router, method: &str, uri: &str, auth: &Auth, body: Option<Value>) -> Reply {
    send_raw(router, method, uri, auth, body.map(|body| body.to_string())).await
}

/// Come [`send`], con il corpo così com'è (anche rotto).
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
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Reply {
        status,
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

/// `acme` con gli interni 100, 101 e 102, la postazione 120 e, in `beta`,
/// l'interno 300. Con `astdb` il finto risponde come `ygg-dnd`, senza
/// Asterisk non c'è backend.
async fn setup(astdb: bool) -> (Fx, Arc<Fake>, Router) {
    let mut fx = fixture().await;
    for number in ["100", "101", "102", "120"] {
        create_extension(&fx.tenant.db, number, &format!("Interno {number}"), "acme")
            .await
            .unwrap();
    }
    fx.tenant
        .db
        .collection::<mongodb::bson::Document>(EXTENSIONS_COLLECTION)
        .update_one(doc! {"_id": "120"}, doc! {"$set": {"hot_desk": true}})
        .await
        .unwrap();
    let beta = fx.state.mongo.tenant(&TenantSlug::parse("beta").unwrap());
    create_extension(&beta, "300", "Interno 300", "beta")
        .await
        .unwrap();
    let fake = Arc::new(Fake::default());
    if astdb {
        fx.state.hotdesk.backend = Some(fake.clone() as Arc<dyn AstDb>);
    }
    let router = yggdrasil_server::api_v1::router(fx.state.clone());
    (fx, fake, router)
}

/// Una rotta: metodo, percorso, corpo e livello chiesto dalla guardia.
struct Route {
    method: &'static str,
    path: &'static str,
    body: Option<Value>,
    level: Level,
}

fn routes() -> Vec<Route> {
    vec![
        Route {
            method: "GET",
            path: "/api/v1/presence",
            body: None,
            level: Level::Elenco,
        },
        Route {
            method: "GET",
            path: "/api/v1/presence/100",
            body: None,
            level: Level::Lettura,
        },
        Route {
            method: "PATCH",
            path: "/api/v1/presence/100",
            body: Some(json!({"status": "away"})),
            level: Level::Scrittura,
        },
        Route {
            method: "PATCH",
            path: "/api/v1/presence/101",
            body: Some(json!({"dnd": true})),
            level: Level::Scrittura,
        },
    ]
}

/// Ogni rotta risponde 200 alla sessione dell'amministratore e a
/// un'applicazione `Presence: Scrittura`; 401 senza credenziale; 403 senza
/// `Presence` e, sopra `Elenco`, con `Presence: Elenco`.
#[tokio::test]
async fn routes_permissions() {
    let (fx, _fake, router) = setup(true).await;
    let callers = [
        admin(&fx).await,
        app(&fx, "crm", &[(Module::Presence, Level::Scrittura)]).await,
    ];
    let without = app(&fx, "senza", &[(Module::Extensions, Level::Scrittura)]).await;
    let lister = app(&fx, "elenco", &[(Module::Presence, Level::Elenco)]).await;
    for route in routes() {
        for caller in &callers {
            let reply = send(
                &router,
                route.method,
                route.path,
                caller,
                route.body.clone(),
            )
            .await;
            assert_eq!(
                reply.status,
                StatusCode::OK,
                "{} {}: {}",
                route.method,
                route.path,
                reply.body
            );
        }
        let reply = send(
            &router,
            route.method,
            route.path,
            &Auth::None,
            route.body.clone(),
        )
        .await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", route.path);
        let reply = send(
            &router,
            route.method,
            route.path,
            &without,
            route.body.clone(),
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", route.path);
        assert_eq!(reply.code(), "forbidden");
        let reply = send(
            &router,
            route.method,
            route.path,
            &lister,
            route.body.clone(),
        )
        .await;
        if route.level == Level::Elenco {
            assert_eq!(reply.status, StatusCode::OK, "{}", route.path);
        } else {
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", route.path);
            assert_eq!(reply.code(), "forbidden");
        }
    }
}

/// Interno inesistente, postazione, interno di `beta`, numero non valido:
/// 404 `not_found` in lettura e in scrittura, senza richieste ad Asterisk.
#[tokio::test]
async fn not_found_cases() {
    let (fx, fake, router) = setup(true).await;
    let caller = admin(&fx).await;
    for extension in ["999", "120", "300", "a%2Fb"] {
        let path = format!("/api/v1/presence/{extension}");
        let reply = send(&router, "GET", &path, &caller, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{extension}");
        assert_eq!(reply.code(), "not_found");
        for body in [json!({"dnd": true}), json!({"status": "away"})] {
            let reply = send(&router, "PATCH", &path, &caller, Some(body)).await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND, "{extension}");
            assert_eq!(reply.code(), "not_found");
        }
    }
    assert!(fake.requests().is_empty());
}

/// Errori di validazione del §9.5: 422 `validation` con il campo, corpo
/// vuoto senza campo, JSON rotto 400; filtri dell'elenco non validi 422.
#[tokio::test]
async fn validation_cases() {
    let (fx, fake, router) = setup(true).await;
    let caller = admin(&fx).await;
    let path = "/api/v1/presence/100";
    for (body, field) in [
        (json!({"status": "sleeping"}), Some("status")),
        (json!({"dnd": "si"}), Some("dnd")),
        (json!({"dnd": 1}), Some("dnd")),
        (json!({}), None),
        (json!({"dnd": null, "status": null}), None),
    ] {
        let reply = send(&router, "PATCH", path, &caller, Some(body.clone())).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation", "{body}");
        assert_eq!(reply.field(), field, "{body}");
    }
    // Campo sconosciuto.
    let reply = send(
        &router,
        "PATCH",
        path,
        &caller,
        Some(json!({"dnd": true, "colore": "rosso"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    // JSON rotto: 400.
    let reply = send_raw(&router, "PATCH", path, &caller, Some("{".to_string())).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.code(), "validation");
    // Filtri dell'elenco.
    for (query, field) in [
        ("dnd=forse", "dnd"),
        ("dnd=", "dnd"),
        ("status=dormendo", "status"),
    ] {
        let reply = send(
            &router,
            "GET",
            &format!("/api/v1/presence?{query}"),
            &caller,
            None,
        )
        .await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{query}");
        assert_eq!(reply.code(), "validation");
        assert_eq!(reply.field(), Some(field), "{query}");
    }
    for query in ["limit=0", "limit=201", "cursor=%%%"] {
        let reply = send(
            &router,
            "GET",
            &format!("/api/v1/presence?{query}"),
            &caller,
            None,
        )
        .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(reply.code(), "validation");
    }
    assert!(fake.requests().is_empty());
}

/// Senza Asterisk: `dnd` dà 503 `presence_unavailable` e non cambia nulla,
/// anche insieme a `status`; il solo `status` passa.
#[tokio::test]
async fn unavailable_without_ari() {
    let (fx, _fake, router) = setup(false).await;
    let caller = admin(&fx).await;
    let path = "/api/v1/presence/100";
    for body in [
        json!({"dnd": true}),
        json!({"dnd": false, "status": "away"}),
    ] {
        let reply = send(&router, "PATCH", path, &caller, Some(body.clone())).await;
        assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(reply.code(), "presence_unavailable");
    }
    let reply = send(&router, "GET", path, &caller, None).await;
    assert_eq!(reply.body["dnd"], json!(false));
    assert_eq!(reply.body["status"], json!("available"));
    let reply = send(
        &router,
        "PATCH",
        path,
        &caller,
        Some(json!({"status": "away"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["status"], json!("away"));
    assert_eq!(reply.body["dnd"], json!(false));
}

/// `PATCH` con `dnd` e `status`: richiesta a `ygg-dnd` con origine `api`,
/// risposta con la presenza aggiornata, audit con l'attore
/// `applicazione:<id>` solo per i cambi veri; lo stesso `dnd` va sempre ad
/// Asterisk.
#[tokio::test]
async fn patch_writes_and_audits() {
    let (fx, fake, router) = setup(true).await;
    let (app_id, _, token) =
        app_with_token(&fx, "crm", &[(Module::Presence, Level::Scrittura)]).await;
    let caller = Auth::Bearer(token);
    let path = "/api/v1/presence/100";
    let reply = send(
        &router,
        "PATCH",
        path,
        &caller,
        Some(json!({"dnd": true, "status": "meeting"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["extension"], json!("100"));
    assert_eq!(reply.body["name"], json!("Interno 100"));
    assert_eq!(reply.body["dnd"], json!(true));
    assert_eq!(reply.body["status"], json!("meeting"));
    assert!(reply.body["dnd_changed_at"].is_string(), "{}", reply.body);
    assert!(reply.body["status_changed_at"].is_string());
    assert_eq!(
        fake.requests(),
        vec![("100".to_string(), "on", "api".to_string())]
    );
    // Gli stessi valori: richiesta ad Asterisk, nessun audit nuovo.
    let reply = send(
        &router,
        "PATCH",
        path,
        &caller,
        Some(json!({"dnd": true, "status": "meeting"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(fake.requests().len(), 2);
    let actor = format!("applicazione:{app_id}");
    let entries: Vec<(String, String, String)> = audit::list(&fx.tenant.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action.starts_with("presence."))
        .map(|entry| (entry.user, entry.action, entry.subject))
        .collect();
    assert_eq!(entries.len(), 2, "una voce per cambio vero: {entries:?}");
    assert!(entries.contains(&(
        actor.clone(),
        audit::PRESENCE_DND.to_string(),
        "extension 100 dnd true".to_string()
    )));
    assert!(entries.contains(&(
        actor,
        audit::PRESENCE_STATUS.to_string(),
        "extension 100 status meeting".to_string()
    )));
    let reply = send(&router, "GET", path, &caller, None).await;
    assert_eq!(reply.body["dnd"], json!(true));
    assert_eq!(reply.body["status"], json!("meeting"));
}

fn extensions_of(reply: &Reply) -> Vec<String> {
    reply.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["extension"].as_str().unwrap().to_string())
        .collect()
}

/// Elenco a cursore sul numero, senza postazioni, con i valori
/// predefiniti per gli interni senza documento, e filtri `dnd` e `status`.
#[tokio::test]
async fn list_cursor_and_filters() {
    let (fx, _fake, router) = setup(true).await;
    let caller = admin(&fx).await;
    let reply = send(&router, "GET", "/api/v1/presence?limit=2", &caller, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(extensions_of(&reply), ["100", "101"]);
    let first = &reply.body["items"][0];
    assert_eq!(first["dnd"], json!(false));
    assert_eq!(first["status"], json!("available"));
    assert_eq!(first["dnd_changed_at"], Value::Null);
    assert_eq!(first["status_changed_at"], Value::Null);
    let cursor = reply.body["next_cursor"].as_str().unwrap().to_string();
    let reply = send(
        &router,
        "GET",
        &format!("/api/v1/presence?limit=2&cursor={cursor}"),
        &caller,
        None,
    )
    .await;
    assert_eq!(extensions_of(&reply), ["102"]);
    assert_eq!(reply.body["next_cursor"], Value::Null);

    let reply = send(
        &router,
        "PATCH",
        "/api/v1/presence/101",
        &caller,
        Some(json!({"status": "meeting"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/presence/102",
        &caller,
        Some(json!({"dnd": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    for (query, expected) in [
        ("dnd=true", vec!["102"]),
        ("dnd=false", vec!["100", "101"]),
        ("status=meeting", vec!["101"]),
        ("status=available&dnd=true", vec!["102"]),
        ("status=meeting&dnd=true", vec![]),
        ("status=out_of_office", vec![]),
    ] {
        let reply = send(
            &router,
            "GET",
            &format!("/api/v1/presence?{query}"),
            &caller,
            None,
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{query}");
        assert_eq!(extensions_of(&reply), expected, "{query}");
    }
}

/// `state`: `null` senza tracciatore (ARI scollegato), poi i campi di
/// `extension.state` senza `extension`, `name` e `dnd`.
#[tokio::test]
async fn state_field() {
    let (fx, _fake, router) = setup(true).await;
    let caller = admin(&fx).await;
    let reply = send(&router, "GET", "/api/v1/presence/100", &caller, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["state"], Value::Null);
    let bus = fx.state.services.events();
    bus.update_snapshot(
        "acme",
        SnapshotChange::Extension(ExtensionStateData {
            extension: "100".to_string(),
            name: "Interno 100".to_string(),
            registered: true,
            devices: ExtensionDevices {
                phone: true,
                browser: false,
            },
            status: ExtensionStatus::Idle,
            ringing: true,
            dnd: false,
            desk: Some("120".to_string()),
        }),
    );
    // Istantanea presente ma ARI non disponibile: ancora `null`.
    let reply = send(&router, "GET", "/api/v1/presence/100", &caller, None).await;
    assert_eq!(reply.body["state"], Value::Null);
    bus.set_available(true);
    let expected = json!({
        "registered": true,
        "status": "idle",
        "ringing": true,
        "desk": "120",
    });
    let reply = send(&router, "GET", "/api/v1/presence/100", &caller, None).await;
    assert_eq!(reply.body["state"], expected);
    let reply = send(&router, "GET", "/api/v1/presence", &caller, None).await;
    assert_eq!(reply.body["items"][0]["state"], expected);
    // Interno che il tracciatore non conosce ancora.
    assert_eq!(reply.body["items"][1]["state"], Value::Null);
}

/// OpenAPI: le tre rotte con i loro errori e lo schema `Presence`.
#[test]
fn openapi_documents_presence() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    let paths = &document["paths"];
    for (path, method, statuses) in [
        (
            "/api/v1/presence",
            "get",
            &["200", "400", "401", "403", "422", "429"][..],
        ),
        (
            "/api/v1/presence/{extension}",
            "get",
            &["200", "401", "403", "404", "429"][..],
        ),
        (
            "/api/v1/presence/{extension}",
            "patch",
            &["200", "400", "401", "403", "404", "422", "429", "503"][..],
        ),
    ] {
        let responses = &paths[path][method]["responses"];
        for status in statuses {
            assert!(
                responses.get(*status).is_some(),
                "{method} {path} senza {status}"
            );
        }
    }
    let schemas = &document["components"]["schemas"];
    for name in ["Presence", "PresencePatch", "PresenceState"] {
        assert!(schemas.get(name).is_some(), "schema {name} assente");
    }
    let presence = &schemas["Presence"]["properties"];
    for field in [
        "extension",
        "name",
        "dnd",
        "dnd_changed_at",
        "status",
        "status_changed_at",
        "state",
    ] {
        assert!(presence.get(field).is_some(), "Presence senza {field}");
    }
}

// ------------------------------------------- token personali (pezzo 10)

/// Token personale di un utente nuovo con `Presence` al livello `level`
/// (tutti i permessi dell'utente, `PersonalTokens` per crearlo) e, se c'è,
/// l'interno `extension` legato.
async fn personal(fx: &Fx, username: &str, level: Level, extension: Option<&str>) -> Auth {
    let role = format!("presenza-{username}");
    add_role(
        fx,
        &role,
        10,
        &[
            (Module::PersonalTokens, Level::Scrittura),
            (Module::Presence, level),
        ],
    )
    .await;
    let id = add_user(fx, username, &[role.as_str()]).await;
    if let Some(number) = extension {
        fx.tenant
            .db
            .collection::<mongodb::bson::Document>(EXTENSIONS_COLLECTION)
            .update_one(doc! {"_id": number}, doc! {"$set": {"user_id": &id}})
            .await
            .unwrap();
    }
    let actor = actor(fx, &id).await;
    Auth::Bearer(personal_token(fx, &actor, None, false).await.value)
}

/// Spec §10.2: `PATCH` con un token personale solo sul proprio interno (un
/// altro è 404, come un interno che non c'è), senza interno legato 403
/// `extension_required`; l'audit ha l'attore del token.
#[tokio::test]
async fn personal_patch_own_only() {
    let (fx, fake, router) = setup(true).await;
    let caller = personal(&fx, "mario", Level::Scrittura, Some("100")).await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/presence/100",
        &caller,
        Some(json!({"dnd": true, "status": "away"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["extension"], json!("100"));
    assert_eq!(reply.body["dnd"], json!(true));
    assert_eq!(reply.body["status"], json!("away"));
    let actors: Vec<String> = audit::list(&fx.tenant.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action.starts_with("presence."))
        .map(|entry| entry.user)
        .collect();
    assert_eq!(actors.len(), 2, "{actors:?}");
    assert!(
        actors.iter().all(|user| user.starts_with("personale:")),
        "{actors:?}"
    );
    for path in ["/api/v1/presence/101", "/api/v1/presence/120"] {
        let reply = send(&router, "PATCH", path, &caller, Some(json!({"dnd": true}))).await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{path}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "not_found");
    }
    assert_eq!(
        fake.requests().len(),
        1,
        "gli altri interni non toccano Asterisk"
    );

    let unlinked = personal(&fx, "luigi", Level::Scrittura, None).await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/presence/100",
        &unlinked,
        Some(json!({"status": "meeting"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert_eq!(reply.code(), "extension_required");
    assert_eq!(
        reply.body["error"]["message"],
        json!("Nessun interno legato all'utente.")
    );
    // Il proprio interno è cambiato una volta sola.
    let reply = send(&router, "GET", "/api/v1/presence/100", &unlinked, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["status"], json!("away"));
}

/// Spec §10.2: le letture della presenza con un token personale vedono
/// tutti gli interni del tenant secondo il livello effettivo, con o senza
/// interno legato.
#[tokio::test]
async fn personal_reads_all() {
    let (fx, _fake, router) = setup(true).await;
    let lister = personal(&fx, "mario", Level::Elenco, Some("100")).await;
    let reply = send(&router, "GET", "/api/v1/presence", &lister, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(extensions_of(&reply), ["100", "101", "102"]);
    // `Elenco` non basta per il dettaglio né per scrivere.
    let reply = send(&router, "GET", "/api/v1/presence/100", &lister, None).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "forbidden");
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/presence/100",
        &lister,
        Some(json!({"status": "away"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "forbidden");

    let reader = personal(&fx, "luigi", Level::Lettura, None).await;
    let reply = send(&router, "GET", "/api/v1/presence", &reader, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(extensions_of(&reply), ["100", "101", "102"]);
    for number in ["100", "101", "102"] {
        let reply = send(
            &router,
            "GET",
            &format!("/api/v1/presence/{number}"),
            &reader,
            None,
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{number}: {}", reply.body);
        assert_eq!(reply.body["extension"], json!(number));
    }
}

// ------------------------------------------------- Web CTI (pezzo 11)

/// Spec §15: con il solo `WebCti: Scrittura` il token personale cambia la
/// presenza del proprio interno (`PATCH` 200), un altro interno è 404 e le
/// letture (`GET /api/v1/presence`, `GET /api/v1/presence/100`) 403.
#[tokio::test]
async fn personal_web_cti_patch_own() {
    let (fx, fake, router) = setup(true).await;
    add_role(
        &fx,
        "web-cti-mario",
        10,
        &[
            (Module::PersonalTokens, Level::Scrittura),
            (Module::WebCti, Level::Scrittura),
        ],
    )
    .await;
    let id = add_user(&fx, "mario", &["web-cti-mario"]).await;
    fx.tenant
        .db
        .collection::<mongodb::bson::Document>(EXTENSIONS_COLLECTION)
        .update_one(doc! {"_id": "100"}, doc! {"$set": {"user_id": &id}})
        .await
        .unwrap();
    let actor = actor(&fx, &id).await;
    let caller = Auth::Bearer(personal_token(&fx, &actor, None, false).await.value);

    let reply = send(
        &router,
        "PATCH",
        "/api/v1/presence/100",
        &caller,
        Some(json!({"dnd": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["dnd"], json!(true));
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/presence/101",
        &caller,
        Some(json!({"dnd": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    assert_eq!(fake.requests().len(), 1);
    for path in ["/api/v1/presence", "/api/v1/presence/100"] {
        let reply = send(&router, "GET", path, &caller, None).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{path}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "forbidden", "{path}");
    }
}
