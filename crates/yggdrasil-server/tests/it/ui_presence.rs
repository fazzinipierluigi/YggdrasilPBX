//! Presenza nel pannello (Fase 4, pezzo 6, Task 10): scheda «Presenza»
//! nella pagina dell'interno con i permessi `Presence`, cambi dal pannello
//! con origine `panel` e audit, messaggio con Asterisk non raggiungibile,
//! distintivo «Non disturbare» nell'elenco degli interni e tipo di tasto
//! «Non disturbare». AstDB è un finto in memoria che risponde come il
//! control context `ygg-dnd`; MongoDB è reale.

use crate::common;

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::DateTime;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::services::astdb::{AstDb, AstDbError, AstDbFuture, DndOp, DndReply, HotDesk};
use yggdrasil_server::services::audit;
use yggdrasil_server::services::extensions::{NewExtension, create_extension};
use yggdrasil_server::{AppState, TenantContext, ui};
use yggdrasil_telephony::presence::{PresenceSource, PresenceStatus};
use yggdrasil_telephony::provisioning::ServiceCode;

/// AstDB in memoria: chiavi, richieste a `ygg-dnd` con la loro origine, e
/// Asterisk che può non rispondere.
#[derive(Default)]
struct Fake {
    db: Mutex<BTreeMap<String, String>>,
    sources: Mutex<Vec<String>>,
    down: AtomicBool,
    next: AtomicU32,
}

impl Fake {
    fn key(&self, number: &str) -> Option<String> {
        self.db
            .lock()
            .unwrap()
            .get(&format!("ygg/acme/dnd/{number}"))
            .cloned()
    }
}

impl AstDb for Fake {
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
        Box::pin(async move {
            Ok(self
                .db
                .lock()
                .unwrap()
                .get(&format!("{family}/{key}"))
                .cloned())
        })
    }

    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async move {
            self.db
                .lock()
                .unwrap()
                .insert(format!("{family}/{key}"), value.to_string());
            Ok(())
        })
    }

    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            Ok(self
                .db
                .lock()
                .unwrap()
                .remove(&format!("{family}/{key}"))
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
            let full = format!("{family}/{key}");
            let mut db = self.db.lock().unwrap();
            if db.get(&full).map(String::as_str) == Some(expected) {
                db.remove(&full);
                return Ok(true);
            }
            Ok(false)
        })
    }

    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(async move {
            let prefix = format!("{family}/");
            Ok(self
                .db
                .lock()
                .unwrap()
                .iter()
                .filter_map(|(key, value)| {
                    let key = key.strip_prefix(&prefix)?;
                    (!key.contains('/')).then(|| (key.to_string(), value.clone()))
                })
                .collect())
        })
    }

    fn dnd<'a>(
        &'a self,
        slug: &'a str,
        extension: &'a str,
        op: DndOp,
        source: &'a str,
    ) -> AstDbFuture<'a, DndReply> {
        Box::pin(async move {
            if self.down.load(Ordering::SeqCst) {
                return Err(AstDbError::Timeout);
            }
            let key = format!("ygg/{slug}/dnd/{extension}");
            let mut db = self.db.lock().unwrap();
            // `clear` (creazione e cancellazione di un interno) toglie la
            // chiave e non conta fra le origini dei cambi.
            if matches!(op, DndOp::Clear) {
                let prev = db.remove(&key).as_deref() == Some("1");
                let req = format!("r{}", self.next.fetch_add(1, Ordering::SeqCst));
                return Ok(DndReply {
                    req,
                    dnd: false,
                    prev,
                });
            }
            self.sources.lock().unwrap().push(source.to_string());
            let prev = db.get(&key).map(String::as_str) == Some("1");
            let dnd = matches!(op, DndOp::On);
            db.insert(key, if dnd { "1" } else { "0" }.to_string());
            let req = format!("r{}", self.next.fetch_add(1, Ordering::SeqCst));
            Ok(DndReply { req, dnd, prev })
        })
    }

    fn dnd_desk<'a>(&'a self, _slug: &'a str, _desk: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

struct Fixture {
    _mongo: common::TestMongo,
    _dir: tempfile::TempDir,
    state: AppState,
    astdb: Arc<Fake>,
    _calls: tokio::sync::watch::Sender<yggdrasil_ari::ActiveCalls>,
}

