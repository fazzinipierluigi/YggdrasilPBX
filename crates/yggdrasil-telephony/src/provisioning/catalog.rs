//! Catalogo dei modelli e riconoscimento dei nomi dei file richiesti.

use serde::{Deserialize, Serialize};

use super::mac::Mac;

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Vendor {
    Yealink,
    Snom,
    Grandstream,
    Fanvil,
    Poly,
    Gigaset,
}

crate::wire_name::wire_names!(Vendor {
    Yealink => "yealink",
    Snom => "snom",
    Grandstream => "grandstream",
    Fanvil => "fanvil",
    Poly => "poly",
    Gigaset => "gigaset",
});

/// Telefono fisso o base DECT (la linea N va al portatile N).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Desk,
    DectBase,
}

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    #[default]
    Udp,
    Tcp,
    Tls,
}

crate::wire_name::wire_names!(Transport {
    Udp => "udp",
    Tcp => "tcp",
    Tls => "tls",
});

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FetchScheme {
    #[serde(rename = "http")]
    Http,
    #[serde(rename = "https")]
    Https,
    #[serde(rename = "tftp")]
    Tftp,
}

crate::wire_name::wire_names!(FetchScheme {
    Http => "http",
    Https => "https",
    Tftp => "tftp",
});

/// Modulo di espansione: tasti per modulo (pagine comprese) e moduli montabili.
#[derive(Debug, PartialEq, Eq)]
pub struct ExpansionInfo {
    pub name: &'static str,
    pub keys: u16,
    pub max_modules: u8,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ModelInfo {
    pub vendor: Vendor,
    pub model: &'static str,
    pub family: &'static str,
    pub kind: DeviceKind,
    /// Account SIP del modello; per una base DECT, i portatili configurabili.
    pub lines: u8,
    /// Tasti programmabili del telefono, pagine comprese, numerati da 1; 0 per le basi DECT.
    pub keys: u16,
    /// Posizioni del telefono (1…`line_keys`) che accettano un tasto «linea»: i VPK
    /// fissi Grandstream; per gli altri produttori uguale a `keys` (Task 1, vincolo 3).
    pub line_keys: u16,
    pub expansion: Option<&'static ExpansionInfo>,
    /// Yealink: `y` + codice a 12 cifre + `.cfg`; Snom: `snom<modello>.htm`;
    /// Grandstream: `cfg<modello>.xml`; Fanvil: `F0V0<modello>00000.cfg` (Task 1);
    /// Poly: `000000000000.cfg`. `None` se il produttore non ne chiede uno.
    pub common_file: Option<&'static str>,
    /// TLS e SRTP supportati dal modello (Task 1 del pezzo 4: tutti).
    pub secure_sip: bool,
}

const EXP43: ExpansionInfo = ExpansionInfo {
    name: "EXP43",
    keys: 60,
    max_modules: 3,
};
const EXP50: ExpansionInfo = ExpansionInfo {
    name: "EXP50",
    keys: 60,
    max_modules: 3,
};
const D7: ExpansionInfo = ExpansionInfo {
    name: "D7",
    keys: 48,
    max_modules: 3,
};
const GBX20: ExpansionInfo = ExpansionInfo {
    name: "GBX20",
    keys: 40,
    max_modules: 4,
};
const GXP2200EXT: ExpansionInfo = ExpansionInfo {
    name: "GXP2200EXT",
    keys: 40,
    max_modules: 4,
};

/// Telefono fisso con i tasti «linea» ammessi su ogni posizione.
const fn desk(
    vendor: Vendor,
    model: &'static str,
    family: &'static str,
    lines: u8,
    keys: u16,
    expansion: Option<&'static ExpansionInfo>,
    common_file: Option<&'static str>,
) -> ModelInfo {
    ModelInfo {
        vendor,
        model,
        family,
        kind: DeviceKind::Desk,
        lines,
        keys,
        line_keys: keys,
        expansion,
        common_file,
        secure_sip: true,
    }
}

const fn dect(
    vendor: Vendor,
    model: &'static str,
    family: &'static str,
    lines: u8,
    common_file: Option<&'static str>,
) -> ModelInfo {
    ModelInfo {
        vendor,
        model,
        family,
        kind: DeviceKind::DectBase,
        lines,
        keys: 0,
        line_keys: 0,
        expansion: None,
        common_file,
        secure_sip: true,
    }
}

const fn yealink(
    model: &'static str,
    family: &'static str,
    lines: u8,
    keys: u16,
    expansion: Option<&'static ExpansionInfo>,
    common_file: &'static str,
) -> ModelInfo {
    desk(
        Vendor::Yealink,
        model,
        family,
        lines,
        keys,
        expansion,
        Some(common_file),
    )
}

const fn snom(
    model: &'static str,
    lines: u8,
    keys: u16,
    expansion: Option<&'static ExpansionInfo>,
    common_file: &'static str,
) -> ModelInfo {
    desk(
        Vendor::Snom,
        model,
        model,
        lines,
        keys,
        expansion,
        Some(common_file),
    )
}

/// Grandstream: `line_keys` sono i VPK fissi (o le «Line Key» del GXP16xx).
const fn grandstream(
    model: &'static str,
    family: &'static str,
    lines: u8,
    keys: u16,
    line_keys: u16,
    expansion: Option<&'static ExpansionInfo>,
    common_file: &'static str,
) -> ModelInfo {
    ModelInfo {
        line_keys,
        ..desk(
            Vendor::Grandstream,
            model,
            family,
            lines,
            keys,
            expansion,
            Some(common_file),
        )
    }
}

const fn fanvil(model: &'static str, lines: u8, keys: u16, common_file: &'static str) -> ModelInfo {
    desk(
        Vendor::Fanvil,
        model,
        "X-U",
        lines,
        keys,
        None,
        Some(common_file),
    )
}

const POLY_MASTER: &str = "000000000000.cfg";

const fn poly(model: &'static str, family: &'static str, lines: u8, keys: u16) -> ModelInfo {
    desk(
        Vendor::Poly,
        model,
        family,
        lines,
        keys,
        None,
        Some(POLY_MASTER),
    )
}

/// Catalogo: tabella «Catalogo corretto» del Task 1 (docs/progress/tasks/
/// 2026-12-05-prova-catalogo-tasti.md, §7); Yealink e Snom fissi dalla spec §7.1.
pub const MODELS: &[ModelInfo] = &[
    yealink("T31P", "T31", 2, 2, None, "y000000000123.cfg"),
    yealink("T31G", "T31", 2, 2, None, "y000000000123.cfg"),
    yealink("T33G", "T33", 4, 4, None, "y000000000124.cfg"),
    yealink("T43U", "T43", 12, 21, Some(&EXP43), "y000000000107.cfg"),
    yealink("T44U", "T44", 12, 21, Some(&EXP43), "y000000000173.cfg"),
    yealink("T46U", "T46", 16, 27, Some(&EXP43), "y000000000108.cfg"),
    yealink("T48U", "T48", 16, 29, Some(&EXP43), "y000000000109.cfg"),
    yealink("T53", "T53", 12, 21, Some(&EXP50), "y000000000095.cfg"),
    yealink("T53W", "T53", 12, 21, Some(&EXP50), "y000000000095.cfg"),
    yealink("T54W", "T54", 16, 27, Some(&EXP50), "y000000000096.cfg"),
    yealink("T57W", "T57", 16, 29, Some(&EXP50), "y000000000097.cfg"),
    dect(Vendor::Yealink, "W60B", "W60", 8, Some("y000000000077.cfg")),
    dect(
        Vendor::Yealink,
        "W70B",
        "W70",
        10,
        Some("y000000000146.cfg"),
    ),
    dect(
        Vendor::Yealink,
        "W80B",
        "W80",
        100,
        Some("y000000000103.cfg"),
    ),
    snom("D713", 4, 4, None, "snomD713.htm"),
    snom("D717", 6, 18, Some(&D7), "snomD717.htm"),
    snom("D735", 12, 32, Some(&D7), "snomD735.htm"),
    snom("D785", 12, 24, Some(&D7), "snomD785.htm"),
    snom("D862", 12, 32, Some(&D7), "snomD862.htm"),
    snom("D865", 12, 40, Some(&D7), "snomD865.htm"),
    grandstream("GRP2602", "GRP260x", 4, 8, 4, None, "cfggrp2602.xml"),
    grandstream("GRP2612", "GRP26xx", 2, 16, 4, None, "cfggrp2612.xml"),
    grandstream("GRP2613", "GRP26xx", 3, 24, 6, None, "cfggrp2613.xml"),
    grandstream("GRP2614", "GRP26xx", 4, 16, 4, None, "cfggrp2614.xml"),
    grandstream(
        "GRP2615",
        "GRP26xx",
        5,
        40,
        5,
        Some(&GBX20),
        "cfggrp2615.xml",
    ),
    grandstream("GRP2616", "GRP26xx", 6, 24, 6, None, "cfggrp2616.xml"),
    grandstream("GXP1628", "GXP16xx", 2, 10, 2, None, "cfggxp1628.xml"),
    grandstream("GXP1630", "GXP16xx", 3, 11, 3, None, "cfggxp1630.xml"),
    grandstream("GXP2135", "GXP21xx", 4, 32, 8, None, "cfggxp2135.xml"),
    grandstream("GXP2160", "GXP21xx", 6, 48, 6, None, "cfggxp2160.xml"),
    grandstream(
        "GXP2170",
        "GXP21xx",
        6,
        48,
        12,
        Some(&GXP2200EXT),
        "cfggxp2170.xml",
    ),
    fanvil("X3U", 6, 3, "F0V0X3U00000.cfg"),
    fanvil("X4U", 12, 30, "F0V0X4U00000.cfg"),
    fanvil("X5U", 16, 30, "F0V0X5U00000.cfg"),
    fanvil("X6U", 20, 60, "F0V0X6U00000.cfg"),
    fanvil("X210", 20, 96, "F0VX21000000.cfg"),
    poly("VVX150", "VVX", 2, 2),
    poly("VVX250", "VVX", 4, 4),
    poly("VVX350", "VVX", 6, 6),
    poly("VVX450", "VVX", 12, 12),
    poly("EdgeE220", "EdgeE", 16, 16),
    poly("EdgeE350", "EdgeE", 32, 32),
    poly("EdgeE450", "EdgeE", 34, 44),
    poly("EdgeE550", "EdgeE", 34, 48),
    dect(Vendor::Gigaset, "N610", "N610", 8, None),
    dect(Vendor::Gigaset, "N670", "N670", 20, None),
    dect(Vendor::Gigaset, "N870", "N870", 20, None),
];

pub fn find_model(vendor: Vendor, model: &str) -> Option<&'static ModelInfo> {
    MODELS
        .iter()
        .find(|m| m.vendor == vendor && m.model == model)
}

