//! Code nella v1 (Fase 4, pezzo 7b, spec §15): servizi e rotte, Task 5 del piano. Fixture
//! comune: `crate::config_v1`. Interni, audio, trunk, rotte in entrata e IVR si creano col
//! dominio; operatori e stato dal vivo passano da un AstDB finto in memoria, come nei test di
//! oggi (`call_apps_api`).

use crate::config_v1::{Auth, ConfigFx, ReloadCounter, Reply, config_fixture, send};

use axum::Router;
use axum::http::StatusCode;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use yggdrasil_acl::{Level, Module};
use yggdrasil_server::services::astdb::{
    AstDb, AstDbError, AstDbFuture, QueueMemberState, QueueOp, QueueState,
};
use yggdrasil_telephony::extension::{create_extension, find_extension};
use yggdrasil_telephony::ivr::{Ivr, create_ivr};
use yggdrasil_telephony::queue::{QueueStrategy, create_queue, find_queue};
use yggdrasil_telephony::route::{Destination, DestinationKind, create_inbound_route};
use yggdrasil_telephony::sound::{SoundOrigin, create_sound};
use yggdrasil_telephony::trunk::create_trunk;

/// Testo di una libreria (AstDB) che non deve mai arrivare nelle risposte.
const LIBRARY: &str = "dettaglio-interno-della-libreria";

// --- AstDB finto ---

/// Asterisk finto: AstDB e membri delle code in memoria; `down` fa fallire
/// operatori e letture dal vivo con un errore che porta il testo della
/// libreria.
#[derive(Default)]
struct FakeQueues {
    db: Mutex<BTreeMap<String, String>>,
    members: Mutex<BTreeMap<String, BTreeMap<String, bool>>>,
    ops: Mutex<Vec<String>>,
    down: AtomicBool,
}

impl FakeQueues {
    fn ops(&self) -> Vec<String> {
        self.ops.lock().unwrap().clone()
    }

    fn member(&self, queue: &str, extension: &str) -> Option<bool> {
        self.members
            .lock()
            .unwrap()
            .get(queue)
            .and_then(|members| members.get(extension).copied())
    }

    fn failure(&self) -> Option<AstDbError> {
        self.down
            .load(Ordering::SeqCst)
            .then(|| AstDbError::Protocol(LIBRARY.to_string()))
    }
}

impl AstDb for FakeQueues {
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

    fn queue_op<'a>(
        &'a self,
        op: QueueOp,
        slug: &'a str,
        queue: &'a str,
        extension: &'a str,
    ) -> AstDbFuture<'a, String> {
        Box::pin(async move {
            if let Some(error) = self.failure() {
                return Err(error);
            }
            self.ops
                .lock()
                .unwrap()
                .push(format!("{op:?} {queue} {extension}"));
            let pause_key = format!("ygg/{slug}/qpause/{queue}/{extension}");
            let mut members = self.members.lock().unwrap();
            let entry = members.entry(queue.to_string()).or_default();
            let result = match op {
                QueueOp::Add if entry.contains_key(extension) => "MEMBERALREADY",
                QueueOp::Add => {
                    entry.insert(extension.to_string(), false);
                    self.db.lock().unwrap().insert(pause_key, "0".to_string());
                    "ADDED"
                }
                QueueOp::Remove => {
                    if entry.remove(extension).is_some() {
                        "REMOVED"
                    } else {
                        "NOTINQUEUE"
                    }
                }
                QueueOp::Pause | QueueOp::Resume => match entry.get_mut(extension) {
                    Some(paused) => {
                        *paused = op == QueueOp::Pause;
                        if op == QueueOp::Pause {
                            "PAUSED"
                        } else {
                            "UNPAUSED"
                        }
                    }
                    None => "NOTFOUND",
                },
            };
            Ok(result.to_string())
        })
    }

    fn queue_read<'a>(&'a self, _slug: &'a str, queue: &'a str) -> AstDbFuture<'a, QueueState> {
        Box::pin(async move {
            if let Some(error) = self.failure() {
                return Err(error);
            }
            let members = self
                .members
                .lock()
                .unwrap()
                .get(queue)
                .map(|members| {
                    members
                        .iter()
                        .map(|(extension, paused)| QueueMemberState {
                            extension: extension.clone(),
                            paused: *paused,
                            state: "NOT_INUSE".to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(QueueState {
                exists: true,
                members,
                waiting: 1,
            })
        })
    }
}

// --- Aiuti ---

/// Fixture con l'AstDB finto nello stato.
async fn fixture_with_astdb() -> (ConfigFx, Arc<FakeQueues>) {
    let mut cfx = config_fixture().await;
    let fake = Arc::new(FakeQueues::default());
    cfx.fx.state.hotdesk.backend = Some(fake.clone() as Arc<dyn AstDb>);
    (cfx, fake)
}

/// Interni `101`, `102`, `103` in `db`.
async fn extensions(db: &mongodb::Database, slug: &str) {
    for number in ["101", "102", "103"] {
        if find_extension(db, number).await.unwrap().is_none() {
            create_extension(db, number, "Interno", slug).await.unwrap();
        }
    }
}

/// Audio `attesa`, `benvenuto`, `periodico` in `db`.
async fn sounds(db: &mongodb::Database) {
    for name in ["attesa", "benvenuto", "periodico"] {
        create_sound(db, name, None, SoundOrigin::Pending, 0, None)
            .await
            .unwrap();
    }
}

fn expect(reply: &Reply, status: StatusCode, what: &str) {
    assert_eq!(reply.status, status, "{what}: {}", reply.body);
}

fn extension_destination(number: &str) -> Value {
    json!({"kind": "extension", "number": number})
}

/// Coda `number` creata dalla v1 con i membri fissi `members`.
async fn queue(router: &Router, auth: &Auth, number: &str, name: &str, members: &[&str]) {
    let r = send(
        router,
        "POST",
        "/api/v1/queues",
        auth,
        Some(json!({
            "number": number,
            "display_name": name,
            "strategy": "ring_all",
            "members": members,
        })),
    )
    .await;
    expect(&r, StatusCode::CREATED, &format!("coda {number}"));
}

/// Coda `800` (fisso `101`, autorizzati `102` e `103`).
async fn queue_with_agents(router: &Router, auth: &Auth) {
    queue(router, auth, "800", "Supporto", &["101"]).await;
    let r = send(
        router,
        "PATCH",
        "/api/v1/queues/800",
        auth,
        Some(json!({"dynamic_agents": ["102", "103"]})),
    )
    .await;
    expect(&r, StatusCode::OK, "operatori autorizzati");
}

fn numbers(reply: &Reply) -> Vec<String> {
    reply.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["number"].as_str().unwrap().to_string())
        .collect()
}

/// Lo stato dal vivo di `extension` (`logged_in`, `paused`).
fn agent_state(live: &Value, extension: &str) -> Option<(bool, bool)> {
    live["agents"].as_array().unwrap().iter().find_map(|agent| {
        (agent["extension"] == extension).then(|| {
            (
                agent["logged_in"].as_bool().unwrap(),
                agent["paused"].as_bool().unwrap(),
            )
        })
    })
}

/// Le chiavi della risorsa: il numero e tutti i campi della configurazione.
const VIEW_KEYS: [&str; 20] = [
    "number",
    "display_name",
    "strategy",
    "members",
    "moh",
    "join_sound",
    "announce_every_s",
    "announce_position",
    "announce_holdtime",
    "periodic_sound",
    "max_wait_s",
    "on_timeout",
    "max_len",
    "on_full",
    "on_no_agents",
    "agent_ring_s",
    "retry_s",
    "wrapup_s",
    "dynamic_agents",
    "record",
];

fn assert_full_view(view: &Value, what: &str) {
    let keys: BTreeSet<&str> = view
        .as_object()
        .unwrap_or_else(|| panic!("{what}: {view}"))
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, VIEW_KEYS.into_iter().collect(), "{what}: {view}");
}

