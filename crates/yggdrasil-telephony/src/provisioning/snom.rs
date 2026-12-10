//! File di provisioning Snom: XML `<settings><phone-settings>`.

use crate::sip_tls::Srtp;
use std::fmt::Write;

use super::settings::{EffectiveSettings, Ringtone, TimeFormat};
use super::{
    CommonProfile, FirmwareRef, GeneratedFile, KeyAction, ModelInfo, PhoneProfile, ProvLanguage,
    ResolvedKey, Transport,
};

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

/// Chiude `<phone-settings>`, aggiunge i tasti (se ci sono), i file da
/// caricare (il tbook della directory, se c'è) e chiude `<settings>`.
fn end(mut out: String, keys: Option<String>, tbook: Option<&str>) -> GeneratedFile {
    out.push_str("  </phone-settings>\n");
    if let Some(keys) = keys {
        out.push_str("  <functionKeys>\n");
        out.push_str(&keys);
        out.push_str("  </functionKeys>\n");
    }
    if let Some(url) = tbook {
        out.push_str("  <setting-files>\n");
        let _ = writeln!(out, "    <file url=\"{}\"/>", value(url));
        out.push_str("  </setting-files>\n");
    }
    out.push_str("</settings>\n");
    GeneratedFile {
        body: out.into_bytes(),
        content_type: CONTENT_TYPE,
    }
}

/// `firmware_status`: URL del file di stato `snom<modello>-firmware.htm`, solo
/// con un firmware effettivo (Ruling 29, Task 1 V11).
fn push_common(
    out: &mut String,
    url: &str,
    resync_min: u32,
    settings: &EffectiveSettings,
    firmware_status: Option<&str>,
) {
    let timezone = settings.timezone.as_str();
    let language = settings.language;
    setting(out, "setting_server", None, &format!("{url}{{mac}}.xml"));
    match firmware_status {
        // Mai la chiave `firmware`: se c'è, il telefono ignora `firmware_status`.
        Some(status) => {
            setting(out, "update_policy", None, "auto_update");
            setting(out, "firmware_status", None, status);
        }
        None => setting(out, "update_policy", None, "settings_only"),
    }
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
    // Solo se impostato (spec §8.4).
    if let Some(format) = settings.time_format {
        let value = match format {
            TimeFormat::H24 => "on",
            TimeFormat::H12 => "off",
        };
        setting(out, "time_24_format", None, value);
    }
}

fn ringer(ringtone: Ringtone) -> Option<&'static str> {
    match ringtone {
        Ringtone::Default => None,
        Ringtone::Ring1 => Some("Ringer1"),
        Ringtone::Ring2 => Some("Ringer2"),
        Ringtone::Ring3 => Some("Ringer3"),
        Ringtone::Ring4 => Some("Ringer4"),
        Ringtone::Ring5 => Some("Ringer5"),
    }
}

/// `<fkey idx context label perm>argomento</fkey>` (Task 1, §6 e vincolo 7). I tasti
/// «linea» sono tasti di chiamata e usano l'identità attiva; BLF e chiamate rapide
/// l'identità `identity`; la rubrica apre il menu del minibrowser (`menu`,
/// vuota con la directory spenta); le posizioni vuote sono `none`.
fn fkey(
    out: &mut String,
    idx: u32,
    key: Option<&ResolvedKey>,
    identity: u8,
    host: &str,
    menu: Option<&str>,
) {
    let (context, label, argument) = match key {
        None => ("active".to_string(), "", "none".to_string()),
        Some(k) => match &k.action {
            KeyAction::Line { .. } => ("active".to_string(), k.label.as_str(), "line".into()),
            KeyAction::Blf { number } => (
                identity.to_string(),
                k.label.as_str(),
                format!("blf sip:{number}@{host}"),
            ),
            KeyAction::SpeedDial { number } => (
                identity.to_string(),
                k.label.as_str(),
                format!("speed {number}"),
            ),
            KeyAction::Directory => match menu {
                Some(url) => ("active".to_string(), k.label.as_str(), format!("url {url}")),
                None => ("active".to_string(), "", "none".to_string()),
            },
        },
    };
    let _ = writeln!(
        out,
        "    <fkey idx=\"{idx}\" context=\"{context}\" label=\"{}\" perm=\"R\">{}</fkey>",
        value(label),
        value(&argument)
    );
}

/// Tutte le posizioni del telefono (`idx` da 0) e dei moduli D7 montati, che
/// continuano la numerazione: modulo M, tasto K → `tasti + exp.keys·(M-1) + K - 1`.
fn function_keys(profile: &PhoneProfile, keys: &[ResolvedKey]) -> String {
    let model = profile.model;
    let identity = profile.accounts.first().map_or(1, |a| a.line);
    let menu = profile.directory.as_ref().and_then(|d| d.single.as_deref());
    let find =
        |module: u8, index: u16| keys.iter().find(|k| k.module == module && k.index == index);
    let mut out = String::new();
    for index in 1..=model.keys {
        fkey(
            &mut out,
            u32::from(index) - 1,
            find(0, index),
            identity,
            &profile.sip_host,
            menu,
        );
    }
    if let Some(exp) = model.expansion {
        for module in 1..=profile.expansion_modules.min(exp.max_modules) {
            for index in 1..=exp.keys {
                let idx = u32::from(model.keys)
                    + u32::from(exp.keys) * u32::from(module - 1)
                    + u32::from(index)
                    - 1;
                fkey(
                    &mut out,
                    idx,
                    find(module, index),
                    identity,
                    &profile.sip_host,
                    menu,
                );
            }
        }
    }
    out
}

