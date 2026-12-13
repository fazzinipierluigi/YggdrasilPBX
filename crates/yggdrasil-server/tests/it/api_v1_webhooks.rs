//! Rotte v1 dei webhook e delle reti interne della piattaforma (Fase 4,
//! pezzo 9, Task 5; spec §12, §13, §14, §22, §23): ingressi e permessi,
//! creazione con il segreto una volta sola, validazione, modifica, rotazione,
//! prova, registro a cursore, busta nascosta senza `PersonalData`, nuovo
//! tentativo, id di un'altra applicazione, reti della piattaforma, cascata,
//! OpenAPI e messaggi senza testo di librerie. Con MongoDB: sotto `flock`.
//!
//! I destinatari sono server axum locali su `127.0.0.1` raggiunti con un nome
//! (`ricevitore.test`) che la politica dei test risolve sul loopback: la
//! validazione dell'URL rifiuta sempre `127.0.0.1` (ruling P1).

use crate::config_v1::{Auth, ConfigFx, TEST_IP, config_fixture, send, send_raw};
use crate::users_service::add_role;

use axum::Router;
use axum::http::StatusCode;
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
use yggdrasil_acl::{GrantEntry, Level, Module};
use yggdrasil_auth::app_token::{APPLICATIONS_COLLECTION, ApplicationDoc};
use yggdrasil_auth::webhook::{
    DeliveryDoc, DeliveryKind, DeliveryStatus, EnvelopeView, WEBHOOK_DELIVERIES_COLLECTION,
    WEBHOOKS_COLLECTION, WebhookDoc,
};
use yggdrasil_server::api_v1::openapi;
use yggdrasil_server::services::platform_audit;
use yggdrasil_server::webhooks::net::DestinationPolicy;

const URL: &str = "https://crm.example.com/hooks/pbx?k=f4kquery";

struct Env {
    cfx: ConfigFx,
    router: Router,
    admin: Auth,
}

async fn env() -> Env {
    let cfx = config_fixture().await;
    let router = cfx.router_with_client();
    let (_, admin) = cfx.admin().await;
    Env { cfx, router, admin }
}

impl Env {
    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> crate::config_v1::Reply {
        send(&self.router, method, uri, &self.admin, body).await
    }

