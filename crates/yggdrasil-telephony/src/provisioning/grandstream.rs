//! File di provisioning Grandstream: XML `<gs_provision>` con un elemento per
//! P-value (Task 1, §1: template ufficiali e «GS Provisioning Guide»).

use std::fmt::Write;

use super::directory::DirectoryLinks;
use super::settings::{EffectiveSettings, TimeFormat};
use super::snom::xml_escape;
use super::{
    CommonProfile, FirmwareRef, GeneratedFile, KeyAction, ModelInfo, PhoneProfile, ProvLanguage,
    ResolvedKey, Transport,
};
use crate::sip_tls::Srtp;

const CONTENT_TYPE: &str = "application/xml; charset=utf-8";

/// P-value degli account 1…6 (uguali su GRP26xx, GRP260x, GXP21xx e GXP16xx):
/// attivo, nome, server, utente, ID di autenticazione, password, nome
/// visualizzato, trasporto.
const ACCOUNTS: [[u32; 8]; 6] = [
    [271, 270, 47, 35, 36, 34, 3, 130],
    [401, 417, 402, 404, 405, 406, 407, 448],
    [501, 517, 502, 504, 505, 506, 507, 548],
    [601, 617, 602, 604, 605, 606, 607, 648],
    [1701, 1717, 1702, 1704, 1705, 1706, 1707, 1748],
    [1801, 1817, 1802, 1804, 1805, 1806, 1807, 1848],
];

/// P-value SRTP degli account 1...6 (P183 dal template; gli altri dal Task 1 del pezzo 4).
const SRTP: [u32; 6] = [183, 443, 543, 643, 1743, 1843];

/// Fusi con la stringa POSIX della tabella del template (Task 1, §8).
const CET: &str = "CET-1CEST-2,M3.5.0/02:00:00,M10.5.0/03:00:00";
const GMT_BST: &str = "GMT+0BST-1,M3.5.0/01:00:00,M10.5.0/02:00:00";
const EET: &str = "EET-2EEST-3,M3.5.0/03:00:00,M10.5.0/04:00:00";
const ZONES: &[(&str, &str)] = &[
    ("UTC", "TZN+0"),
    ("Europe/Rome", CET),
    ("Europe/Paris", CET),
    ("Europe/Vienna", CET),
    ("Europe/Warsaw", CET),
    ("Europe/Berlin", CET),
    ("Europe/Amsterdam", CET),
    ("Europe/Brussels", CET),
    ("Europe/Madrid", CET),
    ("Europe/Prague", CET),
    ("Europe/Copenhagen", CET),
    ("Europe/Budapest", CET),
    ("Europe/Luxembourg", CET),
    ("Europe/Oslo", CET),
    ("Europe/Stockholm", CET),
    ("Europe/Zurich", CET),
    ("Europe/Bratislava", CET),
    ("Europe/Ljubljana", CET),
    ("Europe/Zagreb", CET),
    ("Europe/Belgrade", CET),
    ("Europe/Sarajevo", CET),
    ("Europe/Skopje", CET),
    ("Europe/Tirane", CET),
    ("Europe/Malta", CET),
    ("Europe/London", GMT_BST),
    ("Europe/Dublin", GMT_BST),
    ("Europe/Lisbon", GMT_BST),
    ("Europe/Helsinki", EET),
    ("Europe/Athens", EET),
    ("Europe/Tallinn", EET),
    ("Europe/Riga", EET),
    ("Europe/Vilnius", EET),
    ("Europe/Sofia", EET),
    ("Europe/Bucharest", EET),
    ("Europe/Kyiv", EET),
    ("Europe/Kiev", EET),
    ("Europe/Moscow", "MSK-3"),
];

/// Fuso fuori tabella: stringa POSIX dallo scarto di adesso, senza ora legale
/// (il segno POSIX è invertito: UTC+1 → `TZN-1`).
fn posix_from_offset(zone: &str) -> String {
    let secs = jiff::tz::TimeZone::get(zone)
        .map(|tz| tz.to_offset(jiff::Timestamp::now()).seconds())
        .unwrap_or(0);
    let sign = if secs > 0 { '-' } else { '+' };
    let abs = secs.abs();
    let (h, m) = (abs / 3600, abs % 3600 / 60);
    if m == 0 {
        format!("TZN{sign}{h}")
    } else {
        format!("TZN{sign}{h}:{m:02}")
    }
}

/// Valore di un elemento: via i caratteri di controllo, poi l'escape XML.
fn value(text: &str) -> String {
    xml_escape(&text.chars().filter(|c| !c.is_control()).collect::<String>())
}

fn p(out: &mut String, pvalue: u32, text: &str) {
    let _ = writeln!(out, "    <P{pvalue}>{}</P{pvalue}>", value(text));
}

