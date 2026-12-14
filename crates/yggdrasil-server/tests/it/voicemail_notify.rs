//! Avvisi email dei messaggi vocali (Fase 2, pezzo 5, Task 5): osservatore
//! dello spool, coda persistente con i ritentativi, server SMTP del tenant e
//! della piattaforma, modello dell'email. Il server SMTP è finto, scritto qui
//! su `127.0.0.1` con la sola libreria standard e tokio: accetta `EHLO`,
//! `AUTH`, `MAIL`, `RCPT`, `DATA` e `QUIT`, registra i messaggi ricevuti e
//! rifiuta `MAIL` con il codice scelto dal test.

use crate::common;

use base64::Engine;
use mongodb::Database;
use mongodb::bson::DateTime;
use mongodb::event::EventHandler;
use mongodb::event::command::CommandEvent;
use mongodb::options::ClientOptions;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use yggdrasil_db::{MongoContext, TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::voicemail::mailer::{MailError, send_test};
use yggdrasil_server::voicemail::notify::{
    NotifierConfig, RETRY_DELAYS, SCAN_EVERY, deliver_due, run_voicemail_notifier, scan_tenant,
};
use yggdrasil_server::voicemail::spool::{self, Mailbox};
use yggdrasil_telephony::settings::{
    EmailMeta, EmailTemplate, SmtpSecurity, SmtpSettings, clear_platform_smtp, render_template,
    set_email_template, set_platform_smtp, set_tenant_smtp,
};
use yggdrasil_telephony::voicemail::{
    NotificationStatus, Secret, VOICEMAIL_BOXES_COLLECTION, VoicemailBox, VoicemailNotification,
    get_notification, message_key,
};

// ---------------------------------------------------------------------------
// Server SMTP finto
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Accept,
    /// Risponde a `MAIL FROM` con questo codice (4xx o 5xx).
    Reject(u16),
    /// Rifiuta `RCPT TO` ripetendo l'indirizzo, come un MTA reale.
    RejectRecipient,
}

struct SmtpState {
    mode: Mode,
    /// Comandi `MAIL FROM` ricevuti, accettati o rifiutati.
    attempts: u32,
    /// Corpo `DATA` dei messaggi accettati.
    received: Vec<String>,
    /// Righe `AUTH` ricevute.
    auth: Vec<String>,
}

#[derive(Clone)]
struct FakeSmtp {
    addr: SocketAddr,
    state: Arc<Mutex<SmtpState>>,
}

impl FakeSmtp {
    async fn start(mode: Mode) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(SmtpState {
            mode,
            attempts: 0,
            received: Vec::new(),
            auth: Vec::new(),
        }));
        let accept_state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    return;
                };
                tokio::spawn(serve_session(socket, accept_state.clone()));
            }
        });
        Self { addr, state }
    }

    fn set_mode(&self, mode: Mode) {
        self.state.lock().unwrap().mode = mode;
    }

    fn attempts(&self) -> u32 {
        self.state.lock().unwrap().attempts
    }

    fn received(&self) -> Vec<String> {
        self.state.lock().unwrap().received.clone()
    }

    fn settings(&self) -> SmtpSettings {
        SmtpSettings {
            host: "127.0.0.1".to_string(),
            port: self.addr.port(),
            security: SmtpSecurity::None,
            user: String::new(),
            password: Secret::default(),
            from: "centralino@example.com".to_string(),
        }
    }
}

async fn serve_session(socket: tokio::net::TcpStream, state: Arc<Mutex<SmtpState>>) {
    let (read, mut write) = socket.into_split();
    let mut lines = BufReader::new(read).lines();
    if write.write_all(b"220 finto ESMTP\r\n").await.is_err() {
        return;
    }
    while let Ok(Some(line)) = lines.next_line().await {
        let upper = line.to_ascii_uppercase();
        let reply: String = if upper.starts_with("EHLO") || upper.starts_with("HELO") {
            "250-finto\r\n250-AUTH PLAIN LOGIN\r\n250 8BITMIME\r\n".to_string()
        } else if upper.starts_with("AUTH") {
            state.lock().unwrap().auth.push(line.clone());
            "235 2.7.0 ok\r\n".to_string()
        } else if upper.starts_with("MAIL") {
            let mut state = state.lock().unwrap();
            state.attempts += 1;
            match state.mode {
                Mode::Accept | Mode::RejectRecipient => "250 ok\r\n".to_string(),
                Mode::Reject(code) => format!("{code} rifiutato dal server di prova\r\n"),
            }
        } else if upper.starts_with("RCPT") && state.lock().unwrap().mode == Mode::RejectRecipient {
            let address = line
                .split_once('<')
                .and_then(|(_, rest)| rest.split_once('>'))
                .map_or("", |(address, _)| address);
            format!("550 5.1.1 <{address}>: Recipient address rejected\r\n")
        } else if upper.starts_with("RCPT") || upper.starts_with("RSET") || upper == "NOOP" {
            "250 ok\r\n".to_string()
        } else if upper == "DATA" {
            if write.write_all(b"354 avanti\r\n").await.is_err() {
                return;
            }
            let mut data = String::new();
            loop {
                match lines.next_line().await {
                    Ok(Some(body_line)) if body_line == "." => break,
                    Ok(Some(body_line)) => {
                        data.push_str(&body_line);
                        data.push('\n');
                    }
                    _ => return,
                }
            }
            state.lock().unwrap().received.push(data);
            "250 in coda\r\n".to_string()
        } else if upper == "QUIT" {
            let _ = write.write_all(b"221 ciao\r\n").await;
            return;
        } else {
            "502 non gestito\r\n".to_string()
        };
        if write.write_all(reply.as_bytes()).await.is_err() {
            return;
        }
    }
}

