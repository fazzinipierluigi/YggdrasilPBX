# Tenant Resolution Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Resolve an incoming HTTP request to a specific tenant (and its dedicated MongoDB database) from a path segment, with a deterministic default tenant when the segment is absent, wired into `yggdrasil-server`'s router.

**Architecture:** A new `default_tenant` query in `yggdrasil-db` (deterministic "first created active tenant"), a new `tenant` module in `yggdrasil-server` holding a `TenantResolutionError`, a `TenantContext` request extension, an Axum middleware that resolves it from an optional `{tenant}` path parameter, and a `mount_with_tenant_prefix` helper that mounts one route tree at both `/{tenant}/...` and `/...`.

**Tech Stack:** `mongodb` 3.9.1 (real driver, `FindOne::sort` builder), `axum` 0.8.9 (`middleware::from_fn_with_state`, `Path<HashMap<String, String>>`), `thiserror`, `testcontainers-modules` (feature `mongo`, real MongoDB in tests — same harness pattern already used by `yggdrasil-db`/`yggdrasil-acl`).

**Spec:** `docs/superpowers/specs/2026-09-26-tenant-resolution-design.md`

## Global Constraints

- Rust edition 2024, Linux-only — no macOS/Windows conditional code.
- Zero `unwrap()`/`panic!()`/`.expect()` in library code (`crates/yggdrasil-db/src/`, `crates/yggdrasil-server/src/`) — test code under `tests/` may use them freely.
- No in-memory caching of tenant resolution — every request queries MongoDB directly (explicit YAGNI decision in the spec).
- No commit in this plan may contain a `Co-Authored-By` line or any reference to Claude/Anthropic, in any form — permanent project rule.
- This plan does not touch user authentication, does not wire `yggdrasil-acl`'s `Authorized` extractor to anything, does not start `yggdrasil-asterisk-supervisor`, and adds no real application route beyond the existing `/healthz` placeholder — all deferred to separate future pieces.
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` (real MongoDB via `testcontainers-modules`, Docker required for the tenant-resolution tests — same requirement `yggdrasil-db`/`yggdrasil-acl` already have) must all be green before any task is marked complete.

## Review Focus

- **A path segment that looks like a tenant slug syntactically but was never provisioned** (typo, or a tenant deleted after a link was shared) — must return 404, not silently fall through to the default tenant or panic on `Option::unwrap()`. Pinned in Task 4.
- **Two tenants racing to be "first created"** (created in the same test run, ordering must be driven by `created_at`, not insertion order or `_id` string comparison) — pinned in Task 1 with two fixtures whose `created_at` values are deliberately far enough apart to remove any millisecond-precision ambiguity.
- **A tenant that exists but was provisioned and never finished** (`TenantStatus::Provisioning`, e.g. a crashed `provision_tenant` call) hitting a real route — must be rejected the same way as `Suspended` (403), not treated as `Active` by an incomplete `match`. Pinned in Task 4.
- **A brand-new installation with zero tenants at all** requesting the un-prefixed root routes — `default_tenant` returns `Ok(None)`, which must produce a clear 503, not a 500 from an unwrapped `None` or a 404 that looks like a routing bug. Pinned in Task 4.
- **The same route registered twice** (once under `/{tenant}`, once at the root) responding identically to equivalent requests — a naive implementation could accidentally alter behavior for one of the two mount points (e.g. a middleware applied to only one). Pinned in Task 5 with a single test that hits both paths and compares.

---

### Task 1: `default_tenant` in `yggdrasil-db`

**Files:**
- Modify: `crates/yggdrasil-db/src/tenant.rs`
- Modify: `crates/yggdrasil-db/src/lib.rs`
- Test: `crates/yggdrasil-db/tests/tenant_registry.rs`

**Interfaces:**
- Consumes: `MongoContext::control()`, `TenantDocument`, `TenantStatus` (all already in this crate).
- Produces: `pub async fn default_tenant(ctx: &MongoContext) -> Result<Option<TenantDocument>, DbError>`. Consumed by Task 4.

- [x] **Step 1: Write the failing tests**

Append to `crates/yggdrasil-db/tests/tenant_registry.rs` (the file already has `mod common;` and the imports below at its top — only add the two new imports and the two test functions, do not duplicate the existing `mod common;`/import lines):

```rust
use std::time::{Duration, SystemTime};
use yggdrasil_db::default_tenant;
```

```rust
#[tokio::test]
async fn default_tenant_returns_none_when_no_active_tenant_exists() {
    let mongo = common::start().await;

    let result = default_tenant(&mongo.ctx).await.unwrap();

    assert!(result.is_none());
}

