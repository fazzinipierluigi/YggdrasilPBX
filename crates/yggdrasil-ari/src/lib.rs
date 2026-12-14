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
//!   inoltrati da [`run_events`] al collettore del registro chiamate;
//! - bridge, controllo dei canali (musica, squillo, variabili, continue) e
//!   originate verso un'applicazione Stasis ([`AriBridge`], [`AppOriginate`]),
//!   per i servizi di chiamata (parcheggio, paging, filtro segretaria);
//! - creazione e `dial` della gamba delle chiamate in Stasis ([`AppCreate`]).
//!
//! Vedi `docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`
//! e `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`.

mod astdb;
mod bridges;
mod call_events;
mod calls;
mod client;
mod error;
mod events;
mod stasis;

pub use astdb::{
    ASTDB_CONTEXT, ASTDB_EVENT, AstDbClient, AstDbError, DND_CONTEXT, DND_DESK_EVENT, DND_EVENT,
    DndOp, DndReply, FOLLOW_ME_CONTEXT, FOLLOW_ME_EVENT, QUEUE_CONTEXT, QUEUE_EVENT,
    QueueMemberState, QueueOp, QueueState, is_astdb_channel,
};
pub use bridges::{AppCreate, AppOriginate, AriBridge, MuteDirection};
pub use call_events::{AriCallEvent, CallEvent, parse_call_event};
pub use calls::{
    ActiveCall, ActiveCalls, Device, WEB_DEVICE_SUFFIX, device_of, endpoint_identifier,
    endpoint_of, identifier_of, parse_ari_time_ms, tenant_of, web_endpoint,
};
pub use client::{
    AriChannel, AriClient, AriEndpoint, AsteriskInfo, BuildInfo, CallerId, DialplanCep, SystemInfo,
};
pub use error::AriError;
pub use events::run_events;
pub use stasis::{StasisEvent, StasisMessage, parse_stasis_event, run_stasis_app};