// ---------------------------------------------------------------------------
// Tenant, caselle e spool
// ---------------------------------------------------------------------------

/// Contenuto del `.wav` finto: binario, come un audio vero.
const AUDIO: &[u8] = b"RIFF\x00\x01\x02\xfeWAVEfmt audio di prova\xff";

struct Fixture {
    _mongo: common::TestMongo,
    ctx: Arc<MongoContext>,
    slug: TenantSlug,
    db: Database,
    _spool: tempfile::TempDir,
    root: PathBuf,
}

async fn fixture() -> Fixture {
    fixture_with(None).await
}

/// Come [`fixture`], con un osservatore dei comandi di MongoDB.
async fn fixture_with(handler: Option<EventHandler<CommandEvent>>) -> Fixture {
    let mongo = common::start().await;
    let mut options = ClientOptions::parse(&mongo.uri).await.unwrap();
    options.command_event_handler = handler;
    let ctx = Arc::new(MongoContext::from_client(
        mongodb::Client::with_options(options).unwrap(),
    ));
    ctx.control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    yggdrasil_server::migrate_tenants(&ctx).await.unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    let db = ctx.tenant(&slug);
    let spool = tempfile::tempdir().unwrap();
    let root = spool.path().join("voicemail");
    fs::create_dir_all(&root).unwrap();
    Fixture {
        _mongo: mongo,
        ctx,
        slug,
        db,
        _spool: spool,
        root,
    }
}

/// Casella attiva con email, che ha l'indirizzo da un'ora: i messaggi di
/// adesso si avvisano.
async fn insert_box(db: &Database, number: &str, attach: bool, delete_after_email: bool) {
    let mut mailbox = VoicemailBox::new(number);
    mailbox.enabled = true;
    mailbox.pin = Secret::new("4711");
    mailbox.email = Some("titolare@example.com".to_string());
    mailbox.attach = attach;
    mailbox.delete_after_email = delete_after_email;
    mailbox.email_since = Some(DateTime::from_millis(
        DateTime::now().timestamp_millis() - 3_600_000,
    ));
    db.collection::<VoicemailBox>(VOICEMAIL_BOXES_COLLECTION)
        .insert_one(mailbox)
        .await
        .unwrap();
}

fn now_s() -> i64 {
    DateTime::now().timestamp_millis() / 1000
}

fn inbox(root: &Path, number: &str) -> PathBuf {
    root.join(format!("tenant-acme/{number}/INBOX"))
}

/// Scrive un messaggio come `app_voicemail` (prima l'audio, poi il `.txt`) e
/// ne restituisce l'id.
fn put_message(root: &Path, number: &str, index: u32, origtime: i64, caller: &str) -> String {
    put_message_in(root, "acme", number, index, origtime, caller)
}

/// Come [`put_message`], nello spool di un tenant qualunque.
fn put_message_in(
    root: &Path,
    tenant: &str,
    number: &str,
    index: u32,
    origtime: i64,
    caller: &str,
) -> String {
    let dir = root.join(format!("tenant-{tenant}/{number}/INBOX"));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("msg{index:04}.wav")), AUDIO).unwrap();
    let callerid = format!("\"{caller}\" <3331234567>");
    fs::write(
        dir.join(format!("msg{index:04}.txt")),
        format!(
            ";\n; Message Information file\n;\n[message]\norigmailbox={number}\ncontext=tenant-{tenant}\nexten={number}\nrdnis=unknown\npriority=1\ncallerchan=PJSIP/200-00000000\ncallerid={callerid}\norigdate=Wed Nov 25 06:17:55 AM UTC 2026\norigtime={origtime}\ncategory=\nmsg_id={origtime}-00000000\nflag=\nduration=75\n"
        ),
    )
    .unwrap();
    message_key(number, origtime, &callerid, 75)
}

