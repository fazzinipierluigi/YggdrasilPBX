# Extensions, Trunks, Queues Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Entità di dominio Extension/Trunk/Queue (tenant-scoped, CRUD protetto da RBAC già esistente) con generazione dinamica della configurazione Asterisk (`pjsip.conf`/`extensions.conf`/`queues.conf`) e riavvio del processo Asterisk ad ogni modifica, per soddisfare il criterio di uscita di Fase 0 ("sistema in grado di effettuare una chiamata").

**Architecture:** Nuovo crate `yggdrasil-telephony` (oggi vuoto) possiede i tre modelli, il loro CRUD Mongo, e `generate_config` (itera tutti i tenant, scrive la configurazione Asterisk qualificata per tenant). `yggdrasil-server` espone le rotte HTTP (protette da `Authorized`/`EffectiveRoles` già esistenti in `yggdrasil-acl`, mai modificato) e orchestra rigenerazione+riavvio dopo ogni scrittura. `yggdrasil-asterisk-supervisor` guadagna un canale di reload esplicito (senza backoff, distinto dal restart-su-crash già testato) e perde la responsabilità di generare `pjsip.conf` (spostata in `yggdrasil-telephony`) e di auto-generare la configurazione bootstrap al proprio avvio (spostata in `main.rs`).

**Tech Stack:** Rust 2024, axum 0.8.9 (`route_layer`/`merge` per il wiring RBAC per-rotta), mongodb 3.9.1, tokio::sync::Notify per il segnale di reload, rand 0.8 per le password SIP generate.

**Spec:** `docs/superpowers/specs/2026-09-27-telephony-domain-entities-design.md`

## Global Constraints

- `cargo test --workspace`, `cargo fmt --check`, `cargo clippy --workspace -- -D warnings` devono restare verdi ad ogni commit.
- Zero `unwrap()`/`expect()`/`panic!()` in qualunque `src/` di libreria o binario (incluso `main.rs`). Permesso solo nei fixture di test sotto `tests/`/`src/bin/` (già documentato) e nei `#[cfg(test)] mod tests` inline.
- Messaggi di errore utente-visibili in italiano, stesso stile delle crate esistenti.
- Isolamento multi-tenant su Asterisk: ogni sezione PJSIP/dialplan/coda generata è qualificata con `{tenant_slug}-{identificatore}`; ogni context dialplan è `tenant-{slug}`. Nessun vincolo di unicità globale sui numeri imposto all'operatore.
- Nessuna migration/indice aggiuntivo per le nuove entità: l'unicità nel tenant è già garantita da `_id` (indice primario Mongo).
- `PUT` sostituisce interamente i campi mutabili (semantica REST standard); per `Extension`, `sip_password` NON è nel body di `PUT` (resta quella generata alla creazione).
- Ogni rotta protetta dichiara `inventory::submit! { PermissionDeclaration { ... } }` (convenzione già stabilita nel progetto), anche se `import_permissions` non viene invocato da nessun task di questo piano (fuori scope, deciso in spec).
- Reload = riavvio completo del processo Asterisk supervisionato, senza backoff (il backoff resta riservato ai crash reali).

## Review Focus

