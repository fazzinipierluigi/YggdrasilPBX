//! Firmware dei telefoni: riferimento nei file generati, nome servito,
//! scelte del tenant, voce della libreria, firmware effettivo e stato letto
//! dallo User-Agent (spec §7.3-§7.5, §9).

use std::fmt;
use std::path::{Path, PathBuf};

use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};

use super::catalog::{ModelInfo, Vendor, find_model};
use super::model::{InvalidSetting, provisioning_url};

/// Cifre esadecimali dello `short_id` (prime dello SHA-256).
pub const SHORT_ID_LEN: usize = 16;
/// Lunghezza massima del nome ripulito: `fw-<16>-<44>` sta nei 64 caratteri
/// dei nomi dei file del provisioning.
pub const MAX_FILE_NAME: usize = 44;

/// Firmware effettivo di un telefono, già con l'URL completo (token compreso).
#[derive(Clone, PartialEq, Eq)]
pub struct FirmwareRef {
    pub short_id: String,
    pub sha256: String,
    pub version: String,
    pub file_name: String,
    /// `<public_url>/_prov/<token>/fw-<short_id>-<file_name>`.
    pub url: String,
}

// Mai il token dell'URL nei log.
impl fmt::Debug for FirmwareRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FirmwareRef")
            .field("short_id", &self.short_id)
            .field("sha256", &self.sha256)
            .field("version", &self.version)
            .field("file_name", &self.file_name)
            .field("url", &super::mask_url(&self.url))
            .finish()
    }
}

/// `fw-<short_id>-<file_name>`: il nome che il telefono chiede.
pub fn served_name(short_id: &str, file_name: &str) -> String {
    format!("fw-{short_id}-{file_name}")
}

/// URL del firmware sotto la rotta pubblica del tenant.
pub fn firmware_url(public_url: &str, token: &str, short_id: &str, file_name: &str) -> String {
    format!(
        "{}{}",
        provisioning_url(public_url, token),
        served_name(short_id, file_name)
    )
}

/// Firmware effettivo di un modello, per i file comuni (Grandstream, master
/// Poly comune). Il `Debug` passa da quello di [`FirmwareRef`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFirmware {
    pub model: &'static ModelInfo,
    pub firmware: FirmwareRef,
}

/// Scelta del tenant per un modello; assente: «come la piattaforma».
/// `{"type":"platform"}` della REST toglie la scelta e non è una variante.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FirmwareChoice {
    Off,
    Version { version: String },
}

/// Da dove viene la versione desiderata.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareSource {
    Platform,
    Tenant,
    Off,
    None,
}

crate::wire_name::wire_names!(FirmwareSource {
    Platform => "platform",
    Tenant => "tenant",
    Off => "off",
    None => "none",
});

/// Avviso del firmware effettivo: la versione desiderata non è nella libreria.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum FirmwareWarning {
    #[serde(rename = "firmware_mancante")]
    Missing { version: String },
}

/// Voce della libreria dei firmware (collezione `firmware` del controllo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareEntry {
    /// 64 cifre esadecimali minuscole.
    #[serde(rename = "_id")]
    pub sha256: String,
    /// Prime [`SHORT_ID_LEN`] cifre dello SHA-256.
    pub short_id: String,
    pub vendor: Vendor,
    pub models: Vec<String>,
    pub version: String,
    /// Nome originale ripulito con [`clean_file_name`].
    pub file_name: String,
    pub size: u64,
    pub uploaded_at: DateTime,
    pub uploaded_by: String,
    #[serde(default)]
    pub note: Option<String>,
}

/// `^[0-9A-Za-z._-]{1,40}$`.
pub fn validate_version(version: &str) -> Result<(), InvalidSetting> {
    let ok = (1..=40).contains(&version.len())
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(InvalidSetting {
            field: "version",
            message: "la versione va da 1 a 40 caratteri fra lettere, cifre, «.», «_» e «-»"
                .to_string(),
        })
    }
}

