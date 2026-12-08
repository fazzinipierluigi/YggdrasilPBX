//! Generatore Yealink del pezzo 2: linee, tasti, moduli, basi DECT, ora e suoneria.

use std::collections::BTreeMap;

use yggdrasil_telephony::provisioning::{
    Account, CommonProfile, EffectiveSettings, KeyAction, LineAccount, Mac, PhoneProfile,
    ProvLanguage, ResolvedKey, Ringtone, TimeFormat, Transport, Vendor, find_model, generate,
    generate_common,
};

const TOKEN: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const PASSWORD: &str = "s3cr3t-sip-pass";

fn url() -> String {
    format!("https://pbx.example/_prov/{TOKEN}/")
}

fn account(number: &str, name: &str, password: &str) -> Account {
    Account {
        number: number.into(),
        display_name: name.into(),
        sip_username: number.into(),
        sip_password: password.into(),
    }
}

fn line(line: u8, number: &str, name: &str, transport: Transport) -> LineAccount {
    let password = if line == 1 {
        PASSWORD.to_string()
    } else {
        format!("{PASSWORD}-{line}")
    };
    LineAccount {
        line,
        account: account(number, name, &password),
        transport,
        port: 5060,
        srtp: yggdrasil_telephony::sip_tls::Srtp::Off,
    }
}

fn settings() -> EffectiveSettings {
    EffectiveSettings {
        language: ProvLanguage::It,
        timezone: "Europe/Rome".into(),
        time_format: None,
        ringtone: Ringtone::Default,
    }
}

fn profile(model: &str, mac: &str, accounts: Vec<LineAccount>) -> PhoneProfile {
    PhoneProfile {
        mac: Mac::parse(mac).unwrap(),
        model: find_model(Vendor::Yealink, model).unwrap(),
        accounts,
        sip_host: "pbx.example".into(),
        sip_port: 5060,
        provisioning_url: url(),
        settings: settings(),
        resync_min: 60,
        keys: None,
        expansion_modules: 0,
        firmware: None,
        secure_provisioned: false,
        directory: None,
    }
}

/// Profilo del pezzo 1: T54W, una linea, nessun tasto, nessuna impostazione nuova.
fn t54w(transport: Transport) -> PhoneProfile {
    profile(
        "T54W",
        "80:5e:c0:aa:16:01",
        vec![line(1, "201", "Mario Rossi", transport)],
    )
}

fn key(module: u8, index: u16, action: KeyAction, label: &str) -> ResolvedKey {
    ResolvedKey {
        module,
        index,
        action,
        label: label.into(),
    }
}

fn blf(number: &str) -> KeyAction {
    KeyAction::Blf {
        number: number.into(),
    }
}

/// Tasti 1-4 dell'esempio del Task 1.
fn sample_keys() -> Vec<ResolvedKey> {
    vec![
        key(0, 1, KeyAction::Line { line: 1 }, "Linea 1"),
        key(0, 2, blf("191"), "Anna Bianchi"),
        key(0, 3, blf("7161"), "Parcheggio 7161"),
        key(
            0,
            4,
            KeyAction::SpeedDial {
                number: "*97".into(),
            },
            "Segreteria",
        ),
    ]
}

fn t54w_keys() -> PhoneProfile {
    let mut p = t54w(Transport::Tcp);
    p.keys = Some(sample_keys());
    p
}

fn t54w_keys_with_exp50() -> PhoneProfile {
    let mut p = t54w_keys();
    p.expansion_modules = 1;
    p.keys
        .as_mut()
        .unwrap()
        .push(key(1, 1, blf("193"), "Luca Verdi"));
    p
}

fn w70b() -> PhoneProfile {
    let mut p = profile(
        "W70B",
        "80:5e:c0:aa:16:15",
        vec![
            line(1, "195", "Reparto A", Transport::Tcp),
            line(2, "196", "Magazzino", Transport::Tcp),
        ],
    );
    p.accounts[1].account.sip_password = "s3cr3t-sip-pass-2".into();
    p
}

fn text(file: &yggdrasil_telephony::provisioning::GeneratedFile) -> String {
    String::from_utf8(file.body.clone()).unwrap()
}

