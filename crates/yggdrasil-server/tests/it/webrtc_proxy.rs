//! Proxy SIP su WebSocket del telefono nel browser (Fase 4, pezzo 12a, Task
//! 5, spec §11-§12): apertura con i suoi controlli in ordine, inoltro nei due
//! versi, firma del digest con la password letta da MongoDB a ogni richiesta,
//! violazioni, limiti, presa in carico, riletture e chiusure, log senza
//! segreti. Server vero su `127.0.0.1:0`, client `tokio-tungstenite`, MongoDB
//! del pool (sotto `flock`) e un finto Asterisk: server `tokio-tungstenite` in
//! loopback che registra i frame, sfida con `401` e verifica il digest con la
//! password che conosce.

use crate::api_v1_users::cookie_of;
use crate::call_control_service::extensions;
use crate::common::{self, WS_WAIT, WsClient, ws_next};
use crate::users_service::{Fx, add_role, add_user, fixture};

use futures::{SinkExt, StreamExt};
use md5::Digest;
use mongodb::bson::{Document, doc};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use yggdrasil_acl::{Level, Module, assign_roles};
use yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION;
use yggdrasil_server::services::audit::{AUDIT_COLLECTION, AuditEntry};
use yggdrasil_server::{ClientInfoConfig, client_addr_layer};
use yggdrasil_telephony::contacts::link_user;
use yggdrasil_telephony::extension::{EXTENSIONS_COLLECTION, find_extension, set_webrtc};
use yggdrasil_telephony::security::Cidr;

const SIP: &str = "/acme/cti/sip";
const OWN: &str = "acme-166.web";
/// Password del browser: JsSIP ha un segnaposto fisso (spec §12).
const PLACEHOLDER: &str = "-";
/// Sfida del finto Asterisk, come quella vera (Task 1): MD5, `qop`, `opaque`.
const NONCE: &str = "1734-nonce-segreto";
const OPAQUE: &str = "opaco-42";

// ------------------------------------------------------- finto Asterisk ----

/// Un finto Asterisk: accetta WebSocket col sottoprotocollo `sip`, registra
/// i frame di testo, sfida `REGISTER` e `INVITE` senza credenziali e
/// verifica il digest con la password che conosce.
struct FakeAsterisk {
    addr: SocketAddr,
    /// Password vera del dispositivo, per la verifica.
    password: Arc<Mutex<String>>,
    /// Frame di testo ricevuti dal proxy, in ordine.
    frames: Arc<Mutex<Vec<String>>>,
    /// Esito della verifica di ogni richiesta con `Authorization`.
    verified: Arc<Mutex<Vec<bool>>>,
    /// Sottoprotocolli chiesti dal proxy a ogni apertura.
    protocols: Arc<Mutex<Vec<String>>>,
    /// Aperture e chiusure delle connessioni.
    opened: Arc<Mutex<usize>>,
    closed: Arc<Mutex<usize>>,
    /// Frame da mandare al proxy, per connessione (l'ultima è la più
    /// recente).
    push: Arc<Mutex<Vec<mpsc::UnboundedSender<Message>>>>,
}