- Due sezioni PJSIP con lo stesso identificatore qualificato in tenant diversi che collidono per errore di formattazione della stringa (es. slug con trattino che rompe il parsing `{slug}-{numero}`) — test con due tenant che hanno entrambi un'Extension "100" nello stesso giro di `generate_config`, verificando che compaiano DUE sezioni distinte non sovrapposte.
- Un numero di Extension/Trunk/Queue duplicato nello stesso tenant (secondo POST con lo stesso identificatore) — deve fallire con 409, non creare un secondo documento né andare in panic sull'indice primario Mongo — pinnato dal Task 1/2/3.
- Una richiesta CRUD con permesso insufficiente (es. ruolo con solo `Lettura` su `Extensions` che prova un `POST`) — deve ricevere 403, non 500 né passare silenziosamente — pinnato dal Task 10/11/12.
- Il riavvio di Asterisk innescato da una scrittura CRUD non deve mai bypassare il backoff sui crash REALI successivi (un crash che avviene subito dopo un reload volontario deve comunque rispettare il backoff configurato, non essere trattato anch'esso come reload) — pinnato dal Task 6.
- `generate_config` chiamata con zero tenant attivi (piattaforma appena bootstrapped, nessuna Extension da nessuna parte) non deve fallire né scrivere file corrotti — deve produrre file vuoti/validi — pinnato dal Task 4.

---

## Task 1: `yggdrasil-telephony` — scaffold, errori, modello `Extension`

**Files:**
- Modify: `/home/gigi/Scrivania/Projects/YggdrasilPBX/Cargo.toml` (nessuna nuova dipendenza workspace: `rand` già presente; aggiungi solo il crate stesso se non già membro — verificalo, dovrebbe già esserci da Fase 0 scaffolding)
- Modify: `crates/yggdrasil-telephony/Cargo.toml`
- Create: `crates/yggdrasil-telephony/src/error.rs`
- Create: `crates/yggdrasil-telephony/src/extension.rs`
- Modify: `crates/yggdrasil-telephony/src/lib.rs`
- Create: `crates/yggdrasil-telephony/tests/common/mod.rs`
- Create: `crates/yggdrasil-telephony/tests/extension.rs`

**Interfaces:**
- Consumes: nulla (primo task del crate applicativo).
- Produces: `yggdrasil_telephony::TelephonyError`, `yggdrasil_telephony::extension::{Extension, EXTENSIONS_COLLECTION, create_extension, find_extension, list_extensions, update_extension, delete_extension}`.

- [x] **Step 1: Verifica l'appartenenza al workspace e aggiungi le dipendenze del crate**

Verifica che `"crates/yggdrasil-telephony"` sia già in `members` nel `Cargo.toml` radice (dovrebbe esserlo, il crate esiste già vuoto). `crates/yggdrasil-telephony/Cargo.toml`:

```toml
[package]
name = "yggdrasil-telephony"
version = "0.1.0"
edition.workspace = true
license.workspace = true
publish.workspace = true

[dependencies]
yggdrasil-db = { workspace = true }
mongodb = { workspace = true }
serde = { workspace = true }
thiserror = { workspace = true }
futures = { workspace = true }
rand = { workspace = true }
base64 = "0.23.1"

[dev-dependencies]
testcontainers-modules = { version = "0.15.0", features = ["mongo"] }
tokio = { version = "1.53.1", features = ["macros", "rt-multi-thread"] }
tempfile = { workspace = true }
```

- [x] **Step 2: Scrivi `TelephonyError`**

`crates/yggdrasil-telephony/src/error.rs`:

```rust
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TelephonyError {
    #[error("esiste già un'entità con questo identificatore")]
    AlreadyExists,

    #[error("errore database: {0}")]
    Db(#[from] mongodb::error::Error),

    #[error("errore migrazione/tenant: {0}")]
    Migration(#[from] yggdrasil_db::DbError),

    #[error("errore di I/O: {0}")]
    Io(#[from] std::io::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn already_exists_has_fixed_message() {
        assert_eq!(
            TelephonyError::AlreadyExists.to_string(),
            "esiste già un'entità con questo identificatore"
        );
    }
}
```

- [x] **Step 3: Helper di test con Mongo reale**

`crates/yggdrasil-telephony/tests/common/mod.rs` (identico al pattern già usato in `yggdrasil-auth`/`yggdrasil-acl`):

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

- [x] **Step 4: Test fallimentare per `Extension`**

`crates/yggdrasil-telephony/tests/extension.rs`:

```rust
mod common;

use yggdrasil_telephony::extension::{create_extension, delete_extension, find_extension, list_extensions, update_extension};
use yggdrasil_db::TenantSlug;

#[tokio::test]
async fn create_then_find_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let created = create_extension(&db, "100", "Reception").await.unwrap();

    let found = find_extension(&db, "100").await.unwrap().expect("deve esistere");
    assert_eq!(found.number, "100");
    assert_eq!(found.display_name, "Reception");
    assert_eq!(found.sip_username, "100");
    assert_eq!(found.sip_password, created.sip_password);
    assert!(!found.sip_password.is_empty());
}

#[tokio::test]
async fn create_with_duplicate_number_fails() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Reception").await.unwrap();
    let second = create_extension(&db, "100", "Altro").await;

    assert!(matches!(second, Err(yggdrasil_telephony::TelephonyError::AlreadyExists)));
}

#[tokio::test]
async fn list_returns_all_extensions_in_tenant() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Uno").await.unwrap();
    create_extension(&db, "101", "Due").await.unwrap();

    let all = list_extensions(&db).await.unwrap();
    assert_eq!(all.len(), 2);
}

#[tokio::test]
async fn update_changes_display_name_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Vecchio").await.unwrap();
    let updated = update_extension(&db, "100", "Nuovo").await.unwrap();

    assert!(updated);
    let found = find_extension(&db, "100").await.unwrap().unwrap();
    assert_eq!(found.display_name, "Nuovo");
}

#[tokio::test]
async fn update_unknown_number_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let updated = update_extension(&db, "999", "Nuovo").await.unwrap();

    assert!(!updated);
}

#[tokio::test]
async fn delete_removes_extension_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_extension(&db, "100", "Uno").await.unwrap();
    let deleted = delete_extension(&db, "100").await.unwrap();

    assert!(deleted);
    assert!(find_extension(&db, "100").await.unwrap().is_none());
}

#[tokio::test]
async fn delete_unknown_number_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let deleted = delete_extension(&db, "999").await.unwrap();

    assert!(!deleted);
}
```

- [x] **Step 5: Verifica che fallisca**

Run: `cargo test -p yggdrasil-telephony --test extension 2>&1 | tail -30`
Expected: FAIL — il modulo `extension` non esiste ancora.

- [x] **Step 6: Implementa `extension.rs`**

`crates/yggdrasil-telephony/src/extension.rs`:

```rust
use crate::error::TelephonyError;
use base64::Engine;
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use rand::RngCore;
use serde::{Deserialize, Serialize};

pub const EXTENSIONS_COLLECTION: &str = "extensions";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Extension {
    #[serde(rename = "_id")]
    pub number: String,
    pub display_name: String,
    pub sip_username: String,
    pub sip_password: String,
    pub created_at: DateTime,
}

fn generate_sip_password() -> String {
    let mut bytes = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn is_duplicate_key_error(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write_error))
            if write_error.code == 11000
    )
}

pub async fn create_extension(
    db: &Database,
    number: &str,
    display_name: &str,
) -> Result<Extension, TelephonyError> {
    let extension = Extension {
        number: number.to_string(),
        display_name: display_name.to_string(),
        sip_username: number.to_string(),
        sip_password: generate_sip_password(),
        created_at: DateTime::now(),
    };
    db.collection::<Extension>(EXTENSIONS_COLLECTION)
        .insert_one(extension.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                TelephonyError::AlreadyExists
            } else {
                TelephonyError::Db(error)
            }
        })?;
    Ok(extension)
}

pub async fn find_extension(db: &Database, number: &str) -> Result<Option<Extension>, TelephonyError> {
    Ok(db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .find_one(doc! { "_id": number })
        .await?)
}

pub async fn list_extensions(db: &Database) -> Result<Vec<Extension>, TelephonyError> {
    let mut cursor = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .find(doc! {})
        .await?;
    let mut result = Vec::new();
    while let Some(extension) = cursor.try_next().await? {
        result.push(extension);
    }
    Ok(result)
}

pub async fn update_extension(
    db: &Database,
    number: &str,
    display_name: &str,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": { "display_name": display_name } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

pub async fn delete_extension(db: &Database, number: &str) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Extension>(EXTENSIONS_COLLECTION)
        .delete_one(doc! { "_id": number })
        .await?;
    Ok(result.deleted_count > 0)
}
```

- [x] **Step 7: Crea `lib.rs`**

`crates/yggdrasil-telephony/src/lib.rs` (sostituisce interamente il commento placeholder attuale):

```rust
//! Entità di dominio Extensions/Trunks/Queues (minimo per il criterio di
//! uscita di Fase 0: "systemctl start yggdrasil produce un sistema in
//! grado di effettuare una chiamata"). Le feature complete (hot-desking,
//! provisioning telefoni, ACD avanzato, motore di routing) sono `[F2]`,
//! fuori scope qui. Vedi
//! `docs/superpowers/specs/2026-09-27-telephony-domain-entities-design.md`.

mod error;
pub mod extension;

pub use error::TelephonyError;
```

- [x] **Step 8: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-telephony 2>&1 | tail -30`
Expected: PASS su tutti i test.

- [x] **Step 9: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-telephony && cargo clippy -p yggdrasil-telephony -- -D warnings`
Expected: puliti.

- [x] **Step 10: Commit**

```bash
git add Cargo.toml crates/yggdrasil-telephony
git commit -m "feat(yggdrasil-telephony): scaffold crate, TelephonyError, modello Extension"
```

---

## Task 2: `yggdrasil-telephony` — modello `Trunk`

**Files:**
- Create: `crates/yggdrasil-telephony/src/trunk.rs`
- Create: `crates/yggdrasil-telephony/tests/trunk.rs`
- Modify: `crates/yggdrasil-telephony/src/lib.rs`

**Interfaces:**
- Consumes: `TelephonyError` (Task 1).
- Produces: `yggdrasil_telephony::trunk::{Trunk, TRUNKS_COLLECTION, create_trunk, find_trunk, list_trunks, update_trunk, delete_trunk}`.

- [x] **Step 1: Test fallimentare**

`crates/yggdrasil-telephony/tests/trunk.rs`:

```rust
mod common;

use yggdrasil_telephony::trunk::{create_trunk, delete_trunk, find_trunk, list_trunks, update_trunk};
use yggdrasil_db::TenantSlug;

#[tokio::test]
async fn create_then_find_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Provider Uno", "sip.provider.test", 5060, "user1", "secret1")
        .await
        .unwrap();

    let found = find_trunk(&db, "provider1").await.unwrap().expect("deve esistere");
    assert_eq!(found.host, "sip.provider.test");
    assert_eq!(found.port, 5060);
    assert_eq!(found.username, "user1");
    assert_eq!(found.password, "secret1");
}

#[tokio::test]
async fn create_with_duplicate_name_fails() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Uno", "host", 5060, "u", "p").await.unwrap();
    let second = create_trunk(&db, "provider1", "Due", "host2", 5060, "u2", "p2").await;

    assert!(matches!(second, Err(yggdrasil_telephony::TelephonyError::AlreadyExists)));
}

#[tokio::test]
async fn list_returns_all_trunks_in_tenant() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Uno", "host1", 5060, "u1", "p1").await.unwrap();
    create_trunk(&db, "provider2", "Due", "host2", 5060, "u2", "p2").await.unwrap();

    assert_eq!(list_trunks(&db).await.unwrap().len(), 2);
}

#[tokio::test]
async fn update_replaces_mutable_fields_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Vecchio", "host-vecchio", 5060, "u", "p").await.unwrap();
    let updated = update_trunk(&db, "provider1", "Nuovo", "host-nuovo", 5061, "u2", "p2")
        .await
        .unwrap();

    assert!(updated);
    let found = find_trunk(&db, "provider1").await.unwrap().unwrap();
    assert_eq!(found.display_name, "Nuovo");
    assert_eq!(found.host, "host-nuovo");
    assert_eq!(found.port, 5061);
    assert_eq!(found.username, "u2");
    assert_eq!(found.password, "p2");
}

#[tokio::test]
async fn update_unknown_name_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let updated = update_trunk(&db, "assente", "X", "h", 5060, "u", "p").await.unwrap();

    assert!(!updated);
}

#[tokio::test]
async fn delete_removes_trunk_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_trunk(&db, "provider1", "Uno", "host", 5060, "u", "p").await.unwrap();
    assert!(delete_trunk(&db, "provider1").await.unwrap());
    assert!(find_trunk(&db, "provider1").await.unwrap().is_none());
}

#[tokio::test]
async fn delete_unknown_name_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    assert!(!delete_trunk(&db, "assente").await.unwrap());
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-telephony --test trunk 2>&1 | tail -30`
Expected: FAIL — il modulo `trunk` non esiste ancora.

- [x] **Step 3: Implementa `trunk.rs`**

`crates/yggdrasil-telephony/src/trunk.rs`:

```rust
use crate::error::TelephonyError;
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};

pub const TRUNKS_COLLECTION: &str = "trunks";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trunk {
    #[serde(rename = "_id")]
    pub name: String,
    pub display_name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub created_at: DateTime,
}

fn is_duplicate_key_error(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write_error))
            if write_error.code == 11000
    )
}

#[allow(clippy::too_many_arguments)]
pub async fn create_trunk(
    db: &Database,
    name: &str,
    display_name: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
) -> Result<Trunk, TelephonyError> {
    let trunk = Trunk {
        name: name.to_string(),
        display_name: display_name.to_string(),
        host: host.to_string(),
        port,
        username: username.to_string(),
        password: password.to_string(),
        created_at: DateTime::now(),
    };
    db.collection::<Trunk>(TRUNKS_COLLECTION)
        .insert_one(trunk.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                TelephonyError::AlreadyExists
            } else {
                TelephonyError::Db(error)
            }
        })?;
    Ok(trunk)
}

pub async fn find_trunk(db: &Database, name: &str) -> Result<Option<Trunk>, TelephonyError> {
    Ok(db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .find_one(doc! { "_id": name })
        .await?)
}

pub async fn list_trunks(db: &Database) -> Result<Vec<Trunk>, TelephonyError> {
    let mut cursor = db.collection::<Trunk>(TRUNKS_COLLECTION).find(doc! {}).await?;
    let mut result = Vec::new();
    while let Some(trunk) = cursor.try_next().await? {
        result.push(trunk);
    }
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
pub async fn update_trunk(
    db: &Database,
    name: &str,
    display_name: &str,
    host: &str,
    port: u16,
    username: &str,
    password: &str,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .update_one(
            doc! { "_id": name },
            doc! { "$set": {
                "display_name": display_name,
                "host": host,
                "port": port as i32,
                "username": username,
                "password": password,
            } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

pub async fn delete_trunk(db: &Database, name: &str) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Trunk>(TRUNKS_COLLECTION)
        .delete_one(doc! { "_id": name })
        .await?;
    Ok(result.deleted_count > 0)
}
```

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-telephony/src/lib.rs`, aggiungi `pub mod trunk;` sotto `pub mod extension;`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-telephony 2>&1 | tail -40`
Expected: PASS su tutto (Task 1-2 insieme).

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-telephony && cargo clippy -p yggdrasil-telephony -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-telephony
git commit -m "feat(yggdrasil-telephony): modello Trunk"
```

---

## Task 3: `yggdrasil-telephony` — modello `Queue`

**Files:**
- Create: `crates/yggdrasil-telephony/src/queue.rs`
- Create: `crates/yggdrasil-telephony/tests/queue.rs`
- Modify: `crates/yggdrasil-telephony/src/lib.rs`

**Interfaces:**
- Consumes: `TelephonyError` (Task 1).
- Produces: `yggdrasil_telephony::queue::{Queue, QueueStrategy, QUEUES_COLLECTION, create_queue, find_queue, list_queues, update_queue, delete_queue}`.

- [x] **Step 1: Test fallimentare**

`crates/yggdrasil-telephony/tests/queue.rs`:

```rust
mod common;

use yggdrasil_telephony::queue::{QueueStrategy, create_queue, delete_queue, find_queue, list_queues, update_queue};
use yggdrasil_db::TenantSlug;

#[tokio::test]
async fn create_then_find_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_queue(&db, "600", "Supporto", QueueStrategy::RingAll, vec!["100".to_string(), "101".to_string()])
        .await
        .unwrap();

    let found = find_queue(&db, "600").await.unwrap().expect("deve esistere");
    assert_eq!(found.display_name, "Supporto");
    assert!(matches!(found.strategy, QueueStrategy::RingAll));
    assert_eq!(found.members, vec!["100".to_string(), "101".to_string()]);
}

#[tokio::test]
async fn create_with_duplicate_number_fails() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_queue(&db, "600", "Uno", QueueStrategy::RingAll, vec![]).await.unwrap();
    let second = create_queue(&db, "600", "Due", QueueStrategy::Random, vec![]).await;

    assert!(matches!(second, Err(yggdrasil_telephony::TelephonyError::AlreadyExists)));
}

#[tokio::test]
async fn list_returns_all_queues_in_tenant() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_queue(&db, "600", "Uno", QueueStrategy::RingAll, vec![]).await.unwrap();
    create_queue(&db, "601", "Due", QueueStrategy::LeastRecent, vec![]).await.unwrap();

    assert_eq!(list_queues(&db).await.unwrap().len(), 2);
}

#[tokio::test]
async fn update_replaces_mutable_fields_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_queue(&db, "600", "Vecchio", QueueStrategy::RingAll, vec!["100".to_string()])
        .await
        .unwrap();
    let updated = update_queue(&db, "600", "Nuovo", QueueStrategy::Random, vec!["101".to_string(), "102".to_string()])
        .await
        .unwrap();

    assert!(updated);
    let found = find_queue(&db, "600").await.unwrap().unwrap();
    assert_eq!(found.display_name, "Nuovo");
    assert!(matches!(found.strategy, QueueStrategy::Random));
    assert_eq!(found.members, vec!["101".to_string(), "102".to_string()]);
}

#[tokio::test]
async fn update_unknown_number_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    let updated = update_queue(&db, "999", "X", QueueStrategy::RingAll, vec![]).await.unwrap();

    assert!(!updated);
}

#[tokio::test]
async fn delete_removes_queue_and_returns_true() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    create_queue(&db, "600", "Uno", QueueStrategy::RingAll, vec![]).await.unwrap();
    assert!(delete_queue(&db, "600").await.unwrap());
    assert!(find_queue(&db, "600").await.unwrap().is_none());
}