/// File `<mac>.xml` (e `snom<modello>-<MAC>.htm`): contiene le password SIP delle linee.
pub fn mac_file(profile: &PhoneProfile) -> GeneratedFile {
    let mut out = start();
    for line in &profile.accounts {
        let host = format!(
            "{}:{}",
            profile.sip_host,
            line.server_port(profile.sip_port)
        );
        let a = &line.account;
        let idx = Some(line.line);
        setting(&mut out, "user_active", idx, "on");
        // Solo i primi 50 caratteri sono usati dal telefono.
        let name: String = a.display_name.chars().take(50).collect();
        setting(&mut out, "user_realname", idx, &name);
        setting(&mut out, "user_name", idx, &a.sip_username);
        setting(&mut out, "user_pass", idx, &a.sip_password);
        setting(&mut out, "user_host", idx, &host);
        // Un telefono già cifrato tornato a udp riceve l'uscita esplicita:
        // altrimenti terrebbe quella TLS provisionata.
        let outbound = match line.transport {
            Transport::Udp if profile.secure_provisioned => Some("udp"),
            Transport::Udp => None,
            Transport::Tcp => Some("tcp"),
            Transport::Tls => Some("tls"),
        };
        if let Some(outbound) = outbound {
            setting(
                &mut out,
                "user_outbound",
                idx,
                &format!("{host};transport={outbound}"),
            );
        }
        if profile.writes_security(line) {
            let (srtp, savp) = match line.srtp {
                Srtp::Off => ("off", "off"),
                Srtp::Optional => ("on", "optional"),
                Srtp::Mandatory => ("on", "mandatory"),
            };
            setting(&mut out, "user_srtp", idx, srtp);
            setting(&mut out, "user_savp", idx, savp);
        }
    }
    // Verifica del certificato del server: solo con una linea TLS, mai disattivata.
    if profile.any_tls() {
        setting(&mut out, "tls_server_authentication", None, "on");
    }
    let status = profile.firmware.as_ref().map(|_| {
        format!(
            "{}{}",
            profile.provisioning_url,
            firmware_status_name(profile.model)
        )
    });
    push_common(
        &mut out,
        &profile.provisioning_url,
        profile.resync_min,
        &profile.settings,
        status.as_deref(),
    );
    // La suoneria è per identità: una per linea, solo se impostata.
    if let Some(ringer) = ringer(profile.settings.ringtone) {
        for line in &profile.accounts {
            setting(&mut out, "user_ringer", Some(line.line), ringer);
        }
    }
    // Non disturbare solo del centralino (spec §8.2-§8.3, Task 1 del pezzo
    // 6): «Block DND», il telefono non può accenderlo in locale.
    setting(&mut out, "no_dnd", None, "on");
    // Directory (spec §7.4, vincolo 9 del Task 1): il tasto «Rubrica» del
    // telefono apre il menu, il tbook si carica con i file delle impostazioni.
    let directory = profile.directory.as_ref();
    if let Some(menu) = directory.and_then(|d| d.single.as_deref()) {
        setting(&mut out, "dkey_directory", None, &format!("url {menu}"));
    }
    let tbook = directory.map(|d| format!("{}/snom-tbook.xml", d.dir_url()));
    let keys = profile.keys.as_deref().map(|k| function_keys(profile, k));
    end(out, keys, tbook.as_deref())
}

/// `snom<modello>.htm`: rimanda al file con `{mac}`, nessun segreto.
pub fn common_file(_model: &'static ModelInfo, common: &CommonProfile) -> GeneratedFile {
    let mut out = start();
    push_common(
        &mut out,
        &common.provisioning_url,
        common.resync_min,
        &common.settings,
        // Il firmware va solo nel `<mac>.xml` (spec §9.4).
        None,
    );
    end(out, None, None)
}

/// `snom<modello>-firmware.htm`: il nome che i telefoni chiedono da soli.
fn firmware_status_name(model: &ModelInfo) -> String {
    format!("snom{}-firmware.htm", model.model)
}

/// File di stato `snom<modello>-firmware.htm` di un firmware effettivo
/// (Task 1, V11; formato [ASSUNZIONE] dalla documentazione «Mass
/// Deployment»). Senza firmware effettivo la rotta risponde 404.
pub fn firmware_status_file(_model: &'static ModelInfo, firmware: &FirmwareRef) -> GeneratedFile {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<firmware-settings>\n");
    let _ = writeln!(
        out,
        "  <firmware perm=\"\">{}</firmware>",
        value(&firmware.url)
    );
    out.push_str("</firmware-settings>\n");
    GeneratedFile {
        body: out.into_bytes(),
        content_type: CONTENT_TYPE,
    }
}
