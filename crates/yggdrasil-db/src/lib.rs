//! Connection manager MongoDB multi-tenant per Yggdrasil PBX.
//!
//! Implementa il pattern database-per-tenant deciso in ADR-0003
//! (`docs/progress/DECISIONS.md`): un database di controllo
//! `yggdrasil_control` più un database `tenant_{slug}` per ciascun tenant,
//! tutti sullo stesso cluster MongoDB. Vedi
//! `docs/superpowers/specs/2026-09-22-yggdrasil-db-design.md` per il design
//! completo.
//!
//! Questo crate fornisce solo il meccanismo (connessione, registry tenant,
//! motore di migrazioni): lo schema applicativo di ciascun dominio (RBAC,
//! telefonia, CDR, ecc.) vive nei rispettivi crate, che riusano
//! [`MigrationSet`] con le proprie migrazioni.

mod context;
mod error;
mod migration;
mod query;
mod slug;
mod tenant;

pub use context::MongoContext;
pub use error::{DbError, is_duplicate_key_error};
pub use migration::{MigrationSet, MigrationStep, apply_pending, rollback_to};
pub use query::collect_sorted;
pub use slug::{RESERVED_TENANT_SLUGS, TenantSlug};
pub use tenant::{
    TenantDocument, TenantStatus, default_tenant, first_registered_tenant, get_tenant,
    list_active_tenants, list_tenant_slugs, provision_tenant, set_tenant_status,
};
