//! Tasti programmabili: tipi salvati, validazione al salvataggio e
//! risoluzione pura nelle tre azioni dei generatori (spec §7.3 e §8.1).

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::catalog::{DeviceKind, ModelInfo, Vendor};
use crate::config_gen::DND_TOGGLE_CODE;

/// Lunghezza massima di un'etichetta, in caratteri.
pub const MAX_LABEL: usize = 20;

/// Codici di servizio del PBX richiamabili da un tasto.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceCode {
    HotdeskLogin,
    HotdeskLogout,
    QueueToggle,
    QueuePause,
    Voicemail,
    /// Non disturbare (Fase 4, pezzo 6): BLF su `*76{linea 1}`, con la spia.
    Dnd,
}

crate::wire_name::wire_names!(ServiceCode {
    HotdeskLogin => "hotdesk_login",
    HotdeskLogout => "hotdesk_logout",
    QueueToggle => "queue_toggle",
    QueuePause => "queue_pause",
    Voicemail => "voicemail",
    Dnd => "dnd",
});

impl ServiceCode {
    /// Numero da comporre.
    pub fn code(self) -> &'static str {
        match self {
            ServiceCode::HotdeskLogin => "*11",
            ServiceCode::HotdeskLogout => "*12",
            ServiceCode::QueueToggle => "*45",
            ServiceCode::QueuePause => "*46",
            ServiceCode::Voicemail => "*97",
            ServiceCode::Dnd => DND_TOGGLE_CODE,
        }
    }

    pub fn default_label(self) -> &'static str {
        match self {
            ServiceCode::HotdeskLogin => "Accedi postazione",
            ServiceCode::HotdeskLogout => "Esci postazione",
            ServiceCode::QueueToggle => "Code",
            ServiceCode::QueuePause => "Pausa code",
            ServiceCode::Voicemail => "Segreteria",
            ServiceCode::Dnd => "Non disturbare",
        }
    }

    fn is_queue(self) -> bool {
        matches!(self, ServiceCode::QueueToggle | ServiceCode::QueuePause)
    }
}

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KeyKind {
    Line {
        line: u8,
    },
    Blf {
        extension: String,
    },
    Park {
        slot: u32,
    },
    SpeedDial {
        number: String,
    },
    Service {
        code: ServiceCode,
    },
    /// Apre la directory del telefono (pezzo 8).
    Directory,
}

/// Etichetta predefinita del tasto della directory.
pub const DIRECTORY_KEY_LABEL: &str = "Rubrica";

/// Tasto salvato: `module` 0 è il telefono, 1… i moduli di espansione;
/// `index` parte da 1.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub module: u8,
    pub index: u16,
    pub kind: KeyKind,
    #[serde(default)]
    pub label: Option<String>,
}

/// Dati del tenant che servono a validare e risolvere i tasti.
#[derive(Debug, Clone, Default)]
pub struct KeyContext {
    /// Numero → nome dell'interno.
    pub extensions: HashMap<String, String>,
    /// Slot di tutti i lotti di parcheggio.
    pub park_slots: HashSet<u32>,
    pub has_queues: bool,
    /// Directory per i telefoni accesa nel tenant (pezzo 8).
    pub directory: bool,
    /// Numero (interno o postazione) sulla linea 1 del telefono, per il
    /// tasto «Non disturbare»; `None` per i modelli del tenant e per un
    /// telefono senza account sulla linea 1.
    pub line_one: Option<String>,
}

/// Errore di validazione di un tasto, con la sua posizione.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyError {
    pub module: u8,
    pub index: u16,
    pub message: String,
}

/// Testo dell'utente dentro un messaggio: niente caratteri di controllo, al massimo 40 caratteri.
fn shown(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(40).collect()
}

fn valid_number(number: &str) -> bool {
    (1..=32).contains(&number.len())
        && number
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'*' | b'#' | b'+'))
}

/// Etichetta pulita: spazi ai lati tolti, vuota → `None`.
fn clean_label(label: Option<&str>) -> Result<Option<String>, String> {
    let Some(label) = label.map(str::trim).filter(|l| !l.is_empty()) else {
        return Ok(None);
    };
    if label.chars().any(char::is_control) {
        return Err("l'etichetta non può contenere caratteri di controllo".into());
    }
    if label.chars().count() > MAX_LABEL {
        return Err(format!(
            "etichetta troppo lunga (al massimo {MAX_LABEL} caratteri)"
        ));
    }
    Ok(Some(label.to_string()))
}

