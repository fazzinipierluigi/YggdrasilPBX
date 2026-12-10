//! File personalizzati dei telefoni (spec §8, Task 3): motore in processo,
//! modi, escape per formato, controllo dell'uscita, profilo d'esempio e
//! ripulitura degli errori. Il processo figlio ha la sua suite nel server
//! (`template_render`).

use std::time::{Duration, Instant};

use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use yggdrasil_telephony::provisioning::custom::{
    self, FileFormat, MAX_OUTPUT, MAX_SOURCE, RenderRequest, TemplateError, TemplateMode,
};
use yggdrasil_telephony::provisioning::{
    Account, DeviceKind, EffectiveSettings, KeyAction, LineAccount, MODELS, Mac, ModelInfo,
    PhoneProfile, ProvLanguage, Ringtone, Transport, Vendor, find_model, generate,
    generate_secondary,
};

const TOKEN: &str = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
const PASSWORD: &str = "s3cr3t-sip-pass";
const LIMITS: &str = "limiti di tempo o di memoria";

fn base() -> PhoneProfile {
    PhoneProfile {
        mac: Mac::parse("805ec0aa1601").unwrap(),
        model: find_model(Vendor::Yealink, "T54W").unwrap(),
        accounts: vec![LineAccount {
            line: 1,
            account: Account {
                number: "193".into(),
                display_name: "Luca Verdi".into(),
                sip_username: "193".into(),
                sip_password: PASSWORD.into(),
            },
            transport: Transport::Udp,
            port: 5060,
            srtp: yggdrasil_telephony::sip_tls::Srtp::Off,
        }],
        sip_host: "pbx.example.it".into(),
        sip_port: 5060,
        provisioning_url: format!("https://pbx.example.it/_prov/{TOKEN}/"),
        settings: EffectiveSettings {
            language: ProvLanguage::It,
            timezone: "Europe/Rome".into(),
            time_format: None,
            ringtone: Ringtone::Default,
        },
        resync_min: 60,
        keys: None,
        expansion_modules: 0,
        firmware: None,
        secure_provisioned: false,
        directory: None,
    }
}

fn model(vendor: Vendor, name: &str) -> &'static ModelInfo {
    find_model(vendor, name).unwrap()
}

fn sample(vendor: Vendor, name: &str) -> PhoneProfile {
    custom::sample_profile(model(vendor, name), &base())
}

/// Profilo d'esempio senza firmware: il file generato è quello dei pezzi 1
/// e 2, quindi gli snapshot non dipendono dalle chiavi del firmware (Task 4).
fn sample_without_firmware(vendor: Vendor, name: &str) -> PhoneProfile {
    PhoneProfile {
        firmware: None,
        ..sample(vendor, name)
    }
}

/// File che il template personalizza: per Poly `<mac>-yggdrasil.cfg`.
fn generated(profile: &PhoneProfile) -> String {
    let file = generate_secondary(profile).unwrap_or_else(|| generate(profile));
    String::from_utf8(file.body).unwrap()
}

fn request(profile: &PhoneProfile, mode: TemplateMode, source: &str) -> RenderRequest {
    RenderRequest {
        format: custom::format_of(profile.model.vendor),
        mode,
        source: source.into(),
        vars: custom::template_vars(profile, "acme", "ACME S.p.A.", Some("Reception")),
        generated: generated(profile),
    }
}

fn render(profile: &PhoneProfile, source: &str) -> Result<String, TemplateError> {
    custom::render(&request(profile, TemplateMode::Extra, source))
}

/// Rende con il formato scelto (non quello del produttore del profilo).
fn render_as(format: FileFormat, source: &str) -> Result<String, TemplateError> {
    let profile = base();
    let mut req = request(&profile, TemplateMode::Extra, source);
    req.format = format;
    custom::render(&req)
}

