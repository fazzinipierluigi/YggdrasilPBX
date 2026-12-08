//! Generatori dei telefoni con TLS e SRTP (Fase 3 pezzo 4, Task 4).

use yggdrasil_telephony::provisioning::{
    Account, EffectiveSettings, GeneratedFile, LineAccount, MODELS, Mac, PhoneProfile,
    ProvLanguage, Ringtone, Transport, Vendor, custom, effective_line, find_model, generate,
    generate_secondary,
};
use yggdrasil_telephony::sip_tls::{Encryption, Srtp};

const URL: &str = "https://pbx.example/_prov/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA/";

fn line(n: u8, number: &str, name: &str, transport: Transport, srtp: Srtp) -> LineAccount {
    LineAccount {
        line: n,
        account: Account {
            number: number.into(),
            display_name: name.into(),
            sip_username: number.into(),
            sip_password: "s3cr3t-sip-pass".into(),
        },
        transport,
        port: if transport == Transport::Tls {
            5061
        } else {
            5060
        },
        srtp,
    }
}

fn profile(
    vendor: Vendor,
    model: &str,
    mac: &str,
    ring: Ringtone,
    lines: Vec<LineAccount>,
) -> PhoneProfile {
    PhoneProfile {
        mac: Mac::parse(mac).unwrap(),
        model: find_model(vendor, model).unwrap(),
        accounts: lines,
        sip_host: "pbx.example".into(),
        sip_port: 5060,
        provisioning_url: URL.into(),
        settings: EffectiveSettings {
            language: ProvLanguage::It,
            timezone: "Europe/Rome".into(),
            time_format: None,
            ringtone: ring,
        },
        resync_min: 60,
        keys: None,
        expansion_modules: 0,
        firmware: None,
        secure_provisioned: false,
        directory: None,
    }
}

fn text(f: &GeneratedFile) -> String {
    String::from_utf8(f.body.clone()).unwrap()
}

fn yealink(srtp: Srtp) -> PhoneProfile {
    profile(
        Vendor::Yealink,
        "T54W",
        "80:5E:C0:AA:16:01",
        Ringtone::Default,
        vec![line(1, "201", "Mario Rossi", Transport::Tls, srtp)],
    )
}
fn snom(srtp: Srtp) -> PhoneProfile {
    profile(
        Vendor::Snom,
        "D785",
        "00:04:13:75:01:E6",
        Ringtone::Default,
        vec![line(1, "201", "Mario Rossi", Transport::Tls, srtp)],
    )
}
fn grandstream(srtp: Srtp) -> PhoneProfile {
    profile(
        Vendor::Grandstream,
        "GRP2614",
        "00:0B:82:AA:16:11",
        Ringtone::Default,
        vec![line(1, "192", "Mario Rossi", Transport::Tls, srtp)],
    )
}
fn fanvil(srtp: Srtp) -> PhoneProfile {
    profile(
        Vendor::Fanvil,
        "X4U",
        "00:A8:59:AA:16:21",
        Ringtone::Ring2,
        vec![line(1, "193", "Luca Verdi", Transport::Tls, srtp)],
    )
}
fn poly_two() -> PhoneProfile {
    profile(
        Vendor::Poly,
        "VVX450",
        "64:16:7F:AA:16:31",
        Ringtone::Ring2,
        vec![
            line(1, "194", "Mario Rossi", Transport::Tls, Srtp::Mandatory),
            line(2, "195", "Anna Bianchi", Transport::Udp, Srtp::Off),
        ],
    )
}
fn gigaset(lines: Vec<LineAccount>) -> PhoneProfile {
    profile(
        Vendor::Gigaset,
        "N870",
        "7C:2F:80:AA:16:41",
        Ringtone::Default,
        lines,
    )
}

