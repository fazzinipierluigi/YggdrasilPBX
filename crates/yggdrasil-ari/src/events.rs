//! Client degli eventi ARI: WebSocket su `/ari/events` con autenticazione
//! basic, lettura completa di `GET /ari/channels` a ogni connessione e
//! aggiornamento dello stato con gli eventi `Channel*`. Lo stato è
//! pubblicato su un canale `tokio::sync::watch`; a connessione persa vale
//! [`ActiveCalls::Unavailable`] finché la riconnessione (con backoff) non
//! riesce.

use std::{collections::BTreeMap, time::Duration};

use futures::StreamExt;
use serde::Deserialize;
use tokio::sync::{mpsc::UnboundedSender, watch};
use tokio_tungstenite::tungstenite::{
    Message,
    client::IntoClientRequest,
    http::{HeaderValue, header::AUTHORIZATION},
};

use crate::{
    call_events::{CallEvent, parse_call_event},
    calls::{ActiveCall, ActiveCalls},
    client::{AriChannel, AriClient},
};

/// Attesa prima del primo nuovo tentativo; raddoppia a ogni fallimento
/// consecutivo fino a [`BACKOFF_MAX`] e torna a questo valore dopo una
/// connessione riuscita (WebSocket aperto e istantanea letta).
const BACKOFF_START: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);

/// Timeout dell'apertura del WebSocket (TCP e handshake HTTP). ARI gira in
/// loopback: come per le richieste REST, 2 s sono ampi.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// Evento ARI: si leggono solo il tipo e il canale.
#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    channel: Option<AriChannel>,
}

/// Solo il tipo di un evento, per il log degli eventi non interpretabili.
#[derive(Deserialize)]
struct EventKind {
    #[serde(rename = "type")]
    kind: String,
}

/// Osserva i canali di Asterisk e pubblica lo stato su `tx` fino a
/// `shutdown`.
///
/// `ws_url` è l'URL degli eventi senza query (`ws://127.0.0.1:8088/ari/events`):
/// la query `app={app}&subscribeAll=true` è aggiunta qui. Le credenziali
/// dell'header basic sono quelle di `client`, usato anche per
/// `GET /ari/channels`.
///
/// Con `call_events` a `Some`, inoltra anche gli eventi tipizzati per il
/// registro chiamate: `Connected` dopo l'istantanea, `Event` per ogni evento
/// di interesse, `Disconnected` alla chiusura di una sessione riuscita.
/// L'invio non blocca mai e un ricevitore caduto si ignora.
pub async fn run_events(
    client: AriClient,
    ws_url: String,
    app: String,
    tx: watch::Sender<ActiveCalls>,
    call_events: Option<UnboundedSender<CallEvent>>,
    shutdown: impl std::future::Future<Output = ()>,
) {
    tokio::select! {
        () = shutdown => {}
        () = reconnect_loop(&client, &ws_url, &app, &tx, call_events.as_ref()) => {}
    }
}

async fn reconnect_loop(
    client: &AriClient,
    ws_url: &str,
    app: &str,
    tx: &watch::Sender<ActiveCalls>,
    call_events: Option<&UnboundedSender<CallEvent>>,
) {
    let mut backoff = BACKOFF_START;
    loop {
        if session(client, ws_url, app, tx, call_events).await {
            backoff = BACKOFF_START;
        }
        tx.send_replace(ActiveCalls::Unavailable);
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(BACKOFF_MAX);
    }
}

