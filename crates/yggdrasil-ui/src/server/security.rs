//! Server function della pagina della piattaforma «Sicurezza»
//! (`/platform/admin/security`, Fase 2, pezzo 7): reti e accesso ai servizi,
//! blocchi, eventi, impostazioni del rilevamento e controllo dell'hardening.
//! Tutte con accesso dichiarato «sessione di piattaforma».
//!
//! Il backend (`yggdrasil_server::ui_security`) chiama gli stessi servizi
//! della v1 (`/api/v1/platform/security/…`). Le modifiche senza l'indirizzo del
//! client (`ClientAddr`) si rifiutano con 403: `ip: None` vale solo per la
//! TUI. I valori viaggiano come i campi del modulo: testo, convalidato dal
//! server con `crate::security`.

use super::manage::ManageError;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Una rete dell'elenco modificabile. `zone`: `fidata` o `bloccata`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct NetworkRow {
    pub network: String,
    pub zone: String,
    pub note: String,
}

pub use yggdrasil_wire::security::{
    ImplicitRow, RuleSettings, ScriptDbNetworkRow, WebhookNetworkRow,
};

/// Chi può usare i quattro servizi: `tutti` o `solo_fidate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessView {
    pub sip: String,
    pub web_tenant: String,
    pub web_piattaforma: String,
    /// Provisioning dei telefoni (Fase 3, pezzo 1); vuoto da un client che
    /// non lo conosce: resta com'è.
    #[serde(default)]
    pub provisioning: String,
}

/// La scheda «Reti»: voci, zone implicite e accesso.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworksView {
    pub entries: Vec<NetworkRow>,
    pub implicit: Vec<ImplicitRow>,
    pub access: AccessView,
}

/// Un blocco. `start_unix` e `end_unix` in secondi Unix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct BanRow {
    pub id: String,
    pub ip: String,
    /// `sip_password`, `sip_scan`, `web_login` o `manuale`.
    pub rule: String,
    /// `sip`, `web` o `tutti`.
    pub scope: String,
    pub start_unix: i64,
    pub end_unix: i64,
    pub recidive: u32,
    /// Utente di un blocco manuale.
    pub by: Option<String>,
}

/// La scheda «Blocchi»: attivi e storico dei 30 giorni.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BansView {
    pub active: Vec<BanRow>,
    pub history: Vec<BanRow>,
    pub settings: DetectionSettings,
}

/// Impostazioni del rilevamento (nella scheda «Blocchi»).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectionSettings {
    pub sip_password: RuleSettings,
    pub sip_scan: RuleSettings,
    pub web_login: RuleSettings,
    #[serde(default)]
    pub prov_scan: RuleSettings,
    pub ban_base_s: u64,
    pub ban_max_s: u64,
    pub recidive_s: u64,
}

/// Una riga della scheda «Eventi»: mai l'account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub struct EventView {
    pub at_unix: i64,
    /// `sip` o `web`.
    pub source: String,
    pub rule: Option<String>,
    pub ip: String,
    /// `contato`, `ignorato_fidato`, `ignorato_spento`, `ignorato_acl`,
    /// `ricordato` o `blocco`.
    pub outcome: String,
    /// Perché è stato respinto (`prov_scan`): mai un token.
    #[serde(default)]
    pub detail: Option<String>,
}

/// Un controllo dell'hardening. `level`: `ok`, `avviso` o `errore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRow {
    pub id: u8,
    pub level: String,
    pub title: String,
    pub remedy: String,
}

/// Rete da aggiungere (campi del modulo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInput {
    pub network: String,
    pub zone: String,
    pub note: String,
}

/// Blocco manuale (campi del modulo): `duration_s` è il testo dei secondi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BanInput {
    pub ip: String,
    pub duration_s: String,
    pub scope: String,
}

/// Elenco delle reti, zone implicite e accesso. Accesso dichiarato: sessione
/// di piattaforma.
#[server(prefix = "/api", endpoint = "platform_security_networks")]
pub async fn platform_security_networks() -> Result<NetworksView, ManageError> {
    (security_backend()?.networks)().await
}

/// Aggiunge una rete; rifiuta se bloccherebbe l'accesso di chi salva.
/// Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_security_network_add")]
pub async fn platform_security_network_add(
    network: String,
    zone: String,
    note: String,
) -> Result<(), ManageError> {
    (security_backend()?.network_add)(NetworkInput {
        network,
        zone,
        note,
    })
    .await
}

