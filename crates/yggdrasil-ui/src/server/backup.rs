//! Tipi della pagina della piattaforma «Backup» (`/platform/admin/backup`,
//! Fase 2, pezzo 8), condivisi con la TUI: stato, impostazioni, elenco dei
//! file, esito di un ripristino e chiave di recupero (solo pannello).
//!
//! Il backend (`yggdrasil_server::ui_backup`) chiama il servizio
//! `services::backup`, lo stesso della v1 (`/api/v1/platform/backup…`). I
//! campi hanno i nomi italiani del servizio e di `ServiceError` (`ora`,
//! `conserva`, `tenant`, `nome`), così un errore torna sul campo giusto;
//! gli istanti viaggiano in secondi Unix. Testi e validazioni sono in
//! `crate::backup`.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Impostazioni dei backup (§6.1 della spec).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSettingsView {
    /// Backup pianificato ogni giorno (spento di default).
    pub pianificato: bool,
    /// Ora locale del server, `HH:MM`.
    pub ora: String,
    /// Backup pianificati da tenere (1-90).
    pub conserva: u32,
    /// Messaggi delle segreterie nel backup.
    pub includi_segreterie: bool,
}

impl Default for BackupSettingsView {
    fn default() -> Self {
        Self {
            pianificato: false,
            ora: crate::backup::DEFAULT_TIME.to_string(),
            conserva: crate::backup::DEFAULT_KEEP,
            includi_segreterie: true,
        }
    }
}

/// Impostazioni come i campi del modulo del pannello: gli `Switch` danno
/// `true` o `false` nel campo nascosto, `conserva` è il testo del numero.
/// Il server le controlla con `crate::backup` e con la validazione del
/// dominio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSettingsForm {
    pub pianificato: String,
    pub ora: String,
    pub conserva: String,
    pub includi_segreterie: String,
}

/// Esito dell'ultimo backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupOutcomeView {
    /// Inizio del backup.
    pub at_unix: i64,
    pub riuscito: bool,
    pub durata_ms: u64,
    pub dimensione: Option<u64>,
    /// Nome del file, se scritto.
    pub file: Option<String>,
    /// Messaggio d'errore del backup, senza segreti.
    pub errore: Option<String>,
}

/// Un backup della cartella.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupFileRow {
    pub nome: String,
    /// `pianificato`, `manuale` o `prima_del_ripristino`; `None` se il file
    /// è illeggibile.
    pub tipo: Option<String>,
    pub creato_unix: Option<i64>,
    pub dimensione: u64,
    pub versione: Option<String>,
    /// Slug dei tenant nel backup: quelli che si possono ripristinare.
    pub tenants: Vec<String>,
    pub segreterie: Option<bool>,
    /// Falso se il riepilogo manca e il file non si decifra.
    pub leggibile: bool,
}

/// La pagina intera: scheda «Stato», scheda «Pianificazione» e tabella
/// «Backup».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupStatusView {
    pub impostazioni: BackupSettingsView,
    /// Un amministratore ha confermato di aver salvato la chiave di
    /// recupero; se falso, l'avviso `crate::backup::KEY_NOT_SAVED`.
    pub chiave_salvata: bool,
    pub ultimo_esito: Option<BackupOutcomeView>,
    /// Prossimo backup pianificato; `None` se non pianificati.
    pub prossimo_unix: Option<i64>,
    /// I file della cartella, dal più recente.
    pub file: Vec<BackupFileRow>,
    /// Backup interni disattivati (pianificati spenti e nessun backup): al
    /// posto dell'avviso sulla chiave va `crate::backup::DISABLED_NOTICE`.
    #[serde(default)]
    pub disabled: bool,
}

/// Esito di un ripristino di un tenant riuscito.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreDoneView {
    pub tenant: String,
    /// Backup ripristinato.
    pub nome: String,
    /// Backup «prima del ripristino» fatto all'inizio.
    pub backup_di_sicurezza: String,
    /// Avvisi del ripristino riuscito (testi come
    /// `crate::backup::RESTORE_TLS_OFF_WARNING`): il ripristino è fatto, ma
    /// qualcosa va sistemato.
    #[serde(default)]
    pub avvisi: Vec<String>,
}

/// Chiave di recupero, solo per il pannello e solo dopo la conferma: mai
/// nella TUI. `Debug` non la mostra.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryKeyView {
    pub chiave: String,
}

