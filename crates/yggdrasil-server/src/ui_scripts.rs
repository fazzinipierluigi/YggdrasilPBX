//! Backend delle server function degli script (Fase 5, pezzo 4a, spec
//! `2026-12-17-phase5-muspell-js-design.md` §23), per il pannello web e la
//! TUI: guardia di rotta (`Scripts` del tenant), chi agisce, `Vault:
//! Elenco` per scegliere le credenziali e `Vault: Scrittura` per cambiarle,
//! conversione dei campi e viste. Le regole stanno solo in
//! `services::scripts`.
//!
//! Nessuna server function esegue uno script (la verifica compila
//! soltanto) né legge il valore di un segreto; verso il browser vanno solo
//! i messaggi dell'elenco chiuso (`yggdrasil_ui::scripts`), mai il testo
//! del servizio. Le righe dei permessi e l'errore del codice (testo nostro,
//! «riga R, colonna C: errore di sintassi.», mai quello di QuickJS) tornano
//! come dati, come le righe dei passi degli attuatori.

use crate::services::ServiceError;
use crate::services::page::PageRequest;
use crate::services::scripts::{self as service, Language, ScriptSummary};
use crate::ui_actuators::{rejected, rows_of, secret_choices};
use crate::ui_manage::{fail_as, non_empty, tenant_guard};
use crate::ui_vault::VAULT_SCRITTURA;
use serde_json::Value;
use yggdrasil_acl::{Level, Module, RequiredPermission};
use yggdrasil_ui::actuators as step_texts;
use yggdrasil_ui::scripts as texts;
use yggdrasil_ui::server::{
    ManageError, ManageFuture, SERVICE_UNAVAILABLE, ScriptCheck, ScriptChoice, ScriptChoices,
    ScriptEditorView, ScriptRow, ScriptSaved, ScriptsBackend, ScriptsPage,
};

const fn permission(level: Level) -> RequiredPermission {
    RequiredPermission {
        module: Module::Scripts,
        level,
    }
}

pub const SCRIPTS_ELENCO: RequiredPermission = permission(Level::Elenco);
pub const SCRIPTS_LETTURA: RequiredPermission = permission(Level::Lettura);
pub const SCRIPTS_SCRITTURA: RequiredPermission = permission(Level::Scrittura);

/// Voci per pagina dell'elenco: il massimo di script per tenant, così le
/// scelte del passo stanno in una pagina sola.
const PAGE_LIMIT: u32 = 200;

/// L'identificatore della pagina di uno script nuovo.
const NEW: &str = "new";

pub const BACKEND: ScriptsBackend = ScriptsBackend {
    ui_scripts_list,
    ui_script_choices,
    ui_script_get,
    ui_script_create,
    ui_script_update,
    ui_script_delete,
    ui_script_check,
};

// -------------------------------------------------------------- errori ----

/// Messaggio dell'elenco chiuso (con il campo) per un esito del servizio
/// degli script: mai il testo del dominio. Chi usa lo script (`in_use`)
/// arriva come elenco strutturato.
pub(crate) fn script_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::Invalid { field, .. } => match field {
            "name" => ManageError::at("name", texts::INVALID_NAME),
            "description" => ManageError::at("description", texts::INVALID_DESCRIPTION),
            "network" => ManageError::at("network", texts::INVALID_GRANTS),
            "credentials" => ManageError::at("credentials", texts::INVALID_GRANTS),
            "exec" => ManageError::at("exec", texts::INVALID_PROGRAMS),
            "databases" => ManageError::at("databases", texts::INVALID_DATABASES),
            "language" => ManageError::at("language", texts::INVALID_LANGUAGE),
            _ => ManageError::at("payload", step_texts::INVALID_PAYLOAD),
        },
        ServiceError::FieldRows { field: "exec", .. } => {
            ManageError::at("exec", texts::INVALID_PROGRAMS)
        }
        ServiceError::FieldRows {
            field: "databases", ..
        } => ManageError::at("databases", texts::INVALID_DATABASES),
        ServiceError::FieldRows { field, .. } => ManageError::at(field, texts::INVALID_GRANTS),
        ServiceError::NotFound => ManageError::general(texts::NOT_FOUND),
        ServiceError::Conflict { .. } => ManageError::at("name", texts::DUPLICATE_NAME),
        ServiceError::InUse { by } => ManageError::general(texts::IN_USE).with_users(
            by.iter()
                .map(|raw| yggdrasil_ui::dynamic_routes::in_use_label(raw))
                .collect(),
        ),
        ServiceError::LimitReached { .. } => ManageError::general(texts::LIMIT_REACHED),
        ServiceError::Modified => ManageError::general(texts::MODIFIED),
        ServiceError::SandboxUnavailable { .. } => ManageError::general(texts::SANDBOX_UNAVAILABLE),
        ServiceError::Unavailable { .. } => ManageError::general(texts::CHECK_BUSY),
        ServiceError::VaultUnavailable => {
            ManageError::general(yggdrasil_ui::vault::VAULT_UNAVAILABLE)
        }
        ServiceError::Forbidden => ManageError::general(texts::VAULT_WRITE_REQUIRED),
        _ => ManageError::general(SERVICE_UNAVAILABLE),
    }
}

