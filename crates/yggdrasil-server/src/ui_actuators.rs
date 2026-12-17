//! Backend delle server function degli attuatori
//! (`yggdrasil_ui::server::actuators`, Fase 5, pezzo 2), per il pannello web
//! e la TUI.
//!
//! Le regole (spec §8-§14) stanno solo in `services::actuators`: qui la
//! guardia di rotta (`Actuators` del tenant: il servizio non controlla il
//! modulo), chi agisce (`Actor::tenant` dai ruoli assegnati, mai il
//! breakglass), `Vault: Elenco` per l'elenco delle credenziali da scegliere e
//! `Vault: Scrittura` per salvare passi che ne usano una (Ruling P6),
//! `PersonalData: Lettura` per numeri, URL e corpi del registro, la
//! conversione dei campi e le viste.
//!
//! Nessuna server function esegue un passo (Ruling 27 della spec) né legge il
//! valore di un segreto: l'inventario `no_ui_route_calls_resolve` del pezzo 1
//! lo controlla. Verso il browser vanno solo i messaggi dell'elenco chiuso
//! (`yggdrasil_ui::actuators`), mai il testo del servizio; le righe d'errore
//! dei passi (percorso e messaggio del dominio, senza valori) tornano come
//! dati, come le righe dei tasti dei telefoni.

use crate::services::ServiceError;
use crate::services::actuators as service;
use crate::services::page::PageRequest;
use crate::services::vault as vault_service;
use crate::ui_call_apps::choices;
use crate::ui_manage::{
    TenantGuard, fail_as, non_empty, tenant_guard, timestamp_seconds, with_status,
};
use crate::ui_vault::{VAULT_ELENCO, VAULT_SCRITTURA};
use axum::http::StatusCode;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_ui::actuators as texts;
use yggdrasil_ui::server::{
    ActuatorEditorView, ActuatorRow, ActuatorsBackend, ActuatorsPage, INVALID_VALUE, ManageError,
    ManageFuture, RunDetailView, RunRow, RunsPage, SERVICE_UNAVAILABLE, SecretChoice, StepIssueRow,
};
use yggdrasil_wire::actuators::{
    ActuatorDetail, ActuatorInput, ActuatorPatchInput, FlowRunSummary,
};
use yggdrasil_wire::flow::Step;

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Actuators,
        level,
    }
}

pub const ACTUATORS_ELENCO: RequiredPermission = permission(Level::Elenco);
pub const ACTUATORS_LETTURA: RequiredPermission = permission(Level::Lettura);
pub const ACTUATORS_SCRITTURA: RequiredPermission = permission(Level::Scrittura);
/// Numeri, URL, corpi e valori delle variabili del registro (spec §14).
pub const PERSONAL_DATA_LETTURA: RequiredPermission = RequiredPermission {
    module: Module::PersonalData,
    level: Level::Lettura,
};

/// Voci per pagina dell'elenco e del registro.
const PAGE_LIMIT: u32 = 50;
/// Voci per pagina nella lettura delle credenziali da scegliere.
const SECRETS_PAGE: u32 = 200;

pub const BACKEND: ActuatorsBackend = ActuatorsBackend {
    ui_actuators_list,
    ui_actuator_get,
    ui_actuator_create,
    ui_actuator_update,
    ui_actuator_delete,
    ui_actuator_runs,
    ui_actuator_run,
};

// -------------------------------------------------------------- errori ----

