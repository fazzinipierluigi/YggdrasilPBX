//! Rilevamento delle intrusioni senza MongoDB: parser di `security.log`,
//! contatori e decisioni del rilevatore, lettore in coda e rigenerazione
//! distanziata dell'ACL.

use std::io::Write;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use yggdrasil_server::security::acl_refresh::AclRefresher;
use yggdrasil_server::security::{
    Detector, FirewallSnapshot, Observation, Outcome, SecEvent, SecEventKind, SecurityShared,
    parse_security_line, seclog,
};
use yggdrasil_telephony::security::{
    BanRule, BanScope, Cidr, NetworkEntry, RuleId, RuleSettings, SecuritySettings, Zone,
};

const FIXTURE: &str = include_str!("fixtures/security/asterisk22-security.log");

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn event(kind: SecEventKind, address: &str, account: &str) -> SecEvent {
    // Stessa derivazione del parser: passa da una riga vera.
    let name = match kind {
        SecEventKind::BadPassword => "ChallengeResponseFailed",
        SecEventKind::UnknownAccount => "InvalidAccountID",
        SecEventKind::FailedAclGlobal | SecEventKind::FailedAclEndpoint => "FailedACL",
        SecEventKind::SuccessfulAuth => "SuccessfulAuth",
    };
    let acl = match kind {
        SecEventKind::FailedAclGlobal => ",ACLName=\"ygg-firewall\"",
        SecEventKind::FailedAclEndpoint => ",ACLName=\"not_match_endpoint_acl\"",
        _ => "",
    };
    let line = format!(
        "[2026-12-01 07:34:15.575] SECURITY[93] res_security_log.c: SecurityEvent=\"{name}\",\
         EventTV=\"2026-12-01T07:34:15.575+0000\",Severity=\"Error\",Service=\"PJSIP\",\
         EventVersion=\"1\",AccountID=\"{account}\",SessionID=\"abc\",\
         LocalAddress=\"IPV4/UDP/10.1.2.10/5060\",RemoteAddress=\"IPV4/UDP/{address}/5060\"{acl}"
    );
    parse_security_line(&line).expect("riga di prova valida")
}

fn sip(kind: SecEventKind, address: &str, account: &str) -> Observation {
    Observation::Sip(event(kind, address, account))
}

fn drive(
    detector: &mut Detector,
    obs: Observation,
    now: Instant,
    snap: &FirewallSnapshot,
    settings: &SecuritySettings,
) -> Outcome {
    detector.observe(obs, now, snap, settings)
}

// ------------------------------------------------------------ parser ----

#[test]
fn parses_the_real_asterisk_22_lines() {
    let events: Vec<SecEvent> = FIXTURE.lines().filter_map(parse_security_line).collect();
    let count = |kind| events.iter().filter(|e| e.kind == kind).count();

    // 27 righe: il banner, 10 sfide e 2 `ChallengeResponseFailed` con
    // `AccountID="<unknown>"` non sono eventi che contano.
    assert_eq!(events.len(), 14);
    assert_eq!(count(SecEventKind::SuccessfulAuth), 4);
    assert_eq!(count(SecEventKind::BadPassword), 3);
    assert_eq!(count(SecEventKind::UnknownAccount), 3);
    assert_eq!(count(SecEventKind::FailedAclEndpoint), 4);
    assert_eq!(count(SecEventKind::FailedAclGlobal), 0);
    let first = events[0];
    assert_eq!(first.kind, SecEventKind::SuccessfulAuth);
    assert_eq!(first.ip, ip("10.1.2.4"));
}

#[test]
fn remote_address_v4_v6_udp_tcp() {
    let line = |remote: &str| {
        format!(
            "[2026-12-01 07:34:15.575] SECURITY[93] res_security_log.c: \
             SecurityEvent=\"InvalidAccountID\",AccountID=\"999\",RemoteAddress=\"{remote}\""
        )
    };
    for (remote, expected) in [
        ("IPV4/UDP/1.2.3.4/5060", "1.2.3.4"),
        ("IPV4/TCP/203.0.113.9/40000", "203.0.113.9"),
        ("IPV6/UDP/fd00:5ec::4/41141", "fd00:5ec::4"),
        ("IPV6/TCP/2001:db8::7/35867", "2001:db8::7"),
        // IPv4 dentro IPv6: stesso IP dell'IPv4.
        ("IPV6/UDP/::ffff:203.0.113.7/5060", "203.0.113.7"),
    ] {
        let parsed = parse_security_line(&line(remote)).expect(remote);
        assert_eq!(parsed.ip, ip(expected), "{remote}");
    }
    assert!(parse_security_line(&line("garbage")).is_none());
    assert!(parse_security_line(&line("IPV4/UDP/not-an-ip/5060")).is_none());
}

