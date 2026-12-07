//! Backend delle server function della pagina «Backup» della piattaforma
//! (`yggdrasil_ui::server::backup`, Fase 2, pezzo 8): sessione di
//! piattaforma, poi il servizio della REST (`services::backup`). I campi del
//! modulo si convalidano con i testi condivisi (`yggdrasil_ui::backup`) e
//! gli errori diventano messaggi dell'elenco chiuso, mai il testo del
//! dominio.
//!
//! Le modifiche richiedono l'indirizzo del client (`ClientAddr`), come la
//! sicurezza: senza, 403; `ip: None` vale solo per il canale della TUI. La
//! chiave di recupero esce solo da [`reveal_key`], con la conferma del
//! dialogo.

use age::secrecy::ExposeSecret;
use yggdrasil_ui::backup::{
    CONFIRM_REQUIRED, SLUG_MISMATCH, invalid_message, parse_keep, parse_switch, parse_time,
    restore_confirmed,
};
use yggdrasil_ui::pages::backup::done_path;
use yggdrasil_ui::server::{
    BackupBackend, BackupSettingsForm, BackupStatusView, ManageError, ManageFuture,
    REVEAL_CONFIRMATION, RecoveryKeyView, RestoreDoneView,
};

use crate::backup::settings::BackupSettings;
use crate::backup::view::{restore_done_view, status_view};
use crate::services::ServiceError;
use crate::services::backup as service;
use crate::ui_manage::{
    Entity, app_state, fail, redirect_to, rejected_field, require_platform, with_status,
};
use crate::ui_security::platform_ctx;

pub const BACKEND: BackupBackend = BackupBackend {
    status,
    settings_save,
    run,
    delete,
    restore,
    key_saved,
    reveal_key,
};

/// Esito del servizio nei messaggi dei backup: per i campi il testo di
/// `invalid_message`, per il resto [`fail`] (`Busy` e `Failed` hanno i loro
/// testi in `ui_manage`).
fn fail_backup(error: ServiceError) -> ManageError {
    match &error {
        ServiceError::Invalid { field, .. } | ServiceError::Malformed { field, .. } => {
            let message = invalid_message(field);
            tracing::info!("valore non valido nel campo {field} di un backup");
            let reply = match *field {
                "migrazioni" => ManageError::general(message),
                field => ManageError::at(field, message),
            };
            with_status(error.status(), reply)
        }
        _ => fail(error, Entity::Settings),
    }
}

fn status() -> ManageFuture<BackupStatusView> {
    Box::pin(async move {
        require_platform().await?;
        let state = app_state()?;
        let status = service::status(&state).await.map_err(fail_backup)?;
        Ok(status_view(&status))
    })
}

fn settings_save(form: BackupSettingsForm) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        let ora = parse_time(&form.ora).map_err(|text| rejected_field("ora", text))?;
        let conserva =
            parse_keep(&form.conserva).map_err(|text| rejected_field("conserva", text))?;
        let settings = BackupSettings {
            pianificato: parse_switch(&form.pianificato),
            ora,
            conserva,
            includi_segreterie: parse_switch(&form.includi_segreterie),
        };
        service::save_settings(&state, &ctx, settings)
            .await
            .map_err(fail_backup)?;
        redirect_to(&done_path(
            "pianificazione",
            "impostazioni_salvate",
            None,
            None,
        ));
        Ok(())
    })
}

fn run() -> ManageFuture<String> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        let name = service::run_now(&state, &ctx).await.map_err(fail_backup)?;
        redirect_to(&done_path("stato", "backup_avviato", Some(&name), None));
        Ok(name)
    })
}

fn delete(name: String) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        service::delete(&state, &ctx, &name)
            .await
            .map_err(fail_backup)?;
        redirect_to(&done_path("stato", "backup_cancellato", None, None));
        Ok(())
    })
}

