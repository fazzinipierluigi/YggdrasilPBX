//! Servizio degli attuatori (Fase 5, pezzo 2, spec §13-§15): elenco,
//! dettaglio, creazione, modifica, cancellazione e registro delle
//! esecuzioni. Lo usano v1, pannello e TUI; i permessi (`Actuators`, e
//! `Vault: Elenco` per i passi con una credenziale) li controlla chi
//! chiama. Il corpo arriva con il Task 7 del piano
//! `2026-12-17-phase5-engine-actuators.md`: qui solo i tipi.
//!
//! I tipi sono quelli di `yggdrasil_wire::actuators` (Ruling P10), gli
//! stessi di pannello e TUI.

pub use yggdrasil_wire::actuators::{
    ActuatorDetail, ActuatorInput, ActuatorLimits, ActuatorPatchInput, ActuatorSummary,
    FlowRunDetail, FlowRunSummary, StepIssueRow,
};
