//! Server function della UI e dati che il server passa alle pagine.
//!
//! Le server function stanno qui, nel crate della UI, perché il client
//! (WASM) deve conoscerle per chiamarle. La logica lato server (sessioni,
//! cookie firmati, MongoDB) sta invece in `yggdrasil-server`, che dipende da
//! questo crate: le funzioni la raggiungono tramite [`SessionBackend`], che il
//! server mette nel contesto di Leptos per ogni richiesta.
//!
//! Ogni server function ha una voce in
//! `yggdrasil_server::ui_auth::UI_SERVER_FNS` con il suo accesso dichiarato.

pub mod actuators;
pub mod applications;
pub mod backup;
pub mod call_apps;
pub mod call_services;
pub mod calls;
pub mod cdr;
pub mod classes;
pub mod contacts;
pub mod cti;
pub mod dashboard;
pub mod dynamic_routes;
pub mod extensions;
pub mod firmware;
pub mod manage;
pub mod personal_contacts;
pub mod personal_tokens;
pub mod phones;
pub mod platform_scripts;
pub mod platform_trunks;
pub mod presence;
pub mod queues;
pub mod recordings;
pub mod routes;
pub mod rules;
pub mod schedules;
pub mod scripts;
pub mod secret;
pub mod security;
pub mod session;
pub mod setup;
pub mod sip_tls;
pub mod status;
pub mod trunks;
pub mod users;
pub mod vault;
pub mod voicemail;
pub mod webhooks;

pub use actuators::*;
pub use applications::*;
pub use backup::*;
pub use call_apps::*;
pub use call_services::*;
pub use calls::*;
pub use cdr::*;
pub use classes::*;
pub use contacts::*;
pub use cti::*;
pub use dashboard::*;
pub use dynamic_routes::*;
pub use extensions::*;
pub use firmware::*;
pub use manage::*;
pub use personal_contacts::*;
pub use personal_tokens::*;
pub use phones::*;
pub use platform_scripts::*;
pub use platform_trunks::*;
pub use presence::*;
pub use queues::*;
pub use recordings::*;
pub use routes::*;
pub use rules::*;
pub use schedules::*;
pub use scripts::*;
pub use secret::SecretString;
pub use security::*;
pub use session::{PlatformLogin, PlatformLogout, TenantLogin, TenantLogout};
pub use setup::{
    NewPlatformAdmin, NewTenant, SETUP_DONE_MANUAL, SETUP_DONE_RESTART, SetupCreatePlatformAdmin,
    SetupCreateTenant, SetupOutcome, SetupSaveConfig, SetupStep,
};
pub use sip_tls::*;
pub use status::{
    AsteriskState, AsteriskStatus, RegenerationOutcome, ReloadOutcome, SystemStatus,
    platform_system_status, tenant_system_status,
};
pub use trunks::*;
pub use users::*;
pub use vault::*;
pub use voicemail::*;
pub use webhooks::*;

/// Utente della pagina corrente (nome utente del tenant o
/// dell'amministratore della piattaforma). Il server lo mette nel contesto
/// dopo l'autorizzazione della guardia; la barra superiore lo mostra.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentUser {
    pub name: String,
}

#[cfg(feature = "ssr")]
pub use backend::{
    BackendFuture, SessionBackend, SetupBackend, SetupFuture, StatusBackend, StatusFuture,
};

#[cfg(feature = "ssr")]
mod backend {
    use leptos::prelude::{ServerFnError, use_context};
    use std::future::Future;
    use std::pin::Pin;

    /// Esito di un'operazione del backend.
    pub type BackendFuture = Pin<Box<dyn Future<Output = Result<(), ServerFnError>> + Send>>;

    /// Implementazione lato server delle server function di sessione,
    /// fornita da `yggdrasil-server` nel contesto di Leptos. Ogni funzione
    /// imposta da sé cookie, stato HTTP e redirect della risposta.
    #[derive(Clone, Copy)]
    pub struct SessionBackend {
        pub tenant_login: fn(String, String, String) -> BackendFuture,
        pub tenant_logout: fn(String) -> BackendFuture,
        pub platform_login: fn(String, String) -> BackendFuture,
        pub platform_logout: fn() -> BackendFuture,
    }

    /// Esito di [`StatusBackend`].
    pub type StatusFuture =
        Pin<Box<dyn Future<Output = Result<super::SystemStatus, ServerFnError>> + Send>>;

    /// Implementazione lato server di `tenant_system_status` e
    /// `platform_system_status`, fornita da `yggdrasil-server` nel contesto
    /// di Leptos. Ognuna controlla da sé l'accesso (`Stato: Lettura` del
    /// tenant, sessione di piattaforma).
    #[derive(Clone, Copy)]
    pub struct StatusBackend {
        pub tenant_system_status: fn(String) -> StatusFuture,
        pub platform_system_status: fn() -> StatusFuture,
    }