/// Modelli di un produttore, nell'ordine del catalogo.
pub fn models_of(vendor: Vendor) -> impl Iterator<Item = &'static ModelInfo> {
    MODELS.iter().filter(move |m| m.vendor == vendor)
}

/// Primo modello del produttore il cui nome compare come parola nel
/// User-Agent (già in minuscolo); `_` dentro la parola si ignora
/// (`VVX_450` → `VVX450`, `Edge_E450` → `EdgeE450`).
fn model_by_token(ua: &str, vendor: Vendor) -> Option<&'static ModelInfo> {
    ua.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .map(|token| token.replace('_', ""))
        .find_map(|token| models_of(vendor).find(|m| m.model.eq_ignore_ascii_case(&token)))
}

/// Suggerimento dal User-Agent (formati non documentati dai produttori):
/// Yealink con un token `SIP-<modello>` (o il modello come parola), Snom con
/// `snom<modello>`, Grandstream, Fanvil e Gigaset con il nome del produttore e
/// il modello come parola, Poly con `VVX_<n>` o `Edge_E<n>` (Task 1, §7).
/// Senza distinzione di maiuscole; `None` in ogni altro caso.
pub fn model_from_user_agent(user_agent: &str) -> Option<&'static ModelInfo> {
    let ua = user_agent.to_ascii_lowercase();
    if ua.contains("yealink") {
        for token in ua.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
            if let Some(name) = token.strip_prefix("sip-")
                && let Some(m) =
                    models_of(Vendor::Yealink).find(|m| m.model.eq_ignore_ascii_case(name))
            {
                return Some(m);
            }
        }
        if let Some(m) = model_by_token(&ua, Vendor::Yealink) {
            return Some(m);
        }
    }
    for (name, vendor) in [
        ("grandstream", Vendor::Grandstream),
        ("fanvil", Vendor::Fanvil),
        ("gigaset", Vendor::Gigaset),
        ("poly", Vendor::Poly),
    ] {
        if ua.contains(name)
            && let Some(m) = model_by_token(&ua, vendor)
        {
            return Some(m);
        }
    }
    // Vince il primo modello del catalogo che corrisponde (nessun modello Snom è prefisso di un altro).
    models_of(Vendor::Snom).find(|m| ua.contains(&format!("snom{}", m.model.to_ascii_lowercase())))
}

