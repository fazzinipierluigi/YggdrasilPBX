//! Pagine e server function di interni e code (Fase 1, pezzo 2, Task 5):
//! elenchi con soli i dati del tenant, stato di registrazione e chiamate da
//! ARI (o "non disponibile"), credenziali SIP solo nelle risposte di
//! creazione e rigenerazione, errori accanto al campo, conferma di
//! eliminazione con le rotte che la bloccano, controlli di modifica solo con
//! `Scrittura`, multi-selezione dei membri delle code.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use tokio::net::TcpListener;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::extensions::{NewExtension, create_extension};
use yggdrasil_server::services::routes::{NewInboundRoute, create_inbound_route};
use yggdrasil_server::services::trunks::{NewTrunk, create_trunk};
use yggdrasil_server::{AppState, TenantContext, ui};
use yggdrasil_telephony::route::{Destination, DestinationKind};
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
                "yggdrasil-ui-t5-{}-{}",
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
            .header(header::HOST, "pbx.example.it:8443")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

fn extension(number: &str, name: &str) -> NewExtension {
    NewExtension {
        number: number.to_string(),
        display_name: name.to_string(),
        outbound_caller_id: None,
    }
}

async fn add_extension(state: &AppState, slug: &str, number: &str, name: &str) -> String {
    create_extension(state, &tenant(state, slug), extension(number, name))
        .await
        .unwrap()
        .sip_password
}

/// Trunk `sede` e una rotta in entrata `name` verso `destination`.
async fn add_inbound_route(state: &AppState, name: &str, did: &str, destination: Destination) {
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
    create_inbound_route(
        state,
        &context,
        NewInboundRoute {
            name: name.to_string(),
            trunk: "sede".to_string(),
            did: did.to_string(),
            destination,
            external_class: None,
        },
    )
    .await
    .unwrap();
}

fn error_of(reply: &Reply) -> (Option<String>, String) {
    let value = reply.json();
    (
        value["field"].as_str().map(str::to_string),
        value["message"].as_str().unwrap_or_default().to_string(),
    )
}

/// Un'intestazione di colonna (`<th …>` di una tabella o `role="columnheader"`
/// della Data Grid) con `aria-sort="{value}"` (sull'intestazione, non sul
/// link).
fn regex_like_th(html: &str, value: &str) -> bool {
    html.split('<').skip(1).any(|tag| {
        tag.split('>').next().is_some_and(|attributes| {
            (attributes.starts_with("th ") || attributes.contains("role=\"columnheader\""))
                && attributes.contains(&format!("aria-sort=\"{value}\""))
        })
    })
}

/// Le pagine di gestione arrivano complete dal server (modalità `Async`):
/// nessun frammento in `<template>` da sostituire nel client, dove gli id e
/// gli script dei dialoghi non funzionerebbero.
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

#[tokio::test]
async fn extension_list_shows_only_the_tenant_and_marks_unavailable_states() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_extension(state, "acme", "100", "Reception").await;
    add_extension(state, "acme", "101", "Magazzino").await;
    add_extension(state, "beta", "200", "Segreteria Beta").await;
    let router = ui::router(state.clone());

    let reader = user_with(state, "lettore", vec![(Module::Extensions, Level::Elenco)]).await;
    let reply = page(&router, "/acme/admin/extensions", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        "data-key=\"100\"",
        "Reception",
        "data-key=\"101\"",
        "Magazzino",
        "2 interni",
        // ARI assente: lo stato non si legge, la pagina risponde comunque.
        "Stato di registrazione non disponibile",
        "Non disponibile",
        "Cerca per numero, nome o CallerID",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // Con solo `Elenco` il dettaglio risponderebbe "Accesso negato": il
    // numero non è un collegamento.
    for absent in [
        "Segreteria Beta",
        "data-key=\"200\"",
        "href=\"/acme/admin/extensions/100\"",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
    // Senza `Scrittura` niente "Nuovo interno"; senza permesso sulle
    // chiamate attive niente colonna delle chiamate.
    assert!(
        !html.contains("href=\"/acme/admin/extensions/new\""),
        "{html}"
    );
    assert!(!html.contains("Chiamate in corso"), "{html}");

    // La ricerca dell'URL (anche senza JavaScript) filtra sul server.
    let reply = page(&router, "/acme/admin/extensions?q=magaz", &reader).await;
    assert!(reply.body.contains("data-key=\"101\""), "{}", reply.body);
    assert!(!reply.body.contains("data-key=\"100\""), "{}", reply.body);
    assert!(reply.body.contains("1 di 2 interni"), "{}", reply.body);
    // Senza JavaScript la ricerca e "Cancella la ricerca" conservano
    // l'ordine; `aria-sort` sta sull'intestazione di colonna.
    let reply = page(
        &router,
        "/acme/admin/extensions?q=zzz&ordine=nome-desc",
        &reader,
    )
    .await;
    let html = &reply.body;
    assert!(
        html.contains("name=\"ordine\" value=\"nome-desc\""),
        "{html}"
    );
    assert!(html.contains("href=\"?ordine=nome-desc\""), "{html}");
    let header = regex_like_th(html, "descending");
    assert!(header, "{html}");

    let reply = call(&router, "extensions_list", "tenant=acme", &reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let value = reply.json();
    let numbers: Vec<&str> = value["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["number"].as_str().unwrap())
        .collect();
    assert_eq!(numbers, ["100", "101"]);
    assert_eq!(value["registration_available"], false);
    assert_eq!(value["calls"], "Hidden");
    assert!(!reply.body.contains("sip_password"), "{}", reply.body);

    // Isolamento: il cookie di acme non apre i dati di beta.
    let reply = call(&router, "extensions_list", "tenant=beta", &reader).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);
    assert!(!reply.body.contains("Segreteria"), "{}", reply.body);
    let reply = call(&router, "extension_get", "tenant=acme&number=200", &reader).await;
    // `Elenco` non basta per il dettaglio.
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);

    let writer = user_with(
        state,
        "scrittore",
        vec![
            (Module::Extensions, Level::Scrittura),
            (Module::ActiveCalls, Level::Elenco),
        ],
    )
    .await;
    let reply = page(&router, "/acme/admin/extensions", &writer).await;
    let html = &reply.body;
    assert!(
        html.contains("href=\"/acme/admin/extensions/new\""),
        "{html}"
    );
    assert!(html.contains("Chiamate in corso non disponibili"), "{html}");
    // Un interno di beta con lo stesso numero non esiste per acme.
    let reply = call(&router, "extension_get", "tenant=acme&number=200", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json(), serde_json::Value::Null);
}

#[tokio::test]
async fn empty_list_explains_and_offers_the_first_extension() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let reply = page(&router, "/acme/admin/extensions", &writer).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("Nessun interno"), "{}", reply.body);
    assert!(
        reply.body.contains("Crea il primo interno"),
        "{}",
        reply.body
    );
    assert!(
        reply
            .body
            .matches("href=\"/acme/admin/extensions/new\"")
            .count()
            >= 2,
        "{}",
        reply.body
    );

    let queues = user_with(state, "code", vec![(Module::Queues, Level::Elenco)]).await;
    let reply = page(&router, "/acme/admin/queues", &queues).await;
    assert!(reply.body.contains("Nessuna coda"), "{}", reply.body);
    assert!(
        reply.body.contains("Chiedi a un amministratore"),
        "{}",
        reply.body
    );
}

