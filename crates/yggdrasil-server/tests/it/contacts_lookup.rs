//! Listener interno del nome del chiamante (Fase 3, pezzo 6, Task 5, spec
//! §9.1, §9.3 e §9.4): solo `127.0.0.1`, chiave solo in `X-Ygg-Key`,
//! risposta 200 con `Content-Length` o 403 a corpo vuoto, regole di
//! `caller_name`, tempo massimo lato server, variabili globali via ARI e
//! statistiche. MongoDB con testcontainers; client HTTP su `127.0.0.1`.

use crate::common;

use axum::Router;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use yggdrasil_ari::{ActiveCalls, AriClient};
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::contacts::lookup::{self, KEY_HEADER, LOOKUP_TIMEOUT};
use yggdrasil_telephony::contacts::{
    CallerNameMode, ContactFields, ContactNumber, ContactStore, ContactsSettings, NumberType,
    PersonalSettings, link_user, save_contacts_settings, save_personal_settings,
};

const NUMBER: &str = "+390212345678";

fn state_with(
    mongo: MongoContext,
    ari: Option<AriClient>,
    calls: watch::Receiver<ActiveCalls>,
) -> AppState {
    AppState {
        contacts_lookup: Default::default(),
        tftp: Default::default(),
        mongo: Arc::new(mongo),
        key: axum_extra::extract::cookie::Key::generate(),
        shutdown: CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: calls,
        ari,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        sip_tls: Default::default(),
        provisioning: Default::default(),
    }
}

async fn state(mongo: &common::TestMongo) -> AppState {
    let ctx = MongoContext::connect(&mongo.uri).await.unwrap();
    state_with(ctx, None, watch::channel(ActiveCalls::Unavailable).1)
}

/// Stato con un MongoDB che accetta la connessione e non risponde mai.
async fn state_with_silent_mongo() -> AppState {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = silent.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = silent.accept().await {
            held.push(socket);
        }
    });
    let ctx = MongoContext::connect(&format!("mongodb://{addr}/?directConnection=true"))
        .await
        .unwrap();
    state_with(ctx, None, watch::channel(ActiveCalls::Unavailable).1)
}

/// Avvia il listener e aspetta che pubblichi il suo indirizzo.
async fn start(state: &AppState) -> (SocketAddr, CancellationToken) {
    let shutdown = CancellationToken::new();
    tokio::spawn(lookup::run(state.clone(), shutdown.clone()));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(addr) = *state.contacts_lookup.addr.lock().unwrap() {
            return (addr, shutdown);
        }
        assert!(Instant::now() < deadline, "il listener non si è aperto");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn add_tenant(state: &AppState, slug: &str, status: TenantStatus) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
}

fn tenant_db(state: &AppState, slug: &str) -> mongodb::Database {
    state.mongo.tenant(&TenantSlug::parse(slug).unwrap())
}

async fn add_contact(
    state: &AppState,
    slug: &str,
    first: &str,
    last: &str,
    company: &str,
    number: &str,
) {
    let fields = ContactFields {
        first_name: first.to_string(),
        last_name: last.to_string(),
        company: company.to_string(),
        numbers: vec![ContactNumber {
            r#type: NumberType::Ufficio,
            number: number.to_string(),
        }],
        ..ContactFields::default()
    };
    ContactStore::shared(&tenant_db(state, slug))
        .create(fields, "u1", "IT")
        .await
        .unwrap();
}

async fn set_mode(state: &AppState, slug: &str, caller_name: CallerNameMode) {
    save_contacts_settings(&tenant_db(state, slug), &ContactsSettings { caller_name })
        .await
        .unwrap();
}

/// Tenant `acme` attivo con il contatto `Mario Rossi` al numero [`NUMBER`].
async fn acme(state: &AppState) {
    add_tenant(state, "acme", TenantStatus::Active).await;
    add_contact(state, "acme", "Mario", "Rossi", "", "02 12345678").await;
}

struct Reply {
    status: u16,
    body: String,
}

/// `GET http://{addr}{path}` con la chiave `key` nell'intestazione (se c'è).
async fn get(addr: SocketAddr, path: &str, key: Option<&str>) -> Reply {
    let mut request = reqwest::Client::new().get(format!("http://{addr}{path}"));
    if let Some(key) = key {
        request = request.header(KEY_HEADER, key);
    }
    let response = request.send().await.unwrap();
    Reply {
        status: response.status().as_u16(),
        body: response.text().await.unwrap(),
    }
}

