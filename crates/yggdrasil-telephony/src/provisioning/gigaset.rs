//! File di provisioning Gigaset (N610, N670, N870): XML
//! `<provisioning version="1.1" productID="e2"><nvm>` con `<param name value/>`.
//! Formato e nomi dal template N870 di wazo-provd-plugins (firmware 2.48),
//! [ASSUNZIONE] (Task 1, vincolo 6). Un solo `SipProvider.0` (il PBX) e
//! `SipAccount.0000N.*` per il portatile N. Nessuna lingua, nessun intervallo
//! di provisioning, nessuna registrazione di portatili (`oper`): i portatili si
//! registrano dalla pagina web della base e ricevono l'account della loro
//! posizione (ripiego della spec §8.3). Nessun tasto, nessuna suoneria.

use crate::sip_tls::Srtp;
use std::fmt::Write;

use super::snom::xml_escape;
use super::{CommonProfile, GeneratedFile, ModelInfo, PhoneProfile, Transport};

const CONTENT_TYPE: &str = "application/xml; charset=utf-8";

/// Fusi accettati dalla base così come sono (`_VALID_TZ_GIGASET` di wazo).
const ZONES: &[&str] = &[
    "Pacific/Honolulu",
    "America/Anchorage",
    "America/Los_Angeles",
    "America/Denver",
    "America/Chicago",
    "America/New_York",
    "America/Caracas",
    "America/Sao_Paulo",
    "Europe/Belfast",
    "Europe/Dublin",
    "Europe/Guernsey",
    "Europe/Isle_of_Man",
    "Europe/Jersey",
    "Europe/Lisbon",
    "Europe/London",
    "Greenwich",
    "Europe/Amsterdam",
    "Europe/Andorra",
    "Europe/Belgrade",
    "Europe/Berlin",
    "Europe/Bratislava",
    "Europe/Brussels",
    "Europe/Budapest",
    "Europe/Busingen",
    "Europe/Copenhagen",
    "Europe/Gibraltar",
    "Europe/Ljubljana",
    "Europe/Luxembourg",
    "Europe/Madrid",
    "Europe/Malta",
    "Europe/Monaco",
    "Europe/Oslo",
    "Europe/Paris",
    "Europe/Podgorica",
    "Europe/Prague",
    "Europe/Rome",
    "Europe/San_Marino",
    "Europe/Sarajevo",
    "Europe/Skopje",
    "Europe/Stockholm",
    "Europe/Tirane",
    "Europe/Vaduz",
    "Europe/Vatican",
    "Europe/Vienna",
    "Europe/Warsaw",
    "Europe/Zagreb",
    "Europe/Zurich",
    "Africa/Cairo",
    "Europe/Athens",
    "Europe/Bucharest",
    "Europe/Chisinau",
    "Europe/Helsinki",
    "Europe/Kaliningrad",
    "Europe/Kiev",
    "Europe/Mariehamn",
    "Europe/Nicosia",
    "Europe/Riga",
    "Europe/Sofia",
    "Europe/Tallinn",
    "Europe/Tiraspol",
    "Europe/Uzhgorod",
    "Europe/Vilnius",
    "Europe/Zaporozhye",
    "Europe/Istanbul",
    "Europe/Kirov",
    "Europe/Minsk",
    "Europe/Moscow",
    "Europe/Simferopol",
    "Europe/Volgograd",
    "Asia/Dubai",
    "Europe/Astrakhan",
    "Europe/Samara",
    "Europe/Ulyanovsk",
    "Asia/Karachi",
    "Asia/Dhaka",
    "Asia/Hong_Kong",
    "Asia/Tokyo",
    "Australia/Adelaide",
    "Australia/Darwin",
    "Australia/Brisbane",
    "Australia/Sydney",
    "Pacific/Noumea",
];

/// Ripiego per i fusi fuori elenco: un fuso dell'elenco con lo stesso scarto
/// standard (ore). [ASSUNZIONE]: l'ora legale può non coincidere.
const FALLBACK: &[(i32, &str)] = &[
    (-10, "Pacific/Honolulu"),
    (-9, "America/Anchorage"),
    (-8, "America/Los_Angeles"),
    (-7, "America/Denver"),
    (-6, "America/Chicago"),
    (-5, "America/New_York"),
    (-3, "America/Sao_Paulo"),
    (0, "Greenwich"),
    (1, "Europe/Paris"),
    (2, "Europe/Athens"),
    (3, "Europe/Moscow"),
    (4, "Asia/Dubai"),
    (5, "Asia/Karachi"),
    (6, "Asia/Dhaka"),
    (8, "Asia/Hong_Kong"),
    (9, "Asia/Tokyo"),
    (10, "Australia/Brisbane"),
    (11, "Pacific/Noumea"),
];

