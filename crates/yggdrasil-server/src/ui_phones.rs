//! Backend delle server function dei telefoni e del provisioning
//! (`yggdrasil_ui::server::phones`, Fase 3, pezzo 1): controllo d'accesso
//! sul tenant dell'argomento (modulo `Phones`) o sessione di piattaforma,
//! poi lo stesso servizio della REST ([`crate::services::phones`]).
//!
//! I campi del modulo si convalidano qui con i testi condivisi
//! (`yggdrasil_ui::phones`); gli esiti del servizio diventano messaggi
//! dell'elenco chiuso, mai il testo del dominio. La password SIP e il token
//! non escono: l'anteprima è già mascherata dal servizio e l'URL con il
//! token va solo a chi ha `Phones: Scrittura` (scheda Impostazioni).

use crate::services::ServiceError;
use crate::services::extensions as extension_service;
use crate::services::phones::{
    self as service, FetchView, PhoneDetail, PhoneRow as ServicePhoneRow, PhoneWarning,
    ProvisioningView, RefusedView, UnknownRow,
};
use crate::tenant::{AppState, TenantContext};
use crate::ui_manage::{
    Entity, TenantGuard, app_state, fail, redirect_to, rejected_field, require_platform,
    tenant_guard,
};
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::provisioning::custom::{TemplateError, TemplateMode};
use yggdrasil_telephony::provisioning::{
    DeviceKind, EffectiveSettings, ExtraLine, FetchScheme, Key, KeyAction, KeyContext, KeyError,
    KeyKind, KeyWarning, MODELS, ModelInfo, PhoneInput, PhoneOverrides, PlatformProvisioning,
    ProvLanguage, ResolvedKey, Ringtone, ServiceCode, SettingsInput, TimeFormat, Transport, Vendor,
    find_model, key_context, validate_keys,
};
use yggdrasil_telephony::provisioning::{FirmwareSource, FirmwareStatus, FirmwareWarning, Mac};
use yggdrasil_ui::phones::{
    self as texts, INVALID_LANGUAGE, INVALID_MODEL, INVALID_TRANSPORT, INVALID_VENDOR,
    conflict_message, invalid_message, parse_mac, parse_networks, validate_label, validate_resync,
};
use yggdrasil_ui::server::{
    DhcpHintView, DirectoryFetchRow, DirectoryForm, DirectoryFormatRow, DirectorySettingsView,
    DirectoryUrlRow, EffectiveKeyRow, EffectiveLineRow, EffectiveSettingsView, ExpansionView,
    ExtensionSlot, ExtraLineRow, FetchRow, FileTemplateEditorView, FileTemplateRowView,
    FirmwareRowView, KeyChoices, KeyErrorRow, KeyExtension, KeyRow, KeyTemplateRow,
    KeyTemplateView, KeyWarningRow, KeysForm, ListenerStatusView, ManageError, ManageFuture,
    ModelView, OverridesForm, PhoneDetailView, PhoneFirmwareView, PhoneForm, PhoneFormOptions,
    PhoneKeysView, PhoneRow, PhonesBackend, PhonesView, PlatformProvisioningForm,
    PlatformProvisioningView, ProvisioningForm, ProvisioningSettingsView, RefusedRow,
    TemplateErrorRow, TemplateFailureRow, TemplatePreviewView, TemplateSaveOutcome, TftpForm,
    TftpSettingsView, UnknownPhoneRow,
};

pub const PHONES_ELENCO: RequiredPermission = RequiredPermission {
    module: Module::Phones,
    level: Level::Elenco,
};
pub const PHONES_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::Phones,
    level: Level::Lettura,
};
pub const PHONES_SCRITTURA: RequiredPermission = RequiredPermission {
    module: Module::Phones,
    level: Level::Scrittura,
};

pub const BACKEND: PhonesBackend = PhonesBackend {
    list,
    get,
    connect_url,
    form_options,
    create,
    update,
    delete,
    unknown,
    unknown_delete,
    settings,
    settings_save,
    rotate,
    of_extension,
    platform,
    platform_save,
    tftp,
    tftp_save,
    models,
    keys,
    keys_save,
    templates,
    template,
    template_save,
    template_delete,
    files,
    file,
    file_save,
    file_preview,
    file_delete,
    firmware,
    firmware_choice,
    directory,
    directory_save,
};

/// Pagina dei telefoni dopo un'azione riuscita, con la scheda e l'esito
/// (`?scheda=…&esito=…`, valori fissi letti da
/// `yggdrasil_ui::pages::phones::phones_notice`).
fn done_path(slug: &str, tab: &str, outcome: &str) -> String {
    format!("/{slug}/admin/phones?scheda={tab}&esito={outcome}")
}

// ------------------------------------------------------- conversioni ----

fn vendor_name(vendor: Vendor) -> &'static str {
    match vendor {
        Vendor::Yealink => "yealink",
        Vendor::Snom => "snom",
        Vendor::Grandstream => "grandstream",
        Vendor::Fanvil => "fanvil",
        Vendor::Poly => "poly",
        Vendor::Gigaset => "gigaset",
    }
}

fn scheme_name(scheme: FetchScheme) -> &'static str {
    match scheme {
        FetchScheme::Http => "http",
        FetchScheme::Https => "https",
        FetchScheme::Tftp => "tftp",
    }
}

fn transport_name(transport: Transport) -> &'static str {
    match transport {
        Transport::Udp => "udp",
        Transport::Tcp => "tcp",
        Transport::Tls => "tls",
    }
}

fn language_name(language: ProvLanguage) -> &'static str {
    match language {
        ProvLanguage::It => "it",
        ProvLanguage::En => "en",
    }
}

fn time_format_name(format: Option<TimeFormat>) -> &'static str {
    match format {
        Some(TimeFormat::H24) => "h24",
        Some(TimeFormat::H12) => "h12",
        None => "",
    }
}

fn ringtone_name(ringtone: Ringtone) -> &'static str {
    match ringtone {
        Ringtone::Default => "default",
        Ringtone::Ring1 => "ring1",
        Ringtone::Ring2 => "ring2",
        Ringtone::Ring3 => "ring3",
        Ringtone::Ring4 => "ring4",
        Ringtone::Ring5 => "ring5",
    }
}

fn overrides_form(overrides: &PhoneOverrides) -> OverridesForm {
    OverridesForm {
        language: overrides.language.map_or("", language_name).to_string(),
        timezone: overrides.timezone.clone().unwrap_or_default(),
        time_format: time_format_name(overrides.time_format).to_string(),
        ringtone: overrides.ringtone.map_or("", ringtone_name).to_string(),
    }
}

fn effective_view(effective: &EffectiveSettings) -> EffectiveSettingsView {
    EffectiveSettingsView {
        language: language_name(effective.language).to_string(),
        timezone: effective.timezone.clone(),
        time_format: time_format_name(effective.time_format).to_string(),
        ringtone: ringtone_name(effective.ringtone).to_string(),
    }
}

/// Avviso dei tasti con la posizione (anche per il canale della TUI).
pub(crate) fn key_warning_row(warning: &KeyWarning) -> KeyWarningRow {
    let row = |kind: &str| KeyWarningRow {
        kind: kind.to_string(),
        module: None,
        index: None,
        line: None,
        reason: None,
    };
    match warning {
        KeyWarning::Orphan {
            module,
            index,
            reason,
        } => KeyWarningRow {
            module: Some(*module),
            index: Some(*index),
            reason: Some(reason.clone()),
            ..row("tasto_orfano")
        },
        KeyWarning::LineWithoutExtension { index, line } => KeyWarningRow {
            module: Some(0),
            index: Some(*index),
            line: Some(*line),
            ..row("linea_senza_interno")
        },
        KeyWarning::ModuleNotMounted { module } => KeyWarningRow {
            module: Some(*module),
            ..row("modulo_non_montato")
        },
        KeyWarning::QueueCodeWithoutQueues { index } => KeyWarningRow {
            module: Some(0),
            index: Some(*index),
            ..row("codice_coda_senza_code")
        },
    }
}

