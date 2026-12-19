//! Controllo dell'hardening. Le funzioni di controllo sono pure; solo
//! `cli_without_runtime_reports_unverifiable_as_warnings` usa MongoDB.

use crate::common;

use std::net::IpAddr;
use std::path::PathBuf;
use yggdrasil_server::Mode;
use yggdrasil_server::scripts::sandbox::{SandboxState, SandboxStatus};
use yggdrasil_server::security::RuntimeStatus;
use yggdrasil_server::security::check::{
    BackupCheckInput, CHECK_TEXTS, CheckInput, CheckLevel, CheckResult, FirmwareCheckInput,
    ProvisioningCheckInput, ScriptsCheckInput, SipTlsCheckInput, TftpCheckInput, VaultCheckInput,
    check_scripts, exit_code, is_weak_password, logger_security_is_json, mongodb_uri,
    parse_proc_status, parse_runtime_doc, render_report, run_checks, startup_findings,
    startup_scripts,
};
use yggdrasil_telephony::security::{
    Access, Cidr, NetworkEntry, RuleSettings, SecuritySettings, Zone,
};

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn now() -> jiff::Timestamp {
    jiff::Timestamp::from_second(1_800_000_000).unwrap()
}

fn healthy_runtime() -> RuntimeStatus {
    RuntimeStatus {
        detector_running: true,
        security_log_read_at: Some(now()),
        security_module_loaded: Some(true),
        ..RuntimeStatus::default()
    }
}

/// Istantanea senza alcun problema.
fn healthy() -> CheckInput {
    CheckInput {
        mode: Mode::BehindProxy,
        bind_addr: ip("127.0.0.1"),
        trusted_proxies_custom: false,
        http_conf_bindaddr: Some("127.0.0.1".to_string()),
        manager_enabled: Some(false),
        logger_security_json: Some(true),
        file_modes: vec![
            (PathBuf::from("/etc/yggdrasil/config.toml"), Some(0o640)),
            (PathBuf::from("/var/lib/asterisk/etc/ari.conf"), Some(0o600)),
        ],
        asterisk_running: true,
        runtime: Some(healthy_runtime()),
        runtime_age_s: Some(10),
        settings: SecuritySettings::default(),
        weak_passwords: vec![("acme".to_string(), 0)],
        platform_initialized: true,
        no_new_privs: Some(true),
        uid: Some(998),
        acl_truncated: false,
        unresolved_trunks: Vec::new(),
        unverifiable: Vec::new(),
        backup: healthy_backup(),
        provisioning: ProvisioningCheckInput::default(),
        firmware: FirmwareCheckInput::default(),
        sip_tls: SipTlsCheckInput::default(),
        tftp: TftpCheckInput::default(),
        vault: VaultCheckInput::default(),
        scripts: scripts_ok(),
        now: now(),
    }
}

/// Sonda riuscita con Landlock ABI 6, `muspell` presente, nessuno script.
fn scripts_ok() -> ScriptsCheckInput {
    ScriptsCheckInput {
        probe: Some(SandboxStatus {
            available: true,
            abi: Some(6),
            reason: None,
            checked_at: Some(now()),
        }),
        muspell_present: true,
        scripts_total: 0,
        scripts_used: 0,
        scripts_unreadable: false,
        missing_programs: Vec::new(),
        approvals_unreadable: false,
    }
}

fn probe_failed() -> Option<SandboxStatus> {
    Some(SandboxStatus {
        available: false,
        abi: None,
        reason: Some("Landlock non attivo nel kernel".to_string()),
        checked_at: Some(now()),
    })
}

/// Backup pianificati riusciti un'ora fa, chiave salvata, cartella 0700.
fn healthy_backup() -> BackupCheckInput {
    BackupCheckInput {
        scheduled: true,
        has_backups: true,
        last_success: Some(hours_ago(1)),
        last_failed: false,
        key_saved: true,
        dir_mode: Some(0o700),
    }
}

fn hours_ago(hours: i64) -> jiff::Timestamp {
    jiff::Timestamp::from_second(now().as_second() - hours * 3600).unwrap()
}

fn level(results: &[CheckResult], id: u8) -> CheckLevel {
    results.iter().find(|r| r.id == id).unwrap().level
}

fn find(results: &[CheckResult], id: u8) -> &CheckResult {
    results.iter().find(|r| r.id == id).unwrap()
}

#[test]
fn nineteen_checks() {
    let results = run_checks(&healthy());
    let ids: Vec<u8> = results.iter().map(|r| r.id).collect();
    assert_eq!(ids, (1..=19).collect::<Vec<u8>>());
    assert_eq!(CHECK_TEXTS.len(), 19);
    assert_eq!(find(&results, 19).title, "Isolamento degli script");
    assert_eq!(find(&results, 14).title, "Provisioning");
    assert_eq!(find(&results, 15).title, "Firmware");
    assert_eq!(find(&results, 16).title, "SIP cifrato");
    assert_eq!(find(&results, 17).title, "TFTP");
    assert_eq!(find(&results, 18).title, "Portafoglio credenziali");
    assert!(results.iter().all(|r| r.level == CheckLevel::Ok));
    for (result, (id, title, _)) in results.iter().zip(CHECK_TEXTS) {
        assert_eq!((result.id, result.title.as_str()), (id, title));
    }
}

#[test]
fn direct_http_on_public_address_is_an_error() {
    let mut input = healthy();
    input.mode = Mode::DirectHttp;
    input.bind_addr = ip("0.0.0.0");
    assert_eq!(level(&run_checks(&input), 1), CheckLevel::Error);
    input.bind_addr = ip("192.0.2.10");
    assert_eq!(level(&run_checks(&input), 1), CheckLevel::Error);
}

#[test]
fn direct_http_on_loopback_is_ok() {
    let mut input = healthy();
    input.mode = Mode::DirectHttp;
    for addr in ["127.0.0.1", "::1", "::ffff:127.0.0.1"] {
        input.bind_addr = ip(addr);
        assert_eq!(level(&run_checks(&input), 1), CheckLevel::Ok, "{addr}");
    }
}

#[test]
fn behind_proxy_with_default_proxies_on_public_bind_warns() {
    let mut input = healthy();
    input.bind_addr = ip("10.0.0.5");
    assert_eq!(level(&run_checks(&input), 1), CheckLevel::Warning);
    input.trusted_proxies_custom = true;
    assert_eq!(level(&run_checks(&input), 1), CheckLevel::Ok);
}

