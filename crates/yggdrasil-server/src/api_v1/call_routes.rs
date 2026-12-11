//! Rotte in uscita e in entrata nella v1 (Fase 4, pezzo 7a, spec §10-§11). Le
//! rotte stanno in [`ROUTES`], montate da [`super::all_routes`]; ogni rotta
//! ha la guardia [`super::v1_permission`], la sua `PermissionDeclaration`
//! (con `declare!`, definita in `api_v1/mod.rs` prima dei moduli) e il suo
//! `#[utoipa::path]` in [`Doc`], unito da [`super::openapi`].
//!
//! Elenchi: `super::page::paginate`; uscita per `(priority, name)` con la
//! chiave `format!("{:010}\u{0}{}", priority, name)`, entrata per `name`
//! (riordinate nel handler: il dominio le dà per `(trunk, did)`), identità
//! rifiutate per `route`.

use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
pub struct Doc;