fn messages(root: &Path, number: &str) -> usize {
    spool::list(&Mailbox::new(root, "acme", number).unwrap())
        .unwrap()
        .len()
}

async fn notification(db: &Database, key: &str) -> VoicemailNotification {
    get_notification(db, key)
        .await
        .unwrap()
        .expect("avviso in coda")
}

fn after(seconds: i64) -> DateTime {
    DateTime::from_millis(DateTime::now().timestamp_millis() + seconds * 1000)
}

/// Configurazione del task per i test: tempi brevi.
fn quick_config(retry: Duration) -> NotifierConfig {
    NotifierConfig {
        scan_every: Duration::from_millis(300),
        deliver_every: Duration::from_millis(100),
        settle: Duration::from_millis(200),
        retry_delays: vec![retry; 4],
    }
}

async fn wait_until(what: &str, timeout: Duration, mut check: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + timeout;
    while !check() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "attesa scaduta: {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn start_notifier(
    fixture: &Fixture,
    config: NotifierConfig,
) -> (CancellationToken, tokio::task::JoinHandle<()>) {
    let token = CancellationToken::new();
    let handle = tokio::spawn(run_voicemail_notifier(
        fixture.ctx.clone(),
        fixture.root.clone(),
        config,
        token.clone(),
    ));
    (token, handle)
}

async fn stop(notifier: (CancellationToken, tokio::task::JoinHandle<()>)) {
    notifier.0.cancel();
    tokio::time::timeout(Duration::from_secs(10), notifier.1)
        .await
        .expect("il task si ferma con lo spegnimento")
        .unwrap();
}

// ---------------------------------------------------------------------------
// Test
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn new_message_sends_one_email_with_attachment() {
    let fixture = fixture().await;
    let smtp = FakeSmtp::start(Mode::Accept).await;
    set_tenant_smtp(&fixture.db, &smtp.settings())
        .await
        .unwrap();
    insert_box(&fixture.db, "100", true, false).await;
    // Scansione di sicurezza lontana: il messaggio arriva per l'osservatore
    // dei file.
    let config = NotifierConfig {
        scan_every: Duration::from_secs(60),
        ..quick_config(Duration::from_secs(60))
    };
    let notifier = start_notifier(&fixture, config);
    tokio::time::sleep(Duration::from_millis(500)).await;

    let key = put_message(&fixture.root, "100", 0, now_s(), "Mario Rossi");

    wait_until("un'email ricevuta", Duration::from_secs(15), || {
        !smtp.received().is_empty()
    })
    .await;
    // Altri eventi dello spool non la rispediscono.
    fs::write(inbox(&fixture.root, "100").join("README"), "x").unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    stop(notifier).await;

    let received = smtp.received();
    assert_eq!(received.len(), 1, "una sola email");
    let email = &received[0];
    assert!(email.contains("To: titolare@example.com"), "{email}");
    assert!(email.contains("From: centralino@example.com"), "{email}");
    assert!(
        email.contains("Subject: Nuovo messaggio vocale nella casella 100"),
        "{email}"
    );
    assert!(email.contains("Content-Disposition: attachment"), "{email}");
    assert!(email.contains("messaggio.wav"), "{email}");
    assert!(email.contains("audio/wav"), "{email}");
    let encoded = base64::engine::general_purpose::STANDARD.encode(AUDIO);
    assert!(email.contains(&encoded), "allegato con l'audio: {email}");
    assert_eq!(
        notification(&fixture.db, &key).await.status,
        NotificationStatus::Sent
    );
    // Il messaggio resta nella casella.
    assert_eq!(messages(&fixture.root, "100"), 1);
}

