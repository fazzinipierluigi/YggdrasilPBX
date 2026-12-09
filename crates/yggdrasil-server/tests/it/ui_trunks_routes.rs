//! Pagine e server function di trunk, rotte in uscita e rotte in entrata
//! (Fase 1, pezzo 2, Task 6): elenchi con soli i dati del tenant, stato del
//! trunk (registrazione da ARI o approvazione della piattaforma), password
//! del trunk mai mostrata (campo vuoto = invariata), richiesta di nuova
//! approvazione, host non disponibile senza nomi di altri tenant, rotte
//! salvabili su un trunk non approvato ma senza instradamento e con
//! l'avviso (Review Focus 4), riordino, opzioni di trunk e destinazioni solo
//! con il permesso sul modulo, nome `new` riservato, conferma di
//! eliminazione con le rotte che la bloccano.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::extensions::{NewExtension, create_extension};
use yggdrasil_server::services::routes::{
    NewInboundRoute, NewOutboundRoute, create_inbound_route, create_outbound_route,
};
use yggdrasil_server::services::trunks::{NewTrunk, create_trunk};
use yggdrasil_server::services::{ServiceError, platform_trunks};
use yggdrasil_server::{AppState, TenantContext, ui};
use yggdrasil_telephony::route::{Destination, DestinationKind};
use yggdrasil_telephony::trunk::TrunkAuthMode;
use yggdrasil_ui::server as ui_server;

struct Fixture {
    _mongo: common::TestMongo,
    _config: tempdir::Dir,
    state: AppState,
    /// Tiene aperto il canale delle chiamate attive.
    _calls: tokio::sync::watch::Sender<yggdrasil_ari::ActiveCalls>,
}

/// Cartella temporanea della configurazione generata, rimossa alla fine.
mod tempdir {
    pub struct Dir(pub std::path::PathBuf);

    impl Dir {
        pub fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "yggdrasil-ui-t6-{}-{}",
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

async fn fixture_with(
    ari: Option<yggdrasil_ari::AriClient>,
    calls: yggdrasil_ari::ActiveCalls,
) -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let config = tempdir::Dir::new();
    let (calls_tx, calls_rx) = tokio::sync::watch::channel(calls);
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: std::sync::Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: calls_rx,
        ari,
        hotdesk: Default::default(),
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
        _calls: calls_tx,
    }
}

