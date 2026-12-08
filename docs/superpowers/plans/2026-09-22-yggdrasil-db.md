# yggdrasil-db Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implementare il crate `yggdrasil-db`, il connection manager MongoDB multi-tenant (pattern database-per-tenant) che tutti gli altri crate di dominio useranno per parlare con Mongo.

**Architecture:** Un `MongoContext` che incapsula un singolo `mongodb::Client` condiviso e produce `Database` handle per il control plane (`yggdrasil_control`) e per ciascun tenant (`tenant_{slug}`). Uno `TenantSlug` newtype che è l'unico modo di costruire un nome di database tenant valido. Un motore di migrazioni generico (versioning esplicito, step idempotenti, tracciati in `_schema_migrations`) che ogni crate di dominio riuserà con il proprio `MigrationSet`. Un registry tenant (`yggdrasil_control.tenants`) con provisioning idempotente.

**Tech Stack:** Rust edition 2024, `mongodb` 3.x (driver ufficiale, feature `bson-2` di default), `futures` (per `BoxFuture`), `thiserror` 2.x, `serde` (derive), test di integrazione con `testcontainers-modules` (feature `mongo`) + `tokio` come dev-dependency.

**Spec:** `docs/superpowers/specs/2026-09-22-yggdrasil-db-design.md`

## Global Constraints

- Edizione Rust 2024, licenza MIT, nessun supporto macOS — solo Linux (ADR-0001/0002, validate 2026-09-22).
- Nessun `unwrap()`/`panic!()` su errori di rete o driver Mongo nel codice di libreria — sempre propagati come `DbError`.
- `yggdrasil-db` non conosce lo schema applicativo dei domini: fornisce solo il meccanismo (connessione, registry, motore migrazioni), mai collezioni/indici specifici di un dominio.
- Ogni task termina con `cargo test -p yggdrasil-db` verde prima del commit; a fine piano, l'intero workspace deve restare verde (`cargo test --workspace`, `cargo fmt --check`, `cargo clippy -- -D warnings`), come da Definition of Done (`docs/progress/DECISIONS.md` §9).
- I test che usano `testcontainers-modules` richiedono un demone Docker (o compatibile) raggiungibile nell'ambiente in cui girano; se assente, l'esecutore deve segnalarlo come bloccante prima di procedere al Task 3, non saltare silenziosamente i test.
- Ogni file `tests/*.rs` con `mod common;` richiede che `tests/common/mod.rs` esista (Task 3) — i task successivi lo riusano, non lo riscrivono.

---

## File Structure

```
crates/yggdrasil-db/
├── Cargo.toml                  # dipendenze (Task 1)
├── src/
│   ├── lib.rs                  # dichiarazione moduli + re-export pubblici (Task 1, completato Task 8)
│   ├── error.rs                # DbError (Task 1)
│   ├── slug.rs                 # TenantSlug (Task 2)
│   ├── context.rs              # MongoContext (Task 3)
│   ├── migration.rs            # MigrationStep/MigrationSet/apply_pending/rollback_to (Task 4)
│   └── tenant.rs                # TenantStatus/TenantDocument/get_tenant/list_active_tenants/provision_tenant (Task 5, 6)
└── tests/
    ├── common/
    │   └── mod.rs               # fixture: avvia container Mongo, ritorna MongoContext (Task 3)
    ├── context.rs                # test MongoContext (Task 3)
    ├── migrations.rs             # test motore migrazioni (Task 4)
    ├── tenant_registry.rs        # test get_tenant/list_active_tenants (Task 5)
    ├── provisioning.rs           # test provision_tenant idempotente (Task 6)
    └── tenant_isolation.rs       # test dedicato isolamento dati tra tenant (Task 7)
```

---

### Task 1: Errori (`DbError`) e scaffolding dipendenze

**Files:**
- Modify: `crates/yggdrasil-db/Cargo.toml`
- Create: `crates/yggdrasil-db/src/error.rs`
- Modify: `crates/yggdrasil-db/src/lib.rs`

**Interfaces:**
- Produces: `pub enum DbError { InvalidSlug(String), Connection(mongodb::error::Error), MigrationFailed { version: u32, source: Box<DbError> }, TenantNotFound(String), TenantNotActive(String) }`, esportato come `yggdrasil_db::DbError`.

