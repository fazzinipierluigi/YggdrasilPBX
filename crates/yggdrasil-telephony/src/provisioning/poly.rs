//! File di provisioning Poly (VVX ed Edge E): master `<mac>.cfg` e
//! `000000000000.cfg` senza segreti, file del telefono `<mac>-yggdrasil.cfg`
//! con le registrazioni (Task 1, vincolo 5). Nessun `device.*`: cambierebbe
//! in modo persistente il server di provisioning del telefono.

use std::fmt::Write;

use super::keys::{KeyAction, ResolvedKey};
use super::settings::{EffectiveSettings, Ringtone, TimeFormat};
use super::snom::xml_escape;
use super::{CommonProfile, GeneratedFile, ModelInfo, PhoneProfile, ProvLanguage, Transport};

const CONTENT_TYPE: &str = "application/xml; charset=utf-8";

const XML_DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// Valore di un attributo: via i caratteri di controllo, poi l'escape.
fn value(text: &str) -> String {
    xml_escape(&text.chars().filter(|c| !c.is_control()).collect::<String>())
}

fn file(body: String) -> GeneratedFile {
    GeneratedFile {
        body: body.into_bytes(),
        content_type: CONTENT_TYPE,
    }
}

/// Master con i file di configurazione in `CONFIG_FILES`: nessun dato del tenant.
pub fn master_file(config_files: &str) -> GeneratedFile {
    file(format!(
        "{XML_DECL}<APPLICATION APP_FILE_PATH=\"\" CONFIG_FILES=\"{}\" MISC_FILES=\"\" \
         LOG_FILE_DIRECTORY=\"\" OVERRIDES_DIRECTORY=\"\" CONTACTS_DIRECTORY=\"\" \
         LICENSE_DIRECTORY=\"\" USER_PROFILES_DIRECTORY=\"\" CALL_LISTS_DIRECTORY=\"\"/>\n",
        value(config_files)
    ))
}

/// Master `<mac>.cfg`: rimanda al nome letterale `<mac>-yggdrasil.cfg`, nessun segreto.
pub fn mac_file(profile: &PhoneProfile) -> GeneratedFile {
    master_file(&format!("{}-yggdrasil.cfg", profile.mac.as_str()))
}

/// Master `000000000000.cfg`: `[PHONE_MAC_ADDRESS]-yggdrasil.cfg` ([ASSUNZIONE]
/// sulla variabile), nessun segreto.
pub fn common_file(_model: &'static ModelInfo, _common: &CommonProfile) -> GeneratedFile {
    master_file("[PHONE_MAC_ADDRESS]-yggdrasil.cfg")
}

/// Elemento `<name a="v" …/>` con i suoi attributi, in ordine.
struct Element {
    name: &'static str,
    attrs: Vec<(String, String)>,
}

impl Element {
    fn new(name: &'static str) -> Self {
        Element {
            name,
            attrs: Vec::new(),
        }
    }

    fn set(&mut self, key: impl Into<String>, val: impl Into<String>) {
        self.attrs.push((key.into(), val.into()));
    }

    fn write(&self, out: &mut String) {
        if self.attrs.is_empty() {
            return;
        }
        let _ = write!(out, "  <{}", self.name);
        for (k, v) in &self.attrs {
            let _ = write!(out, " {k}=\"{}\"", value(v));
        }
        out.push_str("/>\n");
    }
}

/// `ringN` → `ringer(N+1)` (`ringer1` è «Silent Ring»); `default`: nessun valore.
fn ring_type(ringtone: Ringtone) -> Option<&'static str> {
    match ringtone {
        Ringtone::Default => None,
        Ringtone::Ring1 => Some("ringer2"),
        Ringtone::Ring2 => Some("ringer3"),
        Ringtone::Ring3 => Some("ringer4"),
        Ringtone::Ring4 => Some("ringer5"),
        Ringtone::Ring5 => Some("ringer6"),
    }
}