fn file(mac: Option<&str>, config: String) -> GeneratedFile {
    let mut out =
        String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gs_provision version=\"1\">\n");
    if let Some(mac) = mac {
        let _ = writeln!(out, "  <mac>{}</mac>", value(mac));
    }
    out.push_str("  <config version=\"1\">\n");
    out.push_str(&config);
    out.push_str("  </config>\n</gs_provision>\n");
    GeneratedFile {
        body: out.into_bytes(),
        content_type: CONTENT_TYPE,
    }
}

/// Provisioning e impostazioni: comuni al file con MAC e al file del modello.
fn push_common(
    out: &mut String,
    url: &str,
    resync_min: u32,
    settings: &EffectiveSettings,
    firmware: Option<&FirmwareRef>,
) {
    // P212: 1 HTTP, 2 HTTPS; P237 è il percorso senza schema né `/` finale.
    let (scheme, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (scheme, rest),
        None => ("https", url),
    };
    let via = if scheme.eq_ignore_ascii_case("http") {
        "1"
    } else {
        "2"
    };
    p(out, 212, via);
    p(out, 237, rest.trim_end_matches('/'));
    p(out, 194, "1");
    p(out, 193, &resync_min.clamp(60, 86400).to_string());
    match firmware {
        Some(firmware) => push_firmware(out, firmware),
        // Senza firmware effettivo salta sempre il controllo (pezzo 2, Task 1,
        // deviazione 6).
        None => p(out, 238, "2"),
    }
    let zone = settings.timezone.as_str();
    let posix = ZONES
        .iter()
        .find(|z| z.0 == zone)
        .map_or_else(|| posix_from_offset(zone), |z| z.1.to_string());
    p(out, 64, &posix);
    let lang = match settings.language {
        ProvLanguage::It => "it",
        ProvLanguage::En => "en",
    };
    p(out, 1362, lang);
    if let Some(format) = settings.time_format {
        let v = match format {
            TimeFormat::H24 => "1",
            TimeFormat::H12 => "0",
        };
        p(out, 122, v);
    }
    // Nessuna suoneria: P104 è la suoneria dell'account, non una suoneria
    // incorporata (Task 1, deviazione 5).
}

/// Firmware effettivo (Task 1, V5): `P238` 1 («controlla quando cambia il
/// prefisso»), `P6767` protocollo del firmware (1 HTTP, 2 HTTPS; `P212` resta
/// quello della configurazione), `P192` cartella senza schema come `P237`,
/// `P232` prefisso `fw-<short_id>-`, `P233` vuoto. Il telefono chiede
/// `<P192>/fw-<short_id>-<nome fisso del modello>`: la rotta riconosce il
/// firmware dal solo `short_id`.
fn push_firmware(out: &mut String, firmware: &FirmwareRef) {
    let (scheme, rest) = firmware
        .url
        .split_once("://")
        .unwrap_or(("https", firmware.url.as_str()));
    let via = if scheme.eq_ignore_ascii_case("http") {
        "1"
    } else {
        "2"
    };
    let dir = rest.rsplit_once('/').map_or(rest, |(dir, _)| dir);
    p(out, 238, "1");
    p(out, 6767, via);
    p(out, 192, dir);
    p(out, 232, &format!("fw-{}-", firmware.short_id));
    p(out, 233, "");
}

/// P-value di un tasto: modo, account, descrizione, valore.
#[derive(Clone, Copy)]
struct Slot {
    mode: u32,
    account: u32,
    name: u32,
    value: u32,
}

impl Slot {
    const fn four(base: u32) -> Slot {
        Slot {
            mode: base,
            account: base + 1,
            name: base + 2,
            value: base + 3,
        }
    }
}

/// VPK k (da 1), uguale su GRP e GXP21xx; anche le «Line Key» del GXP16xx.
fn vpk(k: u32) -> Slot {
    if k <= 6 {
        let s = 2 * (k - 1);
        Slot {
            mode: 1363 + s,
            account: 1364 + s,
            name: 1465 + s,
            value: 1466 + s,
        }
    } else {
        Slot::four(23800 + 4 * (k - 7))
    }
}

/// MPK k (da 1) del GXP2160 e del GXP16xx.
fn mpk(k: u32) -> Slot {
    match k {
        1..=7 => Slot {
            mode: 323 + k - 1,
            account: 301 + 3 * (k - 1),
            name: 302 + 3 * (k - 1),
            value: 303 + 3 * (k - 1),
        },
        8..=18 => Slot::four(353 + 4 * (k - 8)),
        _ => Slot::four(1440 + 4 * (k - 19)),
    }
}

