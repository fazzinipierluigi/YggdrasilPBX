//! Registrazioni e loro impostazioni (`CallRecordings`) nella v1 (Fase 4, pezzo 7b, spec §14). Le rotte stanno in
//! [`ROUTES`], montate da [`super::all_routes`]; i percorsi e gli schemi in
//! [`Doc`], unito da [`super::openapi`]. Il Task 1 del piano lascia il
//! modulo vuoto: lo riempie il task della famiglia.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
pub struct Doc;
