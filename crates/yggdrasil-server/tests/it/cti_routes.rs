//! Rotte interne della Web CTI (Fase 4, pezzo 11, Task 4, spec §10 e §14.2):
//! apertura del WebSocket degli avvisi con i suoi controlli in ordine,
//! messaggi `hello`/`changed`/`resync`/`heartbeat`, filtro per il proprio
//! interno, rilettura e chiusure, audio della segreteria. Server vero su
//! `127.0.0.1:0`, client `tokio-tungstenite` e `reqwest`; MongoDB reale
//! (sotto `flock`), lo spool delle caselle è una cartella temporanea.

use crate::api_v1_bearer::app_with_token;
use crate::api_v1_users::cookie_of;
use crate::call_control_service::{extensions, handle, register};
use crate::common::{self, WS_WAIT, WsClient, ws_close, ws_open, ws_recv, ws_send, ws_silent};
use crate::users_service::{Fx, add_role, add_user, fixture};

use futures::{SinkExt, StreamExt, TryStreamExt};
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;
use yggdrasil_acl::{Level, Module, assign_roles};
use yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION;
use yggdrasil_db::{TenantDocument, TenantStatus};
use yggdrasil_server::calls::CallOrigin;
use yggdrasil_server::events::bus::{BROADCAST_CAPACITY, SnapshotChange, TenantEvent};
use yggdrasil_server::events::ws::ProtocolTimings;
use yggdrasil_server::services::audit::{AUDIT_COLLECTION, AuditEntry};
use yggdrasil_server::services::cti;
use yggdrasil_telephony::contacts::link_user;
use yggdrasil_telephony::voicemail::{Secret, VoicemailBox, set_box};

const EVENTS: &str = "/acme/cti/events";

/// Attesa per provare che un messaggio non arriva.
const QUIET: Duration = Duration::from_millis(600);

/// Utenti e interni di una prova: `mario` (ruolo `WebCti: Scrittura`) è
/// legato a 212, `anna` (idem) a 213.
struct Scene {
    fx: Fx,
    mario: String,
    anna: String,
    mario_cookie: String,
    anna_cookie: String,
}

async fn scene() -> Scene {
    let fx = fixture().await;
    add_role(&fx, "cti", 10, &[(Module::WebCti, Level::Scrittura)]).await;
    extensions(&fx, &["212", "213", "214"]).await;
    let mario = add_user(&fx, "mario", &["cti"]).await;
    let anna = add_user(&fx, "anna", &["cti"]).await;
    link_user(&fx.tenant.db, "212", Some(&mario)).await.unwrap();
    link_user(&fx.tenant.db, "213", Some(&anna)).await.unwrap();
    let mario_cookie = cookie_of(&fx, &mario).await;
    let anna_cookie = cookie_of(&fx, &anna).await;
    Scene {
        fx,
        mario,
        anna,
        mario_cookie,
        anna_cookie,
    }
}

async fn open(addr: SocketAddr, cookie: &str) -> WsClient {
    ws_open(addr, EVENTS, &[("cookie", cookie)])
        .await
        .expect("apertura con la sessione")
}

/// Apertura e `hello` col numero atteso.
async fn open_hello(addr: SocketAddr, cookie: &str, extension: Value) -> WsClient {
    let mut ws = open(addr, cookie).await;
    assert_eq!(
        ws_recv(&mut ws).await,
        json!({"type": "hello", "extension": extension})
    );
    ws
}

fn publish(fx: &Fx, event: TenantEvent) {
    fx.state.services.events().publish(event);
}

fn event(tenant: &str, kind: &'static str, n: u32, data: Value) -> TenantEvent {
    TenantEvent {
        tenant: tenant.to_string(),
        kind,
        at_ms: 1_796_000_000_000 + i64::from(n),
        full: data.clone(),
        masked: data,
        snapshot: SnapshotChange::None,
    }
}

fn party(number: &str) -> Value {
    json!({"kind": "extension", "number": number})
}

/// Evento di chiamata `id` fra `caller` e `callee`.
fn call_event(kind: &'static str, id: &str, caller: &str, callee: &str, n: u32) -> TenantEvent {
    event(
        "acme",
        kind,
        n,
        json!({"call": {"id": id, "caller": party(caller), "callee": party(callee)}}),
    )
}

