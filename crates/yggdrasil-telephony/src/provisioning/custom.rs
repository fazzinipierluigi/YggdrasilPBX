//! File personalizzati dei telefoni: modi, formati, richiesta di rendering
//! per il processo figlio, variabili, controllo dell'uscita e pulizia dei
//! messaggi d'errore (spec §8). Il motore è `minijinja` in una sandbox
//! (Task 1, V1-V2); il server lo chiama sempre nel processo figlio
//! `yggdrasil render-template`.

use std::fmt;
use std::io;

use minijinja::syntax::SyntaxConfig;
use minijinja::value::{Serde, Value, ValueKind};
use minijinja::{AutoEscape, Environment, ErrorKind, UndefinedBehavior};
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::catalog::{ModelInfo, Transport, Vendor};
use super::directory::DirectoryList;
use super::firmware::{FirmwareRef, served_name};
use super::keys::{KeyAction, ResolvedKey};
use super::model::{Account, LineAccount, PhoneProfile};

/// Sorgente al massimo 64 KiB.
pub const MAX_SOURCE: usize = 64 * 1024;
/// Uscita al massimo 1 MiB.
pub const MAX_OUTPUT: usize = 1024 * 1024;
/// `fuel` del motore (Task 1, V2: un template realistico ne usa l'8,3%).
pub const FUEL: u64 = 150_000;
/// Limite di ricorsione del motore.
pub const RECURSION: usize = 16;

/// `extra` = «Aggiunte», `replace` = «File intero».
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateMode {
    Extra,
    Replace,
}

crate::wire_name::wire_names!(TemplateMode {
    Extra => "extra",
    Replace => "replace",
});

/// Il file personalizzato del modello come lo mostra il dettaglio del
/// telefono.
impl From<TemplateMode> for yggdrasil_wire::phones::FileTemplateKind {
    fn from(mode: TemplateMode) -> Self {
        match mode {
            TemplateMode::Extra => Self::Extra,
            TemplateMode::Replace => Self::Replace,
        }
    }
}

/// Formato del file, dal produttore: escape e controllo dell'uscita.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileFormat {
    Cfg,
    Xml,
}

/// `Cfg` per Yealink, `Xml` per gli altri.
pub fn format_of(vendor: Vendor) -> FileFormat {
    match vendor {
        Vendor::Yealink => FileFormat::Cfg,
        Vendor::Snom | Vendor::Grandstream | Vendor::Fanvil | Vendor::Poly | Vendor::Gigaset => {
            FileFormat::Xml
        }
    }
}

/// Errore del template: riga (se nota) e messaggio, mai con i valori delle
/// variabili dopo [`redact`].
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateError {
    pub line: Option<u32>,
    pub message: String,
}

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "riga {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for TemplateError {}

fn template_error(message: &str) -> TemplateError {
    TemplateError {
        line: None,
        message: message.to_string(),
    }
}

fn error_at(line: u32, message: impl Into<String>) -> TemplateError {
    TemplateError {
        line: Some(line),
        message: message.into(),
    }
}

/// Messaggio per `fuel` esaurito, memoria o CPU del processo figlio,
/// scadenza e ogni uscita anomala del figlio (spec §8.2).
pub const LIMITS_MESSAGE: &str = "Il template ha superato i limiti di tempo o di memoria";

/// Ingresso del processo figlio `yggdrasil render-template` (JSON su stdin).
#[derive(Clone, Serialize, Deserialize)]
pub struct RenderRequest {
    pub format: FileFormat,
    pub mode: TemplateMode,
    pub source: String,
    pub vars: serde_json::Value,
    /// File generato da YggdrasilPBX (variabile `generated`).
    pub generated: String,
}

// Sorgente, variabili e file generato portano password e token: nei log
// solo formato, modo e lunghezze.
impl fmt::Debug for RenderRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderRequest")
            .field("format", &self.format)
            .field("mode", &self.mode)
            .field("source_len", &self.source.len())
            .field("generated_len", &self.generated.len())
            .finish_non_exhaustive()
    }
}