#[tokio::test]
async fn smtp_down_retries_then_fails_and_keeps_the_message() {
    assert_eq!(
        RETRY_DELAYS,
        [
            Duration::from_secs(60),
            Duration::from_secs(5 * 60),
            Duration::from_secs(30 * 60),
            Duration::from_secs(2 * 60 * 60),
        ]
    );
    assert_eq!(SCAN_EVERY, Duration::from_secs(60));
    let fixture = fixture().await;
    let smtp = FakeSmtp::start(Mode::Reject(451)).await;
    set_tenant_smtp(&fixture.db, &smtp.settings())
        .await
        .unwrap();
    insert_box(&fixture.db, "100", true, false).await;
    let key = put_message(&fixture.root, "100", 0, now_s(), "Mario Rossi");

    assert_eq!(
        scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
            .await
            .unwrap(),
        1
    );
    // Primo tentativo, subito.
    let t0 = after(1);
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        t0,
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    let pending = notification(&fixture.db, &key).await;
    assert_eq!(pending.status, NotificationStatus::Pending);
    assert_eq!(pending.attempt, 1);
    assert_eq!(
        pending.next_at.timestamp_millis(),
        t0.timestamp_millis() + 60_000
    );
    // Prima di un minuto non si ritenta.
    let early = DateTime::from_millis(t0.timestamp_millis() + 59_000);
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        early,
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    assert_eq!(smtp.attempts(), 1);

    // Ritentativi a 1 min, 5 min, 30 min e 2 h (un 5xx a metà non cambia la
    // tabella), poi «fallito».
    let mut at = t0.timestamp_millis();
    for (retry, delay) in RETRY_DELAYS.iter().enumerate() {
        if retry == 2 {
            smtp.set_mode(Mode::Reject(554));
        }
        at += i64::try_from(delay.as_millis()).unwrap();
        deliver_due(
            &fixture.ctx,
            &fixture.root,
            &fixture.slug,
            DateTime::from_millis(at),
            &RETRY_DELAYS,
        )
        .await
        .unwrap();
        let state = notification(&fixture.db, &key).await;
        assert_eq!(state.attempt as usize, (retry + 2).min(4), "{state:?}");
    }
    let failed = notification(&fixture.db, &key).await;
    assert_eq!(failed.status, NotificationStatus::Failed);
    assert_eq!(smtp.attempts(), 5);
    // Fallito resta fallito: niente altri tentativi, nemmeno dopo una
    // scansione.
    scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
        .await
        .unwrap();
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        DateTime::from_millis(at + 86_400_000),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    assert_eq!(smtp.attempts(), 5);
    assert!(smtp.received().is_empty());
    // Il messaggio resta nella casella.
    assert_eq!(messages(&fixture.root, "100"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restart_does_not_resend() {
    let fixture = fixture().await;
    let smtp = FakeSmtp::start(Mode::Reject(421)).await;
    set_tenant_smtp(&fixture.db, &smtp.settings())
        .await
        .unwrap();
    insert_box(&fixture.db, "100", true, false).await;

    // Il messaggio arriva con SMTP giù.
    let first = start_notifier(&fixture, quick_config(Duration::from_secs(2)));
    let key = put_message(&fixture.root, "100", 0, now_s(), "Mario Rossi");
    wait_until("primo tentativo", Duration::from_secs(15), || {
        smtp.attempts() >= 1
    })
    .await;
    stop(first).await;
    let pending = notification(&fixture.db, &key).await;
    assert_eq!(pending.status, NotificationStatus::Pending);
    assert!(smtp.received().is_empty());

    // SMTP torna su e `yggdrasil` riparte: l'avviso parte una volta.
    smtp.set_mode(Mode::Accept);
    let second = start_notifier(&fixture, quick_config(Duration::from_secs(2)));
    wait_until("email dopo il riavvio", Duration::from_secs(15), || {
        !smtp.received().is_empty()
    })
    .await;
    // Molte scansioni dopo l'invio non la ripetono.
    tokio::time::sleep(Duration::from_secs(2)).await;
    stop(second).await;
    assert_eq!(smtp.received().len(), 1);

    // Un altro riavvio non la ripete.
    let third = start_notifier(&fixture, quick_config(Duration::from_secs(2)));
    tokio::time::sleep(Duration::from_secs(2)).await;
    stop(third).await;
    assert_eq!(smtp.received().len(), 1);
    assert_eq!(
        notification(&fixture.db, &key).await.status,
        NotificationStatus::Sent
    );
    // Il messaggio resta.
    assert_eq!(messages(&fixture.root, "100"), 1);
}

#[tokio::test]
async fn delete_after_email_only_on_success() {
    let fixture = fixture().await;
    let smtp = FakeSmtp::start(Mode::Reject(451)).await;
    set_tenant_smtp(&fixture.db, &smtp.settings())
        .await
        .unwrap();
    insert_box(&fixture.db, "100", true, true).await;
    let origtime = now_s();
    let first = put_message(&fixture.root, "100", 0, origtime, "Mario Rossi");
    let second = put_message(&fixture.root, "100", 1, origtime + 1, "Anna Bianchi");
    scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
        .await
        .unwrap();

    // Invio fallito: i messaggi restano.
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        after(1),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    assert_eq!(messages(&fixture.root, "100"), 2);

    // Il secondo messaggio sparisce prima dell'invio (ascoltato e cancellato
    // dal telefono): l'avviso parte senza allegato e senza errori.
    let mailbox = Mailbox::new(&fixture.root, "acme", "100").unwrap();
    assert!(spool::delete(&mailbox, &second).unwrap());

    // Invio riuscito: il primo messaggio si cancella.
    smtp.set_mode(Mode::Accept);
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        after(120),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    assert_eq!(smtp.received().len(), 2);
    assert_eq!(
        notification(&fixture.db, &first).await.status,
        NotificationStatus::Sent
    );
    assert_eq!(
        notification(&fixture.db, &second).await.status,
        NotificationStatus::Sent
    );
    assert_eq!(messages(&fixture.root, "100"), 0);
    let with_attachment = smtp
        .received()
        .iter()
        .filter(|email| email.contains("Content-Disposition: attachment"))
        .count();
    assert_eq!(
        with_attachment, 1,
        "solo il messaggio presente ha l'allegato"
    );
}

#[tokio::test]
async fn delete_after_email_keeps_the_message_without_audio() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = fixture().await;
    let smtp = FakeSmtp::start(Mode::Accept).await;
    set_tenant_smtp(&fixture.db, &smtp.settings())
        .await
        .unwrap();
    // Casella con l'allegato e la cancellazione: l'audio non si legge.
    insert_box(&fixture.db, "100", true, true).await;
    let unreadable = put_message(&fixture.root, "100", 0, now_s(), "Mario Rossi");
    let wav = inbox(&fixture.root, "100").join("msg0000.wav");
    fs::set_permissions(&wav, fs::Permissions::from_mode(0o000)).unwrap();
    // Casella con la cancellazione ma senza l'allegato.
    insert_box(&fixture.db, "200", false, true).await;
    let no_attach = put_message(&fixture.root, "200", 0, now_s(), "Anna Bianchi");
    scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
        .await
        .unwrap();

    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        after(1),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    fs::set_permissions(&wav, fs::Permissions::from_mode(0o644)).unwrap();

    // Gli avvisi partono senza audio e i messaggi restano nella casella.
    assert_eq!(smtp.received().len(), 2);
    assert!(
        smtp.received()
            .iter()
            .all(|email| !email.contains("Content-Disposition: attachment"))
    );
    for key in [&unreadable, &no_attach] {
        assert_eq!(
            notification(&fixture.db, key).await.status,
            NotificationStatus::Sent
        );
    }
    assert_eq!(messages(&fixture.root, "100"), 1, "audio non leggibile");
    assert_eq!(messages(&fixture.root, "200"), 1, "allegato disattivato");
}

/// Server SMTP che accetta la connessione e poi tace: il client aspetta il
/// saluto fino al suo timeout.
async fn silent_smtp() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });
    addr
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_smtp_does_not_delay_other_tenants() {
    let fixture = fixture().await;
    // `acme`, il primo tenant dell'elenco, ha un server che non risponde.
    let silent = silent_smtp().await;
    let mut settings = FakeSmtp::start(Mode::Accept).await.settings();
    settings.port = silent.port();
    set_tenant_smtp(&fixture.db, &settings).await.unwrap();
    insert_box(&fixture.db, "100", false, false).await;
    for index in 0..3 {
        put_message(
            &fixture.root,
            "100",
            index,
            now_s() + i64::from(index),
            "Mario Rossi",
        );
    }
    // `beta` ha un server che funziona.
    fixture
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "beta".to_string(),
            display_name: "Beta".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    yggdrasil_server::migrate_tenants(&fixture.ctx)
        .await
        .unwrap();
    let beta = fixture.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    let smtp = FakeSmtp::start(Mode::Accept).await;
    set_tenant_smtp(&beta, &smtp.settings()).await.unwrap();
    insert_box(&beta, "200", false, false).await;
    let origtime = now_s();
    put_message_in(&fixture.root, "beta", "200", 0, origtime, "Anna Bianchi");

    let notifier = start_notifier(&fixture, quick_config(Duration::from_secs(60)));
    // Senza l'invio per tenant, `beta` aspetterebbe almeno 30 s per ogni
    // avviso di `acme`.
    let started = tokio::time::Instant::now();
    wait_until(
        "email di beta mentre acme non risponde",
        Duration::from_secs(10),
        || !smtp.received().is_empty(),
    )
    .await;
    assert!(started.elapsed() < Duration::from_secs(10));
    // Un secondo messaggio di `beta` arriva anche lui, mentre `acme` è
    // ancora fermo sul primo invio.
    put_message_in(
        &fixture.root,
        "beta",
        "200",
        1,
        origtime + 1,
        "Anna Bianchi",
    );
    wait_until("seconda email di beta", Duration::from_secs(10), || {
        smtp.received().len() >= 2
    })
    .await;

    // Lo spegnimento non aspetta il server che tace, e gli avvisi di `acme`
    // restano da spedire (si ritentano al riavvio).
    let stopping = tokio::time::Instant::now();
    stop(notifier).await;
    assert!(stopping.elapsed() < Duration::from_secs(5));
    let pending = yggdrasil_telephony::voicemail::due_notifications(&fixture.db, after(1))
        .await
        .unwrap();
    assert_eq!(pending.len(), 3, "gli avvisi di acme restano in coda");
    assert!(
        pending
            .iter()
            .all(|n| n.status == NotificationStatus::Pending)
    );
}