/// Messaggio dell'elenco chiuso (con il campo) per un esito del servizio
/// degli attuatori: mai il testo del dominio.
pub(crate) fn actuator_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::Invalid { field, .. } => match field {
            "number" => ManageError::at("number", texts::INVALID_NUMBER),
            "name" => ManageError::at("name", texts::INVALID_NAME),
            "description" => ManageError::at("description", texts::INVALID_DESCRIPTION),
            "allowed_extensions" => {
                ManageError::at("allowed_extensions", texts::INVALID_EXTENSIONS)
            }
            "error_sound" => ManageError::at("error_sound", texts::INVALID_ERROR_SOUND),
            "limits" => ManageError::at("limits", texts::INVALID_TOTAL),
            "external_class" => ManageError::at("external_class", texts::INVALID_CLASS),
            other => ManageError::at(other, INVALID_VALUE),
        },
        ServiceError::ReferenceMissing { field, .. } => match field {
            "allowed_extensions" => {
                ManageError::at("allowed_extensions", texts::INVALID_EXTENSIONS)
            }
            "external_class" => ManageError::at("external_class", texts::INVALID_CLASS),
            other => ManageError::at(other, INVALID_VALUE),
        },
        ServiceError::ExternalClassRequired { .. } => {
            ManageError::at("external_class", texts::CLASS_REQUIRED)
        }
        ServiceError::NotFound => ManageError::general(texts::NOT_FOUND),
        ServiceError::Conflict { field, .. } => match field {
            "number" => ManageError::at("number", texts::DUPLICATE_NUMBER),
            "name" => ManageError::at("name", texts::DUPLICATE_NAME),
            "cycle" => ManageError::general(texts::CYCLE),
            other => ManageError::at(other, INVALID_VALUE),
        },
        ServiceError::LimitReached { .. } => ManageError::general(texts::LIMIT_REACHED),
        // Un attuatore in mezzo a una catena di instradamenti dinamici
        // troppo lunga (pezzo 3 §11): il testo condiviso con la TUI.
        ServiceError::ChainTooLong { .. } => {
            ManageError::general(yggdrasil_ui::dynamic_routes::CHAIN_TOO_LONG)
        }
        // Le righe le mostra l'editor (`update`); chi arriva qui non le
        // raccoglie e vede il messaggio generico dei passi.
        ServiceError::StepsInvalid { .. } => ManageError::at("steps", texts::INVALID_STEPS),
        ServiceError::VaultUnavailable => {
            ManageError::general(yggdrasil_ui::vault::VAULT_UNAVAILABLE)
        }
        ServiceError::SecretInUse { references } => crate::ui_vault::in_use_error(&references),
        ServiceError::Forbidden => ManageError::general(yggdrasil_ui::users::FORBIDDEN),
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

/// [`actuator_error`] con lo stato HTTP sulla risposta.
fn fail(error: ServiceError) -> ManageError {
    fail_as(error, actuator_error)
}

/// Un campo del corpo non valido: 422 con il messaggio del campo.
pub(crate) fn rejected(field: &str, message: &str) -> ManageError {
    with_status(
        StatusCode::UNPROCESSABLE_ENTITY,
        ManageError::at(field, message),
    )
}

/// Le righe d'errore dei passi, come le vede l'editor.
pub(crate) fn rows_of(rows: Vec<yggdrasil_heimdall::error::StepIssue>) -> Vec<StepIssueRow> {
    rows.into_iter()
        .map(|row| StepIssueRow {
            path: row.path,
            message: row.message,
        })
        .collect()
}

// --------------------------------------------------------------- viste ----

fn row_of(detail: &ActuatorDetail, last_outcome: Option<String>) -> ActuatorRow {
    ActuatorRow {
        id: detail.id.clone(),
        number: detail.number.clone(),
        name: detail.name.clone(),
        description: detail.description.clone(),
        enabled: detail.enabled,
        steps_count: u32::try_from(detail.steps.len()).unwrap_or(u32::MAX),
        last_outcome,
    }
}

pub(crate) fn run_row(run: FlowRunSummary) -> RunRow {
    RunRow {
        id: run.id,
        started_at: run.started_at.map_or(0, timestamp_seconds),
        duration_ms: run.duration_ms,
        outcome: run.outcome,
        caller_number: run.caller_number,
        dialed: run.dialed,
        fallback: run.fallback,
    }
}

/// L'identificatore di un attuatore da quello della pagina: l'esadecimale
/// com'è, altrimenti il numero (il collegamento dei selettori di
/// destinazione) risolto nell'identificatore.
async fn resolve_id(guard: &TenantGuard, id_or_number: &str) -> Result<String, ManageError> {
    if mongodb::bson::oid::ObjectId::parse_str(id_or_number).is_ok() {
        return Ok(id_or_number.to_string());
    }
    let found = yggdrasil_telephony::actuator::list_actuators(&guard.ctx.db)
        .await
        .map_err(|error| {
            tracing::error!("lettura degli attuatori non riuscita: {error}");
            with_status(
                StatusCode::INTERNAL_SERVER_ERROR,
                ManageError::general(SERVICE_UNAVAILABLE),
            )
        })?;
    found
        .into_iter()
        .find(|actuator| actuator.number == id_or_number)
        .map(|actuator| actuator.id.to_hex())
        .ok_or_else(|| fail(ServiceError::NotFound))
}