// --- Permessi ---

/// Le 10 rotte: metodo, percorso concreto e livello che basta.
const MATRIX: &[(&str, &str, Level)] = &[
    ("GET", "/api/v1/queues", Level::Elenco),
    ("POST", "/api/v1/queues", Level::Scrittura),
    ("GET", "/api/v1/queues/800", Level::Lettura),
    ("PATCH", "/api/v1/queues/800", Level::Scrittura),
    ("DELETE", "/api/v1/queues/800", Level::Scrittura),
    ("GET", "/api/v1/queues/800/live", Level::Elenco),
    (
        "POST",
        "/api/v1/queues/800/agents/102/login",
        Level::Scrittura,
    ),
    (
        "POST",
        "/api/v1/queues/800/agents/102/logout",
        Level::Scrittura,
    ),
    (
        "POST",
        "/api/v1/queues/800/agents/102/pause",
        Level::Scrittura,
    ),
    (
        "POST",
        "/api/v1/queues/800/agents/102/resume",
        Level::Scrittura,
    ),
];

/// Senza credenziale 401, senza il modulo 403; con `Elenco` passano elenco e
/// vista dal vivo, con `Lettura` anche il dettaglio; le scritture e i
/// comandi vogliono `Scrittura`.
#[tokio::test]
async fn permissions_matrix() {
    let (cfx, _fake) = fixture_with_astdb().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue_with_agents(&router, &admin).await;
    let lister = cfx.app("elenco", &[(Module::Queues, Level::Elenco)]).await;
    let reader = cfx
        .app("lettore", &[(Module::Queues, Level::Lettura)])
        .await;
    let stranger = cfx
        .app("estraneo", &[(Module::Trunks, Level::Scrittura)])
        .await;
    assert_eq!(MATRIX.len(), 10);
    for (method, uri, level) in MATRIX {
        let what = format!("{method} {uri}");
        let reply = send(&router, method, uri, &Auth::None, None).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{what}");
        let reply = send(&router, method, uri, &stranger.auth, None).await;
        assert_eq!(reply.status, StatusCode::FORBIDDEN, "{what}");
        assert_eq!(reply.code(), "forbidden", "{what}");
        for (app, app_level) in [(&lister, Level::Elenco), (&reader, Level::Lettura)] {
            let reply = send(&router, method, uri, &app.auth, None).await;
            if app_level >= *level {
                expect(&reply, StatusCode::OK, &format!("{what} con {app_level:?}"));
            } else {
                assert_eq!(
                    reply.status,
                    StatusCode::FORBIDDEN,
                    "{what} con {app_level:?}: {}",
                    reply.body
                );
                assert_eq!(reply.code(), "forbidden", "{what}");
            }
        }
    }
    // L'amministratore passa ovunque (i comandi in ordine: entra, pausa,
    // riprende, esce; la cancellazione per ultima).
    for (method, uri, body) in [
        (
            "POST",
            "/api/v1/queues",
            Some(json!({"number": "801", "display_name": "Altra", "strategy": "linear"})),
        ),
        ("GET", "/api/v1/queues", None),
        ("GET", "/api/v1/queues/800", None),
        ("PATCH", "/api/v1/queues/800", Some(json!({"wrapup_s": 5}))),
        ("GET", "/api/v1/queues/800/live", None),
        ("POST", "/api/v1/queues/800/agents/102/login", None),
        ("POST", "/api/v1/queues/800/agents/102/pause", None),
        ("POST", "/api/v1/queues/800/agents/102/resume", None),
        ("POST", "/api/v1/queues/800/agents/102/logout", None),
    ] {
        let reply = send(&router, method, uri, &admin, body).await;
        assert!(reply.status.is_success(), "{method} {uri}: {}", reply.body);
    }
    let reply = send(&router, "DELETE", "/api/v1/queues/800", &admin, None).await;
    expect(&reply, StatusCode::NO_CONTENT, "cancellazione");
}