#[test]
fn account_id_never_leaves_the_parser() {
    // `SecEvent` è `Copy` e contiene solo tipo, IP e un hash: nessuna stringa
    // può portare l'account fuori dal parser. Il test lo verifica sul
    // dettaglio: lo stesso account dà lo stesso hash, e il testo non compare
    // nella forma di debug.
    let a = event(SecEventKind::UnknownAccount, "1.2.3.4", "segretissimo-4711");
    let b = event(SecEventKind::UnknownAccount, "5.6.7.8", "segretissimo-4711");
    let c = event(SecEventKind::UnknownAccount, "1.2.3.4", "altro-account");
    assert_eq!(a.account_hash, b.account_hash);
    assert_ne!(a.account_hash, c.account_hash);
    let shown = format!("{a:?}");
    assert!(!shown.contains("segretissimo"), "{shown}");
    fn is_copy<T: Copy>() {}
    is_copy::<SecEvent>();
}

// ---------------------------------------------------------- rilevatore ----

#[test]
fn five_bad_passwords_ban_sip_for_one_hour() {
    let settings = SecuritySettings::default();
    let snap = FirewallSnapshot::default();
    let mut detector = Detector::new();
    let now = Instant::now();
    for _ in 0..4 {
        let outcome = drive(
            &mut detector,
            sip(SecEventKind::BadPassword, "198.51.100.7", "100"),
            now,
            &snap,
            &settings,
        );
        assert_eq!(outcome, Outcome::Counted);
    }
    let outcome = drive(
        &mut detector,
        sip(SecEventKind::BadPassword, "198.51.100.7", "100"),
        now,
        &snap,
        &settings,
    );
    assert_eq!(
        outcome,
        Outcome::Ban {
            rule: BanRule::SipPassword,
            scope: BanScope::Sip
        }
    );
    // Il contatore dell'IP riparte da zero.
    let again = drive(
        &mut detector,
        sip(SecEventKind::BadPassword, "198.51.100.7", "100"),
        now,
        &snap,
        &settings,
    );
    assert_eq!(again, Outcome::Counted);
    // La durata di un'ora è delle impostazioni: base 3600 s.
    assert_eq!(settings.ban_base_s, 3600);
}

#[test]
fn successful_auth_multiplies_the_threshold_by_four() {
    let settings = SecuritySettings::default();
    let snap = FirewallSnapshot::default();
    let mut detector = Detector::new();
    let now = Instant::now();
    assert_eq!(
        drive(
            &mut detector,
            sip(SecEventKind::SuccessfulAuth, "198.51.100.8", "100"),
            now,
            &snap,
            &settings
        ),
        Outcome::Remembered
    );
    for attempt in 1..20 {
        let outcome = drive(
            &mut detector,
            sip(SecEventKind::BadPassword, "198.51.100.8", "100"),
            now,
            &snap,
            &settings,
        );
        assert_eq!(outcome, Outcome::Counted, "tentativo {attempt}");
    }
    let outcome = drive(
        &mut detector,
        sip(SecEventKind::BadPassword, "198.51.100.8", "100"),
        now,
        &snap,
        &settings,
    );
    assert!(matches!(outcome, Outcome::Ban { .. }), "{outcome:?}");

    // Un altro IP senza autenticazioni riuscite resta a 5.
    let mut other = Detector::new();
    for _ in 0..4 {
        drive(
            &mut other,
            sip(SecEventKind::BadPassword, "198.51.100.9", "100"),
            now,
            &snap,
            &settings,
        );
    }
    assert!(matches!(
        drive(
            &mut other,
            sip(SecEventKind::BadPassword, "198.51.100.9", "100"),
            now,
            &snap,
            &settings
        ),
        Outcome::Ban { .. }
    ));
}

#[test]
fn three_distinct_unknown_accounts_ban_for_scan() {
    let settings = SecuritySettings::default();
    let snap = FirewallSnapshot::default();
    let mut detector = Detector::new();
    let now = Instant::now();
    let kinds: Vec<Outcome> = ["900", "901", "902"]
        .iter()
        .map(|account| {
            drive(
                &mut detector,
                sip(SecEventKind::UnknownAccount, "198.51.100.10", account),
                now,
                &snap,
                &settings,
            )
        })
        .collect();
    assert_eq!(kinds[0], Outcome::Counted);
    assert_eq!(kinds[1], Outcome::Counted);
    assert_eq!(
        kinds[2],
        Outcome::Ban {
            rule: BanRule::SipScan,
            scope: BanScope::Sip
        }
    );
}

