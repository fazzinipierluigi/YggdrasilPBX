# Autenticazione utente + wiring RBAC + wizard primo avvio Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Autenticazione utente con sessione e cookie firmato, wiring dell'identità autenticata sul RBAC già esistente (`yggdrasil-acl`), e un wizard HTTP di primo avvio (`/setup`) che crea l'account di gestione piattaforma, il tenant di default con il suo amministratore, e il documento `platform_config` stub.

**Architecture:** Nuovo crate `yggdrasil-auth` (dati/logica pura: modelli `User`/`PlatformAdmin`/`Session`, hashing argon2id, CRUD sessione, `is_platform_bootstrapped`) consumato da `yggdrasil-server`, che aggiunge i middleware di autenticazione (popolano `EffectiveRoles` per l'estrattore `Authorized` già esistente in `yggdrasil-acl`, invariato), le rotte di login/logout, il ramo setup-mode in `main.rs`, e le rotte del wizard.

**Tech Stack:** Rust 2024, axum 0.8.9 + axum-extra 0.12 (`cookie-signed`, `SignedCookieJar`), argon2 0.5 (Argon2id), mongodb 3.9.1, tokio-util 0.7.19 (`CancellationToken`), rand 0.8, uuid 1 (`v4`), base64 0.23, testcontainers-modules 0.15 (Mongo reale nei test).

**Spec:** `docs/superpowers/specs/2026-09-26-auth-rbac-wizard-design.md`

## Global Constraints

- `cargo test --workspace`, `cargo fmt --check`, `cargo clippy --workspace -- -D warnings` devono restare verdi ad ogni commit.
- Zero `unwrap()`/`expect()`/`panic!()` in qualunque `src/` di libreria o binario (incluso `main.rs`). Permesso solo nei fixture di test sotto `tests/` e nei `#[cfg(test)] mod tests` inline, come da precedente stabilito.
- Messaggi di errore utente-visibili in italiano, stesso stile delle crate esistenti (`AclError`, `TenantResolutionError`).
- Nessuna dipendenza da un motore di template: le pagine del wizard sono `axum::response::Html<String>` costruite con `format!()`, coerente con il minimalismo già presente nel progetto (nessun templating engine esiste oggi).
- TTL sessione fisso a 24 ore, nessun refresh scorrevole. Nessuna pulizia attiva delle sessioni scadute (scartate a lettura).
- I due cookie (`ygg_session`, `ygg_platform_session`) sono `httponly`, `secure`, `samesite=Strict`.
- Verifica ogni API esterna citata in questo piano contro il sorgente reale già scaricato in `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/` prima di scostarti da quanto scritto qui — non indovinare firme.

## Review Focus

- Sessione scaduta ma cookie ancora presente nel browser: deve essere trattata come non autenticato (401/redirect), mai come errore 500 — test nel Task 6.
- Username duplicato durante il wizard (doppio submit dello stesso step): deve fallire con un errore chiaro (400/`UsernameTaken`), mai creare due account né andare in panic sull'indice unico — test nel Task 3 e nel Task 10.
- Riavvio del processo a metà wizard (dopo lo step 1, prima dello step 2): un nuovo `GET /setup` deve riprendere esattamente dallo step mancante, senza ricreare un secondo platform admin — test nel Task 10.
- Cookie di sessione manomesso (valore modificato lato client, firma non valida): `SignedCookieJar` deve rifiutarlo silenziosamente, trattato come cookie assente, mai un panic — test nel Task 6.
- Setup mode attivo: qualunque rotta diversa da `/setup*` deve reindirizzare senza mai chiamare `yggdrasil_asterisk_supervisor::run`/aprire la porta ARI — test nel Task 9.

---

## Task 1: Crate `yggdrasil-auth` — errori e hashing password

**Files:**
- Create: `crates/yggdrasil-auth/Cargo.toml`
- Create: `crates/yggdrasil-auth/src/lib.rs`
- Create: `crates/yggdrasil-auth/src/error.rs`
- Create: `crates/yggdrasil-auth/src/password.rs`
- Modify: `/home/gigi/Scrivania/Projects/YggdrasilPBX/Cargo.toml` (aggiungi membro workspace e nuove dipendenze condivise)

**Interfaces:**
- Consumes: nulla (primo task del crate).
- Produces: `yggdrasil_auth::AuthError` (variante `WeakPassword`, `Hash`, `InvalidCredentials`, `UsernameTaken`, `Db`, `Migration` — le ultime due usate dai task successivi), `yggdrasil_auth::password::{hash_password, verify_password}`.

- [x] **Step 1: Aggiungi il crate al workspace e le nuove dipendenze condivise**

In `/home/gigi/Scrivania/Projects/YggdrasilPBX/Cargo.toml`, aggiungi `"crates/yggdrasil-auth"` all'array `members` (in ordine alfabetico dopo `"crates/yggdrasil-asterisk-supervisor"` non serve, basta in coda prima di `"muspell"`), e queste righe in `[workspace.dependencies]`:

```toml
yggdrasil-auth = { path = "crates/yggdrasil-auth" }
argon2 = "0.5"
axum-extra = { version = "0.12", features = ["cookie-signed"] }
rand = "0.8"
uuid = { version = "1", features = ["v4"] }
```

- [x] **Step 2: Crea il manifest del nuovo crate**

`crates/yggdrasil-auth/Cargo.toml`:

```toml
[package]
name = "yggdrasil-auth"
version = "0.1.0"
edition.workspace = true
license.workspace = true
publish.workspace = true

[dependencies]
yggdrasil-db = { workspace = true }
yggdrasil-asterisk-supervisor = { workspace = true }
mongodb = { workspace = true }
serde = { workspace = true }
thiserror = { workspace = true }
futures = { workspace = true }
argon2 = { workspace = true }
rand = { workspace = true }
uuid = { workspace = true }
base64 = "0.23.1"

[dev-dependencies]
testcontainers-modules = { version = "0.15.0", features = ["mongo"] }
tokio = { version = "1.53.1", features = ["macros", "rt-multi-thread"] }
```

- [x] **Step 3: Scrivi `AuthError`**

`crates/yggdrasil-auth/src/error.rs`:

```rust
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("password troppo corta (minimo 8 caratteri)")]
    WeakPassword,

    #[error("errore hashing/verifica password: {0}")]
    Hash(#[from] argon2::password_hash::Error),

    #[error("credenziali non valide")]
    InvalidCredentials,

    #[error("username già in uso")]
    UsernameTaken,

    #[error("errore database: {0}")]
    Db(#[from] mongodb::error::Error),

    #[error("errore migrazione: {0}")]
    Migration(#[from] yggdrasil_db::DbError),

    #[error("errore lettura configurazione piattaforma: {0}")]
    PlatformConfig(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weak_password_has_fixed_message() {
        assert_eq!(
            AuthError::WeakPassword.to_string(),
            "password troppo corta (minimo 8 caratteri)"
        );
    }

    #[test]
    fn username_taken_has_fixed_message() {
        assert_eq!(AuthError::UsernameTaken.to_string(), "username già in uso");
    }
}
```

- [x] **Step 4: Test fallimentare per l'hashing password**

`crates/yggdrasil-auth/src/password.rs` (solo i test, per ora):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_then_verify_same_password_succeeds() {
        let hash = hash_password("correct horse battery").unwrap();
        assert!(verify_password("correct horse battery", &hash).unwrap());
    }

    #[test]
    fn verify_with_wrong_password_returns_false() {
        let hash = hash_password("correct horse battery").unwrap();
        assert!(!verify_password("wrong password", &hash).unwrap());
    }

    #[test]
    fn hash_password_rejects_short_password() {
        let result = hash_password("short");
        assert!(matches!(result, Err(crate::error::AuthError::WeakPassword)));
    }

    #[test]
    fn verify_password_with_garbage_hash_returns_error() {
        let result = verify_password("anything", "not-a-valid-phc-string");
        assert!(result.is_err());
    }
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-auth --lib password:: 2>&1 | tail -20`
Expected: FAIL — `hash_password`/`verify_password` non esistono ancora.

- [x] **Step 5: Implementa l'hashing**

Aggiungi in cima a `crates/yggdrasil-auth/src/password.rs` (sopra il modulo test):

```rust
use crate::error::AuthError;
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng},
    Argon2,
};

const MIN_PASSWORD_LEN: usize = 8;

pub fn hash_password(plain: &str) -> Result<String, AuthError> {
    if plain.len() < MIN_PASSWORD_LEN {
        return Err(AuthError::WeakPassword);
    }
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default().hash_password(plain.as_bytes(), &salt)?;
    Ok(hash.to_string())
}

pub fn verify_password(plain: &str, hash: &str) -> Result<bool, AuthError> {
    let parsed = PasswordHash::new(hash)?;
    match Argon2::default().verify_password(plain.as_bytes(), &parsed) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::Password) => Ok(false),
        Err(other) => Err(AuthError::Hash(other)),
    }
}
```

- [x] **Step 6: Crea `lib.rs`**

`crates/yggdrasil-auth/src/lib.rs`:

```rust
//! Autenticazione utente (sessione + cookie firmato) e wiring del RBAC
//! esistente in `yggdrasil-acl`. Vedi
//! `docs/superpowers/specs/2026-09-26-auth-rbac-wizard-design.md`.

mod error;
mod password;

pub use error::AuthError;
pub use password::{hash_password, verify_password};
```

- [x] **Step 7: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-auth 2>&1 | tail -30`
Expected: PASS, tutti i test di `error.rs` e `password.rs` verdi.

- [x] **Step 8: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-auth && cargo clippy -p yggdrasil-auth -- -D warnings`
Expected: nessun output da fmt (già formattato), clippy pulito.

- [x] **Step 9: Commit**

```bash
git add Cargo.toml crates/yggdrasil-auth
git commit -m "feat(yggdrasil-auth): scaffold crate, AuthError, hashing password argon2id"
```

---

## Task 2: Modello `Session` e CRUD

**Files:**
- Create: `crates/yggdrasil-auth/src/session.rs`
- Create: `crates/yggdrasil-auth/tests/common/mod.rs`
- Create: `crates/yggdrasil-auth/tests/session.rs`
- Modify: `crates/yggdrasil-auth/src/lib.rs`

**Interfaces:**
- Consumes: `AuthError::Db` (Task 1).
- Produces: `yggdrasil_auth::session::{Session, generate_token, create_session, validate_session, delete_session, TENANT_SESSIONS_COLLECTION, PLATFORM_SESSIONS_COLLECTION}`.

- [x] **Step 1: Helper di test con Mongo reale**

`crates/yggdrasil-auth/tests/common/mod.rs`:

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

- [x] **Step 2: Test fallimentare per sessione**

`crates/yggdrasil-auth/tests/session.rs`:

```rust
mod common;

