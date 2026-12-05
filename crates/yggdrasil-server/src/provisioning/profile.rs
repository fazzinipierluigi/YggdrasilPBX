//! Profilo del telefono per i generatori, uno solo per la rotta pubblica
//! (`http.rs`) e per l'anteprima e il dettaglio (`services::phones`): linee,
//! tasti risolti e impostazioni effettive (spec §7.6 e §8, Ruling 3 del piano).
//! Ogni linea porta trasporto, porta e SRTP effettivi dalla cifratura del
//! suo interno (SIP su TLS, spec §10.1).

use mongodb::Database;
use mongodb::bson::DateTime;
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::extension::find_extension;
use yggdrasil_telephony::provisioning::custom::{
    RenderRequest, TemplateError, TemplateMode, apply, check_output, format_of, redact,
    template_vars,
};
use yggdrasil_telephony::provisioning::file_templates::{
    FirmwareChoices, clear_template_failure, get_file_template, get_firmware_choices,
    record_template_failure,
};
use yggdrasil_telephony::provisioning::firmware_store::{get_defaults, list_firmware};
use yggdrasil_telephony::provisioning::{
    Account, DeviceKind, FilePart, FirmwareDefaults, FirmwareEntry, FirmwareRef, FirmwareSource,
    FirmwareWarning, GeneratedFile, Key, KeyWarning, LineAccount, ModelFirmware, ModelInfo, Phone,
    PhoneProfile, ProvisioningSettings, Transport, Vendor, effective_firmware, effective_line,
    effective_settings, generate, generate_secondary, get_template, key_context, models_of,
    resolve_keys, served_name, template_id,
};
use yggdrasil_telephony::settings::get_settings;
use yggdrasil_telephony::sip_tls::SIP_TLS_PORT;

use super::ProvisioningShared;
use super::render::{RenderFailure, render_in_child};

/// Porta SIP dei telefoni: fissa.
pub const SIP_PORT: u16 = 5060;

/// Da dove vengono i tasti del telefono.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeysOrigin {
    /// Il modello dei tasti del tenant per quel modello di telefono.
    Template,
    /// I tasti propri del telefono.
    Custom,
    /// Nessun tasto gestito: il file non ne scrive.
    None,
}

/// Profilo pronto per i generatori e gli avvisi della risoluzione dei tasti.
#[derive(Clone)]
pub struct BuiltProfile {
    pub profile: PhoneProfile,
    pub warnings: Vec<KeyWarning>,
    pub keys_origin: KeysOrigin,
    /// Etichetta del telefono (variabile `phone.label` dei template).
    pub label: Option<String>,
    /// Da dove viene la versione desiderata del firmware.
    pub firmware_source: FirmwareSource,
    /// Versione desiderata assente dalla libreria (`firmware_mancante`).
    pub firmware_warning: Option<FirmwareWarning>,
}

// Delega a `PhoneProfile`, che non mostra password né token.
impl std::fmt::Debug for BuiltProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuiltProfile")
            .field("profile", &self.profile)
            .field("warnings", &self.warnings)
            .field("keys_origin", &self.keys_origin)
            .field("label", &self.label)
            .field("firmware_source", &self.firmware_source)
            .field("firmware_warning", &self.firmware_warning)
            .finish()
    }
}

/// Dati per il firmware effettivo di un tenant (spec §7.5): scelte del
/// tenant, predefiniti di piattaforma e libreria, letti una volta per
/// richiesta.
#[derive(Debug, Clone, Default)]
pub struct FirmwareContext {
    pub choices: FirmwareChoices,
    pub defaults: FirmwareDefaults,
    pub library: Vec<FirmwareEntry>,
}

impl FirmwareContext {
    /// Scelte dal database del tenant, predefiniti e libreria da quello di
    /// controllo.
    pub async fn load(control: &Database, db: &Database) -> Result<Self, TelephonyError> {
        Ok(Self {
            choices: get_firmware_choices(db).await?,
            defaults: get_defaults(control).await?,
            library: list_firmware(control).await?,
        })
    }

    /// Firmware effettivo di `model`, con la sua origine e l'avviso.
    pub fn effective(
        &self,
        model: &ModelInfo,
    ) -> (
        Option<&FirmwareEntry>,
        FirmwareSource,
        Option<FirmwareWarning>,
    ) {
        let key = template_id(model.vendor, model.model);
        effective_firmware(
            model,
            self.choices.choices.get(&key),
            self.defaults.defaults.get(&key).map(String::as_str),
            &self.library,
        )
    }