/// Ricerca con la chiave giusta, come la fa la subroutine (`URIENCODE`).
async fn cnam(state: &AppState, addr: SocketAddr, slug: &str, n: &str, c: &str, d: &str) -> Reply {
    let query = format!("n={}&c={}&d={}", encode(n), encode(c), encode(d));
    get(
        addr,
        &format!("/cnam/{slug}?{query}"),
        Some(&state.contacts_lookup.key),
    )
    .await
}

/// Come `URIENCODE` di Asterisk: tutto tranne lettere, cifre e `-_.~()`.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~()".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[tokio::test]
async fn listener_binds_loopback_only() {
    let state = state_with_silent_mongo().await;
    let (addr, shutdown) = start(&state).await;
    assert!(addr.ip().is_loopback(), "{addr}");
    assert_eq!(addr.ip().to_string(), "127.0.0.1");
    assert_ne!(addr.port(), 0);
    // Allo spegnimento l'indirizzo sparisce.
    shutdown.cancel();
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.contacts_lookup.addr.lock().unwrap().is_some() {
        assert!(Instant::now() < deadline, "indirizzo ancora pubblicato");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn wrong_or_missing_key_is_403_empty() {
    let state = state_with_silent_mongo().await;
    let (addr, _shutdown) = start(&state).await;
    let path = format!("/cnam/acme?n={}&c=&d=extension%3A101", encode(NUMBER));
    for key in [
        None,
        Some(""),
        Some("sbagliata"),
        Some(&state.contacts_lookup.key[..31]),
    ] {
        let reply = get(addr, &path, key).await;
        assert_eq!(reply.status, 403, "{key:?}");
        assert_eq!(reply.body, "", "{key:?}");
    }
    assert_eq!(state.contacts_lookup.refused.load(Ordering::Relaxed), 4);
}

#[tokio::test]
async fn key_in_query_or_path_is_refused() {
    let state = state_with_silent_mongo().await;
    let (addr, _shutdown) = start(&state).await;
    let key = state.contacts_lookup.key.clone();
    // Nella query, senza e con l'intestazione.
    let path = format!("/cnam/acme?n=1234&key={key}");
    assert_eq!(get(addr, &path, None).await.status, 403);
    let reply = get(addr, &path, Some(key.as_str())).await;
    assert_eq!((reply.status, reply.body.as_str()), (403, ""));
    // Nel percorso, anche con l'intestazione giusta.
    let reply = get(addr, &format!("/cnam/{key}?n=1234"), Some(key.as_str())).await;
    assert_eq!((reply.status, reply.body.as_str()), (403, ""));
    let reply = get(
        addr,
        &format!("/cnam/acme/{key}?n=1234"),
        Some(key.as_str()),
    )
    .await;
    assert_ne!(reply.status, 200);
    assert_eq!(reply.body, "");
}

#[tokio::test]
async fn query_is_percent_decoded() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme(&state).await;
    let (addr, _shutdown) = start(&state).await;
    // `%2B39…` diventa `+39…`.
    let path = "/cnam/acme?n=%2B390212345678&c=&d=extension%3A101";
    let reply = get(addr, path, Some(&state.contacts_lookup.key)).await;
    assert_eq!((reply.status, reply.body.as_str()), (200, "Mario Rossi"));
    // Un nome del provider con spazi e simboli codificati non disturba.
    let reply = cnam(
        &state,
        addr,
        "acme",
        NUMBER,
        "Rossi & Figli (+39)",
        "extension:101",
    )
    .await;
    assert_eq!(reply.body, "Mario Rossi");
}

#[tokio::test]
async fn response_has_content_length_single_write() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme(&state).await;
    let (addr, _shutdown) = start(&state).await;

    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let request = format!(
        "GET /cnam/acme?n=%2B390212345678&c=&d=extension%3A101 HTTP/1.1\r\nHost: 127.0.0.1\r\n{KEY_HEADER}: {}\r\nConnection: close\r\n\r\n",
        state.contacts_lookup.key
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8(raw).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let head = head.to_ascii_lowercase();
    assert!(head.starts_with("http/1.1 200"), "{head}");
    assert!(head.contains("content-length: 11"), "{head}");
    assert!(
        head.contains("content-type: text/plain; charset=utf-8"),
        "{head}"
    );
    assert!(!head.contains("transfer-encoding"), "{head}");
    assert_eq!(body, "Mario Rossi");
}

#[tokio::test]
async fn destination_is_validated_and_ignored() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme(&state).await;
    let (addr, _shutdown) = start(&state).await;
    // Destinazioni valide di ogni forma: stessa risposta.
    for d in [
        "extension:101",
        "queue:600",
        "ring_group:vendite",
        "hangup:",
        "voicemail_main:",
        "external:+390611111111",
        "",
    ] {
        let reply = cnam(&state, addr, "acme", NUMBER, "", d).await;
        assert_eq!(
            (reply.status, reply.body.as_str()),
            (200, "Mario Rossi"),
            "{d}"
        );
    }
    // Destinazioni malformate: risposta vuota.
    for d in [
        "extension",
        "nessuno:101",
        "extension:1,2)",
        "hangup:1",
        "extension:${EXTEN}",
    ] {
        let reply = cnam(&state, addr, "acme", NUMBER, "", d).await;
        assert_eq!((reply.status, reply.body.as_str()), (200, ""), "{d}");
    }
}

