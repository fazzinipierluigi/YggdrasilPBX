//! Servizio degli attuatori (Fase 5, pezzo 2, spec §13-§15): elenco,
//! dettaglio, creazione, modifica, cancellazione e registro delle
//! esecuzioni. Lo usano v1, pannello e TUI; i permessi (`Actuators`, e
//! `Vault: Scrittura` per i passi con una credenziale) li controlla chi
//! chiama: il secondo arriva come `may_use_secrets` (Ruling P6). Scrivere un
//! `auth` vuol dire poter mandare il valore a un host scelto da chi scrive,
//! quindi serve chi gestisce già i valori del portafoglio.
//!
//! I tipi sono quelli di `yggdrasil_wire::actuators` (Ruling P10), gli
//! stessi di pannello e TUI. La validazione è in tre strati che si sommano
//! in un solo 422 (Ruling P3): heimdall (struttura), telephony (audio,
//! destinazioni, classe esterna, interni, numero, giri) e, qui, i segreti
//! (esistenza e compatibilità). Le scritture stanno nel blocco del tenant
//! (`with_admin_lock`): il conteggio del limite e l'inserimento non
//! corrono fra loro.
//!
//! Nei log solo id, numero e nome; mai passi, URL o valori. Il valore di un
//! segreto non passa di qui: si controlla solo che esista e di che tipo sia.

use super::actor::Actor;
use super::page::{Page, PageRequest, invalid_cursor, join_key, split_key};
use super::users::{record_audit, with_admin_lock};
use super::{ServiceError, audit, regenerate_and_reload, vault};
use crate::tenant::{AppState, TenantContext};
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, doc};
use yggdrasil_heimdall::error::StepIssue;
use yggdrasil_heimdall::limits::DEFAULT_TOTAL_S;
use yggdrasil_heimdall::runs::{
    self, FlowFilter, FlowRun, RunOutcome, ScriptRecord, StepRecord, StepResult,
};
use yggdrasil_telephony::TelephonyError;
use yggdrasil_telephony::actuator::{self as domain, Actuator};
use yggdrasil_telephony::cdr::number::normalize;
use yggdrasil_vault::{SecretDoc, SecretKind};
use yggdrasil_wire::Timestamp;
use yggdrasil_wire::flow::{AuthMode, HttpAuth, Step, walk_steps};

pub use yggdrasil_wire::actuators::{
    ActuatorDetail, ActuatorInput, ActuatorLimits, ActuatorPatchInput, ActuatorSummary,
    FlowRunDetail, FlowRunSummary, StepIssueRow,
};
use yggdrasil_wire::actuators::{
    FlowRunError, HttpRunRow, RunStepRow, ScriptDbRow, ScriptErrorRow, ScriptHttpRow, ScriptLogRow,
    ScriptRunRow, VarRow,
};

/// Voci per pagina: massimo.
const MAX_PAGE: u32 = 200;

/// Il tipo del registro per gli attuatori.
pub(crate) const FLOW_KIND: &str = "actuator";

const DUPLICATE_NAME: &str = "Esiste già un attuatore con questo nome.";
const DUPLICATE_NUMBER: &str = "Il numero è già usato da un altro elemento.";

// ---------------------------------------------------------------------------
// Riferimenti ai segreti (spec §13.3; chi li legge è
// [`super::FlowSecretReferences`], per attuatori e instradamenti)
// ---------------------------------------------------------------------------

/// `(percorso, auth)` di ogni passo `http` con una credenziale, rami
/// compresi. Il percorso è quello dei campi del JSON (`2.then.0`).
pub(crate) fn secret_uses(steps: &[Step]) -> Vec<(String, &HttpAuth)> {
    let mut found = Vec::new();
    walk_steps(steps, &mut |path, step| {
        if let Step::Http(http) = step
            && let Some(auth) = &http.auth
        {
            found.push((path.to_string(), auth));
        }
    });
    found
}

