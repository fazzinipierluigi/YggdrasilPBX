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
//!   Scrittura`;
//! - rubrica sui telefoni (pezzo 8): lettura con `Phones: Lettura`,
//!   salvataggio con `Phones: Scrittura`; nessuna operazione sulla scelta
//!   personale degli utenti (la TUI è la console dell'amministratore);
//! - catalogo dei modelli (pezzo 2): `Phones: Elenco`; tasti del telefono e
//!   modelli dei tasti: `Phones: Lettura` per leggerli, `Phones: Scrittura`
//!   per salvarli o cancellarli;
//! - file personalizzati e firmware (pezzo 3): elenco dei file e firmware
//!   per modello con `Phones: Lettura`; sorgente, anteprima del template
//!   salvato, ritorno al file generato e scelta del firmware con `Phones:
//!   Scrittura` (chi ha solo `Lettura` non vede mai la sorgente né un suo
//!   frammento, Ruling 32). Nessuna scrittura della sorgente né
//!   caricamento di firmware dalla TUI (spec §14). Libreria, predefiniti e
//!   cancellazione dei firmware dalla sessione di piattaforma, con il
//!   servizio `services::firmware` della REST.
//!
//! I tasti arrivano come le righe del modulo condiviso (`KeyRow`, testo) e
//! si salvano con le stesse funzioni del pannello web
//! (`crate::ui_phones::save_phone_keys`, `save_template`): stessa
//! conversione e stessi errori per posizione (testi dell'elenco chiuso, mai
//! quelli del dominio), che qui diventano un errore del campo `keys`
//! («Tasto N: messaggio», separati da `; `).
//!
//! La password SIP non esce mai di qui; il token solo nell'URL di chi ha
//! `Phones: Scrittura` (senza, il servizio lo maschera). Gli errori del
//! servizio diventano i testi condivisi di `yggdrasil_ui::phones`: il testo
//! del dominio non esce mai. Permessi, convalida dei moduli ed errori sono
//! quelli del pannello web (`crate::ui_phones`), in un punto solo. Dalla TUI non c'è IP: l'audit di piattaforma
//! parte con `ip: None`.

use crate::services::ServiceError;
use crate::services::firmware;
use crate::services::phones as service;
use crate::services::security::PlatformCtx;
use crate::services::tftp as tftp_service;
use crate::tenant::TenantContext;
use crate::ui_manage::with_status;
use crate::ui_manage::{TenantGuard, app_state, require_platform, tenant_guard};
use crate::ui_phones::{
    PHONES_ELENCO, PHONES_LETTURA, PHONES_SCRITTURA, directory_fail, directory_input,
    directory_view, key_errors_error, phone_input, phones_fail as phones_error, platform_input,
    save_phone_keys, save_template, settings_input, tftp_input,
};
use serde::Serialize;
use serde_json::Value;
use yggdrasil_telephony::provisioning::Mac;
use yggdrasil_tui::{FirmwareChoice, ManageError, Op};
use yggdrasil_ui::phones as texts;
use yggdrasil_ui::server::{
    KeyErrorRow, ListenerStatusView, PhoneForm, SERVICE_UNAVAILABLE, TftpForm, TftpSettingsView,
};

fn json<T: Serialize>(value: T) -> Result<Value, ManageError> {
    serde_json::to_value(value).map_err(|_| {
        tracing::error!("risposta dei telefoni non serializzabile");
        ManageError::general(SERVICE_UNAVAILABLE)
    })
}

fn json_of<T: Serialize>(result: Result<T, ServiceError>) -> Result<Value, ManageError> {
    json(result.map_err(phones_error)?)
}

/// Dettaglio del telefono con l'anteprima mascherata: il file
/// personalizzato applicato solo con `with_template` (`Phones: Scrittura`,
/// Ruling 14); senza, `preview_without_template` dice se il modello ne ha
/// uno attivo.
async fn detail(
    state: &crate::tenant::AppState,
    tenant: &TenantContext,
    mac: &str,
    with_template: bool,
) -> Result<Value, ManageError> {
    let detail = service::get(state, tenant, mac)
        .await
        .map_err(phones_error)?;
    let preview = service::preview(state, tenant, mac, with_template)
        .await
        .map_err(phones_error)?;
    let without_template =
        !with_template && detail.file_template != service::FileTemplateKind::None;
    let mut value = json(detail)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("preview".to_string(), Value::String(preview));
        object.insert(
            "preview_without_template".to_string(),
            Value::Bool(without_template),
        );
    }
    Ok(value)
}

