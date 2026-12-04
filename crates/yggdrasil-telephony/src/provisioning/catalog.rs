//! Catalogo dei modelli e riconoscimento dei nomi dei file richiesti.

use serde::{Deserialize, Serialize};

use super::mac::Mac;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Vendor {
    Yealink,
    Snom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    #[default]
    Udp,
    Tcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FetchScheme {
    #[serde(rename = "http")]
    Http,
    #[serde(rename = "https")]
    Https,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ModelInfo {
    pub vendor: Vendor,
    pub model: &'static str,
    pub family: &'static str,
    /// Yealink: `y` + codice a 12 cifre + `.cfg`; Snom: `snom<modello>.htm`.
    pub common_file: &'static str,
}

const fn yealink(
    model: &'static str,
    family: &'static str,
    common_file: &'static str,
) -> ModelInfo {
    ModelInfo {
        vendor: Vendor::Yealink,
        model,
        family,
        common_file,
    }
}

const fn snom(model: &'static str, common_file: &'static str) -> ModelInfo {
    ModelInfo {
        vendor: Vendor::Snom,
        model,
        family: model,
        common_file,
    }
}

pub const MODELS: &[ModelInfo] = &[
    yealink("T31P", "T31", "y000000000123.cfg"),
    yealink("T31G", "T31", "y000000000123.cfg"),
    yealink("T33G", "T33", "y000000000124.cfg"),
    yealink("T43U", "T43", "y000000000107.cfg"),
    yealink("T44U", "T44", "y000000000173.cfg"),
    yealink("T46U", "T46", "y000000000108.cfg"),
    yealink("T48U", "T48", "y000000000109.cfg"),
    yealink("T53", "T53", "y000000000095.cfg"),
    yealink("T53W", "T53", "y000000000095.cfg"),
    yealink("T54W", "T54", "y000000000096.cfg"),
    yealink("T57W", "T57", "y000000000097.cfg"),
    snom("D713", "snomD713.htm"),
    snom("D717", "snomD717.htm"),
    snom("D735", "snomD735.htm"),
    snom("D785", "snomD785.htm"),
    snom("D862", "snomD862.htm"),
    snom("D865", "snomD865.htm"),
];

pub fn find_model(vendor: Vendor, model: &str) -> Option<&'static ModelInfo> {
    MODELS
        .iter()
        .find(|m| m.vendor == vendor && m.model == model)
}

/// Suggerimento dal User-Agent (formati non documentati dai produttori):
/// Yealink con un token `SIP-<modello>`, Snom con `snom<modello>`. Senza
/// distinzione di maiuscole; `None` in ogni altro caso.
pub fn model_from_user_agent(user_agent: &str) -> Option<&'static ModelInfo> {
    let ua = user_agent.to_ascii_lowercase();
    if ua.contains("yealink") {
        for token in ua.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
            if let Some(name) = token.strip_prefix("sip-")
                && let Some(m) = MODELS
                    .iter()
                    .find(|m| m.vendor == Vendor::Yealink && m.model.eq_ignore_ascii_case(name))
            {
                return Some(m);
            }
        }
    }
    // Vince il primo modello del catalogo che corrisponde (nessun modello Snom è prefisso di un altro).
    MODELS
        .iter()
        .filter(|m| m.vendor == Vendor::Snom)
        .find(|m| ua.contains(&format!("snom{}", m.model.to_ascii_lowercase())))
}

