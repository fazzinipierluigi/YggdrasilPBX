//! Pannello di audio, IVR, ring group, code e follow-me (Fase 2, pezzo 3,
//! Task 9): voci di menu con il permesso, pagine di modifica, editor della
//! destinazione, elementi in uso, avvisi sulle uscite esterne.

mod common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::extensions::{NewExtension, create_extension};
use yggdrasil_server::services::ivrs::{self, IvrInput};
use yggdrasil_server::services::queues::{NewQueue, create_queue};
use yggdrasil_server::services::routes::{
    NewInboundRoute, NewOutboundRoute, create_inbound_route, create_outbound_route,
};
use yggdrasil_server::services::sounds::{self, NewSound};
use yggdrasil_server::services::trunks::{NewTrunk, create_trunk};
use yggdrasil_server::{AppState, TenantContext, ui};
use yggdrasil_telephony::queue::QueueStrategy;
use yggdrasil_telephony::route::{Destination, DestinationKind};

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
                "yggdrasil-ui-t9-{}-{}",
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
        mongo: std::sync::Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: calls_rx,
        ari,
        hotdesk: Default::default(),
        asterisk_config_dir: config.0.clone(),
        asterisk_data_dir: config.0.clone(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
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
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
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

fn error_of(reply: &Reply) -> (Option<String>, String) {
    let value = reply.json();
    (
        value["field"].as_str().map(str::to_string),
        value["message"].as_str().unwrap_or_default().to_string(),
    )
}

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

async fn add_extension(state: &AppState, number: &str) {
    create_extension(
        state,
        &tenant(state, "acme"),
        NewExtension {
            number: number.to_string(),
            display_name: format!("Interno {number}"),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
}

async fn add_sound(state: &AppState, name: &str, code: Option<&str>) {
    sounds::create_pending(
        state,
        &tenant(state, "acme"),
        NewSound {
            name: name.to_string(),
            description: Some("Saluto".to_string()),
            phone_code: code.map(str::to_string),
        },
    )
    .await
    .unwrap();
}

fn ivr_input(greeting: &str) -> IvrInput {
    serde_json::from_value(serde_json::json!({
        "greeting": greeting,
        "no_input": { "kind": "hangup", "number": "" },
        "invalid": { "kind": "hangup", "number": "" },
    }))
    .unwrap()
}

async fn add_trunk(state: &AppState) {
    create_trunk(
        state,
        &tenant(state, "acme"),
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

const ALL_APPS: [(Module, Level); 3] = [
    (Module::Sounds, Level::Scrittura),
    (Module::Ivr, Level::Scrittura),
    (Module::RingGroups, Level::Scrittura),
];

#[tokio::test]
async fn menu_entries_follow_the_permissions() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let only_sounds = user_with(
        &fixture.state,
        "audio",
        vec![(Module::Sounds, Level::Elenco)],
    )
    .await;
    let reply = page(&router, "/acme/admin/sounds", &only_sounds).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains("href=\"/acme/admin/sounds\""),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("href=\"/acme/admin/ivrs\""));
    assert!(!reply.body.contains("href=\"/acme/admin/ring-groups\""));
    let denied = page(&router, "/acme/admin/ivrs", &only_sounds).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_sound_page_explains_the_phone_code_and_has_no_native_player() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_sound(&fixture.state, "saluto", Some("12")).await;
    let cookie = user_with(&fixture.state, "admin", ALL_APPS.to_vec()).await;
    let list = page(&router, "/acme/admin/sounds", &cookie).await;
    assert!(list.body.contains("Da registrare"), "{}", list.body);
    let detail = page(&router, "/acme/admin/sounds/saluto", &cookie).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert_edit_page(
        &detail.body,
        "Modifica audio saluto",
        "sound-form",
        "/acme/admin/sounds",
    );
    assert!(detail.body.contains("*7712"), "{}", detail.body);
    assert!(detail.body.contains("data-name=\"Progress\"") || detail.body.contains("SoundUpload"));
    assert!(!detail.body.contains("<audio"), "{}", detail.body);
}

#[tokio::test]
async fn the_ivr_form_offers_every_destination_and_a_queue_exit_never_external() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_sound(&fixture.state, "saluto", None).await;
    let context = tenant(&fixture.state, "acme");
    create_queue(
        &fixture.state,
        &context,
        NewQueue {
            number: "600".to_string(),
            display_name: "Vendite".to_string(),
            strategy: QueueStrategy::RingAll,
            members: Vec::new(),
        },
    )
    .await
    .unwrap();
    let mut grants = ALL_APPS.to_vec();
    grants.push((Module::Queues, Level::Scrittura));
    let cookie = user_with(&fixture.state, "admin", grants).await;
    let new = page(&router, "/acme/admin/ivrs/new", &cookie).await;
    assert_eq!(new.status, StatusCode::OK, "{}", new.body);
    for label in [
        "Interno",
        "Coda",
        "IVR",
        "Ring group",
        "Audio e riaggancio",
        "Riaggancia",
        "Numero esterno",
    ] {
        assert!(new.body.contains(&format!(">{label}</option>")), "{label}");
    }
    let queue = page(&router, "/acme/admin/queues/600", &cookie).await;
    assert_eq!(queue.status, StatusCode::OK);
    let exits = &queue.body[queue.body.find("data-name=\"QueueExits\"").expect("uscite")..];
    assert!(exits.contains("data-name=\"DestinationEditor\""), "{exits}");
    assert!(
        !exits.contains(">Numero esterno</option>"),
        "Ruling 6: {exits}"
    );
    assert!(
        queue.body.contains("data-name=\"QueueLive\""),
        "{}",
        queue.body
    );
}

#[tokio::test]
async fn a_sound_in_use_cannot_be_deleted_and_names_who_uses_it_in_italian() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_sound(&fixture.state, "saluto", None).await;
    ivrs::create(
        &fixture.state,
        &tenant(&fixture.state, "acme"),
        "menu",
        ivr_input("saluto"),
    )
    .await
    .unwrap();
    let cookie = user_with(&fixture.state, "admin", ALL_APPS.to_vec()).await;
    let detail = page(&router, "/acme/admin/sounds/saluto", &cookie).await;
    let blockers = &detail.body[detail.body.find("data-name=\"UsedBy\"").expect("in uso")..];
    assert!(blockers.contains("IVR menu"), "{blockers}");
    assert!(!blockers.contains("ivr menu"), "{blockers}");
    let reply = call(&router, "sound_delete", "tenant=acme&name=saluto", &cookie).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert!(reply.body.contains("ancora usato"), "{}", reply.body);
}

#[tokio::test]
async fn an_automatic_loop_lands_on_the_no_input_field_and_a_dtmf_return_is_fine() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_sound(&fixture.state, "saluto", None).await;
    let cookie = user_with(&fixture.state, "admin", ALL_APPS.to_vec()).await;
    let form = |no_input: serde_json::Value, options: serde_json::Value| {
        serde_json::json!({
            "name": "menu", "number": "", "greeting": "saluto", "options": options,
            "timeout_s": 5, "timeout_repeats": 2, "no_input": no_input, "invalid_sound": "",
            "invalid_attempts": 3, "invalid": { "kind": "hangup", "number": "" },
            "direct_dial": false, "external_class": ""
        })
        .to_string()
    };
    let hang = serde_json::json!({ "kind": "hangup", "number": "" });
    let back = serde_json::json!({ "kind": "ivr", "number": "menu" });
    let created = call(
        &router,
        "ivr_save",
        &format!(
            "tenant=acme&creating=true&payload={}",
            encode(&form(hang.clone(), serde_json::json!([])))
        ),
        &cookie,
    )
    .await;
    assert!(
        created.status.is_redirection() || created.status.is_success(),
        "{}",
        created.body
    );
    let dtmf = call(
        &router,
        "ivr_save",
        &format!(
            "tenant=acme&creating=false&payload={}",
            encode(&form(
                hang,
                serde_json::json!([{ "key": "9", "destination": back.clone() }])
            ))
        ),
        &cookie,
    )
    .await;
    assert!(
        dtmf.status.is_redirection() || dtmf.status.is_success(),
        "R4: {}",
        dtmf.body
    );
    let looped = call(
        &router,
        "ivr_save",
        &format!(
            "tenant=acme&creating=false&payload={}",
            encode(&form(back, serde_json::json!([])))
        ),
        &cookie,
    )
    .await;
    assert_eq!(
        error_of(&looped).0.as_deref(),
        Some("no_input"),
        "{}",
        looped.body
    );
}