#[test]
fn yealink_t54w_tls_mandatory() {
    insta::assert_snapshot!(text(&generate(&yealink(Srtp::Mandatory))));
}
#[test]
fn snom_d785_tls_optional() {
    insta::assert_snapshot!(text(&generate(&snom(Srtp::Optional))));
}
#[test]
fn grandstream_grp2614_tls() {
    insta::assert_snapshot!(text(&generate(&grandstream(Srtp::Mandatory))));
}
#[test]
fn fanvil_x4u_tls() {
    insta::assert_snapshot!(text(&generate(&fanvil(Srtp::Optional))));
}
#[test]
fn poly_vvx450_tls_two_lines() {
    insta::assert_snapshot!(text(&generate_secondary(&poly_two()).unwrap()));
}
#[test]
fn gigaset_n870_tls_strictest() {
    let p = gigaset(vec![
        line(1, "196", "Magazzino", Transport::Udp, Srtp::Off),
        line(2, "197", "Ufficio", Transport::Tls, Srtp::Mandatory),
    ]);
    insta::assert_snapshot!(text(&generate(&p)));
}

const SECURITY_TOKENS: &[&str] = &[
    "srtp",
    "SRTP",
    "MediaCrypto",
    "cn_validation",
    "trust_certificates",
    "tls_server_authentication",
    "strictCert",
    "P183",
    "P2311",
    "P2367",
    "AcceptNon",
];