    /// Riferimento per i generatori, con l'URL sotto `url` (l'URL di
    /// provisioning del tenant, `…/_prov/<token>/`).
    pub fn reference(&self, model: &ModelInfo, url: &str) -> Option<FirmwareRef> {
        self.effective(model)
            .0
            .map(|entry| firmware_ref(entry, url))
    }
}

/// `FirmwareRef` di una voce della libreria sotto l'URL di provisioning.
pub fn firmware_ref(entry: &FirmwareEntry, url: &str) -> FirmwareRef {
    FirmwareRef {
        short_id: entry.short_id.clone(),
        sha256: entry.sha256.clone(),
        version: entry.version.clone(),
        file_name: entry.file_name.clone(),
        url: format!("{url}{}", served_name(&entry.short_id, &entry.file_name)),
    }
}

/// Firmware effettivi per il file comune di `model`: il modello stesso; per
/// il master Poly comune tutti i modelli Poly del catalogo.
pub fn common_firmware(
    firmware: &FirmwareContext,
    model: &'static ModelInfo,
    url: &str,
) -> Vec<ModelFirmware> {
    let models: Vec<&'static ModelInfo> = if model.vendor == Vendor::Poly {
        models_of(Vendor::Poly).collect()
    } else {
        vec![model]
    };
    models
        .into_iter()
        .filter_map(|model| {
            firmware
                .reference(model, url)
                .map(|firmware| ModelFirmware { model, firmware })
        })
        .collect()
}

/// Tasti salvati del telefono: i suoi se ne ha (anche vuoti), altrimenti il
/// modello del tenant per il suo modello (solo per i telefoni fissi).
pub async fn saved_keys(
    db: &Database,
    phone: &Phone,
    model: &'static ModelInfo,
) -> Result<(Option<Vec<Key>>, KeysOrigin), TelephonyError> {
    if let Some(keys) = &phone.keys {
        return Ok((Some(keys.clone()), KeysOrigin::Custom));
    }
    if model.kind == DeviceKind::DectBase {
        return Ok((None, KeysOrigin::None));
    }
    Ok(match get_template(db, phone.vendor, model.model).await? {
        Some(template) => (Some(template.keys), KeysOrigin::Template),
        None => (None, KeysOrigin::None),
    })
}

/// Profilo del telefono:
/// - linee: la linea 1 dall'interno, poi le linee in più; un interno che
///   non c'è più lascia la sua linea senza account (come nel pezzo 1);
///   trasporto `tls` (porta 5061) se l'interno è cifrato o il telefono è
///   `tls`, SRTP dalla cifratura dell'interno;
/// - tasti: quelli del telefono, o il modello del tenant, risolti con i dati
///   del tenant e le linee configurate; i riferimenti orfani diventano avvisi;
/// - impostazioni: override del telefono, poi tenant, poi predefinito.
pub async fn build_profile(
    db: &Database,
    firmware: &FirmwareContext,
    phone: &Phone,
    model: &'static ModelInfo,
    sip_host: &str,
    url: String,
    prov: &ProvisioningSettings,
) -> Result<BuiltProfile, TelephonyError> {
    let mut lines: Vec<(u8, &str)> = phone
        .extension
        .as_deref()
        .map(|number| (1, number))
        .into_iter()
        .chain(
            phone
                .extra_lines
                .iter()
                .map(|extra| (extra.line, extra.extension.as_str())),
        )
        .collect();
    lines.sort_by_key(|(line, _)| *line);
    let mut accounts = Vec::with_capacity(lines.len());
    for (line, number) in lines {
        if let Some(extension) = find_extension(db, number).await? {
            let (transport, port, srtp) = effective_line(phone.transport, extension.encryption);
            // Un telefono `tls` con l'interno in chiaro va comunque su 5061.
            let port = if transport == Transport::Tls {
                SIP_TLS_PORT
            } else {
                port
            };
            accounts.push(LineAccount {
                line,
                account: Account {
                    number: extension.number,
                    display_name: extension.display_name,
                    sip_username: extension.sip_username,
                    sip_password: extension.sip_password,
                },
                transport,
                port,
                srtp,
            });
        }
    }

    let (saved, keys_origin) = saved_keys(db, phone, model).await?;
    let (keys, warnings) = match saved {
        Some(saved) => {
            let ctx = key_context(db).await?;
            let configured: Vec<u8> = accounts.iter().map(|a| a.line).collect();
            let (keys, warnings) =
                resolve_keys(model, phone.expansion_modules, &saved, &configured, &ctx);
            (Some(keys), warnings)
        }
        None => (None, Vec::new()),
    };

    let timezone = get_settings(db).await?.timezone;
    let (_, firmware_source, firmware_warning) = firmware.effective(model);
    let firmware = firmware.reference(model, &url);
    Ok(BuiltProfile {
        profile: PhoneProfile {
            mac: phone.mac.clone(),
            model,
            accounts,
            sip_host: sip_host.to_string(),
            sip_port: SIP_PORT,
            provisioning_url: url,
            settings: effective_settings(&timezone, prov, &phone.overrides),
            resync_min: prov.resync_min,
            keys,
            expansion_modules: phone.expansion_modules,
            firmware,
        },
        warnings,
        keys_origin,
        label: phone.label.clone(),
        firmware_source,
        firmware_warning,
    })
}

