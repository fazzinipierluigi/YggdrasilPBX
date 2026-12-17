//! Servizio degli instradamenti dinamici (Fase 5, pezzo 3, spec §13-§16):
//! elenco, dettaglio (anche per nome, per pannello e TUI), creazione,
//! modifica, cancellazione e registro delle esecuzioni, per v1, pannello e
//! TUI. I permessi (`DynamicRoutes`, e `Vault: Scrittura` per i passi con
//! una credenziale) li controlla chi chiama: il secondo arriva come
//! `may_use_secrets`, come per gli attuatori.
//!
//! I tipi sono quelli di `yggdrasil_wire::dynamic_routes` (Ruling P4). La
//! validazione è in tre strati che si sommano in un solo 422, come per gli
//! attuatori: heimdall (struttura), telephony (audio, destinazioni, ripiego,
//! classe esterna, giri e catene) e, qui, i segreti. Le scritture stanno nel
//! blocco del tenant (`with_admin_lock`). Il dettaglio e le risposte di
//! `create`/`update` portano `open_ends` (spec §8.3): i rami che finiscono
//! senza `goto` né `hangup` e portano al ripiego.
//!
//! Nei log solo tenant, id e nome; mai passi, URL o valori.

use super::actor::Actor;
use super::actuators::{
    RunQuery, flow_run, flow_runs, last_outcome, non_empty, outcome_code, parse_id, problems_of,
    require_vault_write, secret_issues, settings_country, steps_invalid, timestamp,
};
use super::page::{Page, PageRequest, invalid_cursor, split_key};
use super::users::{record_audit, with_admin_lock};
use super::{ServiceError, audit, regenerate_and_reload};
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use yggdrasil_heimdall::error::StepIssue;
use yggdrasil_heimdall::limits::DEFAULT_TOTAL_S;
use yggdrasil_heimdall::open_ends::open_ends;
use yggdrasil_heimdall::runs::{FlowFilter, FlowKind, RunOutcome};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::cdr::number::normalize;
use yggdrasil_telephony::dynamic_route::{self as domain, DynamicRoute};
use yggdrasil_wire::destination::DestinationKind;

pub use yggdrasil_wire::actuators::{FlowRunDetail, FlowRunSummary, StepIssueRow};
pub use yggdrasil_wire::dynamic_routes::{
    DynamicRouteDetail, DynamicRouteInput, DynamicRoutePatchInput, DynamicRouteSummary, FlowLimits,
};

/// Voci per pagina: massimo.
const MAX_PAGE: u32 = 200;

const DUPLICATE_NAME: &str = "Esiste già un instradamento dinamico con questo nome.";

// ---------------------------------------------------------------------------
// Aiuti
// ---------------------------------------------------------------------------

async fn find(tenant: &TenantContext, id: &ObjectId) -> Result<DynamicRoute, ServiceError> {
    domain::find_dynamic_route(&tenant.db, id)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

fn flow(id: ObjectId) -> FlowFilter<'static> {
    FlowFilter {
        kind: FlowKind::DynamicRoute.as_str(),
        id,
    }
}

/// Errore del dominio degli instradamenti come esito del servizio. I
/// messaggi sono quelli del dominio, già senza valori.
fn domain_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::InvalidSteps(rows) => steps_invalid(rows),
        TelephonyError::LimitReached(max) => ServiceError::LimitReached {
            message: format!("Al massimo {max} instradamenti dinamici per tenant."),
        },
        TelephonyError::AlreadyExists => ServiceError::Conflict {
            field: "name",
            message: DUPLICATE_NAME.to_string(),
        },
        error @ TelephonyError::Cycle(_) => ServiceError::Conflict {
            field: "cycle",
            message: error.to_string(),
        },
        TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
            field: "external_class",
            message,
        },
        error @ TelephonyError::ExternalClassRequired => {
            ServiceError::from_validation(error, "external_class", false)
        }
        TelephonyError::InvalidIdentifier(message) => ServiceError::Invalid {
            field: "name",
            message,
        },
        TelephonyError::InvalidValue(message) => {
            let field = if message.starts_with("descrizione") {
                "description"
            } else if message.starts_with("tempo complessivo") {
                "limits"
            } else if message.contains("nome") {
                "name"
            } else {
                "steps"
            };
            ServiceError::Invalid { field, message }
        }
        // `ChainTooLong`, `InvalidFallback` (su `fallback`), `InUse`.
        error => ServiceError::from_validation(error, "name", false),
    }
}