/// Esito di un salvataggio dei tasti: la vista del servizio, o gli errori
/// per posizione del pannello web come un solo errore del campo `keys`.
fn saved<T: Serialize>(
    result: Result<Result<T, Vec<KeyErrorRow>>, ManageError>,
) -> Result<Value, ManageError> {
    match result? {
        Ok(view) => json(view),
        Err(rows) => Err(key_errors_error(&rows)),
    }
}

/// Stato del TFTP nella vista della UI e della TUI.
fn tftp_view(view: tftp_service::TftpView) -> TftpSettingsView {
    TftpSettingsView {
        enabled: view.config.enabled,
        port: view.config.port,
        status: ListenerStatusView {
            listening: view.listener.listening,
            error: view.listener.error,
            since_unix: view
                .listener
                .since
                .map(|at| at.timestamp_millis().div_euclid(1000)),
            transfers: view.transfers,
            refused_untrusted: view.refused_untrusted,
        },
    }
}

fn general(error: &ServiceError, message: &str) -> ManageError {
    with_status(error.status(), ManageError::general(message))
}

fn at(error: &ServiceError, field: &str, message: &str) -> ManageError {
    with_status(error.status(), ManageError::at(field, message))
}

/// Il file personalizzato non c'è (più): il testo condiviso.
fn file_missing() -> ManageError {
    general(&ServiceError::NotFound, texts::FILE_TEMPLATE_MISSING)
}

/// Anteprima del file personalizzato salvato per il telefono d'esempio o
/// per il telefono `mac` del modello.
async fn file_preview(
    state: &crate::tenant::AppState,
    tenant: &TenantContext,
    vendor: &str,
    model: &str,
    mac: Option<String>,
) -> Result<Value, ManageError> {
    let mac = match mac.as_deref().map(str::trim).filter(|mac| !mac.is_empty()) {
        Some(mac) => Some(Mac::parse(mac).map_err(|_| ManageError::at("mac", texts::INVALID_MAC))?),
        None => None,
    };
    let saved = service::file_template(state, tenant, vendor, model)
        .await
        .map_err(phones_error)?
        .ok_or_else(file_missing)?;
    let input = service::FileTemplateInput {
        mode: saved.mode,
        source: saved.source,
    };
    match service::preview_file_template(state, tenant, vendor, model, input, mac).await {
        Ok(preview) => json(preview),
        Err(error @ ServiceError::NotFound) => Err(at(&error, "mac", texts::PREVIEW_PHONE_MISSING)),
        Err(error @ ServiceError::Invalid { field: "mac", .. }) => {
            Err(at(&error, "mac", texts::PREVIEW_PHONE_INVALID))
        }
        Err(error) => Err(phones_error(error)),
    }
}

/// Errori della scelta del firmware: Fanvil (nessun firmware dal
/// provisioning) e una versione che la libreria non ha per il modello.
fn choice_error(error: ServiceError) -> ManageError {
    match &error {
        ServiceError::Invalid {
            field: "vendor", ..
        } => at(&error, "choice", texts::NO_FIRMWARE_VENDOR),
        ServiceError::Invalid {
            field: "version", ..
        } => at(&error, "choice", texts::INVALID_FIRMWARE_CHOICE),
        _ => phones_error(error),
    }
}

/// La libreria con i predefiniti per modello.
async fn library(state: &crate::tenant::AppState) -> Result<Value, ManageError> {
    let view = firmware::library(state).await.map_err(phones_error)?;
    let defaults = firmware::defaults(state).await.map_err(phones_error)?;
    let mut value = json(view)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("defaults".to_string(), json(defaults.defaults)?);
    }
    Ok(value)
}

/// Errori del predefinito di piattaforma: modello fuori catalogo, Fanvil o
/// una versione che la libreria non ha per il modello.
fn default_error(error: ServiceError) -> ManageError {
    match &error {
        ServiceError::NotFound => at(&error, "model", texts::INVALID_MODEL),
        ServiceError::Invalid {
            field: "vendor", ..
        } => at(&error, "version", texts::NO_FIRMWARE_VENDOR),
        ServiceError::Invalid {
            field: "version", ..
        } => at(&error, "version", texts::DEFAULT_VERSION_MISSING),
        _ => phones_error(error),
    }
}

