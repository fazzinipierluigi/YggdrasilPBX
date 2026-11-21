//! Applicazione Stasis dedicata: una connessione WebSocket a `/ari/events`
//! con `app={app}`, senza `subscribeAll`, che inoltra gli eventi dei canali
//! entrati nell'applicazione. Serve alla registrazione degli audio dal
//! telefono: `Stasis(yggdrasil-record,…)` funziona solo finché questa
//! connessione è aperta. Nessun log riporta numeri di telefono.

use std::time::Duration;

use futures::StreamExt;
use serde::Deserialize;
use tokio::sync::mpsc::UnboundedSender;
use tokio_tungstenite::tungstenite::{
    Message,
    client::IntoClientRequest,
    http::{HeaderValue, header::AUTHORIZATION},
};

use crate::client::AriClient;

const BACKOFF_START: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// Evento di un canale dentro l'applicazione.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StasisEvent {
    /// Il canale è entrato nell'applicazione, con gli argomenti di `Stasis()`.
    Start { channel: String, args: Vec<String> },
    /// Il canale è uscito dall'applicazione (riaggancio compreso).
    End { channel: String },
    /// Tasto premuto.
    Dtmf { channel: String, digit: String },
    /// Riproduzione finita.
    PlaybackFinished { id: String },
    /// Registrazione finita e salvata.
    RecordingFinished { name: String },
    /// Registrazione fallita.
    RecordingFailed { name: String },
}

/// Un evento con il canale a cui appartiene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StasisMessage {
    pub channel: String,
    pub event: StasisEvent,
}

#[derive(Deserialize)]
struct ChannelRef {
    id: String,
}

/// Riproduzione o registrazione: `target_uri` è `channel:{id}`.
#[derive(Deserialize)]
struct Operation {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    target_uri: String,
}

impl Operation {
    fn channel(&self) -> Option<String> {
        self.target_uri.strip_prefix("channel:").map(str::to_string)
    }
}

#[derive(Deserialize)]
struct RawEvent {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    channel: Option<ChannelRef>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    digit: Option<String>,
    #[serde(default)]
    playback: Option<Operation>,
    #[serde(default)]
    recording: Option<Operation>,
}

/// Interpreta un messaggio del WebSocket; `None` per gli altri eventi.
pub fn parse_stasis_event(text: &str) -> Option<StasisMessage> {
    let raw: RawEvent = serde_json::from_str(text).ok()?;
    let on_channel = raw.channel.map(|channel| channel.id);
    let (channel, event) = match raw.kind.as_str() {
        "StasisStart" => {
            let channel = on_channel?;
            (
                channel.clone(),
                StasisEvent::Start {
                    channel,
                    args: raw.args,
                },
            )
        }
        "StasisEnd" => {
            let channel = on_channel?;
            (channel.clone(), StasisEvent::End { channel })
        }
        "ChannelDtmfReceived" => {
            let channel = on_channel?;
            (
                channel.clone(),
                StasisEvent::Dtmf {
                    channel,
                    digit: raw.digit?,
                },
            )
        }
        "PlaybackFinished" => {
            let playback = raw.playback?;
            (
                playback.channel()?,
                StasisEvent::PlaybackFinished { id: playback.id? },
            )
        }
        "RecordingFinished" => {
            let recording = raw.recording?;
            (
                recording.channel()?,
                StasisEvent::RecordingFinished {
                    name: recording.name?,
                },
            )
        }
        "RecordingFailed" => {
            let recording = raw.recording?;
            (
                recording.channel()?,
                StasisEvent::RecordingFailed {
                    name: recording.name?,
                },
            )
        }
        _ => return None,
    };
    Some(StasisMessage { channel, event })
}

/// Tiene aperta l'applicazione `app` e manda i suoi eventi a `events` fino a
/// `shutdown`, riconnettendosi con backoff.
pub async fn run_stasis_app(
    client: AriClient,
    ws_url: String,
    app: String,
    events: UnboundedSender<StasisMessage>,
    shutdown: impl std::future::Future<Output = ()>,
) {
    let reconnect = async {
        let mut backoff = BACKOFF_START;
        loop {
            if session(&client, &ws_url, &app, &events).await {
                backoff = BACKOFF_START;
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(BACKOFF_MAX);
        }
    };
    tokio::select! {
        () = shutdown => {}
        () = reconnect => {}
    }
}

/// Una connessione; `true` se si è aperta.
async fn session(
    client: &AriClient,
    ws_url: &str,
    app: &str,
    events: &UnboundedSender<StasisMessage>,
) -> bool {
    let url = match reqwest::Url::parse_with_params(ws_url, &[("app", app)]) {
        Ok(url) => url,
        Err(error) => {
            tracing::error!(%error, "URL dell'applicazione ARI non valido");
            return false;
        }
    };
    let mut request = match url.as_str().into_client_request() {
        Ok(request) => request,
        Err(error) => {
            tracing::error!(%error, "richiesta WebSocket ARI non valida");
            return false;
        }
    };
    match HeaderValue::from_str(&client.basic_auth_header()) {
        Ok(value) => {
            request.headers_mut().insert(AUTHORIZATION, value);
        }
        Err(error) => {
            tracing::error!(%error, "credenziali ARI non utilizzabili in un header");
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
        Ok(Err(error)) => {
            tracing::debug!(%error, app, "applicazione ARI non connessa");
            return false;
        }
        Err(_) => {
            tracing::debug!(app, "connessione dell'applicazione ARI scaduta");
            return false;
        }
    };
    while let Some(message) = ws.next().await {
        match message {
            Ok(Message::Text(text)) => {
                if let Some(event) = parse_stasis_event(text.as_str()) {
                    let _ = events.send(event);
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, app, "applicazione ARI interrotta");
                break;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_events_of_a_recording_session() {
        let start = parse_stasis_event(
            r#"{"type":"StasisStart","channel":{"id":"c1"},"args":["acme","12"]}"#,
        )
        .unwrap();
        assert_eq!(start.channel, "c1");
        assert_eq!(
            start.event,
            StasisEvent::Start {
                channel: "c1".to_string(),
                args: vec!["acme".to_string(), "12".to_string()]
            }
        );
        let dtmf = parse_stasis_event(
            r#"{"type":"ChannelDtmfReceived","channel":{"id":"c1"},"digit":"1"}"#,
        )
        .unwrap();
        assert_eq!(dtmf.channel, "c1");
        let finished = parse_stasis_event(
            r#"{"type":"RecordingFinished","recording":{"name":"r1","target_uri":"channel:c1"}}"#,
        )
        .unwrap();
        assert_eq!(finished.channel, "c1");
        assert_eq!(
            finished.event,
            StasisEvent::RecordingFinished {
                name: "r1".to_string()
            }
        );
        let played = parse_stasis_event(
            r#"{"type":"PlaybackFinished","playback":{"id":"p1","target_uri":"channel:c1"}}"#,
        )
        .unwrap();
        assert_eq!(
            played.event,
            StasisEvent::PlaybackFinished {
                id: "p1".to_string()
            }
        );
        assert!(parse_stasis_event(r#"{"type":"ChannelVarset"}"#).is_none());
    }
}