#[test]
fn startup_logs_errors_and_the_remote_proxy_warning_only() {
    // Sano: niente nel log d'avvio.
    let mut input = healthy();
    assert!(startup_findings(&run_checks(&input)).is_empty());

    // Proxy remoto con `trusted_proxies` predefinito: l'avviso del
    // controllo 1 va nel log d'avvio anche se non è un errore.
    input.bind_addr = ip("10.0.0.5");
    let results = run_checks(&input);
    let found: Vec<(u8, CheckLevel)> = startup_findings(&results)
        .iter()
        .map(|check| (check.id, check.level))
        .collect();
    assert_eq!(found, [(1, CheckLevel::Warning)]);

    // Un altro avviso (ACL troncata) resta fuori; un errore entra.
    input.trusted_proxies_custom = true;
    input.acl_truncated = true;
    input.manager_enabled = Some(true);
    let results = run_checks(&input);
    let found: Vec<(u8, CheckLevel)> = startup_findings(&results)
        .iter()
        .map(|check| (check.id, check.level))
        .collect();
    assert_eq!(found, [(3, CheckLevel::Error)]);
}

#[test]
fn ari_bound_elsewhere_than_loopback_is_an_error() {
    let mut input = healthy();
    input.http_conf_bindaddr = Some("0.0.0.0".to_string());
    assert_eq!(level(&run_checks(&input), 2), CheckLevel::Error);
    input.http_conf_bindaddr = Some("10.0.0.5".to_string());
    assert_eq!(level(&run_checks(&input), 2), CheckLevel::Error);
    input.http_conf_bindaddr = Some("::1".to_string());
    assert_eq!(level(&run_checks(&input), 2), CheckLevel::Ok);
    input.http_conf_bindaddr = Some("localhost".to_string());
    assert_eq!(level(&run_checks(&input), 2), CheckLevel::Ok);
    input.http_conf_bindaddr = None;
    assert_eq!(level(&run_checks(&input), 2), CheckLevel::Warning);
}

#[test]
fn ami_enabled_is_an_error() {
    let mut input = healthy();
    input.manager_enabled = Some(true);
    assert_eq!(level(&run_checks(&input), 3), CheckLevel::Error);
    input.manager_enabled = None;
    assert_eq!(level(&run_checks(&input), 3), CheckLevel::Ok);
}

#[test]
fn world_readable_config_is_an_error() {
    let mut input = healthy();
    input
        .file_modes
        .push((PathBuf::from("/etc/yggdrasil/pjsip.conf"), Some(0o644)));
    let results = run_checks(&input);
    assert_eq!(level(&results, 4), CheckLevel::Error);
    assert!(find(&results, 4).remedy.contains("pjsip.conf"));
    // Un file assente non è un errore.
    let mut input = healthy();
    input
        .file_modes
        .push((PathBuf::from("/etc/yggdrasil/pjsip.conf"), None));
    assert_eq!(level(&run_checks(&input), 4), CheckLevel::Ok);
    // Il log di sicurezza è 0600 per la spec: 0666 è un errore.
    let mut input = healthy();
    input.file_modes.push((
        PathBuf::from("/var/log/yggdrasil/security.log"),
        Some(0o666),
    ));
    assert_eq!(level(&run_checks(&input), 4), CheckLevel::Error);
}

#[test]
fn security_channel_missing_or_stale_is_an_error_when_asterisk_runs() {
    let mut input = healthy();
    input.runtime.as_mut().unwrap().security_module_loaded = Some(false);
    assert_eq!(level(&run_checks(&input), 5), CheckLevel::Error);

    let mut input = healthy();
    input.runtime.as_mut().unwrap().security_log_read_at = None;
    assert_eq!(level(&run_checks(&input), 5), CheckLevel::Error);

    let mut input = healthy();
    input.runtime.as_mut().unwrap().security_log_read_at =
        Some(now() - std::time::Duration::from_secs(601));
    assert_eq!(level(&run_checks(&input), 5), CheckLevel::Error);

    let mut input = healthy();
    input.runtime.as_mut().unwrap().security_log_read_at =
        Some(now() - std::time::Duration::from_secs(600));
    assert_eq!(level(&run_checks(&input), 5), CheckLevel::Ok);

    // Asterisk spento: il canale non si applica.
    let mut input = healthy();
    input.asterisk_running = false;
    input.runtime.as_mut().unwrap().security_module_loaded = Some(false);
    assert_eq!(level(&run_checks(&input), 5), CheckLevel::Ok);
}

#[test]
fn logger_without_json_security_channel_warns() {
    let mut input = healthy();
    input.logger_security_json = Some(false);
    let results = run_checks(&input);
    assert_eq!(level(&results, 5), CheckLevel::Warning);
    assert!(find(&results, 5).remedy.contains("[json]"));
    // Anche con Asterisk spento.
    input.asterisk_running = false;
    assert_eq!(level(&run_checks(&input), 5), CheckLevel::Warning);
    // File non letto: niente da dire.
    input.logger_security_json = None;
    assert_eq!(level(&run_checks(&input), 5), CheckLevel::Ok);

    // Il logger.conf generato passa, quello di prima no.
    let generated = "[logfiles]\n/var/log/yggdrasil/asterisk.log => notice,warning,error,verbose\n\
                     /var/log/yggdrasil/security.log => [json]security\n";
    assert!(logger_security_is_json(generated));
    assert!(!logger_security_is_json(
        "/var/log/yggdrasil/security.log => security\n"
    ));
    assert!(!logger_security_is_json(
        "; /var/log/yggdrasil/security.log => [json]security\n"
    ));
    assert!(!logger_security_is_json(
        "/var/log/yggdrasil/asterisk.log => [json]notice\n"
    ));
}

#[test]
fn all_rules_off_is_an_error_some_off_warns() {
    let off = RuleSettings {
        enabled: false,
        ..SecuritySettings::default().sip_scan
    };
    let mut input = healthy();
    input.settings.sip_scan = off;
    assert_eq!(level(&run_checks(&input), 6), CheckLevel::Warning);
    input.settings.sip_password = off;
    input.settings.web_login = off;
    // Con `prov_scan` ancora accesa resta un avviso.
    assert_eq!(level(&run_checks(&input), 6), CheckLevel::Warning);
    input.settings.prov_scan = off;
    assert_eq!(level(&run_checks(&input), 6), CheckLevel::Error);
    // Anche senza stato osservato: tutte spente è un errore.
    input.runtime = None;
    assert_eq!(level(&run_checks(&input), 6), CheckLevel::Error);

    let mut input = healthy();
    input.runtime.as_mut().unwrap().detector_running = false;
    assert_eq!(level(&run_checks(&input), 6), CheckLevel::Error);
}

