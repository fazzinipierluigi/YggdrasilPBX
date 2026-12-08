//! Pagine e server function della Fase 2, pezzo 1 (Task 5): classi di
//! servizio con i permessi di `Routes`, sezione "Dispositivi e reperibilità"
//! della pagina dell'interno (classe, telefoni, cellulare con l'avviso se
//! non è raggiungibile, postazione condivisa, PIN mai mostrato) e accesso e
//! uscita dalle postazioni dal pannello, con i permessi di `Extensions`.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::ServiceError;
use yggdrasil_server::services::astdb::{AstDb, AstDbError, AstDbFuture, HotDesk};
use yggdrasil_server::services::classes::{self, NewClass};
use yggdrasil_server::services::extensions::{
    self as extension_service, ExtensionOptions, NewExtension,
};
use yggdrasil_server::services::routes::{NewOutboundRoute, create_outbound_route};
use yggdrasil_server::services::trunks::{NewTrunk, create_trunk};
use yggdrasil_server::{AppState, TenantContext, ui};
use yggdrasil_telephony::extension::{MobileForward, MobileMode, pin_hash};
use yggdrasil_telephony::provisioning::{
    PhoneInput, Transport, Vendor, create_phone, full_message,
};
use yggdrasil_ui::server as ui_server;

// --- AstDB in memoria --------------------------------------------------------

/// AstDB in memoria (chiave completa `/ygg/acme/at/100` e valore), con le
/// regole del context `ygg-astdb`; `down`: Asterisk non raggiungibile.
type AstDbMap = Arc<Mutex<BTreeMap<String, String>>>;

struct Memory {
    db: AstDbMap,
    down: bool,
}

impl Memory {
    fn check(&self) -> Result<(), AstDbError> {
        if self.down {
            return Err(AstDbError::Timeout);
        }
        Ok(())
    }
}

impl AstDb for Memory {
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
        Box::pin(async move {
            self.check()?;
            Ok(self
                .db
                .lock()
                .unwrap()
                .get(&format!("/{family}/{key}"))
                .cloned())
        })
    }

    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async move {
            self.check()?;
            self.db
                .lock()
                .unwrap()
                .insert(format!("/{family}/{key}"), value.to_string());
            Ok(())
        })
    }

    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            self.check()?;
            Ok(self
                .db
                .lock()
                .unwrap()
                .remove(&format!("/{family}/{key}"))
                .is_some())
        })
    }

    fn del_if<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
        expected: &'a str,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            self.check()?;
            let full = format!("/{family}/{key}");
            let mut db = self.db.lock().unwrap();
            if db.get(&full).map(String::as_str) == Some(expected) {
                db.remove(&full);
                Ok(true)
            } else {
                Ok(false)
            }
        })
    }

    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(async move {
            self.check()?;
            let prefix = format!("/{family}/");
            Ok(self
                .db
                .lock()
                .unwrap()
                .iter()
                .filter_map(|(k, v)| {
                    k.strip_prefix(&prefix)
                        .filter(|rest| !rest.contains('/'))
                        .map(|rest| (rest.to_string(), v.clone()))
                })
                .collect())
        })
    }
}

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
                "yggdrasil-ui-p2t5-{}-{}",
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

/// Ambiente con i tenant `acme` e `beta`; `astdb`: il backend delle
/// postazioni (`None`: Asterisk assente).
async fn fixture_with(astdb: Option<Arc<dyn AstDb>>) -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let config = tempdir::Dir::new();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: HotDesk::new(astdb).with_orphan_min_age(std::time::Duration::ZERO),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: config.0.clone(),
        asterisk_data_dir: config.0.clone(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
    };
    for slug in ["acme", "beta"] {
        add_tenant(&state, slug).await;
    }
    Fixture {
        _mongo: mongo,
        _config: config,
        state,
    }
}

async fn fixture() -> Fixture {
    fixture_with(None).await
}

/// AstDB in memoria raggiungibile (con il suo contenuto) o giù.
fn memory(down: bool) -> (Arc<dyn AstDb>, AstDbMap) {
    let db = Arc::new(Mutex::new(BTreeMap::new()));
    (
        Arc::new(Memory {
            db: db.clone(),
            down,
        }),
        db,
    )
}

async fn add_tenant(state: &AppState, slug: &str) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let db = state.mongo.tenant(&TenantSlug::parse(slug).unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
}

