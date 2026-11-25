//! Caselle vocali native (Fase 2, pezzo 5): lettura e gestione dello spool
//! di `app_voicemail`, avvisi email dei messaggi nuovi e rotte REST delle
//! caselle ([`rest`]).

pub mod mailer;
pub mod notify;
pub mod rest;
pub mod spool;
