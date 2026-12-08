//! Firmware nei file generati (spec §9.4, corretta dal Task 1) e versione
//! letta dallo User-Agent (spec §9.5). Funzioni pure, nessun Mongo.

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::Event;
use yggdrasil_telephony::provisioning::{
    Account, CommonProfile, EffectiveSettings, FirmwareRef, GeneratedFile, LineAccount, Mac,
    ModelFirmware, PhoneProfile, ProvLanguage, RequestedFile, Ringtone, TimeFormat, Transport,
    Vendor, find_model, firmware_from_user_agent, firmware_url, generate, generate_common,
    parse_file_name, preview, snom,
};

const TOKEN: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const PASSWORD: &str = "s3cr3t-sip-pass";
const PUBLIC: &str = "https://pbx.example";
const SHORT_ID: &str = "0123456789abcdef";
const OTHER_ID: &str = "fedcba9876543210";

fn url() -> String {
    format!("{PUBLIC}/_prov/{TOKEN}/")
}

fn firmware(short_id: &str, version: &str, file_name: &str) -> FirmwareRef {
    FirmwareRef {
        short_id: short_id.into(),
        sha256: format!("{short_id}{}", "0".repeat(48)),
        version: version.into(),
        file_name: file_name.into(),
        url: firmware_url(PUBLIC, TOKEN, short_id, file_name),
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

fn profile(
    vendor: Vendor,
    model: &str,
    mac: &str,
    number: &str,
    name: &str,
    transport: Transport,
) -> PhoneProfile {
    PhoneProfile {
        mac: Mac::parse(mac).unwrap(),
        model: find_model(vendor, model).unwrap(),
        accounts: vec![LineAccount {
            line: 1,
            account: Account {
                number: number.into(),
                display_name: name.into(),
                sip_username: number.into(),
                sip_password: PASSWORD.into(),
            },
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

fn common() -> CommonProfile {
    CommonProfile {
        provisioning_url: url(),
        settings: settings(),
        resync_min: 60,
        firmware: vec![],
    }
}

fn model_firmware(vendor: Vendor, model: &str, firmware: FirmwareRef) -> ModelFirmware {
    ModelFirmware {
        model: find_model(vendor, model).unwrap(),
        firmware,
    }
}

// Profili dei file dei pezzi 1 e 2 da cui partono i fixture del Task 1.

fn t54w() -> PhoneProfile {
    profile(
        Vendor::Yealink,
        "T54W",
        "80:5e:c0:aa:16:01",
        "201",
        "Mario Rossi",
        Transport::Udp,
    )
}

fn d785() -> PhoneProfile {
    profile(
        Vendor::Snom,
        "D785",
        "00:04:13:75:01:E6",
        "201",
        "Mario Rossi",
        Transport::Udp,
    )
}

fn rome_h24() -> EffectiveSettings {
    EffectiveSettings {
        time_format: Some(TimeFormat::H24),
        ..settings()
    }
}

fn grp2614() -> PhoneProfile {
    let mut p = profile(
        Vendor::Grandstream,
        "GRP2614",
        "00:0b:82:aa:16:11",
        "192",
        "Mario Rossi",
        Transport::Tcp,
    );
    p.settings = rome_h24();
    p
}

fn grandstream_common() -> CommonProfile {
    CommonProfile {
        settings: rome_h24(),
        ..common()
    }
}

fn x4u() -> PhoneProfile {
    profile(
        Vendor::Fanvil,
        "X4U",
        "0c:38:3e:aa:16:12",
        "193",
        "Luca Verdi",
        Transport::Tcp,
    )
}

fn fanvil_common() -> CommonProfile {
    let mut c = common();
    c.settings.time_format = Some(TimeFormat::H12);
    c
}

fn vvx450() -> PhoneProfile {
    profile(
        Vendor::Poly,
        "VVX450",
        "64:16:7f:aa:16:13",
        "194",
        "Mario Rossi",
        Transport::Tcp,
    )
}

fn n610() -> PhoneProfile {
    profile(
        Vendor::Gigaset,
        "N610",
        "7C:2F:80:AA:16:16",
        "196",
        "Magazzino",
        Transport::Udp,
    )
}

fn n870() -> PhoneProfile {
    let mut p = n610();
    p.model = find_model(Vendor::Gigaset, "N870").unwrap();
    p
}

// Firmware dei fixture del Task 1.

fn yealink_fw() -> FirmwareRef {
    firmware(SHORT_ID, "96.86.0.70", "T54W-96.86.0.70.rom")
}

fn snom_fw() -> FirmwareRef {
    firmware(SHORT_ID, "10.1.184.14", "snomD785-10.1.184.14-SIP-r.bin")
}

fn grandstream_fw() -> FirmwareRef {
    firmware(SHORT_ID, "1.0.15.23", "grp2600fw.bin")
}

fn vvx_fw() -> FirmwareRef {
    firmware(SHORT_ID, "6.4.6.2100", "3111-48400-001.sip.ld")
}

fn edge_fw() -> FirmwareRef {
    firmware(OTHER_ID, "8.2.0.1000", "3111-87030-001.sip.ld")
}

fn gigaset_fw() -> FirmwareRef {
    firmware(SHORT_ID, "2.48.0", "Gigaset-Nx70-V2.48.0-build.4fa8a54.bin")
}

fn with_fw(mut p: PhoneProfile, fw: FirmwareRef) -> PhoneProfile {
    p.firmware = Some(fw);
    p
}

fn text(file: &GeneratedFile) -> String {
    String::from_utf8(file.body.clone()).unwrap()
}

/// Corpo di uno snapshot `insta` già accettato (dopo l'intestazione).
fn snapshot(name: &str) -> String {
    let path = format!(
        "{}/tests/it/snapshots/{name}.snap",
        env!("CARGO_MANIFEST_DIR")
    );
    let raw = std::fs::read_to_string(&path).unwrap();
    let body = raw
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map(|(_, body)| body)
        .unwrap_or_else(|| panic!("intestazione di {path}"));
    body.to_string()
}

fn assert_same_as_snapshot(generated: &str, name: &str) {
    assert_eq!(
        generated.trim_end(),
        snapshot(name).trim_end(),
        "{name} è cambiato"
    );
}

/// Fixture del Task 1 senza il commento di testa (`##` o `<!-- … -->`).
fn fixture(name: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/provisioning/firmware/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let raw = std::fs::read_to_string(&path).unwrap();
    if name.ends_with(".cfg") && raw.starts_with("#!") {
        return raw
            .lines()
            .filter(|l| !l.starts_with("##"))
            .map(|l| format!("{l}\n"))
            .collect();
    }
    let start = raw.find("<!--").unwrap();
    let end = raw[start..].find("-->").unwrap() + start + 3;
    let rest = raw[end..].strip_prefix('\n').unwrap_or(&raw[end..]);
    format!("{}{rest}", &raw[..start])
}

/// Elementi e attributi del documento come coppie (percorso, valore), in
/// ordine, con le entità risolte; fallisce se l'XML non è ben formato.
fn xml_values(xml: &str) -> Vec<(String, String)> {
    let mut reader = Reader::from_str(xml);
    let mut path: Vec<String> = Vec::new();
    let mut out = Vec::new();
    let mut buf = String::new();
    let attrs = |e: &quick_xml::events::BytesStart, here: &str, out: &mut Vec<(String, String)>| {
        for a in e.attributes() {
            let a = a.expect("attributo ben formato");
            let key = String::from_utf8(a.key.as_ref().to_vec()).unwrap();
            let value = a
                .normalized_value(quick_xml::XmlVersion::Explicit1_0)
                .unwrap()
                .into_owned();
            out.push((format!("{here}@{key}"), value));
        }
    };
    loop {
        match reader.read_event().expect("XML ben formato") {
            Event::Start(e) => {
                path.push(String::from_utf8(e.name().as_ref().to_vec()).unwrap());
                attrs(&e, &path.join("/"), &mut out);
                buf.clear();
            }
            Event::Empty(e) => {
                let name = String::from_utf8(e.name().as_ref().to_vec()).unwrap();
                let mut here = path.clone();
                here.push(name);
                attrs(&e, &here.join("/"), &mut out);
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
                if !buf.trim().is_empty() {
                    out.push((path.join("/"), buf.clone()));
                }
                buf.clear();
                path.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

fn value_of(values: &[(String, String)], key: &str) -> Option<String> {
    values
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
}

// --- Snapshot dei file con firmware ---

#[test]
fn yealink_t54w_firmware() {
    insta::assert_snapshot!(text(&generate(&with_fw(t54w(), yealink_fw()))));
}

#[test]
fn snom_d785_firmware() {
    insta::assert_snapshot!(text(&generate(&with_fw(d785(), snom_fw()))));
}

#[test]
fn snom_d785_firmware_status() {
    let model = find_model(Vendor::Snom, "D785").unwrap();
    insta::assert_snapshot!(text(&snom::firmware_status_file(model, &snom_fw())));
}

#[test]
fn grandstream_grp2614_firmware() {
    insta::assert_snapshot!(text(&generate(&with_fw(grp2614(), grandstream_fw()))));
}

#[test]
fn grandstream_common_firmware() {
    let m = find_model(Vendor::Grandstream, "GRP2614").unwrap();
    let mut c = grandstream_common();
    c.firmware = vec![model_firmware(
        Vendor::Grandstream,
        "GRP2614",
        grandstream_fw(),
    )];
    insta::assert_snapshot!(text(&generate_common(m, &c)));
}

#[test]
fn poly_master_firmware() {
    insta::assert_snapshot!(text(&generate(&with_fw(vvx450(), vvx_fw()))));
}

fn poly_common_two() -> CommonProfile {
    let mut c = common();
    c.firmware = vec![
        model_firmware(Vendor::Poly, "VVX450", vvx_fw()),
        model_firmware(Vendor::Poly, "EdgeE450", edge_fw()),
    ];
    c
}

#[test]
fn poly_common_firmware_two_models() {
    let m = find_model(Vendor::Poly, "VVX450").unwrap();
    insta::assert_snapshot!(text(&generate_common(m, &poly_common_two())));
}

#[test]
fn gigaset_n870_firmware() {
    insta::assert_snapshot!(text(&generate(&with_fw(n870(), gigaset_fw()))));
}

// --- Senza firmware: file identici ai pezzi 1 e 2 ---

#[test]
fn no_firmware_output_is_unchanged() {
    let cases: Vec<(String, &str)> = vec![
        (
            text(&generate(&t54w())),
            "it__provisioning_files__yealink_t54w_udp",
        ),
        (
            text(&generate_common(
                find_model(Vendor::Yealink, "T54W").unwrap(),
                &common(),
            )),
            "it__provisioning_files__yealink_common",
        ),
        (
            text(&generate(&d785())),
            "it__provisioning_files__snom_d785_udp",
        ),
        (
            text(&generate_common(
                find_model(Vendor::Snom, "D785").unwrap(),
                &common(),
            )),
            "it__provisioning_files__snom_common_d785",
        ),
        (
            text(&generate(&grp2614())),
            "it__provisioning_grandstream__grandstream_grp2614_one_line",
        ),
        (
            text(&generate_common(
                find_model(Vendor::Grandstream, "GRP2614").unwrap(),
                &grandstream_common(),
            )),
            "it__provisioning_grandstream__grandstream_common_grp2614",
        ),
        (
            text(&generate(&x4u())),
            "it__provisioning_fanvil__fanvil_x4u_one_line",
        ),
        (
            text(&generate_common(
                find_model(Vendor::Fanvil, "X4U").unwrap(),
                &fanvil_common(),
            )),
            "it__provisioning_fanvil__fanvil_common_x4u",
        ),
        (
            text(&generate(&vvx450())),
            "it__provisioning_poly__poly_master",
        ),
        (
            text(&generate_common(
                find_model(Vendor::Poly, "VVX450").unwrap(),
                &common(),
            )),
            "it__provisioning_poly__poly_common_master",
        ),
        (
            text(&generate(&n610())),
            "it__provisioning_gigaset__gigaset_n610_one_handset",
        ),
    ];
    for (generated, name) in cases {
        assert_same_as_snapshot(&generated, name);
    }
}

/// Fanvil non riceve firmware dal provisioning (Task 1, V6): anche con un
/// firmware effettivo forzato nel profilo, il file resta quello del pezzo 2.
#[test]
fn fanvil_ignores_forced_firmware() {
    let forced = firmware(SHORT_ID, "2.12.1", "x4u-2.12.1.z");
    assert_same_as_snapshot(
        &text(&generate(&with_fw(x4u(), forced.clone()))),
        "it__provisioning_fanvil__fanvil_x4u_one_line",
    );
    let mut c = fanvil_common();
    c.firmware = vec![model_firmware(Vendor::Fanvil, "X4U", forced)];
    assert_same_as_snapshot(
        &text(&generate_common(
            find_model(Vendor::Fanvil, "X4U").unwrap(),
            &c,
        )),
        "it__provisioning_fanvil__fanvil_common_x4u",
    );
}

/// Il firmware Yealink e Snom va solo nel file del telefono: i file comuni
/// non cambiano, anche con firmware nel profilo comune.
#[test]
fn common_files_without_firmware_keys() {
    for (vendor, model, fw, name) in [
        (
            Vendor::Yealink,
            "T54W",
            yealink_fw(),
            "it__provisioning_files__yealink_common",
        ),
        (
            Vendor::Snom,
            "D785",
            snom_fw(),
            "it__provisioning_files__snom_common_d785",
        ),
    ] {
        let mut c = common();
        c.firmware = vec![model_firmware(vendor, model, fw)];
        let m = find_model(vendor, model).unwrap();
        assert_same_as_snapshot(&text(&generate_common(m, &c)), name);
    }
}

/// Il file comune Grandstream prende solo il firmware del suo modello.
#[test]
fn grandstream_common_ignores_other_models() {
    let m = find_model(Vendor::Grandstream, "GRP2614").unwrap();
    let mut c = grandstream_common();
    c.firmware = vec![model_firmware(
        Vendor::Grandstream,
        "GXP2170",
        grandstream_fw(),
    )];
    assert_same_as_snapshot(
        &text(&generate_common(m, &c)),
        "it__provisioning_grandstream__grandstream_common_grp2614",
    );
}

// --- Regole ---

#[test]
fn poly_master_has_no_token() {
    for file in [
        generate(&with_fw(vvx450(), vvx_fw())),
        generate_common(
            find_model(Vendor::Poly, "VVX450").unwrap(),
            &poly_common_two(),
        ),
    ] {
        let body = text(&file);
        assert!(!body.contains(TOKEN), "{body}");
        assert!(!body.contains("_prov"), "{body}");
        assert!(
            body.contains("fw-0123456789abcdef-3111-48400-001.sip.ld"),
            "{body}"
        );
    }
}

#[test]
fn grandstream_prefix_matches_served_name() {
    for file in [
        generate(&with_fw(grp2614(), grandstream_fw())),
        generate_common(
            find_model(Vendor::Grandstream, "GRP2614").unwrap(),
            &CommonProfile {
                firmware: vec![model_firmware(
                    Vendor::Grandstream,
                    "GRP2614",
                    grandstream_fw(),
                )],
                ..grandstream_common()
            },
        ),
    ] {
        let values = xml_values(&text(&file));
        let prefix = value_of(&values, "gs_provision/config/P232").unwrap();
        let postfix = value_of(&values, "gs_provision/config/P233").unwrap_or_default();
        assert_eq!(postfix, "");
        // Il nome fisso che il GRP26xx aggiunge al prefisso.
        let requested = format!("{prefix}grp2600fw.bin{postfix}");
        assert_eq!(
            parse_file_name(&requested),
            Some(RequestedFile::Firmware {
                short_id: SHORT_ID.into()
            }),
            "{requested}"
        );
        let path = value_of(&values, "gs_provision/config/P192").unwrap();
        assert_eq!(path, format!("pbx.example/_prov/{TOKEN}"));
        assert_eq!(
            format!("https://{path}/{requested}"),
            firmware_url(PUBLIC, TOKEN, SHORT_ID, "grp2600fw.bin")
        );
    }
}

#[test]
fn grandstream_protocol_follows_public_url() {
    let mut fw = grandstream_fw();
    fw.url = firmware_url("http://pbx.example:8080", TOKEN, SHORT_ID, "grp2600fw.bin");
    let mut p = with_fw(grp2614(), fw);
    p.provisioning_url = format!("http://pbx.example:8080/_prov/{TOKEN}/");
    let values = xml_values(&text(&generate(&p)));
    assert_eq!(
        value_of(&values, "gs_provision/config/P6767").as_deref(),
        Some("1")
    );
    assert_eq!(
        value_of(&values, "gs_provision/config/P192"),
        Some(format!("pbx.example:8080/_prov/{TOKEN}"))
    );
    assert_eq!(
        value_of(&values, "gs_provision/config/P212").as_deref(),
        Some("1")
    );
    assert_eq!(
        value_of(&values, "gs_provision/config/P238").as_deref(),
        Some("1")
    );
    // Senza firmware: P238 resta 2 e nessuna chiave del firmware.
    let values = xml_values(&text(&generate(&grp2614())));
    assert_eq!(
        value_of(&values, "gs_provision/config/P238").as_deref(),
        Some("2")
    );
    for key in ["P6767", "P192", "P232", "P233"] {
        assert_eq!(
            value_of(&values, &format!("gs_provision/config/{key}")),
            None
        );
    }
}

#[test]
fn firmware_url_is_escaped_in_xml() {
    let hostile = "https://pbx.example/_prov/T/fw-0123456789abcdef-a&b<c>\"d'e.bin";
    let mut fw = snom_fw();
    fw.url = hostile.into();
    // Snom: il file di stato.
    let model = find_model(Vendor::Snom, "D785").unwrap();
    let values = xml_values(&text(&snom::firmware_status_file(model, &fw)));
    assert_eq!(
        value_of(&values, "firmware-settings/firmware").as_deref(),
        Some(hostile)
    );
    // Gigaset: attributo `url` e `version`.
    let mut g = fw.clone();
    g.version = "2\"<&>'".into();
    let values = xml_values(&text(&generate(&with_fw(n870(), g))));
    assert_eq!(
        value_of(&values, "provisioning/firmware/file@url").as_deref(),
        Some(hostile)
    );
    assert_eq!(
        value_of(&values, "provisioning/firmware/file@version").as_deref(),
        Some("2\"<&>'")
    );
    // Grandstream: P192 dall'URL.
    let values = xml_values(&text(&generate(&with_fw(grp2614(), fw.clone()))));
    assert_eq!(
        value_of(&values, "gs_provision/config/P192").as_deref(),
        Some("pbx.example/_prov/T")
    );
    // Poly: il nome servito nell'attributo.
    let mut p = fw.clone();
    p.file_name = "a&b\"<c>.ld".into();
    let values = xml_values(&text(&generate(&with_fw(vvx450(), p))));
    assert_eq!(
        value_of(&values, "APPLICATION@APP_FILE_PATH").as_deref(),
        Some("fw-0123456789abcdef-a&b\"<c>.ld")
    );
}

#[test]
fn yealink_url_is_one_line_and_not_truncated() {
    let mut fw = yealink_fw();
    fw.url = format!(
        "https://provisioning.molto-lungo.example.it:8443/_prov/{TOKEN}/fw-{SHORT_ID}-{}",
        "x".repeat(44)
    );
    assert!(fw.url.len() > 99);
    let body = text(&generate(&with_fw(t54w(), fw.clone())));
    assert!(
        body.contains(&format!("static.firmware.url = {}\n", fw.url)),
        "{body}"
    );
    fw.url.push_str("\naccount.1.password = x");
    let body = text(&generate(&with_fw(t54w(), fw)));
    assert!(!body.contains("\naccount.1.password = x"), "{body}");
}

#[test]
fn preview_hides_firmware_token() {
    for (p, key) in [
        (with_fw(t54w(), yealink_fw()), "static.firmware.url = "),
        (with_fw(d785(), snom_fw()), "<firmware_status "),
        (with_fw(grp2614(), grandstream_fw()), "<P6767>"),
        (with_fw(n870(), gigaset_fw()), "<firmware>"),
    ] {
        let shown = preview(&p);
        assert!(!shown.contains(TOKEN), "{shown}");
        assert!(shown.contains(key), "{shown}");
        assert!(
            shown.contains("/_prov/<token>/") || shown.contains("/_prov/&lt;token&gt;"),
            "{shown}"
        );
    }
}

#[test]
fn matches_task1_examples() {
    let cases: Vec<(String, &str)> = vec![
        (
            text(&generate(&with_fw(t54w(), yealink_fw()))),
            "yealink-t54w-firmware.cfg",
        ),
        (
            text(&generate(&with_fw(d785(), snom_fw()))),
            "snom-d785-firmware.xml",
        ),
        (
            text(&snom::firmware_status_file(
                find_model(Vendor::Snom, "D785").unwrap(),
                &snom_fw(),
            )),
            "snom-d785-firmware.htm",
        ),
        (
            text(&generate(&with_fw(grp2614(), grandstream_fw()))),
            "grandstream-grp2614-firmware.xml",
        ),
        (
            text(&generate(&with_fw(vvx450(), vvx_fw()))),
            "poly-master-firmware.cfg",
        ),
        (
            text(&generate_common(
                find_model(Vendor::Poly, "VVX450").unwrap(),
                &poly_common_two(),
            )),
            "poly-common-firmware.cfg",
        ),
        (
            text(&generate(&with_fw(n870(), gigaset_fw()))),
            "gigaset-n870-firmware.xml",
        ),
    ];
    for (generated, name) in cases {
        let expected = fixture(name);
        if name.ends_with(".cfg") && expected.starts_with("#!") {
            let pairs = |s: &str| -> BTreeMap<String, String> {
                s.lines()
                    .filter_map(|l| l.split_once(" = "))
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect()
            };
            assert_eq!(pairs(&generated), pairs(&expected), "{name}");
        } else {
            assert_eq!(xml_values(&generated), xml_values(&expected), "{name}");
        }
        assert_eq!(generated, expected, "{name}: stesso testo del fixture");
    }
}

#[test]
fn user_agent_versions() {
    let cases = [
        (
            Vendor::Yealink,
            "Yealink SIP-T54W 96.86.0.100 80:5e:c0:aa:16:01",
            Some("96.86.0.100"),
        ),
        (
            Vendor::Yealink,
            "Yealink SIP-T54W 96.86.0.70 80:5e:c0:aa:16:01",
            Some("96.86.0.70"),
        ),
        (
            Vendor::Snom,
            "Mozilla/4.0 (compatible; snomD785-SIP 10.1.73.16 2010.12-00004-g6ed0a8f OpenSSL)",
            Some("10.1.73.16"),
        ),
        (
            Vendor::Grandstream,
            "Grandstream Model HW GRP2614 SW 1.0.15.23 DevId 000b82aa1611",
            Some("1.0.15.23"),
        ),
        (
            Vendor::Fanvil,
            "Fanvil X4U 2.12.1 0c383eaa1612",
            Some("2.12.1"),
        ),
        (
            Vendor::Poly,
            "FileTransport PolycomVVX-VVX_450-UA/6.4.6.2100",
            Some("6.4.6.2100"),
        ),
        (
            Vendor::Poly,
            "FileTransport PolycomVVX-VVX_450-UA/6.4.6.2100_64167faa1613 Type/Application",
            Some("6.4.6.2100"),
        ),
        (
            Vendor::Poly,
            "FileTransport PolyEdge-Edge_E450-UA/8.2.0.1000 Type/Application",
            Some("8.2.0.1000"),
        ),
        (
            Vendor::Gigaset,
            "Gigaset N870 IP PRO/83.V2.11.0+build.a546b91;7C2F80E0D605",
            Some("83.V2.11.0"),
        ),
        (
            Vendor::Gigaset,
            "Gigaset N670 IP PRO/83.V2.48.0;7C2F80E0D606",
            Some("83.V2.48.0"),
        ),
        // Formato che non corrisponde: nessuna versione.
        (Vendor::Yealink, "Yealink W70B", None),
        (Vendor::Yealink, "curl/8.0", None),
        (Vendor::Yealink, "Yealink SIP-T54W", None),
        (Vendor::Snom, "Mozilla/4.0 (compatible; MSIE 6.0)", None),
        (Vendor::Grandstream, "Grandstream Model HW GRP2614", None),
        (Vendor::Grandstream, "Grandstream Model HW GRP2614 SW", None),
        (Vendor::Fanvil, "Fanvil X4U", None),
        (Vendor::Fanvil, "curl 1 2.0", None),
        (Vendor::Poly, "FileTransport PolycomVVX-VVX_450", None),
        (Vendor::Poly, "FileTransport PolycomVVX-VVX_450-UA/", None),
        (Vendor::Gigaset, "Gigaset N870 IP PRO", None),
        (Vendor::Gigaset, "Gigaset N870 IP PRO/;7C2F80E0D605", None),
        (Vendor::Gigaset, "", None),
        // Caratteri fuori dalla regola della versione: nessuna versione.
        (Vendor::Grandstream, "Grandstream SW 1.0<script>", None),
        // Lo User-Agent di un altro produttore non dà versioni.
        (
            Vendor::Snom,
            "Yealink SIP-T54W 96.86.0.100 80:5e:c0:aa:16:01",
            None,
        ),
    ];
    for (vendor, ua, expected) in cases {
        assert_eq!(
            firmware_from_user_agent(vendor, ua).as_deref(),
            expected,
            "{vendor:?} {ua}"
        );
    }
}

/// Lo User-Agent è testo del client: caratteri multibyte su ogni confine
/// controllato non devono mai far cadere il server.
#[test]
fn user_agent_non_ascii_never_panics() {
    let hostile = [
        "SIè",
        "SIPè",
        "èSIP-",
        "SI€-T54W 1.0",
        "sno€",
        "snoè-SIP 1.0",
        "snomD785-SIè 1.0",
        "snomD785€SIP 1.0",
        "snomè/1.0",
        "è/1.0",
        "Gigasè/1.0",
        "Gigaseè",
        "Gigaset N870/è",
        "€€€€€€€€",
        "-UA/è",
        "-UA/1.0è",
        "Fanvil X4U è",
        "Fanvil è 1.0",
        "SW è",
        "è SW 1.0",
        "Grandstream SW 1.0€",
        "Yealink SIP-T54W 96.86€",
        "Yealink SIP-€ 1.0",
    ];
    let vendors = [
        Vendor::Yealink,
        Vendor::Snom,
        Vendor::Grandstream,
        Vendor::Fanvil,
        Vendor::Poly,
        Vendor::Gigaset,
    ];
    for vendor in vendors {
        for ua in hostile {
            for text in [ua.to_string(), format!("x {ua} y"), format!("{ua}{ua}")] {
                if let Some(version) = firmware_from_user_agent(vendor, &text) {
                    assert!(version.is_ascii(), "{vendor:?} {text} → {version}");
                }
            }
        }
    }
    // Le regole restano valide con testo non ASCII intorno.
    assert_eq!(
        firmware_from_user_agent(Vendor::Yealink, "è Yealink SIP-T54W 96.86.0.70 è").as_deref(),
        Some("96.86.0.70")
    );
    assert_eq!(
        firmware_from_user_agent(Vendor::Snom, "è snomD785-SIP 10.1.73.16 €").as_deref(),
        Some("10.1.73.16")
    );
    assert_eq!(
        firmware_from_user_agent(Vendor::Gigaset, "Gigaset N870 è/83.V2.11.0;€").as_deref(),
        Some("83.V2.11.0")
    );
}
