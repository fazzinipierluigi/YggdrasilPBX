//! Instradamenti dinamici nella v1 (Fase 5, pezzo 3, spec §16): le rotte
//! (`api_v1.dynamic_routes.*`, tag `dynamic-routes`) arrivano col Task 5 del
//! piano `2026-12-17-phase5-dynamic-routes.md`. Per ora [`ROUTES`] è vuota e
//! [`Doc`] non aggiunge nulla all'OpenAPI.

use super::V1Route;
use utoipa::OpenApi;

/// Le rotte del modulo, montate da [`super::all_routes`].
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
pub struct Doc;