/// Tasto K del modulo M (GBX20, GXP2200EXT).
fn ext(module: u32, k: u32) -> Slot {
    Slot::four(23000 + 200 * (module - 1) + 5 * (k - 1))
}

/// Codici di modalità per famiglia e tipo di tasto (Task 1, vincolo 3).
#[derive(Clone, Copy)]
struct Codes {
    /// `None`: il tasto non ha un modo «nessuna» e la posizione vuota si scrive
    /// come in [`Position::empty`].
    none: Option<&'static str>,
    line: Option<&'static str>,
    blf: &'static str,
    speed: &'static str,
}

/// GRP26xx/GRP260x su ogni VPK (linea solo sui fissi).
const GRP: Codes = Codes {
    none: Some("-1"),
    line: Some("31"),
    blf: "1",
    speed: "0",
};
/// GXP21xx, VPK fissi.
const GXP_FIXED: Codes = Codes {
    none: Some("-1"),
    line: Some("0"),
    blf: "11",
    speed: "10",
};
/// GXP21xx, VPK dinamici, MPK del GXP2160 e tasti dei moduli (anche GRP).
const DYNAMIC: Codes = Codes {
    none: Some("-1"),
    line: None,
    blf: "1",
    speed: "0",
};
/// GXP16xx, «Line Key»: nessun modo «nessuna».
const GXP16_LINE: Codes = Codes {
    none: None,
    line: Some("0"),
    blf: "11",
    speed: "10",
};
/// GXP16xx, MPK: nessun modo «nessuna».
const GXP16_MPK: Codes = Codes {
    none: None,
    line: None,
    blf: "1",
    speed: "0",
};

struct Position {
    slot: Slot,
    codes: Codes,
    /// Account (da 0) di una posizione vuota senza modo «nessuna»: le «Line Key»
    /// del GXP16xx tornano alla loro linea, gli MPK a una chiamata rapida vuota
    /// [ASSUNZIONE, Task 1 §1].
    empty_account: u32,
}

fn positions(model: &ModelInfo) -> Vec<Position> {
    let keys = u32::from(model.keys);
    let fixed = u32::from(model.line_keys);
    let last_account = u32::from(model.lines.max(1)) - 1;
    (1..=keys)
        .map(|k| {
            let (slot, codes) = match model.family {
                "GRP26xx" | "GRP260x" => (
                    vpk(k),
                    Codes {
                        line: if k <= fixed { GRP.line } else { None },
                        ..GRP
                    },
                ),
                "GXP16xx" if k <= fixed => (vpk(k), GXP16_LINE),
                "GXP16xx" => (mpk(k - fixed), GXP16_MPK),
                // GXP2160: 24 VPK, poi 24 MPK fisici.
                _ if model.model == "GXP2160" && k > 24 => (mpk(k - 24), DYNAMIC),
                _ if k <= fixed => (vpk(k), GXP_FIXED),
                _ => (vpk(k), DYNAMIC),
            };
            Position {
                slot,
                codes,
                empty_account: if codes.line.is_some() && codes.none.is_none() {
                    (k - 1).min(last_account)
                } else {
                    0
                },
            }
        })
        .collect()
}

fn push_key(out: &mut String, pos: &Position, key: Option<&ResolvedKey>, account: u32) {
    let codes = pos.codes;
    // Un tasto «linea» dove il modo non c'è diventa una posizione vuota
    // (`resolve_keys` lo ha già scartato con un avviso).
    let written = key.and_then(|k| match &k.action {
        KeyAction::Line { line } => codes.line.map(|mode| {
            (
                mode,
                u32::from(line.saturating_sub(1)),
                k.label.as_str(),
                "",
            )
        }),
        KeyAction::Blf { number } => Some((codes.blf, account, k.label.as_str(), number.as_str())),
        KeyAction::SpeedDial { number } => {
            Some((codes.speed, account, k.label.as_str(), number.as_str()))
        }
        // Il tasto della directory arriva al file con il Task 4 del pezzo 8:
        // per ora posizione vuota.
        KeyAction::Directory => None,
    });
    let (mode, account, name, number) = match written {
        Some(w) => w,
        None => match (codes.none, codes.line) {
            (Some(none), _) => (none, 0, "", ""),
            (None, Some(line)) => (line, pos.empty_account, "", ""),
            (None, None) => (codes.speed, 0, "", ""),
        },
    };
    let s = pos.slot;
    p(out, s.mode, mode);
    p(out, s.account, &account.to_string());
    p(out, s.name, name);
    p(out, s.value, number);
}

