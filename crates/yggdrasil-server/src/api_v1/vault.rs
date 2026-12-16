//! Portafoglio credenziali nella v1 (Fase 5, pezzo 1, spec §11): le sei rotte
//! del tenant arrivano con i Task successivi. Per ora il modulo è registrato
//! ma vuoto: [`ROUTES`] senza rotte e un [`Doc`] senza percorsi.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo (nessuna, per ora).
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo (vuoto, per ora).
#[derive(OpenApi)]
#[openapi()]
pub struct Doc;