impl FakeAsterisk {
    async fn start(password: &str) -> FakeAsterisk {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fake = FakeAsterisk {
            addr: listener.local_addr().unwrap(),
            password: Arc::new(Mutex::new(password.to_string())),
            frames: Default::default(),
            verified: Default::default(),
            protocols: Default::default(),
            opened: Default::default(),
            closed: Default::default(),
            push: Default::default(),
        };
        let (password, frames, verified, protocols, opened, closed, push) = (
            fake.password.clone(),
            fake.frames.clone(),
            fake.verified.clone(),
            fake.protocols.clone(),
            fake.opened.clone(),
            fake.closed.clone(),
            fake.push.clone(),
        );
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let protocols = protocols.clone();
                // La firma del callback è quella di `tungstenite`.
                #[allow(clippy::result_large_err)]
                let callback = move |request: &Request, mut response: Response| {
                    let asked = request
                        .headers()
                        .get("sec-websocket-protocol")
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    protocols.lock().unwrap().push(asked);
                    response
                        .headers_mut()
                        .insert("sec-websocket-protocol", "sip".parse().unwrap());
                    Ok(response)
                };
                let Ok(ws) = tokio_tungstenite::accept_hdr_async(stream, callback).await else {
                    continue;
                };
                *opened.lock().unwrap() += 1;
                let (tx, mut rx) = mpsc::unbounded_channel();
                push.lock().unwrap().push(tx);
                let (password, frames, verified, closed) = (
                    password.clone(),
                    frames.clone(),
                    verified.clone(),
                    closed.clone(),
                );
                tokio::spawn(async move {
                    let (mut sink, mut stream) = ws.split();
                    loop {
                        tokio::select! {
                            outgoing = rx.recv() => match outgoing {
                                Some(message) => {
                                    let close = matches!(message, Message::Close(_));
                                    if sink.send(message).await.is_err() || close {
                                        break;
                                    }
                                }
                                None => break,
                            },
                            incoming = stream.next() => match incoming {
                                Some(Ok(Message::Text(text))) => {
                                    let text = text.to_string();
                                    frames.lock().unwrap().push(text.clone());
                                    let password = password.lock().unwrap().clone();
                                    if let Some((reply, ok)) = answer(&text, &password) {
                                        if let Some(ok) = ok {
                                            verified.lock().unwrap().push(ok);
                                        }
                                        if sink.send(Message::text(reply)).await.is_err() {
                                            break;
                                        }
                                    }
                                }
                                Some(Ok(_)) => {}
                                _ => break,
                            },
                        }
                    }
                    *closed.lock().unwrap() += 1;
                });
            }
        });
        fake
    }

    /// Indirizzo `http://…/ari` dell'`AriClient` del server: il proxy ne
    /// ricava `ws://…/ws`.
    fn ari(&self) -> yggdrasil_ari::AriClient {
        yggdrasil_ari::AriClient::new(format!("http://{}/ari", self.addr), "ari", "ari")
    }

    fn frames(&self) -> Vec<String> {
        self.frames.lock().unwrap().clone()
    }

    fn verified(&self) -> Vec<bool> {
        self.verified.lock().unwrap().clone()
    }

    fn set_password(&self, password: &str) {
        *self.password.lock().unwrap() = password.to_string();
    }

    /// Manda un frame al proxy sulla connessione più recente.
    fn send(&self, message: Message) {
        self.push
            .lock()
            .unwrap()
            .last()
            .expect("connessione del proxy")
            .send(message)
            .unwrap();
    }

    /// Attende che le connessioni chiuse siano `count`.
    async fn wait_closed(&self, count: usize) {
        let deadline = tokio::time::Instant::now() + WS_WAIT;
        while *self.closed.lock().unwrap() < count {
            assert!(
                tokio::time::Instant::now() < deadline,
                "la connessione verso Asterisk non si chiude"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn md5_hex(data: &str) -> String {
    md5::Md5::digest(data.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Valore del parametro `name` di un digest (fra virgolette o no).
fn param(header: &str, name: &str) -> Option<String> {
    for part in header.split(',') {
        let part = part.trim();
        let part = part.strip_prefix("Digest ").unwrap_or(part).trim();
        if let Some((key, value)) = part.split_once('=')
            && key.trim().eq_ignore_ascii_case(name)
        {
            return Some(value.trim().trim_matches('"').to_string());
        }
    }
    None
}

/// Intestazione `name` (forma lunga) di un messaggio.
fn header<'a>(message: &'a str, name: &str) -> Option<&'a str> {
    message.split("\r\n").find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then_some(value.trim())
    })
}

/// Risposta del finto Asterisk a una richiesta: sfida senza credenziali,
/// `200`/`403` dopo la verifica (con l'esito). `None` per le risposte.
fn answer(request: &str, password: &str) -> Option<(String, Option<bool>)> {
    let start = request.split("\r\n").next()?;
    let mut parts = start.split(' ');
    let method = parts.next()?;
    let uri = parts.next()?;
    if method == "SIP/2.0" {
        return None;
    }
    let echo = |status: &str, extra: &str| {
        let mut reply = format!("SIP/2.0 {status}\r\n");
        for name in ["Via", "From", "To", "Call-ID", "CSeq"] {
            if let Some(value) = header(request, name) {
                reply.push_str(&format!("{name}: {value}\r\n"));
            }
        }
        reply.push_str(extra);
        reply.push_str("Content-Length: 0\r\n\r\n");
        reply
    };
    if !matches!(method, "REGISTER" | "INVITE") {
        return Some((echo("200 OK", ""), None));
    }
    let Some(authorization) = header(request, "Authorization") else {
        let challenge = format!(
            "WWW-Authenticate: Digest realm=\"asterisk\",nonce=\"{NONCE}\",\
             opaque=\"{OPAQUE}\",algorithm=MD5,qop=\"auth\"\r\n"
        );
        return Some((echo("401 Unauthorized", &challenge), None));
    };
    let get = |name| param(authorization, name).unwrap_or_default();
    let ha1 = md5_hex(&format!("{}:{}:{password}", get("username"), get("realm")));
    let ha2 = md5_hex(&format!("{method}:{}", get("uri")));
    let expected = md5_hex(&format!(
        "{ha1}:{}:{}:{}:auth:{ha2}",
        get("nonce"),
        get("nc"),
        get("cnonce")
    ));
    let ok = get("response") == expected
        && get("uri") == uri
        && get("nonce") == NONCE
        && get("opaque") == OPAQUE;
    let status = if ok { "200 OK" } else { "403 Forbidden" };
    Some((echo(status, ""), Some(ok)))
}

// ------------------------------------------------------------ messaggi ----

/// Messaggio SIP con le intestazioni date e il corpo.
fn sip_message(start: &str, headers: &[String], body: &str) -> String {
    let mut message = format!("{start}\r\n");
    for header in headers {
        message.push_str(header);
        message.push_str("\r\n");
    }
    message.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
    message
}

/// `REGISTER` del proprio dispositivo; con `password` risponde alla sfida
/// come farebbe JsSIP.
fn register(cseq: u32, password: Option<&str>) -> String {
    let mut headers = vec![
        format!("Via: SIP/2.0/WSS h.invalid;branch=z9hG4bK{cseq}"),
        format!("From: <sip:{OWN}@pbx>;tag=r1"),
        format!("To: <sip:{OWN}@pbx>"),
        "Call-ID: reg-1".to_string(),
        format!("CSeq: {cseq} REGISTER"),
        // Ruling T5-a: l'utente del Contact è il dispositivo.
        format!("Contact: <sip:{OWN}@h.invalid;transport=ws>;expires=120"),
    ];
    if let Some(password) = password {
        headers.push(authorization("REGISTER", "sip:pbx", password));
    }
    sip_message("REGISTER sip:pbx SIP/2.0", &headers, "")
}

/// `Authorization` di JsSIP con `password` sulla sfida del finto Asterisk.
fn authorization(method: &str, uri: &str, password: &str) -> String {
    let ha1 = md5_hex(&format!("{OWN}:asterisk:{password}"));
    let ha2 = md5_hex(&format!("{method}:{uri}"));
    let response = md5_hex(&format!("{ha1}:{NONCE}:00000001:cn0nce:auth:{ha2}"));
    format!(
        "Authorization: Digest algorithm=MD5, username=\"{OWN}\", realm=\"asterisk\", \
         nonce=\"{NONCE}\", uri=\"{uri}\", response=\"{response}\", opaque=\"{OPAQUE}\", \
         qop=auth, cnonce=\"cn0nce\", nc=00000001"
    )
}

/// `INVITE` iniziale verso `target` con un SDP.
fn invite(target: &str, password: Option<&str>) -> String {
    let uri = format!("sip:{target}@pbx");
    let mut headers = vec![
        "Via: SIP/2.0/WSS h.invalid;branch=z9hG4bKinv".to_string(),
        format!("From: \"Mario\" <sip:{OWN}@pbx>;tag=i1"),
        format!("To: <{uri}>"),
        "Call-ID: inv-1".to_string(),
        "CSeq: 1 INVITE".to_string(),
        "Content-Type: application/sdp".to_string(),
    ];
    if let Some(password) = password {
        headers.push(authorization("INVITE", &uri, password));
    }
    sip_message(
        &format!("INVITE {uri} SIP/2.0"),
        &headers,
        "v=0\r\no=- 77 1 IN IP4 192.0.2.33\r\nc=IN IP4 192.0.2.33\r\n\
         a=fingerprint:sha-256 AA:BB\r\n",
    )
}

/// `BYE` in un dialogo (tag nel `To`).
fn bye(n: u32) -> String {
    sip_message(
        "BYE sip:200@pbx SIP/2.0",
        &[
            format!("Via: SIP/2.0/WSS h.invalid;branch=z9hG4bKbye{n}"),
            format!("From: <sip:{OWN}@pbx>;tag=b1"),
            "To: <sip:200@pbx>;tag=b2".to_string(),
            "Call-ID: bye-1".to_string(),
            format!("CSeq: {n} BYE"),
        ],
        "",
    )
}

// --------------------------------------------------------------- scena ----

/// `mario` (`WebCti: Scrittura`) legato a 166 col browser acceso, `anna`
/// (idem) legata a 216 col browser acceso; il server con il finto Asterisk
/// e il client in loopback.
struct Scene {
    fx: Fx,
    fake: FakeAsterisk,
    addr: SocketAddr,
    mario: String,
    anna: String,
    mario_cookie: String,
    anna_cookie: String,
}

async fn scene() -> Scene {
    let mut fx = fixture().await;
    add_role(&fx, "cti", 10, &[(Module::WebCti, Level::Scrittura)]).await;
    extensions(&fx, &["166", "216", "217"]).await;
    let mario = add_user(&fx, "mario", &["cti"]).await;
    let anna = add_user(&fx, "anna", &["cti"]).await;
    link_user(&fx.tenant.db, "166", Some(&mario)).await.unwrap();
    link_user(&fx.tenant.db, "216", Some(&anna)).await.unwrap();
    set_webrtc(&fx.tenant.db, "166", true).await.unwrap();
    set_webrtc(&fx.tenant.db, "216", true).await.unwrap();
    let fake = FakeAsterisk::start(&password_of(&fx, "166").await).await;
    fx.state.ari = Some(fake.ari());
    let mario_cookie = cookie_of(&fx, &mario).await;
    let anna_cookie = cookie_of(&fx, &anna).await;
    let addr = common::ws_server_from(fx.state.clone(), IpAddr::from([127, 0, 0, 1])).await;
    Scene {
        fx,
        fake,
        addr,
        mario,
        anna,
        mario_cookie,
        anna_cookie,
    }
}

async fn password_of(fx: &Fx, number: &str) -> String {
    find_extension(&fx.tenant.db, number)
        .await
        .unwrap()
        .unwrap()
        .webrtc
        .expect("browser acceso")
        .password
}

async fn set_extension(fx: &Fx, number: &str, set: Document) {
    fx.tenant
        .db
        .collection::<Document>(EXTENSIONS_COLLECTION)
        .update_one(doc! {"_id": number}, doc! {"$set": set})
        .await
        .unwrap();
}

fn notice(fx: &Fx) {
    fx.state.services.events().credentials_changed("acme");
}

/// Apre il proxy con il sottoprotocollo `sip`: il client e il sottoprotocollo
/// della risposta.
async fn open_at(addr: SocketAddr, cookie: &str, extra: &[(&str, &str)]) -> (WsClient, String) {
    let mut request = format!("ws://{addr}{SIP}").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("cookie", cookie.parse().unwrap());
    request
        .headers_mut()
        .insert("sec-websocket-protocol", "sip".parse().unwrap());
    for (name, value) in extra {
        request.headers_mut().insert(
            axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
            value.parse().unwrap(),
        );
    }
    let (ws, response) = tokio::time::timeout(WS_WAIT, tokio_tungstenite::connect_async(request))
        .await
        .expect("apertura entro il tempo")
        .expect("apertura del proxy");
    let protocol = response
        .headers()
        .get("sec-websocket-protocol")
        .map(|value| value.to_str().unwrap().to_string())
        .unwrap_or_default();
    (ws, protocol)
}

async fn open(s: &Scene, cookie: &str) -> WsClient {
    let (ws, protocol) = open_at(s.addr, cookie, &[]).await;
    assert_eq!(protocol, "sip");
    ws
}

async fn send_text(ws: &mut WsClient, text: &str) {
    tokio::time::timeout(WS_WAIT, ws.send(Message::text(text.to_string())))
        .await
        .expect("invio entro il tempo")
        .expect("invio");
}

/// Prossimo messaggio di testo (panico altrimenti).
async fn recv_text(ws: &mut WsClient) -> String {
    match ws_next(ws, WS_WAIT).await {
        Some(Message::Text(text)) => text.to_string(),
        other => panic!("atteso un messaggio di testo, arrivato {other:?}"),
    }
}

/// Chiusura entro `wait`, saltando i messaggi di testo: codice e motivo.
async fn closed_within(ws: &mut WsClient, wait: Duration) -> (u16, String) {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let frame = tokio::time::timeout_at(deadline, ws.next())
            .await
            .expect("chiusura entro il tempo");
        match frame {
            Some(Ok(Message::Close(Some(frame)))) => {
                return (u16::from(frame.code), frame.reason.to_string());
            }
            Some(Ok(Message::Close(None))) | None => return (1005, String::new()),
            Some(Ok(_)) => {}
            Some(Err(error)) => panic!("lettura: {error}"),
        }
    }
}

