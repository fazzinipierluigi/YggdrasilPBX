//! Approvazioni degli `exec` degli script nella v1 della piattaforma (Fase 5,
//! pezzo 4b, spec §22): `GET /api/v1/platform/script-approvals`, il dettaglio
//! e `approve`, `refuse`, `revoke`. Come le altre della piattaforma vogliono
//! la sola sessione ([`super::extract::V1Platform`]); regole e audit sono di
//! [`crate::services::script_approvals`].
//!
//! Le rotte arrivano nel Task 7: finché non ci sono, [`ROUTES`] è vuota e il
//! [`Doc`] non dichiara nulla.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
#[openapi()]
pub struct Doc;