// --- Creazione, elenco e dettaglio ---

#[tokio::test]
async fn create_with_members_list() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "POST",
        "/api/v1/queues",
        &admin,
        Some(json!({
            "number": "800",
            "display_name": "Supporto",
            "strategy": "rr_memory",
            "members": ["101", "102"],
        })),
    )
    .await;
    expect(&r, StatusCode::CREATED, "creazione");
    assert_eq!(counter.settled().await, 1);
    assert_full_view(&r.body, "creazione");
    assert_eq!(r.body["number"], "800");
    assert_eq!(r.body["display_name"], "Supporto");
    assert_eq!(r.body["strategy"], "rr_memory");
    assert_eq!(r.body["members"], json!(["101", "102"]));
    // I predefiniti del dominio.
    assert_eq!(r.body["moh"], json!({"kind": "system"}));
    assert_eq!(r.body["announce_every_s"], 60);
    assert_eq!(r.body["agent_ring_s"], 15);
    assert_eq!(r.body["retry_s"], 5);
    assert_eq!(r.body["wrapup_s"], 0);
    assert_eq!(r.body["dynamic_agents"], json!([]));
    assert_eq!(r.body["max_wait_s"], Value::Null);
    assert_eq!(r.body["record"]["enabled"], false);
    let stored = find_queue(&cfx.acme().db, "800").await.unwrap().unwrap();
    assert_eq!(stored.members, vec!["101", "102"]);

    // Senza membri: lista vuota.
    let r = send(
        &router,
        "POST",
        "/api/v1/queues",
        &admin,
        Some(json!({"number": "801", "display_name": "Vuota", "strategy": "linear"})),
    )
    .await;
    expect(&r, StatusCode::CREATED, "senza membri");
    assert_eq!(r.body["members"], json!([]));

    // Numero già usato: 409 `duplicate` su `number`.
    let r = send(
        &router,
        "POST",
        "/api/v1/queues",
        &admin,
        Some(json!({"number": "800", "display_name": "Doppia", "strategy": "linear"})),
    )
    .await;
    expect(&r, StatusCode::CONFLICT, "doppione");
    assert_eq!(r.code(), "duplicate");
    assert_eq!(r.field(), Some("number"));
}

#[tokio::test]
async fn list_has_full_settings() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue(&router, &admin, "801", "Seconda", &[]).await;
    queue(&router, &admin, "800", "Prima", &["101"]).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/queues/800",
        &admin,
        Some(json!({
            "max_wait_s": 120,
            "on_timeout": extension_destination("102"),
            "wrapup_s": 10,
        })),
    )
    .await;
    expect(&r, StatusCode::OK, "modifica");

    let r = send(&router, "GET", "/api/v1/queues", &admin, None).await;
    expect(&r, StatusCode::OK, "elenco");
    assert_eq!(numbers(&r), vec!["800", "801"]);
    for item in r.body["items"].as_array().unwrap() {
        assert_full_view(item, "elenco");
    }
    let first = &r.body["items"][0];
    assert_eq!(first["max_wait_s"], 120);
    assert_eq!(first["on_timeout"], extension_destination("102"));
    assert_eq!(first["wrapup_s"], 10);

    let r = send(&router, "GET", "/api/v1/queues/800", &admin, None).await;
    expect(&r, StatusCode::OK, "dettaglio");
    assert_full_view(&r.body, "dettaglio");
    assert_eq!(r.body["members"], json!(["101"]));
    assert_eq!(r.body["max_wait_s"], 120);

    let r = send(&router, "GET", "/api/v1/queues/899", &admin, None).await;
    expect(&r, StatusCode::NOT_FOUND, "coda assente");
    assert_eq!(r.code(), "not_found");
}

#[tokio::test]
async fn filters() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue(&router, &admin, "800", "Supporto", &["101"]).await;
    queue(&router, &admin, "801", "Amministrazione", &[]).await;
    queue(&router, &admin, "802", "Vendite", &[]).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/queues/801",
        &admin,
        Some(json!({"dynamic_agents": ["102"]})),
    )
    .await;
    expect(&r, StatusCode::OK, "autorizzati");

    for (query, expected) in [
        ("q=vend", vec!["802"]),
        ("q=VEND", vec!["802"]),
        ("q=80", vec!["800", "801", "802"]),
        ("q=801", vec!["801"]),
        ("member=101", vec!["800"]),
        ("member=102", vec!["801"]),
        ("member=103", vec![]),
        ("q=supp&member=101", vec!["800"]),
    ] {
        let r = send(
            &router,
            "GET",
            &format!("/api/v1/queues?{query}"),
            &admin,
            None,
        )
        .await;
        expect(&r, StatusCode::OK, query);
        assert_eq!(numbers(&r), expected, "{query}");
    }
    let r = send(&router, "GET", "/api/v1/queues?member=a%20b", &admin, None).await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "membro non valido");
    assert_eq!(r.field(), Some("member"));

    // Pagine per numero.
    let r = send(&router, "GET", "/api/v1/queues?limit=2", &admin, None).await;
    expect(&r, StatusCode::OK, "prima pagina");
    assert_eq!(numbers(&r), vec!["800", "801"]);
    let cursor = r.body["next_cursor"].as_str().unwrap().to_string();
    let r = send(
        &router,
        "GET",
        &format!("/api/v1/queues?limit=2&cursor={cursor}"),
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::OK, "seconda pagina");
    assert_eq!(numbers(&r), vec!["802"]);
    assert_eq!(r.body["next_cursor"], Value::Null);
}