/// Tutte le posizioni del telefono e dei moduli montati.
fn push_keys(out: &mut String, profile: &PhoneProfile, keys: &[ResolvedKey]) {
    let model = profile.model;
    let account = profile
        .accounts
        .first()
        .map_or(0, |a| u32::from(a.line.saturating_sub(1)));
    let find =
        |module: u8, index: u16| keys.iter().find(|k| k.module == module && k.index == index);
    for (i, pos) in positions(model).iter().enumerate() {
        let index = u16::try_from(i + 1).unwrap_or(u16::MAX);
        push_key(out, pos, find(0, index), account);
    }
    if let Some(exp) = model.expansion {
        for module in 1..=profile.expansion_modules.min(exp.max_modules) {
            for index in 1..=exp.keys {
                let pos = Position {
                    slot: ext(u32::from(module), u32::from(index)),
                    codes: DYNAMIC,
                    empty_account: 0,
                };
                push_key(out, &pos, find(module, index), account);
            }
        }
    }
}

/// File `cfg<mac>.xml`: contiene le password SIP delle linee.
pub fn mac_file(profile: &PhoneProfile) -> GeneratedFile {
    let mut out = String::new();
    for line in &profile.accounts {
        let server = format!(
            "{}:{}",
            profile.sip_host,
            line.server_port(profile.sip_port)
        );
        let Some(pv) = usize::from(line.line)
            .checked_sub(1)
            .and_then(|i| ACCOUNTS.get(i))
        else {
            continue;
        };
        let a = &line.account;
        let transport = match line.transport {
            Transport::Udp => "0",
            Transport::Tcp => "1",
            Transport::Tls => "2",
        };
        for (pvalue, text) in pv.iter().zip([
            "1",
            a.number.as_str(),
            server.as_str(),
            a.sip_username.as_str(),
            a.sip_username.as_str(),
            a.sip_password.as_str(),
            a.display_name.as_str(),
            transport,
        ]) {
            p(&mut out, *pvalue, text);
        }
        if profile.writes_security(line) {
            let srtp = match line.srtp {
                Srtp::Off => "0",
                Srtp::Optional => "1",
                Srtp::Mandatory => "2",
            };
            p(&mut out, SRTP[usize::from(line.line) - 1], srtp);
        }
    }
    // Verifica del certificato del server: solo i P-value documentati (account 1),
    // mai disattivata; nessuna chiave dedotta per gli altri account.
    if profile.any_tls() {
        p(&mut out, 2311, "1");
        p(&mut out, 2367, "1");
    }
    push_common(
        &mut out,
        &profile.provisioning_url,
        profile.resync_min,
        &profile.settings,
        profile.firmware.as_ref(),
    );
    if let Some(keys) = &profile.keys {
        push_keys(&mut out, profile, keys);
    }
    if let Some(directory) = &profile.directory {
        push_directory(&mut out, directory);
    }
    // Non disturbare solo del centralino (spec §8.2-§8.3, Task 1 del pezzo 6):
    // `P8446` «Enable DND Feature» a 0, solo nelle famiglie dei modelli di
    // configurazione ufficiali che lo documentano (GRP261x, GXP21xx).
    if matches!(profile.model.family, "GRP26xx" | "GXP21xx") {
        p(&mut out, 8446, "0");
    }
    file(Some(profile.mac.as_str()), out)
}

/// Rubrica XML (spec §7.5, vincolo 11 del Task 1): `P330` 1 HTTP o 3 HTTPS,
/// `P331` cartella senza schema (il telefono aggiunge `phonebook.xml`),
/// `P332` minuti fra 5 e 720, `P8462` 0 (sostituisci) e `P333` 1 (via le
/// voci modificate a mano).
fn push_directory(out: &mut String, directory: &DirectoryLinks) {
    let url = directory.dir_url();
    let (scheme, rest) = url.split_once("://").unwrap_or(("https", url));
    let via = if scheme.eq_ignore_ascii_case("http") {
        "1"
    } else {
        "3"
    };
    p(out, 330, via);
    p(out, 331, rest.trim_end_matches('/'));
    p(out, 332, &directory.refresh_min.clamp(5, 720).to_string());
    p(out, 8462, "0");
    p(out, 333, "1");
}

/// File comune `cfg<modello>.xml`: provisioning e impostazioni, senza `<mac>`,
/// senza account e senza segreti.
pub fn common_file(model: &'static ModelInfo, common: &CommonProfile) -> GeneratedFile {
    let mut out = String::new();
    // Solo il firmware del modello del file.
    let firmware = common
        .firmware
        .iter()
        .find(|f| f.model.vendor == model.vendor && f.model.model == model.model)
        .map(|f| &f.firmware);
    push_common(
        &mut out,
        &common.provisioning_url,
        common.resync_min,
        &common.settings,
        firmware,
    );
    file(None, out)
}