#[tokio::test]
async fn default_tenant_returns_the_oldest_active_tenant() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    let older = DateTime::from_system_time(SystemTime::now() - Duration::from_secs(120));
    let newer = DateTime::from_system_time(SystemTime::now());

    coll.insert_one(TenantDocument {
        slug: "newer-tenant".to_string(),
        display_name: "Newer Tenant".to_string(),
        status: TenantStatus::Active,
        created_at: newer,
    })
    .await
    .unwrap();
    coll.insert_one(TenantDocument {
        slug: "older-tenant".to_string(),
        display_name: "Older Tenant".to_string(),
        status: TenantStatus::Active,
        created_at: older,
    })
    .await
    .unwrap();

    let result = default_tenant(&mongo.ctx).await.unwrap().unwrap();

    assert_eq!(result.slug, "older-tenant");
}

#[tokio::test]
async fn default_tenant_ignores_non_active_tenants() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");

    coll.insert_one(TenantDocument {
        slug: "suspended-tenant".to_string(),
        display_name: "Suspended Tenant".to_string(),
        status: TenantStatus::Suspended,
        created_at: DateTime::from_system_time(SystemTime::now() - Duration::from_secs(120)),
    })
    .await
    .unwrap();
    coll.insert_one(TenantDocument {
        slug: "active-tenant".to_string(),
        display_name: "Active Tenant".to_string(),
        status: TenantStatus::Active,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();

    let result = default_tenant(&mongo.ctx).await.unwrap().unwrap();

    assert_eq!(result.slug, "active-tenant");
}
```

- [x] **Step 2: Run the tests, verify they fail**

Run: `cargo test -p yggdrasil-db --test tenant_registry default_tenant`
Expected: FAIL (compile error) — `default_tenant` does not exist yet.

- [x] **Step 3: Implement `default_tenant`**

Append to `crates/yggdrasil-db/src/tenant.rs` (after the existing `list_active_tenants` function):

```rust
pub async fn default_tenant(ctx: &MongoContext) -> Result<Option<TenantDocument>, DbError> {
    let coll = ctx.control().collection::<TenantDocument>("tenants");
    Ok(coll
        .find_one(doc! { "status": "active" })
        .sort(doc! { "created_at": 1 })
        .await?)
}
```

- [x] **Step 4: Re-export from `lib.rs`**

In `crates/yggdrasil-db/src/lib.rs`, change:

```rust
pub use tenant::{TenantDocument, TenantStatus, get_tenant, list_active_tenants, provision_tenant};
```

to:

```rust
pub use tenant::{
    TenantDocument, TenantStatus, default_tenant, get_tenant, list_active_tenants,
    provision_tenant,
};
```

- [x] **Step 5: Run the tests, verify they pass**

Run: `cargo test -p yggdrasil-db --test tenant_registry`
Expected: PASS (all tests in the file, including the 3 new ones).

- [x] **Step 6: Verify fmt/clippy**

Run: `cargo fmt -p yggdrasil-db -- --check && cargo clippy -p yggdrasil-db --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-db/src/tenant.rs crates/yggdrasil-db/src/lib.rs crates/yggdrasil-db/tests/tenant_registry.rs
git commit -m "feat(yggdrasil-db): aggiungi default_tenant (tenant attivo creato per primo)"
```

---

### Task 2: `yggdrasil-server` — wiring delle dipendenze e harness di test Mongo

**Files:**
- Modify: `crates/yggdrasil-server/Cargo.toml`
- Create: `crates/yggdrasil-server/tests/common/mod.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::MongoContext` (già dipendenza dichiarata ma non ancora usata in questo crate).
- Produces: `crates::common::{TestMongo, start}` per i test dei Task 4-5 (stessa forma esatta dell'harness già in uso in `yggdrasil-db`/`yggdrasil-acl` — non un design nuovo).

`yggdrasil-db` è già elencata in `[dependencies]` di questo crate (aggiunta scaffolding di un piano precedente, mai referenziata nel codice) — resta lì, ora viene davvero usata. Manca `mongodb` come dipendenza diretta (serve per il tipo `mongodb::Database` nella firma di `TenantContext`, Task 4) e `testcontainers-modules` come dev-dependency (per i test con Mongo reale).

- [x] **Step 1: Aggiungi le dipendenze mancanti**

In `crates/yggdrasil-server/Cargo.toml`, aggiungi in `[dependencies]` (dopo la riga `thiserror = { workspace = true }`):

```toml
mongodb = { workspace = true }
```

Aggiungi in `[dev-dependencies]` (dopo la riga `tempfile = { workspace = true }`):

```toml
testcontainers-modules = { version = "0.15.0", features = ["mongo"] }
```

(versione nuda locale, non centralizzata in `[workspace.dependencies]` — stessa scelta già fatta da `yggdrasil-db`/`yggdrasil-acl` per questa stessa dipendenza, per coerenza non la si cambia qui).

- [x] **Step 2: Crea l'harness di test condiviso**

Crea `crates/yggdrasil-server/tests/common/mod.rs` (identico, riga per riga, all'harness già esistente in `crates/yggdrasil-db/tests/common/mod.rs` — stesso pattern, nessuna reinvenzione):

```rust
use testcontainers_modules::{
    mongo::Mongo,
    testcontainers::{ContainerAsync, runners::AsyncRunner},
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

- [x] **Step 3: Verifica che il workspace compili ancora**

Run: `cargo build --workspace`
Expected: successo (nessun test da eseguire ancora in questo task — l'harness non è referenziato da nessun file `tests/*.rs` di livello superiore finché un test non fa `mod common;`, quindi Cargo non lo compila come proprio target di test finché non serve).

Run: `cargo fmt -p yggdrasil-server -- --check && cargo clippy -p yggdrasil-server --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 4: Commit**

```bash
git add crates/yggdrasil-server/Cargo.toml crates/yggdrasil-server/tests/common/mod.rs Cargo.lock
git commit -m "chore(yggdrasil-server): aggiungi mongodb e harness di test Mongo per la risoluzione tenant"
```

---

### Task 3: `TenantResolutionError`

**Files:**
- Create: `crates/yggdrasil-server/src/tenant.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`
- Test: incluso in `crates/yggdrasil-server/src/tenant.rs` (`#[cfg(test)] mod tests`, nessun Mongo reale necessario per questo task).

**Interfaces:**
- Consumes: `yggdrasil_db::{DbError, TenantStatus}`.
- Produces: `pub enum TenantResolutionError { NotFound, NotActive(TenantStatus), NoDefaultTenant, Db(#[from] DbError) }`, che implementa `axum::response::IntoResponse`. Consumato da Task 4.

- [x] **Step 1: Scrivi i test**

Crea `crates/yggdrasil-server/src/tenant.rs`:

```rust
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use thiserror::Error;
use yggdrasil_db::{DbError, TenantStatus};

#[derive(Debug, Error)]
pub enum TenantResolutionError {
    #[error("tenant non trovato")]
    NotFound,

    #[error("tenant non attivo (stato: {0:?})")]
    NotActive(TenantStatus),

    #[error("nessun tenant di default disponibile (nessun tenant attivo nel sistema)")]
    NoDefaultTenant,

    #[error("errore database: {0}")]
    Db(#[from] DbError),
}

impl IntoResponse for TenantResolutionError {
    fn into_response(self) -> Response {
        let status = match &self {
            TenantResolutionError::NotFound => StatusCode::NOT_FOUND,
            TenantResolutionError::NotActive(_) => StatusCode::FORBIDDEN,
            TenantResolutionError::NoDefaultTenant => StatusCode::SERVICE_UNAVAILABLE,
            TenantResolutionError::Db(_) => {
                eprintln!("errore di risoluzione tenant: {self}");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        status.into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_found_maps_to_404() {
        let response = TenantResolutionError::NotFound.into_response();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn not_active_maps_to_403() {
        let response = TenantResolutionError::NotActive(TenantStatus::Suspended).into_response();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn no_default_tenant_maps_to_503() {
        let response = TenantResolutionError::NoDefaultTenant.into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}
```

Nota: il corpo della risposta di errore è deliberatamente vuoto/generico (solo lo status code) — nessun dettaglio interno esposto nel body, coerente con la spec. Il messaggio reale va solo su stderr per la variante `Db`, in attesa di un layer di logging (`tracing`) non ancora presente nel workspace.

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-server tenant::tests`
Expected: FAIL — il modulo `tenant` non è ancora dichiarato in `lib.rs`.

- [x] **Step 3: Dichiara il modulo in `lib.rs`**

In `crates/yggdrasil-server/src/lib.rs`, aggiungi `mod tenant;` accanto agli altri `mod` esistenti (in ordine alfabetico: dopo `mod serve;`, prima di `mod tls;`), e aggiungi il re-export:

```rust
pub use tenant::TenantResolutionError;
```

(gli altri simboli di `tenant.rs` — `TenantContext`, la funzione middleware, `mount_with_tenant_prefix` — vengono aggiunti e riesportati dai Task 4-5, non qui.)

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-server tenant::tests`
Expected: PASS (3 test).

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-server -- --check && cargo clippy -p yggdrasil-server --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-server/src/tenant.rs crates/yggdrasil-server/src/lib.rs
git commit -m "feat(yggdrasil-server): aggiungi TenantResolutionError"
```

---

### Task 4: `TenantContext` e il middleware di risoluzione

**Files:**
- Modify: `crates/yggdrasil-server/src/tenant.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`
- Test: `crates/yggdrasil-server/tests/tenant_resolution.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::{MongoContext, TenantSlug, TenantStatus, get_tenant, default_tenant}` (Task 1), `TenantResolutionError` (Task 3).
- Produces: `pub struct TenantContext { pub slug: TenantSlug, pub db: mongodb::Database }`, `pub struct AppState { pub mongo: std::sync::Arc<MongoContext> }` (il primo stato condiviso di questo crate — `Arc` perché `MongoContext` non deriva `Clone`, verificato sul sorgente reale di `yggdrasil-db`: contiene solo un `mongodb::Client` senza `#[derive(Clone)]` sul wrapper; `Arc<MongoContext>` è il pattern standard Axum per stato condiviso non banalmente clonabile, e deref-a automaticamente a `&MongoContext` per ogni chiamata di metodo), `pub async fn resolve_tenant(state: axum::extract::State<AppState>, request: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response`. Consumato da Task 5.

`Path<HashMap<String, String>>` è infallibile nella pratica per questo uso: una route senza il capture group `tenant` produce semplicemente una mappa vuota (deserializzare zero coppie chiave-valore in una `HashMap<String,String>` non fallisce mai), non un `PathRejection`. Il tipo di rifiuto dell'extractor esiste solo per capture presenti-ma-malformate, caso che non si verifica qui.

- [x] **Step 1: Scrivi i test**

Crea `crates/yggdrasil-server/tests/tenant_resolution.rs`:

```rust
mod common;

use axum::extract::State;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use mongodb::bson::DateTime;
use std::time::{Duration, SystemTime};
use tower::ServiceExt;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::{resolve_tenant, AppState, TenantContext};

async fn echo_tenant_slug(axum::extract::Extension(ctx): axum::extract::Extension<TenantContext>) -> impl IntoResponse {
    ctx.slug.as_str().to_string()
}

fn test_router(state: AppState) -> Router {
    Router::new()
        .route("/{tenant}/whoami", get(echo_tenant_slug))
        .route("/whoami", get(echo_tenant_slug))
        .layer(middleware::from_fn_with_state(state.clone(), resolve_tenant))
        .with_state(state)
}

async fn send(router: Router, uri: &str) -> axum::http::Response<axum::body::Body> {
    let request = axum::http::Request::builder()
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap();
    router.oneshot(request).await.unwrap()
}

#[tokio::test]
async fn resolves_tenant_from_path_segment() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    coll.insert_one(TenantDocument {
        slug: "acme".to_string(),
        display_name: "Acme".to_string(),
        status: TenantStatus::Active,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
    let state = AppState { mongo: std::sync::Arc::new(mongo.ctx) };
    let router = test_router(state);

    let response = send(router, "/acme/whoami").await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(body, "acme".as_bytes());
}

#[tokio::test]
async fn resolves_default_tenant_when_path_segment_absent() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    coll.insert_one(TenantDocument {
        slug: "only-tenant".to_string(),
        display_name: "Only Tenant".to_string(),
        status: TenantStatus::Active,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
    let state = AppState { mongo: std::sync::Arc::new(mongo.ctx) };
    let router = test_router(state);

    let response = send(router, "/whoami").await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(body, "only-tenant".as_bytes());
}

#[tokio::test]
async fn unknown_tenant_slug_returns_404() {
    let mongo = common::start().await;
    let state = AppState { mongo: std::sync::Arc::new(mongo.ctx) };
    let router = test_router(state);

    let response = send(router, "/nonexistent/whoami").await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn suspended_tenant_returns_403() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    coll.insert_one(TenantDocument {
        slug: "suspended".to_string(),
        display_name: "Suspended Co".to_string(),
        status: TenantStatus::Suspended,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
    let state = AppState { mongo: std::sync::Arc::new(mongo.ctx) };
    let router = test_router(state);

    let response = send(router, "/suspended/whoami").await;

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn provisioning_tenant_returns_403() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    coll.insert_one(TenantDocument {
        slug: "mid-setup".to_string(),
        display_name: "Mid Setup Co".to_string(),
        status: TenantStatus::Provisioning,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
    let state = AppState { mongo: std::sync::Arc::new(mongo.ctx) };
    let router = test_router(state);

    let response = send(router, "/mid-setup/whoami").await;

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn no_active_tenants_at_all_returns_503_on_root_request() {
    let mongo = common::start().await;
    let state = AppState { mongo: std::sync::Arc::new(mongo.ctx) };
    let router = test_router(state);

    let response = send(router, "/whoami").await;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}
```

- [x] **Step 2: Aggiungi `tower` come dev-dependency**

`tower` serve al metodo `.oneshot()` usato nei test per inviare una singola richiesta a un `Router` senza aprire un vero socket TCP.

```bash
cargo add tower --package yggdrasil-server --dev
```

- [x] **Step 3: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-server --test tenant_resolution`
Expected: FAIL — `resolve_tenant`/`AppState`/`TenantContext` non esistono ancora.

- [x] **Step 4: Implementa `TenantContext`, `AppState`, `resolve_tenant`**

Aggiungi in coda a `crates/yggdrasil-server/src/tenant.rs` (dopo il blocco `#[cfg(test)] mod tests` esistente, che resta invariato):

```rust
use axum::extract::{Path, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use std::collections::HashMap;
use yggdrasil_db::{MongoContext, TenantSlug, TenantStatus as DbTenantStatus, default_tenant, get_tenant};

#[derive(Clone)]
pub struct AppState {
    pub mongo: std::sync::Arc<MongoContext>,
}

#[derive(Clone)]
pub struct TenantContext {
    pub slug: TenantSlug,
    pub db: mongodb::Database,
}

pub async fn resolve_tenant(
    State(state): State<AppState>,
    Path(params): Path<HashMap<String, String>>,
    mut request: Request,
    next: Next,
) -> Result<Response, TenantResolutionError> {
    let tenant_context = match params.get("tenant") {
        Some(raw_slug) => {
            let slug = TenantSlug::parse(raw_slug).map_err(|_| TenantResolutionError::NotFound)?;
            let document = get_tenant(&state.mongo, &slug)
                .await?
                .ok_or(TenantResolutionError::NotFound)?;
            if document.status != DbTenantStatus::Active {
                return Err(TenantResolutionError::NotActive(document.status));
            }
            let db = state.mongo.tenant(&slug);
            TenantContext { slug, db }
        }
        None => {
            let document = default_tenant(&state.mongo)
                .await?
                .ok_or(TenantResolutionError::NoDefaultTenant)?;
            let slug = TenantSlug::parse(&document.slug).map_err(TenantResolutionError::Db)?;
            let db = state.mongo.tenant(&slug);
            TenantContext { slug, db }
        }
    };

    request.extensions_mut().insert(tenant_context);
    Ok(next.run(request).await)
}
```

Nota sulla riga `TenantSlug::parse(&document.slug).map_err(TenantResolutionError::Db)`: uno slug già salvato in Mongo da `default_tenant`/`get_tenant` è per costruzione già stato validato da `TenantSlug::parse` al momento del provisioning — questo secondo parse non dovrebbe mai fallire in pratica, ma il tipo di ritorno di `TenantSlug::parse` è comunque un `Result`, quindi va gestito esplicitamente invece di un `unwrap()` (vincolo globale del piano). Se `TenantSlug::parse` non restituisce un `DbError` compatibile con `map_err`, verifica la firma reale di `DbError` esportata da `yggdrasil-db` e adatta la conversione di conseguenza — non forzare un tipo che non corrisponde.

- [x] **Step 5: Aggiorna `lib.rs`**

Sostituisci la riga `pub use tenant::TenantResolutionError;` con:

```rust
pub use tenant::{AppState, TenantContext, TenantResolutionError, resolve_tenant};
```

- [x] **Step 6: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-server --test tenant_resolution`
Expected: PASS (6 test).

- [x] **Step 7: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-server -- --check && cargo clippy -p yggdrasil-server --all-targets -- -D warnings`
Expected: clean.

- [x] **Step 8: Commit**

```bash
git add crates/yggdrasil-server/src/tenant.rs crates/yggdrasil-server/src/lib.rs crates/yggdrasil-server/tests/tenant_resolution.rs crates/yggdrasil-server/Cargo.toml Cargo.lock
git commit -m "feat(yggdrasil-server): aggiungi TenantContext, AppState, resolve_tenant"
```

---

### Task 5: `mount_with_tenant_prefix`, wiring in `main.rs`, verifica finale

**Files:**
- Modify: `crates/yggdrasil-server/src/tenant.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`
- Modify: `crates/yggdrasil-server/src/main.rs`
- Test: `crates/yggdrasil-server/tests/tenant_resolution.rs`
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: tutto quanto prodotto nei Task 1-4.
- Produces: `pub fn mount_with_tenant_prefix(routes: axum::Router<AppState>) -> axum::Router<AppState>`.

- [x] **Step 1: Scrivi il test**

Aggiungi in coda a `crates/yggdrasil-server/tests/tenant_resolution.rs` (dopo l'ultimo test esistente):

```rust
use yggdrasil_server::mount_with_tenant_prefix;

#[tokio::test]
async fn same_routes_respond_both_prefixed_and_at_root() {
    let mongo = common::start().await;
    let coll = mongo.ctx.control().collection::<TenantDocument>("tenants");
    coll.insert_one(TenantDocument {
        slug: "acme".to_string(),
        display_name: "Acme".to_string(),
        status: TenantStatus::Active,
        created_at: DateTime::now(),
    })
    .await
    .unwrap();
    let state = AppState { mongo: std::sync::Arc::new(mongo.ctx) };
    let routes = Router::new().route("/whoami", get(echo_tenant_slug));
    let router = mount_with_tenant_prefix(routes)
        .layer(middleware::from_fn_with_state(state.clone(), resolve_tenant))
        .with_state(state);

    let prefixed = send(router.clone(), "/acme/whoami").await;
    assert_eq!(prefixed.status(), StatusCode::OK);
    let prefixed_body = axum::body::to_bytes(prefixed.into_body(), usize::MAX).await.unwrap();
    assert_eq!(prefixed_body, "acme".as_bytes());

    let root = send(router, "/whoami").await;
    assert_eq!(root.status(), StatusCode::OK);
    let root_body = axum::body::to_bytes(root.into_body(), usize::MAX).await.unwrap();
    assert_eq!(root_body, "acme".as_bytes());
}
```

Aggiungi anche l'import `use yggdrasil_server::resolve_tenant;` in cima al file se non già presente dal Task 4 (verifica prima di duplicarlo).

- [x] **Step 2: Esegui il test, verifica il fallimento**

Run: `cargo test -p yggdrasil-server --test tenant_resolution same_routes_respond_both_prefixed_and_at_root`
Expected: FAIL — `mount_with_tenant_prefix` non esiste ancora.

- [x] **Step 3: Implementa `mount_with_tenant_prefix`**

Aggiungi in coda a `crates/yggdrasil-server/src/tenant.rs`:

```rust
use axum::Router;

pub fn mount_with_tenant_prefix(routes: Router<AppState>) -> Router<AppState> {
    Router::new()
        .nest("/{tenant}", routes.clone())
        .merge(routes)
}
```

Aggiorna `crates/yggdrasil-server/src/lib.rs`, sostituendo la riga `pub use tenant::{...}` con:

```rust
pub use tenant::{
    AppState, TenantContext, TenantResolutionError, mount_with_tenant_prefix, resolve_tenant,
};
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-server --test tenant_resolution`
Expected: PASS (7 test).

- [x] **Step 5: Aggiorna `main.rs`**

In `crates/yggdrasil-server/src/main.rs`, la funzione `placeholder_app()` va sostituita per costruire davvero l'`AppState` e montare la risoluzione tenant sopra la rotta `/healthz` esistente. Sostituisci il corpo della funzione `main` che oggi chiama `placeholder_app()` e poi `run(config, ..., shutdown)`:

Codice attuale (da leggere per contesto esatto, il piano precedente lo ha scritto così):
```rust
fn placeholder_app() -> Router {
    Router::new().route("/healthz", get(|| async { "ok" }))
}
```

Sostituiscilo con:

```rust
fn placeholder_app(state: yggdrasil_server::AppState) -> Router {
    let routes = Router::new().route("/healthz", get(|| async { "ok" }));
    yggdrasil_server::mount_with_tenant_prefix(routes)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            yggdrasil_server::resolve_tenant,
        ))
        .with_state(state)
}
```

Nella funzione `main`, prima della chiamata a `placeholder_app()`, connetti a MongoDB e costruisci lo stato. L'URI di connessione va letta da una variabile d'ambiente `MONGODB_URI` (nessuna sezione `[mongo]` nel `config.toml` esistente — fuori scope estendere lo schema di configurazione in questo piano, una variabile d'ambiente è sufficiente per questo pezzo e non richiede di toccare `config.rs`), con fallback a `mongodb://localhost:27017/` se assente:

```rust
let mongo_uri = std::env::var("MONGODB_URI").unwrap_or_else(|_| "mongodb://localhost:27017/".to_string());
let mongo = match yggdrasil_db::MongoContext::connect(&mongo_uri).await {
    Ok(mongo) => mongo,
    Err(error) => {
        eprintln!("errore di connessione MongoDB ({mongo_uri}): {error}");
        std::process::exit(1);
    }
};
let state = yggdrasil_server::AppState { mongo: std::sync::Arc::new(mongo) };
```

Poi sostituisci la chiamata `placeholder_app()` con `placeholder_app(state)`. Nessun `unwrap()`/`expect()` — stesso stile di gestione errori già in uso nel resto di `main.rs` (vincolo globale del piano, `main.rs` non è esente).

- [x] **Step 6: Verifica l'intero crate e il workspace**

Run: `cargo build --workspace`
Expected: successo.

Run: `cargo test -p yggdrasil-server`
Expected: PASS. Conta il totale reale (atteso: 8 config + 3 tls + 1 redirect + 2 proxy + 4 serve + 3 tenant unit + 7 tenant_resolution = 28), copia il numero reale osservato, non questo calcolo, nell'aggiornamento di STATE.md/JOURNAL.md.

Run: `cargo fmt --check` (intero workspace) `&& cargo clippy --workspace --all-targets -- -D warnings`
Expected: clean.

Run: `cargo test --workspace -- --test-threads=1`
Expected: successo — deve includere anche i 3 nuovi test di `yggdrasil-db` (Task 1) e i 119 test preesistenti. Copia il numero reale.

- [x] **Step 7: Aggiorna il tracciamento di progresso**

Leggi per intero `docs/progress/STATE.md` e `docs/progress/JOURNAL.md` prima di modificarli, per capire stile e struttura esistenti (non inventare un formato diverso, non sovrascrivere le voci precedenti).

In `STATE.md`: aggiungi una voce "Completato" per questo pezzo (risoluzione tenant da path), coi conteggi di test reali osservati allo Step 6, e sposta "PROSSIMA AZIONE CONCRETA" ai due pezzi rimasti esplicitamente deferred: autenticazione utente + wiring RBAC, e aggancio lifecycle di `yggdrasil-asterisk-supervisor`.

In `JOURNAL.md`: aggiungi una voce (data odierna) che riassume cosa è stato costruito (query `default_tenant` deterministica, `TenantResolutionError`/`TenantContext`/`resolve_tenant`/`mount_with_tenant_prefix`, wiring in `main.rs` con `MONGODB_URI`), i conteggi di test reali, e la nota esplicita sui due pezzi deferred (autenticazione/RBAC, lifecycle Asterisk) — non lasciarli impliciti.

```bash
git add crates/yggdrasil-server/src/tenant.rs crates/yggdrasil-server/src/lib.rs crates/yggdrasil-server/src/main.rs crates/yggdrasil-server/tests/tenant_resolution.rs docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "feat(yggdrasil-server): monta la risoluzione tenant su main.rs, aggiorna tracciamento progresso"
```

## Self-Review Notes

**Spec coverage:** ogni sezione della spec ha un task — nuova funzione `yggdrasil-db` (Task 1), wiring dipendenze/harness (Task 2), tipo di errore (Task 3), `TenantContext`/middleware (Task 4), doppio montaggio delle rotte + wiring reale in `main.rs` (Task 5). Nessuna cache in memoria implementata, come richiesto esplicitamente dalla spec (YAGNI).

**Coerenza dei tipi:** `TenantContext { slug: TenantSlug, db: mongodb::Database }` definito nel Task 4 è lo stesso tipo usato identico nei test del Task 5; `AppState { mongo: std::sync::Arc<MongoContext> }` idem (corretto durante la stesura di questo piano: `MongoContext` non deriva `Clone`, verificato sul sorgente reale — vedi nota nel Task 4); `TenantResolutionError` (Task 3) è lo stesso tipo a cui il Task 4 aggiunge i rami che lo costruiscono, mai ridefinito altrove.

**Review Focus:** tutti e cinque i punti sono coperti — slug sconosciuto/404 (Task 4), ordinamento deterministico dei tenant per data (Task 1), stato `Provisioning` rifiutato allo stesso modo di `Suspended` (Task 4), zero tenant attivi → 503 (Task 4), stesse rotte doppiamente montate verificate identiche (Task 5).
