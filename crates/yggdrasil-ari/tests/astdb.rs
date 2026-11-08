//! Accesso ad AstDB via ARI e dialplan ([`AstDbClient`]) contro un ARI
//! finto: `POST /ari/channels` crea il canale `Local` verso `ygg-astdb`, e la
//! risposta torna come `UserEvent(YggAstDb,…)` consegnato al client con
//! [`AstDbClient::deliver`], come fa il flusso degli eventi. Il server finto
//! applica le operazioni a un AstDB in memoria con le regole del context
//! generato (chiavi sotto `ygg/`).

use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::post,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::net::TcpListener;
use yggdrasil_ari::{AriClient, AstDbClient, AstDbError, is_astdb_channel};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Risponde con gli eventi giusti.
    Normal,
    /// Nessun evento: il client va in timeout.
    Silent,
    /// Solo un evento con un altro identificativo di richiesta.
    OtherRequest,
    /// `POST /channels` risponde 400.
    Refuse,
    /// Il dialplan risponde `status: error`.
    Error,
}

/// Query e variabili di una richiesta ricevuta.
type Request = (HashMap<String, String>, BTreeMap<String, String>);

struct Fake {
    mode: Mutex<Mode>,
    /// AstDB: chiave completa (`/ygg/acme/hotdesk/200`) e valore.
    db: Mutex<BTreeMap<String, String>>,
    /// Query e variabili di ogni richiesta ricevuta.
    requests: Mutex<Vec<Request>>,
    client: OnceLock<AstDbClient>,
}

#[derive(serde::Deserialize)]
struct Body {
    variables: BTreeMap<String, String>,
}

fn event(fields: &[(&str, &str)]) -> BTreeMap<String, String> {
    fields
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

async fn channels(
    State(fake): State<Arc<Fake>>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Body>,
) -> impl IntoResponse {
    fake.requests
        .lock()
        .unwrap()
        .push((query.clone(), body.variables.clone()));
    let mode = *fake.mode.lock().unwrap();
    if mode == Mode::Refuse {
        return (StatusCode::BAD_REQUEST, "").into_response();
    }
    let vars = body.variables;
    let get = |name: &str| vars.get(name).cloned().unwrap_or_default();
    let req = get("YGG_REQ");
    let full = |key: &str| format!("/ygg/{}/{key}", get("YGG_FAMILY"));
    let mut replies = Vec::new();
    {
        let mut db = fake.db.lock().unwrap();
        match get("YGG_OP").as_str() {
            "get" => {
                let value = db.get(&full(&get("YGG_KEY"))).cloned();
                let found = if value.is_some() { "1" } else { "0" };
                replies.push(event(&[
                    ("req", &req),
                    ("status", "ok"),
                    ("found", found),
                    ("value", &value.unwrap_or_default()),
                ]));
            }
            "put" => {
                db.insert(full(&get("YGG_KEY")), get("YGG_VALUE"));
                replies.push(event(&[("req", &req), ("status", "ok")]));
            }
            "del" => {
                let found = if db.remove(&full(&get("YGG_KEY"))).is_some() {
                    "1"
                } else {
                    "0"
                };
                replies.push(event(&[("req", &req), ("status", "ok"), ("found", found)]));
            }
            "tree" => {
                let prefix = full("");
                let items: Vec<(String, String)> = db
                    .iter()
                    .filter_map(|(k, v)| {
                        k.strip_prefix(&prefix)
                            .filter(|rest| !rest.contains('/'))
                            .map(|rest| (rest.to_string(), v.clone()))
                    })
                    .collect();
                for (key, value) in &items {
                    replies.push(event(&[
                        ("req", &req),
                        ("status", "item"),
                        ("key", key),
                        ("value", value),
                    ]));
                }
                replies.push(event(&[
                    ("req", &req),
                    ("status", "ok"),
                    ("count", &items.len().to_string()),
                ]));
            }
            _ => replies.push(event(&[("req", &req), ("status", "error")])),
        }
    }
    let client = fake.client.get().cloned();
    tokio::spawn(async move {
        let Some(client) = client else { return };
        tokio::time::sleep(Duration::from_millis(5)).await;
        match mode {
            Mode::Normal => {
                for reply in replies {
                    client.deliver("YggAstDb", &reply);
                }
            }
            Mode::Error => {
                client.deliver("YggAstDb", &event(&[("req", &req), ("status", "error")]));
            }
            Mode::OtherRequest => {
                let mut other = replies.remove(0);
                other.insert("req".to_string(), "altra".to_string());
                assert!(!client.deliver("YggAstDb", &other));
            }
            Mode::Silent | Mode::Refuse => {}
        }
    });
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "id": "1700000000.1",
            "name": "Local/answer@ygg-astdb-00000001;1",
            "state": "Down",
        })),
    )
        .into_response()
}

