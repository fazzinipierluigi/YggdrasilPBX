//! Telefoni e provisioning sul canale locale (Fase 3, pezzo 1).
//!
//! Chiamano direttamente il servizio condiviso (`services::phones`), lo
//! stesso della REST: nessuna seconda logica. I permessi sono quelli delle
//! rotte REST, controllati sulla sessione del canale:
//!
//! - elenco: `Phones: Elenco`;
//! - dettaglio (con l'anteprima mascherata), impostazioni, sconosciuti:
//!   `Phones: Lettura`;
//! - creazione, modifica, cancellazione, salvataggio delle impostazioni,
//!   rotazione del token, cancellazione di uno sconosciuto: `Phones:
//!   Scrittura`.
//!
//! La password SIP non esce mai di qui; il token solo nell'URL di chi ha
//! `Phones: Scrittura` (senza, il servizio lo maschera). Gli errori del
//! servizio diventano i testi condivisi di `yggdrasil_ui::phones`: il testo
//! del dominio non esce mai. Dalla TUI non c'è IP: l'audit di piattaforma
//! parte con `ip: None`.

use crate::services::ServiceError;
use crate::services::phones as service;
use crate::services::security::PlatformCtx;
use crate::tenant::TenantContext;
use crate::ui_manage::{Entity, also_allowed, app_state, manage_error, require_platform};
use crate::ui_manage::{require_tenant, tenant_call};
use serde::Serialize;
use serde_json::Value;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_telephony::provisioning::{
    PhoneInput, PlatformProvisioning, ProvLanguage, SettingsInput, Transport, Vendor,
};
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::phones::{
    FIELDS, INVALID_LANGUAGE, INVALID_MODEL, INVALID_TRANSPORT, INVALID_VENDOR, conflict_message,
    invalid_message, is_known_model, parse_mac, parse_networks, validate_label, validate_resync,
};
use yggdrasil_ui::server::{
    NOT_FOUND, PhoneForm, PlatformProvisioningForm, ProvisioningForm, SERVICE_UNAVAILABLE,
};

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Phones,
        level,
    }
}

pub const PHONES_ELENCO: RequiredPermission = permission(Level::Elenco);
pub const PHONES_LETTURA: RequiredPermission = permission(Level::Lettura);
pub const PHONES_SCRITTURA: RequiredPermission = permission(Level::Scrittura);

/// Messaggio mostrato per un errore del servizio.
fn phones_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::Invalid { field, .. } | ServiceError::ReferenceMissing { field, .. } => {
            // Il messaggio del dominio può contenere il valore: solo il campo
            // nel log.
            tracing::info!("valore non valido nel campo {field}");
            let message = invalid_message(field);
            if FIELDS.contains(&field) {
                ManageError::at(field, message)
            } else {
                ManageError::general(message)
            }
        }
        ServiceError::Conflict { field, .. } => ManageError::at(field, conflict_message(field)),
        ServiceError::NotFound => ManageError::general(NOT_FOUND),
        other => manage_error(other, Entity::Settings).1,
    }
}

fn json<T: Serialize>(value: T) -> Result<Value, ManageError> {
    serde_json::to_value(value).map_err(|_| {
        tracing::error!("risposta dei telefoni non serializzabile");
        ManageError::general(SERVICE_UNAVAILABLE)
    })
}

fn json_of<T: Serialize>(result: Result<T, ServiceError>) -> Result<Value, ManageError> {
    json(result.map_err(phones_error)?)
}