/// Nome originale ripulito: i caratteri fuori da `[A-Za-z0-9._-]` diventano
/// `_`, nessun `..`, al massimo [`MAX_FILE_NAME`] caratteri; vuoto: `firmware`.
pub fn clean_file_name(name: &str) -> String {
    let mut cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(MAX_FILE_NAME)
        .collect();
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", "_.");
    }
    if cleaned.is_empty() {
        "firmware".to_string()
    } else {
        cleaned
    }
}

/// Modelli di una voce: almeno uno, tutti del catalogo e del produttore,
/// senza ripetizioni. Fanvil non riceve firmware dal provisioning (Task 1, V6).
pub fn validate_entry_models(vendor: Vendor, models: &[String]) -> Result<(), InvalidSetting> {
    let at = |field, message: &str| {
        Err(InvalidSetting {
            field,
            message: message.to_string(),
        })
    };
    if vendor == Vendor::Fanvil {
        return at(
            "vendor",
            "Fanvil non riceve il firmware dal provisioning: aggiornamento dalla pagina web del telefono",
        );
    }
    if models.is_empty() {
        return at("models", "serve almeno un modello");
    }
    for (index, model) in models.iter().enumerate() {
        if find_model(vendor, model).is_none() {
            return Err(InvalidSetting {
                field: "models",
                message: format!("modello {model} fuori catalogo per questo produttore"),
            });
        }
        if models[..index].contains(model) {
            return Err(InvalidSetting {
                field: "models",
                message: format!("modello {model} ripetuto"),
            });
        }
    }
    Ok(())
}

/// Firmware effettivo di un modello (spec §7.5): `off` del tenant, poi la
/// versione del tenant, poi il predefinito di piattaforma. Una versione
/// assente dalla libreria (o non per questo modello) dà nessun firmware e
/// l'avviso `firmware_mancante`. Fanvil: sempre nessuno.
pub fn effective_firmware<'a>(
    model: &ModelInfo,
    choice: Option<&FirmwareChoice>,
    platform_default: Option<&str>,
    library: &'a [FirmwareEntry],
) -> (
    Option<&'a FirmwareEntry>,
    FirmwareSource,
    Option<FirmwareWarning>,
) {
    if model.vendor == Vendor::Fanvil {
        return (None, FirmwareSource::None, None);
    }
    let (version, source) = match (choice, platform_default) {
        (Some(FirmwareChoice::Off), _) => return (None, FirmwareSource::Off, None),
        (Some(FirmwareChoice::Version { version }), _) => {
            (version.as_str(), FirmwareSource::Tenant)
        }
        (None, Some(version)) => (version, FirmwareSource::Platform),
        (None, None) => return (None, FirmwareSource::None, None),
    };
    let found = library.iter().find(|entry| {
        entry.vendor == model.vendor
            && entry.version == version
            && entry.models.iter().any(|m| m == model.model)
    });
    match found {
        Some(entry) => (Some(entry), source, None),
        None => (
            None,
            source,
            Some(FirmwareWarning::Missing {
                version: version.to_string(),
            }),
        ),
    }
}

/// `<dir>/<sha256>.bin`; `None` se `sha256` non è di 64 cifre esadecimali
/// minuscole (mai un percorso fuori dalla cartella).
pub fn firmware_path(dir: &Path, sha256: &str) -> Option<PathBuf> {
    let ok = sha256.len() == 64
        && sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    ok.then(|| dir.join(format!("{sha256}.bin")))
}

