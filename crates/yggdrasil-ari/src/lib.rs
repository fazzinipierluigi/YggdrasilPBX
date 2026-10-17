//! Client REST minimo verso Asterisk ARI per [`yggdrasil-asterisk-supervisor`]:
//! - `GET /ari/asterisk/info` ([`AriClient::ping`]), health check;
//! - `PUT /ari/asterisk/modules/{module}` ([`AriClient::reload_module`]),
//!   reload della configurazione senza riavviare Asterisk.
//!
//! Un client ARI completo (WebSocket, eventi, channels, bridges) è fuori
//! scope qui — arriverà come progetto a sé quando servirà per instradamento
//! dinamico e attuatori (Fase 5). Vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.

mod client;
mod error;

pub use client::{AriClient, AsteriskInfo, BuildInfo, SystemInfo};
pub use error::AriError;
