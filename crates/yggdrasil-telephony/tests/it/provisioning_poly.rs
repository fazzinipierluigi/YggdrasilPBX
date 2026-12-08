//! Generatore Poly: master `<mac>.cfg` / `000000000000.cfg` senza segreti e
//! file del telefono `<mac>-yggdrasil.cfg` (Task 1, vincolo 5).

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::Event;
use yggdrasil_telephony::provisioning::{
    Account, CommonProfile, EffectiveSettings, GeneratedFile, KeyAction, LineAccount, Mac,
    PhoneProfile, ProvLanguage, ResolvedKey, Ringtone, TimeFormat, Transport, Vendor, find_model,
    generate, generate_common, generate_secondary, poly, preview,
};

const TOKEN: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const PASSWORD: &str = "s3cr3t-sip-pass";

fn url() -> String {
    format!("https://pbx.example/_prov/{TOKEN}/")
}

fn line(line: u8, number: &str, name: &str, transport: Transport) -> LineAccount {
    LineAccount {
        line,
        account: Account {
            number: number.into(),
            display_name: name.into(),
            sip_username: number.into(),
            sip_password: if line == 1 {
                PASSWORD.into()
            } else {
                format!("{PASSWORD}-{line}")
            },
        },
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

fn key(index: u16, action: KeyAction, label: &str) -> ResolvedKey {
    ResolvedKey {
        module: 0,
        index,
        action,
        label: label.into(),
    }
}

fn blf(index: u16, number: &str, label: &str) -> ResolvedKey {
    key(
        index,
        KeyAction::Blf {
            number: number.into(),
        },
        label,
    )
}

fn speed(index: u16, number: &str, label: &str) -> ResolvedKey {
    key(
        index,
        KeyAction::SpeedDial {
            number: number.into(),
        },
        label,
    )
}

/// VVX450 con la sola linea 1 (interno 194, TCP), nessun tasto, nessuna impostazione nuova.
fn vvx450() -> PhoneProfile {
    PhoneProfile {
        mac: Mac::parse("64:16:7f:aa:16:13").unwrap(),
        model: find_model(Vendor::Poly, "VVX450").unwrap(),
        accounts: vec![line(1, "194", "Mario Rossi", Transport::Tcp)],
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

fn task1_keys() -> Vec<ResolvedKey> {
    vec![
        key(1, KeyAction::Line { line: 1 }, "Linea 1"),
        blf(2, "191", "Anna Bianchi"),
        speed(3, "0612345678", "0612345678"),
    ]
}

/// Il profilo dei fixture `poly-vvx450.cfg`: 24 ore, suoneria 2, tasti.
fn vvx450_task1() -> PhoneProfile {
    let mut p = vvx450();
    p.settings.time_format = Some(TimeFormat::H24);
    p.settings.ringtone = Ringtone::Ring2;
    p.keys = Some(task1_keys());
    p
}

fn e450_task1() -> PhoneProfile {
    let mut p = vvx450_task1();
    p.mac = Mac::parse("48:25:67:aa:16:14").unwrap();
    p.model = find_model(Vendor::Poly, "EdgeE450").unwrap();
    p
}

fn common() -> CommonProfile {
    CommonProfile {
        provisioning_url: url(),
        settings: settings(),
        resync_min: 60,
        firmware: vec![],
    }
}

fn text(file: &GeneratedFile) -> String {
    String::from_utf8(file.body.clone()).unwrap()
}

/// Tutti gli attributi del documento (nome → valore, entità risolte).
/// Fallisce se l'XML non è ben formato o un attributo è ripetuto.
fn attrs(xml: &str) -> BTreeMap<String, String> {
    let mut reader = Reader::from_str(xml);
    let mut map = BTreeMap::new();
    loop {
        match reader.read_event().expect("XML ben formato") {
            Event::Start(e) | Event::Empty(e) => {
                for a in e.attributes() {
                    let a = a.expect("attributo ben formato");
                    let name = String::from_utf8(a.key.as_ref().to_vec()).unwrap();
                    let value = a
                        .normalized_value(quick_xml::XmlVersion::Explicit1_0)
                        .unwrap();
                    assert!(
                        map.insert(name.clone(), value.into_owned()).is_none(),
                        "attributo ripetuto: {name}"
                    );
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    map
}

fn phone(p: &PhoneProfile) -> String {
    text(&poly::phone_file(p))
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/provisioning/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

#[test]
fn poly_master() {
    insta::assert_snapshot!(text(&generate(&vvx450())));
}

#[test]
fn poly_common_master() {
    let m = find_model(Vendor::Poly, "VVX450").unwrap();
    insta::assert_snapshot!(text(&generate_common(m, &common())));
}

#[test]
fn poly_vvx450_one_line() {
    insta::assert_snapshot!(phone(&vvx450()));
}

#[test]
fn poly_vvx450_two_lines_keys() {
    let mut p = vvx450_task1();
    p.accounts
        .push(line(2, "195", "Luca Verdi", Transport::Tcp));
    let mut keys = task1_keys();
    keys.push(key(4, KeyAction::Line { line: 2 }, "Linea 2"));
    keys.push(blf(5, "7161", "Parcheggio 1"));
    keys.push(speed(12, "*97", "Segreteria"));
    p.keys = Some(keys);
    insta::assert_snapshot!(phone(&p));
}

#[test]
fn poly_edge_e450_keys() {
    insta::assert_snapshot!(phone(&e450_task1()));
}

#[test]
fn poly_without_account() {
    let mut p = vvx450();
    p.accounts.clear();
    insta::assert_snapshot!(phone(&p));
}

#[test]
fn master_has_no_secrets() {
    let p = vvx450_task1();
    let m = find_model(Vendor::Poly, "VVX450").unwrap();
    let mac = text(&generate(&p));
    let common = text(&generate_common(m, &common()));
    for t in [&mac, &common] {
        for needle in [PASSWORD, "password", "194", "Mario", TOKEN, "reg.", "_prov"] {
            assert!(!t.contains(needle), "{needle} in {t}");
        }
    }
    assert_eq!(
        attrs(&mac)["CONFIG_FILES"],
        "64167faa1613-yggdrasil.cfg",
        "nome letterale nel <mac>.cfg"
    );
    assert_eq!(
        attrs(&common)["CONFIG_FILES"],
        "[PHONE_MAC_ADDRESS]-yggdrasil.cfg"
    );
    // Il file con le password è il secondo file; nessun device.*.
    let secondary = text(&generate_secondary(&p).unwrap());
    assert_eq!(secondary, phone(&p));
    assert!(secondary.contains(PASSWORD));
    assert!(!secondary.contains("device."));
    assert_eq!(
        poly::phone_file(&p).content_type,
        "application/xml; charset=utf-8"
    );
}

#[test]
fn hostile_labels_poly() {
    let hostile = "\" reg.1.auth.password=\"x<&\r\n!$'^\u{202e}";
    let mut p = vvx450_task1();
    p.accounts[0].account.display_name = hostile.into();
    p.keys = Some(vec![
        blf(2, "191", hostile),
        speed(3, "0612345678", hostile),
    ]);
    let xml = phone(&p);
    let a = attrs(&xml);
    let clean: String = hostile.chars().filter(|c| !c.is_control()).collect();
    assert_eq!(a["reg.1.auth.password"], PASSWORD);
    assert_eq!(a["reg.1.displayName"], clean);
    assert_eq!(a["attendant.resourceList.1.label"], clean);
    // Etichette EFK senza i caratteri riservati.
    let efk: String = clean
        .chars()
        .filter(|c| !matches!(c, '!' | '\'' | '$' | '^'))
        .collect();
    assert_eq!(a["efk.efklist.1.label"], efk);
    assert!(!xml.contains('\r'));
}

#[test]
fn transport_values() {
    let mut p = vvx450();
    assert_eq!(attrs(&phone(&p))["reg.1.server.1.transport"], "TCPOnly");
    p.accounts[0].transport = Transport::Udp;
    assert_eq!(attrs(&phone(&p))["reg.1.server.1.transport"], "UDPOnly");
}

#[test]
fn blf_entries_follow_key_order() {
    let mut p = vvx450();
    p.keys = Some(vec![
        blf(9, "193", "Tre"),
        blf(2, "191", "Uno"),
        speed(7, "100", "Cento"),
        blf(5, "192", "Due"),
    ]);
    let a = attrs(&phone(&p));
    for (pos, resource, number) in [(2, 1, "191"), (5, 2, "192"), (9, 3, "193")] {
        assert_eq!(a[&format!("lineKey.{pos}.category")], "BLF");
        assert_eq!(a[&format!("lineKey.{pos}.index")], resource.to_string());
        assert_eq!(
            a[&format!("attendant.resourceList.{resource}.address")],
            number
        );
    }
    assert_eq!(a["lineKey.7.category"], "EFK");
    assert_eq!(a["lineKey.7.index"], "1");
    assert_eq!(a["efk.efklist.1.action.string"], "100$Tinvite$");
    assert_eq!(a["lineKey.1.category"], "Unassigned");
    assert!(!a.contains_key("lineKey.1.index"));
    assert!(!a.contains_key("lineKey.13.category"));
    assert!(!a.contains_key("attendant.resourceList.4.address"));
    // Senza tasti gestiti: nessun lineKey.
    assert!(!phone(&vvx450()).contains("lineKey"));
}

#[test]
fn timezones_and_settings() {
    let mut p = vvx450();
    p.settings.timezone = "Europe/London".into();
    let a = attrs(&phone(&p));
    assert_eq!(a["tcpIpApp.sntp.gmtOffset"], "0");
    assert_eq!(a["tcpIpApp.sntp.daylightSavings.enable"], "1");
    assert_eq!(a["tcpIpApp.sntp.daylightSavings.start.time"], "1");
    assert_eq!(a["tcpIpApp.sntp.daylightSavings.stop.time"], "2");
    p.settings.timezone = "UTC".into();
    let a = attrs(&phone(&p));
    assert_eq!(a["tcpIpApp.sntp.gmtOffset"], "0");
    assert_eq!(a["tcpIpApp.sntp.daylightSavings.enable"], "0");
    assert!(!a.contains_key("tcpIpApp.sntp.daylightSavings.start.month"));
    p.settings.timezone = "Asia/Kolkata".into();
    let a = attrs(&phone(&p));
    assert_eq!(a["tcpIpApp.sntp.gmtOffset"], "19800");
    assert_eq!(a["tcpIpApp.sntp.daylightSavings.enable"], "0");
    // Inglese, 12 ore, suoneria 5; formato dell'ora non impostato: nessuna chiave.
    p.settings.language = ProvLanguage::En;
    p.settings.time_format = Some(TimeFormat::H12);
    p.settings.ringtone = Ringtone::Ring5;
    let a = attrs(&phone(&p));
    assert_eq!(a["lcl.ml.lang"], "English_United_Kingdom");
    assert_eq!(a["lcl.datetime.time.24HourClock"], "0");
    assert_eq!(a["lcl.ml.lang.clock.5.24HourClock"], "0");
    assert_eq!(a["reg.1.ringType"], "ringer6");
    let a = attrs(&phone(&vvx450()));
    assert!(!a.keys().any(|k| k.contains("24HourClock")));
    assert!(!a.contains_key("reg.1.ringType"));
    assert_eq!(a["prov.polling.period"], "3600");
}

#[test]
fn matches_task1_examples() {
    for (profile, name) in [
        (vvx450_task1(), "poly-vvx450.cfg"),
        (e450_task1(), "poly-edge-e450.cfg"),
    ] {
        let generated = attrs(&phone(&profile));
        for (k, v) in attrs(&fixture(name)) {
            assert_eq!(generated.get(&k), Some(&v), "{name}: attributo {k}");
        }
    }
    assert_eq!(
        attrs(&text(&generate(&vvx450_task1()))),
        attrs(&fixture("poly-master.cfg"))
    );
}

#[test]
fn edge_e450_writes_every_position() {
    let a = attrs(&phone(&e450_task1()));
    let n = a
        .keys()
        .filter(|k| k.starts_with("lineKey.") && k.ends_with(".category"))
        .count();
    assert_eq!(n, 44);
    assert_eq!(a["lineKey.44.category"], "Unassigned");
}

#[test]
fn preview_shows_the_phone_file_without_secrets() {
    let t = preview(&vvx450_task1());
    assert!(t.contains("reg.1.auth.password=\"********\""));
    assert!(!t.contains(PASSWORD) && !t.contains(TOKEN));
}