/// Tenant `acme` con gli interni 100-102.
async fn fixture() -> Fixture {
    let mongo = common::start().await;
    let ctx = yggdrasil_db::MongoContext::connect(&mongo.uri)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let astdb = Arc::new(Fake::default());
    let backend: Arc<dyn AstDb> = astdb.clone();
    let (calls_tx, calls_rx) = tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable);
    let state = AppState {
        contacts_lookup: Default::default(),
        mongo: Arc::new(ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: calls_rx,
        ari: None,
        hotdesk: HotDesk::new(Some(backend)),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: dir.path().to_path_buf(),
        asterisk_data_dir: dir.path().to_path_buf(),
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
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    yggdrasil_db::apply_pending(&db, &yggdrasil_telephony::TELEPHONY_MIGRATIONS)
        .await
        .unwrap();
    let fixture = Fixture {
        _mongo: mongo,
        _dir: dir,
        state,
        astdb,
        _calls: calls_tx,
    };
    for number in ["100", "101", "102"] {
        create_extension(
            &fixture.state,
            &tenant(&fixture.state),
            NewExtension {
                number: number.to_string(),
                display_name: format!("Interno {number}"),
                outbound_caller_id: None,
            },
        )
        .await
        .unwrap();
    }
    fixture
}

fn tenant(state: &AppState) -> TenantContext {
    let slug = TenantSlug::parse("acme").unwrap();
    let db = state.mongo.tenant(&slug);
    TenantContext { slug, db }
}

/// Utente di `acme` con le sole grant indicate: il suo id e il cookie della
/// sessione.
async fn user_with(
    state: &AppState,
    username: &str,
    grants: &[(Module, Level)],
) -> (String, String) {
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
                .iter()
                .map(|(module, level)| GrantEntry {
                    module: *module,
                    level: *level,
                })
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
    let cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    (user.user_id, cookie)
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

/// La scheda «Presenza» della pagina, se c'è.
fn presence_card(html: &str) -> Option<&str> {
    let start = html.find("data-name=\"PresenceCard\"")?;
    let card = &html[start..];
    let end = card
        .find("data-name=\"PresenceCodes\"")
        .unwrap_or(card.len());
    Some(&card[..end])
}

#[tokio::test]
async fn presence_card_follows_the_permissions() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let (_, none) = user_with(
        &fixture.state,
        "senza",
        &[(Module::Extensions, Level::Lettura)],
    )
    .await;
    let (_, reader) = user_with(
        &fixture.state,
        "lettore",
        &[
            (Module::Extensions, Level::Lettura),
            (Module::Presence, Level::Lettura),
        ],
    )
    .await;
    let (_, writer) = user_with(
        &fixture.state,
        "scrittore",
        &[
            (Module::Extensions, Level::Lettura),
            (Module::Presence, Level::Scrittura),
        ],
    )
    .await;

    // Senza `Presence`: nessuna scheda.
    let html = page(&router, "/acme/admin/extensions/100", &none).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(presence_card(&html.body).is_none(), "{}", html.body);

    // `Lettura`: la scheda in sola lettura, sotto il follow-me.
    let html = page(&router, "/acme/admin/extensions/100", &reader).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    let card = presence_card(&html.body).expect("scheda della presenza");
    for expected in [
        ">Presenza<",
        "Non disturbare: non attivo",
        "Stato: Disponibile",
    ] {
        assert!(card.contains(expected), "{expected}: {card}");
    }
    assert!(!card.contains("data-name=\"Switch\""), "{card}");
    assert!(!card.contains("name=\"status\""), "{card}");
    assert!(html.body.contains("*76 inverte, *78 attiva, *79 disattiva"));
    let follow_me = html
        .body
        .find("data-name=\"FollowMeCard\"")
        .expect("follow-me");
    let presence = html.body.find("data-name=\"PresenceCard\"").unwrap();
    assert!(follow_me < presence, "la scheda va sotto il follow-me");

    // `Scrittura`: interruttore e scelta dello stato.
    let html = page(&router, "/acme/admin/extensions/100", &writer).await;
    let card = presence_card(&html.body).expect("scheda della presenza");
    assert!(card.contains("data-name=\"Switch\""), "{card}");
    assert!(card.contains("Non disturbare"), "{card}");
    assert!(card.contains("name=\"status\""), "{card}");
    for (_, label) in yggdrasil_ui::pages::presence::PRESENCE_STATUSES {
        assert!(card.contains(label), "{label}: {card}");
    }
    assert!(card.contains("Cambia stato"), "{card}");

    // Le server function seguono gli stessi livelli.
    let read = call(&router, "presence_get", "tenant=acme&number=100", &reader).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    assert_eq!(read.json()["status"], "available");
    let denied = call(&router, "presence_get", "tenant=acme&number=100", &none).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    let denied = call(
        &router,
        "presence_set_dnd",
        "tenant=acme&number=100&dnd=true",
        &reader,
    )
    .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert!(fixture.astdb.key("100").is_none());
    // Un interno che non c'è: nessuna presenza.
    let missing = call(&router, "presence_get", "tenant=acme&number=999", &reader).await;
    assert_eq!(missing.status, StatusCode::OK, "{}", missing.body);
    assert!(missing.json().is_null());
}

#[tokio::test]
async fn set_dnd_from_panel() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let context = tenant(&fixture.state);
    let (user_id, writer) = user_with(
        &fixture.state,
        "scrittore",
        &[
            (Module::Extensions, Level::Lettura),
            (Module::Presence, Level::Scrittura),
        ],
    )
    .await;

    let on = call(
        &router,
        "presence_set_dnd",
        "tenant=acme&number=101&dnd=true",
        &writer,
    )
    .await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.body);
    let view = on.json();
    assert_eq!(view["dnd"], true);
    assert_eq!(view["dnd_source"], "panel");
    assert!(view["dnd_changed_at"].is_string(), "{view}");
    assert_eq!(fixture.astdb.key("101").as_deref(), Some("1"));
    assert_eq!(*fixture.astdb.sources.lock().unwrap(), vec!["panel"]);
    let stored = yggdrasil_telephony::presence::get(&context.db, "101")
        .await
        .unwrap();
    assert!(stored.dnd);
    assert_eq!(stored.dnd_source, Some(PresenceSource::Panel));

    let status = call(
        &router,
        "presence_set_status",
        "tenant=acme&number=101&status=meeting",
        &writer,
    )
    .await;
    assert_eq!(status.status, StatusCode::OK, "{}", status.body);
    assert_eq!(status.json()["status"], "meeting");
    let stored = yggdrasil_telephony::presence::get(&context.db, "101")
        .await
        .unwrap();
    assert_eq!(stored.status, PresenceStatus::Meeting);

    // Audit dei cambi veri, con l'utente della sessione.
    let entries: Vec<(String, String, String)> = audit::list(&context.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action.starts_with("presence."))
        .map(|entry| (entry.user, entry.action, entry.subject))
        .collect();
    assert!(
        entries.contains(&(
            user_id.clone(),
            "presence.dnd".to_string(),
            "extension 101 dnd true".to_string()
        )),
        "{entries:?}"
    );
    assert!(
        entries.contains(&(
            user_id.clone(),
            "presence.status".to_string(),
            "extension 101 status meeting".to_string()
        )),
        "{entries:?}"
    );

    // Lo stesso valore: la richiesta va comunque ad Asterisk, nessun audit.
    let again = call(
        &router,
        "presence_set_dnd",
        "tenant=acme&number=101&dnd=true",
        &writer,
    )
    .await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.body);
    assert_eq!(fixture.astdb.sources.lock().unwrap().len(), 2);
    let dnd_entries = audit::list(&context.db)
        .await
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action == "presence.dnd")
        .count();
    assert_eq!(dnd_entries, 1);

    // Uno stato sconosciuto resta sul suo campo.
    let bad = call(
        &router,
        "presence_set_status",
        "tenant=acme&number=101&status=boh",
        &writer,
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.body);
    assert_eq!(bad.json()["field"], "status");

    // La pagina mostra l'origine dell'ultimo cambio.
    let html = page(&router, "/acme/admin/extensions/101", &writer).await;
    let card = presence_card(&html.body).expect("scheda");
    assert!(card.contains("dal pannello"), "{card}");
    assert!(card.contains("data-state=\"checked\""), "{card}");
}