/// [`script_error`] con lo stato HTTP sulla risposta.
fn fail(error: ServiceError) -> ManageError {
    fail_as(error, script_error)
}

/// L'esito di un salvataggio: le righe dei permessi e l'errore del codice
/// tornano come dati (200), il resto come errore.
fn saved(outcome: Result<String, ServiceError>) -> Result<ScriptSaved, ManageError> {
    match outcome {
        Ok(id) => Ok(ScriptSaved {
            id: Some(id),
            rows: Vec::new(),
            code_error: None,
        }),
        Err(ServiceError::FieldRows { rows, .. }) => Ok(ScriptSaved {
            id: None,
            rows: rows_of(rows),
            code_error: None,
        }),
        // Testo nostro del servizio (vuoto, troppo lungo, sintassi con riga
        // e colonna): mai quello di QuickJS, che resta nel log.
        Err(ServiceError::Invalid {
            field: "code",
            message,
        }) => Ok(ScriptSaved {
            id: None,
            rows: Vec::new(),
            code_error: Some(message),
        }),
        Err(error) => Err(fail(error)),
    }
}

/// Il corpo JSON di una server function: un JSON illeggibile è il 422 del
/// corpo.
fn json_payload(payload: &str) -> Result<Value, ManageError> {
    serde_json::from_str(payload).map_err(|_| rejected("payload", step_texts::INVALID_PAYLOAD))
}

// --------------------------------------------------------------- viste ----

fn row_of(summary: ScriptSummary) -> ScriptRow {
    ScriptRow {
        id: summary.id,
        name: summary.name,
        description: summary.description,
        language: summary.language,
        revision: summary.revision,
        network_count: summary.network_count,
        credential_count: summary.credential_count,
        exec_count: summary.exec_count,
        database_count: summary.database_count,
        used_by_count: summary.used_by_count,
    }
}

// ----------------------------------------------------------- funzioni ----

fn ui_scripts_list(tenant: String, after: String) -> ManageFuture<ScriptsPage> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(SCRIPTS_ELENCO)).await?;
        let page = service::list(
            &guard.state,
            &guard.ctx,
            PageRequest {
                limit: PAGE_LIMIT,
                after: non_empty(&after),
            },
            None,
        )
        .await
        .map_err(fail)?;
        Ok(ScriptsPage {
            items: page.items.into_iter().map(row_of).collect(),
            next_after: page.next_after,
            can_write: guard.allowed(SCRIPTS_SCRITTURA),
            sandbox: service::sandbox(&guard.state),
        })
    })
}

fn ui_script_choices(tenant: String) -> ManageFuture<ScriptChoices> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(SCRIPTS_ELENCO)).await?;
        let page = service::list(
            &guard.state,
            &guard.ctx,
            PageRequest {
                limit: PAGE_LIMIT,
                after: None,
            },
            None,
        )
        .await
        .map_err(fail)?;
        Ok(ScriptChoices {
            scripts: page
                .items
                .into_iter()
                .map(|summary| ScriptChoice {
                    id: summary.id,
                    name: summary.name,
                })
                .collect(),
            sandbox: service::sandbox(&guard.state),
        })
    })
}

fn ui_script_get(tenant: String, id: String) -> ManageFuture<ScriptEditorView> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(SCRIPTS_LETTURA)).await?;
        let detail = if id == NEW {
            None
        } else {
            Some(
                service::get(&guard.state, &guard.ctx, &id)
                    .await
                    .map_err(fail)?,
            )
        };
        let secrets = secret_choices(&guard).await?;
        Ok(ScriptEditorView {
            detail,
            can_write: guard.allowed(SCRIPTS_SCRITTURA),
            can_use_secrets: guard.allowed(VAULT_SCRITTURA),
            secrets,
            sandbox: service::sandbox(&guard.state),
        })
    })
}

fn ui_script_create(tenant: String, payload: String) -> ManageFuture<ScriptSaved> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(SCRIPTS_SCRITTURA)).await?;
        let actor = guard.actor();
        let may_use_secrets = guard.allowed(VAULT_SCRITTURA);
        let input = match service::parse_input(json_payload(&payload)?) {
            Ok(input) => input,
            Err(error) => return saved(Err(error)),
        };
        saved(
            service::create(&guard.state, &guard.ctx, &actor, input, may_use_secrets)
                .await
                .map(|detail| detail.id),
        )
    })
}