async fn fake_ari(body: serde_json::Value) -> String {
    let app = axum::Router::new().route(
        "/ari/endpoints/PJSIP",
        axum::routing::get(move || {
            let body = body.clone();
            async move { axum::Json(body) }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/ari")
}

fn endpoint(resource: &str, state: &str) -> serde_json::Value {
    serde_json::json!({
        "technology": "PJSIP", "resource": resource, "state": state, "channel_ids": []
    })
}

fn active_call(name: &str, endpoint: &str) -> yggdrasil_ari::ActiveCall {
    yggdrasil_ari::ActiveCall {
        channel_id: format!("id-{name}"),
        name: name.to_string(),
        endpoint: endpoint.to_string(),
        caller: "100".to_string(),
        connected: "0212345678".to_string(),
        state: "Up".to_string(),
        since_unix: 1_760_000_000,
    }
}

#[tokio::test]
async fn registration_and_calls_come_from_asterisk_for_the_tenant_only() {
    let url = fake_ari(serde_json::json!([
        endpoint("acme-100", "online"),
        endpoint("acme-101", "offline"),
        endpoint("beta-102", "online"),
        endpoint("acme-sud-102", "online"),
    ]))
    .await;
    let calls = yggdrasil_ari::ActiveCalls::Known(vec![
        active_call("PJSIP/acme-100-00000001", "acme-100"),
        active_call("PJSIP/beta-101-00000002", "beta-101"),
        active_call("PJSIP/acme-sud-102-00000003", "acme-sud-102"),
    ]);
    let fixture = fixture_with(Some(yggdrasil_ari::AriClient::new(url, "u", "p")), calls).await;
    let state = &fixture.state;
    for (number, name) in [
        ("100", "Reception"),
        ("101", "Magazzino"),
        ("102", "Ufficio"),
    ] {
        add_extension(state, "acme", number, name).await;
    }
    let router = ui::router(state.clone());
    let user = user_with(
        state,
        "centralino",
        vec![
            (Module::Extensions, Level::Lettura),
            (Module::ActiveCalls, Level::Elenco),
        ],
    )
    .await;

    let reply = call(&router, "extensions_list", "tenant=acme", &user).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let value = reply.json();
    assert_eq!(value["registration_available"], true);
    assert_eq!(value["calls"], "Known");
    let rows = value["rows"].as_array().unwrap();
    let state_of = |number: &str| {
        let row = rows.iter().find(|row| row["number"] == number).unwrap();
        (
            row["registration"].as_str().unwrap().to_string(),
            row["active_calls"].as_u64(),
        )
    };
    assert_eq!(state_of("100"), ("Registered".to_string(), Some(1)));
    assert_eq!(state_of("101"), ("NotRegistered".to_string(), Some(0)));
    // `beta-102` e `acme-sud-102` sono di altri tenant.
    assert_eq!(state_of("102"), ("Unknown".to_string(), Some(0)));

    let reply = page(&router, "/acme/admin/extensions", &user).await;
    let html = &reply.body;
    assert!(html.contains("1 registrato su 3"), "{html}");
    assert!(html.contains(">Registrato<"), "{html}");
    assert!(html.contains(">Non registrato<"), "{html}");
    assert!(html.contains("Chiamate in corso"), "{html}");

    let reply = page(&router, "/acme/admin/extensions/100", &user).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains(">Registrato<"), "{}", reply.body);
    assert!(
        reply.body.contains("data-name=\"ActiveCalls\">1<"),
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn sip_password_appears_only_in_create_and_regenerate_responses() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;

    // La pagina di creazione non contiene credenziali e il pulsante è
    // disabilitato fino all'idratazione.
    let reply = page(&router, "/acme/admin/extensions/new", &writer).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("name=\"number\""), "{}", reply.body);
    assert!(
        reply.body.contains("verrà mostrata una sola volta"),
        "{}",
        reply.body
    );
    assert!(
        !reply.body.contains("data-name=\"SipCredentials\""),
        "{}",
        reply.body
    );

    let reply = call(
        &router,
        "extension_create",
        "tenant=acme&number=100&display_name=Reception&outbound_caller_id=%2B390212345678",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let created = reply.json();
    let password = created["sip_password"].as_str().unwrap().to_string();
    assert!(password.len() >= 16, "{password}");
    assert_eq!(created["sip_username"], "acme-100");
    assert_eq!(created["sip_server"], "pbx.example.it");
    assert_eq!(created["sip_port"], 5060);

    let regenerated = call(
        &router,
        "extension_regenerate_password",
        "tenant=acme&number=100",
        &writer,
    )
    .await;
    assert_eq!(regenerated.status, StatusCode::OK, "{}", regenerated.body);
    let new_password = regenerated.json()["sip_password"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(new_password, password);

    for (label, reply) in [
        (
            "elenco",
            page(&router, "/acme/admin/extensions", &writer).await,
        ),
        (
            "dettaglio",
            page(&router, "/acme/admin/extensions/100", &writer).await,
        ),
        (
            "nuovo",
            page(&router, "/acme/admin/extensions/new", &writer).await,
        ),
        (
            "dati elenco",
            call(&router, "extensions_list", "tenant=acme", &writer).await,
        ),
        (
            "dati dettaglio",
            call(&router, "extension_get", "tenant=acme&number=100", &writer).await,
        ),
    ] {
        assert_eq!(reply.status, StatusCode::OK, "{label}: {}", reply.body);
        for secret in [&password, &new_password] {
            assert!(
                !reply.body.contains(secret.as_str()),
                "{label}: {}",
                reply.body
            );
        }
        assert!(
            !reply.body.contains("sip_password"),
            "{label}: {}",
            reply.body
        );
    }
    // Il dettaglio dice che la password non si rilegge e offre la
    // rigenerazione con conferma.
    let reply = page(&router, "/acme/admin/extensions/100", &writer).await;
    let html = &reply.body;
    assert_rendered_in_place(html);
    assert_edit_page(
        html,
        "Modifica interno 100",
        "extension-form",
        "/acme/admin/extensions",
    );
    for expected in [
        "Non visualizzabile",
        "Rigenera password SIP",
        "Rigenerare la password SIP dell'interno 100?",
        "acme-100",
        "pbx.example.it",
        "value=\"Reception\"",
        "value=\"+390212345678\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
}

#[tokio::test]
async fn form_errors_name_the_field_with_fixed_messages() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_extension(state, "acme", "100", "Reception").await;
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![
            (Module::Extensions, Level::Scrittura),
            (Module::Queues, Level::Scrittura),
        ],
    )
    .await;

    for (function, body, status, field, message) in [
        (
            "extension_create",
            "tenant=acme&number=100&display_name=Doppio&outbound_caller_id=",
            StatusCode::CONFLICT,
            "number",
            ui_server::DUPLICATE_EXTENSION,
        ),
        (
            "extension_create",
            "tenant=acme&number=1+0&display_name=Spazio&outbound_caller_id=",
            StatusCode::BAD_REQUEST,
            "number",
            ui_server::INVALID_NUMBER,
        ),
        (
            "extension_create",
            "tenant=acme&number=101&display_name=X&outbound_caller_id=abc",
            StatusCode::UNPROCESSABLE_ENTITY,
            "outbound_caller_id",
            ui_server::INVALID_CALLER_ID,
        ),
        (
            "extension_update",
            "tenant=acme&number=100&display_name=X&outbound_caller_id=abc",
            StatusCode::UNPROCESSABLE_ENTITY,
            "outbound_caller_id",
            ui_server::INVALID_CALLER_ID,
        ),
        (
            "queue_create",
            "tenant=acme&number=100&display_name=Coda&strategy=ring_all&members=",
            StatusCode::CONFLICT,
            "number",
            ui_server::DUPLICATE_QUEUE,
        ),
        (
            "queue_create",
            "tenant=acme&number=500&display_name=Coda&strategy=a_turno&members=",
            StatusCode::BAD_REQUEST,
            "strategy",
            ui_server::INVALID_STRATEGY,
        ),
        (
            "queue_create",
            "tenant=acme&number=500&display_name=Coda&strategy=ring_all&members=100%2C1+0",
            StatusCode::BAD_REQUEST,
            "members",
            ui_server::INVALID_MEMBERS,
        ),
    ] {
        let reply = call(&router, function, body, &writer).await;
        assert_eq!(reply.status, status, "{function} {body}: {}", reply.body);
        assert_eq!(
            error_of(&reply),
            (Some(field.to_string()), message.to_string()),
            "{function} {body}"
        );
        // Mai il valore inserito nel messaggio.
        assert!(!reply.body.contains("abc"), "{}", reply.body);
    }

    let reply = call(
        &router,
        "extension_update",
        "tenant=acme&number=999&display_name=X&outbound_caller_id=",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.body);
    assert_eq!(error_of(&reply), (None, ui_server::NOT_FOUND.to_string()));
}

#[tokio::test]
async fn deletion_confirms_and_lists_the_blocking_routes() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_extension(state, "acme", "100", "Reception").await;
    add_extension(state, "acme", "101", "Magazzino").await;
    add_inbound_route(
        state,
        "entrata_sede",
        "any",
        Destination {
            kind: DestinationKind::Extension,
            number: "100".to_string(),
            priority: None,
            greeting: None,
        },
    )
    .await;
    // 101 è membro di una coda: l'eliminazione non è bloccata ma avvisa.
    yggdrasil_server::services::queues::create_queue(
        state,
        &tenant(state, "acme"),
        yggdrasil_server::services::queues::NewQueue {
            number: "500".to_string(),
            display_name: "Assistenza".to_string(),
            strategy: yggdrasil_telephony::queue::QueueStrategy::RingAll,
            members: vec!["101".to_string()],
        },
    )
    .await
    .unwrap();
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![
            (Module::Extensions, Level::Scrittura),
            (Module::Routes, Level::Lettura),
            (Module::Queues, Level::Elenco),
        ],
    )
    .await;
    // Senza `Routes` né `Queues`: i blocchi e il messaggio dicono quante
    // rotte e code, non quali.
    let no_modules = user_with(
        state,
        "senza_moduli",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;

    let reply = page(&router, "/acme/admin/extensions/100", &writer).await;
    let html = &reply.body;
    assert_rendered_in_place(html);
    assert!(html.contains("data-name=\"DeleteBlockers\""), "{html}");
    assert!(
        html.contains("href=\"/acme/admin/inbound-routes/entrata_sede\""),
        "{html}"
    );
    assert!(html.contains("Non puoi eliminare l'interno"), "{html}");
    assert!(!html.contains("È membro delle code"), "{html}");

    // Con `Routes: Elenco` (senza `Lettura`) il nome della rotta resta, il
    // collegamento no.
    let no_routes = user_with(
        state,
        "senza_rotte",
        vec![
            (Module::Extensions, Level::Scrittura),
            (Module::Routes, Level::Elenco),
        ],
    )
    .await;
    let reply = page(&router, "/acme/admin/extensions/100", &no_routes).await;
    assert!(reply.body.contains("entrata_sede"), "{}", reply.body);
    assert!(
        !reply
            .body
            .contains("href=\"/acme/admin/inbound-routes/entrata_sede\""),
        "{}",
        reply.body
    );
    let reply = page(&router, "/acme/admin/extensions/100", &no_modules).await;
    assert!(
        reply.body.contains("data-name=\"DeleteBlockers\""),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("1 rotta che non puoi vedere"),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("entrata_sede"), "{}", reply.body);
    let reply = call(
        &router,
        "extension_blockers",
        "tenant=acme&number=100",
        &no_modules,
    )
    .await;
    assert_eq!(
        reply.json(),
        serde_json::json!({"routes": [], "queues": [], "hidden_routes": 1, "hidden_queues": 0, "apps": [], "hidden_apps": 0})
    );
    let reply = call(
        &router,
        "extension_delete",
        "tenant=acme&number=100",
        &no_modules,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        error_of(&reply),
        (
            None,
            "L'interno è usato da una rotta che non puoi vedere".to_string()
        )
    );

    let reply = call(
        &router,
        "extension_blockers",
        "tenant=acme&number=100",
        &writer,
    )
    .await;
    assert_eq!(
        reply.json(),
        serde_json::json!({"routes": ["entrata_sede"], "queues": [], "hidden_routes": 0, "hidden_queues": 0, "apps": [], "hidden_apps": 0})
    );
    let reply = call(
        &router,
        "extension_delete",
        "tenant=acme&number=100",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        error_of(&reply),
        (
            None,
            "L'interno è usato dalle rotte: entrata_sede".to_string()
        )
    );

    // Senza blocchi: conferma, poi l'elenco con l'avviso.
    let reply = page(&router, "/acme/admin/extensions/101", &writer).await;
    assert!(
        !reply.body.contains("data-name=\"DeleteBlockers\""),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("Eliminare l'interno 101?"),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("È membro delle code: 500"),
        "{}",
        reply.body
    );
    let reply = call(
        &router,
        "extension_blockers",
        "tenant=acme&number=101",
        &writer,
    )
    .await;
    assert_eq!(
        reply.json(),
        serde_json::json!({"routes": [], "queues": ["500"], "hidden_routes": 0, "hidden_queues": 0, "apps": [], "hidden_apps": 0})
    );
    let reply = call(
        &router,
        "extension_blockers",
        "tenant=acme&number=101",
        &no_modules,
    )
    .await;
    assert_eq!(
        reply.json(),
        serde_json::json!({"routes": [], "queues": [], "hidden_routes": 0, "hidden_queues": 1, "apps": [], "hidden_apps": 0})
    );
    let reply = page(&router, "/acme/admin/extensions/101", &no_modules).await;
    assert!(
        reply
            .body
            .contains("È membro di una coda che non puoi vedere"),
        "{}",
        reply.body
    );
    assert!(
        !reply.body.contains("È membro delle code: 500"),
        "{}",
        reply.body
    );
    let reply = call(
        &router,
        "extension_delete",
        "tenant=acme&number=101",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/extensions?eliminato=101")
    );
    let reply = page(&router, "/acme/admin/extensions?eliminato=101", &writer).await;
    assert!(
        reply.body.contains("Interno 101 eliminato."),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("data-key=\"101\""), "{}", reply.body);
    // Un parametro che non è un identificatore non diventa un avviso.
    let reply = page(
        &router,
        "/acme/admin/extensions?eliminato=Chiama%20ZQXTOKEN",
        &writer,
    )
    .await;
    assert!(!reply.body.contains("ZQXTOKEN"), "{}", reply.body);
    assert!(!reply.body.contains("eliminato."), "{}", reply.body);

    let reply = page(&router, "/acme/admin/extensions/101", &writer).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("Interno inesistente"), "{}", reply.body);
}

/// Negli elenchi (e fra i membri di una coda) il numero porta al dettaglio
/// solo con `Lettura` sul modulo: con `Elenco` il dettaglio risponderebbe
/// "Accesso negato".
#[tokio::test]
async fn lists_link_to_details_only_with_read_permission() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_extension(state, "acme", "100", "Reception").await;
    yggdrasil_server::services::queues::create_queue(
        state,
        &tenant(state, "acme"),
        yggdrasil_server::services::queues::NewQueue {
            number: "500".to_string(),
            display_name: "Assistenza".to_string(),
            strategy: yggdrasil_telephony::queue::QueueStrategy::RingAll,
            members: vec!["100".to_string()],
        },
    )
    .await
    .unwrap();
    let router = ui::router(state.clone());
    let lister = user_with(
        state,
        "elenco",
        vec![
            (Module::Extensions, Level::Elenco),
            (Module::Queues, Level::Elenco),
        ],
    )
    .await;
    let reader = user_with(
        state,
        "lettura",
        vec![
            (Module::Extensions, Level::Lettura),
            (Module::Queues, Level::Lettura),
        ],
    )
    .await;
    // Membri con i nomi (`Extensions: Elenco`) ma senza il dettaglio degli
    // interni.
    let queue_reader = user_with(
        state,
        "coda_elenco_interni",
        vec![
            (Module::Queues, Level::Lettura),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await;

    for (uri, link) in [
        (
            "/acme/admin/extensions",
            "href=\"/acme/admin/extensions/100\"",
        ),
        ("/acme/admin/queues", "href=\"/acme/admin/queues/500\""),
    ] {
        let reply = page(&router, uri, &lister).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}: {}", reply.body);
        assert!(!reply.body.contains(link), "{uri}: {}", reply.body);
        let reply = page(&router, uri, &reader).await;
        assert!(reply.body.contains(link), "{uri}: {}", reply.body);
    }

    let member_link = "href=\"/acme/admin/extensions/100\"";
    let reply = page(&router, "/acme/admin/queues/500", &queue_reader).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    // Il nome resta visibile, il collegamento no.
    assert!(reply.body.contains("Reception"), "{}", reply.body);
    assert!(!reply.body.contains(member_link), "{}", reply.body);
    let reply = page(&router, "/acme/admin/queues/500", &reader).await;
    assert!(reply.body.contains("Reception"), "{}", reply.body);
    assert!(reply.body.contains(member_link), "{}", reply.body);
}

#[tokio::test]
async fn readers_see_details_without_edit_controls() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_extension(state, "acme", "100", "Reception").await;
    let router = ui::router(state.clone());
    let reader = user_with(state, "lettore", vec![(Module::Extensions, Level::Lettura)]).await;

    let reply = page(&router, "/acme/admin/extensions/100", &reader).await;
    assert_eq!(reply.status, StatusCode::OK);
    let html = &reply.body;
    for expected in [
        "Reception",
        "acme-100",
        "Non visualizzabile",
        "5060 (UDP o TCP)",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    for absent in [
        "Rigenera password SIP",
        "Elimina interno",
        "name=\"display_name\"",
        "data-name=\"EditPageHeader\"",
        "data-name=\"__Dialog\"",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
    // Le operazioni di modifica rifiutano comunque.
    for (function, body) in [
        ("extension_blockers", "tenant=acme&number=100"),
        ("extension_delete", "tenant=acme&number=100"),
        ("extension_regenerate_password", "tenant=acme&number=100"),
        (
            "extension_update",
            "tenant=acme&number=100&display_name=X&outbound_caller_id=",
        ),
    ] {
        let reply = call(&router, function, body, &reader).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{function}");
    }
}

#[tokio::test]
async fn queue_pages_pick_members_and_describe_strategies() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_extension(state, "acme", "100", "Reception").await;
    add_extension(state, "acme", "101", "Magazzino").await;
    add_extension(state, "beta", "300", "Beta Uno").await;
    let router = ui::router(state.clone());
    let writer = user_with(state, "scrittore", vec![(Module::Queues, Level::Scrittura)]).await;
    let reader = user_with(state, "lettore", vec![(Module::Queues, Level::Lettura)]).await;
    // Chi vede anche gli interni ne vede i nomi fra i membri.
    let named_reader = user_with(
        state,
        "lettore_nomi",
        vec![
            (Module::Queues, Level::Lettura),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await;

    // Gli interni da scegliere sono solo quelli del tenant; senza il modulo
    // Interni si vede il numero, non il nome.
    let reply = call(&router, "queue_member_options", "tenant=acme", &writer).await;
    assert_eq!(
        reply.json(),
        serde_json::json!([
            {"number": "100", "display_name": ""},
            {"number": "101", "display_name": ""},
        ])
    );
    let reply = page(&router, "/acme/admin/queues/new", &writer).await;
    let html = &reply.body;
    assert_rendered_in_place(html);
    for expected in [
        "data-name=\"MembersPicker\"",
        "id=\"member-100\"",
        "id=\"member-101\"",
        "<select",
        "value=\"ring_all\" selected",
        "value=\"least_recent\"",
        "Tutti i membri squillano insieme",
        "Confronta le strategie",
        "Cerca fra gli interni",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("Beta Uno"), "{html}");

    // Membri ripetuti contano una volta.
    let reply = call(
        &router,
        "queue_create",
        "tenant=acme&number=500&display_name=Assistenza&strategy=ring_all&members=100%2C101%2C100",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.location.as_deref(),
        Some("/acme/admin/queues/500?creata=1")
    );
    let reply = call(
        &router,
        "queue_get",
        "tenant=acme&number=500",
        &named_reader,
    )
    .await;
    assert_eq!(
        reply.json(),
        serde_json::json!({
            "number": "500",
            "display_name": "Assistenza",
            "strategy": "RingAll",
            "members": [
                {"number": "100", "display_name": "Reception"},
                {"number": "101", "display_name": "Magazzino"},
            ],
            "names_visible": true,
        })
    );
    // Senza permesso sugli interni: niente nomi.
    let reply = call(&router, "queue_get", "tenant=acme&number=500", &reader).await;
    assert_eq!(
        reply.json(),
        serde_json::json!({
            "number": "500",
            "display_name": "Assistenza",
            "strategy": "RingAll",
            "members": [
                {"number": "100", "display_name": null},
                {"number": "101", "display_name": null},
            ],
            "names_visible": false,
        })
    );
    assert!(!reply.body.contains("Reception"), "{}", reply.body);

    let reply = page(&router, "/acme/admin/queues", &reader).await;
    let html = &reply.body;
    for expected in [
        "data-key=\"500\"",
        "Assistenza",
        "Squillano tutti",
        "2 interni: 100, 101",
        "1 coda",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("href=\"/acme/admin/queues/new\""), "{html}");

    let reply = page(&router, "/acme/admin/queues/500?creata=1", &writer).await;
    let html = &reply.body;
    assert!(html.contains("Coda creata."), "{html}");
    assert!(
        html.contains("name=\"members\" value=\"100,101\""),
        "{html}"
    );
    assert!(html.contains("value=\"Assistenza\""), "{html}");
    assert!(html.contains("Elimina coda"), "{html}");
    assert!(
        html.contains("Chi compone il numero della coda non raggiungerà più nessuno; gli interni membri restano."),
        "{html}"
    );

    // Un membro che non è (più) un interno resta visibile come tale.
    let reply = call(
        &router,
        "queue_update",
        "tenant=acme&number=500&display_name=Assistenza&strategy=least_recent&members=101%2C999",
        &writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = page(&router, "/acme/admin/queues/500", &named_reader).await;
    let html = &reply.body;
    for expected in ["Il meno recente", "Magazzino", "999", "interno inesistente"] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    for absent in [
        "Elimina coda",
        "name=\"members\"",
        "data-name=\"EditPageHeader\"",
        "nome non visibile",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
    let reply = page(&router, "/acme/admin/queues/500", &reader).await;
    let html = &reply.body;
    for expected in ["101", "999", "nome non visibile"] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    for absent in ["Magazzino", "interno inesistente"] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }

    add_inbound_route(
        state,
        "entrata_coda",
        "0212345678",
        Destination {
            kind: DestinationKind::Queue,
            number: "500".to_string(),
            priority: None,
            greeting: None,
        },
    )
    .await;
    // Con `Routes: Elenco` i nomi delle rotte che bloccano; senza, quante.
    let route_writer = user_with(
        state,
        "scrittore_rotte",
        vec![
            (Module::Queues, Level::Scrittura),
            (Module::Routes, Level::Elenco),
        ],
    )
    .await;
    let reply = call(
        &router,
        "queue_delete",
        "tenant=acme&number=500",
        &route_writer,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        error_of(&reply),
        (
            None,
            "La coda è usata dalle rotte: entrata_coda".to_string()
        )
    );
    let reply = call(
        &router,
        "queue_blockers",
        "tenant=acme&number=500",
        &route_writer,
    )
    .await;
    assert_eq!(
        reply.json(),
        serde_json::json!({"routes": ["entrata_coda"], "hidden_routes": 0, "apps": [], "hidden_apps": 0})
    );
    let reply = page(&router, "/acme/admin/queues/500", &route_writer).await;
    assert!(reply.body.contains("entrata_coda"), "{}", reply.body);
    let reply = call(&router, "queue_delete", "tenant=acme&number=500", &writer).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(
        error_of(&reply),
        (
            None,
            "La coda è usata da una rotta che non puoi vedere".to_string()
        )
    );
    let reply = call(&router, "queue_blockers", "tenant=acme&number=500", &writer).await;
    assert_eq!(
        reply.json(),
        serde_json::json!({"routes": [], "hidden_routes": 1, "apps": [], "hidden_apps": 0})
    );
    let reply = page(&router, "/acme/admin/queues/500", &writer).await;
    assert_edit_page(
        &reply.body,
        "Modifica coda 500",
        "queue-form",
        "/acme/admin/queues",
    );
    assert!(!reply.body.contains("entrata_coda"), "{}", reply.body);
    assert!(
        reply.body.contains("1 rotta che non puoi vedere"),
        "{}",
        reply.body
    );

    // Isolamento.
    let reply = call(&router, "queues_list", "tenant=beta", &writer).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);
    let reply = call(&router, "queue_member_options", "tenant=beta", &writer).await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);
    assert!(!reply.body.contains("Beta Uno"), "{}", reply.body);
}

/// MongoDB che non risponde (qui: un documento illeggibile) durante il
/// rendering: la pagina risponde 200 con l'intestazione e l'avviso al posto
/// dei dati; la stessa lettura come server function ha lo stato d'errore.
#[tokio::test]
async fn database_errors_while_rendering_keep_the_page() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_extension(state, "acme", "100", "Reception").await;
    yggdrasil_server::services::queues::create_queue(
        state,
        &tenant(state, "acme"),
        yggdrasil_server::services::queues::NewQueue {
            number: "500".to_string(),
            display_name: "Assistenza".to_string(),
            strategy: yggdrasil_telephony::queue::QueueStrategy::RingAll,
            members: vec!["100".to_string()],
        },
    )
    .await
    .unwrap();
    let router = ui::router(state.clone());
    let user = user_with(
        state,
        "utente",
        vec![
            (Module::Extensions, Level::Elenco),
            (Module::Queues, Level::Lettura),
        ],
    )
    .await;
    tenant(state, "acme")
        .db
        .collection::<mongodb::bson::Document>("extensions")
        .insert_one(mongodb::bson::doc! { "_id": "rotto", "display_name": 42 })
        .await
        .unwrap();

    for (uri, title) in [
        ("/acme/admin/extensions", ">Interni</h1>"),
        ("/acme/admin/queues/500", ">Coda 500</h1>"),
    ] {
        let reply = page(&router, uri, &user).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}: {}", reply.body);
        assert!(reply.body.contains(title), "{uri}: {}", reply.body);
        assert!(
            reply.body.contains(ui_server::SERVICE_UNAVAILABLE),
            "{uri}: {}",
            reply.body
        );
    }
    let reply = call(&router, "extensions_list", "tenant=acme", &user).await;
    assert_eq!(
        reply.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        reply.body
    );
    assert_eq!(
        error_of(&reply),
        (None, ui_server::SERVICE_UNAVAILABLE.to_string())
    );
}

