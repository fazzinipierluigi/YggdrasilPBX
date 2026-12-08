//! Generatore Gigaset (N610, N670, N870): `<MAC>.xml` con `productID="e2"`,
//! un `SipProvider.0` condiviso e `SipAccount.0000N` per il portatile N
//! (Task 1, vincolo 6).

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::Event;
use yggdrasil_telephony::provisioning::{
    Account, EffectiveSettings, GeneratedFile, KeyAction, LineAccount, Mac, PhoneProfile,
    ProvLanguage, ResolvedKey, Ringtone, TimeFormat, Transport, Vendor, find_model, generate,
    gigaset, preview,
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

/// Il profilo del fixture `gigaset-n870.xml`: portatile 1 = 196, portatile 2 = 192, TCP.
fn n870() -> PhoneProfile {
    PhoneProfile {
        mac: Mac::parse("7C:2F:80:AA:16:16").unwrap(),
        model: find_model(Vendor::Gigaset, "N870").unwrap(),
        accounts: vec![
            line(1, "196", "Magazzino", Transport::Tcp),
            line(2, "192", "Mario Rossi", Transport::Tcp),
        ],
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

fn n610() -> PhoneProfile {
    let mut p = n870();
    p.model = find_model(Vendor::Gigaset, "N610").unwrap();
    p.accounts.truncate(1);
    p.accounts[0].transport = Transport::Udp;
    p
}

fn text(file: &GeneratedFile) -> String {
    String::from_utf8(file.body.clone()).unwrap()
}

/// `<param name value>` → mappa, più gli attributi di `<provisioning>`.
/// Fallisce se l'XML non è ben formato o un parametro è ripetuto.
fn params(xml: &str) -> BTreeMap<String, String> {
    let mut reader = Reader::from_str(xml);
    let mut map = BTreeMap::new();
    loop {
        match reader.read_event().expect("XML ben formato") {
            Event::Start(e) | Event::Empty(e) => {
                let mut name = None;
                let mut value = None;
                for a in e.attributes() {
                    let a = a.expect("attributo ben formato");
                    let v = a
                        .normalized_value(quick_xml::XmlVersion::Explicit1_0)
                        .unwrap()
                        .into_owned();
                    match a.key.as_ref() {
                        b"name" => name = Some(v),
                        b"value" => value = Some(v),
                        other => {
                            let key = format!(
                                "{}@{}",
                                String::from_utf8_lossy(e.name().as_ref()),
                                String::from_utf8_lossy(other)
                            );
                            map.insert(key, v);
                        }
                    }
                }
                if let (Some(n), Some(v)) = (name, value) {
                    assert!(
                        map.insert(n.clone(), v).is_none(),
                        "parametro ripetuto: {n}"
                    );
                }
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
fn gigaset_n870_two_handsets() {
    insta::assert_snapshot!(text(&generate(&n870())));
}

#[test]
fn gigaset_n610_one_handset() {
    insta::assert_snapshot!(text(&generate(&n610())));
}

#[test]
fn gigaset_without_account() {
    let mut p = n870();
    p.accounts.clear();
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn hostile_display_name_gigaset() {
    let hostile = "A\"/><param name=\"SipAccount.00001.AuthPassword\" value=\"x<&\r\n'\u{202e}";
    let mut p = n870();
    p.accounts[0].account.display_name = hostile.into();
    let xml = text(&generate(&p));
    let map = params(&xml);
    let clean: String = hostile.chars().filter(|c| !c.is_control()).collect();
    assert_eq!(map["SipAccount.00001.DisplayName"], clean);
    assert_eq!(map["SipAccount.00001.AuthPassword"], PASSWORD);
    assert_eq!(
        map.len(),
        params(&text(&generate(&n870()))).len(),
        "nessun parametro in più"
    );
    assert!(!xml.contains('\r'));
}

#[test]
fn transport_values() {
    let mut p = n870();
    assert_eq!(
        params(&text(&generate(&p)))["SipProvider.0.TransportProtocol"],
        "2"
    );
    for l in &mut p.accounts {
        l.transport = Transport::Udp;
    }
    assert_eq!(
        params(&text(&generate(&p)))["SipProvider.0.TransportProtocol"],
        "1"
    );
}

#[test]
fn file_contains_only_its_extensions() {
    let mut p = n870();
    p.accounts = vec![
        line(1, "190", "Uno", Transport::Udp),
        line(3, "193", "Tre", Transport::Udp),
    ];
    let t = text(&generate(&p));
    assert!(!t.contains("191") && !t.contains("196"));
    let map = params(&t);
    assert_eq!(map["SipAccount.00001.UserName"], "190");
    assert_eq!(map["SipAccount.00003.UserName"], "193");
    assert_eq!(
        map["SipAccount.00003.AuthPassword"],
        format!("{PASSWORD}-3")
    );
    assert!(!map.keys().any(|k| k.starts_with("SipAccount.00002.")));
    assert!(!map.keys().any(|k| k.starts_with("SipProvider.1.")));
    assert_eq!(
        gigaset::mac_file(&p).content_type,
        "application/xml; charset=utf-8"
    );
}

#[test]
fn ignores_keys_and_ringtone() {
    let plain = text(&generate(&n870()));
    let mut p = n870();
    p.settings.ringtone = Ringtone::Ring3;
    p.settings.time_format = Some(TimeFormat::H12);
    p.settings.language = ProvLanguage::En;
    p.keys = Some(vec![ResolvedKey {
        module: 0,
        index: 1,
        action: KeyAction::Blf {
            number: "191".into(),
        },
        label: "Anna".into(),
    }]);
    assert_eq!(text(&generate(&p)), plain);
}

#[test]
fn provisioning_url_productid_and_timezone() {
    for p in [n870(), n610()] {
        let map = params(&text(&generate(&p)));
        assert_eq!(map["provisioning@productID"], "e2");
        assert_eq!(map["provisioning@version"], "1.1");
        assert_eq!(map["Provisioning.global.ProvisioningServer"], url());
        assert_eq!(map["DmGlobal.0.TimeZone"], "Europe/Rome");
    }
    let mut p = n870();
    for (zone, expected) in [
        ("Europe/London", Some("Europe/London")),
        ("UTC", Some("Greenwich")),
        ("Europe/Lisbon", Some("Europe/Lisbon")),
        ("Asia/Tokyo", Some("Asia/Tokyo")),
        // Fuori elenco: un fuso dell'elenco con lo stesso scarto standard.
        ("Europe/Madrid", Some("Europe/Madrid")),
        ("Africa/Lagos", Some("Europe/Paris")),
        ("Asia/Kolkata", None),
    ] {
        p.settings.timezone = zone.into();
        let map = params(&text(&generate(&p)));
        assert_eq!(
            map.get("DmGlobal.0.TimeZone").map(String::as_str),
            expected,
            "{zone}"
        );
    }
}

#[test]
fn matches_task1_examples() {
    let generated = params(&text(&generate(&n870())));
    let expected = params(&fixture("gigaset-n870.xml"));
    assert_eq!(generated, expected);
}

#[test]
fn preview_hides_passwords_and_token() {
    let t = preview(&n870());
    assert!(!t.contains(PASSWORD) && !t.contains(TOKEN));
    assert!(t.contains("value=\"********\""));
}
