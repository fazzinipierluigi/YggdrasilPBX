//! Instradamenti dinamici: destinazioni che decidono dove va la chiamata con
//! una sequenza di passi (spec `2026-12-17-phase5-dynamic-routes-design.md`,
//! §8 e §15). Qui il documento della collezione `dynamic_routes` del tenant;
//! controlli e CRUD arrivano col Task 3 del piano.
//!
//! Il nome è un identificatore, unico nel tenant e non modificabile: è il
//! `number` delle destinazioni `dynamic_route` e il nome del context
//! ([`crate::config_gen_dynamic_routes::dynamic_route_context`]).

use crate::route::Destination;
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use serde::{Deserialize, Serialize};
use yggdrasil_wire::flow::Step;

pub use yggdrasil_wire::actuators::FlowLimits;

pub const DYNAMIC_ROUTES_COLLECTION: &str = "dynamic_routes";

/// Un instradamento dinamico.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicRoute {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Spento: la chiamata va subito al ripiego, senza Stasis.
    pub enabled: bool,
    /// Destinazione dell'exten `err`: dove va la chiamata quando la
    /// sequenza non decide.
    pub fallback: Destination,
    /// Obbligatoria se un `goto` o il ripiego portano a `external`.
    #[serde(default)]
    pub external_class: Option<String>,
    pub limits: FlowLimits,
    pub steps: Vec<Step>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
}