#[test]
fn weak_passwords_are_counted_per_tenant_without_names() {
    assert!(is_weak_password("201", "abcdefghijk"));
    assert!(!is_weak_password("201", "abcdefghijkl"));
    assert!(is_weak_password("123456789012", "123456789012"));
    // I caratteri, non i byte.
    assert!(is_weak_password("201", "àèìòùàèìòù"));
    assert!(!is_weak_password("201", "àèìòùàèìòùà!"));

    let mut input = healthy();
    input.weak_passwords = vec![
        ("acme".to_string(), 3),
        ("beta".to_string(), 0),
        ("gamma".to_string(), 1),
    ];
    let results = run_checks(&input);
    let check = find(&results, 7);
    assert_eq!(check.level, CheckLevel::Warning);
    assert!(check.remedy.contains("acme: 3") && check.remedy.contains("gamma: 1"));
    assert!(!check.remedy.contains("beta"));
}

#[test]
fn platform_access_all_with_trusted_networks_warns() {
    let trusted = NetworkEntry {
        network: Cidr::parse("10.0.0.0/8").unwrap(),
        zone: Zone::Trusted,
        note: None,
    };
    let mut input = healthy();
    input.settings.networks = vec![trusted.clone()];
    assert_eq!(level(&run_checks(&input), 8), CheckLevel::Warning);
    input.settings.access.web_platform = Access::TrustedOnly;
    assert_eq!(level(&run_checks(&input), 8), CheckLevel::Ok);
    // Una rete bloccata non è una rete fidata.
    let mut input = healthy();
    input.settings.networks = vec![NetworkEntry {
        zone: Zone::Blocked,
        ..trusted
    }];
    assert_eq!(level(&run_checks(&input), 8), CheckLevel::Ok);
}

#[test]
fn uninitialized_platform_is_an_error() {
    let mut input = healthy();
    input.platform_initialized = false;
    assert_eq!(level(&run_checks(&input), 9), CheckLevel::Error);
}

#[test]
fn running_as_root_or_without_no_new_privs_is_an_error() {
    let mut input = healthy();
    input.uid = Some(0);
    assert_eq!(level(&run_checks(&input), 10), CheckLevel::Error);
    let mut input = healthy();
    input.no_new_privs = Some(false);
    assert_eq!(level(&run_checks(&input), 10), CheckLevel::Error);
    let mut input = healthy();
    input.no_new_privs = None;
    input.uid = None;
    assert_eq!(level(&run_checks(&input), 10), CheckLevel::Warning);

    let status = "Name:\tyggdrasil\nUid:\t998\t998\t998\t998\nNoNewPrivs:\t1\n";
    assert_eq!(parse_proc_status(status), (Some(true), Some(998)));
    let status = "Uid:\t1000\t0\t0\t0\nNoNewPrivs:\t0\n";
    assert_eq!(parse_proc_status(status), (Some(false), Some(0)));
}

#[test]
fn truncated_acl_and_unresolved_trunks_warn() {
    let mut input = healthy();
    input.acl_truncated = true;
    input.unresolved_trunks = vec!["sip.example.net".to_string()];
    let results = run_checks(&input);
    assert_eq!(level(&results, 11), CheckLevel::Warning);
    assert_eq!(level(&results, 12), CheckLevel::Warning);
    assert!(find(&results, 12).remedy.contains("sip.example.net"));
}

#[test]
fn exit_code_is_1_only_with_errors() {
    assert_eq!(exit_code(&run_checks(&healthy())), 0);
    let mut warn = healthy();
    warn.acl_truncated = true;
    assert_eq!(exit_code(&run_checks(&warn)), 0);
    let mut error = healthy();
    error.platform_initialized = false;
    let results = run_checks(&error);
    assert_eq!(exit_code(&results), 1);
    let report = render_report(&results);
    assert_eq!(report.lines().count(), 19);
    assert!(report.contains("[errore] 9."));
    assert!(report.contains("[ok] 1."));
}

#[test]
fn levels_serialize_in_italian() {
    let json = serde_json::to_string(&[CheckLevel::Ok, CheckLevel::Warning, CheckLevel::Error]);
    assert_eq!(json.unwrap(), r#"["ok","avviso","errore"]"#);
}

#[test]
fn runtime_doc_older_than_five_minutes_counts_as_missing() {
    use mongodb::bson::{DateTime, doc};
    let at = DateTime::from_millis(1_800_000_000_000);
    let stored = doc! {
        "_id": "security_runtime", "updated_at": at, "detector_running": true,
        "asterisk_running": true, "acl_truncated": true,
        "unresolved_trunks": ["sip.example.net"], "no_new_privs": true, "uid": 998_i64,
        "security_module_loaded": true,
    };
    let fresh = parse_runtime_doc(Some(&stored), DateTime::from_millis(1_800_000_060_000)).unwrap();
    assert!(fresh.runtime.detector_running && fresh.runtime.acl_truncated);
    assert_eq!(fresh.uid, Some(998));
    assert_eq!(fresh.age_s, 60);
    assert!(parse_runtime_doc(Some(&stored), DateTime::from_millis(1_800_000_301_000)).is_none());
    assert!(parse_runtime_doc(None, at).is_none());
}

#[test]
fn cli_reads_mongodb_uri_from_the_env_file() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    std::fs::write(
        dir.path().join("yggdrasil.env"),
        "# commento\nYGGDRASIL_SESSION_KEY=abc\nMONGODB_URI=\"mongodb://db.internal:27017/\"\n",
    )
    .unwrap();
    assert_eq!(mongodb_uri(None, &config), "mongodb://db.internal:27017/");
    // La variabile d'ambiente ha la precedenza.
    assert_eq!(
        mongodb_uri(Some("mongodb://env:1/".to_string()), &config),
        "mongodb://env:1/"
    );
    // Senza file né variabile: il predefinito del servizio.
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        mongodb_uri(None, &empty.path().join("config.toml")),
        "mongodb://localhost:27017/"
    );
}

