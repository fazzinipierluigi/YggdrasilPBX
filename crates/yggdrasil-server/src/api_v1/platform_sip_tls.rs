//! SIP su TLS della piattaforma nella v1 (Fase 4, pezzo 8b, spec §10). Le
//! rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; il `Doc` è
//! unito da [`super::openapi`]. Vuoto finché il Task 3 non lo riempie.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi()]
pub struct Doc;
