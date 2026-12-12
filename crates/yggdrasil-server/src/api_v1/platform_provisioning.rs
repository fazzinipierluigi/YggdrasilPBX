//! Provisioning di piattaforma, TFTP, libreria dei firmware e predefiniti
//! (sessione della piattaforma) nella v1 (Fase 4, pezzo 8a, spec §15 e §16).
//! Le rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; il `Doc`
//! è unito da [`super::openapi`]. Modulo creato vuoto dal Task 1 del pezzo
//! 8a: lo riempie il task che lo possiede.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi(paths())]
pub struct Doc;