#[test]
fn same_unknown_account_three_times_does_not_ban_for_scan() {
    let settings = SecuritySettings::default();
    let snap = FirewallSnapshot::default();
    let mut detector = Detector::new();
    let now = Instant::now();
    for _ in 0..10 {
        let outcome = drive(
            &mut detector,
            sip(SecEventKind::UnknownAccount, "198.51.100.11", "900"),
            now,
            &snap,
            &settings,
        );
        assert_eq!(outcome, Outcome::Counted);
    }
}

#[test]
fn global_failed_acl_does_not_count() {
    let settings = SecuritySettings::default();
    let snap = FirewallSnapshot::default();
    let mut detector = Detector::new();
    let now = Instant::now();
    for _ in 0..50 {
        let outcome = drive(
            &mut detector,
            sip(SecEventKind::FailedAclGlobal, "198.51.100.12", "300"),
            now,
            &snap,
            &settings,
        );
        assert_eq!(outcome, Outcome::IgnoredGlobalAcl);
    }
}

#[test]
fn endpoint_failed_acl_counts_as_password() {
    let settings = SecuritySettings::default();
    let snap = FirewallSnapshot::default();
    let mut detector = Detector::new();
    let now = Instant::now();
    let mut last = Outcome::Counted;
    for _ in 0..5 {
        last = drive(
            &mut detector,
            sip(SecEventKind::FailedAclEndpoint, "198.51.100.13", "300"),
            now,
            &snap,
            &settings,
        );
    }
    assert_eq!(
        last,
        Outcome::Ban {
            rule: BanRule::SipPassword,
            scope: BanScope::Sip
        }
    );
}

#[test]
fn trusted_ip_is_counted_as_ignored_never_banned() {
    let settings = SecuritySettings {
        networks: vec![NetworkEntry {
            network: Cidr::parse("192.0.2.0/24").unwrap(),
            zone: Zone::Trusted,
            note: None,
        }],
        ..SecuritySettings::default()
    };
    let snap = FirewallSnapshot::build(&settings, &[], &[ip("203.0.113.50")]);
    let mut detector = Detector::new();
    let now = Instant::now();
    for address in ["192.0.2.5", "127.0.0.1", "203.0.113.50"] {
        for _ in 0..30 {
            let outcome = drive(
                &mut detector,
                sip(SecEventKind::BadPassword, address, "100"),
                now,
                &snap,
                &settings,
            );
            assert_eq!(outcome, Outcome::IgnoredTrusted, "{address}");
        }
        let web = drive(
            &mut detector,
            Observation::WebLogin(ip(address)),
            now,
            &snap,
            &settings,
        );
        assert_eq!(web, Outcome::IgnoredTrusted, "{address}");
    }
    // L'evento resta visibile nella pagina «Eventi».
    assert!(
        detector
            .recent_events()
            .iter()
            .any(|row| row.outcome == Outcome::IgnoredTrusted)
    );
}

#[test]
fn window_slides_and_old_attempts_expire() {
    let settings = SecuritySettings::default();
    let snap = FirewallSnapshot::default();
    let mut detector = Detector::new();
    let start = Instant::now();
    for _ in 0..4 {
        drive(
            &mut detector,
            sip(SecEventKind::BadPassword, "198.51.100.14", "100"),
            start,
            &snap,
            &settings,
        );
    }
    // 11 minuti dopo: i quattro tentativi sono fuori dalla finestra di 10.
    let later = start + Duration::from_secs(11 * 60);
    let outcome = drive(
        &mut detector,
        sip(SecEventKind::BadPassword, "198.51.100.14", "100"),
        later,
        &snap,
        &settings,
    );
    assert_eq!(outcome, Outcome::Counted);
    // Dentro la finestra, invece, il quinto scatta.
    let mut inside = Detector::new();
    for step in 0..5u64 {
        let outcome = drive(
            &mut inside,
            sip(SecEventKind::BadPassword, "198.51.100.15", "100"),
            start + Duration::from_secs(step * 60),
            &snap,
            &settings,
        );
        if step == 4 {
            assert!(matches!(outcome, Outcome::Ban { .. }));
        }
    }
}

