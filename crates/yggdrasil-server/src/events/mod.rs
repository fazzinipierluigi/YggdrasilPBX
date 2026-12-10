//! Eventi in tempo reale (Fase 4, pezzo 3): un modello unico (busta e
//! catalogo, gli stessi dei webhook del pezzo 9) per il ciclo di vita delle
//! chiamate e lo stato degli interni, distribuito dal bus
//! ([`EventBus`]) alle connessioni WebSocket della v1.
//!
//! Nessun log di questo modulo riporta numeri o nomi: solo id dei canali,
//! `linkedid`, slug e codici.

pub mod bus;
pub mod calls;
pub mod catalog;
pub mod extensions;
pub mod model;
pub mod pipeline;
pub mod presence;
pub mod resolve;
pub mod ws;

pub use bus::EventBus;