#[test]
fn failed_reads_are_unverifiable_warnings_never_ok_or_errors() {
    let mut input = healthy();
    input.platform_initialized = true;
    input.settings.sip_password.enabled = false;
    input.settings.sip_scan.enabled = false;
    input.settings.web_login.enabled = false;
    for id in [6, 7, 8, 9] {
        input
            .unverifiable
            .push((id, "lettura da MongoDB non riuscita".to_string()));
    }
    let results = run_checks(&input);
    for id in [6, 7, 8, 9] {
        let check = find(&results, id);
        assert_eq!(check.level, CheckLevel::Warning, "controllo {id}");
        assert!(
            check
                .remedy
                .contains("non verificabile: lettura da MongoDB")
        );
    }
    assert_eq!(exit_code(&results), 0);
}

#[test]
fn report_has_no_passwords_or_extension_numbers() {
    let mut input = healthy();
    input.weak_passwords = vec![("acme".to_string(), 2)];
    input.platform_initialized = false;
    let report = render_report(&run_checks(&input));
    // I conteggi sono per tenant: nessun numero d'interno né password.
    assert!(report.contains("acme: 2"));
    for secret in ["201", "secret", "1234"] {
        assert!(!report.contains(secret), "{secret}");
    }
}

#[test]
fn mongodb_uri_accepts_export_and_spaces_around_equals() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    for line in [
        "export MONGODB_URI=mongodb://a:1/",
        "MONGODB_URI = mongodb://a:1/",
        "export MONGODB_URI = 'mongodb://a:1/'",
    ] {
        std::fs::write(dir.path().join("yggdrasil.env"), format!("{line}\n")).unwrap();
        assert_eq!(mongodb_uri(None, &config), "mongodb://a:1/", "{line}");
    }
    std::fs::write(
        dir.path().join("yggdrasil.env"),
        "MONGODB_URI_X=mongodb://b:1/\n",
    )
    .unwrap();
    assert_eq!(mongodb_uri(None, &config), "mongodb://localhost:27017/");
}

#[test]
fn backup_check_errors_after_48h() {
    let mut input = healthy();
    input.backup.last_success = Some(hours_ago(47));
    assert_eq!(level(&run_checks(&input), 13), CheckLevel::Ok);
    input.backup.last_success = Some(hours_ago(49));
    let results = run_checks(&input);
    assert_eq!(level(&results, 13), CheckLevel::Error);
    assert!(find(&results, 13).remedy.contains("48"), "{results:?}");
    assert_eq!(exit_code(&results), 1);
    // L'ultimo tentativo è fallito, ma uno riuscito c'è da meno di 48 ore.
    input.backup.last_success = Some(hours_ago(30));
    input.backup.last_failed = true;
    assert_eq!(level(&run_checks(&input), 13), CheckLevel::Ok);
    // Mai riuscito, con un tentativo fallito: errore.
    input.backup.last_success = None;
    assert_eq!(level(&run_checks(&input), 13), CheckLevel::Error);
    // Mai tentato (installazione nuova): solo un avviso.
    input.backup.last_failed = false;
    assert_eq!(level(&run_checks(&input), 13), CheckLevel::Warning);
    // Senza backup pianificati non conta l'età.
    input.backup.scheduled = false;
    input.backup.last_success = Some(hours_ago(24 * 30));
    assert_eq!(level(&run_checks(&input), 13), CheckLevel::Ok);
}

#[test]
fn backup_check_is_ok_with_a_note_when_internal_backups_are_disabled() {
    let mut input = healthy();
    input.backup = BackupCheckInput {
        scheduled: false,
        has_backups: false,
        last_success: None,
        last_failed: false,
        key_saved: false,
        dir_mode: None,
    };
    let results = run_checks(&input);
    assert_eq!(level(&results, 13), CheckLevel::Ok);
    let report = render_report(&results);
    assert_eq!(find(&results, 13).remedy, "Backup interni disattivati");
    // La nota compare anche nel rapporto della CLI (spec §8.6).
    assert!(report.contains("[ok] 13."), "{report}");
    assert!(report.contains("Backup interni disattivati"), "{report}");
    assert!(!report.contains("chiave di recupero"), "{report}");
    assert!(!report.contains("modo"), "{report}");
    // Spenti ma con un backup nella cartella: avvisi come prima.
    input.backup.has_backups = true;
    let results = run_checks(&input);
    assert_eq!(level(&results, 13), CheckLevel::Warning);
    assert!(find(&results, 13).remedy.contains("chiave di recupero"));
}

#[test]
fn backup_check_warns_when_key_not_saved() {
    let mut input = healthy();
    input.backup.key_saved = false;
    let results = run_checks(&input);
    assert_eq!(level(&results, 13), CheckLevel::Warning);
    assert!(
        find(&results, 13).remedy.contains("chiave di recupero"),
        "{results:?}"
    );
    assert_eq!(exit_code(&results), 0);
    // Con un backup vecchio l'errore prevale e l'avviso resta nel testo.
    input.backup.last_success = Some(hours_ago(72));
    let results = run_checks(&input);
    assert_eq!(level(&results, 13), CheckLevel::Error);
    assert!(find(&results, 13).remedy.contains("chiave di recupero"));
}

#[test]
fn backup_check_warns_on_dir_mode() {
    let mut input = healthy();
    for mode in [Some(0o750), Some(0o755), Some(0o777), None] {
        input.backup.dir_mode = mode;
        let results = run_checks(&input);
        assert_eq!(level(&results, 13), CheckLevel::Warning, "{mode:?}");
        assert!(find(&results, 13).remedy.contains("0700"), "{results:?}");
    }
    input.backup.dir_mode = Some(0o700);
    assert_eq!(level(&run_checks(&input), 13), CheckLevel::Ok);
}

/// Con MongoDB: senza documento `security_runtime` i controlli 5, 6 e 10 sono
/// avvisi «non verificabile».
#[tokio::test]
async fn cli_without_runtime_reports_unverifiable_as_warnings() {
    let mongo = common::start().await;
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "[server]\nmode = \"direct_http\"\nbind_addr = \"127.0.0.1\"\nhttp_port = 8080\n\
             tenant_routing = \"segment\"\n[logging]\npath = \"{}/yggdrasil.log\"\n",
            dir.path().display()
        ),
    )
    .unwrap();
    let config = yggdrasil_server::load_config(&config_path).unwrap();
    let input = yggdrasil_server::security::check::gather_cli(&config, &mongo.ctx).await;
    assert!(input.runtime.is_none());
    let results = run_checks(&input);
    for id in [5, 6, 10] {
        let check = find(&results, id);
        assert_eq!(check.level, CheckLevel::Warning, "controllo {id}");
        assert!(
            check
                .remedy
                .contains("servizio non in esecuzione: non verificabile")
        );
    }
    // Piattaforma mai inizializzata su un database vuoto.
    assert_eq!(level(&results, 9), CheckLevel::Error);
    // Backup interni disattivati (default, nessun file): ok con la nota.
    assert_eq!(level(&results, 13), CheckLevel::Ok);
    assert_eq!(find(&results, 13).remedy, "Backup interni disattivati");
}

