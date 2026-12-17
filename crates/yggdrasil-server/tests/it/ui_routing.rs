//! Pagine e server function della Fase 2, pezzo 2 (Task 7): orari con
//! anteprima e festività, regole delle rotte in entrata e in uscita con il
//! riordino, gruppo «altrimenti», listino e limite dei trunk e fuso orario,
//! con i permessi di `Routes`, `Trunks` e `Cdr`. In fondo, la forma JSON dei
//! tipi della UI confrontata con quella del dominio.

use crate::common;
use crate::common::ui::user_with;

use axum::http::{StatusCode, header};
use mongodb::bson::doc;
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::services::astdb::HotDesk;
use yggdrasil_server::services::extensions::{self as extension_service, NewExtension};
use yggdrasil_server::services::routes::{
    NewInboundRoute, NewOutboundRoute, create_inbound_route, create_outbound_route,
};
use yggdrasil_server::services::trunks::{NewTrunk, create_trunk};
use yggdrasil_server::{AppState, TenantContext, ui};
use yggdrasil_telephony::route::{Destination, DestinationKind};
use yggdrasil_ui::server as ui_server;

// --- Ambiente ----------------------------------------------------------------

struct Fixture {
    _mongo: common::TestMongo,
    _config: tempdir::Dir,
    state: AppState,
}

/// Cartella temporanea della configurazione generata, rimossa alla fine.
mod tempdir {
    pub struct Dir(pub std::path::PathBuf);

    impl Dir {
        pub fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "yggdrasil-ui-p2p2t7-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let config = tempdir::Dir::new();
    let state = AppState {
        hotdesk: HotDesk::new(None),
        asterisk_config_dir: config.0.clone(),
        asterisk_data_dir: config.0.clone(),
        ..AppState::for_tests(ctx)
    };
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    yggdrasil_db::apply_pending(
        &tenant(&state).db,
        &yggdrasil_telephony::TELEPHONY_MIGRATIONS,
    )
    .await
    .unwrap();
    Fixture {
        _mongo: mongo,
        _config: config,
        state,
    }
}

fn tenant(state: &AppState) -> TenantContext {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

struct Reply {
    status: StatusCode,
    location: Option<String>,
    body: String,
}

impl Reply {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|error| panic!("{error}: {}", self.body))
    }

    /// Campo e messaggio di un `ManageError`.
    fn error(&self) -> (Option<String>, String) {
        let value = self.json();
        (
            value["field"].as_str().map(str::to_string),
            value["message"].as_str().unwrap_or_default().to_string(),
        )
    }
}

async fn send(router: &axum::Router, request: axum::http::Request<axum::body::Body>) -> Reply {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|value| value.to_str().unwrap().to_string());
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        location,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

async fn page(router: &axum::Router, uri: &str, cookie: &str) -> Reply {
    send(
        router,
        axum::http::Request::builder()
            .uri(uri)
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it")
            .body(axum::body::Body::empty())
            .unwrap(),
    )
    .await
}

/// Chiamata di una server function come la fa il client WASM.
async fn call(router: &axum::Router, function: &str, body: &str, cookie: &str) -> Reply {
    send(
        router,
        axum::http::Request::builder()
            .method("POST")
            .uri(format!("/api/{function}"))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::COOKIE, cookie)
            .header(header::HOST, "pbx.example.it:8443")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

/// Un valore `application/x-www-form-urlencoded`: lettere, cifre e `-._~`
/// come sono, il resto in `%XX` per byte.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (byte as char).to_string()
            }
            byte => format!("%{byte:02X}"),
        })
        .collect()
}