#[tokio::test]
async fn tenant_without_smtp_uses_platform_then_not_configured() {
    let fixture = fixture().await;
    let platform = FakeSmtp::start(Mode::Accept).await;
    set_platform_smtp(&fixture.ctx.control(), &platform.settings())
        .await
        .unwrap();
    insert_box(&fixture.db, "100", false, false).await;
    let first = put_message(&fixture.root, "100", 0, now_s(), "Mario Rossi");
    scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
        .await
        .unwrap();
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        after(1),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    assert_eq!(platform.received().len(), 1, "spedita dalla piattaforma");
    assert!(
        !platform.received()[0].contains("Content-Disposition: attachment"),
        "senza allegato se la casella non lo chiede"
    );
    assert_eq!(
        notification(&fixture.db, &first).await.status,
        NotificationStatus::Sent
    );

    // Senza nessun server: «non configurato», senza ritentativi.
    assert!(clear_platform_smtp(&fixture.ctx.control()).await.unwrap());
    let second = put_message(&fixture.root, "100", 1, now_s() + 1, "Anna Bianchi");
    scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
        .await
        .unwrap();
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        after(1),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    let state = notification(&fixture.db, &second).await;
    assert_eq!(state.status, NotificationStatus::NotConfigured);
    assert_eq!(state.attempt, 0);
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        after(86_400),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    assert_eq!(
        notification(&fixture.db, &second).await.status,
        NotificationStatus::NotConfigured
    );
    assert_eq!(platform.attempts(), 1);
    assert_eq!(messages(&fixture.root, "100"), 2);
}