/// Toglie una rete (CIDR normalizzato). Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "platform_security_network_remove")]
pub async fn platform_security_network_remove(network: String) -> Result<(), ManageError> {
    (security_backend()?.network_remove)(network).await
}

/// Imposta l'accesso di un servizio (`sip`, `web_tenant`, `web_piattaforma`,
/// `provisioning`)
/// a `tutti` o `solo_fidate`. Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_security_access_set")]
pub async fn platform_security_access_set(
    service: String,
    access: String,
) -> Result<(), ManageError> {
    (security_backend()?.access_set)(service, access).await
}

/// Blocchi attivi e storico, con le impostazioni del rilevamento. Accesso
/// dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_security_bans")]
pub async fn platform_security_bans() -> Result<BansView, ManageError> {
    (security_backend()?.bans)().await
}

/// Blocca un IP a mano. Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_security_ban_add")]
pub async fn platform_security_ban_add(
    ip: String,
    duration_s: String,
    scope: String,
) -> Result<(), ManageError> {
    (security_backend()?.ban_add)(BanInput {
        ip,
        duration_s,
        scope,
    })
    .await
}

/// Toglie un blocco attivo (un clic, con conferma nella pagina). Accesso
/// dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_security_ban_remove")]
pub async fn platform_security_ban_remove(id: String) -> Result<(), ManageError> {
    (security_backend()?.ban_remove)(id).await
}

/// Impostazioni del rilevamento come i campi del modulo: `*_enabled` è
/// `true` o `false` (campo nascosto dello `Switch`), soglie e finestre sono
/// numeri in testo, durate in minuti. Il server le controlla con i limiti
/// del dominio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsForm {
    pub sip_password_enabled: String,
    pub sip_password_threshold: String,
    pub sip_password_window: String,
    pub sip_scan_enabled: String,
    pub sip_scan_threshold: String,
    pub sip_scan_window: String,
    pub web_login_enabled: String,
    pub web_login_threshold: String,
    pub web_login_window: String,
    /// Regola `prov_scan` (Fase 3, pezzo 1); vuoti: resta com'è.
    #[serde(default)]
    pub prov_scan_enabled: String,
    #[serde(default)]
    pub prov_scan_threshold: String,
    #[serde(default)]
    pub prov_scan_window: String,
    pub ban_base_min: String,
    pub ban_max_min: String,
    pub recidive_min: String,
}

/// Salva le impostazioni del rilevamento (soglie e finestre in numero,
/// durate in minuti). Accesso dichiarato: sessione di piattaforma.
#[allow(clippy::too_many_arguments)]
#[server(prefix = "/api", endpoint = "platform_security_settings_save")]
pub async fn platform_security_settings_save(
    sip_password_enabled: String,
    sip_password_threshold: String,
    sip_password_window: String,
    sip_scan_enabled: String,
    sip_scan_threshold: String,
    sip_scan_window: String,
    web_login_enabled: String,
    web_login_threshold: String,
    web_login_window: String,
    #[server(default)] prov_scan_enabled: String,
    #[server(default)] prov_scan_threshold: String,
    #[server(default)] prov_scan_window: String,
    ban_base_min: String,
    ban_max_min: String,
    recidive_min: String,
) -> Result<(), ManageError> {
    (security_backend()?.settings_save)(SettingsForm {
        sip_password_enabled,
        sip_password_threshold,
        sip_password_window,
        sip_scan_enabled,
        sip_scan_threshold,
        sip_scan_window,
        web_login_enabled,
        web_login_threshold,
        web_login_window,
        prov_scan_enabled,
        prov_scan_threshold,
        prov_scan_window,
        ban_base_min,
        ban_max_min,
        recidive_min,
    })
    .await
}

/// Gli ultimi eventi in memoria. Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_security_events")]
pub async fn platform_security_events() -> Result<Vec<EventView>, ManageError> {
    (security_backend()?.events)().await
}

/// Reti interne che i webhook possono raggiungere. Accesso dichiarato:
/// sessione di piattaforma.
#[server(prefix = "/api", endpoint = "ui_security_webhook_networks")]
pub async fn ui_security_webhook_networks() -> Result<Vec<WebhookNetworkRow>, ManageError> {
    (security_backend()?.ui_security_webhook_networks)().await
}

