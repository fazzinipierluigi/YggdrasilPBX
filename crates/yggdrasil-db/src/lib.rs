// Fase 0: scaffolding, nessuna logica applicativa ancora.

mod context;
mod error;
mod migration;
mod slug;
mod tenant;

pub use context::MongoContext;
pub use error::DbError;
pub use migration::{MigrationSet, MigrationStep, apply_pending, rollback_to};
pub use slug::TenantSlug;
pub use tenant::{TenantDocument, TenantStatus, get_tenant, list_active_tenants, provision_tenant};