/// Versione del firmware dallo User-Agent del telefono (spec §9.5, regole del
/// Task 1 §3 e V9, [ASSUNZIONE]: nessun produttore documenta il formato);
/// `None` se il formato non corrisponde o la versione non rispetta
/// [`validate_version`]. È un'informazione, non una prova.
///
/// - Yealink `Yealink SIP-T54W 96.86.0.100 …`: il token dopo `SIP-<modello>`.
/// - Snom `… snomD785-SIP 10.1.73.16 …`: il token dopo `snom<modello>-SIP`
///   (anche `snomD785/10.1.73.16`, la forma della spec §9.5).
/// - Grandstream `Grandstream Model HW GRP2614 SW 1.0.15.23 …`: dopo `SW`.
/// - Fanvil `Fanvil X4U 2.12.1 …`: il terzo token.
/// - Poly `…-UA/6.4.6.2100_…`: dopo `-UA/` fino allo spazio o a `_`.
/// - Gigaset `Gigaset N870 IP PRO/83.V2.11.0+build…;…`: dopo `/` fino a `+`
///   o `;`.
pub fn firmware_from_user_agent(vendor: Vendor, ua: &str) -> Option<String> {
    let after = |tokens: &[&str], is_marker: &dyn Fn(&str) -> bool| -> Option<String> {
        let at = tokens.iter().position(|t| is_marker(t))?;
        tokens.get(at + 1).map(|t| t.to_string())
    };
    let tokens: Vec<&str> = ua.split_whitespace().collect();
    let found = match vendor {
        Vendor::Yealink => after(&tokens, &|t| {
            t.len() > 4 && t.get(..4).is_some_and(|h| h.eq_ignore_ascii_case("SIP-"))
        }),
        Vendor::Snom => {
            let is_snom =
                |t: &str| t.len() > 4 && t.get(..4).is_some_and(|h| h.eq_ignore_ascii_case("snom"));
            after(&tokens, &|t| {
                is_snom(t)
                    && t.len() > 8
                    && t.get(t.len() - 4..)
                        .is_some_and(|tail| tail.eq_ignore_ascii_case("-SIP"))
            })
            .or_else(|| {
                tokens.iter().find_map(|t| {
                    let (head, version) = t.split_once('/')?;
                    is_snom(head).then(|| version.trim_end_matches(')').to_string())
                })
            })
        }
        Vendor::Grandstream => after(&tokens, &|t| t == "SW"),
        Vendor::Fanvil => tokens
            .first()
            .filter(|t| t.eq_ignore_ascii_case("Fanvil"))
            .and(tokens.get(2))
            .map(|t| t.to_string()),
        Vendor::Poly => ua.split_once("-UA/").map(|(_, rest)| {
            rest.split([' ', '_'])
                .next()
                .unwrap_or_default()
                .to_string()
        }),
        Vendor::Gigaset => {
            let starts = ua
                .get(..7)
                .is_some_and(|head| head.eq_ignore_ascii_case("Gigaset"));
            ua.split_once('/').filter(|_| starts).map(|(_, rest)| {
                rest.split(['+', ';'])
                    .next()
                    .unwrap_or_default()
                    .to_string()
            })
        }
    };
    found.filter(|version| validate_version(version).is_ok())
}

/// Stato del firmware sul telefono.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareStatus {
    Aggiornato,
    DaAggiornare,
    Sconosciuto,
}

crate::wire_name::wire_names!(FirmwareStatus {
    Aggiornato => "aggiornato",
    DaAggiornare => "da_aggiornare",
    Sconosciuto => "sconosciuto",
});