#[tokio::test]
async fn delete_unknown_number_returns_false() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    assert!(!delete_queue(&db, "999").await.unwrap());
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-telephony --test queue 2>&1 | tail -30`
Expected: FAIL — il modulo `queue` non esiste ancora.

- [x] **Step 3: Implementa `queue.rs`**

`crates/yggdrasil-telephony/src/queue.rs`:

```rust
use crate::error::TelephonyError;
use futures::stream::TryStreamExt;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};

pub const QUEUES_COLLECTION: &str = "queues";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueStrategy {
    RingAll,
    LeastRecent,
    Random,
}

impl QueueStrategy {
    pub fn as_asterisk_str(self) -> &'static str {
        match self {
            QueueStrategy::RingAll => "ringall",
            QueueStrategy::LeastRecent => "leastrecent",
            QueueStrategy::Random => "random",
        }
    }

    /// Rappresentazione testuale usata per lo storage Mongo, identica a
    /// quella che `#[serde(rename_all = "snake_case")]` produce/consuma —
    /// scritta a mano per evitare una (de)serializzazione fallibile
    /// dell'enum in un singolo campo `$set` di un `update_one` (mongodb::bson::to_bson
    /// ritorna un Result che andrebbe comunque propagato, questa via lo evita).
    pub fn as_storage_str(self) -> &'static str {
        match self {
            QueueStrategy::RingAll => "ring_all",
            QueueStrategy::LeastRecent => "least_recent",
            QueueStrategy::Random => "random",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Queue {
    #[serde(rename = "_id")]
    pub number: String,
    pub display_name: String,
    pub strategy: QueueStrategy,
    pub members: Vec<String>,
    pub created_at: DateTime,
}

fn is_duplicate_key_error(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write_error))
            if write_error.code == 11000
    )
}

pub async fn create_queue(
    db: &Database,
    number: &str,
    display_name: &str,
    strategy: QueueStrategy,
    members: Vec<String>,
) -> Result<Queue, TelephonyError> {
    let queue = Queue {
        number: number.to_string(),
        display_name: display_name.to_string(),
        strategy,
        members,
        created_at: DateTime::now(),
    };
    db.collection::<Queue>(QUEUES_COLLECTION)
        .insert_one(queue.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                TelephonyError::AlreadyExists
            } else {
                TelephonyError::Db(error)
            }
        })?;
    Ok(queue)
}

pub async fn find_queue(db: &Database, number: &str) -> Result<Option<Queue>, TelephonyError> {
    Ok(db
        .collection::<Queue>(QUEUES_COLLECTION)
        .find_one(doc! { "_id": number })
        .await?)
}

pub async fn list_queues(db: &Database) -> Result<Vec<Queue>, TelephonyError> {
    let mut cursor = db.collection::<Queue>(QUEUES_COLLECTION).find(doc! {}).await?;
    let mut result = Vec::new();
    while let Some(queue) = cursor.try_next().await? {
        result.push(queue);
    }
    Ok(result)
}

pub async fn update_queue(
    db: &Database,
    number: &str,
    display_name: &str,
    strategy: QueueStrategy,
    members: Vec<String>,
) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Queue>(QUEUES_COLLECTION)
        .update_one(
            doc! { "_id": number },
            doc! { "$set": {
                "display_name": display_name,
                "strategy": strategy.as_storage_str(),
                "members": members,
            } },
        )
        .await?;
    Ok(result.matched_count > 0)
}

pub async fn delete_queue(db: &Database, number: &str) -> Result<bool, TelephonyError> {
    let result = db
        .collection::<Queue>(QUEUES_COLLECTION)
        .delete_one(doc! { "_id": number })
        .await?;
    Ok(result.deleted_count > 0)
}
```

Nota: `as_storage_str()` scrive la stringa `$set` a mano invece di (de)serializzare l'enum tramite `mongodb::bson::to_bson` — evita deliberatamente una conversione fallibile aggiuntiva in un singolo campo di un `update_one`. La stringa DEVE restare byte-per-byte identica a quella che `#[serde(rename_all = "snake_case")]` produce in lettura (`ring_all`/`least_recent`/`random`), altrimenti `find_queue` non riuscirebbe più a deserializzare il documento aggiornato — verificato dal test `update_replaces_mutable_fields_and_returns_true` (Step 1), che rilegge il documento dopo l'update.

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-telephony/src/lib.rs`, aggiungi `pub mod queue;` sotto `pub mod trunk;`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-telephony 2>&1 | tail -50`
Expected: PASS su tutto (Task 1-3 insieme).

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-telephony && cargo clippy -p yggdrasil-telephony -- -D warnings`
Expected: puliti (risolvi qui l'eventuale aggiustamento del Step 3).

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-telephony
git commit -m "feat(yggdrasil-telephony): modello Queue"
```

---

## Task 4: `yggdrasil-telephony` — `generate_config`

**Files:**
- Create: `crates/yggdrasil-telephony/src/config_gen.rs`
- Create: `crates/yggdrasil-telephony/tests/config_gen.rs`
- Modify: `crates/yggdrasil-telephony/src/lib.rs`

**Interfaces:**
- Consumes: `Extension`/`Trunk`/`Queue` e le rispettive funzioni `list_*` (Task 1-3), `yggdrasil_db::{MongoContext, TenantSlug, list_active_tenants}` (esistenti, invariati).
- Produces: `yggdrasil_telephony::config_gen::generate_config(mongo: &MongoContext, config_dir: &Path) -> Result<(), TelephonyError>`.

- [x] **Step 1: Test fallimentare**

`crates/yggdrasil-telephony/tests/config_gen.rs`:

```rust
mod common;

use yggdrasil_telephony::config_gen::generate_config;
use yggdrasil_telephony::extension::create_extension;
use yggdrasil_telephony::queue::{QueueStrategy, create_queue};
use yggdrasil_telephony::trunk::create_trunk;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus, provision_tenant, MigrationSet};

const EMPTY_SET: MigrationSet = MigrationSet { owner: "config-gen-test", steps: &[] };

async fn make_active_tenant(mongo: &yggdrasil_db::MongoContext, slug: &str, display_name: &str) {
    provision_tenant(mongo, TenantSlug::parse(slug).unwrap(), display_name, &EMPTY_SET, &EMPTY_SET)
        .await
        .unwrap();
}

#[tokio::test]
async fn generate_config_with_no_tenants_writes_empty_valid_files() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    assert!(tmp.path().join("pjsip.conf").is_file());
    assert!(tmp.path().join("extensions.conf").is_file());
    assert!(tmp.path().join("queues.conf").is_file());
}

#[tokio::test]
async fn generate_config_writes_qualified_pjsip_sections_for_extension() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Reception").await.unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("context = tenant-acme"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("[tenant-acme]"));
    assert!(dialplan.contains("exten => 100,1,Dial(PJSIP/acme-100)"));
}

#[tokio::test]
async fn generate_config_isolates_same_extension_number_across_tenants() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    make_active_tenant(&mongo.ctx, "beta", "Beta").await;
    let acme_db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    let beta_db = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());
    create_extension(&acme_db, "100", "Acme 100").await.unwrap();
    create_extension(&beta_db, "100", "Beta 100").await.unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("[beta-100]"));
}

#[tokio::test]
async fn generate_config_writes_trunk_registration_sections() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_trunk(&db, "provider1", "Provider", "sip.provider.test", 5060, "user1", "secret1")
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-provider1]"));
    assert!(pjsip.contains("sip.provider.test"));
}

#[tokio::test]
async fn generate_config_writes_queue_section_and_dialplan_entry() {
    let mongo = common::start().await;
    make_active_tenant(&mongo.ctx, "acme", "Acme").await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());
    create_extension(&db, "100", "Uno").await.unwrap();
    create_queue(&db, "600", "Supporto", QueueStrategy::RingAll, vec!["100".to_string()])
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();

    generate_config(&mongo.ctx, tmp.path()).await.unwrap();

    let queues = std::fs::read_to_string(tmp.path().join("queues.conf")).unwrap();
    assert!(queues.contains("[acme-600]"));
    assert!(queues.contains("strategy = ringall"));
    assert!(queues.contains("member => PJSIP/acme-100"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("exten => 600,1,Queue(acme-600)"));
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-telephony --test config_gen 2>&1 | tail -40`
Expected: FAIL — il modulo `config_gen` non esiste ancora.

- [x] **Step 3: Implementa `config_gen.rs`**

`crates/yggdrasil-telephony/src/config_gen.rs`:

```rust
use crate::error::TelephonyError;
use crate::extension::list_extensions;
use crate::queue::list_queues;
use crate::trunk::list_trunks;
use std::path::Path;
use yggdrasil_db::{MongoContext, TenantSlug};

pub async fn generate_config(mongo: &MongoContext, config_dir: &Path) -> Result<(), TelephonyError> {
    let tenants = yggdrasil_db::list_active_tenants(mongo).await?;

    let mut pjsip = String::new();
    let mut dialplan = String::new();
    let mut queues_conf = String::new();

    for tenant in &tenants {
        let slug = TenantSlug::parse(&tenant.slug)?;
        let slug_str = slug.as_str();
        let db = mongo.tenant(&slug);

        dialplan.push_str(&format!("[tenant-{slug_str}]\n"));

        for extension in list_extensions(&db).await? {
            let qualified = format!("{slug_str}-{}", extension.number);
            pjsip.push_str(&format!(
                "[{qualified}]\n\
                 type = endpoint\n\
                 context = tenant-{slug_str}\n\
                 disallow = all\n\
                 allow = ulaw\n\
                 auth = {qualified}\n\
                 aors = {qualified}\n\n\
                 [{qualified}]\n\
                 type = auth\n\
                 auth_type = userpass\n\
                 username = {username}\n\
                 password = {password}\n\n\
                 [{qualified}]\n\
                 type = aor\n\
                 max_contacts = 1\n\n",
                username = extension.sip_username,
                password = extension.sip_password,
            ));
            dialplan.push_str(&format!(
                "exten => {number},1,Dial(PJSIP/{qualified})\n",
                number = extension.number,
            ));
        }

        for trunk in list_trunks(&db).await? {
            let qualified = format!("{slug_str}-{}", trunk.name);
            pjsip.push_str(&format!(
                "[{qualified}]\n\
                 type = registration\n\
                 outbound_auth = {qualified}\n\
                 server_uri = sip:{host}:{port}\n\
                 client_uri = sip:{username}@{host}:{port}\n\n\
                 [{qualified}]\n\
                 type = auth\n\
                 auth_type = userpass\n\
                 username = {username}\n\
                 password = {password}\n\n\
                 [{qualified}]\n\
                 type = aor\n\
                 contact = sip:{host}:{port}\n\n\
                 [{qualified}]\n\
                 type = endpoint\n\
                 context = tenant-{slug_str}\n\
                 disallow = all\n\
                 allow = ulaw\n\
                 aors = {qualified}\n\n",
                host = trunk.host,
                port = trunk.port,
                username = trunk.username,
                password = trunk.password,
            ));
        }

        for queue in list_queues(&db).await? {
            let qualified = format!("{slug_str}-{}", queue.number);
            let mut members = String::new();
            for member in &queue.members {
                members.push_str(&format!("member => PJSIP/{slug_str}-{member}\n"));
            }
            queues_conf.push_str(&format!(
                "[{qualified}]\nstrategy = {strategy}\n{members}\n",
                strategy = queue.strategy.as_asterisk_str(),
            ));
            dialplan.push_str(&format!(
                "exten => {number},1,Queue({qualified})\n",
                number = queue.number,
            ));
        }

        dialplan.push('\n');
    }

    std::fs::write(config_dir.join("pjsip.conf"), pjsip)?;
    std::fs::write(config_dir.join("extensions.conf"), dialplan)?;
    std::fs::write(config_dir.join("queues.conf"), queues_conf)?;
    Ok(())
}
```