/// Sorgente al massimo [`MAX_SOURCE`] byte, senza `\0` (spec §8.6, punto 1;
/// l'UTF-8 lo garantisce `&str`).
pub fn check_source(source: &str) -> Result<(), TemplateError> {
    if source.len() > MAX_SOURCE {
        return Err(template_error(&format!(
            "il template supera {} KiB",
            MAX_SOURCE / 1024
        )));
    }
    if let Some(at) = source.find('\0') {
        return Err(error_at(
            line_of(source, at),
            "il template contiene un carattere nullo",
        ));
    }
    if let Some(at) = autoescape_tag(source) {
        return Err(error_at(
            line_of(source, at),
            "il blocco {% autoescape %} non è ammesso: l'escape lo decide il formato del file",
        ));
    }
    Ok(())
}

/// Posizione del primo `{% autoescape` / `{% endautoescape` (con `-`/`+` e
/// spazi): dentro il blocco `|e` e i filtri che rispettano l'escape usano
/// l'HTML e il risultato, già «sicuro», salterebbe l'escape del formato.
fn autoescape_tag(source: &str) -> Option<usize> {
    source.match_indices("{%").find_map(|(at, _)| {
        let rest = source[at + 2..].trim_start_matches(['-', '+']).trim_start();
        let word = rest.strip_prefix("end").unwrap_or(rest);
        word.starts_with("autoescape").then_some(at)
    })
}

/// Riga (da 1) del byte `at` di `text`.
fn line_of(text: &str, at: usize) -> u32 {
    let at = at.min(text.len());
    let newlines = text.as_bytes()[..at]
        .iter()
        .filter(|b| **b == b'\n')
        .count();
    u32::try_from(newlines + 1).unwrap_or(u32::MAX)
}

/// Escape di un valore non sicuro (spec §8.4).
fn escape(format: FileFormat, text: &str) -> String {
    match format {
        // Via `\r`, `\n` e gli altri caratteri di controllo, senza tagliare:
        // `firmware.url` e `provisioning.url` passano interi (Ruling del Task 3).
        FileFormat::Cfg => text.chars().filter(|c| !c.is_control()).collect(),
        FileFormat::Xml => super::xml_text(text),
    }
}

/// Nome dell'escape automatico del motore: quello del formato del file.
const FORMAT_ESCAPE: &str = "yggdrasil";

/// Ambiente nuovo per ogni rendering (Task 1, V1): nessun caricatore (un
/// `include` non ha dove leggere, e senza `multi_template` non si analizza),
/// `debug()` tolta, variabili non definite come errore, `fuel` e ricorsione
/// limitati, formatter con l'escape del formato, `\n` finale tenuto (un
/// file di configurazione finisce con un a capo).
fn environment(format: FileFormat) -> Result<Environment<'static>, TemplateError> {
    let mut env = Environment::new();
    let syntax = SyntaxConfig::builder()
        .keep_trailing_newline(true)
        .build()
        .map_err(|_| template_error("configurazione del motore non valida"))?;
    env.set_syntax(syntax);
    env.remove_global("debug");
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.set_recursion_limit(RECURSION);
    env.set_fuel(Some(FUEL));
    // Escape automatico «del formato»: `|e`/`|escape`, `{% filter e %}`,
    // `replace`, `join` e `format` con operandi sicuri passano dal formatter
    // qui sotto invece che dall'escape HTML (che non toglie gli a capo).
    // Così solo `|safe` e `generated` saltano l'escape (spec §8.4).
    env.set_auto_escape_callback(|_| AutoEscape::Custom(FORMAT_ESCAPE.into()));
    env.set_formatter(move |out, state, value| {
        // Fuori dall'escape del formato (un blocco `autoescape` sfuggito al
        // controllo della sorgente): nessuna uscita.
        if !matches!(state.auto_escape(), AutoEscape::Custom(name) if name.as_ref() == FORMAT_ESCAPE) {
            return Err(minijinja::Error::new(
                ErrorKind::InvalidOperation,
                "escape diverso da quello del formato del file",
            ));
        }
        // `generated` e `|safe`: così come sono.
        if value.is_safe() {
            out.write_str(value.as_str().unwrap_or_default())?;
            return Ok(());
        }
        if value.is_none() || value.is_undefined() {
            return Ok(());
        }
        // Il `Display` di un booleano scrive `True`/`False` (Task 1, V1).
        let text = match value.kind() {
            ValueKind::Bool => value.is_true().to_string(),
            _ => value.to_string(),
        };
        out.write_str(&escape(format, &text))?;
        Ok(())
    });
    Ok(env)
}