/// «aggiornato» con stringhe uguali, «da_aggiornare» se le due versioni sono
/// note e diverse, «sconosciuto» altrimenti.
pub fn firmware_status(desired: Option<&str>, current: Option<&str>) -> FirmwareStatus {
    match (desired, current) {
        (Some(desired), Some(current)) if desired == current => FirmwareStatus::Aggiornato,
        (Some(_), Some(_)) => FirmwareStatus::DaAggiornare,
        _ => FirmwareStatus::Sconosciuto,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provisioning::{Vendor, find_model};
    use mongodb::bson::DateTime;

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn entry(vendor: Vendor, models: &[&str], version: &str) -> FirmwareEntry {
        FirmwareEntry {
            sha256: format!("{}{}", version.len(), &SHA[1..]),
            short_id: SHA[..SHORT_ID_LEN].to_string(),
            vendor,
            models: models.iter().map(|m| m.to_string()).collect(),
            version: version.into(),
            file_name: "T54W-96.86.0.70.rom".into(),
            size: 1024,
            uploaded_at: DateTime::from_millis(0),
            uploaded_by: "admin".into(),
            note: None,
        }
    }

    #[test]
    fn served_name_and_url() {
        assert_eq!(
            served_name("0123456789abcdef", "T54W-96.86.0.70.rom"),
            "fw-0123456789abcdef-T54W-96.86.0.70.rom"
        );
        let token = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
        for public in ["https://pbx.example.it", "https://pbx.example.it/"] {
            assert_eq!(
                firmware_url(public, token, "0123456789abcdef", "grp2600fw.bin"),
                format!("https://pbx.example.it/_prov/{token}/fw-0123456789abcdef-grp2600fw.bin")
            );
        }
        // Il nome servito più lungo sta nei 64 caratteri dei nomi dei file.
        let longest = served_name(&"a".repeat(SHORT_ID_LEN), &"b".repeat(MAX_FILE_NAME));
        assert!(
            crate::provisioning::is_valid_file_name(&longest),
            "{longest}"
        );
    }

    #[test]
    fn clean_file_name_rules() {
        assert_eq!(
            clean_file_name("T54W-96.86.0.70.rom"),
            "T54W-96.86.0.70.rom"
        );
        assert_eq!(clean_file_name("firmware nuovo.bin"), "firmware_nuovo.bin");
        assert_eq!(clean_file_name("dir/sub\\fw.bin"), "dir_sub_fw.bin");
        assert_eq!(clean_file_name("versione-è€.rom"), "versione-__.rom");
        for name in ["../../etc/passwd", "fw..bin", "...", "a....b"] {
            let cleaned = clean_file_name(name);
            assert!(!cleaned.contains(".."), "{name} → {cleaned}");
            assert!(!cleaned.contains('/'), "{name} → {cleaned}");
        }
        let long = format!("{}.rom", "x".repeat(56));
        assert_eq!(long.chars().count(), 60);
        assert_eq!(clean_file_name(&long).chars().count(), MAX_FILE_NAME);
        assert_eq!(clean_file_name(&"è".repeat(60)).len(), MAX_FILE_NAME);
        assert_eq!(clean_file_name(""), "firmware");
        for name in ["T54W.rom", "a b c", "../x", "è", ""] {
            let served = served_name("0123456789abcdef", &clean_file_name(name));
            assert!(crate::provisioning::is_valid_file_name(&served), "{served}");
        }
    }

    #[test]
    fn version_rules() {
        for good in ["96.86.0.70", "1.0.13.21", "10.1.175.12", "V2_48-beta", "a"] {
            assert!(validate_version(good).is_ok(), "{good}");
        }
        let forty = "9".repeat(40);
        assert!(validate_version(&forty).is_ok());
        for bad in ["", "1.0 beta", "1/2", "1+2", "è", &"9".repeat(41)] {
            let error = validate_version(bad).unwrap_err();
            assert_eq!(error.field, "version", "{bad}");
        }
    }

    #[test]
    fn entry_models_rules() {
        let ok = |v, m: &[&str]| {
            validate_entry_models(v, &m.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        };
        assert!(ok(Vendor::Yealink, &["T54W", "T57W"]).is_ok());
        assert!(ok(Vendor::Gigaset, &["N870"]).is_ok());
        assert!(ok(Vendor::Yealink, &[]).is_err());
        assert!(ok(Vendor::Yealink, &["T54W", "T54W"]).is_err());
        assert!(ok(Vendor::Yealink, &["D785"]).is_err());
        assert!(ok(Vendor::Yealink, &["T99X"]).is_err());
        // Fanvil non riceve firmware dal provisioning (Task 1, V6).
        assert!(ok(Vendor::Fanvil, &["X4U"]).is_err());
    }

    #[test]
    fn effective_firmware_order() {
        let t54w = find_model(Vendor::Yealink, "T54W").unwrap();
        let library = vec![
            entry(Vendor::Yealink, &["T54W", "T57W"], "96.86.0.70"),
            entry(Vendor::Yealink, &["T54W"], "96.86.0.80"),
            entry(Vendor::Yealink, &["T57W"], "96.86.0.90"),
            entry(Vendor::Snom, &["D785"], "96.86.0.70"),
        ];
        let tenant = FirmwareChoice::Version {
            version: "96.86.0.80".into(),
        };

        // `off` batte tutto, anche il predefinito.
        let (found, source, warning) = effective_firmware(
            t54w,
            Some(&FirmwareChoice::Off),
            Some("96.86.0.70"),
            &library,
        );
        assert!(found.is_none());
        assert_eq!(source, FirmwareSource::Off);
        assert_eq!(warning, None);

        // Versione del tenant prima del predefinito.
        let (found, source, warning) =
            effective_firmware(t54w, Some(&tenant), Some("96.86.0.70"), &library);
        assert_eq!(found.map(|e| e.version.as_str()), Some("96.86.0.80"));
        assert_eq!(source, FirmwareSource::Tenant);
        assert_eq!(warning, None);

        // Nessuna scelta: il predefinito di piattaforma.
        let (found, source, warning) = effective_firmware(t54w, None, Some("96.86.0.70"), &library);
        let found = found.unwrap();
        assert_eq!(found.version, "96.86.0.70");
        assert_eq!(found.vendor, Vendor::Yealink);
        assert_eq!(source, FirmwareSource::Platform);
        assert_eq!(warning, None);

        // Nessuna scelta e nessun predefinito.
        let (found, source, warning) = effective_firmware(t54w, None, None, &library);
        assert!(found.is_none());
        assert_eq!(source, FirmwareSource::None);
        assert_eq!(warning, None);

        // Versione assente dalla libreria: nessun firmware e avviso.
        let missing = FirmwareChoice::Version {
            version: "1.2.3".into(),
        };
        let (found, source, warning) = effective_firmware(t54w, Some(&missing), None, &library);
        assert!(found.is_none());
        assert_eq!(source, FirmwareSource::Tenant);
        assert_eq!(
            warning,
            Some(FirmwareWarning::Missing {
                version: "1.2.3".into()
            })
        );
        let (_, source, warning) = effective_firmware(t54w, None, Some("1.2.3"), &library);
        assert_eq!(source, FirmwareSource::Platform);
        assert!(warning.is_some());

        // Modello non fra i `models` della voce: nessun firmware.
        let only_t57w = FirmwareChoice::Version {
            version: "96.86.0.90".into(),
        };
        let (found, _, warning) = effective_firmware(t54w, Some(&only_t57w), None, &library);
        assert!(found.is_none());
        assert!(warning.is_some());

        // Stessa versione di un altro produttore: mai.
        let d785 = find_model(Vendor::Snom, "D785").unwrap();
        let (found, _, _) = effective_firmware(d785, None, Some("96.86.0.70"), &library);
        assert_eq!(found.map(|e| e.vendor), Some(Vendor::Snom));

        // Fanvil: mai firmware dal provisioning, nemmeno forzato.
        let x4u = find_model(Vendor::Fanvil, "X4U").unwrap();
        let fanvil = vec![entry(Vendor::Fanvil, &["X4U"], "2.12.1")];
        let forced = FirmwareChoice::Version {
            version: "2.12.1".into(),
        };
        let (found, source, warning) =
            effective_firmware(x4u, Some(&forced), Some("2.12.1"), &fanvil);
        assert!(found.is_none());
        assert_eq!(source, FirmwareSource::None);
        assert_eq!(warning, None);
    }

    #[test]
    fn firmware_path_rejects_bad_hash() {
        let dir = std::path::Path::new("/var/lib/yggdrasil/firmware");
        assert_eq!(
            firmware_path(dir, SHA),
            Some(dir.join(format!("{SHA}.bin")))
        );
        let upper = SHA.to_ascii_uppercase();
        for bad in [
            "",
            &SHA[..63],
            &format!("{SHA}0"),
            upper.as_str(),
            "../../../../etc/passwd",
            &format!("{}g", &SHA[..63]),
            &format!("{}/", &SHA[..63]),
        ] {
            assert_eq!(firmware_path(dir, bad), None, "{bad}");
        }
    }

    #[test]
    fn status_rules() {
        assert_eq!(
            firmware_status(Some("96.86.0.70"), Some("96.86.0.70")),
            FirmwareStatus::Aggiornato
        );
        assert_eq!(
            firmware_status(Some("96.86.0.80"), Some("96.86.0.70")),
            FirmwareStatus::DaAggiornare
        );
        assert_eq!(
            firmware_status(Some("96.86.0.80"), None),
            FirmwareStatus::Sconosciuto
        );
        assert_eq!(
            firmware_status(None, Some("96.86.0.70")),
            FirmwareStatus::Sconosciuto
        );
        assert_eq!(firmware_status(None, None), FirmwareStatus::Sconosciuto);
        assert_eq!(
            serde_json::to_value(FirmwareStatus::DaAggiornare).unwrap(),
            "da_aggiornare"
        );
    }

    #[test]
    fn serde_shapes() {
        let off: FirmwareChoice = serde_json::from_str(r#"{"type":"off"}"#).unwrap();
        assert_eq!(off, FirmwareChoice::Off);
        let version: FirmwareChoice =
            serde_json::from_str(r#"{"type":"version","version":"96.86.0.70"}"#).unwrap();
        assert_eq!(
            version,
            FirmwareChoice::Version {
                version: "96.86.0.70".into()
            }
        );
        assert!(serde_json::from_str::<FirmwareChoice>(r#"{"type":"platform"}"#).is_err());
        assert_eq!(serde_json::to_value(FirmwareSource::None).unwrap(), "none");
        assert_eq!(
            serde_json::to_value(FirmwareWarning::Missing {
                version: "1.2".into()
            })
            .unwrap(),
            serde_json::json!({"type": "firmware_mancante", "version": "1.2"})
        );
        let stored = entry(Vendor::Yealink, &["T54W"], "96.86.0.70");
        let document = mongodb::bson::to_document(&stored).unwrap();
        assert!(document.contains_key("_id") && !document.contains_key("sha256"));
        let back: FirmwareEntry = mongodb::bson::from_document(document).unwrap();
        assert_eq!(back, stored);
    }

    #[test]
    fn user_agent_versions_and_status() {
        let current = firmware_from_user_agent(
            Vendor::Yealink,
            "Yealink SIP-T54W 96.85.0.5 80:5e:c0:aa:16:01",
        );
        assert_eq!(current.as_deref(), Some("96.85.0.5"));
        assert_eq!(
            firmware_status(Some("96.86.0.70"), current.as_deref()),
            FirmwareStatus::DaAggiornare
        );
        assert_eq!(
            firmware_from_user_agent(Vendor::Snom, "snomD785/10.1.73.16").as_deref(),
            Some("10.1.73.16")
        );
        // Gigaset: numerazione diversa da quella della libreria, mai «aggiornato».
        let gigaset = firmware_from_user_agent(
            Vendor::Gigaset,
            "Gigaset N870 IP PRO/83.V2.48.0+build.a546b91;7C2F80E0D605",
        );
        assert_eq!(
            firmware_status(Some("2.48.0"), gigaset.as_deref()),
            FirmwareStatus::DaAggiornare
        );
        assert_eq!(firmware_from_user_agent(Vendor::Yealink, ""), None);
    }

    #[test]
    fn firmware_ref_debug_hides_token() {
        let token = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
        let reference = FirmwareRef {
            short_id: "0123456789abcdef".into(),
            sha256: SHA.into(),
            version: "96.86.0.70".into(),
            file_name: "T54W.rom".into(),
            url: firmware_url(
                "https://pbx.example.it",
                token,
                "0123456789abcdef",
                "T54W.rom",
            ),
        };
        let model_firmware = ModelFirmware {
            model: find_model(Vendor::Yealink, "T54W").unwrap(),
            firmware: reference.clone(),
        };
        for text in [
            format!("{reference:?}"),
            format!("{reference:#?}"),
            format!("{model_firmware:?}"),
            format!("{model_firmware:#?}"),
        ] {
            assert!(!text.contains(token), "{text}");
            assert!(
                text.contains("/_prov/***/fw-0123456789abcdef-T54W.rom"),
                "{text}"
            );
            assert!(text.contains("96.86.0.70"), "{text}");
        }
    }
}
