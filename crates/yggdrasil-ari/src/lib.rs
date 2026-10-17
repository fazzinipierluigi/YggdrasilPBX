//! Client REST minimo verso Asterisk ARI, limitato a `GET /ari/asterisk/info`
//! per l'health check di [`yggdrasil-asterisk-supervisor`] e a
//! `PUT /ari/asterisk/modules/{module}` per il reload della configurazione. Un client ARI
//! completo (WebSocket, eventi, channels, bridges) è fuori scope qui — arriverà
//! come progetto a sé quando servirà per instradamento dinamico e attuatori
//! (Fase 5). Vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`.

mod client;
mod error;

pub use client::{AriClient, AsteriskInfo, BuildInfo, SystemInfo};
pub use error::AriError;