#[tokio::test]
async fn unavailable_message() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let (_, writer) = user_with(
        &fixture.state,
        "scrittore",
        &[(Module::Presence, Level::Scrittura)],
    )
    .await;
    fixture.astdb.down.store(true, Ordering::SeqCst);
    let reply = call(
        &router,
        "presence_set_dnd",
        "tenant=acme&number=100&dnd=true",
        &writer,
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        reply.body
    );
    assert_eq!(
        reply.json()["message"],
        yggdrasil_ui::server::PRESENCE_ASTERISK_DOWN
    );
    assert!(
        yggdrasil_ui::server::MANAGE_MESSAGES
            .contains(&yggdrasil_ui::server::PRESENCE_ASTERISK_DOWN),
        "il messaggio esce verso il browser"
    );
    // Lo stato manuale non chiede Asterisk.
    let status = call(
        &router,
        "presence_set_status",
        "tenant=acme&number=100&status=away",
        &writer,
    )
    .await;
    assert_eq!(status.status, StatusCode::OK, "{}", status.body);
}

#[tokio::test]
async fn dnd_badge_in_the_list() {
    let fixture = fixture().await;
    let router = ui::router(fixture.state.clone());
    let (_, writer) = user_with(
        &fixture.state,
        "scrittore",
        &[(Module::Presence, Level::Scrittura)],
    )
    .await;
    let on = call(
        &router,
        "presence_set_dnd",
        "tenant=acme&number=102&dnd=true",
        &writer,
    )
    .await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.body);

    let (_, lister) = user_with(
        &fixture.state,
        "elenco",
        &[
            (Module::Extensions, Level::Elenco),
            (Module::Presence, Level::Elenco),
        ],
    )
    .await;
    let rows = call(&router, "presence_list", "tenant=acme", &lister).await;
    assert_eq!(rows.status, StatusCode::OK, "{}", rows.body);
    let rows = rows.json();
    let dnd: Vec<&str> = rows
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["dnd"] == true)
        .map(|row| row["extension"].as_str().unwrap())
        .collect();
    assert_eq!(dnd, vec!["102"]);
    assert_eq!(rows.as_array().unwrap().len(), 3);

    let html = page(&router, "/acme/admin/extensions", &lister).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    // La griglia può disegnare la cella più volte: ogni distintivo sta
    // accanto al 102, nessuno accanto agli altri.
    let badges: Vec<usize> = html
        .body
        .match_indices("data-name=\"DndBadge\"")
        .map(|(at, _)| at)
        .collect();
    assert!(!badges.is_empty(), "{}", html.body);
    for at in badges {
        assert!(
            html.body[..at].ends_with(">102<span "),
            "distintivo fuori dal 102: {}",
            &html.body[at.saturating_sub(80)..at]
        );
    }

    // Senza `Presence: Elenco` nessun distintivo e nessun elenco.
    let (_, plain) = user_with(
        &fixture.state,
        "semplice",
        &[(Module::Extensions, Level::Elenco)],
    )
    .await;
    let html = page(&router, "/acme/admin/extensions", &plain).await;
    assert_eq!(html.status, StatusCode::OK, "{}", html.body);
    assert!(
        !html.body.contains("data-name=\"DndBadge\""),
        "{}",
        html.body
    );
    let denied = call(&router, "presence_list", "tenant=acme", &plain).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}

