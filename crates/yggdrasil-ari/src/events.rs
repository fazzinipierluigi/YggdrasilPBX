//! Client degli eventi ARI: WebSocket su `/ari/events` con autenticazione
//! basic, lettura completa di `GET /ari/channels` a ogni connessione e
//! aggiornamento dello stato con gli eventi `Channel*`. Lo stato è
//! pubblicato su un canale `tokio::sync::watch`; a connessione persa vale
//! [`ActiveCalls::Unavailable`] finché la riconnessione (con backoff) non
//! riesce.

use std::{collections::BTreeMap, time::Duration};

use futures::StreamExt;
use serde::Deserialize;
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::{
    Message,
    client::IntoClientRequest,
    http::{HeaderValue, header::AUTHORIZATION},
};

use crate::{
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

/// Osserva i canali di Asterisk e pubblica lo stato su `tx` fino a
/// `shutdown`.
///
/// `ws_url` è l'URL degli eventi senza query (`ws://127.0.0.1:8088/ari/events`):
/// la query `app={app}&subscribeAll=true` è aggiunta qui. Le credenziali
/// dell'header basic sono quelle di `client`, usato anche per
/// `GET /ari/channels`.
pub async fn run_events(
    client: AriClient,
    ws_url: String,
    app: String,
    tx: watch::Sender<ActiveCalls>,
    shutdown: impl std::future::Future<Output = ()>,
) {
    tokio::select! {
        () = shutdown => {}
        () = reconnect_loop(&client, &ws_url, &app, &tx) => {}
    }
}

async fn reconnect_loop(
    client: &AriClient,
    ws_url: &str,
    app: &str,
    tx: &watch::Sender<ActiveCalls>,
) {
    let mut backoff = BACKOFF_START;
    loop {
        if session(client, ws_url, app, tx).await {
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
    let mut calls: BTreeMap<String, ActiveCall> = channels
        .iter()
        .map(|channel| (channel.id.clone(), ActiveCall::from_channel(channel)))
        .collect();
    publish(tx, &calls);

    while let Some(message) = ws.next().await {
        match message {
            Ok(Message::Text(text)) => {
                if apply(&mut calls, text.as_str()) {
                    publish(tx, &calls);
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "connessione agli eventi ARI interrotta");
                break;
            }
        }
    }
    tracing::warn!("connessione agli eventi ARI chiusa, nuovo tentativo con backoff");
    true
}

/// Applica un evento allo stato; `true` se lo stato è cambiato.
fn apply(calls: &mut BTreeMap<String, ActiveCall>, text: &str) -> bool {
    let event: Event = match serde_json::from_str(text) {
        Ok(event) => event,
        Err(e) => {
            tracing::debug!(error = %e, "evento ARI non interpretabile, ignorato");
            return false;
        }
    };
    let Some(channel) = event.channel else {
        return false;
    };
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
}