// ---------------------------------------------------------------------------
// Aiuti
// ---------------------------------------------------------------------------

pub(crate) fn parse_id(id: &str) -> Result<ObjectId, ServiceError> {
    ObjectId::parse_str(id).map_err(|_| ServiceError::NotFound)
}

pub(crate) fn timestamp(date: DateTime) -> Option<Timestamp> {
    Some(Timestamp(date.timestamp_millis()))
}

pub(crate) fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|text| !text.trim().is_empty())
}

async fn find(tenant: &TenantContext, id: &ObjectId) -> Result<Actuator, ServiceError> {
    domain::find_actuator(&tenant.db, id)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)
}

fn subject_of(actuator: &Actuator) -> String {
    format!("{} {}", actuator.number, actuator.name)
}

/// Il nome è già di un altro attuatore (maiuscole ignorate).
async fn name_taken(
    tenant: &TenantContext,
    name: &str,
    except: Option<&ObjectId>,
) -> Result<bool, ServiceError> {
    let lower = name.to_lowercase();
    Ok(domain::list_actuators(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .iter()
        .any(|other| other.name.to_lowercase() == lower && Some(&other.id) != except))
}

fn issue_row(path: impl Into<String>, message: impl Into<String>) -> StepIssue {
    StepIssue {
        path: path.into(),
        message: message.into(),
    }
}

/// Le righe del 422 dei passi: `field: "steps"` e una riga per errore.
pub(crate) fn steps_invalid(rows: Vec<StepIssue>) -> ServiceError {
    ServiceError::StepsInvalid { rows }
}

/// Errore del dominio degli attuatori come esito del servizio. I messaggi
/// sono quelli del dominio, già senza valori; il campo si ricava dal testo
/// dove il dominio non lo dice.
fn domain_error(error: TelephonyError) -> ServiceError {
    match error {
        TelephonyError::InvalidSteps(rows) => steps_invalid(rows),
        TelephonyError::LimitReached(max) => ServiceError::LimitReached {
            message: format!("Al massimo {max} attuatori per tenant."),
        },
        TelephonyError::AlreadyExists => ServiceError::Conflict {
            field: "number",
            message: DUPLICATE_NUMBER.to_string(),
        },
        error @ TelephonyError::Cycle(_) => ServiceError::Conflict {
            field: "cycle",
            message: error.to_string(),
        },
        TelephonyError::NotFound(message) => ServiceError::ReferenceMissing {
            field: if message.contains("interno") {
                "allowed_extensions"
            } else {
                "external_class"
            },
            message,
        },
        error @ TelephonyError::ExternalClassRequired => {
            ServiceError::from_validation(error, "external_class", false)
        }
        TelephonyError::InvalidValue(message) | TelephonyError::InvalidIdentifier(message) => {
            let field = if message.starts_with("nome dell'attuatore") {
                "name"
            } else if message.starts_with("descrizione") {
                "description"
            } else if message.starts_with("tempo complessivo") {
                "limits"
            } else if message.contains("interno") {
                "allowed_extensions"
            } else if message.contains("audio") {
                "error_sound"
            } else {
                "number"
            };
            ServiceError::Invalid { field, message }
        }
        error => ServiceError::from_validation(error, "number", false),
    }
}

// ---------------------------------------------------------------------------
// Segreti (Ruling P3 e P6)
// ---------------------------------------------------------------------------

/// Con un `auth` nel corpo serve `Vault: Scrittura` (403 senza).
pub(crate) fn require_vault_write(
    steps: &[Step],
    may_use_secrets: bool,
) -> Result<(), ServiceError> {
    if !may_use_secrets && !secret_uses(steps).is_empty() {
        return Err(ServiceError::Forbidden);
    }
    Ok(())
}

/// Le righe dei segreti: ogni `secret_id` esiste e il suo tipo è
/// compatibile con `mode` (`basic` solo con `basic`; gli altri solo con
/// `token`; `database` mai). Il percorso è quello del campo
/// (`steps.2.auth.secret_id`).
pub(crate) async fn secret_issues(
    tenant: &TenantContext,
    steps: &[Step],
) -> Result<Vec<StepIssue>, ServiceError> {
    let mut issues = Vec::new();
    for (path, auth) in secret_uses(steps) {
        let field = format!("steps.{path}.auth.secret_id");
        let found = match ObjectId::parse_str(&auth.secret_id) {
            Ok(oid) => vault_secret(tenant, &oid).await?,
            Err(_) => None,
        };
        let Some(secret) = found else {
            issues.push(issue_row(field, "la credenziale non esiste"));
            continue;
        };
        let compatible = match (secret.kind, auth.mode) {
            (SecretKind::Database, _) => {
                issues.push(issue_row(
                    field,
                    "una credenziale di tipo «database» non si usa in un passo",
                ));
                continue;
            }
            (SecretKind::Basic, AuthMode::Basic) => true,
            (SecretKind::Token, AuthMode::Basic) | (SecretKind::Basic, _) => false,
            (SecretKind::Token, _) => true,
        };
        if !compatible {
            let message = if auth.mode == AuthMode::Basic {
                "la modalità «basic» richiede una credenziale di tipo «basic»"
            } else {
                "questa modalità richiede una credenziale di tipo «token»"
            };
            issues.push(issue_row(field, message));
        }
    }
    Ok(issues)
}

async fn vault_secret(
    tenant: &TenantContext,
    oid: &ObjectId,
) -> Result<Option<SecretDoc>, ServiceError> {
    tenant
        .db
        .collection::<SecretDoc>(yggdrasil_vault::VAULT_SECRETS_COLLECTION)
        .find_one(doc! { "_id": oid })
        .await
        .map_err(ServiceError::internal)
}

/// Segnalazioni del dettaglio: segreti citati che mancano o che non si
/// decifrano con la chiave corrente. Testo senza valori.
pub(crate) async fn problems_of(
    state: &AppState,
    tenant: &TenantContext,
    steps: &[Step],
) -> Result<Vec<String>, ServiceError> {
    let mut problems = Vec::new();
    for (path, auth) in secret_uses(steps) {
        match vault::decryptable(state, tenant, &auth.secret_id).await {
            Ok(true) => {}
            Ok(false) => problems.push(format!(
                "Passo {path}: la credenziale non si decifra con la chiave corrente."
            )),
            Err(ServiceError::NotFound) => {
                problems.push(format!("Passo {path}: la credenziale non esiste più."));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(problems)
}

// ---------------------------------------------------------------------------
// Conversioni
// ---------------------------------------------------------------------------

fn summary_of(actuator: &Actuator, last_outcome: Option<RunOutcome>) -> ActuatorSummary {
    ActuatorSummary {
        id: actuator.id.to_hex(),
        number: actuator.number.clone(),
        name: actuator.name.clone(),
        description: actuator.description.clone(),
        enabled: actuator.enabled,
        steps_count: u32::try_from(actuator.steps.len()).unwrap_or(u32::MAX),
        last_outcome: last_outcome.map(|outcome| outcome_code(outcome).to_string()),
    }
}

fn detail_of(actuator: Actuator, problems: Vec<String>) -> ActuatorDetail {
    ActuatorDetail {
        id: actuator.id.to_hex(),
        number: actuator.number,
        name: actuator.name,
        description: actuator.description,
        enabled: actuator.enabled,
        allowed_extensions: actuator.allowed_extensions,
        external_class: actuator.external_class,
        error_sound: actuator.error_sound,
        limits: actuator.limits,
        steps: actuator.steps,
        problems,
        created_at: timestamp(actuator.created_at),
        updated_at: timestamp(actuator.updated_at),
    }
}

/// Il codice dell'esito nella v1 e nel documento.
pub fn outcome_code(outcome: RunOutcome) -> &'static str {
    match outcome {
        RunOutcome::Running => "running",
        RunOutcome::Completed => "completed",
        RunOutcome::Hangup => "hangup",
        RunOutcome::Goto => "goto",
        RunOutcome::CallerHangup => "caller_hangup",
        RunOutcome::Failed => "failed",
        RunOutcome::TimedOut => "timed_out",
        RunOutcome::Rejected => "rejected",
        RunOutcome::Interrupted => "interrupted",
    }
}

/// L'esito con questo codice.
pub fn parse_outcome(code: &str) -> Option<RunOutcome> {
    [
        RunOutcome::Running,
        RunOutcome::Completed,
        RunOutcome::Hangup,
        RunOutcome::Goto,
        RunOutcome::CallerHangup,
        RunOutcome::Failed,
        RunOutcome::TimedOut,
        RunOutcome::Rejected,
        RunOutcome::Interrupted,
    ]
    .into_iter()
    .find(|outcome| outcome_code(*outcome) == code)
}

fn result_code(result: StepResult) -> &'static str {
    match result {
        StepResult::Ok => "ok",
        StepResult::Error => "error",
        StepResult::HandledError => "handled_error",
        StepResult::Cancelled => "cancelled",
    }
}

// ---------------------------------------------------------------------------
// Operazioni
// ---------------------------------------------------------------------------

/// Elenco per numero, a cursore (il numero dell'ultima voce), con filtro
/// per testo (numero o nome, maiuscole ignorate) e per stato. Senza passi
/// né segnalazioni; con l'esito dell'ultima esecuzione.
pub async fn list(
    _state: &AppState,
    tenant: &TenantContext,
    page: PageRequest,
    q: Option<String>,
    enabled: Option<bool>,
) -> Result<Page<ActuatorSummary>, ServiceError> {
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
    let mut found: Vec<Actuator> = domain::list_actuators(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .into_iter()
        .filter(|actuator| enabled.is_none_or(|wanted| actuator.enabled == wanted))
        .filter(|actuator| {
            needle.as_deref().is_none_or(|needle| {
                actuator.number.contains(needle) || actuator.name.to_lowercase().contains(needle)
            })
        })
        .filter(|actuator| {
            after
                .as_deref()
                .is_none_or(|after| actuator.number.as_str() > after)
        })
        .collect();
    found.sort_by(|a, b| a.number.cmp(&b.number));
    found.truncate(usize::try_from(limit).unwrap_or(usize::MAX) + 1);
    let page = Page::from_overfetch(found, limit, |actuator: &Actuator| actuator.number.clone());
    let mut items = Vec::with_capacity(page.items.len());
    for actuator in &page.items {
        let last = last_outcome(tenant, FLOW_KIND, actuator.id).await?;
        items.push(summary_of(actuator, last));
    }
    Ok(Page {
        items,
        next_after: page.next_after,
    })
}

/// L'esito dell'ultima esecuzione registrata del flusso `kind`/`id`.
pub(crate) async fn last_outcome(
    tenant: &TenantContext,
    kind: &str,
    id: ObjectId,
) -> Result<Option<RunOutcome>, ServiceError> {
    Ok(runs::list_runs(
        &tenant.db,
        FlowFilter { kind, id },
        None,
        None,
        None,
        None,
        1,
    )
    .await
    .map_err(ServiceError::internal)?
    .first()
    .map(|run| run.outcome))
}

/// Dettaglio, con le segnalazioni sui segreti.
pub async fn get(
    state: &AppState,
    tenant: &TenantContext,
    id: &str,
) -> Result<ActuatorDetail, ServiceError> {
    let actuator = find(tenant, &parse_id(id)?).await?;
    let problems = problems_of(state, tenant, &actuator.steps).await?;
    Ok(detail_of(actuator, problems))
}

/// Unisce le righe dei segreti a quelle di telephony (e heimdall) in un
/// solo 422: il controllo del dominio senza scrivere, poi le righe dei
/// segreti. Con le righe dei segreti si risponde sempre 422, anche se il
/// dominio dà un altro errore (vale prima il 422, Ruling P3).
async fn merged_issues(
    tenant: &TenantContext,
    actuator: &Actuator,
    create: bool,
    secret_rows: Vec<StepIssue>,
) -> ServiceError {
    match domain::check_actuator(&tenant.db, actuator, create).await {
        Err(TelephonyError::InvalidSteps(mut rows)) => {
            rows.extend(secret_rows);
            steps_invalid(rows)
        }
        _ => steps_invalid(secret_rows),
    }
}

/// Crea un attuatore. `may_use_secrets`: l'attore ha `Vault: Scrittura`
/// (403 se il corpo ha un `auth` e non l'ha). Rigenera il dialplan.
pub async fn create(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    input: ActuatorInput,
    may_use_secrets: bool,
) -> Result<ActuatorDetail, ServiceError> {
    require_vault_write(&input.steps, may_use_secrets)?;
    let now = DateTime::now();
    let candidate = Actuator {
        id: ObjectId::new(),
        number: input.number,
        name: input.name,
        name_lower: String::new(),
        description: input.description,
        enabled: input.enabled,
        allowed_extensions: input.allowed_extensions,
        external_class: non_empty(input.external_class),
        error_sound: non_empty(input.error_sound),
        limits: input.limits.unwrap_or(ActuatorLimits {
            total_s: DEFAULT_TOTAL_S,
        }),
        steps: input.steps,
        created_at: now,
        updated_at: now,
    };
    let created = with_admin_lock(&tenant.db, async {
        if name_taken(tenant, &candidate.name, None).await? {
            return Err(ServiceError::Conflict {
                field: "name",
                message: DUPLICATE_NAME.to_string(),
            });
        }
        let secret_rows = secret_issues(tenant, &candidate.steps).await?;
        if !secret_rows.is_empty() {
            return Err(merged_issues(tenant, &candidate, true, secret_rows).await);
        }
        let id = domain::create_actuator(&tenant.db, &candidate)
            .await
            .map_err(domain_error)?;
        find(tenant, &id).await
    })
    .await?;
    record_audit(
        state,
        tenant,
        actor,
        audit::ACTUATOR_CREATE,
        &subject_of(&created),
    )
    .await;
    tracing::info!(
        "attuatore creato: tenant {}, id {}, numero {}",
        tenant.slug.as_str(),
        created.id.to_hex(),
        created.number
    );
    regenerate_and_reload(state).await?;
    let problems = problems_of(state, tenant, &created.steps).await?;
    Ok(detail_of(created, problems))
}

/// Il nome dei campi cambiati, per l'audit (`steps` come «passi»).
fn changed_fields(before: &Actuator, after: &Actuator) -> Vec<&'static str> {
    let mut changed = Vec::new();
    if before.name != after.name {
        changed.push("name");
    }
    if before.description != after.description {
        changed.push("description");
    }
    if before.enabled != after.enabled {
        changed.push("enabled");
    }
    if before.allowed_extensions != after.allowed_extensions {
        changed.push("allowed_extensions");
    }
    if before.external_class != after.external_class {
        changed.push("external_class");
    }
    if before.error_sound != after.error_sound {
        changed.push("error_sound");
    }
    if before.limits != after.limits {
        changed.push("limits");
    }
    if before.steps != after.steps {
        changed.push("passi");
    }
    changed
}

/// Modifica parziale: un campo assente resta com'è. Il numero non si
/// cambia. Con `steps` nel corpo e un `auth` serve `may_use_secrets`.
pub async fn update(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
    patch: ActuatorPatchInput,
    may_use_secrets: bool,
) -> Result<ActuatorDetail, ServiceError> {
    let oid = parse_id(id)?;
    if let Some(steps) = &patch.steps {
        require_vault_write(steps, may_use_secrets)?;
    }
    let (before, after) = with_admin_lock(&tenant.db, async {
        let before = find(tenant, &oid).await?;
        let mut after = before.clone();
        if let Some(name) = patch.name {
            after.name = name;
        }
        if let Some(description) = patch.description {
            after.description = description;
        }
        if let Some(enabled) = patch.enabled {
            after.enabled = enabled;
        }
        if let Some(extensions) = patch.allowed_extensions {
            after.allowed_extensions = extensions;
        }
        if let Some(class) = patch.external_class {
            after.external_class = non_empty(class);
        }
        if let Some(sound) = patch.error_sound {
            after.error_sound = non_empty(sound);
        }
        if let Some(limits) = patch.limits {
            after.limits = limits;
        }
        let steps_changed = patch.steps.is_some();
        if let Some(steps) = patch.steps {
            after.steps = steps;
        }
        if after.name != before.name && name_taken(tenant, &after.name, Some(&oid)).await? {
            return Err(ServiceError::Conflict {
                field: "name",
                message: DUPLICATE_NAME.to_string(),
            });
        }
        if steps_changed {
            let secret_rows = secret_issues(tenant, &after.steps).await?;
            if !secret_rows.is_empty() {
                return Err(merged_issues(tenant, &after, false, secret_rows).await);
            }
        }
        let updated = domain::update_actuator(&tenant.db, &after)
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
        let subject = format!("{}: {}", subject_of(&after), changed.join(", "));
        record_audit(state, tenant, actor, audit::ACTUATOR_UPDATE, &subject).await;
        tracing::info!(
            "attuatore modificato: tenant {}, id {}, numero {}",
            tenant.slug.as_str(),
            after.id.to_hex(),
            after.number
        );
        regenerate_and_reload(state).await?;
    }
    let problems = problems_of(state, tenant, &after.steps).await?;
    Ok(detail_of(after, problems))
}

/// Cancella l'attuatore, salvo che sia citato da altri (409 `in_use`).
pub async fn delete(
    state: &AppState,
    tenant: &TenantContext,
    actor: &Actor,
    id: &str,
) -> Result<(), ServiceError> {
    let oid = parse_id(id)?;
    let current = with_admin_lock(&tenant.db, async {
        let current = find(tenant, &oid).await?;
        let deleted = domain::delete_actuator(&tenant.db, &oid)
            .await
            .map_err(|error| ServiceError::from_validation(error, "number", false))?;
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
        audit::ACTUATOR_DELETE,
        &subject_of(&current),
    )
    .await;
    tracing::info!(
        "attuatore cancellato: tenant {}, id {}, numero {}",
        tenant.slug.as_str(),
        oid.to_hex(),
        current.number
    );
    regenerate_and_reload(state).await
}

// ---------------------------------------------------------------------------
// Registro delle esecuzioni (spec §14)
// ---------------------------------------------------------------------------

/// Paese predefinito del tenant, per normalizzare i numeri da mascherare.
pub(crate) async fn settings_country(tenant: &TenantContext) -> Result<String, ServiceError> {
    Ok(yggdrasil_telephony::settings::get_settings(&tenant.db)
        .await
        .map_err(ServiceError::internal)?
        .default_country)
}

/// Numero come lo mostra il registro: intero con `personal_data`,
/// altrimenti mascherato come nel registro chiamate; un interno e il numero
/// dell'attuatore stesso restano com'è.
async fn shown(
    tenant: &TenantContext,
    country: &str,
    own_number: &str,
    number: &str,
    personal_data: bool,
) -> Result<String, ServiceError> {
    if personal_data || number.is_empty() || number == own_number {
        return Ok(number.to_string());
    }
    let internal = yggdrasil_telephony::extension::find_extension(&tenant.db, number)
        .await
        .map_err(ServiceError::internal)?
        .is_some();
    if internal {
        return Ok(number.to_string());
    }
    Ok(super::cdr::shown_number(&normalize(number, country), false))
}

async fn run_summary(
    tenant: &TenantContext,
    country: &str,
    run: &FlowRun,
    personal_data: bool,
) -> Result<FlowRunSummary, ServiceError> {
    Ok(FlowRunSummary {
        id: run.id.to_hex(),
        started_at: timestamp(run.started_at),
        duration_ms: run.duration_ms,
        outcome: outcome_code(run.outcome).to_string(),
        caller_number: Some(
            shown(
                tenant,
                country,
                &run.flow.number,
                &run.caller_number,
                personal_data,
            )
            .await?,
        ),
        dialed: Some(
            shown(
                tenant,
                country,
                &run.flow.number,
                &run.dialed,
                personal_data,
            )
            .await?,
        ),
        fallback: run.fallback,
    })
}

fn step_row(step: &StepRecord, personal_data: bool) -> RunStepRow {
    RunStepRow {
        path: step.path.clone(),
        kind: step.kind.clone(),
        started_ms: step.started_ms,
        duration_ms: step.duration_ms,
        result: result_code(step.result).to_string(),
        error: step.error.clone(),
        http: step.http.as_ref().map(|http| HttpRunRow {
            method: http.method.clone(),
            url: personal_data.then(|| http.url.clone()),
            status: http.status,
            bytes: http.bytes.map(u64::from),
            request_body: http.request_body.clone().filter(|_| personal_data),
            response_body: http.response_body.clone().filter(|_| personal_data),
        }),
        branch: step.branch.clone(),
        condition_results: step.condition_results.clone(),
        vars: step
            .vars
            .iter()
            .map(|var| VarRow {
                name: var.name.clone(),
                value: personal_data.then(|| var.value.clone()),
            })
            .collect(),
        script: step
            .script
            .as_ref()
            .map(|script| script_row(script, personal_data)),
    }
}

/// La voce `script` di un passo (spec degli script §19): URL, righe di log
/// e messaggio d'errore solo con `personal_data` (possono portare numeri e
/// dati del CRM). I testi sono già mascherati dai segreti.
fn script_row(script: &ScriptRecord, personal_data: bool) -> ScriptRunRow {
    ScriptRunRow {
        id: script.id.clone(),
        name: script.name.clone(),
        revision: script.revision,
        language: yggdrasil_ui::scripts::language_code(script.language).to_string(),
        sha: script.sha.clone(),
        http: script
            .http
            .iter()
            .map(|http| ScriptHttpRow {
                method: http.method.clone(),
                url: http.url.clone().filter(|_| personal_data),
                status: http.status,
                error: http.error.clone(),
                bytes: http.bytes,
                duration_ms: http.duration_ms,
                credential: http.credential.clone(),
            })
            .collect(),
        logs: personal_data.then(|| {
            script
                .logs
                .iter()
                .map(|line| ScriptLogRow {
                    level: line.level.clone(),
                    text: line.text.clone(),
                })
                .collect()
        }),
        error: script.error.as_ref().map(|error| ScriptErrorRow {
            kind: error.kind.clone(),
            message: error.message.clone().filter(|_| personal_data),
            line: error.line,
        }),
        // Operazioni sui database (pezzo 6, §22): testo SQL (o filtro) e
        // messaggio del database solo con `personal_data`.
        db: script
            .db
            .iter()
            .map(|op| ScriptDbRow {
                grant: op.grant.clone(),
                engine: op.engine.clone(),
                op: op.op.clone(),
                verb: op.verb.clone(),
                sha: op.sha.clone(),
                sql: op.sql.clone().filter(|_| personal_data),
                params: op.params,
                rows: op.rows,
                affected: op.affected,
                count: op.count,
                truncated: op.truncated,
                bytes: op.bytes,
                duration_ms: op.duration_ms,
                error: op.error.clone(),
                message: op.message.clone().filter(|_| personal_data),
            })
            .collect(),
    }
}

/// Esecuzioni di un attuatore, dalla più recente, a cursore, per esito e
/// per data di inizio. Senza passi. Numeri mascherati senza
/// `personal_data`.
pub async fn runs(
    _state: &AppState,
    tenant: &TenantContext,
    id: &str,
    page: PageRequest,
    outcome: Option<RunOutcome>,
    since: Option<DateTime>,
    personal_data: bool,
) -> Result<Page<FlowRunSummary>, ServiceError> {
    let oid = parse_id(id)?;
    find(tenant, &oid).await?;
    flow_runs(
        tenant,
        FlowFilter {
            kind: FLOW_KIND,
            id: oid,
        },
        RunQuery {
            page,
            outcome,
            since,
            fallback: None,
        },
        personal_data,
    )
    .await
}

/// Filtri del registro di un flusso (Ruling P7: `fallback` solo per gli
/// instradamenti dinamici).
pub(crate) struct RunQuery {
    pub page: PageRequest,
    pub outcome: Option<RunOutcome>,
    pub since: Option<DateTime>,
    pub fallback: Option<bool>,
}

/// Il registro di un flusso già trovato: pagina a cursore, dalla più
/// recente, senza passi, numeri mascherati senza `personal_data`.
pub(crate) async fn flow_runs(
    tenant: &TenantContext,
    flow: FlowFilter<'_>,
    query: RunQuery,
    personal_data: bool,
) -> Result<Page<FlowRunSummary>, ServiceError> {
    let limit = query.page.limit.clamp(1, MAX_PAGE);
    let cursor = match &query.page.after {
        Some(key) => {
            let (millis, run_id) = split_key(key).ok_or_else(invalid_cursor)?;
            let millis: i64 = millis.parse().map_err(|_| invalid_cursor())?;
            let run_id = ObjectId::parse_str(run_id).map_err(|_| invalid_cursor())?;
            Some((DateTime::from_millis(millis), run_id))
        }
        None => None,
    };
    let found = runs::list_runs(
        &tenant.db,
        flow,
        query.outcome,
        query.since,
        query.fallback,
        cursor,
        i64::from(limit) + 1,
    )
    .await
    .map_err(ServiceError::internal)?;
    let page = Page::from_overfetch(found, limit, |run: &FlowRun| {
        join_key(
            &run.started_at.timestamp_millis().to_string(),
            &run.id.to_hex(),
        )
    });
    let country = settings_country(tenant).await?;
    let mut items = Vec::with_capacity(page.items.len());
    for run in &page.items {
        items.push(run_summary(tenant, &country, run, personal_data).await?);
    }
    Ok(Page {
        items,
        next_after: page.next_after,
    })
}

/// Un'esecuzione con i passi. URL, corpi e valori delle variabili solo con
/// `personal_data`, altrimenti `null`. Come [`runs`], 404 se l'attuatore
/// non c'è più.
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
    flow_run(
        tenant,
        FlowFilter {
            kind: FLOW_KIND,
            id: oid,
        },
        run_oid,
        personal_data,
    )
    .await
}

/// Un'esecuzione di un flusso già trovato, con i passi; 404 se non è sua.
pub(crate) async fn flow_run(
    tenant: &TenantContext,
    flow: FlowFilter<'_>,
    run_oid: ObjectId,
    personal_data: bool,
) -> Result<FlowRunDetail, ServiceError> {
    let run = runs::get_run(&tenant.db, flow, run_oid)
        .await
        .map_err(ServiceError::internal)?
        .ok_or(ServiceError::NotFound)?;
    let country = settings_country(tenant).await?;
    Ok(FlowRunDetail {
        summary: run_summary(tenant, &country, &run, personal_data).await?,
        call_id: run.call_id.clone(),
        ended_at: run.ended_at.and_then(timestamp),
        destination: run.destination.clone(),
        error: run.error.as_ref().map(|error| FlowRunError {
            code: error.code.clone(),
            step: error.step.clone(),
        }),
        steps: run
            .steps
            .iter()
            .map(|step| step_row(step, personal_data))
            .collect(),
    })
}