Nota: `TenantSlug::parse` ritorna `Result<TenantSlug, yggdrasil_db::DbError>` — l'operatore `?` funziona qui perché `TelephonyError::Migration` ha `#[from] yggdrasil_db::DbError` (Task 1). `yggdrasil_db::list_active_tenants` ritorna `Result<_, DbError>`, stesso meccanismo.

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-telephony/src/lib.rs`, aggiungi `pub mod config_gen;` sotto `pub mod queue;`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-telephony 2>&1 | tail -60`
Expected: PASS su tutto (Task 1-4 insieme).

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-telephony && cargo clippy -p yggdrasil-telephony -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-telephony
git commit -m "feat(yggdrasil-telephony): generate_config (pjsip.conf/extensions.conf/queues.conf)"
```

---

## Task 5: `yggdrasil-asterisk-supervisor` — rimuovi `pjsip.conf` da `generate_minimal_config`

**Files:**
- Modify: `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs`

**Interfaces:**
- Consumes: nessuna nuova.
- Produces: `generate_minimal_config` invariata nella firma, non scrive più `pjsip.conf`.

- [x] **Step 1: Aggiorna il test esistente**

In `crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs`, nel test `writes_all_expected_files`, rimuovi la riga:

```rust
    assert!(config_dir.join("pjsip.conf").is_file());
```

(le altre tre asserzioni — `asterisk.conf`/`http.conf`/`ari.conf` — restano invariate).

- [x] **Step 2: Verifica che il test passi ancora (senza modificare il codice di produzione) e poi fallisca sul contenuto**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test asterisk_config 2>&1 | tail -20`
Expected: PASS ancora (il codice di produzione non è stato toccato, `pjsip.conf` viene ancora scritto ma non più verificato — questo è temporaneo, il prossimo step lo rimuove davvero).

- [x] **Step 3: Rimuovi la scrittura di `pjsip.conf` da `generate_minimal_config`**

In `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs`, rimuovi l'intero blocco:

```rust
    std::fs::write(
        config.config_dir.join("pjsip.conf"),
        "; Generato da yggdrasil-asterisk-supervisor — endpoint di test minimo,\n\
         ; sufficiente a dimostrare che Asterisk parte e risponde. La\n\
         ; configurazione da interni/trunk reali arriva con yggdrasil-telephony.\n\
         [transport-udp]\n\
         type = transport\n\
         protocol = udp\n\
         bind = 0.0.0.0\n\
         \n\
         [test-endpoint]\n\
         type = endpoint\n\
         context = default\n\
         disallow = all\n\
         allow = ulaw\n",
    )?;
```

(la funzione termina quindi con `Ok(())` subito dopo il blocco `ari.conf`/`set_permissions` che lo precede).

- [x] **Step 4: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-asterisk-supervisor 2>&1 | tail -40`
Expected: PASS su tutto (nessuna occorrenza di `pjsip.conf` più verificata).

- [x] **Step 5: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-asterisk-supervisor && cargo clippy -p yggdrasil-asterisk-supervisor -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-asterisk-supervisor
git commit -m "refactor(yggdrasil-asterisk-supervisor): generate_minimal_config non scrive più pjsip.conf (responsabilità di yggdrasil-telephony)"
```

---

## Task 6: `yggdrasil-asterisk-supervisor` — canale di reload, `supervisor::run()` non genera più la config

**Files:**
- Modify: `crates/yggdrasil-asterisk-supervisor/src/supervisor.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/src/lib.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs`

**Interfaces:**
- Consumes: nessuna nuova.
- Produces: `pub async fn run(config: SupervisorConfig, binary_override: Option<PathBuf>, shutdown: impl Future<Output = ()>, reload: std::sync::Arc<tokio::sync::Notify>) -> Result<(), SupervisorError>` (firma cambiata: nuovo quarto parametro, e non chiama più `generate_minimal_config` internamente).

- [x] **Step 1: Aggiorna i test esistenti per la nuova firma e per la generazione esterna della config**

In `crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs`, in ENTRAMBI i test (`run_starts_the_process_and_stops_on_shutdown`, `run_restarts_the_process_after_a_crash`):

1. Prima della chiamata a `run(...)`, aggiungi la generazione esplicita della config bootstrap (che prima avveniva dentro `run()`):
   ```rust
   yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();
   ```
   (verifica che `generate_minimal_config` sia già ri-esportata pubblicamente da `lib.rs` — lo è, usata già dai test di `asterisk_config.rs`).
2. Aggiorna ogni chiamata a `run(config, Some(binary), shutdown_future)` aggiungendo un quarto argomento:
   ```rust
   run(config, Some(binary), shutdown_future, std::sync::Arc::new(tokio::sync::Notify::new()))
   ```
   (un `Notify` mai notificato in questi due test — non stanno testando il reload, solo che la firma compili e il comportamento esistente resti invariato).

- [x] **Step 2: Scrivi il test fallimentare per il reload**

Aggiungi in coda a `crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs`:

```rust
#[tokio::test]
async fn reload_signal_restarts_immediately_without_backoff() {
    let tmp = tempfile::tempdir().unwrap();
    let port = free_port();
    let mut config = test_config(tmp.path().to_path_buf(), port);
    config.restart_backoff.initial_delay = Duration::from_secs(30); // deliberatamente alto:
    // se il reload rispettasse (per errore) il backoff, il test fallirebbe per timeout
    yggdrasil_asterisk_supervisor::generate_minimal_config(&config).unwrap();

    // SAFETY: vedi nota in cima al file — questo binario gira con --test-threads=1.
    unsafe {
        std::env::set_var("FAKE_ASTERISK_PORT", port.to_string());
        std::env::set_var("FAKE_ASTERISK_ARI_USER", &config.ari_username);
        std::env::set_var("FAKE_ASTERISK_ARI_PASS", &config.ari_password);
        std::env::remove_var("FAKE_ASTERISK_EXIT_AFTER_MS");
    }

    let (_shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let reload = std::sync::Arc::new(tokio::sync::Notify::new());
    let reload_for_run = reload.clone();
    let binary = fake_asterisk_path();

    let handle = tokio::spawn(async move {
        run(config, Some(binary), async move { let _ = shutdown_rx.await; }, reload_for_run).await
    });

    tokio::time::sleep(Duration::from_millis(300)).await;
    reload.notify_one();

    // Se il reload avesse (erroneamente) applicato il backoff di 30s configurato
    // sopra, questo timeout di 5s scadrebbe prima che il nuovo processo sia
    // di nuovo in salute — la sola sopravvivenza al timeout è già una prova
    // che il backoff non è stato applicato.
    tokio::time::sleep(Duration::from_secs(2)).await;

    let connect_result = tokio::time::timeout(
        Duration::from_millis(500),
        tokio::net::TcpStream::connect(("127.0.0.1", port)),
    )
    .await;
    assert!(
        connect_result.is_ok() && connect_result.unwrap().is_ok(),
        "il processo deve essere di nuovo in ascolto entro 2s dal reload, senza attendere il backoff di 30s"
    );

    handle.abort();
}
```

- [x] **Step 3: Verifica che fallisca**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test lifecycle 2>&1 | tail -40`
Expected: FAIL — `run` non accetta ancora un quarto parametro `reload`, errore di compilazione.

- [x] **Step 4: Modifica `supervisor::run()`**

In `crates/yggdrasil-asterisk-supervisor/src/supervisor.rs`, sostituisci la firma e il corpo:

```rust
pub async fn run(
    config: SupervisorConfig,
    binary_override: Option<PathBuf>,
    shutdown: impl std::future::Future<Output = ()>,
    reload: std::sync::Arc<tokio::sync::Notify>,
) -> Result<(), SupervisorError> {
    tokio::pin!(shutdown);

    // NOTA: generate_minimal_config NON viene più chiamata qui — è
    // responsabilità del chiamante (main.rs) generare la configurazione
    // (bootstrap + telefonia) PRIMA di invocare questa funzione. Vedi
    // Task 9 del piano.
    let binary = match binary_override {
        Some(path) => path,
        None => ensure_installed(&config).await?.join("asterisk"),
    };

    let mut backoff = config.restart_backoff.initial_delay;

    loop {
        let mut child = spawn_asterisk(&binary, &config)?;
        let ari = yggdrasil_ari::AriClient::new(
            format!("http://127.0.0.1:{}/ari", config.ari_port),
            config.ari_username.clone(),
            config.ari_password.clone(),
        );

        let mut consecutive_failures = 0u32;

        let should_backoff = loop {
            tokio::select! {
                _ = &mut shutdown => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    return Ok(());
                }
                _ = reload.notified() => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    break false;
                }
                _ = tokio::time::sleep(config.health_check_interval) => {
                    if child.try_wait()?.is_some() {
                        break true;
                    }
                    match ari.ping().await {
                        Ok(_) => {
                            consecutive_failures = 0;
                        }
                        Err(_) => {
                            consecutive_failures += 1;
                            if consecutive_failures >= config.max_consecutive_health_check_failures {
                                let _ = child.start_kill();
                                let _ = child.wait().await;
                                break true;
                            }
                        }
                    }
                }
            }
        };

        if should_backoff {
            tokio::time::sleep(backoff).await;
            backoff = next_delay(backoff, &config.restart_backoff);
        }
    }
}
```

Nota sulla variabile rinominata `should_restart` → `should_backoff`: prima significava "il processo va riavviato" (sempre vero se si esce dal loop interno senza `return`), ora distingue ESPLICITAMENTE se il riavvio deve anche attendere il backoff (`true`, crash reale o health-check fallito) oppure no (`false`, reload volontario). In entrambi i casi il loop esterno riparte comunque (nessun `return` fuori dal ramo shutdown) — solo l'attesa del backoff è condizionale. Preserva intatte le note di correzione già presenti nel file originale su dove viene dichiarato `backoff` (fuori dal loop esterno, per non azzerare l'escalation).

- [x] **Step 5: Verifica che `generate_minimal_config` sia già esportata pubblicamente**

Controlla `crates/yggdrasil-asterisk-supervisor/src/lib.rs`: se `generate_minimal_config` non è già in un `pub use`, aggiungilo (dovrebbe già esserlo, dato che i test di `asterisk_config.rs` la usano già come `yggdrasil_asterisk_supervisor::generate_minimal_config`).

- [x] **Step 6: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-asterisk-supervisor -- --test-threads=1 2>&1 | tail -60`
Expected: PASS su tutto, incluso il nuovo test di reload.