#[tokio::test]
async fn lookup_modes_sempre_se_manca_mai() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme(&state).await;
    let (addr, _shutdown) = start(&state).await;
    let name = |c: &'static str| {
        let state = state.clone();
        async move {
            cnam(&state, addr, "acme", NUMBER, c, "extension:101")
                .await
                .body
        }
    };

    // Predefinito (`sempre`): vince la rubrica.
    assert_eq!(name("Provider Srl").await, "Mario Rossi");

    set_mode(&state, "acme", CallerNameMode::SeManca).await;
    assert_eq!(name("Provider Srl").await, "");
    for missing in [
        "",
        "+390212345678",
        "39 02 1234 5678",
        "anonymous",
        "Unknown",
    ] {
        assert_eq!(name(missing).await, "Mario Rossi", "{missing:?}");
    }

    set_mode(&state, "acme", CallerNameMode::Mai).await;
    assert_eq!(name("").await, "");
    assert_eq!(name("Provider Srl").await, "");
}

#[tokio::test]
async fn lookup_forms_national_and_international() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme(&state).await;
    let (addr, _shutdown) = start(&state).await;
    for n in [
        "0212345678",
        "+390212345678",
        "00390212345678",
        "390212345678",
    ] {
        let reply = cnam(&state, addr, "acme", n, "", "extension:101").await;
        assert_eq!(reply.body, "Mario Rossi", "{n}");
    }
    for n in ["", "anonymous", "0299999999"] {
        let reply = cnam(&state, addr, "acme", n, "", "extension:101").await;
        assert_eq!((reply.status, reply.body.as_str()), (200, ""), "{n}");
    }
}

#[tokio::test]
async fn lookup_duplicate_rule() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    // Stessa azienda: il nome dell'azienda.
    add_contact(&state, "acme", "Anna", "Bianchi", "Acme Srl", "0611111111").await;
    add_contact(&state, "acme", "Luca", "Verdi", "Acme Srl", "0611111111").await;
    // Aziende diverse: il contatto creato per primo.
    add_contact(&state, "acme", "Carla", "Neri", "Uno", "0622222222").await;
    add_contact(&state, "acme", "Dario", "Gialli", "Due", "0622222222").await;
    // Nome con caratteri che il dialplan non deve vedere.
    add_contact(
        &state,
        "acme",
        "Mario \"JJ\" ${EXTEN}",
        "Rossi;",
        "",
        "0633333333",
    )
    .await;
    let (addr, _shutdown) = start(&state).await;
    let name = |n: &'static str| {
        let state = state.clone();
        async move {
            cnam(&state, addr, "acme", n, "", "extension:101")
                .await
                .body
        }
    };
    assert_eq!(name("0611111111").await, "Acme Srl");
    assert_eq!(name("0622222222").await, "Carla Neri");
    assert_eq!(name("0633333333").await, "Mario JJ EXTEN Rossi");
}

