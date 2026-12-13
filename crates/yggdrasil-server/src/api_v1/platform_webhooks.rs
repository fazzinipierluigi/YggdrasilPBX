//! Reti interne dei webhook della piattaforma nella v1 (Fase 4, pezzo 9, spec
//! §13): le due rotte stanno in [`ROUTES`], montate da
//! [`super::all_routes`]; il `Doc` è unito da [`super::openapi`]. Il Task 1 li
//! lascia vuoti, li riempie il Task 5.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi()]
pub struct Doc;