#[test]
fn template_placeholders_are_filled() {
    let received = jiff::Timestamp::from_second(1_795_587_475)
        .unwrap()
        .to_zoned(jiff::tz::TimeZone::get("Europe/Rome").unwrap());
    let meta = EmailMeta {
        mailbox: "100".to_string(),
        // Un valore con un segnaposto dentro non si sostituisce di nuovo.
        caller: "\"{date}\" <200>".to_string(),
        duration_s: 75,
        received,
    };
    let template = EmailTemplate {
        subject: "Casella {mailbox}\r\nBcc: altri@example.com".to_string(),
        body: "{mailbox}|{caller}|{duration}|{date}|{sconosciuto}|{".to_string(),
    };

    let (subject, body) = render_template(&template, &meta);

    assert_eq!(subject, "Casella 100  Bcc: altri@example.com");
    assert_eq!(
        body,
        "100|\"{date}\" <200>|1:15|25/11/2026 07:17|{sconosciuto}|{"
    );

    // Il modello predefinito è in italiano e usa tutti i segnaposti.
    let default = EmailTemplate::default();
    let (subject, body) = render_template(&default, &meta);
    assert_eq!(subject, "Nuovo messaggio vocale nella casella 100");
    assert!(body.contains("Hai un nuovo messaggio vocale nella casella 100."));
    assert!(body.contains("Chiamante: \"{date}\" <200>"));
    assert!(body.contains("Durata: 1:15"));
    assert!(body.contains("Ricevuto il: 25/11/2026 07:17"));
}