fn warning_name(warning: &PhoneWarning) -> &'static str {
    match warning {
        PhoneWarning::ProvisioningOff => "provisioning_spento",
        PhoneWarning::FetchedOverHttp => "scaricato_in_http",
        PhoneWarning::OutsideAllowedNetworks => "fuori_reti_ammesse",
        PhoneWarning::NeverFetched => "mai_scaricato",
        PhoneWarning::TemplateInvalid => "file_personalizzato_non_valido",
        PhoneWarning::SecureConfigRefused => "cifrato_rifiutato_in_chiaro",
        PhoneWarning::CertificateHostMismatch => "certificato_non_copre_host",
        PhoneWarning::DirectoryTruncated => "rubrica_tagliata",
        PhoneWarning::DirectoryNeverFetched => "rubrica_mai_scaricata",
        PhoneWarning::Firmware(_) => "firmware_mancante",
        // Il dettaglio con posizione e motivo è in `key_warnings`.
        PhoneWarning::Key(KeyWarning::Orphan { .. }) => "tasto_orfano",
        PhoneWarning::Key(KeyWarning::LineWithoutExtension { .. }) => "linea_senza_interno",
        PhoneWarning::Key(KeyWarning::ModuleNotMounted { .. }) => "modulo_non_montato",
        PhoneWarning::Key(KeyWarning::QueueCodeWithoutQueues { .. }) => "codice_coda_senza_code",
    }
}

fn phone_row(row: ServicePhoneRow) -> PhoneRow {
    PhoneRow {
        mac: row.mac,
        vendor: vendor_name(row.vendor).to_string(),
        model: row.model,
        extension: row.extension,
        label: row.label,
        last_fetch_unix: row.last_fetch_at.map(crate::ui_manage::unix_seconds),
        last_fetch_ip: row.last_fetch_ip,
        last_fetch_scheme: row.last_fetch_scheme.map(|s| scheme_name(s).to_string()),
        last_directory_unix: row.last_directory_at.map(crate::ui_manage::unix_seconds),
    }
}

fn fetch_row(fetch: FetchView) -> FetchRow {
    FetchRow {
        at_unix: fetch
            .at
            .map(crate::ui_manage::unix_seconds)
            .unwrap_or_default(),
        ip: fetch.ip,
        file: fetch.file,
        user_agent: fetch.user_agent,
        scheme: scheme_name(fetch.scheme).to_string(),
    }
}

fn refused_row(refused: RefusedView) -> RefusedRow {
    RefusedRow {
        at_unix: refused
            .at
            .map(crate::ui_manage::unix_seconds)
            .unwrap_or_default(),
        ip: refused.ip,
        reason: refused.reason.map(|reason| {
            match reason {
                yggdrasil_telephony::provisioning::RefusedReason::PlainHttp => "plain_http",
                yggdrasil_telephony::provisioning::RefusedReason::SecureConfigOverHttp => {
                    "secure_config_over_http"
                }
                yggdrasil_telephony::provisioning::RefusedReason::SecureConfigOverTftp => {
                    "secure_config_over_tftp"
                }
            }
            .to_string()
        }),
    }
}

fn unknown_row(row: UnknownRow) -> UnknownPhoneRow {
    UnknownPhoneRow {
        mac: row.mac,
        vendor_hint: row.vendor_hint.map(|v| vendor_name(v).to_string()),
        model_hint: row.model_hint,
        ip: row.ip,
        user_agent: row.user_agent,
        first_seen_unix: row.first_seen.map(crate::ui_manage::unix_seconds),
        last_seen_unix: row.last_seen.map(crate::ui_manage::unix_seconds),
        count: row.count,
    }
}

fn settings_view(view: ProvisioningView) -> ProvisioningSettingsView {
    ProvisioningSettingsView {
        url: view.url,
        url_masked: view.url_masked,
        enabled: view.enabled,
        previous_until_unix: view.previous_until.map(crate::ui_manage::unix_seconds),
        sip_host: view.sip_host.unwrap_or_default(),
        resync_min: view.resync_min,
        language: language_name(view.language).to_string(),
        networks: view.networks,
        timezone: view.timezone.unwrap_or_default(),
        time_format: time_format_name(view.time_format).to_string(),
        ringtone: ringtone_name(view.ringtone).to_string(),
        tftp_url: view.tftp_url,
        dhcp: view
            .dhcp
            .into_iter()
            .map(|hint| DhcpHintView {
                option: hint.option,
                vendors: hint
                    .vendors
                    .into_iter()
                    .map(|vendor| vendor_name(vendor).to_string())
                    .collect(),
                value: hint.value,
                note: hint.note,
                assumption: hint.assumption,
            })
            .collect(),
    }
}

fn detail_view(detail: PhoneDetail, preview: String, with_template: bool) -> PhoneDetailView {
    let preview_without_template =
        !with_template && detail.file_template != service::FileTemplateKind::None;
    PhoneDetailView {
        phone: phone_row(detail.phone),
        transport: transport_name(detail.transport).to_string(),
        last_fetch: detail.last_fetch.map(fetch_row),
        last_refused: detail.last_refused.map(refused_row),
        warnings: detail
            .warnings
            .iter()
            .map(|w| warning_name(w).to_string())
            .collect(),
        lines: detail
            .lines
            .iter()
            .map(|line| EffectiveLineRow {
                line: line.line,
                extension: line.extension.clone(),
                transport: transport_name(line.transport).to_string(),
                port: line.port,
                srtp: match line.srtp {
                    service::SrtpView::Off => "off",
                    service::SrtpView::Optional => "optional",
                    service::SrtpView::Mandatory => "mandatory",
                }
                .to_string(),
            })
            .collect(),
        preview,
        extra_lines: detail
            .extra_lines
            .into_iter()
            .map(|line| ExtraLineRow {
                line: line.line,
                extension: line.extension,
            })
            .collect(),
        expansion_modules: detail.expansion_modules,
        overrides: overrides_form(&detail.overrides),
        effective: effective_view(&detail.effective),
        keys_source: match detail.keys_source {
            service::KeysSource::Template => "template",
            service::KeysSource::Custom => "custom",
            service::KeysSource::None => "none",
        }
        .to_string(),
        key_warnings: detail
            .warnings
            .iter()
            .filter_map(|w| match w {
                PhoneWarning::Key(warning) => Some(key_warning_row(warning)),
                _ => None,
            })
            .collect(),
        file_template: match detail.file_template {
            service::FileTemplateKind::None => "none",
            service::FileTemplateKind::Extra => "extra",
            service::FileTemplateKind::Replace => "replace",
        }
        .to_string(),
        preview_without_template,
        missing_firmware: detail.warnings.iter().find_map(|w| match w {
            PhoneWarning::Firmware(FirmwareWarning::Missing { version }) => Some(version.clone()),
            _ => None,
        }),
        firmware: PhoneFirmwareView {
            desired: detail.firmware.desired,
            source: firmware_source_name(detail.firmware.source).to_string(),
            current: detail.firmware.current,
            status: firmware_status_name(detail.firmware.status).to_string(),
        },
        // Mai `last_personal`: il servizio non lo dà al dettaglio.
        last_directory: detail.last_directory.map(|last| DirectoryFetchRow {
            at_unix: last
                .at
                .map(crate::ui_manage::unix_seconds)
                .unwrap_or_default(),
            ip: last.ip,
            format: last.format,
            scheme: scheme_name(last.scheme).to_string(),
            entries: last.entries,
            truncated: last.truncated,
            search: last.search,
            unchanged: last.unchanged,
        }),
        directory_urls: detail.directory.map(|directory| {
            directory
                .formats
                .into_iter()
                .map(|format| DirectoryUrlRow {
                    name: format.name,
                    url: format.url,
                })
                .collect()
        }),
    }
}

