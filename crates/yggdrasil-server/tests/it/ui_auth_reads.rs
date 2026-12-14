//! Letture di MongoDB dell'autenticazione di una server function della UI
//! (revisione del codice, S1-01/S1-02): la sessione si verifica una volta
//! per richiesta, con una sola lettura dell'utente, anche quando la
//! funzione controlla altri permessi per mostrare parti dei dati.

use crate::common;

use axum::http::header;
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::event::EventHandler;
use mongodb::event::command::CommandEvent;
use mongodb::options::ClientOptions;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::ivrs::{self, IvrInput};
use yggdrasil_server::services::sounds::{self, NewSound};
use yggdrasil_server::{AppState, TenantContext, ui};

/// Comandi `find` registrati dal client: (database, collezione).
type Finds = Arc<Mutex<Vec<(String, String)>>>;

struct Fixture {
    _mongo: common::TestMongo,
    state: AppState,
    finds: Finds,
    _calls: tokio::sync::watch::Sender<yggdrasil_ari::ActiveCalls>,
}

async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let finds: Finds = Arc::default();
    let mut options = ClientOptions::parse(&mongo.uri).await.unwrap();
    let seen = finds.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event: CommandEvent| {
        if let CommandEvent::Started(started) = event
            && started.command_name == "find"
        {
            let collection = started
                .command
                .get_str("find")
                .unwrap_or_default()
                .to_string();
            seen.lock().unwrap().push((started.db, collection));
        }
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let ctx = yggdrasil_db::MongoContext::from_client(client);
    let (calls_tx, calls_rx) = tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable);
    let dir = std::env::temp_dir();
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: calls_rx,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: dir.clone(),
        asterisk_data_dir: dir,
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
        tftp: Default::default(),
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
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    Fixture {
        _mongo: mongo,
        state,
        finds,
        _calls: calls_tx,
    }
}

fn tenant(state: &AppState) -> TenantContext {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

/// Utente di `acme` con un ruolo che ha solo le grant indicate; il cookie
/// della sua sessione.
async fn user_with(state: &AppState, grants: Vec<(Module, Level)>) -> String {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    db.collection::<Role>("roles")
        .insert_one(Role {
            slug: "ruolo".to_string(),
            name: "ruolo".to_string(),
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
    let user = yggdrasil_auth::user::create_user(&db, "mario", "mario", None, "password123")
        .await
        .unwrap();
    assign_roles(
        &state.mongo,
        &slug,
        &user.user_id,
        vec!["ruolo".to_string()],
    )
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

fn ivr_input() -> IvrInput {
    serde_json::from_value(serde_json::json!({
        "greeting": "saluto",
        "no_input": { "kind": "hangup", "number": "" },
        "invalid": { "kind": "hangup", "number": "" },
    }))
    .unwrap()
}

#[tokio::test]
async fn ivr_get_authenticates_once() {
    let fixture = fixture().await;
    let state = &fixture.state;
    let context = tenant(state);
    sounds::create_pending(
        state,
        &context,
        NewSound {
            name: "saluto".to_string(),
            description: None,
            phone_code: None,
        },
    )
    .await
    .unwrap();
    ivrs::create(state, &context, "menu", ivr_input())
        .await
        .unwrap();
    let cookie = user_with(
        state,
        vec![
            (Module::Ivr, Level::Elenco),
            (Module::Sounds, Level::Elenco),
            (Module::Routes, Level::Elenco),
        ],
    )
    .await;
    let router = ui::router(state.clone());
    fixture.finds.lock().unwrap().clear();

    let response = router
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/ivr_get")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, &cookie)
                .header(header::HOST, "pbx.example.it:8443")
                .body(axum::body::Body::from("tenant=acme&name=menu"))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let body = String::from_utf8(body.to_vec()).unwrap();
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert!(body.contains("saluto"), "{body}");

    let finds = fixture.finds.lock().unwrap().clone();
    let users: Vec<_> = finds
        .iter()
        .filter(|(_, collection)| collection == "users")
        .collect();
    assert_eq!(users.len(), 1, "letture di users: {finds:?}");
}
