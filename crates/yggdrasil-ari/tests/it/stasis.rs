//! Applicazione Stasis: `Connected` a ogni (ri)connessione del WebSocket.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{
    Router,
    extract::{
        State,
        ws::{Message, WebSocketUpgrade},
    },
    response::Response,
    routing::get,
};
use tokio::net::TcpListener;
use tokio::sync::mpsc::unbounded_channel;
use yggdrasil_ari::{AriClient, StasisEvent, StasisMessage, run_stasis_app};

async fn ws_handler(State(attempts): State<Arc<Mutex<u32>>>, ws: WebSocketUpgrade) -> Response {
    let attempt = {
        let mut attempts = attempts.lock().unwrap();
        *attempts += 1;
        *attempts
    };
    ws.on_upgrade(move |mut socket| async move {
        if attempt == 1 {
            // Prima connessione: cade subito.
            let _ = socket.send(Message::Close(None)).await;
        } else {
            let _ = socket
                .send(Message::Text(
                    r#"{"type":"StasisStart","args":["park"],"channel":{"id":"c1"}}"#.into(),
                ))
                .await;
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    })
}

#[tokio::test]
async fn reconnection_emits_connected() {
    let attempts: Arc<Mutex<u32>> = Arc::default();
    let app = Router::new()
        .route("/ari/events", get(ws_handler))
        .with_state(attempts.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let (sender, mut receiver) = unbounded_channel::<StasisMessage>();
    let client = AriClient::new(format!("http://{addr}/ari"), "u", "p");
    let task = tokio::spawn(run_stasis_app(
        client,
        format!("ws://{addr}/ari/events"),
        "yggdrasil-services".to_string(),
        sender,
        std::future::pending::<()>(),
    ));

    let mut received = Vec::new();
    while received.len() < 3 {
        let message = tokio::time::timeout(Duration::from_secs(6), receiver.recv())
            .await
            .expect("eventi attesi entro 6 s")
            .expect("canale chiuso");
        received.push(message);
    }
    task.abort();

    // Connessione 1 (poi caduta), connessione 2 con il suo StasisStart.
    assert_eq!(
        received[0],
        StasisMessage {
            channel: String::new(),
            event: StasisEvent::Connected
        }
    );
    assert_eq!(received[1].event, StasisEvent::Connected);
    assert_eq!(received[1].channel, "");
    assert_eq!(
        received[2].event,
        StasisEvent::Start {
            channel: "c1".to_string(),
            args: vec!["park".to_string()],
            context: None,
            state: None,
        }
    );
    assert!(*attempts.lock().unwrap() >= 2);
}
