//! Interni e postazioni nella v1 (Fase 4, pezzo 7a, spec §7-§8): servizio e rotte, Task 2 del
//! piano. Fixture comune: `crate::config_v1`. AstDB è un finto in memoria
//! dietro `AstDb` (chiavi `/{famiglia}/{chiave}`, `ygg-followme` compreso);
//! MongoDB è quello del pool.

use crate::config_v1::{
    App, Auth, ConfigFx, ReloadCounter, Reply, config_fixture, reload_notified, send, send_raw,
};
use crate::users_service::{add_role, add_user};

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::services::astdb::{AstDb, AstDbFuture};
use yggdrasil_server::services::extensions::{self as service, ExtensionPatch, NewExtension};
use yggdrasil_server::{AppState, TenantContext};
use yggdrasil_telephony::route::{Destination, DestinationKind};

/// AstDB in memoria, con `ygg-followme`.
#[derive(Default)]
pub(crate) struct Memory {
    db: Mutex<BTreeMap<String, String>>,
}

impl Memory {
    fn value(&self, full: &str) -> Option<String> {
        self.db.lock().unwrap().get(full).cloned()
    }
}

impl AstDb for Memory {
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
        Box::pin(async move { Ok(self.value(&format!("/{family}/{key}"))) })
    }

    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async move {
            self.db
                .lock()
                .unwrap()
                .insert(format!("/{family}/{key}"), value.to_string());
            Ok(())
        })
    }

    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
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

    fn follow_me<'a>(
        &'a self,
        slug: &'a str,
        extension: &'a str,
        active: bool,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(async move {
            self.db.lock().unwrap().insert(
                format!("/ygg/{slug}/followme/{extension}"),
                if active { "1" } else { "0" }.to_string(),
            );
            Ok(active)
        })
    }
}

/// Fixture con il finto AstDB nello stato (la usa anche `extensions_webrtc`).
pub(crate) async fn fixture_with_astdb() -> (ConfigFx, Arc<Memory>) {
    let mut cfx = config_fixture().await;
    let memory = Arc::new(Memory::default());
    cfx.fx.state.hotdesk.backend = Some(memory.clone());
    (cfx, memory)
}

async fn create(state: &AppState, ctx: &TenantContext, number: &str, name: &str) {
    service::create_extension(
        state,
        ctx,
        NewExtension {
            number: number.to_string(),
            display_name: name.to_string(),
            outbound_caller_id: None,
        },
    )
    .await
    .unwrap();
}