- [x] **Step 1: Aggiungi le dipendenze**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
cargo add mongodb --package yggdrasil-db
cargo add futures --package yggdrasil-db
cargo add thiserror --package yggdrasil-db
cargo add serde --package yggdrasil-db --features derive
cargo add tokio --package yggdrasil-db --dev --features macros,rt-multi-thread
cargo add testcontainers-modules --package yggdrasil-db --dev --features mongo
```

- [x] **Step 2: Scrivi il test (fallirà in compilazione: il modulo non esiste ancora)**

Crea `crates/yggdrasil-db/src/error.rs` con SOLO il blocco di test:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_slug_message_includes_value() {
        let err = DbError::InvalidSlug("Not_Valid".to_string());
        assert_eq!(
            err.to_string(),
            "slug 'Not_Valid' non valido: deve essere minuscolo, alfanumerico con trattini, 3-32 caratteri"
        );
    }

    #[test]
    fn tenant_not_found_message_includes_slug() {
        let err = DbError::TenantNotFound("acme".to_string());
        assert_eq!(err.to_string(), "tenant 'acme' non trovato");
    }

    #[test]
    fn tenant_not_active_message_includes_slug() {
        let err = DbError::TenantNotActive("acme".to_string());
        assert_eq!(err.to_string(), "tenant 'acme' non è attivo");
    }

    #[test]
    fn migration_failed_message_includes_version_and_wraps_source() {
        let err = DbError::MigrationFailed {
            version: 3,
            source: Box::new(DbError::TenantNotFound("acme".to_string())),
        };
        assert_eq!(err.to_string(), "migrazione versione 3 fallita");
        assert!(std::error::Error::source(&err).is_some());
    }
}
```

- [x] **Step 3: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-db error::tests`
Expected: FAIL — errore di compilazione (`DbError` non esiste, `error` non è un modulo dichiarato in `lib.rs`).

- [x] **Step 4: Implementa `DbError` e collega il modulo**

Aggiungi in cima a `crates/yggdrasil-db/src/error.rs` (sopra il blocco `#[cfg(test)]` già scritto):

```rust
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("slug '{0}' non valido: deve essere minuscolo, alfanumerico con trattini, 3-32 caratteri")]
    InvalidSlug(String),

    #[error("errore di connessione o query MongoDB")]
    Connection(#[from] mongodb::error::Error),

    #[error("migrazione versione {version} fallita")]
    MigrationFailed {
        version: u32,
        #[source]
        source: Box<DbError>,
    },

    #[error("tenant '{0}' non trovato")]
    TenantNotFound(String),

    #[error("tenant '{0}' non è attivo")]
    TenantNotActive(String),
}
```

Scrivi `crates/yggdrasil-db/src/lib.rs`:

```rust
mod error;

pub use error::DbError;
```

- [x] **Step 5: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-db error::tests`
Expected: PASS (4 test).

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-db/Cargo.toml crates/yggdrasil-db/src/error.rs crates/yggdrasil-db/src/lib.rs Cargo.lock
git commit -m "feat(yggdrasil-db): aggiungi DbError

Co-Authored-By: Claude Sonnet 5 <noreply@anthropic.com>"
```

---

### Task 2: `TenantSlug`

**Files:**
- Create: `crates/yggdrasil-db/src/slug.rs`
- Modify: `crates/yggdrasil-db/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::DbError` (Task 1).
- Produces: `pub struct TenantSlug` con `pub fn parse(raw: &str) -> Result<Self, DbError>`, `pub fn as_str(&self) -> &str`, `pub(crate) fn database_name(&self) -> String` (usato da Task 3).

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-db/src/slug.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_slug() {
        let slug = TenantSlug::parse("acme-corp").unwrap();
        assert_eq!(slug.as_str(), "acme-corp");
    }

    #[test]
    fn database_name_has_tenant_prefix() {
        let slug = TenantSlug::parse("acme").unwrap();
        assert_eq!(slug.database_name(), "tenant_acme");
    }

    #[test]
    fn rejects_uppercase() {
        assert!(TenantSlug::parse("Acme").is_err());
    }

    #[test]
    fn rejects_underscore() {
        assert!(TenantSlug::parse("acme_corp").is_err());
    }

    #[test]
    fn rejects_leading_hyphen() {
        assert!(TenantSlug::parse("-acme").is_err());
    }

    #[test]
    fn rejects_trailing_hyphen() {
        assert!(TenantSlug::parse("acme-").is_err());
    }

    #[test]
    fn rejects_too_short() {
        assert!(TenantSlug::parse("ab").is_err());
    }

    #[test]
    fn rejects_too_long() {
        let raw = "a".repeat(33);
        assert!(TenantSlug::parse(&raw).is_err());
    }

    #[test]
    fn accepts_minimum_length() {
        assert!(TenantSlug::parse("abc").is_ok());
    }

    #[test]
    fn accepts_maximum_length() {
        let raw = "a".repeat(32);
        assert!(TenantSlug::parse(&raw).is_ok());
    }

    #[test]
    fn error_message_contains_original_value() {
        let err = TenantSlug::parse("Bad Slug").unwrap_err();
        assert_eq!(
            err.to_string(),
            "slug 'Bad Slug' non valido: deve essere minuscolo, alfanumerico con trattini, 3-32 caratteri"
        );
    }
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-db slug::tests`
Expected: FAIL — `TenantSlug` non esiste, modulo `slug` non dichiarato.

- [x] **Step 3: Implementa `TenantSlug`**

Aggiungi in cima a `crates/yggdrasil-db/src/slug.rs`:

```rust
use crate::error::DbError;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TenantSlug(String);

