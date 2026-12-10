//! File di provisioning Yealink: `chiave = valore`, una per riga.

use std::fmt::Write;

use super::directory::{DirectoryLinks, DirectoryList};
use super::settings::{EffectiveSettings, Ringtone, TimeFormat};
use super::{
    CommonProfile, DeviceKind, FirmwareRef, GeneratedFile, KeyAction, ModelInfo, PhoneProfile,
    ProvLanguage, ResolvedKey, Transport,
};
use crate::sip_tls::Srtp;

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

/// URL del firmware: fino a 511 caratteri (guida di Yealink), non i 99 di
/// [`yealink_value`], che lo taglierebbe; via i caratteri di controllo.
fn push_url(out: &mut String, key: &str, url: &str) {
    let url: String = url.chars().filter(|c| !c.is_control()).take(511).collect();
    let _ = writeln!(out, "{key} = {url}");
}

fn push_common(
    out: &mut String,
    kind: DeviceKind,
    url: &str,
    resync_min: u32,
    settings: &EffectiveSettings,
    firmware: Option<&FirmwareRef>,
) {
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
    // Solo con un firmware effettivo; nessuna chiave di confronto documentata
    // (Task 1, V4).
    if let Some(firmware) = firmware {
        push_url(out, "static.firmware.url", &firmware.url);
    }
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
    // Solo se impostati (spec §8.4): altrimenti il telefono tiene i suoi.
    if let Some(format) = settings.time_format {
        let value = match format {
            TimeFormat::H24 => "1",
            TimeFormat::H12 => "0",
        };
        push(out, "local_time.time_format", value);
    }
    // Le basi DECT non hanno una suoneria da scegliere qui.
    if kind == DeviceKind::Desk
        && let Some(n) = ring_number(settings.ringtone)
    {
        push(out, "phone_setting.ring_type", &format!("Ring{n}.wav"));
    }
}

fn ring_number(ringtone: Ringtone) -> Option<u8> {
    match ringtone {
        Ringtone::Default => None,
        Ringtone::Ring1 => Some(1),
        Ringtone::Ring2 => Some(2),
        Ringtone::Ring3 => Some(3),
        Ringtone::Ring4 => Some(4),
        Ringtone::Ring5 => Some(5),
    }
}

/// Tipo, linea, valore ed etichetta di un tasto (Task 1, §6): 15 linea, 16 BLF,
/// 13 chiamata rapida, 22 rubrica remota (pezzo 8, con `xml_phonebook` =
/// indice della rubrica da 0), 0 nessuna. I tasti non di linea usano la
/// linea `default_line`. `phonebook`: indice della rubrica del tasto
/// «Rubrica»; `None` con la directory spenta (posizione vuota).
fn push_key(
    out: &mut String,
    prefix: &str,
    key: Option<&ResolvedKey>,
    default_line: u8,
    phonebook: Option<usize>,
) {
    let mut xml_phonebook = None;
    let (kind, line, value, label) = match key {
        None => ("0", default_line, "", ""),
        Some(k) => match &k.action {
            KeyAction::Line { line } => ("15", *line, "", k.label.as_str()),
            KeyAction::Blf { number } => ("16", default_line, number.as_str(), k.label.as_str()),
            KeyAction::SpeedDial { number } => {
                ("13", default_line, number.as_str(), k.label.as_str())
            }
            KeyAction::Directory => match phonebook {
                Some(index) => {
                    xml_phonebook = Some(index);
                    ("22", default_line, "", k.label.as_str())
                }
                None => ("0", default_line, "", ""),
            },
        },
    };
    push(out, &format!("{prefix}.type"), kind);
    push(out, &format!("{prefix}.line"), &line.to_string());
    push(out, &format!("{prefix}.value"), value);
    push(out, &format!("{prefix}.label"), label);
    if let Some(index) = xml_phonebook {
        push(out, &format!("{prefix}.xml_phonebook"), &index.to_string());
    }
}

/// Indice (da 0) della rubrica remota aperta dal tasto «Rubrica»: l'elenco
/// «Rubrica» se c'è, altrimenti il primo (vincolo 4 del Task 1).
fn phonebook_index(profile: &PhoneProfile) -> Option<usize> {
    let lists = &profile.directory.as_ref()?.lists;
    if lists.is_empty() {
        return None;
    }
    Some(
        lists
            .iter()
            .position(|(list, _)| *list == DirectoryList::Rubrica)
            .unwrap_or(0),
    )
}