/// Parte del file chiesto: il file principale o, solo per Poly, il file del
/// telefono `<mac>-yggdrasil.cfg` (il `<mac>.cfg` Poly è il master).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilePart {
    Main,
    PolyPhone,
}

/// Produttori che chiedono `<mac>.cfg`.
pub const CFG_VENDORS: &[Vendor] = &[Vendor::Yealink, Vendor::Fanvil, Vendor::Poly];
/// Produttori che chiedono `<mac>.xml`.
pub const XML_VENDORS: &[Vendor] = &[Vendor::Snom, Vendor::Gigaset];

#[derive(Debug, PartialEq, Eq)]
pub enum RequestedFile {
    /// File con il MAC: il server lo serve solo se il produttore del
    /// telefono in inventario è fra i `candidates`.
    MacFile {
        candidates: &'static [Vendor],
        part: FilePart,
        mac: Mac,
    },
    Common {
        model: &'static ModelInfo,
    },
    /// `fw-<short_id>-<resto>`: il firmware si riconosce dal solo `short_id`
    /// (il resto è il nome del file o, per Grandstream, il nome fisso del
    /// modello: Task 1, V5).
    Firmware {
        short_id: String,
    },
    /// `snom<modello>-firmware.htm`: stato del firmware Snom.
    FirmwareStatus {
        model: &'static ModelInfo,
    },
    /// Directory del telefono: `<mac>-directory.xml` di Poly sulla rotta
    /// principale o un nome sotto `dir/{mac}/` (spec §9.1 del pezzo 8).
    Directory {
        mac: Mac,
        format: super::directory::DirectoryFormat,
    },
}

