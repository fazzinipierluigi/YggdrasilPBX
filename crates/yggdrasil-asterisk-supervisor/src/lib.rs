//! Orchestrazione del ciclo di vita di Asterisk come sottoprocesso —
//! vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.

mod config;
mod error;

pub use config::{BackoffConfig, SupervisorConfig, next_delay};
pub use error::SupervisorError;
