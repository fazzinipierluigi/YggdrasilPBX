//! Applicazione Stasis `yggdrasil-calls` (ADR-0005): le chiamate degli
//! interni passano da un bridge `mixing` del server e da una gamba `Local`
//! che esegue lo stesso `Dial()` del dialplan.
//!
//! - [`session`]: la macchina a stati pura di una chiamata, senza I/O.
//!
//! Vedi `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`.

pub mod session;
