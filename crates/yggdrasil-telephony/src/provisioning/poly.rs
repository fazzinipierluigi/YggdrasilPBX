//! File di provisioning Poly (VVX ed Edge E): master `<mac>.cfg` e
//! `000000000000.cfg` senza segreti, file del telefono `<mac>-yggdrasil.cfg`
//! con le registrazioni (Task 1, vincolo 5). Nessun `device.*`: cambierebbe
//! in modo persistente il server di provisioning del telefono.

use crate::sip_tls::Srtp;
use std::fmt::Write;

use super::directory::POLY_CAP;
use super::keys::{KeyAction, ResolvedKey};
use super::settings::{EffectiveSettings, Ringtone, TimeFormat};
use super::snom::xml_escape;
use super::{
    CommonProfile, GeneratedFile, ModelInfo, PhoneProfile, ProvLanguage, Transport, Vendor,
    served_name,
};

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
    master_with_firmware(config_files, "", &[])
}

/// Master con `APP_FILE_PATH` e gli `APP_FILE_PATH_<modello>` (nome e valore)
/// subito dopo. I firmware sono nomi relativi alla cartella di provisioning
/// (`fw-<short_id>-<file_name>`): il master non porta mai il token (Ruling 28,
/// Task 1 V10).
fn master_with_firmware(
    config_files: &str,
    app_file_path: &str,
    per_model: &[(String, String)],
) -> GeneratedFile {
    let mut extra = String::new();
    for (name, path) in per_model {
        let _ = write!(extra, " APP_FILE_PATH_{name}=\"{}\"", value(path));
    }
    file(format!(
        "{XML_DECL}<APPLICATION APP_FILE_PATH=\"{}\"{extra} CONFIG_FILES=\"{}\" MISC_FILES=\"\" \
         LOG_FILE_DIRECTORY=\"\" OVERRIDES_DIRECTORY=\"\" CONTACTS_DIRECTORY=\"\" \
         LICENSE_DIRECTORY=\"\" USER_PROFILES_DIRECTORY=\"\" CALL_LISTS_DIRECTORY=\"\"/>\n",
        value(app_file_path),
        value(config_files)
    ))
}

/// Master `<mac>.cfg`: rimanda al nome letterale `<mac>-yggdrasil.cfg`, nessun
/// segreto; con un firmware effettivo `APP_FILE_PATH` relativo.
pub fn mac_file(profile: &PhoneProfile) -> GeneratedFile {
    let app_file_path = profile
        .firmware
        .as_ref()
        .map(|f| served_name(&f.short_id, &f.file_name))
        .unwrap_or_default();
    master_with_firmware(
        &format!("{}-yggdrasil.cfg", profile.mac.as_str()),
        &app_file_path,
        &[],
    )
}

/// Master `000000000000.cfg`: `[PHONE_MAC_ADDRESS]-yggdrasil.cfg` ([ASSUNZIONE]
/// sulla variabile), nessun segreto. `APP_FILE_PATH_<modello>` per ogni modello
/// Poly con un firmware effettivo, nell'ordine del profilo; il suffisso è il
/// nome del catalogo senza spazi ([ASSUNZIONE] per VVX ed Edge E, Task 1 V10).
pub fn common_file(_model: &'static ModelInfo, common: &CommonProfile) -> GeneratedFile {
    let per_model: Vec<(String, String)> = common
        .firmware
        .iter()
        .filter(|f| f.model.vendor == Vendor::Poly)
        .map(|f| {
            let name: String = f
                .model
                .model
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .collect();
            (
                name,
                served_name(&f.firmware.short_id, &f.firmware.file_name),
            )
        })
        .collect();
    master_with_firmware("[PHONE_MAC_ADDRESS]-yggdrasil.cfg", "", &per_model)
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

/// SRTP per telefono (vale la linea più stretta) e verifica del nome del certificato:
/// solo con una linea cifrata, mai disattivata.
fn sec(profile: &PhoneProfile) -> Element {
    let mut e = Element::new("sec");
    if !profile.writes_phone_security() {
        return e;
    }
    let (enable, offer, require) = match profile.strictest_srtp() {
        Srtp::Off => ("0", "0", "0"),
        Srtp::Optional => ("1", "1", "0"),
        Srtp::Mandatory => ("1", "1", "1"),
    };
    e.set("sec.srtp.enable", enable);
    e.set("sec.srtp.offer", offer);
    e.set("sec.srtp.require", require);
    if profile.any_tls() {
        e.set("sec.TLS.SIP.strictCertCommonNameValidation", "1");
    }
    e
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
            line.server_port(profile.sip_port).to_string(),
        );
        let transport = match line.transport {
            Transport::Udp => "UDPOnly",
            Transport::Tcp => "TCPOnly",
            Transport::Tls => "TLS",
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
            // Poly non ha un tasto della directory (Task 1, vincolo 16).
            None | Some((KeyAction::Directory, _)) => ("Unassigned", None),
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
    sec(profile).write(&mut out);
    let mut prov = Element::new("prov");
    prov.set("prov.polling.enabled", "1");
    prov.set("prov.polling.mode", "rel");
    // Almeno 300 secondi (guida Edge E).
    let period = (u64::from(profile.resync_min) * 60).max(300);
    prov.set("prov.polling.period", period.to_string());
    prov.write(&mut out);
    sntp(&profile.settings.timezone).write(&mut out);
    lcl(&profile.settings).write(&mut out);
    // Non disturbare solo del centralino (spec §8.2-§8.3, Task 1 del pezzo 6):
    // il telefono non può accenderlo in locale; la sincronizzazione con il
    // server (`voIpProt.SIP.serverFeatureControl.dnd`) resta al predefinito 0.
    let mut dnd = Element::new("feature");
    dnd.set("feature.doNotDisturb.enable", "0");
    dnd.write(&mut out);
    // Directory (spec §7.7, vincolo 15 del Task 1): il telefono chiede da
    // solo `<mac>-directory.xml`; la rubrica locale resta in sola lettura.
    if profile.directory.is_some() {
        let mut feature = Element::new("feature");
        feature.set("feature.directory.enabled", "1");
        feature.write(&mut out);
        let mut dir = Element::new("dir");
        dir.set("dir.local.readonly", "1");
        dir.set("dir.local.contacts.maxNum", POLY_CAP.to_string());
        dir.write(&mut out);
    }
    if let Some(keys) = &profile.keys {
        push_keys(&mut out, profile.model, keys);
    }
    out.push_str("</polycomConfig>\n");
    file(out)
}