#[tokio::test]
async fn lookup_is_tenant_scoped() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    add_tenant(&state, "acme", TenantStatus::Active).await;
    add_tenant(&state, "beta", TenantStatus::Active).await;
    add_contact(&state, "beta", "Bruno", "Beta", "", "02 12345678").await;
    let (addr, _shutdown) = start(&state).await;
    assert_eq!(
        cnam(&state, addr, "acme", NUMBER, "", "extension:101")
            .await
            .body,
        ""
    );
    assert_eq!(
        cnam(&state, addr, "beta", NUMBER, "", "extension:101")
            .await
            .body,
        "Bruno Beta"
    );
    // `beta` ha `mai`: `acme` non ne risente e viceversa.
    set_mode(&state, "beta", CallerNameMode::Mai).await;
    add_contact(&state, "acme", "Anna", "Acme", "", "02 12345678").await;
    assert_eq!(
        cnam(&state, addr, "acme", NUMBER, "", "extension:101")
            .await
            .body,
        "Anna Acme"
    );
    assert_eq!(
        cnam(&state, addr, "beta", NUMBER, "", "extension:101")
            .await
            .body,
        ""
    );
}

#[tokio::test]
async fn suspended_tenant_and_bad_slug_are_empty() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    add_tenant(&state, "fermo", TenantStatus::Suspended).await;
    add_contact(&state, "fermo", "Mario", "Rossi", "", "02 12345678").await;
    // Contatti nel database di un tenant che non è registrato.
    add_contact(&state, "fantasma", "Mario", "Rossi", "", "02 12345678").await;
    let (addr, _shutdown) = start(&state).await;
    for slug in ["fermo", "fantasma", "ACME", "a..b", "admin"] {
        let reply = cnam(&state, addr, slug, NUMBER, "", "extension:101").await;
        assert_eq!((reply.status, reply.body.as_str()), (200, ""), "{slug}");
    }
}