fn ui_script_update(tenant: String, id: String, payload: String) -> ManageFuture<ScriptSaved> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(SCRIPTS_SCRITTURA)).await?;
        let actor = guard.actor();
        let may_use_secrets = guard.allowed(VAULT_SCRITTURA);
        let patch = match service::parse_patch(json_payload(&payload)?) {
            Ok(patch) => patch,
            Err(error) => return saved(Err(error)),
        };
        saved(
            service::update(
                &guard.state,
                &guard.ctx,
                &actor,
                &id,
                patch,
                may_use_secrets,
            )
            .await
            .map(|detail| detail.id),
        )
    })
}

fn ui_script_delete(tenant: String, id: String) -> ManageFuture<()> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(SCRIPTS_SCRITTURA)).await?;
        let actor = guard.actor();
        service::delete(&guard.state, &guard.ctx, &actor, &id)
            .await
            .map_err(fail)
    })
}

fn ui_script_check(
    tenant: String,
    code: String,
    language: Option<String>,
) -> ManageFuture<ScriptCheck> {
    Box::pin(async move {
        let guard = tenant_guard(&tenant, Some(SCRIPTS_SCRITTURA)).await?;
        let language = match language.as_deref() {
            None | Some("") => Language::Javascript,
            Some(code) => texts::language_of(code)
                .ok_or_else(|| rejected("language", texts::INVALID_LANGUAGE))?,
        };
        match service::check(&guard.state, &guard.ctx, language, &code).await {
            Ok(()) => Ok(ScriptCheck {
                ok: true,
                message: None,
            }),
            Err(ServiceError::Invalid {
                field: "code",
                message,
            }) => Ok(ScriptCheck {
                ok: false,
                message: Some(message),
            }),
            Err(error) => Err(fail(error)),
        }
    })
}

// Accesso dichiarato delle pagine qui sopra (le server function sono
// dichiarate con `UI_SERVER_FNS`).
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Scripts, level: Level::Elenco, operation: "ui.scripts", route: "GET /{tenant}/admin/scripts" }
}
inventory::submit! {
    yggdrasil_acl::PermissionDeclaration { module: Module::Scripts, level: Level::Lettura, operation: "ui.script_detail", route: "GET /{tenant}/admin/scripts/{id}" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_text_never_reaches_the_browser() {
        let error = script_error(ServiceError::invalid("name", "contiene il valore segreto"));
        assert_eq!(error.message, texts::INVALID_NAME);
        assert_eq!(error.field.as_deref(), Some("name"));
        let error = script_error(ServiceError::SandboxUnavailable {
            message: "Landlock: testo del kernel".to_string(),
        });
        assert_eq!(error.message, texts::SANDBOX_UNAVAILABLE);
        assert_eq!(error.sanitized(), error);
        assert_eq!(
            script_error(ServiceError::Internal).message,
            SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn invalid_language_has_its_own_text() {
        let error = script_error(ServiceError::invalid("language", "testo del dominio"));
        assert_eq!(error.message, texts::INVALID_LANGUAGE);
        assert_eq!(error.field.as_deref(), Some("language"));
    }

    #[test]
    fn invalid_program_rows_have_their_own_text() {
        let error = script_error(ServiceError::FieldRows {
            field: "exec",
            rows: Vec::new(),
            message: String::new(),
        });
        assert_eq!(error.message, texts::INVALID_PROGRAMS);
        assert_eq!(error.field.as_deref(), Some("exec"));
        let error = script_error(ServiceError::invalid("exec", "x"));
        assert_eq!(error.message, texts::INVALID_PROGRAMS);
        let error = script_error(ServiceError::FieldRows {
            field: "network",
            rows: Vec::new(),
            message: String::new(),
        });
        assert_eq!(error.message, texts::INVALID_GRANTS);
    }

    #[test]
    fn in_use_keeps_who_uses_it() {
        let error = script_error(ServiceError::InUse {
            by: vec![
                "actuator 600 cancello".to_string(),
                "dynamic_route moroso".to_string(),
            ],
        });
        assert_eq!(error.message, texts::IN_USE);
        assert_eq!(
            error.sanitized().users,
            ["Attuatore 600 cancello", "Instradamento dinamico moroso"]
        );
    }

    #[test]
    fn code_errors_and_rows_are_data() {
        let outcome = saved(Err(ServiceError::invalid(
            "code",
            "riga 2, colonna 5: errore di sintassi.",
        )))
        .unwrap();
        assert_eq!(
            outcome.code_error.as_deref(),
            Some("riga 2, colonna 5: errore di sintassi.")
        );
        assert_eq!(outcome.id, None);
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