// ------------------------------------------------ controllo 14 ----

/// Provisioning acceso, solo in HTTPS, senza telefoni.
fn provisioning_on() -> ProvisioningCheckInput {
    ProvisioningCheckInput {
        enabled: true,
        allow_plain_http: false,
        public_url_http: false,
        any_tenant_has_phones: false,
        widest_trusted: Vec::new(),
    }
}

#[test]
fn provisioning_check_ok_when_off() {
    let mut input = healthy();
    input.mode = Mode::DirectHttp;
    input.provisioning = ProvisioningCheckInput {
        enabled: false,
        allow_plain_http: true,
        public_url_http: true,
        any_tenant_has_phones: true,
        widest_trusted: vec![Cidr::parse("0.0.0.0/0").unwrap()],
    };
    assert_eq!(level(&run_checks(&input), 14), CheckLevel::Ok);
    let mut input = healthy();
    input.provisioning = provisioning_on();
    let results = run_checks(&input);
    assert_eq!(level(&results, 14), CheckLevel::Ok);
    assert!(find(&results, 14).remedy.is_empty());
}

#[test]
fn provisioning_check_warns_on_plain_http() {
    let mut input = healthy();
    input.provisioning = ProvisioningCheckInput {
        allow_plain_http: true,
        widest_trusted: vec![Cidr::parse("192.168.0.0/16").unwrap()],
        ..provisioning_on()
    };
    let results = run_checks(&input);
    let check = find(&results, 14);
    assert_eq!(check.level, CheckLevel::Warning);
    assert!(check.remedy.contains("in chiaro"), "{}", check.remedy);
    assert!(check.remedy.contains("Servi il provisioning solo in HTTPS"));
}

#[test]
fn provisioning_check_warns_on_direct_http_with_phones() {
    let mut input = healthy();
    input.mode = Mode::DirectHttp;
    input.provisioning = ProvisioningCheckInput {
        any_tenant_has_phones: true,
        ..provisioning_on()
    };
    assert_eq!(level(&run_checks(&input), 14), CheckLevel::Warning);
    // Senza telefoni, direct_http non conta.
    input.provisioning.any_tenant_has_phones = false;
    assert_eq!(level(&run_checks(&input), 14), CheckLevel::Ok);
}

#[test]
fn provisioning_check_warns_on_http_public_url() {
    let mut input = healthy();
    input.provisioning = ProvisioningCheckInput {
        public_url_http: true,
        ..provisioning_on()
    };
    let results = run_checks(&input);
    assert_eq!(level(&results, 14), CheckLevel::Warning);
    assert!(find(&results, 14).remedy.contains("http://"));
}

#[test]
fn provisioning_check_errors_on_plain_http_with_wide_trusted_network() {
    let with = |nets: &[&str]| {
        let mut input = healthy();
        input.provisioning = ProvisioningCheckInput {
            allow_plain_http: true,
            widest_trusted: nets.iter().map(|n| Cidr::parse(n).unwrap()).collect(),
            ..provisioning_on()
        };
        level(&run_checks(&input), 14)
    };
    assert_eq!(with(&["10.0.0.0/7"]), CheckLevel::Error);
    assert_eq!(with(&["10.0.0.0/8"]), CheckLevel::Warning);
    assert_eq!(with(&["2001:db8::/31"]), CheckLevel::Error);
    assert_eq!(with(&["2001:db8::/32"]), CheckLevel::Warning);
    // Una rete larga senza HTTP in chiaro non è un problema del provisioning.
    let mut input = healthy();
    input.provisioning = ProvisioningCheckInput {
        widest_trusted: vec![Cidr::parse("0.0.0.0/0").unwrap()],
        ..provisioning_on()
    };
    assert_eq!(level(&run_checks(&input), 14), CheckLevel::Ok);
    assert_eq!(exit_code(&run_checks(&input)), 0);
}

// ------------------------------------------------ controllo 15 ----

/// Libreria con una voce e il suo file, cartella 0700 del servizio.
fn firmware_ok() -> FirmwareCheckInput {
    FirmwareCheckInput {
        dir_mode: Some(0o700),
        dir_owner: Some(998),
        entries: 1,
        missing_files: Vec::new(),
        orphan_files: Vec::new(),
        total_size: 100,
        quota: 1000,
    }
}

#[test]
fn firmware_check_ok_and_warnings() {
    // Libreria vuota e cartella assente: ok.
    let results = run_checks(&healthy());
    assert_eq!(level(&results, 15), CheckLevel::Ok);
    let mut input = healthy();
    input.firmware = firmware_ok();
    let results = run_checks(&input);
    assert_eq!(level(&results, 15), CheckLevel::Ok);
    assert!(find(&results, 15).remedy.is_empty());

    let warn = |firmware: FirmwareCheckInput, text: &str| {
        let mut input = healthy();
        input.firmware = firmware;
        let results = run_checks(&input);
        let check = find(&results, 15);
        assert_eq!(check.level, CheckLevel::Warning, "{text}");
        assert!(check.remedy.contains(text), "{}", check.remedy);
        // Mai un errore: il controllo non cambia il codice d'uscita.
        assert_eq!(exit_code(&results), 0);
    };
    warn(
        FirmwareCheckInput {
            dir_mode: Some(0o755),
            ..firmware_ok()
        },
        "modo 0755",
    );
    warn(
        FirmwareCheckInput {
            dir_owner: Some(0),
            ..firmware_ok()
        },
        "proprietario",
    );
    warn(
        FirmwareCheckInput {
            missing_files: vec!["yealink 96.86.0.70".to_string()],
            ..firmware_ok()
        },
        "senza file: yealink 96.86.0.70",
    );
    warn(
        FirmwareCheckInput {
            orphan_files: vec![format!("{}.bin", "a".repeat(64))],
            ..firmware_ok()
        },
        "senza voce",
    );
    warn(
        FirmwareCheckInput {
            total_size: 850,
            ..firmware_ok()
        },
        "85%",
    );
    // Italiano corretto per ogni percentuale (revisione finale, M3): mai
    // «all'90%».
    warn(
        FirmwareCheckInput {
            total_size: 900,
            ..firmware_ok()
        },
        "La libreria dei firmware supera l'80% del massimo (occupata: 90%)",
    );
    // All'80% esatto nessun avviso.
    let mut input = healthy();
    input.firmware = FirmwareCheckInput {
        total_size: 800,
        ..firmware_ok()
    };
    assert_eq!(level(&run_checks(&input), 15), CheckLevel::Ok);
    // Proprietario del servizio sconosciuto (CLI senza documento): nessun
    // avviso sul proprietario.
    let mut input = healthy();
    input.uid = None;
    input.firmware = FirmwareCheckInput {
        dir_owner: Some(0),
        ..firmware_ok()
    };
    assert_eq!(level(&run_checks(&input), 15), CheckLevel::Ok);
}