fn restore(name: String, tenant: String, typed: String) -> ManageFuture<RestoreDoneView> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        if !restore_confirmed(&tenant, &typed) {
            return Err(rejected_field("conferma", SLUG_MISMATCH));
        }
        let done = service::restore_tenant(&state, &ctx, &name, &tenant)
            .await
            .map_err(fail_backup)?;
        let outcome = if done.avvisi.is_empty() {
            "tenant_ripristinato"
        } else {
            yggdrasil_ui::backup::RESTORE_WARNING_OUTCOME
        };
        redirect_to(&done_path(
            "stato",
            outcome,
            Some(&done.backup_di_sicurezza),
            Some(&done.tenant),
        ));
        Ok(restore_done_view(&done))
    })
}

fn key_saved(saved: String) -> ManageFuture<()> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        service::mark_key_saved(&state, &ctx, parse_switch(&saved))
            .await
            .map_err(fail_backup)?;
        redirect_to(&done_path("stato", "chiave_salvata", None, None));
        Ok(())
    })
}

/// Solo con la conferma del dialogo; l'audit `backup.key.view` lo scrive il
/// servizio prima di dare la chiave.
fn reveal_key(confirmation: String) -> ManageFuture<RecoveryKeyView> {
    Box::pin(async move {
        let ctx = platform_ctx().await?;
        let state = app_state()?;
        if confirmation != REVEAL_CONFIRMATION {
            return Err(rejected_field("conferma", CONFIRM_REQUIRED));
        }
        let key = service::reveal_key(&state, &ctx)
            .await
            .map_err(fail_backup)?;
        Ok(RecoveryKeyView {
            chiave: key.expose_secret().to_string(),
        })
    })
}

#[cfg(test)]
mod tests {
    use crate::backup::ops::{BackupError, RestoreError};
    use yggdrasil_ui::backup::{
        FAILED, NO_SPACE, RESTORE_NOTHING_TOUCHED, RESTORE_ROLLED_BACK, RESTORE_STUCK,
        SAFETY_BACKUP_FAILED, UNAVAILABLE, failure_message,
    };

    /// `failure_message` riconosce i testi veri degli errori che il servizio
    /// trasforma in `ServiceError::Failed`.
    #[test]
    fn failure_message_matches_the_real_error_texts() {
        let safety = "yggdrasil-20261203-101500-prima_del_ripristino.yggbak".to_string();
        let cases = [
            // `services::backup::backup_ctx`.
            (
                format!("backup non disponibili: {}", "chiavi"),
                (UNAVAILABLE, None),
            ),
            (
                BackupError::NoSpace { need: 2, free: 1 }.to_string(),
                (NO_SPACE, None),
            ),
            (BackupError::PlatformConfig.to_string(), (FAILED, None)),
            (BackupError::Verify("x".into()).to_string(), (FAILED, None)),
            (
                BackupError::Mongo("autenticazione".into()).to_string(),
                (FAILED, None),
            ),
            (
                RestoreError::NoSpace { need: 2, free: 1 }.to_string(),
                (NO_SPACE, None),
            ),
            (
                RestoreError::SafetyBackup("x".into()).to_string(),
                (SAFETY_BACKUP_FAILED, None),
            ),
            (
                RestoreError::Failed("x".into()).to_string(),
                (RESTORE_NOTHING_TOUCHED, None),
            ),
            (
                RestoreError::RolledBack {
                    cause: "rinomina".into(),
                    safety_backup: safety.clone(),
                }
                .to_string(),
                (RESTORE_ROLLED_BACK, Some(safety.clone())),
            ),
            (
                RestoreError::StuckSuspended {
                    cause: "rinomina".into(),
                    safety_backup: safety.clone(),
                }
                .to_string(),
                (RESTORE_STUCK, Some(safety.clone())),
            ),
        ];
        for (domain, expected) in cases {
            assert_eq!(failure_message(&domain), expected, "{domain}");
        }
    }
}