#[tokio::test]
async fn a_refused_external_exit_is_flagged_on_its_step() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let context = tenant(&fixture.state, "acme");
    add_sound(&fixture.state, "saluto", None).await;
    add_trunk(&fixture.state).await;
    create_outbound_route(
        &fixture.state,
        &context,
        NewOutboundRoute {
            name: "esterne".to_string(),
            pattern: "_0X.".to_string(),
            trunk: "sede".to_string(),
            strip: 0,
            prepend: String::new(),
            caller_id: None,
            priority: 10,
        },
    )
    .await
    .unwrap();
    yggdrasil_telephony::class_of_service::create_class_of_service(
        &context.db,
        "uscita",
        None,
        &["esterne".to_string()],
    )
    .await
    .unwrap();
    let mut input = ivr_input("saluto");
    input.options.insert(
        "1".to_string(),
        Destination::new(DestinationKind::External, "0212345678"),
    );
    input.external_class = Some("uscita".to_string());
    ivrs::create(&fixture.state, &context, "menu", input)
        .await
        .unwrap();
    let cookie = user_with(&fixture.state, "admin", ALL_APPS.to_vec()).await;
    let detail = page(&router, "/acme/admin/ivrs/menu", &cookie).await;
    let notice = &detail.body[detail
        .body
        .find("data-name=\"RefusedExits\"")
        .expect("avviso")..];
    assert!(notice.contains("opzione 1"), "{notice}");
    assert!(notice.contains("esterne"), "{notice}");
    assert!(notice.contains("sede"), "{notice}");
}

