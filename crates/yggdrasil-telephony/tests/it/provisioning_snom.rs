//! Generatore Snom del pezzo 2: linee, tasti, moduli D7, ora e suoneria.

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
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

fn line(line: u8, number: &str, name: &str, transport: Transport) -> LineAccount {
    let password = if line == 1 {
        PASSWORD.to_string()
    } else {
        format!("{PASSWORD}-{line}")
    };
    LineAccount {
        line,
        account: Account {
            number: number.into(),
            display_name: name.into(),
            sip_username: number.into(),
            sip_password: password,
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

/// Profilo del pezzo 1: D785, una linea, nessun tasto, nessuna impostazione nuova.
fn d785(transport: Transport) -> PhoneProfile {
    PhoneProfile {
        mac: Mac::parse("00:04:13:75:01:E6").unwrap(),
        model: find_model(Vendor::Snom, "D785").unwrap(),
        accounts: vec![line(1, "201", "Mario Rossi", transport)],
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

fn d785_keys() -> PhoneProfile {
    let mut p = d785(Transport::Tcp);
    p.keys = Some(vec![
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
    ]);
    p
}

fn d785_keys_with_d7() -> PhoneProfile {
    let mut p = d785_keys();
    p.expansion_modules = 1;
    p.keys
        .as_mut()
        .unwrap()
        .push(key(1, 1, blf("193"), "Luca Verdi"));
    p
}

fn text(file: &yggdrasil_telephony::provisioning::GeneratedFile) -> String {
    String::from_utf8(file.body.clone()).unwrap()
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/provisioning/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn snapshot_body(name: &str) -> String {
    let raw = std::fs::read_to_string(format!(
        "{}/tests/it/snapshots/{name}.snap",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    raw.splitn(3, "---\n").nth(2).unwrap().to_string()
}

/// Tasto riletto: contesto, etichetta e argomento.
#[derive(Debug, PartialEq, Eq)]
struct Fkey {
    context: String,
    label: String,
    perm: String,
    value: String,
}

/// File Snom riletto: impostazioni (`nome` o `nome[idx]`) e tasti per `idx`.
#[derive(Debug, Default)]
struct Snom {
    settings: BTreeMap<String, String>,
    fkeys: BTreeMap<u32, Fkey>,
}

fn attr(e: &BytesStart, name: &str) -> Option<String> {
    e.try_get_attribute(name).unwrap().map(|a| {
        a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .unwrap()
            .into_owned()
    })
}

fn parse(xml: &str) -> Snom {
    let mut reader = Reader::from_str(xml);
    let mut out = Snom::default();
    let mut current: Option<(String, Option<String>, Option<Fkey>)> = None;
    let mut buf = String::new();
    loop {
        match reader.read_event().expect("XML ben formato") {
            Event::Start(e) => {
                let name = String::from_utf8(e.name().as_ref().to_vec()).unwrap();
                let fkey = (name == "fkey").then(|| Fkey {
                    context: attr(&e, "context").unwrap_or_default(),
                    label: attr(&e, "label").unwrap_or_default(),
                    perm: attr(&e, "perm").unwrap_or_default(),
                    value: String::new(),
                });
                current = Some((name, attr(&e, "idx"), fkey));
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
                if let Some((name, idx, fkey)) = current.take() {
                    match (fkey, idx) {
                        (Some(mut f), Some(idx)) => {
                            f.value = buf.clone();
                            assert!(
                                out.fkeys.insert(idx.parse().unwrap(), f).is_none(),
                                "idx {idx} doppio"
                            );
                        }
                        (None, Some(idx)) => {
                            out.settings.insert(format!("{name}[{idx}]"), buf.clone());
                        }
                        (None, None) => {
                            out.settings.insert(name, buf.clone());
                        }
                        (Some(_), None) => panic!("fkey senza idx"),
                    }
                }
                buf.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

#[test]
fn snom_d785_three_lines() {
    let mut p = d785(Transport::Udp);
    p.accounts.push(line(2, "202", "Ufficio", Transport::Tcp));
    p.accounts.push(line(3, "203", "Magazzino", Transport::Udp));
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn snom_d785_keys() {
    insta::assert_snapshot!(text(&generate(&d785_keys())));
}

#[test]
fn snom_d785_keys_with_d7() {
    insta::assert_snapshot!(text(&generate(&d785_keys_with_d7())));
}

#[test]
fn snom_settings_h12_ring2() {
    let mut p = d785(Transport::Udp);
    p.settings.time_format = Some(TimeFormat::H12);
    p.settings.ringtone = Ringtone::Ring2;
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn snom_common_d785_h24() {
    let m = find_model(Vendor::Snom, "D785").unwrap();
    let mut s = settings();
    s.time_format = Some(TimeFormat::H24);
    s.ringtone = Ringtone::Ring2;
    let c = CommonProfile {
        provisioning_url: url(),
        settings: s,
        resync_min: 60,
        firmware: vec![],
    };
    let t = text(&generate_common(m, &c));
    // La suoneria è per identità: solo nel file con MAC.
    assert!(!t.contains("user_ringer"));
    insta::assert_snapshot!(t);
}

const HOSTILE: &str = "A\"<&\r\n</fkey><user_pass idx=\"1\">x</user_pass>\u{202e}'>";

#[test]
fn hostile_labels_snom() {
    let plain = d785_keys_with_d7();
    let mut hostile = plain.clone();
    for k in hostile.keys.as_mut().unwrap() {
        k.label = HOSTILE.into();
    }
    let a = parse(&text(&generate(&plain)));
    let b = parse(&text(&generate(&hostile)));
    let clean: String = HOSTILE.chars().filter(|c| !c.is_control()).collect();
    assert_eq!(b.fkeys[&1].label, clean);
    assert_eq!(b.fkeys[&24].label, clean);
    assert_eq!(b.fkeys[&1].value, "blf sip:191@pbx.example");
    // Stessi elementi: nessuno iniettato.
    assert_eq!(
        a.settings.keys().collect::<Vec<_>>(),
        b.settings.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        a.fkeys.keys().collect::<Vec<_>>(),
        b.fkeys.keys().collect::<Vec<_>>()
    );
    assert_eq!(b.settings["user_pass[1]"], PASSWORD);
}

#[test]
fn managed_keys_write_every_position() {
    let mut p = d785(Transport::Udp);
    p.keys = Some(Vec::new());
    let s = parse(&text(&generate(&p)));
    assert_eq!(
        s.fkeys.keys().copied().collect::<Vec<_>>(),
        (0..24).collect::<Vec<_>>()
    );
    assert!(s.fkeys.values().all(|f| f.value == "none"
        && f.context == "active"
        && f.label.is_empty()
        && f.perm == "R"));
    // D7: 48 tasti per modulo, dopo i 24 del telefono.
    let s = parse(&text(&generate(&d785_keys_with_d7())));
    assert_eq!(s.fkeys.len(), 24 + 48);
    assert_eq!(*s.fkeys.keys().last().unwrap(), 71);
    // Senza tasti gestiti nessun tasto.
    let t = text(&generate(&d785(Transport::Udp)));
    assert!(!t.contains("fkey") && !t.contains("functionKeys"));
    assert!(!t.contains("fkey_label"));
}

#[test]
fn blf_uses_the_sip_host() {
    let mut p = d785_keys();
    p.sip_host = "sip.altro.example".into();
    p.sip_port = 5080;
    let s = parse(&text(&generate(&p)));
    assert_eq!(s.fkeys[&1].value, "blf sip:191@sip.altro.example");
    assert_eq!(s.fkeys[&2].value, "blf sip:7161@sip.altro.example");
    assert_eq!(s.fkeys[&3].value, "speed *97");
    assert_eq!(s.fkeys[&0].value, "line");
}

#[test]
fn every_line_has_its_identity() {
    let mut p = d785(Transport::Udp);
    p.accounts.push(line(3, "203", "Magazzino", Transport::Tcp));
    p.settings.ringtone = Ringtone::Ring4;
    let s = parse(&text(&generate(&p)));
    assert_eq!(s.settings["user_name[1]"], "201");
    assert_eq!(s.settings["user_name[3]"], "203");
    assert_eq!(s.settings["user_pass[3]"], format!("{PASSWORD}-3"));
    assert_eq!(
        s.settings["user_outbound[3]"],
        "pbx.example:5060;transport=tcp"
    );
    assert!(!s.settings.contains_key("user_outbound[1]"));
    assert_eq!(s.settings["user_ringer[1]"], "Ringer4");
    assert_eq!(s.settings["user_ringer[3]"], "Ringer4");
    assert!(!s.settings.contains_key("user_name[2]"));
}

#[test]
fn matches_task1_examples() {
    let mut p = d785_keys_with_d7();
    p.settings.time_format = Some(TimeFormat::H24);
    p.settings.ringtone = Ringtone::Ring2;
    let got = parse(&text(&generate(&p)));
    let want = parse(&fixture("snom-d785-keys.xml"));
    for (k, v) in &want.settings {
        assert_eq!(got.settings.get(k), Some(v), "impostazione {k}");
    }
    for (idx, f) in &want.fkeys {
        assert_eq!(got.fkeys.get(idx), Some(f), "fkey {idx}");
    }
}

#[test]
fn piece1_output_unchanged() {
    for (transport, snap) in [
        (Transport::Udp, "it__provisioning_files__snom_d785_udp"),
        (Transport::Tcp, "it__provisioning_files__snom_d785_tcp"),
    ] {
        assert_eq!(text(&generate(&d785(transport))), snapshot_body(snap));
    }
    let mut empty = d785(Transport::Udp);
    empty.accounts.clear();
    assert_eq!(
        text(&generate(&empty)),
        snapshot_body("it__provisioning_files__snom_without_account")
    );
    let m = find_model(Vendor::Snom, "D785").unwrap();
    let c = CommonProfile {
        provisioning_url: url(),
        settings: settings(),
        resync_min: 60,
        firmware: vec![],
    };
    assert_eq!(
        text(&generate_common(m, &c)),
        snapshot_body("it__provisioning_files__snom_common_d785")
    );
}