/// Scarto standard in secondi: il minore fra metà gennaio e metà luglio.
fn standard_offset(zone: &str) -> Option<i32> {
    let tz = jiff::tz::TimeZone::get(zone).ok()?;
    let year = jiff::Zoned::now().year();
    let at = |month: i8| -> Option<i32> {
        let utc = jiff::civil::date(year, month, 15)
            .at(12, 0, 0, 0)
            .to_zoned(jiff::tz::TimeZone::UTC)
            .ok()?;
        Some(tz.to_offset(utc.timestamp()).seconds())
    };
    Some(at(1)?.min(at(7)?))
}

/// Fuso della base: il nome IANA se è nell'elenco, `Greenwich` per UTC,
/// altrimenti il ripiego per scarto; scarto non intero o fuori tabella: nessuno.
fn timezone(zone: &str) -> Option<&'static str> {
    if let Some(z) = ZONES.iter().find(|z| **z == zone) {
        return Some(z);
    }
    if matches!(zone, "UTC" | "Etc/UTC" | "Etc/GMT" | "GMT") {
        return Some("Greenwich");
    }
    let secs = standard_offset(zone)?;
    if secs % 3600 != 0 {
        return None;
    }
    FALLBACK
        .iter()
        .find(|(h, _)| *h == secs / 3600)
        .map(|(_, z)| *z)
}

/// Valore di un attributo: via i caratteri di controllo, poi l'escape.
fn value(text: &str) -> String {
    xml_escape(&text.chars().filter(|c| !c.is_control()).collect::<String>())
}

fn param(out: &mut String, name: &str, val: &str) {
    let _ = writeln!(
        out,
        "        <param name=\"{}\" value=\"{}\"/>",
        value(name),
        value(val)
    );
}

/// File `<MAC>.xml`: provisioning, fuso, il provider SIP e un account per
/// ogni portatile con un interno. Contiene le password SIP.
pub fn mac_file(profile: &PhoneProfile) -> GeneratedFile {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <provisioning version=\"1.1\" productID=\"e2\">\n",
    );
    // Firmware effettivo: blocco prima di `<nvm>`, con la versione della
    // libreria per il confronto della base ([ASSUNZIONE] dal template wazo
    // Nx70, Task 1 V6).
    if let Some(firmware) = &profile.firmware {
        let _ = write!(
            out,
            "    <firmware>\n        <file version=\"{}\" url=\"{}\"/>\n    </firmware>\n",
            value(&firmware.version),
            value(&firmware.url)
        );
    }
    out.push_str("    <nvm>\n");
    param(
        &mut out,
        "Provisioning.global.ProvisioningServer",
        &profile.provisioning_url,
    );
    if let Some(zone) = timezone(&profile.settings.timezone) {
        param(&mut out, "DmGlobal.0.TimeZone", zone);
    }
    if let Some(first) = profile.accounts.first() {
        let host = profile.sip_host.as_str();
        // Un solo provider: vale la linea più stretta (`tls` se una linea è `tls`).
        let strict = profile
            .accounts
            .iter()
            .find(|l| l.transport == Transport::Tls)
            .unwrap_or(first);
        let port = strict.server_port(profile.sip_port).to_string();
        let transport = match strict.transport {
            Transport::Udp => "1",
            Transport::Tcp => "2",
            Transport::Tls => "3",
        };
        for (name, val) in [
            ("Name", "Yggdrasil"),
            ("Domain", host),
            ("ProxyServerAddress", host),
            ("ProxyServerPort", &port),
            ("RegServerAddress", host),
            ("RegServerPort", &port),
            ("TransportProtocol", transport),
        ] {
            param(&mut out, &format!("SipProvider.0.{name}"), val);
        }
        if profile.writes_phone_security() {
            let (enabled, accept) = match profile.strictest_srtp() {
                Srtp::Off => ("0", None),
                Srtp::Optional => ("1", Some("1")),
                Srtp::Mandatory => ("1", Some("0")),
            };
            param(&mut out, "SipProvider.0.SRTP_Enabled", enabled);
            if let Some(accept) = accept {
                param(&mut out, "SipProvider.0.AcceptNonSRTPCalls", accept);
            }
        }
    }
    for line in &profile.accounts {
        let a = &line.account;
        let p = format!("SipAccount.{:05}", line.line);
        param(&mut out, &format!("{p}.ProviderId"), "0");
        param(&mut out, &format!("{p}.UserName"), &a.sip_username);
        param(&mut out, &format!("{p}.AuthName"), &a.sip_username);
        param(&mut out, &format!("{p}.AuthPassword"), &a.sip_password);
        param(&mut out, &format!("{p}.DisplayName"), &a.display_name);
    }
    out.push_str("    </nvm>\n</provisioning>\n");
    GeneratedFile {
        body: out.into_bytes(),
        content_type: CONTENT_TYPE,
    }
}

/// Gigaset non ha file comune (`common_file: None` nel catalogo): mai
/// chiamato; corpo vuoto per completezza.
pub fn common_file(_model: &'static ModelInfo, _common: &CommonProfile) -> GeneratedFile {
    GeneratedFile {
        body: Vec::new(),
        content_type: CONTENT_TYPE,
    }
}