/// Un SAN del certificato copre `host` (spec §10.3): un nome con un SAN DNS
/// uguale o con il carattere jolly sull'etichetta più a sinistra
/// (`*.example.it` copre `sip.example.it`, non `example.it` né
/// `a.b.example.it`); un IP solo con un SAN IP uguale. I SAN possono avere
/// il prefisso `DNS:` o `IP:` (o `IP Address:`); senza prefisso un valore
/// che si legge come IP è un SAN IP. Maiuscole e il punto finale non
/// contano. Un host vuoto non è coperto.
pub fn cert_covers_host(sans: &[String], host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    let host_ip = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .ok();
    sans.iter().any(|san| {
        let (kind, value) = san_parts(san);
        let value_ip = value.parse::<std::net::IpAddr>().ok();
        match (host_ip, kind) {
            (Some(ip), SanKind::Ip | SanKind::Unknown) => value_ip == Some(ip),
            (Some(_), SanKind::Dns) => false,
            (None, SanKind::Ip) => false,
            (None, SanKind::Dns | SanKind::Unknown) => {
                value_ip.is_none() && dns_matches(&value, &host)
            }
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SanKind {
    Dns,
    Ip,
    Unknown,
}

/// Tipo e valore (minuscolo, senza punto finale) di un SAN.
fn san_parts(san: &str) -> (SanKind, String) {
    let san = san.trim();
    let lower = san.to_ascii_lowercase();
    let (kind, rest) = if let Some(rest) = lower.strip_prefix("dns:") {
        (SanKind::Dns, rest)
    } else if let Some(rest) = lower.strip_prefix("ip address:") {
        (SanKind::Ip, rest)
    } else if let Some(rest) = lower.strip_prefix("ip:") {
        (SanKind::Ip, rest)
    } else {
        (SanKind::Unknown, lower.as_str())
    };
    (kind, rest.trim().trim_end_matches('.').to_string())
}

fn dns_matches(pattern: &str, host: &str) -> bool {
    if pattern == host {
        return true;
    }
    match pattern.strip_prefix("*.") {
        Some(suffix) if !suffix.is_empty() => host
            .split_once('.')
            .is_some_and(|(label, rest)| !label.is_empty() && rest == suffix),
        _ => false,
    }
}

/// Il file con MAC di `part` porta il file personalizzato: il file con le
/// password (`<mac>-yggdrasil.cfg` per Poly, il file principale per gli
/// altri; spec §7.1).
pub fn is_custom_part(vendor: Vendor, part: FilePart) -> bool {
    match part {
        FilePart::Main => vendor != Vendor::Poly,
        FilePart::PolyPhone => vendor == Vendor::Poly,
    }
}

/// Tenant per le variabili `tenant.slug` e `tenant.name` dei template.
#[derive(Debug, Clone, Copy)]
pub struct TenantNames<'a> {
    pub slug: &'a str,
    pub name: &'a str,
}

/// File con MAC che il file personalizzato modifica: `<mac>-yggdrasil.cfg`
/// per Poly, il file principale per gli altri.
pub fn custom_part_file(profile: &PhoneProfile) -> GeneratedFile {
    generate_secondary(profile).unwrap_or_else(|| generate(profile))
}

/// Applica il template `source` a `generated` (il file del telefono di
/// `profile`): rendering nel processo figlio, controllo dell'uscita e unione
/// (spec §8.5-§8.7). L'errore del template è già ripulito da password e
/// token del profilo; [`RenderFailure::Busy`] se il servizio non può
/// rendere adesso.
pub async fn apply_template(
    shared: &ProvisioningShared,
    profile: &PhoneProfile,
    label: Option<&str>,
    generated: &GeneratedFile,
    mode: TemplateMode,
    source: &str,
    tenant: TenantNames<'_>,
) -> Result<GeneratedFile, RenderFailure> {
    let vendor = profile.model.vendor;
    let req = RenderRequest {
        format: format_of(vendor),
        mode,
        source: source.to_string(),
        vars: template_vars(profile, tenant.slug, tenant.name, label),
        generated: String::from_utf8_lossy(&generated.body).into_owned(),
    };
    let merged = match render_in_child(shared, &req).await {
        Ok(rendered) => check_output(vendor, mode, &rendered)
            .and_then(|()| apply(vendor, mode, &req.generated, &rendered)),
        Err(RenderFailure::Busy) => return Err(RenderFailure::Busy),
        Err(RenderFailure::Template(error)) => Err(error),
    };
    merged
        .map(|text| GeneratedFile {
            body: text.into_bytes(),
            content_type: generated.content_type,
        })
        .map_err(|error| {
            RenderFailure::Template(TemplateError {
                line: error.line,
                message: redact(&error.message, profile),
            })
        })
}

/// Template del modello usato da [`render_phone_file`]: la versione resa e
/// il MAC del suo `last_error`, per le scritture condizionate di
/// [`note_template_failure`] e [`note_template_success`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedTemplate {
    pub updated_at: DateTime,
    pub failed_mac: Option<String>,
}

/// Esito di [`render_phone_file`].
pub struct PhoneFile {
    /// Il file da servire: con il template applicato, o il file generato.
    pub file: GeneratedFile,
    /// Errore del template (servito il file generato), già ripulito.
    pub error: Option<TemplateError>,
    /// Il template del modello, se il tenant ne ha uno per questo file.
    pub template: Option<RenderedTemplate>,
}

/// [`render_phone_file`] non riuscito.
#[derive(Debug)]
pub enum PhoneFileError {
    /// Errore dell'archivio.
    Store(TelephonyError),
    /// Il servizio non può rendere adesso ([`RenderFailure::Busy`]): né il
    /// file generato né `last_error`.
    Busy,
}

impl From<TelephonyError> for PhoneFileError {
    fn from(error: TelephonyError) -> Self {
        PhoneFileError::Store(error)
    }
}

/// File con MAC del telefono (`part`), poi il file personalizzato del
/// modello se il tenant ne ha uno (spec §8.7). Con un errore del template
/// restituisce il file generato e l'errore già ripulito da password e
/// token. `part` deve essere valido per il produttore (`PolyPhone` solo
/// per Poly).
pub async fn render_phone_file(
    shared: &ProvisioningShared,
    db: &Database,
    built: &BuiltProfile,
    part: FilePart,
    tenant: TenantNames<'_>,
) -> Result<PhoneFile, PhoneFileError> {
    let profile = &built.profile;
    let vendor = profile.model.vendor;
    let generated = match part {
        FilePart::PolyPhone => custom_part_file(profile),
        FilePart::Main => generate(profile),
    };
    let plain = |file| PhoneFile {
        file,
        error: None,
        template: None,
    };
    if !is_custom_part(vendor, part) {
        return Ok(plain(generated));
    }
    let Some(template) = get_file_template(db, vendor, profile.model.model).await? else {
        return Ok(plain(generated));
    };
    let rendered = RenderedTemplate {
        updated_at: template.updated_at,
        failed_mac: template.last_error.map(|failure| failure.mac),
    };
    match apply_template(
        shared,
        profile,
        built.label.as_deref(),
        &generated,
        template.mode,
        &template.source,
        tenant,
    )
    .await
    {
        Ok(file) => Ok(PhoneFile {
            file,
            error: None,
            template: Some(rendered),
        }),
        Err(RenderFailure::Template(error)) => Ok(PhoneFile {
            file: generated,
            error: Some(error),
            template: Some(rendered),
        }),
        Err(RenderFailure::Busy) => Err(PhoneFileError::Busy),
    }
}

/// Registra l'errore del file personalizzato su un telefono vero (spec
/// §8.7): un `warn` con tenant, modello e MAC (mai sorgente né valori) e
/// `last_error` sul template, solo se è ancora la versione resa
/// (`template.updated_at`; al massimo una scrittura al minuto, salvo un
/// messaggio diverso). Un errore dell'archivio resta nel log.
pub async fn note_template_failure(
    db: &Database,
    tenant: &str,
    profile: &PhoneProfile,
    template: &RenderedTemplate,
    error: &TemplateError,
) {
    let model = profile.model;
    tracing::warn!(
        "file personalizzato non valido per il telefono {} ({}) del tenant {tenant}: \
         servito il file generato",
        profile.mac.display(),
        template_id(model.vendor, model.model),
    );
    if let Err(store) = record_template_failure(
        db,
        &template_id(model.vendor, model.model),
        template.updated_at,
        &profile.mac,
        &error.to_string(),
        DateTime::now(),
    )
    .await
    {
        tracing::error!(
            "errore del file personalizzato di {} non registrato: {store}",
            template_id(model.vendor, model.model)
        );
    }
}

/// Rendering riuscito su un telefono vero: se `last_error` del template è
/// di questo telefono, lo toglie (una scrittura solo in quel caso, e solo
/// se il template è ancora la versione resa). Senza, l'avviso del dettaglio
/// resterebbe fino al salvataggio successivo.
pub async fn note_template_success(
    db: &Database,
    profile: &PhoneProfile,
    template: &RenderedTemplate,
) {
    if template.failed_mac.as_deref() != Some(profile.mac.as_str()) {
        return;
    }
    let model = profile.model;
    let id = template_id(model.vendor, model.model);
    if let Err(store) = clear_template_failure(db, &id, template.updated_at, &profile.mac).await {
        tracing::error!("errore del file personalizzato di {id} non tolto: {store}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_telephony::provisioning::{
        EffectiveSettings, Mac, ProvLanguage, Ringtone, Transport, Vendor, find_model,
    };

    #[test]
    fn built_profile_debug_hides_secrets() {
        let password = "Segreta-Linea-2-xyz";
        let token = "Zq3vN8kT1xWp6yR2mB5cH9dF4gJ7sL0a";
        let built = BuiltProfile {
            profile: PhoneProfile {
                mac: Mac::parse("805ec0aa1601").unwrap(),
                model: find_model(Vendor::Yealink, "T54W").unwrap(),
                accounts: vec![LineAccount {
                    line: 2,
                    account: Account {
                        number: "102".into(),
                        display_name: "Anna".into(),
                        sip_username: "acme-102".into(),
                        sip_password: password.into(),
                    },
                    transport: Transport::Udp,
                    port: SIP_PORT,
                    srtp: yggdrasil_telephony::sip_tls::Srtp::Off,
                }],
                sip_host: "sip.example.it".into(),
                sip_port: SIP_PORT,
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
            },
            warnings: Vec::new(),
            keys_origin: KeysOrigin::None,
            label: Some("Reception".into()),
            firmware_source: FirmwareSource::None,
            firmware_warning: None,
        };
        for text in [format!("{built:?}"), format!("{built:#?}")] {
            assert!(!text.contains(password), "{text}");
            assert!(!text.contains(token), "{text}");
            assert!(text.contains("acme-102"), "{text}");
        }
    }

    #[test]
    fn cert_covers_host_rules() {
        let sans = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(cert_covers_host(
            &sans(&["sip.example.it"]),
            "SIP.example.it."
        ));
        assert!(cert_covers_host(
            &sans(&["DNS:*.example.it"]),
            "sip.example.it"
        ));
        assert!(!cert_covers_host(&sans(&["*.example.it"]), "example.it"));
        assert!(!cert_covers_host(
            &sans(&["*.example.it"]),
            "a.b.example.it"
        ));
        assert!(!cert_covers_host(
            &sans(&["altro.example.it"]),
            "sip.example.it"
        ));
        // Un IP solo come SAN IP.
        assert!(cert_covers_host(&sans(&["IP:192.0.2.1"]), "192.0.2.1"));
        assert!(cert_covers_host(&sans(&["192.0.2.1"]), "192.0.2.1"));
        assert!(!cert_covers_host(&sans(&["DNS:192.0.2.1"]), "192.0.2.1"));
        assert!(!cert_covers_host(
            &sans(&["IP:192.0.2.1"]),
            "sip.example.it"
        ));
        assert!(cert_covers_host(
            &sans(&["IP Address:2001:db8::1"]),
            "[2001:db8::1]"
        ));
        assert!(!cert_covers_host(&sans(&["sip.example.it"]), ""));
    }
}
