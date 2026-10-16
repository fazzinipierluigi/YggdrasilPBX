//! Server function del wizard di setup (`/setup/api/*`).
//!
//! Il prefisso `/setup/api` le tiene dentro l'esenzione `/setup/` della
//! modalità setup (`yggdrasil_server::setup::setup_mode_redirect`); fuori
//! dalla modalità setup la guardia della UI le rifiuta. Il corpo delega a
//! [`super::SetupBackend`] (`yggdrasil-server`), che riusa la logica dei
//! passi degli handler POST esistenti: stesse regole, stessi messaggi.

use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// Passo corrente del wizard, ricalcolato dal server a ogni richiesta dallo
/// stato reale di MongoDB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetupStep {
    /// Passo 1: amministratore della piattaforma.
    PlatformAdmin,
    /// Passo 2: tenant iniziale e il suo amministratore.
    Tenant,
    /// Passo 3: configurazione di base.
    Config,
}

/// Esito del passo 3 (configurazione scritta, servizio in arresto).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetupOutcome {
    /// Release di Asterisk configurata: basta riavviare il servizio.
    Restart,
    /// Release assente: i campi di Asterisk sono segnaposto da correggere a
    /// mano prima del riavvio.
    ManualUpdate,
}

/// Messaggio finale con la release configurata.
pub const SETUP_DONE_RESTART: &str =
    "Setup completato. Riavvia il servizio per attivare tutti i sottosistemi.";
/// Messaggio finale senza release: aggiornamento manuale prima del riavvio.
pub const SETUP_DONE_MANUAL: &str = "Setup completato. PRIMA di riavviare: aggiorna manualmente in MongoDB \
     (collezione platform_config, _id: asterisk) i campi download_url, public_keys \
     e version con valori reali — sono placeholder e il servizio non si avvierà \
     correttamente finché non li correggi. Poi riavvia il servizio per attivare \
     tutti i sottosistemi.";

impl SetupOutcome {
    /// Messaggio finale mostrato all'operatore.
    pub fn message(self) -> &'static str {
        match self {
            SetupOutcome::Restart => SETUP_DONE_RESTART,
            SetupOutcome::ManualUpdate => SETUP_DONE_MANUAL,
        }
    }

    /// Valore del parametro `esito` nell'URL dopo un form senza JavaScript.
    pub fn query_value(self) -> &'static str {
        match self {
            SetupOutcome::Restart => "riavvio",
            SetupOutcome::ManualUpdate => "manuale",
        }
    }

    /// Inverso di [`SetupOutcome::query_value`]; ogni altro valore è ignorato.
    pub fn from_query_value(value: &str) -> Option<Self> {
        match value {
            "riavvio" => Some(SetupOutcome::Restart),
            "manuale" => Some(SetupOutcome::ManualUpdate),
            _ => None,
        }
    }
}

/// Dati del passo 1.
#[derive(Debug, Clone)]
pub struct NewPlatformAdmin {
    pub display_name: String,
    pub username: String,
    /// Vuota = nessuna email.
    pub email: String,
    pub password: String,
}

/// Dati del passo 2.
#[derive(Debug, Clone)]
pub struct NewTenant {
    pub tenant_slug: String,
    pub tenant_name: String,
    pub display_name: String,
    pub username: String,
    /// Vuota = nessuna email.
    pub email: String,
    pub password: String,
}

/// Passo 1: crea l'amministratore della piattaforma. Accesso dichiarato:
/// solo in modalità setup.
#[server(prefix = "/setup/api", endpoint = "setup_create_platform_admin")]
pub async fn setup_create_platform_admin(
    display_name: String,
    username: String,
    email: String,
    password: String,
) -> Result<(), ServerFnError> {
    (super::backend::setup_backend()?.create_platform_admin)(NewPlatformAdmin {
        display_name,
        username,
        email,
        password,
    })
    .await
}

/// Passo 2: crea il tenant iniziale e il suo amministratore. Accesso
/// dichiarato: solo in modalità setup.
#[server(prefix = "/setup/api", endpoint = "setup_create_tenant")]
pub async fn setup_create_tenant(
    tenant_slug: String,
    tenant_name: String,
    display_name: String,
    username: String,
    email: String,
    password: String,
) -> Result<(), ServerFnError> {
    (super::backend::setup_backend()?.create_tenant)(NewTenant {
        tenant_slug,
        tenant_name,
        display_name,
        username,
        email,
        password,
    })
    .await
}

/// Passo 3: scrive la configurazione di base e ferma il servizio, che va
/// riavviato. Accesso dichiarato: solo in modalità setup.
#[server(prefix = "/setup/api", endpoint = "setup_save_config")]
pub async fn setup_save_config() -> Result<SetupOutcome, ServerFnError> {
    (super::backend::setup_backend()?.save_config)().await
}