impl TenantSlug {
    pub fn parse(raw: &str) -> Result<Self, DbError> {
        let len_ok = raw.len() >= 3 && raw.len() <= 32;
        let chars_ok = raw
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        let edges_ok = !raw.starts_with('-') && !raw.ends_with('-');

        if len_ok && chars_ok && edges_ok {
            Ok(Self(raw.to_string()))
        } else {
            Err(DbError::InvalidSlug(raw.to_string()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn database_name(&self) -> String {
        format!("tenant_{}", self.0)
    }
}
```

Aggiorna `crates/yggdrasil-db/src/lib.rs`:

```rust
mod error;
mod slug;

pub use error::DbError;
pub use slug::TenantSlug;
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-db slug::tests`
Expected: PASS (11 test).

- [x] **Step 5: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-db/src/slug.rs crates/yggdrasil-db/src/lib.rs
git commit -m "feat(yggdrasil-db): aggiungi TenantSlug con validazione

Co-Authored-By: Claude Sonnet 5 <noreply@anthropic.com>"
```

---

### Task 3: `MongoContext` + fixture di test con container reale

**Files:**
- Create: `crates/yggdrasil-db/src/context.rs`
- Create: `crates/yggdrasil-db/tests/common/mod.rs`
- Create: `crates/yggdrasil-db/tests/context.rs`
- Modify: `crates/yggdrasil-db/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::{DbError, TenantSlug}` (Task 1, 2), `TenantSlug::database_name()`.
- Produces: `pub struct MongoContext` con `pub async fn connect(uri: &str) -> Result<Self, DbError>`, `pub fn control(&self) -> mongodb::Database`, `pub fn tenant(&self, slug: &TenantSlug) -> mongodb::Database`. Test fixture `common::start() -> common::TestMongo { ctx: MongoContext, .. }` riusata da Task 4-7.

- [x] **Step 1: Scrivi la fixture e il test**

Crea `crates/yggdrasil-db/tests/common/mod.rs`:

```rust
use testcontainers_modules::{
    mongo::Mongo,
    testcontainers::{runners::AsyncRunner, ContainerAsync},
};
use yggdrasil_db::MongoContext;

pub struct TestMongo {
    _container: ContainerAsync<Mongo>,
    pub ctx: MongoContext,
}

pub async fn start() -> TestMongo {
    let container = Mongo::default()
        .start()
        .await
        .expect("avvio container MongoDB per i test");
    let host = container
        .get_host()
        .await
        .expect("host del container MongoDB");
    let port = container
        .get_host_port_ipv4(27017)
        .await
        .expect("porta del container MongoDB");
    let uri = format!("mongodb://{host}:{port}/");
    let ctx = MongoContext::connect(&uri)
        .await
        .expect("connessione al MongoDB di test");

    TestMongo {
        _container: container,
        ctx,
    }
}
```

Crea `crates/yggdrasil-db/tests/context.rs`:

```rust
mod common;

use yggdrasil_db::TenantSlug;

#[tokio::test]
async fn control_and_tenant_are_different_databases() {
    let mongo = common::start().await;

    let control = mongo.ctx.control();
    let slug = TenantSlug::parse("acme").unwrap();
    let tenant = mongo.ctx.tenant(&slug);

    assert_eq!(control.name(), "yggdrasil_control");
    assert_eq!(tenant.name(), "tenant_acme");
}

#[tokio::test]
async fn tenant_handle_uses_prefixed_database_name() {
    let mongo = common::start().await;

    let slug = TenantSlug::parse("beta-corp").unwrap();
    let tenant = mongo.ctx.tenant(&slug);

    assert_eq!(tenant.name(), "tenant_beta-corp");
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-db --test context`
Expected: FAIL — errore di compilazione, `MongoContext` non esiste.

- [x] **Step 3: Implementa `MongoContext`**

Crea `crates/yggdrasil-db/src/context.rs`:

```rust
use crate::{error::DbError, slug::TenantSlug};
use mongodb::{Client, Database};

pub struct MongoContext {
    client: Client,
}

impl MongoContext {
    pub async fn connect(uri: &str) -> Result<Self, DbError> {
        let client = Client::with_uri_str(uri).await?;
        Ok(Self { client })
    }

    pub fn control(&self) -> Database {
        self.client.database("yggdrasil_control")
    }

    pub fn tenant(&self, slug: &TenantSlug) -> Database {
        self.client.database(&slug.database_name())
    }
}
```

Aggiorna `crates/yggdrasil-db/src/lib.rs`:

```rust
mod context;
mod error;
mod slug;

pub use context::MongoContext;
pub use error::DbError;
pub use slug::TenantSlug;
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-db --test context`
Expected: PASS (2 test). Richiede Docker attivo: se il comando fallisce con un errore di connessione al demone Docker (non un errore di compilazione/asserzione), è un blocco d'ambiente — segnalalo, non è un fallimento del codice.

- [x] **Step 5: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-db/src/context.rs crates/yggdrasil-db/src/lib.rs crates/yggdrasil-db/tests/common/mod.rs crates/yggdrasil-db/tests/context.rs
git commit -m "feat(yggdrasil-db): aggiungi MongoContext e fixture di test

Co-Authored-By: Claude Sonnet 5 <noreply@anthropic.com>"
```

---

### Task 4: Motore di migrazioni (`apply_pending`, `rollback_to`)

**Files:**
- Create: `crates/yggdrasil-db/src/migration.rs`
- Create: `crates/yggdrasil-db/tests/migrations.rs`
- Modify: `crates/yggdrasil-db/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::DbError` (Task 1), fixture `common::start()` (Task 3).
- Produces: `pub struct MigrationStep { pub version: u32, pub description: &'static str, pub up: fn(&Database) -> BoxFuture<'_, Result<(), DbError>>, pub down: fn(&Database) -> BoxFuture<'_, Result<(), DbError>> }`, `pub struct MigrationSet(pub &'static [MigrationStep])`, `pub async fn apply_pending(db: &Database, set: &MigrationSet) -> Result<Vec<u32>, DbError>`, `pub async fn rollback_to(db: &Database, set: &MigrationSet, target_version: u32) -> Result<(), DbError>`. Usati da Task 6 (`provision_tenant`).

- [x] **Step 1: Scrivi i test**

Crea `crates/yggdrasil-db/tests/migrations.rs`:

```rust
mod common;

use futures::future::BoxFuture;
use mongodb::{bson::doc, Database};
use yggdrasil_db::{apply_pending, rollback_to, DbError, MigrationSet, MigrationStep};

// I campi `up`/`down` di MigrationStep sono `fn` puntatori senza cattura:
// per i test usiamo funzioni libere dedicate, una per versione, invece di closure.
async fn v1_up(db: &Database) -> Result<(), DbError> {
    db.collection::<mongodb::bson::Document>("markers")
        .insert_one(doc! { "version": 1 })
        .await?;
    Ok(())
}
fn v1_up_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(v1_up(db))
}
async fn v1_down(db: &Database) -> Result<(), DbError> {
    db.collection::<mongodb::bson::Document>("markers")
        .delete_one(doc! { "version": 1 })
        .await?;
    Ok(())
}
fn v1_down_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(v1_down(db))
}

async fn v2_up(db: &Database) -> Result<(), DbError> {
    db.collection::<mongodb::bson::Document>("markers")
        .insert_one(doc! { "version": 2 })
        .await?;
    Ok(())
}
fn v2_up_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(v2_up(db))
}
async fn v2_down(db: &Database) -> Result<(), DbError> {
    db.collection::<mongodb::bson::Document>("markers")
        .delete_one(doc! { "version": 2 })
        .await?;
    Ok(())
}
fn v2_down_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(v2_down(db))
}