/// `Write` che rifiuta oltre [`MAX_OUTPUT`] byte: il motore si ferma con
/// `ErrorKind::WriteFailure` (Task 1, V2).
struct CappedWriter {
    buf: Vec<u8>,
}

impl io::Write for CappedWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.buf.len() + data.len() > MAX_OUTPUT {
            return Err(io::Error::other("file troppo grande"));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn kind_label(kind: ErrorKind) -> String {
    match kind {
        ErrorKind::SyntaxError => "errore di sintassi".into(),
        ErrorKind::UndefinedError => "variabile non definita".into(),
        ErrorKind::UnknownFilter => "filtro sconosciuto".into(),
        ErrorKind::UnknownFunction => "funzione sconosciuta".into(),
        ErrorKind::UnknownTest => "test sconosciuto".into(),
        ErrorKind::UnknownMethod => "metodo sconosciuto".into(),
        ErrorKind::InvalidOperation => "operazione non valida".into(),
        ErrorKind::TooManyArguments => "troppi argomenti".into(),
        ErrorKind::MissingArgument => "argomento mancante".into(),
        ErrorKind::BadEscape => "sequenza di escape non valida".into(),
        ErrorKind::CannotUnpack => "valori da assegnare non corrispondenti".into(),
        ErrorKind::NonPrimitive => "valore non primitivo".into(),
        ErrorKind::NonKey => "valore non usabile come chiave".into(),
        other => format!("errore del template ({other:?})"),
    }
}

/// Errore del motore in italiano: il contesto tradotto, il dettaglio del
/// motore così com'è (spec §8.6), la riga se nota.
fn engine_error(error: &minijinja::Error) -> TemplateError {
    let line = error.line().and_then(|line| u32::try_from(line).ok());
    let message = match error.kind() {
        ErrorKind::OutOfFuel => LIMITS_MESSAGE.to_string(),
        ErrorKind::WriteFailure => format!(
            "file troppo grande (oltre {} MiB)",
            MAX_OUTPUT / (1024 * 1024)
        ),
        kind => match error.detail() {
            Some(detail) => format!("{}: {detail}", kind_label(kind)),
            None => kind_label(kind),
        },
    };
    TemplateError { line, message }
}

/// Password delle linee e token presenti nelle variabili: per ripulire i
/// messaggi anche dove il profilo non c'è (processo figlio).
fn secrets_of_vars(vars: &serde_json::Value) -> Vec<&str> {
    let mut secrets: Vec<&str> = vars["lines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|line| line["password"].as_str())
        .collect();
    if let Some(url) = vars["provisioning"]["url"].as_str() {
        secrets.extend(token_of(url));
    }
    secrets
}

fn token_of(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("/_prov/")?;
    Some(rest.split_once('/').map_or(rest, |(token, _)| token))
}

fn redact_secrets(message: &str, mut secrets: Vec<&str>) -> String {
    // Prima i più lunghi: una password contenuta in un'altra non lascia pezzi.
    secrets.retain(|secret| !secret.is_empty());
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    secrets
        .into_iter()
        .fold(message.to_string(), |text, secret| {
            text.replace(secret, "********")
        })
}

/// Rende il template in processo (la funzione pura che il processo figlio
/// chiama): l'uscita del template, non ancora unita al file generato
/// ([`apply`]) né controllata ([`check_output`]). Gli errori sono già
/// ripuliti dalle password e dal token presenti in `vars`.
pub fn render(req: &RenderRequest) -> Result<String, TemplateError> {
    check_source(&req.source)?;
    let env = environment(req.format)?;
    let clean = |error: &minijinja::Error| {
        let error = engine_error(error);
        TemplateError {
            line: error.line,
            message: redact_secrets(&error.message, secrets_of_vars(&req.vars)),
        }
    };
    let template = env.template_from_str(&req.source).map_err(|e| clean(&e))?;
    let base = Value::from(Serde(&req.vars));
    // `generated` è sicuro: non passa dall'escape (spec §8.4).
    let ctx = minijinja::context! {
        generated => Value::from_safe_string(req.generated.clone()),
        ..base
    };
    let mut out = CappedWriter { buf: Vec::new() };
    template
        .render_captured_to(ctx, &mut out)
        .map_err(|e| clean(&e))?;
    String::from_utf8(out.buf).map_err(|_| template_error("uscita del template non UTF-8"))
}

/// Variabili del template (spec §8.3) dal profilo del telefono. Nessuna
/// variabile con l'ora: lo stesso telefono riceve lo stesso file.
pub fn template_vars(
    profile: &PhoneProfile,
    tenant_slug: &str,
    tenant_name: &str,
    label: Option<&str>,
) -> serde_json::Value {
    let lines: Vec<serde_json::Value> = profile
        .accounts
        .iter()
        .map(|line| {
            json!({
                "line": line.line,
                "number": line.account.number,
                "display_name": line.account.display_name,
                "username": line.account.sip_username,
                "password": line.account.sip_password,
                "transport": line.transport,
                "port": line.port,
                "srtp": match line.srtp {
                    crate::sip_tls::Srtp::Off => "off",
                    crate::sip_tls::Srtp::Optional => "optional",
                    crate::sip_tls::Srtp::Mandatory => "mandatory",
                },
            })
        })
        .collect();
    let keys: Vec<serde_json::Value> = profile
        .keys
        .iter()
        .flatten()
        .map(|key| {
            let (action, value) = match &key.action {
                KeyAction::Line { line } => ("line", json!(line)),
                KeyAction::Blf { number } => ("blf", json!(number)),
                KeyAction::SpeedDial { number } => ("speed_dial", json!(number)),
                KeyAction::Directory => ("directory", serde_json::Value::Null),
            };
            json!({
                "module": key.module,
                "index": key.index,
                "action": action,
                "value": value,
                "label": key.label,
            })
        })
        .collect();
    let firmware = profile.firmware.as_ref().map(|firmware| {
        json!({
            "version": firmware.version,
            "url": firmware.url,
            "sha256": firmware.sha256,
            "file_name": firmware.file_name,
        })
    });
    // Directory (spec §12.4): `none` se spenta; URL per elenco solo dove il
    // formato ne ha uno per elenco.
    let directory = profile.directory.as_ref().map(|directory| {
        let url = |list| directory.list_url(list);
        json!({
            "urls": {
                "interni": url(DirectoryList::Interni),
                "rubrica": url(DirectoryList::Rubrica),
                "personali": url(DirectoryList::Personali),
            },
            "url": directory.single,
            "json_url": directory.json_url,
            "refresh_min": directory.refresh_min,
        })
    });
    let model = profile.model;
    json!({
        "phone": {
            "mac": profile.mac.as_str(),
            "mac_colon": profile.mac.display(),
            "vendor": model.vendor,
            "model": model.model,
            "family": model.family,
            "label": label.unwrap_or_default(),
            "expansion_modules": profile.expansion_modules,
        },
        "lines": lines,
        "sip": { "host": profile.sip_host, "port": profile.sip_port },
        "provisioning": {
            "url": profile.provisioning_url,
            "resync_min": profile.resync_min,
        },
        "settings": {
            "language": profile.settings.language,
            "timezone": profile.settings.timezone,
            "time_format": profile.settings.time_format,
            "ringtone": profile.settings.ringtone,
        },
        "keys": keys,
        "firmware": firmware,
        "directory": directory,
        "tenant": { "slug": tenant_slug, "name": tenant_name },
    })
}

/// Profilo d'esempio del modello per la validazione al salvataggio (spec
/// §8.6, punto 3): due linee (o quelle del modello, se meno), un tasto per
/// azione fin dove il modello ne ha, un firmware d'esempio (Fanvil nessuno,
/// Task 1 V6), il resto da `base` (indirizzi e impostazioni del tenant).
pub fn sample_profile(model: &'static ModelInfo, base: &PhoneProfile) -> PhoneProfile {
    let accounts = (1..=model.lines.min(2))
        .map(|n| LineAccount {
            line: n,
            account: Account {
                number: format!("20{n}"),
                display_name: format!("Linea {n}"),
                sip_username: format!("20{n}"),
                sip_password: format!("campione-{n}"),
            },
            transport: Transport::Udp,
            port: base.sip_port,
            srtp: crate::sip_tls::Srtp::Off,
        })
        .collect();
    let keys = (model.keys > 0).then(|| {
        let mut keys = vec![
            ResolvedKey {
                module: 0,
                index: 1,
                action: KeyAction::Line { line: 1 },
                label: "Linea 1".into(),
            },
            ResolvedKey {
                module: 0,
                index: 2,
                action: KeyAction::Blf {
                    number: "202".into(),
                },
                label: "Interno 202".into(),
            },
            ResolvedKey {
                module: 0,
                index: 3,
                action: KeyAction::SpeedDial {
                    number: "0612345678".into(),
                },
                label: "Chiamata rapida".into(),
            },
        ];
        keys.truncate(usize::from(model.keys));
        keys
    });
    let firmware = (model.vendor != Vendor::Fanvil).then(|| {
        let short_id = "0123456789abcdef";
        let file_name = "firmware.bin";
        FirmwareRef {
            short_id: short_id.into(),
            sha256: "0123456789abcdef".repeat(4),
            version: "1.0.0".into(),
            file_name: file_name.into(),
            url: format!(
                "{}{}",
                base.provisioning_url,
                served_name(short_id, file_name)
            ),
        }
    });
    PhoneProfile {
        model,
        accounts,
        keys,
        expansion_modules: 0,
        firmware,
        ..base.clone()
    }
}

/// Chiave di una riga `.cfg`: `^[A-Za-z0-9_.\[\]-]+$`.
fn is_cfg_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'[' | b']' | b'-'))
}

