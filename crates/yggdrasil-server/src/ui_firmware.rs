//! Backend delle server function della pagina di piattaforma «Firmware»
//! (`yggdrasil_ui::server::firmware`, Fase 3, pezzo 3): sessione di
//! piattaforma, poi lo stesso servizio della REST
//! ([`crate::services::firmware`]). Il caricamento non passa da qui: la
//! pagina usa `POST /platform/firmware`.
//!
//! Gli esiti del servizio diventano messaggi dell'elenco chiuso; i 409 dei
//! riferimenti (versione in uso) tornano come dati alla pagina, che li
//! mostra.

use crate::services::ServiceError;
use crate::services::firmware as service;
use crate::ui_manage::{
    Entity, app_state, fail, redirect_to, rejected_field, require_platform, with_status,
};
use crate::ui_phones::model_view;
use yggdrasil_telephony::provisioning::firmware_store::FirmwareReference;
use yggdrasil_telephony::provisioning::{MODELS, Vendor, template_id};
use yggdrasil_ui::phones as texts;
use yggdrasil_ui::server::{
    FirmwareBackend, FirmwareDefaultRow, FirmwareEntryView, FirmwareLibraryView, ManageError,
    ManageFuture,
};

pub const BACKEND: FirmwareBackend = FirmwareBackend {
    library,
    update,
    delete,
    set_default,
};

/// Pagina dopo un'azione riuscita, con l'esito (valori fissi letti da
/// `yggdrasil_ui::pages::firmware::firmware_notice`).
fn done(outcome: &str) {
    redirect_to(&format!("/platform/admin/firmware?esito={outcome}"));
}

fn vendor_name(vendor: Vendor) -> String {
    match serde_json::to_value(vendor) {
        Ok(serde_json::Value::String(name)) => name,
        _ => format!("{vendor:?}").to_lowercase(),
    }
}

/// Testo di un riferimento, come il 409 della REST.
pub(crate) fn reference_text(reference: &FirmwareReference) -> String {
    match reference {
        FirmwareReference::Platform { model } => texts::firmware_reference_text(None, model),
        FirmwareReference::Tenant { slug, model } => {
            texts::firmware_reference_text(Some(slug), model)
        }
    }
}

fn unix(rfc3339: &str) -> Option<i64> {
    mongodb::bson::DateTime::parse_rfc3339_str(rfc3339)
        .ok()
        .map(|at| at.timestamp_millis() / 1000)
}

/// Errori del servizio con i testi condivisi.
fn firmware_fail(error: ServiceError) -> ManageError {
    match error {
        ServiceError::NotFound => with_status(
            axum::http::StatusCode::NOT_FOUND,
            ManageError::general(texts::FIRMWARE_ENTRY_MISSING),
        ),
        ServiceError::Invalid { field: "note", .. } => {
            rejected_field("note", texts::INVALID_FIRMWARE_NOTE)
        }
        ServiceError::Invalid {
            field: "vendor", ..
        } => rejected_field("vendor", texts::NO_FIRMWARE_VENDOR),
        ServiceError::Invalid {
            field: "version", ..
        } => rejected_field("version", texts::DEFAULT_VERSION_MISSING),
        ServiceError::Invalid { .. } | ServiceError::Conflict { .. } => {
            rejected_field("models", texts::INVALID_FIRMWARE_MODELS)
        }
        error => fail(error, Entity::Settings),
    }
}

/// La pagina (anche per il canale della TUI).
pub(crate) async fn library_view(
    state: &crate::tenant::AppState,
) -> Result<FirmwareLibraryView, ServiceError> {
    let library = service::library(state).await?;
    let defaults = service::defaults(state).await?;
    let entries: Vec<FirmwareEntryView> = library
        .entries
        .into_iter()
        .map(|row| FirmwareEntryView {
            uploaded_at_unix: unix(&row.uploaded_at),
            short_id: row.short_id,
            sha256: row.sha256,
            vendor: vendor_name(row.vendor),
            models: row.models,
            version: row.version,
            file_name: row.file_name,
            size: row.size,
            note: row.note.unwrap_or_default(),
            file_present: row.file_present,
            used_by: row.used_by.iter().map(reference_text).collect(),
        })
        .collect();
    let receivers = MODELS.iter().filter(|m| m.vendor != Vendor::Fanvil);
    let rows = receivers
        .clone()
        .filter_map(|info| {
            let vendor = vendor_name(info.vendor);
            let available: Vec<String> = entries
                .iter()
                .filter(|e| e.vendor == vendor && e.models.iter().any(|m| m == info.model))
                .map(|e| e.version.clone())
                .collect();
            let version = defaults
                .defaults
                .get(&template_id(info.vendor, info.model))
                .cloned();
            (!available.is_empty() || version.is_some()).then(|| FirmwareDefaultRow {
                vendor,
                model: info.model.to_string(),
                version,
                available,
            })
        })
        .collect();
    Ok(FirmwareLibraryView {
        entries,
        total_size: library.total_size,
        quota: library.quota,
        max_file: state.provisioning.firmware_limits.max_file,
        defaults: rows,
        models: receivers.map(model_view).collect(),
    })
}

fn library() -> ManageFuture<FirmwareLibraryView> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        library_view(&state).await.map_err(firmware_fail)
    })
}

fn update(short_id: String, models: String, note: String) -> ManageFuture<Vec<String>> {
    Box::pin(async move {
        let ctx = crate::ui_security::platform_ctx().await?;
        let state = app_state()?;
        let models: Vec<String> = models
            .split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .collect();
        if models.is_empty() {
            return Err(rejected_field("models", texts::INVALID_FIRMWARE_MODELS));
        }
        texts::validate_firmware_note(&note).map_err(|m| rejected_field("note", m))?;
        let note = Some(note.trim().to_string()).filter(|n| !n.is_empty());
        match service::update(&state, &ctx, short_id.trim(), models, note).await {
            Ok(_) => {
                done("firmware_aggiornato");
                Ok(Vec::new())
            }
            Err(ServiceError::InUse { by }) => Ok(by),
            Err(error) => Err(firmware_fail(error)),
        }
    })
}

fn delete(short_id: String) -> ManageFuture<Vec<String>> {
    Box::pin(async move {
        let ctx = crate::ui_security::platform_ctx().await?;
        let state = app_state()?;
        match service::delete(&state, &ctx, short_id.trim()).await {
            Ok(()) => {
                done("firmware_eliminato");
                Ok(Vec::new())
            }
            Err(ServiceError::InUse { by }) => Ok(by),
            Err(error) => Err(firmware_fail(error)),
        }
    })
}

fn set_default(vendor: String, model: String, version: String) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = crate::ui_security::platform_ctx().await?;
        let state = app_state()?;
        let version = Some(version.trim().to_string()).filter(|v| !v.is_empty());
        if let Some(version) = &version {
            texts::validate_version(version).map_err(|m| rejected_field("version", m))?;
        }
        match service::set_default(&state, &ctx, &vendor, &model, version).await {
            Ok(_) => {
                done("predefinito_salvato");
                Ok(())
            }
            Err(ServiceError::NotFound) => Err(rejected_field("model", texts::INVALID_MODEL)),
            Err(error) => Err(firmware_fail(error)),
        }
    })
}