/// Una connessione: apre il WebSocket, legge l'istantanea, applica gli
/// eventi finché la connessione resta aperta. Restituisce `true` se
/// l'istantanea è stata letta (connessione riuscita), `false` se la
/// connessione non si è aperta o l'istantanea non è stata letta.
async fn session(
    client: &AriClient,
    ws_url: &str,
    app: &str,
    tx: &watch::Sender<ActiveCalls>,
    call_events: Option<&UnboundedSender<CallEvent>>,
) -> bool {
    let url =
        match reqwest::Url::parse_with_params(ws_url, &[("app", app), ("subscribeAll", "true")]) {
            Ok(url) => url,
            Err(e) => {
                tracing::error!(error = %e, ws_url, "URL degli eventi ARI non valido");
                return false;
            }
        };
    let mut request = match url.as_str().into_client_request() {
        Ok(request) => request,
        Err(e) => {
            tracing::error!(error = %e, "richiesta WebSocket ARI non valida");
            return false;
        }
    };
    match HeaderValue::from_str(&client.basic_auth_header()) {
        Ok(value) => {
            request.headers_mut().insert(AUTHORIZATION, value);
        }
        Err(e) => {
            tracing::error!(error = %e, "credenziali ARI non utilizzabili in un header");
            return false;
        }
    }

    let mut ws = match tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async(request),
    )
    .await
    {
        Ok(Ok((ws, _))) => ws,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "connessione agli eventi ARI non riuscita");
            return false;
        }
        Err(_) => {
            tracing::warn!("connessione agli eventi ARI scaduta");
            return false;
        }
    };

    // Istantanea letta dopo l'apertura del WebSocket: gli eventi arrivati
    // nel frattempo restano in coda e vengono applicati dopo, così nessun
    // cambiamento va perso.
    let channels = match client.channels().await {
        Ok(channels) => channels,
        Err(e) => {
            tracing::warn!(error = %e, "lettura dei canali ARI non riuscita");
            return false;
        }
    };
    let mut calls = snapshot(&channels);
    publish(tx, &calls);
    send_call_event(call_events, CallEvent::Connected { channels });

    while let Some(message) = ws.next().await {
        match message {
            Ok(Message::Text(text)) => {
                if apply(&mut calls, text.as_str()) {
                    publish(tx, &calls);
                }
                forward_text(call_events, text.as_str());
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "connessione agli eventi ARI interrotta");
                break;
            }
        }
    }
    send_call_event(call_events, CallEvent::Disconnected);
    tracing::warn!("connessione agli eventi ARI chiusa, nuovo tentativo con backoff");
    true
}

/// Chiamate attive dell'istantanea `GET /channels`, senza i canali di
/// `ygg-astdb` (accesso ad AstDB, non chiamate).
fn snapshot(channels: &[AriChannel]) -> BTreeMap<String, ActiveCall> {
    channels
        .iter()
        .filter(|channel| !crate::is_astdb_channel(&channel.name))
        .map(|channel| (channel.id.clone(), ActiveCall::from_channel(channel)))
        .collect()
}

/// Invia un evento al collettore, se c'è. Non blocca; un ricevitore caduto
/// si ignora.
fn send_call_event(call_events: Option<&UnboundedSender<CallEvent>>, event: CallEvent) {
    if let Some(sender) = call_events {
        let _ = sender.send(event);
    }
}

/// Interpreta un messaggio del WebSocket e, se è un evento delle chiamate,
/// lo inoltra. Senza mittente non fa nulla (nemmeno il parsing).
fn forward_text(call_events: Option<&UnboundedSender<CallEvent>>, text: &str) {
    if call_events.is_none() {
        return;
    }
    if let Some(event) = parse_call_event(text) {
        send_call_event(call_events, event);
    }
}

/// Applica un evento allo stato; `true` se lo stato è cambiato.
fn apply(calls: &mut BTreeMap<String, ActiveCall>, text: &str) -> bool {
    let event: Event = match serde_json::from_str(text) {
        Ok(event) => event,
        Err(e) => {
            // Il messaggio di serde riporta il valore sbagliato (un numero,
            // un nome): nel log vanno solo il tipo dell'evento e la
            // posizione dell'errore.
            let kind = serde_json::from_str::<EventKind>(text)
                .map(|event| event.kind)
                .unwrap_or_default();
            tracing::debug!(
                kind = kind.as_str(),
                category = ?e.classify(),
                line = e.line(),
                column = e.column(),
                "evento ARI non interpretabile, ignorato"
            );
            return false;
        }
    };
    let Some(channel) = event.channel else {
        return false;
    };
    if crate::is_astdb_channel(&channel.name) {
        return false;
    }
    match event.kind.as_str() {
        "ChannelCreated" | "ChannelStateChange" | "ChannelConnectedLine" | "ChannelCallerId" => {
            let call = ActiveCall::from_channel(&channel);
            if calls.get(&call.channel_id) == Some(&call) {
                return false;
            }
            calls.insert(call.channel_id.clone(), call);
            true
        }
        "ChannelDestroyed" => calls.remove(&channel.id).is_some(),
        _ => false,
    }
}