// ------------------------------------------------------- SIP cifrato ----

fn ms(ts: jiff::Timestamp) -> mongodb::bson::DateTime {
    mongodb::bson::DateTime::from_millis(ts.as_millisecond())
}

fn days_from_now(days: i64) -> jiff::Timestamp {
    jiff::Timestamp::from_second(now().as_second() + days * 86_400).unwrap()
}

fn active_cert(not_after_days: i64) -> yggdrasil_telephony::sip_tls::ActiveCert {
    yggdrasil_telephony::sip_tls::ActiveCert {
        fingerprint: format!("0123456789abcdef{}", "0".repeat(48)),
        short: "0123456789abcdef".to_string(),
        source: yggdrasil_telephony::sip_tls::CertSource::Dedicated,
        subject: "CN=pbx.example".to_string(),
        issuer: "CN=CA".to_string(),
        sans: vec!["pbx.example".to_string(), "*.voip.example".to_string()],
        not_before: ms(days_from_now(-30)),
        not_after: ms(days_from_now(not_after_days)),
        installed_at: ms(days_from_now(-1)),
    }
}

fn uses(extensions: u32, phones: u32, trunks: u32) -> yggdrasil_telephony::sip_tls::TenantTlsUse {
    yggdrasil_telephony::sip_tls::TenantTlsUse {
        tenant: "acme".to_string(),
        extensions,
        phones,
        trunks,
    }
}

/// Acceso, coppia buona, nessun problema.
fn tls_on() -> SipTlsCheckInput {
    SipTlsCheckInput {
        enabled: true,
        has_source: true,
        active: Some(active_cert(80)),
        references: vec![uses(2, 1, 1)],
        ca_bundle: true,
        tls_dir_mode: Some(0o700),
        source_key_mode: Some(0o640),
        sip_hosts: vec!["pbx.example".to_string(), "a.voip.example".to_string()],
        ..SipTlsCheckInput::default()
    }
}

#[test]
fn sip_tls_check_ok_errors_and_warnings() {
    let check = |tls: SipTlsCheckInput, allow_plain_http: bool| {
        let mut input = healthy();
        input.sip_tls = tls;
        input.provisioning.allow_plain_http = allow_plain_http;
        find(&run_checks(&input), 16).clone()
    };
    // Spento e inutilizzato: ok, anche con una fonte rotta e la chiave
    // leggibile da altri.
    let off = SipTlsCheckInput {
        has_source: true,
        source_error: Some("La chiave non corrisponde al certificato".to_string()),
        source_key_mode: Some(0o644),
        ..SipTlsCheckInput::default()
    };
    assert_eq!(check(off, true).level, CheckLevel::Ok);
    // Acceso e in ordine: ok.
    let ok = check(tls_on(), false);
    assert_eq!(ok.level, CheckLevel::Ok, "{}", ok.remedy);
    assert!(ok.remedy.is_empty());

    let errors: Vec<(&str, SipTlsCheckInput, &str)> = vec![
        (
            "sorgente rotta",
            SipTlsCheckInput {
                source_error: Some("La chiave non corrisponde al certificato".to_string()),
                ..tls_on()
            },
            "La chiave non corrisponde al certificato",
        ),
        (
            "senza fonte",
            SipTlsCheckInput {
                has_source: false,
                ..tls_on()
            },
            "senza una fonte",
        ),
        (
            "scaduto",
            SipTlsCheckInput {
                active: Some(active_cert(-1)),
                ..tls_on()
            },
            "scaduto il",
        ),
        (
            "tenant cifrato con il TLS spento",
            SipTlsCheckInput {
                enabled: false,
                ..tls_on()
            },
            "acme (2 interni, 1 telefoni, 1 trunk)",
        ),
        (
            "trunk senza CA",
            SipTlsCheckInput {
                ca_bundle: false,
                ..tls_on()
            },
            "1 trunk TLS senza l'archivio delle CA",
        ),
    ];
    for (name, tls, expected) in errors {
        let result = check(tls, false);
        assert_eq!(result.level, CheckLevel::Error, "{name}: {}", result.remedy);
        assert!(
            result.remedy.contains(expected),
            "{name}: {}",
            result.remedy
        );
    }

    let warnings: Vec<(&str, SipTlsCheckInput, bool, &str)> = vec![
        (
            "scadenza a 10 giorni",
            SipTlsCheckInput {
                active: Some(active_cert(10)),
                ..tls_on()
            },
            false,
            "fra 10 giorni",
        ),
        (
            "nome non coperto",
            SipTlsCheckInput {
                sip_hosts: vec!["sip.other.example".to_string()],
                ..tls_on()
            },
            false,
            "sip.other.example",
        ),
        (
            "chiave o+r",
            SipTlsCheckInput {
                source_key_mode: Some(0o644),
                ..tls_on()
            },
            false,
            "leggibile da altri (modo 0644)",
        ),
        (
            "cartella tls/ aperta",
            SipTlsCheckInput {
                tls_dir_mode: Some(0o755),
                ..tls_on()
            },
            false,
            "tls/ di Asterisk ha modo 0755",
        ),
        (
            "ricarica fallita dopo l'installazione",
            SipTlsCheckInput {
                last_error: Some(yggdrasil_telephony::sip_tls::SipTlsError {
                    at: ms(now()),
                    message: "Certificato scaduto il 2026-01-01 00:00 UTC".to_string(),
                }),
                ..tls_on()
            },
            false,
            "Certificato scaduto il 2026-01-01",
        ),
        (
            "allow_plain_http con telefoni cifrati",
            tls_on(),
            true,
            "HTTP in chiaro",
        ),
    ];
    for (name, tls, plain, expected) in warnings {
        let result = check(tls, plain);
        assert_eq!(
            result.level,
            CheckLevel::Warning,
            "{name}: {}",
            result.remedy
        );
        assert!(
            result.remedy.contains(expected),
            "{name}: {}",
            result.remedy
        );
    }
    // Un errore vecchio (prima dell'installazione) non avvisa.
    let old_error = SipTlsCheckInput {
        last_error: Some(yggdrasil_telephony::sip_tls::SipTlsError {
            at: ms(days_from_now(-2)),
            message: "vecchio".to_string(),
        }),
        ..tls_on()
    };
    assert_eq!(check(old_error, false).level, CheckLevel::Ok);
    // `allow_plain_http` senza telefoni cifrati: ok.
    let only_trunks = SipTlsCheckInput {
        references: vec![uses(0, 0, 1)],
        ..tls_on()
    };
    assert_eq!(check(only_trunks, true).level, CheckLevel::Ok);
}

