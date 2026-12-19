//! Isolamento degli script nel server (Fase 5, pezzo 4a, spec
//! `2026-12-17-phase5-muspell-js-design.md` §10.5, §15, §18, ADR-0008):
//!
//! - [`sandbox`]: stato della sonda (`muspell probe`, all'avvio in
//!   background, ogni 6 ore, a ogni `check-security`);
//! - [`limiter`]: limitatore dei processi (32 per la piattaforma, 8 per
//!   tenant);
//! - `mediate`: rete degli script mediata dal server (lista esatta di host,
//!   protezione SSRF dei webhook, credenziali per riferimento, maschera di
//!   ogni eco dei segreti).
//! - [`program`]: controlli sul file dei programmi `exec` (pezzo 4b);
//! - [`exec`]: approvazioni, regole e lanciatore `muspell exec` (pezzo 4b).
//!
//! La porta del motore che li usa è
//! [`crate::flows::script_port::ServerScripts`].
//!
//! Fail closed: nessun percorso avvia `muspell run` o `muspell exec` se la
//! sonda non ha confermato Landlock, seccomp e `no_new_privs`; nessuna
//! chiave di configurazione, variabile d'ambiente o feature salta
//! l'isolamento.

pub mod exec;
pub mod limiter;
pub(crate) mod mediate;
pub mod program;
pub mod sandbox;

use limiter::ScriptLimiter;
use sandbox::SandboxState;

/// Stato degli script condiviso dal servizio: isolamento e posti dei
/// processi. Il predefinito non ha mai sondato: nessuno script gira.
#[derive(Clone, Default)]
pub struct ScriptsShared {
    pub sandbox: SandboxState,
    pub limiter: ScriptLimiter,
}

/// Il linguaggio di `init` per uno script (pezzo 5): i due enum dicono la
/// stessa cosa, uno nel protocollo con `muspell`, l'altro nella risorsa.
#[must_use]
pub fn child_language(
    language: yggdrasil_wire::scripts::Language,
) -> yggdrasil_sandbox::proto::Language {
    use yggdrasil_sandbox::proto::Language as Child;
    use yggdrasil_wire::scripts::Language;
    match language {
        Language::Javascript => Child::Javascript,
        Language::Python => Child::Python,
    }
}