/// Valore serde dell'origine del firmware.
pub(crate) fn firmware_source_name(source: FirmwareSource) -> &'static str {
    match source {
        FirmwareSource::Platform => "platform",
        FirmwareSource::Tenant => "tenant",
        FirmwareSource::Off => "off",
        FirmwareSource::None => "none",
    }
}

/// Valore serde dello stato del firmware sul telefono.
pub(crate) fn firmware_status_name(status: FirmwareStatus) -> &'static str {
    match status {
        FirmwareStatus::Aggiornato => "aggiornato",
        FirmwareStatus::DaAggiornare => "da_aggiornare",
        FirmwareStatus::Sconosciuto => "sconosciuto",
    }
}

// ------------------------------------------------------------ errori ----

/// Esito del servizio dei telefoni nei messaggi condivisi (anche per il
/// canale della TUI).
pub(crate) fn phones_fail(error: ServiceError) -> ManageError {
    match &error {
        ServiceError::Invalid { field, message }
            if let Some(shared) = crate::ui_manage::secure_sip_error(field, message) =>
        {
            crate::ui_manage::with_status(error.status(), shared)
        }
        ServiceError::Invalid { field, .. } | ServiceError::Malformed { field, .. } => {
            // Il messaggio del dominio può contenere il valore: solo il campo
            // nel log.
            tracing::info!("valore non valido nel campo {field}");
            crate::ui_manage::with_status(
                error.status(),
                ManageError::at(field, invalid_message(field)),
            )
        }
        ServiceError::ReferenceMissing { field, .. } => crate::ui_manage::with_status(
            error.status(),
            ManageError::at(field, texts::MISSING_EXTENSION),
        ),
        ServiceError::Conflict { field, .. } => crate::ui_manage::with_status(
            error.status(),
            ManageError::at(field, conflict_message(field)),
        ),
        _ => fail(error, Entity::Settings),
    }
}

/// Campi del modulo del telefono convalidati con i testi condivisi (anche
/// per il canale della TUI).
pub(crate) fn phone_input(form: PhoneForm) -> Result<PhoneInput, ManageError> {
    let mac = parse_mac(&form.mac).map_err(|message| rejected_field("mac", message))?;
    let vendor = match form.vendor.as_str() {
        "yealink" => Vendor::Yealink,
        "snom" => Vendor::Snom,
        "grandstream" => Vendor::Grandstream,
        "fanvil" => Vendor::Fanvil,
        "poly" => Vendor::Poly,
        "gigaset" => Vendor::Gigaset,
        _ => return Err(rejected_field("vendor", INVALID_VENDOR)),
    };
    if find_model(vendor, &form.model).is_none() {
        return Err(rejected_field("model", INVALID_MODEL));
    }
    let transport = match form.transport.as_str() {
        "" | "udp" => Transport::Udp,
        "tcp" => Transport::Tcp,
        "tls" => Transport::Tls,
        _ => return Err(rejected_field("transport", INVALID_TRANSPORT)),
    };
    validate_label(&form.label).map_err(|message| rejected_field("label", message))?;
    let expansion_modules = match form.expansion_modules.as_deref().map(str::trim) {
        None => None,
        Some(text) => Some(
            text.parse::<u8>()
                .map_err(|_| rejected_field("expansion_modules", texts::INVALID_EXPANSION))?,
        ),
    };
    let overrides = form.overrides.as_deref().map(overrides_input).transpose()?;
    // Una riga senza interno non è una linea; i controlli sul modello e
    // sugli interni li fa il servizio (campo `extra_lines`).
    let extra_lines = form.extra_lines.map(|rows| {
        rows.into_iter()
            .filter(|row| !row.extension.trim().is_empty())
            .map(|row| ExtraLine {
                line: row.line,
                extension: row.extension.trim().to_string(),
            })
            .collect()
    });
    let extension = form.extension.trim();
    let label = form.label.trim();
    Ok(PhoneInput {
        mac,
        vendor,
        model: form.model,
        extension: (!extension.is_empty()).then(|| extension.to_string()),
        transport,
        label: (!label.is_empty()).then(|| label.to_string()),
        extra_lines,
        expansion_modules,
        overrides,
    })
}

fn parse_time_format(text: &str) -> Result<Option<TimeFormat>, ManageError> {
    match text {
        "" => Ok(None),
        "h24" => Ok(Some(TimeFormat::H24)),
        "h12" => Ok(Some(TimeFormat::H12)),
        _ => Err(rejected_field("time_format", texts::INVALID_TIME_FORMAT)),
    }
}

fn parse_ringtone(text: &str) -> Result<Ringtone, ManageError> {
    Ok(match text {
        "default" => Ringtone::Default,
        "ring1" => Ringtone::Ring1,
        "ring2" => Ringtone::Ring2,
        "ring3" => Ringtone::Ring3,
        "ring4" => Ringtone::Ring4,
        "ring5" => Ringtone::Ring5,
        _ => return Err(rejected_field("ringtone", texts::INVALID_RINGTONE)),
    })
}

/// Override del modulo: ogni valore vuoto è «Come il tenant». Il fuso lo
/// verifica il servizio (campo `overrides`).
fn overrides_input(form: &OverridesForm) -> Result<PhoneOverrides, ManageError> {
    let language = match form.language.as_str() {
        "" => None,
        "it" => Some(ProvLanguage::It),
        "en" => Some(ProvLanguage::En),
        _ => return Err(rejected_field("overrides", texts::INVALID_OVERRIDES)),
    };
    let timezone = form.timezone.trim();
    Ok(PhoneOverrides {
        language,
        timezone: (!timezone.is_empty()).then(|| timezone.to_string()),
        time_format: parse_time_format(&form.time_format)
            .map_err(|_| rejected_field("overrides", texts::INVALID_OVERRIDES))?,
        ringtone: match form.ringtone.as_str() {
            "" => None,
            other => Some(
                parse_ringtone(other)
                    .map_err(|_| rejected_field("overrides", texts::INVALID_OVERRIDES))?,
            ),
        },
    })
}

/// Impostazioni del provisioning del tenant convalidate con i testi
/// condivisi (anche per il canale della TUI).
pub(crate) fn settings_input(form: ProvisioningForm) -> Result<SettingsInput, ManageError> {
    let resync_min = validate_resync(&form.resync_min)
        .map_err(|message| rejected_field("resync_min", message))?;
    let language = match form.language.as_str() {
        "it" => ProvLanguage::It,
        "en" => ProvLanguage::En,
        _ => return Err(rejected_field("language", INVALID_LANGUAGE)),
    };
    let networks =
        parse_networks(&form.networks).map_err(|message| rejected_field("networks", message))?;
    // Formato dell'ora del tenant non azzerabile (Ruling 19): vuoto tiene
    // il salvato. Fuso vuoto: torna a quello del tenant.
    let time_format = match form.time_format.as_deref() {
        None => None,
        Some(text) => parse_time_format(text)?,
    };
    let ringtone = form.ringtone.as_deref().map(parse_ringtone).transpose()?;
    let sip_host = form.sip_host.trim();
    Ok(SettingsInput {
        sip_host: (!sip_host.is_empty()).then(|| sip_host.to_string()),
        resync_min,
        language,
        networks,
        timezone: form.timezone.map(|zone| zone.trim().to_string()),
        time_format,
        ringtone,
    })
}

/// Provisioning di piattaforma dal modulo (anche per il canale della TUI).
pub(crate) fn platform_input(
    form: PlatformProvisioningForm,
) -> Result<PlatformProvisioning, ManageError> {
    let allow_plain_http = match form.allow_plain_http.as_str() {
        "true" => true,
        "" | "false" => false,
        _ => {
            return Err(rejected_field(
                "allow_plain_http",
                yggdrasil_ui::server::INVALID_VALUE,
            ));
        }
    };
    Ok(PlatformProvisioning {
        public_url: Some(form.public_url),
        sip_host: Some(form.sip_host),
        allow_plain_http,
    })
}

// ---------------------------------------------------------- telefoni ----