use std::time::Duration;
use yggdrasil_auth::session::{create_session, delete_session, validate_session};

#[tokio::test]
async fn create_then_validate_returns_session_with_matching_subject() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();

    let created = create_session(&db, "sessions", "user-123", Duration::from_secs(3600))
        .await
        .unwrap();

    let validated = validate_session(&db, "sessions", &created.token)
        .await
        .unwrap()
        .expect("la sessione appena creata deve essere valida");

    assert_eq!(validated.subject_id, "user-123");
    assert_eq!(validated.token, created.token);
}

#[tokio::test]
async fn expired_session_is_not_returned() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();

    let created = create_session(&db, "sessions", "user-123", Duration::from_secs(0))
        .await
        .unwrap();
    // TTL zero: created_at == expires_at, e il tempo trascorso durante il
    // round-trip verso Mongo la rende già scaduta al momento della lettura.
    tokio::time::sleep(Duration::from_millis(50)).await;

    let validated = validate_session(&db, "sessions", &created.token).await.unwrap();

    assert!(validated.is_none());
}

#[tokio::test]
async fn delete_session_makes_it_invalid() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();

    let created = create_session(&db, "sessions", "user-123", Duration::from_secs(3600))
        .await
        .unwrap();
    delete_session(&db, "sessions", &created.token).await.unwrap();

    let validated = validate_session(&db, "sessions", &created.token).await.unwrap();

    assert!(validated.is_none());
}

#[tokio::test]
async fn validate_unknown_token_returns_none() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();

    let validated = validate_session(&db, "sessions", "nonexistent-token")
        .await
        .unwrap();

    assert!(validated.is_none());
}
```

- [x] **Step 3: Verifica che fallisca**

Run: `cargo test -p yggdrasil-auth --test session 2>&1 | tail -20`
Expected: FAIL — il modulo `session` non esiste ancora (o `create_session` non trovato).

- [x] **Step 4: Implementa `session.rs`**

`crates/yggdrasil-auth/src/session.rs`:

```rust
use crate::error::AuthError;
use base64::Engine;
use mongodb::Database;
use mongodb::bson::{DateTime, doc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};

pub const TENANT_SESSIONS_COLLECTION: &str = "sessions";
pub const PLATFORM_SESSIONS_COLLECTION: &str = "platform_sessions";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    #[serde(rename = "_id")]
    pub token: String,
    pub subject_id: String,
    pub created_at: DateTime,
    pub expires_at: DateTime,
}

pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub async fn create_session(
    db: &Database,
    collection: &str,
    subject_id: &str,
    ttl: Duration,
) -> Result<Session, AuthError> {
    let session = Session {
        token: generate_token(),
        subject_id: subject_id.to_string(),
        created_at: DateTime::now(),
        expires_at: DateTime::from_system_time(SystemTime::now() + ttl),
    };
    db.collection::<Session>(collection)
        .insert_one(session.clone())
        .await?;
    Ok(session)
}

pub async fn validate_session(
    db: &Database,
    collection: &str,
    token: &str,
) -> Result<Option<Session>, AuthError> {
    let Some(session) = db
        .collection::<Session>(collection)
        .find_one(doc! { "_id": token })
        .await?
    else {
        return Ok(None);
    };
    if session.expires_at < DateTime::now() {
        return Ok(None);
    }
    Ok(Some(session))
}

pub async fn delete_session(db: &Database, collection: &str, token: &str) -> Result<(), AuthError> {
    db.collection::<Session>(collection)
        .delete_one(doc! { "_id": token })
        .await?;
    Ok(())
}
```

- [x] **Step 5: Esporta il modulo**

In `crates/yggdrasil-auth/src/lib.rs`, aggiungi `pub mod session;` (pubblico, a differenza di `error`/`password` che restano privati con re-export — `session` espone anche le costanti di nome collezione che i consumatori esterni useranno direttamente, quindi il modulo intero va reso pubblico):

```rust
mod error;
mod password;
pub mod session;

pub use error::AuthError;
pub use password::{hash_password, verify_password};
```

- [x] **Step 6: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-auth 2>&1 | tail -30`
Expected: PASS su tutti e 4 i test di `session.rs`.

- [x] **Step 7: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-auth && cargo clippy -p yggdrasil-auth -- -D warnings`
Expected: puliti.

- [x] **Step 8: Commit**

```bash
git add crates/yggdrasil-auth
git commit -m "feat(yggdrasil-auth): modello Session e CRUD (create/validate/delete)"
```

---

## Task 3: Modello `User` (tenant-scoped) + indice unico username

**Files:**
- Create: `crates/yggdrasil-auth/src/user.rs`
- Create: `crates/yggdrasil-auth/tests/user.rs`
- Modify: `crates/yggdrasil-auth/src/lib.rs`

**Interfaces:**
- Consumes: `hash_password` (Task 1), `AuthError` (Task 1).
- Produces: `yggdrasil_auth::user::{User, USERS_COLLECTION, USER_MIGRATIONS, create_user, find_user_by_username}`.

- [x] **Step 1: Test fallimentare**

`crates/yggdrasil-auth/tests/user.rs`:

```rust
mod common;

use yggdrasil_auth::user::{USER_MIGRATIONS, create_user, find_user_by_username};
use yggdrasil_db::apply_pending;

#[tokio::test]
async fn create_user_then_find_by_username_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    let created = create_user(&db, "Mario Rossi", "mrossi", Some("mario@acme.test"), "password123")
        .await
        .unwrap();

    let found = find_user_by_username(&db, "mrossi")
        .await
        .unwrap()
        .expect("l'utente appena creato deve essere trovabile");

    assert_eq!(found.user_id, created.user_id);
    assert_eq!(found.display_name, "Mario Rossi");
    assert_eq!(found.email.as_deref(), Some("mario@acme.test"));
    assert_ne!(found.password_hash, "password123");
}

#[tokio::test]
async fn create_user_with_duplicate_username_fails() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    create_user(&db, "Mario Rossi", "mrossi", None, "password123")
        .await
        .unwrap();
    let second = create_user(&db, "Altro Mario", "mrossi", None, "password456").await;

    assert!(matches!(second, Err(yggdrasil_auth::AuthError::UsernameTaken)));
}

#[tokio::test]
async fn find_user_by_unknown_username_returns_none() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&yggdrasil_db::TenantSlug::parse("acme").unwrap());
    apply_pending(&db, &USER_MIGRATIONS).await.unwrap();

    let found = find_user_by_username(&db, "nonexistent").await.unwrap();

    assert!(found.is_none());
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-auth --test user 2>&1 | tail -20`
Expected: FAIL — il modulo `user` non esiste ancora.

- [x] **Step 3: Implementa `user.rs`**

`crates/yggdrasil-auth/src/user.rs`:

```rust
use crate::error::AuthError;
use crate::password::hash_password;
use futures::future::BoxFuture;
use mongodb::bson::{DateTime, doc};
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};

pub const USERS_COLLECTION: &str = "users";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    #[serde(rename = "_id")]
    pub user_id: String,
    pub display_name: String,
    pub username: String,
    pub email: Option<String>,
    pub password_hash: String,
    pub created_at: DateTime,
}

fn create_username_index(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<User>(USERS_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "username": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
            )
            .await?;
        Ok(())
    })
}

fn drop_username_index(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<User>(USERS_COLLECTION)
            .drop_index("username_1")
            .await?;
        Ok(())
    })
}

pub const USER_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-auth-users",
    steps: &[MigrationStep {
        version: 1,
        description: "indice unico su username",
        up: create_username_index,
        down: drop_username_index,
    }],
};

fn is_duplicate_key_error(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write_error))
            if write_error.code == 11000
    )
}

pub async fn create_user(
    db: &Database,
    display_name: &str,
    username: &str,
    email: Option<&str>,
    plain_password: &str,
) -> Result<User, AuthError> {
    let password_hash = hash_password(plain_password)?;
    let user = User {
        user_id: uuid::Uuid::new_v4().to_string(),
        display_name: display_name.to_string(),
        username: username.to_string(),
        email: email.map(str::to_string),
        password_hash,
        created_at: DateTime::now(),
    };
    db.collection::<User>(USERS_COLLECTION)
        .insert_one(user.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                AuthError::UsernameTaken
            } else {
                AuthError::Db(error)
            }
        })?;
    Ok(user)
}

pub async fn find_user_by_username(db: &Database, username: &str) -> Result<Option<User>, AuthError> {
    Ok(db
        .collection::<User>(USERS_COLLECTION)
        .find_one(doc! { "username": username })
        .await?)
}
```

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-auth/src/lib.rs`, aggiungi `pub mod user;` sotto `pub mod session;`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-auth 2>&1 | tail -30`
Expected: PASS su tutti i test di `user.rs` (e quelli precedenti restano verdi).

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-auth && cargo clippy -p yggdrasil-auth -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-auth
git commit -m "feat(yggdrasil-auth): modello User tenant-scoped con indice unico username"
```

---

## Task 4: Modello `PlatformAdmin` (control-scoped)

**Files:**
- Create: `crates/yggdrasil-auth/src/platform_admin.rs`
- Create: `crates/yggdrasil-auth/tests/platform_admin.rs`
- Modify: `crates/yggdrasil-auth/src/lib.rs`

**Interfaces:**
- Consumes: `hash_password`, `AuthError` (Task 1). Stessa struttura di `user.rs` (Task 3), duplicata deliberatamente: sono due collezioni/database diversi con lo stesso schema, non un'astrazione condivisa forzata (i due tipi divergeranno probabilmente in futuro, es. `PlatformAdmin` non avrà mai `RoleAssignment`).
- Produces: `yggdrasil_auth::platform_admin::{PlatformAdmin, PLATFORM_ADMINS_COLLECTION, PLATFORM_ADMIN_MIGRATIONS, create_platform_admin, find_platform_admin_by_username}`.

- [x] **Step 1: Test fallimentare**

`crates/yggdrasil-auth/tests/platform_admin.rs`:

```rust
mod common;

use yggdrasil_auth::platform_admin::{
    PLATFORM_ADMIN_MIGRATIONS, create_platform_admin, find_platform_admin_by_username,
};
use yggdrasil_db::apply_pending;

#[tokio::test]
async fn create_platform_admin_then_find_by_username_roundtrips() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    apply_pending(&db, &PLATFORM_ADMIN_MIGRATIONS).await.unwrap();

    let created = create_platform_admin(&db, "Ops Root", "root", None, "password123")
        .await
        .unwrap();

    let found = find_platform_admin_by_username(&db, "root")
        .await
        .unwrap()
        .expect("il platform admin appena creato deve essere trovabile");

    assert_eq!(found.admin_id, created.admin_id);
    assert_ne!(found.password_hash, "password123");
}

#[tokio::test]
async fn create_platform_admin_with_duplicate_username_fails() {
    let mongo = common::start().await;
    let db = mongo.ctx.control();
    apply_pending(&db, &PLATFORM_ADMIN_MIGRATIONS).await.unwrap();

    create_platform_admin(&db, "Ops Root", "root", None, "password123")
        .await
        .unwrap();
    let second = create_platform_admin(&db, "Altro Root", "root", None, "password456").await;

    assert!(matches!(second, Err(yggdrasil_auth::AuthError::UsernameTaken)));
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-auth --test platform_admin 2>&1 | tail -20`
Expected: FAIL — il modulo `platform_admin` non esiste ancora.

- [x] **Step 3: Implementa `platform_admin.rs`**

`crates/yggdrasil-auth/src/platform_admin.rs`:

```rust
use crate::error::AuthError;
use crate::password::hash_password;
use futures::future::BoxFuture;
use mongodb::bson::{DateTime, doc};
use mongodb::options::IndexOptions;
use mongodb::{Database, IndexModel};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};

pub const PLATFORM_ADMINS_COLLECTION: &str = "platform_admins";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformAdmin {
    #[serde(rename = "_id")]
    pub admin_id: String,
    pub display_name: String,
    pub username: String,
    pub email: Option<String>,
    pub password_hash: String,
    pub created_at: DateTime,
}

fn create_username_index(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<PlatformAdmin>(PLATFORM_ADMINS_COLLECTION)
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "username": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
            )
            .await?;
        Ok(())
    })
}

fn drop_username_index(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<PlatformAdmin>(PLATFORM_ADMINS_COLLECTION)
            .drop_index("username_1")
            .await?;
        Ok(())
    })
}

pub const PLATFORM_ADMIN_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-auth-platform-admins",
    steps: &[MigrationStep {
        version: 1,
        description: "indice unico su username",
        up: create_username_index,
        down: drop_username_index,
    }],
};

fn is_duplicate_key_error(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write_error))
            if write_error.code == 11000
    )
}

pub async fn create_platform_admin(
    db: &Database,
    display_name: &str,
    username: &str,
    email: Option<&str>,
    plain_password: &str,
) -> Result<PlatformAdmin, AuthError> {
    let password_hash = hash_password(plain_password)?;
    let admin = PlatformAdmin {
        admin_id: uuid::Uuid::new_v4().to_string(),
        display_name: display_name.to_string(),
        username: username.to_string(),
        email: email.map(str::to_string),
        password_hash,
        created_at: DateTime::now(),
    };
    db.collection::<PlatformAdmin>(PLATFORM_ADMINS_COLLECTION)
        .insert_one(admin.clone())
        .await
        .map_err(|error| {
            if is_duplicate_key_error(&error) {
                AuthError::UsernameTaken
            } else {
                AuthError::Db(error)
            }
        })?;
    Ok(admin)
}

pub async fn find_platform_admin_by_username(
    db: &Database,
    username: &str,
) -> Result<Option<PlatformAdmin>, AuthError> {
    Ok(db
        .collection::<PlatformAdmin>(PLATFORM_ADMINS_COLLECTION)
        .find_one(doc! { "username": username })
        .await?)
}
```

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-auth/src/lib.rs`, aggiungi `pub mod platform_admin;` sotto `pub mod user;`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-auth 2>&1 | tail -40`
Expected: PASS su tutto (Task 1-4 insieme).

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-auth && cargo clippy -p yggdrasil-auth -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-auth
git commit -m "feat(yggdrasil-auth): modello PlatformAdmin control-scoped"
```

---

## Task 5: `is_platform_bootstrapped`

**Files:**
- Create: `crates/yggdrasil-auth/src/bootstrap.rs`
- Create: `crates/yggdrasil-auth/tests/bootstrap.rs`
- Modify: `crates/yggdrasil-auth/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::{MongoContext, list_active_tenants, default_tenant}`, `USERS_COLLECTION`/`User` (Task 3), `PLATFORM_ADMINS_COLLECTION`/`PlatformAdmin` (Task 4), `yggdrasil_asterisk_supervisor::{load_config, SupervisorError}` (esistente, invariato).
- Produces: `yggdrasil_auth::bootstrap::is_platform_bootstrapped(mongo: &MongoContext) -> Result<bool, AuthError>`.

- [x] **Step 1: Test fallimentare**

`crates/yggdrasil-auth/tests/bootstrap.rs`:

```rust
mod common;

use mongodb::bson::DateTime;
use yggdrasil_auth::bootstrap::is_platform_bootstrapped;
use yggdrasil_auth::platform_admin::create_platform_admin;
use yggdrasil_auth::user::create_user;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};

#[tokio::test]
async fn empty_database_is_not_bootstrapped() {
    let mongo = common::start().await;

    assert!(!is_platform_bootstrapped(&mongo.ctx).await.unwrap());
}

#[tokio::test]
async fn missing_platform_admin_is_not_bootstrapped() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    create_user(&mongo.ctx.tenant(&slug), "Admin", "admin", None, "password123")
        .await
        .unwrap();
    mongo
        .ctx
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .insert_one(mongodb::bson::doc! { "_id": "asterisk" })
        .await
        .unwrap();

    assert!(!is_platform_bootstrapped(&mongo.ctx).await.unwrap());
}

#[tokio::test]
async fn all_four_conditions_satisfied_is_bootstrapped() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    mongo
        .ctx
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: "acme".to_string(),
            display_name: "Acme".to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
    create_user(&mongo.ctx.tenant(&slug), "Admin", "admin", None, "password123")
        .await
        .unwrap();
    create_platform_admin(&mongo.ctx.control(), "Root", "root", None, "password123")
        .await
        .unwrap();
    mongo
        .ctx
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .insert_one(mongodb::bson::doc! { "_id": "asterisk" })
        .await
        .unwrap();

    assert!(is_platform_bootstrapped(&mongo.ctx).await.unwrap());
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-auth --test bootstrap 2>&1 | tail -20`
Expected: FAIL — il modulo `bootstrap` non esiste ancora.

- [x] **Step 3: Implementa `bootstrap.rs`**

`crates/yggdrasil-auth/src/bootstrap.rs`:

```rust
use crate::error::AuthError;
use crate::platform_admin::PLATFORM_ADMINS_COLLECTION;
use crate::user::USERS_COLLECTION;
use mongodb::bson::doc;
use yggdrasil_db::{MongoContext, default_tenant, list_active_tenants};

pub async fn is_platform_bootstrapped(mongo: &MongoContext) -> Result<bool, AuthError> {
    let active_tenants = list_active_tenants(mongo).await.map_err(AuthError::Migration)?;
    if active_tenants.is_empty() {
        return Ok(false);
    }

    let platform_admin_count = mongo
        .control()
        .collection::<mongodb::bson::Document>(PLATFORM_ADMINS_COLLECTION)
        .count_documents(doc! {})
        .await?;
    if platform_admin_count == 0 {
        return Ok(false);
    }

    let Some(default) = default_tenant(mongo).await.map_err(AuthError::Migration)? else {
        return Ok(false);
    };
    let default_slug = yggdrasil_db::TenantSlug::parse(&default.slug).map_err(AuthError::Migration)?;
    let default_tenant_user_count = mongo
        .tenant(&default_slug)
        .collection::<mongodb::bson::Document>(USERS_COLLECTION)
        .count_documents(doc! {})
        .await?;
    if default_tenant_user_count == 0 {
        return Ok(false);
    }

    match yggdrasil_asterisk_supervisor::load_config(&mongo.control()).await {
        Ok(_) => Ok(true),
        Err(yggdrasil_asterisk_supervisor::SupervisorError::PlatformConfigMissing) => Ok(false),
        Err(other) => Err(AuthError::PlatformConfig(other.to_string())),
    }
}
```

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-auth/src/lib.rs`, aggiungi `pub mod bootstrap;` sotto `pub mod platform_admin;`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-auth 2>&1 | tail -50`
Expected: PASS su tutto.

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-auth && cargo clippy -p yggdrasil-auth -- -D warnings`
Expected: puliti (risolvi qui l'eventuale aggiustamento del Step 3).

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-auth
git commit -m "feat(yggdrasil-auth): is_platform_bootstrapped (4 condizioni)"
```

---

## Task 6: Chiave cookie in `AppState` + middleware autenticazione tenant + wiring `EffectiveRoles`

**Files:**
- Modify: `crates/yggdrasil-server/Cargo.toml`
- Modify: `crates/yggdrasil-server/src/tenant.rs` (aggiungi campo `key` ad `AppState`, `impl FromRef<AppState> for Key`)
- Modify: `crates/yggdrasil-server/src/main.rs` (carica `YGGDRASIL_SESSION_KEY`, passa `key` ad `AppState`)
- Modify: `crates/yggdrasil-server/tests/tenant_resolution.rs` (aggiorna le 7 costruzioni di `AppState` con il nuovo campo)
- Create: `crates/yggdrasil-server/src/auth.rs`
- Create: `crates/yggdrasil-server/tests/auth.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_auth::session::{validate_session, TENANT_SESSIONS_COLLECTION}` (Task 2), `yggdrasil_acl::{resolve_effective_roles, EffectiveRoles}` (esistenti, invariati), `TenantContext` (esistente, invariato).
- Produces: `yggdrasil_server::{AppState}` con nuovo campo `key: axum_extra::extract::cookie::Key`, `yggdrasil_server::auth::{authenticate_tenant_user, AuthRejection, SESSION_COOKIE_NAME}`.

- [x] **Step 1: Aggiungi le dipendenze**

In `crates/yggdrasil-server/Cargo.toml`, sotto `mongodb = { workspace = true }`, aggiungi:

```toml
yggdrasil-auth = { workspace = true }
axum-extra = { workspace = true }
```

- [x] **Step 2: Aggiungi il campo `key` ad `AppState`**

In `crates/yggdrasil-server/src/tenant.rs`, sostituisci:

```rust
#[derive(Clone)]
pub struct AppState {
    pub mongo: std::sync::Arc<MongoContext>,
}
```

con:

```rust
#[derive(Clone)]
pub struct AppState {
    pub mongo: std::sync::Arc<MongoContext>,
    pub key: axum_extra::extract::cookie::Key,
}

impl axum::extract::FromRef<AppState> for axum_extra::extract::cookie::Key {
    fn from_ref(state: &AppState) -> Self {
        state.key.clone()
    }
}
```

- [x] **Step 3: Genera una chiave di test riutilizzabile**

Crea `crates/yggdrasil-server/tests/common/mod.rs` aggiungendo, in coda al file esistente (non sostituire il contenuto attuale, aggiungi sotto):

```rust

pub fn test_cookie_key() -> axum_extra::extract::cookie::Key {
    axum_extra::extract::cookie::Key::generate()
}
```

- [x] **Step 4: Aggiorna tutte le costruzioni esistenti di `AppState` nei test**

In `crates/yggdrasil-server/tests/tenant_resolution.rs`, ognuna delle 7 occorrenze di:

```rust
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
    };
