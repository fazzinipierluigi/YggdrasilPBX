//! Entità di dominio Extensions/Trunks/Queues (minimo per il criterio di
//! uscita di Fase 0: "systemctl start yggdrasil produce un sistema in
//! grado di effettuare una chiamata"). Le feature complete (hot-desking,
//! provisioning telefoni, ACD avanzato, motore di routing) sono `[F2]`,
//! fuori scope qui. Vedi
//! `docs/superpowers/specs/2026-09-27-telephony-domain-entities-design.md`.

// `write!` sul buffer invece di `push_str(&format!(…))` (T-10).
#![warn(clippy::format_push_string)]

pub mod actuator;
pub mod astdb;
pub mod cdr;
pub mod class_of_service;
pub mod conference;
pub mod config_gen;
pub mod config_gen_actuators;
pub mod config_gen_contacts;
pub mod config_gen_dynamic_routes;
pub mod contacts;
pub mod context_names;
pub mod dynamic_route;
mod error;
pub mod extension;
pub mod follow_me;
pub mod ivr;
mod migrations;
pub mod page_group;
pub mod parking;
pub mod presence;
pub mod provisioning;
pub mod queue;
pub mod recording;
pub mod references;
pub mod ring_group;
pub mod route;
pub mod schedule;
pub mod secretary_filter;
pub mod security;
pub mod settings;
pub mod sip_tls;
pub mod sound;
pub mod sound_convert;
pub mod trunk;
pub mod validation;
pub mod voicemail;
pub mod wire_name;

pub use error::TelephonyError;
pub use migrations::TELEPHONY_MIGRATIONS;