fn list(tenant: String) -> ManageFuture<PhonesView> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_ELENCO)).await?;
        let rows = service::list(&state, &context).await.map_err(phones_fail)?;
        // Stato del provisioning (piattaforma e host SIP), senza l'URL.
        let enabled = service::settings(&state, &context, false)
            .await
            .map_err(phones_fail)?
            .enabled;
        Ok(PhonesView {
            rows: rows.into_iter().map(phone_row).collect(),
            enabled,
        })
    })
}

fn get(tenant: String, mac: String) -> ManageFuture<Option<PhoneDetailView>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_LETTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let detail = match service::get(state, context, &mac).await {
            Ok(detail) => detail,
            Err(ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(phones_fail(error)),
        };
        // Il file personalizzato nell'anteprima solo con `Scrittura`
        // (Ruling 14): può contenere segreti scritti a mano.
        let with_template = guard.allowed(PHONES_SCRITTURA);
        let preview = service::preview(state, context, &mac, with_template)
            .await
            .map_err(phones_fail)?;
        Ok(Some(detail_view(detail, preview, with_template)))
    })
}

fn connect_url(tenant: String) -> ManageFuture<Option<String>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_LETTURA)).await?;
        // Sempre mascherato: la pagina del telefono non porta il token.
        let view = service::settings(&state, &context, false)
            .await
            .map_err(phones_fail)?;
        Ok(view.url)
    })
}

fn form_options(tenant: String, mac: String) -> ManageFuture<PhoneFormOptions> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        // Le linee in più occupano un posto dell'interno come la prima.
        let phones = yggdrasil_telephony::provisioning::list_phones(&context.db)
            .await
            .map_err(|error| {
                tracing::error!("elenco dei telefoni: {error}");
                fail(ServiceError::Internal, Entity::Settings)
            })?;
        let numbers = |phone: &yggdrasil_telephony::provisioning::Phone| -> Vec<String> {
            phone
                .extension
                .iter()
                .cloned()
                .chain(phone.extra_lines.iter().map(|line| line.extension.clone()))
                .collect()
        };
        let own = parse_mac(&mac).ok();
        let mine: Vec<String> = own
            .as_ref()
            .and_then(|own| {
                phones
                    .iter()
                    .find(|phone| phone.mac.display() == *own)
                    .map(numbers)
            })
            .unwrap_or_default();
        let extensions = extension_service::list_extensions(&state, &context)
            .await
            .map_err(phones_fail)?;
        let slots = extensions
            .into_iter()
            .filter_map(|extension| {
                let used = phones
                    .iter()
                    .filter(|phone| numbers(phone).contains(&extension.number))
                    .count();
                let used = u8::try_from(used).unwrap_or(u8::MAX);
                let is_mine = mine.contains(&extension.number);
                (is_mine || used < extension.max_devices).then_some(ExtensionSlot {
                    number: extension.number,
                    display_name: extension.display_name,
                    used,
                    max: extension.max_devices,
                    desk: extension.hot_desk,
                })
            })
            .collect();
        Ok(PhoneFormOptions { extensions: slots })
    })
}

fn create(tenant: String, form: PhoneForm) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let input = phone_input(form)?;
        let created = service::create(&state, &context, &user, input)
            .await
            .map_err(phones_fail)?;
        // MAC normalizzato dal servizio: sicuro nell'URL.
        redirect_to(&format!(
            "/{}/admin/phones/{}?creato=1",
            context.slug.as_str(),
            created.phone.mac
        ));
        Ok(())
    })
}

fn update(tenant: String, form: PhoneForm) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let input = phone_input(form)?;
        let mac = input.mac.clone();
        service::update(&state, &context, &user, &mac, input)
            .await
            .map_err(phones_fail)?;
        Ok(())
    })
}

fn delete(tenant: String, mac: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        service::delete(&state, &context, &user, &mac)
            .await
            .map_err(phones_fail)?;
        redirect_to(&done_path(context.slug.as_str(), "telefoni", "eliminato"));
        Ok(())
    })
}

fn unknown(tenant: String) -> ManageFuture<Vec<UnknownPhoneRow>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_LETTURA)).await?;
        let rows = service::unknown(&state, &context)
            .await
            .map_err(phones_fail)?;
        Ok(rows.into_iter().map(unknown_row).collect())
    })
}

fn unknown_delete(tenant: String, mac: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        service::delete_unknown(&state, &context, &user, &mac)
            .await
            .map_err(phones_fail)?;
        redirect_to(&done_path(
            context.slug.as_str(),
            "sconosciuti",
            "sconosciuto_tolto",
        ));
        Ok(())
    })
}

// ------------------------------------------------------ impostazioni ----

fn settings(tenant: String) -> ManageFuture<ProvisioningSettingsView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_LETTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let can_write = guard.allowed(PHONES_SCRITTURA);
        let view = service::settings(state, context, can_write)
            .await
            .map_err(phones_fail)?;
        Ok(settings_view(view))
    })
}

fn settings_save(tenant: String, form: ProvisioningForm) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let input = settings_input(form)?;
        service::save_settings(&state, &context, &user, input)
            .await
            .map_err(phones_fail)?;
        redirect_to(&done_path(
            context.slug.as_str(),
            "impostazioni",
            "impostazioni_salvate",
        ));
        Ok(())
    })
}

fn rotate(tenant: String, immediate: bool) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        service::rotate(&state, &context, &user, immediate)
            .await
            .map_err(phones_fail)?;
        redirect_to(&done_path(
            context.slug.as_str(),
            "impostazioni",
            "url_nuovo",
        ));
        Ok(())
    })
}

// ------------------------------------------- rubrica sui telefoni ----

/// Vista della card «Rubrica sui telefoni» (anche per la TUI).
pub(crate) fn directory_view(view: service::DirectorySettingsView) -> DirectorySettingsView {
    DirectorySettingsView {
        enabled: view.enabled,
        extensions: view.extensions,
        shared: view.shared,
        personal: view.personal,
        max_entries: view.max_entries,
        refresh_min: view.refresh_min,
        outside_prefix: view.outside_prefix,
        updated_unix: view.updated_at.map(crate::ui_manage::unix_seconds),
        url_masked: view.url_masked,
        formats: view
            .formats
            .into_iter()
            .map(|format| DirectoryFormatRow {
                vendor: format.vendor.map(|vendor| vendor_name(vendor).to_string()),
                url: format.url,
            })
            .collect(),
        plain_http: view.plain_http,
    }
}

/// Campi del modulo della rubrica convalidati con i testi condivisi (anche
/// per il canale della TUI): gli interruttori sono `true` o altro (spento),
/// i numeri interi; i limiti li controlla il servizio.
pub(crate) fn directory_input(
    form: DirectoryForm,
) -> Result<service::DirectorySettingsInput, ManageError> {
    let number = |field: &'static str, text: &str| {
        text.trim()
            .parse::<u32>()
            .map_err(|_| rejected_field(field, texts::directory_invalid_message(field)))
    };
    Ok(service::DirectorySettingsInput {
        enabled: form.enabled == "true",
        extensions: form.extensions == "true",
        shared: form.shared == "true",
        personal: form.personal == "true",
        max_entries: number("max_entries", &form.max_entries)?,
        refresh_min: number("refresh_min", &form.refresh_min)?,
        outside_prefix: form.outside_prefix.trim().to_string(),
    })
}

/// Esito del servizio della rubrica nei messaggi condivisi: il campo con il
/// testo dell'elenco chiuso, mai quello del dominio.
pub(crate) fn directory_fail(error: ServiceError) -> ManageError {
    match &error {
        ServiceError::Invalid { field, .. } => crate::ui_manage::with_status(
            error.status(),
            ManageError::at(field, texts::directory_invalid_message(field)),
        ),
        _ => phones_fail(error),
    }
}