// ---------------------------------------------------------------------------
// Conversioni
// ---------------------------------------------------------------------------

fn summary_of(route: &DynamicRoute, last: Option<RunOutcome>) -> DynamicRouteSummary {
    DynamicRouteSummary {
        id: route.id.to_hex(),
        name: route.name.clone(),
        description: route.description.clone(),
        enabled: route.enabled,
        fallback: route.fallback.clone(),
        step_count: u32::try_from(route.steps.len()).unwrap_or(u32::MAX),
        last_outcome: last.map(|outcome| outcome_code(outcome).to_string()),
    }
}

fn detail_of(route: DynamicRoute, problems: Vec<String>) -> DynamicRouteDetail {
    let open_ends = open_ends(&route.steps);
    DynamicRouteDetail {
        id: route.id.to_hex(),
        name: route.name,
        description: route.description,
        enabled: route.enabled,
        fallback: route.fallback,
        external_class: route.external_class,
        limits: route.limits,
        steps: route.steps,
        problems,
        open_ends,
        created_at: timestamp(route.created_at),
        updated_at: timestamp(route.updated_at),
    }
}

async fn detail_with_problems(
    state: &AppState,
    tenant: &TenantContext,
    route: DynamicRoute,
) -> Result<DynamicRouteDetail, ServiceError> {
    let problems = problems_of(state, tenant, &route.steps).await?;
    Ok(detail_of(route, problems))
}

// ---------------------------------------------------------------------------
// Operazioni
// ---------------------------------------------------------------------------