#[tokio::test]
async fn lookup_times_out_server_side() {
    let state = state_with_silent_mongo().await;
    let (addr, _shutdown) = start(&state).await;
    let started = Instant::now();
    let reply = cnam(&state, addr, "acme", NUMBER, "", "extension:101").await;
    let elapsed = started.elapsed();
    assert_eq!((reply.status, reply.body.as_str()), (200, ""));
    assert!(elapsed >= LOOKUP_TIMEOUT, "{elapsed:?}");
    // Sotto il secondo di `httptimeout` della subroutine.
    assert!(elapsed < Duration::from_millis(900), "{elapsed:?}");
    assert_eq!(state.contacts_lookup.errors.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn lookup_never_fails_the_call() {
    // MongoDB irraggiungibile: risposta vuota, mai un errore del server.
    let unreachable = MongoContext::connect("mongodb://127.0.0.1:1/?directConnection=true")
        .await
        .unwrap();
    let state = state_with(
        unreachable,
        None,
        watch::channel(ActiveCalls::Unavailable).1,
    );
    let (addr, _shutdown) = start(&state).await;
    let key = state.contacts_lookup.key.clone();
    let cases: Vec<(String, Option<&str>, u16)> = vec![
        // MongoDB fermo.
        (
            format!("/cnam/acme?n={}&c=&d=extension%3A101", encode(NUMBER)),
            Some(key.as_str()),
            200,
        ),
        // Query malformata, parametri mancanti, numero senza cifre.
        (
            "/cnam/acme?n=%ZZ&c=%&d=".to_string(),
            Some(key.as_str()),
            200,
        ),
        ("/cnam/acme".to_string(), Some(key.as_str()), 200),
        ("/cnam/acme?n=abc".to_string(), Some(key.as_str()), 200),
        (
            format!("/cnam/acme?n={}", "9".repeat(5000)),
            Some(key.as_str()),
            200,
        ),
        // Chiave sbagliata.
        ("/cnam/acme?n=1".to_string(), Some("x"), 403),
        // Percorso sconosciuto.
        ("/altro".to_string(), Some(key.as_str()), 404),
        ("/cnam/".to_string(), Some(key.as_str()), 404),
    ];
    for (path, key, status) in cases {
        let reply = get(addr, &path, key).await;
        assert_eq!((reply.status, reply.body.as_str()), (status, ""), "{path}");
    }
    // Un `POST` non è una ricerca.
    let response = reqwest::Client::new()
        .post(format!("http://{addr}/cnam/acme?n=1"))
        .header(KEY_HEADER, &key)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 405);
    assert_eq!(response.text().await.unwrap(), "");
}

type Writes = Arc<Mutex<Vec<(String, String)>>>;

/// ARI finto: registra ogni `POST /ari/asterisk/variable` (nome e valore).
async fn fake_ari() -> (String, Writes) {
    let writes: Writes = Arc::default();
    let recorded = writes.clone();
    let app = Router::new().route(
        "/ari/asterisk/variable",
        axum::routing::post(
            move |axum::extract::Query(query): axum::extract::Query<
                std::collections::HashMap<String, String>,
            >| {
                let recorded = recorded.clone();
                async move {
                    recorded.lock().unwrap().push((
                        query.get("variable").cloned().unwrap_or_default(),
                        query.get("value").cloned().unwrap_or_default(),
                    ));
                    axum::http::StatusCode::NO_CONTENT
                }
            },
        ),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}/ari"), writes)
}

async fn wait_for_writes(writes: &Writes, count: usize) -> Vec<(String, String)> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let current = writes.lock().unwrap().clone();
        if current.len() >= count {
            return current;
        }
        assert!(Instant::now() < deadline, "scritture: {current:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn globals_written_on_start_and_reconnect() {
    let (url, writes) = fake_ari().await;
    let (calls_tx, calls_rx) = watch::channel(ActiveCalls::Unavailable);
    let mongo = MongoContext::connect("mongodb://127.0.0.1:1/")
        .await
        .unwrap();
    let state = state_with(mongo, Some(AriClient::new(url, "u", "p")), calls_rx);
    let (addr, _shutdown) = start(&state).await;
    let key = state.contacts_lookup.key.clone();
    let expected = vec![
        ("YGG_LOOKUP_KEY".to_string(), key.clone()),
        (
            "YGG_LOOKUP".to_string(),
            format!("http://127.0.0.1:{}", addr.port()),
        ),
    ];

    // All'avvio: prima la chiave, poi l'indirizzo, senza barra finale.
    assert_eq!(wait_for_writes(&writes, 2).await, expected);
    assert!(!expected[1].1.ends_with('/'));

    // Connessione di ARI: di nuovo, nello stesso ordine.
    calls_tx.send_replace(ActiveCalls::Known(Vec::new()));
    let all = wait_for_writes(&writes, 4).await;
    assert_eq!(all[2..4], expected[..]);
    // Un cambio delle chiamate a connessione aperta non riscrive nulla.
    calls_tx.send_replace(ActiveCalls::Known(Vec::new()));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(writes.lock().unwrap().len(), 4);
    // Caduta e nuova connessione.
    calls_tx.send_replace(ActiveCalls::Unavailable);
    tokio::time::sleep(Duration::from_millis(50)).await;
    calls_tx.send_replace(ActiveCalls::Known(Vec::new()));
    let all = wait_for_writes(&writes, 6).await;
    assert_eq!(all[4..6], expected[..]);
}

#[tokio::test]
async fn stats_count_hits_misses_refused() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme(&state).await;
    let (addr, _shutdown) = start(&state).await;
    let stats = &state.contacts_lookup;
    assert!(stats.last_hit.lock().unwrap().is_none());

    assert_eq!(
        cnam(&state, addr, "acme", NUMBER, "", "extension:101")
            .await
            .body,
        "Mario Rossi"
    );
    assert_eq!(
        cnam(&state, addr, "acme", "0299999999", "", "extension:101")
            .await
            .body,
        ""
    );
    assert_eq!(
        cnam(&state, addr, "acme", "0299999998", "", "extension:101")
            .await
            .body,
        ""
    );
    assert_eq!(get(addr, "/cnam/acme?n=1", None).await.status, 403);

    assert_eq!(stats.hits.load(Ordering::Relaxed), 1);
    assert_eq!(stats.misses.load(Ordering::Relaxed), 2);
    assert_eq!(stats.refused.load(Ordering::Relaxed), 1);
    assert_eq!(stats.errors.load(Ordering::Relaxed), 0);
    assert!(stats.last_hit.lock().unwrap().is_some());
}

