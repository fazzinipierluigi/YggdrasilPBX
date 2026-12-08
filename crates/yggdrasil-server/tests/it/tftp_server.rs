//! Server TFTP in sola lettura (Fase 3, pezzo 5, Task 3, spec §8): filtro
//! d'ingresso, nomi, decisione comune con l'HTTPS, trasferimenti e tetti.
//! MongoDB con testcontainers; client UDP di prova su `127.0.0.1`.

use crate::common;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use mongodb::Database;
use mongodb::bson::{DateTime, Document, doc};
use sha2::Digest;
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use yggdrasil_db::apply_pending;
use yggdrasil_server::provisioning::{plain_app, rebuild_index};
use yggdrasil_server::security::{EventRow, FirewallSnapshot};
use yggdrasil_server::tftp::proto::{Packet, encode, parse};
use yggdrasil_server::tftp::{TftpShared, run};
use yggdrasil_server::{AppState, ClientAddr, ClientScheme};
use yggdrasil_telephony::TELEPHONY_MIGRATIONS;
use yggdrasil_telephony::extension::{create_extension, find_extension, set_extension_encryption};
use yggdrasil_telephony::provisioning::custom::TemplateMode;
use yggdrasil_telephony::provisioning::file_templates::put_file_template;
use yggdrasil_telephony::provisioning::firmware_store::{insert_firmware, set_default};
use yggdrasil_telephony::provisioning::tftp::{TftpConfig, save_tftp};
use yggdrasil_telephony::provisioning::{
    FetchScheme, FirmwareEntry, Mac, PhoneInput, PlatformProvisioning, SettingsInput, Transport,
    Vendor, create_phone, find_model, find_phone, firmware_path, list_unknown, load_settings,
    peek_settings, save_platform, save_settings,
};
use yggdrasil_telephony::security::{Cidr, NetworkEntry, SecuritySettings, Zone};
use yggdrasil_telephony::sip_tls::Encryption;

const YEALINK_FILE: &str = "805ec0aa1601.cfg";
const POLY_MAC: &str = "64:16:7F:00:00:01";
const POLY_HEX: &str = "64167f000001";
const HTTP_IP: &str = "203.0.113.10";

struct Env {
    _mongo: common::TestMongo,
    fw_dir: tempfile::TempDir,
    state: AppState,
    acme: Database,
    port: u16,
    shutdown: CancellationToken,
}

fn phone(mac: &str, vendor: Vendor, model: &str, extension: Option<&str>) -> PhoneInput {
    PhoneInput {
        mac: mac.to_string(),
        vendor,
        model: model.to_string(),
        extension: extension.map(str::to_string),
        transport: Transport::Udp,
        label: None,
        extra_lines: None,
        expansion_modules: None,
        overrides: None,
    }
}

async fn state_on(uri: &str, transfers: usize) -> AppState {
    AppState {
        mongo: Arc::new(yggdrasil_db::MongoContext::connect(uri).await.unwrap()),
        key: axum_extra::extract::cookie::Key::generate(),
        shutdown: CancellationToken::new(),
        asterisk_reload: Arc::new(tokio::sync::Notify::new()),
        asterisk_status: yggdrasil_asterisk_supervisor::status_channel().1,
        active_calls: tokio::sync::watch::channel(yggdrasil_ari::ActiveCalls::Unavailable).1,
        ari: None,
        hotdesk: Default::default(),
        services: Default::default(),
        security: Default::default(),
        backup: Default::default(),
        sip_tls: Default::default(),
        provisioning: yggdrasil_server::provisioning::ProvisioningShared {
            render_binary: Some(std::path::PathBuf::from(env!("CARGO_BIN_EXE_yggdrasil"))),
            ..Default::default()
        },
        asterisk_config_dir: std::env::temp_dir(),
        asterisk_data_dir: std::env::temp_dir(),
        asterisk_control: yggdrasil_asterisk_supervisor::control_channel().0,
        contacts_lookup: Default::default(),
        tftp: Arc::new(TftpShared {
            bind_addr: "127.0.0.1".parse().unwrap(),
            retry: Duration::from_millis(200),
            transfers: Arc::new(tokio::sync::Semaphore::new(transfers)),
            ..TftpShared::default()
        }),
    }
}

/// Porta UDP libera (liberata subito).
fn free_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

async fn add_tenant(state: &AppState, slug: &str) -> Database {
    state
        .mongo
        .control()
        .collection::<Document>("tenants")
        .insert_one(doc! {
            "_id": slug,
            "display_name": slug,
            "status": "active",
            "created_at": DateTime::now(),
        })
        .await
        .unwrap();
    let db = state
        .mongo
        .tenant(&yggdrasil_db::TenantSlug::parse(slug).unwrap());
    apply_pending(&db, &TELEPHONY_MIGRATIONS).await.unwrap();
    db
}

