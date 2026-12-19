//! Canale locale della console di amministrazione (TUI): un socket Unix nel
//! servizio, protocollo di `yggdrasil_tui::protocol`.
//!
//! - Solo root o lo stesso utente del servizio (credenziali del peer), al
//!   massimo [`MAX_CONNECTIONS`] connessioni contemporanee.
//! - Login con le stesse sessioni della UI web (tenant o piattaforma); il
//!   token resta in memoria nella connessione e la sua chiusura cancella la
//!   sessione.
//! - Ogni `Call` esegue la stessa funzione dei backend della web
//!   (`MANAGE_BACKEND`, `STATUS_BACKEND`) in un contesto di Leptos
//!   sintetico, con il cookie della sessione firmato come lo manderebbe il
//!   browser: controlli d'accesso, tenant della sessione e messaggi
//!   d'errore sono quelli della web.
//! - In più, solo per la piattaforma: avvio e arresto di Asterisk e i log.
//!
//! Nel log solo nomi delle operazioni e tipi di errore: mai credenziali,
//! argomenti delle operazioni o valori delle risposte.

mod actuators;
mod applications;
mod backup;
mod contacts;
mod dispatch;
mod dynamic_routes;
mod link;
mod listener;
mod personal_tokens;
mod phones;
mod recordings;
mod script_approvals;
mod scripts;
mod security;
mod session;
mod sip_tls;
mod users;
mod vault;
mod voice;
mod webhooks;

use crate::tenant::AppState;
use std::path::PathBuf;
use yggdrasil_tui::LogPaths;

pub use contacts::{export_contacts_file, import_contacts_file};

/// Il valore di una risposta del canale locale in JSON; se non si
/// serializza, `SERVICE_UNAVAILABLE` e un errore nel log con `what` (per
/// esempio «risposta dei backup»).
fn json<T: serde::Serialize>(
    value: T,
    what: &str,
) -> Result<serde_json::Value, yggdrasil_ui::server::ManageError> {
    serde_json::to_value(value).map_err(|_| {
        tracing::error!("{what} non serializzabile");
        yggdrasil_ui::server::ManageError::general(yggdrasil_ui::server::SERVICE_UNAVAILABLE)
    })
}
pub use listener::serve_local_channel;

/// Connessioni contemporanee al più; le altre vengono chiuse subito.
pub const MAX_CONNECTIONS: usize = 16;

/// Canale locale da avviare con il servizio in modalità normale
/// ([`crate::run_with_asterisk`]).
pub struct LocalChannel {
    /// Socket (`[tui] socket` del file di configurazione).
    pub path: PathBuf,
    pub state: AppState,
    pub logs: LogPaths,
}
