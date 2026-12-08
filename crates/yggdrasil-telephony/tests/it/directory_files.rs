//! Directory per i telefoni (pezzo 8, Task 4): chiavi della directory nei
//! file generati, tasto «Rubrica» e file invariati con la directory spenta.
//! Suite a sé: `provisioning_files` tiene fisso l'elenco dei suoi snapshot.

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::Event;
use yggdrasil_telephony::provisioning::{
    Account, EffectiveSettings, LineAccount, Mac, PhoneProfile, ProvLanguage, Ringtone, Transport,
    Vendor, find_model, generate,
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

fn text(file: &yggdrasil_telephony::provisioning::GeneratedFile) -> String {
    String::from_utf8(file.body.clone()).unwrap()
}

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

fn yealink_map(cfg: &str) -> BTreeMap<String, String> {
    cfg.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .filter_map(|l| l.split_once(" = "))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

use yggdrasil_telephony::provisioning::directory::{DirectoryLinks, DirectoryList};
use yggdrasil_telephony::provisioning::{
    DeviceKind, KeyAction, MODELS, ResolvedKey, generate_secondary,
};

const ALL_LISTS: [DirectoryList; 3] = DirectoryList::ALL;

fn phone(vendor: Vendor, model: &str) -> PhoneProfile {
    let mac = match vendor {
        Vendor::Snom => "00:04:13:75:01:e6",
        Vendor::Grandstream => "c0:74:ad:11:22:33",
        Vendor::Fanvil => "0c:38:3e:11:22:33",
        Vendor::Poly => "64:16:7f:aa:16:01",
        Vendor::Gigaset => "7c:2f:80:11:22:33",
        Vendor::Yealink => "80:5e:c0:aa:16:01",
    };
    profile(vendor, model, mac, Transport::Udp)
}

fn on(mut p: PhoneProfile, lists: &[DirectoryList]) -> PhoneProfile {
    p.directory =
        DirectoryLinks::for_vendor(p.model.vendor, &p.provisioning_url, &p.mac, lists, 60);
    p
}

fn key(index: u16, action: KeyAction, label: &str) -> ResolvedKey {
    ResolvedKey {
        module: 0,
        index,
        action,
        label: label.into(),
    }
}

/// Linea 1 sul tasto 1, rubrica sul tasto 2 (se `directory`).
fn with_keys(mut p: PhoneProfile, directory: bool) -> PhoneProfile {
    let mut keys = vec![key(1, KeyAction::Line { line: 1 }, "Linea 1")];
    if directory {
        keys.push(key(2, KeyAction::Directory, "Rubrica"));
    }
    if p.model.keys >= 2 {
        p.keys = Some(keys);
    }
    p
}

/// Tutti i file del telefono: il principale e, per Poly, il secondo.
fn bodies(p: &PhoneProfile) -> Vec<Vec<u8>> {
    let mut out = vec![generate(p).body];
    out.extend(generate_secondary(p).map(|f| f.body));
    out
}

#[test]
fn directory_none_keeps_files_identical() {
    for model in MODELS {
        let base = phone(model.vendor, model.model);
        // Directory spenta: il tasto della rubrica è una posizione vuota.
        let key_off = bodies(&with_keys(base.clone(), true));
        let no_key = bodies(&with_keys(base.clone(), false));
        assert_eq!(key_off, no_key, "{}", model.model);
        // Fanvil e Gigaset: nessuna chiave anche con la directory accesa.
        if matches!(model.vendor, Vendor::Fanvil | Vendor::Gigaset) {
            let mut forced = base.clone();
            forced.directory = DirectoryLinks::for_vendor(
                Vendor::Yealink,
                &base.provisioning_url,
                &base.mac,
                &ALL_LISTS,
                60,
            );
            assert_eq!(bodies(&forced), bodies(&base), "{}", model.model);
        }
        // Accesa, il file con MAC cambia solo per i produttori con chiavi.
        let changed = bodies(&on(base.clone(), &ALL_LISTS)) != bodies(&base);
        let expected = !matches!(model.vendor, Vendor::Fanvil | Vendor::Gigaset);
        assert_eq!(changed, expected, "{}", model.model);
    }
}

#[test]
fn directory_keys_per_vendor() {
    let cases = [
        (
            "directory_yealink_t54w",
            on(phone(Vendor::Yealink, "T54W"), &ALL_LISTS),
        ),
        (
            "directory_yealink_t54w_without_personal",
            on(
                phone(Vendor::Yealink, "T54W"),
                &[DirectoryList::Interni, DirectoryList::Rubrica],
            ),
        ),
        (
            "directory_yealink_w70b",
            on(phone(Vendor::Yealink, "W70B"), &ALL_LISTS),
        ),
        (
            "directory_snom_d785",
            on(phone(Vendor::Snom, "D785"), &ALL_LISTS),
        ),
        (
            "directory_grandstream_grp2614",
            on(phone(Vendor::Grandstream, "GRP2614"), &ALL_LISTS),
        ),
        (
            "directory_poly_vvx450",
            on(phone(Vendor::Poly, "VVX450"), &ALL_LISTS),
        ),
    ];
    for (name, p) in cases {
        let file = generate_secondary(&p).unwrap_or_else(|| generate(&p));
        insta::assert_snapshot!(name, text(&file));
    }

    // Yealink: un URL per elenco, indici consecutivi da 1, `flash_time`
    // in secondi e almeno 3600.
    let mut p = on(
        phone(Vendor::Yealink, "T54W"),
        &[DirectoryList::Interni, DirectoryList::Personali],
    );
    let map = yealink_map(&text(&generate(&p)));
    assert!(map["remote_phonebook.data.1.url"].ends_with("/yealink-interni.xml"));
    assert_eq!(map["remote_phonebook.data.2.name"], "I miei contatti");
    assert!(!map.contains_key("remote_phonebook.data.3.url"));
    assert_eq!(map["features.remote_phonebook.enable"], "0");
    assert_eq!(map["features.remote_phonebook.flash_time"], "3600");
    p.directory.as_mut().unwrap().refresh_min = 120;
    let map = yealink_map(&text(&generate(&p)));
    assert_eq!(map["features.remote_phonebook.flash_time"], "7200");
    assert!(!text(&generate(&p)).contains("#SEARCH"));

    // Snom: tbook nei setting-files e tasto «Rubrica» del telefono.
    let snom = text(&generate(&on(phone(Vendor::Snom, "D785"), &ALL_LISTS)));
    structure_ok(&snom);
    assert!(snom.contains("/dir/0004137501e6/"), "{snom}");
    assert!(snom.contains("snom-tbook.xml\""), "{snom}");
    let map = snom_map(&snom);
    assert!(map["dkey_directory"].starts_with("url https://pbx.example/_prov/"));
    assert!(map["dkey_directory"].ends_with("/snom-menu.xml"));

    // Grandstream: P330 3 (HTTPS), P331 senza schema, P332 fra 5 e 720.
    let gs = text(&generate(&on(
        phone(Vendor::Grandstream, "GRP2614"),
        &ALL_LISTS,
    )));
    assert!(gs.contains("<P330>3</P330>"), "{gs}");
    assert!(
        gs.contains(&format!(
            "<P331>pbx.example/_prov/{TOKEN}/dir/c074ad112233</P331>"
        )),
        "{gs}"
    );
    assert!(gs.contains("<P332>60</P332>"));
    assert!(gs.contains("<P8462>0</P8462>") && gs.contains("<P333>1</P333>"));
    let mut http = phone(Vendor::Grandstream, "GRP2614");
    http.provisioning_url = format!("http://pbx.example/_prov/{TOKEN}/");
    let mut http = on(http, &ALL_LISTS);
    http.directory.as_mut().unwrap().refresh_min = 1440;
    let gs = text(&generate(&http));
    assert!(gs.contains("<P330>1</P330>") && gs.contains("<P332>720</P332>"));

    // Poly: rubrica accesa e locale in sola lettura nel secondo file.
    let poly = text(&generate_secondary(&on(phone(Vendor::Poly, "VVX450"), &ALL_LISTS)).unwrap());
    assert!(poly.contains("feature.directory.enabled=\"1\""), "{poly}");
    assert!(poly.contains("dir.local.readonly=\"1\""), "{poly}");
}

fn structure_ok(xml: &str) {
    let mut reader = Reader::from_str(xml);
    loop {
        if matches!(reader.read_event().expect("XML ben formato"), Event::Eof) {
            break;
        }
    }
}

#[test]
fn directory_key_per_vendor() {
    // Yealink: tipo 22 con l'indice (da 0) della rubrica «Rubrica».
    let p = with_keys(on(phone(Vendor::Yealink, "T54W"), &ALL_LISTS), true);
    let map = yealink_map(&text(&generate(&p)));
    assert_eq!(map["linekey.2.type"], "22");
    assert_eq!(map["linekey.2.xml_phonebook"], "1");
    assert_eq!(map["linekey.2.label"], "Rubrica");
    assert_eq!(map["linekey.2.value"], "");
    assert!(!map.contains_key("linekey.3.xml_phonebook"));
    // Senza l'elenco «Rubrica»: il primo elenco.
    let p = with_keys(
        on(
            phone(Vendor::Yealink, "T54W"),
            &[DirectoryList::Interni, DirectoryList::Personali],
        ),
        true,
    );
    let map = yealink_map(&text(&generate(&p)));
    assert_eq!(map["linekey.2.xml_phonebook"], "0");
    // Sul modulo di espansione lo stesso tipo.
    let mut p = on(phone(Vendor::Yealink, "T54W"), &ALL_LISTS);
    p.expansion_modules = 1;
    p.keys = Some(vec![ResolvedKey {
        module: 1,
        index: 3,
        action: KeyAction::Directory,
        label: "Rubrica".into(),
    }]);
    let map = yealink_map(&text(&generate(&p)));
    assert_eq!(map["expansion_module.1.key.3.type"], "22");
    assert_eq!(map["expansion_module.1.key.3.xml_phonebook"], "1");

    // Snom: `fkey` con `url` del menu.
    let p = with_keys(on(phone(Vendor::Snom, "D785"), &ALL_LISTS), true);
    let xml = text(&generate(&p));
    let line = xml.lines().find(|l| l.contains("<fkey idx=\"1\"")).unwrap();
    assert!(line.contains("label=\"Rubrica\""), "{line}");
    assert!(
        line.contains(&format!(
            ">url https://pbx.example/_prov/{TOKEN}/dir/0004137501e6/snom-menu.xml</fkey>"
        )),
        "{line}"
    );

    // DECT: nessun tasto nemmeno con la directory.
    let w70b = on(phone(Vendor::Yealink, "W70B"), &ALL_LISTS);
    assert_eq!(w70b.model.kind, DeviceKind::DectBase);
    assert!(!text(&generate(&w70b)).contains("linekey"));
}