/// Le credenziali da scegliere in un passo `http`, solo con `Vault: Elenco`.
pub(crate) async fn secret_choices(
    guard: &TenantGuard,
) -> Result<Option<Vec<SecretChoice>>, ManageError> {
    if !guard.allowed(VAULT_ELENCO) {
        return Ok(None);
    }
    let mut choices = Vec::new();
    let mut after = None;
    loop {
        let page = vault_service::list(
            &guard.state,
            &guard.ctx,
            PageRequest {
                limit: SECRETS_PAGE,
                after: after.take(),
            },
            None,
            None,
        )
        .await
        .map_err(fail)?;
        choices.extend(page.items.into_iter().map(|secret| SecretChoice {
            id: secret.id,
            name: secret.name,
            kind: secret.kind.as_str().to_string(),
        }));
        match page.next_after {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    Ok(Some(choices))
}

// ----------------------------------------------------------- funzioni ----

fn ui_actuators_list(tenant: String, after: String) -> ManageFuture<ActuatorsPage> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ACTUATORS_ELENCO)).await?;
        let can_write = guard.allowed(ACTUATORS_SCRITTURA);
        let page = service::list(
            &guard.state,
            &guard.ctx,
            PageRequest {
                limit: PAGE_LIMIT,
                after: non_empty(&after),
            },
            None,
            None,
        )
        .await
        .map_err(fail)?;
        Ok(ActuatorsPage {
            items: page
                .items
                .into_iter()
                .map(|summary| ActuatorRow {
                    id: summary.id,
                    number: summary.number,
                    name: summary.name,
                    description: summary.description,
                    enabled: summary.enabled,
                    steps_count: summary.steps_count,
                    last_outcome: summary.last_outcome,
                })
                .collect(),
            next_after: page.next_after,
            can_write,
        })
    })
}

fn ui_actuator_get(tenant: String, id: String) -> ManageFuture<ActuatorEditorView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ACTUATORS_LETTURA)).await?;
        let can_write = guard.allowed(ACTUATORS_SCRITTURA);
        let can_use_secrets = guard.allowed(VAULT_SCRITTURA);
        let id = resolve_id(&guard, &id).await?;
        let detail = service::get(&guard.state, &guard.ctx, &id)
            .await
            .map_err(fail)?;
        let secrets = secret_choices(&guard).await?;
        let choices = choices(&guard).await?;
        Ok(ActuatorEditorView {
            detail,
            can_write,
            can_use_secrets,
            secrets,
            choices,
        })
    })
}

fn ui_actuator_create(
    tenant: String,
    number: String,
    name: String,
    description: String,
) -> ManageFuture<ActuatorRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ACTUATORS_SCRITTURA)).await?;
        let actor = guard.actor();
        let may_use_secrets = guard.allowed(VAULT_SCRITTURA);
        let input = ActuatorInput {
            number: number.trim().to_string(),
            name: name.trim().to_string(),
            description,
            enabled: true,
            allowed_extensions: Vec::new(),
            external_class: None,
            error_sound: None,
            limits: None,
            // Un attuatore nuovo parte con il solo riaggancio.
            steps: vec![Step::Hangup],
        };
        let created = service::create(&guard.state, &guard.ctx, &actor, input, may_use_secrets)
            .await
            .map_err(fail)?;
        Ok(row_of(&created, None))
    })
}

fn ui_actuator_update(
    tenant: String,
    id: String,
    payload: String,
) -> ManageFuture<Vec<StepIssueRow>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ACTUATORS_SCRITTURA)).await?;
        let actor = guard.actor();
        let may_use_secrets = guard.allowed(VAULT_SCRITTURA);
        // `deny_unknown_fields` ovunque: un campo o un tipo di passo
        // sconosciuto non si legge.
        let patch: ActuatorPatchInput = serde_json::from_str(&payload)
            .map_err(|_| rejected("payload", texts::INVALID_PAYLOAD))?;
        let id = resolve_id(&guard, &id).await?;
        match service::update(
            &guard.state,
            &guard.ctx,
            &actor,
            &id,
            patch,
            may_use_secrets,
        )
        .await
        {
            Ok(_) => Ok(Vec::new()),
            Err(ServiceError::StepsInvalid { rows }) => Ok(rows_of(rows)),
            // Passi con una credenziale senza `Vault: Scrittura` (Ruling P6).
            Err(ServiceError::Forbidden) => Err(with_status(
                StatusCode::FORBIDDEN,
                ManageError::at("steps", texts::VAULT_WRITE_REQUIRED),
            )),
            Err(error) => Err(fail(error)),
        }
    })
}