fn state_event(extension: &str, n: u32) -> TenantEvent {
    event(
        "acme",
        "extension.state",
        n,
        json!({"extension": extension, "state": "busy"}),
    )
}

fn presence_event(extension: &str, n: u32) -> TenantEvent {
    event(
        "acme",
        "presence.changed",
        n,
        json!({"extension": extension, "presence": "dnd"}),
    )
}

fn changed(topics: &[&str]) -> Value {
    json!({"type": "changed", "topics": topics})
}

fn set_timings(fx: &Fx, timings: ProtocolTimings) {
    fx.state.services.events().set_protocol_timings(timings);
}

/// Chiusura entro `wait` (anche oltre [`WS_WAIT`]).
async fn close_within(ws: &mut WsClient, wait: Duration) -> (u16, String) {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let frame = tokio::time::timeout_at(deadline, ws.next())
            .await
            .expect("chiusura entro il tempo");
        match frame {
            Some(Ok(Message::Close(Some(frame)))) => {
                return (u16::from(frame.code), frame.reason.to_string());
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            other => panic!("attesa una chiusura, arrivato {other:?}"),
        }
    }
}

/// Stato e corpo della risposta di rifiuto di un'apertura: testo breve.
fn refused(result: Result<WsClient, Box<common::WsRejected>>) -> axum::http::StatusCode {
    match result {
        Ok(_) => panic!("apertura riuscita, attesa una risposta di rifiuto"),
        Err(rejected) => {
            assert!(
                rejected.body.is_null(),
                "il corpo dei rifiuti è testo, non JSON: {:?}",
                rejected.body
            );
            rejected.status
        }
    }
}

// ----------------------------------------------------------- apertura ----

