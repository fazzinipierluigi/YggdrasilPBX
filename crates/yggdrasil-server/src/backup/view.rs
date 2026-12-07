//! Conversione dello stato dei backup (`services::backup`) nei tipi della UI
//! (`yggdrasil_ui::server`), una sola per il pannello e per la TUI: istanti
//! in secondi Unix, tipo come valore serde (`pianificato`, `manuale`,
//! `prima_del_ripristino`).

use yggdrasil_ui::server::{
    BackupFileRow, BackupOutcomeView, BackupSettingsView, BackupStatusView, RestoreDoneView,
};

use super::manifest::BackupKind;
use super::settings::{BackupSettings, Outcome};
use crate::services::backup::{BackupFile, BackupStatus, RestoreDone};

/// Valore serde del tipo di backup.
pub fn kind_value(kind: BackupKind) -> &'static str {
    match kind {
        BackupKind::Scheduled => "pianificato",
        BackupKind::Manual => "manuale",
        BackupKind::PreRestore => "prima_del_ripristino",
    }
}

/// Impostazioni del dominio nella vista.
pub fn settings_view(settings: &BackupSettings) -> BackupSettingsView {
    BackupSettingsView {
        pianificato: settings.pianificato,
        ora: settings.ora.clone(),
        conserva: settings.conserva,
        includi_segreterie: settings.includi_segreterie,
    }
}

/// Impostazioni della vista nel dominio (da validare con `validate`).
pub fn settings_from_view(view: &BackupSettingsView) -> BackupSettings {
    BackupSettings {
        pianificato: view.pianificato,
        ora: view.ora.clone(),
        conserva: view.conserva,
        includi_segreterie: view.includi_segreterie,
    }
}

/// Esito di un backup nella vista.
pub fn outcome_view(outcome: &Outcome) -> BackupOutcomeView {
    BackupOutcomeView {
        at_unix: outcome.at.as_second(),
        riuscito: outcome.riuscito,
        durata_ms: outcome.durata_ms,
        dimensione: outcome.dimensione,
        file: outcome.file.clone(),
        errore: outcome.errore.clone(),
    }
}

/// Un file della cartella nella vista.
pub fn file_row(file: &BackupFile) -> BackupFileRow {
    BackupFileRow {
        nome: file.nome.clone(),
        tipo: file.tipo.map(|kind| kind_value(kind).to_string()),
        creato_unix: file.creato.map(|at| at.as_second()),
        dimensione: file.dimensione,
        versione: file.versione.clone(),
        tenants: file.tenants.clone(),
        segreterie: file.segreterie,
        leggibile: file.leggibile,
    }
}

/// Lo stato dei backup nella vista della pagina e della sezione della TUI.
pub fn status_view(status: &BackupStatus) -> BackupStatusView {
    BackupStatusView {
        impostazioni: settings_view(&status.impostazioni),
        chiave_salvata: status.chiave_salvata,
        ultimo_esito: status.ultimo_esito.as_ref().map(outcome_view),
        prossimo_unix: status.prossimo.map(|at| at.as_second()),
        file: status.file.iter().map(file_row).collect(),
        disabled: status.disabled,
    }
}

/// Esito di un ripristino riuscito nella vista.
pub fn restore_done_view(done: &RestoreDone) -> RestoreDoneView {
    RestoreDoneView {
        tenant: done.tenant.clone(),
        nome: done.nome.clone(),
        backup_di_sicurezza: done.backup_di_sicurezza.clone(),
        avvisi: done.avvisi.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_converts_every_field() {
        let at = jiff::Timestamp::from_second(1_764_729_000).unwrap();
        let status = BackupStatus {
            impostazioni: BackupSettings {
                pianificato: false,
                ora: "03:15".to_string(),
                conserva: 12,
                includi_segreterie: false,
            },
            chiave_salvata: true,
            ultimo_esito: Some(Outcome {
                at,
                riuscito: false,
                durata_ms: 1500,
                dimensione: None,
                file: None,
                errore: Some("spazio insufficiente".to_string()),
            }),
            prossimo: Some(at),
            file: vec![
                BackupFile {
                    nome: "yggdrasil-20251203-023000-prima_del_ripristino.yggbak".to_string(),
                    tipo: Some(BackupKind::PreRestore),
                    creato: Some(at),
                    dimensione: 4096,
                    versione: Some("0.1.0".to_string()),
                    tenants: vec!["acme".to_string()],
                    segreterie: Some(true),
                    leggibile: true,
                },
                BackupFile {
                    nome: "yggdrasil-20251202-023000-manuale.yggbak".to_string(),
                    tipo: None,
                    creato: None,
                    dimensione: 10,
                    versione: None,
                    tenants: Vec::new(),
                    segreterie: None,
                    leggibile: false,
                },
            ],
            disabled: false,
        };
        let view = status_view(&status);
        assert_eq!(
            view.impostazioni,
            BackupSettingsView {
                pianificato: false,
                ora: "03:15".to_string(),
                conserva: 12,
                includi_segreterie: false,
            }
        );
        assert_eq!(settings_from_view(&view.impostazioni), status.impostazioni);
        assert!(view.chiave_salvata);
        let outcome = view.ultimo_esito.unwrap();
        assert_eq!(outcome.at_unix, 1_764_729_000);
        assert!(!outcome.riuscito);
        assert_eq!(outcome.durata_ms, 1500);
        assert_eq!(outcome.errore.as_deref(), Some("spazio insufficiente"));
        assert_eq!(view.prossimo_unix, Some(1_764_729_000));
        assert_eq!(view.file.len(), 2);
        assert_eq!(view.file[0].tipo.as_deref(), Some("prima_del_ripristino"));
        assert_eq!(view.file[0].creato_unix, Some(1_764_729_000));
        assert_eq!(view.file[0].tenants, vec!["acme".to_string()]);
        assert_eq!(view.file[0].segreterie, Some(true));
        assert!(view.file[0].leggibile);
        assert_eq!(view.file[1].tipo, None);
        assert!(!view.file[1].leggibile);
    }

    #[test]
    fn status_view_propagates_disabled() {
        let status = BackupStatus {
            impostazioni: BackupSettings::default(),
            chiave_salvata: false,
            ultimo_esito: None,
            prossimo: None,
            file: Vec::new(),
            disabled: true,
        };
        assert!(status_view(&status).disabled);
        assert!(
            !status_view(&BackupStatus {
                disabled: false,
                ..status
            })
            .disabled
        );
    }

    #[test]
    fn kinds_match_the_serde_values_and_the_ui_labels() {
        for kind in [
            BackupKind::Scheduled,
            BackupKind::Manual,
            BackupKind::PreRestore,
        ] {
            assert_eq!(
                serde_json::to_value(kind).unwrap(),
                serde_json::json!(kind_value(kind))
            );
            assert!(
                yggdrasil_ui::backup::KINDS
                    .iter()
                    .any(|(value, _)| *value == kind_value(kind))
            );
        }
    }

    #[test]
    fn restore_done_converts() {
        let done = RestoreDone {
            tenant: "acme".to_string(),
            nome: "a.yggbak".to_string(),
            backup_di_sicurezza: "b.yggbak".to_string(),
            avvisi: Vec::new(),
        };
        assert_eq!(
            restore_done_view(&done),
            RestoreDoneView {
                tenant: "acme".to_string(),
                nome: "a.yggbak".to_string(),
                backup_di_sicurezza: "b.yggbak".to_string(),
                avvisi: Vec::new(),
            }
        );
    }
}
