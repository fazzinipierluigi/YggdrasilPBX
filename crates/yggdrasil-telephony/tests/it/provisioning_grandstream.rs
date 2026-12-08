//! Generatore Grandstream: XML `<gs_provision>` con un elemento per P-value.

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::Event;
use yggdrasil_telephony::provisioning::{
    Account, CommonProfile, EffectiveSettings, KeyAction, LineAccount, Mac, PhoneProfile,
    ProvLanguage, ResolvedKey, Ringtone, TimeFormat, Transport, Vendor, find_model, generate,
    generate_common, grandstream, preview,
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

fn rome_h24() -> EffectiveSettings {
    EffectiveSettings {
        language: ProvLanguage::It,
        timezone: "Europe/Rome".into(),
        time_format: Some(TimeFormat::H24),
        ringtone: Ringtone::Default,
    }
}

fn profile(model: &str, mac: &str, accounts: Vec<LineAccount>) -> PhoneProfile {
    PhoneProfile {
        mac: Mac::parse(mac).unwrap(),
        model: find_model(Vendor::Grandstream, model).unwrap(),
        accounts,
        sip_host: "pbx.example".into(),
        sip_port: 5060,
        provisioning_url: url(),
        settings: rome_h24(),
        resync_min: 60,
        keys: None,
        expansion_modules: 0,
        firmware: None,
        secure_provisioned: false,
        directory: None,
    }
}

/// GRP2614 dell'esempio del Task 1: interno 192, TCP, Roma, italiano, 24 ore.
fn grp2614() -> PhoneProfile {
    profile(
        "GRP2614",
        "00:0b:82:aa:16:11",
        vec![line(1, "192", "Mario Rossi", Transport::Tcp)],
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

fn speed(number: &str) -> KeyAction {
    KeyAction::SpeedDial {
        number: number.into(),
    }
}

fn grp2614_task1_keys() -> PhoneProfile {
    let mut p = grp2614();
    p.keys = Some(vec![
        key(0, 1, KeyAction::Line { line: 1 }, "Linea 1"),
        key(0, 2, blf("191"), "Anna Bianchi"),
        key(0, 3, blf("7161"), "Parcheggio 7161"),
        key(0, 4, speed("0612345678"), "0612345678"),
        key(0, 5, speed("*97"), "Segreteria"),
    ]);
    p
}

/// GXP2170 dell'esempio del Task 1: UDP, Londra, inglese, 12 ore, un modulo.
fn gxp2170() -> PhoneProfile {
    let mut p = profile(
        "GXP2170",
        "00:0b:82:aa:16:21",
        vec![line(1, "192", "Mario Rossi", Transport::Udp)],
    );
    p.settings = EffectiveSettings {
        language: ProvLanguage::En,
        timezone: "Europe/London".into(),
        time_format: Some(TimeFormat::H12),
        ringtone: Ringtone::Default,
    };
    p.expansion_modules = 1;
    p.keys = Some(vec![
        key(0, 1, KeyAction::Line { line: 1 }, "Linea 1"),
        key(0, 2, blf("191"), "Anna Bianchi"),
        key(0, 3, speed("*97"), "Segreteria"),
        key(0, 13, blf("7161"), "Parcheggio 7161"),
        key(0, 14, speed("0612345678"), "0612345678"),
        key(1, 1, blf("193"), "Luca Verdi"),
        key(1, 2, speed("100"), "Centralino"),
    ]);
    p
}

fn common_grp2614() -> String {
    let m = find_model(Vendor::Grandstream, "GRP2614").unwrap();
    let c = CommonProfile {
        provisioning_url: url(),
        settings: rome_h24(),
        resync_min: 60,
        firmware: vec![],
    };
    text(&generate_common(m, &c))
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

/// Elementi foglia (P-value e `mac`) -> testo, con le entità risolte. Un
/// elemento doppio fa fallire il test.
fn gs_map(xml: &str) -> BTreeMap<String, String> {
    let mut reader = Reader::from_str(xml);
    let mut map = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut buf = String::new();
    loop {
        match reader.read_event().expect("XML ben formato") {
            Event::Start(e) => {
                current = Some(String::from_utf8(e.name().as_ref().to_vec()).unwrap());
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
                if let Some(name) = current.take() {
                    assert!(
                        map.insert(name.clone(), buf.clone()).is_none(),
                        "{name} doppio"
                    );
                }
                buf.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    map
}

fn file_map(p: &PhoneProfile) -> BTreeMap<String, String> {
    gs_map(&text(&generate(p)))
}

#[test]
fn grandstream_grp2614_one_line() {
    insta::assert_snapshot!(text(&generate(&grp2614())));
}

#[test]
fn grandstream_grp2614_two_lines_keys() {
    let mut p = grp2614();
    p.accounts.push(line(2, "193", "Ufficio", Transport::Udp));
    p.keys = Some(vec![
        key(0, 1, KeyAction::Line { line: 1 }, "Linea 1"),
        key(0, 2, KeyAction::Line { line: 2 }, "Linea 2"),
        key(0, 3, blf("191"), "Anna Bianchi"),
        key(0, 5, speed("*97"), "Segreteria"),
    ]);
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn grandstream_gxp2170_keys_with_gxp2200ext() {
    insta::assert_snapshot!(text(&generate(&gxp2170())));
}

#[test]
fn grandstream_without_account() {
    let mut p = grp2614();
    p.accounts.clear();
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn grandstream_common_grp2614() {
    insta::assert_snapshot!(common_grp2614());
}

const HOSTILE: &str = "A\"<&\r\n</P1465><P34>x</P34>\u{202e}'>";

#[test]
fn hostile_labels_grandstream() {
    let plain = gxp2170();
    let mut hostile = plain.clone();
    for k in hostile.keys.as_mut().unwrap() {
        k.label = HOSTILE.into();
    }
    hostile.accounts[0].account.display_name = HOSTILE.into();
    let a = file_map(&plain);
    let b = file_map(&hostile);
    let clean: String = HOSTILE.chars().filter(|c| !c.is_control()).collect();
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    assert_eq!(b["P1465"], clean);
    assert_eq!(b["P23002"], clean);
    assert_eq!(b["P3"], clean);
    assert_eq!(b["P34"], PASSWORD);
}

#[test]
fn transport_values() {
    let mut p = grp2614();
    assert_eq!(file_map(&p)["P130"], "1");
    p.accounts[0].transport = Transport::Udp;
    p.accounts.push(line(2, "193", "Ufficio", Transport::Tcp));
    let m = file_map(&p);
    assert_eq!(m["P130"], "0");
    assert_eq!(m["P448"], "1");
}

#[test]
fn every_line_has_its_account_block() {
    let mut p = grp2614();
    p.accounts.push(line(2, "193", "Ufficio", Transport::Udp));
    p.accounts.push(line(4, "194", "Sala", Transport::Udp));
    let m = file_map(&p);
    for (pv, v) in [
        ("P401", "1"),
        ("P417", "193"),
        ("P402", "pbx.example:5060"),
        ("P404", "193"),
        ("P405", "193"),
        ("P406", "s3cr3t-sip-pass-2"),
        ("P407", "Ufficio"),
        ("P601", "1"),
        ("P604", "194"),
        ("P606", "s3cr3t-sip-pass-4"),
    ] {
        assert_eq!(m[pv], v, "{pv}");
    }
    assert!(!m.contains_key("P501"));
}

#[test]
fn common_file_has_no_secrets() {
    let t = common_grp2614();
    let m = gs_map(&t);
    assert!(!m.contains_key("mac"));
    for pv in ["P271", "P270", "P47", "P35", "P36", "P34", "P3", "P130"] {
        assert!(!m.contains_key(pv), "{pv}");
    }
    for needle in [PASSWORD, "Mario", "192", "<mac>"] {
        assert!(!t.contains(needle), "{needle}");
    }
}

#[test]
fn file_contains_only_its_extensions() {
    let mut p = grp2614();
    p.accounts[0].account = Account {
        number: "190".into(),
        display_name: "Uno".into(),
        sip_username: "190".into(),
        sip_password: PASSWORD.into(),
    };
    let m = file_map(&p);
    // I nomi degli elementi (`P193`…) contengono cifre: si guardano solo i valori.
    assert!(m.values().any(|v| v.contains("190")));
    for other in ["191", "192", "193"] {
        assert!(!m.values().any(|v| v.contains(other)), "{other}");
    }
    assert_eq!(m["mac"], "000b82aa1611");
}

#[test]
fn provisioning_url_and_resync() {
    let mut p = grp2614();
    let m = file_map(&p);
    assert_eq!(m["P212"], "2");
    assert_eq!(m["P237"], format!("pbx.example/_prov/{TOKEN}"));
    assert_eq!(m["P194"], "1");
    assert_eq!(m["P193"], "60");
    assert_eq!(m["P238"], "2");
    // Minimo 60 minuti, massimo 86400.
    p.resync_min = 15;
    assert_eq!(file_map(&p)["P193"], "60");
    p.resync_min = 240;
    assert_eq!(file_map(&p)["P193"], "240");
    p.resync_min = 100_000;
    assert_eq!(file_map(&p)["P193"], "86400");
    let c = gs_map(&common_grp2614());
    assert_eq!(c["P237"], format!("pbx.example/_prov/{TOKEN}"));
    assert_eq!(c["P238"], "2");
}

#[test]
fn settings_values() {
    let mut p = grp2614();
    p.settings.time_format = None;
    p.settings.ringtone = Ringtone::Ring3;
    let m = file_map(&p);
    assert!(!m.contains_key("P122"));
    // Nessuna suoneria numerata su Grandstream (Task 1, deviazione 5).
    assert!(!m.contains_key("P104") && !m.contains_key("P8398"));
    for (zone, posix) in [
        ("UTC", "TZN+0"),
        (
            "Europe/Paris",
            "CET-1CEST-2,M3.5.0/02:00:00,M10.5.0/03:00:00",
        ),
        (
            "Europe/Athens",
            "EET-2EEST-3,M3.5.0/03:00:00,M10.5.0/04:00:00",
        ),
        ("Europe/Moscow", "MSK-3"),
        ("Asia/Kolkata", "TZN-5:30"),
        ("America/Bogota", "TZN+5"),
    ] {
        p.settings.timezone = zone.into();
        assert_eq!(file_map(&p)["P64"], posix, "{zone}");
    }
}

#[test]
fn matches_task1_examples() {
    let got = file_map(&grp2614_task1_keys());
    for (k, v) in gs_map(&fixture("grandstream-grp2614.xml")) {
        assert_eq!(got.get(&k), Some(&v), "GRP2614 {k}");
    }
    let got = file_map(&gxp2170());
    for (k, v) in gs_map(&fixture("grandstream-gxp2170.xml")) {
        assert_eq!(got.get(&k), Some(&v), "GXP2170 {k}");
    }
    let got = gs_map(&common_grp2614());
    let want = gs_map(&fixture("grandstream-common.xml"));
    assert_eq!(got, want);
}

/// Stessi P-value sulle due famiglie, codici di modalità diversi (Task 1, vincolo 3).
#[test]
fn grp_and_gxp_use_their_mode_codes() {
    let keys = vec![
        key(0, 1, KeyAction::Line { line: 1 }, "Linea 1"),
        key(0, 2, blf("191"), "Anna"),
        key(0, 3, speed("100"), "Centralino"),
        key(0, 13, blf("191"), "Anna"),
        key(0, 14, speed("100"), "Centralino"),
    ];
    let mut grp = profile(
        "GRP2613",
        "00:0b:82:aa:16:13",
        vec![line(1, "192", "Mario Rossi", Transport::Udp)],
    );
    grp.keys = Some(keys.clone());
    let mut gxp = profile(
        "GXP2135",
        "00:0b:82:aa:16:35",
        vec![line(1, "192", "Mario Rossi", Transport::Udp)],
    );
    gxp.keys = Some(keys);
    let g = file_map(&grp);
    let x = file_map(&gxp);
    // VPK 1-3 (fissi su entrambi): P1363, P1365, P1367.
    assert_eq!((g["P1363"].as_str(), x["P1363"].as_str()), ("31", "0"));
    assert_eq!((g["P1365"].as_str(), x["P1365"].as_str()), ("1", "11"));
    assert_eq!((g["P1367"].as_str(), x["P1367"].as_str()), ("0", "10"));
    // VPK 13-14 (dinamici): P23824, P23828.
    assert_eq!((g["P23824"].as_str(), x["P23824"].as_str()), ("1", "1"));
    assert_eq!((g["P23828"].as_str(), x["P23828"].as_str()), ("0", "0"));
    assert_eq!(g["P23827"], "191");
    // Ultima posizione: GRP2613 24 VPK, GXP2135 32 VPK, tutte scritte.
    assert_eq!(g["P23868"], "-1");
    assert!(!g.contains_key("P23872"));
    assert_eq!(x["P23900"], "-1");
    assert!(!x.contains_key("P23904"));
}

#[test]
fn line_only_on_fixed_vpks() {
    let mut p = grp2614();
    p.keys = Some(vec![
        key(0, 6, KeyAction::Line { line: 1 }, "Linea 1"),
        key(0, 1, KeyAction::Line { line: 1 }, "Linea 1"),
    ]);
    let m = file_map(&p);
    assert_eq!(m["P1363"], "31");
    // VPK 6 dinamico: nessuna linea.
    assert_eq!(m["P1373"], "-1");
    assert_eq!(m["P1475"], "");
}

#[test]
fn gxp2160_mpk_and_gxp16xx_keys() {
    let mut p = profile(
        "GXP2160",
        "00:0b:82:aa:21:60",
        vec![line(1, "192", "Mario Rossi", Transport::Udp)],
    );
    p.keys = Some(vec![
        key(0, 24, blf("191"), "Anna"),
        key(0, 25, blf("193"), "Luca"),
        key(0, 32, speed("100"), "Centralino"),
        key(0, 48, blf("194"), "Sala"),
    ]);
    let m = file_map(&p);
    // VPK 24: P23868…; MPK 1: P323, P301, P302, P303; MPK 8: P353…; MPK 24: P1460…
    assert_eq!(m["P23868"], "1");
    assert_eq!(
        (
            m["P323"].as_str(),
            m["P301"].as_str(),
            m["P302"].as_str(),
            m["P303"].as_str()
        ),
        ("1", "0", "Luca", "193")
    );
    assert_eq!(
        (m["P353"].as_str(), m["P355"].as_str(), m["P356"].as_str()),
        ("0", "Centralino", "100")
    );
    assert_eq!((m["P1460"].as_str(), m["P1463"].as_str()), ("1", "194"));
    assert_eq!(m["P329"], "-1");
    assert!(!m.contains_key("P23872"));

    let mut p = profile(
        "GXP1630",
        "00:0b:82:aa:16:30",
        vec![line(1, "192", "Mario Rossi", Transport::Udp)],
    );
    p.keys = Some(vec![
        key(0, 1, KeyAction::Line { line: 1 }, "Linea 1"),
        key(0, 2, blf("191"), "Anna"),
        key(0, 4, blf("193"), "Luca"),
        key(0, 11, speed("100"), "Centralino"),
    ]);
    let m = file_map(&p);
    // Line Key 1-3: codici dei VPK fissi GXP.
    assert_eq!((m["P1363"].as_str(), m["P1365"].as_str()), ("0", "11"));
    // Line Key vuota: torna alla sua linea (predefinito del telefono).
    assert_eq!((m["P1367"].as_str(), m["P1368"].as_str()), ("0", "2"));
    // MPK 1 e 8: BLF 1, chiamata rapida 0; MPK vuoti come chiamata rapida senza numero.
    assert_eq!((m["P323"].as_str(), m["P303"].as_str()), ("1", "193"));
    assert_eq!((m["P353"].as_str(), m["P356"].as_str()), ("0", "100"));
    assert_eq!((m["P324"].as_str(), m["P306"].as_str()), ("0", ""));
    assert!(!m.contains_key("P357"));
    assert!(!m.contains_key("P23800"));
}

#[test]
fn modules_only_when_mounted() {
    let mut p = gxp2170();
    p.expansion_modules = 0;
    let m = file_map(&p);
    assert!(!m.contains_key("P23000"));
    p.expansion_modules = 2;
    let m = file_map(&p);
    // Modulo 2, tasto 40: 23000 + 200 + 5·39 = 23395.
    assert_eq!(m["P23395"], "-1");
    assert!(!m.contains_key("P23400"));
    // Senza tasti gestiti nessun tasto.
    p.keys = None;
    let m = file_map(&p);
    assert!(!m.contains_key("P1363") && !m.contains_key("P23000"));
}

#[test]
fn content_type_and_preview() {
    let p = grp2614();
    assert_eq!(
        grandstream::mac_file(&p).content_type,
        "application/xml; charset=utf-8"
    );
    let t = preview(&p);
    assert!(!t.contains(PASSWORD) && !t.contains(TOKEN));
    assert!(t.contains("********"));
    let d = format!("{p:?}");
    assert!(!d.contains(PASSWORD) && !d.contains(TOKEN));
}