/// acme: interno 190 con un Yealink T54W; il TFTP in ascolto su una porta
/// libera di `127.0.0.1`. `transfers`: permessi globali dei trasferimenti.
async fn env_with(transfers: usize) -> Env {
    let mongo = common::start().await;
    let mut state = state_on(&mongo.uri, transfers).await;
    let fw_dir = tempfile::tempdir().unwrap();
    state.provisioning.firmware_dir = fw_dir.path().to_path_buf();
    let acme = add_tenant(&state, "acme").await;
    create_extension(&acme, "190", "Mario Rossi", "acme")
        .await
        .unwrap();
    create_phone(
        &acme,
        &phone("80:5E:C0:AA:16:01", Vendor::Yealink, "T54W", Some("190")),
    )
    .await
    .unwrap();
    load_settings(&acme).await.unwrap();
    save_platform(
        &state.mongo.control(),
        &PlatformProvisioning {
            public_url: Some("https://pbx.example.it".to_string()),
            sip_host: Some("sip.example.it".to_string()),
            allow_plain_http: false,
        },
    )
    .await
    .unwrap();
    rebuild_index(&state).await.unwrap();
    let port = free_port();
    let shutdown = state.shutdown.clone();
    let serving = state.clone();
    tokio::spawn(async move {
        let _ = yggdrasil_server::tftp::server::serve(serving, port, shutdown).await;
    });
    wait_listening(&state).await;
    Env {
        _mongo: mongo,
        fw_dir,
        shutdown: state.shutdown.clone(),
        state,
        acme,
        port,
    }
}

async fn env() -> Env {
    env_with(64).await
}

