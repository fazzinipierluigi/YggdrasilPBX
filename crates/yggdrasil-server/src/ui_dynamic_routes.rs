//! Backend delle server function degli instradamenti dinamici (Fase 5, pezzo
//! 3, spec §17), per il pannello web e la TUI: guardia di rotta
//! (`DynamicRoutes` del tenant), chi agisce, `Vault: Elenco` e
//! `Vault: Scrittura` per le credenziali dei passi, `PersonalData: Lettura`
//! per il registro, conversione dei campi e viste. Le regole stanno solo in
//! `services::dynamic_routes`.
//!
//! Nessuna server function esegue un passo né legge il valore di un
//! segreto: l'inventario `no_ui_route_calls_resolve` del pezzo 1 lo
//! controlla. Verso il browser vanno solo i messaggi dell'elenco chiuso
//! (`yggdrasil_ui::dynamic_routes` e, per i passi, `yggdrasil_ui::actuators`),
//! mai il testo del servizio; le righe d'errore dei passi tornano come dati,
//! come per gli attuatori.

use crate::services::ServiceError;
use crate::services::actuators::parse_outcome;
use crate::services::dynamic_routes as service;
use crate::services::page::PageRequest;
use crate::ui_actuators::{PERSONAL_DATA_LETTURA, rejected, rows_of, run_row, secret_choices};
use crate::ui_call_apps::choices;
use crate::ui_manage::{TenantGuard, fail_as, non_empty, tenant_guard, with_status};
use crate::ui_vault::VAULT_SCRITTURA;
use axum::http::StatusCode;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_ui::actuators as step_texts;
use yggdrasil_ui::dynamic_routes as texts;
use yggdrasil_ui::server::{
    DynamicRouteEditorView, DynamicRouteRow, DynamicRoutesBackend, DynamicRoutesPage,
    INVALID_VALUE, ManageError, ManageFuture, RunDetailView, RunsPage, SERVICE_UNAVAILABLE,
    StepIssueRow,
};
use yggdrasil_wire::dynamic_routes::{
    DynamicRouteDetail, DynamicRouteInput, DynamicRoutePatchInput, DynamicRouteSummary,
};

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::DynamicRoutes,
        level,
    }
}

pub const DYNAMIC_ROUTES_ELENCO: RequiredPermission = permission(Level::Elenco);
pub const DYNAMIC_ROUTES_LETTURA: RequiredPermission = permission(Level::Lettura);
pub const DYNAMIC_ROUTES_SCRITTURA: RequiredPermission = permission(Level::Scrittura);

/// Voci per pagina dell'elenco e del registro.
const PAGE_LIMIT: u32 = 50;

pub const BACKEND: DynamicRoutesBackend = DynamicRoutesBackend {
    ui_dynamic_routes_list,
    ui_dynamic_route_get,
    ui_dynamic_route_create,
    ui_dynamic_route_update,
    ui_dynamic_route_delete,
    ui_dynamic_route_runs,
    ui_dynamic_route_run,
};

// -------------------------------------------------------------- errori ----

/// Messaggio dell'elenco chiuso (con il campo) per un esito del servizio
/// degli instradamenti: mai il testo del dominio. Chi cita l'instradamento
/// (`in_use`) arriva come elenco strutturato.
pub(crate) fn route_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::Invalid { field, .. } => match field {
            "name" => ManageError::at("name", texts::INVALID_NAME),
            "description" => ManageError::at("description", texts::INVALID_DESCRIPTION),
            "limits" => ManageError::at("limits", texts::INVALID_TOTAL),
            "external_class" => ManageError::at("external_class", texts::INVALID_CLASS),
            "fallback" => ManageError::at("fallback", texts::INVALID_FALLBACK),
            other => ManageError::at(other, INVALID_VALUE),
        },
        ServiceError::ReferenceMissing { field, .. } => match field {
            "external_class" => ManageError::at("external_class", texts::INVALID_CLASS),
            "fallback" => ManageError::at("fallback", texts::INVALID_FALLBACK),
            other => ManageError::at(other, INVALID_VALUE),
        },
        ServiceError::ExternalClassRequired { .. } => {
            ManageError::at("external_class", texts::CLASS_REQUIRED)
        }
        ServiceError::NotFound => ManageError::general(texts::NOT_FOUND),
        ServiceError::Conflict { field, .. } => match field {
            "name" => ManageError::at("name", texts::DUPLICATE_NAME),
            "cycle" => ManageError::general(step_texts::CYCLE),
            other => ManageError::at(other, INVALID_VALUE),
        },
        ServiceError::ChainTooLong { .. } => ManageError::general(texts::CHAIN_TOO_LONG),
        ServiceError::InUse { by } => ManageError::general(texts::IN_USE)
            .with_users(by.iter().map(|raw| texts::in_use_label(raw)).collect()),
        ServiceError::LimitReached { .. } => ManageError::general(texts::LIMIT_REACHED),
        // Le righe le mostra l'editor (`update`); chi arriva qui non le
        // raccoglie e vede il messaggio generico dei passi.
        ServiceError::StepsInvalid { .. } => ManageError::at("steps", step_texts::INVALID_STEPS),
        ServiceError::VaultUnavailable => {
            ManageError::general(yggdrasil_ui::vault::VAULT_UNAVAILABLE)
        }
        ServiceError::SecretInUse { references } => crate::ui_vault::in_use_error(&references),
        ServiceError::Forbidden => ManageError::general(yggdrasil_ui::users::FORBIDDEN),
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