#[test]
fn tftp_check_ok_errors_and_warnings() {
    let check = |tftp: TftpCheckInput| {
        let mut input = healthy();
        input.tftp = tftp;
        find(&run_checks(&input), 17).clone()
    };
    let on = TftpCheckInput {
        enabled: true,
        trusted_networks: true,
        ..TftpCheckInput::default()
    };
    // Spento: ok, qualunque cosa dica il resto.
    let off = check(TftpCheckInput {
        enabled: false,
        listener_error: Some("occupata".to_string()),
        encrypted_phones: vec![("acme".to_string(), 3)],
        ..TftpCheckInput::default()
    });
    assert_eq!(off.level, CheckLevel::Ok);
    assert!(off.remedy.is_empty());
    // Acceso e in ordine: ok.
    assert_eq!(check(on.clone()).level, CheckLevel::Ok);
    // Listener in errore: errore.
    let broken = check(TftpCheckInput {
        listener_error: Some("Address already in use (os error 98)".to_string()),
        ..on.clone()
    });
    assert_eq!(broken.level, CheckLevel::Error);
    assert!(
        broken.remedy.contains("Address already in use"),
        "{}",
        broken.remedy
    );
    // Nessuna rete fidata: avviso.
    let open = check(TftpCheckInput {
        trusted_networks: false,
        ..on.clone()
    });
    assert_eq!(open.level, CheckLevel::Warning);
    assert!(open.remedy.contains("rete fidata"), "{}", open.remedy);
    // Telefoni cifrati: avviso con i conteggi per tenant.
    let encrypted = check(TftpCheckInput {
        encrypted_phones: vec![("acme".to_string(), 3), ("beta".to_string(), 1)],
        ..on.clone()
    });
    assert_eq!(encrypted.level, CheckLevel::Warning);
    assert!(
        encrypted.remedy.contains("acme: 3") && encrypted.remedy.contains("beta: 1"),
        "{}",
        encrypted.remedy
    );
    // L'errore del listener vince sugli avvisi.
    let both = check(TftpCheckInput {
        trusted_networks: false,
        listener_error: Some("occupata".to_string()),
        ..on
    });
    assert_eq!(both.level, CheckLevel::Error);
}

// ------------------------------------------------ controllo 19, script ----

fn scripts(input: ScriptsCheckInput) -> CheckResult {
    check_scripts(&CheckInput {
        scripts: input,
        ..healthy()
    })
}

#[test]
fn check_19_ok_probe_ok() {
    let ok = scripts(ScriptsCheckInput {
        scripts_total: 4,
        scripts_used: 2,
        ..scripts_ok()
    });
    assert_eq!((ok.id, ok.level), (19, CheckLevel::Ok));
    assert!(ok.remedy.contains("ABI 6"), "{}", ok.remedy);
    // ABI < 3: resta ok, lo dice il dettaglio.
    let mut old = scripts_ok();
    old.probe = Some(SandboxStatus {
        abi: Some(2),
        ..old.probe.unwrap()
    });
    let old = scripts(old);
    assert_eq!(old.level, CheckLevel::Ok);
    assert!(
        old.remedy.contains("ABI 2") && old.remedy.contains("truncate"),
        "{}",
        old.remedy
    );
}

#[test]
fn check_19_ok_no_scripts() {
    for probe in [probe_failed(), None] {
        let result = scripts(ScriptsCheckInput {
            probe,
            ..scripts_ok()
        });
        assert_eq!(result.level, CheckLevel::Ok);
    }
}

#[test]
fn check_19_warning_unused() {
    let result = scripts(ScriptsCheckInput {
        probe: probe_failed(),
        scripts_total: 3,
        scripts_used: 0,
        ..scripts_ok()
    });
    assert_eq!(result.level, CheckLevel::Warning);
    assert!(result.remedy.contains("Landlock non attivo nel kernel"));
    assert!(result.remedy.contains("lsm="), "{}", result.remedy);
}

#[test]
fn check_19_error_used_or_missing_binary() {
    let used = scripts(ScriptsCheckInput {
        probe: probe_failed(),
        scripts_total: 3,
        scripts_used: 1,
        ..scripts_ok()
    });
    assert_eq!(used.level, CheckLevel::Error);
    assert!(used.remedy.contains("Landlock non attivo nel kernel"));
    let missing = scripts(ScriptsCheckInput {
        probe: probe_failed(),
        muspell_present: false,
        ..scripts_ok()
    });
    assert_eq!(missing.level, CheckLevel::Error);
    assert!(missing.remedy.contains("muspell"), "{}", missing.remedy);
}