#[tokio::test]
async fn custom_template_and_messages_before_the_email_are_skipped() {
    let fixture = fixture().await;
    let smtp = FakeSmtp::start(Mode::Accept).await;
    set_tenant_smtp(&fixture.db, &smtp.settings())
        .await
        .unwrap();
    set_email_template(
        &fixture.db,
        &EmailTemplate {
            subject: "Segreteria {mailbox}".to_string(),
            body: "Durata {duration}".to_string(),
        },
    )
    .await
    .unwrap();
    // Casella salvata dal servizio: l'email appena impostata fissa
    // `email_since` a adesso.
    yggdrasil_telephony::extension::create_extension(&fixture.db, "100", "Mario", "acme")
        .await
        .unwrap();
    let mut mailbox = VoicemailBox::new("100");
    mailbox.enabled = true;
    mailbox.pin = Secret::new("4711");
    mailbox.email = Some("titolare@example.com".to_string());
    yggdrasil_telephony::voicemail::set_box(&fixture.db, &mailbox)
        .await
        .unwrap();
    // Un messaggio di ieri era già nello spool: nessun avviso.
    let old = put_message(&fixture.root, "100", 0, now_s() - 86_400, "Vecchio");
    let new = put_message(&fixture.root, "100", 1, now_s() + 1, "Nuovo");
    assert_eq!(
        scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
            .await
            .unwrap(),
        1
    );
    assert!(get_notification(&fixture.db, &old).await.unwrap().is_none());
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        after(1),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    let received = smtp.received();
    assert_eq!(received.len(), 1);
    assert!(
        received[0].contains("Subject: Segreteria 100"),
        "{}",
        received[0]
    );
    assert!(received[0].contains("Durata 1:15"), "{}", received[0]);
    assert_eq!(
        notification(&fixture.db, &new).await.status,
        NotificationStatus::Sent
    );

    // Una casella con email salvata prima del campo: la prima scansione
    // fissa `email_since` e non avvisa i messaggi già presenti.
    let mut legacy = VoicemailBox::new("200");
    legacy.enabled = true;
    legacy.pin = Secret::new("4711");
    legacy.email = Some("altro@example.com".to_string());
    fixture
        .db
        .collection::<VoicemailBox>(VOICEMAIL_BOXES_COLLECTION)
        .insert_one(legacy)
        .await
        .unwrap();
    put_message(&fixture.root, "200", 0, now_s() - 10, "Prima");
    assert_eq!(
        scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn send_test_uses_the_tenant_server_then_the_platform() {
    let fixture = fixture().await;
    assert!(matches!(
        send_test(&fixture.ctx, &fixture.slug).await,
        Err(MailError::NotConfigured)
    ));
    let platform = FakeSmtp::start(Mode::Accept).await;
    set_platform_smtp(&fixture.ctx.control(), &platform.settings())
        .await
        .unwrap();
    send_test(&fixture.ctx, &fixture.slug).await.unwrap();
    assert_eq!(platform.received().len(), 1);
    let tenant = FakeSmtp::start(Mode::Reject(550)).await;
    set_tenant_smtp(&fixture.db, &tenant.settings())
        .await
        .unwrap();
    assert!(matches!(
        send_test(&fixture.ctx, &fixture.slug).await,
        Err(MailError::Smtp(_))
    ));
    assert_eq!(tenant.attempts(), 1);
    assert_eq!(platform.received().len(), 1);
    let email = &platform.received()[0];
    assert!(email.contains("To: centralino@example.com"), "{email}");
}

/// Contatori delle operazioni di MongoDB (`serverStatus.opcounters`):
/// inserimenti e letture.
async fn opcounters(ctx: &MongoContext) -> (i64, i64) {
    let status = ctx
        .control()
        .run_command(mongodb::bson::doc! { "serverStatus": 1 })
        .await
        .unwrap();
    let counters = status.get_document("opcounters").unwrap();
    let read = |name: &str| match counters.get(name) {
        Some(mongodb::bson::Bson::Int32(value)) => i64::from(*value),
        Some(mongodb::bson::Bson::Int64(value)) => *value,
        other => panic!("opcounters.{name}: {other:?}"),
    };
    (read("insert"), read("query"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn own_reads_do_not_wake_the_scan() {
    let fixture = fixture().await;
    let smtp = FakeSmtp::start(Mode::Accept).await;
    set_tenant_smtp(&fixture.db, &smtp.settings())
        .await
        .unwrap();
    insert_box(&fixture.db, "100", true, false).await;
    put_message(&fixture.root, "100", 0, now_s(), "Mario Rossi");
    // Scansione e controllo della coda lontani: resta solo l'osservatore.
    let config = NotifierConfig {
        scan_every: Duration::from_secs(60),
        deliver_every: Duration::from_secs(60),
        settle: Duration::from_millis(200),
        retry_delays: RETRY_DELAYS.to_vec(),
    };
    let notifier = start_notifier(&fixture, config);
    // La prima scansione, all'avvio, avvisa il messaggio (e legge l'audio).
    wait_until(
        "email della prima scansione",
        Duration::from_secs(15),
        || !smtp.received().is_empty(),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;

    // Le letture dello spool fatte dal task (apertura di INBOX e dei file)
    // non sono messaggi nuovi: nessuna altra scansione in 3 s.
    let before = opcounters(&fixture.ctx).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let after_wait = opcounters(&fixture.ctx).await;
    stop(notifier).await;
    assert_eq!(
        after_wait.0, before.0,
        "nessun accodamento ripetuto: {before:?} -> {after_wait:?}"
    );
    assert!(
        after_wait.1 - before.1 < 3,
        "nessuna scansione ripetuta: {before:?} -> {after_wait:?}"
    );
    assert_eq!(smtp.received().len(), 1);
}

/// Buffer in cui un subscriber di `tracing` scrive i log del test.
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

#[tokio::test]
async fn logs_never_contain_the_caller_or_the_password() {
    const PASSWORD: &str = "parola-segretissima-42";
    let fixture = fixture().await;
    let smtp = FakeSmtp::start(Mode::Reject(451)).await;
    let mut settings = smtp.settings();
    settings.user = "centralino".to_string();
    settings.password = Secret::new(PASSWORD);
    set_tenant_smtp(&fixture.db, &settings).await.unwrap();
    insert_box(&fixture.db, "2468", true, true).await;

    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_ansi(false)
        // Senza orario: i microsecondi potrebbero contenere «2468».
        .without_time()
        .with_max_level(tracing::Level::TRACE)
        .finish();
    // Subscriber globale, non `set_default`: con gli altri test dello stesso
    // binario in parallelo, un callsite toccato prima senza subscriber resta
    // spento per il subscriber del thread e i suoi warn non arrivano al
    // buffer. Il globale ricalcola l'interesse di ogni callsite e raccoglie
    // anche i thread di `spawn_blocking` (e i log degli altri test, che non
    // devono contenere questi dati comunque).
    tracing::subscriber::set_global_default(subscriber).expect("un solo subscriber globale");

    // Invio fallito, poi riuscito con l'audio sparito (warn), poi «non
    // configurato».
    let first = put_message(&fixture.root, "2468", 0, now_s(), "Mario Rossi");
    scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
        .await
        .unwrap();
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        after(1),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    // Destinatario rifiutato: la risposta del server ripete l'indirizzo.
    smtp.set_mode(Mode::RejectRecipient);
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        after(120),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    assert_eq!(notification(&fixture.db, &first).await.attempt, 2);
    fs::remove_file(inbox(&fixture.root, "2468").join("msg0000.wav")).unwrap();
    smtp.set_mode(Mode::Accept);
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        after(1000),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();
    assert_eq!(
        notification(&fixture.db, &first).await.status,
        NotificationStatus::Sent
    );
    assert_eq!(smtp.state.lock().unwrap().auth.len(), 3, "autenticato");
    yggdrasil_telephony::settings::clear_tenant_smtp(&fixture.db)
        .await
        .unwrap();
    put_message(&fixture.root, "2468", 0, now_s() + 1, "Anna Bianchi");
    scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
        .await
        .unwrap();
    deliver_due(
        &fixture.ctx,
        &fixture.root,
        &fixture.slug,
        after(1),
        &RETRY_DELAYS,
    )
    .await
    .unwrap();

    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(
        text.contains("WARN"),
        "i casi d'errore scrivono nel log: {text}"
    );
    // Dell'errore SMTP restano il tipo e il codice, non il testo della
    // risposta.
    assert!(text.contains("tentativo 1"), "rifiuto 451 nel log: {text}");
    assert!(text.contains("550"), "codice del rifiuto nel log: {text}");
    assert!(
        text.contains("audio del messaggio vocale assente"),
        "audio assente nel log: {text}"
    );
    assert!(!text.contains("Recipient address rejected"), "{text}");
    for secret in [
        PASSWORD,
        "Mario",
        "Rossi",
        "Anna",
        "Bianchi",
        "3331234567",
        "2468",
        "titolare@example.com",
    ] {
        assert!(!text.contains(secret), "«{secret}» nei log: {text}");
    }
}

/// Due scansioni sugli stessi 3 messaggi: 3 avvisi scritti in tutto, non 3
/// più 3 tentativi respinti dall'indice unico.
#[tokio::test]
async fn rescan_inserts_only_new() {
    let inserted = Arc::new(Mutex::new(0usize));
    let seen = inserted.clone();
    let handler = EventHandler::callback(move |event: CommandEvent| {
        if let CommandEvent::Started(started) = event
            && started.command_name == "insert"
            && started.command.get_str("insert").ok() == Some("voicemail_notifications")
        {
            let documents = started
                .command
                .get_array("documents")
                .map_or(0, |documents| documents.len());
            *seen.lock().unwrap() += documents;
        }
    });
    let fixture = fixture_with(Some(handler)).await;
    insert_box(&fixture.db, "100", false, false).await;
    for index in 0..3 {
        let caller = format!("Chiamante {index}");
        put_message(&fixture.root, "100", index, now_s(), &caller);
    }

    let first = scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
        .await
        .unwrap();
    let second = scan_tenant(&fixture.ctx, &fixture.root, &fixture.slug)
        .await
        .unwrap();

    assert_eq!((first, second), (3, 0));
    assert_eq!(*inserted.lock().unwrap(), 3, "avvisi scritti");
}
