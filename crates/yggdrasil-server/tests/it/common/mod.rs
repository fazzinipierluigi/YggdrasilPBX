//! MongoDB di test: un'istanza vuota del pool persistente
//! (`packaging/dev/mongo-pool.sh`) o, senza pool, un container proprio.
//! Vedi il crate `yggdrasil-testkit`.

use yggdrasil_db::MongoContext;
use yggdrasil_testkit::MongoLease;

pub struct TestMongo {
    // Il modulo è condiviso anche dai binari di test separati (`[[test]]`),
    // che possono usare solo `uri` o solo `ctx`.
    #[allow(dead_code)]
    pub ctx: MongoContext,
    /// URI dell'istanza, per chi ha bisogno di un `mongodb::Client` o di
    /// passarla a un processo figlio.
    #[allow(dead_code)]
    pub uri: String,
    // Ultimo campo: il lucchetto dell'istanza si libera dopo la chiusura del
    // client (i campi si distruggono nell'ordine di dichiarazione).
    _lease: MongoLease,
}

pub async fn start() -> TestMongo {
    let lease = yggdrasil_testkit::mongo().await;
    let uri = lease.uri().to_owned();
    let ctx = MongoContext::connect(&uri)
        .await
        .expect("connessione al MongoDB di test");
    TestMongo {
        ctx,
        uri,
        _lease: lease,
    }
}

// Usata solo da end_to_end_auth (router in-process via `oneshot`).
#[allow(dead_code)]
pub fn test_cookie_key() -> axum_extra::extract::cookie::Key {
    axum_extra::extract::cookie::Key::generate()
}

/// Documento minimo in `users` per l'utente `user_id` del database del
/// tenant `tenant_db`, se manca: dalla Fase 4 ogni richiesta autenticata
/// controlla che l'utente della sessione esista e sia attivo, e i test che
/// aprono una sessione senza creare l'utente ne hanno bisogno. Un utente
/// già presente resta com'è.
#[allow(dead_code)]
pub async fn ensure_user(tenant_db: &mongodb::Database, user_id: &str) {
    tenant_db
        .collection::<mongodb::bson::Document>("users")
        .update_one(
            mongodb::bson::doc! { "_id": user_id },
            mongodb::bson::doc! { "$setOnInsert": {
                "display_name": user_id,
                "username": format!("sessione-{user_id}"),
                "password_hash": "-",
                "created_at": mongodb::bson::DateTime::now(),
            } },
        )
        .upsert(true)
        .await
        .expect("utente della sessione di test");
}

/// Server vero su `127.0.0.1:0` con il router dell'applicazione e il
/// client `client_ip` come `ClientAddr`, per i test dei WebSocket. Il server
/// vive finché vive il processo del test.
#[allow(dead_code)]
pub async fn ws_server_from(
    state: yggdrasil_server::AppState,
    client_ip: std::net::IpAddr,
) -> std::net::SocketAddr {
    let app = yggdrasil_server::app_router(state).layer(axum::middleware::from_fn(
        move |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
            request
                .extensions_mut()
                .insert(yggdrasil_server::ClientAddr(client_ip));
            next.run(request).await
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener dei test dei WebSocket");
    let addr = listener.local_addr().expect("indirizzo del listener");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

/// [`ws_server_from`] con il client `203.0.113.7`.
#[allow(dead_code)]
pub async fn ws_server(state: yggdrasil_server::AppState) -> std::net::SocketAddr {
    ws_server_from(state, std::net::IpAddr::from([203, 0, 113, 7])).await
}

/// Connessione WebSocket di un client di prova.
#[allow(dead_code)]
pub type WsClient =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Apertura rifiutata: stato, intestazioni e corpo JSON (`Null` se vuoto).
#[allow(dead_code)]
#[derive(Debug)]
pub struct WsRejected {
    pub status: axum::http::StatusCode,
    pub headers: axum::http::HeaderMap,
    pub body: serde_json::Value,
}

/// Tempo massimo di ogni attesa dei client di prova.
#[allow(dead_code)]
pub const WS_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Apre `ws://addr<path>` con le intestazioni in più `headers`.
#[allow(dead_code)]
pub async fn ws_open(
    addr: std::net::SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
) -> Result<WsClient, Box<WsRejected>> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut request = format!("ws://{addr}{path}")
        .into_client_request()
        .expect("richiesta WebSocket");
    for (name, value) in headers {
        request.headers_mut().insert(
            axum::http::HeaderName::from_bytes(name.as_bytes()).expect("nome"),
            axum::http::HeaderValue::from_str(value).expect("valore"),
        );
    }
    let opened = tokio::time::timeout(WS_WAIT, tokio_tungstenite::connect_async(request))
        .await
        .expect("apertura del WebSocket entro il tempo");
    match opened {
        Ok((ws, _)) => Ok(ws),
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
            let (parts, body) = response.into_parts();
            Err(Box::new(WsRejected {
                status: parts.status,
                headers: parts.headers,
                body: body
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or(serde_json::Value::Null),
            }))
        }
        Err(error) => panic!("apertura del WebSocket: {error}"),
    }
}

/// Manda un messaggio JSON di testo.
#[allow(dead_code)]
pub async fn ws_send(ws: &mut WsClient, value: serde_json::Value) {
    use futures::SinkExt;
    tokio::time::timeout(
        WS_WAIT,
        ws.send(tokio_tungstenite::tungstenite::Message::text(
            value.to_string(),
        )),
    )
    .await
    .expect("invio entro il tempo")
    .expect("invio del messaggio");
}

/// Prossimo frame che non sia un ping o un pong del protocollo, entro
/// `wait`: `None` se non ne arriva nessuno.
#[allow(dead_code)]
pub async fn ws_next(
    ws: &mut WsClient,
    wait: std::time::Duration,
) -> Option<tokio_tungstenite::tungstenite::Message> {
    use futures::StreamExt;
    use tokio_tungstenite::tungstenite::Message;
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let frame = tokio::time::timeout_at(deadline, ws.next()).await.ok()?;
        match frame {
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            Some(Ok(message)) => return Some(message),
            Some(Err(error)) => panic!("lettura del WebSocket: {error}"),
            None => return None,
        }
    }
}

