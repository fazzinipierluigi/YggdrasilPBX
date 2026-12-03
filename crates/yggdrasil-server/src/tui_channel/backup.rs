//! Backup di piattaforma sul canale locale (Fase 2, pezzo 8, §8.4 della
//! spec): stato, impostazioni, esegui ora, cancella e ripristina un tenant.
//!
//! Chiamano il servizio condiviso (`services::backup`, lo stesso della REST
//! e del pannello) dopo il controllo della sessione di piattaforma; la
//! conversione nei tipi della UI è quella di `backup::view`. Dalla TUI non
//! c'è IP: l'audit di piattaforma parte con `ip: None`. Mai download né
//! chiave di recupero (`download` e `reveal_key` non si chiamano da qui).
//!
//! Gli errori del servizio diventano i testi condivisi di
//! `yggdrasil_ui::backup`: il testo del dominio non esce mai.

use crate::backup::view::{restore_done_view, settings_from_view, status_view};
use crate::services::ServiceError;
use crate::services::backup::{self as service, PlatformCtx};
use crate::ui_manage::{app_state, require_platform};
use serde::Serialize;
use serde_json::Value;
use yggdrasil_tui::{ManageError, Op};
use yggdrasil_ui::backup::{BUSY, FAILED, FIELDS, failure_message, invalid_message};
use yggdrasil_ui::server::{NOT_FOUND, SERVICE_UNAVAILABLE};

/// Testo condiviso di un errore del servizio dei backup.
fn backup_error(error: ServiceError) -> ManageError {
    match error {
        ServiceError::Busy { .. } => ManageError::general(BUSY),
        ServiceError::NotFound => ManageError::general(NOT_FOUND),
        ServiceError::Invalid { field, .. } | ServiceError::Malformed { field, .. } => {
            let message = invalid_message(field);
            // `nome` e `migrazioni` non sono campi di un modulo della TUI.
            if FIELDS.contains(&field) && field != "nome" {
                ManageError::at(field, message)
            } else {
                ManageError::general(message)
            }
        }
        ServiceError::Failed { message } => match failure_message(&message) {
            (template, Some(name)) => ManageError::with_params(None, template, &[&name]),
            (template, None) => ManageError::general(template),
        },
        _ => ManageError::general(FAILED),
    }
}

fn json<T: Serialize>(value: T) -> Result<Value, ManageError> {
    serde_json::to_value(value).map_err(|_| {
        tracing::error!("risposta dei backup non serializzabile");
        ManageError::general(SERVICE_UNAVAILABLE)
    })
}

/// Esegue una `Op` dei backup con il servizio condiviso.
pub(super) async fn run(op: Op) -> Result<Value, ManageError> {
    let admin = require_platform().await?;
    let state = app_state()?;
    let ctx = PlatformCtx { admin, ip: None };
    match op {
        Op::PlatformBackupStatus => {
            let status = service::status(&state).await.map_err(backup_error)?;
            json(status_view(&status))
        }
        Op::PlatformBackupSettingsSet { input } => {
            service::save_settings(&state, &ctx, settings_from_view(&input))
                .await
                .map_err(backup_error)?;
            Ok(Value::Null)
        }
        Op::PlatformBackupRun => json(service::run_now(&state, &ctx).await.map_err(backup_error)?),
        Op::PlatformBackupDelete { name } => {
            service::delete(&state, &ctx, &name)
                .await
                .map_err(backup_error)?;
            Ok(Value::Null)
        }
        Op::PlatformBackupRestore { name, tenant } => {
            let done = service::restore_tenant(&state, &ctx, &name, &tenant)
                .await
                .map_err(backup_error)?;
            json(restore_done_view(&done))
        }
        // Le altre operazioni non passano di qui.
        _ => Err(ManageError::general(SERVICE_UNAVAILABLE)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_ui::backup::{
        INVALID_KEEP, RESTORE_STUCK, TENANT_NOT_IN_BACKUP, UNAVAILABLE, UNREADABLE_BACKUP,
    };

    /// Ogni errore del servizio diventa un testo condiviso, mai quello del
    /// dominio.
    #[test]
    fn service_errors_become_the_shared_texts() {
        let busy = ServiceError::Busy {
            message: "lucchetto preso".into(),
        };
        assert_eq!(backup_error(busy), ManageError::general(BUSY));
        assert_eq!(
            backup_error(ServiceError::NotFound),
            ManageError::general(NOT_FOUND)
        );
        let keep = ServiceError::Invalid {
            field: "conserva",
            message: "x".into(),
        };
        assert_eq!(
            backup_error(keep),
            ManageError::at("conserva", INVALID_KEEP)
        );
        let tenant = ServiceError::Invalid {
            field: "tenant",
            message: "x".into(),
        };
        assert_eq!(
            backup_error(tenant),
            ManageError::at("tenant", TENANT_NOT_IN_BACKUP)
        );
        let name = ServiceError::Malformed {
            field: "nome",
            message: "x".into(),
        };
        assert_eq!(backup_error(name), ManageError::general(UNREADABLE_BACKUP));
        let unavailable = ServiceError::Failed {
            message: "backup non disponibili: mongodb://utente:segreto@host".into(),
        };
        let error = backup_error(unavailable);
        assert_eq!(error, ManageError::general(UNAVAILABLE));
        assert!(!error.message.contains("segreto"));
        let safety = "yggdrasil-20261203-101500-prima_del_ripristino.yggbak";
        let stuck = ServiceError::Failed {
            message: format!(
                "ripristino non riuscito (x) e ritorno indietro non riuscito: il tenant resta sospeso; ripristinarlo a mano dal backup {safety}"
            ),
        };
        assert_eq!(
            backup_error(stuck),
            ManageError::with_params(None, RESTORE_STUCK, &[safety])
        );
        assert_eq!(
            backup_error(ServiceError::Internal),
            ManageError::general(FAILED)
        );
    }
}