/// Log catturato in memoria.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Captured;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn logs_never_carry_number_name_or_key() {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(captured.clone())
        .with_max_level(tracing::Level::TRACE)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let mongo = common::start().await;
    // ARI che rifiuta: anche gli errori delle globali finiscono nel log.
    let ctx = MongoContext::connect(&mongo.uri).await.unwrap();
    let state = state_with(
        ctx,
        Some(AriClient::new("http://127.0.0.1:1/ari", "u", "p")),
        watch::channel(ActiveCalls::Unavailable).1,
    );
    acme(&state).await;
    let (addr, _shutdown) = start(&state).await;
    let key = state.contacts_lookup.key.clone();
    cnam(
        &state,
        addr,
        "acme",
        NUMBER,
        "Provider Nome",
        "extension:101",
    )
    .await;
    cnam(
        &state,
        addr,
        "acme",
        "0299999999",
        "Provider Nome",
        "extension:101",
    )
    .await;
    cnam(&state, addr, "acme", NUMBER, "Provider Nome", "malformata").await;
    get(
        addr,
        &format!("/cnam/acme?n=0212345678&key={key}"),
        Some("sbagliata"),
    )
    .await;
    // Lo stesso con MongoDB muto (errore e tempo scaduto).
    let silent = state_with_silent_mongo().await;
    let (silent_addr, _silent_shutdown) = start(&silent).await;
    cnam(
        &silent,
        silent_addr,
        "acme",
        NUMBER,
        "Provider Nome",
        "extension:101",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let text = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    for secret in [
        "Mario",
        "Rossi",
        "12345678",
        "99999999",
        "Provider Nome",
        key.as_str(),
        silent.contacts_lookup.key.as_str(),
    ] {
        assert!(!text.contains(secret), "{secret} nel log:\n{text}");
    }
}

// --- Contatti personali (Fase 3, pezzo 7, Task 4, spec §7.1, §7.2, §7.5) ---

/// Interno `extension` di `acme` (documento minimo).
async fn add_extension(state: &AppState, extension: &str) {
    tenant_db(state, "acme")
        .collection::<mongodb::bson::Document>("extensions")
        .insert_one(mongodb::bson::doc! { "_id": extension, "display_name": "Interno" })
        .await
        .unwrap();
}

/// Utente `user_id` di `acme` legato all'interno `extension`.
async fn link(state: &AppState, extension: &str, user_id: &str) {
    let db = tenant_db(state, "acme");
    add_extension(state, extension).await;
    db.collection::<mongodb::bson::Document>("users")
        .insert_one(mongodb::bson::doc! { "_id": user_id, "username": user_id })
        .await
        .unwrap();
    link_user(&db, extension, Some(user_id)).await.unwrap();
}

/// Contatto personale di `owner` in `acme`; restituisce l'id.
async fn add_personal(
    state: &AppState,
    owner: &str,
    first: &str,
    last: &str,
    number: &str,
) -> String {
    let fields = ContactFields {
        first_name: first.to_string(),
        last_name: last.to_string(),
        numbers: vec![ContactNumber {
            r#type: NumberType::Cellulare,
            number: number.to_string(),
        }],
        ..ContactFields::default()
    };
    ContactStore::personal(&tenant_db(state, "acme"), owner)
        .create(fields, owner, "IT")
        .await
        .unwrap()
        .id
        .to_hex()
}

/// `acme` con `Mario Rossi` condiviso, l'interno 101 legato a `u101` con
/// `Zia Pina` allo stesso numero e `Solo Mio` a un numero solo personale.
async fn acme_personal(state: &AppState) {
    acme(state).await;
    link(state, "101", "u101").await;
    add_personal(state, "u101", "Zia", "Pina", "02 12345678").await;
    add_personal(state, "u101", "Solo", "Mio", "06 5555555").await;
}

async fn name_for(state: &AppState, addr: SocketAddr, n: &str, c: &str, d: &str) -> String {
    cnam(state, addr, "acme", n, c, d).await.body
}

#[tokio::test]
async fn personal_before_shared_before_provider() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme_personal(&state).await;
    add_extension(&state, "100").await;
    let (addr, _shutdown) = start(&state).await;
    // Personale prima della condivisa.
    assert_eq!(
        name_for(&state, addr, NUMBER, "Provider", "extension:101").await,
        "Zia Pina"
    );
    assert_eq!(
        name_for(&state, addr, "065555555", "", "extension:101").await,
        "Solo Mio"
    );
    // Altro interno: la condivisa.
    assert_eq!(
        name_for(&state, addr, NUMBER, "Provider", "extension:100").await,
        "Mario Rossi"
    );
    // Nessuno dei due: il provider (risposta vuota).
    assert_eq!(
        name_for(&state, addr, "0299999999", "Provider", "extension:101").await,
        ""
    );
}

