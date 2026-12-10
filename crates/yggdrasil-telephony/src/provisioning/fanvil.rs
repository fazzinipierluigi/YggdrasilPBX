//! File di provisioning Fanvil X-U: XML `<sysConf>` servito come `<mac>.cfg`
//! e come file comune `F0V0<modello>00000.cfg` (Task 1, vincolo 4; nomi dei
//! tag dai template FusionPBX, [ASSUNZIONE]).
//!
//! Nessun firmware: il formato `sysConf` non ha una chiave documentata per
//! l'URL dell'immagine (Task 1, V6, Ruling 30). `PhoneProfile::firmware` e
//! `CommonProfile::firmware` sono ignorati; l'aggiornamento si fa dalla pagina
//! web del telefono.

use std::fmt::Write;

use super::keys::{KeyAction, ResolvedKey};
use super::settings::{EffectiveSettings, Ringtone, TimeFormat};
use super::snom::xml_escape;
use super::{CommonProfile, GeneratedFile, ModelInfo, PhoneProfile, ProvLanguage, Transport};
use crate::sip_tls::Srtp;

const CONTENT_TYPE: &str = "application/xml; charset=utf-8";

/// Testo di un elemento: via i caratteri di controllo (non ammessi in XML 1.0), poi l'escape.
fn value(text: &str) -> String {
    xml_escape(&text.chars().filter(|c| !c.is_control()).collect::<String>())
}

fn element(out: &mut String, indent: usize, name: &str, text: &str) {
    let _ = writeln!(out, "{:indent$}<{name}>{}</{name}>", "", value(text));
}

/// Disposizione dei tasti DSS del modello: pagine `<internal>` di N tasti,
/// oppure (X3U) i soli `SidekeyConfig1`.
enum Layout {
    Pages(u16),
    Sidekeys,
}

fn layout(model: &ModelInfo) -> Layout {
    match model.model {
        "X3U" => Layout::Sidekeys,
        "X6U" => Layout::Pages(12),
        "X210" => Layout::Pages(32),
        // X4U e X5U: 5 pagine da 6 tasti.
        _ => Layout::Pages(6),
    }
}

/// Tipo, valore e titolo di una posizione DSS. Il BLF e la chiamata rapida
/// usano la linea 1 (`NUMERO@1/bc`, `NUMERO@1/f`): [ASSUNZIONE] la linea nel
/// valore parte da 1.
fn dss(key: Option<&ResolvedKey>) -> (&'static str, String, String) {
    match key {
        None => ("0", String::new(), String::new()),
        Some(k) => match &k.action {
            KeyAction::Line { line } => ("2", format!("SIP{line}"), k.label.clone()),
            KeyAction::Blf { number } => ("1", format!("{number}@1/bc"), k.label.clone()),
            KeyAction::SpeedDial { number } => ("1", format!("{number}@1/f"), k.label.clone()),
            // Fanvil non ha un tasto della directory (Task 1, vincolo 13).
            KeyAction::Directory => ("0", String::new(), String::new()),
        },
    }
}

fn push_key(out: &mut String, indent: usize, tag: &str, index: u16, key: Option<&ResolvedKey>) {
    let (kind, val, title) = dss(key);
    let _ = writeln!(out, "{:indent$}<{tag} index=\"{index}\">", "");
    element(out, indent + 4, "Type", kind);
    element(out, indent + 4, "Value", &val);
    element(out, indent + 4, "Title", &title);
    let _ = writeln!(out, "{:indent$}</{tag}>", "");
}

/// Tutte le posizioni del telefono (nessun modulo Fanvil): quelle senza tasto con `Type` 0.
fn push_keys(out: &mut String, model: &ModelInfo, keys: &[ResolvedKey]) {
    let find = |index: u16| keys.iter().find(|k| k.module == 0 && k.index == index);
    out.push_str("    <dsskey>\n");
    match layout(model) {
        Layout::Sidekeys => {
            for index in 1..=model.keys {
                push_key(out, 8, "SidekeyConfig1", index, find(index));
            }
        }
        Layout::Pages(per_page) => {
            for page in 1..=model.keys.div_ceil(per_page) {
                let _ = writeln!(out, "        <internal index=\"{page}\">");
                for k in 1..=per_page {
                    let index = (page - 1) * per_page + k;
                    if index <= model.keys {
                        push_key(out, 12, "Fkey", k, find(index));
                    }
                }
                out.push_str("        </internal>\n");
            }
        }
    }
    out.push_str("    </dsskey>\n");
}

