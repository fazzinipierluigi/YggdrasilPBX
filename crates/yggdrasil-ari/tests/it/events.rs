//! Client degli eventi ARI ([`yggdrasil_ari::run_events`]) contro un Asterisk
//! finto: un server axum che espone `GET /ari/channels` e il WebSocket
//! `/ari/events`. Ogni connessione WebSocket accettata prende il prossimo
//! "copione" (un ricevitore di comandi) preparato dal test: i comandi sono
//! eventi da inviare o la chiusura della connessione.

use axum::{
    Router,
    extract::{
        RawQuery, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot, watch},
};
use yggdrasil_ari::{ActiveCall, ActiveCalls, AriCallEvent, AriClient, CallEvent, run_events};

enum Cmd {
    Event(serde_json::Value),
    Close,
}

struct Fake {
    auth_header: String,
    channels: Mutex<Vec<serde_json::Value>>,
    scripts: Mutex<VecDeque<mpsc::UnboundedReceiver<Cmd>>>,
    ws_attempts: Mutex<u32>,
    ws_queries: Mutex<Vec<String>>,
}

fn basic_auth_header(user: &str, pass: &str) -> String {
    use base64::Engine;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"))
    )
}

fn authorized(headers: &HeaderMap, fake: &Fake) -> bool {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == fake.auth_header)
}

async fn channels_handler(headers: HeaderMap, State(fake): State<Arc<Fake>>) -> Response {
    if !authorized(&headers, &fake) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let channels = fake.channels.lock().unwrap().clone();
    axum::Json(serde_json::Value::Array(channels)).into_response()
}

async fn events_handler(
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    State(fake): State<Arc<Fake>>,
    ws: WebSocketUpgrade,
) -> Response {
    *fake.ws_attempts.lock().unwrap() += 1;
    if !authorized(&headers, &fake) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    fake.ws_queries
        .lock()
        .unwrap()
        .push(query.unwrap_or_default());
    let script = fake.scripts.lock().unwrap().pop_front();
    ws.on_upgrade(move |socket| serve_script(socket, script))
}

async fn serve_script(mut socket: WebSocket, script: Option<mpsc::UnboundedReceiver<Cmd>>) {
    let Some(mut script) = script else {
        let _ = socket.send(Message::Close(None)).await;
        return;
    };
    while let Some(cmd) = script.recv().await {
        match cmd {
            Cmd::Event(event) => {
                if socket
                    .send(Message::Text(event.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            Cmd::Close => break,
        }
    }
    let _ = socket.send(Message::Close(None)).await;
}

async fn start_fake(channels: Vec<serde_json::Value>) -> (String, Arc<Fake>) {
    let fake = Arc::new(Fake {
        auth_header: basic_auth_header("ari-user", "ari-pass"),
        channels: Mutex::new(channels),
        scripts: Mutex::default(),
        ws_attempts: Mutex::default(),
        ws_queries: Mutex::default(),
    });
    let app = Router::new()
        .route("/ari/channels", get(channels_handler))
        .route("/ari/events", get(events_handler))
        .with_state(fake.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("127.0.0.1:{}", addr.port()), fake)
}

/// Prepara il copione della prossima connessione WebSocket.
fn next_script(fake: &Fake) -> mpsc::UnboundedSender<Cmd> {
    let (tx, rx) = mpsc::unbounded_channel();
    fake.scripts.lock().unwrap().push_back(rx);
    tx
}

/// Canale nella forma di un Asterisk 22 reale (modello `Channel` di
/// `rest-api/channels.json`).
fn channel(id: &str, name: &str, state: &str, caller: &str, connected: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "name": name,
        "state": state,
        "protocol_id": "abc@127.0.0.1",
        "caller": { "name": "", "number": caller },
        "connected": { "name": "", "number": connected },
        "accountcode": "",
        "dialplan": {
            "context": "tenant-acme",
            "exten": "101",
            "priority": 1,
            "app_name": "Dial",
            "app_data": "PJSIP/acme-101,30"
        },
        "creationtime": "2026-10-17T10:00:00.000+0200",
        "language": "en"
    })
}

fn event(kind: &str, channel: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "type": kind,
        "timestamp": "2026-10-17T10:00:01.000+0200",
        "channel": channel,
        "application": "yggdrasil",
        "asterisk_id": "02:42:ac:11:00:02"
    })
}