fn ui_actuator_delete(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ACTUATORS_SCRITTURA)).await?;
        let actor = guard.actor();
        let id = resolve_id(&guard, &id).await?;
        service::delete(&guard.state, &guard.ctx, &actor, &id)
            .await
            .map_err(fail)
    })
}

fn ui_actuator_runs(
    tenant: String,
    id: String,
    after: String,
    outcome: String,
) -> ManageFuture<RunsPage> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ACTUATORS_LETTURA)).await?;
        let personal_data = guard.allowed(PERSONAL_DATA_LETTURA);
        let id = resolve_id(&guard, &id).await?;
        let outcome = match non_empty(&outcome) {
            Some(code) => Some(
                service::parse_outcome(&code).ok_or_else(|| rejected("outcome", INVALID_VALUE))?,
            ),
            None => None,
        };
        let page = service::runs(
            &guard.state,
            &guard.ctx,
            &id,
            PageRequest {
                limit: PAGE_LIMIT,
                after: non_empty(&after),
            },
            outcome,
            None,
            personal_data,
        )
        .await
        .map_err(fail)?;
        Ok(RunsPage {
            items: page.items.into_iter().map(run_row).collect(),
            next_after: page.next_after,
            personal_data,
        })
    })
}

fn ui_actuator_run(tenant: String, id: String, run_id: String) -> ManageFuture<RunDetailView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(ACTUATORS_LETTURA)).await?;
        let personal_data = guard.allowed(PERSONAL_DATA_LETTURA);
        let id = resolve_id(&guard, &id).await?;
        let run = service::run(&guard.state, &guard.ctx, &id, &run_id, personal_data)
            .await
            .map_err(fail)?;
        Ok(RunDetailView { run, personal_data })
    })
}

// Accesso dichiarato delle pagine qui sopra (le server function sono
// dichiarate con `UI_SERVER_FNS`).
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Actuators, level: Level::Elenco, operation: "ui.actuators", route: "GET /{tenant}/admin/actuators" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Actuators, level: Level::Lettura, operation: "ui.actuator_detail", route: "GET /{tenant}/admin/actuators/{id}" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_text_never_reaches_the_browser() {
        let error = actuator_error(ServiceError::invalid("name", "contiene il valore segreto"));
        assert_eq!(error.message, texts::INVALID_NAME);
        assert_eq!(error.field.as_deref(), Some("name"));
        assert_eq!(
            actuator_error(ServiceError::Internal).message,
            SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn chain_too_long_shows_the_chain_text() {
        // Salvare un attuatore in mezzo a una catena di instradamenti
        // dinamici troppo lunga: pannello e TUI (stesso backend) vedono il
        // testo della catena, non «servizio non disponibile».
        let error = actuator_error(ServiceError::ChainTooLong {
            path: vec!["dynamic_route a".to_string(), "actuator b".to_string()],
        });
        assert_eq!(error.message, yggdrasil_ui::dynamic_routes::CHAIN_TOO_LONG);
        assert_eq!(error.field, None);
        assert_eq!(error.sanitized(), error);
        assert_eq!(
            fail(ServiceError::ChainTooLong { path: Vec::new() }).message,
            yggdrasil_ui::dynamic_routes::CHAIN_TOO_LONG
        );
    }

    #[test]
    fn steps_without_rows_get_the_generic_steps_message() {
        let error = actuator_error(ServiceError::StepsInvalid { rows: Vec::new() });
        assert_eq!(error.message, texts::INVALID_STEPS);
        assert_eq!(error.field.as_deref(), Some("steps"));
        assert_eq!(error.sanitized(), error);
    }

    #[test]
    fn every_message_is_in_the_closed_list() {
        for message in texts::MESSAGES {
            assert!(
                yggdrasil_ui::server::is_manage_message(message),
                "{message}"
            );
        }
    }
}