async fn start(mode: Mode) -> (Arc<Fake>, AstDbClient) {
    let fake = Arc::new(Fake {
        mode: Mutex::new(mode),
        db: Mutex::new(BTreeMap::new()),
        requests: Mutex::new(Vec::new()),
        client: OnceLock::new(),
    });
    let app = Router::new()
        .route("/ari/channels", post(channels))
        .with_state(fake.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let ari = AriClient::new(format!("http://{addr}/ari"), "u", "p");
    let client = AstDbClient::new(ari).with_timeout(Duration::from_millis(300));
    assert!(fake.client.set(client.clone()).is_ok());
    (fake, client)
}

#[tokio::test]
async fn put_get_del_and_tree_round_trip() {
    let (fake, client) = start(Mode::Normal).await;

    client
        .put("ygg/acme-two/hotdesk", "200", "100")
        .await
        .unwrap();
    client
        .put("ygg/acme-two/hotdesk", "201", "101")
        .await
        .unwrap();
    client.put("ygg/acme-two/at", "100", "200").await.unwrap();
    assert_eq!(
        client.get("ygg/acme-two/hotdesk", "200").await.unwrap(),
        Some("100".to_string())
    );
    assert_eq!(
        client.get("ygg/acme-two/hotdesk", "999").await.unwrap(),
        None
    );
    assert_eq!(
        client.tree("ygg/acme-two/hotdesk").await.unwrap(),
        vec![
            ("200".to_string(), "100".to_string()),
            ("201".to_string(), "101".to_string()),
        ]
    );
    assert!(client.del("ygg/acme-two/hotdesk", "200").await.unwrap());
    assert!(!client.del("ygg/acme-two/hotdesk", "200").await.unwrap());
    assert_eq!(client.tree("ygg/vuota").await.unwrap(), vec![]);

    // Ogni richiesta crea `Local/answer@ygg-astdb` che esegue `run` in
    // `ygg-astdb`; la famiglia arriva senza `ygg/` (la aggiunge il dialplan).
    let requests = fake.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 9);
    let mut ids = std::collections::HashSet::new();
    for (query, variables) in &requests {
        assert_eq!(
            query.get("endpoint").map(String::as_str),
            Some("Local/answer@ygg-astdb")
        );
        assert_eq!(query.get("context").map(String::as_str), Some("ygg-astdb"));
        assert_eq!(query.get("extension").map(String::as_str), Some("run"));
        assert_eq!(query.get("priority").map(String::as_str), Some("1"));
        let id = variables.get("YGG_REQ").unwrap();
        assert!(id.chars().all(|c| c.is_ascii_alphanumeric()), "{id}");
        assert!(ids.insert(id.clone()), "identificativi distinti");
    }
    assert_eq!(
        requests[0].1.get("YGG_FAMILY").map(String::as_str),
        Some("acme-two/hotdesk")
    );
    assert_eq!(
        fake.db.lock().unwrap().clone(),
        BTreeMap::from([
            ("/ygg/acme-two/at/100".to_string(), "200".to_string()),
            ("/ygg/acme-two/hotdesk/201".to_string(), "101".to_string()),
        ])
    );
}