/// Righe del file di esempio del Task 1 senza i commenti.
fn fixture_lines(name: &str) -> Vec<String> {
    let path = format!(
        "{}/tests/fixtures/provisioning/tls/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let raw = std::fs::read_to_string(path).unwrap();
    let mut out = Vec::new();
    let mut in_comment = false;
    for l in raw.lines() {
        let t = l.trim();
        if in_comment {
            in_comment = !t.contains("-->");
            continue;
        }
        if t.starts_with("<!--") {
            in_comment = !t.contains("-->");
            continue;
        }
        if t.starts_with("##") || t.is_empty() {
            continue;
        }
        out.push(t.to_string());
    }
    out
}

fn assert_security_lines_match(name: &str, generated: &str) {
    let got: Vec<&str> = generated.lines().map(str::trim).collect();
    let transport_like = [
        "transport",
        "Transport",
        "port",
        "Port",
        "P130",
        "P47",
        "user_host",
        "user_outbound",
    ];
    let mut checked = 0;
    for l in fixture_lines(name) {
        if SECURITY_TOKENS
            .iter()
            .chain(transport_like.iter())
            .any(|t| l.contains(t))
        {
            assert!(
                got.contains(&l.as_str()),
                "{name}: manca `{l}` in\n{generated}"
            );
            checked += 1;
        }
    }
    assert!(checked >= 2, "{name}: poche righe confrontate");
}

#[test]
fn matches_task1_examples() {
    assert_security_lines_match(
        "yealink-t54w-tls.cfg",
        &text(&generate(&yealink(Srtp::Mandatory))),
    );
    assert_security_lines_match("snom-d785-tls.xml", &text(&generate(&snom(Srtp::Optional))));
    assert_security_lines_match(
        "grandstream-grp2614-tls.xml",
        &text(&generate(&grandstream(Srtp::Mandatory))),
    );
    assert_security_lines_match(
        "fanvil-x4u-tls.xml",
        &text(&generate(&fanvil(Srtp::Optional))),
    );
    let mut poly = poly_two();
    poly.accounts.truncate(1);
    assert_security_lines_match(
        "poly-vvx450-tls.cfg",
        &text(&generate_secondary(&poly).unwrap()),
    );
    let g = gigaset(vec![line(
        1,
        "196",
        "Magazzino",
        Transport::Tls,
        Srtp::Optional,
    )]);
    assert_security_lines_match("gigaset-n870-tls.xml", &text(&generate(&g)));
}

#[test]
fn plain_output_is_unchanged() {
    let plain = |p: PhoneProfile, t: Transport| {
        let mut p = p;
        for l in &mut p.accounts {
            l.transport = t;
            l.srtp = Srtp::Off;
            l.port = 5061; // ignorata senza TLS
        }
        p
    };
    for t in [Transport::Udp, Transport::Tcp] {
        let all = [
            plain(yealink(Srtp::Off), t),
            plain(snom(Srtp::Off), t),
            plain(grandstream(Srtp::Off), t),
            plain(fanvil(Srtp::Off), t),
            plain(poly_two(), t),
            plain(gigaset(vec![line(1, "196", "Magazzino", t, Srtp::Off)]), t),
        ];
        for p in all {
            assert!(!p.needs_secure_channel());
            let mut out = text(&generate(&p));
            if let Some(s) = generate_secondary(&p) {
                out.push_str(&text(&s));
            }
            assert!(!out.contains("5061"), "{:?}: {out}", p.model.vendor);
            for t in SECURITY_TOKENS {
                assert!(!out.contains(t), "{:?}: {t}", p.model.vendor);
            }
        }
    }
}

#[test]
fn never_disables_certificate_check() {
    let mut all = Vec::new();
    for srtp in [Srtp::Off, Srtp::Optional, Srtp::Mandatory] {
        all.push(text(&generate(&yealink(srtp))));
        all.push(text(&generate(&snom(srtp))));
        all.push(text(&generate(&grandstream(srtp))));
        all.push(text(&generate_secondary(&poly_two()).unwrap()));
    }
    let bad = [
        "static.security.trust_certificates = 0",
        "static.security.cn_validation = 0",
        ">off</tls_server_authentication>",
        "<P2311>0</P2311>",
        "<P2367>0</P2367>",
        "strictCertCommonNameValidation=\"0\"",
    ];
    for out in &all {
        for b in bad {
            assert!(!out.contains(b), "{b}");
        }
    }
    // Sei linee TLS: solo P2311 e P2367, nessuna chiave dedotta per gli account 2-6.
    let mut gs = grandstream(Srtp::Off);
    gs.accounts = (1..=6)
        .map(|n| line(n, &format!("19{n}"), "X", Transport::Tls, Srtp::Off))
        .collect();
    let out = text(&generate(&gs));
    assert!(out.contains("<P2311>1</P2311>") && out.contains("<P2367>1</P2367>"));
    for pv in [2411, 2467, 2511, 2567, 2611, 2667, 2711, 2767, 2811, 2867] {
        assert!(!out.contains(&format!("<P{pv}>")), "{pv}");
    }
}

#[test]
fn effective_line_rules() {
    use Encryption::*;
    assert_eq!(
        effective_line(Transport::Udp, Nessuna),
        (Transport::Udp, 5060, Srtp::Off)
    );
    assert_eq!(
        effective_line(Transport::Tcp, Nessuna),
        (Transport::Tcp, 5060, Srtp::Off)
    );
    assert_eq!(
        effective_line(Transport::Tls, Nessuna),
        (Transport::Tls, 5060, Srtp::Off)
    );
    assert_eq!(
        effective_line(Transport::Udp, Preferita),
        (Transport::Tls, 5061, Srtp::Optional)
    );
    assert_eq!(
        effective_line(Transport::Tcp, Obbligatoria),
        (Transport::Tls, 5061, Srtp::Mandatory)
    );
}

#[test]
fn needs_secure_channel_rules() {
    let mut p = yealink(Srtp::Off);
    assert!(p.needs_secure_channel(), "tls da solo");
    p.accounts[0].transport = Transport::Udp;
    p.accounts[0].srtp = Srtp::Optional;
    assert!(p.needs_secure_channel(), "SRTP da solo");
    p.accounts[0].srtp = Srtp::Off;
    assert!(!p.needs_secure_channel(), "nessuno");
    p.accounts.clear();
    assert!(!p.needs_secure_channel());
}

#[test]
fn custom_template_sees_port_and_srtp() {
    let p = poly_two();
    let v = custom::template_vars(&p, "acme", "ACME", None);
    assert_eq!(v["lines"][0]["transport"], "tls");
    assert_eq!(v["lines"][0]["port"], 5061);
    assert_eq!(v["lines"][0]["srtp"], "mandatory");
    assert_eq!(v["lines"][1]["port"], 5060);
    assert_eq!(v["lines"][1]["srtp"], "off");
}

#[test]
fn secure_sip_models() {
    assert!(MODELS.iter().all(|m| m.secure_sip));
}

/// Tutti i file del telefono (il secondo file di Poly compreso).
fn all_text(p: &PhoneProfile) -> String {
    let mut out = text(&generate(p));
    if let Some(second) = generate_secondary(p) {
        out.push_str(&text(&second));
    }
    out
}

/// Linea tornata a «nessuna» (udp, SRTP spento) su un telefono già cifrato e
/// su uno mai cifrato: il primo riceve i valori di «spento», il secondo resta
/// il file di sempre.
fn was_secure_now_plain(p: PhoneProfile) -> (String, String) {
    let never = all_text(&p);
    let was = all_text(&PhoneProfile {
        secure_provisioned: true,
        ..p
    });
    (was, never)
}

fn plain_line(number: &str) -> LineAccount {
    line(1, number, "Mario Rossi", Transport::Udp, Srtp::Off)
}

#[test]
fn yealink_was_secure_now_plain_writes_srtp_off() {
    let mut p = yealink(Srtp::Off);
    p.accounts = vec![plain_line("201")];
    let (was, never) = was_secure_now_plain(p);
    assert!(was.contains("account.1.srtp_encryption = 0\n"), "{was}");
    assert!(
        was.contains("account.1.sip_server.1.transport_type = 0\n"),
        "{was}"
    );
    assert!(!never.contains("srtp_encryption"), "{never}");
}

#[test]
fn snom_was_secure_now_plain_writes_srtp_off_and_udp_outbound() {
    let mut p = snom(Srtp::Off);
    p.accounts = vec![plain_line("201")];
    let (was, never) = was_secure_now_plain(p);
    assert!(
        was.contains(r#"<user_srtp idx="1" perm="R">off</user_srtp>"#),
        "{was}"
    );
    assert!(
        was.contains(r#"<user_savp idx="1" perm="R">off</user_savp>"#),
        "{was}"
    );
    assert!(
        was.contains(
            r#"<user_outbound idx="1" perm="R">pbx.example:5060;transport=udp</user_outbound>"#
        ),
        "{was}"
    );
    assert!(!was.contains("transport=tls"), "{was}");
    for key in ["user_srtp", "user_savp", "user_outbound"] {
        assert!(!never.contains(key), "{key}: {never}");
    }
}

#[test]
fn grandstream_was_secure_now_plain_writes_srtp_off() {
    let mut p = grandstream(Srtp::Off);
    p.accounts = vec![plain_line("192")];
    let (was, never) = was_secure_now_plain(p);
    assert!(was.contains("<P183>0</P183>"), "{was}");
    assert!(!never.contains("<P183>"), "{never}");
}

#[test]
fn fanvil_was_secure_now_plain_writes_media_crypto_off() {
    let mut p = fanvil(Srtp::Off);
    p.accounts = vec![plain_line("193")];
    let (was, never) = was_secure_now_plain(p);
    assert!(was.contains("<MediaCrypto>0</MediaCrypto>"), "{was}");
    assert!(was.contains("<Transport>0</Transport>"), "{was}");
    assert!(!never.contains("MediaCrypto"), "{never}");
}

#[test]
fn poly_was_secure_now_plain_writes_srtp_off() {
    let mut p = poly_two();
    p.accounts = vec![
        plain_line("194"),
        line(2, "195", "Anna Bianchi", Transport::Udp, Srtp::Off),
    ];
    let (was, never) = was_secure_now_plain(p);
    assert!(
        was.contains(r#"sec.srtp.enable="0" sec.srtp.offer="0" sec.srtp.require="0""#),
        "{was}"
    );
    assert!(!was.contains("strictCertCommonNameValidation"), "{was}");
    assert!(!never.contains("sec.srtp"), "{never}");
}

#[test]
fn gigaset_was_secure_now_plain_writes_srtp_off() {
    let (was, never) = was_secure_now_plain(gigaset(vec![plain_line("196")]));
    assert!(
        was.contains(r#"<param name="SipProvider.0.SRTP_Enabled" value="0"/>"#),
        "{was}"
    );
    assert!(
        was.contains(r#"<param name="SipProvider.0.TransportProtocol" value="1"/>"#),
        "{was}"
    );
    assert!(!never.contains("SRTP_Enabled"), "{never}");
}

/// Il flag non cambia il file di un telefono che è ancora cifrato.
#[test]
fn secure_provisioned_keeps_secure_files() {
    for p in [
        yealink(Srtp::Mandatory),
        snom(Srtp::Optional),
        grandstream(Srtp::Mandatory),
        fanvil(Srtp::Optional),
        poly_two(),
    ] {
        let (was, never) = was_secure_now_plain(p);
        assert_eq!(was, never);
    }
}
