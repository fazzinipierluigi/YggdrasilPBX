//! Server function della Web CTI (Fase 4, pezzo 11, Task 3, spec §7, §11-§14,
//! §17-§19), chiamate attraverso `ui::router` come farebbe il browser: ogni
//! funzione lavora sul solo interno dell'utente della sessione, con i testi
//! chiusi del §19. MongoDB è reale (sotto `flock`); AstDB e la coda dei
//! comandi sulle chiamate sono finti in memoria.

use crate::call_control_service::{EXTERNAL, extensions, handle, register, snapshot};
use crate::users_service::{Fx, add_role, add_user, fixture};

use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::unbounded_channel;
use tower::ServiceExt;
use yggdrasil_acl::{Level, Module};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_server::auth::SESSION_COOKIE_NAME;
use yggdrasil_server::calls::{CallControlLink, CallOrigin, Command, ControlMessage};
use yggdrasil_server::events::bus::SnapshotChange;
use yggdrasil_server::events::model::{ExtensionDevices, ExtensionStateData, ExtensionStatus};
use yggdrasil_server::services::astdb::{AstDb, AstDbFuture, DndOp, DndReply, HotDesk};
use yggdrasil_server::services::audit;
use yggdrasil_server::ui;
use yggdrasil_server::{ClientAddr, ClientScheme};
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, OutcomeKind, Party, PartyKind};
use yggdrasil_telephony::cdr::store::insert_record;
use yggdrasil_telephony::contacts::{
    ContactFields, ContactNumber, ContactStore, NumberType, link_user,
};
use yggdrasil_telephony::extension::EXTENSIONS_COLLECTION;
use yggdrasil_telephony::provisioning::directory::{DirectorySettings, store};
use yggdrasil_telephony::voicemail::{Secret, VoicemailBox, set_box};
use yggdrasil_ui::cti as text;

const CTI: (Module, Level) = (Module::WebCti, Level::Scrittura);

// ------------------------------------------------------------ attrezzi ----

/// AstDB in memoria: le chiavi del non disturbare e l'origine di ogni
/// richiesta a `ygg-dnd`.
#[derive(Default)]
struct Memory {
    db: Mutex<BTreeMap<String, String>>,
    sources: Mutex<Vec<String>>,
}

impl Memory {
    fn dnd_key(&self, number: &str) -> Option<String> {
        self.db
            .lock()
            .unwrap()
            .get(&format!("ygg/acme/dnd/{number}"))
            .cloned()
    }
}

impl AstDb for Memory {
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
            let key = format!("ygg/{slug}/dnd/{extension}");
            let mut db = self.db.lock().unwrap();
            if matches!(op, DndOp::Clear) {
                let prev = db.remove(&key).as_deref() == Some("1");
                return Ok(DndReply {
                    req: "r".to_string(),
                    dnd: false,
                    prev,
                });
            }
            self.sources.lock().unwrap().push(source.to_string());
            let prev = db.get(&key).map(String::as_str) == Some("1");
            let dnd = matches!(op, DndOp::On);
            db.insert(key, if dnd { "1" } else { "0" }.to_string());
            Ok(DndReply {
                req: "r".to_string(),
                dnd,
                prev,
            })
        })
    }

    fn dnd_desk<'a>(&'a self, _slug: &'a str, _desk: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// Un comando arrivato al dispatcher finto.
#[derive(Debug, Clone, PartialEq)]
struct Received {
    call_id: String,
    extension: Option<String>,
    command: Command,
}

/// Dispatcher finto della coda dei comandi: registra i click-to-call (con il
/// numero) e i comandi; risponde col successo o, una volta, con l'errore
/// messo in `next_error`.
#[derive(Clone, Default)]
struct Dispatcher {
    originated: Arc<Mutex<Vec<(String, String)>>>,
    received: Arc<Mutex<Vec<Received>>>,
    next_error: Arc<Mutex<Option<yggdrasil_server::calls::CommandError>>>,
}

impl Dispatcher {
    fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }

    fn originated(&self) -> Vec<(String, String)> {
        self.originated.lock().unwrap().clone()
    }
}

fn attach(fx: &Fx) -> Dispatcher {
    let (sender, mut receiver) = unbounded_channel();
    fx.state
        .services
        .attach_call_control(Some(CallControlLink::new(sender)));
    let fake = Dispatcher::default();
    let registry = fx.state.services.calls().clone();
    let events = fx.state.services.events().clone();
    let shared = fake.clone();
    tokio::spawn(async move {
        let mut n = 0u64;
        while let Some(message) = receiver.recv().await {
            n += 1;
            let error = shared.next_error.lock().unwrap().take();
            match message {
                ControlMessage::Originate(request) => {
                    let id = format!("ygg-c2c-{n:016x}");
                    shared
                        .originated
                        .lock()
                        .unwrap()
                        .push((request.extension.clone(), request.to.clone()));
                    if let Some(error) = error {
                        let _ = request.reply.send(Err(error));
                        continue;
                    }
                    registry.register(handle(&request.tenant, &id, CallOrigin::ClickToCall));
                    let _ = request.reply.send(Ok(id));
                }
                ControlMessage::Command(request) => {
                    // Come la sessione vera: chi non è una parte della
                    // chiamata (né ha messo in attesa) è rifiutato.
                    if let Some(own) = request.extension.as_deref() {
                        let held = registry
                            .find(&request.tenant, &request.call_id)
                            .and_then(|call| call.held_by);
                        let party = |full: &Value| {
                            ["caller", "callee"].iter().any(|side| {
                                full[side]["kind"] == "extension" && full[side]["number"] == own
                            })
                        };
                        let mine =
                            held.as_deref() == Some(own)
                                || events.snapshot(&request.tenant).calls.iter().any(
                                    |(full, _)| {
                                        full["id"] == request.call_id.as_str() && party(full)
                                    },
                                );
                        if !mine {
                            let _ = request
                                .reply
                                .send(Err(yggdrasil_server::calls::CommandError::NotAParty));
                            continue;
                        }
                    }
                    shared.received.lock().unwrap().push(Received {
                        call_id: request.call_id.clone(),
                        extension: request.extension.clone(),
                        command: request.command.clone(),
                    });
                    if let Some(error) = error {
                        let _ = request.reply.send(Err(error));
                        continue;
                    }
                    if request.command == Command::Hangup
                        && let Some(call) = registry.find(&request.tenant, &request.call_id)
                    {
                        registry.unregister(&call.bridge_id);
                    }
                    let _ = request.reply.send(Ok(()));
                }
            }
        }
    });
    fake
}

struct Env {
    fx: Fx,
    router: axum::Router,
    astdb: Arc<Memory>,
}

/// Tenant `acme` con gli interni 100 (A), 101 (B) e 102 (C), AstDB finto.
async fn env() -> Env {
    let mut fx = fixture().await;
    let astdb = Arc::new(Memory::default());
    let backend: Arc<dyn AstDb> = astdb.clone();
    fx.state.hotdesk = HotDesk::new(Some(backend));
    extensions(&fx, &["100", "101", "102"]).await;
    let router = ui::router(fx.state.clone());
    Env { fx, router, astdb }
}

/// Utente con un ruolo proprio fatto delle grant date, legato a `ext` se c'è:
/// id e cookie della sessione.
async fn user(
    env: &Env,
    name: &str,
    grants: &[(Module, Level)],
    ext: Option<&str>,
) -> (String, String) {
    let fx = &env.fx;
    let role = format!("r-{name}");
    add_role(fx, &role, 10, grants).await;
    let id = add_user(fx, name, &[role.as_str()]).await;
    if let Some(ext) = ext {
        link_user(&fx.tenant.db, ext, Some(&id)).await.unwrap();
    }
    let session = create_session(
        &fx.tenant.db,
        TENANT_SESSIONS_COLLECTION,
        &id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let response = SignedCookieJar::new(fx.state.key.clone())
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
    (id, cookie)
}

struct Reply {
    status: StatusCode,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|error| panic!("{error}: {}", self.body))
    }

    /// Il messaggio di un errore (`ManageError`).
    fn message(&self) -> String {
        self.json()["message"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }
}