#[tokio::test]
async fn ws_open_refusals() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    // 401 senza cookie, 404 tenant sconosciuto (prima della sessione).
    assert_eq!(refused(ws_open(addr, EVENTS, &[]).await), 401);
    assert_eq!(
        refused(ws_open(addr, "/nope/cti/events", &[("cookie", &s.mario_cookie)]).await),
        404
    );
    assert_eq!(
        refused(ws_open(addr, "/Acme!/cti/events", &[("cookie", &s.mario_cookie)]).await),
        404
    );
    // Cookie firmato male.
    assert_eq!(
        refused(ws_open(addr, EVENTS, &[("cookie", "ygg_session=falso")]).await),
        401
    );

    // 403: sessione valida senza `WebCti: Scrittura` (anche con Lettura).
    add_role(&s.fx, "poco", 20, &[(Module::WebCti, Level::Lettura)]).await;
    let poco = add_user(&s.fx, "poco", &["poco"]).await;
    let poco_cookie = cookie_of(&s.fx, &poco).await;
    assert_eq!(
        refused(ws_open(addr, EVENTS, &[("cookie", &poco_cookie)]).await),
        403
    );

    // 401: password da cambiare (non il 403 del middleware).
    s.fx.tenant
        .db
        .collection::<Document>("users")
        .update_one(
            doc! {"_id": &s.anna},
            doc! {"$set": {"must_change_password": true}},
        )
        .await
        .unwrap();
    assert_eq!(
        refused(ws_open(addr, EVENTS, &[("cookie", &s.anna_cookie)]).await),
        401
    );
    s.fx.tenant
        .db
        .collection::<Document>("users")
        .update_one(
            doc! {"_id": &s.anna},
            doc! {"$set": {"must_change_password": false}},
        )
        .await
        .unwrap();

    // 429 alla sesta connessione dello stesso utente; la quinta di un altro
    // utente passa (il tetto è per utente).
    let mut mario = Vec::new();
    for _ in 0..5 {
        mario.push(open_hello(addr, &s.mario_cookie, json!("212")).await);
    }
    assert_eq!(
        refused(ws_open(addr, EVENTS, &[("cookie", &s.mario_cookie)]).await),
        429
    );
    let mut anna = Vec::new();
    for _ in 0..5 {
        anna.push(open_hello(addr, &s.anna_cookie, json!("213")).await);
    }
    // Una connessione chiusa libera il posto.
    let mut gone = mario.pop().unwrap();
    gone.close(None).await.unwrap();
    drop(gone);
    let mut reopened = None;
    for _ in 0..20 {
        match ws_open(addr, EVENTS, &[("cookie", &s.mario_cookie)]).await {
            Ok(ws) => {
                reopened = Some(ws);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    assert!(reopened.is_some(), "il posto liberato non si riusa");
}

#[tokio::test]
async fn ws_open_tenant_not_active_404() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    s.fx.state
        .mongo
        .control()
        .collection::<Document>("tenants")
        .update_one(doc! {"_id": "acme"}, doc! {"$set": {"status": "suspended"}})
        .await
        .unwrap();
    assert_eq!(
        refused(ws_open(addr, EVENTS, &[("cookie", &s.mario_cookie)]).await),
        404
    );
}

#[tokio::test]
async fn cross_site_and_bearer_refused() {
    let s = scene().await;
    let (_, _, token) =
        app_with_token(&s.fx, "App", &[(Module::Voicemail, Level::Scrittura)]).await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let bearer = format!("Bearer {token}");
    let http = reqwest::Client::new();
    let audio = format!("http://{addr}/acme/cti/voicemail/abc/audio");

    // (intestazioni in più, stato atteso): Sec-Fetch-Site cross-site senza
    // Origin, Origin di un altro host, Bearer valido con cookie valido; il
    // Bearer vince su tutto (401 prima del 403 d'origine).
    let cases: [(Vec<(&str, &str)>, u16); 5] = [
        (vec![("sec-fetch-site", "cross-site")], 403),
        (vec![("sec-fetch-site", "same-site")], 403),
        (vec![("origin", "http://evil.example")], 403),
        (vec![("authorization", &bearer)], 401),
        (
            vec![
                ("authorization", &bearer),
                ("origin", "http://evil.example"),
            ],
            401,
        ),
    ];
    for (extra, status) in &cases {
        let mut headers: Vec<(&str, &str)> = vec![("cookie", &s.mario_cookie)];
        headers.extend(extra.iter().copied());
        assert_eq!(
            refused(ws_open(addr, EVENTS, &headers).await),
            *status,
            "upgrade con {extra:?}"
        );
        let mut request = http.get(&audio).header("cookie", &s.mario_cookie);
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), *status, "audio con {extra:?}");
    }
    // Il solo Bearer, senza cookie: 401 (non un Bearer che vale).
    assert_eq!(
        refused(ws_open(addr, EVENTS, &[("authorization", &bearer)]).await),
        401
    );
    // Stessa origine: passa.
    let origin = format!("http://{addr}");
    let mut ws = open(addr, &s.mario_cookie).await;
    assert_eq!(ws_recv(&mut ws).await["type"], "hello");
    let _same = ws_open(
        addr,
        EVENTS,
        &[("cookie", &s.mario_cookie), ("origin", &origin)],
    )
    .await
    .expect("stessa origine");
}

/// Isolamento fra tenant: il cookie valido di acme sul percorso di beta
/// (tenant attivo) è 401, sul WebSocket e sull'audio; con un tenant
/// sconosciuto vince il 404, senza cookie, con un Bearer o con il cookie.
#[tokio::test]
async fn other_tenant_cookie_401_unknown_tenant_404() {
    let s = scene().await;
    s.fx.state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "beta".to_string(),
            display_name: "beta".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    let (_, _, token) =
        app_with_token(&s.fx, "App", &[(Module::Voicemail, Level::Scrittura)]).await;
    let bearer = format!("Bearer {token}");
    let addr = common::ws_server(s.fx.state.clone()).await;
    let http = reqwest::Client::new();
    let audio = |tenant: &str| format!("http://{addr}/{tenant}/cti/voicemail/abc/audio");

    assert_eq!(
        refused(ws_open(addr, "/beta/cti/events", &[("cookie", &s.mario_cookie)]).await),
        401
    );
    let response = http
        .get(audio("beta"))
        .header("cookie", &s.mario_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);

    let cases: [Vec<(&str, &str)>; 3] = [
        vec![],
        vec![("authorization", &bearer)],
        vec![("authorization", &bearer), ("cookie", &s.mario_cookie)],
    ];
    for headers in &cases {
        assert_eq!(
            refused(ws_open(addr, "/nope/cti/events", headers).await),
            404,
            "upgrade con {headers:?}"
        );
        let mut request = http.get(audio("nope"));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 404, "audio con {headers:?}");
    }
}

