//! File di provisioning Snom: XML `<settings><phone-settings>`.

use std::fmt::Write;

use super::settings::EffectiveSettings;
use super::{CommonProfile, GeneratedFile, ModelInfo, PhoneProfile, ProvLanguage, Transport};

const CONTENT_TYPE: &str = "application/xml; charset=utf-8";

/// Escape XML di testo e attributi.
pub fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// Testo di un elemento: via i caratteri di controllo (non ammessi in XML 1.0), poi l'escape.
fn value(text: &str) -> String {
    xml_escape(&text.chars().filter(|c| !c.is_control()).collect::<String>())
}

/// Fuso IANA e codice Snom (Task 1, §2). UTC e fusi fuori tabella: nessun `timezone`.
const ZONES: &[(&str, &str)] = &[
    ("Europe/Rome", "ITA+1"),
    ("Europe/Vienna", "AUT+1"),
    ("Europe/Brussels", "BEL+1"),
    ("Europe/Zagreb", "HRV+1"),
    ("Europe/Prague", "CZE+1"),
    ("Europe/Copenhagen", "DNK+1"),
    ("Europe/Paris", "FRA+1"),
    ("Europe/Berlin", "GER+1"),
    ("Europe/Budapest", "HUN+1"),
    ("Europe/Luxembourg", "LUX+1"),
    ("Europe/Amsterdam", "NLD+1"),
    ("Europe/Oslo", "NOR+1"),
    ("Europe/Warsaw", "POL+1"),
    ("Europe/Bratislava", "SVK+1"),
    ("Europe/Madrid", "ESP+1"),
    ("Europe/Stockholm", "SWE+1"),
    ("Europe/Zurich", "CHE+1"),
    ("Europe/Gibraltar", "GIB+1"),
    ("Europe/Tirane", "ALB+1"),
    ("Europe/Skopje", "MAK+1"),
    ("Europe/Belgrade", "YUG+1"),
    ("Europe/London", "GBR-0"),
    ("Europe/Dublin", "IRL-0"),
    ("Europe/Lisbon", "PRT-0"),
    ("Atlantic/Canary", "ESP-0"),
    ("Atlantic/Faroe", "FRO-0"),
    ("Europe/Minsk", "BLR+2"),
    ("Europe/Sofia", "BGR+2"),
    ("Asia/Nicosia", "CYP+2"),
    ("Europe/Tallinn", "EST+2"),
    ("Europe/Helsinki", "FIN+2"),
    ("Europe/Athens", "GRC+2"),
    ("Europe/Riga", "LVA+2"),
    ("Europe/Chisinau", "MDA+2"),
    ("Europe/Kaliningrad", "RUS+2"),
    ("Europe/Bucharest", "ROU+2"),
    ("Europe/Istanbul", "TUR+2"),
    ("Europe/Kyiv", "UKR+2"),
    ("Europe/Kiev", "UKR+2"),
    ("Europe/Moscow", "RUS+3"),
];

fn setting(out: &mut String, name: &str, idx: Option<u8>, text: &str) {
    let idx = idx.map(|i| format!(" idx=\"{i}\"")).unwrap_or_default();
    let _ = writeln!(out, "    <{name}{idx} perm=\"R\">{}</{name}>", value(text));
}

fn start() -> String {
    String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<settings>\n  <phone-settings>\n")
}

fn end(mut out: String) -> GeneratedFile {
    out.push_str("  </phone-settings>\n</settings>\n");
    GeneratedFile {
        body: out.into_bytes(),
        content_type: CONTENT_TYPE,
    }
}

fn push_common(out: &mut String, url: &str, resync_min: u32, settings: &EffectiveSettings) {
    let timezone = settings.timezone.as_str();
    let language = settings.language;
    setting(out, "setting_server", None, &format!("{url}{{mac}}.xml"));
    setting(out, "update_policy", None, "settings_only");
    setting(
        out,
        "settings_refresh_timer",
        None,
        &(u64::from(resync_min) * 60).to_string(),
    );
    if let Some((_, code)) = ZONES.iter().find(|z| z.0 == timezone) {
        setting(out, "timezone", None, code);
    }
    let lang = match language {
        ProvLanguage::It => "Italiano",
        ProvLanguage::En => "English",
    };
    setting(out, "language", None, lang);
}

/// File `<mac>.xml` (e `snom<modello>-<MAC>.htm`): contiene la password SIP.
pub fn mac_file(profile: &PhoneProfile) -> GeneratedFile {
    let mut out = start();
    // Solo la linea 1, come nel pezzo 1: le altre arrivano con il Task 6.
    if let Some(line) = profile.accounts.first() {
        let a = &line.account;
        let host = format!("{}:{}", profile.sip_host, profile.sip_port);
        setting(&mut out, "user_active", Some(1), "on");
        // Solo i primi 50 caratteri sono usati dal telefono.
        let name: String = a.display_name.chars().take(50).collect();
        setting(&mut out, "user_realname", Some(1), &name);
        setting(&mut out, "user_name", Some(1), &a.sip_username);
        setting(&mut out, "user_pass", Some(1), &a.sip_password);
        setting(&mut out, "user_host", Some(1), &host);
        if line.transport == Transport::Tcp {
            setting(
                &mut out,
                "user_outbound",
                Some(1),
                &format!("{host};transport=tcp"),
            );
        }
    }
    push_common(
        &mut out,
        &profile.provisioning_url,
        profile.resync_min,
        &profile.settings,
    );
    end(out)
}

/// `snom<modello>.htm`: rimanda al file con `{mac}`, nessun segreto.
pub fn common_file(_model: &'static ModelInfo, common: &CommonProfile) -> GeneratedFile {
    let mut out = start();
    push_common(
        &mut out,
        &common.provisioning_url,
        common.resync_min,
        &common.settings,
    );
    end(out)
}