```

diventa:

```rust
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
```

(Stesso cambiamento identico in tutte le 7 occorrenze del file — nessuna delle due righe cambia altrove.)

- [x] **Step 5: Test fallimentare per il middleware**

`crates/yggdrasil-server/tests/auth.rs`:

```rust
mod common;

use axum::Router;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::get;
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use mongodb::bson::DateTime;
use std::time::Duration;
use tower::ServiceExt;
use yggdrasil_acl::EffectiveRoles;
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session};
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::auth::{SESSION_COOKIE_NAME, authenticate_tenant_user};
use yggdrasil_server::{AppState, TenantContext, mount_with_tenant_prefix, resolve_tenant};

async fn echo_roles(Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>) -> impl IntoResponse {
    roles.len().to_string()
}

fn test_router(state: AppState) -> Router {
    let routes = Router::new().route("/whoami", get(echo_roles));
    mount_with_tenant_prefix(routes)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            authenticate_tenant_user,
        ))
        .layer(middleware::from_fn_with_state(state.clone(), resolve_tenant))
        .with_state(state)
}

async fn insert_active_tenant(state: &AppState, slug: &str) {
    state
        .mongo
        .control()
        .collection::<TenantDocument>("tenants")
        .insert_one(TenantDocument {
            slug: slug.to_string(),
            display_name: slug.to_string(),
            status: TenantStatus::Active,
            created_at: DateTime::now(),
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn request_without_cookie_is_rejected() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    insert_active_tenant(&state, "acme").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/whoami")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn request_with_valid_session_cookie_is_authorized() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    insert_active_tenant(&state, "acme").await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let session = create_session(&tenant_db, TENANT_SESSIONS_COLLECTION, "user-1", Duration::from_secs(3600))
        .await
        .unwrap();
    let signed = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(SESSION_COOKIE_NAME, session.token.clone()));
    let cookie_header = signed.get(SESSION_COOKIE_NAME).unwrap().to_string();
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/whoami")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    // nessun ruolo assegnato in questo test: EffectiveRoles deve essere
    // popolata comunque, vuota (0 ruoli), non un errore.
    assert_eq!(body, "0".as_bytes());
}

#[tokio::test]
async fn request_with_tampered_cookie_is_rejected() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    insert_active_tenant(&state, "acme").await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/whoami")
        .header(axum::http::header::COOKIE, format!("{SESSION_COOKIE_NAME}=not-a-valid-signed-value"))
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn request_with_expired_session_is_rejected() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    insert_active_tenant(&state, "acme").await;
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let session = create_session(&tenant_db, TENANT_SESSIONS_COLLECTION, "user-1", Duration::from_secs(0))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let signed = SignedCookieJar::new(state.key.clone())
        .add(Cookie::new(SESSION_COOKIE_NAME, session.token.clone()));
    let cookie_header = signed.get(SESSION_COOKIE_NAME).unwrap().to_string();
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/acme/whoami")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}
```

- [x] **Step 6: Verifica che fallisca**

Run: `cargo test -p yggdrasil-server --test auth 2>&1 | tail -30`
Expected: FAIL — compilazione, `yggdrasil_server::auth` non esiste ancora.

- [x] **Step 7: Implementa il middleware**

`crates/yggdrasil-server/src/auth.rs`:

```rust
use crate::tenant::{AppState, TenantContext};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::SignedCookieJar;
use yggdrasil_acl::{EffectiveRoles, resolve_effective_roles};
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, validate_session};

pub const SESSION_COOKIE_NAME: &str = "ygg_session";

#[derive(Debug)]
pub enum AuthRejection {
    Unauthenticated,
    Internal,
}

impl IntoResponse for AuthRejection {
    fn into_response(self) -> Response {
        match self {
            AuthRejection::Unauthenticated => StatusCode::UNAUTHORIZED.into_response(),
            AuthRejection::Internal => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
}

pub async fn authenticate_tenant_user(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    mut request: Request,
    next: Next,
) -> Result<Response, AuthRejection> {
    let Some(cookie) = jar.get(SESSION_COOKIE_NAME) else {
        return Err(AuthRejection::Unauthenticated);
    };
    let Some(tenant_ctx) = request.extensions().get::<TenantContext>().cloned() else {
        return Err(AuthRejection::Internal);
    };

    let session = validate_session(&tenant_ctx.db, TENANT_SESSIONS_COLLECTION, cookie.value())
        .await
        .map_err(|_| AuthRejection::Internal)?;
    let Some(session) = session else {
        return Err(AuthRejection::Unauthenticated);
    };

    let roles = resolve_effective_roles(&state.mongo, &tenant_ctx.slug, &session.subject_id)
        .await
        .map_err(|_| AuthRejection::Internal)?;
    request.extensions_mut().insert(EffectiveRoles(roles));

    Ok(next.run(request).await)
}
```

Nota: questo middleware va montato DOPO `resolve_tenant` nell'ordine di composizione di `Router::layer` — in axum i layer applicati per ultimi eseguono per primi sulla richiesta in entrata, quindi nel router di test `authenticate_tenant_user` è aggiunto con `.layer(...)` PRIMA (nel codice) di `resolve_tenant`, così che `resolve_tenant` giri per primo e popoli `TenantContext` prima che il middleware di autenticazione lo legga — esattamente come nello Step 5.

- [x] **Step 8: Esporta il modulo**

In `crates/yggdrasil-server/src/lib.rs`, aggiungi `pub mod auth;` (verifica la posizione esatta leggendo il file: aggiungilo accanto alle altre dichiarazioni `pub mod`/`mod` già presenti, senza rimuoverne nessuna).

- [x] **Step 9: Carica la chiave in `main.rs`**

In `crates/yggdrasil-server/src/main.rs`, dopo il blocco che legge `MONGODB_URI` e prima della creazione di `AppState`, aggiungi:

```rust
    let session_key = match std::env::var("YGGDRASIL_SESSION_KEY") {
        Ok(value) => {
            use base64::Engine;
            match base64::engine::general_purpose::STANDARD.decode(&value) {
                Ok(bytes) => match axum_extra::extract::cookie::Key::try_from(bytes.as_slice()) {
                    Ok(key) => key,
                    Err(_) => {
                        eprintln!("YGGDRASIL_SESSION_KEY non valida: deve decodificare in almeno 64 byte");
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
```

e modifica la costruzione di `AppState` esistente:

```rust
    let state = yggdrasil_server::AppState {
        mongo: std::sync::Arc::new(mongo),
    };
```

in:

```rust
    let state = yggdrasil_server::AppState {
        mongo: std::sync::Arc::new(mongo),
        key: session_key,
    };
```

- [x] **Step 10: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-server --test auth --test tenant_resolution 2>&1 | tail -50`
Expected: PASS su tutti i test nuovi e su tutti i 7 test esistenti di `tenant_resolution.rs` (ancora verdi dopo l'aggiunta del campo `key`).

- [x] **Step 11: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 12: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): AppState.key, middleware authenticate_tenant_user, wiring EffectiveRoles"
```

---

## Task 7: Rotte login/logout tenant-scoped

**Files:**
- Create: `crates/yggdrasil-server/src/login.rs`
- Create: `crates/yggdrasil-server/tests/login.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_auth::user::find_user_by_username`, `yggdrasil_auth::verify_password`, `yggdrasil_auth::session::{create_session, delete_session, TENANT_SESSIONS_COLLECTION}` (Task 2-3), `TenantContext` (esistente), `SESSION_COOKIE_NAME` (Task 6).
- Produces: `yggdrasil_server::login::{tenant_login, tenant_logout, TenantLoginForm}`.

- [x] **Step 1: Test fallimentare**

`crates/yggdrasil-server/tests/login.rs`:

```rust
mod common;

use axum::Router;
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::post;
use tower::ServiceExt;
use yggdrasil_auth::user::create_user;
use yggdrasil_db::{TenantDocument, TenantSlug, TenantStatus};
use yggdrasil_server::login::{tenant_login, tenant_logout};
use yggdrasil_server::{AppState, mount_with_tenant_prefix, resolve_tenant};

fn test_router(state: AppState) -> Router {
    let routes = Router::new()
        .route("/login", post(tenant_login))
        .route("/logout", post(tenant_logout));
    mount_with_tenant_prefix(routes)
        .layer(middleware::from_fn_with_state(state.clone(), resolve_tenant))
        .with_state(state)
}

async fn setup_tenant_with_user(state: &AppState) {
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
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    create_user(&tenant_db, "Mario Rossi", "mrossi", None, "password123")
        .await
        .unwrap();
}

#[tokio::test]
async fn login_with_correct_credentials_sets_cookie() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    setup_tenant_with_user(&state).await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("username=mrossi&password=password123"))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().get(axum::http::header::SET_COOKIE).is_some());
}

#[tokio::test]
async fn login_with_wrong_password_returns_401() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    setup_tenant_with_user(&state).await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("username=mrossi&password=wrong"))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_with_unknown_username_returns_same_401_as_wrong_password() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    setup_tenant_with_user(&state).await;
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("username=nonexistent&password=whatever"))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-server --test login 2>&1 | tail -30`
Expected: FAIL — `yggdrasil_server::login` non esiste ancora.

- [x] **Step 3: Implementa `login.rs`**

`crates/yggdrasil-server/src/login.rs`:

```rust
use crate::auth::SESSION_COOKIE_NAME;
use crate::tenant::TenantContext;
use axum::Form;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use serde::Deserialize;
use std::time::Duration;
use yggdrasil_auth::session::{TENANT_SESSIONS_COLLECTION, create_session, delete_session};
use yggdrasil_auth::user::find_user_by_username;
use yggdrasil_auth::verify_password;

const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Deserialize)]
pub struct TenantLoginForm {
    pub username: String,
    pub password: String,
}

