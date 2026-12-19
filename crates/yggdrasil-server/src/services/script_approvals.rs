//! Approvazioni delle richieste `exec` degli script (Fase 5, pezzo 4b, spec
//! `2026-12-17-phase5-muspell-js-design.md` §16.3, piano P2, P9, P10, P19):
//! il servizio della sessione della piattaforma che elenca i record di
//! `script_exec_approvals`, ne mostra il dettaglio con il codice completo
//! dello script e i controlli sul file, e li porta a `approved`, `refused`,
//! `revoked`. Il tenant non scrive mai in questa collezione: lo fa solo
//! questo modulo, con un `PlatformCtx`.
//!
//! Il codice dello script si mostra solo se l'impronta coincide con quella
//! della richiesta e la richiesta c'è ancora tale e quale (P10): altrimenti
//! il record `pending` passa a `superseded`. L'impronta del file del
//! programma non blocca nulla (§16.6): si registra all'approvazione e il
//! dettaglio la mostra accanto a quella di adesso. L'audit della piattaforma
//! porta `<tenant> <script> <nome>`; nel log mai codice, percorsi né
//! argomenti.

use mongodb::bson::oid::ObjectId;
use yggdrasil_db::TenantSlug;
use yggdrasil_heimdall::exec_approvals::{self as store, ExecApproval};
use yggdrasil_heimdall::exec_rules::request_sha256;
use yggdrasil_heimdall::scripts::find_script;
use yggdrasil_wire::Timestamp;
use yggdrasil_wire::scripts::{
    ApprovalStatus, ExecApprovalDetail, ExecApprovalView, FileCheck, Language, ProgramNow,
};

use super::actuators::parse_id;
use super::page::{Page, PageRequest, invalid_cursor};
use super::security::PlatformCtx;
use super::{ServiceError, platform_audit};
use crate::scripts::exec::check_name;
use crate::scripts::program::inspect_program;
use crate::tenant::{AppState, TenantContext};

/// Voci per pagina: massimo.
const MAX_PAGE: u32 = 200;
/// Caratteri della nota di una decisione.
const MAX_NOTE_CHARS: usize = 500;
/// Chi porta a `superseded` un record da una lettura.
const SYSTEM: &str = "sistema";

const NOT_PENDING: &str = "L'approvazione non è più in attesa: ricarica l'elenco.";
const NOT_APPROVED: &str = "Solo un'approvazione già concessa si può revocare: ricarica l'elenco.";
const SUPERSEDED: &str = "Il codice dello script o la richiesta sono cambiati: l'approvazione \
non è più quella da decidere.";
const TENANT_DOWN: &str = "Il database del tenant non ha risposto: riprova fra poco.";
const STORE_DOWN: &str = "Il database di controllo non ha risposto: riprova fra poco.";

fn control_error(error: impl std::fmt::Display) -> ServiceError {
    tracing::error!("approvazioni exec: {error}");
    ServiceError::Unavailable {
        message: STORE_DOWN.to_string(),
    }
}

fn tenant_error(error: impl std::fmt::Display) -> ServiceError {
    tracing::error!("approvazioni exec, lettura dello script: {error}");
    ServiceError::Unavailable {
        message: TENANT_DOWN.to_string(),
    }
}

fn timestamp(date: mongodb::bson::DateTime) -> Timestamp {
    Timestamp(date.timestamp_millis())
}

fn view_of(record: ExecApproval) -> ExecApprovalView {
    ExecApprovalView {
        id: record.id.to_hex(),
        tenant: record.tenant,
        script_id: record.script_id,
        script_name: record.script_name,
        exec_name: record.exec_name,
        revision: record.revision,
        code_sha256: record.code_sha256,
        request_sha256: record.request_sha256,
        request: record.request,
        status: record.status,
        program: record.program,
        requested_at: timestamp(record.requested_at),
        requested_by: record.requested_by,
        decided_at: record.decided_at.map(timestamp),
        decided_by: record.decided_by,
        note: record.note,
    }
}

/// Il testo di una nota: tagliato ai bordi, al più 500 caratteri; vuoto vale
/// assente.
fn clean_note(note: Option<String>) -> Result<Option<String>, ServiceError> {
    let Some(note) = note else {
        return Ok(None);
    };
    let note = note.trim();
    if note.chars().count() > MAX_NOTE_CHARS {
        return Err(ServiceError::invalid(
            "note",
            "La nota è lunga al più 500 caratteri.",
        ));
    }
    Ok((!note.is_empty()).then(|| note.to_string()))
}

fn conflict(field: &'static str, message: impl Into<String>) -> ServiceError {
    ServiceError::Conflict {
        field,
        message: message.into(),
    }
}

