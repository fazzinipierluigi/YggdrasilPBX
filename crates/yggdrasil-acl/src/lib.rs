//! RBAC esplicito per Yggdrasil PBX — vedi
//! `docs/superpowers/specs/2026-09-23-yggdrasil-acl-design.md`.

mod error;
mod module;
mod role;

pub use error::AclError;
pub use module::{Level, Module};
pub use role::{GrantEntry, Role, RoleAssignment, effective_level};