const YEALINK_HEADER: &str = "#!version:1.0.0.1";

fn check_cfg(mode: TemplateMode, text: &str) -> Result<(), TemplateError> {
    if mode == TemplateMode::Replace
        && text.lines().next().map(str::trim_end) != Some(YEALINK_HEADER)
    {
        return Err(error_at(
            1,
            format!("la prima riga del file Yealink deve essere `{YEALINK_HEADER}`"),
        ));
    }
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match line.split_once('=') {
            Some((key, _)) if is_cfg_key(key.trim()) => {}
            _ => {
                return Err(error_at(
                    u32::try_from(n + 1).unwrap_or(u32::MAX),
                    "riga non valida: serve `chiave = valore` o un commento `#…`",
                ));
            }
        }
    }
    Ok(())
}

/// Elemento radice del «File intero» XML (spec §8.6, punto 4).
fn xml_root(vendor: Vendor) -> &'static str {
    match vendor {
        Vendor::Snom => "settings",
        Vendor::Grandstream => "gs_provision",
        Vendor::Fanvil => "sysConf",
        Vendor::Poly => "polycomConfig",
        Vendor::Gigaset => "provisioning",
        Vendor::Yealink => "",
    }
}

/// Tag di chiusura prima del quale vanno le «Aggiunte» XML (spec §8.5).
fn closing_tag(vendor: Vendor) -> &'static str {
    match vendor {
        Vendor::Snom => "</phone-settings>",
        Vendor::Grandstream => "</config>",
        Vendor::Fanvil => "</sysConf>",
        Vendor::Poly => "</polycomConfig>",
        Vendor::Gigaset => "</nvm>",
        Vendor::Yealink => "",
    }
}