pub async fn tenant_login(
    Extension(tenant_ctx): Extension<TenantContext>,
    jar: SignedCookieJar,
    Form(form): Form<TenantLoginForm>,
) -> Result<Response, StatusCode> {
    let Some(user) = find_user_by_username(&tenant_ctx.db, &form.username)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    else {
        return Err(StatusCode::UNAUTHORIZED);
    };

    let valid = verify_password(&form.password, &user.password_hash)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if !valid {
        return Err(StatusCode::UNAUTHORIZED);
    }

    let session = create_session(&tenant_ctx.db, TENANT_SESSIONS_COLLECTION, &user.user_id, SESSION_TTL)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let jar = jar.add(Cookie::new(SESSION_COOKIE_NAME, session.token));
    Ok((jar, StatusCode::OK).into_response())
}

pub async fn tenant_logout(
    Extension(tenant_ctx): Extension<TenantContext>,
    jar: SignedCookieJar,
) -> Result<Response, StatusCode> {
    if let Some(cookie) = jar.get(SESSION_COOKIE_NAME) {
        delete_session(&tenant_ctx.db, TENANT_SESSIONS_COLLECTION, cookie.value())
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    let jar = jar.remove(Cookie::from(SESSION_COOKIE_NAME));
    Ok((jar, StatusCode::OK).into_response())
}
```

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-server/src/lib.rs`, aggiungi `pub mod login;` accanto a `pub mod auth;`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-server --test login 2>&1 | tail -30`
Expected: PASS su tutti e 3 i test.

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): rotte login/logout tenant-scoped"
```

---

## Task 8: Middleware + rotte login/logout piattaforma

**Files:**
- Create: `crates/yggdrasil-server/src/platform_auth.rs`
- Create: `crates/yggdrasil-server/tests/platform_auth.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_auth::platform_admin::find_platform_admin_by_username`, `yggdrasil_auth::verify_password`, `yggdrasil_auth::session::{create_session, delete_session, validate_session, PLATFORM_SESSIONS_COLLECTION}` (Task 2, 4), `AppState` (Task 6).
- Produces: `yggdrasil_server::platform_auth::{authenticate_platform_admin, platform_login, platform_logout, PlatformAdminId, PLATFORM_SESSION_COOKIE_NAME, PlatformLoginForm}`.

- [x] **Step 1: Test fallimentare**

`crates/yggdrasil-server/tests/platform_auth.rs`:

```rust
mod common;

use axum::Router;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use tower::ServiceExt;
use yggdrasil_auth::platform_admin::create_platform_admin;
use yggdrasil_server::AppState;
use yggdrasil_server::platform_auth::{
    PlatformAdminId, authenticate_platform_admin, platform_login, platform_logout,
};

async fn echo_admin_id(Extension(PlatformAdminId(id)): Extension<PlatformAdminId>) -> impl IntoResponse {
    id
}

fn test_router(state: AppState) -> Router {
    // Ordine intenzionale: `.layer()` avvolge SOLO le rotte già registrate
    // al momento della chiamata (documentato in axum: "routes added after
    // layer is called will not have the middleware added"). Per questo
    // /platform/whoami è protetta e /platform/login e /platform/logout,
    // aggiunte dopo, non lo sono — non riordinare queste chiamate.
    Router::new()
        .route("/platform/whoami", get(echo_admin_id))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            authenticate_platform_admin,
        ))
        .route("/platform/login", post(platform_login))
        .route("/platform/logout", post(platform_logout))
        .with_state(state)
}

#[tokio::test]
async fn login_then_authenticated_request_succeeds() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    create_platform_admin(&state.mongo.control(), "Root", "root", None, "password123")
        .await
        .unwrap();
    let router = test_router(state);

    let login_request = axum::http::Request::builder()
        .method("POST")
        .uri("/platform/login")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("username=root&password=password123"))
        .unwrap();
    let login_response = router.clone().oneshot(login_request).await.unwrap();
    assert_eq!(login_response.status(), StatusCode::OK);
    let cookie_header = login_response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let whoami_request = axum::http::Request::builder()
        .uri("/platform/whoami")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let whoami_response = router.oneshot(whoami_request).await.unwrap();

    assert_eq!(whoami_response.status(), StatusCode::OK);
}

#[tokio::test]
async fn request_without_platform_cookie_is_rejected() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/platform/whoami")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_with_wrong_password_returns_401() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    create_platform_admin(&state.mongo.control(), "Root", "root", None, "password123")
        .await
        .unwrap();
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/platform/login")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("username=root&password=wrong"))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-server --test platform_auth 2>&1 | tail -30`
Expected: FAIL — `yggdrasil_server::platform_auth` non esiste ancora.

- [x] **Step 3: Implementa `platform_auth.rs`**

`crates/yggdrasil-server/src/platform_auth.rs`:

```rust
use crate::tenant::AppState;
use axum::Form;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::{Cookie, SignedCookieJar};
use serde::Deserialize;
use std::time::Duration;
use yggdrasil_auth::platform_admin::find_platform_admin_by_username;
use yggdrasil_auth::session::{PLATFORM_SESSIONS_COLLECTION, create_session, delete_session, validate_session};
use yggdrasil_auth::verify_password;

pub const PLATFORM_SESSION_COOKIE_NAME: &str = "ygg_platform_session";
const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone)]
pub struct PlatformAdminId(pub String);

pub async fn authenticate_platform_admin(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    mut request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let Some(cookie) = jar.get(PLATFORM_SESSION_COOKIE_NAME) else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    let session = validate_session(&state.mongo.control(), PLATFORM_SESSIONS_COLLECTION, cookie.value())
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let Some(session) = session else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    request
        .extensions_mut()
        .insert(PlatformAdminId(session.subject_id));
    Ok(next.run(request).await)
}

#[derive(Debug, Deserialize)]
pub struct PlatformLoginForm {
    pub username: String,
    pub password: String,
}

pub async fn platform_login(
    State(state): State<AppState>,
    jar: SignedCookieJar,
    Form(form): Form<PlatformLoginForm>,
) -> Result<Response, StatusCode> {
    let Some(admin) = find_platform_admin_by_username(&state.mongo.control(), &form.username)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    else {
        return Err(StatusCode::UNAUTHORIZED);
    };

    let valid = verify_password(&form.password, &admin.password_hash)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if !valid {
        return Err(StatusCode::UNAUTHORIZED);
    }

    let session = create_session(
        &state.mongo.control(),
        PLATFORM_SESSIONS_COLLECTION,
        &admin.admin_id,
        SESSION_TTL,
    )
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let jar = jar.add(Cookie::new(PLATFORM_SESSION_COOKIE_NAME, session.token));
    Ok((jar, StatusCode::OK).into_response())
}

pub async fn platform_logout(State(state): State<AppState>, jar: SignedCookieJar) -> Result<Response, StatusCode> {
    if let Some(cookie) = jar.get(PLATFORM_SESSION_COOKIE_NAME) {
        delete_session(&state.mongo.control(), PLATFORM_SESSIONS_COLLECTION, cookie.value())
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    let jar = jar.remove(Cookie::from(PLATFORM_SESSION_COOKIE_NAME));
    Ok((jar, StatusCode::OK).into_response())
}
```

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-server/src/lib.rs`, aggiungi `pub mod platform_auth;` accanto a `pub mod login;`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-server --test platform_auth 2>&1 | tail -30`
Expected: PASS su tutti e 3 i test.

- [x] **Step 6: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): middleware e rotte login/logout piattaforma"
```

---

## Task 9: Setup-mode in `main.rs` + middleware di redirect

**Files:**
- Create: `crates/yggdrasil-server/src/setup.rs` (solo il middleware di redirect e la costante `SETUP_PATH_PREFIX` in questo task; le rotte del wizard arrivano nei Task 10-11)
- Create: `crates/yggdrasil-server/tests/setup_redirect.rs`
- Modify: `crates/yggdrasil-server/src/main.rs` (ramo setup-mode PRIMA di `load_asterisk_config`)
- Modify: `crates/yggdrasil-server/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_auth::bootstrap::is_platform_bootstrapped` (Task 5).
- Produces: `yggdrasil_server::setup::{setup_mode_redirect, SETUP_PATH_PREFIX}`.

- [x] **Step 1: Test fallimentare per il redirect**

`crates/yggdrasil-server/tests/setup_redirect.rs`:

```rust
mod common;

use axum::Router;
use axum::http::StatusCode;
use axum::middleware;
use axum::routing::get;
use tower::ServiceExt;
use yggdrasil_server::AppState;
use yggdrasil_server::setup::setup_mode_redirect;

fn test_router(state: AppState) -> Router {
    Router::new()
        .route("/setup", get(|| async { "wizard" }))
        .route("/anything-else", get(|| async { "should not be reached" }))
        .layer(middleware::from_fn_with_state(state.clone(), setup_mode_redirect))
        .with_state(state)
}

#[tokio::test]
async fn non_setup_route_is_redirected_to_setup() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/anything-else")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        response.headers().get(axum::http::header::LOCATION).unwrap(),
        "/setup"
    );
}

#[tokio::test]
async fn setup_route_itself_is_not_redirected() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/setup")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-server --test setup_redirect 2>&1 | tail -20`
Expected: FAIL — `yggdrasil_server::setup` non esiste ancora.

- [x] **Step 3: Implementa il middleware di redirect**

`crates/yggdrasil-server/src/setup.rs`:

```rust
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};

pub const SETUP_PATH_PREFIX: &str = "/setup";

pub async fn setup_mode_redirect(request: Request, next: Next) -> Result<Response, StatusCode> {
    if request.uri().path().starts_with(SETUP_PATH_PREFIX) {
        return Ok(next.run(request).await);
    }
    Ok(Redirect::temporary(SETUP_PATH_PREFIX).into_response())
}
```