/// [`route_error`] con lo stato HTTP sulla risposta.
fn fail(error: ServiceError) -> ManageError {
    fail_as(error, route_error)
}

/// Passi con una credenziale senza `Vault: Scrittura`.
fn vault_write_required() -> ManageError {
    with_status(
        StatusCode::FORBIDDEN,
        ManageError::at("steps", step_texts::VAULT_WRITE_REQUIRED),
    )
}

// --------------------------------------------------------------- viste ----

fn row_of(summary: DynamicRouteSummary) -> DynamicRouteRow {
    DynamicRouteRow {
        id: summary.id,
        name: summary.name,
        description: summary.description,
        enabled: summary.enabled,
        fallback: summary.fallback,
        steps_count: summary.step_count,
        last_outcome: summary.last_outcome,
    }
}

fn row_of_detail(detail: &DynamicRouteDetail) -> DynamicRouteRow {
    DynamicRouteRow {
        id: detail.id.clone(),
        name: detail.name.clone(),
        description: detail.description.clone(),
        enabled: detail.enabled,
        fallback: detail.fallback.clone(),
        steps_count: u32::try_from(detail.steps.len()).unwrap_or(u32::MAX),
        last_outcome: None,
    }
}

/// L'instradamento della pagina: dall'identificatore esadecimale, oppure
/// dal nome (il collegamento dei selettori di destinazione). Un nome che
/// sembra un identificatore si cerca anche come nome.
async fn find(guard: &TenantGuard, id_or_name: &str) -> Result<DynamicRouteDetail, ManageError> {
    if mongodb::bson::oid::ObjectId::parse_str(id_or_name).is_ok() {
        match service::get(&guard.state, &guard.ctx, id_or_name).await {
            Err(ServiceError::NotFound) => {}
            other => return other.map_err(fail),
        }
    }
    service::get_by_name(&guard.state, &guard.ctx, id_or_name)
        .await
        .map_err(fail)
}

/// L'identificatore dell'instradamento della pagina.
async fn resolve_id(guard: &TenantGuard, id_or_name: &str) -> Result<String, ManageError> {
    Ok(find(guard, id_or_name).await?.id)
}

// ----------------------------------------------------------- funzioni ----

fn ui_dynamic_routes_list(tenant: String, after: String) -> ManageFuture<DynamicRoutesPage> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(DYNAMIC_ROUTES_ELENCO)).await?;
        let can_write = guard.allowed(DYNAMIC_ROUTES_SCRITTURA);
        let page = service::list(
            &guard.state,
            &guard.ctx,
            PageRequest {
                limit: PAGE_LIMIT,
                after: non_empty(&after),
            },
            None,
            None,
            guard.allowed(PERSONAL_DATA_LETTURA),
        )
        .await
        .map_err(fail)?;
        // Il selettore del ripiego di «Nuovo instradamento»: solo a chi
        // scrive.
        let choices = if can_write {
            Some(choices(&guard).await?)
        } else {
            None
        };
        Ok(DynamicRoutesPage {
            items: page.items.into_iter().map(row_of).collect(),
            next_after: page.next_after,
            can_write,
            choices,
        })
    })
}