struct Running {
    rx: watch::Receiver<ActiveCalls>,
    stop: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

fn start_client(addr: &str, password: &str) -> Running {
    let client = AriClient::new(format!("http://{addr}/ari"), "ari-user", password);
    let (tx, rx) = watch::channel(ActiveCalls::Unavailable);
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(run_events(
        client,
        format!("ws://{addr}/ari/events"),
        "yggdrasil".to_string(),
        tx,
        None,
        async move {
            let _ = stopped.await;
        },
    ));
    Running {
        rx,
        stop: Some(stop),
        task,
    }
}

async fn wait_until(
    rx: &mut watch::Receiver<ActiveCalls>,
    what: &str,
    pred: impl FnMut(&ActiveCalls) -> bool,
) -> ActiveCalls {
    tokio::time::timeout(Duration::from_secs(5), rx.wait_for(pred))
        .await
        .unwrap_or_else(|_| panic!("timeout in attesa di: {what}"))
        .unwrap()
        .clone()
}

fn known(state: &ActiveCalls) -> Option<&Vec<ActiveCall>> {
    match state {
        ActiveCalls::Known(calls) => Some(calls),
        ActiveCalls::Unavailable => None,
    }
}

#[tokio::test]
async fn snapshot_then_events_build_state() {
    let (addr, fake) = start_fake(vec![channel(
        "1.1",
        "PJSIP/acme-100-00000001",
        "Ring",
        "100",
        "",
    )])
    .await;
    let script = next_script(&fake);
    let mut running = start_client(&addr, "ari-pass");

    let state = wait_until(&mut running.rx, "istantanea iniziale", |s| {
        known(s).is_some()
    })
    .await;
    let calls = known(&state).unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].channel_id, "1.1");
    assert_eq!(calls[0].name, "PJSIP/acme-100-00000001");
    assert_eq!(calls[0].endpoint, "acme-100");
    assert_eq!(calls[0].caller, "100");
    assert_eq!(calls[0].state, "Ring");
    // 2026-10-17T10:00:00+02:00 = 2026-10-17T08:00:00Z.
    assert_eq!(calls[0].since_unix, 1_792_224_000);
    assert_eq!(
        fake.ws_queries.lock().unwrap().as_slice(),
        ["app=yggdrasil&subscribeAll=true"]
    );

    script
        .send(Cmd::Event(event(
            "ChannelCreated",
            channel("1.2", "PJSIP/acme-101-00000002", "Down", "100", ""),
        )))
        .unwrap();
    script
        .send(Cmd::Event(event(
            "ChannelStateChange",
            channel("1.2", "PJSIP/acme-101-00000002", "Up", "100", ""),
        )))
        .unwrap();
    script
        .send(Cmd::Event(event(
            "ChannelConnectedLine",
            channel("1.1", "PJSIP/acme-100-00000001", "Ring", "100", "101"),
        )))
        .unwrap();
    // Un evento non gestito non cambia lo stato.
    script
        .send(Cmd::Event(serde_json::json!({
            "type": "StasisStart", "application": "yggdrasil"
        })))
        .unwrap();

    let state = wait_until(&mut running.rx, "due canali aggiornati", |s| {
        known(s).is_some_and(|c| {
            c.len() == 2
                && c.iter().any(|x| x.channel_id == "1.2" && x.state == "Up")
                && c.iter()
                    .any(|x| x.channel_id == "1.1" && x.connected == "101")
        })
    })
    .await;
    let calls = known(&state).unwrap();
    let second = calls.iter().find(|c| c.channel_id == "1.2").unwrap();
    assert_eq!(second.endpoint, "acme-101");

    running.stop.take().unwrap().send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), running.task)
        .await
        .expect("run_events deve terminare allo shutdown")
        .unwrap();
}

#[tokio::test]
async fn destroyed_channel_disappears() {
    let ch = channel("1.1", "PJSIP/acme-100-00000001", "Up", "100", "101");
    let (addr, fake) = start_fake(vec![ch.clone()]).await;
    let script = next_script(&fake);
    let mut running = start_client(&addr, "ari-pass");

    wait_until(&mut running.rx, "istantanea con un canale", |s| {
        known(s).is_some_and(|c| c.len() == 1)
    })
    .await;
    script
        .send(Cmd::Event(event("ChannelDestroyed", ch)))
        .unwrap();

    wait_until(&mut running.rx, "lista vuota", |s| {
        known(s).is_some_and(|c| c.is_empty())
    })
    .await;
}