async fn load(state: &AppState, id: &str) -> Result<ExecApproval, ServiceError> {
    let oid = parse_id(id)?;
    store::get_approval(&state.mongo.control(), &oid)
        .await
        .map_err(control_error)?
        .ok_or(ServiceError::NotFound)
}

/// Il codice dello script se la coppia del record è ancora quella corrente
/// (P10): lo script c'è, il suo codice ha l'impronta del record e una sua
/// richiesta con lo stesso nome ha la stessa impronta. `None` altrimenti.
async fn current_code(
    state: &AppState,
    record: &ExecApproval,
) -> Result<Option<(String, Language)>, ServiceError> {
    let Ok(slug) = TenantSlug::parse(&record.tenant) else {
        return Ok(None);
    };
    let Ok(script_id) = ObjectId::parse_str(&record.script_id) else {
        return Ok(None);
    };
    let tenant = TenantContext::new(state, slug);
    let Some(script) = find_script(&tenant.db, &script_id)
        .await
        .map_err(tenant_error)?
    else {
        return Ok(None);
    };
    let same_request = script.exec.iter().any(|grant| {
        grant.name == record.exec_name && request_sha256(grant) == record.request_sha256
    });
    if script.code_sha256 == record.code_sha256 && same_request {
        Ok(Some((script.code, script.language)))
    } else {
        Ok(None)
    }
}

/// Porta un `pending` non più corrente a `superseded`. Se un'altra decisione
/// ha già vinto non cambia nulla.
async fn supersede(state: &AppState, record: &ExecApproval) -> Result<(), ServiceError> {
    store::transition(
        &state.mongo.control(),
        &record.id,
        ApprovalStatus::Pending,
        ApprovalStatus::Superseded,
        SYSTEM,
        None,
        None,
    )
    .await
    .map_err(control_error)?;
    Ok(())
}

/// Il conflitto dopo una transizione persa: se nel frattempo il record è
/// diventato `superseded` è questo, altrimenti `not_pending`.
async fn lost(state: &AppState, id: &str) -> Result<ServiceError, ServiceError> {
    Ok(match load(state, id).await?.status {
        ApprovalStatus::Superseded => conflict("superseded", SUPERSEDED),
        _ => conflict("not_pending", NOT_PENDING),
    })
}

async fn audit(state: &AppState, ctx: &PlatformCtx, action: &str, record: &ExecApproval) {
    let subject = format!(
        "{} {} {}",
        record.tenant, record.script_name, record.exec_name
    );
    if let Err(error) = platform_audit::record(
        &state.mongo.control(),
        &ctx.admin.0,
        action,
        &subject,
        ctx.ip,
    )
    .await
    {
        tracing::warn!(
            "audit di piattaforma non scritto ({action}, utente {}): {error:?}",
            ctx.admin.0
        );
    }
}

fn log_decision(record: &ExecApproval, status: ApprovalStatus) {
    tracing::info!(
        "approvazione exec decisa: tenant {}, script {}, nome {}, stato {status:?}",
        record.tenant,
        record.script_id,
        record.exec_name
    );
}

/// Le approvazioni nello stato `status`, per `_id` crescente, a cursore.
pub async fn list(
    state: &AppState,
    status: ApprovalStatus,
    page: PageRequest,
) -> Result<Page<ExecApprovalView>, ServiceError> {
    let limit = page.limit.clamp(1, MAX_PAGE);
    let after = page
        .after
        .as_deref()
        .map(|after| ObjectId::parse_str(after).map_err(|_| invalid_cursor()))
        .transpose()?;
    let records =
        store::list_approvals(&state.mongo.control(), status, after, i64::from(limit) + 1)
            .await
            .map_err(control_error)?;
    let page = Page::from_overfetch(records, limit, |record: &ExecApproval| record.id.to_hex());
    Ok(Page {
        items: page.items.into_iter().map(view_of).collect(),
        next_after: page.next_after,
    })
}

/// Quante approvazioni attendono la piattaforma.
pub async fn count_pending(state: &AppState) -> Result<u64, ServiceError> {
    store::count_pending(&state.mongo.control())
        .await
        .map_err(control_error)
}