fn mac_file(candidates: &'static [Vendor], part: FilePart, mac: Mac) -> RequestedFile {
    RequestedFile::MacFile {
        candidates,
        part,
        mac,
    }
}

fn mac_stem(stem: &str) -> Option<Mac> {
    if stem.len() == 12 && stem.bytes().all(|b| b.is_ascii_hexdigit()) {
        Mac::parse(stem).ok()
    } else {
        None
    }
}

/// Riconosce i nomi fissi: `<mac>.cfg` (Yealink, Fanvil o Poly), `<mac>.xml`
/// (Snom o Gigaset), `snom<modello>-<MAC>.htm` (Snom), `cfg<mac>.xml`
/// (Grandstream), `<mac>-yggdrasil.cfg` (Poly), più i file comuni del
/// catalogo, senza distinzione di maiuscole. Ogni altro nome è `None`
/// (`cfg<mac>`, `cfg.xml`, `provisioning.xml`, `<mac>-phone.cfg`…). Un nome
/// comune condiviso da più modelli torna il primo della famiglia. In più i
/// firmware `fw-<16 cifre esadecimali minuscole>-<almeno un carattere>` e lo
/// stato del firmware Snom `snom<modello>-firmware.htm` e la directory Poly
/// `<mac>-directory.xml`.
pub fn parse_file_name(name: &str) -> Option<RequestedFile> {
    if !super::is_valid_file_name(name) {
        return None;
    }
    // Prima i comuni: `000000000000.cfg` (Poly) ha la forma di un MAC.
    if let Some(model) = MODELS
        .iter()
        .find(|m| m.common_file.is_some_and(|c| c.eq_ignore_ascii_case(name)))
    {
        return Some(RequestedFile::Common { model });
    }
    if let Some(rest) = name.strip_prefix("fw-")
        && let Some((short_id, tail)) = rest.split_once('-')
    {
        let hex = short_id.len() == super::SHORT_ID_LEN
            && short_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        return (hex && !tail.is_empty()).then(|| RequestedFile::Firmware {
            short_id: short_id.to_string(),
        });
    }
    let lower = name.to_ascii_lowercase();
    if let Some(model) = lower
        .strip_prefix("snom")
        .and_then(|r| r.strip_suffix("-firmware.htm"))
    {
        let model = models_of(Vendor::Snom).find(|m| m.model.eq_ignore_ascii_case(model))?;
        return Some(RequestedFile::FirmwareStatus { model });
    }
    // Directory Poly: mai senza MAC (il comune `000000000000-directory.xml`
    // non esiste).
    if let Some(stem) = lower.strip_suffix("-directory.xml") {
        let mac = mac_stem(stem).filter(|_| stem != "000000000000")?;
        return Some(RequestedFile::Directory {
            mac,
            format: super::directory::DirectoryFormat::Poly,
        });
    }
    if let Some(stem) = lower.strip_suffix("-yggdrasil.cfg") {
        return Some(mac_file(
            &[Vendor::Poly],
            FilePart::PolyPhone,
            mac_stem(stem)?,
        ));
    }
    if let Some(stem) = lower.strip_suffix(".cfg")
        && let Some(mac) = mac_stem(stem)
    {
        return Some(mac_file(CFG_VENDORS, FilePart::Main, mac));
    }
    if let Some(stem) = lower.strip_suffix(".xml") {
        if let Some(mac) = mac_stem(stem) {
            return Some(mac_file(XML_VENDORS, FilePart::Main, mac));
        }
        if let Some(mac) = stem.strip_prefix("cfg").and_then(mac_stem) {
            return Some(mac_file(&[Vendor::Grandstream], FilePart::Main, mac));
        }
        return None;
    }
    if let Some(rest) = lower
        .strip_prefix("snom")
        .and_then(|r| r.strip_suffix(".htm"))
        && let Some((model, mac)) = rest.split_once('-')
    {
        models_of(Vendor::Snom).find(|m| m.model.eq_ignore_ascii_case(model))?;
        return Some(mac_file(&[Vendor::Snom], FilePart::Main, mac_stem(mac)?));
    }
    None
}