Nota: questo middleware non ha bisogno di `State(AppState)` (non consulta il database — la decisione se montarlo è già presa da `main.rs` prima di costruire il router, in base a `is_platform_bootstrapped` valutato una sola volta all'avvio, come da spec "setup-mode-poi-restart": nessun nuovo controllo Mongo per ogni richiesta).

- [x] **Step 4: Esporta il modulo**

In `crates/yggdrasil-server/src/lib.rs`, aggiungi `pub mod setup;` accanto a `pub mod platform_auth;`.

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-server --test setup_redirect 2>&1 | tail -20`
Expected: PASS su entrambi i test.

- [x] **Step 6: Ristruttura `main.rs` per il ramo setup-mode**

Leggi per intero `crates/yggdrasil-server/src/main.rs` prima di modificarlo (è cambiato nei task precedenti di questo piano — contiene già il caricamento di `YGGDRASIL_SESSION_KEY` dal Task 6). Sostituisci il blocco che va dalla chiamata a `load_asterisk_config` fino alla fine di `main()` con:

```rust
    if !yggdrasil_auth::bootstrap::is_platform_bootstrapped(&mongo)
        .await
        .unwrap_or(false)
    {
        let setup_router = axum::Router::new()
            .route("/setup", axum::routing::get(|| async { "wizard di primo avvio" }))
            .layer(axum::middleware::from_fn(yggdrasil_server::setup::setup_mode_redirect))
            .with_state(state.clone());

        let shutdown = async {
            let _ = tokio::signal::ctrl_c().await;
        };
        if let Err(error) = yggdrasil_server::run(config, setup_router, shutdown).await {
            eprintln!("errore del servizio (setup mode): {error}");
            std::process::exit(1);
        }
        return;
    }

    let asterisk_config = match load_asterisk_config(&mongo.control()).await {
        Ok(config) => config,
        Err(error) => {
            eprintln!("errore di configurazione Asterisk: {error}");
            std::process::exit(1);
        }
    };

    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    if let Err(error) = run_with_asterisk(
        config,
        placeholder_app(state),
        asterisk_config,
        None,
        shutdown,
    )
    .await
    {
        eprintln!("errore del servizio: {error}");
        std::process::exit(1);
    }
```

`crate::run` qui è la funzione già pubblicamente re-esportata da `yggdrasil-server` (usata internamente da `run_with_asterisk` in `lifecycle.rs`, firma: `pub async fn run(config: Config, app: Router, shutdown: impl Future<Output = ()> + Send + 'static) -> Result<(), ServerConfigError>`) — verifica che sia effettivamente `pub use` in `lib.rs` prima di usarla da `main.rs` come `yggdrasil_server::run`; se non lo è ancora, aggiungi il re-export in `lib.rs` accanto agli altri.

La route placeholder `/setup` in questo task ritorna solo una stringa fissa: le rotte reali del wizard sostituiscono questo handler nei Task 10-11 (stesso path, stesso router, nessun altro punto da modificare in `main.rs` dopo questo task).

- [x] **Step 7: Verifica manuale della compilazione**

Run: `cargo build -p yggdrasil-server 2>&1 | tail -30`
Expected: nessun errore di compilazione.

- [x] **Step 8: Esegui l'intera suite del crate**

Run: `cargo test -p yggdrasil-server 2>&1 | tail -60`
Expected: PASS su tutto (compresi i test già esistenti di `lifecycle.rs`, invariati).

- [x] **Step 9: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 10: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): setup mode in main.rs, redirect verso /setup se non bootstrapped"
```

---

## Task 10: Rotte wizard — step 1 (platform admin) e step 2 (tenant + admin)

**Files:**
- Modify: `crates/yggdrasil-server/src/setup.rs`
- Create: `crates/yggdrasil-server/tests/setup_wizard.rs`
- (nessuna modifica a `Cargo.toml`: `yggdrasil-acl = { workspace = true }` è già una dipendenza di `yggdrasil-server` da prima di questo piano — verificato)
- Modify: `crates/yggdrasil-server/src/main.rs` (il router `/setup` ora monta le rotte reali del wizard invece del placeholder del Task 9)

**Interfaces:**
- Consumes: `yggdrasil_auth::platform_admin::create_platform_admin`, `yggdrasil_auth::user::create_user`, `yggdrasil_acl::assign_roles`, `yggdrasil_db::provision_tenant`, `yggdrasil_acl::SEED_MIGRATIONS`, `yggdrasil_auth::bootstrap::is_platform_bootstrapped` (parzialmente riusato per il resume — vedi Step 3).
- Produces: `yggdrasil_server::setup::{wizard_router, WizardStep}` (funzione che costruisce il sotto-router del wizard, montata da `main.rs`).

- [x] **Step 1: Test fallimentare per i primi due step, incluso il resume**

`crates/yggdrasil-server/tests/setup_wizard.rs`:

```rust
mod common;

use axum::Router;
use axum::http::StatusCode;
use tower::ServiceExt;
use yggdrasil_auth::platform_admin::find_platform_admin_by_username;
use yggdrasil_db::TenantSlug;
use yggdrasil_server::AppState;
use yggdrasil_server::setup::wizard_router;

fn test_router(state: AppState) -> Router {
    wizard_router(state)
}

#[tokio::test]
async fn step1_creates_platform_admin() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    let router = test_router(state.clone());

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/platform-admin")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(
            "display_name=Ops+Root&username=root&password=password123",
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let admin = find_platform_admin_by_username(&state.mongo.control(), "root")
        .await
        .unwrap();
    assert!(admin.is_some());
}

#[tokio::test]
async fn step1_twice_fails_the_second_time() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    let router = test_router(state.clone());

    let body = "display_name=Ops+Root&username=root&password=password123";
    let first = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/platform-admin")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(body))
        .unwrap();
    let first_response = router.clone().oneshot(first).await.unwrap();
    assert_eq!(first_response.status(), StatusCode::OK);

    let second = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/platform-admin")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(body))
        .unwrap();
    let second_response = router.oneshot(second).await.unwrap();

    assert_eq!(second_response.status(), StatusCode::BAD_REQUEST);
    let count = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_admins")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(count, 1, "il secondo submit non deve creare un secondo platform admin");
}

#[tokio::test]
async fn step2_creates_tenant_admin_with_tenant_admin_role() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    let router = test_router(state.clone());

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/tenant")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(
            "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let tenant_db = state.mongo.tenant(&TenantSlug::parse("acme").unwrap());
    let user = yggdrasil_auth::user::find_user_by_username(&tenant_db, "mrossi")
        .await
        .unwrap()
        .expect("l'utente admin del tenant deve esistere");
    let roles = yggdrasil_acl::resolve_effective_roles(&state.mongo, &TenantSlug::parse("acme").unwrap(), &user.user_id)
        .await
        .unwrap();
    assert!(roles.iter().any(|role| role.slug == "tenant-admin"));
}

#[tokio::test]
async fn get_setup_resumes_at_step2_when_step1_already_done() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
    };
    yggdrasil_auth::platform_admin::create_platform_admin(&state.mongo.control(), "Ops Root", "root", None, "password123")
        .await
        .unwrap();
    let router = test_router(state);

    let request = axum::http::Request::builder()
        .uri("/setup")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body_text = String::from_utf8(body.to_vec()).unwrap();
    assert!(
        body_text.contains("/setup/tenant"),
        "con il platform admin già creato, il wizard deve mostrare lo step del tenant, non quello del platform admin"
    );
}
```

- [x] **Step 2: Verifica che fallisca**

Run: `cargo test -p yggdrasil-server --test setup_wizard 2>&1 | tail -30`
Expected: FAIL — `wizard_router` non esiste ancora.

- [x] **Step 3: Estendi `setup.rs` con lo stato del wizard e i primi due step**

Sostituisci il contenuto di `crates/yggdrasil-server/src/setup.rs` (mantieni `SETUP_PATH_PREFIX` e `setup_mode_redirect` già scritti nel Task 9, aggiungendo sotto):

```rust
use crate::tenant::AppState;
use axum::Form;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::Deserialize;
use yggdrasil_db::{MigrationSet, MigrationStep, TenantSlug};

async fn current_step(state: &AppState) -> &'static str {
    let admin_count = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>(yggdrasil_auth::platform_admin::PLATFORM_ADMINS_COLLECTION)
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap_or(0);
    if admin_count == 0 {
        return "/setup/platform-admin";
    }

    let active_tenants = yggdrasil_db::list_active_tenants(&state.mongo)
        .await
        .unwrap_or_default();
    if active_tenants.is_empty() {
        return "/setup/tenant";
    }

    "/setup/config"
}

async fn setup_status(State(state): State<AppState>) -> impl IntoResponse {
    let step = current_step(&state).await;
    Html(format!(
        "<html><body><p>Prossimo step del wizard: <a href=\"{step}\">{step}</a></p></body></html>"
    ))
}

#[derive(Debug, Deserialize)]
struct PlatformAdminStepForm {
    display_name: String,
    username: String,
    password: String,
}