#[tokio::test]
async fn personal_only_for_extension_destination() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme_personal(&state).await;
    let (addr, _shutdown) = start(&state).await;
    for d in [
        "ring_group:101",
        "queue:101",
        "ivr:101",
        "voicemail:101",
        "",
    ] {
        assert_eq!(
            name_for(&state, addr, NUMBER, "", d).await,
            "Mario Rossi",
            "{d}"
        );
        assert_eq!(name_for(&state, addr, "065555555", "", d).await, "", "{d}");
    }
}

#[tokio::test]
async fn personal_choice_off_uses_shared() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme_personal(&state).await;
    save_personal_settings(
        &tenant_db(&state, "acme"),
        "u101",
        &PersonalSettings {
            caller_name: false,
            phone_directory: false,
        },
    )
    .await
    .unwrap();
    let (addr, _shutdown) = start(&state).await;
    assert_eq!(
        name_for(&state, addr, NUMBER, "", "extension:101").await,
        "Mario Rossi"
    );
    assert_eq!(
        name_for(&state, addr, "065555555", "", "extension:101").await,
        ""
    );
    // Di nuovo attiva.
    save_personal_settings(
        &tenant_db(&state, "acme"),
        "u101",
        &PersonalSettings {
            caller_name: true,
            phone_directory: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        name_for(&state, addr, NUMBER, "", "extension:101").await,
        "Zia Pina"
    );
}

#[tokio::test]
async fn orphan_link_gives_no_personal_name() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme_personal(&state).await;
    // L'utente sparisce fra due pulizie: il legame resta, il nome no.
    tenant_db(&state, "acme")
        .collection::<mongodb::bson::Document>("users")
        .delete_one(mongodb::bson::doc! { "_id": "u101" })
        .await
        .unwrap();
    let (addr, _shutdown) = start(&state).await;
    assert_eq!(
        name_for(&state, addr, NUMBER, "", "extension:101").await,
        "Mario Rossi"
    );
    assert_eq!(
        name_for(&state, addr, "065555555", "", "extension:101").await,
        ""
    );
}

#[tokio::test]
async fn unlinked_extension_uses_shared() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme_personal(&state).await;
    add_extension(&state, "102").await;
    let (addr, _shutdown) = start(&state).await;
    // Interno senza legame e interno inesistente.
    for d in ["extension:102", "extension:199"] {
        assert_eq!(
            name_for(&state, addr, NUMBER, "", d).await,
            "Mario Rossi",
            "{d}"
        );
        assert_eq!(name_for(&state, addr, "065555555", "", d).await, "", "{d}");
    }
    // Legame tolto.
    link_user(&tenant_db(&state, "acme"), "101", None)
        .await
        .unwrap();
    assert_eq!(
        name_for(&state, addr, NUMBER, "", "extension:101").await,
        "Mario Rossi"
    );
}

#[tokio::test]
async fn se_manca_and_mai_apply_to_personal() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme_personal(&state).await;
    let (addr, _shutdown) = start(&state).await;

    set_mode(&state, "acme", CallerNameMode::SeManca).await;
    assert_eq!(
        name_for(&state, addr, "065555555", "Provider Srl", "extension:101").await,
        ""
    );
    assert_eq!(
        name_for(&state, addr, NUMBER, "Provider Srl", "extension:101").await,
        ""
    );
    assert_eq!(
        name_for(&state, addr, "065555555", "", "extension:101").await,
        "Solo Mio"
    );
    assert_eq!(
        name_for(&state, addr, NUMBER, "anonymous", "extension:101").await,
        "Zia Pina"
    );

    set_mode(&state, "acme", CallerNameMode::Mai).await;
    assert_eq!(
        name_for(&state, addr, "065555555", "", "extension:101").await,
        ""
    );
    assert_eq!(
        name_for(&state, addr, NUMBER, "", "extension:101").await,
        ""
    );
}

#[tokio::test]
async fn personal_hits_counted() {
    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme_personal(&state).await;
    let (addr, _shutdown) = start(&state).await;
    let stats = &state.contacts_lookup;
    assert_eq!(stats.personal_hits.load(Ordering::Relaxed), 0);

    assert_eq!(
        name_for(&state, addr, NUMBER, "", "extension:101").await,
        "Zia Pina"
    );
    assert_eq!(
        name_for(&state, addr, NUMBER, "", "queue:600").await,
        "Mario Rossi"
    );
    assert_eq!(
        name_for(&state, addr, "0299999999", "", "extension:101").await,
        ""
    );

    // Un nome personale è anche un `hit`.
    assert_eq!(stats.personal_hits.load(Ordering::Relaxed), 1);
    assert_eq!(stats.hits.load(Ordering::Relaxed), 2);
    assert_eq!(stats.misses.load(Ordering::Relaxed), 1);
}