impl Drop for Env {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

async fn wait_listening(state: &AppState) {
    for _ in 0..100 {
        if state.tftp.status().listening {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("il TFTP non ascolta");
}

async fn token(db: &Database) -> String {
    peek_settings(db).await.unwrap().unwrap().token
}

async fn password(db: &Database, number: &str) -> String {
    find_extension(db, number)
        .await
        .unwrap()
        .unwrap()
        .sip_password
}

// --- HTTPS di confronto ---

async fn https(env: &Env, path: &str) -> (StatusCode, Vec<u8>) {
    let mut request = Request::builder()
        .method(Method::GET)
        .uri(path)
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ClientAddr(HTTP_IP.parse::<IpAddr>().unwrap()));
    request.extensions_mut().insert(ClientScheme::Https);
    let app: Router = plain_app(env.state.clone());
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    (
        status,
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
}

fn prov(token: &str, file: &str) -> String {
    format!("/_prov/{token}/{file}")
}

// --- Client TFTP di prova ---

/// Esito di uno scaricamento.
#[derive(Debug)]
struct Download {
    bytes: Vec<u8>,
    /// OACK ricevuto, se c'è.
    oack: Option<Vec<(String, String)>>,
    /// Numeri di blocco ricevuti, nell'ordine.
    blocks: Vec<u16>,
}

fn rrq(name: &str, mode: &str, options: &[(&str, &str)]) -> Vec<u8> {
    encode(&Packet::Rrq {
        name: name.to_string(),
        mode: mode.to_string(),
        options: options
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    })
}

async fn client_from(ip: &str) -> UdpSocket {
    UdpSocket::bind(format!("{ip}:0")).await.unwrap()
}

async fn recv(socket: &UdpSocket, wait: Duration) -> Option<(Packet, SocketAddr)> {
    let mut buf = vec![0u8; 70_000];
    match tokio::time::timeout(wait, socket.recv_from(&mut buf)).await {
        Ok(Ok((n, from))) => Some((parse(&buf[..n]).unwrap(), from)),
        _ => None,
    }
}

const WAIT: Duration = Duration::from_secs(5);

/// Client completo: manda il RRQ, risponde all'OACK con ACK 0 e a ogni
/// DATA con il suo ACK, fino al blocco corto. `Err((codice, messaggio))`
/// su un ERROR.
async fn download_with(
    env: &Env,
    socket: &UdpSocket,
    name: &str,
    mode: &str,
    options: &[(&str, &str)],
) -> Result<Download, (u16, String)> {
    let server: SocketAddr = format!("127.0.0.1:{}", env.port).parse().unwrap();
    socket
        .send_to(&rrq(name, mode, options), server)
        .await
        .unwrap();
    let mut out = Download {
        bytes: Vec::new(),
        oack: None,
        blocks: Vec::new(),
    };
    let mut tid: Option<SocketAddr> = None;
    let mut blksize = 512;
    loop {
        let Some((packet, from)) = recv(socket, WAIT).await else {
            panic!("nessuna risposta del server a {name}");
        };
        let peer = *tid.get_or_insert(from);
        assert_eq!(from, peer, "il TID del server è cambiato");
        match packet {
            Packet::Oack { options } => {
                if let Some((_, value)) = options.iter().find(|(k, _)| k == "blksize") {
                    blksize = value.parse().unwrap();
                }
                out.oack = Some(options);
                socket
                    .send_to(&encode(&Packet::Ack { block: 0 }), peer)
                    .await
                    .unwrap();
            }
            Packet::Data { block, bytes } => {
                let last = bytes.len() < blksize;
                out.bytes.extend_from_slice(&bytes);
                out.blocks.push(block);
                socket
                    .send_to(&encode(&Packet::Ack { block }), peer)
                    .await
                    .unwrap();
                if last {
                    return Ok(out);
                }
            }
            Packet::Error { code, message } => return Err((code, message)),
            other => panic!("pacchetto inatteso: {other:?}"),
        }
    }
}

async fn download(env: &Env, name: &str) -> Result<Download, (u16, String)> {
    let socket = client_from("127.0.0.1").await;
    download_with(env, &socket, name, "octet", &[]).await
}

fn name(token: &str, file: &str) -> String {
    format!("{token}/{file}")
}

/// Il primo pacchetto di risposta a un RRQ, senza rispondere.
async fn first_reply(env: &Env, socket: &UdpSocket, request: &[u8]) -> Option<Packet> {
    let server: SocketAddr = format!("127.0.0.1:{}", env.port).parse().unwrap();
    socket.send_to(request, server).await.unwrap();
    recv(socket, Duration::from_millis(800))
        .await
        .map(|(packet, _)| packet)
}

fn assert_error(result: Result<Download, (u16, String)>, code: u16, message: &str) {
    match result {
        Err((got_code, got_message)) => {
            assert_eq!((got_code, got_message.as_str()), (code, message));
        }
        Ok(download) => panic!(
            "atteso ERROR {code}, scaricati {} byte",
            download.bytes.len()
        ),
    }
}

// --- Eventi e log ---

fn prov_events(state: &AppState) -> Vec<EventRow> {
    state
        .security
        .recent_events()
        .into_iter()
        .filter(|event| event.source == "provisioning")
        .collect()
}

async fn wait_events(state: &AppState, count: usize) -> Vec<EventRow> {
    for _ in 0..100 {
        let events = prov_events(state);
        if events.len() >= count {
            return events;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    prov_events(state)
}

async fn assert_no_events(state: &AppState) {
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(prov_events(state), Vec::new());
}

fn trust(state: &AppState, cidr: &str, trunks: &[IpAddr]) {
    let settings = SecuritySettings {
        networks: vec![NetworkEntry {
            network: Cidr::parse(cidr).unwrap(),
            zone: Zone::Trusted,
            note: None,
        }],
        ..SecuritySettings::default()
    };
    state
        .security
        .replace(FirewallSnapshot::build(&settings, &[], trunks));
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Sottoscrittore globale del binario (vedi `provisioning_http.rs`).
fn capture() -> Capture {
    static CAPTURE: std::sync::OnceLock<Capture> = std::sync::OnceLock::new();
    CAPTURE
        .get_or_init(|| {
            let capture = Capture::default();
            let writer = capture.clone();
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish();
            tracing::subscriber::set_global_default(subscriber).unwrap();
            capture
        })
        .clone()
}

// --- Prove ---

/// IP locale non di loopback, se la macchina ne ha uno (rotta verso fuori).
fn local_non_loopback() -> Option<IpAddr> {
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    probe.connect("192.0.2.1:9").ok()?;
    let ip = probe.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// Review Focus 1: da un IP non fidato, host di trunk compreso, non esce
/// nemmeno un byte e il contatore sale.
#[tokio::test]
async fn untrusted_gets_no_reply() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let request = rrq(&name(&tok, YEALINK_FILE), "octet", &[]);
    // La decisione di ammissione, per IP qualsiasi.
    for ip in ["203.0.113.10", "192.0.2.77"] {
        assert!(!yggdrasil_server::tftp::server::is_trusted(
            &env.state,
            ip.parse().unwrap()
        ));
    }
    assert!(yggdrasil_server::tftp::server::is_trusted(
        &env.state,
        "127.0.0.1".parse().unwrap()
    ));
    let Some(ip) = local_non_loopback() else {
        eprintln!("nessun IP non di loopback: provo solo la decisione di ammissione");
        return;
    };
    let socket = UdpSocket::bind(SocketAddr::new(ip, 0)).await.unwrap();
    let server: SocketAddr = format!("127.0.0.1:{}", env.port).parse().unwrap();
    socket.send_to(&request, server).await.unwrap();
    assert!(recv(&socket, Duration::from_millis(800)).await.is_none());
    assert_eq!(env.state.tftp.refused_untrusted.load(Ordering::Relaxed), 1);
    // Host di trunk: nemmeno per lui.
    trust(&env.state, "198.51.100.0/24", &[ip]);
    socket.send_to(&request, server).await.unwrap();
    assert!(recv(&socket, Duration::from_millis(800)).await.is_none());
    assert_eq!(env.state.tftp.refused_untrusted.load(Ordering::Relaxed), 2);
    assert_no_events(&env.state).await;
    // Dentro la zona fidata risponde.
    trust(&env.state, &format!("{ip}/32"), &[]);
    socket.send_to(&request, server).await.unwrap();
    assert!(recv(&socket, WAIT).await.is_some());
}

async fn poly_phone(env: &Env) {
    create_extension(&env.acme, "191", "Anna Bianchi", "acme")
        .await
        .unwrap();
    create_phone(
        &env.acme,
        &phone(POLY_MAC, Vendor::Poly, "VVX450", Some("191")),
    )
    .await
    .unwrap();
}

/// Review Focus 3: ogni file che l'HTTPS serve, il TFTP lo dà byte per byte,
/// con e senza `/` iniziale.
#[tokio::test]
async fn tftp_matches_https_bytes() {
    let env = env().await;
    let tok = token(&env.acme).await;
    poly_phone(&env).await;
    let files = [
        YEALINK_FILE.to_string(),
        "y000000000096.cfg".to_string(),
        format!("{POLY_HEX}.cfg"),
        format!("{POLY_HEX}-yggdrasil.cfg"),
    ];
    for file in &files {
        let (status, expected) = https(&env, &prov(&tok, file)).await;
        assert_eq!(status, StatusCode::OK, "{file}");
        for path in [name(&tok, file), format!("/{}", name(&tok, file))] {
            let got = download(&env, &path).await.unwrap();
            assert_eq!(got.bytes, expected, "{path}");
            assert!(got.oack.is_none());
        }
    }
    // Il file personalizzato.
    put_file_template(
        &env.acme,
        find_model(Vendor::Yealink, "T54W").unwrap(),
        TemplateMode::Extra,
        "features.personalizzato = 1\n",
        "admin",
        DateTime::now(),
    )
    .await
    .unwrap();
    let (_, expected) = https(&env, &prov(&tok, YEALINK_FILE)).await;
    assert!(String::from_utf8_lossy(&expected).contains("features.personalizzato = 1"));
    let got = download(&env, &name(&tok, YEALINK_FILE)).await.unwrap();
    assert_eq!(got.bytes, expected);
    // `netascii` come `octet`, `OCTET` in maiuscole, opzioni di curl.
    let socket = client_from("127.0.0.1").await;
    let got = download_with(&env, &socket, &name(&tok, YEALINK_FILE), "netascii", &[])
        .await
        .unwrap();
    assert_eq!(got.bytes, expected);
    let got = download_with(
        &env,
        &socket,
        &name(&tok, YEALINK_FILE),
        "octet",
        &[("tsize", "0"), ("blksize", "1024"), ("timeout", "3")],
    )
    .await
    .unwrap();
    assert_eq!(got.bytes, expected);
    let oack = got.oack.unwrap();
    assert_eq!(
        oack,
        vec![
            ("tsize".to_string(), expected.len().to_string()),
            ("blksize".to_string(), "1024".to_string()),
            ("timeout".to_string(), "3".to_string()),
        ]
    );
    // Busybox: solo `tsize`, blocchi da 512.
    let got = download_with(
        &env,
        &socket,
        &name(&tok, YEALINK_FILE),
        "octet",
        &[("tsize", "0")],
    )
    .await
    .unwrap();
    assert_eq!(got.oack.unwrap().len(), 1);
    assert_eq!(got.bytes, expected);
}

#[tokio::test]
async fn unsupported_mode_is_error_0() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let socket = client_from("127.0.0.1").await;
    assert_error(
        download_with(&env, &socket, &name(&tok, YEALINK_FILE), "mail", &[]).await,
        0,
        "Unsupported mode",
    );
}

#[tokio::test]
async fn unknown_token_is_error_1_with_event() {
    let env = env().await;
    assert_error(
        download(&env, &name(&"B".repeat(32), YEALINK_FILE)).await,
        1,
        "File not found",
    );
    assert_eq!(wait_events(&env.state, 1).await.len(), 1);
    // Token malformato: l'evento del pezzo 1.
    assert_error(
        download(&env, &name("corto", YEALINK_FILE)).await,
        1,
        "File not found",
    );
    assert_eq!(wait_events(&env.state, 2).await.len(), 2);
}

#[tokio::test]
async fn unknown_name_is_error_1_without_event() {
    let env = env().await;
    let tok = token(&env.acme).await;
    for path in [
        name(&tok, "805ec0aa1601.boot"),
        name(&tok, "y000000000096.boot"),
        name(&tok, "nessuno.txt"),
        // Forme che non sono né `tok/file` né il Snom con directory.
        YEALINK_FILE.to_string(),
        format!("{tok}/../{YEALINK_FILE}"),
        format!("{tok}/a/{YEALINK_FILE}"),
    ] {
        assert_error(download(&env, &path).await, 1, "File not found");
    }
    assert_no_events(&env.state).await;
}

#[tokio::test]
async fn snom_firmware_path_with_directory() {
    let env = env().await;
    let tok = token(&env.acme).await;
    create_phone(
        &env.acme,
        &phone("00:04:13:AA:BB:CC", Vendor::Snom, "D785", None),
    )
    .await
    .unwrap();
    // Senza firmware effettivo: ERROR 1.
    assert_error(
        download(&env, &name(&tok, "snomD785-firmware.htm")).await,
        1,
        "File not found",
    );
    let content = firmware_bytes(2000, 3);
    let entry = add_firmware(&env, Vendor::Snom, &["D785"], "10.1.73.16", &content).await;
    let (status, expected) = https(&env, &prov(&tok, "snomD785-firmware.htm")).await;
    assert_eq!(status, StatusCode::OK);
    let flat = download(&env, &name(&tok, "snomD785-firmware.htm"))
        .await
        .unwrap();
    assert_eq!(flat.bytes, expected);
    let nested = download(&env, &format!("{tok}/snomD785/snomD785-firmware.htm"))
        .await
        .unwrap();
    assert_eq!(nested.bytes, expected);
    // Tipo diverso nei due segmenti: no.
    assert_error(
        download(&env, &format!("{tok}/snomD735/snomD785-firmware.htm")).await,
        1,
        "File not found",
    );
    // Il firmware vero, anche dalla forma con il `/` iniziale.
    let got = download(
        &env,
        &format!("/{tok}/fw-{}-{}", entry.short_id, entry.file_name),
    )
    .await
    .unwrap();
    assert_eq!(sha256_hex(&got.bytes), entry.sha256);
}

#[tokio::test]
async fn unknown_mac_is_recorded() {
    let env = env().await;
    let tok = token(&env.acme).await;
    assert_error(
        download(&env, &name(&tok, "001122334455.cfg")).await,
        1,
        "File not found",
    );
    let unknown = list_unknown(&env.acme).await.unwrap();
    assert_eq!(unknown.len(), 1);
    assert_eq!(unknown[0].mac, Mac::parse("001122334455").unwrap());
    assert_eq!(unknown[0].ip, "127.0.0.1");
    assert_eq!(unknown[0].file, "001122334455.cfg");
    assert_eq!(unknown[0].user_agent, "");
    assert_no_events(&env.state).await;
}

/// Review Focus 2: con TLS o SRTP nessun byte del file del telefono; i file
/// comuni restano serviti.
#[tokio::test]
async fn secure_config_is_never_sent() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let control = env.state.mongo.control();
    let mut config = yggdrasil_telephony::sip_tls::load_sip_tls(&control)
        .await
        .unwrap();
    config.enabled = true;
    yggdrasil_telephony::sip_tls::save_sip_tls(&control, &config)
        .await
        .unwrap();
    let mac = Mac::parse("805ec0aa1601").unwrap();
    for encryption in [Encryption::Obbligatoria, Encryption::Preferita] {
        assert!(
            set_extension_encryption(&env.acme, "190", Some(encryption), true)
                .await
                .unwrap()
        );
        assert_error(
            download(&env, &name(&tok, YEALINK_FILE)).await,
            2,
            "Access violation",
        );
        let saved = find_phone(&env.acme, &mac).await.unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(saved.last_refused.unwrap().reason).unwrap(),
            "secure_config_over_tftp"
        );
        assert!(saved.last_fetch.is_none());
        assert!(!saved.secure_provisioned);
        assert!(
            download(&env, &name(&tok, "y000000000096.cfg"))
                .await
                .is_ok()
        );
    }
    assert_no_events(&env.state).await;
}

#[tokio::test]
async fn wrq_is_access_violation_and_writes_nothing() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let socket = client_from("127.0.0.1").await;
    let wrq = encode(&Packet::Wrq {
        name: name(&tok, "x.cfg"),
        mode: "octet".into(),
        options: Vec::new(),
    });
    assert_eq!(
        first_reply(&env, &socket, &wrq).await,
        Some(Packet::error(2, "Access violation"))
    );
    assert!(prov_events(&env.state).is_empty());
    assert!(list_unknown(&env.acme).await.unwrap().is_empty());
}

#[tokio::test]
async fn wrong_tid_gets_error_5() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let socket = client_from("127.0.0.1").await;
    let server: SocketAddr = format!("127.0.0.1:{}", env.port).parse().unwrap();
    // Con blocchi da 8 byte il trasferimento resta aperto.
    socket
        .send_to(
            &rrq(&name(&tok, YEALINK_FILE), "octet", &[("blksize", "8")]),
            server,
        )
        .await
        .unwrap();
    let (Packet::Oack { .. }, tid) = recv(&socket, WAIT).await.unwrap() else {
        panic!("atteso OACK");
    };
    // Un estraneo scrive al TID del server.
    let stranger = client_from("127.0.0.1").await;
    stranger
        .send_to(&encode(&Packet::Ack { block: 0 }), tid)
        .await
        .unwrap();
    assert_eq!(
        recv(&stranger, WAIT).await.unwrap().0,
        Packet::error(5, "Unknown transfer ID")
    );
    // Il trasferimento vero prosegue.
    socket
        .send_to(&encode(&Packet::Ack { block: 0 }), tid)
        .await
        .unwrap();
    assert!(matches!(
        recv(&socket, WAIT).await.unwrap().0,
        Packet::Data { block: 1, .. }
    ));
}

/// M2: da un IP non fidato il socket del trasferimento resta muto.
#[tokio::test]
async fn untrusted_stranger_on_transfer_socket_gets_no_reply() {
    let env = env().await;
    let Some(ip) = local_non_loopback() else {
        eprintln!("nessun IP non di loopback: prova saltata");
        return;
    };
    let tok = token(&env.acme).await;
    let socket = client_from("127.0.0.1").await;
    let server: SocketAddr = format!("127.0.0.1:{}", env.port).parse().unwrap();
    socket
        .send_to(
            &rrq(&name(&tok, YEALINK_FILE), "octet", &[("blksize", "8")]),
            server,
        )
        .await
        .unwrap();
    let (Packet::Oack { .. }, tid) = recv(&socket, WAIT).await.unwrap() else {
        panic!("atteso OACK");
    };
    let stranger = UdpSocket::bind(SocketAddr::new(ip, 0)).await.unwrap();
    let before = env.state.tftp.refused_untrusted.load(Ordering::Relaxed);
    stranger
        .send_to(&encode(&Packet::Ack { block: 0 }), tid)
        .await
        .unwrap();
    assert!(recv(&stranger, Duration::from_millis(800)).await.is_none());
    assert_eq!(
        env.state.tftp.refused_untrusted.load(Ordering::Relaxed),
        before + 1
    );
    // Il trasferimento vero prosegue.
    socket
        .send_to(&encode(&Packet::Ack { block: 0 }), tid)
        .await
        .unwrap();
    assert!(matches!(
        recv(&socket, WAIT).await.unwrap().0,
        Packet::Data { block: 1, .. }
    ));
}

fn sha256_hex(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn firmware_bytes(size: usize, seed: u8) -> Vec<u8> {
    (0..size)
        .map(|i| (i as u32).wrapping_mul(2_654_435_761).to_be_bytes()[0] ^ seed)
        .collect()
}

async fn add_firmware(
    env: &Env,
    vendor: Vendor,
    models: &[&str],
    version: &str,
    content: &[u8],
) -> FirmwareEntry {
    let sha256 = sha256_hex(content);
    let entry = FirmwareEntry {
        short_id: sha256[..16].to_string(),
        sha256: sha256.clone(),
        vendor,
        models: models.iter().map(|m| m.to_string()).collect(),
        version: version.to_string(),
        file_name: format!("{}-{version}.rom", models[0]),
        size: content.len() as u64,
        uploaded_at: DateTime::now(),
        uploaded_by: "root".to_string(),
        note: None,
    };
    let control = env.state.mongo.control();
    insert_firmware(&control, &entry).await.unwrap();
    std::fs::write(firmware_path(env.fw_dir.path(), &sha256).unwrap(), content).unwrap();
    let library = yggdrasil_telephony::provisioning::firmware_store::list_firmware(&control)
        .await
        .unwrap();
    for model in models {
        set_default(
            &control,
            find_model(vendor, model).unwrap(),
            Some(version),
            &library,
        )
        .await
        .unwrap();
    }
    entry
}

fn served(entry: &FirmwareEntry) -> String {
    format!("fw-{}-{}", entry.short_id, entry.file_name)
}

#[tokio::test]
async fn firmware_streams_with_shared_permit() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let content = firmware_bytes(40 * 1024 + 5, 7);
    let entry = add_firmware(&env, Vendor::Yealink, &["T54W"], "96.86.0.70", &content).await;
    let total = env.state.provisioning.downloads.available_permits();
    // Con la dimensione dei blocchi di 8 byte il trasferimento resta aperto:
    // il permesso condiviso è preso.
    let socket = client_from("127.0.0.1").await;
    let path = name(&tok, &served(&entry));
    let first = first_reply(
        &env,
        &socket,
        &rrq(&path, "octet", &[("blksize", "8"), ("tsize", "0")]),
    )
    .await;
    assert_eq!(
        first,
        Some(Packet::Oack {
            options: vec![
                ("blksize".into(), "8".into()),
                ("tsize".into(), content.len().to_string())
            ]
        })
    );
    assert_eq!(
        env.state.provisioning.downloads.available_permits(),
        total - 1
    );
    // Tutti i permessi occupati: ERROR 0.
    let held = env
        .state
        .provisioning
        .downloads
        .clone()
        .acquire_many_owned(total as u32 - 1)
        .await
        .unwrap();
    assert_error(download(&env, &path).await, 0, "Server busy, retry");
    drop(held);
    // Lo scaricamento intero è identico e rilascia il permesso.
    let got = download(&env, &path).await.unwrap();
    assert_eq!(sha256_hex(&got.bytes), entry.sha256);
    assert_eq!(got.bytes.len(), content.len());
    // Il primo, abbandonato, ritrasmette poi cade da solo; il suo permesso
    // torna a fine trasferimento: qui basta che il secondo sia tornato.
    drop(socket);
    assert_no_events(&env.state).await;
}

#[tokio::test]
async fn busy_render_is_error_0() {
    let env = env().await;
    let tok = token(&env.acme).await;
    put_file_template(
        &env.acme,
        find_model(Vendor::Yealink, "T54W").unwrap(),
        TemplateMode::Extra,
        "features.personalizzato = 1\n",
        "admin",
        DateTime::now(),
    )
    .await
    .unwrap();
    let held = env
        .state
        .provisioning
        .renders
        .clone()
        .acquire_many_owned(yggdrasil_server::provisioning::MAX_RENDERS as u32)
        .await
        .unwrap();
    assert_error(
        download(&env, &name(&tok, YEALINK_FILE)).await,
        0,
        "Server busy, retry",
    );
    let phone = find_phone(&env.acme, &Mac::parse("805ec0aa1601").unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(phone.last_fetch.is_none());
    drop(held);
    assert!(download(&env, &name(&tok, YEALINK_FILE)).await.is_ok());
}

#[tokio::test]
async fn per_ip_and_global_limits() {
    let env = env_with(6).await;
    let tok = token(&env.acme).await;
    let path = name(&tok, YEALINK_FILE);
    let held_request = rrq(&path, "octet", &[("blksize", "8")]);
    // Quattro trasferimenti aperti dallo stesso IP (nessun ACK).
    let mut open = Vec::new();
    for _ in 0..4 {
        let socket = client_from("127.0.0.1").await;
        assert!(matches!(
            first_reply(&env, &socket, &held_request).await,
            Some(Packet::Oack { .. })
        ));
        open.push(socket);
    }
    // Il quinto, dallo stesso IP: occupato.
    let fifth = client_from("127.0.0.1").await;
    assert_eq!(
        first_reply(&env, &fifth, &held_request).await,
        Some(Packet::error(0, "Server busy, retry"))
    );
    // Altro IP: altri due posti globali, poi il tetto globale.
    for _ in 0..2 {
        let socket = client_from("127.0.0.2").await;
        assert!(matches!(
            first_reply(&env, &socket, &held_request).await,
            Some(Packet::Oack { .. })
        ));
        open.push(socket);
    }
    let seventh = client_from("127.0.0.2").await;
    assert_eq!(
        first_reply(&env, &seventh, &held_request).await,
        Some(Packet::error(0, "Server busy, retry"))
    );
    // Chiusa la rete di uno, un posto torna dopo che il suo trasferimento
    // finisce: qui basta l'ERROR dal client, che libera il trasferimento.
    let victim = open.pop().unwrap();
    victim
        .send_to(
            &encode(&Packet::error(8, "no")),
            // Il TID: l'ultimo mittente.
            {
                let (_, tid) = recv(&victim, Duration::from_millis(3000)).await.unwrap();
                tid
            },
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let again = client_from("127.0.0.2").await;
    assert!(matches!(
        first_reply(&env, &again, &held_request).await,
        Some(Packet::Oack { .. })
    ));
}

#[tokio::test]
async fn tenant_networks_apply() {
    let env = env().await;
    let tok = token(&env.acme).await;
    save_settings(
        &env.acme,
        &SettingsInput {
            sip_host: None,
            resync_min: 60,
            language: yggdrasil_telephony::provisioning::ProvLanguage::It,
            networks: vec!["192.0.2.0/24".to_string()],
            timezone: None,
            time_format: None,
            ringtone: None,
        },
    )
    .await
    .unwrap();
    // 127.0.0.1 è fuori dalle reti del tenant: ERROR 1, annotato sul telefono.
    assert_error(
        download(&env, &name(&tok, YEALINK_FILE)).await,
        1,
        "File not found",
    );
    assert_error(
        download(&env, &name(&tok, "y000000000096.cfg")).await,
        1,
        "File not found",
    );
    let phone = find_phone(&env.acme, &Mac::parse("805ec0aa1601").unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(phone.last_refused.unwrap().ip, "127.0.0.1");
    assert!(phone.last_fetch.is_none());
    assert_no_events(&env.state).await;
    // Le reti del tenant comprendono il loopback: servito.
    save_settings(
        &env.acme,
        &SettingsInput {
            sip_host: None,
            resync_min: 60,
            language: yggdrasil_telephony::provisioning::ProvLanguage::It,
            networks: vec!["127.0.0.0/8".to_string()],
            timezone: None,
            time_format: None,
            ringtone: None,
        },
    )
    .await
    .unwrap();
    assert!(download(&env, &name(&tok, YEALINK_FILE)).await.is_ok());
}

#[tokio::test]
async fn last_fetch_written_on_final_ack() {
    let env = env().await;
    let tok = token(&env.acme).await;
    let mac = Mac::parse("805ec0aa1601").unwrap();
    let socket = client_from("127.0.0.1").await;
    let server: SocketAddr = format!("127.0.0.1:{}", env.port).parse().unwrap();
    // Blocchi da 8 byte; si risponde a tutto tranne all'ultimo.
    socket
        .send_to(
            &rrq(&name(&tok, YEALINK_FILE), "octet", &[("blksize", "512")]),
            server,
        )
        .await
        .unwrap();
    let (Packet::Oack { .. }, tid) = recv(&socket, WAIT).await.unwrap() else {
        panic!("atteso OACK");
    };
    socket
        .send_to(&encode(&Packet::Ack { block: 0 }), tid)
        .await
        .unwrap();
    loop {
        let (Packet::Data { block, bytes }, _) = recv(&socket, WAIT).await.unwrap() else {
            panic!("atteso DATA");
        };
        if bytes.len() < 512 {
            // Ultimo blocco ricevuto, non ancora confermato.
            tokio::time::sleep(Duration::from_millis(300)).await;
            let phone = find_phone(&env.acme, &mac).await.unwrap().unwrap();
            assert!(phone.last_fetch.is_none());
            socket
                .send_to(&encode(&Packet::Ack { block }), tid)
                .await
                .unwrap();
            break;
        }
        socket
            .send_to(&encode(&Packet::Ack { block }), tid)
            .await
            .unwrap();
    }
    let mut fetched = None;
    for _ in 0..60 {
        fetched = find_phone(&env.acme, &mac)
            .await
            .unwrap()
            .unwrap()
            .last_fetch;
        if fetched.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let fetched = fetched.expect("last_fetch dopo l'ultimo ACK");
    assert_eq!(fetched.scheme, FetchScheme::Tftp);
    assert_eq!(fetched.ip, "127.0.0.1");
    assert_eq!(fetched.file, YEALINK_FILE);
    assert_eq!(fetched.user_agent, "");
}

#[tokio::test]
async fn port_change_rebinds() {
    let mongo = common::start().await;
    let state = state_on(&mongo.uri, 64).await;
    let shutdown = state.shutdown.clone();
    let (first, second) = (free_port(), free_port());
    save_tftp(
        &state.mongo.control(),
        &TftpConfig {
            enabled: true,
            port: first,
            ..TftpConfig::default()
        },
    )
    .await
    .unwrap();
    let runner = tokio::spawn(run(state.clone(), shutdown.clone()));
    wait_listening(&state).await;
    assert_eq!(state.tftp.status().port, first);
    let probe = |port: u16| async move {
        let socket = client_from("127.0.0.1").await;
        let request = rrq("x/y.cfg", "octet", &[]);
        socket
            .send_to(&request, format!("127.0.0.1:{port}"))
            .await
            .unwrap();
        recv(&socket, Duration::from_millis(800)).await.is_some()
    };
    assert!(probe(first).await);
    state.tftp.config.send_replace(TftpConfig {
        enabled: true,
        port: second,
        ..TftpConfig::default()
    });
    for _ in 0..100 {
        if state.tftp.status().port == second && state.tftp.status().listening {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(probe(second).await);
    // La porta vecchia è chiusa: nessuna risposta (ICMP o silenzio).
    assert!(!probe(first).await);
    // Spento: nessun socket.
    state.tftp.config.send_replace(TftpConfig {
        enabled: false,
        port: second,
        ..TftpConfig::default()
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!state.tftp.status().listening);
    assert!(!probe(second).await);
    shutdown.cancel();
    runner.await.unwrap();
}

#[tokio::test]
async fn logs_mask_token_and_never_contain_passwords() {
    let capture = capture();
    let env = env().await;
    let tok = token(&env.acme).await;
    let secret = password(&env.acme, "190").await;
    assert!(download(&env, &name(&tok, YEALINK_FILE)).await.is_ok());
    assert_error(
        download(&env, &name(&"B".repeat(32), YEALINK_FILE)).await,
        1,
        "File not found",
    );
    assert_error(
        download(&env, &name(&tok, "nessuno.txt")).await,
        1,
        "File not found",
    );
    // Rifiuto della configurazione cifrata (log `warn`).
    let control = env.state.mongo.control();
    let mut config = yggdrasil_telephony::sip_tls::load_sip_tls(&control)
        .await
        .unwrap();
    config.enabled = true;
    yggdrasil_telephony::sip_tls::save_sip_tls(&control, &config)
        .await
        .unwrap();
    set_extension_encryption(&env.acme, "190", Some(Encryption::Obbligatoria), true)
        .await
        .unwrap();
    assert_error(
        download(&env, &name(&tok, YEALINK_FILE)).await,
        2,
        "Access violation",
    );
    wait_events(&env.state, 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let text = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    for hidden in [&tok, &secret, &"B".repeat(32)] {
        assert!(!text.contains(hidden.as_str()), "segreto nel log:\n{text}");
    }
    assert!(text.contains("***/805ec0aa1601.cfg"), "{text}");
    assert!(
        text.lines().any(|line| line.contains("WARN")
            && line.contains("acme")
            && line.contains("80:5e:c0:aa:16:01")),
        "{text}"
    );
}

// --- Directory per i telefoni (pezzo 8): mai via TFTP ---

/// Review Focus 1: nessuna directory via TFTP (ERROR 1, nessun evento,
/// nessuno sconosciuto annotato), nemmeno quella Poly sulla rotta comune;
/// in HTTPS la stessa è servita.
#[tokio::test]
async fn tftp_never_serves_directory() {
    let env = env().await;
    let tok = token(&env.acme).await;
    create_extension(&env.acme, "191", "Piero Poli", "acme")
        .await
        .unwrap();
    create_phone(
        &env.acme,
        &phone(POLY_MAC, Vendor::Poly, "VVX450", Some("191")),
    )
    .await
    .unwrap();
    env.acme
        .collection::<Document>("provisioning")
        .insert_one(doc! { "_id": "directory", "enabled": true })
        .await
        .unwrap();
    let (status, body) = https(&env, &prov(&tok, &format!("{POLY_HEX}-directory.xml"))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("Piero Poli"));
    for path in [
        name(&tok, &format!("{POLY_HEX}-directory.xml")),
        name(&tok, "001122334455-directory.xml"),
        name(&tok, "000000000000-directory.xml"),
        format!("{tok}/dir/{POLY_HEX}/directory.json"),
        format!("{tok}/dir/805ec0aa1601/yealink-interni.xml"),
    ] {
        assert_error(download(&env, &path).await, 1, "File not found");
    }
    assert_no_events(&env.state).await;
    assert!(list_unknown(&env.acme).await.unwrap().is_empty());
    let poly = find_phone(&env.acme, &Mac::parse(POLY_HEX).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(poly.last_directory.unwrap().scheme, FetchScheme::Https);
}