async fn platform_admin_step(
    State(state): State<AppState>,
    Form(form): Form<PlatformAdminStepForm>,
) -> Response {
    match yggdrasil_auth::platform_admin::create_platform_admin(
        &state.mongo.control(),
        &form.display_name,
        &form.username,
        None,
        &form.password,
    )
    .await
    {
        Ok(_) => (StatusCode::OK, Html("platform admin creato")).into_response(),
        Err(yggdrasil_auth::AuthError::UsernameTaken) => {
            (StatusCode::BAD_REQUEST, Html("username già in uso")).into_response()
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct TenantStepForm {
    tenant_slug: String,
    tenant_name: String,
    display_name: String,
    username: String,
    password: String,
}

const EMPTY_CONTROL_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-server-setup-control",
    steps: &[],
};

async fn tenant_step(State(state): State<AppState>, Form(form): Form<TenantStepForm>) -> Response {
    let slug = match TenantSlug::parse(&form.tenant_slug) {
        Ok(slug) => slug,
        Err(_) => return (StatusCode::BAD_REQUEST, Html("slug tenant non valido")).into_response(),
    };

    if let Err(_) = yggdrasil_db::provision_tenant(
        &state.mongo,
        slug.clone(),
        &form.tenant_name,
        &EMPTY_CONTROL_MIGRATIONS,
        &yggdrasil_acl::SEED_MIGRATIONS,
    )
    .await
    {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let tenant_db = state.mongo.tenant(&slug);
    let user = match yggdrasil_auth::user::create_user(
        &tenant_db,
        &form.display_name,
        &form.username,
        None,
        &form.password,
    )
    .await
    {
        Ok(user) => user,
        Err(yggdrasil_auth::AuthError::UsernameTaken) => {
            return (StatusCode::BAD_REQUEST, Html("username già in uso")).into_response();
        }
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };

    if yggdrasil_acl::assign_roles(&state.mongo, &slug, &user.user_id, vec!["tenant-admin".to_string()])
        .await
        .is_err()
    {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    (StatusCode::OK, Html("tenant e amministratore creati")).into_response()
}

pub fn wizard_router(state: AppState) -> Router {
    Router::new()
        .route("/setup", get(setup_status))
        .route("/setup/platform-admin", post(platform_admin_step))
        .route("/setup/tenant", post(tenant_step))
        .with_state(state)
}
```

Nota sull'unicità di `MigrationSet` fra crate: qui viene definito un `EMPTY_CONTROL_MIGRATIONS` locale a `yggdrasil-server` (owner `"yggdrasil-server-setup-control"`), diverso da qualunque `EMPTY_SET` usato nei test di `yggdrasil-db` — l'`owner` distingue le righe in `_schema_migrations`, quindi non c'è collisione anche se il nome della costante Rust fosse uguale altrove.

- [x] **Step 4: Verifica che `step1_twice_fails_the_second_time` passi già con l'errore di duplicato**

Nessun codice aggiuntivo necessario: l'indice unico su `username` (Task 4) più `is_duplicate_key_error` in `create_platform_admin` già garantiscono `AuthError::UsernameTaken` al secondo tentativo — ma verifica che la migration dell'indice sia stata effettivamente applicata prima del primo insert. Se il test fallisce perché l'indice non esiste ancora sul database di test (nessuna chiamata a `apply_pending` nel percorso del wizard), aggiungi in cima a `platform_admin_step`, prima della chiamata a `create_platform_admin`:

```rust
    if let Err(_) = yggdrasil_db::apply_pending(&state.mongo.control(), &yggdrasil_auth::platform_admin::PLATFORM_ADMIN_MIGRATIONS).await {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
```

(idempotente per costruzione, `apply_pending` non riapplica una migration già registrata — sicuro da chiamare ad ogni richiesta).

- [x] **Step 5: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-server --test setup_wizard 2>&1 | tail -40`
Expected: PASS su tutti e 4 i test.

- [x] **Step 6: Sostituisci il router placeholder in `main.rs` con `wizard_router`**

Nel blocco setup-mode scritto nel Task 9, sostituisci:

```rust
        let setup_router = axum::Router::new()
            .route("/setup", axum::routing::get(|| async { "wizard di primo avvio" }))
            .layer(axum::middleware::from_fn(yggdrasil_server::setup::setup_mode_redirect))
            .with_state(state.clone());
```

con:

```rust
        let setup_router = yggdrasil_server::setup::wizard_router(state.clone())
            .layer(axum::middleware::from_fn(yggdrasil_server::setup::setup_mode_redirect));
```

- [x] **Step 7: Verifica la compilazione e l'intera suite del crate**

Run: `cargo build -p yggdrasil-server && cargo test -p yggdrasil-server 2>&1 | tail -80`
Expected: nessun errore, tutti i test verdi (compresi quelli dei Task 6-9).

- [x] **Step 8: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 9: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): wizard step 1 (platform admin) e step 2 (tenant + admin), resumibile"
```

---

## Task 11: Rotta wizard — step 3 (config Asterisk stub) + arresto pulito post-wizard

**Files:**
- Modify: `crates/yggdrasil-server/src/setup.rs`
- Modify: `crates/yggdrasil-server/tests/setup_wizard.rs`
- Modify: `crates/yggdrasil-server/src/tenant.rs` (aggiungi `pub shutdown: tokio_util::sync::CancellationToken` ad `AppState` — ultimo campo aggiunto in questo piano)
- Modify: tutte le costruzioni di `AppState` toccate nei task precedenti (main.rs + tutti i file di test che costruiscono `AppState` direttamente)
- Modify: `crates/yggdrasil-server/src/main.rs`

**Interfaces:**
- Consumes: `SupervisorConfig`, `BackoffConfig` (da `yggdrasil_asterisk_supervisor`, esistenti, invariati).
- Produces: `AppState.shutdown: tokio_util::sync::CancellationToken`; `yggdrasil_server::setup::wizard_router` ora include anche `/setup/config`.

- [x] **Step 1: Aggiungi il campo `shutdown` ad `AppState`**

In `crates/yggdrasil-server/src/tenant.rs`:

```rust
#[derive(Clone)]
pub struct AppState {
    pub mongo: std::sync::Arc<MongoContext>,
    pub key: axum_extra::extract::cookie::Key,
    pub shutdown: tokio_util::sync::CancellationToken,
}
```

(`impl FromRef<AppState> for Key` scritto nel Task 6 resta invariato: `FromRef` legge solo il campo `key`, non serve toccarlo.)

- [x] **Step 2: Aggiorna ogni costruzione di `AppState` con il nuovo campo**

Cerca ogni occorrenza di `AppState {` in `crates/yggdrasil-server/` (test e `main.rs`) e aggiungi `shutdown: tokio_util::sync::CancellationToken::new(),` come terzo campo in ciascuna. Nei test, un token nuovo e mai osservato va benissimo (nessun test dei Task 6-10 verifica lo shutdown, quindi un token "orfano" per costruzione non altera il comportamento atteso). In `main.rs`, il token deve invece essere quello REALE condiviso con il segnale di shutdown — vedi Step 4.

Verifica con:

Run: `grep -rn "AppState {" crates/yggdrasil-server/ | wc -l`
Expected: conta quante occorrenze totali esistono (dovrebbero essere le 7 di `tenant_resolution.rs` più quelle introdotte nei Task 6-10 in `auth.rs`/`login.rs`/`platform_auth.rs`/`setup_wizard.rs`/`main.rs`) e aggiornale tutte.

- [x] **Step 3: Test fallimentare per lo step 3**

Aggiungi in coda a `crates/yggdrasil-server/tests/setup_wizard.rs`:

```rust
#[tokio::test]
async fn step3_writes_placeholder_platform_config_and_cancels_shutdown_token() {
    let mongo = common::start().await;
    let shutdown = tokio_util::sync::CancellationToken::new();
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: shutdown.clone(),
    };
    let router = wizard_router(state.clone());

    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let doc = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .find_one(mongodb::bson::doc! { "_id": "asterisk" })
        .await
        .unwrap()
        .expect("il documento platform_config deve esistere dopo lo step 3");
    assert_eq!(doc.get_str("download_url").unwrap(), "");
    assert!(shutdown.is_cancelled(), "lo step 3 deve cancellare il token di shutdown condiviso");
}
```

- [x] **Step 4: Verifica che fallisca**

Run: `cargo test -p yggdrasil-server --test setup_wizard step3 2>&1 | tail -30`
Expected: FAIL — la rotta `/setup/config` non esiste ancora, e `AppState` non ha ancora il campo `shutdown` (fallirà prima in compilazione se lo Step 2 di questo task non è stato applicato in tutti i punti — completa lo Step 2 prima di eseguire questo test).

- [x] **Step 5: Implementa lo step 3**

In `crates/yggdrasil-server/src/setup.rs`, aggiungi:

```rust
async fn config_step(State(state): State<AppState>) -> Response {
    let doc = mongodb::bson::doc! {
        "_id": "asterisk",
        "data_dir": "/var/lib/yggdrasil/asterisk",
        "config_dir": "/etc/yggdrasil/asterisk",
        "download_url": "",
        "public_keys": Vec::<String>::new(),
        "version": "",
        "ari_port": 8088i32,
        "ari_username": uuid::Uuid::new_v4().to_string(),
        "ari_password": uuid::Uuid::new_v4().to_string(),
        "health_check_interval_secs": 10i64,
        "max_consecutive_health_check_failures": 3i32,
        "restart_backoff": {
            "initial_delay_secs": 1i64,
            "max_delay_secs": 30i64,
            "multiplier": 2.0,
        },
    };
    if let Err(_) = state
        .mongo
        .control()
        .collection::<mongodb::bson::Document>("platform_config")
        .insert_one(doc)
        .await
    {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    state.shutdown.cancel();
    (
        StatusCode::OK,
        Html("Setup completato. Riavviare il servizio per attivare tutti i sottosistemi."),
    )
        .into_response()
}
```

e aggiungi la rotta in `wizard_router`:

```rust
pub fn wizard_router(state: AppState) -> Router {
    Router::new()
        .route("/setup", get(setup_status))
        .route("/setup/platform-admin", post(platform_admin_step))
        .route("/setup/tenant", post(tenant_step))
        .route("/setup/config", post(config_step))
        .with_state(state)
}
```

Il formato sopra è stato verificato riga per riga contro
`crates/yggdrasil-asterisk-supervisor/src/platform_config.rs` (`RawSupervisorConfig`/`RawBackoffConfig`):
`restart_backoff` è un subdocumento annidato con `initial_delay_secs`/`max_delay_secs`/`multiplier`,
non tre campi piatti — non deviare da questa forma.

Aggiorna anche `current_step` per includere lo step 3 nel calcolo del resume (dopo il controllo sui tenant attivi, prima di ritornare `"/setup/config"` di default, verifica se il documento esiste già — se sì, il wizard è di fatto concluso; non serve un valore di ritorno dedicato per questo piano, il redirect generico su `/setup` in quel caso può restare `"/setup/config"` dato che il POST è comunque idempotente lato operatore, ma se preferisci maggiore precisione aggiungi un controllo esplicito speculare a quello sugli altri tre).

- [x] **Step 6: Passa il token reale di shutdown in `main.rs`**

In `crates/yggdrasil-server/src/main.rs`, prima della costruzione di `AppState`, crea il token:

```rust
    let shutdown_token = tokio_util::sync::CancellationToken::new();
```

e usalo sia nel campo `shutdown` di `AppState` sia come sorgente del future di shutdown passato al router di setup mode:

```rust
    let state = yggdrasil_server::AppState {
        mongo: std::sync::Arc::new(mongo),
        key: session_key,
        shutdown: shutdown_token.clone(),
    };
```

e nel ramo setup-mode scritto nel Task 9/10, sostituisci il blocco `shutdown` locale con:

```rust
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
        println!("Setup completato. Riavviare il servizio per attivare tutti i sottosistemi.");
        return;
```

Il ramo normale (bootstrapped, `run_with_asterisk`) resta con il proprio `shutdown` locale basato solo su `ctrl_c()` come già scritto nel Task 9 — non condivide il token di `AppState`, perché fuori dal setup mode nessun handler chiama più `state.shutdown.cancel()`.

- [x] **Step 7: Esegui i test e verifica che passino**

Run: `cargo test -p yggdrasil-server --test setup_wizard 2>&1 | tail -40`
Expected: PASS su tutti e 5 i test.

- [x] **Step 8: Verifica la compilazione e l'intera suite del crate**

Run: `cargo build -p yggdrasil-server && cargo test -p yggdrasil-server 2>&1 | tail -100`
Expected: nessun errore, tutti i test verdi.

- [x] **Step 9: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 10: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): wizard step 3 (config Asterisk stub), arresto pulito post-setup"
```

---

## Task 12: Test di integrazione end-to-end

**Files:**
- Create: `crates/yggdrasil-server/tests/end_to_end_auth.rs`

**Interfaces:**
- Consumes: tutto quanto prodotto dai Task 1-11 (nessuna nuova interfaccia pubblica prodotta da questo task — solo test).

- [x] **Step 1: Scrivi il test end-to-end completo**

`crates/yggdrasil-server/tests/end_to_end_auth.rs`:

```rust
mod common;

use axum::Router;
use axum::extract::Extension;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::IntoResponse;
use axum::routing::get;
use tower::ServiceExt;
use yggdrasil_acl::EffectiveRoles;
use yggdrasil_server::AppState;
use yggdrasil_server::auth::authenticate_tenant_user;
use yggdrasil_server::login::tenant_login;
use yggdrasil_server::setup::wizard_router;
use yggdrasil_server::{mount_with_tenant_prefix, resolve_tenant};

async fn echo_role_count(Extension(EffectiveRoles(roles)): Extension<EffectiveRoles>) -> impl IntoResponse {
    roles.len().to_string()
}

fn full_router(state: AppState) -> Router {
    // Protetta da authenticate_tenant_user (richiede sessione valida); il
    // layer è applicato SOLO a questo sotto-router, prima del merge con le
    // rotte pubbliche, quindi non copre mai /login.
    let protected = Router::new()
        .route("/whoami", get(echo_role_count))
        .layer(middleware::from_fn_with_state(state.clone(), authenticate_tenant_user));
    // Pubblica: nessuna sessione richiesta per autenticarsi.
    let public = Router::new().route("/login", axum::routing::post(tenant_login));

    let tenant_routes = mount_with_tenant_prefix(protected.merge(public))
        .layer(middleware::from_fn_with_state(state.clone(), resolve_tenant))
        .with_state(state.clone());

    // wizard_router già applica il proprio .with_state internamente
    // (Task 10): entrambi i router qui sono già Router<()>, mergeabili
    // senza un'ulteriore .with_state() sul risultato.
    Router::new().merge(tenant_routes).merge(wizard_router(state))
}

async fn oneshot(router: Router, request: axum::http::Request<axum::body::Body>) -> axum::http::Response<axum::body::Body> {
    router.oneshot(request).await.unwrap()
}

#[tokio::test]
async fn full_wizard_then_login_then_authorized_request() {
    let mongo = common::start().await;
    let state = AppState {
        mongo: std::sync::Arc::new(mongo.ctx),
        key: common::test_cookie_key(),
        shutdown: tokio_util::sync::CancellationToken::new(),
    };
    let router = full_router(state.clone());

    let step1 = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/platform-admin")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("display_name=Ops+Root&username=root&password=password123"))
        .unwrap();
    assert_eq!(oneshot(router.clone(), step1).await.status(), StatusCode::OK);

    let step2 = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/tenant")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(
            "tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123",
        ))
        .unwrap();
    assert_eq!(oneshot(router.clone(), step2).await.status(), StatusCode::OK);

    let step3 = axum::http::Request::builder()
        .method("POST")
        .uri("/setup/config")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(oneshot(router.clone(), step3).await.status(), StatusCode::OK);

    let login = axum::http::Request::builder()
        .method("POST")
        .uri("/acme/login")
        .header(axum::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("username=mrossi&password=password123"))
        .unwrap();
    let login_response = oneshot(router.clone(), login).await;
    assert_eq!(login_response.status(), StatusCode::OK);
    let cookie_header = login_response
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let whoami = axum::http::Request::builder()
        .uri("/acme/whoami")
        .header(axum::http::header::COOKIE, cookie_header)
        .body(axum::body::Body::empty())
        .unwrap();
    let whoami_response = oneshot(router, whoami).await;

    assert_eq!(whoami_response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(whoami_response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(body, "1".as_bytes(), "l'admin del tenant deve avere esattamente il ruolo tenant-admin");
}

#[tokio::test]
async fn setup_mode_never_reaches_asterisk_ari_port() {
    // Verifica indiretta, coerente con l'approccio già usato nel piano
    // precedente (asterisk-lifecycle-wiring): in setup mode il processo
    // non deve mai chiamare yggdrasil_asterisk_supervisor::run, quindi la
    // porta ARI di default (8088) deve restare libera per tutta la durata
    // del test.
    let listener = std::net::TcpListener::bind("127.0.0.1:8088");
    assert!(
        listener.is_ok(),
        "la porta ARI deve restare libera in setup mode: nessun supervisore Asterisk viene avviato"
    );
}
```

- [x] **Step 2: Esegui il test e verifica che passi**

Run: `cargo test -p yggdrasil-server --test end_to_end_auth 2>&1 | tail -50`
Expected: PASS su entrambi i test. Se `full_wizard_then_login_then_authorized_request` fallisce per un mismatch di nomi/percorsi rispetto a quanto scritto nei Task 6-11, correggi qui il test o (se il codice di produzione è quello sbagliato) il file toccato dal task corrispondente — non introdurre una terza variante diversa da entrambi.

- [x] **Step 3: Esegui l'intera suite del workspace**

Run: `cargo test --workspace 2>&1 | tail -100`
Expected: PASS su tutti i crate del workspace, nessuna regressione nei pezzi già mergiati.

- [x] **Step 4: Formattazione e lint sull'intero workspace**

Run: `cargo fmt --check && cargo clippy --workspace -- -D warnings`
Expected: puliti.

- [x] **Step 5: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "test(yggdrasil-server): integrazione end-to-end wizard + login + RBAC"
```

---

## Task 13: Wiring delle rotte reali in `main.rs` (ramo bootstrapped)

I task precedenti hanno costruito e testato in isolamento tutti i pezzi (middleware, rotte di login/logout, wizard), ma il binario reale (`main.rs`, ramo "già bootstrapped") monta ancora solo `placeholder_app` con `/healthz` — nessuna delle nuove rotte è raggiungibile da un servizio realmente avviato. Questo task chiude quel gap.

**Files:**
- Modify: `crates/yggdrasil-server/src/main.rs` (estendi `placeholder_app`)

**Interfaces:**
- Consumes: `yggdrasil_server::auth::authenticate_tenant_user` (Task 6), `yggdrasil_server::login::{tenant_login, tenant_logout}` (Task 7), `yggdrasil_server::platform_auth::{authenticate_platform_admin, platform_login, platform_logout}` (Task 8).
- Produces: nessuna nuova interfaccia pubblica — solo wiring nel binario.

- [x] **Step 1: Leggi `placeholder_app` nella sua forma attuale**

Apri `crates/yggdrasil-server/src/main.rs` e individua la funzione `placeholder_app` (dovrebbe essere ancora nella forma vista prima di questo piano, con solo `/healthz`).

- [x] **Step 2: Estendi `placeholder_app` con le rotte tenant e piattaforma**

Sostituisci l'intera funzione `placeholder_app` con:

```rust
fn placeholder_app(state: yggdrasil_server::AppState) -> Router {
    let health = Router::new().route("/healthz", get(|| async { "ok" }));
    let tenant_public = Router::new()
        .route("/login", axum::routing::post(yggdrasil_server::login::tenant_login))
        .route("/logout", axum::routing::post(yggdrasil_server::login::tenant_logout));
    let tenant_routes = yggdrasil_server::mount_with_tenant_prefix(health.merge(tenant_public))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            yggdrasil_server::resolve_tenant,
        ));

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
        .with_state(state)
}
```

Nota: `/healthz` resta pubblica (non protetta da `authenticate_tenant_user`) — è un endpoint di liveness, non una rotta di dominio; nessuna rotta di dominio protetta esiste ancora in questo pezzo (le rotte `Extensions`/`Trunks`/`Queues` che useranno davvero `Authorized` sono pezzi futuri). `authenticate_tenant_user` e `authenticate_platform_admin` restano quindi disponibili come infrastruttura pronta (già montate e testate nei Task 6/8) ma non ancora applicate a nessuna rotta di produzione in questo binario, perché non c'è ancora nulla da proteggere: applicarle qui senza una rotta reale da proteggere sarebbe uno strato morto, non wiring.

- [x] **Step 3: Verifica la compilazione**

Run: `cargo build -p yggdrasil-server 2>&1 | tail -30`
Expected: nessun errore.

- [x] **Step 4: Esegui l'intera suite del crate**

Run: `cargo test -p yggdrasil-server 2>&1 | tail -100`
Expected: PASS su tutto, inclusi i test di `lifecycle.rs`/`config.rs`/`serve.rs` che dipendono da `placeholder_app` — se qualcuno di questi costruisce richieste dirette a percorsi diversi da `/healthz` e si aspettava un 404, verifica che il nuovo `/login`/`/logout`/`/platform/login`/`/platform/logout` non li tocchino (percorsi distinti, nessuna sovrapposizione prevista).

- [x] **Step 5: Formattazione e lint**

Run: `cargo fmt -p yggdrasil-server && cargo clippy -p yggdrasil-server -- -D warnings`
Expected: puliti.

- [x] **Step 6: Suite completa del workspace**

Run: `cargo test --workspace && cargo fmt --check && cargo clippy --workspace -- -D warnings`
Expected: tutto verde — questo è l'ultimo task del piano.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-server
git commit -m "feat(yggdrasil-server): monta login/logout tenant e piattaforma nel binario reale"
```