/// Elemento fittizio che chiude il frammento delle «Aggiunte» XML.
const FRAGMENT_ROOT: &str = "yggdrasil-frammento";

fn is_xml_reference(name: &[u8]) -> bool {
    match name {
        b"amp" | b"lt" | b"gt" | b"quot" | b"apos" => true,
        [b'#', b'x', hex @ ..] => !hex.is_empty() && hex.iter().all(u8::is_ascii_hexdigit),
        [b'#', digits @ ..] => !digits.is_empty() && digits.iter().all(u8::is_ascii_digit),
        _ => false,
    }
}

fn check_xml(vendor: Vendor, mode: TemplateMode, text: &str) -> Result<(), TemplateError> {
    let (doc, offset, root) = match mode {
        TemplateMode::Extra => (
            format!("<{FRAGMENT_ROOT}>{text}</{FRAGMENT_ROOT}>"),
            FRAGMENT_ROOT.len() + 2,
            FRAGMENT_ROOT,
        ),
        TemplateMode::Replace => (text.to_string(), 0, xml_root(vendor)),
    };
    let line_at = |pos: u64| {
        line_of(
            text,
            usize::try_from(pos)
                .unwrap_or(usize::MAX)
                .saturating_sub(offset),
        )
    };
    let mut reader = Reader::from_str(&doc);
    // I nomi di chiusura li confronta il ciclo, per indicare la riga
    // dell'elemento rimasto aperto.
    reader.config_mut().check_end_names = false;
    let mut open: Vec<(Vec<u8>, u32)> = Vec::new();
    let mut roots = 0;
    loop {
        let start = reader.buffer_position();
        let event = reader.read_event().map_err(|error| {
            error_at(
                line_at(reader.error_position()),
                format!("XML non ben formato: {error}"),
            )
        })?;
        let line = line_at(start);
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                let name = element.name().as_ref().to_vec();
                if open.is_empty() {
                    roots += 1;
                    if name != root.as_bytes() {
                        return Err(error_at(
                            line,
                            format!("l'elemento radice deve essere <{root}>"),
                        ));
                    }
                    if roots > 1 {
                        return Err(error_at(line, "più di un elemento radice"));
                    }
                }
                for attribute in element.attributes() {
                    let attribute = attribute.map_err(|error| {
                        error_at(line, format!("attributo non valido: {error}"))
                    })?;
                    if attribute.value.contains(&b'<') {
                        return Err(error_at(line, "`<` non ammesso in un attributo"));
                    }
                    attribute
                        .normalized_value(XmlVersion::Implicit1_0)
                        .map_err(|error| {
                            error_at(line, format!("attributo non valido: {error}"))
                        })?;
                }
                if matches!(event, Event::Start(_)) {
                    open.push((name, line));
                }
            }
            Event::End(element) => {
                let name = element.name().as_ref().to_vec();
                match open.pop() {
                    Some((opened, _)) if opened == name => {}
                    Some((opened, opened_line)) => {
                        // Chiude un antenato: l'elemento in cima è rimasto aperto.
                        let inner = String::from_utf8_lossy(&opened);
                        return Err(if open.iter().any(|(n, _)| *n == name) {
                            error_at(opened_line, format!("<{inner}> non è chiuso"))
                        } else {
                            error_at(
                                line,
                                format!(
                                    "</{}> non chiude <{inner}>",
                                    String::from_utf8_lossy(&name)
                                ),
                            )
                        });
                    }
                    None => {
                        return Err(error_at(
                            line,
                            format!("</{}> senza apertura", String::from_utf8_lossy(&name)),
                        ));
                    }
                }
            }
            Event::Text(content) => {
                if open.is_empty() && !content.iter().all(u8::is_ascii_whitespace) {
                    return Err(error_at(line, "testo fuori dall'elemento radice"));
                }
            }
            Event::CData(_) => {
                if open.is_empty() {
                    return Err(error_at(line, "testo fuori dall'elemento radice"));
                }
            }
            Event::GeneralRef(reference) => {
                if !is_xml_reference(&reference) {
                    return Err(error_at(line, "entità XML sconosciuta"));
                }
                if open.is_empty() {
                    return Err(error_at(line, "testo fuori dall'elemento radice"));
                }
            }
            Event::DocType(_) => {
                return Err(error_at(line, "DOCTYPE non ammesso"));
            }
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) => {}
            Event::Eof => break,
        }
    }
    if let Some((name, line)) = open.last() {
        return Err(error_at(
            *line,
            format!("<{}> non è chiuso", String::from_utf8_lossy(name)),
        ));
    }
    if roots == 0 {
        return Err(error_at(1, format!("manca l'elemento radice <{root}>")));
    }
    Ok(())
}