/// Mappa chiave -> valore; accetta anche `chiave =` senza spazio finale.
fn yealink_map(cfg: &str) -> BTreeMap<String, String> {
    cfg.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/provisioning/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// Corpo di uno snapshot committato, senza l'intestazione di insta.
fn snapshot_body(name: &str) -> String {
    let raw = std::fs::read_to_string(format!(
        "{}/tests/it/snapshots/{name}.snap",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let body = raw.splitn(3, "---\n").nth(2).unwrap();
    body.to_string()
}

#[test]
fn yealink_t54w_three_lines() {
    let p = profile(
        "T54W",
        "80:5e:c0:aa:16:01",
        vec![
            line(1, "201", "Mario Rossi", Transport::Udp),
            line(2, "202", "Ufficio", Transport::Tcp),
            line(3, "203", "Magazzino", Transport::Udp),
        ],
    );
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn yealink_t54w_keys() {
    insta::assert_snapshot!(text(&generate(&t54w_keys())));
}

#[test]
fn yealink_t54w_keys_with_exp50() {
    insta::assert_snapshot!(text(&generate(&t54w_keys_with_exp50())));
}

#[test]
fn yealink_w70b_two_handsets() {
    insta::assert_snapshot!(text(&generate(&w70b())));
}

#[test]
fn yealink_settings_h12_ring2() {
    let mut p = t54w(Transport::Udp);
    p.settings.time_format = Some(TimeFormat::H12);
    p.settings.ringtone = Ringtone::Ring2;
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn yealink_common_w70b_h24() {
    let m = find_model(Vendor::Yealink, "W70B").unwrap();
    let mut s = settings();
    s.time_format = Some(TimeFormat::H24);
    s.ringtone = Ringtone::Ring3;
    let c = CommonProfile {
        provisioning_url: url(),
        settings: s,
        resync_min: 60,
        firmware: vec![],
    };
    insta::assert_snapshot!(text(&generate_common(m, &c)));
}

const HOSTILE: &str = "A\"<&\r\naccount.1.password = x%\u{202e}'>";

#[test]
fn hostile_labels_yealink() {
    let plain = t54w_keys_with_exp50();
    let mut hostile = plain.clone();
    for k in hostile.keys.as_mut().unwrap() {
        k.label = HOSTILE.into();
    }
    let a = text(&generate(&plain));
    let b = text(&generate(&hostile));
    assert_eq!(a.lines().count(), b.lines().count());
    assert!(!b.contains('\r'));
    assert!(!b.lines().any(|l| l.starts_with("account.1.password = x")));
    let keys = |t: &str| -> Vec<String> {
        t.lines()
            .map(|l| l.split_once(" = ").map_or(l, |(k, _)| k).to_string())
            .collect()
    };
    // Stesse chiavi, nello stesso ordine: nessuna iniettata.
    assert_eq!(keys(&a), keys(&b));
    let map = yealink_map(&b);
    let clean: String = HOSTILE.chars().filter(|c| !c.is_control()).collect();
    assert_eq!(map["linekey.2.label"], clean.trim());
    assert_eq!(map["expansion_module.1.key.1.label"], clean.trim());
}

#[test]
fn managed_keys_write_every_position() {
    let mut p = t54w(Transport::Udp);
    p.keys = Some(Vec::new());
    let t = text(&generate(&p));
    let types: Vec<&str> = t
        .lines()
        .filter(|l| l.starts_with("linekey.") && l.contains(".type = "))
        .collect();
    assert_eq!(types.len(), 27);
    assert!(types.iter().all(|l| l.ends_with(" = 0")));
    // Moduli: solo quelli montati, 60 tasti ciascuno.
    let t = text(&generate(&t54w_keys_with_exp50()));
    let module_types = t
        .lines()
        .filter(|l| l.starts_with("expansion_module.") && l.contains(".type = "))
        .count();
    assert_eq!(module_types, 60);
    assert!(!t.contains("expansion_module.2."));
}

#[test]
fn unmanaged_keys_write_none() {
    let mut p = t54w(Transport::Udp);
    p.expansion_modules = 2;
    let t = text(&generate(&p));
    assert!(!t.contains("linekey."));
    assert!(!t.contains("expansion_module."));
}

#[test]
fn dect_has_handsets_and_no_keys() {
    let mut p = w70b();
    p.keys = Some(sample_keys());
    p.settings.ringtone = Ringtone::Ring2;
    let t = text(&generate(&p));
    let map = yealink_map(&t);
    assert!(!t.contains("linekey."));
    assert!(!t.contains("expansion_module."));
    assert!(!t.contains("ring_type"));
    for n in ["1", "2"] {
        assert_eq!(map[&format!("handset.{n}.incoming_lines")], n);
        assert_eq!(map[&format!("handset.{n}.dial_out_lines")], n);
        assert_eq!(map[&format!("handset.{n}.dial_out_default_line")], n);
    }
    assert_eq!(map["handset.1.name"], "Reparto A");
    assert_eq!(map["account.2.user_name"], "196");
    // Anche il file comune della base non scrive la suoneria.
    let m = find_model(Vendor::Yealink, "W70B").unwrap();
    let c = CommonProfile {
        provisioning_url: url(),
        settings: p.settings.clone(),
        resync_min: 60,
        firmware: vec![],
    };
    assert!(!text(&generate_common(m, &c)).contains("ring_type"));
}

#[test]
fn matches_task1_examples() {
    let mut p = t54w_keys_with_exp50();
    p.settings.time_format = Some(TimeFormat::H24);
    p.settings.ringtone = Ringtone::Ring2;
    let y = yealink_map(&text(&generate(&p)));
    for (k, v) in yealink_map(&fixture("yealink-t54w-keys.cfg")) {
        assert_eq!(y.get(&k), Some(&v), "chiave {k}");
    }
    let y = yealink_map(&text(&generate(&w70b())));
    let expected = yealink_map(&fixture("yealink-w70b.cfg"));
    assert_eq!(y, expected);
}

#[test]
fn piece1_output_unchanged() {
    assert_eq!(
        text(&generate(&t54w(Transport::Udp))),
        snapshot_body("it__provisioning_files__yealink_t54w_udp")
    );
    assert_eq!(
        text(&generate(&t54w(Transport::Tcp))),
        snapshot_body("it__provisioning_files__yealink_t54w_tcp")
    );
    let mut empty = t54w(Transport::Udp);
    empty.accounts.clear();
    assert_eq!(
        text(&generate(&empty)),
        snapshot_body("it__provisioning_files__yealink_without_account")
    );
    let m = find_model(Vendor::Yealink, "T54W").unwrap();
    let c = CommonProfile {
        provisioning_url: url(),
        settings: settings(),
        resync_min: 60,
        firmware: vec![],
    };
    assert_eq!(
        text(&generate_common(m, &c)),
        snapshot_body("it__provisioning_files__yealink_common")
    );
}

#[test]
fn profile_debug_hides_every_password() {
    let d = format!("{:?}", w70b());
    assert!(!d.contains(PASSWORD), "{d}");
    assert!(!d.contains(TOKEN), "{d}");
}