fn text(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// Telefono dai campi del modulo, con gli stessi controlli e testi della
/// pagina web; `path_mac` è il MAC della modifica.
fn phone_input(form: PhoneForm, path_mac: Option<&str>) -> Result<PhoneInput, ManageError> {
    let mac = parse_mac(path_mac.unwrap_or(&form.mac))
        .map_err(|message| ManageError::at("mac", message))?;
    let vendor: Vendor = serde_json::from_value(Value::String(form.vendor.clone()))
        .map_err(|_| ManageError::at("vendor", INVALID_VENDOR))?;
    if !is_known_model(&form.vendor, &form.model) {
        return Err(ManageError::at("model", INVALID_MODEL));
    }
    let transport = match form.transport.trim() {
        "" | "udp" => Transport::Udp,
        "tcp" => Transport::Tcp,
        _ => return Err(ManageError::at("transport", INVALID_TRANSPORT)),
    };
    validate_label(&form.label).map_err(|message| ManageError::at("label", message))?;
    Ok(PhoneInput {
        mac,
        vendor,
        model: form.model,
        extension: text(&form.extension),
        transport,
        label: text(&form.label),
    })
}

fn settings_input(form: ProvisioningForm) -> Result<SettingsInput, ManageError> {
    let resync_min = validate_resync(&form.resync_min)
        .map_err(|message| ManageError::at("resync_min", message))?;
    let language: ProvLanguage = serde_json::from_value(Value::String(form.language))
        .map_err(|_| ManageError::at("language", INVALID_LANGUAGE))?;
    let networks =
        parse_networks(&form.networks).map_err(|message| ManageError::at("networks", message))?;
    Ok(SettingsInput {
        sip_host: text(&form.sip_host),
        resync_min,
        language,
        networks,
    })
}

fn platform_input(form: PlatformProvisioningForm) -> PlatformProvisioning {
    PlatformProvisioning {
        public_url: text(&form.public_url),
        sip_host: text(&form.sip_host),
        allow_plain_http: form.allow_plain_http.trim() == "true",
    }
}

fn tenant_context(
    state: &crate::tenant::AppState,
    slug: yggdrasil_db::TenantSlug,
) -> TenantContext {
    TenantContext {
        db: state.mongo.tenant(&slug),
        slug,
    }
}

/// Dettaglio del telefono con l'anteprima mascherata.
async fn detail(
    state: &crate::tenant::AppState,
    tenant: &TenantContext,
    mac: &str,
) -> Result<Value, ManageError> {
    let detail = service::get(state, tenant, mac)
        .await
        .map_err(phones_error)?;
    let preview = service::preview(state, tenant, mac)
        .await
        .map_err(phones_error)?;
    let mut value = json(detail)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("preview".to_string(), Value::String(preview));
    }
    Ok(value)
}

/// Esegue una `Op` dei telefoni o del provisioning con il servizio condiviso.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    match op {
        Op::PhonesList => {
            let (state, tenant) = tenant_call(&t, PHONES_ELENCO).await?;
            json_of(service::list(&state, &tenant).await)
        }
        Op::PhoneGet { mac } => {
            let (state, tenant) = tenant_call(&t, PHONES_LETTURA).await?;
            detail(&state, &tenant, &mac).await
        }
        Op::PhoneCreate { input } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            let input = phone_input(input, None)?;
            json_of(service::create(&state, &tenant, &user.user_id, input).await)
        }
        Op::PhoneUpdate { mac, input } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            let input = phone_input(input, Some(&mac))?;
            json_of(service::update(&state, &tenant, &user.user_id, &mac, input).await)
        }
        Op::PhoneDelete { mac } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            json_of(service::delete(&state, &tenant, &user.user_id, &mac).await)
        }
        Op::ProvisioningGet => {
            let (state, tenant) = tenant_call(&t, PHONES_LETTURA).await?;
            // Senza `Scrittura` il servizio maschera il token nell'URL.
            let can_write = also_allowed(&state, &t, PHONES_SCRITTURA).await;
            json_of(service::settings(&state, &tenant, can_write).await)
        }
        Op::ProvisioningSet { input } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            let input = settings_input(input)?;
            json_of(service::save_settings(&state, &tenant, &user.user_id, input).await)
        }
        Op::ProvisioningRotate { immediate } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            json_of(service::rotate(&state, &tenant, &user.user_id, immediate).await)
        }
        Op::ProvisioningUnknownList => {
            let (state, tenant) = tenant_call(&t, PHONES_LETTURA).await?;
            json_of(service::unknown(&state, &tenant).await)
        }
        Op::ProvisioningUnknownDelete { mac } => {
            let user = require_tenant(&t, PHONES_SCRITTURA).await?;
            let state = app_state()?;
            let tenant = tenant_context(&state, user.tenant);
            json_of(service::delete_unknown(&state, &tenant, &user.user_id, &mac).await)
        }
        Op::PlatformProvisioningGet => {
            require_platform().await?;
            let state = app_state()?;
            json_of(service::platform(&state).await)
        }
        Op::PlatformProvisioningSet { input } => {
            let admin = require_platform().await?;
            let state = app_state()?;
            let ctx = PlatformCtx { admin, ip: None };
            json_of(service::save_platform(&state, &ctx, platform_input(input)).await)
        }
        // Le altre operazioni non passano da qui.
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