/// Proxy TCP verso `target` che ritarda di `delay` ogni blocco mandato dal
/// client: un MongoDB lento.
async fn slow_proxy(target: String, delay: Duration) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let target = target.clone();
            tokio::spawn(async move {
                let Ok(server) = tokio::net::TcpStream::connect(&target).await else {
                    return;
                };
                let (mut client_read, mut client_write) = client.into_split();
                let (mut server_read, mut server_write) = server.into_split();
                let up = async move {
                    let mut buf = vec![0u8; 64 * 1024];
                    while let Ok(read) = client_read.read(&mut buf).await {
                        if read == 0 {
                            break;
                        }
                        tokio::time::sleep(delay).await;
                        if server_write.write_all(&buf[..read]).await.is_err() {
                            break;
                        }
                    }
                };
                let down = async move {
                    let _ = tokio::io::copy(&mut server_read, &mut client_write).await;
                };
                tokio::join!(up, down);
            });
        }
    });
    addr.to_string()
}

#[tokio::test]
async fn personal_lookup_within_500_ms() {
    let mongo = common::start().await;
    let fast = state(&mongo).await;
    acme_personal(&fast).await;
    // Stessi dati, letti attraverso un MongoDB che risponde con 120 ms di
    // ritardo per richiesta: il ramo personale non sfora il tempo massimo.
    let target = mongo
        .uri
        .trim_start_matches("mongodb://")
        .split(['/', '?'])
        .next()
        .unwrap()
        .to_string();
    let proxy = slow_proxy(target, Duration::from_millis(120)).await;
    let ctx = MongoContext::connect(&format!("mongodb://{proxy}/?directConnection=true"))
        .await
        .unwrap();
    let slow = state_with(ctx, None, watch::channel(ActiveCalls::Unavailable).1);
    let (addr, _shutdown) = start(&slow).await;
    for _ in 0..2 {
        let started = Instant::now();
        let reply = cnam(&slow, addr, "acme", NUMBER, "", "extension:101").await;
        let elapsed = started.elapsed();
        assert_eq!((reply.status, reply.body.as_str()), (200, ""));
        assert!(elapsed >= LOOKUP_TIMEOUT, "{elapsed:?}");
        assert!(elapsed < Duration::from_millis(900), "{elapsed:?}");
    }
    assert_eq!(slow.contacts_lookup.errors.load(Ordering::Relaxed), 2);
    assert_eq!(
        slow.contacts_lookup.personal_hits.load(Ordering::Relaxed),
        0
    );
}

#[tokio::test]
async fn logs_never_carry_personal_data() {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(captured.clone())
        .with_max_level(tracing::Level::TRACE)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let mongo = common::start().await;
    let state = state(&mongo).await;
    acme(&state).await;
    link(&state, "101", "utente-segreto").await;
    let personal = add_personal(&state, "utente-segreto", "Zia", "Pina", "06 5555555").await;
    let (addr, _shutdown) = start(&state).await;
    name_for(&state, addr, "065555555", "Provider Nome", "extension:101").await;
    name_for(&state, addr, NUMBER, "Provider Nome", "extension:101").await;
    name_for(&state, addr, "0644444444", "Provider Nome", "extension:101").await;
    // Lo stesso con il legame orfano e con la scelta spenta.
    save_personal_settings(
        &tenant_db(&state, "acme"),
        "utente-segreto",
        &PersonalSettings {
            caller_name: false,
            phone_directory: false,
        },
    )
    .await
    .unwrap();
    name_for(&state, addr, "065555555", "Provider Nome", "extension:101").await;
    tenant_db(&state, "acme")
        .collection::<mongodb::bson::Document>("users")
        .delete_one(mongodb::bson::doc! { "_id": "utente-segreto" })
        .await
        .unwrap();
    name_for(&state, addr, "065555555", "Provider Nome", "extension:101").await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let text = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    for secret in [
        "Zia",
        "Pina",
        "5555555",
        "Mario",
        "12345678",
        "44444444",
        "Provider Nome",
        "utente-segreto",
        personal.as_str(),
        state.contacts_lookup.key.as_str(),
    ] {
        assert!(!text.contains(secret), "{secret} nel log:\n{text}");
    }
}