/// Un record approvato di `acme` con il file sparito e uno con
/// `/usr/bin/echo`: solo il primo nell'elenco, «tenant script nome», e il
/// controllo è un avviso con la sonda riuscita.
#[tokio::test]
async fn check_19_warns_missing_program() {
    use yggdrasil_heimdall::exec_approvals::{ExecApproval, SCRIPT_EXEC_APPROVALS};
    use yggdrasil_wire::scripts::{ApprovalStatus, ExecGrant};
    let mongo = common::start().await;
    let approval = |script: &str, name: &str, path: &str, status: ApprovalStatus| ExecApproval {
        id: mongodb::bson::oid::ObjectId::new(),
        tenant: "acme".to_string(),
        script_id: mongodb::bson::oid::ObjectId::new().to_hex(),
        script_name: script.to_string(),
        exec_name: name.to_string(),
        revision: 1,
        code_sha256: "c".repeat(64),
        request_sha256: format!("{name}{}", "r".repeat(60)),
        request: ExecGrant {
            name: name.to_string(),
            path: path.to_string(),
            args: Vec::new(),
            read_paths: Vec::new(),
            reason: "prova".to_string(),
        },
        status,
        program: None,
        requested_at: mongodb::bson::DateTime::now(),
        requested_by: "test".to_string(),
        decided_at: None,
        decided_by: None,
        note: None,
    };
    let gone = format!(
        "/usr/local/bin/yggdrasil-test-sparito-{}",
        std::process::id()
    );
    let records = [
        approval("f5d_moroso", "prog", &gone, ApprovalStatus::Approved),
        approval(
            "f5d_moroso",
            "eco",
            "/usr/bin/echo",
            ApprovalStatus::Approved,
        ),
        // Non approvato: non conta.
        approval("altro", "prog", &gone, ApprovalStatus::Pending),
    ];
    mongo
        .ctx
        .control()
        .collection::<ExecApproval>(SCRIPT_EXEC_APPROVALS)
        .insert_many(records)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "[server]\nmode = \"direct_http\"\nbind_addr = \"127.0.0.1\"\nhttp_port = 8080\n\
             tenant_routing = \"segment\"\n[logging]\npath = \"{}/yggdrasil.log\"\n",
            dir.path().display()
        ),
    )
    .unwrap();
    let config = yggdrasil_server::load_config(&config_path).unwrap();
    let input = yggdrasil_server::security::check::gather_cli(&config, &mongo.ctx).await;
    assert_eq!(
        input.scripts.missing_programs,
        ["acme f5d_moroso prog".to_string()]
    );
    assert!(!input.scripts.approvals_unreadable);
    let result = scripts(ScriptsCheckInput {
        missing_programs: input.scripts.missing_programs.clone(),
        ..scripts_ok()
    });
    assert_eq!((result.id, result.level), (19, CheckLevel::Warning));
    assert!(
        result.remedy.contains("acme f5d_moroso prog"),
        "{}",
        result.remedy
    );
}

/// Con l'isolamento in errore l'elenco si aggiunge al dettaglio.
#[test]
fn check_19_error_lists_missing_programs() {
    let result = scripts(ScriptsCheckInput {
        probe: probe_failed(),
        scripts_total: 3,
        scripts_used: 1,
        missing_programs: vec!["acme f5d_moroso prog".to_string(), "beta x y".to_string()],
        ..scripts_ok()
    });
    assert_eq!(result.level, CheckLevel::Error);
    assert!(result.remedy.contains("Landlock non attivo nel kernel"));
    assert!(
        result.remedy.contains("acme f5d_moroso prog") && result.remedy.contains("beta x y"),
        "{}",
        result.remedy
    );
    // Approvazioni illeggibili: avviso «non verificabile» per quella parte.
    let unreadable = scripts(ScriptsCheckInput {
        approvals_unreadable: true,
        ..scripts_ok()
    });
    assert_eq!(unreadable.level, CheckLevel::Warning);
    assert!(
        unreadable.remedy.contains("non verificabil"),
        "{}",
        unreadable.remedy
    );
}

#[test]
fn check_19_ok_with_valid_programs() {
    let ok = scripts(ScriptsCheckInput {
        scripts_total: 2,
        scripts_used: 1,
        ..scripts_ok()
    });
    assert_eq!(ok.level, CheckLevel::Ok);
    assert!(ok.remedy.contains("ABI 6"), "{}", ok.remedy);
}

/// Lettura degli script fallita: l'errore di `muspell` o della sonda resta
/// errore, non diventa «non verificabile».
#[test]
fn check_19_unreadable_scripts_keep_the_error() {
    let check = |input: ScriptsCheckInput| {
        run_checks(&CheckInput {
            scripts: input,
            ..healthy()
        })
        .into_iter()
        .find(|check| check.id == 19)
        .unwrap()
    };
    let missing = check(ScriptsCheckInput {
        muspell_present: false,
        scripts_unreadable: true,
        ..scripts_ok()
    });
    assert_eq!(missing.level, CheckLevel::Error);
    assert!(missing.remedy.contains("muspell"), "{}", missing.remedy);
    let failed = check(ScriptsCheckInput {
        probe: probe_failed(),
        scripts_unreadable: true,
        ..scripts_ok()
    });
    assert_eq!(failed.level, CheckLevel::Error);
    assert!(
        failed.remedy.contains("Landlock non attivo nel kernel"),
        "{}",
        failed.remedy
    );
    let ok = check(ScriptsCheckInput {
        scripts_unreadable: true,
        ..scripts_ok()
    });
    assert_eq!(ok.level, CheckLevel::Ok);
    let unknown = check(ScriptsCheckInput {
        probe: None,
        scripts_unreadable: true,
        ..scripts_ok()
    });
    assert_eq!(unknown.level, CheckLevel::Warning);
    assert!(
        unknown.remedy.contains("non verificabile"),
        "{}",
        unknown.remedy
    );
}

/// Il controllo d'avvio non fa la sonda (la fa il compito in background):
/// legge lo stato, e una sonda non ancora girata è «in corso».
#[test]
fn startup_check_never_probes() {
    let present = std::env::current_exe().unwrap();
    let sandbox = SandboxState::new(present, PathBuf::new());
    let mut input = healthy();
    startup_scripts(&mut input, &sandbox);
    assert!(sandbox.status().checked_at.is_none(), "sonda all'avvio");
    let result = run_checks(&input)
        .into_iter()
        .find(|check| check.id == 19)
        .unwrap();
    assert_eq!(result.level, CheckLevel::Warning);
    assert!(result.remedy.contains("in corso"), "{}", result.remedy);
    // Senza `muspell` resta un errore anche prima della sonda.
    let sandbox = SandboxState::new(PathBuf::from("/nonexistent/muspell"), PathBuf::new());
    let mut input = healthy();
    startup_scripts(&mut input, &sandbox);
    let result = run_checks(&input)
        .into_iter()
        .find(|check| check.id == 19)
        .unwrap();
    assert_eq!(result.level, CheckLevel::Error);
}
