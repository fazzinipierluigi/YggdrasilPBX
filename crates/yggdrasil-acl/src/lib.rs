//! RBAC esplicito per Yggdrasil PBX — vedi
//! `docs/superpowers/specs/2026-09-23-yggdrasil-acl-design.md`.

mod error;
mod lock;
mod module;
mod role;
mod seed;

pub use error::AclError;
pub use lock::{Lock, can_override};
pub use module::{Level, Module};
pub use role::{GrantEntry, Role, RoleAssignment, effective_level};
pub use seed::SEED_MIGRATIONS;
