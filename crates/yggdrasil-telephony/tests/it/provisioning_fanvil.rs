//! Generatore Fanvil X-U: XML `sysConf` servito come `<mac>.cfg` (Task 1, vincolo 4).

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::Event;
use yggdrasil_telephony::provisioning::{
    Account, CommonProfile, EffectiveSettings, GeneratedFile, KeyAction, LineAccount, Mac,
    PhoneProfile, ProvLanguage, ResolvedKey, Ringtone, TimeFormat, Transport, Vendor, fanvil,
    find_model, generate, generate_common, preview,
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

/// X4U con la sola linea 1 (interno 193, TCP), nessun tasto, nessuna impostazione nuova.
fn x4u() -> PhoneProfile {
    PhoneProfile {
        mac: Mac::parse("0c:38:3e:aa:16:12").unwrap(),
        model: find_model(Vendor::Fanvil, "X4U").unwrap(),
        accounts: vec![line(1, "193", "Luca Verdi", Transport::Tcp)],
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

/// Tasti del fixture del Task 1: linea 1, BLF 191, chiamata rapida.
fn task1_keys() -> Vec<ResolvedKey> {
    vec![
        key(1, KeyAction::Line { line: 1 }, "Linea 1"),
        key(
            2,
            KeyAction::Blf {
                number: "191".into(),
            },
            "Anna Bianchi",
        ),
        key(
            3,
            KeyAction::SpeedDial {
                number: "0612345678".into(),
            },
            "0612345678",
        ),
    ]
}

/// Il profilo del fixture `fanvil-x4u.cfg`: 24 ore, suoneria 2, tasti.
fn x4u_task1() -> PhoneProfile {
    let mut p = x4u();
    p.settings.time_format = Some(TimeFormat::H24);
    p.settings.ringtone = Ringtone::Ring2;
    p.keys = Some(task1_keys());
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

/// Percorso degli elementi foglia (con `@indice` per gli elementi con `index`) → testo.
/// Fallisce se l'XML non è ben formato.
fn xml_paths(xml: &str) -> BTreeMap<String, String> {
    let mut reader = Reader::from_str(xml);
    let mut map = BTreeMap::new();
    let mut stack: Vec<String> = Vec::new();
    let mut buf = String::new();
    loop {
        match reader.read_event().expect("XML ben formato") {
            Event::Start(e) => {
                let mut name = String::from_utf8(e.name().as_ref().to_vec()).unwrap();
                for a in e.attributes() {
                    let a = a.unwrap();
                    if a.key.as_ref() == b"index" {
                        name.push('@');
                        name.push_str(&String::from_utf8_lossy(&a.value));
                    }
                }
                stack.push(name);
                buf.clear();
            }
            Event::Text(t) => buf.push_str(&t.decode().unwrap()),
            Event::GeneralRef(r) => {
                let name = r.decode().unwrap();
                if let Some(ch) = r.resolve_char_ref().unwrap() {
                    buf.push(ch);
                } else {
                    buf.push_str(quick_xml::escape::resolve_predefined_entity(&name).unwrap());
                }
            }
            Event::End(_) => {
                let path = stack.join("/");
                stack.pop();
                let prefix = format!("{path}/");
                if !buf.trim().is_empty() || !map.keys().any(|k: &String| k.starts_with(&prefix)) {
                    map.insert(path, buf.trim().to_string());
                }
                buf.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    map
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/provisioning/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

#[test]
fn fanvil_x4u_one_line() {
    insta::assert_snapshot!(text(&generate(&x4u())));
}

#[test]
fn fanvil_x4u_two_lines_keys() {
    let mut p = x4u_task1();
    p.accounts
        .push(line(2, "194", "Mario Rossi", Transport::Tcp));
    let mut keys = task1_keys();
    keys.push(key(7, KeyAction::Line { line: 2 }, "Linea 2"));
    keys.push(key(
        30,
        KeyAction::SpeedDial {
            number: "*97".into(),
        },
        "Segreteria",
    ));
    p.keys = Some(keys);
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn fanvil_without_account() {
    let mut p = x4u();
    p.accounts.clear();
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn fanvil_common_x4u() {
    let m = find_model(Vendor::Fanvil, "X4U").unwrap();
    let mut c = common();
    c.settings.time_format = Some(TimeFormat::H12);
    insta::assert_snapshot!(text(&generate_common(m, &c)));
}

#[test]
fn fanvil_x3u_sidekeys() {
    let mut p = x4u_task1();
    p.model = find_model(Vendor::Fanvil, "X3U").unwrap();
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn hostile_labels_fanvil() {
    let hostile = "A\"<&\r\n</Title><Type>9</Type><Title>x\u{202e}'>";
    let mut p = x4u_task1();
    p.accounts[0].account.display_name = hostile.into();
    p.keys = Some(vec![key(
        2,
        KeyAction::Blf {
            number: "191".into(),
        },
        hostile,
    )]);
    let xml = text(&generate(&p));
    let map = xml_paths(&xml);
    let clean: String = hostile.chars().filter(|c| !c.is_control()).collect();
    assert_eq!(map["sysConf/sip/line@1/DisplayName"], clean);
    assert_eq!(map["sysConf/dsskey/internal@1/Fkey@2/Title"], clean);
    assert_eq!(map["sysConf/dsskey/internal@1/Fkey@2/Type"], "1");
    // Nessun elemento iniettato: stessi percorsi del file con un'etichetta normale.
    let mut plain = p.clone();
    plain.accounts[0].account.display_name = "Luca Verdi".into();
    plain.keys = Some(vec![key(
        2,
        KeyAction::Blf {
            number: "191".into(),
        },
        "Anna",
    )]);
    let plain_map = xml_paths(&text(&generate(&plain)));
    assert_eq!(
        map.keys().collect::<Vec<_>>(),
        plain_map.keys().collect::<Vec<_>>()
    );
    assert!(!xml.contains('\r'));
}

#[test]
fn transport_values() {
    let mut p = x4u();
    let map = xml_paths(&text(&generate(&p)));
    assert_eq!(map["sysConf/sip/line@1/Transport"], "1");
    p.accounts[0].transport = Transport::Udp;
    let map = xml_paths(&text(&generate(&p)));
    assert_eq!(map["sysConf/sip/line@1/Transport"], "0");
}

#[test]
fn file_contains_only_its_extensions() {
    let mut p = x4u();
    p.accounts = vec![
        line(1, "190", "Uno", Transport::Udp),
        line(2, "192", "Due", Transport::Udp),
    ];
    let t = text(&generate(&p));
    assert!(!t.contains("191") && !t.contains("193"));
    let map = xml_paths(&t);
    assert_eq!(map["sysConf/sip/line@1/RegisterUser"], "190");
    assert_eq!(map["sysConf/sip/line@2/RegisterUser"], "192");
    assert_eq!(
        map["sysConf/sip/line@2/RegisterPswd"],
        format!("{PASSWORD}-2")
    );
    assert!(!map.keys().any(|k| k.contains("line@3")));
    // Il file comune non ha linee né segreti.
    let m = find_model(Vendor::Fanvil, "X4U").unwrap();
    let c = text(&generate_common(m, &common()));
    for needle in ["<line", "RegisterPswd", PASSWORD, "190", "Uno"] {
        assert!(!c.contains(needle), "{needle} in {c}");
    }
    assert_eq!(
        fanvil::mac_file(&p).content_type,
        "application/xml; charset=utf-8"
    );
}

#[test]
fn provisioning_url_and_resync() {
    let mut p = x4u();
    let map = xml_paths(&text(&generate(&p)));
    assert_eq!(
        map["sysConf/ap/FlashServerIP"],
        format!("https://pbx.example/_prov/{TOKEN}")
    );
    assert_eq!(map["sysConf/ap/FlashFileName"], "$mac.cfg");
    assert_eq!(map["sysConf/ap/FlashProtocol"], "5");
    assert_eq!(map["sysConf/ap/FlashInterval"], "1");
    assert_eq!(map["sysConf/ap/DownloadCommonConf"], "1");
    for (min, hours) in [(15, "1"), (90, "2"), (1440, "24")] {
        p.resync_min = min;
        let map = xml_paths(&text(&generate(&p)));
        assert_eq!(map["sysConf/ap/FlashInterval"], hours, "{min}");
    }
    let m = find_model(Vendor::Fanvil, "X4U").unwrap();
    let c = xml_paths(&text(&generate_common(m, &common())));
    assert_eq!(
        c["sysConf/ap/FlashServerIP"],
        format!("https://pbx.example/_prov/{TOKEN}")
    );
    // Nessun fuso (Task 1, deviazione 9).
    assert!(!text(&generate(&x4u_task1())).contains("TimeZone"));
}

#[test]
fn keys_cover_every_position() {
    for (model, internal, per_page) in [("X4U", 5, 6), ("X6U", 5, 12), ("X210", 3, 32)] {
        let mut p = x4u_task1();
        p.model = find_model(Vendor::Fanvil, model).unwrap();
        let map = xml_paths(&text(&generate(&p)));
        let types: Vec<_> = map
            .keys()
            .filter(|k| k.starts_with("sysConf/dsskey/") && k.ends_with("/Type"))
            .collect();
        assert_eq!(types.len(), internal * per_page, "{model}");
        let last = format!("sysConf/dsskey/internal@{internal}/Fkey@{per_page}/Type");
        assert_eq!(map[&last], "0", "{model}");
    }
    // Senza tasti gestiti nessun DSS.
    assert!(!text(&generate(&x4u())).contains("dsskey"));
}

#[test]
fn matches_task1_examples() {
    let generated = xml_paths(&text(&generate(&x4u_task1())));
    for (k, v) in xml_paths(&fixture("fanvil-x4u.cfg")) {
        assert_eq!(generated.get(&k), Some(&v), "elemento {k}");
    }
}

#[test]
fn preview_hides_password_and_token() {
    let t = preview(&x4u_task1());
    assert!(!t.contains(PASSWORD) && !t.contains(TOKEN));
    assert!(t.contains("********") && t.contains("/_prov/&lt;token&gt;"));
}