    /// Backend dello stato dal contesto; se manca, un errore generico.
    pub(crate) fn status_backend() -> Result<StatusBackend, ServerFnError> {
        use_context::<StatusBackend>().ok_or_else(|| {
            leptos::logging::error!("StatusBackend assente dal contesto della server function");
            ServerFnError::ServerError(super::SERVICE_UNAVAILABLE.to_string())
        })
    }

    /// Esito di [`SetupBackend::save_config`].
    pub type SetupFuture =
        Pin<Box<dyn Future<Output = Result<super::SetupOutcome, ServerFnError>> + Send>>;

    /// Implementazione lato server delle server function del wizard di
    /// setup, fornita da `yggdrasil-server` nel contesto di Leptos. Ognuna
    /// verifica da sé di girare in modalità setup e applica le regole dei
    /// passi del wizard.
    #[derive(Clone, Copy)]
    pub struct SetupBackend {
        pub create_platform_admin: fn(super::NewPlatformAdmin) -> BackendFuture,
        pub create_tenant: fn(super::NewTenant) -> BackendFuture,
        pub save_config: fn() -> SetupFuture,
    }

    /// Backend del wizard dal contesto; se manca, un errore generico.
    pub(crate) fn setup_backend() -> Result<SetupBackend, ServerFnError> {
        use_context::<SetupBackend>().ok_or_else(|| {
            leptos::logging::error!("SetupBackend assente dal contesto della server function");
            ServerFnError::ServerError(super::SERVICE_UNAVAILABLE.to_string())
        })
    }

    /// Backend dal contesto; se manca (configurazione sbagliata del server)
    /// un errore generico, senza dettagli.
    pub(crate) fn session_backend() -> Result<SessionBackend, ServerFnError> {
        use_context::<SessionBackend>().ok_or_else(|| {
            leptos::logging::error!("SessionBackend assente dal contesto della server function");
            ServerFnError::ServerError(super::SERVICE_UNAVAILABLE.to_string())
        })
    }
}

/// Messaggio per ogni errore interno, senza dettagli.
pub const SERVICE_UNAVAILABLE: &str = "Servizio non disponibile, riprovare";
/// Credenziali non valide (utente inesistente o password sbagliata).
pub const INVALID_CREDENTIALS: &str = "Nome utente o password non validi";
/// Nessuna sessione valida.
pub const SESSION_MISSING: &str = "Sessione assente o scaduta";
/// Sessione valida senza il permesso richiesto.
pub const ACCESS_DENIED: &str = "Accesso negato";

/// Wizard di setup: nome utente già usato.
pub const USERNAME_TAKEN: &str = "username già in uso";
/// Wizard di setup: password più corta di 8 caratteri.
pub const WEAK_PASSWORD: &str = "password troppo corta (minimo 8 caratteri)";
/// Wizard di setup: slug del tenant non valido.
pub const INVALID_TENANT_SLUG: &str = "slug tenant non valido";
/// Wizard di setup: esiste già un tenant con lo slug indicato.
pub const TENANT_EXISTS: &str = "esiste già un tenant con questo slug";
/// Wizard di setup: il passo non è più quello corrente.
pub const STEP_COMPLETED: &str = "questo step del wizard è già stato completato";

/// Console locale (TUI): il servizio è in modalità setup, il login si fa
/// dopo aver completato il wizard dalla UI web.
pub const SETUP_REQUIRED: &str = "Setup da completare dalla UI web (/setup)";

/// Gli unici messaggi d'errore che la UI mostra così come arrivano.
pub const KNOWN_ERROR_MESSAGES: &[&str] = &[
    SERVICE_UNAVAILABLE,
    INVALID_CREDENTIALS,
    SESSION_MISSING,
    ACCESS_DENIED,
    USERNAME_TAKEN,
    WEAK_PASSWORD,
    INVALID_TENANT_SLUG,
    TENANT_EXISTS,
    STEP_COMPLETED,
    SETUP_REQUIRED,
];

/// Messaggio da mostrare per l'errore di una server function.
///
/// Solo i messaggi di [`KNOWN_ERROR_MESSAGES`] e quelli delle pagine di
/// gestione ([`MANAGE_MESSAGES`], con parametri ammessi: vedi
/// [`is_manage_message`]); qualunque altro testo diventa
/// il messaggio generico. L'errore di un form senza JavaScript arriva
/// nell'URL (`__path`, `__err`), quindi chiunque può costruire un link che lo
/// contiene: senza questo filtro la pagina mostrerebbe, con l'aspetto di un
/// avviso ufficiale, un testo scelto da altri.
pub fn error_message(error: &leptos::prelude::ServerFnError) -> String {
    match error {
        leptos::prelude::ServerFnError::ServerError(message) if is_manage_message(message) => {
            message.clone()
        }
        _ => SERVICE_UNAVAILABLE.to_string(),
    }
}