- [x] **Step 7: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-asterisk-supervisor && cargo clippy -p yggdrasil-asterisk-supervisor -- -D warnings`
Expected: puliti.

- [x] **Step 8: Commit**

```bash
git add crates/yggdrasil-asterisk-supervisor
git commit -m "feat(yggdrasil-asterisk-supervisor): canale di reload esplicito (restart senza backoff), run() non genera più la config"
```

---

## Task 7: `yggdrasil-server` — `run_with_asterisk` inoltra il canale di reload

**Files:**
- Modify: `crates/yggdrasil-server/src/lifecycle.rs`
- Modify: `crates/yggdrasil-server/tests/lifecycle.rs`

**Interfaces:**
- Consumes: nuova firma di `yggdrasil_asterisk_supervisor::run` (Task 6).
- Produces: `pub async fn run_with_asterisk(http_config: Config, app: Router, asterisk_config: SupervisorConfig, asterisk_binary_override: Option<PathBuf>, shutdown: impl Future<Output = ()> + Send + 'static, asterisk_reload: std::sync::Arc<tokio::sync::Notify>) -> Result<(), String>` (nuovo sesto parametro).

- [x] **Step 1: Aggiorna i test esistenti**

In `crates/yggdrasil-server/tests/lifecycle.rs`, in ENTRAMBI i test, prima della chiamata a `run_with_asterisk` aggiungi la generazione esplicita della config (come nel Task 6):

```rust
yggdrasil_asterisk_supervisor::generate_minimal_config(&asterisk_config).unwrap();
```

e aggiungi un sesto argomento ad ogni chiamata a `run_with_asterisk(...)`:

```rust
std::sync::Arc::new(tokio::sync::Notify::new())
```

(un `Notify` mai notificato — questi test non esercitano il reload, solo che tutto compili e il comportamento esistente resti invariato). Aggiungi `use yggdrasil_asterisk_supervisor::generate_minimal_config;` (o qualifica per intero) in testa al file se non già importato.

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-server --test lifecycle 2>&1 | tail -30`
Expected: FAIL — `run_with_asterisk` non accetta ancora un sesto parametro.

- [x] **Step 3: Modifica `run_with_asterisk`**

In `crates/yggdrasil-server/src/lifecycle.rs`, sostituisci la firma e la chiamata interna a `yggdrasil_asterisk_supervisor::run`:

```rust
pub async fn run_with_asterisk(
    http_config: Config,
    app: Router,
    asterisk_config: SupervisorConfig,
    asterisk_binary_override: Option<PathBuf>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
    asterisk_reload: std::sync::Arc<tokio::sync::Notify>,
) -> Result<(), String> {
    let cancel = CancellationToken::new();
    let cancel_for_task = cancel.clone();
    tokio::spawn(async move {
        shutdown.await;
        cancel_for_task.cancel();
    });

    let http_cancel = cancel.clone();
    let http_fut = async move {
        run(
            http_config,
            app,
            async move { http_cancel.cancelled().await },
        )
        .await
        .map_err(|error| format!("errore server HTTP: {error}"))
    };

    let asterisk_cancel = cancel.clone();
    let asterisk_fut = async move {
        yggdrasil_asterisk_supervisor::run(
            asterisk_config,
            asterisk_binary_override,
            async move { asterisk_cancel.cancelled().await },
            asterisk_reload,
        )
        .await
        .map_err(|error| format!("errore supervisore Asterisk: {error}"))
    };

    tokio::try_join!(http_fut, asterisk_fut)?;
    Ok(())
}
```

- [x] **Step 4: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-server --test lifecycle -- --test-threads=1 2>&1 | tail -40`
Expected: PASS.

- [x] **Step 5: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): run_with_asterisk inoltra il canale di reload al supervisore"
```

---

## Task 8: `yggdrasil-server` — `AppState` guadagna `asterisk_reload` e `asterisk_config_dir`

**Files:**
- Modify: `crates/yggdrasil-server/src/tenant.rs`
- Modify: `crates/yggdrasil-server/src/main.rs` (solo la costruzione di `AppState`, non il resto — arriva nel Task 9)
- Modify: TUTTE le costruzioni `AppState { ... }` nei test (elenco allo Step 1)

**Interfaces:**
- Consumes: nessuna.
- Produces: `AppState` con due nuovi campi: `pub asterisk_reload: std::sync::Arc<tokio::sync::Notify>`, `pub asterisk_config_dir: std::path::PathBuf`.

- [x] **Step 1: Conta le costruzioni esistenti**

Run: `grep -rn "AppState {" crates/yggdrasil-server/`
Expected: elenca ogni costruzione (dovrebbero essere ~37, verifica il numero esatto nel tuo checkout — la definizione dello struct in `tenant.rs` NON è una costruzione, non contarla). Usa questo elenco come checklist: OGNI riga tranne la definizione va aggiornata con i due nuovi campi.

- [x] **Step 2: Aggiungi i campi allo struct**

In `crates/yggdrasil-server/src/tenant.rs`:

```rust
#[derive(Clone)]
pub struct AppState {
    pub mongo: std::sync::Arc<MongoContext>,
    pub key: axum_extra::extract::cookie::Key,
    pub shutdown: tokio_util::sync::CancellationToken,
    pub asterisk_reload: std::sync::Arc<tokio::sync::Notify>,
    pub asterisk_config_dir: std::path::PathBuf,
}
```

(`impl FromRef<AppState> for Key` resta invariato, legge solo il campo `key`).

- [x] **Step 3: Aggiorna ogni costruzione nei test**

Per ognuna delle occorrenze elencate allo Step 1 (eccetto la definizione), aggiungi due righe:

```rust
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
```

Un valore "placeholder" va bene nei test che non esercitano la generazione di configurazione telefonia (la stragrande maggioranza) — solo il Task 13 (integration test) userà un valore reale (una tempdir dedicata).

- [x] **Step 4: Verifica che compili (non ci sono ancora test nuovi per questo task, solo un refactor strutturale)**

Run: `cargo build -p yggdrasil-server --tests 2>&1 | tail -60`
Expected: nessun errore di compilazione. Se manca una costruzione, il compilatore lo segnala con un errore "missing field" — usalo per trovare eventuali occorrenze sfuggite al grep dello Step 1.

- [x] **Step 5: Esegui l'intera suite del crate**

Run: `cargo test -p yggdrasil-server -- --test-threads=1 2>&1 | tail -80`
Expected: PASS su tutto, nessuna regressione.

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): AppState guadagna asterisk_reload e asterisk_config_dir"
```

---

## Task 9: `yggdrasil-server` — ristruttura `main.rs` (generazione config esterna, wiring del reload)

**Files:**
- Modify: `crates/yggdrasil-server/src/main.rs`

**Interfaces:**
- Consumes: `yggdrasil_asterisk_supervisor::generate_minimal_config` (esistente, invariata nella firma), `yggdrasil_telephony::config_gen::generate_config` (Task 4), nuova firma di `run_with_asterisk` (Task 7), `AppState` con i due nuovi campi (Task 8).
- Produces: nessuna nuova interfaccia pubblica — solo wiring nel binario.

- [x] **Step 1: Leggi `main.rs` nella sua forma attuale**

Il file è cambiato molto nei pezzi precedenti — leggilo per intero prima di modificarlo, non fidarti di frammenti visti altrove.

- [x] **Step 2: Aggiungi la dipendenza da `yggdrasil-telephony`**

In `crates/yggdrasil-server/Cargo.toml`, aggiungi `yggdrasil-telephony = { workspace = true }` sotto `yggdrasil-auth = { workspace = true }` (verifica che `yggdrasil-telephony` sia già in `[workspace.dependencies]` nel `Cargo.toml` radice — se non lo è ancora, aggiungi anche lì `yggdrasil-telephony = { path = "crates/yggdrasil-telephony" }`).

- [x] **Step 3: Costruisci il token di reload e passalo ad `AppState`**

Dopo la riga `let shutdown_token = tokio_util::sync::CancellationToken::new();`, aggiungi:

```rust
    let asterisk_reload = std::sync::Arc::new(tokio::sync::Notify::new());
```

Nella costruzione di `AppState`, aggiungi i due nuovi campi (usando `asterisk_config.config_dir.clone()` — vedi Step 4 per dove `asterisk_config` diventa disponibile PRIMA di questo punto, quindi lo spostamento della sua chiamata è necessario, vedi sotto):

```rust
    let state = yggdrasil_server::AppState {
        mongo: std::sync::Arc::new(mongo),
        key: session_key,
        shutdown: shutdown_token.clone(),
        asterisk_reload: asterisk_reload.clone(),
        asterisk_config_dir: asterisk_config.config_dir.clone(),
    };
```

Questo richiede che `asterisk_config` (oggi caricata DOPO il ramo `if !platform_bootstrapped { ... return; }`, righe attuali 143-149) venga caricata PRIMA della costruzione di `state` — ma solo nel ramo bootstrapped, dato che in setup mode Asterisk non viene mai avviato e `asterisk_config` non esiste ancora concettualmente. Risolvi così: sposta il caricamento di `asterisk_config` DENTRO il blocco `if platform_bootstrapped` (invertendo la condizione rispetto ad oggi, o semplicemente duplicando la struttura), PRIMA della costruzione di `state`, e usa un valore placeholder per `asterisk_config_dir` nel ramo NON bootstrapped (es. `PathBuf::new()`, mai letto in quel ramo dato che nessuna rotta di dominio è raggiungibile in setup mode). Riscrivi per intero il corpo di `main()` secondo questa struttura:

```rust
#[tokio::main]
async fn main() {
    let config_path = config_path_from_args();

    let config = match load_config(&config_path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!(
                "errore di configurazione ({}): {error}",
                config_path.display()
            );
            std::process::exit(1);
        }
    };

    let mongo_uri =
        std::env::var("MONGODB_URI").unwrap_or_else(|_| "mongodb://localhost:27017/".to_string());
    let mongo = match yggdrasil_db::MongoContext::connect(&mongo_uri).await {
        Ok(mongo) => mongo,
        Err(error) => {
            eprintln!("errore di connessione MongoDB ({mongo_uri}): {error}");
            std::process::exit(1);
        }
    };

    let platform_bootstrapped = match yggdrasil_auth::bootstrap::is_platform_bootstrapped(&mongo)
        .await
    {
        Ok(bootstrapped) => bootstrapped,
        Err(error) => {
            eprintln!("errore nella verifica dello stato di bootstrap della piattaforma: {error}");
            std::process::exit(1);
        }
    };

    let session_key = match std::env::var("YGGDRASIL_SESSION_KEY") {
        Ok(value) => {
            use base64::Engine;
            match base64::engine::general_purpose::STANDARD.decode(&value) {
                Ok(bytes) => match axum_extra::extract::cookie::Key::try_from(bytes.as_slice()) {
                    Ok(key) => key,
                    Err(_) => {
                        eprintln!(
                            "YGGDRASIL_SESSION_KEY non valida: deve decodificare in almeno 64 byte"
                        );
                        std::process::exit(1);
                    }
                },
                Err(error) => {
                    eprintln!("YGGDRASIL_SESSION_KEY non è base64 valido: {error}");
                    std::process::exit(1);
                }
            }
        }
        Err(_) => {
            eprintln!("variabile d'ambiente YGGDRASIL_SESSION_KEY mancante");
            std::process::exit(1);
        }
    };

    let shutdown_token = tokio_util::sync::CancellationToken::new();
    let asterisk_reload = std::sync::Arc::new(tokio::sync::Notify::new());

    if !platform_bootstrapped {
        let state = yggdrasil_server::AppState {
            mongo: std::sync::Arc::new(mongo),
            key: session_key,
            shutdown: shutdown_token.clone(),
            asterisk_reload: asterisk_reload.clone(),
            asterisk_config_dir: std::path::PathBuf::new(),
        };

        let setup_router = yggdrasil_server::setup::wizard_router(state.clone()).layer(
            axum::middleware::from_fn(yggdrasil_server::setup::setup_mode_redirect),
        );

        let ctrl_c_token = shutdown_token.clone();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            ctrl_c_token.cancel();
        });
        let shutdown = async move { shutdown_token.cancelled().await };
        if let Err(error) = yggdrasil_server::run(config, setup_router, shutdown).await {
            eprintln!("errore del servizio (setup mode): {error}");
            std::process::exit(1);
        }
        println!(
            "Setup completato. PRIMA di riavviare: aggiorna manualmente in MongoDB \
             (collezione platform_config, _id: asterisk) i campi download_url, public_keys \
             e version con valori reali — sono placeholder e il servizio non si avvierà \
             correttamente finché non li correggi. Poi riavvia il servizio per attivare \
             tutti i sottosistemi."
        );
        return;
    }

    let asterisk_config = match load_asterisk_config(&mongo.control()).await {
        Ok(config) => config,
        Err(error) => {
            eprintln!("errore di configurazione Asterisk: {error}");
            std::process::exit(1);
        }
    };

    let state = yggdrasil_server::AppState {
        mongo: std::sync::Arc::new(mongo),
        key: session_key,
        shutdown: shutdown_token.clone(),
        asterisk_reload: asterisk_reload.clone(),
        asterisk_config_dir: asterisk_config.config_dir.clone(),
    };

    if let Err(error) = yggdrasil_asterisk_supervisor::generate_minimal_config(&asterisk_config) {
        eprintln!("errore nella generazione della configurazione bootstrap Asterisk: {error}");
        std::process::exit(1);
    }
    if let Err(error) =
        yggdrasil_telephony::config_gen::generate_config(&state.mongo, &asterisk_config.config_dir)
            .await
    {
        eprintln!("errore nella generazione della configurazione telefonia: {error}");
        std::process::exit(1);
    }

    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    if let Err(error) = run_with_asterisk(
        config,
        placeholder_app(state),
        asterisk_config,
        None,
        shutdown,
        asterisk_reload,
    )
    .await
    {
        eprintln!("errore del servizio: {error}");
        std::process::exit(1);
    }
}
```

Nota: `mongo` viene mosso in `Arc::new(mongo)` due volte in due rami DIVERSI e mutuamente esclusivi (`if !platform_bootstrapped { ...; return; }` poi, sotto, il ramo bootstrapped) — questo compila perché il primo ramo termina con `return`, quindi il compilatore sa che `mongo` non è stato ancora mosso quando si raggiunge il secondo `Arc::new(mongo)`. `load_asterisk_config(&mongo.control())` usa `mongo` PRIMA che sia mosso (per riferimento), poi `Arc::new(mongo)` lo muove — stesso ordine già presente nel codice originale, invariato in questo punto specifico salvo lo spostamento a monte del blocco `if`.

- [x] **Step 4: Verifica la compilazione**

Run: `cargo build -p yggdrasil-server 2>&1 | tail -40`
Expected: nessun errore.

- [x] **Step 5: Esegui l'intera suite del crate**

Run: `cargo test -p yggdrasil-server -- --test-threads=1 2>&1 | tail -100`
Expected: PASS su tutto.

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy --workspace -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server Cargo.toml
git commit -m "feat(yggdrasil-server): main.rs genera config bootstrap+telefonia prima di avviare Asterisk, wiring del reload"
```

---

## Task 10: `yggdrasil-server` — rotte CRUD `Extensions`

**Files:**
- Create: `crates/yggdrasil-server/src/extensions.rs`
- Create: `crates/yggdrasil-server/tests/extensions.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`
- Modify: `crates/yggdrasil-server/Cargo.toml` (aggiungi `yggdrasil-acl = { workspace = true }` se non già presente — dovrebbe già esserci dal wiring RBAC del pezzo precedente, verificalo prima di aggiungere un duplicato)

**Interfaces:**
- Consumes: `yggdrasil_telephony::extension::{create_extension, find_extension, list_extensions, update_extension, delete_extension}` (Task 1), `yggdrasil_telephony::config_gen::generate_config` (Task 4), `yggdrasil_acl::{Authorized, RequiredPermission, Module, Level}` (esistenti, invariati), `AppState` con `asterisk_reload`/`asterisk_config_dir` (Task 8), `TenantContext` (esistente), `authenticate_tenant_user`/`resolve_tenant` (esistenti).
- Produces: `yggdrasil_server::extensions::router(state: AppState) -> Router`.

- [x] **Step 1: Test fallimentare**

`crates/yggdrasil-server/tests/extensions.rs`:

```rust
mod common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;
use yggdrasil_server::extensions::router;

async fn setup_tenant_with_user_role(
    state: &AppState,
    tenant_slug: &str,
    user_id: &str,
    module: Module,
    level: Level,
) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: tenant_slug.to_string(),
            display_name: tenant_slug.to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse(tenant_slug).unwrap();
    let tenant_db = state.mongo.tenant(&slug);
    tenant_db
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry { module, level }],
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, user_id, vec!["test-role".to_string()])
        .await
        .unwrap();
}

async fn login_session_cookie(state: &AppState, tenant_slug: &str, user_id: &str) -> String {
    let slug = TenantSlug::parse(tenant_slug).unwrap();
    let tenant_db = state.mongo.tenant(&slug);
    let session = yggdrasil_auth::session::create_session(
        &tenant_db,
        yggdrasil_auth::session::TENANT_SESSIONS_COLLECTION,
        user_id,
        std::time::Duration::from_secs(3600),
    )
    .await
    .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone())
        .add(axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            session.token,
        ));
    use axum::response::IntoResponse;
    let response = jar.into_response();
    response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn test_router(state: AppState) -> Router {
    router(state)
}

#[tokio::test]
async fn list_with_elenco_permission_returns_200() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Extensions, Level::Elenco).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn list_without_sufficient_permission_returns_403() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Extensions, Level::Nessuno).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn create_with_scrittura_permission_returns_201_and_triggers_config_regen() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: tmp.path().to_path_buf(),
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Extensions, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("number=100&display_name=Reception"))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);
    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
}

#[tokio::test]
async fn create_with_duplicate_number_returns_409() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: tmp.path().to_path_buf(),
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Extensions, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let body = "number=100&display_name=Reception";
    let first = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(body))
        .unwrap();
    assert_eq!(router.clone().oneshot(first).await.unwrap().status(), StatusCode::CREATED);

    let second = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(body))
        .unwrap();
    assert_eq!(router.oneshot(second).await.unwrap().status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn get_unknown_number_returns_404() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: std::env::temp_dir(),
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Extensions, Level::Lettura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/extensions/999")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_with_scrittura_permission_removes_extension() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: tmp.path().to_path_buf(),
    };
    setup_tenant_with_user_role(&state, "acme", "user-1", Module::Extensions, Level::Scrittura).await;
    let cookie = login_session_cookie(&state, "acme", "user-1").await;
    let router = test_router(state);

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("number=100&display_name=Reception"))
        .unwrap();
    router.clone().oneshot(create).await.unwrap();

    let delete = axum::http::Request::builder()
        .method("DELETE")
        .uri("/acme/extensions/100")
        .header(axum::http::header::COOKIE, cookie)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(delete).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-server --test extensions 2>&1 | tail -50`
Expected: FAIL — `yggdrasil_server::extensions` non esiste ancora.

- [x] **Step 3: Implementa `extensions.rs`**

`crates/yggdrasil-server/src/extensions.rs`:

```rust
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::extension::{create_extension, delete_extension, find_extension, list_extensions, update_extension};

inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Elenco, operation: "extensions.list", route: "GET /{tenant}/extensions" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Lettura, operation: "extensions.read", route: "GET /{tenant}/extensions/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.create", route: "POST /{tenant}/extensions" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.update", route: "PUT /{tenant}/extensions/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Extensions, level: Level::Scrittura, operation: "extensions.delete", route: "DELETE /{tenant}/extensions/{number}" }
}

#[derive(Debug, Serialize)]
struct ExtensionView {
    number: String,
    display_name: String,
    sip_username: String,
}

impl From<yggdrasil_telephony::extension::Extension> for ExtensionView {
    fn from(extension: yggdrasil_telephony::extension::Extension) -> Self {
        Self {
            number: extension.number,
            display_name: extension.display_name,
            sip_username: extension.sip_username,
        }
    }
}