/// Controllo dell'uscita del template nel formato del produttore (spec
/// §8.6, punto 4).
pub fn check_output(vendor: Vendor, mode: TemplateMode, text: &str) -> Result<(), TemplateError> {
    match format_of(vendor) {
        FileFormat::Cfg => check_cfg(mode, text),
        FileFormat::Xml => check_xml(vendor, mode, text),
    }
}

/// Unisce il file generato e il template reso secondo il modo (spec §8.5):
/// «File intero» = l'uscita; «Aggiunte» Yealink in fondo, XML all'inizio
/// della riga dell'ultimo tag di chiusura del produttore.
///
/// Ripetere una chiave già scritta funziona (vince l'ultima) per Yealink e,
/// **[ASSUNZIONE]** del Task 1 (V7), per Snom, Grandstream e Gigaset; per
/// Fanvil e Poly no: la documentazione rimanda al «File intero».
pub fn apply(
    vendor: Vendor,
    mode: TemplateMode,
    generated: &str,
    rendered: &str,
) -> Result<String, TemplateError> {
    if mode == TemplateMode::Replace {
        return Ok(rendered.to_string());
    }
    let mut out = String::with_capacity(generated.len() + rendered.len() + 2);
    let push_fragment = |out: &mut String| {
        out.push_str(rendered);
        if !rendered.is_empty() && !rendered.ends_with('\n') {
            out.push('\n');
        }
    };
    if vendor == Vendor::Yealink {
        out.push_str(generated);
        if !generated.is_empty() && !generated.ends_with('\n') {
            out.push('\n');
        }
        push_fragment(&mut out);
        return Ok(out);
    }
    let tag = closing_tag(vendor);
    let Some(at) = generated.rfind(tag) else {
        return Err(template_error(&format!("il file generato non ha {tag}")));
    };
    let line_start = generated[..at].rfind('\n').map_or(0, |i| i + 1);
    if generated[line_start..at].trim().is_empty() {
        out.push_str(&generated[..line_start]);
        push_fragment(&mut out);
        out.push_str(&generated[line_start..]);
    } else {
        out.push_str(&generated[..at]);
        out.push_str(rendered);
        out.push_str(&generated[at..]);
    }
    Ok(out)
}