// ---------------------------------------------------------- messaggi ----

#[tokio::test]
async fn ws_hello_and_own_presence() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;

    publish(&s.fx, presence_event("212", 1));
    assert_eq!(ws_recv(&mut ws).await, changed(&["presence"]));

    // Presenza, stato e chiamate di B (213): nulla entro 1 s.
    publish(&s.fx, presence_event("213", 2));
    publish(&s.fx, state_event("213", 3));
    publish(&s.fx, call_event("call.started", "9.1", "213", "214", 4));
    ws_silent(&mut ws, Duration::from_secs(1)).await;

    // Nessuna cifra di B nei messaggi: il prossimo avviso è solo l'argomento.
    publish(&s.fx, state_event("212", 5));
    let message = ws_recv(&mut ws).await;
    assert_eq!(message, changed(&["extension"]));
    assert!(
        !message.to_string().contains("213"),
        "dati di altri nel messaggio: {message}"
    );
}

#[tokio::test]
async fn ws_coalesces_topics() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    publish(&s.fx, state_event("212", 1));
    publish(&s.fx, presence_event("212", 2));
    publish(&s.fx, presence_event("212", 3));
    assert_eq!(ws_recv(&mut ws).await, changed(&["extension", "presence"]));
    ws_silent(&mut ws, QUIET).await;
}

/// Review Focus 3: A trasferisce B a C; gli eventi dopo non hanno più A fra
/// le parti, ma la connessione di A ne è avvisata fino al `call.ended`.
#[tokio::test]
async fn ws_call_ended_after_transfer() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;

    publish(&s.fx, call_event("call.started", "7.1", "212", "300", 1));
    assert_eq!(ws_recv(&mut ws).await, changed(&["calls"]));
    // Dopo il trasferimento: B (300) e C (214), A non c'è più.
    publish(&s.fx, call_event("call.answered", "7.1", "300", "214", 2));
    assert_eq!(ws_recv(&mut ws).await, changed(&["calls"]));
    // Una chiamata estranea mai avvisata: niente.
    publish(&s.fx, call_event("call.started", "7.2", "300", "214", 3));
    ws_silent(&mut ws, QUIET).await;
    // Il `call.ended` della chiamata già avvisata arriva…
    publish(&s.fx, call_event("call.ended", "7.1", "300", "214", 4));
    assert_eq!(ws_recv(&mut ws).await, changed(&["calls"]));
    // …e poi più nulla di quella chiamata (id tolto dall'insieme).
    publish(&s.fx, call_event("call.ringing", "7.1", "300", "214", 5));
    publish(&s.fx, call_event("call.ended", "7.2", "300", "214", 6));
    ws_silent(&mut ws, QUIET).await;
}

/// Chiamata registrata col proprio interno come chi l'ha messa in attesa
/// (`held_by`), ma non nell'istantanea e senza A fra le parti: avvisa.
#[tokio::test]
async fn ws_held_call_registered() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;

    let mut held = handle("acme", "8.1", CallOrigin::ClickToCall);
    held.held_by = Some("212".to_string());
    register(&s.fx, held);
    let mut other = handle("acme", "8.2", CallOrigin::ClickToCall);
    other.held_by = Some("213".to_string());
    register(&s.fx, other);
    // Chiamata non registrata e non in attesa: niente.
    publish(&s.fx, call_event("call.answered", "8.2", "300", "214", 1));
    ws_silent(&mut ws, QUIET).await;
    publish(&s.fx, call_event("call.answered", "8.1", "300", "214", 2));
    assert_eq!(ws_recv(&mut ws).await, changed(&["calls"]));
}