#[derive(Debug, PartialEq, Eq)]
pub enum RequestedFile {
    MacFile { vendor: Vendor, mac: Mac },
    Common { model: &'static ModelInfo },
}

fn mac_stem(stem: &str) -> Option<Mac> {
    if stem.len() == 12 && stem.bytes().all(|b| b.is_ascii_hexdigit()) {
        Mac::parse(stem).ok()
    } else {
        None
    }
}

/// Riconosce i nomi fissi: `<mac>.cfg` (Yealink), `<mac>.xml` e
/// `snom<modello>-<MAC>.htm` (Snom), più i file comuni del catalogo. Ogni
/// altro nome è `None`. Un nome comune condiviso da più modelli torna il
/// primo della famiglia.
pub fn parse_file_name(name: &str) -> Option<RequestedFile> {
    if !super::is_valid_file_name(name) {
        return None;
    }
    if let Some(stem) = name
        .strip_suffix(".cfg")
        .or_else(|| name.strip_suffix(".CFG"))
        && let Some(mac) = mac_stem(stem)
    {
        return Some(RequestedFile::MacFile {
            vendor: Vendor::Yealink,
            mac,
        });
    }
    if let Some(stem) = name
        .strip_suffix(".xml")
        .or_else(|| name.strip_suffix(".XML"))
        && let Some(mac) = mac_stem(stem)
    {
        return Some(RequestedFile::MacFile {
            vendor: Vendor::Snom,
            mac,
        });
    }
    if let Some(model) = MODELS.iter().find(|m| m.common_file == name) {
        return Some(RequestedFile::Common { model });
    }
    let lower = name.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("snom")
        .and_then(|r| r.strip_suffix(".htm"))
        && let Some((model, mac)) = rest.split_once('-')
    {
        let model = MODELS
            .iter()
            .find(|m| m.vendor == Vendor::Snom && m.model.eq_ignore_ascii_case(model))?;
        let mac = mac_stem(mac)?;
        return Some(RequestedFile::MacFile {
            vendor: model.vendor,
            mac,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac(s: &str) -> Mac {
        Mac::parse(s).unwrap()
    }

    #[test]
    fn file_names_accept_uppercase_mac() {
        assert_eq!(
            parse_file_name("805EC0AA1601.cfg"),
            Some(RequestedFile::MacFile {
                vendor: Vendor::Yealink,
                mac: mac("805ec0aa1601")
            })
        );
    }

    #[test]
    fn snom_xml_is_snom() {
        assert_eq!(
            parse_file_name("000413aabbcc.xml"),
            Some(RequestedFile::MacFile {
                vendor: Vendor::Snom,
                mac: mac("000413aabbcc")
            })
        );
        for name in ["snomD785-000413AABBCC.htm", "snomd785-000413aabbcc.htm"] {
            assert_eq!(
                parse_file_name(name),
                Some(RequestedFile::MacFile {
                    vendor: Vendor::Snom,
                    mac: mac("000413aabbcc")
                }),
                "{name}"
            );
        }
        assert_eq!(parse_file_name("snomD999-000413AABBCC.htm"), None);
    }

    #[test]
    fn common_names_come_from_the_catalog() {
        match parse_file_name("snomD785.htm") {
            Some(RequestedFile::Common { model }) => assert_eq!(model.model, "D785"),
            other => panic!("{other:?}"),
        }
        match parse_file_name("y000000000096.cfg") {
            Some(RequestedFile::Common { model }) => assert_eq!(model.model, "T54W"),
            other => panic!("{other:?}"),
        }
        // Nome condiviso: il primo della famiglia.
        match parse_file_name("y000000000123.cfg") {
            Some(RequestedFile::Common { model }) => assert_eq!(model.family, "T31"),
            other => panic!("{other:?}"),
        }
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
    fn catalog_has_the_17_models_of_the_spec() {
        assert_eq!(MODELS.len(), 17);
        assert_eq!(
            MODELS
                .iter()
                .filter(|m| m.vendor == Vendor::Yealink)
                .count(),
            11
        );
        assert_eq!(
            MODELS.iter().filter(|m| m.vendor == Vendor::Snom).count(),
            6
        );
        assert!(find_model(Vendor::Yealink, "T54W").is_some());
        assert!(find_model(Vendor::Snom, "T54W").is_none());
        for m in MODELS {
            assert!(
                super::super::is_valid_file_name(m.common_file),
                "{}",
                m.common_file
            );
        }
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
}