/// Fallisce se l'XML non è ben formato; restituisce gli attributi di ogni elemento.
fn xml_attributes(xml: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        match reader.read_event().expect("XML ben formato") {
            Event::Start(e) | Event::Empty(e) => {
                let name = String::from_utf8(e.name().as_ref().to_vec()).unwrap();
                let attrs = e
                    .attributes()
                    .map(|a| {
                        let a = a.expect("attributo ben formato");
                        (
                            String::from_utf8(a.key.as_ref().to_vec()).unwrap(),
                            a.normalized_value(XmlVersion::Implicit1_0)
                                .expect("escape valido")
                                .into_owned(),
                        )
                    })
                    .collect();
                out.push((name, attrs));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

fn well_formed(xml: &str) {
    let mut reader = Reader::from_str(xml);
    let mut depth = 0i32;
    loop {
        match reader.read_event().expect("XML ben formato") {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            Event::Eof => break,
            _ => {}
        }
    }
    assert_eq!(depth, 0, "elementi non chiusi:\n{xml}");
}

#[test]
fn extra_yealink_appends_lines() {
    let profile = sample_without_firmware(Vendor::Yealink, "T54W");
    let rendered = render(
        &profile,
        "# aggiunte del tenant\nfeatures.custom_model = {{ phone.model }}\n\
         account.1.label = {{ lines[0].display_name }}\n",
    )
    .unwrap();
    custom::check_output(Vendor::Yealink, TemplateMode::Extra, &rendered).unwrap();
    let file = custom::apply(
        Vendor::Yealink,
        TemplateMode::Extra,
        &generated(&profile),
        &rendered,
    )
    .unwrap();
    assert!(file.starts_with(&generated(&profile)));
    assert!(file.ends_with("account.1.label = Linea 1\n"), "{file}");
    insta::assert_snapshot!("custom_yealink_extra", file);
}

#[test]
fn extra_inserts_before_closing_tag() {
    let cases: [(Vendor, &str, &str, &str); 5] = [
        (
            Vendor::Snom,
            "D785",
            "</phone-settings>",
            "    <custom_model perm=\"R\">{{ phone.model }}</custom_model>\n",
        ),
        (
            Vendor::Grandstream,
            "GRP2614",
            "</config>",
            "    <P1362>{{ settings.language }}</P1362>\n",
        ),
        (
            Vendor::Fanvil,
            "X4U",
            "</sysConf>",
            "<customModel>{{ phone.model }}</customModel>\n",
        ),
        (
            Vendor::Poly,
            "EdgeE450",
            "</polycomConfig>",
            "<custom reg.1.label=\"{{ lines[0].display_name }}\"/>\n",
        ),
        (
            Vendor::Gigaset,
            "N870",
            "</nvm>",
            "        <param name=\"Custom.Model\" value=\"{{ phone.model }}\"/>\n",
        ),
    ];
    for (vendor, name, closing, source) in cases {
        let profile = sample_without_firmware(vendor, name);
        let rendered = render(&profile, source).unwrap();
        custom::check_output(vendor, TemplateMode::Extra, &rendered).unwrap();
        let base_file = generated(&profile);
        let file = custom::apply(vendor, TemplateMode::Extra, &base_file, &rendered).unwrap();
        // Il frammento va all'inizio della riga dell'ultimo tag di chiusura
        // (la rientranza del tag resta sua).
        let at = base_file.rfind(closing).unwrap();
        let line_start = base_file[..at].rfind('\n').map_or(0, |i| i + 1);
        assert!(base_file[line_start..at].trim().is_empty(), "{vendor:?}");
        assert_eq!(
            file,
            format!(
                "{}{rendered}{}",
                &base_file[..line_start],
                &base_file[line_start..]
            ),
            "{vendor:?}"
        );
        well_formed(&file);
        custom::check_output(vendor, TemplateMode::Replace, &file).unwrap();
        insta::assert_snapshot!(format!("custom_{vendor:?}_extra").to_lowercase(), file);
    }
}

#[test]
fn replace_uses_generated() {
    let profile = sample(Vendor::Yealink, "T54W");
    let rendered = custom::render(&request(
        &profile,
        TemplateMode::Replace,
        "{{ generated }}# fine del file\n",
    ))
    .unwrap();
    assert_eq!(
        rendered,
        format!("{}# fine del file\n", generated(&profile))
    );
    let file = custom::apply(
        Vendor::Yealink,
        TemplateMode::Replace,
        &generated(&profile),
        &rendered,
    )
    .unwrap();
    assert_eq!(file, rendered);
    custom::check_output(Vendor::Yealink, TemplateMode::Replace, &file).unwrap();

    // In XML `generated` non passa dall'escape.
    let snom = sample(Vendor::Snom, "D785");
    let xml = custom::render(&request(&snom, TemplateMode::Replace, "{{ generated }}")).unwrap();
    assert_eq!(xml, generated(&snom));
    assert!(xml.contains("<settings>"));
    custom::check_output(Vendor::Snom, TemplateMode::Replace, &xml).unwrap();
}

#[test]
fn variables_match_the_spec() {
    let mut profile = sample(Vendor::Yealink, "T54W");
    profile.expansion_modules = 1;
    let expected: &[(&str, &str)] = &[
        ("phone.mac", "805ec0aa1601"),
        ("phone.mac_colon", "80:5e:c0:aa:16:01"),
        ("phone.vendor", "yealink"),
        ("phone.model", "T54W"),
        ("phone.family", "T54"),
        ("phone.label", "Reception"),
        ("phone.expansion_modules", "1"),
        ("lines[0].line", "1"),
        ("lines[1].line", "2"),
        ("lines[0].number", "201"),
        ("lines[0].display_name", "Linea 1"),
        ("lines[0].username", "201"),
        ("lines[0].password", "campione-1"),
        ("lines[1].password", "campione-2"),
        ("lines[0].transport", "udp"),
        ("sip.host", "pbx.example.it"),
        ("sip.port", "5060"),
        ("provisioning.resync_min", "60"),
        ("settings.language", "it"),
        ("settings.timezone", "Europe/Rome"),
        ("settings.time_format", ""),
        ("settings.ringtone", "default"),
        ("keys[0].module", "0"),
        ("keys[0].index", "1"),
        ("keys[0].action", "line"),
        ("keys[0].value", "1"),
        ("keys[1].action", "blf"),
        ("keys[1].value", "202"),
        ("keys[2].action", "speed_dial"),
        ("keys[2].label", "Chiamata rapida"),
        ("firmware.version", "1.0.0"),
        ("firmware.file_name", "firmware.bin"),
        ("tenant.slug", "acme"),
        ("tenant.name", "ACME S.p.A."),
    ];
    for (name, value) in expected {
        let out = render(&profile, &format!("{{{{ {name} }}}}")).unwrap();
        assert_eq!(out, *value, "{name}");
    }
    let url = render(&profile, "{{ provisioning.url }}").unwrap();
    assert_eq!(url, format!("https://pbx.example.it/_prov/{TOKEN}/"));
    let fw = render(&profile, "{{ firmware.url }} {{ firmware.sha256|length }}").unwrap();
    assert!(fw.starts_with(&format!("https://pbx.example.it/_prov/{TOKEN}/fw-")));
    assert!(fw.ends_with(" 64"), "{fw}");
    assert_eq!(
        render(&profile, "{{ generated }}").unwrap(),
        generated(&profile)
    );
    assert_eq!(
        render(&profile, "{{ true }} {{ false }}").unwrap(),
        "true false"
    );

    // Senza firmware e senza tasti.
    let mut bare = base();
    bare.keys = None;
    bare.firmware = None;
    assert_eq!(render(&bare, "[{{ firmware }}]").unwrap(), "[]");
    assert_eq!(render(&bare, "{{ keys|length }}").unwrap(), "0");
    assert_eq!(render(&bare, "{{ firmware is none }}").unwrap(), "true");
}

#[test]
fn hostile_values_are_escaped() {
    for name in [
        "Mario\naccount.1.password = x",
        "\" attr=\"x",
        "a<b>&'c'\r\n",
    ] {
        let mut profile = base();
        profile.accounts[0].account.display_name = name.into();

        let cfg = render(
            &profile,
            "account.1.display_name = {{ lines[0].display_name }}\n",
        )
        .unwrap();
        assert_eq!(cfg.lines().count(), 1, "{cfg:?}");
        assert!(!cfg.contains("\naccount.1.password"), "{cfg:?}");
        custom::check_output(Vendor::Yealink, TemplateMode::Extra, &cfg).unwrap();

        let mut req = request(
            &profile,
            TemplateMode::Extra,
            "<x a=\"{{ lines[0].display_name }}\">{{ lines[0].display_name }}</x>\n",
        );
        req.format = FileFormat::Xml;
        let xml = custom::render(&req).unwrap();
        custom::check_output(Vendor::Snom, TemplateMode::Extra, &xml).unwrap();
        let elements = xml_attributes(&xml);
        assert_eq!(elements.len(), 1, "{xml}");
        assert_eq!(elements[0].1.len(), 1, "un solo attributo: {xml}");
        let clean: String = name.chars().filter(|c| !c.is_control()).collect();
        assert_eq!(elements[0].1[0].1, clean);
    }
}

#[test]
fn safe_filter_skips_escape() {
    assert_eq!(
        render_as(FileFormat::Xml, "{{ '<b>'|safe }}|{{ '<b>' }}").unwrap(),
        "<b>|&lt;b&gt;"
    );
    assert_eq!(
        render_as(FileFormat::Cfg, "{{ 'a\nb'|safe }}|{{ 'a\nb' }}").unwrap(),
        "a\nb|ab"
    );
}

#[test]
fn strict_undefined_reports_the_line() {
    let err = render(&base(), "a = 1\nb = {{ phone.nope }}\n").unwrap_err();
    assert_eq!(err.line, Some(2), "{err:?}");
    assert!(err.message.contains("non definit"), "{err:?}");
    let err = render(&base(), "\n\n{% if lines[3].number %}x{% endif %}").unwrap_err();
    assert_eq!(err.line, Some(3), "{err:?}");
    assert!(err.to_string().starts_with("riga 3: "), "{err}");
    // `is defined` e `default` continuano a funzionare.
    assert_eq!(
        render(
            &base(),
            "{{ phone.nope is defined }}/{{ phone.nope|default('d') }}"
        )
        .unwrap(),
        "false/d"
    );
}

#[test]
fn include_and_debug_are_refused() {
    for source in [
        "{% include 'altro' %}",
        "{% import 'altro' as m %}",
        "{% from 'altro' import x %}",
        "{% extends 'altro' %}",
        "{% block b %}x{% endblock %}",
        "{% macro m() %}x{% endmacro %}",
        "{% for x in [1] %}{% break %}{% endfor %}",
        "{{ debug() }}",
        "{{ x|tojson }}",
        "{{ 'a'|urlencode }}",
    ] {
        let err = render(&base(), source).unwrap_err();
        assert!(!err.message.contains(PASSWORD), "{source}: {err:?}");
        assert_eq!(err.line, Some(1), "{source}: {err:?}");
    }
}

#[test]
fn fuel_stops_loops() {
    for source in [
        "{% for i in range(100000) %}{% for j in range(100000) %}{% endfor %}{% endfor %}",
        "{% for i in range(100000) %}x{% endfor %}",
        "{{ 'x' * 100000000 }}",
        "{% set a = 'xxxxxxxxxxxxxxxx' %}\
         {% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}\
         {% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}\
         {% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}\
         {% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}\
         {% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}\
         {% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}\
         {% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}\
         {% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}\
         {% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}\
         {% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}{% set a = a ~ a %}{{ a|length }}",
    ] {
        let start = Instant::now();
        let err = render(&base(), source).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(2), "{source}");
        assert!(err.message.contains(LIMITS), "{source}: {err:?}");
    }
}

#[test]
fn output_cap() {
    let err = render_as(FileFormat::Xml, "{{ 'x' * 2000000 }}").unwrap_err();
    assert!(err.message.contains("troppo grande"), "{err:?}");
    let err = render_as(FileFormat::Cfg, "{{ ('x' * 1100000)|safe }}").unwrap_err();
    assert!(err.message.contains("troppo grande"), "{err:?}");
    // Al limite passa.
    let out = render_as(FileFormat::Xml, &format!("{{{{ 'x' * {MAX_OUTPUT} }}}}")).unwrap();
    assert_eq!(out.len(), MAX_OUTPUT);
}

#[test]
fn source_cap() {
    let big = format!("# {}\n", "x".repeat(MAX_SOURCE));
    let err = render(&base(), &big).unwrap_err();
    assert!(err.message.contains("64 KiB"), "{err:?}");
    let err = render(&base(), "a = 1\nb = \0\n").unwrap_err();
    assert_eq!(err.line, Some(2), "{err:?}");
    let ok = format!("{}\n", "#".repeat(MAX_SOURCE - 1));
    assert!(render(&base(), &ok).is_ok());
}

#[test]
fn check_output_rules() {
    use TemplateMode::{Extra, Replace};
    let ok = |vendor, mode, text: &str| {
        custom::check_output(vendor, mode, text).unwrap_or_else(|e| panic!("{text:?}: {e}"))
    };
    let bad = |vendor, mode, text: &str| -> TemplateError {
        custom::check_output(vendor, mode, text).expect_err(text)
    };
    // Yealink, «Aggiunte».
    ok(
        Vendor::Yealink,
        Extra,
        "# commento\n\naccount.1.label = Uno\nlinekey.1.type=15\r\nfeatures.x[1]-y_z = \n",
    );
    assert_eq!(
        bad(Vendor::Yealink, Extra, "a = 1\nsenza uguale\n").line,
        Some(2)
    );
    assert_eq!(bad(Vendor::Yealink, Extra, " = valore\n").line, Some(1));
    assert_eq!(bad(Vendor::Yealink, Extra, "a b = 1\n").line, Some(1));
    // Yealink, «File intero»: la prima riga.
    ok(Vendor::Yealink, Replace, "#!version:1.0.0.1\na = 1\n");
    assert_eq!(bad(Vendor::Yealink, Replace, "a = 1\n").line, Some(1));
    assert_eq!(bad(Vendor::Yealink, Replace, "").line, Some(1));
    assert_eq!(
        bad(Vendor::Yealink, Replace, "#!version:1.0.0.1\nx\n").line,
        Some(2)
    );
    // XML, «File intero»: radice del produttore.
    for (vendor, root) in [
        (Vendor::Snom, "settings"),
        (Vendor::Grandstream, "gs_provision"),
        (Vendor::Fanvil, "sysConf"),
        (Vendor::Poly, "polycomConfig"),
        (Vendor::Gigaset, "provisioning"),
    ] {
        ok(
            vendor,
            Replace,
            &format!("<?xml version=\"1.0\"?>\n<!-- c -->\n<{root} a=\"1\"><x/></{root}>\n"),
        );
        bad(vendor, Replace, "<altro><x/></altro>\n");
        bad(vendor, Replace, &format!("<{root}/>\n<{root}/>\n"));
        bad(vendor, Replace, &format!("<{root}>testo"));
        bad(vendor, Replace, "");
    }
    // XML, «Aggiunte»: frammento ben formato.
    ok(
        Vendor::Snom,
        Extra,
        "<a x=\"1\">t &amp; u</a>\n<b/>testo libero\n",
    );
    ok(Vendor::Snom, Extra, "");
    assert_eq!(bad(Vendor::Snom, Extra, "<a>\n<b>\n").line, Some(2));
    assert_eq!(bad(Vendor::Snom, Extra, "<a>\n</b>\n").line, Some(2));
    bad(Vendor::Gigaset, Extra, "<a x=\"1\" x=\"2\"/>");
    bad(Vendor::Gigaset, Extra, "<a x=\"<\"/>");
    bad(Vendor::Gigaset, Extra, "t &foo; u");
    bad(Vendor::Gigaset, Extra, "</nvm><nvm>");
    bad(Vendor::Poly, Extra, "<a>");
}

#[test]
fn sample_profile_fits_the_model() {
    for model in MODELS {
        let profile = custom::sample_profile(model, &base());
        assert_eq!(profile.model.model, model.model);
        assert_eq!(
            profile.accounts.len(),
            usize::from(model.lines.min(2)),
            "{}",
            model.model
        );
        for (i, line) in profile.accounts.iter().enumerate() {
            assert_eq!(line.account.sip_password, format!("campione-{}", i + 1));
        }
        match &profile.keys {
            None => assert_eq!(model.keys, 0, "{}", model.model),
            Some(keys) => {
                assert!(!keys.is_empty() && keys.len() <= usize::from(model.keys));
                for key in keys {
                    assert_eq!(key.module, 0);
                    assert!(key.index >= 1 && key.index <= model.keys);
                    if matches!(key.action, KeyAction::Line { .. }) {
                        assert!(key.index <= model.line_keys);
                    }
                }
            }
        }
        // Fanvil non riceve firmware (Task 1, V6).
        assert_eq!(
            profile.firmware.is_some(),
            model.vendor != Vendor::Fanvil,
            "{}",
            model.model
        );
        // L'uscita del generatore è valida per il produttore.
        let file = generated(&profile);
        assert!(!file.is_empty());
    }
    let t31g = custom::sample_profile(model(Vendor::Yealink, "T31G"), &base());
    assert_eq!(t31g.accounts.len(), 2);
    let keys = t31g.keys.as_ref().unwrap();
    assert_eq!(keys.len(), 2, "il T31G ha due tasti: linea e BLF");
    assert!(matches!(keys[0].action, KeyAction::Line { line: 1 }));
    assert!(matches!(keys[1].action, KeyAction::Blf { .. }));
    let w70b = custom::sample_profile(model(Vendor::Yealink, "W70B"), &base());
    assert!(w70b.keys.is_none(), "la W70B non ha tasti");
    assert_eq!(w70b.accounts.len(), 2);
}

#[test]
fn errors_are_redacted() {
    let profile = sample(Vendor::Yealink, "T54W");
    for source in [
        "x = {{ lines[0].password|int }}",
        "x = {{ lines[0].password + 1 }}",
        "x = {{ range(lines[1].password) }}",
        "x = {{ provisioning.url|int }}",
        "x = {{ lines[0].password|nonexistent }}",
    ] {
        let errors = custom::validate_template(
            Vendor::Yealink,
            TemplateMode::Extra,
            source,
            &profile,
            "acme",
            "ACME",
        )
        .expect_err(source);
        assert!(!errors.is_empty());
        for error in errors {
            let text = format!("{error} {error:?}");
            for secret in ["campione-1", "campione-2", TOKEN] {
                assert!(!text.contains(secret), "{source}: {text}");
            }
        }
    }
    // La ripulitura vale anche se il messaggio del motore contenesse il valore.
    let message = format!("valore campione-1 e /_prov/{TOKEN}/");
    let clean = custom::redact(&message, &profile);
    assert!(
        !clean.contains("campione-1") && !clean.contains(TOKEN),
        "{clean}"
    );

    // Un template valido restituisce il file intero, già unito.
    let file = custom::validate_template(
        Vendor::Yealink,
        TemplateMode::Extra,
        "features.x = {{ phone.model }}\n",
        &profile,
        "acme",
        "ACME",
    )
    .unwrap();
    assert!(file.starts_with("#!version:1.0.0.1\n"));
    assert!(file.ends_with("features.x = T54W\n"));
    // Forma sbagliata: errore con la riga.
    let errors = custom::validate_template(
        Vendor::Yealink,
        TemplateMode::Extra,
        "a = 1\nnon una chiave\n",
        &profile,
        "acme",
        "ACME",
    )
    .unwrap_err();
    assert_eq!(errors[0].line, Some(2));
}

#[test]
fn no_time_variables() {
    for source in [
        "{{ now }}",
        "{{ now() }}",
        "{{ time }}",
        "{{ date }}",
        "{{ today }}",
    ] {
        assert!(render(&base(), source).is_err(), "{source}");
    }
    let profile = sample(Vendor::Snom, "D785");
    let vars = custom::template_vars(&profile, "acme", "ACME", None);
    let text = vars.to_string();
    for word in ["\"now\"", "\"time\"", "\"date\"", "\"today\""] {
        assert!(!text.contains(word), "{word}");
    }
    // Stesso telefono, stesso file.
    let a = render(&profile, "{{ phone.label }}|{{ generated|length }}").unwrap();
    let b = render(&profile, "{{ phone.label }}|{{ generated|length }}").unwrap();
    assert_eq!(a, b);
}

/// Profilo con il nome della linea 1 ostile.
fn hostile(name: &str) -> PhoneProfile {
    let mut profile = base();
    profile.accounts[0].account.display_name = name.into();
    profile
}

fn render_format(
    profile: &PhoneProfile,
    format: FileFormat,
    source: &str,
) -> Result<String, TemplateError> {
    let mut req = request(profile, TemplateMode::Extra, source);
    req.format = format;
    custom::render(&req)
}

/// Revisione del Task 3, Important 1: solo `|safe` e `generated` saltano
/// l'escape del formato; `|e`, `{% filter e %}`, `replace`, `join` e
/// `format` con operandi sicuri passano dall'escape del formato, non da
/// quello HTML (che lascia gli a capo).
#[test]
fn format_escape_cannot_be_bypassed() {
    let v = "lines[0].display_name";
    let expressions = [
        format!("{{{{ {v}|e }}}}"),
        format!("{{{{ {v}|escape }}}}"),
        format!("{{% filter e %}}{{{{ {v} }}}}{{% endfilter %}}"),
        format!("{{% filter escape %}}{{{{ {v}|e }}}}{{% endfilter %}}"),
        format!("{{{{ 'P'|safe|replace('P', {v}) }}}}"),
        format!("{{{{ generated|replace(generated, {v}) }}}}"),
        format!("{{{{ [''|safe, {v}]|join }}}}"),
        format!("{{{{ [{v}]|join(''|safe) }}}}"),
        format!("{{{{ '%s'|safe|format({v}) }}}}"),
        format!("{{% set x %}}{{{{ {v} }}}}{{% endset %}}{{{{ x }}}}"),
    ];
    for name in [
        "x\naccount.1.password = y",
        "x\r\naccount.1.password = y",
        "x\"><evil a=\"1",
        "a<b>&'c'\n</x><x>",
    ] {
        let profile = hostile(name);
        let clean: String = name.chars().filter(|c| !c.is_control()).collect();
        for expr in &expressions {
            let cfg = render_format(
                &profile,
                FileFormat::Cfg,
                &format!("account.1.label = {expr}\n"),
            )
            .unwrap_or_else(|e| panic!("{expr}: {e}"));
            assert_eq!(
                cfg,
                format!("account.1.label = {clean}\n"),
                "{expr} / {name:?}"
            );
            custom::check_output(Vendor::Yealink, TemplateMode::Extra, &cfg).unwrap();

            let xml = render_format(
                &profile,
                FileFormat::Xml,
                &format!("<x a=\"{expr}\">{expr}</x>\n"),
            )
            .unwrap_or_else(|e| panic!("{expr}: {e}"));
            let escaped = yggdrasil_telephony::provisioning::xml_escape(&clean);
            assert_eq!(
                xml,
                format!("<x a=\"{escaped}\">{escaped}</x>\n"),
                "{expr} / {name:?}"
            );
            custom::check_output(Vendor::Snom, TemplateMode::Extra, &xml).unwrap();
            let elements = xml_attributes(&xml);
            assert_eq!(elements.len(), 1, "{xml}");
            assert_eq!(
                elements[0].1,
                vec![("a".to_string(), clean.clone())],
                "{xml}"
            );
        }
    }
    // `|safe` resta la scelta esplicita di chi scrive il template.
    let profile = hostile("x\ny = 1");
    assert_eq!(
        render_format(
            &profile,
            FileFormat::Cfg,
            "{{ lines[0].display_name|safe }}"
        )
        .unwrap(),
        "x\ny = 1"
    );
}

#[test]
fn autoescape_blocks_are_refused() {
    let v = "lines[0].display_name";
    let sources = [
        format!("{{% autoescape true %}}{{{{ {v}|e }}}}{{% endautoescape %}}"),
        format!("{{%- autoescape 'html' -%}}{{{{ {v} }}}}{{%- endautoescape -%}}"),
        format!("{{%+   autoescape false %}}{{{{ {v} }}}}{{% endautoescape %}}"),
        format!("{{% autoescape true %}}{{% set x = {v}|e %}}{{% endautoescape %}}{{{{ x }}}}"),
        format!(
            "{{% autoescape true %}}{{{{ generated|replace('#', {v}) }}}}{{% endautoescape %}}"
        ),
        format!("{{% autoescape true %}}{{{{ [''|safe, {v}]|join }}}}{{% endautoescape %}}"),
        format!("{{% autoescape true %}}{{{{ '%s'|safe|format({v}) }}}}{{% endautoescape %}}"),
    ];
    let profile = hostile("x\naccount.1.password = y");
    for format in [FileFormat::Cfg, FileFormat::Xml] {
        for source in &sources {
            let source = format!("a = 1\n{source}\n");
            let err = render_format(&profile, format, &source).expect_err(&source);
            assert_eq!(err.line, Some(2), "{source}: {err:?}");
            assert!(err.message.contains("autoescape"), "{source}: {err:?}");
        }
    }
    let errors = custom::validate_template(
        Vendor::Yealink,
        TemplateMode::Extra,
        "{% autoescape true %}x = 1{% endautoescape %}\n",
        &sample(Vendor::Yealink, "T54W"),
        "acme",
        "ACME",
    )
    .unwrap_err();
    assert_eq!(errors[0].line, Some(1));
}

/// Revisione del Task 3, Important 2 (Ruling): nel `Cfg` l'escape toglie
/// solo i caratteri di controllo, senza tagliare a 99 caratteri.
#[test]
fn cfg_values_are_not_truncated() {
    let host = format!("{}.example.it", "a".repeat(260));
    let mut profile = sample(Vendor::Yealink, "T54W");
    profile.provisioning_url = format!("https://{host}/_prov/{TOKEN}/");
    let url = profile.provisioning_url.clone();
    assert!(url.len() >= 300, "{}", url.len());
    let out = render(
        &profile,
        "static.auto_provision.server.url = {{ provisioning.url }}\n",
    )
    .unwrap();
    assert_eq!(out, format!("static.auto_provision.server.url = {url}\n"));
    let firmware_url = format!("{url}fw-0123456789abcdef-{}.rom", "f".repeat(40));
    profile.firmware.as_mut().unwrap().url = firmware_url.clone();
    let out = render(&profile, "static.firmware.url = {{ firmware.url }}\n").unwrap();
    assert_eq!(out, format!("static.firmware.url = {firmware_url}\n"));
    custom::check_output(Vendor::Yealink, TemplateMode::Extra, &out).unwrap();
}

// ---------------------------------------------------------------------------
// Directory per i telefoni (pezzo 8, Task 4): variabili e maschere.

fn with_directory(mut p: PhoneProfile) -> PhoneProfile {
    use yggdrasil_telephony::provisioning::directory::{DirectoryLinks, DirectoryList};
    p.directory = DirectoryLinks::for_vendor(
        p.model.vendor,
        &p.provisioning_url,
        &p.mac,
        &[DirectoryList::Interni, DirectoryList::Rubrica],
        30,
    );
    p
}

#[test]
fn directory_variables_render_and_escape() {
    // Spenta: `none`.
    let off = render(&base(), "{{ directory is none }}").unwrap();
    assert_eq!(off, "true");
    // Yealink: un URL per elenco, `none` per quello che manca.
    let on = with_directory(base());
    let out = render(
        &on,
        "{{ directory.urls.interni }}|{{ directory.urls.rubrica }}|{{ directory.urls.personali is none }}|{{ directory.url is none }}|{{ directory.json_url }}|{{ directory.refresh_min }}",
    )
    .unwrap();
    let dir = format!("https://pbx.example.it/_prov/{TOKEN}/dir/805ec0aa1601");
    assert_eq!(
        out,
        format!(
            "{dir}/yealink-interni.xml|{dir}/yealink-rubrica.xml|true|true|{dir}/directory.json|30"
        )
    );
    // Snom: il menu in `directory.url`; XML con l'escape del formato.
    let mut snom = base();
    snom.model = model(Vendor::Snom, "D785");
    snom.provisioning_url = format!("https://pbx.example.it/_prov/{TOKEN}/?a=1&b=<2>");
    let snom = with_directory(snom);
    let out = render(&snom, "<x u=\"{{ directory.url }}\"/>").unwrap();
    assert!(out.contains("&amp;b=&lt;2&gt;"), "{out}");
    assert!(out.ends_with("/snom-menu.xml\"/>"), "{out}");
    well_formed(&format!("<r>{out}</r>"));
    // Un elenco per numero non c'è sui formati unici.
    let mut gs = base();
    gs.model = model(Vendor::Grandstream, "GRP2614");
    let gs = with_directory(gs);
    let out = render(
        &gs,
        "{{ directory.urls.rubrica is none }} {{ directory.url }}",
    )
    .unwrap();
    assert!(out.starts_with("true https://"), "{out}");
    assert!(out.ends_with("/phonebook.xml"), "{out}");
    // `keys[].action` = "directory".
    let mut keyed = with_directory(base());
    keyed.keys = Some(vec![yggdrasil_telephony::provisioning::ResolvedKey {
        module: 0,
        index: 4,
        action: KeyAction::Directory,
        label: "Rubrica".into(),
    }]);
    let out = render(
        &keyed,
        "{% for k in keys %}{{ k.action }}:{{ k.label }}{% endfor %}",
    )
    .unwrap();
    assert_eq!(out, "directory:Rubrica");
}

#[test]
fn preview_masks_directory_urls() {
    for (vendor, name) in [
        (Vendor::Yealink, "T54W"),
        (Vendor::Snom, "D785"),
        (Vendor::Grandstream, "GRP2614"),
        (Vendor::Poly, "VVX450"),
    ] {
        let mut p = base();
        p.model = model(vendor, name);
        let p = with_directory(p);
        let masked = yggdrasil_telephony::provisioning::masked_profile(&p);
        let links = masked.directory.as_ref().unwrap();
        for url in links
            .lists
            .iter()
            .map(|(_, u)| u.as_str())
            .chain(links.single.as_deref())
            .chain([links.json_url.as_str()])
        {
            assert!(!url.contains(TOKEN), "{url}");
            assert!(url.contains("/_prov/<token>/"), "{url}");
        }
        let preview = yggdrasil_telephony::provisioning::preview(&p);
        assert!(!preview.contains(TOKEN), "{name}: {preview}");
        // Le variabili del template dal profilo mascherato non hanno il token.
        let vars = custom::template_vars(&masked, "acme", "ACME", None);
        assert!(!vars.to_string().contains(TOKEN), "{name}");
        assert!(
            vars["directory"]["json_url"]
                .as_str()
                .unwrap()
                .contains("<token>")
        );
    }
}

#[test]
fn profile_debug_masks_directory_urls() {
    let p = with_directory(base());
    for text in [format!("{p:?}"), format!("{p:#?}")] {
        assert!(!text.contains(TOKEN), "{text}");
        assert!(text.contains("yealink-rubrica.xml"), "{text}");
    }
    // Un errore del template non rivela il token degli URL della directory.
    let error = render(&p, "{{ directory.json_url | int }}");
    if let Err(error) = error {
        assert!(!error.message.contains(TOKEN), "{}", error.message);
    }
}

// Non disturbare (Fase 4, pezzo 6, spec §8.3): riga del DND locale spento
// solo per i produttori confermati dal Task 1, tasto BLF su `*76{linea 1}`.

/// Riga del DND locale nel file personalizzabile del modello, `None` se il
/// produttore (o il modello) non ha un parametro confermato.
fn local_dnd_line(model: &ModelInfo) -> Option<&'static str> {
    match (model.vendor, model.family) {
        (Vendor::Yealink, _) if model.kind == DeviceKind::Desk => Some("features.dnd.allow = 0"),
        (Vendor::Poly, _) => Some("<feature feature.doNotDisturb.enable=\"0\"/>"),
        (Vendor::Snom, _) => Some("<no_dnd perm=\"R\">on</no_dnd>"),
        (Vendor::Grandstream, "GRP26xx" | "GXP21xx") => Some("<P8446>0</P8446>"),
        _ => None,
    }
}

/// Indice della riga (senza i rientri) nel testo.
fn line_at(text: &str, line: &str) -> Option<usize> {
    text.lines().position(|l| l.trim() == line)
}

/// La riga del DND locale c'è una volta sola e viene prima delle righe
/// aggiuntive del template, che quindi possono cambiarla.
fn assert_local_dnd(vendor: Vendor, name: &str, line: &str, extra: &str) {
    let profile = sample_without_firmware(vendor, name);
    assert_eq!(local_dnd_line(profile.model), Some(line), "{name}");
    let file = generated(&profile);
    assert_eq!(
        file.lines().filter(|l| l.trim() == line).count(),
        1,
        "{name}: {file}"
    );
    let merged = custom::apply(vendor, TemplateMode::Extra, &file, extra).unwrap();
    let dnd = line_at(&merged, line).unwrap();
    let added = line_at(&merged, extra).unwrap();
    assert!(dnd < added, "{name}: {merged}");
}

#[test]
fn local_dnd_disabled_yealink() {
    for name in ["T31G", "T54W", "T57W"] {
        assert_local_dnd(
            Vendor::Yealink,
            name,
            "features.dnd.allow = 0",
            "features.dnd.allow = 1",
        );
    }
}

#[test]
fn local_dnd_disabled_poly() {
    for name in ["VVX450", "EdgeE450"] {
        assert_local_dnd(
            Vendor::Poly,
            name,
            "<feature feature.doNotDisturb.enable=\"0\"/>",
            "<feature feature.doNotDisturb.enable=\"1\"/>",
        );
    }
}

#[test]
fn local_dnd_disabled_snom() {
    for name in ["D713", "D785"] {
        assert_local_dnd(
            Vendor::Snom,
            name,
            "<no_dnd perm=\"R\">on</no_dnd>",
            "<no_dnd perm=\"RW\">off</no_dnd>",
        );
    }
}

#[test]
fn local_dnd_disabled_grandstream() {
    for name in [
        "GRP2612", "GRP2614", "GRP2616", "GXP2135", "GXP2160", "GXP2170",
    ] {
        assert_local_dnd(
            Vendor::Grandstream,
            name,
            "<P8446>0</P8446>",
            "<P8446>1</P8446>",
        );
    }
}

#[test]
fn local_dnd_only_confirmed_vendors() {
    const MARKERS: [&str; 4] = [
        "features.dnd.allow",
        "feature.doNotDisturb.enable",
        "no_dnd",
        "P8446",
    ];
    for model in MODELS {
        let profile = PhoneProfile {
            firmware: None,
            ..custom::sample_profile(model, &base())
        };
        let file = generated(&profile);
        let found: Vec<&str> = MARKERS.into_iter().filter(|m| file.contains(m)).collect();
        match local_dnd_line(model) {
            Some(line) => {
                assert!(line_at(&file, line).is_some(), "{}: {file}", model.model);
                assert_eq!(found.len(), 1, "{}: {found:?}", model.model);
            }
            // Fanvil (non confermato), Gigaset e basi DECT, Grandstream
            // GRP260x e GXP16xx (nessun modello di configurazione con P8446):
            // nessuna riga inventata.
            None => assert!(found.is_empty(), "{}: {found:?}", model.model),
        }
        // Mai nel master Poly: solo nel file del telefono.
        if model.vendor == Vendor::Poly {
            let master = String::from_utf8(generate(&profile).body).unwrap();
            assert!(!master.contains("doNotDisturb"), "{}", model.model);
        }
    }
    for name in ["X3U", "X4U", "X5U", "X6U", "X210"] {
        let file = generated(&sample_without_firmware(Vendor::Fanvil, name));
        assert!(!file.to_ascii_lowercase().contains("dnd"), "{name}: {file}");
    }
}

#[test]
fn feature_key_sync_never_enabled() {
    for model in MODELS {
        let profile = PhoneProfile {
            firmware: None,
            ..custom::sample_profile(model, &base())
        };
        let file = generated(&profile);
        match model.vendor {
            Vendor::Yealink => {
                for l in file.lines() {
                    let Some((key, value)) = l.split_once('=') else {
                        continue;
                    };
                    let key = key.trim();
                    let account_sync =
                        key.starts_with("account.") && key.ends_with(".feature_key_sync.enable");
                    if key == "features.feature_key_sync.enable" || account_sync {
                        assert_eq!(value.trim(), "0", "{}: {l}", model.model);
                    }
                    // Il nome senza `.enable` non esiste: nessuna riga lo usa.
                    assert!(
                        !(key.starts_with("account.") && key.ends_with(".feature_key_sync")),
                        "{}: {l}",
                        model.model
                    );
                }
            }
            Vendor::Poly => {
                for (_, attrs) in xml_attributes(&file) {
                    for (k, v) in attrs {
                        if k == "voIpProt.SIP.serverFeatureControl.dnd" {
                            assert_eq!(v, "0", "{}", model.model);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

#[test]
fn dnd_key_blf_in_every_generator() {
    use yggdrasil_telephony::provisioning::{Key, KeyContext, KeyKind, ServiceCode, resolve_keys};
    let saved = [Key {
        module: 0,
        index: 2,
        kind: KeyKind::Service {
            code: ServiceCode::Dnd,
        },
        label: None,
    }];
    let ctx = KeyContext {
        line_one: Some("101".into()),
        ..KeyContext::default()
    };
    let with_key = |vendor: Vendor, name: &str| {
        let model = model(vendor, name);
        let (keys, warnings) = resolve_keys(model, 0, &saved, &[1], &ctx);
        assert!(warnings.is_empty(), "{name}: {warnings:?}");
        assert_eq!(
            keys[0].action,
            KeyAction::Blf {
                number: "*76101".into()
            }
        );
        generated(&PhoneProfile {
            keys: Some(keys),
            ..sample_without_firmware(vendor, name)
        })
    };
    // Yealink: tipo 16.
    let file = with_key(Vendor::Yealink, "T54W");
    for line in [
        "linekey.2.type = 16",
        "linekey.2.value = *76101",
        "linekey.2.label = Non disturbare",
    ] {
        assert!(line_at(&file, line).is_some(), "{line}: {file}");
    }
    // Snom: `blf sip:*76101@…`.
    let file = with_key(Vendor::Snom, "D785");
    assert!(
        file.contains(
            "<fkey idx=\"1\" context=\"1\" label=\"Non disturbare\" perm=\"R\">blf sip:*76101@pbx.example.it</fkey>"
        ),
        "{file}"
    );
    // Fanvil: `*76101@1/bc`.
    let file = with_key(Vendor::Fanvil, "X4U");
    assert!(file.contains("<Value>*76101@1/bc</Value>"), "{file}");
    assert!(file.contains("<Title>Non disturbare</Title>"), "{file}");
    // Grandstream: VPK 2 in modo BLF (1) con il numero.
    let file = with_key(Vendor::Grandstream, "GRP2614");
    for line in [
        "<P1365>1</P1365>",
        "<P1467>Non disturbare</P1467>",
        "<P1468>*76101</P1468>",
    ] {
        assert!(line_at(&file, line).is_some(), "{line}: {file}");
    }
    // Poly: `attendant.resourceList`.
    let file = with_key(Vendor::Poly, "VVX450");
    let attrs: Vec<(String, String)> = xml_attributes(&file)
        .into_iter()
        .flat_map(|(_, attrs)| attrs)
        .collect();
    for (k, v) in [
        ("lineKey.2.category", "BLF"),
        ("attendant.resourceList.1.address", "*76101"),
        ("attendant.resourceList.1.label", "Non disturbare"),
    ] {
        assert!(
            attrs.contains(&(k.to_string(), v.to_string())),
            "{k}: {file}"
        );
    }
}
