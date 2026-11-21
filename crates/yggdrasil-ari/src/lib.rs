//! Client minimo verso Asterisk ARI:
//! - `GET /ari/asterisk/info` ([`AriClient::ping`]), health check del
//!   supervisor;
//! - `PUT /ari/asterisk/modules/{module}` ([`AriClient::reload_module`]),
//!   reload della configurazione senza riavviare Asterisk;
//! - `GET /ari/endpoints/PJSIP` ([`AriClient::endpoints`]), stato di
//!   registrazione degli endpoint;
//! - `GET /ari/channels` ([`AriClient::channels`]) e il WebSocket degli eventi
//!   ([`run_events`]), per le chiamate attive ([`ActiveCalls`]) pubblicate su
//!   un canale `tokio::sync::watch`;
//! - gli eventi tipizzati delle chiamate ([`CallEvent`], [`parse_call_event`]),
//!   inoltrati da [`run_events`] al collettore del registro chiamate.
//!
//! Un client ARI completo (bridges, controllo delle chiamate) è fuori scope
//! qui — arriverà quando servirà per instradamento dinamico e attuatori
//! (Fase 5). Vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`
//! e `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`.

mod astdb;
mod call_events;
mod calls;
mod client;
mod error;
mod events;
mod stasis;

pub use astdb::{
    ASTDB_CONTEXT, ASTDB_EVENT, AstDbClient, AstDbError, FOLLOW_ME_CONTEXT, FOLLOW_ME_EVENT,
    QUEUE_CONTEXT, QUEUE_EVENT, QueueMemberState, QueueOp, QueueState, is_astdb_channel,
};
pub use call_events::{AriCallEvent, CallEvent, parse_call_event};
pub use calls::{ActiveCall, ActiveCalls, endpoint_identifier, parse_ari_time_ms, tenant_of};
pub use client::{
    AriChannel, AriClient, AriEndpoint, AsteriskInfo, BuildInfo, CallerId, DialplanCep, SystemInfo,
};
pub use error::AriError;
pub use events::run_events;
pub use stasis::{StasisEvent, StasisMessage, parse_stasis_event, run_stasis_app};