/// Moduli utilizzabili: al massimo quelli del modello.
fn usable_modules(model: &ModelInfo, modules: u8) -> u8 {
    model.expansion.map_or(0, |e| modules.min(e.max_modules))
}

/// Un tasto «linea» è ammesso nella posizione: sul telefono fino a
/// `line_keys`; sui moduli solo se il produttore ammette la linea ovunque.
fn line_allowed_at(model: &ModelInfo, module: u8, index: u16) -> bool {
    if module == 0 {
        index <= model.line_keys
    } else {
        model.line_keys == model.keys
    }
}

/// Posizione fuori dal telefono o dai moduli utilizzabili: il messaggio.
fn position_error(model: &ModelInfo, modules: u8, module: u8, index: u16) -> Option<String> {
    if module == 0 {
        if index == 0 || index > model.keys {
            return Some(format!(
                "il {} ha {} tasti: la posizione {index} non esiste",
                model.model, model.keys
            ));
        }
        return None;
    }
    let Some(expansion) = model.expansion.filter(|_| module <= modules) else {
        return Some(if modules == 0 {
            format!("il {} non ha moduli di espansione", model.model)
        } else {
            format!("il modulo {module} non esiste (al massimo {modules})")
        });
    };
    if index == 0 || index > expansion.keys {
        return Some(format!(
            "il modulo {} ha {} tasti: la posizione {index} non esiste",
            expansion.name, expansion.keys
        ));
    }
    None
}

/// Validazione al salvataggio (422 con tutti gli errori). `modules` sono i
/// moduli montati sul telefono, o `max_modules` per il modello del tenant.
/// Torna i tasti con le etichette pulite, ordinati per posizione.
pub fn validate_keys(
    model: &ModelInfo,
    modules: u8,
    keys: &[Key],
    ctx: &KeyContext,
) -> Result<Vec<Key>, Vec<KeyError>> {
    let modules = usable_modules(model, modules);
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        let mut fail = |message: String| {
            errors.push(KeyError {
                module: key.module,
                index: key.index,
                message,
            })
        };
        if model.kind == DeviceKind::DectBase {
            fail("una base DECT non ha tasti programmabili".into());
            continue;
        }
        if let Some(message) = position_error(model, modules, key.module, key.index) {
            fail(message);
            continue;
        }
        if !seen.insert((key.module, key.index)) {
            fail("due tasti nella stessa posizione".into());
            continue;
        }
        let kind_error = match &key.kind {
            KeyKind::Line { line } if *line == 0 || *line > model.lines => Some(format!(
                "la linea {line} non esiste sul {} ({} linee)",
                model.model, model.lines
            )),
            KeyKind::Line { .. } if !line_allowed_at(model, key.module, key.index) => {
                Some("linea non ammessa in questa posizione".into())
            }
            KeyKind::Blf { extension } if !ctx.extensions.contains_key(extension) => {
                Some(format!("l'interno {} non esiste", shown(extension)))
            }
            KeyKind::Park { slot } if !ctx.park_slots.contains(slot) => Some(format!(
                "lo slot {slot} non appartiene a nessun lotto di parcheggio"
            )),
            KeyKind::SpeedDial { number } if !valid_number(number) => Some(format!(
                "numero non valido: {} (solo cifre, *, # e +, da 1 a 32 caratteri)",
                shown(number)
            )),
            _ => None,
        };
        if let Some(message) = kind_error {
            fail(message);
            continue;
        }
        match clean_label(key.label.as_deref()) {
            Ok(label) => out.push(Key {
                label,
                ..key.clone()
            }),
            Err(message) => fail(message),
        }
    }
    if errors.is_empty() {
        out.sort_by_key(|k| (k.module, k.index));
        Ok(out)
    } else {
        Err(errors)
    }
}

