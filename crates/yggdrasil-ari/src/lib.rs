//! Client REST minimo verso Asterisk ARI (solo health check) —
//! vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.

mod client;
mod error;

pub use client::{AriClient, AsteriskInfo, BuildInfo};
pub use error::AriError;