async fn make_desk(state: &AppState, ctx: &TenantContext, number: &str) {
    service::patch(
        state,
        ctx,
        number,
        ExtensionPatch {
            hot_desk: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
}

fn step_to(number: &str) -> Value {
    json!({"destination": {"kind": "extension", "number": number}, "ring_s": 15})
}

fn numbers(reply: &Reply, key: &str) -> Vec<String> {
    reply.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item[key].as_str().unwrap().to_string())
        .collect()
}

// --- Servizio ---

#[tokio::test]
async fn patch_absent_keeps_null_clears() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    yggdrasil_telephony::class_of_service::create_class_of_service(&acme.db, "base", None, &[])
        .await
        .unwrap();
    create(state, acme, "101", "Alfa").await;
    let info = service::patch(
        state,
        acme,
        "101",
        ExtensionPatch {
            outbound_caller_id: Some(Some("0612345678".to_string())),
            class_of_service: Some(Some("base".to_string())),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(info.outbound_caller_id.as_deref(), Some("0612345678"));
    assert_eq!(info.class_of_service.as_deref(), Some("base"));

    let info = service::patch(
        state,
        acme,
        "101",
        ExtensionPatch {
            outbound_caller_id: Some(None),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(info.outbound_caller_id, None);
    assert_eq!(info.class_of_service.as_deref(), Some("base"));
    assert_eq!(info.display_name, "Alfa");

    // Dalla v1: `null` toglie la classe, il nome assente resta.
    let (_, admin) = cfx.admin().await;
    let reply = send(
        &cfx.router(),
        "PATCH",
        "/api/v1/extensions/101",
        &admin,
        Some(json!({"class_of_service": null})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["class_of_service"], Value::Null);
    assert_eq!(reply.body["display_name"], "Alfa");
}

#[tokio::test]
async fn patch_validates_before_writing() {
    let cfx = config_fixture().await;
    create(cfx.state(), cfx.acme(), "101", "Alfa").await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let _ = reload_notified(cfx.state()).await;
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/101",
        &admin,
        Some(json!({"display_name": "Nuovo", "max_devices": 9})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("max_devices"));
    assert!(!reload_notified(cfx.state()).await);
    let info = service::get_extension(cfx.state(), cfx.acme(), "101")
        .await
        .unwrap();
    assert_eq!(info.display_name, "Alfa");
    assert_eq!(info.max_devices, 1);

    // Classe inesistente con un CallerID buono: nulla cambia.
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/101",
        &admin,
        Some(json!({"outbound_caller_id": "0612345678", "class_of_service": "manca"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.field(), Some("class_of_service"));
    assert!(!reload_notified(cfx.state()).await);
    let info = service::get_extension(cfx.state(), cfx.acme(), "101")
        .await
        .unwrap();
    assert_eq!(info.outbound_caller_id, None);
    assert!(cfx.audit("extension.update").await.is_empty());
}

#[tokio::test]
async fn patch_one_reload() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    yggdrasil_telephony::class_of_service::create_class_of_service(&acme.db, "base", None, &[])
        .await
        .unwrap();
    create(state, acme, "101", "Alfa").await;
    let counter = ReloadCounter::start(state).await;
    let info = service::patch(
        state,
        acme,
        "101",
        ExtensionPatch {
            display_name: Some("Nuovo".to_string()),
            class_of_service: Some(Some("base".to_string())),
            record_on_demand: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(counter.settled().await, 1);
    assert_eq!(info.display_name, "Nuovo");
    assert_eq!(info.class_of_service.as_deref(), Some("base"));
    assert!(info.record_on_demand);
}

/// Un errore a metà delle opzioni rigenera lo stesso: il cambio di
/// postazione libera l'interno su AstDB prima che la scrittura delle
/// opzioni rifiuti i dispositivi sotto i telefoni assegnati (409).
#[tokio::test]
async fn patch_options_failing_midway_reloads() {
    use yggdrasil_telephony::provisioning::{PhoneInput, Transport, Vendor, create_phone};
    let (cfx, _memory) = fixture_with_astdb().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    create(state, acme, "101", "Alfa").await;
    service::patch(
        state,
        acme,
        "101",
        ExtensionPatch {
            max_devices: Some(2),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    for mac in ["00:15:65:00:00:01", "00:15:65:00:00:02"] {
        create_phone(
            &acme.db,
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
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let counter = ReloadCounter::start(state).await;
    crate::config_v1::expect_regeneration(state);
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/101",
        &admin,
        Some(json!({"hot_desk": true, "max_devices": 1})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "conflict", "{}", reply.body);
    assert_eq!(counter.settled().await, 1);
}

struct NoEndpoints;

impl yggdrasil_server::events::pipeline::EndpointSource for NoEndpoints {
    fn endpoints(
        &self,
    ) -> futures::future::BoxFuture<
        '_,
        Result<Vec<yggdrasil_ari::AriEndpoint>, yggdrasil_ari::AriError>,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }
}

fn presence_numbers(state: &AppState) -> Vec<String> {
    state
        .services
        .events()
        .snapshot("acme")
        .presence
        .into_iter()
        .map(|p| p.extension)
        .collect()
}

async fn wait_presence_numbers(state: &AppState, numbers: &[&str]) {
    let result = tokio::time::timeout(Duration::from_secs(5), async {
        while presence_numbers(state) != numbers {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        result.is_ok(),
        "istantanea della presenza {:?}, attesa {numbers:?}",
        presence_numbers(state)
    );
}

/// Diventare postazione dalla v1 passa da `apply_options` come dal
/// pannello: l'istantanea della presenza perde l'interno subito, la
/// postazione compare nell'elenco; tornare interno lo rimette.
#[tokio::test]
async fn patch_hot_desk_like_panel() {
    let (cfx, _memory) = fixture_with_astdb().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    create(state, acme, "101", "Alfa").await;
    create(state, acme, "102", "Beta").await;
    let (_calls, calls_rx) = tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable);
    let (events, events_rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(yggdrasil_server::events::pipeline::run_extension_states(
        state.mongo.clone(),
        state.services.events().clone(),
        Arc::new(NoEndpoints),
        calls_rx,
        events_rx,
        std::future::pending::<()>(),
    ));
    events
        .send(yggdrasil_ari::CallEvent::Connected {
            channels: Vec::new(),
        })
        .unwrap();
    wait_presence_numbers(state, &["101", "102"]).await;

    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/102",
        &admin,
        Some(json!({"hot_desk": true})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["hot_desk"], true);
    wait_presence_numbers(state, &["101"]).await;
    let reply = send(&router, "GET", "/api/v1/hot-desks", &admin, None).await;
    assert_eq!(numbers(&reply, "desk"), ["102"]);

    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/102",
        &admin,
        Some(json!({"hot_desk": false})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    wait_presence_numbers(state, &["101", "102"]).await;
}

// --- Permessi ---

/// Le 22 rotte con le loro credenziali: chi ha il livello giusto passa,
/// le applicazioni no sul legame utente-interno (`user_required`).
async fn success_round(
    router: &Router,
    auth: &Auth,
    is_app: bool,
    (ext, desk, new): (&str, &str, &str),
) {
    let expect = |reply: &Reply, status: StatusCode, what: &str| {
        assert_eq!(reply.status, status, "{what}: {}", reply.body);
    };
    let base = format!("/api/v1/extensions/{ext}");
    let r = send(router, "GET", "/api/v1/extensions", auth, None).await;
    expect(&r, StatusCode::OK, "elenco");
    let r = send(
        router,
        "POST",
        "/api/v1/extensions",
        auth,
        Some(json!({"number": new, "display_name": "Nuovo"})),
    )
    .await;
    expect(&r, StatusCode::CREATED, "creazione");
    let r = send(
        router,
        "GET",
        "/api/v1/extensions/linkable-users",
        auth,
        None,
    )
    .await;
    if is_app {
        expect(&r, StatusCode::FORBIDDEN, "utenti legabili");
        assert_eq!(r.code(), "user_required");
    } else {
        expect(&r, StatusCode::OK, "utenti legabili");
    }
    let r = send(router, "GET", &base, auth, None).await;
    expect(&r, StatusCode::OK, "dettaglio");
    let r = send(
        router,
        "PATCH",
        &base,
        auth,
        Some(json!({"display_name": "Cambiato"})),
    )
    .await;
    expect(&r, StatusCode::OK, "modifica");
    let r = send(
        router,
        "PUT",
        &format!("{base}/pin"),
        auth,
        Some(json!({"pin": "4711"})),
    )
    .await;
    expect(&r, StatusCode::OK, "PIN");
    let r = send(router, "DELETE", &format!("{base}/pin"), auth, None).await;
    expect(&r, StatusCode::NO_CONTENT, "PIN tolto");
    let r = send(router, "POST", &format!("{base}/sip-password"), auth, None).await;
    expect(&r, StatusCode::OK, "password SIP");
    let r = send(
        router,
        "PUT",
        &format!("{base}/user"),
        auth,
        Some(json!({"user_id": null})),
    )
    .await;
    if is_app {
        expect(&r, StatusCode::FORBIDDEN, "legame");
        assert_eq!(r.code(), "user_required");
    } else {
        expect(&r, StatusCode::OK, "legame");
    }
    let r = send(
        router,
        "PUT",
        &format!("{base}/follow-me"),
        auth,
        Some(json!({"steps": [step_to(new)]})),
    )
    .await;
    expect(&r, StatusCode::OK, "follow-me");
    let r = send(router, "GET", &format!("{base}/follow-me"), auth, None).await;
    expect(&r, StatusCode::OK, "lettura del follow-me");
    let r = send(
        router,
        "PATCH",
        &format!("{base}/follow-me"),
        auth,
        Some(json!({"active": true})),
    )
    .await;
    expect(&r, StatusCode::OK, "follow-me attivo");
    let r = send(router, "DELETE", &format!("{base}/follow-me"), auth, None).await;
    expect(&r, StatusCode::NO_CONTENT, "follow-me tolto");
    let r = send(
        router,
        "PUT",
        &format!("{base}/secretary-filter"),
        auth,
        Some(json!({"secretaries": [new]})),
    )
    .await;
    expect(&r, StatusCode::OK, "filtro");
    let r = send(
        router,
        "GET",
        &format!("{base}/secretary-filter"),
        auth,
        None,
    )
    .await;
    expect(&r, StatusCode::OK, "lettura del filtro");
    let r = send(
        router,
        "PATCH",
        &format!("{base}/secretary-filter"),
        auth,
        Some(json!({"active": true})),
    )
    .await;
    expect(&r, StatusCode::OK, "filtro attivo");
    let r = send(
        router,
        "DELETE",
        &format!("{base}/secretary-filter"),
        auth,
        None,
    )
    .await;
    expect(&r, StatusCode::NO_CONTENT, "filtro tolto");
    let r = send(router, "GET", "/api/v1/hot-desks", auth, None).await;
    expect(&r, StatusCode::OK, "postazioni");
    let r = send(
        router,
        "GET",
        &format!("/api/v1/hot-desks/{desk}"),
        auth,
        None,
    )
    .await;
    expect(&r, StatusCode::OK, "postazione");
    let r = send(
        router,
        "PUT",
        &format!("/api/v1/hot-desks/{desk}/occupant"),
        auth,
        Some(json!({"extension": ext})),
    )
    .await;
    expect(&r, StatusCode::OK, "occupante");
    let r = send(
        router,
        "DELETE",
        &format!("/api/v1/hot-desks/{desk}/occupant"),
        auth,
        None,
    )
    .await;
    expect(&r, StatusCode::NO_CONTENT, "postazione libera");
    let r = send(
        router,
        "DELETE",
        &format!("/api/v1/extensions/{new}"),
        auth,
        None,
    )
    .await;
    expect(&r, StatusCode::NO_CONTENT, "cancellazione");
}

/// Le 22 rotte: metodo, percorso concreto e se basta `Elenco`.
const MATRIX: &[(&str, &str, bool)] = &[
    ("GET", "/api/v1/extensions", true),
    ("POST", "/api/v1/extensions", false),
    ("GET", "/api/v1/extensions/linkable-users", false),
    ("GET", "/api/v1/extensions/201", false),
    ("PATCH", "/api/v1/extensions/201", false),
    ("DELETE", "/api/v1/extensions/201", false),
    ("PUT", "/api/v1/extensions/201/pin", false),
    ("DELETE", "/api/v1/extensions/201/pin", false),
    ("POST", "/api/v1/extensions/201/sip-password", false),
    ("PUT", "/api/v1/extensions/201/user", false),
    ("GET", "/api/v1/extensions/201/follow-me", true),
    ("PUT", "/api/v1/extensions/201/follow-me", false),
    ("PATCH", "/api/v1/extensions/201/follow-me", false),
    ("DELETE", "/api/v1/extensions/201/follow-me", false),
    ("GET", "/api/v1/extensions/201/secretary-filter", true),
    ("PUT", "/api/v1/extensions/201/secretary-filter", false),
    ("PATCH", "/api/v1/extensions/201/secretary-filter", false),
    ("DELETE", "/api/v1/extensions/201/secretary-filter", false),
    ("GET", "/api/v1/hot-desks", true),
    ("GET", "/api/v1/hot-desks/203", true),
    ("PUT", "/api/v1/hot-desks/203/occupant", false),
    ("DELETE", "/api/v1/hot-desks/203/occupant", false),
];

#[tokio::test]
async fn permissions_matrix() {
    let (cfx, _memory) = fixture_with_astdb().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    for (number, name) in [
        ("201", "Uno"),
        ("202", "Due"),
        ("203", "Tre"),
        ("204", "Quattro"),
    ] {
        create(state, acme, number, name).await;
    }
    make_desk(state, acme, "203").await;
    make_desk(state, acme, "204").await;
    let router = cfx.router();
    assert_eq!(MATRIX.len(), 22);

    // Senza credenziale 401, con `Extensions: Elenco` 403 sulle scritture e
    // sul dettaglio, senza `Extensions` 403 ovunque.
    let reader = cfx
        .app("lettore", &[(Module::Extensions, Level::Elenco)])
        .await;
    let stranger = cfx
        .app("estraneo", &[(Module::Contacts, Level::Elenco)])
        .await;
    for (method, uri, list_level) in MATRIX {
        let reply = send(&router, method, uri, &Auth::None, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        let reply = send(&router, method, uri, &stranger.auth, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
        assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        if !list_level {
            let reply = send(&router, method, uri, &reader.auth, None).await;
            assert_eq!(reply.status, StatusCode::FORBIDDEN, "{method} {uri}");
            assert_eq!(reply.code(), "forbidden", "{method} {uri}");
        }
    }
    // Con `Extensions: Elenco` gli elenchi passano.
    for (method, uri, list_level) in MATRIX {
        if *list_level && !uri.contains("follow-me") && !uri.contains("secretary") {
            let reply = send(&router, method, uri, &reader.auth, None).await;
            assert_eq!(
                reply.status,
                StatusCode::OK,
                "{method} {uri}: {}",
                reply.body
            );
        }
    }

    let (_, admin) = cfx.admin().await;
    success_round(&router, &admin, false, ("201", "203", "210")).await;
    let writer = cfx
        .app("scrittore", &[(Module::Extensions, Level::Scrittura)])
        .await;
    success_round(&router, &writer.auth, true, ("202", "204", "211")).await;
}

// --- Interni ---

#[tokio::test]
async fn create_returns_sip_password_once() {
    let cfx = config_fixture().await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "POST",
        "/api/v1/extensions",
        &admin,
        Some(json!({"number": "101", "display_name": "Alfa", "encryption": "nessuna"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let password = reply.body["sip_password"].as_str().unwrap().to_string();
    assert!(!password.is_empty());
    assert_eq!(reply.body["number"], "101");
    assert_eq!(reply.body["has_pin"], false);
    assert!(reply.body.get("mobile_delay").is_none());

    let reply = send(&router, "GET", "/api/v1/extensions/101", &admin, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.get("sip_password").is_none());
    assert!(!reply.body.to_string().contains(&password));
    let reply = send(&router, "GET", "/api/v1/extensions", &admin, None).await;
    assert!(reply.body["items"][0].get("sip_password").is_none());
    assert!(!reply.body.to_string().contains(&password));

    let reply = send(
        &router,
        "POST",
        "/api/v1/extensions",
        &admin,
        Some(json!({"number": "101", "display_name": "Ancora"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert_eq!(reply.code(), "duplicate");
    assert_eq!(reply.field(), Some("number"));
}

#[tokio::test]
async fn list_filters_and_cursor() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    yggdrasil_telephony::class_of_service::create_class_of_service(&acme.db, "base", None, &[])
        .await
        .unwrap();
    create(state, acme, "101", "Alfa").await;
    create(state, acme, "102", "Beta").await;
    create(state, acme, "103", "Gamma").await;
    service::patch(
        state,
        acme,
        "101",
        ExtensionPatch {
            class_of_service: Some(Some("base".to_string())),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    make_desk(state, acme, "103").await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let get = |uri: &'static str| {
        let router = router.clone();
        let admin = admin.clone();
        async move { send(&router, "GET", uri, &admin, None).await }
    };
    assert_eq!(
        numbers(&get("/api/v1/extensions").await, "number"),
        ["101", "102", "103"]
    );
    assert_eq!(
        numbers(&get("/api/v1/extensions?q=ALF").await, "number"),
        ["101"]
    );
    assert_eq!(
        numbers(&get("/api/v1/extensions?q=10").await, "number"),
        ["101", "102", "103"]
    );
    assert_eq!(
        numbers(&get("/api/v1/extensions?hot_desk=true").await, "number"),
        ["103"]
    );
    assert_eq!(
        numbers(&get("/api/v1/extensions?hot_desk=false").await, "number"),
        ["101", "102"]
    );
    assert_eq!(
        numbers(&get("/api/v1/extensions?class_of_service=").await, "number"),
        ["102", "103"]
    );
    assert_eq!(
        numbers(
            &get("/api/v1/extensions?class_of_service=base").await,
            "number"
        ),
        ["101"]
    );
    let reply = get("/api/v1/extensions?hot_desk=forse").await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("hot_desk"));
    let reply = get("/api/v1/extensions?limit=0").await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);

    let mut seen = Vec::new();
    let mut uri = "/api/v1/extensions?limit=1".to_string();
    loop {
        let reply = send(&router, "GET", &uri, &admin, None).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        seen.extend(numbers(&reply, "number"));
        match reply.body["next_cursor"].as_str() {
            Some(cursor) => uri = format!("/api/v1/extensions?limit=1&cursor={cursor}"),
            None => break,
        }
    }
    assert_eq!(seen, ["101", "102", "103"]);
}

#[tokio::test]
async fn detail_has_user() {
    let cfx = config_fixture().await;
    create(cfx.state(), cfx.acme(), "101", "Alfa").await;
    let (admin_id, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(&router, "GET", "/api/v1/extensions/101", &admin, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["user"], Value::Null);
    let user_id = add_user(&cfx.fx, "mario", &[]).await;
    service::set_user_link(cfx.state(), cfx.acme(), &admin_id, "101", Some(&user_id))
        .await
        .unwrap();
    let reply = send(&router, "GET", "/api/v1/extensions/101", &admin, None).await;
    assert_eq!(reply.body["user"]["id"], user_id.as_str());
    assert_eq!(reply.body["user"]["username"], "mario");
    assert_eq!(reply.body["number"], "101");
    let reply = send(&router, "GET", "/api/v1/extensions/999", &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
}

#[tokio::test]
async fn delete_204_and_in_use_409() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    create(state, acme, "101", "Alfa").await;
    create(state, acme, "102", "Beta").await;
    yggdrasil_telephony::trunk::create_trunk(
        &acme.db,
        "fornitore",
        "Fornitore",
        "sip.example.com",
        5060,
        "utente",
        "segreto",
    )
    .await
    .unwrap();
    yggdrasil_telephony::route::create_inbound_route(
        &acme.db,
        "entrata",
        "fornitore",
        "any",
        &Destination {
            kind: DestinationKind::Extension,
            number: "101".to_string(),
            priority: None,
            greeting: None,
        },
    )
    .await
    .unwrap();
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(&router, "DELETE", "/api/v1/extensions/101", &admin, None).await;
    assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
    assert_eq!(reply.code(), "in_use");
    assert!(reply.users().iter().any(|user| user.contains("entrata")));
    assert!(service::get_extension(state, acme, "101").await.is_ok());

    let reply = send(&router, "DELETE", "/api/v1/extensions/102", &admin, None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    let reply = send(&router, "GET", "/api/v1/extensions/102", &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = send(&router, "DELETE", "/api/v1/extensions/102", &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn malformed_number_is_422() {
    let cfx = config_fixture().await;
    let (_, admin) = cfx.admin().await;
    let reply = send(
        &cfx.router(),
        "POST",
        "/api/v1/extensions",
        &admin,
        Some(json!({"number": "1a!", "display_name": "Sbagliato"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "validation");
    assert_eq!(reply.field(), Some("number"));
}

#[tokio::test]
async fn unknown_field_and_empty_patch_422() {
    let cfx = config_fixture().await;
    create(cfx.state(), cfx.acme(), "101", "Alfa").await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    // Ruling P16: il campo sconosciuto non ha un `field` affidabile.
    for (method, uri, body) in [
        (
            "PATCH",
            "/api/v1/extensions/101",
            json!({"colore": "rosso"}),
        ),
        (
            "POST",
            "/api/v1/extensions",
            json!({"number": "102", "display_name": "B", "colore": "rosso"}),
        ),
        (
            "PUT",
            "/api/v1/extensions/101/pin",
            json!({"pin": "4711", "x": 1}),
        ),
    ] {
        let reply = send(&router, method, uri, &admin, Some(body)).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{method} {uri}"
        );
        assert_eq!(reply.code(), "validation");
    }
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/101",
        &admin,
        Some(json!({})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.code(), "validation");
    let reply = send_raw(
        &router,
        "PATCH",
        "/api/v1/extensions/101",
        &admin,
        &[],
        Some("{rotto".to_string()),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.code(), "validation");
}

#[tokio::test]
async fn other_tenant_not_found() {
    let cfx = config_fixture().await;
    create(cfx.state(), &cfx.beta, "301", "Di beta").await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    for (method, body) in [
        ("GET", None),
        ("PATCH", Some(json!({"display_name": "Preso"}))),
        ("DELETE", None),
    ] {
        let reply = send(&router, method, "/api/v1/extensions/301", &admin, body).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{method}");
        assert!(!reply.body.to_string().contains("beta"));
    }
    let reply = send(&router, "GET", "/api/v1/extensions", &admin, None).await;
    assert!(numbers(&reply, "number").is_empty());
    let reply = send_raw(
        &router,
        "GET",
        "/api/v1/extensions",
        &admin,
        &[("Yggdrasil-Tenant", "beta")],
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "tenant_mismatch");
    assert!(
        service::get_extension(cfx.state(), &cfx.beta, "301")
            .await
            .is_ok()
    );
}

// --- PIN e password ---

#[tokio::test]
async fn pin_set_and_clear() {
    let cfx = config_fixture().await;
    create(cfx.state(), cfx.acme(), "101", "Alfa").await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "PUT",
        "/api/v1/extensions/101/pin",
        &admin,
        Some(json!({"pin": "4711"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["has_pin"], true);
    assert!(!reply.body.to_string().contains("4711"));
    let reply = send(
        &router,
        "PUT",
        "/api/v1/extensions/101/pin",
        &admin,
        Some(json!({"pin": "12"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("pin"));
    let reply = send(
        &router,
        "DELETE",
        "/api/v1/extensions/101/pin",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let reply = send(&router, "GET", "/api/v1/extensions/101", &admin, None).await;
    assert_eq!(reply.body["has_pin"], false);
    assert_eq!(cfx.audit("extension.pin_set").await.len(), 1);
    assert_eq!(cfx.audit("extension.pin_clear").await.len(), 1);
}

#[tokio::test]
async fn sip_password_regenerated() {
    let cfx = config_fixture().await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "POST",
        "/api/v1/extensions",
        &admin,
        Some(json!({"number": "101", "display_name": "Alfa"})),
    )
    .await;
    let first = reply.body["sip_password"].as_str().unwrap().to_string();
    let reply = send(
        &router,
        "POST",
        "/api/v1/extensions/101/sip-password",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let second = reply.body["sip_password"].as_str().unwrap().to_string();
    assert_ne!(first, second);
    assert_eq!(reply.body.as_object().unwrap().len(), 1);
    let reply = send(
        &router,
        "POST",
        "/api/v1/extensions/999/sip-password",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn secrets_never_leak() {
    let cfx = config_fixture().await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "POST",
        "/api/v1/extensions",
        &admin,
        Some(json!({"number": "101", "display_name": "Alfa"})),
    )
    .await;
    let first = reply.body["sip_password"].as_str().unwrap().to_string();
    let reply = send(
        &router,
        "POST",
        "/api/v1/extensions/101/sip-password",
        &admin,
        None,
    )
    .await;
    let second = reply.body["sip_password"].as_str().unwrap().to_string();
    send(
        &router,
        "PUT",
        "/api/v1/extensions/101/pin",
        &admin,
        Some(json!({"pin": "47110815"})),
    )
    .await;
    let entries = format!("{:?}", cfx.audit_all().await);
    for secret in [first.as_str(), second.as_str(), "47110815"] {
        assert!(!entries.contains(secret), "segreto nell'audit");
    }
    assert_eq!(cfx.audit("extension.sip_password").await[0].subject, "101");

    use yggdrasil_server::api_v1::extensions::{CreatedExtension, PinBody, SipPassword};
    let pin: PinBody = serde_json::from_value(json!({"pin": "47110815"})).unwrap();
    assert!(!format!("{pin:?}").contains("47110815"));
    let password = SipPassword {
        sip_password: second.clone(),
    };
    assert!(!format!("{password:?}").contains(&second));
    let info = service::get_extension(cfx.state(), cfx.acme(), "101")
        .await
        .unwrap();
    let created = CreatedExtension {
        extension: info.into(),
        sip_password: second.clone(),
    };
    assert!(!format!("{created:?}").contains(&second));
}

// --- Legame utente-interno ---

#[tokio::test]
async fn user_link_session_only() {
    let cfx = config_fixture().await;
    create(cfx.state(), cfx.acme(), "101", "Alfa").await;
    let user_id = add_user(&cfx.fx, "mario", &[]).await;
    let router = cfx.router();
    let writer: App = cfx
        .app("scrittore", &[(Module::Extensions, Level::Scrittura)])
        .await;
    let reply = send(
        &router,
        "GET",
        "/api/v1/extensions/linkable-users",
        &writer.auth,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "user_required");
    let reply = send(
        &router,
        "PUT",
        "/api/v1/extensions/101/user",
        &writer.auth,
        Some(json!({"user_id": user_id})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "user_required");
    assert!(cfx.audit("extension.user_link").await.is_empty());

    let (admin_id, admin) = cfx.admin().await;
    let reply = send(
        &router,
        "GET",
        "/api/v1/extensions/linkable-users",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(numbers(&reply, "username").contains(&"mario".to_string()));
    let reply = send(
        &router,
        "PUT",
        "/api/v1/extensions/101/user",
        &admin,
        Some(json!({})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("user_id"));
    let reply = send(
        &router,
        "PUT",
        "/api/v1/extensions/101/user",
        &admin,
        Some(json!({"user_id": user_id})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["number"], "101");
    assert_eq!(reply.body["user"]["id"], user_id.as_str());
    let entries = cfx.audit("extension.user_link").await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].user, admin_id);
    let reply = send(
        &router,
        "PUT",
        "/api/v1/extensions/101/user",
        &admin,
        Some(json!({"user_id": null})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["user"], Value::Null);
    assert_eq!(cfx.audit("extension.user_unlink").await.len(), 1);
}

// --- Follow-me e filtro ---

#[tokio::test]
async fn follow_me_cycle() {
    let (cfx, memory) = fixture_with_astdb().await;
    create(cfx.state(), cfx.acme(), "101", "Alfa").await;
    create(cfx.state(), cfx.acme(), "102", "Beta").await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let uri = "/api/v1/extensions/101/follow-me";
    let reply = send(&router, "GET", uri, &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
    let reply = send(&router, "PATCH", uri, &admin, Some(json!({"active": true}))).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);

    let reply = send(
        &router,
        "PUT",
        uri,
        &admin,
        Some(json!({"steps": [step_to("102")], "initial_ring_s": 10})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["initial_ring_s"], 10);
    assert_eq!(reply.body["active"], false);
    assert!(reply.body.get("active_copy").is_none());
    let reply = send(&router, "GET", uri, &admin, None).await;
    assert_eq!(reply.body["steps"][0]["destination"]["number"], "102");
    assert_eq!(reply.body["active"], false);

    let reply = send(&router, "PATCH", uri, &admin, Some(json!({"active": true}))).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["active"], true);
    assert_eq!(memory.value("/ygg/acme/followme/101").as_deref(), Some("1"));
    let entries = cfx.audit("extension.follow_me_active").await;
    assert_eq!(entries[0].subject, "101: on");

    let reply = send(&router, "DELETE", uri, &admin, None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let reply = send(&router, "GET", uri, &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(cfx.audit("extension.follow_me").await.len(), 1);
    assert_eq!(cfx.audit("extension.follow_me_delete").await.len(), 1);
}

#[tokio::test]
async fn follow_me_active_unavailable() {
    let cfx = config_fixture().await;
    create(cfx.state(), cfx.acme(), "101", "Alfa").await;
    create(cfx.state(), cfx.acme(), "102", "Beta").await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let uri = "/api/v1/extensions/101/follow-me";
    let reply = send(
        &router,
        "PUT",
        uri,
        &admin,
        Some(json!({"steps": [step_to("102")]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = send(&router, "PATCH", uri, &admin, Some(json!({"active": true}))).await;
    assert_eq!(
        reply.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "unavailable");
    let stored = yggdrasil_server::services::follow_me::get(cfx.state(), cfx.acme(), "101")
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.active_copy);
    assert!(cfx.audit("extension.follow_me_active").await.is_empty());
}

#[tokio::test]
async fn secretary_masks_without_personal_data() {
    let (cfx, _memory) = fixture_with_astdb().await;
    create(cfx.state(), cfx.acme(), "101", "Alfa").await;
    create(cfx.state(), cfx.acme(), "102", "Beta").await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let uri = "/api/v1/extensions/101/secretary-filter";
    let reply = send(&router, "GET", uri, &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = send(
        &router,
        "PUT",
        uri,
        &admin,
        Some(json!({"secretaries": ["102"], "pass_numbers": ["0612345678"]})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["secretaries"][0], "102");
    assert_eq!(reply.body["active"], false);
    assert!(reply.body.get("active_copy").is_none());

    add_role(
        &cfx.fx,
        "lettore-dati",
        40,
        &[
            (Module::Extensions, Level::Elenco),
            (Module::PersonalData, Level::Lettura),
        ],
    )
    .await;
    let reader = cfx.session("lettrice", &["lettore-dati"]).await;
    let reply = send(&router, "GET", uri, &reader, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["pass_numbers"][0], "0612345678");

    let app = cfx
        .app("lettore", &[(Module::Extensions, Level::Elenco)])
        .await;
    let reply = send(&router, "GET", uri, &app.auth, None).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_ne!(reply.body["pass_numbers"][0], "0612345678");
    assert!(!reply.body.to_string().contains("0612345678"));

    let reply = send(&router, "PATCH", uri, &admin, Some(json!({"active": true}))).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["active"], true);
    let reply = send(&router, "DELETE", uri, &admin, None).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let reply = send(&router, "DELETE", uri, &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = send(&router, "PATCH", uri, &admin, Some(json!({"active": true}))).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

// --- Postazioni ---

#[tokio::test]
async fn desks_list_detail_occupant() {
    let (cfx, _memory) = fixture_with_astdb().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    for (number, name) in [("101", "Alfa"), ("150", "Banco 1"), ("151", "Banco 2")] {
        create(state, acme, number, name).await;
    }
    make_desk(state, acme, "151").await;
    make_desk(state, acme, "150").await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(&router, "GET", "/api/v1/hot-desks", &admin, None).await;
    assert_eq!(numbers(&reply, "desk"), ["150", "151"]);
    let reply = send(&router, "GET", "/api/v1/hot-desks/101", &admin, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = send(
        &router,
        "GET",
        "/api/v1/hot-desks?occupied=forse",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("occupied"));

    let reply = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/150/occupant",
        &admin,
        Some(json!({"extension": "101"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["desk"], "150");
    assert_eq!(reply.body["occupant"], "101");
    assert_eq!(reply.body["occupant_name"], "Alfa");
    let reply = send(
        &router,
        "GET",
        "/api/v1/hot-desks?occupied=true",
        &admin,
        None,
    )
    .await;
    assert_eq!(numbers(&reply, "desk"), ["150"]);
    let reply = send(
        &router,
        "GET",
        "/api/v1/hot-desks?occupied=false",
        &admin,
        None,
    )
    .await;
    assert_eq!(numbers(&reply, "desk"), ["151"]);
    let reply = send(&router, "GET", "/api/v1/hot-desks/150", &admin, None).await;
    assert_eq!(reply.body["occupant"], "101");

    let reply = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/150/occupant",
        &admin,
        Some(json!({"extension": "151"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("extension"));
    let reply = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/101/occupant",
        &admin,
        Some(json!({"extension": "150"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.field(), Some("desk"));

    let reply = send(
        &router,
        "DELETE",
        "/api/v1/hot-desks/150/occupant",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let reply = send(
        &router,
        "DELETE",
        "/api/v1/hot-desks/150/occupant",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    let reply = send(&router, "GET", "/api/v1/hot-desks/150", &admin, None).await;
    assert_eq!(reply.body["occupant"], Value::Null);
    let reply = send(
        &router,
        "DELETE",
        "/api/v1/hot-desks/999/occupant",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn desk_unavailable_503() {
    let cfx = config_fixture().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    create(state, acme, "101", "Alfa").await;
    create(state, acme, "150", "Banco").await;
    make_desk(state, acme, "150").await;
    let (_, admin) = cfx.admin().await;
    let router = cfx.router();
    let reply = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/150/occupant",
        &admin,
        Some(json!({"extension": "101"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        reply.body
    );
    assert_eq!(reply.code(), "unavailable");
    let reply = send(
        &router,
        "DELETE",
        "/api/v1/hot-desks/150/occupant",
        &admin,
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    let reply = send(&router, "GET", "/api/v1/hot-desks/150", &admin, None).await;
    assert_eq!(reply.body["occupant"], Value::Null);
    assert!(cfx.audit("hot_desk.login").await.is_empty());
}

// --- Audit ---

#[tokio::test]
async fn audit_entries_with_actor() {
    let (cfx, _memory) = fixture_with_astdb().await;
    let (state, acme) = (cfx.state(), cfx.acme());
    create(state, acme, "150", "Banco").await;
    make_desk(state, acme, "150").await;
    let (admin_id, admin) = cfx.admin().await;
    let app = cfx
        .app("scrittore", &[(Module::Extensions, Level::Scrittura)])
        .await;
    let router = cfx.router();
    for (auth, number) in [(&admin, "101"), (&app.auth, "102")] {
        let reply = send(
            &router,
            "POST",
            "/api/v1/extensions",
            auth,
            Some(json!({"number": number, "display_name": "Nuovo"})),
        )
        .await;
        assert_eq!(reply.status, StatusCode::CREATED);
        let base = format!("/api/v1/extensions/{number}");
        send(
            &router,
            "PATCH",
            &base,
            auth,
            Some(json!({"max_devices": 2})),
        )
        .await;
        send(&router, "POST", &format!("{base}/sip-password"), auth, None).await;
    }
    let reply = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/150/occupant",
        &admin,
        Some(json!({"extension": "101"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = send(
        &router,
        "PUT",
        "/api/v1/hot-desks/150/occupant",
        &app.auth,
        Some(json!({"extension": "102"})),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    for action in [
        "extension.create",
        "extension.update",
        "extension.sip_password",
    ] {
        let entries = cfx.audit(action).await;
        let pairs: Vec<(String, String)> = entries
            .into_iter()
            .map(|entry| (entry.user, entry.subject))
            .collect();
        assert_eq!(
            pairs,
            [
                (admin_id.clone(), "101".to_string()),
                (app.actor.clone(), "102".to_string())
            ],
            "{action}"
        );
    }
    let entries = cfx.audit("hot_desk.login").await;
    let pairs: Vec<(String, String)> = entries
        .into_iter()
        .map(|entry| (entry.user, entry.subject))
        .collect();
    assert_eq!(
        pairs,
        [
            (admin_id.clone(), "150 ← 101".to_string()),
            (app.actor.clone(), "150 ← 102".to_string())
        ]
    );
}

// --- OpenAPI ---

#[tokio::test]
async fn openapi_lists_extension_routes() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    for (method, uri, _) in MATRIX {
        let path = uri.replace("/201", "/{number}").replace("/203", "/{desk}");
        let operation = &document["paths"][&path][method.to_lowercase()];
        assert!(operation.is_object(), "{method} {path} assente");
        let responses = operation["responses"].as_object().unwrap();
        for status in ["401", "403", "429"] {
            assert!(
                responses.contains_key(status),
                "{method} {path} senza {status}"
            );
        }
    }
    let schemas = &document["components"]["schemas"];
    for name in [
        "Extension",
        "ExtensionDetail",
        "CreatedExtension",
        "HotDesk",
        "FollowMe",
        "SecretaryFilterView",
        "ExtensionPatchBody",
        "PinBody",
    ] {
        assert!(schemas[name].is_object(), "schema {name} assente");
    }
    // I tipi di risposta sono quelli della v1: `active`, non `active_copy`.
    for name in ["FollowMe", "SecretaryFilterView"] {
        let properties = &schemas[name]["properties"];
        assert!(properties["active"].is_object(), "{name}");
        assert!(properties.get("active_copy").is_none(), "{name}");
    }
    let extension = &schemas["Extension"]["properties"];
    for secret in ["sip_password", "pin", "pin_hash", "mobile_delay"] {
        assert!(extension.get(secret).is_none(), "{secret}");
    }
    assert!(
        schemas["CreatedExtension"]
            .to_string()
            .contains("sip_password"),
        "CreatedExtension senza sip_password"
    );
}

// --- Telefono nel browser (pezzo 12a, spec 12 §8.4) ---

/// Testo OpenAPI del campo `webrtc` (spec 12 §8.4, alla lettera).
const WEBRTC_DESCRIPTION: &str = "Telefono nel browser (WebRTC) dell'interno: lo usa l'utente legato dalla pagina «Il mio telefono». La credenziale non è mai esposta.";

#[tokio::test]
async fn webrtc_field_200_401_403() {
    let cfx = config_fixture().await;
    create(cfx.state(), cfx.acme(), "166", "Browser").await;
    let router = cfx.router();
    let writer = cfx
        .app("scrive", &[(Module::Extensions, Level::Scrittura)])
        .await;
    let reader = cfx
        .app("legge", &[(Module::Extensions, Level::Lettura)])
        .await;
    let body = || Some(json!({"webrtc": true}));
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/166",
        &Auth::None,
        body(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{}", reply.body);
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/166",
        &reader.auth,
        body(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.body);
    let reply = send(&router, "GET", "/api/v1/extensions/166", &reader.auth, None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["webrtc"], false);
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/166",
        &writer.auth,
        body(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["webrtc"], true);
    let reply = send(&router, "GET", "/api/v1/extensions/166", &reader.auth, None).await;
    assert_eq!(reply.body["webrtc"], true);
    // Audit della configurazione, mai la password.
    let entries = cfx.audit("extension.update").await;
    let pairs: Vec<(String, String)> = entries
        .into_iter()
        .map(|entry| (entry.user, entry.subject))
        .collect();
    assert_eq!(
        pairs,
        [(writer.actor.clone(), "166 webrtc true".to_string())]
    );
    // Un valore che non è un booleano: 422 come gli altri campi.
    let reply = send(
        &router,
        "PATCH",
        "/api/v1/extensions/166",
        &writer.auth,
        Some(json!({"webrtc": "sì"})),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn openapi_extension_webrtc() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    let schemas = &document["components"]["schemas"];
    for name in ["Extension", "NewExtensionBody", "ExtensionPatchBody"] {
        let field = &schemas[name]["properties"]["webrtc"];
        assert!(field.is_object(), "{name}: {}", schemas[name]);
        assert_eq!(field["description"], WEBRTC_DESCRIPTION, "{name}");
    }
    // In lettura è sempre presente; nei corpi è facoltativo.
    let required = schemas["Extension"]["required"].as_array().unwrap();
    assert!(required.iter().any(|name| name == "webrtc"), "{required:?}");
    for name in ["NewExtensionBody", "ExtensionPatchBody"] {
        let required = schemas[name]["required"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(!required.iter().any(|field| field == "webrtc"), "{name}");
    }
}
