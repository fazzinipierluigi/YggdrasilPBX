//! Backend delle server function della pagina della piattaforma
//! «Approvazioni degli script» (`yggdrasil_ui::server::platform_scripts`,
//! Fase 5, pezzo 4b, spec degli script §16.3, piano P10, P19): sessione di
//! piattaforma, poi lo strato di servizio
//! [`crate::services::script_approvals`]. Le regole stanno solo lì; qui
//! la guardia, la conversione dei campi e le viste.
//!
//! Il codice dello script e i percorsi dei programmi vanno solo alla
//! sessione della piattaforma. Verso il browser vanno i messaggi
//! dell'elenco chiuso (`yggdrasil_ui::platform_scripts`), mai il testo del
//! dominio. Nel log nessun codice, percorso né argomento.

use crate::login::server_fn_client_ip;
use crate::services::ServiceError;
use crate::services::page::PageRequest;
use crate::services::script_approvals as service;
use crate::services::security::PlatformCtx;
use crate::ui_manage::{app_state, fail_as, require_platform, timestamp_seconds, with_status};
use axum::http::StatusCode;
use yggdrasil_ui::platform_scripts as texts;
use yggdrasil_ui::server::{
    ApprovalRow, ApprovalsPage, ExecApprovalDetail, ManageError, ManageFuture,
    PlatformScriptsBackend, SERVICE_UNAVAILABLE,
};
use yggdrasil_wire::scripts::{ApprovalStatus, ExecApprovalView};

/// Voci per pagina dell'elenco.
const PAGE_LIMIT: u32 = 200;

pub const BACKEND: PlatformScriptsBackend = PlatformScriptsBackend {
    platform_script_approvals,
    platform_script_approval,
    platform_script_approve,
    platform_script_refuse,
    platform_script_revoke,
};

// -------------------------------------------------------------- errori ----

/// Messaggio dell'elenco chiuso per un esito del servizio: mai il testo del
/// dominio.
pub(crate) fn approval_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::NotFound => ManageError::general(texts::NOT_FOUND),
        ServiceError::Invalid { field: "note", .. } => {
            ManageError::at("note", texts::NOTE_TOO_LONG)
        }
        ServiceError::Invalid { .. } => ManageError::general(texts::NOT_FOUND),
        ServiceError::Conflict { field, .. } => ManageError::general(match field {
            "program_invalid" => texts::PROGRAM_INVALID,
            "superseded" => texts::SUPERSEDED,
            _ => texts::NOT_PENDING,
        }),
        ServiceError::Unavailable { .. } => ManageError::general(texts::STORE_DOWN),
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

fn fail(error: ServiceError) -> ManageError {
    fail_as(error, approval_error)
}

/// La sessione della piattaforma e chi agisce; l'IP del client c'è nella
/// pagina web, non nel canale locale della TUI.
async fn platform_ctx() -> Result<PlatformCtx, ManageError> {
    let admin = require_platform().await?;
    Ok(PlatformCtx {
        admin,
        ip: server_fn_client_ip(),
    })
}

/// Il testo di una nota: vuoto vale assente.
fn note_of(note: &str) -> Option<String> {
    let note = note.trim();
    (!note.is_empty()).then(|| note.to_string())
}

// --------------------------------------------------------------- viste ----

fn row_of(view: ExecApprovalView) -> ApprovalRow {
    ApprovalRow {
        id: view.id,
        tenant: view.tenant,
        script_name: view.script_name,
        exec_name: view.exec_name,
        path: view.request.path.clone(),
        args: texts::args_label(&view.request.args),
        reason: view.request.reason,
        requested_unix: timestamp_seconds(view.requested_at),
        status: view.status,
    }
}

// ----------------------------------------------------------- funzioni ----

fn platform_script_approvals(tab: String, after: String) -> ManageFuture<ApprovalsPage> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let request = |after: Option<String>| PageRequest {
            limit: PAGE_LIMIT,
            after,
        };
        let after = (!after.trim().is_empty()).then(|| after.trim().to_string());
        let (items, next_after) = match texts::tab_value(Some(tab.as_str())) {
            "approved" => {
                let page = service::list(&state, ApprovalStatus::Approved, request(after))
                    .await
                    .map_err(fail)?;
                (page.items, page.next_after)
            }
            "refused" => {
                // Rifiutate e revocate nella stessa scheda (P19): le più
                // recenti prima, senza pagine successive.
                let mut items = service::list(&state, ApprovalStatus::Refused, request(None))
                    .await
                    .map_err(fail)?
                    .items;
                items.extend(
                    service::list(&state, ApprovalStatus::Revoked, request(None))
                        .await
                        .map_err(fail)?
                        .items,
                );
                items.sort_by_key(|item| std::cmp::Reverse(item.requested_at.0));
                (items, None)
            }
            _ => {
                let page = service::list(&state, ApprovalStatus::Pending, request(after))
                    .await
                    .map_err(fail)?;
                (page.items, page.next_after)
            }
        };
        let pending = service::count_pending(&state).await.map_err(fail)?;
        Ok(ApprovalsPage {
            items: items.into_iter().map(row_of).collect(),
            next_after,
            pending,
        })
    })
}

fn platform_script_approval(id: String) -> ManageFuture<ExecApprovalDetail> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        service::get(&state, &id).await.map_err(fail)
    })
}

fn platform_script_approve(id: String, note: String) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        service::approve(&state, &ctx, &id, note_of(&note))
            .await
            .map(|_| ())
            .map_err(fail)
    })
}

fn platform_script_refuse(id: String, note: String) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        // La nota è obbligatoria: il testo nostro, con il campo.
        let Some(note) = note_of(&note) else {
            return Err(with_status(
                StatusCode::UNPROCESSABLE_ENTITY,
                ManageError::at("note", texts::NOTE_REQUIRED),
            ));
        };
        service::refuse(&state, &ctx, &id, note)
            .await
            .map(|_| ())
            .map_err(fail)
    })
}

fn platform_script_revoke(id: String, note: String) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        service::revoke(&state, &ctx, &id, note_of(&note))
            .await
            .map(|_| ())
            .map_err(fail)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_text_never_reaches_the_browser() {
        let error = approval_error(ServiceError::Conflict {
            field: "program_invalid",
            message: "Il programma non supera i controlli: owner_root.".to_string(),
        });
        assert_eq!(error.message, texts::PROGRAM_INVALID);
        assert_eq!(error.sanitized(), error);
        let error = approval_error(ServiceError::Unavailable {
            message: "mongodb: connessione rifiutata".to_string(),
        });
        assert_eq!(error.message, texts::STORE_DOWN);
        assert_eq!(
            approval_error(ServiceError::Internal).message,
            SERVICE_UNAVAILABLE
        );
        assert_eq!(
            approval_error(ServiceError::NotFound).message,
            texts::NOT_FOUND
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

    #[test]
    fn empty_note_is_absent() {
        assert_eq!(note_of("  "), None);
        assert_eq!(note_of(" ok "), Some("ok".to_string()));
    }
}