fn reg(profile: &PhoneProfile) -> Element {
    let mut e = Element::new("reg");
    let ring = ring_type(profile.settings.ringtone);
    for line in &profile.accounts {
        let n = line.line;
        let a = &line.account;
        e.set(format!("reg.{n}.address"), &a.sip_username);
        e.set(format!("reg.{n}.auth.userId"), &a.sip_username);
        e.set(format!("reg.{n}.auth.password"), &a.sip_password);
        e.set(format!("reg.{n}.displayName"), &a.display_name);
        e.set(format!("reg.{n}.label"), &a.number);
        e.set(format!("reg.{n}.server.1.address"), &profile.sip_host);
        e.set(
            format!("reg.{n}.server.1.port"),
            profile.sip_port.to_string(),
        );
        let transport = match line.transport {
            Transport::Udp => "UDPOnly",
            Transport::Tcp => "TCPOnly",
        };
        e.set(format!("reg.{n}.server.1.transport"), transport);
        if let Some(ring) = ring {
            e.set(format!("reg.{n}.ringType"), ring);
        }
    }
    e
}

/// Scarto da UTC (secondi) a metà gennaio e a metà luglio di quest'anno.
fn offsets(zone: &str) -> Option<(i32, i32)> {
    let tz = jiff::tz::TimeZone::get(zone).ok()?;
    let year = jiff::Zoned::now().year();
    let at = |month: i8| -> Option<i32> {
        let utc = jiff::civil::date(year, month, 15)
            .at(12, 0, 0, 0)
            .to_zoned(jiff::tz::TimeZone::UTC)
            .ok()?;
        Some(tz.to_offset(utc.timestamp()).seconds())
    };
    Some((at(1)?, at(7)?))
}

/// Fuso con `tcpIpApp.sntp.*`. Senza ora legale: lo scarto e `enable = 0`.
/// Fusi europei con ora legale: scarto standard e regola UE (ultima domenica
/// di marzo e di ottobre, all'01:00 UTC). Altri fusi con ora legale: lo
/// scarto di adesso, senza ora legale (regola del pezzo 1). Fuso sconosciuto:
/// nessun valore.
fn sntp(timezone: &str) -> Element {
    let mut e = Element::new("tcpIpApp");
    let Some((jan, jul)) = offsets(timezone) else {
        return e;
    };
    let p = "tcpIpApp.sntp";
    if jan == jul || !timezone.starts_with("Europe/") {
        let now = jiff::tz::TimeZone::get(timezone)
            .map(|tz| tz.to_offset(jiff::Timestamp::now()).seconds())
            .unwrap_or(jan);
        let offset = if jan == jul { jan } else { now };
        e.set(format!("{p}.gmtOffset"), offset.to_string());
        e.set(format!("{p}.daylightSavings.enable"), "0");
        return e;
    }
    let standard = jan.min(jul);
    // Ora locale (standard) del cambio: 01:00 UTC.
    let start = 1 + standard / 3600;
    e.set(format!("{p}.gmtOffset"), standard.to_string());
    e.set(format!("{p}.daylightSavings.enable"), "1");
    e.set(format!("{p}.daylightSavings.fixedDayEnable"), "0");
    for (edge, month, time) in [("start", 3, start), ("stop", 10, start + 1)] {
        e.set(
            format!("{p}.daylightSavings.{edge}.month"),
            month.to_string(),
        );
        e.set(format!("{p}.daylightSavings.{edge}.dayOfWeek"), "1");
        e.set(
            format!("{p}.daylightSavings.{edge}.dayOfWeek.lastInMonth"),
            "1",
        );
        e.set(format!("{p}.daylightSavings.{edge}.time"), time.to_string());
    }
    e
}

/// Lingua e formato dell'ora su entrambe le chiavi (`lcl.datetime.time.*` e
/// quella della lingua); indici delle lingue: [ASSUNZIONE] (forum Poly).
fn lcl(settings: &EffectiveSettings) -> Element {
    let mut e = Element::new("lcl");
    let (lang, index) = match settings.language {
        ProvLanguage::It => ("Italian_Italy", 10),
        ProvLanguage::En => ("English_United_Kingdom", 5),
    };
    e.set("lcl.ml.lang", lang);
    if let Some(format) = settings.time_format {
        let h24 = match format {
            TimeFormat::H24 => "1",
            TimeFormat::H12 => "0",
        };
        e.set("lcl.datetime.time.24HourClock", h24);
        e.set(format!("lcl.ml.lang.clock.{index}.24HourClock"), h24);
    }
    e
}