#[tokio::test]
async fn no_answer_is_a_timeout() {
    let (_, client) = start(Mode::Silent).await;
    let result = client.get("ygg/acme/at", "100").await;
    assert!(matches!(result, Err(AstDbError::Timeout)), "{result:?}");
}

#[tokio::test]
async fn an_answer_for_another_request_is_ignored() {
    let (_, client) = start(Mode::OtherRequest).await;
    let result = client.get("ygg/acme/at", "100").await;
    assert!(matches!(result, Err(AstDbError::Timeout)), "{result:?}");
}

#[tokio::test]
async fn a_refused_channel_is_an_ari_error() {
    let (_, client) = start(Mode::Refuse).await;
    let result = client.put("ygg/acme/at", "100", "200").await;
    assert!(matches!(result, Err(AstDbError::Ari(_))), "{result:?}");
    assert!(
        result.unwrap_err().to_string().contains("ARI"),
        "messaggio chiaro"
    );
}

/// `status: error` del dialplan (valori rifiutati dal context) è un errore;
/// una risposta senza richiesta in attesa non è consegnata.
#[tokio::test]
async fn an_error_status_is_an_error() {
    let (_, client) = start(Mode::Error).await;
    let result = client.get("ygg/acme/at", "100").await;
    assert!(matches!(result, Err(AstDbError::Failed)), "{result:?}");
    let stray = event(&[("req", "x"), ("status", "ok")]);
    assert!(!client.deliver("YggAstDb", &stray));
    assert!(!client.deliver("YggStep", &stray));
}

#[tokio::test]
async fn unreachable_ari_is_an_ari_error() {
    let addr = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };
    let client = AstDbClient::new(AriClient::new(format!("http://{addr}/ari"), "u", "p"));
    let result = client.get("ygg/acme/at", "100").await;
    assert!(matches!(result, Err(AstDbError::Ari(_))), "{result:?}");
}

/// Famiglie fuori da `ygg/` e caratteri che il dialplan filtrerebbe (e che
/// cambierebbero la chiave) sono rifiutati prima di creare il canale.
#[tokio::test]
async fn keys_outside_ygg_or_with_odd_characters_are_refused() {
    let (fake, client) = start(Mode::Normal).await;
    for (family, key, value) in [
        ("pbx", "UUID", "x"),
        ("yggdrasil/acme", "100", "x"),
        ("ygg/", "100", "x"),
        ("ygg//acme", "100", "x"),
        ("ygg/acme/", "100", "x"),
        ("ygg/acme;x", "100", "x"),
        ("ygg/acme/at", "", "x"),
        ("ygg/acme/at", "10/0", "x"),
        ("ygg/acme/at", "10,0", "x"),
        ("ygg/acme/at", "100", "a,b"),
        ("ygg/acme/at", "100", "a b"),
        ("ygg/acme/at", "100", "a\nb"),
    ] {
        let result = client.put(family, key, value).await;
        assert!(
            matches!(result, Err(AstDbError::InvalidInput(_))),
            "{family:?} {key:?} {value:?}: {result:?}"
        );
    }
    assert!(matches!(
        client.tree("pbx").await,
        Err(AstDbError::InvalidInput(_))
    ));
    assert!(fake.requests.lock().unwrap().is_empty());
}

#[test]
fn astdb_channels_are_recognised() {
    assert!(is_astdb_channel("Local/answer@ygg-astdb-00000001;1"));
    assert!(is_astdb_channel("Local/answer@ygg-astdb-0000000a;2"));
    assert!(!is_astdb_channel("PJSIP/acme-100-00000001"));
    assert!(!is_astdb_channel(
        "Local/0331234567@tenant-acme-mob_100-00000001;1"
    ));
    assert!(!is_astdb_channel("Local/answer@ygg-astdbx-00000001;1"));
}
