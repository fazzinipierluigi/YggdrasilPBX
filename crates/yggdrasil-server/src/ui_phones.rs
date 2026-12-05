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
    Entity, also_allowed, app_state, fail, redirect_to, rejected_field, require_platform,
    require_tenant,
};
use mongodb::bson::DateTime;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::provisioning::{
    FetchScheme, KeyWarning, PhoneInput, PlatformProvisioning, ProvLanguage, SettingsInput,
    Transport, Vendor,
};
use yggdrasil_ui::phones::{
    self as texts, INVALID_LANGUAGE, INVALID_MODEL, INVALID_TRANSPORT, INVALID_VENDOR,
    conflict_message, invalid_message, is_known_model, parse_mac, parse_networks, validate_label,
    validate_resync,
};
use yggdrasil_ui::server::{
    ExtensionSlot, FetchRow, ManageError, ManageFuture, PhoneDetailView, PhoneForm,
    PhoneFormOptions, PhoneRow, PhonesBackend, PhonesView, PlatformProvisioningForm,
    PlatformProvisioningView, ProvisioningForm, ProvisioningSettingsView, RefusedRow,
    UnknownPhoneRow,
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
};

/// Pagina dei telefoni dopo un'azione riuscita, con la scheda e l'esito
/// (`?scheda=…&esito=…`, valori fissi letti da
/// `yggdrasil_ui::pages::phones::phones_notice`).
fn done_path(slug: &str, tab: &str, outcome: &str) -> String {
    format!("/{slug}/admin/phones?scheda={tab}&esito={outcome}")
}

// ------------------------------------------------------- conversioni ----

fn unix(at: Option<DateTime>) -> Option<i64> {
    at.map(|at| at.timestamp_millis().div_euclid(1000))
}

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
    }
}

fn transport_name(transport: Transport) -> &'static str {
    match transport {
        Transport::Udp => "udp",
        Transport::Tcp => "tcp",
    }
}

fn language_name(language: ProvLanguage) -> &'static str {
    match language {
        ProvLanguage::It => "it",
        ProvLanguage::En => "en",
    }
}

fn warning_name(warning: &PhoneWarning) -> &'static str {
    match warning {
        PhoneWarning::ProvisioningOff => "provisioning_spento",
        PhoneWarning::FetchedOverHttp => "scaricato_in_http",
        PhoneWarning::OutsideAllowedNetworks => "fuori_reti_ammesse",
        PhoneWarning::NeverFetched => "mai_scaricato",
        // Il dettaglio con posizione e motivo arriva con la pagina dei tasti (Task 13).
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
        last_fetch_unix: unix(row.last_fetch_at),
        last_fetch_ip: row.last_fetch_ip,
        last_fetch_scheme: row.last_fetch_scheme.map(|s| scheme_name(s).to_string()),
    }
}

fn fetch_row(fetch: FetchView) -> FetchRow {
    FetchRow {
        at_unix: unix(fetch.at).unwrap_or_default(),
        ip: fetch.ip,
        file: fetch.file,
        user_agent: fetch.user_agent,
        scheme: scheme_name(fetch.scheme).to_string(),
    }
}

fn refused_row(refused: RefusedView) -> RefusedRow {
    RefusedRow {
        at_unix: unix(refused.at).unwrap_or_default(),
        ip: refused.ip,
    }
}

fn unknown_row(row: UnknownRow) -> UnknownPhoneRow {
    UnknownPhoneRow {
        mac: row.mac,
        vendor_hint: row.vendor_hint.map(|v| vendor_name(v).to_string()),
        model_hint: row.model_hint,
        ip: row.ip,
        user_agent: row.user_agent,
        first_seen_unix: unix(row.first_seen),
        last_seen_unix: unix(row.last_seen),
        count: row.count,
    }
}

fn settings_view(view: ProvisioningView) -> ProvisioningSettingsView {
    ProvisioningSettingsView {
        url: view.url,
        url_masked: view.url_masked,
        enabled: view.enabled,
        previous_until_unix: unix(view.previous_until),
        sip_host: view.sip_host.unwrap_or_default(),
        resync_min: view.resync_min,
        language: language_name(view.language).to_string(),
        networks: view.networks,
    }
}

fn detail_view(detail: PhoneDetail, preview: String) -> PhoneDetailView {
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
        preview,
    }
}

// ------------------------------------------------------------ errori ----