#[tokio::test]
async fn an_inbound_route_to_an_ivr_is_shown_as_such_and_survives_a_save() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let context = tenant(&fixture.state, "acme");
    add_sound(&fixture.state, "saluto", None).await;
    add_trunk(&fixture.state).await;
    ivrs::create(&fixture.state, &context, "menu", ivr_input("saluto"))
        .await
        .unwrap();
    create_inbound_route(
        &fixture.state,
        &context,
        NewInboundRoute {
            name: "centralino".to_string(),
            trunk: "sede".to_string(),
            did: "0212345678".to_string(),
            destination: Destination::new(DestinationKind::Ivr, "menu"),
            external_class: None,
        },
    )
    .await
    .unwrap();
    let mut grants = ALL_APPS.to_vec();
    grants.push((Module::Routes, Level::Scrittura));
    grants.push((Module::Trunks, Level::Elenco));
    let cookie = user_with(&fixture.state, "admin", grants).await;
    let detail = page(&router, "/acme/admin/inbound-routes/centralino", &cookie).await;
    assert!(detail.body.contains("data-kind=\"ivr\""), "{}", detail.body);
    let saved = call(
        &router,
        "inbound_route_update",
        "tenant=acme&name=centralino&trunk=sede&did=0212345678&destination_type=ivr&destination_number=menu&destination_priority=&external_class=&full_editor=true",
        &cookie,
    )
    .await;
    assert!(
        saved.status.is_redirection() || saved.status.is_success(),
        "{}",
        saved.body
    );
    let route = yggdrasil_server::services::routes::get_inbound_route(
        &fixture.state,
        &context,
        "centralino",
    )
    .await
    .unwrap();
    assert_eq!(route.destination.kind, DestinationKind::Ivr);
}