/// Produttore suggerito dal nome del file per la scheda «Sconosciuti»: solo
/// se il nome ne indica uno solo (`<mac>.cfg` e `<mac>.xml` sono ambigui:
/// decide lo User-Agent).
pub fn vendor_hint(name: &str) -> Option<Vendor> {
    match parse_file_name(name)? {
        RequestedFile::MacFile {
            candidates: [vendor],
            ..
        } => Some(*vendor),
        RequestedFile::MacFile { .. } => None,
        RequestedFile::Common { model } | RequestedFile::FirmwareStatus { model } => {
            Some(model.vendor)
        }
        RequestedFile::Firmware { .. } => None,
        RequestedFile::Directory { format, .. } => format.vendor(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_scheme_tftp_serde() {
        assert_eq!(
            serde_json::to_string(&FetchScheme::Tftp).unwrap(),
            "\"tftp\""
        );
        assert_eq!(
            serde_json::from_str::<FetchScheme>("\"tftp\"").unwrap(),
            FetchScheme::Tftp
        );
        let doc = mongodb::bson::to_bson(&FetchScheme::Tftp).unwrap();
        assert_eq!(doc, mongodb::bson::Bson::String("tftp".into()));
    }

    #[test]
    fn transport_tls_serde() {
        assert_eq!(serde_json::to_string(&Transport::Tls).unwrap(), "\"tls\"");
        assert_eq!(
            serde_json::from_str::<Transport>("\"tls\"").unwrap(),
            Transport::Tls
        );
    }

    #[test]
    fn every_model_supports_secure_sip() {
        assert!(MODELS.iter().all(|m| m.secure_sip));
    }

    fn mac(s: &str) -> Mac {
        Mac::parse(s).unwrap()
    }

    fn mac_file(candidates: &'static [Vendor], part: FilePart, m: &str) -> RequestedFile {
        RequestedFile::MacFile {
            candidates,
            part,
            mac: mac(m),
        }
    }

    fn common_model(name: &str) -> &'static ModelInfo {
        match parse_file_name(name) {
            Some(RequestedFile::Common { model }) => model,
            other => panic!("{name}: {other:?}"),
        }
    }

    #[test]
    fn file_names_accept_uppercase_mac() {
        assert_eq!(
            parse_file_name("805EC0AA1601.cfg"),
            Some(mac_file(CFG_VENDORS, FilePart::Main, "805ec0aa1601"))
        );
    }

    #[test]
    fn snom_xml_is_snom() {
        assert_eq!(
            parse_file_name("000413aabbcc.xml"),
            Some(mac_file(XML_VENDORS, FilePart::Main, "000413aabbcc"))
        );
        for name in ["snomD785-000413AABBCC.htm", "snomd785-000413aabbcc.htm"] {
            assert_eq!(
                parse_file_name(name),
                Some(mac_file(&[Vendor::Snom], FilePart::Main, "000413aabbcc")),
                "{name}"
            );
        }
        assert_eq!(parse_file_name("snomD999-000413AABBCC.htm"), None);
    }

    #[test]
    fn firmware_names() {
        for name in [
            "fw-0123456789abcdef-T54W-96.86.0.70.rom",
            "fw-0123456789abcdef-grp2600fw.bin",
            "fw-0123456789abcdef-x",
        ] {
            assert_eq!(
                parse_file_name(name),
                Some(RequestedFile::Firmware {
                    short_id: "0123456789abcdef".into()
                }),
                "{name}"
            );
        }
        for name in [
            "fw-0123456789ABCDEF-x",
            "fw-0123-x",
            "fw-0123456789abcdef-",
            "fw-0123456789abcdef",
            "fw-0123456789abcdefx-y",
            "FW-0123456789abcdef-x",
            "fw-0123456789abcdeg-x",
            "fw-0123456789abcdef-a..b",
        ] {
            assert_eq!(parse_file_name(name), None, "{name}");
        }
        let d785 = find_model(Vendor::Snom, "D785").unwrap();
        for name in ["snomD785-firmware.htm", "SNOMd785-FIRMWARE.HTM"] {
            assert_eq!(
                parse_file_name(name),
                Some(RequestedFile::FirmwareStatus { model: d785 }),
                "{name}"
            );
        }
        assert_eq!(parse_file_name("snomD999-firmware.htm"), None);
        assert_eq!(parse_file_name("snom-firmware.htm"), None);
        // Il comune `snomD785.htm` e il file del telefono restano quelli di prima.
        assert_eq!(common_model("snomD785.htm").model, "D785");
        assert_eq!(vendor_hint("snomD785-firmware.htm"), Some(Vendor::Snom));
        assert_eq!(vendor_hint("fw-0123456789abcdef-x"), None);
    }

    #[test]
    fn common_names_come_from_the_catalog() {
        assert_eq!(common_model("snomD785.htm").model, "D785");
        assert_eq!(common_model("y000000000096.cfg").model, "T54W");
        // Nome condiviso: il primo della famiglia.
        assert_eq!(common_model("y000000000123.cfg").family, "T31");
        assert_eq!(parse_file_name("y00000000096.cfg"), None);
        assert_eq!(parse_file_name("y0000000000096.cfg"), None);
    }

    #[test]
    fn unknown_and_hostile_names_are_none() {
        for name in [
            "../x.cfg",
            "805ec0aa160.cfg",
            "index.html",
            "805ec0aa1601.cfg.bak",
            "805ec0aa1601.boot",
            "y000000000000.boot",
            "..",
            "",
        ] {
            assert_eq!(parse_file_name(name), None, "{name}");
        }
    }

    #[test]
    fn ambiguous_names_carry_their_candidates() {
        assert_eq!(
            parse_file_name("805EC0AA1601.cfg"),
            Some(mac_file(
                &[Vendor::Yealink, Vendor::Fanvil, Vendor::Poly],
                FilePart::Main,
                "805ec0aa1601"
            ))
        );
        assert_eq!(
            parse_file_name("000413aa1602.xml"),
            Some(mac_file(
                &[Vendor::Snom, Vendor::Gigaset],
                FilePart::Main,
                "000413aa1602"
            ))
        );
        // Gigaset chiede il MAC in maiuscolo.
        assert_eq!(
            parse_file_name("7C2F80AA1616.xml"),
            Some(mac_file(XML_VENDORS, FilePart::Main, "7c2f80aa1616"))
        );
    }

    #[test]
    fn poly_directory_name_is_recognized_and_common_is_not() {
        use crate::provisioning::directory::DirectoryFormat;
        for name in ["64167faa1613-directory.xml", "64167FAA1613-DIRECTORY.XML"] {
            assert_eq!(
                parse_file_name(name),
                Some(RequestedFile::Directory {
                    mac: mac("64167faa1613"),
                    format: DirectoryFormat::Poly,
                }),
                "{name}"
            );
        }
        assert_eq!(
            vendor_hint("64167faa1613-directory.xml"),
            Some(Vendor::Poly)
        );
        // Nessuna directory senza MAC: il file comune Poly non esiste.
        for name in [
            "000000000000-directory.xml",
            "64167faa161-directory.xml",
            "64167faa1613-directory.cfg",
            "64167faa1613-dir.xml",
            "-directory.xml",
            "64167faa1613-directory.xml.bak",
        ] {
            assert_eq!(parse_file_name(name), None, "{name}");
        }
        // I nomi della rotta `dir/` non sono file della rotta principale.
        for name in ["phonebook.xml", "yealink-interni.xml", "directory.json"] {
            assert_eq!(parse_file_name(name), None, "{name}");
        }
        // Il file del telefono Poly resta quello di prima.
        assert_eq!(
            parse_file_name("64167faa1613-yggdrasil.cfg"),
            Some(mac_file(
                &[Vendor::Poly],
                FilePart::PolyPhone,
                "64167faa1613"
            ))
        );
    }

    #[test]
    fn grandstream_and_poly_names() {
        for name in ["cfg000b82aa1611.xml", "CFG000B82AA1611.XML"] {
            assert_eq!(
                parse_file_name(name),
                Some(mac_file(
                    &[Vendor::Grandstream],
                    FilePart::Main,
                    "000b82aa1611"
                )),
                "{name}"
            );
        }
        assert_eq!(
            parse_file_name("64167faa1613-yggdrasil.cfg"),
            Some(mac_file(
                &[Vendor::Poly],
                FilePart::PolyPhone,
                "64167faa1613"
            ))
        );
        for name in ["cfggrp2614.xml", "cfgGRP2614.xml"] {
            let m = common_model(name);
            assert_eq!(
                (m.vendor, m.model),
                (Vendor::Grandstream, "GRP2614"),
                "{name}"
            );
        }
        assert_eq!(common_model("cfggxp2170.xml").model, "GXP2170");
        assert_eq!(common_model("000000000000.cfg").vendor, Vendor::Poly);
        // Fanvil: file comune per modello (deviazione 8 del Task 1).
        for (name, model) in [
            ("F0V0X3U00000.cfg", "X3U"),
            ("F0V0X4U00000.cfg", "X4U"),
            ("f0v0x4u00000.cfg", "X4U"),
            ("F0V0X5U00000.cfg", "X5U"),
            ("F0V0X6U00000.cfg", "X6U"),
            ("F0VX21000000.cfg", "X210"),
        ] {
            let m = common_model(name);
            assert_eq!((m.vendor, m.model), (Vendor::Fanvil, model), "{name}");
        }
        // Yealink W: codici del Task 1.
        assert_eq!(common_model("y000000000077.cfg").model, "W60B");
        assert_eq!(common_model("y000000000146.cfg").model, "W70B");
        assert_eq!(common_model("y000000000103.cfg").model, "W80B");
    }

    #[test]
    fn ignored_vendor_names_are_none() {
        for name in [
            "cfg000b82aa1611",
            "cfg.xml",
            "provisioning.xml",
            "64167faa1613-phone.cfg",
            "64167faa1613-web.cfg",
            "64167faa1613-app.log",
            "sip.ld",
            "cfg000b82aa1611.bin",
            "cfggrp9999.xml",
        ] {
            assert_eq!(parse_file_name(name), None, "{name}");
        }
    }

    /// Tabella «Catalogo corretto» del Task 1 (docs/progress/tasks/2026-12-05-prova-catalogo-tasti.md, §7)
    /// e §7.1 della spec per Yealink e Snom fissi.
    #[test]
    fn catalog_matches_task1_table() {
        use DeviceKind::{DectBase as D, Desk as F};
        /// (produttore, modello, tipo, linee, tasti, tasti linea, espansione (nome, tasti, moduli))
        type Row = (
            Vendor,
            &'static str,
            DeviceKind,
            u8,
            u16,
            u16,
            Option<(&'static str, u16, u8)>,
        );
        #[rustfmt::skip]
        let table: &[Row] = &[
            (Vendor::Yealink, "T31P", F, 2, 2, 2, None),
            (Vendor::Yealink, "T31G", F, 2, 2, 2, None),
            (Vendor::Yealink, "T33G", F, 4, 4, 4, None),
            (Vendor::Yealink, "T43U", F, 12, 21, 21, Some(("EXP43", 60, 3))),
            (Vendor::Yealink, "T44U", F, 12, 21, 21, Some(("EXP43", 60, 3))),
            (Vendor::Yealink, "T46U", F, 16, 27, 27, Some(("EXP43", 60, 3))),
            (Vendor::Yealink, "T48U", F, 16, 29, 29, Some(("EXP43", 60, 3))),
            (Vendor::Yealink, "T53", F, 12, 21, 21, Some(("EXP50", 60, 3))),
            (Vendor::Yealink, "T53W", F, 12, 21, 21, Some(("EXP50", 60, 3))),
            (Vendor::Yealink, "T54W", F, 16, 27, 27, Some(("EXP50", 60, 3))),
            (Vendor::Yealink, "T57W", F, 16, 29, 29, Some(("EXP50", 60, 3))),
            (Vendor::Yealink, "W60B", D, 8, 0, 0, None),
            (Vendor::Yealink, "W70B", D, 10, 0, 0, None),
            (Vendor::Yealink, "W80B", D, 100, 0, 0, None),
            (Vendor::Snom, "D713", F, 4, 4, 4, None),
            (Vendor::Snom, "D717", F, 6, 18, 18, Some(("D7", 48, 3))),
            (Vendor::Snom, "D735", F, 12, 32, 32, Some(("D7", 48, 3))),
            (Vendor::Snom, "D785", F, 12, 24, 24, Some(("D7", 48, 3))),
            (Vendor::Snom, "D862", F, 12, 32, 32, Some(("D7", 48, 3))),
            (Vendor::Snom, "D865", F, 12, 40, 40, Some(("D7", 48, 3))),
            (Vendor::Grandstream, "GRP2602", F, 4, 8, 4, None),
            (Vendor::Grandstream, "GRP2612", F, 2, 16, 4, None),
            (Vendor::Grandstream, "GRP2613", F, 3, 24, 6, None),
            (Vendor::Grandstream, "GRP2614", F, 4, 16, 4, None),
            (Vendor::Grandstream, "GRP2615", F, 5, 40, 5, Some(("GBX20", 40, 4))),
            (Vendor::Grandstream, "GRP2616", F, 6, 24, 6, None),
            (Vendor::Grandstream, "GXP1628", F, 2, 10, 2, None),
            (Vendor::Grandstream, "GXP1630", F, 3, 11, 3, None),
            (Vendor::Grandstream, "GXP2135", F, 4, 32, 8, None),
            (Vendor::Grandstream, "GXP2160", F, 6, 48, 6, None),
            (Vendor::Grandstream, "GXP2170", F, 6, 48, 12, Some(("GXP2200EXT", 40, 4))),
            (Vendor::Fanvil, "X3U", F, 6, 3, 3, None),
            (Vendor::Fanvil, "X4U", F, 12, 30, 30, None),
            (Vendor::Fanvil, "X5U", F, 16, 30, 30, None),
            (Vendor::Fanvil, "X6U", F, 20, 60, 60, None),
            (Vendor::Fanvil, "X210", F, 20, 96, 96, None),
            (Vendor::Poly, "VVX150", F, 2, 2, 2, None),
            (Vendor::Poly, "VVX250", F, 4, 4, 4, None),
            (Vendor::Poly, "VVX350", F, 6, 6, 6, None),
            (Vendor::Poly, "VVX450", F, 12, 12, 12, None),
            (Vendor::Poly, "EdgeE220", F, 16, 16, 16, None),
            (Vendor::Poly, "EdgeE350", F, 32, 32, 32, None),
            (Vendor::Poly, "EdgeE450", F, 34, 44, 44, None),
            (Vendor::Poly, "EdgeE550", F, 34, 48, 48, None),
            (Vendor::Gigaset, "N610", D, 8, 0, 0, None),
            (Vendor::Gigaset, "N670", D, 20, 0, 0, None),
            (Vendor::Gigaset, "N870", D, 20, 0, 0, None),
        ];
        assert_eq!(MODELS.len(), table.len());
        for (vendor, count) in [
            (Vendor::Yealink, 14),
            (Vendor::Snom, 6),
            (Vendor::Grandstream, 11),
            (Vendor::Fanvil, 5),
            (Vendor::Poly, 8),
            (Vendor::Gigaset, 3),
        ] {
            assert_eq!(models_of(vendor).count(), count, "{vendor:?}");
        }
        for &(vendor, model, kind, lines, keys, line_keys, expansion) in table {
            let m = find_model(vendor, model).unwrap_or_else(|| panic!("{model}"));
            assert_eq!(
                (m.kind, m.lines, m.keys, m.line_keys),
                (kind, lines, keys, line_keys),
                "{model}"
            );
            assert_eq!(
                m.expansion.map(|e| (e.name, e.keys, e.max_modules)),
                expansion,
                "{model}"
            );
        }
        for m in MODELS {
            assert!(m.lines >= 1, "{}", m.model);
            assert!(m.line_keys <= m.keys, "{}", m.model);
            if m.kind == DeviceKind::DectBase {
                assert_eq!(m.keys, 0, "{}", m.model);
                assert!(m.expansion.is_none(), "{}", m.model);
            }
            if let Some(name) = m.common_file {
                assert!(super::super::is_valid_file_name(name), "{name}");
            }
        }
        assert!(find_model(Vendor::Yealink, "T54W").is_some());
        assert!(find_model(Vendor::Snom, "T54W").is_none());
        assert!(
            find_model(Vendor::Gigaset, "N870")
                .unwrap()
                .common_file
                .is_none()
        );
    }

    #[test]
    fn common_files_are_unique_per_vendor_family() {
        for a in MODELS {
            let Some(name) = a.common_file else { continue };
            for b in MODELS {
                if let Some(other) = b.common_file
                    && other.eq_ignore_ascii_case(name)
                {
                    assert_eq!(a.vendor, b.vendor, "{name}");
                }
            }
            // Il nome torna un modello dello stesso produttore.
            assert_eq!(common_model(name).vendor, a.vendor, "{name}");
        }
    }

    #[test]
    fn vendor_hint_needs_a_single_candidate() {
        assert_eq!(vendor_hint("805ec0aa1601.cfg"), None);
        assert_eq!(vendor_hint("000413aa1602.xml"), None);
        assert_eq!(
            vendor_hint("cfg000b82aa1611.xml"),
            Some(Vendor::Grandstream)
        );
        assert_eq!(
            vendor_hint("64167faa1613-yggdrasil.cfg"),
            Some(Vendor::Poly)
        );
        assert_eq!(vendor_hint("snomD785-000413AABBCC.htm"), Some(Vendor::Snom));
        assert_eq!(vendor_hint("F0V0X4U00000.cfg"), Some(Vendor::Fanvil));
        assert_eq!(vendor_hint("y000000000096.cfg"), Some(Vendor::Yealink));
        assert_eq!(vendor_hint("provisioning.xml"), None);
    }

    #[test]
    fn user_agent_suggests_model() {
        let y = model_from_user_agent("Yealink SIP-T54W 96.86.0.100 80:5e:c0:aa:16:01").unwrap();
        assert_eq!((y.vendor, y.model), (Vendor::Yealink, "T54W"));
        let y = model_from_user_agent("yealink sip-t31g 1.2").unwrap();
        assert_eq!(y.model, "T31G");
        let s = model_from_user_agent("Mozilla/4.0 (compatible; snomD785-SIP 10.1.73.16)").unwrap();
        assert_eq!((s.vendor, s.model), (Vendor::Snom, "D785"));
        assert!(model_from_user_agent("curl/8.0").is_none());
        assert!(model_from_user_agent("Yealink SIP-T99X 1.0").is_none());
        assert!(model_from_user_agent("").is_none());
    }

    #[test]
    fn user_agent_suggests_new_vendors() {
        for (ua, vendor, model) in [
            (
                "Gigaset N870 IP PRO/83.V2.11.0+build.a546b91;7C2F80E0D605",
                Vendor::Gigaset,
                "N870",
            ),
            (
                "Grandstream Model HW GRP2614 SW 1.0.15.23 DevId 000b82aa1611",
                Vendor::Grandstream,
                "GRP2614",
            ),
            (
                "Grandstream GXP2170 1.0.11.106",
                Vendor::Grandstream,
                "GXP2170",
            ),
            ("Fanvil X4U 2.x.x 0c383eaa1612", Vendor::Fanvil, "X4U"),
            (
                "FileTransport PolycomVVX-VVX_450-UA/6.4.x",
                Vendor::Poly,
                "VVX450",
            ),
            (
                "FileTransport PolyEdge-Edge_E450-UA/8.x",
                Vendor::Poly,
                "EdgeE450",
            ),
            ("Yealink W70B 146.85.0.20", Vendor::Yealink, "W70B"),
        ] {
            let m = model_from_user_agent(ua).unwrap_or_else(|| panic!("{ua}"));
            assert_eq!((m.vendor, m.model), (vendor, model), "{ua}");
        }
        for ua in [
            "Gigaset N999 IP PRO/83",
            "Grandstream Model HW GRP9999",
            "Fanvil X99",
            "FileTransport PolycomVVX-VVX_999-UA/6.4.x",
            // Un modello senza il nome del produttore non basta.
            "Phone GRP2614",
        ] {
            assert!(model_from_user_agent(ua).is_none(), "{ua}");
        }
    }
}