fn tenant(state: &AppState, slug: &str) -> TenantContext {
    let slug = TenantSlug::parse(slug).unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

/// Utente di `acme` con un ruolo che ha solo le grant indicate; il cookie
/// della sua sessione.
async fn user_with(state: &AppState, username: &str, grants: Vec<(Module, Level)>) -> String {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    let role = format!("ruolo-{username}");
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: role.clone(),
            name: role.clone(),
            description: None,
            priority: 10,
            is_system: false,
            grants: grants
                .into_iter()
                .map(|(module, level)| GrantEntry { module, level })
                .collect(),
        })
        .await
        .unwrap();
    let user = yggdrasil_auth::user::create_user(&db, username, username, None, "password123")
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, &user.user_id, vec![role])
        .await
        .unwrap();
    let session = create_session(
        &db,
        TENANT_SESSIONS_COLLECTION,
        &user.user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let response = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(SESSION_COOKIE_NAME, session.token))
        .into_response();
    response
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

async fn add_extension(state: &AppState, number: &str, name: &str) {
    extension_service::create_extension(
        state,
        &tenant(state, "acme"),
        NewExtension {
            number: number.to_string(),
            display_name: name.to_string(),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
}

/// Trunk `sede` e una rotta in uscita `name` con `pattern`.
async fn add_outbound_route(state: &AppState, name: &str, priority: u32, pattern: &str) {
    let context = tenant(state, "acme");
    if yggdrasil_server::services::trunks::get_trunk(state, &context, "sede")
        .await
        .is_err()
    {
        create_trunk(
            state,
            &context,
            NewTrunk {
                name: "sede".to_string(),
                display_name: "Sede".to_string(),
                host: "sip.example.it".to_string(),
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
    create_outbound_route(
        state,
        &context,
        NewOutboundRoute {
            name: name.to_string(),
            priority,
            pattern: pattern.to_string(),
            strip: 0,
            prepend: String::new(),
            trunk: "sede".to_string(),
            caller_id: None,
        },
    )
    .await
    .unwrap();
}

async fn add_class(state: &AppState, name: &str, routes: &[&str]) {
    classes::create(
        state,
        &tenant(state, "acme"),
        NewClass {
            name: name.to_string(),
            description: Some("Solo Italia".to_string()),
            allowed_routes: routes.iter().map(|route| route.to_string()).collect(),
        },
    )
    .await
    .unwrap();
}

async fn set_options(state: &AppState, number: &str, options: ExtensionOptions) {
    extension_service::set_options(state, &tenant(state, "acme"), number, options)
        .await
        .unwrap();
}

fn options(class: Option<&str>, mobile: Option<&str>, hot_desk: bool) -> ExtensionOptions {
    ExtensionOptions {
        class_of_service: class.map(str::to_string),
        max_devices: 1,
        mobile: mobile.map(|number| MobileForward {
            number: number.to_string(),
            mode: MobileMode::Together,
        }),
        hot_desk,
        can_record_sounds: None,
        record_mode: None,
        record_on_demand: None,
        allowed_networks: None,
    }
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

// --- Classi di servizio ---------------------------------------------------------

#[tokio::test]
async fn class_pages_follow_the_routes_permissions() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_outbound_route(state, "nazionali", 10, "_0X.").await;
    add_outbound_route(state, "internazionali", 20, "_00X.").await;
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
    let stranger = user_with(
        state,
        "estraneo",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;

    // Creazione con le rotte scelte; il browser va alla pagina della classe.
    let reply = call(
        &router,
        "class_create",
        "tenant=acme&name=italia&description=Solo+Italia&allowed_routes=nazionali",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/classes/italia?creata=1")
    );
    let reply = call(
        &router,
        "class_create",
        "tenant=acme&name=italia&description=&allowed_routes=",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        reply.error(),
        (
            Some("name".to_string()),
            ui_server::DUPLICATE_CLASS.to_string()
        )
    );
    let reply = call(
        &router,
        "class_create",
        "tenant=acme&name=altra&description=&allowed_routes=sparita",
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
            Some("allowed_routes".to_string()),
            ui_server::MISSING_ROUTE.to_string()
        )
    );
    let reply = call(
        &router,
        "class_create",
        "tenant=acme&name=a+b&description=&allowed_routes=",
        &writer,
    )
    .await;
    assert_eq!(reply.error().0.as_deref(), Some("name"), "{}", reply.body);

    // Elenco e dettaglio con `Routes: Elenco`.
    let reply = call(&router, "classes_list", "tenant=acme", &lister).await;
    assert_eq!(
        reply.json(),
        serde_json::json!([
            {"name": "italia", "description": "Solo Italia", "allowed_routes": ["nazionali"]},
        ])
    );
    let reply = page(&router, "/acme/admin/classes", &lister).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        ">Classi di servizio</h1>",
        "data-name=\"ListGrid\"",
        "data-key=\"italia\"",
        "Solo Italia",
        "1 rotta: nazionali",
        "href=\"/acme/admin/classes/italia\" rel=\"external\"",
    ] {
        assert!(reply.body.contains(expected), "{expected}: {}", reply.body);
    }
    assert!(
        !reply.body.contains("href=\"/acme/admin/classes/new\""),
        "{}",
        reply.body
    );
    let reply = page(&router, "/acme/admin/classes/italia", &lister).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains(">Classe italia</h1>"), "{}", reply.body);
    assert!(
        !reply.body.contains("data-name=\"EditPageHeader\""),
        "{}",
        reply.body
    );
    assert!(
        !reply.body.contains("name=\"allowed_routes\""),
        "{}",
        reply.body
    );
    for function in ["class_create", "class_update"] {
        let reply = call(
            &router,
            function,
            "tenant=acme&name=x&description=&allowed_routes=",
            &lister,
        )
        .await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{function}");
    }
    let reply = page(&router, "/acme/admin/classes/new", &lister).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    // Senza `Routes`: niente classi, né voce di menu.
    let reply = call(&router, "classes_list", "tenant=acme", &stranger).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = page(&router, "/acme/admin/extensions", &stranger).await;
    assert!(!reply.body.contains("Classi di servizio"), "{}", reply.body);
    let reply = page(&router, "/acme/admin/classes", &lister).await;
    assert!(
        reply
            .body
            .contains("data-name=\"SidenavLink\" href=\"/acme/admin/classes\""),
        "{}",
        reply.body
    );

    // Pagina di modifica con le rotte del registro.
    let reply = call(&router, "class_route_options", "tenant=acme", &writer).await;
    assert_eq!(
        reply.json(),
        serde_json::json!([
            {"name": "nazionali", "pattern": "_0X."},
            {"name": "internazionali", "pattern": "_00X."},
        ])
    );
    let reply = page(&router, "/acme/admin/classes/italia?creata=1", &writer).await;
    let html = &reply.body;
    assert_edit_page(
        html,
        "Modifica classe italia",
        "class-form",
        "/acme/admin/classes",
    );
    for expected in [
        "Classe creata.",
        "data-name=\"RoutesPicker\"",
        "id=\"route-nazionali\"",
        "id=\"route-internazionali\"",
        "type=\"hidden\" name=\"allowed_routes\" value=\"nazionali\"",
        "name=\"description\"",
        "Elimina classe",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let reply = page(&router, "/acme/admin/classes/new", &writer).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains(">Nuova classe</h1>"), "{}", reply.body);

    // Modifica.
    let reply = call(
        &router,
        "class_update",
        "tenant=acme&name=italia&description=&allowed_routes=nazionali%2Cinternazionali",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(&router, "class_get", "tenant=acme&name=italia", &lister).await;
    assert_eq!(
        reply.json(),
        serde_json::json!({
            "name": "italia",
            "description": null,
            "allowed_routes": ["nazionali", "internazionali"],
            "extensions": [],
            "hidden_extensions": 0,
        })
    );

    // Una classe usata non si elimina: gli interni per chi li vede, quanti
    // per gli altri.
    add_extension(state, "100", "Reception").await;
    set_options(state, "100", options(Some("italia"), None, false)).await;
    let reply = call(&router, "class_delete", "tenant=acme&name=italia", &writer).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.error().1, "La classe è usata dagli interni: 100");
    let blind = user_with(state, "cieco", vec![(Module::Routes, Level::Scrittura)]).await;
    let reply = call(&router, "class_delete", "tenant=acme&name=italia", &blind).await;
    assert_eq!(reply.error().1, ui_server::IN_USE_BY_CLASS_HIDDEN_ONE);
    let reply = call(&router, "class_get", "tenant=acme&name=italia", &blind).await;
    assert_eq!(reply.json()["extensions"], serde_json::json!([]));
    assert_eq!(reply.json()["hidden_extensions"], 1);
    let reply = page(&router, "/acme/admin/classes/italia", &writer).await;
    // Con `Extensions: Elenco` il numero, senza collegamento al dettaglio.
    assert!(
        reply.body.contains("<li class=\"font-mono\">100</li>"),
        "{}",
        reply.body
    );

    set_options(state, "100", options(None, None, false)).await;
    let reply = call(&router, "class_delete", "tenant=acme&name=italia", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/classes?eliminata=italia")
    );
    let reply = call(&router, "class_get", "tenant=acme&name=italia", &lister).await;
    assert_eq!(reply.json(), serde_json::Value::Null);
}

// --- Dispositivi e reperibilità --------------------------------------------------

#[tokio::test]
async fn extension_page_saves_devices_and_warns_about_the_mobile() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_outbound_route(state, "nazionali", 10, "_0X.").await;
    add_class(state, "interne", &[]).await;
    add_class(state, "italia", &["nazionali"]).await;
    add_extension(state, "100", "Reception").await;
    add_extension(state, "101", "Magazzino").await;
    add_extension(state, "200", "Sala riunioni").await;
    set_options(state, "200", options(None, None, true)).await;
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reader = user_with(state, "lettore", vec![(Module::Extensions, Level::Lettura)]).await;

    // Le scelte del modulo: le classi e chi può entrare nelle postazioni.
    let reply = call(&router, "extension_form_options", "tenant=acme", &writer).await;
    assert_eq!(
        reply.json(),
        serde_json::json!({
            "classes": ["interne", "italia"],
            "desk_users": [
                {"number": "100", "display_name": "Reception"},
                {"number": "101", "display_name": "Magazzino"},
            ],
            "tls_available": false,
        })
    );
    let reply = call(&router, "extension_form_options", "tenant=acme", &reader).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);

    // Un solo "Salva": nome, CallerID e dispositivi insieme.
    let save = |fields: &str| {
        format!("tenant=acme&number=100&display_name=Reception+nuova&outbound_caller_id=&{fields}")
    };
    let reply = call(
        &router,
        "extension_save",
        &save("class_of_service=interne&max_devices=2&mobile_number=0331234567&mobile_mode=together&mobile_delay=&hot_desk=false"),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(&router, "extension_get", "tenant=acme&number=100", &reader).await;
    let detail = reply.json();
    assert_eq!(detail["display_name"], "Reception nuova");
    assert_eq!(
        detail["devices"],
        serde_json::json!({
            "class_of_service": "interne",
            "max_devices": 2,
            "mobile_number": "0331234567",
            "mobile_delay": null,
            "mobile_unreachable": true,
            "mobile_internal": false,
            "hot_desk": false,
            "can_record_sounds": false,
            "has_pin": false,
            "occupant": null,
            "occupant_name": null,
            "located_at": null,
            "allowed_networks": [],
        })
    );
    // Review Focus 2: la classe non raggiunge il cellulare, la pagina avvisa.
    let reply = page(&router, "/acme/admin/extensions/100", &writer).await;
    let html = &reply.body;
    for expected in [
        "Dispositivi e reperibilità",
        "data-name=\"MobileWarning\"",
        "<option value=\"interne\" selected",
        "<option value=\"2\" selected",
        "value=\"0331234567\"",
        "type=\"hidden\" name=\"mobile_mode\" value=\"together\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let reply = call(
        &router,
        "extension_save",
        &save("class_of_service=italia&max_devices=1&mobile_number=0331234567&mobile_mode=together&mobile_delay=&hot_desk=false"),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(&router, "extension_get", "tenant=acme&number=100", &reader).await;
    assert_eq!(reply.json()["devices"]["mobile_unreachable"], false);
    assert_eq!(
        reply.json()["devices"]["mobile_delay"],
        serde_json::Value::Null
    );
    let reply = page(&router, "/acme/admin/extensions/100", &reader).await;
    assert!(
        !reply.body.contains("data-name=\"MobileWarning\""),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("Dispositivi e reperibilità"),
        "{}",
        reply.body
    );
    assert!(
        !reply.body.contains("name=\"class_of_service\""),
        "{}",
        reply.body
    );

    // Errori accanto al campo, con i messaggi fissi.
    for (fields, status, field, message) in [
        (
            "class_of_service=&max_devices=9&mobile_number=&mobile_mode=together&mobile_delay=&hot_desk=false",
            StatusCode::BAD_REQUEST,
            "max_devices",
            ui_server::INVALID_MAX_DEVICES,
        ),
        (
            "class_of_service=&max_devices=x&mobile_number=&mobile_mode=together&mobile_delay=&hot_desk=false",
            StatusCode::BAD_REQUEST,
            "max_devices",
            ui_server::INVALID_MAX_DEVICES,
        ),
        (
            "class_of_service=sparita&max_devices=1&mobile_number=&mobile_mode=together&mobile_delay=&hot_desk=false",
            StatusCode::UNPROCESSABLE_ENTITY,
            "class_of_service",
            ui_server::MISSING_CLASS,
        ),
        (
            "class_of_service=&max_devices=1&mobile_number=abc&mobile_mode=together&mobile_delay=&hot_desk=false",
            StatusCode::BAD_REQUEST,
            "mobile_number",
            ui_server::INVALID_MOBILE,
        ),
        (
            "class_of_service=&max_devices=1&mobile_number=0331234567&mobile_mode=after&mobile_delay=x&hot_desk=false",
            StatusCode::BAD_REQUEST,
            "mobile_delay",
            ui_server::INVALID_MOBILE_DELAY,
        ),
        // Il «dopo» è un follow-me dalla migrazione 8 (422).
        (
            "class_of_service=&max_devices=1&mobile_number=0331234567&mobile_mode=after&mobile_delay=15&hot_desk=false",
            StatusCode::UNPROCESSABLE_ENTITY,
            "mobile_delay",
            ui_server::INVALID_MOBILE_DELAY,
        ),
        (
            "class_of_service=&max_devices=1&mobile_number=0331234567&mobile_mode=presto&mobile_delay=&hot_desk=false",
            StatusCode::BAD_REQUEST,
            "mobile_mode",
            ui_server::INVALID_MOBILE_MODE,
        ),
        (
            "class_of_service=&max_devices=1&mobile_number=0331234567&mobile_mode=together&mobile_delay=&hot_desk=true",
            StatusCode::BAD_REQUEST,
            "hot_desk",
            ui_server::INVALID_HOT_DESK,
        ),
    ] {
        let reply = call(&router, "extension_save", &save(fields), &writer).await;
        assert_eq!(reply.status, status, "{fields}: {}", reply.body);
        assert_eq!(
            reply.error(),
            (Some(field.to_string()), message.to_string()),
            "{fields}"
        );
    }
    // Un CallerID non valido non salva nient'altro.
    let reply = call(
        &router,
        "extension_save",
        "tenant=acme&number=100&display_name=X&outbound_caller_id=abc&class_of_service=&max_devices=3&mobile_number=&mobile_mode=together&mobile_delay=&hot_desk=false",
        &writer,
    )
    .await;
    assert_eq!(reply.error().0.as_deref(), Some("outbound_caller_id"));
    let reply = call(&router, "extension_get", "tenant=acme&number=100", &reader).await;
    assert_eq!(reply.json()["devices"]["max_devices"], 1);
    assert_eq!(reply.json()["display_name"], "Reception nuova");
    let reply = call(&router, "extension_save", &save("class_of_service=&max_devices=1&mobile_number=&mobile_mode=together&mobile_delay=&hot_desk=false"), &reader).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

/// Review Focus 5: il PIN (e il suo hash) non escono mai dal server.
#[tokio::test]
async fn pin_is_set_and_cleared_without_leaving_the_server() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_extension(state, "100", "Reception").await;
    add_extension(state, "200", "Sala riunioni").await;
    set_options(state, "200", options(None, None, true)).await;
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reader = user_with(state, "lettore", vec![(Module::Extensions, Level::Lettura)]).await;
    let hash = pin_hash("acme", "100", "4321");

    let reply = call(
        &router,
        "extension_set_pin",
        "tenant=acme&number=100&pin=4321",
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = call(
        &router,
        "extension_set_pin",
        "tenant=acme&number=100&pin=4321",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains("4321"), "{}", reply.body);
    let reply = call(&router, "extension_get", "tenant=acme&number=100", &writer).await;
    assert_eq!(reply.json()["devices"]["has_pin"], true);
    for reply in [
        reply,
        page(&router, "/acme/admin/extensions/100", &writer).await,
        page(&router, "/acme/admin/extensions/100", &reader).await,
    ] {
        for secret in ["4321", hash.as_str(), "pin_hash"] {
            assert!(!reply.body.contains(secret), "{secret}: {}", reply.body);
        }
    }
    // Il campo del PIN resta vuoto: il PIN non si rilegge.
    let html = page(&router, "/acme/admin/extensions/100", &writer)
        .await
        .body;
    assert!(html.contains("PIN impostato"), "{html}");
    let at = html.find("name=\"pin\"").expect("campo pin");
    let field = &html[html[..at].rfind('<').unwrap()..];
    let field = &field[..field.find('>').unwrap()];
    assert!(field.contains("type=\"password\""), "{field}");
    assert!(!field.contains("value=\"4"), "{field}");

    for (body, field) in [
        ("tenant=acme&number=100&pin=12", "pin"),
        ("tenant=acme&number=200&pin=1234", "pin"),
    ] {
        let reply = call(&router, "extension_set_pin", body, &writer).await;
        assert_eq!(
            reply.status,
            StatusCode::BAD_REQUEST,
            "{body}: {}",
            reply.body
        );
        assert_eq!(
            reply.error(),
            (Some(field.to_string()), ui_server::INVALID_PIN.to_string())
        );
        assert!(!reply.body.contains("1234"), "{}", reply.body);
    }
    let reply = call(
        &router,
        "extension_clear_pin",
        "tenant=acme&number=100",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(&router, "extension_get", "tenant=acme&number=100", &writer).await;
    assert_eq!(reply.json()["devices"]["has_pin"], false);
    let reply = call(
        &router,
        "extension_clear_pin",
        "tenant=acme&number=100",
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

// --- Postazioni condivise ---------------------------------------------------------

#[tokio::test]
async fn desks_are_entered_and_freed_from_the_panel() {
    let (astdb, db) = memory(false);
    let fixture = fixture_with(Some(astdb)).await;
    let state = &fixture.state;
    add_extension(state, "100", "Mario Rossi").await;
    add_extension(state, "200", "Sala riunioni").await;
    set_options(state, "200", options(None, None, true)).await;
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reader = user_with(state, "lettore", vec![(Module::Extensions, Level::Lettura)]).await;

    let html = page(&router, "/acme/admin/extensions/200", &writer)
        .await
        .body;
    for expected in [
        "data-name=\"DeskCard\"",
        "Libera",
        "Fai entrare",
        "name=\"user\"",
        "<option value=\"100\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("Libera postazione"), "{html}");
    // Una postazione non ha PIN.
    assert!(!html.contains("name=\"pin\""), "{html}");

    let reply = call(
        &router,
        "desk_login",
        "tenant=acme&desk=200&user=100",
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = call(
        &router,
        "desk_login",
        "tenant=acme&desk=200&user=100",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        db.lock()
            .unwrap()
            .get("/ygg/acme/hotdesk/200")
            .map(String::as_str),
        Some("100")
    );
    let reply = call(&router, "extension_get", "tenant=acme&number=200", &reader).await;
    assert_eq!(reply.json()["devices"]["occupant"], "100");
    assert_eq!(reply.json()["devices"]["occupant_name"], "Mario Rossi");
    let html = page(&router, "/acme/admin/extensions/200", &writer)
        .await
        .body;
    for expected in [
        "Occupata da",
        "100",
        "Mario Rossi",
        "Libera postazione",
        "Fai entrare",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let html = page(&router, "/acme/admin/extensions/200", &reader)
        .await
        .body;
    assert!(html.contains("Occupata da"), "{html}");
    for absent in ["Libera postazione", "Fai entrare", "name=\"user\""] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
    // L'interno dice dove si trova.
    let reply = call(&router, "extension_get", "tenant=acme&number=100", &reader).await;
    assert_eq!(reply.json()["devices"]["located_at"], "200");
    let html = page(&router, "/acme/admin/extensions/100", &reader)
        .await
        .body;
    assert!(html.contains("Nella postazione"), "{html}");
    assert!(
        html.contains("href=\"/acme/admin/extensions/200\""),
        "{html}"
    );

    for (body, field, message) in [
        (
            "tenant=acme&desk=100&user=200",
            "desk",
            ui_server::NOT_A_DESK,
        ),
        (
            "tenant=acme&desk=200&user=",
            "user",
            ui_server::INVALID_DESK_USER,
        ),
        (
            "tenant=acme&desk=200&user=999",
            "user",
            ui_server::MISSING_DESK_USER,
        ),
    ] {
        let reply = call(&router, "desk_login", body, &writer).await;
        assert!(reply.status.is_client_error(), "{body}: {}", reply.status);
        assert_eq!(
            reply.error(),
            (Some(field.to_string()), message.to_string()),
            "{body}"
        );
    }

    let reply = call(&router, "desk_logout", "tenant=acme&desk=200", &reader).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    let reply = call(&router, "desk_logout", "tenant=acme&desk=200", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!db.lock().unwrap().contains_key("/ygg/acme/hotdesk/200"));
    let reply = call(&router, "extension_get", "tenant=acme&number=200", &reader).await;
    assert_eq!(reply.json()["devices"]["occupant"], serde_json::Value::Null);
}

#[tokio::test]
async fn desk_commands_explain_that_asterisk_is_down() {
    let (astdb, _) = memory(true);
    let fixture = fixture_with(Some(astdb)).await;
    let state = &fixture.state;
    add_extension(state, "100", "Mario Rossi").await;
    // Con Asterisk giù la postazione si crea comunque: nessuna occupazione.
    add_extension(state, "200", "Sala riunioni").await;
    let db = &tenant(state, "acme").db;
    db.collection::<mongodb::bson::Document>("extensions")
        .update_one(
            mongodb::bson::doc! { "_id": "200" },
            mongodb::bson::doc! { "$set": { "hot_desk": true } },
        )
        .await
        .unwrap();
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    for (function, body) in [
        ("desk_login", "tenant=acme&desk=200&user=100"),
        ("desk_logout", "tenant=acme&desk=200"),
    ] {
        let reply = call(&router, function, body, &writer).await;
        assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE, "{function}");
        assert_eq!(reply.error(), (None, ui_server::ASTERISK_DOWN.to_string()));
    }
}

// --- Avviso del cellulare e dialplan generato (giro di correzioni) ------------

/// `mobile_unreachable` (e la causa) dell'interno 100 e se il dialplan
/// generato fa squillare il suo cellulare (`tenant-acme-mob_100`).
async fn mobile_state(
    fixture: &Fixture,
    router: &axum::Router,
    cookie: &str,
) -> (bool, bool, bool) {
    let reply = call(router, "extension_get", "tenant=acme&number=100", cookie).await;
    let devices = &reply.json()["devices"];
    let dialplan =
        std::fs::read_to_string(fixture._config.0.join("extensions.conf")).unwrap_or_default();
    (
        devices["mobile_unreachable"].as_bool().unwrap(),
        devices["mobile_internal"].as_bool().unwrap(),
        dialplan.contains("tenant-acme-mob_100"),
    )
}

/// Review Focus 2: la pagina usa la stessa regola della generazione. Una
/// rotta con un trunk per IP non approvato è saltata dalla generazione e
/// non conta; il numero di un interno o di una coda non squilla mai.
#[tokio::test]
async fn mobile_warning_matches_the_generated_dialplan() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let context = tenant(state, "acme");
    create_trunk(
        state,
        &context,
        NewTrunk {
            name: "ufficio".to_string(),
            display_name: "Ufficio".to_string(),
            host: "10.0.0.5".to_string(),
            port: 5060,
            username: None,
            password: None,
            auth_mode: Some(yggdrasil_telephony::trunk::TrunkAuthMode::Ip),
            caller_id: None,
        },
    )
    .await
    .unwrap();
    create_outbound_route(
        state,
        &context,
        NewOutboundRoute {
            name: "via_ufficio".to_string(),
            priority: 5,
            pattern: "_0X.".to_string(),
            strip: 0,
            prepend: String::new(),
            trunk: "ufficio".to_string(),
            caller_id: None,
        },
    )
    .await
    .unwrap();
    add_extension(state, "100", "Reception").await;
    add_extension(state, "101", "Magazzino").await;
    yggdrasil_server::services::queues::create_queue(
        state,
        &context,
        yggdrasil_server::services::queues::NewQueue {
            number: "500".to_string(),
            display_name: "Assistenza".to_string(),
            strategy: yggdrasil_telephony::queue::QueueStrategy::RingAll,
            members: Vec::new(),
        },
    )
    .await
    .unwrap();
    let router = ui::router(state.clone());
    let reader = user_with(state, "lettore", vec![(Module::Extensions, Level::Lettura)]).await;

    // Solo la rotta del trunk non approvato: il cellulare non squilla.
    set_options(state, "100", options(None, Some("0331234567"), false)).await;
    assert_eq!(
        mobile_state(&fixture, &router, &reader).await,
        (true, false, false)
    );
    let html = page(&router, "/acme/admin/extensions/100", &reader)
        .await
        .body;
    assert!(html.contains("data-name=\"MobileWarning\""), "{html}");
    assert!(
        html.contains("nessuna rotta in uscita utilizzabile"),
        "{html}"
    );

    // Con una rotta utilizzabile squilla, e la pagina non avvisa.
    add_outbound_route(state, "nazionali", 10, "_0X.").await;
    assert_eq!(
        mobile_state(&fixture, &router, &reader).await,
        (false, false, true)
    );

    // Il numero di un interno o di una coda: mai.
    for internal in ["101", "500"] {
        set_options(state, "100", options(None, Some(internal), false)).await;
        assert_eq!(
            mobile_state(&fixture, &router, &reader).await,
            (true, true, false),
            "{internal}"
        );
        let html = page(&router, "/acme/admin/extensions/100", &reader)
            .await
            .body;
        assert!(
            html.contains("è il numero di un interno, di una coda"),
            "{html}"
        );
    }
}

/// R13: «può registrare audio» dal modulo dell'interno, solo con
/// `Extensions: Scrittura` e solo nel proprio tenant; un modulo che non porta
/// il campo non tocca il permesso.
#[tokio::test]
async fn the_recording_permission_needs_extensions_write_and_stays_in_the_tenant() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_extension(state, "100", "Reception").await;
    extension_service::create_extension(
        state,
        &tenant(state, "beta"),
        NewExtension {
            number: "100".to_string(),
            display_name: "Beta".to_string(),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reader = user_with(state, "lettore", vec![(Module::Extensions, Level::Lettura)]).await;
    let allowed = |slug: &'static str| {
        let context = tenant(state, slug);
        async move {
            yggdrasil_telephony::extension::find_extension(&context.db, "100")
                .await
                .unwrap()
                .unwrap()
                .can_record_sounds
        }
    };
    let save = |slug: &str, flag: &str| {
        format!(
            "tenant={slug}&number=100&display_name=Reception&outbound_caller_id=&class_of_service=&max_devices=1&mobile_number=&mobile_mode=together&mobile_delay=&hot_desk=false{flag}"
        )
    };

    let reply = call(
        &router,
        "extension_save",
        &save("acme", "&can_record_sounds=true"),
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    assert!(!allowed("acme").await);
    let reply = call(
        &router,
        "extension_save",
        &save("beta", "&can_record_sounds=true"),
        &writer,
    )
    .await;
    assert_ne!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!allowed("beta").await);

    let reply = call(
        &router,
        "extension_save",
        &save("acme", "&can_record_sounds=true"),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(allowed("acme").await);
    assert!(!allowed("beta").await, "l'altro tenant non cambia");
    let reply = call(&router, "extension_get", "tenant=acme&number=100", &reader).await;
    assert_eq!(reply.json()["devices"]["can_record_sounds"], true);

    let reply = call(&router, "extension_save", &save("acme", ""), &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(allowed("acme").await, "senza il campo il permesso resta");
    let reply = call(
        &router,
        "extension_save",
        &save("acme", "&can_record_sounds=forse"),
        &writer,
    )
    .await;
    assert_ne!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(allowed("acme").await);
    let reply = call(
        &router,
        "extension_save",
        &save("acme", "&can_record_sounds=false"),
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!allowed("acme").await);
}

/// Telefoni registrabili sotto i telefoni dell'inventario già assegnati:
/// 409 con il testo del limite (trovato dalla prova 16o: prima era un 500).
#[tokio::test]
async fn lowering_max_devices_below_the_assigned_phones_is_a_conflict() {
    let fx = fixture().await;
    let state = &fx.state;
    add_extension(state, "101", "Mario").await;
    let mut two = options(None, None, false);
    two.max_devices = 2;
    set_options(state, "101", two).await;
    let db = tenant(state, "acme").db;
    for mac in ["805ec0aa1601", "805ec0aa1602"] {
        create_phone(
            &db,
            &PhoneInput {
                mac: mac.to_string(),
                vendor: Vendor::Yealink,
                model: "T54W".to_string(),
                extension: Some("101".to_string()),
                transport: Transport::Udp,
                label: None,
                extra_lines: None,
                expansion_modules: None,
                overrides: None,
            },
        )
        .await
        .unwrap();
    }

    let error = extension_service::set_options(
        state,
        &tenant(state, "acme"),
        "101",
        options(None, None, false),
    )
    .await
    .unwrap_err();
    match &error {
        ServiceError::Conflict { field, message } => {
            assert_eq!(*field, "max_devices");
            assert_eq!(message, &full_message("101", 2, 1));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(error.into_response().status(), StatusCode::CONFLICT);
}
