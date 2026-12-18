//! Script nella v1 (Fase 5, pezzo 4a, spec
//! `2026-12-17-phase5-muspell-js-design.md` §22): le sette rotte del tenant
//! (`/api/v1/scripts`, `/{id}`, `/check`, `/sandbox`, tag `scripts`)
//! arrivano col Task 9 del piano. Fino ad allora [`ROUTES`] è vuoto e
//! [`Doc`] non aggiunge nulla all'OpenAPI. Nessuna rotta esegue uno script:
//! la sola via è il passo `script`.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo (Task 9).
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo (Task 9).
#[derive(OpenApi)]
#[openapi()]
pub struct Doc;