#[tokio::test]
async fn ws_resync_on_lagged() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    // Senza cedere il controllo: la connessione non legge il bus finché non
    // sono pubblicati.
    for n in 0..(BROADCAST_CAPACITY + 100) as u32 {
        publish(&s.fx, call_event("call.ringing", "5.1", "300", "214", n));
    }
    assert_eq!(ws_recv(&mut ws).await, json!({"type": "resync"}));
    // La connessione resta in vita e filtra come prima.
    publish(&s.fx, presence_event("212", 1));
    assert_eq!(ws_recv(&mut ws).await, changed(&["presence"]));
}

#[tokio::test]
async fn ws_resync_on_available_change() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    s.fx.state.services.events().set_available(true);
    assert_eq!(ws_recv(&mut ws).await, json!({"type": "resync"}));
    ws_silent(&mut ws, QUIET).await;
    s.fx.state.services.events().set_available(false);
    assert_eq!(ws_recv(&mut ws).await, json!({"type": "resync"}));
}

/// P14: i 25 s si provano con l'intervallo accorciato nei tempi del
/// protocollo; il silenzio si conta dall'ultimo messaggio.
#[tokio::test]
async fn ws_heartbeat() {
    let s = scene().await;
    set_timings(
        &s.fx,
        ProtocolTimings {
            heartbeat: Duration::from_millis(400),
            ..ProtocolTimings::default()
        },
    );
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    let started = tokio::time::Instant::now();
    assert_eq!(ws_recv(&mut ws).await, json!({"type": "heartbeat"}));
    assert!(started.elapsed() >= Duration::from_millis(350));
    // Un altro, dopo altrettanto silenzio.
    assert_eq!(ws_recv(&mut ws).await, json!({"type": "heartbeat"}));
    // Un `changed` rimanda il prossimo heartbeat.
    publish(&s.fx, presence_event("212", 1));
    let sent = tokio::time::Instant::now();
    assert_eq!(ws_recv(&mut ws).await, changed(&["presence"]));
    assert_eq!(ws_recv(&mut ws).await, json!({"type": "heartbeat"}));
    assert!(sent.elapsed() >= Duration::from_millis(350));
}

// ------------------------------------------------- rilettura, chiusura ----

#[tokio::test]
async fn ws_hello_on_relink() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    let bus = s.fx.state.services.events();

    // Legame spostato su 213 (prima di 212 sciolto, poi legato 213).
    link_user(&s.fx.tenant.db, "213", None).await.unwrap();
    link_user(&s.fx.tenant.db, "212", None).await.unwrap();
    link_user(&s.fx.tenant.db, "214", Some(&s.mario))
        .await
        .unwrap();
    bus.credentials_changed("acme");
    assert_eq!(
        ws_recv(&mut ws).await,
        json!({"type": "hello", "extension": "214"})
    );
    // Il filtro passa al nuovo interno.
    publish(&s.fx, presence_event("212", 1));
    ws_silent(&mut ws, QUIET).await;
    publish(&s.fx, presence_event("214", 2));
    assert_eq!(ws_recv(&mut ws).await, changed(&["presence"]));

    // Slegato: `hello` con `null`, poi nessun avviso.
    link_user(&s.fx.tenant.db, "214", None).await.unwrap();
    bus.credentials_changed("acme");
    assert_eq!(
        ws_recv(&mut ws).await,
        json!({"type": "hello", "extension": null})
    );
    publish(&s.fx, presence_event("214", 3));
    ws_silent(&mut ws, QUIET).await;
    // Un avviso di un altro tenant non fa rileggere (nessun messaggio).
    bus.credentials_changed("altro");
    ws_silent(&mut ws, QUIET).await;
}

#[tokio::test]
async fn ws_closes_4401_on_logout() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    let mut other = open_hello(addr, &s.anna_cookie, json!("213")).await;
    // Logout di mario: sparisce la sua sessione. L'avviso fa rileggere
    // subito, senza aspettare i 30 s.
    let sessions =
        s.fx.tenant
            .db
            .collection::<Document>(TENANT_SESSIONS_COLLECTION);
    sessions
        .delete_many(doc! {"subject_id": &s.mario})
        .await
        .unwrap();
    s.fx.state.services.events().credentials_changed("acme");
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(3)).await,
        (4401, "session_ended".into())
    );
    // Quella di anna resta aperta.
    ws_silent(&mut other, QUIET).await;
}

