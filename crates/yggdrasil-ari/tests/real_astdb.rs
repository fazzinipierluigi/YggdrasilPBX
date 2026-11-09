//! Prova di [`AstDbClient`] contro un Asterisk vero, a mano (`#[ignore]`):
//! serve un Asterisk con ARI su `YGGDRASIL_ARI_TEST_URL` (per esempio
//! `http://127.0.0.1:8088/ari`), utente e password in
//! `YGGDRASIL_ARI_TEST_USER` e `YGGDRASIL_ARI_TEST_PASSWORD`, e il context
//! `ygg-astdb` generato da `yggdrasil-telephony` caricato nel dialplan.
//!
//! ```text
//! YGGDRASIL_ARI_TEST_URL=http://127.0.0.1:8088/ari YGGDRASIL_ARI_TEST_USER=… \
//!   YGGDRASIL_ARI_TEST_PASSWORD=… cargo test -p yggdrasil-ari \
//!   --test real_astdb -- --ignored
//! ```

use std::sync::{Arc, Mutex};
use yggdrasil_ari::{
    ActiveCalls, AriCallEvent, AriClient, AstDbClient, AstDbError, CallEvent, run_events,
};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} non impostata"))
}

#[tokio::test]
#[ignore = "richiede un Asterisk vero (vedi l'intestazione)"]
async fn astdb_round_trip_on_a_real_asterisk() {
    let url = env("YGGDRASIL_ARI_TEST_URL");
    let ari = AriClient::new(
        &url,
        env("YGGDRASIL_ARI_TEST_USER"),
        env("YGGDRASIL_ARI_TEST_PASSWORD"),
    );
    let client = AstDbClient::new(ari.clone());

    // Flusso degli eventi come in produzione: le risposte di `ygg-astdb`
    // vanno al client; si registrano i nomi dei canali visti nelle chiamate
    // attive.
    let (active_tx, mut active_rx) = tokio::sync::watch::channel(ActiveCalls::Unavailable);
    let (events_tx, mut events_rx) = tokio::sync::mpsc::unbounded_channel();
    let ws = url.replacen("http://", "ws://", 1) + "/events";
    let stop = new_stop();
    let stop_events = stop.clone();
    tokio::spawn(run_events(
        ari,
        ws,
        "yggdrasil-test".to_string(),
        active_tx,
        Some(events_tx),
        async move { stop_events.notified().await },
    ));
    let deliverer = client.clone();
    tokio::spawn(async move {
        while let Some(event) = events_rx.recv().await {
            if let CallEvent::Event {
                event:
                    AriCallEvent::ChannelUserevent {
                        channel,
                        eventname,
                        userevent,
                    },
                ..
            } = &event
            {
                deliverer.deliver(&channel.name, eventname, userevent);
            }
        }
    });
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_calls = seen.clone();
    tokio::spawn(async move {
        while active_rx.changed().await.is_ok() {
            if let ActiveCalls::Known(calls) = &*active_rx.borrow() {
                seen_calls
                    .lock()
                    .unwrap()
                    .extend(calls.iter().map(|call| call.name.clone()));
            }
        }
    });
    // Attesa della connessione al WebSocket.
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;

    let hotdesk = "ygg/acme-two/hotdesk";
    let at = "ygg/acme-two/at";
    assert_eq!(client.tree(hotdesk).await.unwrap(), vec![]);
    assert_eq!(client.get(hotdesk, "200").await.unwrap(), None);
    client.put(at, "100", "200").await.unwrap();
    client.put(hotdesk, "200", "100").await.unwrap();
    client.put(hotdesk, "201", "101").await.unwrap();
    assert_eq!(
        client.get(hotdesk, "200").await.unwrap(),
        Some("100".to_string())
    );
    assert_eq!(
        client.tree(hotdesk).await.unwrap(),
        vec![
            ("200".to_string(), "100".to_string()),
            ("201".to_string(), "101".to_string()),
        ]
    );
    assert!(client.del(hotdesk, "200").await.unwrap());
    assert!(!client.del(hotdesk, "200").await.unwrap());
    assert_eq!(
        client.tree(hotdesk).await.unwrap(),
        vec![("201".to_string(), "101".to_string())]
    );
    for (family, key) in [(hotdesk, "201"), (at, "100")] {
        assert!(client.del(family, key).await.unwrap());
    }
    assert_eq!(client.tree(at).await.unwrap(), vec![]);
    client.put(at, "102", "202").await.unwrap();
    assert!(!client.del_if(at, "102", "999").await.unwrap());
    assert!(client.del_if(at, "102", "202").await.unwrap());
    assert_eq!(client.get(at, "102").await.unwrap(), None);
    assert!(matches!(
        client.put("pbx", "UUID", "x").await,
        Err(AstDbError::InvalidInput(_))
    ));

    stop.notify_waiters();
    let seen = seen.lock().unwrap().clone();
    assert!(
        !seen.iter().any(|name| name.contains("ygg-astdb")),
        "chiamate attive con canali di ygg-astdb: {seen:?}"
    );
}

fn new_stop() -> Arc<tokio::sync::Notify> {
    Arc::new(tokio::sync::Notify::new())
}