/// Elenco per nome, a cursore (il nome dell'ultima voce), con filtro per
/// testo (nome o descrizione, maiuscole ignorate) e per stato. Senza passi,
/// segnalazioni né rami aperti; con l'esito dell'ultima esecuzione. Senza
/// `personal_data` il numero di un ripiego esterno è mascherato come nel
/// registro chiamate (`DynamicRoutes: Elenco` vede nomi e stato, §14).
pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
    page: PageRequest,
    q: Option<String>,
    enabled: Option<bool>,
    personal_data: bool,
) -> Result<Page<DynamicRouteSummary>, ServiceError> {
    let limit = page.limit.clamp(1, MAX_PAGE);
    let after = match &page.after {
        Some(key) => {
            if split_key(key).is_some() {
                return Err(invalid_cursor());
            }
            Some(key.clone())
        }
        None => None,
    };
    let needle = q
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_lowercase);
    let mut found: Vec<DynamicRoute> = domain::list_dynamic_routes(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .filter(|route| enabled.is_none_or(|wanted| route.enabled == wanted))
        .filter(|route| {
            needle.as_deref().is_none_or(|needle| {
                route.name.to_lowercase().contains(needle)
                    || route.description.to_lowercase().contains(needle)
            })
        })
        .filter(|route| {
            after
                .as_deref()
                .is_none_or(|after| route.name.as_str() > after)
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found.truncate(usize::try_from(limit).unwrap_or(usize::MAX) + 1);
    let page = Page::from_overfetch(found, limit, |route: &DynamicRoute| route.name.clone());
    let masks = !personal_data
        && page
            .items
            .iter()
            .any(|route| route.fallback.kind == DestinationKind::External);
    let country = if masks {
        Some(settings_country(tenant).await?)
    } else {
        None
    };
    let mut items = Vec::with_capacity(page.items.len());
    for route in &page.items {
        let last = last_outcome(tenant, FlowKind::DynamicRoute.as_str(), route.id).await?;
        let mut summary = summary_of(route, last);
        if let Some(country) = country.as_deref()
            && summary.fallback.kind == DestinationKind::External
        {
            summary.fallback.number =
                super::cdr::shown_number(&normalize(&summary.fallback.number, country), false);
        }
        items.push(summary);
    }
    Ok(Page {
        items,
        next_after: page.next_after,
    })
}

/// Dettaglio, con le segnalazioni sui segreti e i rami aperti.
pub async fn get(
    state: &AppState,
    tenant: &TenantContext,
    id: &str,
) -> Result<DynamicRouteDetail, ServiceError> {
    let route = find(tenant, &parse_id(id)?).await?;
    detail_with_problems(state, tenant, route).await
}

/// Dettaglio per nome (le destinazioni `dynamic_route` citano il nome):
/// per i collegamenti di pannello e TUI. 404 se non c'è.
pub async fn get_by_name(
    state: &AppState,
    tenant: &TenantContext,
    name: &str,
) -> Result<DynamicRouteDetail, ServiceError> {
    let route = domain::find_dynamic_route_by_name(&tenant.db, name)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    detail_with_problems(state, tenant, route).await
}

/// Unisce le righe dei segreti a quelle di telephony (e heimdall) in un
/// solo 422, come gli attuatori: con righe dei segreti si risponde sempre
/// 422, anche se il dominio dà un altro errore.
async fn merged_issues(
    tenant: &TenantContext,
    route: &DynamicRoute,
    create: bool,
    secret_rows: Vec<StepIssue>,
) -> ServiceError {
    match domain::check_dynamic_route(&tenant.db, route, create).await {
        Err(TelephonyError::InvalidSteps(mut rows)) => {
            rows.extend(secret_rows);
            steps_invalid(rows)
        }
        _ => steps_invalid(secret_rows),
    }
}

/// Crea un instradamento. `may_use_secrets`: l'attore ha `Vault:
/// Scrittura` (403 se il corpo ha un `auth` e non l'ha). Rigenera il
/// dialplan.
pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    input: DynamicRouteInput,
    may_use_secrets: bool,
) -> Result<DynamicRouteDetail, ServiceError> {
    require_vault_write(&input.steps, may_use_secrets)?;
    let now = DateTime::now();
    let candidate = DynamicRoute {
        id: ObjectId::new(),
        name: input.name,
        description: input.description,
        enabled: input.enabled,
        fallback: input.fallback,
        external_class: non_empty(input.external_class),
        limits: input.limits.unwrap_or(FlowLimits {
            total_s: DEFAULT_TOTAL_S,
        }),
        steps: input.steps,
        created_at: now,
        updated_at: now,
    };
    let created = with_admin_lock(&tenant.db, async {
        let secret_rows = secret_issues(tenant, &candidate.steps).await?;
        if !secret_rows.is_empty() {
            return Err(merged_issues(tenant, &candidate, true, secret_rows).await);
        }
        let id = domain::create_dynamic_route(&tenant.db, &candidate)
            .await
            .map_err(domain_error)?;
        find(tenant, &id).await
    })
    .await?;
    record_audit(
        state,
        tenant,
        actor,
        audit::DYNAMIC_ROUTE_CREATE,
        &created.name,
    )
    .await;
    tracing::info!(
        "instradamento dinamico creato: tenant {}, id {}, nome {}",
        tenant.slug.as_str(),
        created.id.to_hex(),
        created.name
    );
    regenerate_and_reload(state).await?;
    detail_with_problems(state, tenant, created).await
}

/// Il nome dei campi cambiati, per l'audit (`steps` come «passi», mai il
/// contenuto).
fn changed_fields(before: &DynamicRoute, after: &DynamicRoute) -> Vec<&'static str> {
    let mut changed = Vec::new();
    if before.description != after.description {
        changed.push("description");
    }
    if before.enabled != after.enabled {
        changed.push("enabled");
    }
    if before.fallback != after.fallback {
        changed.push("fallback");
    }
    if before.external_class != after.external_class {
        changed.push("external_class");
    }
    if before.limits != after.limits {
        changed.push("limits");
    }
    if before.steps != after.steps {
        changed.push("passi");
    }
    changed
}