async fn regenerate_and_reload(state: &AppState) -> Result<(), StatusCode> {
    if let Err(error) =
        yggdrasil_telephony::config_gen::generate_config(&state.mongo, &state.asterisk_config_dir).await
    {
        eprintln!("errore rigenerazione configurazione telefonia: {error}");
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    state.asterisk_reload.notify_one();
    Ok(())
}

async fn list_handler(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, StatusCode> {
    let extensions = list_extensions(&tenant_ctx.db).await.map_err(|error| {
        eprintln!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let views: Vec<ExtensionView> = extensions.into_iter().map(ExtensionView::from).collect();
    Ok(Json(views).into_response())
}

async fn get_handler(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(number): Path<String>,
) -> Result<Response, StatusCode> {
    let extension = find_extension(&tenant_ctx.db, &number)
        .await
        .map_err(|error| {
            eprintln!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(ExtensionView::from(extension)).into_response())
}

#[derive(Debug, Deserialize)]
struct CreateExtensionForm {
    number: String,
    display_name: String,
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<CreateExtensionForm>,
) -> Result<Response, StatusCode> {
    let extension = match create_extension(&tenant_ctx.db, &form.number, &form.display_name).await {
        Ok(extension) => extension,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists) => return Err(StatusCode::CONFLICT),
        Err(error) => {
            eprintln!("errore interno: {error}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    regenerate_and_reload(&state).await?;
    Ok((StatusCode::CREATED, Json(ExtensionView::from(extension))).into_response())
}

// Nota: `sip_username` non è indipendentemente modificabile via PUT — deriva
// sempre da `number` (l'identificatore immutabile della risorsa). L'unico
// campo mutabile diverso da `sip_password` (esclusa per decisione di spec) è
// `display_name`, quindi il body di PUT contiene solo quello.
#[derive(Debug, Deserialize)]
struct UpdateExtensionForm {
    display_name: String,
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(number): Path<String>,
    Form(form): Form<UpdateExtensionForm>,
) -> Result<Response, StatusCode> {
    let updated = update_extension(&tenant_ctx.db, &number, &form.display_name)
        .await
        .map_err(|error| {
            eprintln!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    if !updated {
        return Err(StatusCode::NOT_FOUND);
    }
    regenerate_and_reload(&state).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(number): Path<String>,
) -> Result<Response, StatusCode> {
    let deleted = delete_extension(&tenant_ctx.db, &number).await.map_err(|error| {
        eprintln!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    if !deleted {
        return Err(StatusCode::NOT_FOUND);
    }
    regenerate_and_reload(&state).await?;
    Ok(StatusCode::OK.into_response())
}

pub fn router(state: AppState) -> Router {
    let list = Router::new()
        .route("/extensions", get(list_handler))
        .route_layer(axum::Extension(RequiredPermission { module: Module::Extensions, level: Level::Elenco }));
    let read = Router::new()
        .route("/extensions/{number}", get(get_handler))
        .route_layer(axum::Extension(RequiredPermission { module: Module::Extensions, level: Level::Lettura }));
    let write = Router::new()
        .route(
            "/extensions",
            axum::routing::post(create_handler),
        )
        .route(
            "/extensions/{number}",
            axum::routing::put(update_handler).delete(delete_handler),
        )
        .route_layer(axum::Extension(RequiredPermission { module: Module::Extensions, level: Level::Scrittura }));

    let routes = list.merge(read).merge(write);
    crate::mount_with_tenant_prefix(routes)
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::auth::authenticate_tenant_user))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::resolve_tenant))
        .with_state(state)
}
```

Nota: `axum::extract::Extension` (per `Extension<TenantContext>` nei parametri handler) e `axum::Extension` (per `Extension(RequiredPermission {...})` nel wiring del router, usato come valore da passare al layer) sono lo STESSO tipo `axum::Extension<T>` — nel codice sopra il primo è usato come estrattore (posizione parametro), il secondo come `tower::Layer` tramite l'impl `Layer` di `Extension<T>` stesso (stesso pattern già verificato nei test di `yggdrasil-acl`). Non serve un import separato, `axum::Extension` funziona in entrambi i ruoli.

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-server/src/lib.rs`, aggiungi `pub mod extensions;` accanto agli altri `pub mod`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-server --test extensions -- --test-threads=1 2>&1 | tail -60`
Expected: PASS su tutti i test.

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server Cargo.toml
git commit -m "feat(yggdrasil-server): rotte CRUD Extensions con RBAC e rigenerazione config"
```

---

## Task 11: `yggdrasil-server` — rotte CRUD `Trunks`

**Files:**
- Create: `crates/yggdrasil-server/src/trunks.rs`
- Create: `crates/yggdrasil-server/tests/trunks.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_telephony::trunk::{create_trunk, find_trunk, list_trunks, update_trunk, delete_trunk}` (Task 2), stesso pattern RBAC/regen del Task 10.
- Produces: `yggdrasil_server::trunks::router(state: AppState) -> Router`.

- [x] **Step 1: Test fallimentare**

`crates/yggdrasil-server/tests/trunks.rs` — stessa struttura del Task 10 (`list_with_elenco_permission_returns_200`, `list_without_sufficient_permission_returns_403`, `create_with_scrittura_permission_returns_201_and_triggers_config_regen`, `create_with_duplicate_name_returns_409`, `get_unknown_name_returns_404`, `delete_with_scrittura_permission_removes_trunk`), adattata ai campi di `Trunk` (`name`/`display_name`/`host`/`port`/`username`/`password` invece di `number`/`display_name`) e con `Module::Trunks` al posto di `Module::Extensions`. Riusa `setup_tenant_with_user_role`/`login_session_cookie` (copiali identici da `tests/extensions.rs`, stesso file `tests/common/mod.rs` sottostante — se preferisci evitare la duplicazione, spostali in `tests/common/mod.rs` come funzioni condivise; entrambe le soluzioni sono accettabili, scegli quella più pulita nel momento in cui scrivi il codice).

Corpo del form di creazione: `"name=provider1&display_name=Provider&host=sip.provider.test&port=5060&username=user1&password=secret1"`. Verifica dopo la creazione che `pjsip.conf` contenga `[acme-provider1]`.

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-server --test trunks 2>&1 | tail -50`
Expected: FAIL — `yggdrasil_server::trunks` non esiste ancora.

- [x] **Step 3: Implementa `trunks.rs`**

Stessa struttura di `extensions.rs` (Task 10), adattata:

```rust
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::trunk::{create_trunk, delete_trunk, find_trunk, list_trunks, update_trunk};

inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Elenco, operation: "trunks.list", route: "GET /{tenant}/trunks" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Lettura, operation: "trunks.read", route: "GET /{tenant}/trunks/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.create", route: "POST /{tenant}/trunks" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.update", route: "PUT /{tenant}/trunks/{name}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Trunks, level: Level::Scrittura, operation: "trunks.delete", route: "DELETE /{tenant}/trunks/{name}" }
}

#[derive(Debug, Serialize)]
struct TrunkView {
    name: String,
    display_name: String,
    host: String,
    port: u16,
    username: String,
}

impl From<yggdrasil_telephony::trunk::Trunk> for TrunkView {
    fn from(trunk: yggdrasil_telephony::trunk::Trunk) -> Self {
        Self {
            name: trunk.name,
            display_name: trunk.display_name,
            host: trunk.host,
            port: trunk.port,
            username: trunk.username,
        }
    }
}

async fn regenerate_and_reload(state: &AppState) -> Result<(), StatusCode> {
    if let Err(error) =
        yggdrasil_telephony::config_gen::generate_config(&state.mongo, &state.asterisk_config_dir).await
    {
        eprintln!("errore rigenerazione configurazione telefonia: {error}");
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    state.asterisk_reload.notify_one();
    Ok(())
}

async fn list_handler(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, StatusCode> {
    let trunks = list_trunks(&tenant_ctx.db).await.map_err(|error| {
        eprintln!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let views: Vec<TrunkView> = trunks.into_iter().map(TrunkView::from).collect();
    Ok(Json(views).into_response())
}

async fn get_handler(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(name): Path<String>,
) -> Result<Response, StatusCode> {
    let trunk = find_trunk(&tenant_ctx.db, &name)
        .await
        .map_err(|error| {
            eprintln!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(TrunkView::from(trunk)).into_response())
}

#[derive(Debug, Deserialize)]
struct TrunkForm {
    name: String,
    display_name: String,
    host: String,
    port: u16,
    username: String,
    password: String,
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<TrunkForm>,
) -> Result<Response, StatusCode> {
    let trunk = match create_trunk(
        &tenant_ctx.db,
        &form.name,
        &form.display_name,
        &form.host,
        form.port,
        &form.username,
        &form.password,
    )
    .await
    {
        Ok(trunk) => trunk,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists) => return Err(StatusCode::CONFLICT),
        Err(error) => {
            eprintln!("errore interno: {error}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    regenerate_and_reload(&state).await?;
    Ok((StatusCode::CREATED, Json(TrunkView::from(trunk))).into_response())
}

#[derive(Debug, Deserialize)]
struct UpdateTrunkForm {
    display_name: String,
    host: String,
    port: u16,
    username: String,
    password: String,
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(name): Path<String>,
    Form(form): Form<UpdateTrunkForm>,
) -> Result<Response, StatusCode> {
    let updated = update_trunk(
        &tenant_ctx.db,
        &name,
        &form.display_name,
        &form.host,
        form.port,
        &form.username,
        &form.password,
    )
    .await
    .map_err(|error| {
        eprintln!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    if !updated {
        return Err(StatusCode::NOT_FOUND);
    }
    regenerate_and_reload(&state).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(name): Path<String>,
) -> Result<Response, StatusCode> {
    let deleted = delete_trunk(&tenant_ctx.db, &name).await.map_err(|error| {
        eprintln!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    if !deleted {
        return Err(StatusCode::NOT_FOUND);
    }
    regenerate_and_reload(&state).await?;
    Ok(StatusCode::OK.into_response())
}

pub fn router(state: AppState) -> Router {
    let list = Router::new()
        .route("/trunks", get(list_handler))
        .route_layer(axum::Extension(RequiredPermission { module: Module::Trunks, level: Level::Elenco }));
    let read = Router::new()
        .route("/trunks/{name}", get(get_handler))
        .route_layer(axum::Extension(RequiredPermission { module: Module::Trunks, level: Level::Lettura }));
    let write = Router::new()
        .route("/trunks", axum::routing::post(create_handler))
        .route("/trunks/{name}", axum::routing::put(update_handler).delete(delete_handler))
        .route_layer(axum::Extension(RequiredPermission { module: Module::Trunks, level: Level::Scrittura }));

    let routes = list.merge(read).merge(write);
    crate::mount_with_tenant_prefix(routes)
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::auth::authenticate_tenant_user))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::resolve_tenant))
        .with_state(state)
}
```

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-server/src/lib.rs`, aggiungi `pub mod trunks;`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-server --test trunks -- --test-threads=1 2>&1 | tail -60`
Expected: PASS.

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): rotte CRUD Trunks con RBAC e rigenerazione config"
```

---

## Task 12: `yggdrasil-server` — rotte CRUD `Queues`

**Files:**
- Create: `crates/yggdrasil-server/src/queues.rs`
- Create: `crates/yggdrasil-server/tests/queues.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_telephony::queue::{QueueStrategy, create_queue, find_queue, list_queues, update_queue, delete_queue}` (Task 3), stesso pattern RBAC/regen dei Task 10-11.
- Produces: `yggdrasil_server::queues::router(state: AppState) -> Router`.

- [x] **Step 1: Test fallimentare**

`crates/yggdrasil-server/tests/queues.rs` — stessa struttura dei Task 10-11, adattata ai campi di `Queue` (`number`/`display_name`/`strategy`/`members`) e con `Module::Queues`. Per `members` (un `Vec<String>`), il form deve serializzarlo come stringa separata da virgole (es. `members=100,101`) — il `Form`/`UpdateQueueForm`/`CreateQueueForm` deserializzano `members: String` e la funzione handler la spacca su `,` filtrando le stringhe vuote prima di passarla a `create_queue`/`update_queue` (nessuna libreria esterna necessaria, `form.members.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()`). `strategy` nel form è una stringa (`"ring_all"`/`"least_recent"`/`"random"`, coerente con `#[serde(rename_all = "snake_case")]` di `QueueStrategy`) deserializzata direttamente come `QueueStrategy` da `serde` (verifica che `axum::Form` invochi `serde::Deserialize` sul campo enum esattamente come su una stringa qualunque — dovrebbe funzionare senza codice aggiuntivo, dato che `QueueStrategy` deriva già `Deserialize`).

Corpo di creazione: `"number=600&display_name=Supporto&strategy=ring_all&members=100,101"`. Verifica dopo la creazione che `queues.conf` contenga `[acme-600]` e `member => PJSIP/acme-100`.

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-server --test queues 2>&1 | tail -50`
Expected: FAIL — `yggdrasil_server::queues` non esiste ancora.

- [x] **Step 3: Implementa `queues.rs`**

Stessa struttura di `extensions.rs`/`trunks.rs`, adattata:

```rust
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Extension, Form, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use yggdrasil_acl::{Authorized, Level, Module, PermissionDeclaration, RequiredPermission};
use yggdrasil_telephony::queue::{QueueStrategy, create_queue, delete_queue, find_queue, list_queues, update_queue};

inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Elenco, operation: "queues.list", route: "GET /{tenant}/queues" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Lettura, operation: "queues.read", route: "GET /{tenant}/queues/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "queues.create", route: "POST /{tenant}/queues" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "queues.update", route: "PUT /{tenant}/queues/{number}" }
}
inventory::submit! {
    PermissionDeclaration { module: Module::Queues, level: Level::Scrittura, operation: "queues.delete", route: "DELETE /{tenant}/queues/{number}" }
}

fn parse_members(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

#[derive(Debug, Serialize)]
struct QueueView {
    number: String,
    display_name: String,
    strategy: QueueStrategy,
    members: Vec<String>,
}

impl From<yggdrasil_telephony::queue::Queue> for QueueView {
    fn from(queue: yggdrasil_telephony::queue::Queue) -> Self {
        Self {
            number: queue.number,
            display_name: queue.display_name,
            strategy: queue.strategy,
            members: queue.members,
        }
    }
}

async fn regenerate_and_reload(state: &AppState) -> Result<(), StatusCode> {
    if let Err(error) =
        yggdrasil_telephony::config_gen::generate_config(&state.mongo, &state.asterisk_config_dir).await
    {
        eprintln!("errore rigenerazione configurazione telefonia: {error}");
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    state.asterisk_reload.notify_one();
    Ok(())
}

async fn list_handler(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
) -> Result<Response, StatusCode> {
    let queues = list_queues(&tenant_ctx.db).await.map_err(|error| {
        eprintln!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let views: Vec<QueueView> = queues.into_iter().map(QueueView::from).collect();
    Ok(Json(views).into_response())
}

async fn get_handler(
    _auth: Authorized,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(number): Path<String>,
) -> Result<Response, StatusCode> {
    let queue = find_queue(&tenant_ctx.db, &number)
        .await
        .map_err(|error| {
            eprintln!("errore interno: {error}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(QueueView::from(queue)).into_response())
}

#[derive(Debug, Deserialize)]
struct QueueForm {
    number: String,
    display_name: String,
    strategy: QueueStrategy,
    members: String,
}

async fn create_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Form(form): Form<QueueForm>,
) -> Result<Response, StatusCode> {
    let queue = match create_queue(
        &tenant_ctx.db,
        &form.number,
        &form.display_name,
        form.strategy,
        parse_members(&form.members),
    )
    .await
    {
        Ok(queue) => queue,
        Err(yggdrasil_telephony::TelephonyError::AlreadyExists) => return Err(StatusCode::CONFLICT),
        Err(error) => {
            eprintln!("errore interno: {error}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    regenerate_and_reload(&state).await?;
    Ok((StatusCode::CREATED, Json(QueueView::from(queue))).into_response())
}

async fn update_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(number): Path<String>,
    Form(form): Form<QueueForm>,
) -> Result<Response, StatusCode> {
    let updated = update_queue(
        &tenant_ctx.db,
        &number,
        &form.display_name,
        form.strategy,
        parse_members(&form.members),
    )
    .await
    .map_err(|error| {
        eprintln!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    if !updated {
        return Err(StatusCode::NOT_FOUND);
    }
    regenerate_and_reload(&state).await?;
    Ok(StatusCode::OK.into_response())
}

async fn delete_handler(
    _auth: Authorized,
    State(state): State<AppState>,
    Extension(tenant_ctx): Extension<TenantContext>,
    Path(number): Path<String>,
) -> Result<Response, StatusCode> {
    let deleted = delete_queue(&tenant_ctx.db, &number).await.map_err(|error| {
        eprintln!("errore interno: {error}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    if !deleted {
        return Err(StatusCode::NOT_FOUND);
    }
    regenerate_and_reload(&state).await?;
    Ok(StatusCode::OK.into_response())
}

pub fn router(state: AppState) -> Router {
    let list = Router::new()
        .route("/queues", get(list_handler))
        .route_layer(axum::Extension(RequiredPermission { module: Module::Queues, level: Level::Elenco }));
    let read = Router::new()
        .route("/queues/{number}", get(get_handler))
        .route_layer(axum::Extension(RequiredPermission { module: Module::Queues, level: Level::Lettura }));
    let write = Router::new()
        .route("/queues", axum::routing::post(create_handler))
        .route("/queues/{number}", axum::routing::put(update_handler).delete(delete_handler))
        .route_layer(axum::Extension(RequiredPermission { module: Module::Queues, level: Level::Scrittura }));

    let routes = list.merge(read).merge(write);
    crate::mount_with_tenant_prefix(routes)
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::auth::authenticate_tenant_user))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::resolve_tenant))
        .with_state(state)
}
```

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-server/src/lib.rs`, aggiungi `pub mod queues;`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-server --test queues -- --test-threads=1 2>&1 | tail -60`
Expected: PASS.

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): rotte CRUD Queues con RBAC e rigenerazione config"
```

---

## Task 13: Rotte di dominio montate nel binario reale + test di integrazione end-to-end

**Files:**
- Modify: `crates/yggdrasil-server/src/main.rs` (`placeholder_app`)
- Create: `crates/yggdrasil-server/tests/telephony_end_to_end.rs`

**Interfaces:**
- Consumes: `yggdrasil_server::{extensions, trunks, queues}::router` (Task 10-12).
- Produces: nessuna nuova interfaccia pubblica — wiring nel binario + test.

- [x] **Step 1: Monta le tre rotte nel binario reale**

In `crates/yggdrasil-server/src/main.rs`, funzione `placeholder_app`, aggiungi le tre rotte di dominio al merge finale:

```rust
fn placeholder_app(state: yggdrasil_server::AppState) -> Router {
    let health = Router::new().route("/healthz", get(|| async { "ok" }));
    let tenant_public = Router::new()
        .route(
            "/login",
            axum::routing::post(yggdrasil_server::login::tenant_login),
        )
        .route(
            "/logout",
            axum::routing::post(yggdrasil_server::login::tenant_logout),
        );
    let tenant_routes =
        yggdrasil_server::mount_with_tenant_prefix(health.merge(tenant_public)).layer(
            axum::middleware::from_fn_with_state(state.clone(), yggdrasil_server::resolve_tenant),
        );

    let platform_routes = Router::new()
        .route(
            "/platform/login",
            axum::routing::post(yggdrasil_server::platform_auth::platform_login),
        )
        .route(
            "/platform/logout",
            axum::routing::post(yggdrasil_server::platform_auth::platform_logout),
        );

    Router::new()
        .merge(tenant_routes)
        .merge(platform_routes)
        .merge(yggdrasil_server::extensions::router(state.clone()))
        .merge(yggdrasil_server::trunks::router(state.clone()))
        .merge(yggdrasil_server::queues::router(state.clone()))
        .with_state(state)
}
```

Nota: `extensions::router`/`trunks::router`/`queues::router` chiamano ciascuno internamente `.with_state(state)`, ritornando `Router` (già risolto, `Router<()>`) — esattamente come `tenant_routes`/`platform_routes` in questa stessa funzione (che pure derivano da `Router<AppState>` risolti con `.with_state` nel merge finale). Verifica che il merge finale compili: se emerge un conflitto di tipo `Router<S>` con `S` diverso, confronta con il pattern già funzionante di `login`/`platform_auth` in questo stesso file (nessuna `.with_state()` chiamata sui singoli pezzi PRIMA del merge finale, tranne quelle già incapsulate dentro le funzioni `router()` stesse — se `extensions::router` interna already chiama `.with_state(state)`, il valore che ritorna è già `Router<()>`, mergeable con gli altri `Router<()>` già presenti in questa funzione).

- [x] **Step 2: Scrivi il test di integrazione end-to-end**

`crates/yggdrasil-server/tests/telephony_end_to_end.rs`:

```rust
mod common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_acl::{GrantEntry, Level, Module, Role, assign_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::AppState;

#[tokio::test]
async fn create_two_extensions_generates_config_for_a_call_between_them() {
    let mongo = common::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        asterisk_reload: std::sync::Arc::new(tokio::sync::Notify::new()),
        asterisk_config_dir: tmp.path().to_path_buf(),
    };

    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: mongodb::bson::DateTime::now(),
        })
        .await
        .unwrap();
    let slug = TenantSlug::parse("acme").unwrap();
    let tenant_db = state.mongo.tenant(&slug);
    tenant_db
        .collection::<Role>("roles")
        .insert_one(Role {
            slug: "test-role".to_string(),
            name: "Test Role".to_string(),
            priority: 10,
            is_system: false,
            grants: vec![GrantEntry { module: Module::Extensions, level: Level::Scrittura }],
        })
        .await
        .unwrap();
    assign_roles(&state.mongo, &slug, "user-1", vec!["test-role".to_string()])
        .await
        .unwrap();
    let session = create_session(&tenant_db, TENANT_SESSIONS_COLLECTION, "user-1", std::time::Duration::from_secs(3600))
        .await
        .unwrap();
    let jar = axum_extra::extract::cookie::SignedCookieJar::new(state.key.clone())
        .add(axum_extra::extract::cookie::Cookie::new(
            yggdrasil_server::auth::SESSION_COOKIE_NAME,
            session.token,
        ));
    use axum::response::IntoResponse;
    let cookie = jar
        .into_response()
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let router: Router = yggdrasil_server::extensions::router(state.clone());

    let create_100 = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie.clone())
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("number=100&display_name=Uno"))
        .unwrap();
    assert_eq!(router.clone().oneshot(create_100).await.unwrap().status(), StatusCode::CREATED);

    let create_101 = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/extensions")
        .header(axum::http::header::COOKIE, cookie)
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("number=101&display_name=Due"))
        .unwrap();
    assert_eq!(router.oneshot(create_101).await.unwrap().status(), StatusCode::CREATED);

    let pjsip = std::fs::read_to_string(tmp.path().join("pjsip.conf")).unwrap();
    assert!(pjsip.contains("[acme-100]"));
    assert!(pjsip.contains("[acme-101]"));

    let dialplan = std::fs::read_to_string(tmp.path().join("extensions.conf")).unwrap();
    assert!(dialplan.contains("exten => 100,1,Dial(PJSIP/acme-100)"));
    assert!(dialplan.contains("exten => 101,1,Dial(PJSIP/acme-101)"));
}
```

- [x] **Step 3: Verifica la compilazione e l'intera suite del crate**

Run: `cargo build -p yggdrasil-server && cargo test -p yggdrasil-server -- --test-threads=1 2>&1 | tail -150`
Expected: nessun errore, tutti i test verdi.

- [x] **Step 4: Esegui l'intera suite del workspace**

Run: `cargo test --workspace -- --test-threads=1 2>&1 | tail -150`
Expected: PASS su tutti i crate del workspace, nessuna regressione nei pezzi già mergiati.

- [x] **Step 5: Formattazione e lint sull'intero workspace**

Run: `cargo fmt --check && cargo clippy --workspace -- -D warnings`
Expected: tutto verde — questo è l'ultimo task del piano.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): monta rotte di dominio nel binario reale, test di integrazione end-to-end"
```
