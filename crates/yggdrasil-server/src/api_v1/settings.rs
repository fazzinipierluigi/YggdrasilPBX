//! Impostazioni del tenant (generali, SMTP, modello dell'email) nella v1
//! (Fase 4, pezzo 7a, spec §14). Le rotte stanno in [`ROUTES`], montate da
//! [`super::all_routes`]; ogni rotta ha la guardia [`super::v1_permission`],
//! la sua `PermissionDeclaration` (con `declare!`, definita in
//! `api_v1/mod.rs` prima dei moduli) e il suo `#[utoipa::path]` in [`Doc`],
//! unito da [`super::openapi`].
//!
//! `/api/v1/settings/recordings` è riservato a 7b.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
pub struct Doc;