/// Etichetta EFK: senza i caratteri riservati `! ' $ ^`.
fn efk_label(label: &str) -> String {
    label
        .chars()
        .filter(|c| !matches!(c, '!' | '\'' | '$' | '^'))
        .collect()
}

/// Tasti gestiti: tutte le posizioni del modello (nessun modulo Poly). Le
/// risorse BLF e le EFK sono numerate nell'ordine delle posizioni.
fn push_keys(out: &mut String, model: &ModelInfo, keys: &[ResolvedKey]) {
    let mut line_key = Element::new("lineKey");
    let mut attendant = Element::new("attendant");
    let mut efk = Element::new("efk");
    let (mut blfs, mut efks) = (0u16, 0u16);
    line_key.set("lineKey.reassignment.enabled", "1");
    for pos in 1..=model.keys {
        let key = keys.iter().find(|k| k.module == 0 && k.index == pos);
        let (category, index) = match key.map(|k| (&k.action, k.label.as_str())) {
            None => ("Unassigned", None),
            Some((KeyAction::Line { line }, _)) => ("Line", Some(u16::from(*line))),
            Some((KeyAction::Blf { number }, label)) => {
                blfs += 1;
                let r = format!("attendant.resourceList.{blfs}");
                attendant.set(format!("{r}.address"), number);
                attendant.set(format!("{r}.label"), label);
                attendant.set(format!("{r}.type"), "normal");
                ("BLF", Some(blfs))
            }
            Some((KeyAction::SpeedDial { number }, label)) => {
                efks += 1;
                let m = format!("efk.efklist.{efks}");
                let number: String = number.chars().filter(|c| *c != '$').collect();
                efk.set(format!("{m}.mname"), format!("ygg{efks}"));
                efk.set(format!("{m}.status"), "1");
                efk.set(format!("{m}.label"), efk_label(label));
                efk.set(format!("{m}.action.string"), format!("{number}$Tinvite$"));
                ("EFK", Some(efks))
            }
        };
        line_key.set(format!("lineKey.{pos}.category"), category);
        if let Some(index) = index {
            line_key.set(format!("lineKey.{pos}.index"), index.to_string());
        }
    }
    line_key.write(out);
    let mut up = Element::new("up");
    up.set("up.staticBLF.FLKIndexRequired", "1");
    up.set("up.EFK.FLKIndexRequired", "1");
    up.write(out);
    if blfs > 0 {
        attendant
            .attrs
            .insert(0, ("attendant.reg".into(), "1".into()));
        attendant.write(out);
    }
    if efks > 0 {
        let mut feature = Element::new("feature");
        feature.set("feature.enhancedFeatureKeys.enabled", "1");
        feature.write(out);
        efk.write(out);
    }
}

/// File del telefono `<mac>-yggdrasil.cfg`: registrazioni con le password,
/// provisioning periodico, fuso, lingua, ora e, se gestiti, i tasti.
pub fn phone_file(profile: &PhoneProfile) -> GeneratedFile {
    let mut out = String::from(XML_DECL);
    out.push_str("<polycomConfig>\n");
    reg(profile).write(&mut out);
    let mut prov = Element::new("prov");
    prov.set("prov.polling.enabled", "1");
    prov.set("prov.polling.mode", "rel");
    // Almeno 300 secondi (guida Edge E).
    let period = (u64::from(profile.resync_min) * 60).max(300);
    prov.set("prov.polling.period", period.to_string());
    prov.write(&mut out);
    sntp(&profile.settings.timezone).write(&mut out);
    lcl(&profile.settings).write(&mut out);
    if let Some(keys) = &profile.keys {
        push_keys(&mut out, profile.model, keys);
    }
    out.push_str("</polycomConfig>\n");
    file(out)
}
