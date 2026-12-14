//! RBAC esplicito per Yggdrasil PBX.
//!
//! Modello modulo+livello (§4.4 kickoff, stile Kalliope): 4 livelli
//! (`Nessuno < Elenco < Lettura < Scrittura`) per [`Module`]. Un utente può
//! avere più [`Role`] contemporaneamente: il livello effettivo per un modulo
//! è il massimo tra quelli concessi ([`effective_level`]). La priorità di
//! ruolo (0-99) serve solo per i config-lock ([`can_override`]), non per
//! questa risoluzione ordinaria.
//!
//! Ogni route/handler protetto dichiara esplicitamente `(Module, Level)`
//! richiesti — mai derivati da un nome — raccolti in un inventario
//! compile-time e sincronizzabili su MongoDB con [`import_permissions`].
//! Vedi `docs/superpowers/specs/2026-09-23-yggdrasil-acl-design.md` per il
//! design completo, inclusa la motivazione del divieto di inferenza dal
//! nome (§4.4 kickoff).

mod assignment;
mod breakglass;
mod error;
mod extractor;
mod grants;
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
pub use extractor::{
    AclRejection, Authorized, EffectiveRoles, Elevated, RequiredPermission, check_permission,
};
pub use grants::{
    grantable_to_applications, grantable_to_personal_tokens, grants_within, levels_within,
    own_levels,
};
pub use lock::{Lock, can_override};
pub use module::{Level, Module};
pub use permission::{
    ImportReport, OwnExtensionRoute, PanelRoute, PermissionDeclaration, PublicRoute, SelfRoute,
    import_permissions,
};
pub use role::{GrantEntry, Role, RoleAssignment, effective_level};
pub use seed::SEED_MIGRATIONS;