impl std::fmt::Debug for RecoveryKeyView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecoveryKeyView")
            .field("chiave", &"[nascosta]")
            .finish()
    }
}

/// Valore del campo `conferma` di «Mostra chiave di recupero»: senza, la
/// chiave non esce.
pub const REVEAL_CONFIRMATION: &str = "mostra";

/// Stato, impostazioni ed elenco dei file. Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_backup_status")]
pub async fn platform_backup_status() -> Result<BackupStatusView, ManageError> {
    (backup_backend()?.status)().await
}

/// Salva le impostazioni (campi del modulo), validate come nella v1.
/// Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_backup_settings_save")]
pub async fn platform_backup_settings_save(
    pianificato: String,
    ora: String,
    conserva: String,
    includi_segreterie: String,
) -> Result<(), ManageError> {
    (backup_backend()?.settings_save)(BackupSettingsForm {
        pianificato,
        ora,
        conserva,
        includi_segreterie,
    })
    .await
}

/// Avvia un backup manuale e restituisce il nome del file. Accesso
/// dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_backup_run")]
pub async fn platform_backup_run() -> Result<String, ManageError> {
    (backup_backend()?.run)().await
}

/// Cancella un backup. Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_backup_delete")]
pub async fn platform_backup_delete(nome: String) -> Result<(), ManageError> {
    (backup_backend()?.delete)(nome).await
}

/// Ripristina il tenant `tenant` dal backup `nome`; `conferma` è lo slug
/// digitato, che deve essere uguale. Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_backup_restore")]
pub async fn platform_backup_restore(
    nome: String,
    tenant: String,
    conferma: String,
) -> Result<RestoreDoneView, ManageError> {
    (backup_backend()?.restore)(nome, tenant, conferma).await
}

/// Segna la chiave di recupero come salvata (`salvata`: `true` o `false`).
/// Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_backup_key_saved")]
pub async fn platform_backup_key_saved(salvata: String) -> Result<(), ManageError> {
    (backup_backend()?.key_saved)(salvata).await
}

/// La chiave di recupero, solo con `conferma` uguale a
/// [`REVEAL_CONFIRMATION`] (il dialogo di conferma del pannello). Mai nella
/// TUI. Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_backup_reveal_key")]
pub async fn platform_backup_reveal_key(conferma: String) -> Result<RecoveryKeyView, ManageError> {
    (backup_backend()?.reveal_key)(conferma).await
}

#[cfg(feature = "ssr")]
pub use backend::{BackupBackend, backup_backend};

#[cfg(feature = "ssr")]
mod backend {
    use super::{BackupSettingsForm, BackupStatusView, RecoveryKeyView, RestoreDoneView};
    use crate::server::manage::{ManageError, ManageFuture};

    /// Implementazione lato server delle server function dei backup, fornita
    /// da `yggdrasil-server` nel campo `backup` di `ManageBackend`.
    #[derive(Debug, Clone, Copy)]
    pub struct BackupBackend {
        pub status: fn() -> ManageFuture<BackupStatusView>,
        pub settings_save: fn(BackupSettingsForm) -> ManageFuture<()>,
        pub run: fn() -> ManageFuture<String>,
        pub delete: fn(String) -> ManageFuture<()>,
        /// Nome, tenant e slug digitato.
        pub restore: fn(String, String, String) -> ManageFuture<RestoreDoneView>,
        pub key_saved: fn(String) -> ManageFuture<()>,
        pub reveal_key: fn(String) -> ManageFuture<RecoveryKeyView>,
    }

    /// Backend di `ManageBackend`; se manca dal contesto, un errore generico.
    pub fn backup_backend() -> Result<BackupBackend, ManageError> {
        Ok(crate::server::manage::manage_backend()?.backup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_are_the_spec_ones() {
        let settings = BackupSettingsView::default();
        assert!(!settings.pianificato);
        assert_eq!(settings.ora, "02:30");
        assert_eq!(settings.conserva, 7);
        assert!(settings.includi_segreterie);
    }

    #[test]
    fn json_fields_are_the_rest_ones() {
        let json = serde_json::to_value(BackupSettingsView::default()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "pianificato": false,
                "ora": "02:30",
                "conserva": 7,
                "includi_segreterie": true,
            })
        );
    }

    #[test]
    fn the_key_never_shows_in_debug() {
        let key = RecoveryKeyView {
            chiave: "AGE-SECRET-KEY-1PROVA".to_string(),
        };
        assert!(!format!("{key:?}").contains("AGE-SECRET"));
    }
}
