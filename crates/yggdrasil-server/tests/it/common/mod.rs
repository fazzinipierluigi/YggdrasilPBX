//! MongoDB di test: un'istanza vuota del pool persistente
//! (`packaging/dev/mongo-pool.sh`) o, senza pool, un container proprio.
//! Vedi il crate `yggdrasil-testkit`.

use yggdrasil_db::MongoContext;
use yggdrasil_testkit::MongoLease;

pub mod ui;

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

/// Finestra entro cui due passi `ring` consecutivi sono squilli in
/// parallelo (stesso `Dial` o `Dial` dello stesso istante).
#[allow(dead_code)]
pub const PARALLEL_RING_MS: i64 = 50;

#[allow(dead_code)]
/// Inserisce un CDR con data fissa, dopo aver tolto l'indice TTL della
/// collezione (`ended_at_1`, 90 giorni dalla migrazione). Le date fisse dei
/// test invecchiano: senza questo il monitor TTL di MongoDB, che gira ogni
/// 60 s, cancella il record a metà test e il test fallisce a caso.
///
/// L'indice tolto non torna: il database del fixture resta senza TTL fino
/// alla fine del test. Un test della conservazione (`set_retention`,
/// `reconcile_cdr_retention`) non deve usarlo.
pub async fn insert_cdr(
    db: &mongodb::Database,
    record: &yggdrasil_telephony::cdr::record::CdrRecord,
) {
    drop_cdr_ttl_index(db).await;
    yggdrasil_telephony::cdr::store::insert_record(db, record)
        .await
        .unwrap();
}

#[allow(dead_code)]
/// Toglie l'indice TTL dei CDR (`ended_at_1`), se c'è: per chi inserisce
/// in blocco record con data fissa senza passare da [`insert_cdr`]. Vale la
/// stessa avvertenza: l'indice non torna.
pub async fn drop_cdr_ttl_index(db: &mongodb::Database) {
    let cdr =
        db.collection::<mongodb::bson::Document>(yggdrasil_telephony::cdr::record::CDR_COLLECTION);
    let names = cdr.list_index_names().await.unwrap_or_default();
    if names.iter().any(|name| name == "ended_at_1") {
        cdr.drop_index("ended_at_1").await.unwrap();
    }
}

/// Record del registro chiamate da confrontare fra due strade della stessa
/// scena (chiamate in Stasis, Fase 4 pezzo 4) con [`assert_same_path`]:
/// senza `_id` e istanti assoluti. Al posto delle durate resta il loro segno
/// (`"positivo"`, `0`, `"negativo"` o `null`) e al posto di `answered_at` la
/// sua presenza: due record uguali hanno durate positive negli stessi punti.
/// `offset_ms` dei passi resta, e si confronta con una tolleranza. I passi
/// `ring` consecutivi entro [`PARALLEL_RING_MS`] dal primo (squilli in
/// parallelo) sono ordinati per `subject`: Asterisk non garantisce l'ordine
/// fra canali paralleli. Un ordine invertito fra squilli lontani resta.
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
        let signed = sign(&step["duration_ms"]);
        step["duration_ms"] = signed;
    }
    let offset = |step: &Value| step["offset_ms"].as_i64().expect("offset_ms del passo");
    let mut start = 0;
    while start < steps.len() {
        let mut end = start;
        while end < steps.len()
            && steps[end]["kind"] == "ring"
            && offset(&steps[end]) - offset(&steps[start]) <= PARALLEL_RING_MS
        {
            end += 1;
        }
        if end > start + 1 {
            steps[start..end].sort_by_key(|step| step["subject"].to_string());
        }
        start = end.max(start + 1);
    }
    value
}

/// Confronta due record di [`normalized`]: `offset_ms` di ogni passo
/// entro `tolerance_ms`, tutto il resto uguale.
#[allow(dead_code)]
pub fn assert_same_path(
    left: &serde_json::Value,
    right: &serde_json::Value,
    tolerance_ms: i64,
    label: &str,
) {
    fn split(value: &serde_json::Value) -> (serde_json::Value, Vec<i64>) {
        let mut value = value.clone();
        let mut offsets = Vec::new();
        for step in value["steps"].as_array_mut().expect("passi").iter_mut() {
            let offset = step
                .as_object_mut()
                .and_then(|step| step.remove("offset_ms"))
                .and_then(|offset| offset.as_i64())
                .expect("offset_ms del passo");
            offsets.push(offset);
        }
        (value, offsets)
    }
    let (left, left_offsets) = split(left);
    let (right, right_offsets) = split(right);
    assert_eq!(left, right, "{label}");
    for (n, (l, r)) in left_offsets.iter().zip(&right_offsets).enumerate() {
        assert!(
            (l - r).abs() <= tolerance_ms,
            "{label}: passo {n}, offset {l} e {r} oltre {tolerance_ms} ms"
        );
    }
}