/// Sostituisce l'elenco intero delle reti dei webhook; `networks` come
/// `192.168.10.0/24=acme,beta;10.0.0.0/8` ([`crate::webhooks::networks_field`]).
/// Risponde con l'elenco riletto. Accesso dichiarato: sessione di
/// piattaforma.
#[server(prefix = "/api", endpoint = "ui_security_webhook_networks_set")]
pub async fn ui_security_webhook_networks_set(
    #[server(default)] networks: String,
) -> Result<Vec<WebhookNetworkRow>, ManageError> {
    let rows = crate::webhooks::networks_of(&networks)?;
    (security_backend()?.ui_security_webhook_networks_set)(rows).await
}

/// Indirizzi non pubblici ammessi per i database degli script (Fase 5,
/// pezzo 6). Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "ui_script_db_networks")]
pub async fn ui_script_db_networks() -> Result<Vec<ScriptDbNetworkRow>, ManageError> {
    (security_backend()?.ui_script_db_networks)().await
}

/// Sostituisce la lista intera dei database degli script; `networks` come
/// `127.0.0.1/32 3306=acme;10.20.0.0/24 5432,1433`
/// ([`crate::webhooks::db_networks_field`]). Risponde con la lista riletta.
/// Accesso dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "ui_set_script_db_networks")]
pub async fn ui_set_script_db_networks(
    #[server(default)] networks: String,
) -> Result<Vec<ScriptDbNetworkRow>, ManageError> {
    let rows = crate::webhooks::db_networks_of(&networks)?;
    (security_backend()?.ui_set_script_db_networks)(rows).await
}

/// Esegue di nuovo il controllo dell'hardening («Ricontrolla»). Accesso
/// dichiarato: sessione di piattaforma.
#[server(prefix = "/api", endpoint = "platform_security_check")]
pub async fn platform_security_check() -> Result<Vec<CheckRow>, ManageError> {
    (security_backend()?.check)().await
}

#[cfg(feature = "ssr")]
pub use backend::{SecurityBackend, security_backend};

#[cfg(feature = "ssr")]
mod backend {
    use super::{
        AccessView, BanInput, BansView, CheckRow, EventView, NetworkInput, NetworksView,
        ScriptDbNetworkRow, SettingsForm, WebhookNetworkRow,
    };
    use crate::server::manage::{ManageError, ManageFuture};

    /// Implementazione lato server delle server function della sicurezza,
    /// fornita da `yggdrasil-server` nel campo `security` di `ManageBackend`.
    /// Ognuna richiede la sessione di piattaforma e, per le modifiche,
    /// l'indirizzo del client.
    #[derive(Debug, Clone, Copy)]
    pub struct SecurityBackend {
        pub networks: fn() -> ManageFuture<NetworksView>,
        pub network_add: fn(NetworkInput) -> ManageFuture<()>,
        pub network_remove: fn(String) -> ManageFuture<()>,
        pub access_set: fn(String, String) -> ManageFuture<()>,
        /// Accesso dei tre servizi in una sola scrittura (la TUI).
        pub access_set_all: fn(AccessView) -> ManageFuture<()>,
        pub bans: fn() -> ManageFuture<BansView>,
        pub ban_add: fn(BanInput) -> ManageFuture<()>,
        pub ban_remove: fn(String) -> ManageFuture<()>,
        pub settings_save: fn(SettingsForm) -> ManageFuture<()>,
        pub events: fn() -> ManageFuture<Vec<EventView>>,
        pub check: fn() -> ManageFuture<Vec<CheckRow>>,
        /// Reti interne dei webhook (Fase 4, pezzo 9).
        pub ui_security_webhook_networks: fn() -> ManageFuture<Vec<WebhookNetworkRow>>,
        /// Sostituisce l'elenco intero; risponde con quello riletto.
        pub ui_security_webhook_networks_set:
            fn(Vec<WebhookNetworkRow>) -> ManageFuture<Vec<WebhookNetworkRow>>,
        /// Lista dei database degli script (Fase 5, pezzo 6).
        pub ui_script_db_networks: fn() -> ManageFuture<Vec<ScriptDbNetworkRow>>,
        /// Sostituisce la lista intera; risponde con quella riletta.
        pub ui_set_script_db_networks:
            fn(Vec<ScriptDbNetworkRow>) -> ManageFuture<Vec<ScriptDbNetworkRow>>,
    }

    /// Backend di `ManageBackend`; se questo manca dal contesto, un errore
    /// generico.
    pub fn security_backend() -> Result<SecurityBackend, ManageError> {
        Ok(crate::server::manage::manage_backend()?.security)
    }
}