fn directory(tenant: String) -> ManageFuture<DirectorySettingsView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_LETTURA)).await?;
        let (state, context) = (&guard.state, &guard.ctx);
        let can_write = guard.allowed(PHONES_SCRITTURA);
        let view = service::directory_settings(state, context, can_write)
            .await
            .map_err(phones_fail)?;
        Ok(directory_view(view))
    })
}

fn directory_save(tenant: String, form: DirectoryForm) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let input = directory_input(form)?;
        service::save_directory_settings(&state, &context, &user, input)
            .await
            .map_err(directory_fail)?;
        redirect_to(&done_path(
            context.slug.as_str(),
            "impostazioni",
            "rubrica_salvata",
        ));
        Ok(())
    })
}

fn of_extension(tenant: String, number: String) -> ManageFuture<Vec<PhoneRow>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_ELENCO)).await?;
        let rows = service::phones_of_extension(&state, &context, &number)
            .await
            .map_err(phones_fail)?;
        Ok(rows.into_iter().map(phone_row).collect())
    })
}

// -------------------------------------------------------- piattaforma ----

fn platform() -> ManageFuture<PlatformProvisioningView> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let current = service::platform(&state).await.map_err(phones_fail)?;
        Ok(PlatformProvisioningView {
            public_url: current.public_url.unwrap_or_default(),
            sip_host: current.sip_host.unwrap_or_default(),
            allow_plain_http: current.allow_plain_http,
        })
    })
}

fn platform_save(form: PlatformProvisioningForm) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = crate::ui_security::platform_ctx().await?;
        let state = app_state()?;
        let input = platform_input(form)?;
        service::save_platform(&state, &ctx, input)
            .await
            .map_err(phones_fail)?;
        redirect_to("/platform/admin/provisioning?esito=salvato");
        Ok(())
    })
}

fn tftp_view(view: crate::services::tftp::TftpView) -> TftpSettingsView {
    TftpSettingsView {
        enabled: view.config.enabled,
        port: view.config.port,
        status: ListenerStatusView {
            listening: view.listener.listening,
            error: view.listener.error,
            since_unix: view.listener.since.map(crate::ui_manage::unix_seconds),
            transfers: view.transfers,
            refused_untrusted: view.refused_untrusted,
        },
    }
}

fn tftp() -> ManageFuture<TftpSettingsView> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let view = crate::services::tftp::tftp_get(&state)
            .await
            .map_err(phones_fail)?;
        Ok(tftp_view(view))
    })
}

/// Accensione e porta del TFTP dal modulo (anche per il canale della TUI):
/// la porta vuota tiene quella corrente.
pub(crate) fn tftp_input(form: TftpForm) -> Result<(bool, Option<u16>), ManageError> {
    let enabled = match form.enabled.as_str() {
        "true" => true,
        "" | "false" => false,
        _ => {
            return Err(rejected_field(
                "enabled",
                yggdrasil_ui::server::INVALID_VALUE,
            ));
        }
    };
    let port = match form.port.trim() {
        "" => None,
        text => {
            Some(texts::parse_tftp_port(text).map_err(|message| rejected_field("port", message))?)
        }
    };
    Ok((enabled, port))
}

fn tftp_save(form: TftpForm) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = crate::ui_security::platform_ctx().await?;
        let state = app_state()?;
        let (enabled, port) = tftp_input(form)?;
        crate::services::tftp::tftp_set(&state, &ctx, enabled, port)
            .await
            .map_err(phones_fail)?;
        redirect_to("/platform/admin/provisioning?scheda=tftp&esito=salvato");
        Ok(())
    })
}

// ------------------------------------------------- catalogo e tasti ----

/// Modello del catalogo per la UI.
pub(crate) fn model_view(info: &ModelInfo) -> ModelView {
    ModelView {
        vendor: vendor_name(info.vendor).to_string(),
        model: info.model.to_string(),
        dect: info.kind == DeviceKind::DectBase,
        lines: info.lines,
        keys: info.keys,
        line_keys: info.line_keys,
        expansion: info.expansion.map(|e| ExpansionView {
            name: e.name.to_string(),
            keys: e.keys,
            max_modules: e.max_modules,
        }),
    }
}

/// Modello del catalogo dai valori della UI (produttore come nel JSON).
fn catalog_model(vendor: &str, model: &str) -> Option<&'static ModelInfo> {
    MODELS
        .iter()
        .find(|info| vendor_name(info.vendor) == vendor && info.model == model)
}

fn service_code_name(code: ServiceCode) -> &'static str {
    match code {
        ServiceCode::HotdeskLogin => "hotdesk_login",
        ServiceCode::HotdeskLogout => "hotdesk_logout",
        ServiceCode::QueueToggle => "queue_toggle",
        ServiceCode::QueuePause => "queue_pause",
        ServiceCode::Voicemail => "voicemail",
        ServiceCode::Dnd => "dnd",
    }
}

fn service_code(value: &str) -> Option<ServiceCode> {
    [
        ServiceCode::HotdeskLogin,
        ServiceCode::HotdeskLogout,
        ServiceCode::QueueToggle,
        ServiceCode::QueuePause,
        ServiceCode::Voicemail,
        ServiceCode::Dnd,
    ]
    .into_iter()
    .find(|code| service_code_name(*code) == value)
}

/// Tasto salvato come riga dell'editor (anche per il canale della TUI).
pub(crate) fn key_row(key: &Key) -> KeyRow {
    let (kind, value) = match &key.kind {
        KeyKind::Line { line } => ("line", line.to_string()),
        KeyKind::Blf { extension } => ("blf", extension.clone()),
        KeyKind::Park { slot } => ("park", slot.to_string()),
        KeyKind::SpeedDial { number } => ("speed_dial", number.clone()),
        KeyKind::Service { code } => ("service", service_code_name(*code).to_string()),
        KeyKind::Directory => ("directory", String::new()),
    };
    KeyRow {
        module: key.module,
        index: key.index,
        kind: kind.to_string(),
        value,
        label: key.label.clone().unwrap_or_default(),
    }
}

fn effective_key_row(key: &ResolvedKey) -> EffectiveKeyRow {
    let (action, value) = match &key.action {
        KeyAction::Line { line } => ("line", line.to_string()),
        KeyAction::Blf { number } => ("blf", number.clone()),
        KeyAction::SpeedDial { number } => ("speed_dial", number.clone()),
        KeyAction::Directory => ("directory", String::new()),
    };
    EffectiveKeyRow {
        module: key.module,
        index: key.index,
        action: action.to_string(),
        value,
        label: key.label.clone(),
    }
}

/// Righe dell'editor → tasti del dominio. Le righe senza tipo sono
/// posizioni vuote; un valore che non si legge è l'errore della riga.
fn keys_of_rows(rows: &[KeyRow]) -> Result<Vec<Key>, Vec<KeyErrorRow>> {
    let mut keys = Vec::new();
    let mut errors = Vec::new();
    for row in rows {
        let fail = |message: &str| KeyErrorRow {
            module: row.module,
            index: row.index,
            message: message.to_string(),
        };
        let value = row.value.trim();
        let kind = match row.kind.as_str() {
            "" => continue,
            // Il tasto della directory non ha valore (pezzo 8): un tasto
            // salvato dalla REST torna uguale dall'editor.
            "directory" => Ok(KeyKind::Directory),
            _ if value.is_empty() => Err(texts::KEY_VALUE_MISSING),
            "line" => value
                .parse::<u8>()
                .map(|line| KeyKind::Line { line })
                .map_err(|_| texts::KEY_LINE_MISSING),
            "blf" => Ok(KeyKind::Blf {
                extension: value.to_string(),
            }),
            "park" => value
                .parse::<u32>()
                .map(|slot| KeyKind::Park { slot })
                .map_err(|_| texts::KEY_SLOT_MISSING),
            "speed_dial" => {
                texts::validate_speed_dial(value).map(|number| KeyKind::SpeedDial { number })
            }
            "service" => service_code(value)
                .map(|code| KeyKind::Service { code })
                .ok_or(texts::KEY_SERVICE_INVALID),
            _ => Err(texts::KEY_KIND_INVALID),
        };
        let label = texts::validate_key_label(&row.label);
        match (kind, label) {
            (Ok(kind), Ok(label)) => keys.push(Key {
                module: row.module,
                index: row.index,
                kind,
                label,
            }),
            (Err(message), _) | (_, Err(message)) => errors.push(fail(message)),
        }
    }
    if errors.is_empty() {
        Ok(keys)
    } else {
        Err(errors)
    }
}