/// `new` è riservato anche per interni e code (come per trunk e rotte):
/// `/{t}/admin/extensions/new` e `/{t}/admin/queues/new` sono le pagine di
/// creazione, un interno o una coda di numero `new` non avrebbe il
/// dettaglio.
#[tokio::test]
async fn the_number_new_is_reserved_for_extensions_and_queues() {
    use yggdrasil_server::services::ServiceError;
    let fixture = fixture().await;
    let state = &fixture.state;
    let context = tenant(state, "acme");
    let result = create_extension(state, &context, extension("new", "Nuovo")).await;
    assert!(
        matches!(
            result,
            Err(ServiceError::Malformed {
                field: "number",
                ..
            })
        ),
        "{result:?}"
    );
    let result = yggdrasil_server::services::queues::create_queue(
        state,
        &context,
        yggdrasil_server::services::queues::NewQueue {
            number: "new".to_string(),
            display_name: "Nuova".to_string(),
            strategy: yggdrasil_telephony::queue::QueueStrategy::RingAll,
            members: Vec::new(),
        },
    )
    .await;
    assert!(
        matches!(
            result,
            Err(ServiceError::Malformed {
                field: "number",
                ..
            })
        ),
        "{result:?}"
    );
    // Il dominio lo rifiuta anche senza lo strato di servizio.
    let result = yggdrasil_telephony::extension::create_extension_with_caller_id(
        &context.db,
        "new",
        "Nuovo",
        "acme",
        None,
    )
    .await;
    assert!(
        matches!(
            result,
            Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
        ),
        "{result:?}"
    );
    let result = yggdrasil_telephony::queue::create_queue(
        &context.db,
        "new",
        "Nuova",
        yggdrasil_telephony::queue::QueueStrategy::RingAll,
        Vec::new(),
    )
    .await;
    assert!(
        matches!(
            result,
            Err(yggdrasil_telephony::TelephonyError::InvalidIdentifier(_))
        ),
        "{result:?}"
    );
    // Solo `new` esatto.
    create_extension(state, &context, extension("news", "Notizie"))
        .await
        .unwrap();

    // Dalla UI: errore accanto al campo, con il motivo nel messaggio.
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![
            (Module::Extensions, Level::Scrittura),
            (Module::Queues, Level::Scrittura),
        ],
    )
    .await;
    for (function, body) in [
        (
            "extension_create",
            "tenant=acme&number=new&display_name=Nuovo&outbound_caller_id=",
        ),
        (
            "queue_create",
            "tenant=acme&number=new&display_name=Nuova&strategy=ring_all&members=",
        ),
    ] {
        let reply = call(&router, function, body, &writer).await;
        assert_eq!(
            reply.status,
            StatusCode::BAD_REQUEST,
            "{function}: {}",
            reply.body
        );
        assert_eq!(
            error_of(&reply),
            (
                Some("number".to_string()),
                ui_server::INVALID_NUMBER.to_string()
            ),
            "{function}"
        );
        assert!(ui_server::INVALID_NUMBER.contains("diverso da new"));
    }
}