async fn v3_up(db: &Database) -> Result<(), DbError> {
    db.collection::<mongodb::bson::Document>("markers")
        .insert_one(doc! { "version": 3 })
        .await?;
    Ok(())
}
fn v3_up_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(v3_up(db))
}
fn v3_down_fn(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<mongodb::bson::Document>("markers")
            .delete_one(doc! { "version": 3 })
            .await?;
        Ok(())
    })
}

fn failing_up_fn(_db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move { Err(DbError::TenantNotFound("simulato".to_string())) })
}
fn noop_down_fn(_db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move { Ok(()) })
}

const TWO_STEPS: MigrationSet = MigrationSet(&[
    MigrationStep {
        version: 1,
        description: "crea marker v1",
        up: v1_up_fn,
        down: v1_down_fn,
    },
    MigrationStep {
        version: 2,
        description: "crea marker v2",
        up: v2_up_fn,
        down: v2_down_fn,
    },
]);

const THREE_STEPS: MigrationSet = MigrationSet(&[
    MigrationStep {
        version: 1,
        description: "crea marker v1",
        up: v1_up_fn,
        down: v1_down_fn,
    },
    MigrationStep {
        version: 2,
        description: "crea marker v2",
        up: v2_up_fn,
        down: v2_down_fn,
    },
    MigrationStep {
        version: 3,
        description: "crea marker v3",
        up: v3_up_fn,
        down: v3_down_fn,
    },
]);

const ONE_FAILING_STEP: MigrationSet = MigrationSet(&[MigrationStep {
    version: 1,
    description: "step che fallisce sempre",
    up: failing_up_fn,
    down: noop_down_fn,
}]);

#[tokio::test]
async fn applies_steps_in_order_and_records_versions() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());

    let applied = apply_pending(&db, &TWO_STEPS).await.unwrap();

    assert_eq!(applied, vec![1, 2]);
    let count = db
        .collection::<mongodb::bson::Document>("markers")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn second_call_is_idempotent_noop() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&yggdrasil_db::TenantSlug::parse("beta").unwrap());

    apply_pending(&db, &TWO_STEPS).await.unwrap();
    let second = apply_pending(&db, &TWO_STEPS).await.unwrap();

    assert_eq!(second, Vec::<u32>::new());
}