/// Errori per posizione come un solo errore del campo `keys` (per la TUI):
/// «Tasto N: messaggio», separati da `; `, con gli stessi testi del
/// pannello web.
pub(crate) fn key_errors_error(rows: &[KeyErrorRow]) -> ManageError {
    let message = rows
        .iter()
        .map(|row| texts::key_error_text(row.module, row.index, &row.message))
        .collect::<Vec<_>>()
        .join("; ");
    ManageError::at("keys", &message)
}

/// Posizione esistente sul modello con `modules` moduli montati.
fn position_exists(model: &ModelInfo, modules: u8, module: u8, index: u16) -> bool {
    if module == 0 {
        return (1..=model.keys).contains(&index);
    }
    let usable = model.expansion.map_or(0, |e| modules.min(e.max_modules));
    model
        .expansion
        .is_some_and(|e| module <= usable && (1..=e.keys).contains(&index))
}

/// Errori del dominio → messaggi dell'elenco chiuso, scelti dal tasto della
/// posizione (mai dal testo del dominio, che può contenere il valore).
fn key_error_rows(
    model: &ModelInfo,
    modules: u8,
    keys: &[Key],
    ctx: &KeyContext,
    errors: &[KeyError],
) -> Vec<KeyErrorRow> {
    let mut rows: Vec<KeyErrorRow> = Vec::new();
    for error in errors {
        if rows
            .iter()
            .any(|row| row.module == error.module && row.index == error.index)
        {
            continue;
        }
        let at: Vec<&Key> = keys
            .iter()
            .filter(|k| k.module == error.module && k.index == error.index)
            .collect();
        let message = if model.kind == DeviceKind::DectBase {
            texts::DECT_NO_KEYS
        } else if !position_exists(model, modules, error.module, error.index) {
            texts::KEY_POSITION_MISSING
        } else if at.len() > 1 {
            texts::KEY_DUPLICATE
        } else {
            match at.first().map(|k| &k.kind) {
                Some(KeyKind::Line { line }) if *line == 0 || *line > model.lines => {
                    texts::KEY_LINE_MISSING
                }
                Some(KeyKind::Line { .. }) if error.module > 0 || error.index > model.line_keys => {
                    texts::KEY_LINE_NOT_ALLOWED
                }
                Some(KeyKind::Blf { extension }) if !ctx.extensions.contains_key(extension) => {
                    texts::KEY_EXTENSION_MISSING
                }
                Some(KeyKind::Park { slot }) if !ctx.park_slots.contains(slot) => {
                    texts::KEY_SLOT_MISSING
                }
                Some(KeyKind::SpeedDial { number })
                    if texts::validate_speed_dial(number).is_err() =>
                {
                    texts::INVALID_SPEED_DIAL
                }
                _ => texts::INVALID_KEY_LABEL,
            }
        };
        rows.push(KeyErrorRow {
            module: error.module,
            index: error.index,
            message: message.to_string(),
        });
    }
    rows
}

/// Valori dei Select dell'editor.
fn key_choices(ctx: &KeyContext) -> KeyChoices {
    let mut extensions: Vec<KeyExtension> = ctx
        .extensions
        .iter()
        .map(|(number, name)| KeyExtension {
            number: number.clone(),
            display_name: name.clone(),
        })
        .collect();
    extensions.sort_by(|a, b| {
        (a.number.len(), a.number.as_str()).cmp(&(b.number.len(), b.number.as_str()))
    });
    let mut park_slots: Vec<u32> = ctx.park_slots.iter().copied().collect();
    park_slots.sort_unstable();
    KeyChoices {
        extensions,
        park_slots,
        has_queues: ctx.has_queues,
    }
}

async fn context_of(context: &TenantContext) -> Result<KeyContext, ManageError> {
    key_context(&context.db).await.map_err(|error| {
        tracing::error!("lettura del contesto dei tasti: {error}");
        fail(ServiceError::Internal, Entity::Settings)
    })
}

fn models(tenant: String) -> ManageFuture<Vec<ModelView>> {
    Box::pin(async move {
        tenant_guard(&tenant, Some(PHONES_ELENCO)).await?;
        Ok(MODELS.iter().map(model_view).collect())
    })
}

/// Tasti del modello del tenant per `info` (vuoto se non ne ha uno).
async fn template_keys(
    state: &AppState,
    context: &TenantContext,
    info: &ModelInfo,
) -> Result<Vec<Key>, ManageError> {
    Ok(
        service::template(state, context, vendor_name(info.vendor), info.model)
            .await
            .map_err(phones_fail)?
            .map(|template| template.keys)
            .unwrap_or_default(),
    )
}

fn keys(tenant: String, mac: String) -> ManageFuture<PhoneKeysView> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_LETTURA)).await?;
        let detail = service::get(&state, &context, &mac)
            .await
            .map_err(phones_fail)?;
        let info = find_model(detail.phone.vendor, &detail.phone.model)
            .ok_or_else(|| ManageError::at("model", INVALID_MODEL))?;
        let view = service::keys(&state, &context, &mac)
            .await
            .map_err(phones_fail)?;
        let template = template_keys(&state, &context, info).await?;
        let ctx = context_of(&context).await?;
        Ok(PhoneKeysView {
            mode: match view.mode {
                service::KeysMode::Inherit => "inherit",
                service::KeysMode::Custom => "custom",
            }
            .to_string(),
            keys: view.keys.iter().map(key_row).collect(),
            template: template.iter().map(key_row).collect(),
            effective: view.effective.iter().map(effective_key_row).collect(),
            warnings: view.warnings.iter().map(key_warning_row).collect(),
            model: model_view(info),
            modules: detail.expansion_modules,
            choices: key_choices(&ctx),
        })
    })
}

/// Tasti salvati di un telefono: il MAC, la vista del servizio e, per la
/// copia dal modello, i tasti del modello non copiati.
pub(crate) struct SavedKeys {
    pub mac: String,
    pub view: service::PhoneKeysView,
    /// Posizioni del modello che il telefono non usa (moduli non montati,
    /// interni o slot che non esistono più), con il testo dell'elenco
    /// chiuso; vuoto fuori dalla copia.
    pub skipped: Vec<KeyErrorRow>,
}

/// Tasti del modello del tenant che il telefono usa, e quelli che salta
/// con il motivo: come il telefono che segue il modello salta i tasti dei
/// moduli che non ha e quelli orfani, la copia non li porta con sé.
async fn copy_of_template(
    state: &AppState,
    context: &TenantContext,
    info: &ModelInfo,
    modules: u8,
) -> Result<(Vec<Key>, Vec<KeyErrorRow>), ManageError> {
    let template = template_keys(state, context, info).await?;
    let ctx = context_of(context).await?;
    let errors = match validate_keys(info, modules, &template, &ctx) {
        Ok(_) => return Ok((template, Vec::new())),
        Err(errors) => errors,
    };
    let skipped = key_error_rows(info, modules, &template, &ctx, &errors);
    let kept = template
        .into_iter()
        .filter(|key| {
            !errors
                .iter()
                .any(|error| (error.module, error.index) == (key.module, key.index))
        })
        .collect();
    Ok((kept, skipped))
}