/// Azione di un tasto per i generatori.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KeyAction {
    Line {
        line: u8,
    },
    /// Interni e slot di parcheggio (lo slot ha il suo `hint`).
    Blf {
        number: String,
    },
    /// Chiamate rapide e codici di servizio.
    SpeedDial {
        number: String,
    },
    /// Directory del telefono (pezzo 8).
    Directory,
}

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedKey {
    pub module: u8,
    pub index: u16,
    pub action: KeyAction,
    /// Etichetta da scrivere: quella del tasto o la predefinita, al massimo 20 caratteri.
    pub label: String,
}

/// Avviso della risoluzione: il tasto (tranne i codici di coda) non va nel file.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type")]
pub enum KeyWarning {
    #[serde(rename = "tasto_orfano")]
    Orphan {
        module: u8,
        index: u16,
        reason: String,
    },
    #[serde(rename = "linea_senza_interno")]
    LineWithoutExtension { index: u16, line: u8 },
    #[serde(rename = "modulo_non_montato")]
    ModuleNotMounted { module: u8 },
    #[serde(rename = "codice_coda_senza_code")]
    QueueCodeWithoutQueues { index: u16 },
}

fn capped(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_LABEL)
        .collect()
}

/// Tasti salvati → tasti per i generatori, ordinati per (`module`, `index`).
/// `lines` sono le linee configurate del telefono (con un interno). Gli
/// scarti (posizione o modulo inesistente, modulo non montato, interno o
/// slot spariti, linea non configurata) tornano come avvisi; i codici di
/// coda senza code restano, con un avviso. Funzione pura.
pub fn resolve_keys(
    model: &ModelInfo,
    modules: u8,
    keys: &[Key],
    lines: &[u8],
    ctx: &KeyContext,
) -> (Vec<ResolvedKey>, Vec<KeyWarning>) {
    let mounted = usable_modules(model, modules);
    let max_modules = model.expansion.map_or(0, |e| e.max_modules);
    let mut sorted: Vec<&Key> = keys.iter().collect();
    sorted.sort_by_key(|k| (k.module, k.index));
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    let mut not_mounted = BTreeSet::new();
    let mut seen = HashSet::new();
    for key in sorted {
        let orphan = |reason: &str| KeyWarning::Orphan {
            module: key.module,
            index: key.index,
            reason: reason.to_string(),
        };
        if key.module > mounted && key.module <= max_modules {
            not_mounted.insert(key.module);
            continue;
        }
        if model.kind == DeviceKind::DectBase
            || position_error(model, mounted, key.module, key.index).is_some()
        {
            warnings.push(orphan("posizione inesistente sul modello"));
            continue;
        }
        if !seen.insert((key.module, key.index)) {
            warnings.push(orphan("posizione già occupata da un altro tasto"));
            continue;
        }
        let (action, default_label) = match &key.kind {
            KeyKind::Line { line } => {
                if *line == 0 || *line > model.lines {
                    warnings.push(orphan("linea inesistente sul modello"));
                    continue;
                }
                if !line_allowed_at(model, key.module, key.index) {
                    warnings.push(orphan("linea non ammessa in questa posizione"));
                    continue;
                }
                if !lines.contains(line) {
                    warnings.push(KeyWarning::LineWithoutExtension {
                        index: key.index,
                        line: *line,
                    });
                    continue;
                }
                (KeyAction::Line { line: *line }, format!("Linea {line}"))
            }
            KeyKind::Blf { extension } => match ctx.extensions.get(extension) {
                Some(name) => (
                    KeyAction::Blf {
                        number: extension.clone(),
                    },
                    if name.trim().is_empty() {
                        extension.clone()
                    } else {
                        name.clone()
                    },
                ),
                None => {
                    warnings.push(orphan("interno cancellato"));
                    continue;
                }
            },
            KeyKind::Park { slot } => {
                if !ctx.park_slots.contains(slot) {
                    warnings.push(orphan("slot non più in un lotto di parcheggio"));
                    continue;
                }
                (
                    KeyAction::Blf {
                        number: slot.to_string(),
                    },
                    format!("Parcheggio {slot}"),
                )
            }
            KeyKind::SpeedDial { number } => {
                if !valid_number(number) {
                    warnings.push(orphan("numero non valido"));
                    continue;
                }
                (
                    KeyAction::SpeedDial {
                        number: number.clone(),
                    },
                    number.clone(),
                )
            }
            // Solo Yealink e Snom hanno un tasto della rubrica remota (Task 1,
            // vincoli 4, 9, 12, 13 e 16).
            KeyKind::Directory => {
                if !ctx.directory {
                    warnings.push(orphan("rubrica per i telefoni spenta"));
                    continue;
                }
                if !matches!(model.vendor, Vendor::Yealink | Vendor::Snom) {
                    warnings.push(orphan("tasto non disponibile su questo modello"));
                    continue;
                }
                (KeyAction::Directory, DIRECTORY_KEY_LABEL.to_string())
            }
            // Il BLF su `*76{n}` accende la spia con il non disturbare attivo
            // e lo inverte (spec §8.2).
            KeyKind::Service {
                code: ServiceCode::Dnd,
            } => match ctx.line_one.as_deref().filter(|n| !n.is_empty()) {
                Some(number) => (
                    KeyAction::Blf {
                        number: format!("{DND_TOGGLE_CODE}{number}"),
                    },
                    ServiceCode::Dnd.default_label().to_string(),
                ),
                None => {
                    warnings.push(orphan("nessun interno sulla linea 1"));
                    continue;
                }
            },
            KeyKind::Service { code } => {
                if code.is_queue() && !ctx.has_queues {
                    warnings.push(KeyWarning::QueueCodeWithoutQueues { index: key.index });
                }
                (
                    KeyAction::SpeedDial {
                        number: code.code().to_string(),
                    },
                    code.default_label().to_string(),
                )
            }
        };
        let label = key
            .label
            .as_deref()
            .map(capped)
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| capped(&default_label));
        out.push(ResolvedKey {
            module: key.module,
            index: key.index,
            action,
            label,
        });
    }
    warnings.extend(
        not_mounted
            .into_iter()
            .map(|module| KeyWarning::ModuleNotMounted { module }),
    );
    (out, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provisioning::{Vendor, find_model};

    fn t54w() -> &'static ModelInfo {
        find_model(Vendor::Yealink, "T54W").unwrap()
    }

    fn ctx() -> KeyContext {
        KeyContext {
            extensions: [
                ("101".to_string(), "Mario Rossi".to_string()),
                (
                    "102".to_string(),
                    "Un nome davvero molto lungo per un tasto".to_string(),
                ),
            ]
            .into_iter()
            .collect(),
            park_slots: [7161, 7162].into_iter().collect(),
            has_queues: false,
            directory: false,
            line_one: None,
        }
    }

    fn key(module: u8, index: u16, kind: KeyKind) -> Key {
        Key {
            module,
            index,
            kind,
            label: None,
        }
    }

    fn blf(n: &str) -> KeyKind {
        KeyKind::Blf {
            extension: n.into(),
        }
    }

    fn speed(n: &str) -> KeyKind {
        KeyKind::SpeedDial { number: n.into() }
    }

    fn errors(r: Result<Vec<Key>, Vec<KeyError>>) -> Vec<(u8, u16)> {
        r.unwrap_err().iter().map(|e| (e.module, e.index)).collect()
    }

    #[test]
    fn validate_rejects_out_of_range_and_duplicates() {
        let m = t54w();
        let ok = validate_keys(
            m,
            1,
            &[
                key(0, 1, KeyKind::Line { line: 1 }),
                key(0, 27, blf("101")),
                key(1, 60, speed("123")),
            ],
            &ctx(),
        )
        .unwrap();
        assert_eq!(ok.len(), 3);
        for (k, at) in [
            (key(0, 0, blf("101")), (0, 0)),
            (key(0, 28, blf("101")), (0, 28)),
            (key(1, 61, blf("101")), (1, 61)),
            (key(2, 1, blf("101")), (2, 1)),
            (key(0, 3, KeyKind::Line { line: 17 }), (0, 3)),
            (key(0, 3, KeyKind::Line { line: 0 }), (0, 3)),
        ] {
            assert_eq!(errors(validate_keys(m, 1, &[k], &ctx())), vec![at]);
        }
        let dup = validate_keys(
            m,
            0,
            &[key(0, 5, blf("101")), key(0, 5, speed("1"))],
            &ctx(),
        );
        assert_eq!(errors(dup), vec![(0, 5)]);
        // Senza espansione nel modello nessun modulo vale.
        let t31 = find_model(Vendor::Yealink, "T31G").unwrap();
        assert_eq!(
            errors(validate_keys(t31, 1, &[key(1, 1, blf("101"))], &ctx())),
            vec![(1, 1)]
        );
        // Grandstream: la linea solo sui VPK fissi (vincolo 3 del Task 1).
        let grp = find_model(Vendor::Grandstream, "GRP2614").unwrap();
        assert!(validate_keys(grp, 0, &[key(0, 4, KeyKind::Line { line: 2 })], &ctx()).is_ok());
        let e = validate_keys(grp, 0, &[key(0, 5, KeyKind::Line { line: 2 })], &ctx()).unwrap_err();
        assert_eq!(e[0].message, "linea non ammessa in questa posizione");
        let gxp = find_model(Vendor::Grandstream, "GXP2170").unwrap();
        assert!(validate_keys(gxp, 1, &[key(1, 1, KeyKind::Line { line: 1 })], &ctx()).is_err());
        assert!(validate_keys(gxp, 1, &[key(1, 1, blf("101"))], &ctx()).is_ok());
    }

    #[test]
    fn validate_checks_extensions_slots_and_numbers() {
        let m = t54w();
        let c = ctx();
        assert_eq!(
            errors(validate_keys(m, 0, &[key(0, 1, blf("999"))], &c)),
            vec![(0, 1)]
        );
        assert_eq!(
            errors(validate_keys(
                m,
                0,
                &[key(0, 1, KeyKind::Park { slot: 7170 })],
                &c
            )),
            vec![(0, 1)]
        );
        assert!(validate_keys(m, 0, &[key(0, 1, KeyKind::Park { slot: 7161 })], &c).is_ok());
        for bad in ["06-123", "", "12 3", "abc", &"1".repeat(33)] {
            assert!(
                validate_keys(m, 0, &[key(0, 1, speed(bad))], &c).is_err(),
                "{bad}"
            );
        }
        for good in ["+390612345678", "*97", "#1", &"1".repeat(32)] {
            assert!(
                validate_keys(m, 0, &[key(0, 1, speed(good))], &c).is_ok(),
                "{good}"
            );
        }
        // I codici di coda si accettano anche senza code.
        let q = key(
            0,
            2,
            KeyKind::Service {
                code: ServiceCode::QueueToggle,
            },
        );
        assert!(validate_keys(m, 0, &[q], &c).is_ok());
        // Tutti gli errori, non solo il primo, e il testo non riporta caratteri di controllo.
        let e =
            validate_keys(m, 0, &[key(0, 1, blf("9\n9")), key(0, 2, blf("998"))], &c).unwrap_err();
        assert_eq!(e.len(), 2);
        assert!(!e[0].message.contains('\n'), "{}", e[0].message);
    }

    #[test]
    fn labels_are_cleaned_and_capped_at_20() {
        let m = t54w();
        let with = |label: &str| Key {
            label: Some(label.into()),
            ..key(0, 1, speed("123"))
        };
        let ok = validate_keys(m, 0, &[with("  Centralino  ")], &ctx()).unwrap();
        assert_eq!(ok[0].label.as_deref(), Some("Centralino"));
        let ok = validate_keys(m, 0, &[with("   ")], &ctx()).unwrap();
        assert_eq!(ok[0].label, None);
        assert!(validate_keys(m, 0, &[with(&"è".repeat(20))], &ctx()).is_ok());
        assert!(validate_keys(m, 0, &[with(&"è".repeat(21))], &ctx()).is_err());
        assert!(validate_keys(m, 0, &[with("a\nb")], &ctx()).is_err());
        assert!(validate_keys(m, 0, &[with("a\u{7}b")], &ctx()).is_err());
    }

    #[test]
    fn dect_base_has_no_keys() {
        let w70 = find_model(Vendor::Yealink, "W70B").unwrap();
        assert!(validate_keys(w70, 0, &[], &ctx()).is_ok());
        assert!(validate_keys(w70, 0, &[key(0, 1, blf("101"))], &ctx()).is_err());
        let (keys, _) = resolve_keys(w70, 0, &[key(0, 1, blf("101"))], &[1], &ctx());
        assert!(keys.is_empty());
    }

    #[test]
    fn template_validation_uses_max_modules() {
        let m = t54w();
        let max = m.expansion.unwrap().max_modules;
        assert!(validate_keys(m, max, &[key(3, 60, blf("101"))], &ctx()).is_ok());
        assert!(validate_keys(m, max, &[key(4, 1, blf("101"))], &ctx()).is_err());
        // Più moduli di quelli del modello: valgono comunque solo quelli del modello.
        assert!(validate_keys(m, 9, &[key(4, 1, blf("101"))], &ctx()).is_err());
    }

    #[test]
    fn key_kind_directory_serde() {
        let kind = KeyKind::Directory;
        assert_eq!(
            serde_json::to_string(&kind).unwrap(),
            r#"{"type":"directory"}"#
        );
        assert_eq!(
            serde_json::from_str::<KeyKind>(r#"{"type":"directory"}"#).unwrap(),
            kind
        );
        assert_eq!(
            mongodb::bson::to_bson(&kind).unwrap(),
            mongodb::bson::Bson::Document(mongodb::bson::doc! { "type": "directory" })
        );
        assert_eq!(
            serde_json::to_string(&KeyAction::Directory).unwrap(),
            r#"{"type":"directory"}"#
        );
        assert_eq!(DIRECTORY_KEY_LABEL, "Rubrica");
        // Nessun campo da validare: il tasto si salva.
        let saved = validate_keys(t54w(), 0, &[key(0, 3, KeyKind::Directory)], &ctx()).unwrap();
        assert_eq!(saved, vec![key(0, 3, KeyKind::Directory)]);
        // Con la directory spenta il tasto resta orfano.
        let (keys, warnings) =
            resolve_keys(t54w(), 0, &[key(0, 3, KeyKind::Directory)], &[1], &ctx());
        assert!(keys.is_empty());
        assert_eq!(
            warnings,
            vec![KeyWarning::Orphan {
                module: 0,
                index: 3,
                reason: "rubrica per i telefoni spenta".into(),
            }]
        );
    }

    #[test]
    fn directory_key_orphan_when_off_or_poly() {
        use crate::provisioning::{Vendor, find_model};
        let on = KeyContext {
            directory: true,
            ..ctx()
        };
        let keys = [key(0, 2, KeyKind::Directory)];
        // Accesa: Yealink e Snom hanno il tasto, con l'etichetta predefinita.
        for (vendor, name) in [(Vendor::Yealink, "T54W"), (Vendor::Snom, "D785")] {
            let model = find_model(vendor, name).unwrap();
            let (resolved, warnings) = resolve_keys(model, 0, &keys, &[1], &on);
            assert!(warnings.is_empty(), "{name}: {warnings:?}");
            assert_eq!(
                resolved,
                vec![ResolvedKey {
                    module: 0,
                    index: 2,
                    action: KeyAction::Directory,
                    label: DIRECTORY_KEY_LABEL.into(),
                }],
                "{name}"
            );
        }
        // Etichetta propria.
        let labelled = [Key {
            label: Some("Contatti".into()),
            ..key(0, 2, KeyKind::Directory)
        }];
        let (resolved, _) = resolve_keys(t54w(), 0, &labelled, &[1], &on);
        assert_eq!(resolved[0].label, "Contatti");
        // Grandstream, Fanvil, Poly: nessun tasto documentato.
        for (vendor, name) in [
            (Vendor::Grandstream, "GRP2614"),
            (Vendor::Fanvil, "X4U"),
            (Vendor::Poly, "VVX450"),
        ] {
            let model = find_model(vendor, name).unwrap();
            let (resolved, warnings) = resolve_keys(model, 0, &keys, &[1], &on);
            assert!(resolved.is_empty(), "{name}");
            assert_eq!(
                warnings,
                vec![KeyWarning::Orphan {
                    module: 0,
                    index: 2,
                    reason: "tasto non disponibile su questo modello".into(),
                }],
                "{name}"
            );
        }
        // Spenta: orfano su ogni produttore, con il suo motivo.
        for (vendor, name) in [(Vendor::Yealink, "T54W"), (Vendor::Poly, "VVX450")] {
            let model = find_model(vendor, name).unwrap();
            let (_, warnings) = resolve_keys(model, 0, &keys, &[1], &ctx());
            assert_eq!(
                warnings,
                vec![KeyWarning::Orphan {
                    module: 0,
                    index: 2,
                    reason: "rubrica per i telefoni spenta".into(),
                }],
                "{name}"
            );
        }
        // DECT: posizione inesistente, come ogni tasto.
        let w70b = find_model(Vendor::Yealink, "W70B").unwrap();
        let (_, warnings) = resolve_keys(w70b, 0, &keys, &[1], &on);
        assert!(
            matches!(&warnings[..], [KeyWarning::Orphan { reason, .. }] if reason == "posizione inesistente sul modello")
        );
    }

    #[test]
    fn resolve_skips_orphans_with_warnings() {
        let m = t54w();
        let keys = [
            key(2, 1, blf("101")),
            key(
                0,
                5,
                KeyKind::Service {
                    code: ServiceCode::QueuePause,
                },
            ),
            key(0, 4, KeyKind::Line { line: 3 }),
            key(0, 3, KeyKind::Park { slot: 7170 }),
            key(0, 2, blf("555")),
            key(0, 1, KeyKind::Line { line: 1 }),
            key(2, 2, blf("101")),
        ];
        let (resolved, warnings) = resolve_keys(m, 1, &keys, &[1, 2], &ctx());
        let at: Vec<(u8, u16)> = resolved.iter().map(|k| (k.module, k.index)).collect();
        assert_eq!(at, vec![(0, 1), (0, 5)]);
        assert_eq!(
            resolved[1].action,
            KeyAction::SpeedDial {
                number: "*46".into()
            }
        );
        assert!(warnings.contains(&KeyWarning::QueueCodeWithoutQueues { index: 5 }));
        assert!(warnings.contains(&KeyWarning::LineWithoutExtension { index: 4, line: 3 }));
        assert!(warnings.contains(&KeyWarning::ModuleNotMounted { module: 2 }));
        // Un solo avviso per modulo.
        assert_eq!(
            warnings
                .iter()
                .filter(|w| matches!(w, KeyWarning::ModuleNotMounted { .. }))
                .count(),
            1
        );
        assert!(warnings.iter().any(|w| matches!(
            w,
            KeyWarning::Orphan {
                module: 0,
                index: 2,
                ..
            }
        )));
        assert!(warnings.iter().any(|w| matches!(
            w,
            KeyWarning::Orphan {
                module: 0,
                index: 3,
                ..
            }
        )));
        let mut with_queues = ctx();
        with_queues.has_queues = true;
        let (_, warnings) = resolve_keys(m, 1, &keys, &[1, 2], &with_queues);
        assert!(!warnings.contains(&KeyWarning::QueueCodeWithoutQueues { index: 5 }));
        let json = serde_json::to_value(KeyWarning::ModuleNotMounted { module: 2 }).unwrap();
        assert_eq!(json["type"], "modulo_non_montato");
        let json =
            serde_json::to_value(KeyWarning::LineWithoutExtension { index: 4, line: 3 }).unwrap();
        assert_eq!(json["type"], "linea_senza_interno");
    }

    #[test]
    fn resolve_maps_park_to_blf_and_service_to_speed_dial() {
        let m = t54w();
        let keys = [
            key(0, 1, KeyKind::Park { slot: 7161 }),
            key(
                0,
                2,
                KeyKind::Service {
                    code: ServiceCode::Voicemail,
                },
            ),
            key(0, 3, blf("102")),
            Key {
                label: Some("Capo".into()),
                ..key(0, 4, blf("101"))
            },
            key(0, 5, speed("+390612345678901234567")),
            key(0, 6, KeyKind::Line { line: 2 }),
        ];
        let (r, w) = resolve_keys(m, 0, &keys, &[1, 2], &ctx());
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(
            r[0].action,
            KeyAction::Blf {
                number: "7161".into()
            }
        );
        assert_eq!(r[0].label, "Parcheggio 7161");
        assert_eq!(
            r[1].action,
            KeyAction::SpeedDial {
                number: "*97".into()
            }
        );
        assert_eq!(r[1].label, "Segreteria");
        assert_eq!(
            r[2].action,
            KeyAction::Blf {
                number: "102".into()
            }
        );
        assert_eq!(r[2].label, "Un nome davvero molt");
        assert_eq!(r[3].label, "Capo");
        assert_eq!(r[4].label.chars().count(), 20);
        assert_eq!(r[5].action, KeyAction::Line { line: 2 });
        assert_eq!(r[5].label, "Linea 2");
    }

    #[test]
    fn default_labels() {
        for (code, digits, label) in [
            (ServiceCode::HotdeskLogin, "*11", "Accedi postazione"),
            (ServiceCode::HotdeskLogout, "*12", "Esci postazione"),
            (ServiceCode::QueueToggle, "*45", "Code"),
            (ServiceCode::QueuePause, "*46", "Pausa code"),
            (ServiceCode::Voicemail, "*97", "Segreteria"),
        ] {
            assert_eq!(code.code(), digits);
            assert_eq!(code.default_label(), label);
        }
        let k: Key = serde_json::from_str(
            r#"{"module":0,"index":3,"kind":{"type":"service","code":"hotdesk_login"}}"#,
        )
        .unwrap();
        assert_eq!(k.label, None);
        assert_eq!(
            k.kind,
            KeyKind::Service {
                code: ServiceCode::HotdeskLogin
            }
        );
        let json = serde_json::to_value(key(0, 1, speed("1"))).unwrap();
        assert_eq!(json["kind"]["type"], "speed_dial");
    }

    fn dnd() -> KeyKind {
        KeyKind::Service {
            code: ServiceCode::Dnd,
        }
    }

    fn on_line_one(number: &str) -> KeyContext {
        KeyContext {
            line_one: Some(number.into()),
            ..ctx()
        }
    }

    #[test]
    fn dnd_key_resolves_to_blf_on_line_one() {
        assert_eq!(ServiceCode::Dnd.code(), crate::config_gen::DND_TOGGLE_CODE);
        assert_eq!(ServiceCode::Dnd.default_label(), "Non disturbare");
        let k: Key = serde_json::from_str(
            r#"{"module":0,"index":3,"kind":{"type":"service","code":"dnd"}}"#,
        )
        .unwrap();
        assert_eq!(k.kind, dnd());
        // Interno e postazione: lo stesso tasto, sul numero della linea 1.
        for (number, blf) in [("101", "*76101"), ("190", "*76190")] {
            let (r, w) = resolve_keys(t54w(), 0, &[key(0, 3, dnd())], &[1], &on_line_one(number));
            assert!(w.is_empty(), "{w:?}");
            assert_eq!(
                r,
                vec![ResolvedKey {
                    module: 0,
                    index: 3,
                    action: KeyAction::Blf { number: blf.into() },
                    label: "Non disturbare".into(),
                }]
            );
        }
        // Il tasto si salva sempre: la linea 1 conta solo nella risoluzione.
        assert!(validate_keys(t54w(), 0, &[key(0, 3, dnd())], &ctx()).is_ok());
        // Etichetta propria.
        let labelled = Key {
            label: Some("DND".into()),
            ..key(0, 3, dnd())
        };
        let (r, _) = resolve_keys(t54w(), 0, &[labelled], &[1], &on_line_one("101"));
        assert_eq!(r[0].label, "DND");
    }

    #[test]
    fn dnd_key_orphan_without_line() {
        for c in [ctx(), on_line_one("")] {
            let (r, w) = resolve_keys(t54w(), 0, &[key(0, 3, dnd())], &[], &c);
            assert!(r.is_empty());
            assert_eq!(
                w,
                vec![KeyWarning::Orphan {
                    module: 0,
                    index: 3,
                    reason: "nessun interno sulla linea 1".into(),
                }]
            );
        }
    }

    #[test]
    fn dnd_key_not_on_dect() {
        let base = find_model(Vendor::Gigaset, "N870").unwrap();
        assert!(validate_keys(base, 0, &[key(0, 1, dnd())], &ctx()).is_err());
        let (r, w) = resolve_keys(base, 0, &[key(0, 1, dnd())], &[1], &on_line_one("101"));
        assert!(r.is_empty());
        assert!(
            matches!(&w[..], [KeyWarning::Orphan { reason, .. }] if reason == "posizione inesistente sul modello"),
            "{w:?}"
        );
    }

    #[test]
    fn dnd_key_label_fits() {
        let label = ServiceCode::Dnd.default_label();
        assert!(label.chars().count() <= MAX_LABEL);
        assert_eq!(capped(label), label);
    }
}