#[tokio::test]
async fn resumes_only_missing_steps_when_set_grows() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&yggdrasil_db::TenantSlug::parse("gamma").unwrap());

    apply_pending(&db, &TWO_STEPS).await.unwrap();
    let resumed = apply_pending(&db, &THREE_STEPS).await.unwrap();

    assert_eq!(resumed, vec![3]);
}

#[tokio::test]
async fn failing_step_is_not_recorded_as_applied() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("delta").unwrap());

    let result = apply_pending(&db, &ONE_FAILING_STEP).await;

    assert!(matches!(
        result,
        Err(DbError::MigrationFailed { version: 1, .. })
    ));
    let count = db
        .collection::<mongodb::bson::Document>("_schema_migrations")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn rollback_reverts_steps_above_target_and_removes_records() {
    let mongo = common::start().await;
    let db = mongo
        .ctx
        .tenant(&yggdrasil_db::TenantSlug::parse("epsilon").unwrap());

    apply_pending(&db, &THREE_STEPS).await.unwrap();
    rollback_to(&db, &THREE_STEPS, 1).await.unwrap();

    let markers = db
        .collection::<mongodb::bson::Document>("markers")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(markers, 1); // solo v1 resta

    let migrations = db
        .collection::<mongodb::bson::Document>("_schema_migrations")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(migrations, 1); // solo il record v1 resta
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-db --test migrations`
Expected: FAIL — errore di compilazione (`apply_pending`, `rollback_to`, `MigrationSet`, `MigrationStep` non esistono).

- [x] **Step 3: Implementa il motore di migrazioni**

Crea `crates/yggdrasil-db/src/migration.rs`:

```rust
use crate::error::DbError;
use futures::{future::BoxFuture, stream::TryStreamExt};
use mongodb::{
    bson::{doc, DateTime},
    Database,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub struct MigrationStep {
    pub version: u32,
    pub description: &'static str,
    pub up: fn(&Database) -> BoxFuture<'_, Result<(), DbError>>,
    pub down: fn(&Database) -> BoxFuture<'_, Result<(), DbError>>,
}

pub struct MigrationSet(pub &'static [MigrationStep]);

#[derive(Debug, Serialize, Deserialize)]
struct MigrationRecord {
    #[serde(rename = "_id")]
    version: i64,
    description: String,
    applied_at: DateTime,
}

async fn applied_versions(db: &Database) -> Result<HashSet<u32>, DbError> {
    let coll = db.collection::<MigrationRecord>("_schema_migrations");
    let mut cursor = coll.find(doc! {}).await?;
    let mut versions = HashSet::new();
    while let Some(record) = cursor.try_next().await? {
        versions.insert(record.version as u32);
    }
    Ok(versions)
}

pub async fn apply_pending(db: &Database, set: &MigrationSet) -> Result<Vec<u32>, DbError> {
    let applied = applied_versions(db).await?;
    let mut applied_now = Vec::new();
    let mut steps: Vec<&MigrationStep> = set.0.iter().collect();
    steps.sort_by_key(|s| s.version);

    for step in steps {
        if applied.contains(&step.version) {
            continue;
        }

        (step.up)(db).await.map_err(|e| DbError::MigrationFailed {
            version: step.version,
            source: Box::new(e),
        })?;

        let record = MigrationRecord {
            version: step.version as i64,
            description: step.description.to_string(),
            applied_at: DateTime::now(),
        };
        db.collection::<MigrationRecord>("_schema_migrations")
            .insert_one(record)
            .await?;

        applied_now.push(step.version);
    }

    Ok(applied_now)
}

pub async fn rollback_to(
    db: &Database,
    set: &MigrationSet,
    target_version: u32,
) -> Result<(), DbError> {
    let applied = applied_versions(db).await?;
    let mut steps: Vec<&MigrationStep> = set.0.iter().collect();
    steps.sort_by_key(|s| std::cmp::Reverse(s.version));

    for step in steps {
        if step.version <= target_version || !applied.contains(&step.version) {
            continue;
        }

        (step.down)(db).await.map_err(|e| DbError::MigrationFailed {
            version: step.version,
            source: Box::new(e),
        })?;

        db.collection::<MigrationRecord>("_schema_migrations")
            .delete_one(doc! { "_id": step.version as i64 })
            .await?;
    }

    Ok(())
}
```

Aggiorna `crates/yggdrasil-db/src/lib.rs`:

```rust
mod context;
mod error;
mod migration;
mod slug;

pub use context::MongoContext;
pub use error::DbError;
pub use migration::{apply_pending, rollback_to, MigrationSet, MigrationStep};
pub use slug::TenantSlug;
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-db --test migrations`
Expected: PASS (5 test).

- [x] **Step 5: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-db/src/migration.rs crates/yggdrasil-db/src/lib.rs crates/yggdrasil-db/tests/migrations.rs
git commit -m "feat(yggdrasil-db): aggiungi motore migrazioni versionate

Co-Authored-By: Claude Sonnet 5 <noreply@anthropic.com>"
```

---

### Task 5: Registry tenant (lettura)

**Files:**
- Create: `crates/yggdrasil-db/src/tenant.rs`
- Create: `crates/yggdrasil-db/tests/tenant_registry.rs`
- Modify: `crates/yggdrasil-db/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::{DbError, MongoContext, TenantSlug}` (Task 1-3).
- Produces: `pub enum TenantStatus { Provisioning, Active, Suspended }`, `pub struct TenantDocument { pub slug: String, pub display_name: String, pub status: TenantStatus, pub created_at: mongodb::bson::DateTime }`, `pub async fn get_tenant(ctx: &MongoContext, slug: &TenantSlug) -> Result<Option<TenantDocument>, DbError>`, `pub async fn list_active_tenants(ctx: &MongoContext) -> Result<Vec<TenantDocument>, DbError>`. Usati da Task 6.

- [x] **Step 1: Scrivi i test**

Crea `crates/yggdrasil-db/tests/tenant_registry.rs`:

```rust
mod common;

use mongodb::bson::{doc, DateTime};
use yggdrasil_db::{get_tenant, list_active_tenants, TenantDocument, TenantSlug, TenantStatus};

#[tokio::test]
async fn get_tenant_returns_none_when_absent() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("assente").unwrap();

    let result = get_tenant(&mongo.ctx, &slug).await.unwrap();

    assert!(result.is_none());
}

#[tokio::test]
async fn get_tenant_returns_document_when_present() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.as_str().to_string(),
            display_name: "Acme Corp".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();

    let result = get_tenant(&mongo.ctx, &slug).await.unwrap().unwrap();

    assert_eq!(result.display_name, "Acme Corp");
    assert_eq!(result.status, TenantStatus::Active);
}

#[tokio::test]
async fn list_active_tenants_excludes_non_active() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");

    coll.insert_one(TenantDocument {
        slug: "attivo".to_string(),
        display_name: "Attivo".to_string(),
        status: TenantStatus::Active,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
    coll.insert_one(TenantDocument {
        slug: "sospeso".to_string(),
        display_name: "Sospeso".to_string(),
        status: TenantStatus::Suspended,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();

    let active = list_active_tenants(&mongo.ctx).await.unwrap();

    assert_eq!(active.len(), 1);
    assert_eq!(active[0].slug, "attivo");
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-db --test tenant_registry`
Expected: FAIL — errore di compilazione (`TenantDocument`, `TenantStatus`, `get_tenant`, `list_active_tenants` non esistono).

- [x] **Step 3: Implementa il registry (parte di lettura)**

Crea `crates/yggdrasil-db/src/tenant.rs`:

```rust
use crate::{context::MongoContext, error::DbError, slug::TenantSlug};
use futures::stream::TryStreamExt;
use mongodb::bson::{doc, DateTime};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TenantStatus {
    Provisioning,
    Active,
    Suspended,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TenantDocument {
    #[serde(rename = "_id")]
    pub slug: String,
    pub display_name: String,
    pub status: TenantStatus,
    pub created_at: DateTime,
}

pub async fn get_tenant(
    ctx: &MongoContext,
    slug: &TenantSlug,
) -> Result<Option<TenantDocument>, DbError> {
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    Ok(coll.find_one(doc! { "_id": slug.as_str() }).await?)
}

pub async fn list_active_tenants(ctx: &MongoContext) -> Result<Vec<TenantDocument>, DbError> {
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    let mut cursor = coll.find(doc! { "status": "active" }).await?;
    let mut result = Vec::new();
    while let Some(doc) = cursor.try_next().await? {
        result.push(doc);
    }
    Ok(result)
}
```

Aggiorna `crates/yggdrasil-db/src/lib.rs`:

```rust
mod context;
mod error;
mod migration;
mod slug;
mod tenant;

pub use context::MongoContext;
pub use error::DbError;
pub use migration::{apply_pending, rollback_to, MigrationSet, MigrationStep};
pub use slug::TenantSlug;
pub use tenant::{get_tenant, list_active_tenants, TenantDocument, TenantStatus};
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-db --test tenant_registry`
Expected: PASS (3 test).

- [x] **Step 5: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-db/src/tenant.rs crates/yggdrasil-db/src/lib.rs crates/yggdrasil-db/tests/tenant_registry.rs
git commit -m "feat(yggdrasil-db): aggiungi lettura registry tenant

Co-Authored-By: Claude Sonnet 5 <noreply@anthropic.com>"
```

---

### Task 6: `provision_tenant` idempotente

**Files:**
- Modify: `crates/yggdrasil-db/src/tenant.rs`
- Create: `crates/yggdrasil-db/tests/provisioning.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::{MongoContext, TenantSlug, TenantDocument, TenantStatus, MigrationSet, apply_pending}` (Task 1-5).
- Produces: `pub async fn provision_tenant(ctx: &MongoContext, slug: TenantSlug, display_name: &str, control_migrations: &MigrationSet, tenant_migrations: &MigrationSet) -> Result<(), DbError>`. Sarà chiamata da `yggdrasil setup` (fuori scope di questo piano, vedi spec §"Fuori scope").

- [x] **Step 1: Scrivi i test**

Crea `crates/yggdrasil-db/tests/provisioning.rs`:

```rust
mod common;

use mongodb::bson::doc;
use yggdrasil_db::{
    get_tenant, provision_tenant, MigrationSet, TenantDocument, TenantSlug, TenantStatus,
};

const EMPTY_SET: MigrationSet = MigrationSet(&[]);

#[tokio::test]
async fn fresh_tenant_ends_up_active() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    provision_tenant(&mongo.ctx, slug.clone(), "Acme Corp", &EMPTY_SET, &EMPTY_SET)
        .await
        .unwrap();

    let doc = get_tenant(&mongo.ctx, &slug).await.unwrap().unwrap();
    assert_eq!(doc.status, TenantStatus::Active);
    assert_eq!(doc.display_name, "Acme Corp");
}

#[tokio::test]
async fn calling_twice_is_a_noop_on_second_call() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("beta").unwrap();

    provision_tenant(&mongo.ctx, slug.clone(), "Beta", &EMPTY_SET, &EMPTY_SET)
        .await
        .unwrap();
    provision_tenant(&mongo.ctx, slug.clone(), "Beta", &EMPTY_SET, &EMPTY_SET)
        .await
        .unwrap();

    let count = mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .count_documents(doc! { "_id": slug.as_str() })
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn resumes_from_interrupted_provisioning() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("gamma").unwrap();

    // Simula un provisioning precedente interrotto subito dopo l'insert iniziale:
    // il documento esiste già con status Provisioning.
    mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.as_str().to_string(),
            display_name: "Gamma".to_string(),
            status: TenantStatus::Provisioning,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();

    provision_tenant(&mongo.ctx, slug.clone(), "Gamma", &EMPTY_SET, &EMPTY_SET)
        .await
        .unwrap();

    let doc = get_tenant(&mongo.ctx, &slug).await.unwrap().unwrap();
    assert_eq!(doc.status, TenantStatus::Active);
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-db --test provisioning`
Expected: FAIL — errore di compilazione (`provision_tenant` non esiste).

- [x] **Step 3: Implementa `provision_tenant`**

Sostituisci il blocco `use` in cima a `crates/yggdrasil-db/src/tenant.rs` con:

```rust
use crate::{
    context::MongoContext,
    error::DbError,
    migration::{apply_pending, MigrationSet},
    slug::TenantSlug,
};
use futures::stream::TryStreamExt;
use mongodb::bson::{doc, DateTime};
use serde::{Deserialize, Serialize};
```

Poi aggiungi in fondo al file (dopo `list_active_tenants`):

```rust
pub async fn provision_tenant(
    ctx: &MongoContext,
    slug: TenantSlug,
    display_name: &str,
    control_migrations: &MigrationSet,
    tenant_migrations: &MigrationSet,
) -> Result<(), DbError> {
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    let existing = coll.find_one(doc! { "_id": slug.as_str() }).await?;

    match existing {
        Some(doc) if doc.status == TenantStatus::Active => return Ok(()),
        Some(_) => {
            // status Provisioning da una run precedente interrotta: si riprende sotto.
        }
        None => {
            let new_doc = TenantDocument {
                slug: slug.as_str().to_string(),
                display_name: display_name.to_string(),
                status: TenantStatus::Provisioning,
                created_at: DateTime::now(),
            };
            coll.insert_one(new_doc).await?;
        }
    }

    apply_pending(&ctx.control(), control_migrations).await?;
    apply_pending(&ctx.tenant(&slug), tenant_migrations).await?;

    coll.update_one(
        doc! { "_id": slug.as_str() },
        doc! { "$set": { "status": "active" } },
    )
    .await?;

    Ok(())
}
```

Aggiorna `crates/yggdrasil-db/src/lib.rs` (aggiungi `provision_tenant` e `MigrationSet` già esportato da Task 4 — solo `provision_tenant` è nuovo):

```rust
pub use tenant::{get_tenant, list_active_tenants, provision_tenant, TenantDocument, TenantStatus};
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-db --test provisioning`
Expected: PASS (3 test).

- [x] **Step 5: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-db/src/tenant.rs crates/yggdrasil-db/src/lib.rs crates/yggdrasil-db/tests/provisioning.rs
git commit -m "feat(yggdrasil-db): aggiungi provision_tenant idempotente

Co-Authored-By: Claude Sonnet 5 <noreply@anthropic.com>"
```

---

### Task 7: Test dedicato isolamento tenant

**Files:**
- Create: `crates/yggdrasil-db/tests/tenant_isolation.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::{MongoContext, TenantSlug}` (Task 3), fixture `common::start()` (Task 3). Nessuna nuova interfaccia prodotta — questo task esiste solo per soddisfare esplicitamente il requisito "test di isolamento tenant" della Definition of Done (`docs/progress/DECISIONS.md` §9), con un test leggibile isolatamente da chi verifica la DoD senza dover dedurre l'isolamento da altri test.

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-db/tests/tenant_isolation.rs`:

```rust
mod common;

use mongodb::bson::doc;
use yggdrasil_db::TenantSlug;

#[tokio::test]
async fn documents_in_one_tenant_are_invisible_from_another() {
    let mongo = common::start().await;
    let tenant_a = mongo.ctx.tenant(&TenantSlug::parse("tenant-a").unwrap());
    let tenant_b = mongo.ctx.tenant(&TenantSlug::parse("tenant-b").unwrap());

    tenant_a
        .collection::<mongodb::bson::Document>("secrets")
        .insert_one(doc! { "value": "solo-di-a" })
        .await
        .unwrap();

    let leaked = tenant_b
        .collection::<mongodb::bson::Document>("secrets")
        .find_one(doc! {})
        .await
        .unwrap();

    assert!(
        leaked.is_none(),
        "un documento inserito in tenant-a è visibile da tenant-b: tenant leak"
    );

    let visible_in_a = tenant_a
        .collection::<mongodb::bson::Document>("secrets")
        .find_one(doc! {})
        .await
        .unwrap();
    assert!(visible_in_a.is_some());
}
```

- [x] **Step 2: Esegui il test, verifica il fallimento**

Run: `cargo test -p yggdrasil-db --test tenant_isolation`
Expected: FAIL a questo punto solo se manca `mod common;`/dipendenze — in realtà `MongoContext::tenant` esiste già da Task 3, quindi questo test dovrebbe compilare subito. Esegui comunque il comando per generare una baseline: se fallisce per un motivo diverso dalla connessione Docker, indagalo prima di proseguire (non dovrebbe accadere, dato che riusa solo API già implementate).

- [x] **Step 3: (nessuna implementazione nuova richiesta)**

Questo task non aggiunge codice di libreria: verifica solo, con un test dedicato e leggibile, una proprietà già garantita dal design di `MongoContext::tenant` (database Mongo fisicamente separati per tenant).

- [x] **Step 4: Esegui il test, verifica il successo**

Run: `cargo test -p yggdrasil-db --test tenant_isolation`
Expected: PASS (1 test).

- [x] **Step 5: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-db/tests/tenant_isolation.rs
git commit -m "test(yggdrasil-db): aggiungi test dedicato isolamento tenant

Co-Authored-By: Claude Sonnet 5 <noreply@anthropic.com>"
```

---

### Task 8: Rifinitura API pubblica e verifica finale workspace

**Files:**
- Modify: `crates/yggdrasil-db/src/lib.rs`

**Interfaces:**
- Consumes: tutto quanto prodotto nei Task 1-7.
- Produces: nessuna nuova interfaccia — solo documentazione e verifica finale.

- [x] **Step 1: Aggiungi doc comment a livello di crate**

Sostituisci l'intero contenuto di `crates/yggdrasil-db/src/lib.rs` con:

```rust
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
mod slug;
mod tenant;

pub use context::MongoContext;
pub use error::DbError;
pub use migration::{apply_pending, rollback_to, MigrationSet, MigrationStep};
pub use slug::TenantSlug;
pub use tenant::{get_tenant, list_active_tenants, provision_tenant, TenantDocument, TenantStatus};
```

- [x] **Step 2: Esegui l'intera suite del crate**

Run: `cargo test -p yggdrasil-db`
Expected: PASS — tutti i test di Task 1-7 (unit + integrazione).

- [x] **Step 3: Verifica formattazione e lint**

Run: `cargo fmt -p yggdrasil-db --check`
Expected: nessun output (già formattato). Se fallisce, esegui `cargo fmt -p yggdrasil-db` e rivedi il diff prima di committare.

Run: `cargo clippy -p yggdrasil-db --all-targets -- -D warnings`
Expected: nessun warning/errore.

- [x] **Step 4: Verifica l'intero workspace**

Run: `cargo build --workspace`
Expected: successo (gli altri crate stub non sono affetti da questo lavoro).

Run: `cargo fmt --check`
Expected: nessun output.

- [x] **Step 5: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-db/src/lib.rs
git commit -m "docs(yggdrasil-db): doc comment a livello di crate

Co-Authored-By: Claude Sonnet 5 <noreply@anthropic.com>"
```

- [x] **Step 6: Aggiorna il tracciamento di progresso**

Modifica `docs/progress/STATE.md`: sposta la "PROSSIMA AZIONE CONCRETA" al prossimo pezzo di Fase 0 (RBAC `yggdrasil-acl`, che dipende da questo crate — vedi spec §"Fuori scope"). Aggiungi una riga a `docs/progress/JOURNAL.md` che riassume il completamento di `yggdrasil-db` (data odierna, numero di task completati, riferimento a questo file di piano). Poi:

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: yggdrasil-db completato, aggiorna tracciamento progresso

Co-Authored-By: Claude Sonnet 5 <noreply@anthropic.com>"
```