#[test]
fn disabled_rule_never_bans() {
    let settings = SecuritySettings {
        sip_password: RuleSettings {
            enabled: false,
            threshold: 5,
            window_min: 10,
        },
        ..SecuritySettings::default()
    };
    let snap = FirewallSnapshot::default();
    let mut detector = Detector::new();
    let now = Instant::now();
    for _ in 0..50 {
        let outcome = drive(
            &mut detector,
            sip(SecEventKind::BadPassword, "198.51.100.16", "100"),
            now,
            &snap,
            &settings,
        );
        assert_eq!(outcome, Outcome::Counted);
    }
}

#[test]
fn ten_web_login_failures_ban_web_only() {
    let settings = SecuritySettings::default();
    let snap = FirewallSnapshot::default();
    let mut detector = Detector::new();
    let now = Instant::now();
    let address = ip("198.51.100.17");
    for _ in 0..9 {
        assert_eq!(
            drive(
                &mut detector,
                Observation::WebLogin(address),
                now,
                &snap,
                &settings
            ),
            Outcome::Counted
        );
    }
    assert_eq!(
        drive(
            &mut detector,
            Observation::WebLogin(address),
            now,
            &snap,
            &settings
        ),
        Outcome::Ban {
            rule: BanRule::WebLogin,
            scope: BanScope::Web
        }
    );
}

#[test]
fn events_keep_the_last_500() {
    let settings = SecuritySettings::default();
    let snap = FirewallSnapshot::default();
    let mut detector = Detector::new();
    let now = Instant::now();
    for index in 0..700u32 {
        // Un IP diverso ogni volta: nessun blocco, solo eventi.
        let address = IpAddr::from([198, 51, (index / 250) as u8, (index % 250) as u8 + 1]);
        drive(
            &mut detector,
            Observation::WebLogin(address),
            now,
            &snap,
            &settings,
        );
    }
    let events = detector.recent_events();
    assert_eq!(events.len(), 500);
    // Il più recente per primo; i 200 più vecchi sono caduti.
    assert_eq!(events[0].ip, IpAddr::from([198, 51, 2, 200]));
    assert_eq!(events[0].source, "web");
    assert_eq!(events[0].rule, Some(RuleId::WebLogin));
    assert_eq!(events[499].ip, IpAddr::from([198, 51, 0, 201]));
}

// ------------------------------------------------------------ lettore ----

fn append(path: &Path, text: &str) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

fn line(account: &str, address: &str) -> String {
    format!(
        "[2026-12-01 07:34:16.154] SECURITY[93] res_security_log.c: \
         SecurityEvent=\"InvalidAccountID\",AccountID=\"{account}\",\
         RemoteAddress=\"IPV4/UDP/{address}/5060\"\n"
    )
}

const FAST: Duration = Duration::from_millis(20);

struct Reader {
    events: mpsc::Receiver<SecEvent>,
    shared: SecurityShared,
    cancel: CancellationToken,
}

fn start_reader(path: &Path) -> Reader {
    let (tx, events) = mpsc::channel(256);
    let shared = SecurityShared::default();
    let cancel = CancellationToken::new();
    tokio::spawn(seclog::run_security_log_reader_every(
        path.to_path_buf(),
        tx,
        shared.clone(),
        cancel.clone(),
        FAST,
    ));
    Reader {
        events,
        shared,
        cancel,
    }
}

impl Reader {
    async fn next(&mut self) -> SecEvent {
        tokio::time::timeout(Duration::from_secs(5), self.events.recv())
            .await
            .expect("evento atteso entro 5 s")
            .expect("canale chiuso")
    }

    /// Nessun altro evento arriva nei prossimi 300 ms.
    async fn quiet(&mut self) {
        let waited = tokio::time::timeout(Duration::from_millis(300), self.events.recv()).await;
        assert!(waited.is_err(), "evento inatteso: {waited:?}");
    }
}

#[tokio::test]
async fn reader_starts_at_end_and_waits_for_missing_file() {
    let dir = tempfile::tempdir().unwrap();

    // File presente alla partenza: le righe vecchie non si rileggono.
    let present = dir.path().join("present.log");
    append(&present, &line("old", "198.51.100.1"));
    let mut reader = start_reader(&present);
    reader.quiet().await;
    append(&present, &line("new", "198.51.100.2"));
    assert_eq!(reader.next().await.ip, ip("198.51.100.2"));
    // Una lettura riuscita aggiorna lo stato osservato.
    assert!(reader.shared.runtime().security_log_read_at.is_some());
    reader.cancel.cancel();

    // File mancante: si attende, e quando compare si legge da capo.
    let missing = dir.path().join("missing.log");
    let mut waiting = start_reader(&missing);
    waiting.quiet().await;
    assert!(waiting.shared.runtime().security_log_read_at.is_none());
    append(&missing, &line("first", "198.51.100.3"));
    assert_eq!(waiting.next().await.ip, ip("198.51.100.3"));
    waiting.cancel.cancel();
}