fn push_lines(out: &mut String, profile: &PhoneProfile) {
    if profile.accounts.is_empty() {
        return;
    }
    let ring = ring_type(profile.settings.ringtone);
    out.push_str("    <sip>\n");
    for line in &profile.accounts {
        let a = &line.account;
        let _ = writeln!(out, "        <line index=\"{}\">", line.line);
        element(out, 12, "PhoneNumber", &a.number);
        element(out, 12, "DisplayName", &a.display_name);
        element(out, 12, "RegisterAddr", &profile.sip_host);
        element(
            out,
            12,
            "RegisterPort",
            &line.server_port(profile.sip_port).to_string(),
        );
        element(out, 12, "RegisterUser", &a.sip_username);
        element(out, 12, "RegisterPswd", &a.sip_password);
        element(out, 12, "EnableReg", "1");
        let transport = match line.transport {
            Transport::Udp => "0",
            Transport::Tcp => "1",
            Transport::Tls => "3",
        };
        element(out, 12, "Transport", transport);
        if profile.writes_security(line) {
            let crypto = match line.srtp {
                Srtp::Off => "0",
                Srtp::Optional => "1",
                Srtp::Mandatory => "2",
            };
            element(out, 12, "MediaCrypto", crypto);
        }
        if let Some(ring) = &ring {
            element(out, 12, "RingType", ring);
        }
        out.push_str("        </line>\n");
    }
    out.push_str("    </sip>\n");
}

/// `ringN` → `Type N`; `default`: nessun valore.
fn ring_type(ringtone: Ringtone) -> Option<String> {
    let n = match ringtone {
        Ringtone::Default => return None,
        Ringtone::Ring1 => 1,
        Ringtone::Ring2 => 2,
        Ringtone::Ring3 => 3,
        Ringtone::Ring4 => 4,
        Ringtone::Ring5 => 5,
    };
    Some(format!("Type {n}"))
}

/// Lingua e formato dell'ora; il fuso non si scrive (Task 1, deviazione 9).
fn push_phone(out: &mut String, settings: &EffectiveSettings) {
    let lang = match settings.language {
        ProvLanguage::It => "it",
        ProvLanguage::En => "en",
    };
    out.push_str("    <phone>\n        <display>\n");
    element(out, 12, "DefaultLanguage", lang);
    out.push_str("        </display>\n");
    if let Some(format) = settings.time_format {
        // Invertito: 0 = 24 ore, 1 = 12 ore ([ASSUNZIONE], app_config.php di FusionPBX).
        let style = match format {
            TimeFormat::H24 => "0",
            TimeFormat::H12 => "1",
        };
        out.push_str("        <timeDisplay>\n");
        element(out, 12, "TimeDisplayStyle", style);
        out.push_str("        </timeDisplay>\n");
    }
    out.push_str("    </phone>\n");
}

/// Provisioning: URL senza la barra finale e `$mac.cfg`, HTTPS (5) o HTTP (4,
/// [ASSUNZIONE]), intervallo in ore (arrotondato per eccesso, almeno 1).
fn push_ap(out: &mut String, url: &str, resync_min: u32) {
    let protocol = if url.starts_with("http://") { "4" } else { "5" };
    let hours = resync_min.div_ceil(60).max(1);
    out.push_str("    <ap>\n");
    element(out, 8, "DownloadCommonConf", "1");
    element(out, 8, "FlashServerIP", url.trim_end_matches('/'));
    element(out, 8, "FlashFileName", "$mac.cfg");
    element(out, 8, "FlashProtocol", protocol);
    element(out, 8, "FlashMode", "1");
    element(out, 8, "FlashInterval", &hours.to_string());
    out.push_str("    </ap>\n");
}

fn start() -> String {
    String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<sysConf>\n    <Version>2.0000000000</Version>\n",
    )
}

fn end(mut out: String) -> GeneratedFile {
    out.push_str("</sysConf>\n");
    GeneratedFile {
        body: out.into_bytes(),
        content_type: CONTENT_TYPE,
    }
}

/// File `<mac>.cfg`: linee 1…N con le password SIP, impostazioni, tasti DSS
/// (tutte le posizioni, se gestiti) e provisioning.
///
/// Nessuna riga del non disturbare locale: il Task 1 del pezzo 6 non ha
/// trovato un parametro documentato da Fanvil (ripiego della spec §8.3).
pub fn mac_file(profile: &PhoneProfile) -> GeneratedFile {
    let mut out = start();
    push_lines(&mut out, profile);
    push_phone(&mut out, &profile.settings);
    if let Some(keys) = &profile.keys {
        push_keys(&mut out, profile.model, keys);
    }
    push_ap(&mut out, &profile.provisioning_url, profile.resync_min);
    end(out)
}

/// File comune `F0V0<modello>00000.cfg`: provisioning, lingua e ora; nessuna
/// linea, nessun segreto.
pub fn common_file(_model: &'static ModelInfo, common: &CommonProfile) -> GeneratedFile {
    let mut out = start();
    push_phone(&mut out, &common.settings);
    push_ap(&mut out, &common.provisioning_url, common.resync_min);
    end(out)
}
