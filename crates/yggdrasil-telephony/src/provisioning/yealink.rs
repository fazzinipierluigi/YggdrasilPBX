//! File di provisioning Yealink: `chiave = valore`, una per riga.

use std::fmt::Write;

use super::settings::EffectiveSettings;
use super::{CommonProfile, GeneratedFile, ModelInfo, PhoneProfile, ProvLanguage, Transport};

const CONTENT_TYPE: &str = "text/plain; charset=utf-8";

/// Valore a fine riga: via `\r`, `\n` e ogni carattere di controllo, al massimo 99 caratteri.
pub fn yealink_value(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(99).collect()
}

/// Fuso IANA, scarto e nome Yealink (Task 1, §2).
const ZONES: &[(&str, &str, &str)] = &[
    ("Europe/Rome", "+1", "Italy(Rome)"),
    ("Europe/Vienna", "+1", "Austria(Vienna)"),
    ("Europe/Brussels", "+1", "Belgium(Brussels)"),
    ("Europe/Madrid", "+1", "Spain(Madrid)"),
    ("Europe/Zagreb", "+1", "Croatia(Zagreb)"),
    ("Europe/Prague", "+1", "Czech Republic(Prague)"),
    ("Europe/Copenhagen", "+1", "Denmark(Kopenhagen)"),
    ("Europe/Paris", "+1", "France(Paris)"),
    ("Europe/Berlin", "+1", "Germany(Berlin)"),
    ("Europe/Budapest", "+1", "Hungary(Budapest)"),
    ("Europe/Luxembourg", "+1", "Luxembourg(Luxembourg)"),
    ("Europe/Amsterdam", "+1", "Netherlands(Amsterdam)"),
    ("Europe/Tirane", "+1", "Albania(Tirane)"),
    ("Europe/Skopje", "+1", "Macedonia(Skopje)"),
    ("Europe/London", "0", "United Kingdom(London)"),
    ("Europe/Dublin", "0", "Ireland(Dublin)"),
    ("Europe/Lisbon", "0", "Portugal(Lisboa,Porto,Funchal)"),
    ("Europe/Athens", "+2", "Greece(Athens)"),
    ("Europe/Helsinki", "+2", "Finland(Helsinki)"),
    ("Europe/Tallinn", "+2", "Estonia(Tallinn)"),
    ("Europe/Riga", "+2", "Latvia(Riga)"),
    ("Europe/Vilnius", "+2", "Lithuania(Vilnius)"),
    ("Europe/Sofia", "+2", "Bulgaria(Sofia)"),
    ("Europe/Bucharest", "+2", "Romania(Bucharest)"),
    ("Europe/Kiev", "+2", "Ukraine(Kyiv, Odessa)"),
    ("Europe/Kyiv", "+2", "Ukraine(Kyiv, Odessa)"),
    ("Europe/Moscow", "+3", "Russia(Moscow)"),
];

/// Differenza da UTC in questo momento, nel formato Yealink (`+1`, `-3`, `+5:30`).
fn offset_now(zone: &str) -> Option<String> {
    let tz = jiff::tz::TimeZone::get(zone).ok()?;
    let secs = tz.to_offset(jiff::Timestamp::now()).seconds();
    let sign = if secs < 0 { '-' } else { '+' };
    let abs = secs.abs();
    let (h, m) = (abs / 3600, abs % 3600 / 60);
    Some(if secs == 0 {
        "0".to_string()
    } else if m == 0 {
        format!("{sign}{h}")
    } else {
        format!("{sign}{h}:{m:02}")
    })
}

fn push(out: &mut String, key: &str, value: &str) {
    let _ = writeln!(out, "{key} = {}", yealink_value(value));
}

fn push_common(out: &mut String, url: &str, resync_min: u32, settings: &EffectiveSettings) {
    let timezone = settings.timezone.as_str();
    let language = settings.language;
    push(out, "static.auto_provision.server.url", url);
    push(out, "static.auto_provision.power_on", "1");
    push(out, "static.auto_provision.repeat.enable", "1");
    push(
        out,
        "static.auto_provision.repeat.minutes",
        &resync_min.to_string(),
    );
    if timezone == "UTC" {
        push(out, "local_time.time_zone", "0");
        push(out, "local_time.summer_time", "0");
    } else if let Some((_, offset, name)) = ZONES.iter().find(|z| z.0 == timezone) {
        push(out, "local_time.time_zone", offset);
        push(out, "local_time.time_zone_name", name);
    } else {
        // Fuso fuori tabella: solo lo scarto di adesso, senza nome.
        push(
            out,
            "local_time.time_zone",
            &offset_now(timezone).unwrap_or_else(|| "0".into()),
        );
    }
    let lang = match language {
        ProvLanguage::It => "Italian",
        ProvLanguage::En => "English",
    };
    push(out, "lang.gui", lang);
    push(out, "lang.wui", lang);
}

fn file(body: String) -> GeneratedFile {
    GeneratedFile {
        body: body.into_bytes(),
        content_type: CONTENT_TYPE,
    }
}

/// File `<mac>.cfg`: contiene la password SIP se il telefono ha un interno.
pub fn mac_file(profile: &PhoneProfile) -> GeneratedFile {
    let mut out = String::from("#!version:1.0.0.1\n");
    // Solo la linea 1, come nel pezzo 1: le altre arrivano con il Task 5.
    if let Some(line) = profile.accounts.first() {
        let a = &line.account;
        push(&mut out, "account.1.enable", "1");
        push(&mut out, "account.1.label", &a.number);
        push(&mut out, "account.1.display_name", &a.display_name);
        push(&mut out, "account.1.auth_name", &a.sip_username);
        push(&mut out, "account.1.user_name", &a.sip_username);
        push(&mut out, "account.1.password", &a.sip_password);
        push(
            &mut out,
            "account.1.sip_server.1.address",
            &profile.sip_host,
        );
        push(
            &mut out,
            "account.1.sip_server.1.port",
            &profile.sip_port.to_string(),
        );
        let transport = match line.transport {
            Transport::Udp => "0",
            Transport::Tcp => "1",
        };
        push(&mut out, "account.1.sip_server.1.transport_type", transport);
    }
    push_common(
        &mut out,
        &profile.provisioning_url,
        profile.resync_min,
        &profile.settings,
    );
    file(out)
}

/// File comune del modello: nessun account, nessun segreto.
pub fn common_file(_model: &'static ModelInfo, common: &CommonProfile) -> GeneratedFile {
    let mut out = String::from("#!version:1.0.0.1\n");
    push_common(
        &mut out,
        &common.provisioning_url,
        common.resync_min,
        &common.settings,
    );
    file(out)
}