/// Dettaglio: il codice completo dello script solo se è ancora quello della
/// richiesta, i controlli sul file con le impronte e il file com'è adesso
/// (se i controlli sono tutti verdi). Un `pending` non più corrente passa a
/// `superseded` (P10).
pub async fn get(state: &AppState, id: &str) -> Result<ExecApprovalDetail, ServiceError> {
    let mut record = load(state, id).await?;
    let current_script = current_code(state, &record).await?;
    let (code, language) = match current_script {
        Some((code, language)) => (Some(code), Some(language)),
        None => (None, None),
    };
    if code.is_none() && record.status == ApprovalStatus::Pending {
        supersede(state, &record).await?;
        record = load(state, id).await?;
    }
    let inspection = inspect_program(&record.request, true).await;
    let current = inspection.facts.map(|facts| ProgramNow {
        canonical_path: facts.canonical_path,
        sha256: facts.sha256_at_approval,
        size: facts.size,
        interpreter_sha256: facts.interpreter.map(|file| file.sha256_at_approval),
        loader_sha256: facts.loader.map(|file| file.sha256_at_approval),
    });
    Ok(ExecApprovalDetail {
        approval: view_of(record),
        code_current: code.is_some(),
        code,
        language,
        checks: inspection.checks,
        current,
    })
}

/// Concede l'approvazione: il record deve essere `pending` e la coppia
/// ancora corrente (409 `superseded`, e il record passa a `superseded`); il
/// file deve passare i nove controlli con le impronte (409 `program_invalid`
/// con i nomi dei falliti); poi si scrive il programma con le impronte.
pub async fn approve(
    state: &AppState,
    ctx: &PlatformCtx,
    id: &str,
    note: Option<String>,
) -> Result<ExecApprovalView, ServiceError> {
    let note = clean_note(note)?;
    let record = load(state, id).await?;
    if record.status == ApprovalStatus::Superseded {
        return Err(conflict("superseded", SUPERSEDED));
    }
    if record.status != ApprovalStatus::Pending {
        return Err(conflict("not_pending", NOT_PENDING));
    }
    if current_code(state, &record).await?.is_none() {
        supersede(state, &record).await?;
        return Err(conflict("superseded", SUPERSEDED));
    }
    let inspection = inspect_program(&record.request, true).await;
    let failed: Vec<&'static str> = inspection
        .checks
        .iter()
        .filter(|check: &&FileCheck| !check.ok)
        .map(|check| check_name(check.name))
        .collect();
    let facts = match inspection.facts {
        Some(facts) if failed.is_empty() => facts,
        _ => {
            let names = if failed.is_empty() {
                "format".to_string()
            } else {
                failed.join(", ")
            };
            return Err(conflict(
                "program_invalid",
                format!("Il programma non supera i controlli: {names}."),
            ));
        }
    };
    let won = store::transition(
        &state.mongo.control(),
        &record.id,
        ApprovalStatus::Pending,
        ApprovalStatus::Approved,
        &ctx.admin.0,
        note,
        Some(facts),
    )
    .await
    .map_err(control_error)?;
    if !won {
        return Err(lost(state, id).await?);
    }
    audit(state, ctx, platform_audit::SCRIPT_EXEC_APPROVE, &record).await;
    log_decision(&record, ApprovalStatus::Approved);
    Ok(view_of(load(state, id).await?))
}

/// Rifiuta un `pending`; la nota (1-500 caratteri) è obbligatoria.
pub async fn refuse(
    state: &AppState,
    ctx: &PlatformCtx,
    id: &str,
    note: String,
) -> Result<ExecApprovalView, ServiceError> {
    let note = clean_note(Some(note))?
        .ok_or_else(|| ServiceError::invalid("note", "La nota è obbligatoria."))?;
    let record = load(state, id).await?;
    let won = store::transition(
        &state.mongo.control(),
        &record.id,
        ApprovalStatus::Pending,
        ApprovalStatus::Refused,
        &ctx.admin.0,
        Some(note),
        None,
    )
    .await
    .map_err(control_error)?;
    if !won {
        return Err(lost(state, id).await?);
    }
    audit(state, ctx, platform_audit::SCRIPT_EXEC_REFUSE, &record).await;
    log_decision(&record, ApprovalStatus::Refused);
    Ok(view_of(load(state, id).await?))
}

/// Revoca un'approvazione concessa; la nota è facoltativa. Il programma
/// registrato resta nel record, per la storia.
pub async fn revoke(
    state: &AppState,
    ctx: &PlatformCtx,
    id: &str,
    note: Option<String>,
) -> Result<ExecApprovalView, ServiceError> {
    let note = clean_note(note)?;
    let record = load(state, id).await?;
    let won = store::transition(
        &state.mongo.control(),
        &record.id,
        ApprovalStatus::Approved,
        ApprovalStatus::Revoked,
        &ctx.admin.0,
        note,
        None,
    )
    .await
    .map_err(control_error)?;
    if !won {
        return Err(conflict(
            "not_pending",
            if record.status == ApprovalStatus::Pending {
                NOT_APPROVED
            } else {
                NOT_PENDING
            },
        ));
    }
    audit(state, ctx, platform_audit::SCRIPT_EXEC_REVOKE, &record).await;
    log_decision(&record, ApprovalStatus::Revoked);
    Ok(view_of(load(state, id).await?))
}
