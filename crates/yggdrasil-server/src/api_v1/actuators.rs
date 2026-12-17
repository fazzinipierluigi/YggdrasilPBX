//! Rotte v1 degli attuatori (spec §17): `/api/v1/actuators…`, tag
//! `actuators`. Le rotte e i corpi arrivano con il Task 7 del piano
//! `2026-12-17-phase5-engine-actuators.md`: qui l'elenco vuoto, già
//! montato da [`super::all_routes`], e il documento OpenAPI vuoto.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo, montate da [`super::all_routes`].
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi()]
pub struct Doc;