fn enc(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// Chiamata di una server function come la fa il client WASM.
async fn call(env: &Env, function: &str, body: &str, cookie: &str) -> Reply {
    let response = env
        .router
        .clone()
        .oneshot(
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
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

fn now_ms() -> i64 {
    DateTime::now().timestamp_millis()
}

fn party(kind: PartyKind, number: &str) -> Party {
    Party {
        kind,
        number: number.to_string(),
        name: None,
        e164: None,
        country: None,
        contact: None,
    }
}

/// Chiamata dal numero esterno `number` all'interno `to`, dopo il legame.
fn external_in(id: &str, number: &str, to: &str, offset_ms: i64) -> CdrRecord {
    let mut external = party(PartyKind::External, number);
    external.e164 = Some(number.to_string());
    external.name = Some("Rossi".to_string());
    let started = now_ms() + offset_ms;
    CdrRecord {
        id: id.to_string(),
        started_at: DateTime::from_millis(started),
        answered_at: None,
        ended_at: DateTime::from_millis(started + 10_000),
        total_ms: 10_000,
        talk_ms: 4_000,
        direction: Direction::Inbound,
        caller: external,
        callee: party(PartyKind::Extension, to),
        outcome: OutcomeKind::Answered,
        answered_by: None,
        incomplete: false,
        steps: vec![],
        search_numbers: vec![number.to_string()],
        search_extensions: vec![to.to_string()],
    }
}

fn spool(fx: &Fx) -> std::path::PathBuf {
    yggdrasil_asterisk_supervisor::voicemail_spool_dir(&fx.state.asterisk_data_dir)
}

fn put_message(spool: &Path, number: &str, folder: &str, index: u32, origtime: i64, caller: &str) {
    let dir = spool.join("tenant-acme").join(number).join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("msg{index:04}.txt")),
        format!(
            ";\n; Message Information file\n;\n[message]\norigmailbox={number}\ncallerid={caller}\norigtime={origtime}\nduration=12\n"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join(format!("msg{index:04}.wav")),
        b"RIFF0123456789abcdef",
    )
    .unwrap();
}

async fn enable_box(fx: &Fx, number: &str) {
    let mailbox = VoicemailBox {
        enabled: true,
        pin: Secret::new("4321"),
        ..VoicemailBox::new(number)
    };
    set_box(&fx.tenant.db, &mailbox).await.unwrap();
}

fn contact(first: &str, number: &str) -> ContactFields {
    ContactFields {
        first_name: first.to_string(),
        last_name: "Rossi".to_string(),
        numbers: vec![ContactNumber {
            r#type: NumberType::Ufficio,
            number: number.to_string(),
        }],
        ..ContactFields::default()
    }
}

async fn directory(fx: &Fx, enabled: bool, shared: bool) {
    store::save_directory_settings(
        &fx.tenant.db,
        &DirectorySettings {
            enabled,
            shared,
            ..DirectorySettings::default()
        },
        "amministratore",
    )
    .await
    .unwrap();
}

async fn audit_pairs(fx: &Fx) -> Vec<(String, String, String)> {
    audit::list(&fx.tenant.db)
        .await
        .unwrap()
        .into_iter()
        .map(|entry| (entry.user, entry.action, entry.subject))
        .collect()
}

// -------------------------------------------------------------- test ----

/// Senza interno collegato le 13 funzioni che agiscono o leggono dati
/// dell'interno rispondono col testo chiuso; la panoramica dice
/// `extension: null` e la rubrica non usa l'interno.
#[tokio::test]
async fn every_fn_needs_extension() {
    let env = env().await;
    let (_, cookie) = user(&env, "senza", &[CTI], None).await;
    let history = "tenant=acme&period=7d&direction=&outcome=&search=&after=";
    for (function, body) in [
        ("ui_cti_set_dnd", "tenant=acme&dnd=true"),
        ("ui_cti_set_status", "tenant=acme&status=away"),
        ("ui_cti_dial", "tenant=acme&to=101"),
        ("ui_cti_hangup", "tenant=acme&call_id=c1"),
        ("ui_cti_hold", "tenant=acme&call_id=c1"),
        ("ui_cti_resume", "tenant=acme&call_id=c1"),
        (
            "ui_cti_transfer",
            "tenant=acme&call_id=c1&to=101&mode=blind",
        ),
        ("ui_cti_transfer_complete", "tenant=acme&call_id=c1"),
        ("ui_cti_transfer_cancel", "tenant=acme&call_id=c1"),
        ("ui_cti_history", history),
        ("ui_cti_voicemail", "tenant=acme"),
        ("ui_cti_voicemail_mark", "tenant=acme&id=m1&read=true"),
        ("ui_cti_voicemail_delete", "tenant=acme&id=m1"),
    ] {
        let reply = call(&env, function, body, &cookie).await;
        assert!(reply.status.is_client_error(), "{function}: {}", reply.body);
        assert_eq!(reply.message(), text::ERR_NO_EXTENSION, "{function}");
    }

    let overview = call(&env, "ui_cti_overview", "tenant=acme", &cookie).await;
    assert_eq!(overview.status, StatusCode::OK, "{}", overview.body);
    let view = overview.json();
    assert!(view["extension"].is_null(), "{view}");
    assert_eq!(view["calls"], json!([]));
    assert_eq!(view["voicemail_new"], 0);

    // La rubrica personale non usa l'interno; la aziendale non è pubblicata.
    let personal = call(
        &env,
        "ui_cti_contacts",
        "tenant=acme&source=personal&search=&after=",
        &cookie,
    )
    .await;
    assert_eq!(personal.status, StatusCode::OK, "{}", personal.body);
    assert_eq!(personal.json()["available"], true);
    let shared = call(
        &env,
        "ui_cti_contacts",
        "tenant=acme&source=shared&search=&after=",
        &cookie,
    )
    .await;
    assert_eq!(shared.status, StatusCode::OK, "{}", shared.body);
    assert_eq!(shared.json()["available"], false);
}

#[tokio::test]
async fn overview_shape() {
    let env = env().await;
    let fx = &env.fx;
    let (_, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    fx.state.services.events().set_available(true);
    fx.state.services.events().update_snapshot(
        "acme",
        SnapshotChange::Extension(ExtensionStateData {
            extension: "100".to_string(),
            name: "Interno 100".to_string(),
            registered: true,
            devices: ExtensionDevices {
                phone: true,
                browser: false,
            },
            status: ExtensionStatus::Busy,
            ringing: false,
            dnd: false,
            desk: None,
        }),
    );
    register(fx, handle("acme", "c-own", CallOrigin::Phone));
    snapshot(fx, "c-own", ("extension", "100"), ("external", EXTERNAL));
    // Una chiamata di B e C: non compare.
    snapshot(fx, "c-bc", ("extension", "101"), ("extension", "102"));
    enable_box(fx, "100").await;
    put_message(&spool(fx), "100", "INBOX", 0, 1_700_000_100, "<101>");

    let reply = call(&env, "ui_cti_overview", "tenant=acme", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let view = reply.json();
    assert_eq!(view["extension"]["number"], "100");
    assert_eq!(view["extension"]["name"], "Interno 100");
    assert_eq!(view["state"]["status"], "busy");
    assert_eq!(view["state"]["registered"], true);
    assert_eq!(view["available"], true);
    assert_eq!(view["presence"]["dnd"], false);
    assert_eq!(view["presence"]["status"], "available");
    assert_eq!(view["voicemail_new"], 1);
    let calls = view["calls"].as_array().unwrap();
    assert_eq!(calls.len(), 1, "{view}");
    assert_eq!(calls[0]["id"], "c-own");
    assert_eq!(calls[0]["direction"], "out");
    assert_eq!(calls[0]["state"], "talking");
    assert_eq!(calls[0]["controllable"], true);
    assert_eq!(calls[0]["held_by_me"], false);
    // Date in RFC 3339.
    let started = calls[0]["started_at"].as_str().unwrap();
    assert!(DateTime::parse_rfc3339_str(started).is_ok(), "{started}");
}

/// Presenza dal pannello, solo sull'interno della sessione, con le voci
/// d'audit di oggi e l'utente come attore, anche per chi ha `Presence` sul
/// tenant.
#[tokio::test]
async fn set_dnd_and_status_panel_only() {
    let env = env().await;
    let (user_id, cookie) = user(
        &env,
        "mario",
        &[CTI, (Module::Presence, Level::Scrittura)],
        Some("100"),
    )
    .await;

    let on = call(&env, "ui_cti_set_dnd", "tenant=acme&dnd=true", &cookie).await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.body);
    let view = on.json();
    assert_eq!(view["dnd"], true);
    assert_eq!(view["dnd_source"], "panel");
    let changed = view["dnd_changed_at"].as_str().unwrap();
    assert!(DateTime::parse_rfc3339_str(changed).is_ok(), "{changed}");
    assert_eq!(env.astdb.dnd_key("100").as_deref(), Some("1"));
    assert_eq!(env.astdb.dnd_key("101"), None);
    assert_eq!(*env.astdb.sources.lock().unwrap(), vec!["panel"]);
    let stored = yggdrasil_telephony::presence::get(&env.fx.tenant.db, "100")
        .await
        .unwrap();
    assert!(stored.dnd);

    let status = call(
        &env,
        "ui_cti_set_status",
        "tenant=acme&status=meeting",
        &cookie,
    )
    .await;
    assert_eq!(status.status, StatusCode::OK, "{}", status.body);
    assert_eq!(status.json()["status"], "meeting");

    let entries = audit_pairs(&env.fx).await;
    assert!(
        entries.contains(&(
            user_id.clone(),
            "presence.dnd".to_string(),
            "extension 100 dnd true".to_string()
        )),
        "{entries:?}"
    );
    assert!(
        entries.contains(&(
            user_id.clone(),
            "presence.status".to_string(),
            "extension 100 status meeting".to_string()
        )),
        "{entries:?}"
    );
    // Nessuna azione nuova: solo quelle della presenza.
    assert!(
        entries
            .iter()
            .all(|(_, action, _)| action == "presence.dnd" || action == "presence.status"),
        "{entries:?}"
    );

    // Uno stato sconosciuto: testo chiuso, nessun servizio, nessun audit nuovo.
    let before = audit_pairs(&env.fx).await.len();
    let bad = call(
        &env,
        "ui_cti_set_status",
        "tenant=acme&status=vacanza",
        &cookie,
    )
    .await;
    assert!(bad.status.is_client_error(), "{}", bad.body);
    assert_eq!(bad.message(), text::ERR_INVALID_STATUS);
    assert_eq!(audit_pairs(&env.fx).await.len(), before);
    let stored = yggdrasil_telephony::presence::get(&env.fx.tenant.db, "100")
        .await
        .unwrap();
    assert_eq!(stored.status.as_str(), "meeting");
}

#[tokio::test]
async fn dial_cleans_and_maps_errors() {
    let env = env().await;
    let (user_id, cookie) = user(&env, "mario", &[CTI], Some("100")).await;

    // Senza la coda dei comandi (ARI giù): il testo del centralino.
    let down = call(&env, "ui_cti_dial", "tenant=acme&to=101", &cookie).await;
    assert_eq!(
        down.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        down.body
    );
    assert_eq!(down.message(), text::ERR_PBX_DOWN);

    let dispatcher = attach(&env.fx);
    // Numero non componibile: testo del numero non valido, nessun servizio.
    for bad in ["12ab", "", "+", "1234567890123456789012345678901234567"] {
        let reply = call(
            &env,
            "ui_cti_dial",
            &format!("tenant=acme&to={}", enc(bad)),
            &cookie,
        )
        .await;
        assert!(reply.status.is_client_error(), "{bad}: {}", reply.body);
        assert_eq!(reply.message(), text::ERR_INVALID_NUMBER, "{bad}");
    }
    assert!(dispatcher.originated().is_empty());

    // Numero sporco ripulito prima del servizio.
    let ok = call(
        &env,
        "ui_cti_dial",
        &format!("tenant=acme&to={}", enc(" +39 (06) 99-88.77/56 ")),
        &cookie,
    )
    .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.body);
    assert_eq!(
        dispatcher.originated(),
        [("100".to_string(), "+390699887756".to_string())]
    );
    let entries = audit_pairs(&env.fx).await;
    assert!(
        entries
            .iter()
            .any(|(who, action, _)| who == &user_id && action == "calls.click_to_call"),
        "{entries:?}"
    );

    // Il primo squilla ancora: il secondo click-to-call è in attesa.
    let again = call(&env, "ui_cti_dial", "tenant=acme&to=101", &cookie).await;
    assert!(again.status.is_client_error(), "{}", again.body);
    assert_eq!(again.message(), text::ERR_DIAL_PENDING);
    assert_eq!(dispatcher.originated().len(), 1);
}

#[tokio::test]
async fn dial_extension_that_cannot_dial() {
    let env = env().await;
    let (_, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    attach(&env.fx);
    // Un interno con l'endpoint chiuso non può avviare chiamate.
    env.fx
        .tenant
        .db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .update_one(doc! {"_id": "100"}, doc! {"$set": {"hot_desk": true}})
        .await
        .unwrap();
    let reply = call(&env, "ui_cti_dial", "tenant=acme&to=101", &cookie).await;
    assert!(reply.status.is_client_error(), "{}", reply.body);
    assert_eq!(reply.message(), text::ERR_EXTENSION_CANNOT_DIAL);
}

#[tokio::test]
async fn commands_on_own_call() {
    let env = env().await;
    let fx = &env.fx;
    let (user_id, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    let dispatcher = attach(fx);
    register(fx, handle("acme", "c1", CallOrigin::Phone));
    snapshot(fx, "c1", ("extension", "100"), ("external", EXTERNAL));

    let run = |function: &'static str, extra: &'static str| {
        let cookie = cookie.clone();
        let env = &env;
        async move {
            call(
                env,
                function,
                &format!("tenant=acme&call_id=c1{extra}"),
                &cookie,
            )
            .await
        }
    };
    for reply in [
        run("ui_cti_hold", "").await,
        run("ui_cti_resume", "").await,
        run("ui_cti_transfer", "&to=1%200%201&mode=blind").await,
        run("ui_cti_transfer", "&to=102&mode=attended").await,
        run("ui_cti_transfer_complete", "").await,
        run("ui_cti_transfer_cancel", "").await,
    ] {
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }
    let commands: Vec<Command> = dispatcher
        .received()
        .into_iter()
        .map(|r| r.command)
        .collect();
    assert_eq!(
        commands,
        [
            Command::Hold,
            Command::Resume,
            Command::Transfer {
                to: "101".to_string(),
                mode: yggdrasil_server::calls::TransferMode::Blind,
            },
            Command::Transfer {
                to: "102".to_string(),
                mode: yggdrasil_server::calls::TransferMode::Attended,
            },
            Command::Complete,
            Command::Cancel,
        ]
    );
    // Sempre il proprio interno, mai uno dato dal browser.
    assert!(
        dispatcher
            .received()
            .iter()
            .all(|r| r.call_id == "c1" && r.extension.as_deref().is_none_or(|e| e == "100"))
    );

    // Il riaggancio chiude la chiamata, con l'audit dell'utente.
    let hangup = run("ui_cti_hangup", "").await;
    assert_eq!(hangup.status, StatusCode::OK, "{}", hangup.body);
    assert_eq!(
        dispatcher.received().last().unwrap().command,
        Command::Hangup
    );
    assert!(fx.state.services.calls().find("acme", "c1").is_none());
    let entries = audit_pairs(fx).await;
    assert!(
        entries
            .iter()
            .any(|(who, action, _)| who == &user_id && action == "calls.hangup"),
        "{entries:?}"
    );
}

#[tokio::test]
async fn command_errors_are_closed_texts() {
    let env = env().await;
    let fx = &env.fx;
    let (_, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    let dispatcher = attach(fx);
    register(fx, handle("acme", "c1", CallOrigin::Phone));
    snapshot(fx, "c1", ("extension", "100"), ("external", EXTERNAL));
    let body = "tenant=acme&call_id=c1";

    // Destinazione del trasferimento non valida: il suo testo.
    for (to, mode) in [("12ab", "blind"), ("", "attended")] {
        let reply = call(
            &env,
            "ui_cti_transfer",
            &format!("{body}&to={}&mode={mode}", enc(to)),
            &cookie,
        )
        .await;
        assert!(reply.status.is_client_error(), "{to}: {}", reply.body);
        assert_eq!(reply.message(), text::ERR_INVALID_TRANSFER, "{to}");
    }
    // Un modo diverso da `blind` e `attended`: «Filtro non valido.», senza servizio.
    for mode in ["", "Blind", "boh"] {
        let reply = call(
            &env,
            "ui_cti_transfer",
            &format!("{body}&to=101&mode={mode}"),
            &cookie,
        )
        .await;
        assert!(reply.status.is_client_error(), "{mode}: {}", reply.body);
        assert_eq!(reply.message(), text::ERR_INVALID_FILTER, "{mode}");
    }
    assert!(dispatcher.received().is_empty());

    // Il dispatcher rifiuta con un errore della libreria: mai il suo testo.
    *dispatcher.next_error.lock().unwrap() =
        Some(yggdrasil_server::calls::CommandError::NotAnswered);
    let reply = call(&env, "ui_cti_hold", body, &cookie).await;
    assert!(!reply.status.is_success(), "{}", reply.body);
    assert_eq!(reply.message(), yggdrasil_ui::server::SERVICE_UNAVAILABLE);
    // La sessione non risponde del tutto: il centralino.
    *dispatcher.next_error.lock().unwrap() =
        Some(yggdrasil_server::calls::CommandError::Unavailable);
    let reply = call(&env, "ui_cti_hold", body, &cookie).await;
    assert_eq!(reply.message(), text::ERR_PBX_DOWN);

    // Una chiamata che non passa dal centralino (solo nell'istantanea).
    snapshot(fx, "c-fb", ("external", EXTERNAL), ("extension", "100"));
    let reply = call(&env, "ui_cti_hold", "tenant=acme&call_id=c-fb", &cookie).await;
    assert!(reply.status.is_client_error(), "{}", reply.body);
    assert_eq!(reply.message(), text::ERR_NOT_CONTROLLABLE);
}

/// Review Focus 1: id di un altro interno, assenti o malformati ricevono
/// sempre lo stesso testo e lo stesso stato, senza toccare la chiamata e,
/// se malformati, senza chiamare il servizio.
#[tokio::test]
async fn foreign_ids_uniform_text() {
    let env = env().await;
    let fx = &env.fx;
    let (_, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    let dispatcher = attach(fx);
    // Chiamata registrata fra B e C.
    register(fx, handle("acme", "c-bc", CallOrigin::Phone));
    snapshot(fx, "c-bc", ("extension", "101"), ("extension", "102"));

    let long = "x".repeat(10_000);
    let ids = ["c-bc", "assente", "../x", "", long.as_str(), "a b", "a/b"];
    let mut statuses = Vec::new();
    for function in [
        "ui_cti_hangup",
        "ui_cti_hold",
        "ui_cti_resume",
        "ui_cti_transfer_complete",
        "ui_cti_transfer_cancel",
        "ui_cti_transfer",
    ] {
        for id in ids {
            let extra = if function == "ui_cti_transfer" {
                "&to=101&mode=blind"
            } else {
                ""
            };
            let reply = call(
                &env,
                function,
                &format!("tenant=acme&call_id={}{extra}", enc(id)),
                &cookie,
            )
            .await;
            assert_eq!(
                reply.message(),
                text::ERR_CALL_GONE,
                "{function} {}",
                id.len()
            );
            statuses.push(reply.status);
        }
    }
    statuses.dedup();
    assert_eq!(statuses.len(), 1, "stato diverso fra id: {statuses:?}");
    assert!(statuses[0].is_client_error());
    assert_ne!(statuses[0], StatusCode::FORBIDDEN);
    // Nessun comando è arrivato alla coda; la chiamata di B e C è ancora lì.
    assert!(dispatcher.received().is_empty());
    assert!(fx.state.services.calls().find("acme", "c-bc").is_some());

    // Lo stesso per i messaggi: id altrui, assenti o malformati.
    enable_box(fx, "100").await;
    enable_box(fx, "101").await;
    put_message(&spool(fx), "100", "INBOX", 0, 1_700_000_100, "<102>");
    put_message(&spool(fx), "101", "INBOX", 0, 1_700_000_200, "<102>");
    let theirs =
        yggdrasil_server::services::voicemail::messages(&fx.state, &fx.tenant, "101", true)
            .await
            .unwrap()
            .remove(0)
            .id;
    let mut message_statuses = Vec::new();
    for function in ["ui_cti_voicemail_mark", "ui_cti_voicemail_delete"] {
        for id in [theirs.as_str(), "assente", "../x", "", long.as_str()] {
            let extra = if function == "ui_cti_voicemail_mark" {
                "&read=true"
            } else {
                ""
            };
            let reply = call(
                &env,
                function,
                &format!("tenant=acme&id={}{extra}", enc(id)),
                &cookie,
            )
            .await;
            assert_eq!(
                reply.message(),
                text::ERR_MESSAGE_GONE,
                "{function} {}",
                id.len()
            );
            message_statuses.push(reply.status);
        }
    }
    message_statuses.dedup();
    assert_eq!(message_statuses.len(), 1, "{message_statuses:?}");
    assert_ne!(message_statuses[0], StatusCode::FORBIDDEN);
    let left = yggdrasil_server::services::voicemail::messages(&fx.state, &fx.tenant, "101", true)
        .await
        .unwrap();
    assert_eq!(left.len(), 1, "il messaggio di B è intatto");
}

/// Review Focus 2: un amministratore (`CallControl` e `Presence` sul tenant)
/// vede e comanda solo il proprio interno.
#[tokio::test]
async fn admin_page_is_only_own() {
    let env = env().await;
    let fx = &env.fx;
    let (_, cookie) = user(
        &env,
        "admin",
        &[
            CTI,
            (Module::CallControl, Level::Scrittura),
            (Module::Presence, Level::Scrittura),
        ],
        Some("100"),
    )
    .await;
    let dispatcher = attach(fx);
    register(fx, handle("acme", "c-a", CallOrigin::Phone));
    snapshot(fx, "c-a", ("extension", "100"), ("extension", "101"));
    register(fx, handle("acme", "c-bc", CallOrigin::Phone));
    snapshot(fx, "c-bc", ("extension", "101"), ("extension", "102"));

    // La panoramica ha solo la chiamata di A.
    let overview = call(&env, "ui_cti_overview", "tenant=acme", &cookie).await;
    let view = overview.json();
    let ids: Vec<&str> = view["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["c-a"], "{view}");
    assert_eq!(view["presence"]["dnd"], false);

    // I comandi sulla chiamata di B e C sono «già terminata», nulla parte.
    for function in ["ui_cti_hangup", "ui_cti_hold", "ui_cti_transfer_cancel"] {
        let reply = call(&env, function, "tenant=acme&call_id=c-bc", &cookie).await;
        assert_eq!(reply.message(), text::ERR_CALL_GONE, "{function}");
    }
    assert!(dispatcher.received().is_empty());
    // Sulla propria: il servizio riceve il solo interno proprio.
    let own = call(&env, "ui_cti_hold", "tenant=acme&call_id=c-a", &cookie).await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
    let received = dispatcher.received();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].call_id, "c-a");
    assert_eq!(received[0].extension.as_deref(), Some("100"));

    // Il non disturbare tocca solo A, anche con `Presence` sul tenant.
    let dnd = call(&env, "ui_cti_set_dnd", "tenant=acme&dnd=true", &cookie).await;
    assert_eq!(dnd.status, StatusCode::OK, "{}", dnd.body);
    assert_eq!(env.astdb.dnd_key("100").as_deref(), Some("1"));
    assert_eq!(env.astdb.dnd_key("101"), None);
    assert_eq!(env.astdb.dnd_key("102"), None);
    // Un click-to-call parte sempre dal proprio interno.
    let dial = call(&env, "ui_cti_dial", "tenant=acme&to=102", &cookie).await;
    assert_eq!(dial.status, StatusCode::OK, "{}", dial.body);
    assert_eq!(dispatcher.originated()[0].0, "100");
}

#[tokio::test]
async fn history_filters_and_errors() {
    let env = env().await;
    let (_, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    insert_record(
        &env.fx.tenant.db,
        &external_in("h1", "0699887756", "100", 60_000),
    )
    .await
    .unwrap();
    // Di B: non compare mai.
    insert_record(
        &env.fx.tenant.db,
        &external_in("h2", "0611223344", "101", 61_000),
    )
    .await
    .unwrap();

    let query = |period: &str, direction: &str, outcome: &str, search: &str, after: &str| {
        format!(
            "tenant=acme&period={period}&direction={direction}&outcome={outcome}&search={}&after={}",
            enc(search),
            enc(after)
        )
    };
    let ok = call(
        &env,
        "ui_cti_history",
        &query("7d", "", "", "", ""),
        &cookie,
    )
    .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.body);
    let view = ok.json();
    let rows = view["items"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{view}");
    assert_eq!(rows[0]["id"], "h1");
    assert_eq!(rows[0]["direction_for_me"], "in");
    assert_eq!(rows[0]["outcome"], "answered");
    assert_eq!(rows[0]["dialable"], "0699887756");
    assert!(DateTime::parse_rfc3339_str(rows[0]["started_at"].as_str().unwrap()).is_ok());
    assert!(view["next"].is_null());
    // Filtri validi.
    for (period, direction, outcome) in [
        ("30d", "inbound", "answered"),
        ("90d", "outbound", "no_answer"),
        ("all", "internal", "busy"),
    ] {
        let reply = call(
            &env,
            "ui_cti_history",
            &query(period, direction, outcome, "", ""),
            &cookie,
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK, "{period}: {}", reply.body);
    }
    // La ricerca per il numero esterno trova la propria chiamata, non quella di B.
    let search = call(
        &env,
        "ui_cti_history",
        &query("all", "", "", "0611223344", ""),
        &cookie,
    )
    .await;
    assert_eq!(search.json()["items"], json!([]));
    // 40 caratteri vanno bene, 41 no.
    let forty = "1".repeat(40);
    let reply = call(
        &env,
        "ui_cti_history",
        &query("7d", "", "", &forty, ""),
        &cookie,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let forty_one = "1".repeat(41);
    for bad in [
        query("boh", "", "", "", ""),
        query("7d", "boh", "", "", ""),
        query("7d", "", "boh", "", ""),
        query("7d", "", "", "", "@@non-un-cursore"),
        query("7d", "", "", &forty_one, ""),
    ] {
        let reply = call(&env, "ui_cti_history", &bad, &cookie).await;
        assert!(reply.status.is_client_error(), "{bad}: {}", reply.body);
        assert_eq!(reply.message(), text::ERR_INVALID_FILTER, "{bad}");
    }
}

#[tokio::test]
async fn voicemail_flow() {
    let env = env().await;
    let fx = &env.fx;
    let (_, cookie) = user(&env, "mario", &[CTI], Some("100")).await;

    // Nessuna casella: `enabled: false`, nessun errore.
    let none = call(&env, "ui_cti_voicemail", "tenant=acme", &cookie).await;
    assert_eq!(none.status, StatusCode::OK, "{}", none.body);
    assert_eq!(none.json()["enabled"], false);
    assert_eq!(none.json()["messages"], json!([]));

    enable_box(fx, "100").await;
    put_message(
        &spool(fx),
        "100",
        "Old",
        0,
        1_700_000_000,
        "\"Rossi\" <+390612345678>",
    );
    put_message(&spool(fx), "100", "INBOX", 0, 1_700_000_100, "<101>");
    let list = |label: &'static str| {
        let cookie = cookie.clone();
        let env = &env;
        async move {
            let reply = call(env, "ui_cti_voicemail", "tenant=acme", &cookie).await;
            assert_eq!(reply.status, StatusCode::OK, "{label}: {}", reply.body);
            reply.json()
        }
    };
    let view = list("elenco").await;
    assert_eq!(view["enabled"], true);
    let messages = view["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    // Prima il nuovo, poi l'ascoltato.
    assert_eq!(messages[0]["new"], true);
    assert_eq!(messages[1]["new"], false);
    assert_eq!(messages[0]["caller"]["kind"], "extension");
    assert_eq!(messages[1]["caller"]["number"], "+39 0612345678");
    assert_eq!(messages[1]["caller"]["name"], "Rossi");
    assert_eq!(messages[1]["dialable"], "+390612345678");
    assert_eq!(messages[1]["duration_s"], 12);
    assert!(DateTime::parse_rfc3339_str(messages[1]["received_at"].as_str().unwrap()).is_ok());

    let new_id = messages[0]["id"].as_str().unwrap().to_string();
    let old_id = messages[1]["id"].as_str().unwrap().to_string();
    // Segna letto e di nuovo nuovo.
    let read = call(
        &env,
        "ui_cti_voicemail_mark",
        &format!("tenant=acme&id={}&read=true", enc(&new_id)),
        &cookie,
    )
    .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    let view = list("dopo letto").await;
    assert!(
        view["messages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["new"] == false)
    );
    let unread = call(
        &env,
        "ui_cti_voicemail_mark",
        &format!("tenant=acme&id={}&read=false", enc(&old_id)),
        &cookie,
    )
    .await;
    assert_eq!(unread.status, StatusCode::OK, "{}", unread.body);
    let view = list("dopo nuovo").await;
    assert_eq!(
        view["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["new"] == true)
            .count(),
        1
    );
    // Cancella; la seconda volta il messaggio non c'è più.
    let delete = format!("tenant=acme&id={}", enc(&old_id));
    let deleted = call(&env, "ui_cti_voicemail_delete", &delete, &cookie).await;
    assert_eq!(deleted.status, StatusCode::OK, "{}", deleted.body);
    assert_eq!(
        list("dopo cancella").await["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let again = call(&env, "ui_cti_voicemail_delete", &delete, &cookie).await;
    assert!(again.status.is_client_error(), "{}", again.body);
    assert_eq!(again.message(), text::ERR_MESSAGE_GONE);
    let mark = call(
        &env,
        "ui_cti_voicemail_mark",
        &format!("tenant=acme&id={}&read=true", enc(&old_id)),
        &cookie,
    )
    .await;
    assert_eq!(mark.message(), text::ERR_MESSAGE_GONE);
}

#[tokio::test]
async fn contacts_sources() {
    let env = env().await;
    let fx = &env.fx;
    // Senza `Contacts`: solo `WebCti`.
    let (mario, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    let (anna, _) = user(&env, "anna", &[CTI], Some("101")).await;
    ContactStore::shared(&fx.tenant.db)
        .create(contact("Azienda", "0633333333"), "admin", "IT")
        .await
        .unwrap();
    ContactStore::personal(&fx.tenant.db, &mario)
        .create(contact("Mio", "0611111111"), &mario, "IT")
        .await
        .unwrap();
    ContactStore::personal(&fx.tenant.db, &anna)
        .create(contact("Altrui", "0622222222"), &anna, "IT")
        .await
        .unwrap();
    let fetch = |source: &str, search: &str, after: &str| {
        let cookie = cookie.clone();
        let env = &env;
        let body = format!(
            "tenant=acme&source={source}&search={}&after={}",
            enc(search),
            enc(after)
        );
        async move { call(env, "ui_cti_contacts", &body, &cookie).await }
    };
    let names = |view: &Value| -> Vec<String> {
        view["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect()
    };

    // Directory spenta e nessun `Contacts`: `available: false`, nessun contatto.
    let off = fetch("shared", "", "").await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.body);
    assert_eq!(off.json()["available"], false);
    assert_eq!(off.json()["items"], json!([]));
    // Directory accesa e pubblicata: la rubrica aziendale, senza `Contacts`.
    directory(fx, true, true).await;
    let shared = fetch("shared", "", "").await;
    let view = shared.json();
    assert_eq!(view["available"], true, "{view}");
    assert_eq!(names(&view), ["Azienda Rossi"]);
    assert_eq!(view["items"][0]["numbers"][0]["label"], "Ufficio");
    assert_eq!(view["items"][0]["numbers"][0]["number"], "0633333333");
    assert_eq!(view["items"][0]["numbers"][0]["dialable"], "0633333333");
    assert!(view["next_after"].is_null());
    // I personali sono solo i propri, anche cercando un nome altrui.
    let mine = fetch("personal", "", "").await.json();
    assert_eq!(mine["available"], true);
    assert_eq!(names(&mine), ["Mio Rossi"]);
    assert_eq!(
        names(&fetch("personal", "Altrui", "").await.json()),
        Vec::<String>::new()
    );
    // Valori sconosciuti, cursore rotto, ricerca di 41 caratteri.
    let long = "a".repeat(41);
    for reply in [
        fetch("boh", "", "").await,
        fetch("", "", "").await,
        fetch("personal", "", "@@rotto").await,
        fetch("shared", &long, "").await,
    ] {
        assert!(reply.status.is_client_error(), "{}", reply.body);
        assert_eq!(reply.message(), text::ERR_INVALID_FILTER);
    }
    // Con 40 caratteri la ricerca passa.
    let forty = "a".repeat(40);
    assert_eq!(fetch("personal", &forty, "").await.status, StatusCode::OK);
}

/// Spec §9.4, Ruling 6: i numeri della Web CTI sono in chiaro solo per i
/// dati dell'interno della sessione; le pagine del tenant restano censurate.
#[tokio::test]
async fn numbers_clear_only_on_own_data() {
    let env = env().await;
    let fx = &env.fx;
    // Senza `PersonalData`, ma con `Cdr: Lettura` e `Voicemail: Elenco`.
    let (_, cookie) = user(
        &env,
        "mario",
        &[
            CTI,
            (Module::Cdr, Level::Lettura),
            (Module::Voicemail, Level::Elenco),
        ],
        Some("100"),
    )
    .await;
    attach(fx);
    // Chiamata di A con un numero esterno; chiamata di B con un altro.
    register(fx, handle("acme", "c-a", CallOrigin::Phone));
    snapshot(fx, "c-a", ("extension", "100"), ("external", EXTERNAL));
    snapshot(fx, "c-b", ("extension", "101"), ("external", "0611223344"));
    // Storico: una chiamata di A e una di B.
    insert_record(
        &fx.tenant.db,
        &external_in("h-a", "0655555555", "100", 60_000),
    )
    .await
    .unwrap();
    insert_record(
        &fx.tenant.db,
        &external_in("h-b", "0611223344", "101", 61_000),
    )
    .await
    .unwrap();
    // Segreteria: un messaggio per A e uno per B, da numeri esterni.
    enable_box(fx, "100").await;
    enable_box(fx, "101").await;
    put_message(
        &spool(fx),
        "100",
        "INBOX",
        0,
        1_700_000_100,
        "\"Verdi\" <0612345678>",
    );
    put_message(
        &spool(fx),
        "101",
        "INBOX",
        0,
        1_700_000_200,
        "\"Neri\" <0677777777>",
    );

    // Web CTI: i numeri dell'interno di A in chiaro, nessuna traccia di B.
    let overview = call(&env, "ui_cti_overview", "tenant=acme", &cookie).await;
    assert_eq!(overview.status, StatusCode::OK, "{}", overview.body);
    assert!(overview.body.contains(EXTERNAL), "{}", overview.body);
    assert!(!overview.body.contains("0611223344"), "{}", overview.body);
    let history = call(
        &env,
        "ui_cti_history",
        "tenant=acme&period=all&direction=&outcome=&search=&after=",
        &cookie,
    )
    .await;
    assert_eq!(history.status, StatusCode::OK, "{}", history.body);
    assert!(history.body.contains("0655555555"), "{}", history.body);
    assert!(history.body.contains("Rossi"), "{}", history.body);
    assert!(!history.body.contains("0611223344"), "{}", history.body);
    let voicemail = call(&env, "ui_cti_voicemail", "tenant=acme", &cookie).await;
    assert_eq!(voicemail.status, StatusCode::OK, "{}", voicemail.body);
    assert!(voicemail.body.contains("0612345678"), "{}", voicemail.body);
    assert!(voicemail.body.contains("Verdi"), "{}", voicemail.body);
    assert!(!voicemail.body.contains("0677777777"), "{}", voicemail.body);

    // Le pagine del tenant, chiamate dallo stesso utente: numeri censurati.
    let registry = call(
        &env,
        "cdr_search",
        "tenant=acme&number=&from=&to=&direction=&outcome=&page=0",
        &cookie,
    )
    .await;
    assert_eq!(registry.status, StatusCode::OK, "{}", registry.body);
    assert_eq!(registry.json()["numbers_visible"], false);
    for number in ["0655555555", "0611223344"] {
        assert!(
            !registry.body.contains(number),
            "{number}: {}",
            registry.body
        );
    }
    let inbox = call(
        &env,
        "voicemail_messages",
        "tenant=acme&number=100",
        &cookie,
    )
    .await;
    assert_eq!(inbox.status, StatusCode::OK, "{}", inbox.body);
    assert_eq!(inbox.json()["can_listen"], false);
    assert!(!inbox.body.contains("0612345678"), "{}", inbox.body);
    assert!(!inbox.body.contains("Verdi"), "{}", inbox.body);
}

/// Mai il testo di una libreria: un errore di MongoDB o del dispatcher
/// diventa `SERVICE_UNAVAILABLE`, con il dettaglio solo nel log.
#[tokio::test]
async fn never_leaks_library_text() {
    let env = env().await;
    let fx = &env.fx;
    let (_, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    let dispatcher = attach(fx);

    // MongoDB: il documento dell'interno non si legge più (campo del tipo sbagliato).
    fx.tenant
        .db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .update_one(doc! {"_id": "100"}, doc! {"$set": {"max_devices": "molti"}})
        .await
        .unwrap();
    let reply = call(&env, "ui_cti_set_dnd", "tenant=acme&dnd=true", &cookie).await;
    assert!(!reply.status.is_success(), "{}", reply.body);
    assert_eq!(reply.message(), yggdrasil_ui::server::SERVICE_UNAVAILABLE);
    for word in ["bson", "invalid type", "mongo", "serde", "deserializ"] {
        assert!(!reply.body.to_lowercase().contains(word), "{}", reply.body);
    }
    let reply = call(&env, "ui_cti_overview", "tenant=acme", &cookie).await;
    assert!(!reply.status.is_success(), "{}", reply.body);
    assert_eq!(reply.message(), yggdrasil_ui::server::SERVICE_UNAVAILABLE);

    // Dispatcher: un rifiuto che il §19 non elenca.
    fx.tenant
        .db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .update_one(doc! {"_id": "100"}, doc! {"$set": {"max_devices": 1}})
        .await
        .unwrap();
    register(fx, handle("acme", "c1", CallOrigin::Phone));
    snapshot(fx, "c1", ("extension", "100"), ("external", EXTERNAL));
    *dispatcher.next_error.lock().unwrap() =
        Some(yggdrasil_server::calls::CommandError::TransferInProgress);
    let reply = call(&env, "ui_cti_hold", "tenant=acme&call_id=c1", &cookie).await;
    assert!(!reply.status.is_success(), "{}", reply.body);
    assert_eq!(reply.message(), yggdrasil_ui::server::SERVICE_UNAVAILABLE);
    assert!(
        !reply.body.contains("trasferimento è già in corso"),
        "{}",
        reply.body
    );
}

/// Pagina «Il mio telefono» come la chiede il browser.
async fn page(env: &Env, uri: &str, cookie: &str) -> Reply {
    let response = env
        .router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .uri(uri)
                .header(header::COOKIE, cookie)
                .header(header::HOST, "pbx.example.it:8443")
                .header(header::ACCEPT, "text/html")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

/// Nessun controllo nativo nella pagina (Global Constraints, UI): il lettore
/// è `ListenButton`, le scelte sono `Select` e `RadioButton` di rust-ui.
fn assert_no_native_controls(html: &str) {
    for native in [
        "<select",
        "<audio",
        "<input type=\"date\"",
        "<input type=\"radio\"",
        "<input type=\"checkbox\"",
    ] {
        assert!(!html.contains(native), "{native}: {html}");
    }
}

/// `GET /acme/admin/me/phone` con `WebCti: Scrittura`: la pagina con il
/// titolo, la voce nel menu e, senza interno collegato, lo stato vuoto del
/// §8.9; con l'interno, le sezioni del §8.2.
#[tokio::test]
async fn page_renders_for_web_cti() {
    let env = env().await;
    let (_, cookie) = user(&env, "senza", &[CTI], None).await;
    let reply = page(&env, "/acme/admin/me/phone", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    assert!(html.contains(text::PAGE_TITLE), "{html}");
    // «Il mio telefono» non ha la sidebar (e7e5d68): la voce di menu si
    // controlla su un'altra pagina personale.
    let contacts = page(&env, "/acme/admin/me/contacts", &cookie).await;
    assert_eq!(contacts.status, StatusCode::OK, "{}", contacts.body);
    assert!(
        contacts.body.contains("href=\"/acme/admin/me/phone\""),
        "{}",
        contacts.body
    );
    assert!(html.contains(text::NO_EXTENSION_TITLE), "{html}");
    let description = text::NO_EXTENSION_DESCRIPTION.replace('\'', "&#x27;");
    assert!(
        html.contains(text::NO_EXTENSION_DESCRIPTION) || html.contains(&description),
        "{html}"
    );
    assert!(html.contains("data-name=\"CtiNoExtension\""), "{html}");
    assert!(!html.contains(text::CARD_CALLS), "{html}");
    assert_no_native_controls(html);

    let (_, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    let reply = page(&env, "/acme/admin/me/phone", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let html = &reply.body;
    for section in [
        text::CARD_EXTENSION,
        text::CARD_PRESENCE,
        text::CARD_CALLS,
        text::TAB_CONTACTS,
        text::TAB_HISTORY,
        text::TAB_VOICEMAIL,
        text::NO_CALLS_TITLE,
        text::DIAL_BUTTON,
    ] {
        assert!(html.contains(section), "{section}: {html}");
    }
    // Descrizione dell'intestazione: «Interno {numero} · {nome}».
    assert!(html.contains("Interno 100 · Interno 100"), "{html}");
    assert!(!html.contains("data-name=\"CtiNoExtension\""), "{html}");
    // Composizione: tastiera telefonica e al più 40 caratteri.
    assert!(html.contains("inputmode=\"tel\""), "{html}");
    assert!(html.contains("maxlength=\"40\""), "{html}");
    // Al più 40 caratteri anche nelle ricerche di contatti e storico (oltre,
    // «Filtro non valido.»), oltre a composizione e trasferimento.
    for search in [text::SEARCH_CONTACTS, text::SEARCH_HISTORY] {
        let input = html
            .split("<input")
            .find(|tag| tag.contains(&format!("aria-label=\"{search}\"")))
            .unwrap_or_else(|| panic!("ricerca {search}: {html}"));
        let tag = input.split('>').next().unwrap();
        assert!(tag.contains("maxlength=\"40\""), "{search}: {tag}");
    }
    // Il dialogo di trasferimento ha una descrizione sua, non il segnaposto.
    let transfer = text::TRANSFER_DESCRIPTION.replace('\'', "&#x27;");
    assert!(
        html.contains(text::TRANSFER_DESCRIPTION) || html.contains(&transfer),
        "{html}"
    );
    assert_no_native_controls(html);

    // Interno senza nome: nessun separatore in coda nell'intestazione.
    env.fx
        .tenant
        .db
        .collection::<mongodb::bson::Document>("extensions")
        .update_one(
            mongodb::bson::doc! {"_id": "101"},
            mongodb::bson::doc! {"$set": {"display_name": ""}},
        )
        .await
        .unwrap();
    let (_, cookie) = user(&env, "anna", &[CTI], Some("101")).await;
    let reply = page(&env, "/acme/admin/me/phone", &cookie).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("Interno 101"), "{}", reply.body);
    assert!(!reply.body.contains("Interno 101 · "), "{}", reply.body);
}

/// Senza `WebCti: Scrittura` la pagina risponde come le altre pagine con
/// permesso (la stessa guardia): 403 con la pagina «Accesso negato», e la
/// voce non è nel menu.
#[tokio::test]
async fn page_forbidden_without_web_cti() {
    let env = env().await;
    let (_, cookie) = user(
        &env,
        "lettore",
        &[(Module::Stato, Level::Lettura)],
        Some("100"),
    )
    .await;
    let refused = page(&env, "/acme/admin/me/phone", &cookie).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    let other = page(&env, "/acme/admin/extensions", &cookie).await;
    assert_eq!(other.status, StatusCode::FORBIDDEN, "{}", other.body);
    assert_eq!(refused.body, other.body);
    let home = page(&env, "/acme/admin/me/contacts", &cookie).await;
    assert_eq!(home.status, StatusCode::OK, "{}", home.body);
    assert!(
        !home.body.contains("href=\"/acme/admin/me/phone\""),
        "{}",
        home.body
    );
    // Un livello più basso non basta: solo `Scrittura` ha effetto.
    let (_, cookie) = user(
        &env,
        "quasi",
        &[(Module::WebCti, Level::Lettura)],
        Some("101"),
    )
    .await;
    let refused = page(&env, "/acme/admin/me/phone", &cookie).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
}

/// Spec 12 §13.10: `state.devices` nella panoramica e `browser_enabled` dal
/// campo `webrtc` dell'interno legato, con la regola di `web_active`.
#[tokio::test]
async fn overview_devices_and_browser_enabled() {
    let env = env().await;
    let fx = &env.fx;
    let (_, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    fx.state.services.events().set_available(true);
    fx.state.services.events().update_snapshot(
        "acme",
        SnapshotChange::Extension(ExtensionStateData {
            extension: "100".to_string(),
            name: "Interno 100".to_string(),
            registered: true,
            devices: ExtensionDevices {
                phone: false,
                browser: true,
            },
            status: ExtensionStatus::Idle,
            ringing: false,
            dnd: false,
            desk: None,
        }),
    );
    let overview = || async {
        call(&env, "ui_cti_overview", "tenant=acme", &cookie)
            .await
            .json()
    };

    let view = overview().await;
    assert_eq!(view["state"]["registered"], true, "{view}");
    assert_eq!(
        view["state"]["devices"],
        json!({"phone": false, "browser": true}),
        "{view}"
    );
    assert_eq!(view["browser_enabled"], false, "{view}");

    // Acceso: vero.
    yggdrasil_telephony::extension::set_webrtc(&fx.tenant.db, "100", true)
        .await
        .unwrap();
    assert_eq!(overview().await["browser_enabled"], true);

    // Una password che non rispetta la regola vale spento.
    fx.tenant
        .db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": "100" },
            doc! { "$set": { "webrtc.password": "corta" } },
        )
        .await
        .unwrap();
    assert_eq!(overview().await["browser_enabled"], false);

    // Spento: falso; senza interno legato: falso e nessuno stato.
    yggdrasil_telephony::extension::set_webrtc(&fx.tenant.db, "100", false)
        .await
        .unwrap();
    assert_eq!(overview().await["browser_enabled"], false);
    let (_, alone) = user(&env, "anna", &[CTI], None).await;
    let view = call(&env, "ui_cti_overview", "tenant=acme", &alone)
        .await
        .json();
    assert_eq!(view["browser_enabled"], false, "{view}");
    assert!(view["state"].is_null(), "{view}");
}

// ------------------------------------------- telefono nel browser (12b) ----

/// Come [`call`], con l'indirizzo e lo schema del client nelle estensioni
/// della richiesta, come li mette `client_addr_layer` (Ruling PF3 del 12b).
async fn call_from(
    env: &Env,
    function: &str,
    body: &str,
    cookie: &str,
    addr: Option<ClientAddr>,
    scheme: Option<ClientScheme>,
) -> Reply {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(format!("/api/{function}"))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, cookie)
        .header(header::HOST, "pbx.example.it:8443")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    if let Some(addr) = addr {
        request.extensions_mut().insert(addr);
    }
    if let Some(scheme) = scheme {
        request.extensions_mut().insert(scheme);
    }
    let response = env.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Reply {
        status,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

fn loopback() -> Option<ClientAddr> {
    Some(ClientAddr("127.0.0.1".parse().unwrap()))
}

fn remote() -> Option<ClientAddr> {
    Some(ClientAddr("203.0.113.7".parse().unwrap()))
}

async fn set_ext(fx: &Fx, number: &str, set: Document) {
    fx.tenant
        .db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .update_one(doc! {"_id": number}, doc! {"$set": set})
        .await
        .unwrap();
}

/// `ui_webrtc_config` da `addr` con `scheme`: lo stato 200 e il JSON.
async fn webrtc_config(
    env: &Env,
    cookie: &str,
    addr: Option<ClientAddr>,
    scheme: Option<ClientScheme>,
) -> Value {
    let reply = call_from(env, "ui_webrtc_config", "tenant=acme", cookie, addr, scheme).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.json()
}

fn unavailable(reason: &str) -> Value {
    json!({"Unavailable": {"reason": reason}})
}

/// Spec 12 §17.2: i motivi nell'ordine di `WebPhoneUnavailable`, poi `Ok`
/// con i campi del piano. `NotSecure` e `Network` con le regole dei punti 7
/// e 9 del §11.2 applicate alla richiesta della server function.
#[tokio::test]
async fn webrtc_config_cases() {
    let env = env().await;
    let fx = &env.fx;

    // Nessun interno: una risposta, non un errore (§17.2).
    let (_, nobody) = user(&env, "senza", &[CTI], None).await;
    assert_eq!(
        webrtc_config(&env, &nobody, loopback(), None).await,
        unavailable("NoExtension")
    );

    let (mario, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    // Interno senza telefono nel browser, anche da una richiesta non sicura.
    for (addr, scheme) in [(loopback(), None), (remote(), None)] {
        assert_eq!(
            webrtc_config(&env, &cookie, addr, scheme).await,
            unavailable("NotEnabled")
        );
    }

    // Postazione condivisa, col campo `webrtc` acceso prima (scrittura
    // diretta in MongoDB, come il Ruling P6 di 12a).
    yggdrasil_telephony::extension::set_webrtc(&fx.tenant.db, "100", true)
        .await
        .unwrap();
    set_ext(fx, "100", doc! {"hot_desk": true}).await;
    assert_eq!(
        webrtc_config(&env, &cookie, loopback(), None).await,
        unavailable("Desk")
    );
    set_ext(fx, "100", doc! {"hot_desk": false}).await;

    // Numero con lettere, col browser scritto a mano.
    extensions(fx, &["10a"]).await;
    let (_, letters) = user(&env, "lettere", &[CTI], Some("10a")).await;
    set_ext(fx, "10a", doc! {"webrtc": {"password": "B".repeat(32)}}).await;
    assert_eq!(
        webrtc_config(&env, &letters, loopback(), None).await,
        unavailable("NotNumeric")
    );

    // Non HTTPS: client remoto senza schema; con HTTPS va.
    assert_eq!(
        webrtc_config(&env, &cookie, remote(), None).await,
        unavailable("NotSecure")
    );
    assert_eq!(
        webrtc_config(&env, &cookie, remote(), Some(ClientScheme::Http)).await,
        unavailable("NotSecure")
    );
    assert!(
        webrtc_config(&env, &cookie, remote(), Some(ClientScheme::Https))
            .await
            .get("Ok")
            .is_some()
    );

    // Reti ammesse che escludono l'IP del client.
    set_ext(fx, "100", doc! {"allowed_networks": ["10.0.0.0/8"]}).await;
    assert_eq!(
        webrtc_config(&env, &cookie, remote(), Some(ClientScheme::Https)).await,
        unavailable("Network")
    );
    set_ext(fx, "100", doc! {"allowed_networks": ["203.0.113.0/24"]}).await;
    assert!(
        webrtc_config(&env, &cookie, remote(), Some(ClientScheme::Https))
            .await
            .get("Ok")
            .is_some()
    );
    set_ext(fx, "100", doc! {"allowed_networks": []}).await;

    // Pronto: i campi dei Produces.
    let name = call(&env, "ui_cti_overview", "tenant=acme", &cookie)
        .await
        .json()["extension"]["name"]
        .clone();
    assert_eq!(
        webrtc_config(&env, &cookie, loopback(), None).await,
        json!({"Ok": {
            "ws_path": "/acme/cti/sip",
            "user": "acme-100.web",
            "extension": "100",
            "display_name": name,
            "register_expires": 120,
            "user_id": mario,
        }})
    );
}

/// Review Focus 4: nessuna password del dispositivo né realm nella risposta.
#[tokio::test]
async fn webrtc_config_no_secret() {
    let env = env().await;
    let fx = &env.fx;
    let (_, cookie) = user(&env, "mario", &[CTI], Some("100")).await;
    yggdrasil_telephony::extension::set_webrtc(&fx.tenant.db, "100", true)
        .await
        .unwrap();
    let stored = fx
        .tenant
        .db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .find_one(doc! {"_id": "100"})
        .await
        .unwrap()
        .unwrap();
    let password = stored
        .get_document("webrtc")
        .unwrap()
        .get_str("password")
        .unwrap()
        .to_string();
    let sip_password = stored
        .get_str("sip_password")
        .unwrap_or_default()
        .to_string();
    assert_eq!(password.len(), 32);
    let reply = call_from(
        &env,
        "ui_webrtc_config",
        "tenant=acme",
        &cookie,
        loopback(),
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.json().get("Ok").is_some(), "{}", reply.body);
    assert!(!reply.body.contains(&password), "{}", reply.body);
    if !sip_password.is_empty() {
        assert!(!reply.body.contains(&sip_password), "{}", reply.body);
    }
    let lower = reply.body.to_lowercase();
    assert!(!lower.contains("realm"), "{}", reply.body);
    assert!(!lower.contains("asterisk"), "{}", reply.body);
    assert!(!lower.contains("password"), "{}", reply.body);
}

/// La guardia di sempre: 401 senza sessione, 403 senza `WebCti: Scrittura`.
#[tokio::test]
async fn webrtc_config_401_403() {
    let env = env().await;
    let anonymous = call_from(
        &env,
        "ui_webrtc_config",
        "tenant=acme",
        "",
        loopback(),
        None,
    )
    .await;
    assert_eq!(
        anonymous.status,
        StatusCode::UNAUTHORIZED,
        "{}",
        anonymous.body
    );
    let (_, reader) = user(
        &env,
        "lettore",
        &[(Module::WebCti, Level::Lettura)],
        Some("100"),
    )
    .await;
    let refused = call_from(
        &env,
        "ui_webrtc_config",
        "tenant=acme",
        &reader,
        loopback(),
        None,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert!(refused.json().get("Ok").is_none(), "{}", refused.body);
}