#[tokio::test]
async fn ws_closes_4403_on_role_removed() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    assign_roles(&s.fx.state.mongo, &s.fx.tenant.slug, &s.mario, vec![])
        .await
        .unwrap();
    s.fx.state.services.events().credentials_changed("acme");
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(3)).await,
        (4403, "forbidden".into())
    );
}

#[tokio::test]
async fn ws_reread_on_timer_without_notice() {
    let s = scene().await;
    set_timings(
        &s.fx,
        ProtocolTimings {
            recheck: Duration::from_millis(200),
            ..ProtocolTimings::default()
        },
    );
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    s.fx.tenant
        .db
        .collection::<Document>(TENANT_SESSIONS_COLLECTION)
        .delete_many(doc! {})
        .await
        .unwrap();
    assert_eq!(
        close_within(&mut ws, Duration::from_secs(3)).await,
        (4401, "session_ended".into())
    );
}

#[tokio::test]
async fn ws_client_message_1008() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    // Un messaggio di testo.
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    ws_send(&mut ws, json!({"type": "ping"})).await;
    assert_eq!(ws_close(&mut ws).await.0, 1008);
    // Un messaggio binario.
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    ws.send(Message::binary(vec![1, 2, 3])).await.unwrap();
    assert_eq!(ws_close(&mut ws).await.0, 1008);
    // Un frame da 2 KB, oltre il tetto di 1024 byte: 1008 anche lui (§10.3).
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    ws.send(Message::text("x".repeat(2048))).await.unwrap();
    assert_eq!(ws_close(&mut ws).await.0, 1008);
    // I ping del protocollo ricevono il pong e non chiudono.
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    ws.send(Message::Ping(vec![9].into())).await.unwrap();
    let pong = tokio::time::timeout(WS_WAIT, async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Pong(data))) => break data,
                Some(Ok(_)) => {}
                other => panic!("atteso un pong, arrivato {other:?}"),
            }
        }
    })
    .await
    .expect("pong entro il tempo");
    assert_eq!(&pong[..], &[9]);
}

#[tokio::test]
async fn ws_other_tenant_events_dropped() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    for tenant in ["acme-100", "other", "acm"] {
        let mut stranger = presence_event("212", 1);
        stranger.tenant = tenant.to_string();
        publish(&s.fx, stranger);
        let mut call = call_event("call.started", "3.1", "212", "214", 2);
        call.tenant = tenant.to_string();
        publish(&s.fx, call);
    }
    ws_silent(&mut ws, QUIET).await;
    publish(&s.fx, presence_event("212", 3));
    assert_eq!(ws_recv(&mut ws).await, changed(&["presence"]));
}

#[tokio::test]
async fn ws_closes_1001_on_shutdown() {
    let s = scene().await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let mut ws = open_hello(addr, &s.mario_cookie, json!("212")).await;
    s.fx.state.shutdown.cancel();
    assert_eq!(ws_close(&mut ws).await, (1001, "shutting_down".into()));
}

// ------------------------------------------------------------- audio ----

fn spool(fx: &Fx) -> std::path::PathBuf {
    yggdrasil_asterisk_supervisor::voicemail_spool_dir(&fx.state.asterisk_data_dir)
}

fn put_message(fx: &Fx, number: &str, index: u32, origtime: i64, audio: &[u8]) {
    let dir = spool(fx).join("tenant-acme").join(number).join("INBOX");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("msg{index:04}.txt")),
        format!(
            ";\n; Message Information file\n;\n[message]\norigmailbox={number}\ncallerid=\"Rossi\" <+390612345678>\norigtime={origtime}\nduration=12\n"
        ),
    )
    .unwrap();
    std::fs::write(dir.join(format!("msg{index:04}.wav")), audio).unwrap();
}

async fn enable_box(fx: &Fx, number: &str) {
    let mailbox = VoicemailBox {
        enabled: true,
        pin: Secret::new("4321"),
        ..VoicemailBox::new(number)
    };
    set_box(&fx.tenant.db, &mailbox).await.unwrap();
}