/// Errori della cancellazione: voce sparita, o in uso con chi la usa
/// (`piattaforma yealink/T54W`, `tenant acme (yealink/T57W)`, come il 409
/// della REST).
fn delete_error(error: ServiceError) -> ManageError {
    match &error {
        ServiceError::NotFound => general(&error, texts::FIRMWARE_ENTRY_MISSING),
        ServiceError::InUse { by } => general(
            &error,
            &format!("{} {}", texts::FIRMWARE_IN_USE, by.join(", ")),
        ),
        _ => phones_error(error),
    }
}

/// Esegue una `Op` dei telefoni o del provisioning con il servizio condiviso.
pub(super) async fn run(op: Op, t: String) -> Result<Value, ManageError> {
    match op {
        Op::PhonesList => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(PHONES_ELENCO)).await?;
            json_of(service::list(&state, &tenant).await)
        }
        Op::PhoneGet { mac } => {
            let guard = tenant_guard(&t, Some(PHONES_LETTURA)).await?;
            let (state, tenant) = (&guard.state, &guard.ctx);
            let with_template = guard.allowed(PHONES_SCRITTURA);
            detail(state, tenant, &mac, with_template).await
        }
        Op::PhoneCreate { input } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            let input = phone_input(input)?;
            json_of(service::create(&state, &tenant, &user.user_id, input).await)
        }
        Op::PhoneUpdate { mac, input } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            // Il MAC è quello del telefono modificato, non del modulo.
            let input = phone_input(PhoneForm {
                mac: mac.clone(),
                ..input
            })?;
            json_of(service::update(&state, &tenant, &user.user_id, &mac, input).await)
        }
        Op::PhoneDelete { mac } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            json_of(service::delete(&state, &tenant, &user.user_id, &mac).await)
        }
        Op::ProvisioningGet => {
            let guard = tenant_guard(&t, Some(PHONES_LETTURA)).await?;
            let (state, tenant) = (&guard.state, &guard.ctx);
            // Senza `Scrittura` il servizio maschera il token nell'URL.
            let can_write = guard.allowed(PHONES_SCRITTURA);
            json_of(service::settings(state, tenant, can_write).await)
        }
        Op::ProvisioningSet { input } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            let input = settings_input(input)?;
            json_of(service::save_settings(&state, &tenant, &user.user_id, input).await)
        }
        // Rubrica sui telefoni (pezzo 8): la vista e gli errori del pannello.
        Op::DirectorySettingsGet => {
            let guard = tenant_guard(&t, Some(PHONES_LETTURA)).await?;
            let (state, tenant) = (&guard.state, &guard.ctx);
            let can_write = guard.allowed(PHONES_SCRITTURA);
            let view = service::directory_settings(state, tenant, can_write)
                .await
                .map_err(phones_error)?;
            json(directory_view(view))
        }
        Op::DirectorySettingsSet { settings } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            let input = directory_input(settings)?;
            let view = service::save_directory_settings(&state, &tenant, &user.user_id, input)
                .await
                .map_err(directory_fail)?;
            json(directory_view(view))
        }
        Op::ProvisioningRotate { immediate } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            json_of(service::rotate(&state, &tenant, &user.user_id, immediate).await)
        }
        Op::ProvisioningUnknownList => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(PHONES_LETTURA)).await?;
            json_of(service::unknown(&state, &tenant).await)
        }
        Op::ProvisioningUnknownDelete { mac } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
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
            json_of(service::save_platform(&state, &ctx, platform_input(input)?).await)
        }
        Op::TftpGet => {
            require_platform().await?;
            let state = app_state()?;
            let view = tftp_service::tftp_get(&state).await.map_err(phones_error)?;
            json(tftp_view(view))
        }
        Op::TftpSet { enabled, port } => {
            let admin = require_platform().await?;
            let state = app_state()?;
            let ctx = PlatformCtx { admin, ip: None };
            // Gli stessi controlli e messaggi del modulo del pannello.
            let (enabled, port) = tftp_input(TftpForm {
                enabled: enabled.to_string(),
                port: port.map(|port| port.to_string()).unwrap_or_default(),
            })?;
            let view = tftp_service::tftp_set(&state, &ctx, enabled, port)
                .await
                .map_err(phones_error)?;
            json(tftp_view(view))
        }
        Op::PhoneModels => {
            tenant_guard(&t, Some(PHONES_ELENCO)).await?;
            json(service::models())
        }
        Op::PhoneKeysGet { mac } => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(PHONES_LETTURA)).await?;
            json_of(service::keys(&state, &tenant, &mac).await)
        }
        Op::PhoneKeysSet { mac, input } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            // La vista del servizio, con `skipped`: i tasti del modello che
            // la copia (`p`) non ha portato, come nell'avviso del web.
            match save_phone_keys(&state, &tenant, &user.user_id, &mac, input).await? {
                Ok(saved) => {
                    let mut value = json(saved.view)?;
                    if let Some(object) = value.as_object_mut() {
                        object.insert("skipped".to_string(), json(saved.skipped)?);
                    }
                    Ok(value)
                }
                Err(rows) => Err(key_errors_error(&rows)),
            }
        }
        Op::PhoneTemplatesList => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(PHONES_LETTURA)).await?;
            json_of(service::templates(&state, &tenant).await)
        }
        Op::PhoneTemplateGet { vendor, model } => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(PHONES_LETTURA)).await?;
            json_of(service::template(&state, &tenant, &vendor, &model).await)
        }
        Op::PhoneTemplateSet {
            vendor,
            model,
            keys,
        } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            saved(save_template(&state, &tenant, &user.user_id, &vendor, &model, &keys).await)
        }
        Op::PhoneTemplateDelete { vendor, model } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            match service::delete_template(&state, &tenant, &user.user_id, &vendor, &model).await {
                Ok(()) => Ok(Value::Null),
                Err(ServiceError::NotFound) => Err(with_status(
                    ServiceError::NotFound.status(),
                    ManageError::general(texts::TEMPLATE_MISSING),
                )),
                Err(error) => Err(phones_error(error)),
            }
        }
        Op::PhoneFilesList => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(PHONES_LETTURA)).await?;
            json_of(service::file_templates(&state, &tenant).await)
        }
        Op::PhoneFileGet { vendor, model } => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            match service::file_template(&state, &tenant, &vendor, &model).await {
                Ok(Some(view)) => json(view),
                Ok(None) => Err(file_missing()),
                Err(error) => Err(phones_error(error)),
            }
        }
        Op::PhoneFilePreview { vendor, model, mac } => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            file_preview(&state, &tenant, &vendor, &model, mac).await
        }
        Op::PhoneFileDelete { vendor, model } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            match service::delete_file_template(&state, &tenant, &user.user_id, &vendor, &model)
                .await
            {
                Ok(()) => Ok(Value::Null),
                Err(ServiceError::NotFound) => Err(file_missing()),
                Err(error) => Err(phones_error(error)),
            }
        }
        Op::FirmwareList => {
            let TenantGuard {
                state, ctx: tenant, ..
            } = tenant_guard(&t, Some(PHONES_LETTURA)).await?;
            json_of(service::firmware(&state, &tenant).await)
        }
        Op::FirmwareChoiceSet {
            vendor,
            model,
            choice,
        } => {
            let TenantGuard {
                state,
                ctx: tenant,
                principal: user,
            } = tenant_guard(&t, Some(PHONES_SCRITTURA)).await?;
            let input = match choice {
                FirmwareChoice::Platform => service::FirmwareChoiceInput::Platform,
                FirmwareChoice::Off => service::FirmwareChoiceInput::Off,
                FirmwareChoice::Version { version } => {
                    service::FirmwareChoiceInput::Version { version }
                }
            };
            let row = service::set_firmware_choice(
                &state,
                &tenant,
                &user.user_id,
                &vendor,
                &model,
                input,
            )
            .await
            .map_err(choice_error)?;
            json(row)
        }
        Op::FirmwareLibrary => {
            require_platform().await?;
            let state = app_state()?;
            library(&state).await
        }
        Op::FirmwareDefaultSet {
            vendor,
            model,
            version,
        } => {
            let admin = require_platform().await?;
            let state = app_state()?;
            let ctx = PlatformCtx { admin, ip: None };
            let defaults = firmware::set_default(&state, &ctx, &vendor, &model, version)
                .await
                .map_err(default_error)?;
            json(defaults)
        }
        Op::FirmwareDelete { short_id } => {
            let admin = require_platform().await?;
            let state = app_state()?;
            let ctx = PlatformCtx { admin, ip: None };
            firmware::delete(&state, &ctx, &short_id)
                .await
                .map_err(delete_error)?;
            Ok(Value::Null)
        }
        // Le altre operazioni non passano da qui.
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}