// --- Modifica ---

#[tokio::test]
async fn patch_absent_keeps_null_clears() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    sounds(&cfx.acme().db).await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue(&router, &admin, "800", "Supporto", &["101"]).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/queues/800",
        &admin,
        Some(json!({
            "max_wait_s": 60,
            "on_timeout": extension_destination("102"),
            "join_sound": "benvenuto",
            "record": {"enabled": true, "announce": false, "announce_sound": null},
        })),
    )
    .await;
    expect(&r, StatusCode::OK, "prima modifica");
    assert_eq!(r.body["max_wait_s"], 60);
    assert_eq!(r.body["join_sound"], "benvenuto");
    assert_eq!(r.body["record"]["enabled"], true);

    // Solo il nome: il resto resta.
    let r = send(
        &router,
        "PATCH",
        "/api/v1/queues/800",
        &admin,
        Some(json!({"display_name": "Assistenza"})),
    )
    .await;
    expect(&r, StatusCode::OK, "nome");
    assert_eq!(r.body["display_name"], "Assistenza");
    assert_eq!(r.body["members"], json!(["101"]));
    assert_eq!(r.body["max_wait_s"], 60);
    assert_eq!(r.body["on_timeout"], extension_destination("102"));
    assert_eq!(r.body["join_sound"], "benvenuto");
    assert_eq!(r.body["record"]["enabled"], true);

    // `null` toglie; `record` assente resta acceso.
    let r = send(
        &router,
        "PATCH",
        "/api/v1/queues/800",
        &admin,
        Some(json!({"max_wait_s": null, "on_timeout": null, "join_sound": null})),
    )
    .await;
    expect(&r, StatusCode::OK, "null");
    assert_eq!(r.body["max_wait_s"], Value::Null);
    assert_eq!(r.body["on_timeout"], Value::Null);
    assert_eq!(r.body["join_sound"], Value::Null);
    assert_eq!(r.body["display_name"], "Assistenza");
    assert_eq!(r.body["record"]["enabled"], true);
    let stored = find_queue(&cfx.acme().db, "800").await.unwrap().unwrap();
    assert_eq!(stored.max_wait_s, None);
    assert_eq!(stored.on_timeout, None);
    assert_eq!(stored.join_sound, None);
    assert!(stored.record.enabled);
    assert_eq!(stored.display_name, "Assistenza");

    // Il dettaglio dice lo stesso.
    let detail = send(&router, "GET", "/api/v1/queues/800", &admin, None).await;
    assert_eq!(detail.body, r.body);
}

/// Nome nuovo e uscita verso un ring group che non c'è: 422 sull'uscita,
/// coda invariata, nessuna notifica, nessuna voce d'audit.
#[tokio::test]
async fn patch_validates_before_writing() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue(&router, &admin, "800", "Supporto", &["101"]).await;
    let before = find_queue(&cfx.acme().db, "800").await.unwrap().unwrap();

    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/queues/800",
        &admin,
        Some(json!({
            "display_name": "Nuovo nome",
            "max_wait_s": 60,
            "on_timeout": {"kind": "ring_group", "number": "manca"},
        })),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "uscita inesistente");
    assert_eq!(r.code(), "validation");
    assert_eq!(r.field(), Some("on_timeout"));
    let r = send(
        &router,
        "PATCH",
        "/api/v1/queues/800",
        &admin,
        Some(json!({"display_name": "Nuovo nome", "agent_ring_s": 1})),
    )
    .await;
    expect(&r, StatusCode::UNPROCESSABLE_ENTITY, "squillo");
    assert_eq!(r.field(), Some("agent_ring_s"));
    assert_eq!(counter.settled().await, 0);
    assert_eq!(
        find_queue(&cfx.acme().db, "800").await.unwrap().unwrap(),
        before
    );
    assert!(cfx.audit("queue.update").await.is_empty());

    let r = send(
        &router,
        "PATCH",
        "/api/v1/queues/899",
        &admin,
        Some(json!({"display_name": "Nessuna"})),
    )
    .await;
    expect(&r, StatusCode::NOT_FOUND, "coda assente");
}

