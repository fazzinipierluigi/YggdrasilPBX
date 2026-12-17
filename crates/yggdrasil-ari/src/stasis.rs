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
    /// Il canale è entrato nell'applicazione, con gli argomenti di `Stasis()`,
    /// il context del dialplan da cui è entrato (`channel.dialplan.context`)
    /// e il suo stato (`channel.state`, per esempio `Ring` o `Up`); `None`
    /// se l'evento non li porta.
    Start {
        channel: String,
        args: Vec<String>,
        context: Option<String>,
        state: Option<String>,
    },
    /// Il canale è uscito dall'applicazione (riaggancio compreso).
    End { channel: String },
    /// Tasto premuto.
    Dtmf { channel: String, digit: String },
    /// Riproduzione finita.
    PlaybackFinished { id: String },
    /// Registrazione finita e salvata. Per quella di un bridge il
    /// [`StasisMessage::channel`] è vuoto.
    RecordingFinished { name: String },
    /// Registrazione fallita.
    RecordingFailed { name: String },
    /// Il canale ha risposto (`ChannelStateChange` verso `Up`).
    Answered { channel: String },
    /// Evento `Dial` con `dialstatus` `PROGRESS` o `ANSWER`: il canale
    /// chiamato (`peer`) dà audio o ha risposto. Gli altri stati del `Dial`
    /// (`RINGING`, esiti) non arrivano.
    Progress { channel: String },
    /// Il canale è stato distrutto (`ChannelDestroyed`); `cause` è il codice
    /// di causa Q.850 di Asterisk, 0 se assente.
    Destroyed { channel: String, cause: i32 },
    /// Trasferimento assistito: il canale è entrato nell'applicazione al
    /// posto di quello di consultazione `replaced` (`StasisStart` con
    /// `replace_channel`, provato su Asterisk 22.11; `ChannelTransfer` non
    /// arriva senza `PJSIP_TRANSFER_HANDLING(ari-only)`). Per quello
    /// `StasisStart` arriva **solo** questo evento e non `Start`: i
    /// consumatori che aprono una sessione su `Start` (il registratore
    /// degli audio) non vedono un ingresso con `args` vuoti.
    Transfer {
        channel: String,
        replaced: Option<String>,
    },
    /// Il WebSocket si è (ri)connesso; il messaggio ha `channel` vuoto. Chi
    /// tiene stato lo riconcilia con Asterisk (`GET /channels`, `/bridges`).
    Connected,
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
    #[serde(default)]
    state: Option<String>,
    /// Posizione nel dialplan: serve solo il context.
    #[serde(default)]
    dialplan: Option<DialplanRef>,
}

#[derive(Deserialize)]
struct DialplanRef {
    #[serde(default)]
    context: Option<String>,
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

