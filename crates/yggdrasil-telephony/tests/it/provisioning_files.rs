//! Generatori dei file di provisioning: funzioni pure, nessun Mongo.

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::Event;
use yggdrasil_telephony::provisioning::{
    Account, CommonProfile, EffectiveSettings, LineAccount, Mac, PhoneProfile, ProvLanguage,
    Ringtone, Transport, Vendor, find_model, generate, generate_common, preview, snom, yealink,
};

const TOKEN: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const PASSWORD: &str = "s3cr3t-sip-pass";

fn url() -> String {
    format!("https://pbx.example/_prov/{TOKEN}/")
}

fn account(number: &str, name: &str) -> Account {
    Account {
        number: number.into(),
        display_name: name.into(),
        sip_username: number.into(),
        sip_password: PASSWORD.into(),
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

/// Profilo del pezzo 1: una sola linea, nessun tasto, nessuna impostazione nuova.
fn profile(vendor: Vendor, model: &str, mac: &str, transport: Transport) -> PhoneProfile {
    PhoneProfile {
        mac: Mac::parse(mac).unwrap(),
        model: find_model(vendor, model).unwrap(),
        accounts: vec![LineAccount {
            line: 1,
            account: account("201", "Mario Rossi"),
            transport,
            port: 5060,
            srtp: yggdrasil_telephony::sip_tls::Srtp::Off,
        }],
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

/// Sostituisce l'account della linea 1 (il trasporto resta).
fn set_account(p: &mut PhoneProfile, account: Account) {
    p.accounts[0].account = account;
}

fn t54w(transport: Transport) -> PhoneProfile {
    profile(Vendor::Yealink, "T54W", "80:5e:c0:aa:16:01", transport)
}

fn d785(transport: Transport) -> PhoneProfile {
    profile(Vendor::Snom, "D785", "00:04:13:75:01:E6", transport)
}

fn text(file: &yggdrasil_telephony::provisioning::GeneratedFile) -> String {
    String::from_utf8(file.body.clone()).unwrap()
}

fn common(vendor: Vendor, model: &str) -> CommonProfile {
    let _ = (vendor, model);
    CommonProfile {
        provisioning_url: url(),
        settings: settings(),
        resync_min: 60,
        firmware: vec![],
    }
}

#[test]
fn yealink_t54w_udp() {
    insta::assert_snapshot!(text(&generate(&t54w(Transport::Udp))));
}

#[test]
fn yealink_t54w_tcp() {
    insta::assert_snapshot!(text(&generate(&t54w(Transport::Tcp))));
}

#[test]
fn yealink_without_account() {
    let mut p = t54w(Transport::Udp);
    p.accounts.clear();
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn yealink_common() {
    let m = find_model(Vendor::Yealink, "T54W").unwrap();
    insta::assert_snapshot!(text(&generate_common(m, &common(Vendor::Yealink, "T54W"))));
}

#[test]
fn snom_d785_udp() {
    insta::assert_snapshot!(text(&generate(&d785(Transport::Udp))));
}

#[test]
fn snom_d785_tcp() {
    insta::assert_snapshot!(text(&generate(&d785(Transport::Tcp))));
}

#[test]
fn snom_without_account() {
    let mut p = d785(Transport::Udp);
    p.accounts.clear();
    insta::assert_snapshot!(text(&generate(&p)));
}

#[test]
fn snom_common_d785() {
    let m = find_model(Vendor::Snom, "D785").unwrap();
    insta::assert_snapshot!(text(&generate_common(m, &common(Vendor::Snom, "D785"))));
}

const HOSTILE: &str = "A\"<&\r\naccount.1.password = x%\u{202e}\u{1f600}'>";

fn without_controls(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

#[test]
fn hostile_display_name_yealink_stays_on_one_line() {
    let mut plain = t54w(Transport::Udp);
    set_account(&mut plain, account("201", "Mario Rossi"));
    let mut hostile = plain.clone();
    set_account(&mut hostile, account("201", HOSTILE));
    let a = text(&generate(&plain));
    let b = text(&generate(&hostile));
    assert_eq!(a.lines().count(), b.lines().count());
    assert!(!b.lines().any(|l| l.starts_with("account.1.password = x")));
    assert!(
        b.lines()
            .any(|l| l.starts_with("account.1.display_name = A\"<&account.1.password = x"))
    );
    assert!(!b.contains('\r'));
    // Un nome lunghissimo viene tagliato.
    let mut long = plain.clone();
    set_account(&mut long, account("201", &"n".repeat(500)));
    let l = text(&generate(&long));
    let line = l
        .lines()
        .find(|l| l.starts_with("account.1.display_name"))
        .unwrap();
    assert!(line.chars().count() <= "account.1.display_name = ".len() + 99);
}

/// Mappa nome elemento -> testo, con le entità risolte.
fn snom_map(xml: &str) -> BTreeMap<String, String> {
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
                if let Some(name) = current.take()
                    && name != "settings"
                    && name != "phone-settings"
                {
                    map.insert(name, buf.clone());
                }
                buf.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    map
}

#[test]
fn hostile_display_name_snom_is_well_formed_xml() {
    let mut p = d785(Transport::Tcp);
    set_account(&mut p, account("201", HOSTILE));
    let map = snom_map(&text(&generate(&p)));
    assert_eq!(map["user_realname"], without_controls(HOSTILE));
    assert_eq!(map["user_name"], "201");
}

fn yealink_map(cfg: &str) -> BTreeMap<String, String> {
    cfg.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .filter_map(|l| l.split_once(" = "))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/provisioning/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

#[test]
fn files_match_the_task1_examples() {
    let y = yealink_map(&text(&generate(&t54w(Transport::Tcp))));
    for (k, v) in yealink_map(&fixture("yealink-t54w.cfg")) {
        assert_eq!(y.get(&k), Some(&v), "chiave {k}");
    }
    let m = find_model(Vendor::Yealink, "T54W").unwrap();
    let yc = yealink_map(&text(&generate_common(m, &common(Vendor::Yealink, "T54W"))));
    for (k, v) in yealink_map(&fixture("yealink-common.cfg")) {
        assert_eq!(yc.get(&k), Some(&v), "chiave {k}");
    }
    let s = snom_map(&text(&generate(&d785(Transport::Tcp))));
    for (k, v) in snom_map(&fixture("snom-d785.xml")) {
        assert_eq!(s.get(&k), Some(&v), "chiave {k}");
    }
    let m = find_model(Vendor::Snom, "D785").unwrap();
    let sc = snom_map(&text(&generate_common(m, &common(Vendor::Snom, "D785"))));
    for (k, v) in snom_map(&fixture("snom-d785.htm")) {
        assert_eq!(sc.get(&k), Some(&v), "chiave {k}");
    }
}

#[test]
fn transport_values() {
    let y = yealink_map(&text(&generate(&t54w(Transport::Tcp))));
    assert_eq!(y["account.1.sip_server.1.transport_type"], "1");
    let y = yealink_map(&text(&generate(&t54w(Transport::Udp))));
    assert_eq!(y["account.1.sip_server.1.transport_type"], "0");
    let s = snom_map(&text(&generate(&d785(Transport::Tcp))));
    assert_eq!(s["user_host"], "pbx.example:5060");
    assert_eq!(s["user_outbound"], "pbx.example:5060;transport=tcp");
    let s = snom_map(&text(&generate(&d785(Transport::Udp))));
    assert_eq!(s["user_host"], "pbx.example:5060");
    assert!(!s.contains_key("user_outbound"));
    assert!(!text(&generate(&d785(Transport::Udp))).contains("transport="));
}

#[test]
fn utc_and_unknown_zones() {
    let mut p = t54w(Transport::Udp);
    p.settings.timezone = "UTC".into();
    let y = yealink_map(&text(&generate(&p)));
    assert_eq!(y["local_time.time_zone"], "0");
    assert_eq!(y["local_time.summer_time"], "0");
    assert!(!y.contains_key("local_time.time_zone_name"));
    p.settings.timezone = "Asia/Kolkata".into();
    let y = yealink_map(&text(&generate(&p)));
    assert_eq!(y["local_time.time_zone"], "+5:30");
    let mut s = d785(Transport::Udp);
    s.settings.timezone = "UTC".into();
    assert!(!snom_map(&text(&generate(&s))).contains_key("timezone"));
}

#[test]
fn common_files_have_no_secrets() {
    for (vendor, model) in [(Vendor::Yealink, "T54W"), (Vendor::Snom, "D785")] {
        let m = find_model(vendor, model).unwrap();
        let t = text(&generate_common(m, &common(vendor, model)));
        for needle in [
            "sip_password",
            "sip_username",
            "Mario",
            "user_pass",
            "password",
            PASSWORD,
        ] {
            assert!(!t.contains(needle), "{needle} in {t}");
        }
    }
}

#[test]
fn file_contains_only_its_extension() {
    for mut p in [t54w(Transport::Udp), d785(Transport::Udp)] {
        set_account(&mut p, account("190", "Uno"));
        let t = text(&generate(&p));
        assert!(!t.contains("191"));
        let n = t.matches("190").count();
        assert!(n >= 1);
        assert!(!t.contains("sip_username"));
    }
}

#[test]
fn preview_has_no_password_and_no_token() {
    let p = t54w(Transport::Udp);
    let t = preview(&p);
    assert!(!t.contains(PASSWORD) && !t.contains(TOKEN));
    assert!(t.contains("********") && t.contains("/_prov/<token>/"));
    let t = preview(&d785(Transport::Tcp));
    assert!(!t.contains(PASSWORD) && !t.contains(TOKEN));
    assert!(t.contains("********") && t.contains("/_prov/&lt;token&gt;/"));
    // Il file vero resta intatto.
    assert!(text(&generate(&p)).contains(TOKEN));
}

#[test]
fn provisioning_url_and_resync_are_in_every_file() {
    let y = yealink_map(&text(&generate(&t54w(Transport::Udp))));
    assert_eq!(y["static.auto_provision.server.url"], url());
    assert_eq!(y["static.auto_provision.repeat.minutes"], "60");
    assert_eq!(y["static.auto_provision.repeat.enable"], "1");
    let s = snom_map(&text(&generate(&d785(Transport::Udp))));
    assert_eq!(s["setting_server"], format!("{}{{mac}}.xml", url()));
    assert_eq!(s["settings_refresh_timer"], "3600");
}

#[test]
fn content_types_and_escapes() {
    assert_eq!(
        yealink::mac_file(&t54w(Transport::Udp)).content_type,
        "text/plain; charset=utf-8"
    );
    assert_eq!(
        snom::mac_file(&d785(Transport::Udp)).content_type,
        "application/xml; charset=utf-8"
    );
    assert_eq!(yealink::yealink_value("a\r\nb\x00c"), "abc");
    assert_eq!(yealink::yealink_value(&"é".repeat(200)).chars().count(), 99);
    assert_eq!(
        yggdrasil_telephony::provisioning::xml_escape("&<>\"'"),
        "&amp;&lt;&gt;&quot;&apos;"
    );
}

#[test]
fn profiles_debug_hides_token_and_password() {
    let url = "https://pbx.example/_prov/tok_segreto_123/".to_string();
    let mut p = t54w(Transport::Udp);
    p.provisioning_url = url.clone();
    p.accounts[0].account.sip_password = "segreta123".into();
    let c = CommonProfile {
        provisioning_url: url,
        settings: settings(),
        resync_min: 60,
        firmware: vec![],
    };
    for d in [format!("{p:?}"), format!("{c:?}")] {
        assert!(
            !d.contains("tok_segreto_123") && !d.contains("segreta123"),
            "{d}"
        );
        assert!(d.contains("/_prov/***/"));
    }
}

/// Gli snapshot del pezzo 1 restano quelli committati: nessun `.snap.new` in
/// sospeso e l'elenco dei file è lo stesso.
#[test]
fn piece1_snapshots_are_unchanged() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/it/snapshots");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("it__provisioning_files__"))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "it__provisioning_files__snom_common_d785.snap",
            "it__provisioning_files__snom_d785_tcp.snap",
            "it__provisioning_files__snom_d785_udp.snap",
            "it__provisioning_files__snom_without_account.snap",
            "it__provisioning_files__yealink_common.snap",
            "it__provisioning_files__yealink_t54w_tcp.snap",
            "it__provisioning_files__yealink_t54w_udp.snap",
            "it__provisioning_files__yealink_without_account.snap",
        ]
    );
}
