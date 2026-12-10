//! Richieste ARI dei canali delle chiamate in Stasis (`yggdrasil-calls`):
//! creazione della gamba `Local`, `dial` senza `timeout`, uscita dal bridge
//! e chiusura con un motivo. Ogni chiamata colpisce percorso e query attesi.

use std::sync::{Arc, Mutex};

use axum::{
    Router,
    extract::State,
    http::{Method, StatusCode, Uri},
    response::IntoResponse,
};
use tokio::net::TcpListener;
use yggdrasil_ari::{AppCreate, AriClient, AriError};

#[derive(Default)]
struct Fake {
    /// `metodo percorso?query` così come arriva sul filo.
    seen: Mutex<Vec<String>>,
}

async fn handler(State(fake): State<Arc<Fake>>, method: Method, uri: Uri) -> impl IntoResponse {
    let path = uri.path().to_string();
    fake.seen.lock().unwrap().push(format!(
        "{method} {path}{}",
        uri.query().map(|q| format!("?{q}")).unwrap_or_default()
    ));
    match (method.as_str(), path.as_str()) {
        ("POST", "/ari/channels/create") => {
            let id = uri
                .query()
                .and_then(|q| {
                    q.split('&')
                        .find_map(|pair| pair.strip_prefix("channelId="))
                        .map(str::to_string)
                })
                .unwrap_or_else(|| "chan-new".to_string());
            axum::Json(serde_json::json!({"id": id, "name": "Local/x@y-00000001;1"}))
                .into_response()
        }
        ("POST", "/ari/channels/busy/dial") => StatusCode::CONFLICT.into_response(),
        ("POST", "/ari/bridges/gone/removeChannel") => StatusCode::NOT_FOUND.into_response(),
        ("DELETE", "/ari/channels/gone") => StatusCode::NOT_FOUND.into_response(),
        _ => StatusCode::NO_CONTENT.into_response(),
    }
}

async fn start() -> (AriClient, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    let app = Router::new().fallback(handler).with_state(fake.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (AriClient::new(format!("http://{addr}/ari"), "u", "p"), fake)
}

fn seen(fake: &Fake) -> Vec<String> {
    fake.seen.lock().unwrap().clone()
}

fn leg_request() -> AppCreate {
    AppCreate {
        endpoint: "Local/1795506737.1@tenant-acme-sys_dleg/n".to_string(),
        app: "yggdrasil-calls".to_string(),
        app_args: vec!["leg".to_string(), "acme".to_string()],
        channel_id: "ygg-leg-1795506737.1".to_string(),
        other_channel_id: "ygg-leg-1795506737.1-2".to_string(),
        originator: Some("1795506737.1".to_string()),
        formats: None,
    }
}

#[tokio::test]
async fn create_channel_request() {
    let (client, fake) = start().await;

    let id = client.create_channel(&leg_request()).await.unwrap();

    assert_eq!(id, "ygg-leg-1795506737.1");
    assert_eq!(
        seen(&fake),
        [
            "POST /ari/channels/create?endpoint=Local%2F1795506737.1%40tenant-acme-sys_dleg%2Fn\
             &app=yggdrasil-calls&appArgs=leg%2Cacme&channelId=ygg-leg-1795506737.1\
             &otherChannelId=ygg-leg-1795506737.1-2&originator=1795506737.1"
        ]
    );
}

#[tokio::test]
async fn create_channel_without_originator_omits_it() {
    let (client, fake) = start().await;
    let request = AppCreate {
        originator: None,
        ..leg_request()
    };

    client.create_channel(&request).await.unwrap();

    let request = seen(&fake)[0].clone();
    assert!(!request.contains("originator"), "{request}");
}

#[tokio::test]
async fn create_channel_formats() {
    let (client, fake) = start().await;
    let request = AppCreate {
        originator: None,
        formats: Some("alaw,ulaw".to_string()),
        ..leg_request()
    };

    client.create_channel(&request).await.unwrap();
    client.create_channel(&leg_request()).await.unwrap();

    let seen = seen(&fake);
    assert!(seen[0].contains("&formats=alaw%2Culaw"), "{}", seen[0]);
    assert!(!seen[1].contains("formats"), "{}", seen[1]);
}

#[tokio::test]
async fn dial_request() {
    let (client, fake) = start().await;

    client
        .dial("ygg-leg-1795506737.1", Some("1795506737.1"))
        .await
        .unwrap();
    client.dial("ygg-leg-1795506737.1", None).await.unwrap();

    assert_eq!(
        seen(&fake),
        [
            "POST /ari/channels/ygg-leg-1795506737.1/dial?caller=1795506737.1",
            "POST /ari/channels/ygg-leg-1795506737.1/dial",
        ]
    );
}

#[tokio::test]
async fn dial_conflict_is_an_error() {
    let (client, _fake) = start().await;

    let error = client.dial("busy", Some("c1")).await.unwrap_err();

    assert!(
        matches!(error, AriError::UnexpectedStatus(409)),
        "{error:?}"
    );
}

#[tokio::test]
async fn remove_from_bridge_request() {
    let (client, fake) = start().await;

    client
        .remove_from_bridge("ygg-call-1795506737.1", "1795506737.1")
        .await
        .unwrap();
    // Un canale o un bridge già sparito è un errore: chi chiama decide.
    assert!(client.remove_from_bridge("gone", "c1").await.is_err());

    assert_eq!(
        seen(&fake),
        [
            "POST /ari/bridges/ygg-call-1795506737.1/removeChannel?channel=1795506737.1",
            "POST /ari/bridges/gone/removeChannel?channel=c1",
        ]
    );
}

#[tokio::test]
async fn hangup_with_reason_request() {
    let (client, fake) = start().await;

    client
        .hangup_with_reason("ygg-leg-1795506737.1", "normal")
        .await
        .unwrap();
    // Un canale già chiuso non è un errore, come con `hangup`.
    client.hangup_with_reason("gone", "normal").await.unwrap();

    assert_eq!(
        seen(&fake),
        [
            "DELETE /ari/channels/ygg-leg-1795506737.1?reason=normal",
            "DELETE /ari/channels/gone?reason=normal",
        ]
    );
}
