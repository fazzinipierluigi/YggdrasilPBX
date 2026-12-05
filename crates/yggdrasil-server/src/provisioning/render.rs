//! Rendering dei file personalizzati nel processo figlio
//! `yggdrasil render-template` (spec §8.2, Task 1 V3): il figlio si limita da
//! solo con `setrlimit` (`RLIMIT_AS` = `VmSize` + 128 MiB, 256 MiB se
//! `/proc` non si legge; `RLIMIT_CPU` 2 s), legge un [`RenderRequest`] da
//! stdin e scrive il risultato su stdout. Non avvia tokio, non apre MongoDB,
//! non legge la configurazione: `main` lo chiama da un `fn main` sincrono
//! prima di costruire il runtime. Implementazione nel Task 3.

use std::process::ExitCode;

use yggdrasil_telephony::provisioning::custom::{RenderRequest, TemplateError};

use super::ProvisioningShared;

/// Ingresso del sottocomando nascosto `render-template`.
pub fn child_main() -> ExitCode {
    ExitCode::FAILURE
}

/// Rende `req` in un processo figlio, al massimo [`super::MAX_RENDERS`]
/// insieme, ucciso dopo 3 secondi.
pub async fn render_in_child(
    shared: &ProvisioningShared,
    req: &RenderRequest,
) -> Result<String, TemplateError> {
    let _ = (shared, req);
    Err(TemplateError {
        line: None,
        message: "motore dei template non ancora disponibile".to_string(),
    })
}