#[tokio::test]
async fn reader_survives_copy_and_truncate_rotation_without_losing_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("security.log");
    append(&path, &line("a", "198.51.100.1"));
    let mut reader = start_reader(&path);
    reader.quiet().await;

    append(&path, &line("b", "198.51.100.2"));
    assert_eq!(reader.next().await.ip, ip("198.51.100.2"));
    // Righe scritte e subito ruotate (copia in `.1`, poi svuotamento) prima
    // del prossimo giro: il lettore le deve ancora ricevere.
    let rotated = dir.path().join("security.log.1");
    append(&path, &line("c", "198.51.100.3"));
    append(&path, &line("d", "198.51.100.4"));
    std::fs::copy(&path, &rotated).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(0)
        .unwrap();
    append(&path, &line("e", "198.51.100.5"));

    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.push(reader.next().await.ip);
    }
    assert_eq!(
        seen,
        [ip("198.51.100.3"), ip("198.51.100.4"), ip("198.51.100.5")]
    );
    reader.quiet().await;
    reader.cancel.cancel();
}

#[tokio::test]
async fn reader_restarts_on_a_new_inode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("security.log");
    append(&path, &line("a", "198.51.100.1"));
    let mut reader = start_reader(&path);
    reader.quiet().await;

    // Rotazione per rinomina: il vecchio file diventa `.1`, ne nasce uno nuovo.
    append(&path, &line("b", "198.51.100.2"));
    std::fs::rename(&path, dir.path().join("security.log.1")).unwrap();
    append(&path, &line("c", "198.51.100.3"));
    append(&path, &line("d", "198.51.100.4"));

    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.push(reader.next().await.ip);
    }
    assert_eq!(
        seen,
        [ip("198.51.100.2"), ip("198.51.100.3"), ip("198.51.100.4")]
    );
    reader.quiet().await;
    reader.cancel.cancel();
}

#[tokio::test]
async fn reader_ignores_incomplete_lines_until_they_end() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("security.log");
    append(&path, "");
    let mut reader = start_reader(&path);
    // Il lettore parte dalla fine: dev'essere già partito prima delle scritture.
    reader.quiet().await;
    let full = line("a", "198.51.100.9");
    let (head, tail) = full.split_at(full.len() / 2);
    append(&path, head);
    reader.quiet().await;
    append(&path, tail);
    assert_eq!(reader.next().await.ip, ip("198.51.100.9"));
    reader.cancel.cancel();
}

// ------------------------------------------------- rigenerazione ACL ----

#[tokio::test(start_paused = true)]
async fn ban_reloads_are_at_least_5s_apart() {
    let refresher = AclRefresher::new();
    let cancel = CancellationToken::new();
    let reloads = Arc::new(AtomicUsize::new(0));
    let stamps = Arc::new(std::sync::Mutex::new(Vec::<tokio::time::Instant>::new()));

    let task = {
        let refresher = refresher.clone();
        let cancel = cancel.clone();
        let reloads = reloads.clone();
        let stamps = stamps.clone();
        tokio::spawn(async move {
            refresher
                .run(cancel, Duration::from_secs(5), || async {
                    reloads.fetch_add(1, Ordering::SeqCst);
                    stamps.lock().unwrap().push(tokio::time::Instant::now());
                })
                .await;
        })
    };

    // Prima richiesta: parte subito. Tre richieste a raffica poi valgono un
    // solo reload, non prima di 5 s dal precedente.
    refresher.request();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(reloads.load(Ordering::SeqCst), 1);

    refresher.request();
    refresher.request();
    refresher.request();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(reloads.load(Ordering::SeqCst), 1, "troppo presto");
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(
        reloads.load(Ordering::SeqCst),
        2,
        "le tre richieste valgono una"
    );

    // Nessuna richiesta nuova: nessun reload in più.
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(reloads.load(Ordering::SeqCst), 2);

    let stamps = stamps.lock().unwrap().clone();
    assert!(stamps[1] - stamps[0] >= Duration::from_secs(5));
    cancel.cancel();
    task.await.unwrap();
}
