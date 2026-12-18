//! Motore dei passi degli attuatori (Fase 5, pezzo 2), spec
//! `docs/superpowers/specs/2026-12-17-phase5-engine-actuators-design.md`.
//!
//! Questo crate conosce `yggdrasil-wire` (il modello dei passi e
//! `Destination`) e `yggdrasil-vault` (i segreti), non il database dei tenant
//! né il server: telephony lo usa per validare e generare il dialplan, il
//! server per eseguire le sessioni.

pub mod compile;
pub mod concurrency;
pub mod condition;
pub mod engine;
pub mod error;
pub mod exec_approvals;
pub mod exec_rules;
pub mod exten;
pub mod http;
pub mod limits;
pub mod mask;
pub mod open_ends;
pub mod pointer;
pub mod ports;
pub mod runs;
pub mod scripts;
pub mod template;
pub mod vars;

pub use runs::HEIMDALL_MIGRATIONS;