/// Id del primo messaggio della casella `number`.
async fn first_id(fx: &Fx, number: &str) -> String {
    cti::voicemail_view(&fx.state, &fx.tenant, number)
        .await
        .unwrap()
        .messages
        .first()
        .expect("un messaggio")
        .id
        .clone()
}

async fn audit(fx: &Fx) -> Vec<AuditEntry> {
    fx.tenant
        .db
        .collection::<AuditEntry>(AUDIT_COLLECTION)
        .find(doc! {"action": {"$regex": "^voicemail\\."}})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

#[tokio::test]
async fn audio_ok_headers_and_audit() {
    let s = scene().await;
    enable_box(&s.fx, "212").await;
    put_message(&s.fx, "212", 0, 1_700_000_100, b"RIFF-audio-di-mario");
    let id = first_id(&s.fx, "212").await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let response = reqwest::Client::new()
        .get(format!("http://{addr}/acme/cti/voicemail/{id}/audio"))
        .header("cookie", &s.mario_cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let headers = response.headers().clone();
    assert_eq!(headers["content-type"], "audio/wav");
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["content-disposition"], "inline");
    assert_eq!(&response.bytes().await.unwrap()[..], b"RIFF-audio-di-mario");
    // Una voce d'audit con l'utente e la casella, mai il chiamante; mario non
    // ha `PersonalData` e l'ascolto riesce lo stesso.
    let entries = audit(&s.fx).await;
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0].action, "voicemail.listen");
    assert_eq!(entries[0].user, s.mario);
    assert_eq!(entries[0].subject, "212");
    assert!(!format!("{entries:?}").contains("0612345678"));
}

/// Review Focus 1: l'id di un'altra casella, uno malformato, uno lungo
/// 10 000 e un utente senza interno danno sempre 404, mai 403.
#[tokio::test]
async fn audio_foreign_or_bad_id_404() {
    let s = scene().await;
    enable_box(&s.fx, "212").await;
    enable_box(&s.fx, "213").await;
    put_message(&s.fx, "212", 0, 1_700_000_100, b"RIFF-di-mario");
    put_message(&s.fx, "213", 0, 1_700_000_200, b"RIFF-di-anna");
    let own = first_id(&s.fx, "212").await;
    let foreign = first_id(&s.fx, "213").await;
    assert_ne!(own, foreign);
    // Utente con `WebCti` ma senza interno.
    let solo = add_user(&s.fx, "solo", &["cti"]).await;
    let solo_cookie = cookie_of(&s.fx, &solo).await;
    let addr = common::ws_server(s.fx.state.clone()).await;
    let http = reqwest::Client::new();
    let get = |cookie: &str, id: &str| {
        http.get(format!("http://{addr}/acme/cti/voicemail/{id}/audio"))
            .header("cookie", cookie.to_string())
            .send()
    };
    let long = "a".repeat(10_000);
    for id in [
        foreign.as_str(),
        "..",
        "%2e%2e%2fx",
        "a%2Fb",
        "a%00b",
        "a b",
        &long,
        "inesistente",
    ] {
        let response = get(&s.mario_cookie, id).await.unwrap();
        assert_eq!(response.status(), 404, "id {:.20}", id);
        let body = response.bytes().await.unwrap();
        // Un segmento con `/` non arriva nemmeno alla rotta (pagina di
        // fallback dell'app); in ogni caso nessun dato della casella altrui.
        assert!(
            !String::from_utf8_lossy(&body).contains("RIFF"),
            "audio nel 404"
        );
    }
    // L'id proprio, a un utente senza interno: 404.
    assert_eq!(get(&solo_cookie, &own).await.unwrap().status(), 404);
    // Nessun ascolto è stato scritto per i rifiuti.
    assert!(audit(&s.fx).await.is_empty());
    // E l'id proprio funziona.
    assert_eq!(get(&s.mario_cookie, &own).await.unwrap().status(), 200);
    // Senza cookie 401, tenant sconosciuto 404.
    assert_eq!(
        reqwest::get(format!("http://{addr}/acme/cti/voicemail/{own}/audio"))
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        reqwest::get(format!("http://{addr}/nope/cti/voicemail/{own}/audio"))
            .await
            .unwrap()
            .status(),
        404
    );
}