    /// Canale di una registrazione: quello del bersaglio, o vuoto per un
    /// bridge (le sale di conferenza); `None` per gli altri bersagli.
    fn recording_channel(&self) -> Option<String> {
        if self.target_uri.starts_with("bridge:") {
            return Some(String::new());
        }
        self.channel()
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
    /// Canale sostituito, in uno `StasisStart` da trasferimento assistito.
    #[serde(default)]
    replace_channel: Option<ChannelRef>,
    /// Causa di `ChannelDestroyed`.
    #[serde(default)]
    cause: Option<i32>,
    #[serde(default)]
    digit: Option<String>,
    #[serde(default)]
    playback: Option<Operation>,
    #[serde(default)]
    recording: Option<Operation>,
    /// Canale chiamato di un evento `Dial`.
    #[serde(default)]
    peer: Option<ChannelRef>,
    #[serde(default)]
    dialstatus: Option<String>,
}

/// Interpreta un messaggio del WebSocket; `None` per gli altri eventi.
pub fn parse_stasis_event(text: &str) -> Option<StasisMessage> {
    let raw: RawEvent = serde_json::from_str(text).ok()?;
    let state = raw.channel.as_ref().and_then(|c| c.state.clone());
    let context = raw
        .channel
        .as_ref()
        .and_then(|c| c.dialplan.as_ref())
        .and_then(|dialplan| dialplan.context.clone());
    let on_channel = raw.channel.map(|channel| channel.id);
    let (channel, event) = match raw.kind.as_str() {
        "StasisStart" => {
            let channel = on_channel?;
            match raw.replace_channel {
                Some(replaced) => (
                    channel.clone(),
                    StasisEvent::Transfer {
                        channel,
                        replaced: Some(replaced.id),
                    },
                ),
                None => (
                    channel.clone(),
                    StasisEvent::Start {
                        channel,
                        args: raw.args,
                        context,
                        state,
                    },
                ),
            }
        }
        "ChannelStateChange" => {
            if state.as_deref() != Some("Up") {
                return None;
            }
            let channel = on_channel?;
            (channel.clone(), StasisEvent::Answered { channel })
        }
        "Dial" => {
            if !matches!(raw.dialstatus.as_deref(), Some("PROGRESS" | "ANSWER")) {
                return None;
            }
            let channel = raw.peer?.id;
            (channel.clone(), StasisEvent::Progress { channel })
        }
        "ChannelDestroyed" => {
            let channel = on_channel?;
            (
                channel.clone(),
                StasisEvent::Destroyed {
                    channel,
                    cause: raw.cause.unwrap_or(0),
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
                recording.recording_channel()?,
                StasisEvent::RecordingFinished {
                    name: recording.name?,
                },
            )
        }
        "RecordingFailed" => {
            let recording = raw.recording?;
            (
                recording.recording_channel()?,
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
    let _ = events.send(StasisMessage {
        channel: String::new(),
        event: StasisEvent::Connected,
    });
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
                args: vec!["acme".to_string(), "12".to_string()],
                context: None,
                state: None,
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

    #[test]
    fn bridge_recording_events_have_no_channel() {
        let finished = parse_stasis_event(
            r#"{"type":"RecordingFinished","recording":{"name":"acme/2026/11/30/conf-900-1","target_uri":"bridge:ygg-conf-acme-900"}}"#,
        )
        .unwrap();
        assert_eq!(finished.channel, "");
        assert_eq!(
            finished.event,
            StasisEvent::RecordingFinished {
                name: "acme/2026/11/30/conf-900-1".to_string()
            }
        );
        let failed = parse_stasis_event(
            r#"{"type":"RecordingFailed","recording":{"name":"r2","target_uri":"bridge:b1"}}"#,
        )
        .unwrap();
        assert_eq!(failed.channel, "");
        assert_eq!(
            failed.event,
            StasisEvent::RecordingFailed {
                name: "r2".to_string()
            }
        );
        // Un bersaglio sconosciuto si ignora.
        assert!(
            parse_stasis_event(
                r#"{"type":"RecordingFinished","recording":{"name":"r3","target_uri":"endpoint:x"}}"#
            )
            .is_none()
        );
    }

    #[test]
    fn parse_stasis_event_reads_answered_destroyed_and_transfer() {
        let answered = parse_stasis_event(
            r#"{"type":"ChannelStateChange","channel":{"id":"c1","state":"Up"}}"#,
        )
        .unwrap();
        assert_eq!(answered.channel, "c1");
        assert_eq!(
            answered.event,
            StasisEvent::Answered {
                channel: "c1".to_string()
            }
        );
        // Gli altri stati non interessano.
        assert!(
            parse_stasis_event(
                r#"{"type":"ChannelStateChange","channel":{"id":"c1","state":"Ringing"}}"#
            )
            .is_none()
        );

        let destroyed =
            parse_stasis_event(r#"{"type":"ChannelDestroyed","cause":17,"channel":{"id":"c1"}}"#)
                .unwrap();
        assert_eq!(
            destroyed.event,
            StasisEvent::Destroyed {
                channel: "c1".to_string(),
                cause: 17
            }
        );
        // Senza causa si legge 0 (nessuna causa nota).
        let no_cause =
            parse_stasis_event(r#"{"type":"ChannelDestroyed","channel":{"id":"c1"}}"#).unwrap();
        assert_eq!(
            no_cause.event,
            StasisEvent::Destroyed {
                channel: "c1".to_string(),
                cause: 0
            }
        );

        // Trasferimento assistito: entra il canale che sostituisce la
        // consultazione, e arriva solo `Transfer` (non `Start`).
        let transfer = parse_stasis_event(
            r#"{"type":"StasisStart","args":[],"channel":{"id":"b1"},"replace_channel":{"id":"consult1"}}"#,
        )
        .unwrap();
        assert_eq!(transfer.channel, "b1");
        assert_eq!(
            transfer.event,
            StasisEvent::Transfer {
                channel: "b1".to_string(),
                replaced: Some("consult1".to_string())
            }
        );
        // `replace_channel` nullo: un ingresso normale.
        let plain = parse_stasis_event(
            r#"{"type":"StasisStart","args":["park"],"channel":{"id":"c2"},"replace_channel":null}"#,
        )
        .unwrap();
        assert_eq!(
            plain.event,
            StasisEvent::Start {
                channel: "c2".to_string(),
                args: vec!["park".to_string()],
                context: None,
                state: None,
            }
        );
    }

    /// Lo `StasisStart` porta context e stato del canale (spec del pezzo 3,
    /// §10.1): la sessione dei flussi non li rilegge via ARI.
    #[test]
    fn start_carries_context_and_state() {
        let start = parse_stasis_event(
            r#"{"type":"StasisStart","args":["route","acme","0123456789abcdef01234567"],
                "channel":{"id":"c1","state":"Ring",
                  "dialplan":{"context":"tenant-acme-dyn_x","exten":"s","priority":4,
                    "app_name":"Stasis","app_data":"yggdrasil-heimdall,route,acme,0123456789abcdef01234567"}}}"#,
        )
        .unwrap();
        assert_eq!(start.channel, "c1");
        assert_eq!(
            start.event,
            StasisEvent::Start {
                channel: "c1".to_string(),
                args: vec![
                    "route".to_string(),
                    "acme".to_string(),
                    "0123456789abcdef01234567".to_string()
                ],
                context: Some("tenant-acme-dyn_x".to_string()),
                state: Some("Ring".to_string()),
            }
        );
    }

    /// Senza `dialplan` il context resta assente: la sessione lo tratta come
    /// diverso da quello atteso.
    #[test]
    fn start_without_dialplan_has_no_context() {
        let start = parse_stasis_event(
            r#"{"type":"StasisStart","args":["route"],"channel":{"id":"c1","state":"Up"}}"#,
        )
        .unwrap();
        let StasisEvent::Start { context, state, .. } = start.event else {
            panic!("atteso Start");
        };
        assert_eq!(context, None);
        assert_eq!(state.as_deref(), Some("Up"));
    }
}