#[tokio::test]
async fn the_extension_page_offers_only_together_and_shows_the_follow_me() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_extension(&fixture.state, "100").await;
    let cookie = user_with(
        &fixture.state,
        "admin",
        vec![(Module::Extensions, Level::Scrittura)],
    )
    .await;
    let detail = page(&router, "/acme/admin/extensions/100", &cookie).await;
    assert_eq!(detail.status, StatusCode::OK);
    assert!(!detail.body.contains("Dopo un ritardo"), "{}", detail.body);
    assert!(
        detail.body.contains("data-name=\"FollowMeCard\""),
        "{}",
        detail.body
    );
    let elenco = user_with(
        &fixture.state,
        "elenco",
        vec![(Module::Extensions, Level::Elenco)],
    )
    .await;
    let reply = call(&router, "follow_me_get", "tenant=acme&number=100", &elenco).await;
    assert_eq!(reply.status, StatusCode::OK, "R9: {}", reply.body);
}

#[tokio::test]
async fn trunk_and_settings_pages_carry_the_new_options() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_trunk(&fixture.state).await;
    let cookie = user_with(
        &fixture.state,
        "admin",
        vec![
            (Module::Trunks, Level::Scrittura),
            (Module::Cdr, Level::Scrittura),
        ],
    )
    .await;
    let trunk = page(&router, "/acme/admin/trunks/sede", &cookie).await;
    assert!(
        trunk.body.contains("Accetta numeri non miei"),
        "{}",
        trunk.body
    );
    let settings = page(&router, "/acme/admin/settings", &cookie).await;
    assert!(
        settings.body.contains("Lingua dei messaggi di sistema"),
        "{}",
        settings.body
    );
}

#[tokio::test]
async fn blockers_count_ivrs_apart_from_routes() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let context = tenant(&fixture.state, "acme");
    add_extension(&fixture.state, "100").await;
    add_sound(&fixture.state, "saluto", None).await;
    let mut input = ivr_input("saluto");
    input.options.insert(
        "1".to_string(),
        Destination::new(DestinationKind::Extension, "100"),
    );
    ivrs::create(&fixture.state, &context, "menu", input)
        .await
        .unwrap();
    let without_routes = user_with(
        &fixture.state,
        "senza",
        vec![
            (Module::Extensions, Level::Scrittura),
            (Module::Ivr, Level::Elenco),
        ],
    )
    .await;
    let reply = call(
        &router,
        "extension_blockers",
        "tenant=acme&number=100",
        &without_routes,
    )
    .await;
    let value = reply.json();
    assert_eq!(value["hidden_routes"], 0, "{}", reply.body);
    assert_eq!(value["apps"][0], "IVR menu", "{}", reply.body);
}

#[tokio::test]
async fn the_ring_group_page_is_an_edit_page() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    add_extension(&fixture.state, "100").await;
    let input = serde_json::from_value(serde_json::json!({
        "members": [{ "extension": "100" }],
        "no_answer": { "kind": "hangup", "number": "" },
    }))
    .unwrap();
    yggdrasil_server::services::ring_groups::create(
        &fixture.state,
        &tenant(&fixture.state, "acme"),
        "commerciale",
        input,
    )
    .await
    .unwrap();
    let cookie = user_with(&fixture.state, "admin", ALL_APPS.to_vec()).await;
    let detail = page(&router, "/acme/admin/ring-groups/commerciale", &cookie).await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert_edit_page(
        &detail.body,
        "Modifica ring group commerciale",
        "ring-group-form",
        "/acme/admin/ring-groups",
    );
}