/// Validazione al salvataggio in processo (spec §8.6, punti 1-4) con il
/// profilo d'esempio: rende, controlla la forma e unisce. Restituisce il
/// file finale; gli errori sono ripuliti con [`redact`]. Il server passa dal
/// processo figlio; questa serve ai test del dominio.
pub fn validate_template(
    vendor: Vendor,
    mode: TemplateMode,
    source: &str,
    sample: &PhoneProfile,
    tenant_slug: &str,
    tenant_name: &str,
) -> Result<String, Vec<TemplateError>> {
    let fail = |error: TemplateError| {
        vec![TemplateError {
            line: error.line,
            message: redact(&error.message, sample),
        }]
    };
    let file = super::generate_secondary(sample).unwrap_or_else(|| super::generate(sample));
    let generated = String::from_utf8_lossy(&file.body).into_owned();
    let req = RenderRequest {
        format: format_of(vendor),
        mode,
        source: source.to_string(),
        vars: template_vars(sample, tenant_slug, tenant_name, None),
        generated,
    };
    let rendered = render(&req).map_err(fail)?;
    check_output(vendor, mode, &rendered).map_err(fail)?;
    apply(vendor, mode, &req.generated, &rendered).map_err(fail)
}

/// Toglie dal messaggio le password delle linee e il token di provisioning
/// (`********`), prima di log, pagina e `last_error`.
pub fn redact(message: &str, profile: &PhoneProfile) -> String {
    let mut secrets: Vec<&str> = profile
        .accounts
        .iter()
        .map(|line| line.account.sip_password.as_str())
        .collect();
    secrets.extend(token_of(&profile.provisioning_url));
    redact_secrets(message, secrets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_request_debug_hides_values() {
        let request = RenderRequest {
            format: FileFormat::Cfg,
            mode: TemplateMode::Extra,
            source: "account.1.password = {{ lines[0].password }} # sorgente-segreta".into(),
            vars: serde_json::json!({"lines": [{"password": "Segreta-Linea-1"}]}),
            generated: "account.1.password = Segreta-Generata\n".into(),
        };
        for text in [format!("{request:?}"), format!("{request:#?}")] {
            for secret in ["sorgente-segreta", "Segreta-Linea-1", "Segreta-Generata"] {
                assert!(!text.contains(secret), "{text}");
            }
            assert!(text.contains("Cfg") && text.contains("Extra"), "{text}");
        }
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json["format"], "cfg");
        assert_eq!(json["mode"], "extra");
        let back: RenderRequest = serde_json::from_value(json).unwrap();
        assert_eq!(back.source, request.source);
    }

    #[test]
    fn redact_hides_passwords_and_token() {
        use crate::provisioning::{
            Account, EffectiveSettings, LineAccount, Mac, ProvLanguage, Ringtone, Transport,
            Vendor, find_model,
        };
        let token = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
        let line = |n: u8, password: &str| LineAccount {
            line: n,
            account: Account {
                number: format!("10{n}"),
                display_name: String::new(),
                sip_username: format!("u10{n}"),
                sip_password: password.into(),
            },
            transport: Transport::Udp,
            port: 5060,
            srtp: crate::sip_tls::Srtp::Off,
        };
        let profile = PhoneProfile {
            mac: Mac::parse("805ec0aa1601").unwrap(),
            model: find_model(Vendor::Yealink, "T54W").unwrap(),
            accounts: vec![line(1, "Segreta"), line(2, "Segreta-Lunga"), line(3, "")],
            sip_host: "pbx.example.it".into(),
            sip_port: 5060,
            provisioning_url: format!("https://pbx.example.it/_prov/{token}/"),
            settings: EffectiveSettings {
                language: ProvLanguage::It,
                timezone: "Europe/Rome".into(),
                time_format: None,
                ringtone: Ringtone::Default,
            },
            resync_min: 60,
            keys: None,
            expansion_modules: 0,
            firmware: None,
            secure_provisioned: false,
            directory: None,
        };
        let message = format!("cannot convert Segreta-Lunga and Segreta; url /_prov/{token}/x");
        let clean = redact(&message, &profile);
        assert_eq!(
            clean,
            "cannot convert ******** and ********; url /_prov/********/x"
        );
    }

    #[test]
    fn formats_and_limits() {
        use crate::provisioning::Vendor;
        assert_eq!(format_of(Vendor::Yealink), FileFormat::Cfg);
        for vendor in [
            Vendor::Snom,
            Vendor::Grandstream,
            Vendor::Fanvil,
            Vendor::Poly,
            Vendor::Gigaset,
        ] {
            assert_eq!(format_of(vendor), FileFormat::Xml, "{vendor:?}");
        }
        assert_eq!(MAX_SOURCE, 64 * 1024);
        assert_eq!(MAX_OUTPUT, 1024 * 1024);
        assert_eq!(FUEL, 150_000);
        assert_eq!(RECURSION, 16);
        assert_eq!(
            serde_json::to_value(TemplateMode::Replace).unwrap(),
            "replace"
        );
    }
}