async fn closed(ws: &mut WsClient) -> (u16, String) {
    closed_within(ws, WS_WAIT).await
}

async fn audit(fx: &Fx, action: &str) -> Vec<String> {
    let mut cursor = fx
        .tenant
        .db
        .collection::<AuditEntry>(AUDIT_COLLECTION)
        .find(doc! {"action": action})
        .sort(doc! {"at": 1, "_id": 1})
        .await
        .unwrap();
    let mut subjects = Vec::new();
    while let Some(entry) = cursor.next().await {
        subjects.push(entry.unwrap().subject);
    }
    subjects
}

/// Attende che il posto `sip:<user>` sia di nuovo libero (connessione finita).
async fn wait_slots_free(fx: &Fx, user: &str) {
    let bus = fx.state.services.events();
    let key = format!("sip:{user}");
    let deadline = tokio::time::Instant::now() + WS_WAIT;
    loop {
        if bus.try_connect_limited("acme", &key, 1).is_ok() {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "la connessione del proxy resta aperta"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Rifiuto di un'apertura con `reqwest`: stato, testo e `Cache-Control`.
async fn refusal(addr: SocketAddr, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let mut request = reqwest::Client::new().get(format!("http://{addr}{path}"));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    if status != 101 {
        assert_eq!(
            response
                .headers()
                .get("cache-control")
                .and_then(|value| value.to_str().ok()),
            Some("no-store"),
            "Cache-Control del rifiuto {status}"
        );
    }
    (status, response.text().await.unwrap())
}

fn with<'a>(base: &[(&'a str, &'a str)], extra: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    base.iter().chain(extra).copied().collect()
}

/// Server con il vero `client_addr_layer` e un peer TCP finto `peer` (il
/// `ConnectInfo` che il layer legge), con i proxy fidati `trusted`.
async fn layered_server(fx: &Fx, peer: &str, trusted: &[&str]) -> SocketAddr {
    let peer: SocketAddr = peer.parse().unwrap();
    let config = Arc::new(ClientInfoConfig {
        trusted_proxies: trusted.iter().map(|v| Cidr::parse(v).unwrap()).collect(),
        tls_listener: false,
    });
    let app = yggdrasil_server::app_router(fx.state.clone())
        .layer(axum::middleware::from_fn_with_state(
            config,
            client_addr_layer,
        ))
        .layer(axum::middleware::from_fn(
            move |mut request: axum::extract::Request, next: axum::middleware::Next| async move {
                request
                    .extensions_mut()
                    .insert(axum::extract::ConnectInfo(peer));
                next.run(request).await
            },
        ));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

// ------------------------------------------------------------ apertura ----

/// Gli 11 punti del §11.2 con i loro codici, i testi e l'ordine.
#[tokio::test]
async fn open_order_and_codes() {
    let s = scene().await;
    let addr = s.addr;
    let cookie = s.mario_cookie.as_str();
    let sip = [("sec-websocket-protocol", "sip")];
    let base = with(&[("cookie", cookie)], &sip);
    let foreign = ("origin", "https://altro.example");
    let denied = (403, "Accesso negato.".to_string());
    let unauthorized = (401, "Accesso non autorizzato.".to_string());

    // 1. Tenant assente: 404 prima di tutto.
    assert_eq!(
        refusal(
            addr,
            "/nope/cti/sip",
            &with(&base, &[("authorization", "Bearer x")])
        )
        .await,
        (404, "Non trovato.".to_string())
    );
    // 2. Bearer (anche con l'origine estranea): 401, non 403.
    assert_eq!(
        refusal(
            addr,
            SIP,
            &with(&base, &[("authorization", "Bearer x"), foreign])
        )
        .await,
        unauthorized
    );
    // 3. Origine estranea senza Bearer: 403.
    assert_eq!(refusal(addr, SIP, &with(&base, &[foreign])).await, denied);
    // 4. Senza sessione: 401.
    assert_eq!(refusal(addr, SIP, &sip).await, unauthorized);
    // 5. Senza `WebCti: Scrittura`: 403.
    add_role(&s.fx, "poco", 20, &[(Module::WebCti, Level::Lettura)]).await;
    let poco = add_user(&s.fx, "poco", &["poco"]).await;
    let poco_cookie = cookie_of(&s.fx, &poco).await;
    assert_eq!(
        refusal(addr, SIP, &with(&[("cookie", &poco_cookie)], &sip)).await,
        denied
    );
    // 6. Senza il sottoprotocollo `sip` (assente o un altro): 400, prima
    //    del trasporto e dell'interno.
    let insecure = common::ws_server(s.fx.state.clone()).await;
    for protocols in [None, Some("sipx, chat")] {
        let mut headers = vec![("cookie", cookie)];
        if let Some(protocols) = protocols {
            headers.push(("sec-websocket-protocol", protocols));
        }
        assert_eq!(
            refusal(insecure, SIP, &headers).await,
            (400, "Richiesta non valida.".to_string()),
            "{protocols:?}"
        );
    }
    // Il `sip` fra altri sottoprotocolli passa il punto 6.
    assert_eq!(
        refusal(
            insecure,
            SIP,
            &[("cookie", cookie), ("sec-websocket-protocol", "chat, sip")]
        )
        .await,
        (403, "Serve il pannello in HTTPS.".to_string())
    );
    // 7. Né TLS né loopback (`direct_http` da 203.0.113.7): 403, prima
    //    dell'interno (anche per chi non ne ha uno).
    let nobody = add_user(&s.fx, "nessuno", &["cti"]).await;
    let nobody_cookie = cookie_of(&s.fx, &nobody).await;
    for cookie in [cookie, nobody_cookie.as_str()] {
        assert_eq!(
            refusal(insecure, SIP, &with(&[("cookie", cookie)], &sip)).await,
            (403, "Serve il pannello in HTTPS.".to_string())
        );
    }
    // `behind_proxy`: `X-Forwarded-Proto: https` da un proxy fidato passa
    // il punto 7 (fino all'interno), da uno non fidato no.
    let forwarded = [
        ("x-forwarded-for", "198.51.100.9"),
        ("x-forwarded-proto", "https"),
    ];
    let trusted = layered_server(&s.fx, "203.0.113.50:4000", &["203.0.113.50/32"]).await;
    let untrusted = layered_server(&s.fx, "203.0.113.50:4000", &[]).await;
    assert_eq!(
        refusal(
            trusted,
            SIP,
            &with(&[("cookie", &nobody_cookie)], &with(&sip, &forwarded))
        )
        .await,
        denied
    );
    assert_eq!(
        refusal(
            untrusted,
            SIP,
            &with(&[("cookie", &nobody_cookie)], &with(&sip, &forwarded))
        )
        .await,
        (403, "Serve il pannello in HTTPS.".to_string())
    );
    // Proxy fidato senza `https`: 403.
    assert_eq!(
        refusal(
            trusted,
            SIP,
            &with(
                &[("cookie", &nobody_cookie)],
                &with(&sip, &[("x-forwarded-for", "198.51.100.9")])
            )
        )
        .await,
        (403, "Serve il pannello in HTTPS.".to_string())
    );
    // Con il proxy fidato l'apertura vera riesce.
    let (mut ws, protocol) = open_at(trusted, &s.anna_cookie, &forwarded).await;
    assert_eq!(protocol, "sip");
    ws.close(None).await.unwrap();
    drop(ws);

    // 8. Nessun interno, browser spento, postazione, numero con lettere:
    //    403 «Accesso negato.».
    assert_eq!(
        refusal(addr, SIP, &with(&[("cookie", &nobody_cookie)], &sip)).await,
        denied
    );
    set_webrtc(&s.fx.tenant.db, "166", false).await.unwrap();
    assert_eq!(refusal(addr, SIP, &base).await, denied);
    set_webrtc(&s.fx.tenant.db, "166", true).await.unwrap();
    set_extension(&s.fx, "166", doc! {"hot_desk": true}).await;
    assert_eq!(refusal(addr, SIP, &base).await, denied);
    set_extension(&s.fx, "166", doc! {"hot_desk": false}).await;
    // Interno con lettere legato all'utente, col browser scritto a mano in
    // MongoDB (il servizio lo rifiuta, §8.2): 403.
    extensions(&s.fx, &["16a"]).await;
    let lettere = add_user(&s.fx, "lettere", &["cti"]).await;
    link_user(&s.fx.tenant.db, "16a", Some(&lettere))
        .await
        .unwrap();
    set_extension(&s.fx, "16a", doc! {"webrtc": {"password": "B".repeat(32)}}).await;
    let lettere_cookie = cookie_of(&s.fx, &lettere).await;
    assert_eq!(
        refusal(addr, SIP, &with(&[("cookie", &lettere_cookie)], &sip)).await,
        denied
    );
    // Password non valida in MongoDB: spento.
    set_extension(&s.fx, "166", doc! {"webrtc.password": "corta"}).await;
    assert_eq!(refusal(addr, SIP, &base).await, denied);
    set_extension(&s.fx, "166", doc! {"webrtc.password": "A".repeat(32)}).await;

    // 9. Reti ammesse che non contengono il client: 403; che lo contengono:
    //    passa.
    set_extension(&s.fx, "166", doc! {"allowed_networks": ["10.0.0.0/8"]}).await;
    assert_eq!(refusal(addr, SIP, &base).await, denied);
    set_extension(&s.fx, "166", doc! {"allowed_networks": ["127.0.0.0/8"]}).await;
    // 11. Non WebSocket (dopo tutti i controlli): 400.
    assert_eq!(
        refusal(addr, SIP, &base).await,
        (
            400,
            "Questa rotta accetta solo connessioni WebSocket.".to_string()
        )
    );
    set_extension(&s.fx, "166", doc! {"allowed_networks": []}).await;

    // 10. Cinque connessioni SIP aperte dell'utente: la sesta 429, anche se
    //     non è un upgrade (i limiti vengono prima).
    let bus = s.fx.state.services.events();
    let key = format!("sip:{}", s.mario);
    let held: Vec<_> = (0..5)
        .map(|_| bus.try_connect_limited("acme", &key, 5).unwrap())
        .collect();
    let too_many = (429, "Troppe connessioni aperte: chiudine una.".to_string());
    assert_eq!(refusal(addr, SIP, &base).await, too_many);
    drop(held);
    // Le chiavi della Web CTI (`cti:`) non contano.
    let _cti: Vec<_> = (0..5)
        .map(|_| {
            bus.try_connect_limited("acme", &format!("cti:{}", s.mario), 5)
                .unwrap()
        })
        .collect();

    // 10. Dieci aperture al minuto per utente: l'undicesima 429 (anna ne ha
    //     già fatta una col proxy fidato).
    let anna = with(&[("cookie", &s.anna_cookie)], &sip);
    for _ in 0..9 {
        assert_eq!(
            refusal(addr, SIP, &anna).await.0,
            400,
            "le aperture sotto il tetto arrivano al punto 11"
        );
    }
    assert_eq!(refusal(addr, SIP, &anna).await, too_many);
    // Il tetto è per utente.
    let mut ws = open(&s, cookie).await;
    ws.close(None).await.unwrap();
}

// -------------------------------------------------------------- inoltro ----

#[tokio::test]
async fn forward_both_ways() {
    let s = scene().await;
    let mut ws = open(&s, &s.mario_cookie).await;
    // Il proxy chiede `sip` ad Asterisk.
    let first = register(1, None);
    send_text(&mut ws, &first).await;
    let challenge = recv_text(&mut ws).await;
    assert!(challenge.starts_with("SIP/2.0 401 Unauthorized\r\n"));
    assert!(challenge.contains(&format!("nonce=\"{NONCE}\"")));
    assert_eq!(*s.fake.protocols.lock().unwrap(), vec!["sip".to_string()]);
    // Dal browser ad Asterisk senza modifiche (niente `Authorization`).
    assert_eq!(s.fake.frames(), vec![first]);
    // Da Asterisk al browser senza modifiche, anche una richiesta che il
    // browser non potrebbe mandare.
    let options = "OPTIONS sip:x@h.invalid;transport=ws SIP/2.0\r\nVia: SIP/2.0/WS 127.0.0.1;\
                   branch=z9hG4bKo\r\nFrom: <sip:pbx>;tag=o\r\nTo: <sip:x@h.invalid>\r\n\
                   Call-ID: o\r\nCSeq: 1 OPTIONS\r\nContent-Length: 0\r\n\r\n";
    s.fake.send(Message::text(options));
    assert_eq!(recv_text(&mut ws).await, options);
    // Le risposte del browser passano com'erano.
    let ok = "SIP/2.0 200 OK\r\nVia: SIP/2.0/WS 127.0.0.1;branch=z9hG4bKo\r\n\
              From: <sip:pbx>;tag=o\r\nTo: <sip:x@h.invalid>;tag=t\r\nCall-ID: o\r\n\
              CSeq: 1 OPTIONS\r\nContent-Length: 0\r\n\r\n";
    send_text(&mut ws, ok).await;
    let deadline = tokio::time::Instant::now() + WS_WAIT;
    while s.fake.frames().len() < 2 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "risposta non inoltrata"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(s.fake.frames()[1], ok);
    // La chiusura del browser chiude Asterisk.
    ws.close(None).await.unwrap();
    s.fake.wait_closed(1).await;
    wait_slots_free(&s.fx, &s.mario).await;
    // Audit dell'apertura.
    assert_eq!(
        audit(&s.fx, "webrtc.connect").await,
        vec!["extension 166 ip 127.0.0.1 replaced false".to_string()]
    );
}

/// Il browser risponde alla sfida con il segnaposto `-`: il proxy firma con
/// la password vera e il finto Asterisk accetta.
#[tokio::test]
async fn digest_signed_by_proxy() {
    let s = scene().await;
    let mut ws = open(&s, &s.mario_cookie).await;
    send_text(&mut ws, &register(1, None)).await;
    assert!(recv_text(&mut ws).await.starts_with("SIP/2.0 401"));
    let signed_by_browser = register(2, Some(PLACEHOLDER));
    send_text(&mut ws, &signed_by_browser).await;
    assert!(recv_text(&mut ws).await.starts_with("SIP/2.0 200 OK"));
    assert_eq!(s.fake.verified(), vec![true]);
    // Cambia solo `response`: stessa lunghezza, il resto uguale.
    let forwarded = s.fake.frames()[1].clone();
    assert_eq!(forwarded.len(), signed_by_browser.len());
    let browser_response = param(
        header(&signed_by_browser, "Authorization").unwrap(),
        "response",
    )
    .unwrap();
    let proxy_response = param(header(&forwarded, "Authorization").unwrap(), "response").unwrap();
    assert_ne!(browser_response, proxy_response);
    assert_eq!(
        forwarded.replace(&proxy_response, &browser_response),
        signed_by_browser
    );
    // Anche l'`INVITE` sfidato.
    send_text(&mut ws, &invite("200", Some(PLACEHOLDER))).await;
    assert!(recv_text(&mut ws).await.starts_with("SIP/2.0 200 OK"));
    assert_eq!(s.fake.verified(), vec![true, true]);
}

/// La password si legge da MongoDB a ogni richiesta firmata: cambiata fra
/// due `REGISTER`, il secondo è firmato con la nuova.
#[tokio::test]
async fn rotation_mid_connection() {
    let s = scene().await;
    let mut ws = open(&s, &s.mario_cookie).await;
    send_text(&mut ws, &register(1, Some(PLACEHOLDER))).await;
    assert!(recv_text(&mut ws).await.starts_with("SIP/2.0 200 OK"));
    let rotated = "Zz".repeat(16);
    set_extension(&s.fx, "166", doc! {"webrtc.password": &rotated}).await;
    s.fake.set_password(&rotated);
    send_text(&mut ws, &register(2, Some(PLACEHOLDER))).await;
    assert!(recv_text(&mut ws).await.starts_with("SIP/2.0 200 OK"));
    assert_eq!(s.fake.verified(), vec![true, true]);
}

// ----------------------------------------------------------- violazioni ----

/// Un caso per motivo: chiusura 1008 `policy_violation`, `webrtc.refused`
/// col motivo, nessun frame inoltrato.
#[tokio::test]
async fn violations_close_1008_with_audit() {
    let s = scene().await;
    let other_from = bye(1).replace(OWN, "acme-216.web");
    let mut bad_auth = register(1, Some(PLACEHOLDER));
    bad_auth = bad_auth.replace("uri=\"sip:pbx\"", "uri=\"sip:altro\"");
    let cases = [
        ("method", bye(1).replace("BYE", "MESSAGE")),
        ("identity", other_from),
        ("target", invite("12ab", None)),
        ("auth", bad_auth),
        (
            "malformed",
            "BYE sip:200@pbx SIP/2.0\r\nSenza due punti\r\n\r\n".to_string(),
        ),
    ];
    for (n, (reason, message)) in cases.iter().enumerate() {
        let mut ws = open(&s, &s.mario_cookie).await;
        send_text(&mut ws, message).await;
        assert_eq!(
            closed(&mut ws).await,
            (1008, "policy_violation".to_string()),
            "{reason}"
        );
        s.fake.wait_closed(n + 1).await;
        wait_slots_free(&s.fx, &s.mario).await;
    }
    assert!(
        s.fake.frames().is_empty(),
        "frame inoltrati: {:?}",
        s.fake.frames()
    );
    assert!(s.fake.verified().is_empty());
    // Frequenza: 30 richieste passano, la 31ª chiude e non arriva.
    let mut ws = open(&s, &s.mario_cookie).await;
    for n in 1..=31 {
        send_text(&mut ws, &bye(n)).await;
    }
    assert_eq!(
        closed(&mut ws).await,
        (1008, "policy_violation".to_string())
    );
    s.fake.wait_closed(cases.len() + 1).await;
    assert_eq!(s.fake.frames(), (1..=30).map(bye).collect::<Vec<_>>());
    let refused = audit(&s.fx, "webrtc.refused").await;
    assert_eq!(
        refused,
        ["method", "identity", "target", "auth", "malformed", "rate"]
            .iter()
            .map(|reason| format!("extension 166 ip 127.0.0.1 reason {reason}"))
            .collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn frame_too_big_1009() {
    let s = scene().await;
    // 16 KiB arrivano all'analisi (illeggibili: 1008), 16 KiB + 1 no (1009).
    let mut ws = open(&s, &s.mario_cookie).await;
    send_text(&mut ws, &"x".repeat(16 * 1024)).await;
    assert_eq!(
        closed(&mut ws).await,
        (1008, "policy_violation".to_string())
    );
    s.fake.wait_closed(1).await;
    wait_slots_free(&s.fx, &s.mario).await;
    let mut ws = open(&s, &s.mario_cookie).await;
    send_text(&mut ws, &"x".repeat(16 * 1024 + 1)).await;
    assert_eq!(closed(&mut ws).await.0, 1009);
    s.fake.wait_closed(2).await;
    assert!(s.fake.frames().is_empty());
    // Solo la violazione delle regole va nell'audit, non la dimensione.
    assert_eq!(audit(&s.fx, "webrtc.refused").await.len(), 1);
}

#[tokio::test]
async fn binary_frame_1008() {
    let s = scene().await;
    let mut ws = open(&s, &s.mario_cookie).await;
    ws.send(Message::binary(register(1, None).into_bytes()))
        .await
        .unwrap();
    assert_eq!(
        closed(&mut ws).await,
        (1008, "policy_violation".to_string())
    );
    assert!(s.fake.frames().is_empty());
}

// ---------------------------------------------------- presa in carico ----

#[tokio::test]
async fn takeover_4409() {
    let s = scene().await;
    let mut first = open(&s, &s.mario_cookie).await;
    let mut second = open(&s, &s.mario_cookie).await;
    assert_eq!(closed(&mut first).await, (4409, "replaced".to_string()));
    s.fake.wait_closed(1).await;
    // La seconda funziona.
    send_text(&mut second, &register(1, None)).await;
    assert!(recv_text(&mut second).await.starts_with("SIP/2.0 401"));
    // Un altro utente non prende il posto di mario.
    let _anna = open(&s, &s.anna_cookie).await;
    common::ws_silent(&mut second, Duration::from_millis(300)).await;
    assert_eq!(
        audit(&s.fx, "webrtc.connect").await,
        vec![
            "extension 166 ip 127.0.0.1 replaced false".to_string(),
            "extension 166 ip 127.0.0.1 replaced true".to_string(),
            "extension 216 ip 127.0.0.1 replaced false".to_string(),
        ]
    );
}

// ------------------------------------------------------------ chiusure ----

#[tokio::test]
async fn closes_4401_4403() {
    let s = scene().await;
    // Logout: la sessione sparisce, l'avviso fa rileggere.
    let mut ws = open(&s, &s.mario_cookie).await;
    s.fx.tenant
        .db
        .collection::<Document>(TENANT_SESSIONS_COLLECTION)
        .delete_many(doc! {"subject_id": &s.mario})
        .await
        .unwrap();
    notice(&s.fx);
    assert_eq!(
        closed_within(&mut ws, Duration::from_secs(5)).await,
        (4401, "session_ended".to_string())
    );
    s.fake.wait_closed(1).await;
    // Ruolo tolto.
    let mut ws = open(&s, &s.anna_cookie).await;
    assign_roles(&s.fx.state.mongo, &s.fx.tenant.slug, &s.anna, vec![])
        .await
        .unwrap();
    notice(&s.fx);
    assert_eq!(
        closed_within(&mut ws, Duration::from_secs(5)).await,
        (4403, "forbidden".to_string())
    );
    s.fake.wait_closed(2).await;
    wait_slots_free(&s.fx, &s.anna).await;
}

/// Review Focus 5: mario scollegato da 166, 166 legato ad anna, browser
/// spento, 166 diventato postazione: 4410 entro 5 s, connessione verso
/// Asterisk chiusa, nessun posto che resta.
#[tokio::test]
async fn closes_4410_on_relink_and_off() {
    let s = scene().await;
    let db = &s.fx.tenant.db;
    let mut closes = 0;
    let mut expect_gone = async |ws: &mut WsClient| {
        assert_eq!(
            closed_within(ws, Duration::from_secs(5)).await,
            (4410, "device_gone".to_string())
        );
        closes += 1;
        s.fake.wait_closed(closes).await;
        wait_slots_free(&s.fx, &s.mario).await;
    };

    // Un avviso di un altro tenant non chiude niente.
    let mut ws = open(&s, &s.mario_cookie).await;
    s.fx.state.services.events().credentials_changed("altro");
    common::ws_silent(&mut ws, Duration::from_millis(300)).await;

    // Scollegato.
    link_user(db, "166", None).await.unwrap();
    notice(&s.fx);
    expect_gone(&mut ws).await;

    // 166 legato ad anna (mario resta senza interno).
    link_user(db, "166", Some(&s.mario)).await.unwrap();
    let mut ws = open(&s, &s.mario_cookie).await;
    link_user(db, "216", None).await.unwrap();
    link_user(db, "166", None).await.unwrap();
    link_user(db, "166", Some(&s.anna)).await.unwrap();
    notice(&s.fx);
    expect_gone(&mut ws).await;

    // mario legato a un altro interno acceso: è un altro dispositivo.
    link_user(db, "166", None).await.unwrap();
    link_user(db, "166", Some(&s.mario)).await.unwrap();
    let mut ws = open(&s, &s.mario_cookie).await;
    link_user(db, "166", None).await.unwrap();
    link_user(db, "216", Some(&s.mario)).await.unwrap();
    notice(&s.fx);
    expect_gone(&mut ws).await;
    link_user(db, "216", None).await.unwrap();

    // Browser spento.
    link_user(db, "166", Some(&s.mario)).await.unwrap();
    let mut ws = open(&s, &s.mario_cookie).await;
    set_webrtc(db, "166", false).await.unwrap();
    notice(&s.fx);
    expect_gone(&mut ws).await;

    // Diventato postazione (scrittura diretta: la §8.2 lo vieta, Ruling P6).
    set_webrtc(db, "166", true).await.unwrap();
    let mut ws = open(&s, &s.mario_cookie).await;
    set_extension(&s.fx, "166", doc! {"hot_desk": true}).await;
    notice(&s.fx);
    expect_gone(&mut ws).await;

    // Interno cancellato dal servizio: l'avviso lo manda lui, senza `notice`
    // (spec §11.8).
    set_extension(&s.fx, "166", doc! {"hot_desk": false}).await;
    let mut ws = open(&s, &s.mario_cookie).await;
    yggdrasil_server::services::extensions::delete_extension(&s.fx.state, &s.fx.tenant, "166")
        .await
        .unwrap();
    expect_gone(&mut ws).await;
}

/// Asterisk spento, assente o che chiude a metà: 1011
/// `upstream_unavailable`.
#[tokio::test]
async fn upstream_down_1011() {
    let s = scene().await;
    let unavailable = (1011, "upstream_unavailable".to_string());
    // Chiude a metà.
    let mut ws = open(&s, &s.mario_cookie).await;
    send_text(&mut ws, &register(1, None)).await;
    assert!(recv_text(&mut ws).await.starts_with("SIP/2.0 401"));
    s.fake.send(Message::Close(None));
    assert_eq!(closed(&mut ws).await, unavailable);
    wait_slots_free(&s.fx, &s.mario).await;

    // Spento: nessuno ascolta sulla porta.
    let mut state = s.fx.state.clone();
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    state.ari = Some(yggdrasil_ari::AriClient::new(
        format!("http://127.0.0.1:{port}/ari"),
        "ari",
        "ari",
    ));
    let down = common::ws_server_from(state.clone(), IpAddr::from([127, 0, 0, 1])).await;
    let (mut ws, _) = open_at(down, &s.mario_cookie, &[]).await;
    assert_eq!(closed(&mut ws).await, unavailable);
    wait_slots_free(&s.fx, &s.mario).await;

    // ARI non configurato.
    state.ari = None;
    let none = common::ws_server_from(state, IpAddr::from([127, 0, 0, 1])).await;
    let (mut ws, _) = open_at(none, &s.mario_cookie, &[]).await;
    assert_eq!(closed(&mut ws).await, unavailable);
    wait_slots_free(&s.fx, &s.mario).await;
    // Nessuna apertura riuscita senza Asterisk: un solo `webrtc.connect`.
    assert_eq!(audit(&s.fx, "webrtc.connect").await.len(), 1);
}

/// 90 s senza frame dal browser: 1001 `idle` (tempo di tokio in pausa).
#[tokio::test]
async fn idle_1001() {
    let s = scene().await;
    let mut ws = open(&s, &s.mario_cookie).await;
    send_text(&mut ws, &register(1, None)).await;
    assert!(recv_text(&mut ws).await.starts_with("SIP/2.0 401"));
    // Il client non legge mentre il tempo avanza: niente pong ai ping.
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(91)).await;
    tokio::time::resume();
    assert_eq!(closed(&mut ws).await, (1001, "idle".to_string()));
    s.fake.wait_closed(1).await;
}

// ----------------------------------------------------------------- log ----

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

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

/// Log del proxy: id di connessione, codici, conteggi e motivi; mai
/// password, `nonce`, `response`, numeri chiamati, SDP.
#[tokio::test]
async fn logs_without_secrets() {
    use tracing_subscriber::layer::SubscriberExt;
    let logs = Logs::default();
    let subscriber = tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(logs.clone())
                .with_ansi(false),
        )
        .with(
            tracing_subscriber::filter::Targets::new()
                .with_target("yggdrasil_server", tracing::Level::TRACE),
        );
    let _guard = tracing::subscriber::set_default(subscriber);
    let s = scene().await;
    let password = password_of(&s.fx, "166").await;
    let mut ws = open(&s, &s.mario_cookie).await;
    send_text(&mut ws, &register(1, None)).await;
    recv_text(&mut ws).await;
    send_text(&mut ws, &register(2, Some(PLACEHOLDER))).await;
    recv_text(&mut ws).await;
    send_text(&mut ws, &invite("3331234567", Some(PLACEHOLDER))).await;
    recv_text(&mut ws).await;
    // Una violazione col numero chiamato nel messaggio.
    send_text(&mut ws, &invite("3339876543ab", None)).await;
    assert_eq!(closed(&mut ws).await.0, 1008);
    s.fake.wait_closed(1).await;
    wait_slots_free(&s.fx, &s.mario).await;
    let forwarded = s.fake.frames();
    let responses: Vec<String> = forwarded
        .iter()
        .filter_map(|frame| header(frame, "Authorization"))
        .filter_map(|value| param(value, "response"))
        .collect();
    assert_eq!(responses.len(), 2);
    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(
        text.contains("target"),
        "il motivo della violazione nei log: {text}"
    );
    let mut secrets = vec![
        password,
        NONCE.to_string(),
        "3331234567".to_string(),
        "3339876543".to_string(),
        "192.0.2.33".to_string(),
        "v=0".to_string(),
        "fingerprint".to_string(),
        "cn0nce".to_string(),
        "REGISTER sip".to_string(),
    ];
    secrets.extend(responses);
    for secret in secrets {
        assert!(!text.contains(&secret), "«{secret}» nei log:\n{text}");
    }
}

// ------------------------------------------------------- fix round 1 ----

/// Ruling T5-a: un REGISTER con un Contact che non è il dispositivo chiude
/// 1008 con `webrtc.refused` `identity` e non arriva ad Asterisk.
#[tokio::test]
async fn register_contact_identity_1008() {
    let s = scene().await;
    let mut ws = open(&s, &s.mario_cookie).await;
    let random = register(1, None).replace(
        &format!("Contact: <sip:{OWN}@h.invalid"),
        "Contact: <sip:x7d2k1@h.invalid",
    );
    send_text(&mut ws, &random).await;
    assert_eq!(
        closed(&mut ws).await,
        (1008, "policy_violation".to_string())
    );
    s.fake.wait_closed(1).await;
    assert!(s.fake.frames().is_empty());
    assert_eq!(
        audit(&s.fx, "webrtc.refused").await,
        vec!["extension 166 ip 127.0.0.1 reason identity".to_string()]
    );
}

/// Chiamata in entrata: Asterisk manda l'INVITE con il To uguale al Contact
/// registrato (utente = dispositivo); la risposta e il BYE del browser, con
/// quel To come From, passano.
#[tokio::test]
async fn incoming_call_bye_forwarded() {
    let s = scene().await;
    let mut ws = open(&s, &s.mario_cookie).await;
    send_text(&mut ws, &register(1, Some(PLACEHOLDER))).await;
    assert!(recv_text(&mut ws).await.starts_with("SIP/2.0 200 OK"));
    let contact = format!("<sip:{OWN}@h.invalid;transport=ws>");
    let incoming = format!(
        "INVITE sip:{OWN}@h.invalid;transport=ws SIP/2.0\r\n\
         Via: SIP/2.0/WS 127.0.0.1:8088;branch=z9hG4bKin\r\n\
         From: <sip:200@pbx>;tag=as1\r\nTo: {contact}\r\nCall-ID: in-1\r\n\
         CSeq: 10 INVITE\r\nContact: <sip:asterisk@127.0.0.1:8088;transport=ws>\r\n\
         Content-Length: 0\r\n\r\n"
    );
    s.fake.send(Message::text(incoming.clone()));
    assert_eq!(recv_text(&mut ws).await, incoming);
    let ok = format!(
        "SIP/2.0 200 OK\r\nVia: SIP/2.0/WS 127.0.0.1:8088;branch=z9hG4bKin\r\n\
         From: <sip:200@pbx>;tag=as1\r\nTo: {contact};tag=br1\r\nCall-ID: in-1\r\n\
         CSeq: 10 INVITE\r\nContact: {contact}\r\nContent-Length: 0\r\n\r\n"
    );
    send_text(&mut ws, &ok).await;
    let bye = format!(
        "BYE sip:asterisk@127.0.0.1:8088;transport=ws SIP/2.0\r\n\
         Via: SIP/2.0/WSS h.invalid;branch=z9hG4bKbye\r\n\
         From: {contact};tag=br1\r\nTo: <sip:200@pbx>;tag=as1\r\nCall-ID: in-1\r\n\
         CSeq: 1 BYE\r\nContent-Length: 0\r\n\r\n"
    );
    send_text(&mut ws, &bye).await;
    // Il finto Asterisk risponde 200 al BYE: il proxy l'ha inoltrato.
    assert!(recv_text(&mut ws).await.starts_with("SIP/2.0 200 OK"));
    let frames = s.fake.frames();
    assert_eq!(frames[frames.len() - 2..], [ok, bye]);
    assert!(audit(&s.fx, "webrtc.refused").await.is_empty());
}

/// La password si legge alla firma: se nel frattempo l'interno non è più
/// dell'utente (senza avviso né rilettura), 4410 e niente inoltro.
#[tokio::test]
async fn closes_4410_on_password_read() {
    let s = scene().await;
    let mut ws = open(&s, &s.mario_cookie).await;
    send_text(&mut ws, &register(1, None)).await;
    assert!(recv_text(&mut ws).await.starts_with("SIP/2.0 401"));
    let luca = add_user(&s.fx, "luca", &["cti"]).await;
    set_extension(&s.fx, "166", doc! {"user_id": &luca}).await;
    send_text(&mut ws, &register(2, Some(PLACEHOLDER))).await;
    assert_eq!(closed(&mut ws).await, (4410, "device_gone".to_string()));
    s.fake.wait_closed(1).await;
    assert_eq!(s.fake.frames().len(), 1);
    assert!(s.fake.verified().is_empty());
}

/// Cinque aperture vere ancora in corso (Asterisk che non completa
/// l'handshake): la sesta 429.
#[tokio::test]
async fn sixth_real_open_429() {
    let s = scene().await;
    // Accetta il TCP e non risponde mai: ogni connessione resta nell'attesa
    // di Asterisk tenendo il suo posto.
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent_addr = silent.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = silent.accept().await {
            held.push(stream);
        }
    });
    let mut state = s.fx.state.clone();
    state.ari = Some(yggdrasil_ari::AriClient::new(
        format!("http://{silent_addr}/ari"),
        "ari",
        "ari",
    ));
    let addr = common::ws_server_from(state, IpAddr::from([127, 0, 0, 1])).await;
    let mut open_now = Vec::new();
    for _ in 0..5 {
        let (ws, protocol) = open_at(addr, &s.mario_cookie, &[]).await;
        assert_eq!(protocol, "sip");
        open_now.push(ws);
    }
    assert_eq!(
        refusal(
            addr,
            SIP,
            &[
                ("cookie", &s.mario_cookie),
                ("sec-websocket-protocol", "sip")
            ]
        )
        .await,
        (429, "Troppe connessioni aperte: chiudine una.".to_string())
    );
    // Allo scadere dell'attesa (5 s) chiudono 1011 e i posti si liberano.
    for ws in &mut open_now {
        assert_eq!(
            closed_within(ws, Duration::from_secs(10)).await,
            (1011, "upstream_unavailable".to_string())
        );
    }
    wait_slots_free(&s.fx, &s.mario).await;
}