/// Corpo urlencoded da coppie (valori codificati).
fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| format!("{key}={}", encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Pagina di modifica: titolo, breadcrumb "Modifica", "Annulla" verso
/// l'elenco e "Salva" che invia il modulo `form`.
fn assert_edit_page(html: &str, title: &str, form: &str, list: &str) {
    assert!(html.contains(&format!(">{title}</h1>")), "{title}: {html}");
    assert!(
        html.contains("aria-current=\"page\" class=\"font-normal text-foreground\">Modifica<"),
        "breadcrumb: {html}"
    );
    let header = &html[html
        .find("data-name=\"EditPageHeader\"")
        .expect("EditPageHeader")..];
    assert!(
        header.contains(&format!("href=\"{list}\" rel=\"external\"")),
        "{header}"
    );
    assert!(header.contains(">Annulla<"), "{header}");
    assert!(
        header.contains(&format!("type=\"submit\" form=\"{form}\"")),
        "{header}"
    );
    assert!(header.contains(">Salva<"), "{header}");
    assert!(
        html.contains(&format!("id=\"{form}\"")),
        "modulo {form}: {html}"
    );
}

async fn add_trunk(state: &AppState, name: &str) {
    create_trunk(
        state,
        &tenant(state),
        NewTrunk {
            name: name.to_string(),
            display_name: name.to_string(),
            host: format!("{name}.example.it"),
            port: 5060,
            username: Some("utente".to_string()),
            password: Some("segreto".to_string()),
            auth_mode: None,
            caller_id: None,
        },
    )
    .await
    .unwrap();
}

async fn add_extension(state: &AppState, number: &str) {
    extension_service::create_extension(
        state,
        &tenant(state),
        NewExtension {
            number: number.to_string(),
            display_name: format!("Interno {number}"),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
}

/// JSON delle regole di un orario: lun-ven dalle 9 alle 18.
const OFFICE_RULES: &str = r#"[{"times":[{"start":"09:00","end":"18:00"}],"weekdays":[{"day":"mon"},{"day":"tue"},{"day":"wed"},{"day":"thu"},{"day":"fri"}]}]"#;

async fn create_schedule(router: &axum::Router, cookie: &str, name: &str) {
    let reply = call(
        router,
        "schedule_create",
        &form(&[
            ("tenant", "acme"),
            ("name", name),
            ("description", "Lun–ven 9–18"),
            ("rules", OFFICE_RULES),
        ]),
        cookie,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}

// --- Orari -------------------------------------------------------------------

#[tokio::test]
async fn schedule_pages_and_functions_follow_the_routes_permissions() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let router = ui::router(state.clone());
    let writer = user_with(state, "scrittore", vec![(Module::Routes, Level::Scrittura)]).await;
    let lister = user_with(state, "elenco", vec![(Module::Routes, Level::Elenco)]).await;
    let stranger = user_with(state, "estraneo", vec![(Module::Trunks, Level::Scrittura)]).await;

    // Creazione con le regole in JSON; il browser va alla pagina dell'orario.
    let body = form(&[
        ("tenant", "acme"),
        ("name", "ufficio"),
        ("description", "Lun–ven 9–18"),
        ("rules", OFFICE_RULES),
    ]);
    let reply = call(&router, "schedule_create", &body, &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/schedules/ufficio?creato=1")
    );
    let reply = call(&router, "schedule_create", &body, &writer).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        reply.error(),
        (
            Some("name".to_string()),
            ui_server::DUPLICATE_SCHEDULE.to_string()
        )
    );
    // JSON illeggibile (400) e regola che il dominio rifiuta (422): l'errore
    // del campo `rules`, mai il testo del dominio.
    for (rules, status) in [
        ("[{", StatusCode::BAD_REQUEST),
        (
            r#"[{"times":[{"start":"25:00","end":"26:00"}]}]"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            r#"[{"schedule_ref":"inesistente"}]"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let reply = call(
            &router,
            "schedule_create",
            &form(&[
                ("tenant", "acme"),
                ("name", "altro"),
                ("description", ""),
                ("rules", rules),
            ]),
            &writer,
        )
        .await;
        assert_eq!(reply.status, status, "{rules}: {}", reply.body);
        assert_eq!(reply.error().0.as_deref(), Some("rules"), "{}", reply.body);
    }
    // Festività italiane.
    let reply = call(
        &router,
        "schedule_create_holidays",
        "tenant=acme&name=festivita",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/schedules/festivita?creato=1")
    );

    // Con `Elenco`: elenco, dettaglio e anteprima, nessuna modifica.
    let reply = call(&router, "schedules_list", "tenant=acme", &lister).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let names: Vec<String> = reply
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, ["festivita", "ufficio"]);
    let reply = call(
        &router,
        "schedule_preview",
        "tenant=acme&name=ufficio",
        &lister,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let days = reply.json();
    assert_eq!(days.as_array().unwrap().len(), 14, "{days}");
    let reply = call(
        &router,
        "schedule_delete",
        "tenant=acme&name=ufficio",
        &lister,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = page(&router, "/acme/admin/schedules/new", &lister).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = page(&router, "/acme/admin/schedules/ufficio", &lister).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        !reply.body.contains("data-name=\"EditPageHeader\""),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("data-name=\"SchedulePreview\""),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("lun, mar, mer, gio, ven · 09:00–18:00"),
        "{}",
        reply.body
    );
    // Voce di menu e pagine solo con `Routes`.
    let reply = page(&router, "/acme/admin/schedules", &lister).await;
    assert!(
        reply
            .body
            .contains("data-name=\"SidenavLink\" href=\"/acme/admin/schedules\""),
        "{}",
        reply.body
    );
    let reply = call(&router, "schedules_list", "tenant=acme", &stranger).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = page(&router, "/acme/admin/trunks", &stranger).await;
    assert!(!reply.body.contains(">Orari<"), "{}", reply.body);

    // Con `Scrittura`: pagina di modifica con l'editor delle regole.
    let reply = page(&router, "/acme/admin/schedules/ufficio?creato=1", &writer).await;
    let html = &reply.body;
    assert_edit_page(
        html,
        "Modifica orario ufficio",
        "schedule-form",
        "/acme/admin/schedules",
    );
    assert!(html.contains("Orario creato."), "{html}");
    assert!(html.contains("data-name=\"ScheduleRulesEditor\""), "{html}");
    for field in ui_server::SCHEDULE_RULE_FIELDS {
        assert!(html.contains(&format!("data-field=\"{field}\"")), "{field}");
    }
    let reply = call(
        &router,
        "schedule_update",
        &form(&[
            ("tenant", "acme"),
            ("name", "ufficio"),
            ("description", "Sempre"),
            ("rules", "[{}]"),
        ]),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/schedules/ufficio?salvato=1")
    );
    let reply = call(&router, "schedule_get", "tenant=acme&name=ufficio", &lister).await;
    assert_eq!(reply.json()["description"], "Sempre");

    // Un orario usato da una rotta non si elimina: chi lo usa, per nome.
    add_trunk(state, "sede").await;
    add_extension(state, "100").await;
    create_inbound_route(
        state,
        &tenant(state),
        NewInboundRoute {
            name: "principale".to_string(),
            trunk: "sede".to_string(),
            did: "any".to_string(),
            destination: Destination {
                kind: DestinationKind::Extension,
                number: "100".to_string(),
                priority: None,
                greeting: None,
            },
            external_class: None,
        },
    )
    .await
    .unwrap();
    let rules = r#"[{"schedule":"ufficio","destination":{"kind":"extension","number":"100"}}]"#;
    let reply = call(
        &router,
        "inbound_rules_set",
        &form(&[("tenant", "acme"), ("name", "principale"), ("rules", rules)]),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(
        &router,
        "schedule_delete",
        "tenant=acme&name=ufficio",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.error().1, "L'orario è usato da: principale");
    let reply = call(
        &router,
        "schedule_delete",
        "tenant=acme&name=festivita",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/schedules?eliminato=festivita")
    );
}

// --- Regole delle rotte in entrata -------------------------------------------

#[tokio::test]
async fn inbound_rules_are_reordered_by_dragging_and_flag_deleted_schedules() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![
            (Module::Routes, Level::Scrittura),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await;
    let lister = user_with(state, "elenco", vec![(Module::Routes, Level::Elenco)]).await;
    let reader = user_with(state, "lettore", vec![(Module::Routes, Level::Lettura)]).await;
    add_trunk(state, "sede").await;
    for number in ["100", "101"] {
        add_extension(state, number).await;
    }
    create_schedule(&router, &writer, "ufficio").await;
    create_schedule(&router, &writer, "sera").await;
    create_inbound_route(
        state,
        &tenant(state),
        NewInboundRoute {
            name: "principale".to_string(),
            trunk: "sede".to_string(),
            did: "any".to_string(),
            destination: Destination {
                kind: DestinationKind::Extension,
                number: "101".to_string(),
                priority: None,
                greeting: None,
            },
            external_class: None,
        },
    )
    .await
    .unwrap();
    let first = r#"{"schedule":"ufficio","destination":{"kind":"extension","number":"100"}}"#;
    let second = r#"{"schedule":"sera","destination":{"kind":"extension","number":"101"}}"#;
    let rules = format!("[{first},{second}]");
    let reply = call(
        &router,
        "inbound_rules_set",
        &form(&[
            ("tenant", "acme"),
            ("name", "principale"),
            ("rules", &rules),
        ]),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/inbound-routes/principale?regole=1")
    );
    // Con `Elenco` le regole si leggono, non si cambiano.
    let reply = call(
        &router,
        "inbound_route_rules",
        "tenant=acme&name=principale",
        &lister,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["rules"][0]["schedule"], "ufficio");
    assert_eq!(reply.json()["fallback"]["number"], "101");
    let reply = call(
        &router,
        "inbound_rules_set",
        &form(&[("tenant", "acme"), ("name", "principale"), ("rules", "[]")]),
        &lister,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);

    // La pagina di modifica ha l'elenco da trascinare e l'editor.
    let reply = page(
        &router,
        "/acme/admin/inbound-routes/principale?regole=1",
        &writer,
    )
    .await;
    let html = &reply.body;
    assert_edit_page(
        html,
        "Modifica rotta in entrata principale",
        "inbound-route-form",
        "/acme/admin/inbound-routes",
    );
    assert!(html.contains("Regole salvate."), "{html}");
    let editor = &html[html
        .find("data-name=\"InboundRulesEditor\"")
        .expect("InboundRulesEditor")..];
    assert!(editor.contains("data-name=\"DraggableZone\""), "{editor}");
    assert!(editor.contains("data-key=\"1\""), "{editor}");
    assert!(editor.contains("aria-label=\"Sposta giù\""), "{editor}");
    assert!(html.contains("data-name=\"InboundRulesEditor\""), "{html}");
    // Con `Lettura` le regole in sola lettura.
    let reply = page(&router, "/acme/admin/inbound-routes/principale", &reader).await;
    assert!(
        reply.body.contains("Se vale ufficio → Interno 100"),
        "{}",
        reply.body
    );
    assert!(
        !reply.body.contains("data-name=\"DraggableZone\""),
        "{}",
        reply.body
    );

    // Riordino: le regole intere nel nuovo ordine.
    let reversed = format!("[{second},{first}]");
    let reply = call(
        &router,
        "inbound_rules_reorder",
        &form(&[
            ("tenant", "acme"),
            ("name", "principale"),
            ("rules", &reversed),
        ]),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/inbound-routes/principale?ordine=1")
    );
    let reply = call(
        &router,
        "inbound_route_rules",
        "tenant=acme&name=principale",
        &lister,
    )
    .await;
    assert_eq!(reply.json()["rules"][0]["schedule"], "sera");
    // Un elenco che non è più quello salvato (pagina vecchia): ricaricare.
    let stale = format!("[{first},{}]", second.replace("101", "100"));
    let reply = call(
        &router,
        "inbound_rules_reorder",
        &form(&[
            ("tenant", "acme"),
            ("name", "principale"),
            ("rules", &stale),
        ]),
        &writer,
    )
    .await;
    assert!(reply.status.is_client_error(), "{}", reply.body);
    assert_eq!(reply.error().1, ui_server::LIST_CHANGED);

    // Un orario cancellato (documento tolto a mano) è segnalato.
    tenant(state)
        .db
        .collection::<mongodb::bson::Document>("schedules")
        .delete_one(doc! { "_id": "sera" })
        .await
        .unwrap();
    let reply = call(
        &router,
        "inbound_route_rules",
        "tenant=acme&name=principale",
        &lister,
    )
    .await;
    assert_eq!(
        reply.json()["missing_schedules"],
        serde_json::json!(["sera"])
    );
    let reply = page(&router, "/acme/admin/inbound-routes/principale", &writer).await;
    let html = &reply.body;
    assert!(html.contains("data-name=\"MissingReferences\""), "{html}");
    assert!(
        html.contains("Se vale sera → Interno 101 — riferimento inesistente: regola saltata"),
        "{html}"
    );
    assert!(html.contains("sera (non esiste)"), "{html}");
}

// --- Regole e gruppo «altrimenti» delle rotte in uscita ----------------------

#[tokio::test]
async fn outbound_rules_and_the_fallback_group_are_edited_from_the_route_page() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![
            (Module::Routes, Level::Scrittura),
            (Module::Trunks, Level::Elenco),
        ],
    )
    .await;
    let lister = user_with(state, "elenco", vec![(Module::Routes, Level::Elenco)]).await;
    add_trunk(state, "sede").await;
    add_trunk(state, "riserva").await;
    create_outbound_route(
        state,
        &tenant(state),
        NewOutboundRoute {
            name: "nazionali".to_string(),
            priority: 10,
            pattern: "_0X.".to_string(),
            strip: 0,
            prepend: String::new(),
            trunk: "sede".to_string(),
            caller_id: None,
        },
    )
    .await
    .unwrap();
    // Gruppo «altrimenti» intero: trunk in ordine e strategia.
    let reply = call(
        &router,
        "outbound_fallback_set",
        "tenant=acme&name=nazionali&trunks=riserva%2Csede&strategy=cost",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/outbound-routes/nazionali?gruppo=1")
    );
    for (body, status) in [
        (
            "tenant=acme&name=nazionali&trunks=sede&strategy=caso",
            StatusCode::BAD_REQUEST,
        ),
        (
            "tenant=acme&name=nazionali&trunks=&strategy=ordered",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "tenant=acme&name=nazionali&trunks=sparito&strategy=ordered",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let reply = call(&router, "outbound_fallback_set", body, &writer).await;
        assert_eq!(reply.status, status, "{body}: {}", reply.body);
        assert_eq!(
            reply.error().0.as_deref(),
            Some("fallback"),
            "{}",
            reply.body
        );
    }
    let rules = r#"[{"conditions":{"prefixes":["3"]},"group":{"trunks":["sede"],"strategy":"ordered"}},{"group":{"trunks":["riserva"],"strategy":"ordered"}}]"#;
    let reply = call(
        &router,
        "outbound_rules_set",
        &form(&[("tenant", "acme"), ("name", "nazionali"), ("rules", rules)]),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let bad =
        r#"[{"conditions":{"prefixes":["+3"]},"group":{"trunks":["sede"],"strategy":"ordered"}}]"#;
    let reply = call(
        &router,
        "outbound_rules_set",
        &form(&[("tenant", "acme"), ("name", "nazionali"), ("rules", bad)]),
        &writer,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(
        reply.error(),
        (
            Some("rules".to_string()),
            ui_server::INVALID_ROUTE_RULES.to_string()
        )
    );
    let reply = call(
        &router,
        "outbound_route_rules",
        "tenant=acme&name=nazionali",
        &lister,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let view = reply.json();
    assert_eq!(
        view["fallback"]["trunks"],
        serde_json::json!(["riserva", "sede"])
    );
    assert_eq!(view["fallback"]["strategy"], "cost");
    assert_eq!(
        view["rules"][0]["conditions"]["prefixes"],
        serde_json::json!(["3"])
    );

    let reply = page(
        &router,
        "/acme/admin/outbound-routes/nazionali?gruppo=1",
        &writer,
    )
    .await;
    let html = &reply.body;
    assert_edit_page(
        html,
        "Modifica rotta in uscita nazionali",
        "outbound-route-form",
        "/acme/admin/outbound-routes",
    );
    assert!(html.contains("Gruppo «altrimenti» salvato."), "{html}");
    // Il trunk del modulo della rotta è il primo del gruppo.
    assert!(
        html.contains("<option value=\"riserva\" selected"),
        "{html}"
    );
    assert!(html.contains("data-name=\"OutboundFallback\""), "{html}");
    assert!(html.contains("name=\"strategy\" value=\"cost\""), "{html}");
    assert!(html.contains("data-name=\"OutboundRulesEditor\""), "{html}");
    assert!(html.contains("Se prefisso 3 → sede (in ordine)"), "{html}");
    assert!(html.contains("Sempre → riserva (in ordine)"), "{html}");
    let reply = call(
        &router,
        "outbound_rules_reorder",
        &form(&[("tenant", "acme"), ("name", "nazionali"), ("rules", "[]")]),
        &writer,
    )
    .await;
    assert_eq!(reply.error().1, ui_server::LIST_CHANGED, "{}", reply.body);
}

// --- Listino e limite dei trunk ----------------------------------------------

#[tokio::test]
async fn tariff_and_limit_follow_the_trunks_permissions() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let router = ui::router(state.clone());
    let writer = user_with(state, "scrittore", vec![(Module::Trunks, Level::Scrittura)]).await;
    let reader = user_with(state, "lettore", vec![(Module::Trunks, Level::Lettura)]).await;
    let lister = user_with(state, "elenco", vec![(Module::Trunks, Level::Elenco)]).await;
    add_trunk(state, "sede").await;
    let tariff = r#"[{"prefix":"39","per_minute":150,"setup":0},{"prefix":"393","per_minute":900,"setup":100}]"#;
    let reply = call(
        &router,
        "trunk_tariff_set",
        &form(&[("tenant", "acme"), ("name", "sede"), ("tariff", tariff)]),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/trunks/sede?listino=1")
    );
    let repeated =
        r#"[{"prefix":"39","per_minute":1,"setup":0},{"prefix":"39","per_minute":2,"setup":0}]"#;
    let reply = call(
        &router,
        "trunk_tariff_set",
        &form(&[("tenant", "acme"), ("name", "sede"), ("tariff", repeated)]),
        &writer,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(
        reply.error(),
        (
            Some("tariff".to_string()),
            ui_server::INVALID_TARIFF.to_string()
        )
    );
    for (value, status) in [
        ("abc", StatusCode::BAD_REQUEST),
        ("0", StatusCode::BAD_REQUEST),
    ] {
        let reply = call(
            &router,
            "trunk_limit_set",
            &form(&[
                ("tenant", "acme"),
                ("name", "sede"),
                ("max_channels", value),
            ]),
            &writer,
        )
        .await;
        assert_eq!(reply.status, status, "{value}: {}", reply.body);
        assert_eq!(
            reply.error(),
            (
                Some("max_channels".to_string()),
                ui_server::INVALID_MAX_CHANNELS.to_string()
            )
        );
    }
    let reply = call(
        &router,
        "trunk_limit_set",
        "tenant=acme&name=sede&max_channels=4",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // Il listino si vede con `Lettura`, non con `Elenco`.
    let reply = call(&router, "trunk_pricing", "tenant=acme&name=sede", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["tariff"][1]["per_minute"], 900);
    assert_eq!(reply.json()["max_channels"], 4);
    let reply = call(&router, "trunk_pricing", "tenant=acme&name=sede", &lister).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = call(
        &router,
        "trunk_tariff_set",
        "tenant=acme&name=sede&tariff=%5B%5D",
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = page(&router, "/acme/admin/trunks/sede", &reader).await;
    assert_eq!(reply.status, StatusCode::OK);
    let html = &reply.body;
    assert!(html.contains("data-name=\"TrunkTariff\""), "{html}");
    assert!(html.contains("0,0900"), "{html}");
    assert!(!html.contains("data-name=\"TariffEditor\""), "{html}");
    let reply = page(&router, "/acme/admin/trunks/sede?listino=1", &writer).await;
    assert!(reply.body.contains("Listino salvato."), "{}", reply.body);
    assert!(
        reply.body.contains("data-name=\"TariffEditor\""),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("value=\"0,0150\""), "{}", reply.body);
}

// --- Fuso orario -------------------------------------------------------------

#[tokio::test]
async fn an_unknown_timezone_is_the_error_of_the_timezone_field() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let router = ui::router(state.clone());
    let writer = user_with(state, "scrittore", vec![(Module::Cdr, Level::Scrittura)]).await;
    let reader = user_with(state, "lettore", vec![(Module::Cdr, Level::Lettura)]).await;
    let reply = call(&router, "tenant_timezone_get", "tenant=acme", &reader).await;
    assert_eq!(reply.json(), "Europe/Rome");
    let reply = call(
        &router,
        "tenant_timezone_set",
        "tenant=acme&timezone=Marte%2FBase",
        &writer,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(
        reply.error(),
        (
            Some("timezone".to_string()),
            ui_server::INVALID_TIMEZONE.to_string()
        )
    );
    let reply = call(
        &router,
        "tenant_timezone_set",
        "tenant=acme&timezone=america%2Fnew_york",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(&router, "tenant_timezone_get", "tenant=acme", &reader).await;
    assert_eq!(reply.json(), "America/New_York");
    let reply = call(
        &router,
        "tenant_timezone_set",
        "tenant=acme&timezone=UTC",
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = page(&router, "/acme/admin/settings", &writer).await;
    assert!(
        reply.body.contains("id=\"field-timezone\""),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("value=\"America/New_York\""),
        "{}",
        reply.body
    );
}

/// Ruling 10 del pezzo 3: le scelte delle rotte in entrata vengono dal
/// costruttore comune (`ui_call_apps::choices`); attuatori, instradamenti
/// dinamici, caselle e sale ci sono solo con l'`Elenco` del loro modulo.
#[tokio::test]
async fn inbound_options_choices_by_permission() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let router = ui::router(state.clone());
    let maker = user_with(
        state,
        "autore",
        vec![
            (Module::Actuators, Level::Scrittura),
            (Module::DynamicRoutes, Level::Scrittura),
        ],
    )
    .await;
    let reply = call(
        &router,
        "ui_actuator_create",
        &form(&[
            ("tenant", "acme"),
            ("number", "690"),
            ("name", "Cancello"),
            ("description", ""),
        ]),
        &maker,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let payload = serde_json::json!({
        "name": "f5c_moroso",
        "fallback": {"kind": "hangup", "number": ""},
        "steps": [{"type": "hangup"}],
    });
    let reply = call(
        &router,
        "ui_dynamic_route_create",
        &form(&[("tenant", "acme"), ("payload", &payload.to_string())]),
        &maker,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    let routes_only = user_with(state, "rotte", vec![(Module::Routes, Level::Scrittura)]).await;
    let all = user_with(
        state,
        "tutto",
        vec![
            (Module::Routes, Level::Scrittura),
            (Module::Actuators, Level::Elenco),
            (Module::DynamicRoutes, Level::Elenco),
            (Module::Voicemail, Level::Elenco),
            (Module::Conferences, Level::Elenco),
        ],
    )
    .await;

    let reply = call(
        &router,
        "inbound_route_options",
        "tenant=acme",
        &routes_only,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let choices = reply.json()["choices"].clone();
    for list in [
        "actuators",
        "dynamic_routes",
        "voicemail",
        "conferences",
        "extensions",
    ] {
        assert_eq!(choices[list], serde_json::Value::Null, "{list}: {choices}");
    }
    assert!(choices["classes"].is_array(), "{choices}");

    let reply = call(&router, "inbound_route_options", "tenant=acme", &all).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let choices = reply.json()["choices"].clone();
    assert_eq!(choices["actuators"][0]["number"], "690", "{choices}");
    assert_eq!(
        choices["dynamic_routes"][0]["number"], "f5c_moroso",
        "{choices}"
    );
    assert!(choices["voicemail"].is_array(), "{choices}");
    assert!(choices["conferences"].is_array(), "{choices}");
    // Il selettore della pagina offre il tipo nuovo.
    let page = page(&router, "/acme/admin/inbound-routes/new", &all).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(
        page.body.contains(">Instradamento dinamico</option>"),
        "{}",
        page.body
    );
}

// --- Forma dei tipi della UI ---------------------------------------------------

/// `value` del dominio passa per il tipo della UI `U` e torna uguale: stessa
/// forma JSON, nessun campo perso.
fn round_trip<T, U>(value: &T)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    U: serde::Serialize + serde::de::DeserializeOwned,
{
    let json = serde_json::to_value(value).unwrap();
    let ui: U = serde_json::from_value(json.clone()).unwrap();
    let back: T = serde_json::from_value(serde_json::to_value(&ui).unwrap()).unwrap();
    assert_eq!(&back, value, "{json}");
}

#[test]
fn ui_types_have_the_json_shape_of_the_domain() {
    use yggdrasil_telephony::route::{
        InboundRule, OutboundConditions, OutboundRule, TrunkGroup, TrunkStrategy,
    };
    use yggdrasil_telephony::schedule::{
        DateRange, DateSpec, Day, ScheduleRule, TimeRange, WeekdaySpec,
    };
    use yggdrasil_telephony::trunk::TariffLine;
    let rule = ScheduleRule {
        exclude: true,
        times: vec![TimeRange {
            start: "22:00".to_string(),
            end: "02:00".to_string(),
        }],
        weekdays: vec![WeekdaySpec {
            ordinal: Some(-1),
            day: Day::Fri,
        }],
        monthdays: vec![1, -1],
        months: vec![7, 8],
        date_range: Some(DateRange {
            from: DateSpec {
                year: None,
                month: 12,
                day: 20,
            },
            to: DateSpec {
                year: None,
                month: 1,
                day: 6,
            },
        }),
        dates: vec![DateSpec {
            year: Some(2027),
            month: 8,
            day: 10,
        }],
        easter_offsets: vec![0, 1],
        schedule_ref: Some("festivita".to_string()),
    };
    round_trip::<_, ui_server::ScheduleRule>(&rule);
    round_trip::<_, ui_server::ScheduleRule>(&ScheduleRule::default());
    for day in [
        Day::Mon,
        Day::Tue,
        Day::Wed,
        Day::Thu,
        Day::Fri,
        Day::Sat,
        Day::Sun,
    ] {
        round_trip::<_, ui_server::Day>(&day);
    }
    round_trip::<_, ui_server::InboundRule>(&InboundRule {
        schedule: "ufficio".to_string(),
        destination: Destination {
            kind: DestinationKind::Queue,
            number: "600".to_string(),
            priority: None,
            greeting: None,
        },
    });
    round_trip::<_, ui_server::OutboundRule>(&OutboundRule {
        conditions: OutboundConditions {
            schedule: Some("ufficio".to_string()),
            classes: vec!["italia".to_string()],
            extensions: vec!["100".to_string()],
            prefixes: vec!["3".to_string()],
        },
        group: TrunkGroup {
            trunks: vec!["a".to_string(), "b".to_string()],
            strategy: TrunkStrategy::Cost,
        },
    });
    for strategy in [TrunkStrategy::Ordered, TrunkStrategy::Cost] {
        round_trip::<_, ui_server::TrunkStrategy>(&strategy);
        let ui: ui_server::TrunkStrategy =
            serde_json::from_value(serde_json::to_value(strategy).unwrap()).unwrap();
        assert_eq!(ui.value(), strategy.as_storage_str());
    }
    round_trip::<_, ui_server::TariffLine>(&TariffLine {
        prefix: "39".to_string(),
        per_minute: 150,
        setup: 10,
    });
}

/// I limiti che la UI controlla mentre si scrive sono quelli del dominio.
#[test]
fn ui_limits_are_the_domain_limits() {
    use yggdrasil_telephony::{route, schedule, trunk};
    use yggdrasil_ui::routing;
    assert_eq!(routing::ORDINAL_RANGE, schedule::ORDINAL_RANGE);
    assert_eq!(routing::MONTHDAY_RANGE, schedule::MONTHDAY_RANGE);
    assert_eq!(routing::EASTER_OFFSET_RANGE, schedule::EASTER_OFFSET_RANGE);
    assert_eq!(routing::MAX_RULES, route::MAX_RULES);
    assert_eq!(routing::MAX_GROUP_TRUNKS, route::MAX_GROUP_TRUNKS);
    assert_eq!(routing::MAX_TARIFF_AMOUNT, trunk::MAX_TARIFF_AMOUNT);
    assert_eq!(routing::MAX_CHANNELS_RANGE, trunk::MAX_CHANNELS_RANGE);
    assert!(yggdrasil_server::services::schedules::PREVIEW_DAYS.contains(&ui_server::PREVIEW_DAYS));
}