fn ui_dynamic_route_get(tenant: String, id: String) -> ManageFuture<DynamicRouteEditorView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(DYNAMIC_ROUTES_LETTURA)).await?;
        let can_write = guard.allowed(DYNAMIC_ROUTES_SCRITTURA);
        let can_use_secrets = guard.allowed(VAULT_SCRITTURA);
        let detail = find(&guard, &id).await?;
        let secrets = secret_choices(&guard).await?;
        let choices = choices(&guard).await?;
        Ok(DynamicRouteEditorView {
            detail,
            can_write,
            can_use_secrets,
            secrets,
            choices,
        })
    })
}

fn ui_dynamic_route_create(tenant: String, payload: String) -> ManageFuture<DynamicRouteRow> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(DYNAMIC_ROUTES_SCRITTURA)).await?;
        let actor = guard.actor();
        let may_use_secrets = guard.allowed(VAULT_SCRITTURA);
        // `deny_unknown_fields` ovunque: un campo o un tipo di passo
        // sconosciuto non si legge.
        let mut input: DynamicRouteInput = serde_json::from_str(&payload)
            .map_err(|_| rejected("payload", step_texts::INVALID_PAYLOAD))?;
        input.name = input.name.trim().to_string();
        match service::create(&guard.state, &guard.ctx, &actor, input, may_use_secrets).await {
            Ok(created) => Ok(row_of_detail(&created)),
            Err(ServiceError::Forbidden) => Err(vault_write_required()),
            Err(error) => Err(fail(error)),
        }
    })
}

fn ui_dynamic_route_update(
    tenant: String,
    id: String,
    payload: String,
) -> ManageFuture<Vec<StepIssueRow>> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(DYNAMIC_ROUTES_SCRITTURA)).await?;
        let actor = guard.actor();
        let may_use_secrets = guard.allowed(VAULT_SCRITTURA);
        // Il nome non è un campo della modifica: con `deny_unknown_fields`
        // un `name` nel corpo non si legge.
        let patch: DynamicRoutePatchInput = serde_json::from_str(&payload)
            .map_err(|_| rejected("payload", step_texts::INVALID_PAYLOAD))?;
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
            // Passi con una credenziale senza `Vault: Scrittura`.
            Err(ServiceError::Forbidden) => Err(vault_write_required()),
            Err(error) => Err(fail(error)),
        }
    })
}

fn ui_dynamic_route_delete(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(DYNAMIC_ROUTES_SCRITTURA)).await?;
        let actor = guard.actor();
        let id = resolve_id(&guard, &id).await?;
        service::delete(&guard.state, &guard.ctx, &actor, &id)
            .await
            .map_err(fail)
    })
}

fn ui_dynamic_route_runs(
    tenant: String,
    id: String,
    after: String,
    outcome: String,
) -> ManageFuture<RunsPage> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(DYNAMIC_ROUTES_LETTURA)).await?;
        let personal_data = guard.allowed(PERSONAL_DATA_LETTURA);
        let id = resolve_id(&guard, &id).await?;
        let outcome = match non_empty(&outcome) {
            Some(code) => {
                Some(parse_outcome(&code).ok_or_else(|| rejected("outcome", INVALID_VALUE))?)
            }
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

fn ui_dynamic_route_run(tenant: String, id: String, run_id: String) -> ManageFuture<RunDetailView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(DYNAMIC_ROUTES_LETTURA)).await?;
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
    yggdrasil_acl::PermissionDeclaration { module: Module::DynamicRoutes, level: Level::Elenco, operation: "ui.dynamic_routes", route: "GET /{tenant}/admin/dynamic-routes" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::DynamicRoutes, level: Level::Lettura, operation: "ui.dynamic_route_detail", route: "GET /{tenant}/admin/dynamic-routes/{id}" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_text_never_reaches_the_browser() {
        let error = route_error(ServiceError::invalid("name", "contiene il valore segreto"));
        assert_eq!(error.message, texts::INVALID_NAME);
        assert_eq!(error.field.as_deref(), Some("name"));
        let error = route_error(ServiceError::ChainTooLong {
            path: vec!["dynamic_route a".to_string()],
        });
        assert_eq!(error.message, texts::CHAIN_TOO_LONG);
        assert_eq!(error.sanitized(), error);
        assert_eq!(
            route_error(ServiceError::Internal).message,
            SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn in_use_keeps_who_uses_it() {
        let error = route_error(ServiceError::InUse {
            by: vec!["dynamic_route capo".to_string(), "ivr menu".to_string()],
        });
        assert_eq!(error.message, texts::IN_USE);
        assert_eq!(
            error.sanitized().users,
            ["Instradamento dinamico capo", "IVR menu"]
        );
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