/// Salva i tasti di un telefono dalle righe del modulo condiviso (pannello
/// web e TUI): `Ok(Ok(salvati))` se salvati, `Ok(Err(righe))` con gli
/// errori per posizione (testi dell'elenco chiuso). `copy` salva come tasti
/// propri i tasti del modello che il telefono usa e riporta gli altri in
/// `skipped`, senza fallire.
pub(crate) async fn save_phone_keys(
    state: &AppState,
    context: &TenantContext,
    user: &str,
    mac: &str,
    form: KeysForm,
) -> Result<Result<SavedKeys, Vec<KeyErrorRow>>, ManageError> {
    let detail = service::get(state, context, mac)
        .await
        .map_err(phones_fail)?;
    let info = find_model(detail.phone.vendor, &detail.phone.model)
        .ok_or_else(|| ManageError::at("model", INVALID_MODEL))?;
    let mut skipped = Vec::new();
    let (mode, keys) = match form.mode.as_str() {
        "inherit" => (service::KeysMode::Inherit, None),
        "custom" => match keys_of_rows(&form.keys) {
            Ok(keys) => (service::KeysMode::Custom, Some(keys)),
            Err(rows) => return Ok(Err(rows)),
        },
        "copy" => {
            let (keys, rows) =
                copy_of_template(state, context, info, detail.expansion_modules).await?;
            skipped = rows;
            (service::KeysMode::Custom, Some(keys))
        }
        _ => return Err(rejected_field("mode", texts::INVALID_KEYS_MODE)),
    };
    let sent = keys.clone().unwrap_or_default();
    let input = service::KeysInput { mode, keys };
    match service::set_keys(state, context, user, mac, input).await {
        Ok(view) => Ok(Ok(SavedKeys {
            mac: detail.phone.mac.to_string(),
            view,
            skipped,
        })),
        Err(ServiceError::KeyErrors(errors)) => {
            let ctx = context_of(context).await?;
            Ok(Err(key_error_rows(
                info,
                detail.expansion_modules,
                &sent,
                &ctx,
                &errors,
            )))
        }
        Err(error) => Err(phones_fail(error)),
    }
}

fn keys_save(tenant: String, mac: String, form: KeysForm) -> ManageFuture<Vec<KeyErrorRow>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let saved = match save_phone_keys(&state, &context, &user, &mac, form).await? {
            Ok(saved) => saved,
            Err(rows) => return Ok(rows),
        };
        let mut path = format!(
            "/{}/admin/phones/{}?scheda=tasti&esito=tasti_salvati",
            context.slug.as_str(),
            saved.mac,
        );
        let skipped = texts::skipped_query(&saved.skipped);
        if !skipped.is_empty() {
            path.push_str("&non_copiati=");
            path.push_str(&skipped);
        }
        redirect_to(&path);
        Ok(Vec::new())
    })
}

fn templates(tenant: String) -> ManageFuture<Vec<KeyTemplateRow>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_LETTURA)).await?;
        let saved = service::templates(&state, &context)
            .await
            .map_err(phones_fail)?;
        Ok(MODELS
            .iter()
            .filter(|info| info.kind != DeviceKind::DectBase)
            .map(|info| {
                let row = saved
                    .iter()
                    .find(|row| row.vendor == info.vendor && row.model == info.model);
                KeyTemplateRow {
                    vendor: vendor_name(info.vendor).to_string(),
                    model: info.model.to_string(),
                    keys: row.map_or(0, |row| u32::try_from(row.keys).unwrap_or(u32::MAX)),
                    phones: row.map_or(0, |row| u32::try_from(row.phones).unwrap_or(u32::MAX)),
                }
            })
            .collect())
    })
}

fn template(
    tenant: String,
    vendor: String,
    model: String,
) -> ManageFuture<Option<KeyTemplateView>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_LETTURA)).await?;
        let Some(info) = catalog_model(&vendor, &model).filter(|i| i.kind != DeviceKind::DectBase)
        else {
            return Ok(None);
        };
        let saved = service::template(&state, &context, &vendor, &model)
            .await
            .map_err(phones_fail)?;
        let ctx = context_of(&context).await?;
        Ok(Some(KeyTemplateView {
            model: model_view(info),
            keys: saved
                .as_ref()
                .map(|t| t.keys.iter().map(key_row).collect())
                .unwrap_or_default(),
            updated_at_unix: saved.and_then(|t| t.updated_at.map(crate::ui_manage::unix_seconds)),
            choices: key_choices(&ctx),
        }))
    })
}

/// Salva il modello dei tasti `vendor`/`model` dalle righe del modulo
/// condiviso (pannello web e TUI): `Ok(Err(righe))` con gli errori per
/// posizione (testi dell'elenco chiuso).
pub(crate) async fn save_template(
    state: &AppState,
    context: &TenantContext,
    user: &str,
    vendor: &str,
    model: &str,
    rows: &[KeyRow],
) -> Result<Result<service::TemplateView, Vec<KeyErrorRow>>, ManageError> {
    let Some(info) = catalog_model(vendor, model).filter(|i| i.kind != DeviceKind::DectBase) else {
        return Err(rejected_field("model", texts::INVALID_TEMPLATE_MODEL));
    };
    let keys = match keys_of_rows(rows) {
        Ok(keys) => keys,
        Err(rows) => return Ok(Err(rows)),
    };
    match service::put_template(state, context, user, vendor, model, keys.clone()).await {
        Ok(view) => Ok(Ok(view)),
        Err(ServiceError::KeyErrors(errors)) => {
            let ctx = context_of(context).await?;
            let modules = info.expansion.map_or(0, |e| e.max_modules);
            Ok(Err(key_error_rows(info, modules, &keys, &ctx, &errors)))
        }
        Err(ServiceError::Invalid { field: "model", .. }) => {
            Err(rejected_field("model", texts::INVALID_TEMPLATE_MODEL))
        }
        Err(error) => Err(phones_fail(error)),
    }
}

fn template_save(
    tenant: String,
    vendor: String,
    model: String,
    rows: Vec<KeyRow>,
) -> ManageFuture<Vec<KeyErrorRow>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        if let Err(rows) = save_template(&state, &context, &user, &vendor, &model, &rows).await? {
            return Ok(rows);
        }
        redirect_to(&format!(
            "/{}/admin/phones/templates/{vendor}/{model}?esito=modello_salvato",
            context.slug.as_str(),
        ));
        Ok(Vec::new())
    })
}

fn template_delete(tenant: String, vendor: String, model: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        match service::delete_template(&state, &context, &user, &vendor, &model).await {
            Ok(()) => {}
            Err(ServiceError::NotFound) => {
                return Err(ManageError::at("model", texts::TEMPLATE_MISSING));
            }
            Err(error) => return Err(phones_fail(error)),
        }
        redirect_to(&done_path(
            context.slug.as_str(),
            "modelli",
            "modello_eliminato",
        ));
        Ok(())
    })
}

// ------------------------------------- file personalizzati e firmware ----

fn file_mode_name(mode: TemplateMode) -> &'static str {
    match mode {
        TemplateMode::Extra => "extra",
        TemplateMode::Replace => "replace",
    }
}

/// Modo del modulo con i testi condivisi.
fn parse_file_mode(text: &str) -> Result<TemplateMode, ManageError> {
    match text.trim() {
        "extra" => Ok(TemplateMode::Extra),
        "replace" => Ok(TemplateMode::Replace),
        _ => Err(rejected_field("mode", texts::INVALID_FILE_MODE)),
    }
}

fn template_error_rows(errors: &[TemplateError]) -> Vec<TemplateErrorRow> {
    errors
        .iter()
        .map(|error| TemplateErrorRow {
            line: error.line,
            message: error.message.clone(),
        })
        .collect()
}

/// Esito del servizio dei file personalizzati: un modello fuori catalogo
/// con il testo condiviso, il resto come gli altri telefoni.
fn files_fail(error: ServiceError) -> ManageError {
    match error {
        ServiceError::Invalid { field: "mac", .. } => {
            rejected_field("mac", texts::PREVIEW_PHONE_INVALID)
        }
        ServiceError::Invalid { .. } => rejected_field("model", texts::INVALID_FILE_MODEL),
        error => phones_fail(error),
    }
}

