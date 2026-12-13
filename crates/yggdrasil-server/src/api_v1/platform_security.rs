//! Sicurezza della piattaforma (reti, accesso ai servizi, blocchi, eventi del
//! rilevamento, regole e controllo) nella v1 (Fase 4, pezzo 8b, spec §8).
//! Le rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; il `Doc`
//! è unito da [`super::openapi`]. Vuoto finché il Task 2 non lo riempie.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi()]
pub struct Doc;