/// Ogni campo validato dal dominio dà 422 con il suo nome in `field`.
#[tokio::test]
async fn write_errors_name_the_field() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    sounds(&cfx.acme().db).await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue(&router, &admin, "800", "Supporto", &["101"]).await;
    // Un'uscita a tempo scaduto e una a coda piena già salvate.
    let r = send(
        &router,
        "PATCH",
        "/api/v1/queues/800",
        &admin,
        Some(json!({
            "max_wait_s": 60,
            "on_timeout": extension_destination("102"),
            "max_len": 5,
            "on_full": extension_destination("103"),
        })),
    )
    .await;
    expect(&r, StatusCode::OK, "uscite");
    let before = find_queue(&cfx.acme().db, "800").await.unwrap().unwrap();
    let counter = ReloadCounter::start(cfx.state()).await;

    let cases: Vec<(Value, &str)> = vec![
        (json!({"members": ["1 0"]}), "members"),
        (json!({"dynamic_agents": ["199"]}), "dynamic_agents"),
        (json!({"dynamic_agents": ["102", "102"]}), "dynamic_agents"),
        (json!({"dynamic_agents": ["a-b"]}), "dynamic_agents"),
        (
            json!({"moh": {"kind": "sounds", "names": [], "random": false}}),
            "moh",
        ),
        (
            json!({"moh": {"kind": "sounds", "names": ["manca"], "random": false}}),
            "moh",
        ),
        (
            json!({"moh": {"kind": "sounds", "names": ["attesa", "attesa"], "random": true}}),
            "moh",
        ),
        (json!({"join_sound": "manca"}), "join_sound"),
        (json!({"join_sound": "non valido"}), "join_sound"),
        (json!({"periodic_sound": "manca"}), "periodic_sound"),
        (
            json!({"join_sound": "benvenuto", "periodic_sound": "manca"}),
            "periodic_sound",
        ),
        (json!({"announce_every_s": 5}), "announce_every_s"),
        (json!({"announce_every_s": 5000}), "announce_every_s"),
        (json!({"max_wait_s": 1}), "max_wait_s"),
        (json!({"max_wait_s": null}), "max_wait_s"),
        (json!({"max_len": 0}), "max_len"),
        (json!({"max_len": null}), "max_len"),
        (
            json!({"on_timeout": extension_destination("199")}),
            "on_timeout",
        ),
        (
            json!({"max_wait_s": null, "on_timeout": extension_destination("101")}),
            "on_timeout",
        ),
        (
            json!({"on_full": {"kind": "queue", "number": "899"}}),
            "on_full",
        ),
        (
            json!({"on_no_agents": {"kind": "external", "number": "0612345678"}}),
            "on_no_agents",
        ),
        (
            json!({"on_no_agents": {"kind": "hangup", "number": "5"}}),
            "on_no_agents",
        ),
        (
            json!({"on_no_agents": {"kind": "ivr", "number": "manca"}}),
            "on_no_agents",
        ),
        (
            json!({
                "on_timeout": extension_destination("101"),
                "on_no_agents": {"kind": "ring_group", "number": "manca"},
            }),
            "on_no_agents",
        ),
        (
            json!({"on_no_agents": {"kind": "queue", "number": "800"}}),
            "on_no_agents",
        ),
        (json!({"agent_ring_s": 1}), "agent_ring_s"),
        (json!({"retry_s": 0}), "retry_s"),
        (json!({"wrapup_s": 9999}), "wrapup_s"),
    ];
    for (body, field) in cases {
        let r = send(
            &router,
            "PATCH",
            "/api/v1/queues/800",
            &admin,
            Some(body.clone()),
        )
        .await;
        assert_eq!(
            r.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {}",
            r.body
        );
        assert_eq!(r.code(), "validation", "{body}");
        assert_eq!(r.field(), Some(field), "{body}: {}", r.body);
    }
    assert_eq!(counter.settled().await, 0);
    assert_eq!(
        find_queue(&cfx.acme().db, "800").await.unwrap().unwrap(),
        before
    );

    // Creazione: numero e membri.
    for (body, field) in [
        (
            json!({"number": "new", "display_name": "X", "strategy": "linear"}),
            "number",
        ),
        (
            json!({"number": "8 0", "display_name": "X", "strategy": "linear"}),
            "number",
        ),
        (
            json!({"number": "810", "display_name": "X", "strategy": "linear", "members": ["a b"]}),
            "members",
        ),
    ] {
        let r = send(
            &router,
            "POST",
            "/api/v1/queues",
            &admin,
            Some(body.clone()),
        )
        .await;
        assert_eq!(
            r.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {}",
            r.body
        );
        assert_eq!(r.field(), Some(field), "{body}: {}", r.body);
    }
}

/// Membri, musica e uscite in una richiesta: una rigenerazione; anche
/// creazione e cancellazione una ciascuna.
#[tokio::test]
async fn patch_one_reload() {
    let cfx = config_fixture().await;
    extensions(&cfx.acme().db, "acme").await;
    sounds(&cfx.acme().db).await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue(&router, &admin, "800", "Supporto", &["101"]).await;

    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/queues/800",
        &admin,
        Some(json!({
            "members": ["101", "102"],
            "dynamic_agents": ["103"],
            "moh": {"kind": "sounds", "names": ["attesa"], "random": true},
            "periodic_sound": "periodico",
            "max_wait_s": 300,
            "on_timeout": extension_destination("101"),
            "max_len": 10,
            "on_full": extension_destination("102"),
            "on_no_agents": {"kind": "hangup", "number": ""},
        })),
    )
    .await;
    expect(&r, StatusCode::OK, "modifica");
    assert_eq!(counter.settled().await, 1);
    drop(counter);
    let stored = find_queue(&cfx.acme().db, "800").await.unwrap().unwrap();
    assert_eq!(stored.members, vec!["101", "102"]);
    assert_eq!(stored.dynamic_agents, vec!["103"]);
    assert_eq!(stored.max_len, Some(10));

    for (method, uri, body) in [
        (
            "POST",
            "/api/v1/queues",
            Some(json!({"number": "801", "display_name": "Altra", "strategy": "linear"})),
        ),
        ("DELETE", "/api/v1/queues/801", None),
    ] {
        let counter = ReloadCounter::start(cfx.state()).await;
        let r = send(&router, method, uri, &admin, body).await;
        assert!(r.status.is_success(), "{method} {uri}: {}", r.body);
        assert_eq!(counter.settled().await, 1, "{method} {uri}");
    }
}