/// Esito del servizio dei telefoni nei messaggi condivisi (anche per il
/// canale della TUI).
pub(crate) fn phones_fail(error: ServiceError) -> ManageError {
    match &error {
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
    if !is_known_model(&form.vendor, &form.model) {
        return Err(rejected_field("model", INVALID_MODEL));
    }
    let transport = match form.transport.as_str() {
        "" | "udp" => Transport::Udp,
        "tcp" => Transport::Tcp,
        _ => return Err(rejected_field("transport", INVALID_TRANSPORT)),
    };
    validate_label(&form.label).map_err(|message| rejected_field("label", message))?;
    let extension = form.extension.trim();
    let label = form.label.trim();
    Ok(PhoneInput {
        mac,
        vendor,
        model: form.model,
        extension: (!extension.is_empty()).then(|| extension.to_string()),
        transport,
        label: (!label.is_empty()).then(|| label.to_string()),
        extra_lines: None,
        expansion_modules: None,
        overrides: None,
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
    let sip_host = form.sip_host.trim();
    Ok(SettingsInput {
        sip_host: (!sip_host.is_empty()).then(|| sip_host.to_string()),
        resync_min,
        language,
        networks,
        timezone: None,
        time_format: None,
        ringtone: None,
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

/// Utente autorizzato con `required`, stato dell'app, contesto del suo
/// tenant e id dell'utente per l'audit.
async fn user_call(
    tenant: &str,
    required: RequiredPermission,
) -> Result<(AppState, TenantContext, String), ManageError> {
    let user = require_tenant(tenant, required).await?;
    let state = app_state()?;
    let db = state.mongo.tenant(&user.tenant);
    Ok((
        state,
        TenantContext {
            slug: user.tenant,
            db,
        },
        user.user_id,
    ))
}

// ---------------------------------------------------------- telefoni ----

fn list(tenant: String) -> ManageFuture<PhonesView> {
    Box::pin(async move {
        let (state, context, _) = user_call(&tenant, PHONES_ELENCO).await?;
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
        let (state, context, _) = user_call(&tenant, PHONES_LETTURA).await?;
        let detail = match service::get(&state, &context, &mac).await {
            Ok(detail) => detail,
            Err(ServiceError::NotFound) => return Ok(None),
            Err(error) => return Err(phones_fail(error)),
        };
        let preview = service::preview(&state, &context, &mac)
            .await
            .map_err(phones_fail)?;
        Ok(Some(detail_view(detail, preview)))
    })
}

fn connect_url(tenant: String) -> ManageFuture<Option<String>> {
    Box::pin(async move {
        let (state, context, _) = user_call(&tenant, PHONES_LETTURA).await?;
        // Sempre mascherato: la pagina del telefono non porta il token.
        let view = service::settings(&state, &context, false)
            .await
            .map_err(phones_fail)?;
        Ok(view.url)
    })
}

fn form_options(tenant: String, mac: String) -> ManageFuture<PhoneFormOptions> {
    Box::pin(async move {
        let (state, context, _) = user_call(&tenant, PHONES_SCRITTURA).await?;
        let phones = service::list(&state, &context).await.map_err(phones_fail)?;
        let own = parse_mac(&mac).ok();
        let current = own.as_ref().and_then(|own| {
            phones
                .iter()
                .find(|phone| &phone.mac == own)
                .and_then(|phone| phone.extension.clone())
        });
        let extensions = extension_service::list_extensions(&state, &context)
            .await
            .map_err(phones_fail)?;
        let slots = extensions
            .into_iter()
            .filter_map(|extension| {
                let used = phones
                    .iter()
                    .filter(|phone| phone.extension.as_deref() == Some(extension.number.as_str()))
                    .count();
                let used = u8::try_from(used).unwrap_or(u8::MAX);
                let mine = current.as_deref() == Some(extension.number.as_str());
                (mine || used < extension.max_devices).then_some(ExtensionSlot {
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
        let (state, context, user) = user_call(&tenant, PHONES_SCRITTURA).await?;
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
        let (state, context, user) = user_call(&tenant, PHONES_SCRITTURA).await?;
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
        let (state, context, user) = user_call(&tenant, PHONES_SCRITTURA).await?;
        service::delete(&state, &context, &user, &mac)
            .await
            .map_err(phones_fail)?;
        redirect_to(&done_path(context.slug.as_str(), "telefoni", "eliminato"));
        Ok(())
    })
}

fn unknown(tenant: String) -> ManageFuture<Vec<UnknownPhoneRow>> {
    Box::pin(async move {
        let (state, context, _) = user_call(&tenant, PHONES_LETTURA).await?;
        let rows = service::unknown(&state, &context)
            .await
            .map_err(phones_fail)?;
        Ok(rows.into_iter().map(unknown_row).collect())
    })
}

fn unknown_delete(tenant: String, mac: String) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context, user) = user_call(&tenant, PHONES_SCRITTURA).await?;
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
        let (state, context, _) = user_call(&tenant, PHONES_LETTURA).await?;
        let can_write = also_allowed(&state, context.slug.as_str(), PHONES_SCRITTURA).await;
        let view = service::settings(&state, &context, can_write)
            .await
            .map_err(phones_fail)?;
        Ok(settings_view(view))
    })
}

fn settings_save(tenant: String, form: ProvisioningForm) -> ManageFuture<()> {
    Box::pin(async move {
        let (state, context, user) = user_call(&tenant, PHONES_SCRITTURA).await?;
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
        let (state, context, user) = user_call(&tenant, PHONES_SCRITTURA).await?;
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

fn of_extension(tenant: String, number: String) -> ManageFuture<Vec<PhoneRow>> {
    Box::pin(async move {
        let (state, context, _) = user_call(&tenant, PHONES_ELENCO).await?;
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