    /// Applicazione con `ActiveCalls: Elenco`, creata dall'API.
    async fn app(&self, name: &str) -> String {
        let reply = self
            .call(
                "POST",
                "/api/v1/applications",
                Some(
                    json!({"name": name, "grants": [{"module": "ActiveCalls", "level": "Elenco"}]}),
                ),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        reply.body["id"].as_str().unwrap().to_string()
    }

    /// Webhook creato dall'API (201), con il segreto.
    async fn hook(&self, app: &str, url: &str) -> Value {
        let reply = self
            .call(
                "POST",
                &format!("/api/v1/applications/{app}/webhooks"),
                Some(json!({"url": url, "events": ["call.*"]})),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        reply.body
    }

    async fn platform_put(&self, cookie: &str, body: Value) -> crate::config_v1::Reply {
        send_raw(
            &self.router,
            "PUT",
            "/api/v1/platform/webhook-networks",
            &Auth::Cookie(cookie.to_string()),
            &[("x-test-ip", TEST_IP)],
            Some(body.to_string()),
        )
        .await
    }

    /// Apre `10.0.0.0/8` a tutti i tenant: serve per un `http://`.
    async fn open_internal(&self) {
        let cookie = self.cfx.platform_cookie().await;
        let reply = self
            .platform_put(
                &cookie,
                json!({"networks": [{"network": "10.0.0.0/8", "tenants": null}]}),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }

    fn db(&self) -> mongodb::Database {
        self.cfx.acme().db.clone()
    }

    async fn count(&self, collection: &str, filter: Document) -> u64 {
        self.db()
            .collection::<Document>(collection)
            .count_documents(filter)
            .await
            .unwrap()
    }
}

fn grant(module: Module, level: Level) -> GrantEntry {
    GrantEntry { module, level }
}

/// Applicazione scritta nel DB, fuori dalle regole.
async fn insert_app(env: &Env, name: &str, grants: &[(Module, Level)]) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    env.db()
        .collection::<ApplicationDoc>(APPLICATIONS_COLLECTION)
        .insert_one(ApplicationDoc {
            id: id.clone(),
            name: name.to_string(),
            description: None,
            grants: grants.iter().map(|(m, l)| grant(*m, *l)).collect(),
            active: true,
            created_at: DateTime::now(),
            updated_at: DateTime::now(),
            created_by: "altro".to_string(),
        })
        .await
        .unwrap();
    id
}

fn webhook_doc(app_id: &str, url: &str) -> WebhookDoc {
    let now = DateTime::now();
    WebhookDoc {
        id: uuid::Uuid::new_v4().to_string(),
        app_id: app_id.to_string(),
        url: url.to_string(),
        description: None,
        events: vec!["call.*".to_string()],
        enabled: true,
        secret: yggdrasil_server::webhooks::sign::generate_secret(),
        previous_secret: None,
        previous_secret_expires_at: None,
        suspended_at: None,
        consecutive_failures: 0,
        last_success_at: None,
        last_failure_at: None,
        created_at: now,
        created_by: "prova".to_string(),
        updated_at: now,
    }
}

async fn insert_webhook(env: &Env, app_id: &str, url: &str) -> String {
    let doc = webhook_doc(app_id, url);
    let id = doc.id.clone();
    env.db()
        .collection::<WebhookDoc>(WEBHOOKS_COLLECTION)
        .insert_one(doc)
        .await
        .unwrap();
    id
}

fn delivery_doc(
    webhook_id: &str,
    app_id: &str,
    status: DeliveryStatus,
    view: EnvelopeView,
    event_type: &str,
    created_ms: i64,
) -> DeliveryDoc {
    let ping = event_type == "webhook.ping";
    DeliveryDoc {
        id: uuid::Uuid::new_v4().to_string(),
        webhook_id: webhook_id.to_string(),
        app_id: app_id.to_string(),
        kind: if ping {
            DeliveryKind::Ping
        } else {
            DeliveryKind::Event
        },
        event_id: (!ping).then(|| "evt-1".to_string()),
        event_type: event_type.to_string(),
        view,
        body: format!(
            r#"{{"id":"evt-1","type":"{event_type}","data":{{"from":"+393331234567"}}}}"#
        ),
        status,
        error: None,
        attempts: Vec::new(),
        schedule_step: 0,
        next_attempt_at: (status == DeliveryStatus::Pending).then(DateTime::now),
        created_at: DateTime::from_millis(created_ms),
        completed_at: None,
    }
}

async fn insert_deliveries(env: &Env, docs: &[DeliveryDoc]) {
    env.db()
        .collection::<DeliveryDoc>(WEBHOOK_DELIVERIES_COLLECTION)
        .insert_many(docs)
        .await
        .unwrap();
}

/// Consegna scritta a mano, ora.
async fn insert_delivery(
    env: &Env,
    webhook_id: &str,
    app_id: &str,
    status: DeliveryStatus,
    view: EnvelopeView,
) -> String {
    let doc = delivery_doc(
        webhook_id,
        app_id,
        status,
        view,
        "call.started",
        DateTime::now().timestamp_millis(),
    );
    let id = doc.id.clone();
    insert_deliveries(env, std::slice::from_ref(&doc)).await;
    id
}

fn hooks_uri(app: &str) -> String {
    format!("/api/v1/applications/{app}/webhooks")
}

fn hook_uri(app: &str, webhook: &str) -> String {
    format!("/api/v1/applications/{app}/webhooks/{webhook}")
}

fn id_of(body: &Value) -> String {
    body["id"].as_str().unwrap().to_string()
}

// ---------------------------------------------------------------------------
// Destinatario locale
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct Sink {
    hits: Arc<AtomicUsize>,
    hold_ms: Arc<AtomicU64>,
}

async fn sink_answer(axum::extract::State(sink): axum::extract::State<Sink>) -> StatusCode {
    sink.hits.fetch_add(1, Ordering::SeqCst);
    let hold = sink.hold_ms.load(Ordering::SeqCst);
    if hold > 0 {
        tokio::time::sleep(Duration::from_millis(hold)).await;
    }
    StatusCode::OK
}

async fn sink() -> (SocketAddr, Sink) {
    let sink = Sink::default();
    let app = Router::new().fallback(sink_answer).with_state(sink.clone());
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, sink)
}

/// Politica dei test: il loopback è ammesso e `ricevitore.test` vi risolve.
fn local_policy(env: &Env) {
    env.cfx
        .state()
        .services
        .webhooks()
        .set_policy(DestinationPolicy {
            allow_loopback: true,
            lookup: Some(Arc::new(|host: &str| {
                (host == "ricevitore.test").then(|| vec![IpAddr::V4(Ipv4Addr::LOCALHOST)])
            })),
            ..Default::default()
        });
}

fn local_url(addr: SocketAddr) -> String {
    format!("http://ricevitore.test:{}/hook?k=f4kquery", addr.port())
}

// ---------------------------------------------------------------------------
// Test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn every_route_401_403() {
    let env = env().await;
    let app = env.app("Gestionale").await;
    let hook = id_of(&env.hook(&app, URL).await);
    let delivery = insert_delivery(
        &env,
        &hook,
        &app,
        DeliveryStatus::Failed,
        EnvelopeView::Masked,
    )
    .await;
    // Un'applicazione più forte di chi scrive e un suo webhook.
    let strong = insert_app(
        &env,
        "Forte",
        &[
            (Module::ActiveCalls, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let strong_hook = insert_webhook(&env, &strong, URL).await;
    let strong_delivery = insert_delivery(
        &env,
        &strong_hook,
        &strong,
        DeliveryStatus::Failed,
        EnvelopeView::Masked,
    )
    .await;

    let routes =
        |app: &str, hook: &str, delivery: &str| -> Vec<(&'static str, String, Option<Value>)> {
            vec![
                ("GET", hooks_uri(app), None),
                (
                    "POST",
                    hooks_uri(app),
                    Some(json!({"url": URL, "events": ["call.*"]})),
                ),
                ("GET", hook_uri(app, hook), None),
                (
                    "PATCH",
                    hook_uri(app, hook),
                    Some(json!({"description": "x"})),
                ),
                ("DELETE", hook_uri(app, hook), None),
                ("POST", format!("{}/secret", hook_uri(app, hook)), None),
                ("POST", format!("{}/ping", hook_uri(app, hook)), None),
                ("GET", format!("{}/deliveries", hook_uri(app, hook)), None),
                (
                    "GET",
                    format!("{}/deliveries/{delivery}", hook_uri(app, hook)),
                    None,
                ),
                (
                    "POST",
                    format!("{}/deliveries/{delivery}/retry", hook_uri(app, hook)),
                    None,
                ),
            ]
        };
    let own = routes(&app, &hook, &delivery);
    assert_eq!(own.len(), 10);

    // Senza credenziale: 401 ovunque.
    for (method, uri, body) in &own {
        let reply = send(&env.router, method, uri, &Auth::None, body.clone()).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        assert_eq!(reply.code(), "unauthenticated");
    }

    // Il Bearer di un'applicazione: 403 ovunque (`Applications` non si concede).
    let robot = env.cfx.app("Robot", &[(Module::Cdr, Level::Lettura)]).await;
    for (method, uri, body) in &own {
        let reply = send(&env.router, method, uri, &robot.auth, body.clone()).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "forbidden");
    }

    // Solo `Applications: Elenco`: nemmeno le letture dei webhook.
    add_role(
        &env.cfx.fx,
        "elenco-app",
        20,
        &[(Module::Applications, Level::Elenco)],
    )
    .await;
    let viewer = env.cfx.session("viewer", &["elenco-app"]).await;
    for (method, uri, body) in &own {
        let reply = send(&env.router, method, uri, &viewer, body.clone()).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "forbidden");
    }

    // Applicazione più forte: le letture sì, le scritture 403.
    for (method, uri, body) in &routes(&strong, &strong_hook, &strong_delivery) {
        let reply = send(&env.router, method, uri, &env.admin, body.clone()).await;
        if *method == "GET" {
            assert_eq!(
                reply.status,
                StatusCode::OK,
                "{method} {uri}: {}",
                reply.body
            );
        } else {
            assert_eq!(
                reply.status,
                StatusCode::FORBIDDEN,
                "{method} {uri}: {}",
                reply.body
            );
            assert_eq!(reply.code(), "forbidden");
        }
    }
    assert_eq!(
        env.count(WEBHOOKS_COLLECTION, doc! { "app_id": &strong })
            .await,
        1,
        "nessuna scrittura è passata"
    );
}

#[tokio::test]
async fn create_201_secret_location() {
    let env = env().await;
    let app = env.app("Gestionale").await;
    let reply = env
        .call(
            "POST",
            &hooks_uri(&app),
            Some(json!({"url": URL, "events": ["call.*"], "description": "CRM"})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let body = reply.body;
    let id = id_of(&body);
    assert_eq!(
        reply.headers["location"].to_str().unwrap(),
        hook_uri(&app, &id)
    );
    let secret = body["secret"].as_str().unwrap().to_string();
    assert!(secret.starts_with("whsec_"), "{secret}");
    assert_eq!(body["url"], URL);
    assert_eq!(body["application_id"], app.as_str());
    assert_eq!(body["description"], "CRM");
    assert_eq!(body["events"], json!(["call.*"]));
    assert!(
        body["effective_events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|kind| kind == "call.started"),
        "{body}"
    );
    assert_eq!(body["enabled"], true);
    assert_eq!(body["status"], "active");
    assert_eq!(body["consecutive_failures"], 0);
    assert_eq!(body["pending"], 0);
    assert_eq!(body["previous_secret_expires_at"], Value::Null);
    assert!(
        body["created_at"].as_str().unwrap().ends_with('Z'),
        "{body}"
    );

    // Il segreto non esce da nessun'altra risposta.
    let delivery = insert_delivery(
        &env,
        &id,
        &app,
        DeliveryStatus::Delivered,
        EnvelopeView::Masked,
    )
    .await;
    let mut others = vec![
        env.call("GET", &hook_uri(&app, &id), None).await,
        env.call("GET", &hooks_uri(&app), None).await,
        env.call(
            "PATCH",
            &hook_uri(&app, &id),
            Some(json!({"description": "nuova"})),
        )
        .await,
        env.call("GET", &format!("{}/deliveries", hook_uri(&app, &id)), None)
            .await,
        env.call(
            "GET",
            &format!("{}/deliveries/{delivery}", hook_uri(&app, &id)),
            None,
        )
        .await,
    ];
    for reply in others.drain(..) {
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        let text = reply.body.to_string();
        assert!(!text.contains(&secret), "{text}");
        assert!(!text.contains("whsec_"), "{text}");
        assert!(!text.contains("previous_secret\""), "{text}");
        assert!(reply.body.get("secret").is_none(), "{text}");
    }
    let listed = env.call("GET", &hooks_uri(&app), None).await.body;
    assert!(listed["items"][0].get("secret").is_none(), "{listed}");

    // La rotazione lo restituisce, nuovo.
    let rotated = env
        .call("POST", &format!("{}/secret", hook_uri(&app, &id)), None)
        .await;
    assert_eq!(rotated.status, StatusCode::OK, "{}", rotated.body);
    let new_secret = rotated.body["secret"].as_str().unwrap();
    assert!(new_secret.starts_with("whsec_"));
    assert_ne!(new_secret, secret);

    // Audit senza segreto né query.
    let audit = env.cfx.audit("webhook.create").await;
    assert_eq!(audit.len(), 1);
    assert!(
        audit[0].subject.starts_with("Gestionale: "),
        "{}",
        audit[0].subject
    );
    assert!(audit[0].subject.contains("(https://crm.example.com)"));
    for entry in env.cfx.audit_all().await {
        assert!(!entry.subject.contains("f4kquery"), "{}", entry.subject);
        assert!(!entry.subject.contains("whsec_"), "{}", entry.subject);
    }
}

#[tokio::test]
async fn create_validation() {
    let env = env().await;
    let app = env.app("Gestionale").await;
    let uri = hooks_uri(&app);
    let mut cases: Vec<(&str, Value, &str)> = Vec::new();
    let events = json!(["call.*"]);
    let too_long_url = format!("https://crm.example.com/{}", "a".repeat(2048));
    for url in [
        "non un url",
        "ftp://crm.example.com/x",
        "https://utente:segreto@crm.example.com/x",
        "https://crm.example.com/x#frammento",
        "https://localhost/x",
        "https://pbx.localhost/x",
        "http://127.0.0.1:9/x",
        "https://127.0.0.1/x",
        "https://169.254.169.254/x",
        "http://crm.example.com/x",
        "https://crm.example.com:0/x",
        too_long_url.as_str(),
    ] {
        cases.push(("url", json!({"url": url, "events": events}), url));
    }
    let many: Vec<String> = (0..21).map(|n| format!("call.t{n}")).collect();
    for list in [
        json!([]),
        json!(["call.nope"]),
        json!(["call.started", "call.started"]),
        json!(["extension.*"]),
        json!(many),
    ] {
        cases.push(("events", json!({"url": URL, "events": list}), "events"));
    }
    cases.push((
        "description",
        json!({"url": URL, "events": events, "description": "x".repeat(201)}),
        "description",
    ));
    for (field, body, what) in cases {
        let reply = env.call("POST", &uri, Some(body)).await;
        let shown = &what[..what.len().min(60)];
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{shown}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation", "{shown}");
        assert_eq!(reply.field(), Some(field), "{shown}: {}", reply.body);
    }
    // Campo sconosciuto, `null` e corpo che non è un oggetto: 422.
    for body in [
        json!({"url": URL, "events": ["call.*"], "secret": "whsec_x"}),
        json!({"url": URL}),
        json!({}),
        Value::Null,
    ] {
        let reply = env.call("POST", &uri, Some(body.clone())).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(reply.code(), "validation");
    }
    // Un campo del tipo sbagliato: 422 sul campo che il codice indica.
    for (body, field) in [
        (json!({"url": 5, "events": ["call.*"]}), "url"),
        (json!({"url": URL, "events": "call.*"}), "events"),
        (
            json!({"url": URL, "events": ["call.*"], "enabled": "si"}),
            "enabled",
        ),
    ] {
        let reply = env.call("POST", &uri, Some(body.clone())).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(reply.code(), "validation", "{body}");
        assert_eq!(reply.field(), Some(field), "{body}: {}", reply.body);
    }
    // Un URL con descrizione vuota vale assente.
    let created = env
        .call(
            "POST",
            &uri,
            Some(json!({"url": URL, "events": ["call.*"], "description": "", "enabled": false})),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(created.body["description"], Value::Null);
    assert_eq!(created.body["status"], "disabled");
    assert_eq!(
        env.count(WEBHOOKS_COLLECTION, doc! {}).await,
        1,
        "nessun rifiuto ha scritto"
    );

    // Al più 5 per applicazione.
    for _ in 0..4 {
        env.hook(&app, URL).await;
    }
    let sixth = env
        .call(
            "POST",
            &uri,
            Some(json!({"url": URL, "events": ["call.*"]})),
        )
        .await;
    assert_eq!(sixth.status, StatusCode::CONFLICT, "{}", sixth.body);
    assert_eq!(sixth.code(), "limit_reached");

    // Al più 50 per tenant: altri 45 scritti a mano su altre applicazioni.
    let other = insert_app(&env, "Altra", &[(Module::ActiveCalls, Level::Elenco)]).await;
    let docs: Vec<WebhookDoc> = (0..45).map(|_| webhook_doc(&other, URL)).collect();
    env.db()
        .collection::<WebhookDoc>(WEBHOOKS_COLLECTION)
        .insert_many(docs)
        .await
        .unwrap();
    let third = env.app("Terza").await;
    let over = env
        .call(
            "POST",
            &hooks_uri(&third),
            Some(json!({"url": URL, "events": ["call.*"]})),
        )
        .await;
    assert_eq!(over.status, StatusCode::CONFLICT, "{}", over.body);
    assert_eq!(over.code(), "limit_reached");

    // `http://` con una rete interna aperta: ammesso con un nome.
    env.open_internal().await;
    let plain = env
        .call(
            "POST",
            &hooks_uri(&env.app("Quarta").await),
            Some(json!({"url": "http://crm.example.com/x", "events": ["call.*"]})),
        )
        .await;
    assert_eq!(
        plain.status,
        StatusCode::CONFLICT,
        "limite del tenant: {}",
        plain.body
    );
}

#[tokio::test]
async fn patch_rules() {
    let env = env().await;
    let app = env.app("Gestionale").await;
    let created = env
        .call(
            "POST",
            &hooks_uri(&app),
            Some(json!({"url": URL, "events": ["call.*"], "description": "CRM"})),
        )
        .await
        .body;
    let id = id_of(&created);
    let uri = hook_uri(&app, &id);

    // Corpo vuoto e `null` dove non si ammette.
    for (body, field) in [
        (json!({}), "body"),
        (json!({"url": null}), "url"),
        (json!({"events": null}), "events"),
        (json!({"enabled": null}), "enabled"),
        // Tipo sbagliato.
        (json!({"enabled": "si"}), "enabled"),
        (json!({"url": 5}), "url"),
    ] {
        let reply = env.call("PATCH", &uri, Some(body.clone())).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(reply.code(), "validation", "{body}");
        assert_eq!(reply.field(), Some(field), "{body}: {}", reply.body);
    }
    let unknown = env.call("PATCH", &uri, Some(json!({"secret": "x"}))).await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);

    // Campi assenti invariati.
    let patched = env
        .call("PATCH", &uri, Some(json!({"description": "Nuova"})))
        .await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.body);
    assert_eq!(patched.body["description"], "Nuova");
    assert_eq!(patched.body["url"], URL);
    assert_eq!(patched.body["events"], json!(["call.*"]));
    assert_eq!(patched.body["enabled"], true);
    assert!(patched.body.get("secret").is_none());

    // `null` toglie la descrizione.
    let cleared = env
        .call("PATCH", &uri, Some(json!({"description": null})))
        .await;
    assert_eq!(cleared.status, StatusCode::OK, "{}", cleared.body);
    assert_eq!(cleared.body["description"], Value::Null);

    // `events` si sostituisce intero; l'URL cambia.
    let replaced = env
        .call(
            "PATCH",
            &uri,
            Some(json!({"events": ["call.started"], "url": "https://altro.example.com/x"})),
        )
        .await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.body);
    assert_eq!(replaced.body["events"], json!(["call.started"]));
    assert_eq!(replaced.body["effective_events"], json!(["call.started"]));
    assert_eq!(replaced.body["url"], "https://altro.example.com/x");

    // Valori non validi: 422 sul campo, niente scritto.
    for (body, field) in [
        (json!({"url": "ftp://x.example.com"}), "url"),
        (json!({"events": []}), "events"),
        (json!({"description": "x".repeat(201)}), "description"),
    ] {
        let reply = env.call("PATCH", &uri, Some(body.clone())).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(reply.field(), Some(field), "{body}");
    }

    // Spegnere e riaccendere; `enabled: true` toglie la sospensione.
    let off = env
        .call("PATCH", &uri, Some(json!({"enabled": false})))
        .await;
    assert_eq!(off.body["status"], "disabled", "{}", off.body);
    assert_eq!(off.body["enabled"], false);
    env.db()
        .collection::<Document>(WEBHOOKS_COLLECTION)
        .update_one(
            doc! { "_id": &id },
            doc! { "$set": { "suspended_at": DateTime::now(), "consecutive_failures": 10_i64 } },
        )
        .await
        .unwrap();
    let suspended = env.call("GET", &uri, None).await.body;
    assert_eq!(suspended["status"], "suspended", "{suspended}");
    assert_eq!(suspended["consecutive_failures"], 10);
    // Salvare un altro campo non riattiva (P13).
    let still = env
        .call("PATCH", &uri, Some(json!({"description": "ancora"})))
        .await
        .body;
    assert_eq!(still["status"], "suspended", "{still}");
    let on = env
        .call("PATCH", &uri, Some(json!({"enabled": true})))
        .await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.body);
    assert_eq!(on.body["status"], "active");
    assert_eq!(on.body["suspended_at"], Value::Null);
    assert_eq!(on.body["consecutive_failures"], 0);
    assert_eq!(env.cfx.audit("webhook.disable").await.len(), 1);
    assert!(!env.cfx.audit("webhook.enable").await.is_empty());

    // 404 e 403 prima del 422 (T3-d).
    let too_long = json!({"description": "x".repeat(201)});
    let missing = env
        .call(
            "PATCH",
            &hook_uri(&app, &uuid::Uuid::new_v4().to_string()),
            Some(too_long.clone()),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.body);
    let strong = insert_app(
        &env,
        "Forte",
        &[
            (Module::ActiveCalls, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let strong_hook = insert_webhook(&env, &strong, URL).await;
    let refused = env
        .call("PATCH", &hook_uri(&strong, &strong_hook), Some(too_long))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
}

#[tokio::test]
async fn delete_204_then_404() {
    let env = env().await;
    let app = env.app("Gestionale").await;
    let id = id_of(&env.hook(&app, URL).await);
    insert_delivery(
        &env,
        &id,
        &app,
        DeliveryStatus::Pending,
        EnvelopeView::Masked,
    )
    .await;
    let uri = hook_uri(&app, &id);

    let deleted = env.call("DELETE", &uri, None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(deleted.body, Value::Null);
    for method in ["GET", "DELETE"] {
        let reply = env.call(method, &uri, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{method}");
        assert_eq!(reply.code(), "not_found");
    }
    assert_eq!(env.count(WEBHOOKS_COLLECTION, doc! {}).await, 0);
    assert_eq!(
        env.count(WEBHOOK_DELIVERIES_COLLECTION, doc! {}).await,
        0,
        "anche le consegne pending"
    );
    assert_eq!(env.cfx.audit("webhook.delete").await.len(), 1);
}

#[tokio::test]
async fn rotate_body_optional() {
    let env = env().await;
    let app = env.app("Gestionale").await;
    let created = env.hook(&app, URL).await;
    let id = id_of(&created);
    let uri = format!("{}/secret", hook_uri(&app, &id));

    // Nessun corpo: `keep_previous` vale `true`.
    let first = env.call("POST", &uri, None).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert!(first.body["secret"].as_str().unwrap().starts_with("whsec_"));
    assert_ne!(first.body["secret"], created["secret"]);
    assert!(
        first.body["previous_secret_expires_at"].is_string(),
        "{}",
        first.body
    );
    assert_eq!(first.body["id"], id.as_str());

    let dropped = env
        .call("POST", &uri, Some(json!({"keep_previous": false})))
        .await;
    assert_eq!(dropped.status, StatusCode::OK, "{}", dropped.body);
    assert_eq!(dropped.body["previous_secret_expires_at"], Value::Null);

    let kept = env
        .call("POST", &uri, Some(json!({"keep_previous": true})))
        .await;
    assert!(kept.body["previous_secret_expires_at"].is_string());

    // Corpo `{}`: come nessun corpo.
    let empty = env.call("POST", &uri, Some(json!({}))).await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.body);
    assert!(empty.body["previous_secret_expires_at"].is_string());

    // Campo sconosciuto 422; JSON rotto 400; tipo sbagliato 422.
    let unknown = env.call("POST", &uri, Some(json!({"x": 1}))).await;
    assert_eq!(
        unknown.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        unknown.body
    );
    assert_eq!(unknown.code(), "validation");
    let broken = send_raw(
        &env.router,
        "POST",
        &uri,
        &env.admin,
        &[],
        Some("{rotto".to_string()),
    )
    .await;
    assert_eq!(broken.status, StatusCode::BAD_REQUEST, "{}", broken.body);
    let wrong = env
        .call("POST", &uri, Some(json!({"keep_previous": "si"})))
        .await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);

    let audit = env.cfx.audit("webhook.secret_rotate").await;
    assert_eq!(audit.len(), 4);
    assert!(
        audit[1].subject.contains("keep_previous: false"),
        "{}",
        audit[1].subject
    );
    // Un webhook che non c'è.
    let missing = env
        .call(
            "POST",
            &format!(
                "{}/secret",
                hook_uri(&app, &uuid::Uuid::new_v4().to_string())
            ),
            None,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn ping_200_and_409() {
    let env = env().await;
    local_policy(&env);
    env.open_internal().await;
    let (addr, sink) = sink().await;
    let app = env.app("Gestionale").await;
    let created = env.hook(&app, &local_url(addr)).await;
    let id = id_of(&created);
    let secret = created["secret"].as_str().unwrap().to_string();
    let uri = format!("{}/ping", hook_uri(&app, &id));

    let reply = env.call("POST", &uri, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(sink.hits.load(Ordering::SeqCst), 1);
    let body = &reply.body;
    assert_eq!(body["kind"], "ping");
    assert_eq!(body["type"], "webhook.ping");
    assert_eq!(body["status"], "delivered");
    assert_eq!(body["view"], "masked");
    assert_eq!(body["event_id"], Value::Null);
    assert_eq!(body["webhook_id"], id.as_str());
    assert_eq!(body["attempts_count"], 1);
    assert_eq!(body["attempts"][0]["status_code"], 200);
    assert_eq!(body["attempts"][0]["error"], Value::Null);
    assert_eq!(body["payload_hidden"], false);
    assert_eq!(body["payload"]["type"], "webhook.ping");
    assert_eq!(body["payload"]["tenant"], "acme");
    assert_eq!(body["payload"]["id"], body["id"]);
    assert_eq!(body["payload"]["data"]["webhook_id"], id.as_str());
    assert_eq!(body["payload"]["data"]["application_id"], app.as_str());
    assert!(!body.to_string().contains(&secret));
    assert!(!body.to_string().contains("f4kquery"));

    // Compare nel registro come prova.
    let listed = env
        .call("GET", &format!("{}/deliveries", hook_uri(&app, &id)), None)
        .await;
    assert_eq!(listed.body["items"][0]["kind"], "ping", "{}", listed.body);
    // La prova non cambia il webhook.
    let after = env.call("GET", &hook_uri(&app, &id), None).await.body;
    assert_eq!(after["consecutive_failures"], 0);
    assert_eq!(after["last_success_at"], Value::Null);

    // Una seconda prova mentre la prima è in corso: 409 `conflict`.
    sink.hold_ms.store(800, Ordering::SeqCst);
    let first = env.call("POST", &uri, None);
    let second = async {
        tokio::time::timeout(Duration::from_secs(10), async {
            while sink.hits.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("la prima prova arriva al destinatario entro 10 s");
        env.call("POST", &uri, None).await
    };
    let (first, second) = tokio::join!(first, second);
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert_eq!(second.status, StatusCode::CONFLICT, "{}", second.body);
    assert_eq!(second.code(), "conflict");
    assert_eq!(env.cfx.audit("webhook.ping").await.len(), 2);

    // Anche a webhook spento.
    sink.hold_ms.store(0, Ordering::SeqCst);
    env.call(
        "PATCH",
        &hook_uri(&app, &id),
        Some(json!({"enabled": false})),
    )
    .await;
    let off = env.call("POST", &uri, None).await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.body);
}

#[tokio::test]
async fn deliveries_cursor_filters_and_errors() {
    let env = env().await;
    let app = env.app("Gestionale").await;
    let id = id_of(&env.hook(&app, URL).await);
    let base = DateTime::now().timestamp_millis() - 100_000;
    let mut docs = Vec::new();
    for n in 0..5_i64 {
        let (status, kind) = match n {
            0 | 1 => (DeliveryStatus::Failed, "call.started"),
            2 => (DeliveryStatus::Delivered, "call.answered"),
            3 => (DeliveryStatus::Delivered, "webhook.ping"),
            _ => (DeliveryStatus::Pending, "call.started"),
        };
        docs.push(delivery_doc(
            &id,
            &app,
            status,
            EnvelopeView::Masked,
            kind,
            base + n * 1000,
        ));
    }
    // Un'altra consegna con la stessa data: l'id decide.
    docs.push(delivery_doc(
        &id,
        &app,
        DeliveryStatus::Failed,
        EnvelopeView::Masked,
        "call.started",
        base,
    ));
    insert_deliveries(&env, &docs).await;
    let uri = format!("{}/deliveries", hook_uri(&app, &id));

    // Dal più recente, a pagine di 2.
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let query = match &cursor {
            Some(cursor) => format!("{uri}?limit=2&cursor={cursor}"),
            None => format!("{uri}?limit=2"),
        };
        let page = env.call("GET", &query, None).await;
        assert_eq!(page.status, StatusCode::OK, "{}", page.body);
        for item in page.body["items"].as_array().unwrap() {
            seen.push((
                item["created_at"].as_str().unwrap().to_string(),
                id_of(item),
            ));
            assert_eq!(item["webhook_id"], id.as_str());
            assert!(item.get("payload").is_none());
            assert!(item["attempts_count"].is_u64());
        }
        pages += 1;
        match page.body["next_cursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => break,
        }
        assert!(pages < 10);
    }
    assert_eq!(pages, 3);
    assert_eq!(seen.len(), 6);
    let mut ids: Vec<&String> = seen.iter().map(|(_, id)| id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 6, "nessuna ripetizione");
    let dates: Vec<&String> = seen.iter().map(|(at, _)| at).collect();
    assert!(dates.windows(2).all(|pair| pair[0] >= pair[1]), "{dates:?}");

    // Filtri.
    let failed = env.call("GET", &format!("{uri}?status=failed"), None).await;
    assert_eq!(
        failed.body["items"].as_array().unwrap().len(),
        3,
        "{}",
        failed.body
    );
    let pings = env
        .call("GET", &format!("{uri}?type=webhook.ping"), None)
        .await;
    assert_eq!(pings.body["items"].as_array().unwrap().len(), 1);
    let both = env
        .call(
            "GET",
            &format!("{uri}?status=failed&type=call.started"),
            None,
        )
        .await;
    assert_eq!(both.body["items"].as_array().unwrap().len(), 3);
    let none = env
        .call(
            "GET",
            &format!("{uri}?status=delivered&type=call.started"),
            None,
        )
        .await;
    assert_eq!(none.body["items"], json!([]));
    assert_eq!(none.body["next_cursor"], Value::Null);

    // Errori.
    let status = env.call("GET", &format!("{uri}?status=boh"), None).await;
    assert_eq!(
        status.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        status.body
    );
    assert_eq!(status.code(), "validation");
    assert_eq!(status.field(), Some("status"));
    let kind = env
        .call("GET", &format!("{uri}?type=call.nope"), None)
        .await;
    assert_eq!(
        kind.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        kind.body
    );
    assert_eq!(kind.field(), Some("type"));
    for bad in ["limit=0", "limit=201", "cursor=%25%25"] {
        let reply = env.call("GET", &format!("{uri}?{bad}"), None).await;
        assert_eq!(
            reply.status,
            StatusCode::BAD_REQUEST,
            "{bad}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation");
    }
    // Il 404 viene prima del 422 dei filtri.
    let missing = env
        .call(
            "GET",
            &format!(
                "{}/deliveries?status=boh",
                hook_uri(&app, &uuid::Uuid::new_v4().to_string())
            ),
            None,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delivery_payload_hidden() {
    let env = env().await;
    let app = env.app("Gestionale").await;
    let id = id_of(&env.hook(&app, URL).await);
    let full = insert_delivery(
        &env,
        &id,
        &app,
        DeliveryStatus::Delivered,
        EnvelopeView::Full,
    )
    .await;
    let masked = insert_delivery(
        &env,
        &id,
        &app,
        DeliveryStatus::Delivered,
        EnvelopeView::Masked,
    )
    .await;
    let uri = |delivery: &str| format!("{}/deliveries/{delivery}", hook_uri(&app, &id));

    // L'amministratore del tenant non ha `PersonalData`.
    let hidden = env.call("GET", &uri(&full), None).await;
    assert_eq!(hidden.status, StatusCode::OK, "{}", hidden.body);
    assert_eq!(hidden.body["payload"], Value::Null);
    assert_eq!(hidden.body["payload_hidden"], true);
    assert_eq!(hidden.body["view"], "full");
    assert!(!hidden.body.to_string().contains("+39333"));
    // Una busta mascherata si vede sempre.
    let shown = env.call("GET", &uri(&masked), None).await;
    assert_eq!(shown.body["payload_hidden"], false);
    assert_eq!(shown.body["payload"]["type"], "call.started");

    // Con `PersonalData: Lettura` la busta è un oggetto JSON.
    add_role(
        &env.cfx.fx,
        "dati",
        20,
        &[
            (Module::Applications, Level::Lettura),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let reader = env.cfx.session("lettore", &["dati"]).await;
    let open = send(&env.router, "GET", &uri(&full), &reader, None).await;
    assert_eq!(open.status, StatusCode::OK, "{}", open.body);
    assert_eq!(open.body["payload_hidden"], false);
    assert!(open.body["payload"].is_object(), "{}", open.body);
    assert_eq!(open.body["payload"]["data"]["from"], "+393331234567");
    assert_eq!(open.body["error"], Value::Null);
    assert_eq!(open.body["attempts"], json!([]));

    // Una consegna inesistente o di un altro webhook: 404.
    let other = id_of(&env.hook(&app, URL).await);
    for target in [
        uri(&uuid::Uuid::new_v4().to_string()),
        format!("{}/deliveries/{full}", hook_uri(&app, &other)),
    ] {
        let reply = env.call("GET", &target, None).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{target}");
        assert_eq!(reply.code(), "not_found");
    }
}

#[tokio::test]
async fn retry_202_and_409s() {
    let env = env().await;
    let app = env.app("Gestionale").await;
    let id = id_of(&env.hook(&app, URL).await);
    let retry = |hook: &str, delivery: &str| {
        format!("{}/deliveries/{delivery}/retry", hook_uri(&app, hook))
    };

    // 202 con la consegna `pending`; senza `PersonalData` la busta resta
    // nascosta anche qui (P8).
    let failed = insert_delivery(&env, &id, &app, DeliveryStatus::Failed, EnvelopeView::Full).await;
    let reply = env.call("POST", &retry(&id, &failed), None).await;
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    assert_eq!(reply.body["status"], "pending");
    assert_eq!(reply.body["id"], failed.as_str());
    assert_eq!(reply.body["payload"], Value::Null);
    assert_eq!(reply.body["payload_hidden"], true);
    assert!(!reply.body.to_string().contains("+39333"));
    assert!(reply.body["next_attempt_at"].is_string());
    let audit = env.cfx.audit("webhook.delivery_retry").await;
    assert_eq!(audit.len(), 1);
    assert!(audit[0].subject.contains(&failed), "{}", audit[0].subject);

    // Con `PersonalData: Lettura` il 202 mostra la busta (P8).
    add_role(
        &env.cfx.fx,
        "scrittori",
        20,
        &[
            (Module::Applications, Level::Scrittura),
            (Module::ActiveCalls, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let writer = env.cfx.session("scrittore", &["scrittori"]).await;
    let open = insert_delivery(&env, &id, &app, DeliveryStatus::Failed, EnvelopeView::Full).await;
    let shown = send(&env.router, "POST", &retry(&id, &open), &writer, None).await;
    assert_eq!(shown.status, StatusCode::ACCEPTED, "{}", shown.body);
    assert_eq!(shown.body["status"], "pending");
    assert_eq!(shown.body["payload_hidden"], false);
    assert!(shown.body["payload"].is_object(), "{}", shown.body);
    assert_eq!(shown.body["payload"]["data"]["from"], "+393331234567");

    // Una consegna `pending` o `delivered`: 409 `conflict`.
    let again = env.call("POST", &retry(&id, &failed), None).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.body);
    assert_eq!(again.code(), "conflict");
    let done = insert_delivery(
        &env,
        &id,
        &app,
        DeliveryStatus::Delivered,
        EnvelopeView::Masked,
    )
    .await;
    let delivered = env.call("POST", &retry(&id, &done), None).await;
    assert_eq!(delivered.status, StatusCode::CONFLICT);
    assert_eq!(delivered.code(), "conflict");

    // Una consegna scartata o cancellata si può ritentare.
    for status in [DeliveryStatus::Dropped, DeliveryStatus::Cancelled] {
        let other = insert_delivery(&env, &id, &app, status, EnvelopeView::Masked).await;
        let reply = env.call("POST", &retry(&id, &other), None).await;
        assert_eq!(
            reply.status,
            StatusCode::ACCEPTED,
            "{status:?}: {}",
            reply.body
        );
    }

    // Con 1000 consegne `pending`: 409 `limit_reached`.
    let busy = id_of(&env.hook(&app, URL).await);
    let docs: Vec<DeliveryDoc> = (0..1000)
        .map(|n| {
            delivery_doc(
                &busy,
                &app,
                DeliveryStatus::Pending,
                EnvelopeView::Masked,
                "call.started",
                DateTime::now().timestamp_millis() + n,
            )
        })
        .collect();
    insert_deliveries(&env, &docs).await;
    let stuck = insert_delivery(
        &env,
        &busy,
        &app,
        DeliveryStatus::Failed,
        EnvelopeView::Masked,
    )
    .await;
    let full = env.call("POST", &retry(&busy, &stuck), None).await;
    assert_eq!(full.status, StatusCode::CONFLICT, "{}", full.body);
    assert_eq!(full.code(), "limit_reached");

    // Webhook spento, sospeso o applicazione sospesa: 409 `conflict`.
    let quiet = id_of(&env.hook(&app, URL).await);
    let parked = insert_delivery(
        &env,
        &quiet,
        &app,
        DeliveryStatus::Failed,
        EnvelopeView::Masked,
    )
    .await;
    env.call(
        "PATCH",
        &hook_uri(&app, &quiet),
        Some(json!({"enabled": false})),
    )
    .await;
    let off = env.call("POST", &retry(&quiet, &parked), None).await;
    assert_eq!(off.status, StatusCode::CONFLICT, "{}", off.body);
    assert_eq!(off.code(), "conflict");
    env.db()
        .collection::<Document>(WEBHOOKS_COLLECTION)
        .update_one(
            doc! { "_id": &quiet },
            doc! { "$set": { "enabled": true, "suspended_at": DateTime::now() } },
        )
        .await
        .unwrap();
    let suspended = env.call("POST", &retry(&quiet, &parked), None).await;
    assert_eq!(suspended.status, StatusCode::CONFLICT, "{}", suspended.body);
    env.db()
        .collection::<Document>(WEBHOOKS_COLLECTION)
        .update_one(
            doc! { "_id": &quiet },
            doc! { "$unset": { "suspended_at": "" } },
        )
        .await
        .unwrap();
    let paused = env
        .call(
            "PATCH",
            &format!("/api/v1/applications/{app}"),
            Some(json!({"active": false})),
        )
        .await;
    assert_eq!(paused.status, StatusCode::OK, "{}", paused.body);
    let inactive = env.call("POST", &retry(&quiet, &parked), None).await;
    assert_eq!(inactive.status, StatusCode::CONFLICT, "{}", inactive.body);
    assert_eq!(inactive.code(), "conflict");

    // Una consegna che non c'è: 404.
    let missing = env
        .call(
            "POST",
            &retry(&quiet, &uuid::Uuid::new_v4().to_string()),
            None,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn ids_of_other_application_404() {
    let env = env().await;
    let app = env.app("Prima").await;
    let other = env.app("Seconda").await;
    let hook = id_of(&env.hook(&app, URL).await);
    let delivery = insert_delivery(
        &env,
        &hook,
        &app,
        DeliveryStatus::Failed,
        EnvelopeView::Masked,
    )
    .await;
    let second_hook = id_of(&env.hook(&app, URL).await);

    // Il webhook della prima applicazione sotto la seconda: 404 ovunque.
    let routes: Vec<(&str, String, Option<Value>)> = vec![
        ("GET", hook_uri(&other, &hook), None),
        (
            "PATCH",
            hook_uri(&other, &hook),
            Some(json!({"description": "x"})),
        ),
        ("DELETE", hook_uri(&other, &hook), None),
        ("POST", format!("{}/secret", hook_uri(&other, &hook)), None),
        ("POST", format!("{}/ping", hook_uri(&other, &hook)), None),
        (
            "GET",
            format!("{}/deliveries", hook_uri(&other, &hook)),
            None,
        ),
        (
            "GET",
            format!("{}/deliveries/{delivery}", hook_uri(&other, &hook)),
            None,
        ),
        (
            "POST",
            format!("{}/deliveries/{delivery}/retry", hook_uri(&other, &hook)),
            None,
        ),
        // Una consegna di un altro webhook della stessa applicazione.
        (
            "GET",
            format!("{}/deliveries/{delivery}", hook_uri(&app, &second_hook)),
            None,
        ),
        (
            "POST",
            format!(
                "{}/deliveries/{delivery}/retry",
                hook_uri(&app, &second_hook)
            ),
            None,
        ),
        // Un'applicazione che non c'è.
        ("GET", hooks_uri(&uuid::Uuid::new_v4().to_string()), None),
        (
            "POST",
            hooks_uri(&uuid::Uuid::new_v4().to_string()),
            Some(json!({"url": URL, "events": ["call.*"]})),
        ),
    ];
    for (method, uri, body) in routes {
        let reply = env.call(method, &uri, body).await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{method} {uri}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "not_found", "{method} {uri}");
    }
    // Il webhook è intatto.
    let intact = env.call("GET", &hook_uri(&app, &hook), None).await;
    assert_eq!(intact.status, StatusCode::OK);
    assert_eq!(intact.body["description"], Value::Null);
    let still = env
        .call(
            "GET",
            &format!("{}/deliveries", hook_uri(&app, &hook)),
            None,
        )
        .await;
    assert_eq!(still.body["items"][0]["status"], "failed");
}

#[tokio::test]
async fn platform_networks() {
    let env = env().await;
    let uri = "/api/v1/platform/webhook-networks";
    let platform = env.cfx.platform_cookie().await;
    let platform_auth = Auth::Cookie(platform.clone());

    // Senza sessione della piattaforma, o con quella di un tenant: 401.
    for auth in [&Auth::None, &env.admin] {
        for (method, body) in [("GET", None), ("PUT", Some(json!({"networks": []})))] {
            let reply = send_raw(
                &env.router,
                method,
                uri,
                auth,
                &[("x-test-ip", TEST_IP)],
                body.map(|body: Value| body.to_string()),
            )
            .await;
            assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method}");
            assert_eq!(reply.code(), "unauthenticated");
        }
    }

    // Predefinito: nessuna rete.
    let empty = send(&env.router, "GET", uri, &platform_auth, None).await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.body);
    assert_eq!(empty.body, json!({"networks": []}));

    // Senza `ClientAddr`: 403.
    let plain = env.cfx.router();
    let no_client = send(
        &plain,
        "PUT",
        uri,
        &platform_auth,
        Some(json!({"networks": []})),
    )
    .await;
    assert_eq!(
        no_client.status,
        StatusCode::FORBIDDEN,
        "{}",
        no_client.body
    );
    assert_eq!(no_client.code(), "forbidden");

    // 422 sulle reti non valide.
    let many: Vec<Value> = (0..51)
        .map(|n| json!({"network": format!("10.{n}.0.0/16"), "tenants": null}))
        .collect();
    let bad = [
        json!({"networks": [{"network": "boh", "tenants": null}]}),
        json!({"networks": [{"network": "8.8.8.0/24", "tenants": null}]}),
        json!({"networks": [{"network": "127.0.0.0/8", "tenants": null}]}),
        json!({"networks": [{"network": "10.0.0.0/7", "tenants": null}]}),
        json!({"networks": [
            {"network": "10.0.0.0/8", "tenants": null},
            {"network": "10.0.0.0/8", "tenants": ["acme"]},
        ]}),
        json!({"networks": [{"network": "10.0.0.0/8", "tenants": ["inesistente"]}]}),
        json!({"networks": [{"network": "10.0.0.0/8", "tenants": []}]}),
        json!({"networks": many}),
    ];
    for body in bad {
        let reply = env.platform_put(&platform, body.clone()).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}: {}",
            body.to_string().chars().take(80).collect::<String>(),
            reply.body
        );
        assert_eq!(reply.code(), "validation");
        assert_eq!(reply.field(), Some("networks"), "{}", reply.body);
    }
    for body in [
        json!({}),
        json!({"networks": null}),
        json!({"networks": [], "altro": 1}),
        json!({"networks": [{"network": "10.0.0.0/8", "tenants": null, "x": 1}]}),
    ] {
        let reply = env.platform_put(&platform, body.clone()).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "validation");
    }
    let still_empty = send(&env.router, "GET", uri, &platform_auth, None).await;
    assert_eq!(
        still_empty.body,
        json!({"networks": []}),
        "nessun rifiuto ha scritto"
    );

    // 200 con l'elenco riletto (bit dell'host azzerati).
    let saved = env
        .platform_put(
            &platform,
            json!({"networks": [
                {"network": "10.1.2.3/8", "tenants": null},
                {"network": "192.168.10.0/24", "tenants": ["acme"]},
            ]}),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
    let expected = json!({"networks": [
        {"network": "10.0.0.0/8", "tenants": null},
        {"network": "192.168.10.0/24", "tenants": ["acme"]},
    ]});
    assert_eq!(saved.body, expected);
    let read = send(&env.router, "GET", uri, &platform_auth, None).await;
    assert_eq!(read.body, expected);

    // Audit con l'IP.
    let audit = platform_audit::list(&env.cfx.state().mongo.control())
        .await
        .unwrap();
    let entry = audit
        .iter()
        .find(|entry| entry.action == "webhooks.networks.set")
        .expect("voce d'audit");
    assert_eq!(entry.ip.as_deref(), Some(TEST_IP));
    assert!(entry.subject.contains("10.0.0.0/8"), "{}", entry.subject);
    assert!(
        entry.subject.contains("192.168.10.0/24 [acme]"),
        "{}",
        entry.subject
    );

    // Un elenco vuoto chiude tutto.
    let closed = env.platform_put(&platform, json!({"networks": []})).await;
    assert_eq!(closed.status, StatusCode::OK);
    assert_eq!(closed.body, json!({"networks": []}));
}

#[tokio::test]
async fn cascade_with_application_delete() {
    let env = env().await;
    let app = env.app("Gestionale").await;
    let id = id_of(&env.hook(&app, URL).await);
    insert_delivery(
        &env,
        &id,
        &app,
        DeliveryStatus::Failed,
        EnvelopeView::Masked,
    )
    .await;
    assert_eq!(
        env.call("GET", &hook_uri(&app, &id), None).await.status,
        StatusCode::OK
    );

    let deleted = env
        .call("DELETE", &format!("/api/v1/applications/{app}"), None)
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.body);
    let gone = env.call("GET", &hook_uri(&app, &id), None).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.body);
    assert_eq!(env.count(WEBHOOKS_COLLECTION, doc! {}).await, 0);
    assert_eq!(env.count(WEBHOOK_DELIVERIES_COLLECTION, doc! {}).await, 0);
}

#[tokio::test]
async fn openapi_lists_routes_and_schemas() {
    let document = serde_json::to_value(openapi()).unwrap();
    let tenant = [
        ("get", "/api/v1/applications/{id}/webhooks", "200"),
        ("post", "/api/v1/applications/{id}/webhooks", "201"),
        (
            "get",
            "/api/v1/applications/{id}/webhooks/{webhook_id}",
            "200",
        ),
        (
            "patch",
            "/api/v1/applications/{id}/webhooks/{webhook_id}",
            "200",
        ),
        (
            "delete",
            "/api/v1/applications/{id}/webhooks/{webhook_id}",
            "204",
        ),
        (
            "post",
            "/api/v1/applications/{id}/webhooks/{webhook_id}/secret",
            "200",
        ),
        (
            "post",
            "/api/v1/applications/{id}/webhooks/{webhook_id}/ping",
            "200",
        ),
        (
            "get",
            "/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries",
            "200",
        ),
        (
            "get",
            "/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}",
            "200",
        ),
        (
            "post",
            "/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}/retry",
            "202",
        ),
    ];
    for (method, path, ok) in tenant {
        let operation = &document["paths"][path][method];
        assert!(operation.is_object(), "{method} {path}");
        assert_eq!(operation["tags"], json!(["webhooks"]), "{method} {path}");
        assert!(
            operation["responses"][ok].is_object(),
            "{method} {path} {ok}"
        );
        for code in ["401", "403"] {
            assert!(
                operation["responses"][code].is_object(),
                "{method} {path} {code}"
            );
        }
        // `bearer` prima della sessione, solo sulle letture.
        let expected = if method == "get" {
            json!([{"bearer": []}, {"session": []}])
        } else {
            json!([{"session": []}])
        };
        assert_eq!(operation["security"], expected, "{method} {path}");
    }
    for (method, path) in [
        ("get", "/api/v1/platform/webhook-networks"),
        ("put", "/api/v1/platform/webhook-networks"),
    ] {
        let operation = &document["paths"][path][method];
        assert_eq!(operation["tags"], json!(["platform"]), "{method} {path}");
        assert_eq!(operation["security"], json!([{"platform_session": []}]));
    }
    // Il 201 porta `Location`; il filtro del registro e `type` sono parametri.
    assert!(
        document["paths"]["/api/v1/applications/{id}/webhooks"]["post"]["responses"]["201"]
            ["headers"]["Location"]
            .is_object()
    );
    let params = document["paths"]["/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries"]
        ["get"]["parameters"]
        .as_array()
        .unwrap();
    for name in ["limit", "cursor", "status", "type"] {
        let param = params
            .iter()
            .find(|param| param["name"] == name)
            .unwrap_or_else(|| panic!("parametro {name}"));
        assert_eq!(param["in"], "query", "{name}");
    }
    // Tag con la descrizione del protocollo.
    let tags = document["tags"].as_array().unwrap();
    let webhooks = tags.iter().find(|tag| tag["name"] == "webhooks").unwrap();
    let description = webhooks["description"].as_str().unwrap();
    for word in [
        "webhook-signature",
        "HMAC-SHA256",
        "almeno una volta",
        "Retry-After",
    ] {
        assert!(description.contains(word), "{word}");
    }
    // Schemi del §22.
    let schemas = &document["components"]["schemas"];
    for name in [
        "WebhookBody",
        "WebhookCreated",
        "NewWebhookBody",
        "WebhookPatchBody",
        "RotateSecretBody",
        "DeliveryBody",
        "DeliveryDetailBody",
        "AttemptBody",
        "WebhookNetworksBody",
        "WebhookNetworkBody",
        "WebhookPingData",
        "EventEnvelope",
    ] {
        assert!(schemas[name].is_object(), "schema {name}");
    }
    // Il segreto sta solo nello schema della creazione.
    assert!(schemas["WebhookBody"]["properties"].get("secret").is_none());
    assert!(
        schemas["WebhookCreated"].to_string().contains("secret"),
        "{}",
        schemas["WebhookCreated"]
    );
    assert!(schemas["WebhookPatchBody"]["required"].is_null());
}

#[tokio::test]
async fn errors_never_leak_library_text() {
    let env = env().await;
    local_policy(&env);
    env.open_internal().await;
    // Una porta chiusa: il destinatario è spento.
    let closed = {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        listener.local_addr().unwrap()
    };
    let app = env.app("Gestionale").await;
    let id = id_of(&env.hook(&app, &local_url(closed)).await);

    let reply = env
        .call("POST", &format!("{}/ping", hook_uri(&app, &id)), None)
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["status"], "failed");
    assert_eq!(reply.body["attempts"][0]["error"], "connect");
    assert_eq!(reply.body["last_attempt"]["error"], "connect");
    let text = reply.body.to_string().to_lowercase();
    for library in [
        "reqwest",
        "hyper",
        "rustls",
        "error sending request",
        "tcp connect",
        "connection refused",
        "client error",
        "f4kquery",
    ] {
        assert!(!text.contains(library), "{library}: {text}");
    }
    // Il registro e il webhook non portano il testo della libreria.
    let listed = env
        .call("GET", &format!("{}/deliveries", hook_uri(&app, &id)), None)
        .await;
    let text = listed.body.to_string().to_lowercase();
    assert!(
        !text.contains("reqwest") && !text.contains("refused"),
        "{text}"
    );
    // Un errore del servizio è un testo nostro.
    let refused = env
        .call(
            "POST",
            &hooks_uri(&app),
            Some(json!({"url": "https://127.0.0.1:9/x", "events": ["call.*"]})),
        )
        .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    let text = refused.body.to_string().to_lowercase();
    assert!(
        !text.contains("reqwest") && !text.contains("relative url"),
        "{text}"
    );
}