/// Un operatore tolto dagli autorizzati esce dalla coda nella stessa
/// richiesta, come con `update_queue_settings`.
#[tokio::test]
async fn patch_removed_member_leaves_queue() {
    let (cfx, fake) = fixture_with_astdb().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue_with_agents(&router, &admin).await;
    for extension in ["102", "103"] {
        let r = send(
            &router,
            "POST",
            &format!("/api/v1/queues/800/agents/{extension}/login"),
            &admin,
            None,
        )
        .await;
        expect(&r, StatusCode::NO_CONTENT, extension);
    }
    assert_eq!(fake.member("800", "102"), Some(false));

    let counter = ReloadCounter::start(cfx.state()).await;
    let r = send(
        &router,
        "PATCH",
        "/api/v1/queues/800",
        &admin,
        Some(json!({"dynamic_agents": ["103"]})),
    )
    .await;
    expect(&r, StatusCode::OK, "autorizzato tolto");
    assert_eq!(counter.settled().await, 1);
    assert!(fake.ops().contains(&"Remove 800 102".to_string()));
    assert_eq!(fake.member("800", "102"), None);
    assert_eq!(fake.member("800", "103"), Some(false));
    let live = send(&router, "GET", "/api/v1/queues/800/live", &admin, None).await;
    expect(&live, StatusCode::OK, "dal vivo");
    assert_eq!(agent_state(&live.body, "102"), None);
    assert_eq!(agent_state(&live.body, "103"), Some((true, false)));
}

// --- Cancellazione ---

/// 204; coda usata da una rotta in entrata o da un IVR: 409 `in_use` con
/// chi la usa (Ruling P10 di 7a), coda ancora lì.
#[tokio::test]
async fn delete_204_and_in_use_409() {
    let cfx = config_fixture().await;
    let db = &cfx.acme().db;
    extensions(db, "acme").await;
    sounds(db).await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue(&router, &admin, "800", "Supporto", &[]).await;
    queue(&router, &admin, "801", "Vendite", &[]).await;
    queue(&router, &admin, "802", "Libera", &[]).await;
    create_trunk(db, "fornitore", "F", "sip.example.com", 5060, "u", "p")
        .await
        .unwrap();
    let to_queue = |number: &str| Destination::new(DestinationKind::Queue, number);
    create_inbound_route(db, "entrata", "fornitore", "any", &to_queue("800"))
        .await
        .unwrap();
    let hangup = Destination::new(DestinationKind::Hangup, "");
    create_ivr(db, &Ivr::new("menu", "benvenuto", to_queue("801"), hangup))
        .await
        .unwrap();

    let counter = ReloadCounter::start(cfx.state()).await;
    for (number, user) in [("800", "entrata"), ("801", "menu")] {
        let r = send(
            &router,
            "DELETE",
            &format!("/api/v1/queues/{number}"),
            &admin,
            None,
        )
        .await;
        expect(&r, StatusCode::CONFLICT, number);
        assert_eq!(r.code(), "in_use", "{number}");
        assert!(
            r.users().iter().any(|known| known.contains(user)),
            "{number}: {}",
            r.body
        );
        assert!(find_queue(db, number).await.unwrap().is_some());
    }
    assert_eq!(counter.settled().await, 0);
    assert!(cfx.audit("queue.delete").await.is_empty());

    let r = send(&router, "DELETE", "/api/v1/queues/802", &admin, None).await;
    expect(&r, StatusCode::NO_CONTENT, "libera");
    assert_eq!(r.body, Value::Null);
    let r = send(&router, "GET", "/api/v1/queues/802", &admin, None).await;
    expect(&r, StatusCode::NOT_FOUND, "dopo");
    let r = send(&router, "DELETE", "/api/v1/queues/802", &admin, None).await;
    expect(&r, StatusCode::NOT_FOUND, "di nuovo");
}

// --- Operatori ---

