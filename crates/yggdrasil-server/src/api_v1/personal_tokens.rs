//! Token personali del tenant nella v1 (Fase 4, pezzo 10, spec §12): le tre rotte dell'amministratore
//! stanno in [`ROUTES`], montate da [`super::all_routes`]; il `Doc` è unito da
//! [`super::openapi`]. Guscio del Task 1: le rotte arrivano con il Task 5.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi()]
pub struct Doc;