/// Rubriche remote, una per elenco con indici da 1, ricerca del nome
/// spenta e `flash_time` in secondi, almeno 3600 (spec §7.3, vincoli 1-2 e
/// 5 del Task 1). Niente con la directory spenta.
fn push_directory(out: &mut String, directory: Option<&DirectoryLinks>) {
    let Some(directory) = directory else {
        return;
    };
    for (n, (list, url)) in directory.lists.iter().enumerate() {
        let n = n + 1;
        push_url(out, &format!("remote_phonebook.data.{n}.url"), url);
        push(
            out,
            &format!("remote_phonebook.data.{n}.name"),
            list.title(),
        );
    }
    push(out, "features.remote_phonebook.enable", "0");
    let flash = (u64::from(directory.refresh_min) * 60).max(3600);
    push(
        out,
        "features.remote_phonebook.flash_time",
        &flash.to_string(),
    );
}

/// Con tasti gestiti, tutte le posizioni del telefono e dei moduli montati.
fn push_keys(out: &mut String, profile: &PhoneProfile, keys: &[ResolvedKey]) {
    let model = profile.model;
    let default_line = profile.accounts.first().map_or(1, |a| a.line);
    let phonebook = phonebook_index(profile);
    let find =
        |module: u8, index: u16| keys.iter().find(|k| k.module == module && k.index == index);
    for index in 1..=model.keys {
        push_key(
            out,
            &format!("linekey.{index}"),
            find(0, index),
            default_line,
            phonebook,
        );
    }
    if let Some(exp) = model.expansion {
        for module in 1..=profile.expansion_modules.min(exp.max_modules) {
            for index in 1..=exp.keys {
                push_key(
                    out,
                    &format!("expansion_module.{module}.key.{index}"),
                    find(module, index),
                    default_line,
                    phonebook,
                );
            }
        }
    }
}

fn file(body: String) -> GeneratedFile {
    GeneratedFile {
        body: body.into_bytes(),
        content_type: CONTENT_TYPE,
    }
}

/// File `<mac>.cfg`: contiene le password SIP delle linee con un interno.
pub fn mac_file(profile: &PhoneProfile) -> GeneratedFile {
    let mut out = String::from("#!version:1.0.0.1\n");
    for line in &profile.accounts {
        let a = &line.account;
        let n = line.line;
        let key = |name: &str| format!("account.{n}.{name}");
        push(&mut out, &key("enable"), "1");
        push(&mut out, &key("label"), &a.number);
        push(&mut out, &key("display_name"), &a.display_name);
        push(&mut out, &key("auth_name"), &a.sip_username);
        push(&mut out, &key("user_name"), &a.sip_username);
        push(&mut out, &key("password"), &a.sip_password);
        push(&mut out, &key("sip_server.1.address"), &profile.sip_host);
        push(
            &mut out,
            &key("sip_server.1.port"),
            &line.server_port(profile.sip_port).to_string(),
        );
        let transport = match line.transport {
            Transport::Udp => "0",
            Transport::Tcp => "1",
            Transport::Tls => "2",
        };
        push(&mut out, &key("sip_server.1.transport_type"), transport);
        if profile.writes_security(line) {
            let srtp = match line.srtp {
                Srtp::Off => "0",
                Srtp::Optional => "1",
                Srtp::Mandatory => "2",
            };
            push(&mut out, &key("srtp_encryption"), srtp);
        }
    }
    // Verifica del certificato del server: solo con una linea TLS, mai disattivata.
    if profile.any_tls() {
        push(&mut out, "static.security.trust_certificates", "1");
        push(&mut out, "static.security.cn_validation", "1");
    }
    match profile.model.kind {
        // Base DECT: la linea N va al portatile N (Task 1, §5), nessun tasto.
        DeviceKind::DectBase => {
            for line in &profile.accounts {
                let n = line.line;
                push(
                    &mut out,
                    &format!("handset.{n}.name"),
                    &line.account.display_name,
                );
                for name in ["incoming_lines", "dial_out_lines", "dial_out_default_line"] {
                    push(&mut out, &format!("handset.{n}.{name}"), &n.to_string());
                }
            }
        }
        DeviceKind::Desk => {
            if let Some(keys) = &profile.keys {
                push_keys(&mut out, profile, keys);
            }
            // Non disturbare solo del centralino (spec §8.2-§8.3, Task 1 del
            // pezzo 6): il telefono non può accenderlo in locale. Le basi DECT
            // non hanno un parametro confermato.
            push(&mut out, "features.dnd.allow", "0");
        }
    }
    push_common(
        &mut out,
        profile.model.kind,
        &profile.provisioning_url,
        profile.resync_min,
        &profile.settings,
        profile.firmware.as_ref(),
    );
    push_directory(&mut out, profile.directory.as_ref());
    file(out)
}

/// File comune del modello: nessun account, nessun segreto.
pub fn common_file(model: &'static ModelInfo, common: &CommonProfile) -> GeneratedFile {
    let mut out = String::from("#!version:1.0.0.1\n");
    push_common(
        &mut out,
        model.kind,
        &common.provisioning_url,
        common.resync_min,
        &common.settings,
        // Il firmware va solo nel `<mac>.cfg` (spec §9.4).
        None,
    );
    file(out)
}