#[tokio::test]
async fn disconnect_publishes_unavailable_then_resyncs() {
    let (addr, fake) = start_fake(vec![channel(
        "1.1",
        "PJSIP/acme-100-00000001",
        "Up",
        "100",
        "101",
    )])
    .await;
    let first = next_script(&fake);
    let _second = next_script(&fake);
    let mut running = start_client(&addr, "ari-pass");

    wait_until(&mut running.rx, "prima istantanea", |s| {
        known(s).is_some_and(|c| c.len() == 1)
    })
    .await;

    *fake.channels.lock().unwrap() = vec![
        channel("2.1", "PJSIP/beta-200-00000003", "Up", "200", "201"),
        channel("2.2", "PJSIP/beta-201-00000004", "Up", "200", "201"),
    ];
    first.send(Cmd::Close).unwrap();

    wait_until(&mut running.rx, "non disponibile", |s| {
        matches!(s, ActiveCalls::Unavailable)
    })
    .await;
    let state = wait_until(&mut running.rx, "risincronizzazione", |s| {
        known(s).is_some()
    })
    .await;
    let mut ids: Vec<_> = known(&state)
        .unwrap()
        .iter()
        .map(|c| c.channel_id.clone())
        .collect();
    ids.sort();
    assert_eq!(ids, ["2.1", "2.2"]);
}

#[tokio::test]
async fn wrong_credentials_keep_unavailable() {
    let (addr, fake) = start_fake(vec![channel(
        "1.1",
        "PJSIP/acme-100-00000001",
        "Up",
        "100",
        "101",
    )])
    .await;
    let _script = next_script(&fake);
    let mut running = start_client(&addr, "wrong-pass");

    // Primo tentativo subito, secondo dopo il backoff di 1 s.
    tokio::time::sleep(Duration::from_millis(1_500)).await;

    assert!(matches!(
        *running.rx.borrow_and_update(),
        ActiveCalls::Unavailable
    ));
    assert!(
        *fake.ws_attempts.lock().unwrap() >= 2,
        "deve riprovare dopo il rifiuto"
    );
    assert!(fake.ws_queries.lock().unwrap().is_empty());
}

/// Attesa, ripresa e stato degli endpoint arrivano al collettore delle
/// chiamate e non cambiano le chiamate attive.
#[tokio::test]
async fn hold_and_endpoint_events_are_forwarded() {
    let ch = channel("1.1", "PJSIP/acme-100-00000001", "Up", "100", "101");
    let (addr, fake) = start_fake(vec![ch.clone()]).await;
    let script = next_script(&fake);
    let client = AriClient::new(format!("http://{addr}/ari"), "ari-user", "ari-pass");
    let (tx, mut rx) = watch::channel(ActiveCalls::Unavailable);
    let (events_tx, mut events_rx) = mpsc::unbounded_channel::<CallEvent>();
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(run_events(
        client,
        format!("ws://{addr}/ari/events"),
        "yggdrasil".to_string(),
        tx,
        Some(events_tx),
        async move {
            let _ = stopped.await;
        },
    ));
    let before = wait_until(&mut rx, "istantanea con un canale", |s| {
        known(s).is_some_and(|c| c.len() == 1)
    })
    .await;

    script
        .send(Cmd::Event(event("ChannelHold", ch.clone())))
        .unwrap();
    script.send(Cmd::Event(event("ChannelUnhold", ch))).unwrap();
    script
        .send(Cmd::Event(serde_json::json!({
            "type": "EndpointStateChange",
            "timestamp": "2026-10-17T10:00:01.000+0200",
            "endpoint": {
                "technology": "PJSIP", "resource": "acme-100", "state": "offline",
                "channel_ids": []
            },
            "application": "yggdrasil",
            "asterisk_id": "02:42:ac:11:00:02"
        })))
        .unwrap();

    let mut got = Vec::new();
    while got.len() < 3 {
        let next = tokio::time::timeout(Duration::from_secs(5), events_rx.recv())
            .await
            .expect("timeout in attesa degli eventi inoltrati")
            .expect("canale degli eventi chiuso");
        if let CallEvent::Event { event, .. } = next {
            got.push(event);
        }
    }
    assert!(matches!(&got[0], AriCallEvent::ChannelHold(c) if c.id == "1.1"));
    assert!(matches!(&got[1], AriCallEvent::ChannelUnhold(c) if c.id == "1.1"));
    assert!(matches!(
        &got[2],
        AriCallEvent::EndpointStateChange(e)
            if e.resource == "acme-100" && e.state.as_deref() == Some("offline")
    ));
    let after = rx.borrow().clone();
    assert_eq!(known(&after), known(&before));

    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .expect("run_events deve terminare allo shutdown")
        .unwrap();
}