async fn fixture() -> Fixture {
    fixture_with(None, yggdrasil_ari::ActiveCalls::Unavailable).await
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
            .header(header::HOST, "pbx.example.it")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

fn error_of(reply: &Reply) -> (Option<String>, String) {
    let value = reply.json();
    (
        value["field"].as_str().map(str::to_string),
        value["message"].as_str().unwrap_or_default().to_string(),
    )
}

/// Le pagine di gestione arrivano complete dal server (modalità `Async`).
fn assert_rendered_in_place(html: &str) {
    assert!(!html.contains("<template"), "{html}");
}

/// Pagina di modifica cablata: titolo "Modifica …", breadcrumb con la voce
/// figlia "Modifica", "Annulla" verso l'elenco e "Salva" che invia il
/// modulo `form`.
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

/// Password del trunk con registrazione dei test: non deve mai uscire.
const SECRET: &str = "SegretoTrunk42";

fn registration_trunk(name: &str, host: &str) -> NewTrunk {
    NewTrunk {
        name: name.to_string(),
        display_name: format!("Trunk {name}"),
        host: host.to_string(),
        port: 5060,
        username: Some("utente".to_string()),
        password: Some(SECRET.to_string()),
        auth_mode: None,
        caller_id: Some("+390212345678".to_string()),
    }
}

fn ip_trunk(name: &str, host: &str) -> NewTrunk {
    NewTrunk {
        name: name.to_string(),
        display_name: format!("Trunk {name}"),
        host: host.to_string(),
        port: 5060,
        username: None,
        password: None,
        auth_mode: Some(TrunkAuthMode::Ip),
        caller_id: None,
    }
}

async fn add_trunk(state: &AppState, slug: &str, trunk: NewTrunk) {
    create_trunk(state, &tenant(state, slug), trunk)
        .await
        .unwrap();
}

async fn add_outbound(state: &AppState, name: &str, priority: u32, pattern: &str, trunk: &str) {
    create_outbound_route(
        state,
        &tenant(state, "acme"),
        NewOutboundRoute {
            name: name.to_string(),
            priority,
            pattern: pattern.to_string(),
            strip: 0,
            prepend: String::new(),
            trunk: trunk.to_string(),
            caller_id: None,
        },
    )
    .await
    .unwrap();
}

async fn add_extension(state: &AppState, number: &str, name: &str) {
    create_extension(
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

async fn add_queue(state: &AppState, number: &str, name: &str) {
    yggdrasil_server::services::queues::create_queue(
        state,
        &tenant(state, "acme"),
        yggdrasil_server::services::queues::NewQueue {
            number: number.to_string(),
            display_name: name.to_string(),
            strategy: yggdrasil_telephony::queue::QueueStrategy::RingAll,
            members: Vec::new(),
        },
    )
    .await
    .unwrap();
}

async fn stored_password(state: &AppState, name: &str) -> String {
    yggdrasil_telephony::trunk::find_trunk(&tenant(state, "acme").db, name)
        .await
        .unwrap()
        .unwrap()
        .password
}

fn names(value: &serde_json::Value) -> Vec<String> {
    value["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_string())
        .collect()
}

fn dialplan(fixture: &Fixture) -> String {
    std::fs::read_to_string(fixture._config.0.join("extensions.conf")).unwrap_or_default()
}

#[tokio::test]
async fn trunk_pages_show_the_state_and_never_the_password() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_trunk(state, "acme", registration_trunk("sede", "sip.example.it")).await;
    add_trunk(state, "acme", ip_trunk("operatore", "203.0.113.10")).await;
    add_trunk(state, "acme", ip_trunk("scartato", "203.0.113.11")).await;
    platform_trunks::reject(
        state,
        "acme",
        "scartato",
        Some("Indirizzo non del provider".to_string()),
    )
    .await
    .unwrap();
    add_trunk(
        state,
        "beta",
        registration_trunk("trunk_beta", "sip.beta.it"),
    )
    .await;
    let router = ui::router(state.clone());

    let reader = user_with(state, "lettore", vec![(Module::Trunks, Level::Elenco)]).await;
    let reply = page(&router, "/acme/admin/trunks", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        "data-key=\"sede\"",
        "data-key=\"operatore\"",
        "data-key=\"scartato\"",
        "3 trunk",
        "sip.example.it:5060",
        "Con registrazione",
        "Per indirizzo IP",
        "In attesa di approvazione",
        "Rifiutato",
        // ARI assente: lo stato di registrazione non si legge.
        "Non disponibile",
        "Cerca per nome, host, autenticazione o stato",
        "+390212345678",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // Con solo `Elenco` il nome non porta al dettaglio ("Accesso negato").
    for absent in [
        "trunk_beta",
        SECRET,
        "href=\"/acme/admin/trunks/new\"",
        "href=\"/acme/admin/trunks/sede\"",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }

    let reply = call(&router, "trunks_list", "tenant=acme", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(names(&reply.json()), ["operatore", "scartato", "sede"]);
    assert!(!reply.body.contains(SECRET), "{}", reply.body);
    assert!(!reply.body.contains("password"), "{}", reply.body);
    // Isolamento: il cookie di acme non apre i trunk di beta.
    let reply = call(&router, "trunks_list", "tenant=beta", &reader).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);
    assert!(!reply.body.contains("trunk_beta"), "{}", reply.body);
    // `Elenco` non basta per il dettaglio.
    let reply = call(&router, "trunk_get", "tenant=acme&name=sede", &reader).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);

    let writer = user_with(state, "scrittore", vec![(Module::Trunks, Level::Scrittura)]).await;
    let reply = page(&router, "/acme/admin/trunks/sede", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert_rendered_in_place(html);
    assert_edit_page(
        html,
        "Modifica trunk sede",
        "trunk-form",
        "/acme/admin/trunks",
    );
    for expected in [
        ">Modifica trunk sede</h1>",
        "type=\"password\"",
        "Lascia vuoto per non cambiarla",
        "Password impostata",
        "value=\"utente\"",
        "value=\"sip.example.it\"",
        "Elimina trunk",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains(SECRET), "{html}");
    let reply = call(&router, "trunk_get", "tenant=acme&name=sede", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let value = reply.json();
    assert_eq!(value["password_set"], true);
    assert_eq!(value["username"], "utente");
    assert!(!reply.body.contains(SECRET), "{}", reply.body);
    // Un trunk di beta con lo stesso nome non esiste per acme.
    let reply = call(&router, "trunk_get", "tenant=acme&name=trunk_beta", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json(), serde_json::Value::Null);

    // Password vuota: quella salvata resta.
    let reply = call(
        &router,
        "trunk_update",
        "tenant=acme&name=sede&display_name=Sede+nuova&host=sip2.example.it&port=5070&auth_mode=registration&username=utente2&password=&caller_id=",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/trunks/sede?salvato=1")
    );
    assert_eq!(stored_password(state, "sede").await, SECRET);
    let reply = call(&router, "trunk_get", "tenant=acme&name=sede", &writer).await;
    let value = reply.json();
    assert_eq!(value["host"], "sip2.example.it");
    assert_eq!(value["port"], 5070);
    assert_eq!(value["username"], "utente2");
    assert_eq!(value["caller_id"], serde_json::Value::Null);
    // Una password nuova la sostituisce, e non torna nella risposta.
    let reply = call(
        &router,
        "trunk_update",
        "tenant=acme&name=sede&display_name=Sede&host=sip2.example.it&port=5070&auth_mode=registration&username=utente2&password=NuovaSegreta7&caller_id=",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains("NuovaSegreta7"), "{}", reply.body);
    assert_eq!(stored_password(state, "sede").await, "NuovaSegreta7");
    let reply = page(&router, "/acme/admin/trunks/sede?salvato=1", &writer).await;
    assert!(reply.body.contains("Modifiche salvate."), "{}", reply.body);
    assert!(!reply.body.contains("NuovaSegreta7"), "{}", reply.body);

    // Il valore inserito non torna mai nell'errore (messaggio fisso).
    let reply = call(
        &router,
        "trunk_update",
        "tenant=acme&name=sede&display_name=Sede&host=sip2.example.it&port=5070&auth_mode=registration&username=utente2&password=Segreta%3Bx&caller_id=",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert_eq!(
        error_of(&reply),
        (
            Some("password".to_string()),
            ui_server::INVALID_PASSWORD.to_string()
        )
    );
    assert!(!reply.body.contains("Segreta"), "{}", reply.body);
    let reply = call(
        &router,
        "trunk_update",
        "tenant=acme&name=sede&display_name=Sede&host=sip2.example.it&port=99999&auth_mode=registration&username=utente2&password=&caller_id=",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{}", reply.body);
    assert_eq!(
        error_of(&reply),
        (
            Some("port".to_string()),
            ui_server::INVALID_PORT.to_string()
        )
    );

    // Creazione: il nome `new` è riservato alla pagina di creazione.
    let reply = call(
        &router,
        "trunk_create",
        "tenant=acme&name=new&display_name=&host=sip.example.it&port=5060&auth_mode=registration&username=u&password=p&caller_id=",
        &writer,
    )
    .await;
    assert!(reply.status.is_client_error(), "{}", reply.body);
    assert_eq!(
        error_of(&reply),
        (
            Some("name".to_string()),
            ui_server::INVALID_NAME.to_string()
        )
    );
    // Con registrazione la password è obbligatoria.
    let reply = call(
        &router,
        "trunk_create",
        "tenant=acme&name=nuovo&display_name=&host=sip.example.it&port=5060&auth_mode=registration&username=u&password=&caller_id=",
        &writer,
    )
    .await;
    assert_eq!(
        error_of(&reply),
        (
            Some("password".to_string()),
            ui_server::INVALID_PASSWORD.to_string()
        )
    );
    let reply = call(
        &router,
        "trunk_create",
        "tenant=acme&name=nuovo&display_name=Nuovo&host=sip.nuovo.it&port=5060&auth_mode=registration&username=u&password=AltraSegreta9&caller_id=",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/trunks/nuovo?creato=1")
    );
    assert!(!reply.body.contains("AltraSegreta9"), "{}", reply.body);
    let reply = page(&router, "/acme/admin/trunks/nuovo?creato=1", &writer).await;
    assert!(reply.body.contains("Trunk creato."), "{}", reply.body);
    assert!(!reply.body.contains("AltraSegreta9"), "{}", reply.body);

    // Il nuovo trunk compare nella pagina, e nessuna password in elenco.
    let reply = page(&router, "/acme/admin/trunks", &writer).await;
    assert!(reply.body.contains("href=\"/acme/admin/trunks/new\""));
    for secret in [SECRET, "NuovaSegreta7", "AltraSegreta9"] {
        assert!(!reply.body.contains(secret), "{secret}: {}", reply.body);
    }
}

#[tokio::test]
async fn ip_trunks_explain_the_approval_and_ask_again_when_rejected() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![
            (Module::Trunks, Level::Scrittura),
            (Module::Routes, Level::Elenco),
        ],
    )
    .await;

    let reply = page(&router, "/acme/admin/trunks/new", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        "type=\"hidden\" name=\"auth_mode\" value=\"registration\"",
        "id=\"field-auth_mode-registration\"",
        "id=\"field-auth_mode-ip\"",
        "approvare",
        "form=\"trunk-form\"",
        "value=\"5060\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }

    let reply = call(
        &router,
        "trunk_create",
        "tenant=acme&name=operatore&display_name=Operatore&host=203.0.113.10&port=5060&auth_mode=ip&username=ignorato&password=ignorata&caller_id=",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(&router, "trunk_get", "tenant=acme&name=operatore", &writer).await;
    let value = reply.json();
    assert_eq!(value["status"], "Pending");
    assert_eq!(value["password_set"], false);
    let reply = page(&router, "/acme/admin/trunks/operatore?creato=1", &writer).await;
    let html = &reply.body;
    for expected in [
        "In attesa di approvazione",
        "La piattaforma deve approvare questo trunk",
        "data-name=\"ApprovalState\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("Richiedi di nuovo l'approvazione"), "{html}");
    // Non è rifiutato: la richiesta non si può fare.
    let reply = call(
        &router,
        "trunk_request_approval",
        "tenant=acme&name=operatore",
        &writer,
    )
    .await;
    assert!(reply.status.is_client_error(), "{}", reply.body);
    assert_eq!(
        error_of(&reply).1,
        ui_server::APPROVAL_NOT_REJECTED.to_string()
    );

    platform_trunks::reject(
        state,
        "acme",
        "operatore",
        Some("Host di un altro cliente".to_string()),
    )
    .await
    .unwrap();
    let reply = page(&router, "/acme/admin/trunks/operatore", &writer).await;
    let html = &reply.body;
    for expected in [
        "Rifiutato",
        "Host di un altro cliente",
        "Richiedi di nuovo l'approvazione",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let reply = call(
        &router,
        "trunk_request_approval",
        "tenant=acme&name=operatore",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/trunks/operatore?richiesta=1")
    );
    let reply = call(&router, "trunk_get", "tenant=acme&name=operatore", &writer).await;
    assert_eq!(reply.json()["status"], "Pending");
    assert_eq!(reply.json()["rejection_reason"], serde_json::Value::Null);

    // Host di un trunk IP approvato di beta: il messaggio non nomina beta.
    add_trunk(state, "beta", ip_trunk("trunk_beta", "203.0.113.50")).await;
    platform_trunks::approve(state, "beta", "trunk_beta")
        .await
        .unwrap();
    let reply = call(
        &router,
        "trunk_create",
        "tenant=acme&name=copia&display_name=&host=203.0.113.50&port=5060&auth_mode=registration&username=u&password=p&caller_id=",
        &writer,
    )
    .await;
    assert!(reply.status.is_client_error(), "{}", reply.body);
    assert_eq!(
        error_of(&reply),
        (
            Some("host".to_string()),
            ui_server::HOST_UNAVAILABLE.to_string()
        )
    );
    assert!(!reply.body.contains("beta"), "{}", reply.body);

    // Un reader con soli permessi sui trunk (senza `Scrittura`) non vede
    // né modulo né richiesta, e la richiesta gli è negata.
    let reader = user_with(state, "lettore", vec![(Module::Trunks, Level::Lettura)]).await;
    platform_trunks::reject(state, "acme", "operatore", None)
        .await
        .unwrap();
    let reply = page(&router, "/acme/admin/trunks/operatore", &reader).await;
    let html = &reply.body;
    assert!(html.contains("Rifiutato"), "{html}");
    assert!(
        html.contains("La piattaforma non ha indicato un motivo"),
        "{html}"
    );
    for absent in [
        "Richiedi di nuovo l'approvazione",
        "Elimina trunk",
        "data-name=\"EditPageHeader\"",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
    let reply = call(
        &router,
        "trunk_request_approval",
        "tenant=acme&name=operatore",
        &reader,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
}

/// Review Focus 4: una rotta che usa un trunk `ip` in attesa si salva, non
/// entra nel dialplan e la UI lo dice.
#[tokio::test]
async fn routes_on_unapproved_trunks_are_saved_warned_and_not_routed() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_trunk(state, "acme", registration_trunk("sede", "sip.example.it")).await;
    add_trunk(state, "acme", ip_trunk("operatore", "203.0.113.10")).await;
    add_extension(state, "100", "Reception").await;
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

    let reply = call(
        &router,
        "outbound_route_create",
        "tenant=acme&name=mobile&priority=20&pattern=_3X.&strip=0&prepend=%2B39&trunk=operatore&caller_id=",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/outbound-routes/mobile?creata=1")
    );
    let reply = call(
        &router,
        "outbound_route_create",
        "tenant=acme&name=nazionali&priority=10&pattern=_0X.&strip=0&prepend=&trunk=sede&caller_id=",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(
        &router,
        "inbound_route_create",
        "tenant=acme&name=diretto&trunk=operatore&did=any&destination_type=extension&destination_number=100",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // Nessun instradamento: la rotta del trunk in attesa non è nel dialplan.
    let generated = dialplan(&fixture);
    assert!(generated.contains("tenant-acme-out_10"), "{generated}");
    assert!(!generated.contains("tenant-acme-out_20"), "{generated}");
    assert!(
        !generated.contains("from-trunk-acme-operatore"),
        "{generated}"
    );

    let reply = page(&router, "/acme/admin/outbound-routes", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        "data-key=\"mobile\"",
        "data-key=\"nazionali\"",
        "data-name=\"TrunkWarning\"",
        "Il trunk operatore è in attesa di approvazione: la rotta non instrada chiamate.",
        "aggiunge +39",
        "nessuna modifica",
        "Prova un numero",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // Nell'ordine di valutazione: priorità 10 prima di 20.
    let first = html.find("data-key=\"nazionali\"").unwrap();
    let second = html.find("data-key=\"mobile\"").unwrap();
    assert!(first < second, "{html}");

    let reply = page(&router, "/acme/admin/outbound-routes/mobile", &writer).await;
    let html = &reply.body;
    assert_rendered_in_place(html);
    assert!(html.contains("data-name=\"TrunkWarning\""), "{html}");
    assert_edit_page(
        html,
        "Modifica rotta in uscita mobile",
        "outbound-route-form",
        "/acme/admin/outbound-routes",
    );
    for expected in [
        "data-name=\"RoutePreview\"",
        "data-name=\"SelectNativeRoot\"",
        "data-name=\"PatternHelp\"",
        "id=\"elimina\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let reply = page(&router, "/acme/admin/inbound-routes", &writer).await;
    let html = &reply.body;
    assert!(
        html.contains(
            "Il trunk operatore è in attesa di approvazione: la rotta non instrada chiamate."
        ),
        "{html}"
    );
    assert!(html.contains("Qualsiasi numero"), "{html}");

    // Lo stato del trunk riguarda il proprio tenant: l'avviso c'è anche
    // senza permesso sui trunk (solo lo stato, non le opzioni del select).
    let routes_only = user_with(state, "rotte", vec![(Module::Routes, Level::Scrittura)]).await;
    let reply = page(&router, "/acme/admin/outbound-routes", &routes_only).await;
    assert!(reply.body.contains("data-key=\"mobile\""), "{}", reply.body);
    assert!(
        reply.body.contains(
            "Il trunk operatore è in attesa di approvazione: la rotta non instrada chiamate."
        ),
        "{}",
        reply.body
    );
    let reply = page(&router, "/acme/admin/inbound-routes/diretto", &routes_only).await;
    assert!(
        reply.body.contains("data-name=\"TrunkWarning\""),
        "{}",
        reply.body
    );
    let reply = call(&router, "outbound_routes_list", "tenant=acme", &routes_only).await;
    let value = reply.json();
    assert_eq!(value["trunks_visible"], false);
    assert_eq!(value["rows"][1]["trunk_state"], "Pending");
    // Numeri di interni e code (precedenza nella prova di un numero) solo
    // con il permesso sul modulo.
    assert_eq!(value["extension_numbers"], serde_json::json!([]));
    let with_extensions = user_with(
        state,
        "rotte_interni",
        vec![
            (Module::Routes, Level::Elenco),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await;
    let reply = call(
        &router,
        "outbound_routes_list",
        "tenant=acme",
        &with_extensions,
    )
    .await;
    assert_eq!(
        reply.json()["extension_numbers"],
        serde_json::json!(["100"])
    );
    assert_eq!(reply.json()["queue_numbers"], serde_json::json!([]));
    let reply = call(&router, "inbound_routes_list", "tenant=acme", &routes_only).await;
    assert_eq!(reply.json()["rows"][0]["trunk_state"], "Pending");

    // Approvato dalla piattaforma: l'avviso sparisce e la rotta instrada.
    platform_trunks::approve(state, "acme", "operatore")
        .await
        .unwrap();
    let reply = page(&router, "/acme/admin/outbound-routes", &writer).await;
    assert!(
        !reply.body.contains("data-name=\"TrunkWarning\""),
        "{}",
        reply.body
    );
    assert!(dialplan(&fixture).contains("tenant-acme-out_20"));

    // Revocato: rifiutato, anche per chi ha solo le rotte.
    platform_trunks::revoke(state, "acme", "operatore")
        .await
        .unwrap();
    let reply = call(&router, "outbound_routes_list", "tenant=acme", &routes_only).await;
    assert_eq!(reply.json()["rows"][1]["trunk_state"], "Rejected");
    let reply = call(&router, "outbound_routes_list", "tenant=acme", &writer).await;
    let value = reply.json();
    assert_eq!(value["trunks_visible"], true);
    assert_eq!(value["rows"][1]["trunk_state"], "Rejected");
}

#[tokio::test]
async fn outbound_routes_reorder_and_offer_trunks_with_permission() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_trunk(state, "acme", registration_trunk("sede", "sip.example.it")).await;
    add_trunk(state, "acme", ip_trunk("operatore", "203.0.113.10")).await;
    add_trunk(
        state,
        "beta",
        registration_trunk("trunk_beta", "sip.beta.it"),
    )
    .await;
    add_outbound(state, "a", 10, "_1X.", "sede").await;
    add_outbound(state, "b", 20, "_2X.", "sede").await;
    add_outbound(state, "c", 30, "_3X.", "sede").await;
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

    let order = |reply: Reply| names(&reply.json());
    let reply = call(
        &router,
        "outbound_route_move",
        "tenant=acme&name=c&direction=up",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        order(call(&router, "outbound_routes_list", "tenant=acme", &writer).await),
        ["a", "c", "b"]
    );
    // Già in cima: nulla cambia.
    let reply = call(
        &router,
        "outbound_route_move",
        "tenant=acme&name=a&direction=up",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(
        &router,
        "outbound_route_move",
        "tenant=acme&name=a&direction=down",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        order(call(&router, "outbound_routes_list", "tenant=acme", &writer).await),
        ["c", "a", "b"]
    );
    let reply = call(
        &router,
        "outbound_route_move",
        "tenant=acme&name=a&direction=altrove",
        &writer,
    )
    .await;
    assert!(reply.status.is_client_error(), "{}", reply.body);

    let reply = page(&router, "/acme/admin/outbound-routes", &writer).await;
    let html = &reply.body;
    for expected in [
        "aria-label=\"Sposta a più in alto\"",
        "aria-label=\"Sposta a più in basso\"",
        "href=\"/acme/admin/outbound-routes/new\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }

    // Opzioni del modulo: i trunk (con il loro stato) solo con il permesso
    // sui trunk; la priorità proposta è dopo l'ultima.
    let reply = call(&router, "outbound_route_options", "tenant=acme", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let value = reply.json();
    assert_eq!(value["next_priority"], 40);
    let trunks: Vec<(String, String)> = value["trunks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|trunk| {
            (
                trunk["name"].as_str().unwrap().to_string(),
                trunk["state"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        trunks,
        [
            ("operatore".to_string(), "Pending".to_string()),
            ("sede".to_string(), "Active".to_string())
        ]
    );
    let reply = page(&router, "/acme/admin/outbound-routes/new", &writer).await;
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        "<select",
        "name=\"trunk\"",
        "value=\"operatore\"",
        "in attesa di approvazione",
        "Come si scrive un pattern",
        "Numero di prova",
        "value=\"40\"",
        ">Nuova rotta in uscita</h1>",
        "type=\"submit\" form=\"outbound-route-form\"",
        "data-name=\"SelectNativeRoot\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("trunk_beta"), "{html}");

    // Rotta il cui trunk non esiste più (dati scritti fuori dal dominio): in
    // modifica il trunk attuale resta scelto, segnato "(non esiste)".
    tenant(state, "acme")
        .db
        .collection::<yggdrasil_telephony::route::OutboundRoute>("outbound_routes")
        .insert_one(yggdrasil_telephony::route::OutboundRoute {
            name: "orfana".to_string(),
            priority: 1000,
            pattern: "_9X.".to_string(),
            strip: 0,
            prepend: String::new(),
            rules: Vec::new(),
            fallback: yggdrasil_telephony::route::TrunkGroup::single("fantasma"),
            caller_id: None,
            record: Default::default(),
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let reply = page(&router, "/acme/admin/outbound-routes/orfana", &writer).await;
    let html = &reply.body;
    assert!(
        html.contains("<option value=\"fantasma\" selected"),
        "{html}"
    );
    assert!(html.contains("fantasma (non esiste)"), "{html}");
    assert!(
        html.contains("Il trunk fantasma non esiste: la rotta non instrada chiamate."),
        "{html}"
    );
    tenant(state, "acme")
        .db
        .collection::<mongodb::bson::Document>("outbound_routes")
        .delete_one(mongodb::bson::doc! { "_id": "orfana" })
        .await
        .unwrap();

    let routes_only = user_with(state, "rotte", vec![(Module::Routes, Level::Scrittura)]).await;
    let reply = call(
        &router,
        "outbound_route_options",
        "tenant=acme",
        &routes_only,
    )
    .await;
    assert_eq!(reply.json()["trunks"], serde_json::Value::Null);
    let reply = page(&router, "/acme/admin/outbound-routes/new", &routes_only).await;
    assert!(
        reply.body.contains("Non hai accesso all'elenco dei trunk"),
        "{}",
        reply.body
    );
    assert!(
        !reply.body.contains("value=\"operatore\""),
        "{}",
        reply.body
    );

    // Errori accanto al campo, messaggi fissi.
    for (body, field, message) in [
        (
            "tenant=acme&name=new&priority=50&pattern=_0X.&strip=0&prepend=&trunk=sede&caller_id=",
            "name",
            ui_server::INVALID_NAME,
        ),
        (
            "tenant=acme&name=x&priority=50&pattern=_0X%3B&strip=0&prepend=&trunk=sede&caller_id=",
            "pattern",
            ui_server::INVALID_PATTERN,
        ),
        (
            "tenant=acme&name=x&priority=50&pattern=_0X.&strip=abc&prepend=&trunk=sede&caller_id=",
            "strip",
            ui_server::INVALID_STRIP,
        ),
        (
            "tenant=acme&name=x&priority=-1&pattern=_0X.&strip=0&prepend=&trunk=sede&caller_id=",
            "priority",
            ui_server::INVALID_PRIORITY,
        ),
        (
            "tenant=acme&name=x&priority=10&pattern=_0X.&strip=0&prepend=&trunk=sede&caller_id=",
            "priority",
            ui_server::DUPLICATE_PRIORITY,
        ),
        (
            "tenant=acme&name=x&priority=50&pattern=_0X.&strip=0&prepend=&trunk=trunk_beta&caller_id=",
            "trunk",
            ui_server::MISSING_TRUNK,
        ),
    ] {
        let reply = call(&router, "outbound_route_create", body, &writer).await;
        assert!(reply.status.is_client_error(), "{body}: {}", reply.body);
        assert_eq!(
            error_of(&reply),
            (Some(field.to_string()), message.to_string()),
            "{body}"
        );
    }

    // Modifica e isolamento.
    let reply = call(
        &router,
        "outbound_route_update",
        "tenant=acme&name=b&priority=25&pattern=_2XX&strip=1&prepend=0039&trunk=sede&caller_id=%2B3902",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(&router, "outbound_route_get", "tenant=acme&name=b", &writer).await;
    let value = reply.json();
    assert_eq!(value["route"]["pattern"], "_2XX");
    assert_eq!(value["route"]["prepend"], "0039");
    assert_eq!(value["position"], 3);
    assert_eq!(value["total"], 3);
    let reply = call(&router, "outbound_routes_list", "tenant=beta", &writer).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);

    // Eliminazione con redirect e avviso.
    let reply = call(
        &router,
        "outbound_route_delete",
        "tenant=acme&name=b",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/outbound-routes?eliminata=b")
    );
    let reply = page(&router, "/acme/admin/outbound-routes?eliminata=b", &writer).await;
    assert!(reply.body.contains("Rotta b eliminata."), "{}", reply.body);
}

#[tokio::test]
async fn inbound_routes_take_any_number_and_pick_destinations_with_permission() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_trunk(state, "acme", registration_trunk("sede", "sip.example.it")).await;
    add_extension(state, "100", "Reception").await;
    add_queue(state, "500", "Assistenza").await;
    let router = ui::router(state.clone());
    let full = user_with(
        state,
        "completo",
        vec![
            (Module::Routes, Level::Scrittura),
            (Module::Trunks, Level::Elenco),
            (Module::Extensions, Level::Lettura),
            (Module::Queues, Level::Lettura),
        ],
    )
    .await;
    let routes_only = user_with(state, "rotte", vec![(Module::Routes, Level::Scrittura)]).await;

    let reply = call(&router, "inbound_route_options", "tenant=acme", &full).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let value = reply.json();
    assert_eq!(value["trunks"][0]["name"], "sede");
    assert_eq!(value["extensions"][0]["number"], "100");
    assert_eq!(value["extensions"][0]["display_name"], "Reception");
    assert_eq!(value["queues"][0]["number"], "500");
    let reply = call(
        &router,
        "inbound_route_options",
        "tenant=acme",
        &routes_only,
    )
    .await;
    let value = reply.json();
    for list in ["trunks", "extensions", "queues"] {
        assert_eq!(value[list], serde_json::Value::Null, "{list}");
    }

    let reply = page(&router, "/acme/admin/inbound-routes/new", &full).await;
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        "Qualsiasi numero",
        "name=\"did\"",
        "name=\"destination_type\"",
        "name=\"destination_number\"",
        "100 · Reception",
        ">Nuova rotta in entrata</h1>",
        "type=\"submit\" form=\"inbound-route-form\"",
        "data-name=\"Switch\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let reply = page(&router, "/acme/admin/inbound-routes/new", &routes_only).await;
    assert!(!reply.body.contains("Reception"), "{}", reply.body);
    assert!(
        reply.body.contains("Non hai accesso all'elenco"),
        "{}",
        reply.body
    );

    let reply = call(
        &router,
        "inbound_route_create",
        "tenant=acme&name=centralino&trunk=sede&did=any&destination_type=queue&destination_number=500",
        &full,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/inbound-routes/centralino?creata=1")
    );
    for (body, field, message) in [
        (
            "tenant=acme&name=altro&trunk=sede&did=any&destination_type=extension&destination_number=100",
            "did",
            ui_server::DUPLICATE_DID,
        ),
        (
            "tenant=acme&name=altro&trunk=sede&did=02abc&destination_type=extension&destination_number=100",
            "did",
            ui_server::INVALID_DID,
        ),
        (
            "tenant=acme&name=altro&trunk=sede&did=0212&destination_type=extension&destination_number=999",
            "destination_number",
            ui_server::MISSING_DESTINATION,
        ),
        (
            "tenant=acme&name=altro&trunk=sede&did=0212&destination_type=fax&destination_number=100",
            "destination_type",
            ui_server::INVALID_DESTINATION_TYPE,
        ),
        (
            "tenant=acme&name=new&trunk=sede&did=0212&destination_type=extension&destination_number=100",
            "name",
            ui_server::INVALID_NAME,
        ),
        (
            "tenant=acme&name=centralino&trunk=sede&did=0213&destination_type=extension&destination_number=100",
            "name",
            ui_server::DUPLICATE_ROUTE,
        ),
    ] {
        let reply = call(&router, "inbound_route_create", body, &full).await;
        assert!(reply.status.is_client_error(), "{body}: {}", reply.body);
        assert_eq!(
            error_of(&reply),
            (Some(field.to_string()), message.to_string()),
            "{body}"
        );
    }

    let reply = page(&router, "/acme/admin/inbound-routes", &full).await;
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        "data-key=\"centralino\"",
        "Qualsiasi numero",
        "Coda 500",
        "href=\"/acme/admin/queues/500\"",
        "href=\"/acme/admin/inbound-routes/centralino\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // Senza permesso sulle code la destinazione non è un collegamento.
    let reply = page(&router, "/acme/admin/inbound-routes", &routes_only).await;
    assert!(reply.body.contains("Coda 500"), "{}", reply.body);
    assert!(
        !reply.body.contains("href=\"/acme/admin/queues/500\""),
        "{}",
        reply.body
    );

    let reply = call(
        &router,
        "inbound_route_update",
        "tenant=acme&name=centralino&trunk=sede&did=%2B390212345678&destination_type=extension&destination_number=100",
        &full,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = call(
        &router,
        "inbound_route_get",
        "tenant=acme&name=centralino",
        &full,
    )
    .await;
    let value = reply.json();
    assert_eq!(value["did"], "+390212345678");
    assert_eq!(value["destination_type"], "Extension");
    let reply = page(&router, "/acme/admin/inbound-routes/centralino", &full).await;
    let html = &reply.body;
    assert_rendered_in_place(html);
    assert_edit_page(
        html,
        "Modifica rotta in entrata centralino",
        "inbound-route-form",
        "/acme/admin/inbound-routes",
    );
    for expected in [
        "value=\"+390212345678\"",
        "Elimina rotta",
        "data-name=\"SelectNativeRoot\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let reply = call(
        &router,
        "inbound_route_get",
        "tenant=beta&name=centralino",
        &full,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);
    let reply = call(
        &router,
        "inbound_route_delete",
        "tenant=acme&name=centralino",
        &full,
    )
    .await;
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/inbound-routes?eliminata=centralino")
    );
}

#[tokio::test]
async fn trunk_deletion_lists_the_routes_of_both_directions() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_trunk(state, "acme", registration_trunk("sede", "sip.example.it")).await;
    add_trunk(state, "acme", registration_trunk("libero", "sip.libero.it")).await;
    add_extension(state, "100", "Reception").await;
    add_outbound(state, "uscita_sede", 10, "_0X.", "sede").await;
    create_inbound_route(
        state,
        &tenant(state, "acme"),
        NewInboundRoute {
            name: "entrata_sede".to_string(),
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
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![
            (Module::Trunks, Level::Scrittura),
            (Module::Routes, Level::Lettura),
        ],
    )
    .await;

    let reply = page(&router, "/acme/admin/trunks/sede", &writer).await;
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        "data-name=\"DeleteBlockers\"",
        "href=\"/acme/admin/outbound-routes/uscita_sede\"",
        "href=\"/acme/admin/inbound-routes/entrata_sede\"",
        "Non puoi eliminare il trunk",
        "data-name=\"TrunkUsage\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let reply = call(&router, "trunk_blockers", "tenant=acme&name=sede", &writer).await;
    let value = reply.json();
    assert_eq!(value["outbound"][0], "uscita_sede");
    assert_eq!(value["inbound"][0], "entrata_sede");
    let reply = call(&router, "trunk_delete", "tenant=acme&name=sede", &writer).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        error_of(&reply).1,
        "Il trunk è usato dalle rotte: entrata_sede, uscita_sede"
    );

    let reply = page(&router, "/acme/admin/trunks/libero", &writer).await;
    assert!(
        reply.body.contains("Eliminare il trunk libero?"),
        "{}",
        reply.body
    );
    let reply = call(&router, "trunk_delete", "tenant=acme&name=libero", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/trunks?eliminato=libero")
    );
    let reply = page(&router, "/acme/admin/trunks?eliminato=libero", &writer).await;
    assert!(
        reply.body.contains("Trunk libero eliminato."),
        "{}",
        reply.body
    );

    // Chi scrive con `Routes: Elenco` (senza `Lettura`) vede i nomi, senza
    // collegamento.
    let no_routes = user_with(
        state,
        "senza_rotte",
        vec![
            (Module::Trunks, Level::Scrittura),
            (Module::Routes, Level::Elenco),
        ],
    )
    .await;
    let reply = page(&router, "/acme/admin/trunks/sede", &no_routes).await;
    assert!(reply.body.contains("uscita_sede"), "{}", reply.body);
    assert!(
        !reply
            .body
            .contains("href=\"/acme/admin/outbound-routes/uscita_sede\""),
        "{}",
        reply.body
    );

    // Senza `Routes`: quante rotte bloccano, non quali (blocchi e messaggio).
    let no_module = user_with(
        state,
        "senza_modulo_rotte",
        vec![(Module::Trunks, Level::Scrittura)],
    )
    .await;
    let reply = page(&router, "/acme/admin/trunks/sede", &no_module).await;
    let html = &reply.body;
    assert!(html.contains("data-name=\"DeleteBlockers\""), "{html}");
    assert!(html.contains("2 rotte che non puoi vedere"), "{html}");
    for absent in ["uscita_sede", "entrata_sede"] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
    let reply = call(
        &router,
        "trunk_blockers",
        "tenant=acme&name=sede",
        &no_module,
    )
    .await;
    assert_eq!(
        reply.json(),
        serde_json::json!({"outbound": [], "inbound": [], "hidden_routes": 2})
    );
    let reply = call(&router, "trunk_delete", "tenant=acme&name=sede", &no_module).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        error_of(&reply),
        (
            None,
            "Il trunk è usato da 2 rotte che non puoi vedere".to_string()
        )
    );
}

/// Negli elenchi di trunk e rotte il nome porta al dettaglio solo con
/// `Lettura` sul modulo: con `Elenco` il dettaglio risponderebbe "Accesso
/// negato".
#[tokio::test]
async fn lists_link_to_details_only_with_read_permission() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_trunk(state, "acme", registration_trunk("sede", "sip.example.it")).await;
    add_extension(state, "100", "Reception").await;
    add_outbound(state, "uscita_sede", 10, "_0X.", "sede").await;
    create_inbound_route(
        state,
        &tenant(state, "acme"),
        NewInboundRoute {
            name: "entrata_sede".to_string(),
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
    let router = ui::router(state.clone());
    let lister = user_with(
        state,
        "elenco",
        vec![
            (Module::Trunks, Level::Elenco),
            (Module::Routes, Level::Elenco),
        ],
    )
    .await;
    let reader = user_with(
        state,
        "lettura",
        vec![
            (Module::Trunks, Level::Lettura),
            (Module::Routes, Level::Lettura),
        ],
    )
    .await;
    for (uri, link) in [
        ("/acme/admin/trunks", "href=\"/acme/admin/trunks/sede\""),
        (
            "/acme/admin/outbound-routes",
            "href=\"/acme/admin/outbound-routes/uscita_sede\"",
        ),
        (
            "/acme/admin/inbound-routes",
            "href=\"/acme/admin/inbound-routes/entrata_sede\"",
        ),
    ] {
        let reply = page(&router, uri, &lister).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}: {}", reply.body);
        assert!(!reply.body.contains(link), "{uri}: {}", reply.body);
        let reply = page(&router, uri, &reader).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}: {}", reply.body);
        assert!(reply.body.contains(link), "{uri}: {}", reply.body);
    }
}

#[tokio::test]
async fn route_readers_see_details_without_edit_controls() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_trunk(state, "acme", registration_trunk("sede", "sip.example.it")).await;
    add_outbound(state, "mobile", 10, "_3X.", "sede").await;
    let router = ui::router(state.clone());
    let reader = user_with(state, "lettore", vec![(Module::Routes, Level::Lettura)]).await;

    let reply = page(&router, "/acme/admin/outbound-routes/mobile", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    for expected in [">Rotta in uscita mobile</h1>", "_3X.", "Numero di prova"] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    for absent in ["Salva modifiche", "Elimina rotta", "Sposta mobile"] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
    let reply = page(&router, "/acme/admin/outbound-routes", &reader).await;
    assert!(!reply.body.contains("Sposta mobile"), "{}", reply.body);
    for (function, body) in [
        (
            "outbound_route_move",
            "tenant=acme&name=mobile&direction=up",
        ),
        ("outbound_route_delete", "tenant=acme&name=mobile"),
        ("outbound_route_options", "tenant=acme"),
        (
            "outbound_route_create",
            "tenant=acme&name=x&priority=50&pattern=_0X.&strip=0&prepend=&trunk=sede&caller_id=",
        ),
    ] {
        let reply = call(&router, function, body, &reader).await;
        assert_eq!(
            reply.status,
            StatusCode::FORBIDDEN,
            "{function}: {}",
            reply.body
        );
    }
    // Rotta inesistente: la pagina risponde con la spiegazione.
    let reply = page(&router, "/acme/admin/outbound-routes/sparita", &reader).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("Rotta inesistente"), "{}", reply.body);
}

#[tokio::test]
async fn the_name_new_is_reserved_for_trunks_and_routes() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let context = tenant(state, "acme");
    let result = create_trunk(state, &context, registration_trunk("new", "sip.example.it")).await;
    assert!(
        matches!(result, Err(ServiceError::Malformed { field: "name", .. })),
        "{result:?}"
    );
    add_trunk(state, "acme", registration_trunk("sede", "sip.example.it")).await;
    add_extension(state, "100", "Reception").await;
    let result = create_outbound_route(
        state,
        &context,
        NewOutboundRoute {
            name: "new".to_string(),
            priority: 1,
            pattern: "_X.".to_string(),
            strip: 0,
            prepend: String::new(),
            trunk: "sede".to_string(),
            caller_id: None,
        },
    )
    .await;
    assert!(
        matches!(result, Err(ServiceError::Invalid { field: "name", .. })),
        "{result:?}"
    );
    let result = create_inbound_route(
        state,
        &context,
        NewInboundRoute {
            name: "new".to_string(),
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
    .await;
    assert!(
        matches!(result, Err(ServiceError::Invalid { field: "name", .. })),
        "{result:?}"
    );
    // Il dominio lo rifiuta anche senza lo strato di servizio.
    let result = yggdrasil_telephony::trunk::create_trunk(
        &context.db,
        "new",
        "",
        "sip.example.it",
        5060,
        "u",
        "p",
    )
    .await;
    assert!(
        matches!(
            result,
            Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
        ),
        "{result:?}"
    );
}

/// `NewTrunk` e `TrunkChanges` (strato di servizio) oscurano la password in
/// `Debug`, come `TrunkInput` della UI.
#[test]
fn the_trunk_password_is_hidden_in_debug_of_the_service_inputs() {
    let debug = format!("{:?}", registration_trunk("sede", "sip.example.it"));
    assert!(!debug.contains(SECRET), "{debug}");
    assert!(debug.contains("utente"), "{debug}");
    let changes = yggdrasil_server::services::trunks::TrunkChanges {
        display_name: "Sede".to_string(),
        host: "sip.example.it".to_string(),
        port: 5060,
        username: Some("utente".to_string()),
        password: Some(SECRET.to_string()),
        auth_mode: None,
        caller_id: None,
    };
    let debug = format!("{changes:?}");
    assert!(!debug.contains(SECRET), "{debug}");
    assert!(debug.contains("utente"), "{debug}");
}

/// Rotta in entrata la cui destinazione non esiste più (dati scritti fuori
/// dal dominio): in modifica il numero attuale resta scelto, segnato
/// "(non esiste)" come il trunk mancante di una rotta in uscita.
#[tokio::test]
async fn a_missing_destination_is_marked_like_a_missing_trunk() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_trunk(state, "acme", registration_trunk("sede", "sip.example.it")).await;
    add_extension(state, "100", "Reception").await;
    tenant(state, "acme")
        .db
        .collection::<yggdrasil_telephony::route::InboundRoute>(
            yggdrasil_telephony::route::INBOUND_ROUTES_COLLECTION,
        )
        .insert_one(yggdrasil_telephony::route::InboundRoute {
            name: "orfana".to_string(),
            trunk: "sede".to_string(),
            did: "0212".to_string(),
            destination: Destination {
                kind: DestinationKind::Extension,
                number: "102".to_string(),
                priority: None,
                greeting: None,
            },
            rules: Vec::new(),
            external_class: None,
            record: Default::default(),
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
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
    let reply = page(&router, "/acme/admin/inbound-routes/orfana", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert!(html.contains("<option value=\"102\" selected"), "{html}");
    assert!(html.contains("102 (non esiste)"), "{html}");
    assert!(!html.contains("102 · non esiste"), "{html}");
    assert!(html.contains("100 · Reception"), "{html}");
}

/// Trasporto e cifratura del trunk nel modulo (Fase 3, pezzo 4): Select
/// «Trasporto», scelta «Cifratura» con la nota a TLS spento, i rifiuti con
/// i testi fissi e i valori letti dal dettaglio.
#[tokio::test]
async fn trunk_transport_and_encryption_follow_the_platform_switch() {
    use yggdrasil_ui::security as texts;

    let fixture = fixture().await;
    let state = &fixture.state;
    let router = ui::router(state.clone());
    let writer = user_with(state, "scrittore", vec![(Module::Trunks, Level::Scrittura)]).await;

    let reply = page(&router, "/acme/admin/trunks/new", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for expected in [
        texts::TRUNK_TRANSPORT_LABEL,
        "name=\"transport\"",
        "data-name=\"EncryptionChoice\"",
        texts::ENCRYPTION_LABEL,
        "data-name=\"TransportOffNote\"",
        "Il SIP cifrato non è attivo sulla piattaforma",
    ] {
        assert!(reply.body.contains(expected), "{expected}: {}", reply.body);
    }
    for (value, label) in texts::TRUNK_TRANSPORTS {
        assert!(reply.body.contains(value), "{value}");
        assert!(reply.body.contains(label), "{label}");
    }

    // TLS spento: trasporto TLS e cifratura rifiutati con i testi fissi.
    let reply = call(
        &router,
        "trunk_create",
        "tenant=acme&name=cifrato&display_name=&host=sip.example.it&port=5061&auth_mode=registration&username=u&password=p&caller_id=&transport=tls&encryption=preferita",
        &writer,
    )
    .await;
    assert!(reply.status.is_client_error(), "{}", reply.body);
    assert_eq!(error_of(&reply).1, texts::ENCRYPTION_OFF, "{}", reply.body);
    let reply = call(
        &router,
        "trunk_create",
        "tenant=acme&name=strano&display_name=&host=sip.example.it&port=5060&auth_mode=registration&username=u&password=p&caller_id=&transport=carrier",
        &writer,
    )
    .await;
    assert_eq!(
        error_of(&reply),
        (
            Some("transport".to_string()),
            texts::INVALID_TRUNK_TRANSPORT.to_string()
        )
    );
    let reply = call(
        &router,
        "trunk_create",
        "tenant=acme&name=udpcifrato&display_name=&host=sip.example.it&port=5060&auth_mode=registration&username=u&password=p&caller_id=&transport=udp&encryption=obbligatoria",
        &writer,
    )
    .await;
    assert!(reply.status.is_client_error(), "{}", reply.body);

    // Il trunk in chiaro porta i valori nel dettaglio e nella pagina.
    let reply = call(
        &router,
        "trunk_create",
        "tenant=acme&name=chiaro&display_name=&host=sip.example.it&port=5060&auth_mode=registration&username=u&password=p&caller_id=&transport=udp&encryption=nessuna",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let value = call(&router, "trunk_get", "tenant=acme&name=chiaro", &writer)
        .await
        .json();
    assert_eq!(value["transport"], "udp");
    assert_eq!(value["encryption"], "nessuna");
    let reply = page(&router, "/acme/admin/trunks/chiaro", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains(texts::TRUNK_TRANSPORT_LABEL),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains(&texts::encryption_label("nessuna")),
        "{}",
        reply.body
    );
}