/// Il tipo di tasto «Non disturbare» fra i codici di servizio della pagina
/// dei tasti, e i testi della scheda, sono quelli del dominio.
#[test]
fn dnd_key_kind_and_labels_match_the_domain() {
    let dnd = yggdrasil_ui::phones::SERVICE_CODES
        .iter()
        .find(|(value, _, _)| *value == "dnd")
        .expect("tipo di tasto «Non disturbare»");
    assert_eq!(dnd.1, ServiceCode::Dnd.code());
    assert_eq!(dnd.2, ServiceCode::Dnd.default_label());
    assert_eq!(
        serde_json::to_value(ServiceCode::Dnd).unwrap(),
        serde_json::json!("dnd")
    );
    assert_eq!(
        yggdrasil_ui::phones::service_code_label("dnd"),
        "Non disturbare (*76)"
    );
    let statuses: Vec<(&str, &str)> = PresenceStatus::ALL
        .iter()
        .map(|status| (status.as_str(), status.label_it()))
        .collect();
    assert_eq!(
        statuses,
        yggdrasil_ui::pages::presence::PRESENCE_STATUSES.to_vec()
    );
    let sources: Vec<(&str, &str)> = PresenceSource::ALL
        .iter()
        .map(|source| (source.as_str(), source.label_it()))
        .collect();
    assert_eq!(
        sources,
        yggdrasil_ui::pages::presence::PRESENCE_SOURCES.to_vec()
    );
}
