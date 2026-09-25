//! RBAC esplicito per Yggdrasil PBX — vedi
//! `docs/superpowers/specs/2026-09-23-yggdrasil-acl-design.md`.

mod assignment;
mod breakglass;
mod error;
mod extractor;
mod lock;
mod module;
mod permission;
mod role;
mod seed;

pub use assignment::{assign_roles, get_assignment, resolve_effective_roles};
pub use breakglass::{
    BreakglassGrant, BreakglassScope, activate_breakglass, authorize_activation, is_elevated,
};
pub use error::AclError;
pub use extractor::{AclRejection, Authorized, EffectiveRoles, RequiredPermission};
pub use lock::{Lock, can_override};
pub use module::{Level, Module};
pub use permission::{ImportReport, PermissionDeclaration, import_permissions};
pub use role::{GrantEntry, Role, RoleAssignment, effective_level};
pub use seed::SEED_MIGRATIONS;