/// Pubblica lo stato, ordinato per creazione e poi per id. `send_replace`
/// aggiorna il valore anche senza ricevitori.
fn publish(tx: &watch::Sender<ActiveCalls>, calls: &BTreeMap<String, ActiveCall>) {
    let mut list: Vec<ActiveCall> = calls.values().cloned().collect();
    list.sort_by(|a, b| {
        a.since_unix
            .cmp(&b.since_unix)
            .then_with(|| a.channel_id.cmp(&b.channel_id))
    });
    tx.send_replace(ActiveCalls::Known(list));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, caller: &str) -> String {
        serde_json::json!({
            "type": kind,
            "channel": {
                "id": "1.1",
                "name": "PJSIP/acme-100-00000001",
                "state": "Up",
                "caller": { "name": "", "number": caller },
                "connected": { "name": "", "number": "101" },
                "creationtime": "2026-10-17T10:00:00.000+0200"
            }
        })
        .to_string()
    }

    /// Fix-wave T5-M2: un cambio del CallerID (`ChannelCallerId`) aggiorna
    /// la voce del canale come gli altri eventi `Channel*` di upsert.
    #[test]
    fn caller_id_change_updates_the_channel() {
        let mut calls = BTreeMap::new();
        assert!(apply(&mut calls, &event("ChannelCreated", "100")));
        assert!(apply(&mut calls, &event("ChannelCallerId", "0612345678")));
        assert_eq!(calls["1.1"].caller, "0612345678");
        // Lo stesso evento ripetuto non cambia lo stato.
        assert!(!apply(&mut calls, &event("ChannelCallerId", "0612345678")));
    }

    /// Scrittura dei log in memoria, per i test.
    #[derive(Clone, Default)]
    struct Logs(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Logs {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
        type Writer = Logs;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    /// Revisione del Task 4: un evento che serde non interpreta lascia nel
    /// log solo il tipo e la posizione dell'errore, mai frammenti dei
    /// valori (l'errore di serde riporta il valore sbagliato).
    #[test]
    fn unreadable_events_log_no_values() {
        let text = serde_json::json!({
            "type": "ChannelCreated",
            "channel": { "id": 3_331_234_567_u64, "name": "PJSIP/acme-0612345678-1" }
        })
        .to_string();
        let logs = Logs::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(logs.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::DEBUG)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            assert!(!apply(&mut BTreeMap::new(), &text));
        });
        let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        assert!(logs.contains("evento ARI non interpretabile"), "{logs}");
        assert!(logs.contains("ChannelCreated"), "{logs}");
        assert!(!logs.contains("3331234567"), "{logs}");
        assert!(!logs.contains("0612345678"), "{logs}");
    }

    /// L'inoltro non tocca `apply` e arriva al ricevitore.
    #[test]
    fn forwarding_leaves_apply_unchanged() {
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let text = event("ChannelCreated", "100");
        let mut calls = BTreeMap::new();
        assert!(apply(&mut calls, &text));
        forward_text(Some(&sender), &text);
        assert_eq!(calls.len(), 1);
        match receiver.try_recv().unwrap() {
            CallEvent::Event {
                event: crate::AriCallEvent::ChannelCreated(channel),
                ..
            } => assert_eq!(channel.id, "1.1"),
            other => panic!("{other:?}"),
        }
        // Tipo non elencato: nessun inoltro.
        forward_text(Some(&sender), &event("ChannelCallerId", "100"));
        assert!(receiver.try_recv().is_err());
    }

    /// I canali di `ygg-astdb` (accesso ad AstDB) non sono chiamate attive.
    #[test]
    fn astdb_channels_are_not_active_calls() {
        let mut calls = BTreeMap::new();
        for kind in ["ChannelCreated", "ChannelStateChange"] {
            let text = serde_json::json!({
                "type": kind,
                "channel": {
                    "id": "9.9",
                    "name": "Local/answer@ygg-astdb-00000001;1",
                    "state": "Up",
                }
            })
            .to_string();
            assert!(!apply(&mut calls, &text), "{kind}");
        }
        assert!(calls.is_empty());

        let channels: Vec<AriChannel> = serde_json::from_value(serde_json::json!([
            { "id": "1.1", "name": "PJSIP/acme-100-00000001", "state": "Up" },
            { "id": "9.9", "name": "Local/answer@ygg-astdb-00000001;2", "state": "Up" },
        ]))
        .unwrap();
        let snapshot = snapshot(&channels);
        assert_eq!(snapshot.keys().collect::<Vec<_>>(), vec!["1.1"]);
    }

    /// Ricevitore caduto o assente: nessun panico.
    #[test]
    fn forwarding_ignores_dropped_or_missing_receiver() {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        drop(receiver);
        forward_text(Some(&sender), &event("ChannelCreated", "100"));
        send_call_event(Some(&sender), CallEvent::Disconnected);
        forward_text(None, &event("ChannelCreated", "100"));
    }
}