/// Modifica parziale: un campo assente resta com'è; il nome non si cambia
/// (il tipo del `PATCH` non lo ha). Con `steps` nel corpo e un `auth` serve
/// `may_use_secrets`; senza `steps` nulla del portafoglio.
pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
    patch: DynamicRoutePatchInput,
    may_use_secrets: bool,
) -> Result<DynamicRouteDetail, ServiceError> {
    let oid = parse_id(id)?;
    if let Some(steps) = &patch.steps {
        require_vault_write(steps, may_use_secrets)?;
    }
    let (before, after) = with_admin_lock(&tenant.db, async {
        let before = find(tenant, &oid).await?;
        let mut after = before.clone();
        if let Some(description) = patch.description {
            after.description = description;
        }
        if let Some(enabled) = patch.enabled {
            after.enabled = enabled;
        }
        if let Some(fallback) = patch.fallback {
            after.fallback = fallback;
        }
        if let Some(class) = patch.external_class {
            after.external_class = non_empty(class);
        }
        if let Some(limits) = patch.limits {
            after.limits = limits;
        }
        let steps_changed = patch.steps.is_some();
        if let Some(steps) = patch.steps {
            after.steps = steps;
        }
        if steps_changed {
            let secret_rows = secret_issues(tenant, &after.steps).await?;
            if !secret_rows.is_empty() {
                return Err(merged_issues(tenant, &after, false, secret_rows).await);
            }
        }
        let updated = domain::update_dynamic_route(&tenant.db, &after)
            .await
            .map_err(domain_error)?;
        if !updated {
            return Err(ServiceError::NotFound);
        }
        Ok((before, find(tenant, &oid).await?))
    })
    .await?;
    let changed = changed_fields(&before, &after);
    if !changed.is_empty() {
        let subject = format!("{}: {}", after.name, changed.join(", "));
        record_audit(state, tenant, actor, audit::DYNAMIC_ROUTE_UPDATE, &subject).await;
        tracing::info!(
            "instradamento dinamico modificato: tenant {}, id {}, nome {}",
            tenant.slug.as_str(),
            after.id.to_hex(),
            after.name
        );
        regenerate_and_reload(state).await?;
    }
    detail_with_problems(state, tenant, after).await
}

/// Cancella l'instradamento, salvo che sia citato da altri (409 `in_use`
/// con chi lo cita).
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
) -> Result<(), ServiceError> {
    let oid = parse_id(id)?;
    let current = with_admin_lock(&tenant.db, async {
        let current = find(tenant, &oid).await?;
        let deleted = domain::delete_dynamic_route(&tenant.db, &oid)
            .await
            .map_err(domain_error)?;
        if !deleted {
            return Err(ServiceError::NotFound);
        }
        Ok(current)
    })
    .await?;
    record_audit(
        state,
        tenant,
        actor,
        audit::DYNAMIC_ROUTE_DELETE,
        &current.name,
    )
    .await;
    tracing::info!(
        "instradamento dinamico cancellato: tenant {}, id {}, nome {}",
        tenant.slug.as_str(),
        oid.to_hex(),
        current.name
    );
    regenerate_and_reload(state).await
}

// ---------------------------------------------------------------------------
// Registro delle esecuzioni (spec §10.3, §16)
// ---------------------------------------------------------------------------

/// Esecuzioni di un instradamento, dalla più recente, a cursore, per esito,
/// data di inizio e uscita dal ripiego (`fallback`, Ruling P7). Senza
/// passi. Numeri mascherati senza `personal_data`. 404 se l'instradamento
/// non c'è più.
#[allow(clippy::too_many_arguments)]
pub async fn runs(
    _state: &AppState,
    tenant: &TenantContext,
    id: &str,
    page: PageRequest,
    outcome: Option<RunOutcome>,
    since: Option<DateTime>,
    fallback: Option<bool>,
    personal_data: bool,
) -> Result<Page<FlowRunSummary>, ServiceError> {
    let oid = parse_id(id)?;
    find(tenant, &oid).await?;
    flow_runs(
        tenant,
        flow(oid),
        RunQuery {
            page,
            outcome,
            since,
            fallback,
        },
        personal_data,
    )
    .await
}

/// Un'esecuzione con i passi; con `fallback` la destinazione del ripiego.
/// URL, corpi e valori delle variabili solo con `personal_data`. 404 se
/// l'instradamento non c'è più o l'esecuzione non è sua.
pub async fn run(
    _state: &AppState,
    tenant: &TenantContext,
    id: &str,
    run_id: &str,
    personal_data: bool,
) -> Result<FlowRunDetail, ServiceError> {
    let oid = parse_id(id)?;
    let run_oid = parse_id(run_id)?;
    find(tenant, &oid).await?;
    flow_run(tenant, flow(oid), run_oid, personal_data).await
}