#[tokio::test]
async fn agent_commands_204() {
    let (cfx, fake) = fixture_with_astdb().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue_with_agents(&router, &admin).await;
    let base = "/api/v1/queues/800";
    let live = |router: Router, admin: Auth| async move {
        let r = send(&router, "GET", &format!("{base}/live"), &admin, None).await;
        expect(&r, StatusCode::OK, "dal vivo");
        r.body
    };

    let state = live(router.clone(), admin.clone()).await;
    assert_eq!(state["waiting"], 1);
    assert_eq!(agent_state(&state, "102"), Some((false, false)));
    let fixed = state["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["extension"] == "101")
        .unwrap();
    assert_eq!(fixed["static_member"], true);

    for (command, expected) in [
        ("login", (true, false)),
        ("pause", (true, true)),
        ("resume", (true, false)),
        ("logout", (false, false)),
    ] {
        let r = send(
            &router,
            "POST",
            &format!("{base}/agents/102/{command}"),
            &admin,
            None,
        )
        .await;
        expect(&r, StatusCode::NO_CONTENT, command);
        assert_eq!(r.body, Value::Null, "{command}");
        let state = live(router.clone(), admin.clone()).await;
        assert_eq!(agent_state(&state, "102"), Some(expected), "{command}");
    }
    assert_eq!(
        fake.ops(),
        vec![
            "Add 800 102",
            "Pause 800 102",
            "Resume 800 102",
            "Remove 800 102"
        ]
    );
    // Entrare due volte non è un errore.
    for _ in 0..2 {
        let r = send(
            &router,
            "POST",
            &format!("{base}/agents/103/login"),
            &admin,
            None,
        )
        .await;
        expect(&r, StatusCode::NO_CONTENT, "entra di nuovo");
    }
}

/// Interno che non è operatore della coda (o operatore fisso che esce, o
/// non entrato che va in pausa): 422 su `extension`; coda assente 404.
#[tokio::test]
async fn agent_not_member_422() {
    let (cfx, fake) = fixture_with_astdb().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue_with_agents(&router, &admin).await;
    for (extension, command) in [
        ("199", "login"),
        ("101", "login"),
        ("101", "logout"),
        ("199", "pause"),
        ("103", "pause"),
        ("199", "resume"),
    ] {
        let r = send(
            &router,
            "POST",
            &format!("/api/v1/queues/800/agents/{extension}/{command}"),
            &admin,
            None,
        )
        .await;
        let what = format!("{extension} {command}");
        expect(&r, StatusCode::UNPROCESSABLE_ENTITY, &what);
        assert_eq!(r.code(), "validation", "{what}");
        assert_eq!(r.field(), Some("extension"), "{what}");
    }
    assert!(!fake.ops().iter().any(|op| op.starts_with("Add")));
    for uri in [
        "/api/v1/queues/899/agents/102/login",
        "/api/v1/queues/899/agents/102/pause",
    ] {
        let r = send(&router, "POST", uri, &admin, None).await;
        expect(&r, StatusCode::NOT_FOUND, uri);
        assert_eq!(r.code(), "not_found", "{uri}");
    }
    let r = send(&router, "GET", "/api/v1/queues/899/live", &admin, None).await;
    expect(&r, StatusCode::NOT_FOUND, "dal vivo di una coda assente");
    assert!(cfx.audit("queue.agent_login").await.is_empty());
}

/// Asterisk non raggiungibile (nessun AstDB o AstDB che fallisce): 503
/// `unavailable` col testo nostro, niente audit.
#[tokio::test]
async fn agent_astdb_down_503() {
    let (mut cfx, fake) = fixture_with_astdb().await;
    extensions(&cfx.acme().db, "acme").await;
    let (_, admin) = cfx.admin().await;
    queue_with_agents(&cfx.router(), &admin).await;
    fake.down.store(true, Ordering::SeqCst);
    let failing = cfx.router();
    cfx.fx.state.hotdesk.backend = None;
    let missing = cfx.router();
    for router in [&failing, &missing] {
        for (method, uri) in [
            ("POST", "/api/v1/queues/800/agents/102/login"),
            ("POST", "/api/v1/queues/800/agents/102/logout"),
            ("POST", "/api/v1/queues/800/agents/101/pause"),
            ("POST", "/api/v1/queues/800/agents/101/resume"),
            ("GET", "/api/v1/queues/800/live"),
        ] {
            let r = send(router, method, uri, &admin, None).await;
            expect(&r, StatusCode::SERVICE_UNAVAILABLE, uri);
            assert_eq!(r.code(), "unavailable", "{uri}");
            assert_eq!(
                r.body["error"]["message"], "Asterisk non raggiungibile: riprova fra poco.",
                "{uri}"
            );
        }
    }
    for action in [
        "queue.agent_login",
        "queue.agent_logout",
        "queue.agent_pause",
        "queue.agent_resume",
    ] {
        assert!(cfx.audit(action).await.is_empty(), "{action}");
    }
}

/// Operatori e vista dal vivo non rigenerano.
#[tokio::test]
async fn commands_no_reload() {
    let (cfx, _fake) = fixture_with_astdb().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue_with_agents(&router, &admin).await;
    let counter = ReloadCounter::start(cfx.state()).await;
    for (method, uri) in [
        ("POST", "/api/v1/queues/800/agents/102/login"),
        ("POST", "/api/v1/queues/800/agents/102/pause"),
        ("GET", "/api/v1/queues/800/live"),
        ("POST", "/api/v1/queues/800/agents/102/resume"),
        ("POST", "/api/v1/queues/800/agents/102/logout"),
        ("GET", "/api/v1/queues"),
        ("GET", "/api/v1/queues/800"),
    ] {
        let r = send(&router, method, uri, &admin, None).await;
        assert!(r.status.is_success(), "{method} {uri}: {}", r.body);
    }
    assert_eq!(counter.settled().await, 0);
}

#[tokio::test]
async fn unknown_field_and_empty_patch_422() {
    let cfx = config_fixture().await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue(&router, &admin, "800", "Supporto", &[]).await;
    let before = find_queue(&cfx.acme().db, "800").await.unwrap().unwrap();
    let counter = ReloadCounter::start(cfx.state()).await;
    for (method, uri, body) in [
        ("PATCH", "/api/v1/queues/800", json!({})),
        ("PATCH", "/api/v1/queues/800", json!({"number": "900"})),
        ("PATCH", "/api/v1/queues/800", json!({"_id": "900"})),
        (
            "PATCH",
            "/api/v1/queues/800",
            json!({"settings": {"display_name": "X"}}),
        ),
        (
            "POST",
            "/api/v1/queues",
            json!({"number": "801", "display_name": "X", "strategy": "linear", "colore": "rosso"}),
        ),
        (
            "POST",
            "/api/v1/queues",
            json!({"number": "801", "display_name": "X", "strategy": "linear", "wrapup_s": 5}),
        ),
        (
            "POST",
            "/api/v1/queues",
            json!({"number": "801", "display_name": "X", "strategy": "linear", "members": "101,102"}),
        ),
    ] {
        let r = send(&router, method, uri, &admin, Some(body.clone())).await;
        assert_eq!(
            r.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{method} {uri} {body}: {}",
            r.body
        );
        assert_eq!(r.code(), "validation", "{method} {uri} {body}");
    }
    assert_eq!(counter.settled().await, 0);
    assert_eq!(
        find_queue(&cfx.acme().db, "800").await.unwrap().unwrap(),
        before
    );
    assert!(find_queue(&cfx.acme().db, "801").await.unwrap().is_none());
}

/// Una coda di `beta` non si vede né si tocca con le credenziali di `acme`.
#[tokio::test]
async fn other_tenant_not_found() {
    let (cfx, fake) = fixture_with_astdb().await;
    let beta = &cfx.beta.db;
    extensions(beta, "beta").await;
    create_queue(beta, "800", "Di beta", QueueStrategy::Linear, vec![])
        .await
        .unwrap();
    let before = find_queue(beta, "800").await.unwrap().unwrap();
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    let r = send(&router, "GET", "/api/v1/queues", &admin, None).await;
    expect(&r, StatusCode::OK, "elenco");
    assert!(numbers(&r).is_empty());
    for (method, uri, body) in [
        ("GET", "/api/v1/queues/800", None),
        (
            "PATCH",
            "/api/v1/queues/800",
            Some(json!({"display_name": "Presa"})),
        ),
        ("DELETE", "/api/v1/queues/800", None),
        ("GET", "/api/v1/queues/800/live", None),
        ("POST", "/api/v1/queues/800/agents/101/login", None),
        ("POST", "/api/v1/queues/800/agents/101/logout", None),
        ("POST", "/api/v1/queues/800/agents/101/pause", None),
        ("POST", "/api/v1/queues/800/agents/101/resume", None),
    ] {
        let r = send(&router, method, uri, &admin, body).await;
        expect(&r, StatusCode::NOT_FOUND, &format!("{method} {uri}"));
        assert_eq!(r.code(), "not_found", "{method} {uri}");
    }
    assert_eq!(find_queue(beta, "800").await.unwrap().unwrap(), before);
    assert!(fake.ops().is_empty());
}

/// Un errore di AstDB non porta il suo testo nella risposta.
#[tokio::test]
async fn library_text_never_leaks() {
    let (cfx, fake) = fixture_with_astdb().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (_, admin) = cfx.admin().await;
    queue_with_agents(&router, &admin).await;
    fake.down.store(true, Ordering::SeqCst);
    let library = AstDbError::Protocol(LIBRARY.to_string()).to_string();
    for (method, uri) in [
        ("POST", "/api/v1/queues/800/agents/102/login"),
        ("GET", "/api/v1/queues/800/live"),
    ] {
        let r = send(&router, method, uri, &admin, None).await;
        expect(&r, StatusCode::SERVICE_UNAVAILABLE, uri);
        let text = r.body.to_string();
        assert!(!text.contains(LIBRARY), "{text}");
        assert!(!text.contains(&library), "{text}");
        assert!(!text.contains("AstDB"), "{text}");
    }
    // Asterisk di nuovo su: il comando passa.
    fake.down.store(false, Ordering::SeqCst);
    let r = send(
        &router,
        "POST",
        "/api/v1/queues/800/agents/102/login",
        &admin,
        None,
    )
    .await;
    expect(&r, StatusCode::NO_CONTENT, "di nuovo su");
}

#[tokio::test]
async fn audit_entries_with_actor() {
    let (cfx, _fake) = fixture_with_astdb().await;
    extensions(&cfx.acme().db, "acme").await;
    let router = cfx.router();
    let (admin_id, admin) = cfx.admin().await;
    let app = cfx
        .app("scrittore", &[(Module::Queues, Level::Scrittura)])
        .await;
    for (auth, number) in [(&admin, "800"), (&app.auth, "810")] {
        queue(&router, auth, number, "Coda", &["101"]).await;
        let base = format!("/api/v1/queues/{number}");
        let r = send(
            &router,
            "PATCH",
            &base,
            auth,
            Some(json!({"dynamic_agents": ["102"]})),
        )
        .await;
        expect(&r, StatusCode::OK, "modifica");
        for command in ["login", "pause", "resume", "logout"] {
            let r = send(
                &router,
                "POST",
                &format!("{base}/agents/102/{command}"),
                auth,
                None,
            )
            .await;
            expect(&r, StatusCode::NO_CONTENT, command);
        }
        let r = send(&router, "DELETE", &base, auth, None).await;
        expect(&r, StatusCode::NO_CONTENT, "cancellazione");
    }
    let pairs = |entries: Vec<yggdrasil_server::services::audit::AuditEntry>| {
        entries
            .into_iter()
            .map(|entry| (entry.user, entry.subject))
            .collect::<Vec<_>>()
    };
    let both = |first: &str, second: &str| {
        vec![
            (admin_id.clone(), first.to_string()),
            (app.actor.clone(), second.to_string()),
        ]
    };
    for action in ["queue.create", "queue.update", "queue.delete"] {
        assert_eq!(
            pairs(cfx.audit(action).await),
            both("800", "810"),
            "{action}"
        );
    }
    for action in [
        "queue.agent_login",
        "queue.agent_pause",
        "queue.agent_resume",
        "queue.agent_logout",
    ] {
        assert_eq!(
            pairs(cfx.audit(action).await),
            both("800 ← 102", "810 ← 102"),
            "{action}"
        );
    }
}

#[tokio::test]
async fn openapi_lists_routes_and_schemas() {
    let document = serde_json::to_value(yggdrasil_server::api_v1::openapi()).unwrap();
    for (method, uri, _) in MATRIX {
        let path = uri
            .replace("/800", "/{number}")
            .replace("/102/", "/{extension}/");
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
        "QueueView",
        "QueueLive",
        "AgentLive",
        "NewQueueBody",
        "QueuePatchBody",
    ] {
        assert!(schemas[name].is_object(), "schema {name} assente");
    }
    let view = schemas["QueueView"]["properties"].as_object().unwrap();
    let keys: BTreeSet<&str> = view.keys().map(String::as_str).collect();
    assert_eq!(keys, VIEW_KEYS.into_iter().collect());
    // Gli schemi d'archivio e quelli del pannello non entrano nel documento.
    for name in ["Queue", "QueueInfo", "QueueSettings"] {
        assert!(schemas.get(name).is_none(), "schema {name} presente");
    }
}
