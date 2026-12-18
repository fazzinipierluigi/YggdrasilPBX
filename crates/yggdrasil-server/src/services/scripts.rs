//! Servizio degli script (Fase 5, pezzo 4a, spec
//! `2026-12-17-phase5-muspell-js-design.md` §13, §20-§22): elenco,
//! dettaglio, creazione, modifica, cancellazione, verifica della sintassi
//! (`muspell check`) e stato dell'isolamento, per v1, pannello e TUI. Arriva
//! col Task 9 del piano.
//!
//! I tipi sono quelli di `yggdrasil_wire::scripts`. Chi cambia le
//! credenziali (o toglie un host citato da una credenziale) ha bisogno anche
//! di `Vault: Scrittura` (`may_use_secrets`, Ruling P8); il solo codice no.
//! Nei log e nell'audit mai il codice, i valori né gli URL oltre l'origine.

pub use yggdrasil_wire::scripts::{
    ArgRule, CredentialGrant, CredentialMode, ExecGrant, ExecGrantView, GrantStatus, Language,
    NetworkGrant, SandboxView, Scheme, ScriptDetail, ScriptInput, ScriptLimitsView,
    ScriptPatchInput, ScriptSummary,
};