/// Chi modifica le code sceglie i membri per numero: il nome dell'interno solo
/// con `Extensions: Elenco`.
#[tokio::test]
async fn queue_member_options_hide_names_without_the_extensions_list() {
    let fixture = fixture().await;
    let state = &fixture.state;
    add_extension(state, "acme", "100", "Reception").await;
    let router = ui::router(state.clone());
    let only_queues = user_with(state, "solo_code", vec![(Module::Queues, Level::Scrittura)]).await;
    let with_names = user_with(
        state,
        "code_e_nomi",
        vec![
            (Module::Queues, Level::Scrittura),
            (Module::Extensions, Level::Elenco),
        ],
    )
    .await;
    let reply = call(&router, "queue_member_options", "tenant=acme", &only_queues).await;
    assert_eq!(
        reply.json(),
        serde_json::json!([{"number": "100", "display_name": ""}])
    );
    let page_html = page(&router, "/acme/admin/queues/new", &only_queues)
        .await
        .body;
    assert!(!page_html.contains("Reception"), "{page_html}");
    let reply = call(&router, "queue_member_options", "tenant=acme", &with_names).await;
    assert_eq!(
        reply.json(),
        serde_json::json!([{"number": "100", "display_name": "Reception"}])
    );
}

/// Il SIP cifrato nel modulo e nell'elenco degli interni (Fase 3, pezzo 4):
/// scelta «Cifratura» con la nota a TLS spento, il 422 mostrato dal modulo e
/// la colonna dell'elenco.
#[tokio::test]
async fn encryption_choice_follows_the_platform_switch() {
    use yggdrasil_ui::security as texts;

    let fixture = fixture().await;
    let state = &fixture.state;
    add_extension(state, "acme", "100", "Reception").await;
    let router = ui::router(state.clone());
    let writer = user_with(
        state,
        "scrittore",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;

    // SIP cifrato spento: la scelta c'è, con la nota.
    for uri in ["/acme/admin/extensions/new", "/acme/admin/extensions/100"] {
        let reply = page(&router, uri, &writer).await;
        assert_eq!(reply.status, StatusCode::OK, "{uri}: {}", reply.body);
        for expected in [
            "data-name=\"EncryptionChoice\"",
            "name=\"encryption\"",
            texts::ENCRYPTION_LABEL,
            "data-name=\"EncryptionOffNote\"",
            "Il SIP cifrato non è attivo sulla piattaforma",
        ] {
            assert!(
                reply.body.contains(expected),
                "{uri} {expected}: {}",
                reply.body
            );
        }
        for (value, _, _) in texts::ENCRYPTION_CHOICES {
            assert!(reply.body.contains(value), "{uri} {value}");
        }
    }

    // Il 422: la cifratura con TLS spento è rifiutata con il testo fisso.
    let reply = call(
        &router,
        "extension_create",
        "tenant=acme&number=101&display_name=Cifrato&outbound_caller_id=&encryption=preferita",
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
        error_of(&reply),
        (Some("encryption".into()), texts::ENCRYPTION_OFF.into())
    );
    let reply = call(
        &router,
        "extension_create",
        "tenant=acme&number=102&display_name=Strano&outbound_caller_id=&encryption=quasi",
        &writer,
    )
    .await;
    assert_eq!(
        error_of(&reply),
        (Some("encryption".into()), texts::INVALID_ENCRYPTION.into())
    );

    // L'elenco ha la colonna «Cifratura» con il valore dell'interno.
    let reply = page(&router, "/acme/admin/extensions", &writer).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains(texts::ENCRYPTION_LABEL),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains(&texts::encryption_label("nessuna")),
        "{}",
        reply.body
    );
}
