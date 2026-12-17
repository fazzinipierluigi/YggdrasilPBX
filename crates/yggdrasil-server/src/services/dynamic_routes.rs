//! Servizio degli instradamenti dinamici (Fase 5, pezzo 3, spec §13-§16):
//! elenco, dettaglio, creazione, modifica, cancellazione e registro delle
//! esecuzioni, per v1, pannello e TUI. Per ora solo i tipi, quelli di
//! `yggdrasil_wire::dynamic_routes` (Ruling P4), gli stessi di pannello e
//! TUI; il resto arriva col Task 5 del piano
//! `2026-12-17-phase5-dynamic-routes.md`.

pub use yggdrasil_wire::actuators::{FlowRunDetail, FlowRunSummary, StepIssueRow};
pub use yggdrasil_wire::dynamic_routes::{
    DynamicRouteDetail, DynamicRouteInput, DynamicRoutePatchInput, DynamicRouteSummary, FlowLimits,
};