fn files(tenant: String) -> ManageFuture<Vec<FileTemplateRowView>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_LETTURA)).await?;
        let saved = service::file_templates(&state, &context)
            .await
            .map_err(phones_fail)?;
        let phones = service::list(&state, &context).await.map_err(phones_fail)?;
        Ok(MODELS
            .iter()
            .filter_map(|info| {
                let template = saved
                    .iter()
                    .find(|row| row.vendor == info.vendor && row.model == info.model);
                let count = phones
                    .iter()
                    .filter(|p| p.vendor == info.vendor && p.model == info.model)
                    .count();
                (template.is_some() || count > 0).then(|| FileTemplateRowView {
                    vendor: vendor_name(info.vendor).to_string(),
                    model: info.model.to_string(),
                    mode: template.map(|t| file_mode_name(t.mode).to_string()),
                    updated_at_unix: template
                        .and_then(|t| t.updated_at.map(crate::ui_manage::unix_seconds)),
                    error: template.is_some_and(|t| t.error),
                    phones: u32::try_from(count).unwrap_or(u32::MAX),
                })
            })
            .collect())
    })
}

fn file(
    tenant: String,
    vendor: String,
    model: String,
) -> ManageFuture<Option<FileTemplateEditorView>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let Some(info) = catalog_model(&vendor, &model) else {
            return Ok(None);
        };
        let saved = service::file_template(&state, &context, &vendor, &model)
            .await
            .map_err(files_fail)?;
        let phones = service::list(&state, &context)
            .await
            .map_err(phones_fail)?
            .into_iter()
            .filter(|p| p.vendor == info.vendor && p.model == info.model)
            .map(|p| p.mac)
            .collect();
        Ok(Some(match saved {
            Some(saved) => FileTemplateEditorView {
                model: model_view(info),
                saved: true,
                mode: file_mode_name(saved.mode).to_string(),
                source: saved.source,
                updated_at_unix: saved.updated_at.map(crate::ui_manage::unix_seconds),
                last_error: saved.last_error.map(|failure| TemplateFailureRow {
                    at_unix: failure.at.map(crate::ui_manage::unix_seconds),
                    mac: failure.mac,
                    message: failure.message,
                }),
                phones,
            },
            None => FileTemplateEditorView {
                model: model_view(info),
                saved: false,
                mode: "extra".to_string(),
                source: String::new(),
                updated_at_unix: None,
                last_error: None,
                phones,
            },
        }))
    })
}

fn file_save(
    tenant: String,
    vendor: String,
    model: String,
    mode: String,
    source: String,
) -> ManageFuture<TemplateSaveOutcome> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let mode = parse_file_mode(&mode)?;
        let input = service::FileTemplateInput { mode, source };
        match service::put_file_template(&state, &context, &user, &vendor, &model, input).await {
            Ok(saved) if saved.warnings.is_empty() => {
                redirect_to(&format!(
                    "/{}/admin/phones/files/{vendor}/{model}?esito=file_salvato",
                    context.slug.as_str()
                ));
                Ok(TemplateSaveOutcome::default())
            }
            Ok(saved) => Ok(TemplateSaveOutcome {
                errors: Vec::new(),
                warnings: saved.warnings,
            }),
            Err(ServiceError::TemplateErrors(errors)) => Ok(TemplateSaveOutcome {
                errors: template_error_rows(&errors),
                warnings: Vec::new(),
            }),
            Err(error) => Err(files_fail(error)),
        }
    })
}

fn file_preview(
    tenant: String,
    vendor: String,
    model: String,
    mode: String,
    source: String,
    mac: String,
) -> ManageFuture<TemplatePreviewView> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let mode = parse_file_mode(&mode)?;
        let mac = match mac.trim() {
            "" => None,
            text => Some(
                Mac::parse(text)
                    .map_err(|_| rejected_field("mac", texts::PREVIEW_PHONE_MISSING))?,
            ),
        };
        let input = service::FileTemplateInput { mode, source };
        match service::preview_file_template(&state, &context, &vendor, &model, input, mac).await {
            Ok(preview) => Ok(TemplatePreviewView {
                text: preview.text,
                errors: template_error_rows(&preview.errors),
                warnings: preview.warnings,
            }),
            Err(ServiceError::NotFound) => Err(crate::ui_manage::with_status(
                axum::http::StatusCode::NOT_FOUND,
                ManageError::at("mac", texts::PREVIEW_PHONE_MISSING),
            )),
            Err(error) => Err(files_fail(error)),
        }
    })
}

fn file_delete(tenant: String, vendor: String, model: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        match service::delete_file_template(&state, &context, &user, &vendor, &model).await {
            Ok(()) => {}
            Err(ServiceError::NotFound) => {
                return Err(crate::ui_manage::with_status(
                    axum::http::StatusCode::NOT_FOUND,
                    ManageError::at("model", texts::FILE_TEMPLATE_MISSING),
                ));
            }
            Err(error) => return Err(files_fail(error)),
        }
        redirect_to(&done_path(
            context.slug.as_str(),
            "file",
            "file_ripristinato",
        ));
        Ok(())
    })
}

/// Riga della scheda «Firmware» (anche per il canale della TUI).
pub(crate) fn firmware_row_view(row: service::FirmwareRow) -> FirmwareRowView {
    let (choice, choice_version) = match row.choice {
        service::FirmwareChoiceInput::Platform => ("platform", None),
        service::FirmwareChoiceInput::Off => ("off", None),
        service::FirmwareChoiceInput::Version { version } => ("version", Some(version)),
    };
    FirmwareRowView {
        vendor: vendor_name(row.vendor).to_string(),
        model: row.model,
        platform_default: row.platform_default,
        choice: choice.to_string(),
        choice_version,
        effective: row.effective,
        source: firmware_source_name(row.source).to_string(),
        missing: row
            .warning
            .map(|FirmwareWarning::Missing { version }| version),
        available: row.available,
        phones: u32::try_from(row.phones).unwrap_or(u32::MAX),
        outdated: u32::try_from(row.outdated).unwrap_or(u32::MAX),
    }
}

fn firmware(tenant: String) -> ManageFuture<Vec<FirmwareRowView>> {
    Box::pin(async move {
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = tenant_guard(&tenant, Some(PHONES_LETTURA)).await?;
        Ok(service::firmware(&state, &context)
            .await
            .map_err(phones_fail)?
            .into_iter()
            .map(firmware_row_view)
            .collect())
    })
}

fn firmware_choice(
    tenant: String,
    vendor: String,
    model: String,
    choice: String,
) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(PHONES_SCRITTURA)).await?;
        let user = guard.user_id().to_string();
        let TenantGuard {
            state,
            ctx: context,
            ..
        } = guard;
        let invalid = || rejected_field("choice", texts::INVALID_FIRMWARE_CHOICE);
        let (kind, version) = texts::parse_choice(&choice).map_err(|_| invalid())?;
        if !texts::vendor_has_firmware(vendor.trim()) {
            return Err(rejected_field("choice", texts::NO_FIRMWARE_VENDOR));
        }
        let input = match (kind, version) {
            ("off", _) => service::FirmwareChoiceInput::Off,
            ("version", Some(version)) => service::FirmwareChoiceInput::Version { version },
            _ => service::FirmwareChoiceInput::Platform,
        };
        match service::set_firmware_choice(&state, &context, &user, &vendor, &model, input).await {
            Ok(_) => {}
            Err(ServiceError::Invalid { field: "model", .. }) => {
                return Err(rejected_field("model", texts::INVALID_FILE_MODEL));
            }
            Err(ServiceError::Invalid {
                field: "vendor", ..
            }) => {
                return Err(rejected_field("choice", texts::NO_FIRMWARE_VENDOR));
            }
            Err(ServiceError::Invalid { .. }) => return Err(invalid()),
            Err(error) => return Err(phones_fail(error)),
        }
        redirect_to(&done_path(
            context.slug.as_str(),
            "firmware",
            "firmware_scelto",
        ));
        Ok(())
    })
}