/// Prossimo messaggio JSON del server (panico su chiusura o silenzio).
#[allow(dead_code)]
pub async fn ws_recv(ws: &mut WsClient) -> serde_json::Value {
    use tokio_tungstenite::tungstenite::Message;
    match ws_next(ws, WS_WAIT).await {
        Some(Message::Text(text)) => serde_json::from_str(&text).expect("JSON del server"),
        other => panic!("atteso un messaggio di testo, arrivato {other:?}"),
    }
}

/// Chiusura del server: codice e motivo (panico su un altro messaggio).
#[allow(dead_code)]
pub async fn ws_close(ws: &mut WsClient) -> (u16, String) {
    use tokio_tungstenite::tungstenite::Message;
    match ws_next(ws, WS_WAIT).await {
        Some(Message::Close(Some(frame))) => (u16::from(frame.code), frame.reason.to_string()),
        other => panic!("attesa una chiusura con codice, arrivato {other:?}"),
    }
}

/// Nessun messaggio del server per `wait`.
#[allow(dead_code)]
pub async fn ws_silent(ws: &mut WsClient, wait: std::time::Duration) {
    if let Some(message) = ws_next(ws, wait).await {
        panic!("nessun messaggio atteso, arrivato {message:?}");
    }
}

/// Record del registro chiamate da confrontare fra due strade della stessa
/// scena (chiamate in Stasis, Fase 4 pezzo 4): senza `_id`, istanti
/// (anche `offset_ms` dei passi) e durate. Al posto delle durate resta il
/// loro segno (`"positivo"`, `0`, `"negativo"` o `null`) e al posto di
/// `answered_at` la sua presenza: due record uguali hanno durate positive
/// negli stessi punti. I passi `ring` consecutivi (squilli in parallelo) sono
/// ordinati per `subject`: Asterisk non garantisce l'ordine fra canali
/// paralleli, e a parità di millisecondo nemmeno quello fra i loro `Dial`.
#[allow(dead_code)]
pub fn normalized(record: &yggdrasil_telephony::cdr::record::CdrRecord) -> serde_json::Value {
    use serde_json::Value;
    fn sign(value: &Value) -> Value {
        match value.as_i64() {
            Some(n) if n > 0 => Value::from("positivo"),
            Some(0) => Value::from(0),
            Some(_) => Value::from("negativo"),
            None => Value::Null,
        }
    }
    let mut value = serde_json::to_value(record).expect("record in JSON");
    let object = value.as_object_mut().expect("record come oggetto");
    object.remove("_id");
    object.remove("started_at");
    object.remove("ended_at");
    let answered = object.remove("answered_at").unwrap_or(Value::Null);
    object.insert(
        "answered_at".to_string(),
        Value::from(if answered.is_null() {
            "assente"
        } else {
            "presente"
        }),
    );
    for key in ["total_ms", "talk_ms"] {
        let signed = sign(&object[key]);
        object.insert(key.to_string(), signed);
    }
    let steps = object
        .get_mut("steps")
        .and_then(Value::as_array_mut)
        .expect("passi del record");
    for step in steps.iter_mut() {
        if let Some(step) = step.as_object_mut() {
            step.remove("offset_ms");
        }
        let signed = sign(&step["duration_ms"]);
        step["duration_ms"] = signed;
    }
    let mut start = 0;
    while start < steps.len() {
        let mut end = start;
        while end < steps.len() && steps[end]["kind"] == "ring" {
            end += 1;
        }
        if end > start {
            steps[start..end].sort_by_key(|step| step["subject"].to_string());
            start = end;
        } else {
            start += 1;
        }
    }
    value
}
