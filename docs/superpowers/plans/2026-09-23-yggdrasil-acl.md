# yggdrasil-acl Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implementare il crate `yggdrasil-acl`: RBAC esplicito con modello modulo+livello (Kalliope), risoluzione multi-ruolo, config-lock, ruoli built-in `tenant-admin`/`privacy-admin`, dichiarazione permesso esplicita per route con inventario compile-time e importer, estrattore Axum, `platform-breakglass`.

**Architecture:** Domini puri (Module/Level/Role/RoleAssignment/effective_level, Lock/can_override) senza dipendenze da Mongo, testabili senza container. Persistenza (ruoli built-in via migrazione, import permessi, breakglass) tramite `yggdrasil-db` (`MongoContext`, `MigrationSet`/`apply_pending`, owner `"yggdrasil-acl"`). Estrattore Axum (`Authorized`) basato su `axum::Extension` per il valore richiesto e per i ruoli effettivi risolti a monte — nessun generic/const-generic, stabile su Rust corrente.

**Tech Stack:** Rust edition 2024, `yggdrasil-db` (path), `mongodb`, `serde`, `thiserror`, `futures` (centralizzati in `[workspace.dependencies]` da questo piano), `inventory` (registro compile-time), `axum` + `http` (estrattore), `tower` (dev, solo test), `testcontainers-modules`/`tokio` (dev, test integrazione).

**Spec:** `docs/superpowers/specs/2026-09-23-yggdrasil-acl-design.md`

## Global Constraints

- Edizione Rust 2024, licenza MIT, nessun supporto macOS — solo Linux.
- **Nessuna chiave di permesso è mai derivata da un nome di funzione/modulo/route.** Ogni dichiarazione di permesso passa `Module`/`Level`/etichette come valori espliciti scritti dallo sviluppatore.
- Nessun `unwrap()`/`panic!()` su errori di rete/driver Mongo nel codice di libreria (`src/`) — sempre propagati come `AclError`.
- `effective_level(roles, module)` = **massimo** tra i livelli concessi dai ruoli assegnati per quel modulo (mai somma, mai il livello dell'ultimo ruolo).
- `can_override(priority, lock)` = `priority >= lock.locked_by_priority`.
- **Nessuna riga `Co-Authored-By`, nessun riferimento a Claude/Anthropic, in nessun messaggio di commit.** Ogni comando `git commit -m "..."` in questo piano usa SOLO il messaggio mostrato, senza trailer di attribuzione.
- Ogni task termina con `cargo test -p yggdrasil-acl` verde, `cargo fmt -p yggdrasil-acl -- --check` pulito, `cargo clippy -p yggdrasil-acl --all-targets -- -D warnings` pulito, PRIMA del commit (lezione dal piano `yggdrasil-db`: un task lì ha lasciato drift `fmt` non rilevato dall'implementer, poi corretto in un fix round).
- Ogni file `tests/*.rs` con `mod common;` richiede che `tests/common/mod.rs` esista (Task 6) — i task successivi che lo usano lo riusano, non lo riscrivono.

---

## File Structure

```
Cargo.toml                              # [workspace.dependencies] centralizzate (Task 1)
crates/yggdrasil-db/Cargo.toml          # migrato a workspace deps (Task 1)
crates/yggdrasil-acl/
├── Cargo.toml                          # dipendenze (Task 1)
├── src/
│   ├── lib.rs                          # moduli + re-export (Task 1, completato Task 10)
│   ├── error.rs                        # AclError (Task 2)
│   ├── module.rs                       # Module, Level (Task 3)
│   ├── role.rs                         # Role, GrantEntry, RoleAssignment, effective_level (Task 4)
│   ├── lock.rs                         # Lock, can_override (Task 5)
│   ├── seed.rs                         # MigrationSet ruoli built-in (Task 6)
│   ├── permission.rs                   # PermissionDeclaration, inventory, import_permissions (Task 7)
│   ├── extractor.rs                    # Authorized, EffectiveRoles, AclRejection (Task 8)
│   └── breakglass.rs                   # BreakglassGrant/Scope, activate/authorize/is_elevated (Task 9)
└── tests/
    ├── common/
    │   └── mod.rs                      # fixture Mongo (Task 6, stesso pattern di yggdrasil-db)
    ├── role.rs                         # test effective_level (Task 4)
    ├── lock.rs                         # test can_override (Task 5)
    ├── seed.rs                         # test seed ruoli built-in contro Mongo reale (Task 6)
    ├── permission.rs                   # test import_permissions contro Mongo reale (Task 7)
    ├── extractor.rs                    # app Axum giocattolo, test 200/403 (Task 8)
    └── breakglass.rs                   # test activate/authorize/is_elevated (Task 9)
```

---

### Task 1: Centralizza dipendenze condivise + scaffold crate

**Files:**
- Modify: `Cargo.toml` (root)
- Modify: `crates/yggdrasil-db/Cargo.toml`
- Create: `crates/yggdrasil-acl/Cargo.toml`
- Create: `crates/yggdrasil-acl/src/lib.rs`

**Interfaces:**
- Produces: `[workspace.dependencies]` per `mongodb`, `serde`, `thiserror`, `futures`, usate da entrambi i crate con `{ workspace = true }`.

Questo task chiude anche un item di backlog lasciato dalla review finale di `yggdrasil-db` ("centralizzare le versioni delle dipendenze prima che un secondo crate le duplichi") — `yggdrasil-acl` è quel secondo crate.

- [x] **Step 1: Verifica le versioni correnti in `crates/yggdrasil-db/Cargo.toml`**

Run: `cat crates/yggdrasil-db/Cargo.toml`
Annota le versioni esatte di `mongodb`, `serde`, `thiserror`, `futures` (dependencies, non dev-dependencies) — serviranno per popolare `[workspace.dependencies]` con lo stesso valore, senza bump involontari.

- [x] **Step 2: Aggiungi `[workspace.dependencies]` alla root `Cargo.toml`**

Apri `Cargo.toml` (root) e aggiungi, subito dopo il blocco `[workspace.package]` già esistente, un nuovo blocco (usa le versioni annotate allo Step 1 al posto di quelle indicative qui sotto):

```toml
[workspace.dependencies]
mongodb = "3.9"
serde = { version = "1.0", features = ["derive"] }
thiserror = "2.0"
futures = "0.3"
```

- [x] **Step 3: Migra `crates/yggdrasil-db/Cargo.toml` a usare le dipendenze di workspace**

Sostituisci, nel blocco `[dependencies]` di `crates/yggdrasil-db/Cargo.toml`, le righe `mongodb = "..."`, `futures = "..."`, `thiserror = "..."`, `serde = { ... }` con:

```toml
mongodb = { workspace = true }
futures = { workspace = true }
thiserror = { workspace = true }
serde = { workspace = true }
```

(Le dev-dependencies di `yggdrasil-db`, `tokio` e `testcontainers-modules`, restano come sono — non sono condivise da questo task, non toccarle.)

- [x] **Step 4: Verifica che `yggdrasil-db` compili ancora e i suoi test passino**

Run: `cargo test -p yggdrasil-db`
Expected: PASS, stesso numero di test di prima (31). Se cambia una versione risolta in `Cargo.lock` in modo da rompere qualcosa, NON forzare un downgrade manuale: indaga l'errore di compilazione prima di proseguire (non dovrebbe succedere, dato che si sta solo spostando la dichiarazione della versione, non cambiandola).

- [x] **Step 5: Crea `crates/yggdrasil-acl/Cargo.toml`**

```toml
[package]
name = "yggdrasil-acl"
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
```

- [x] **Step 6: Aggiungi `axum`, `http`, `inventory`**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
cargo add axum --package yggdrasil-acl
cargo add http --package yggdrasil-acl
cargo add inventory --package yggdrasil-acl
cargo add tokio --package yggdrasil-acl --dev --features macros,rt-multi-thread
cargo add tower --package yggdrasil-acl --dev --features util
cargo add testcontainers-modules --package yggdrasil-acl --dev --features mongo
```

- [x] **Step 7: Crea `crates/yggdrasil-acl/src/lib.rs` minimo**

```rust
//! RBAC esplicito per Yggdrasil PBX — vedi
//! `docs/superpowers/specs/2026-09-23-yggdrasil-acl-design.md`.
```

- [x] **Step 8: Verifica che il workspace compili**

Run: `cargo build --workspace`
Expected: successo.

- [x] **Step 9: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add Cargo.toml Cargo.lock crates/yggdrasil-db/Cargo.toml crates/yggdrasil-acl/Cargo.toml crates/yggdrasil-acl/src/lib.rs
git commit -m "chore: centralizza dipendenze condivise, scaffold yggdrasil-acl"
```

---

### Task 2: `AclError`

**Files:**
- Create: `crates/yggdrasil-acl/src/error.rs`
- Modify: `crates/yggdrasil-acl/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::DbError`.
- Produces: `pub enum AclError` esportato come `yggdrasil_acl::AclError`, usato da tutti i task successivi.

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-acl/src/error.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakglass_expired_has_fixed_message() {
        let err = AclError::BreakglassExpired;
        assert_eq!(err.to_string(), "il grant breakglass è scaduto");
    }

    #[test]
    fn breakglass_not_authorized_has_fixed_message() {
        let err = AclError::BreakglassNotAuthorized;
        assert_eq!(
            err.to_string(),
            "attivazione --global non autorizzata dalla configurazione"
        );
    }

    #[test]
    fn role_not_found_message_includes_slug() {
        let err = AclError::RoleNotFound("editor".to_string());
        assert_eq!(err.to_string(), "ruolo 'editor' non trovato");
    }
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-acl error::tests`
Expected: FAIL — `AclError` non esiste.

- [x] **Step 3: Implementa `AclError`**

Aggiungi in cima a `crates/yggdrasil-acl/src/error.rs`:

```rust
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AclError {
    #[error("errore dal connection manager MongoDB: {0}")]
    Db(#[from] yggdrasil_db::DbError),

    #[error("permesso negato: modulo {module:?} richiede {required:?}, posseduto {actual:?}")]
    Forbidden {
        module: crate::module::Module,
        required: crate::module::Level,
        actual: crate::module::Level,
    },

    #[error("ruolo '{0}' non trovato")]
    RoleNotFound(String),

    #[error("il grant breakglass è scaduto")]
    BreakglassExpired,

    #[error("attivazione --global non autorizzata dalla configurazione")]
    BreakglassNotAuthorized,
}
```

Aggiorna `crates/yggdrasil-acl/src/lib.rs`:

```rust
//! RBAC esplicito per Yggdrasil PBX — vedi
//! `docs/superpowers/specs/2026-09-23-yggdrasil-acl-design.md`.

mod error;

pub use error::AclError;
```

Nota: `error.rs` referenzia `crate::module::Module`/`crate::module::Level`, che non esistono ancora (arrivano al Task 3) — questo causerà un errore di compilazione atteso. Va bene: nello Step 4 di QUESTO task il modulo `module` non esiste ancora, quindi il test non passerà finché il Task 3 non è completato. **Per questo task, la variante `Forbidden` va scritta ma il suo test va rimandato al Task 3** (dove `Module`/`Level` esisteranno davvero). Per ora:

Aggiungi anche `mod module;` con un file placeholder minimo SOLO per permettere la compilazione:

Crea `crates/yggdrasil-acl/src/module.rs`:

```rust
// Popolato dal Task 3 (Module, Level). Placeholder minimo per permettere
// la compilazione di error.rs, che referenzia questi due tipi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Module {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {}
```

Aggiorna `crates/yggdrasil-acl/src/lib.rs`:

```rust
mod error;
mod module;

pub use error::AclError;
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-acl error::tests`
Expected: PASS (3 test). Il test sulla variante `Forbidden` non è incluso qui apposta (richiede `Module`/`Level` reali, arriva col Task 3).

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-acl -- --check && cargo clippy -p yggdrasil-acl --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-acl/src/error.rs crates/yggdrasil-acl/src/module.rs crates/yggdrasil-acl/src/lib.rs
git commit -m "feat(yggdrasil-acl): aggiungi AclError"
```

---

### Task 3: `Module` e `Level`

**Files:**
- Modify: `crates/yggdrasil-acl/src/module.rs` (sostituisce il placeholder del Task 2)
- Modify: `crates/yggdrasil-acl/src/lib.rs`

**Interfaces:**
- Consumes: nulla.
- Produces: `pub enum Module` (con almeno le varianti `Extensions, Trunks, Queues, Cdr, CallRecordings, PersonalData`), `pub enum Level` (ordinato, `Nessuno < Elenco < Lettura < Scrittura`), entrambi `Serialize`/`Deserialize`. Usati da ogni task successivo.

- [x] **Step 1: Scrivi il test**

Sostituisci il contenuto di `crates/yggdrasil-acl/src/module.rs` con SOLO il blocco di test (l'implementazione arriva allo Step 3):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrittura_is_greater_than_lettura() {
        assert!(Level::Scrittura > Level::Lettura);
    }

    #[test]
    fn lettura_is_greater_than_elenco() {
        assert!(Level::Lettura > Level::Elenco);
    }

    #[test]
    fn elenco_is_greater_than_nessuno() {
        assert!(Level::Elenco > Level::Nessuno);
    }

    #[test]
    fn nessuno_is_the_minimum() {
        assert_eq!(Level::Nessuno, [Level::Nessuno, Level::Elenco, Level::Lettura, Level::Scrittura]
            .into_iter()
            .min()
            .unwrap());
    }

    #[test]
    fn scrittura_is_the_maximum() {
        assert_eq!(Level::Scrittura, [Level::Nessuno, Level::Elenco, Level::Lettura, Level::Scrittura]
            .into_iter()
            .max()
            .unwrap());
    }

    #[test]
    fn module_equality() {
        assert_eq!(Module::Extensions, Module::Extensions);
        assert_ne!(Module::Extensions, Module::Trunks);
    }
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-acl module::tests`
Expected: FAIL — `Level`/`Module` non hanno le varianti/derive richieste (il placeholder del Task 2 ha `enum Module {}` vuoto, senza varianti, senza `Ord`).

- [x] **Step 3: Implementa `Module` e `Level`**

Aggiungi in cima a `crates/yggdrasil-acl/src/module.rs`:

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Module {
    Extensions,
    Trunks,
    Queues,
    Cdr,
    CallRecordings,
    PersonalData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Level {
    Nessuno,
    Elenco,
    Lettura,
    Scrittura,
}
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-acl module::tests`
Expected: PASS (6 test).

- [x] **Step 5: Aggiungi il test mancante su `AclError::Forbidden` (Task 2, rimandato)**

Aggiungi a `crates/yggdrasil-acl/src/error.rs`, dentro `mod tests`:

```rust
#[test]
fn forbidden_message_includes_module_and_levels() {
    use crate::module::{Level, Module};
    let err = AclError::Forbidden {
        module: Module::Extensions,
        required: Level::Scrittura,
        actual: Level::Lettura,
    };
    assert_eq!(
        err.to_string(),
        "permesso negato: modulo Extensions richiede Scrittura, posseduto Lettura"
    );
}
```

- [x] **Step 6: Esegui tutti i test del crate, verifica il successo**

Run: `cargo test -p yggdrasil-acl`
Expected: PASS (10 test: 6 di `module` + 4 di `error`).

- [x] **Step 7: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-acl -- --check && cargo clippy -p yggdrasil-acl --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 8: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-acl/src/module.rs crates/yggdrasil-acl/src/error.rs
git commit -m "feat(yggdrasil-acl): aggiungi Module e Level"
```

---

### Task 4: `Role`, `RoleAssignment`, `effective_level`

**Files:**
- Create: `crates/yggdrasil-acl/src/role.rs`
- Create: `crates/yggdrasil-acl/tests/role.rs`
- Modify: `crates/yggdrasil-acl/src/lib.rs`

**Interfaces:**
- Consumes: `crate::module::{Module, Level}` (Task 3).
- Produces: `pub struct GrantEntry { pub module: Module, pub level: Level }`, `pub struct Role { pub slug: String, pub name: String, pub priority: u8, pub grants: Vec<GrantEntry>, pub is_system: bool }` con `pub fn level_for(&self, module: Module) -> Level`, `pub struct RoleAssignment { pub user_id: String, pub role_slugs: Vec<String> }`, `pub fn effective_level(roles: &[Role], module: Module) -> Level`. Usati da Task 6, 8, 9.

Nota di design (raffinamento rispetto allo spec): lo spec descrive `grants` come `HashMap<Module, Level>`; qui si usa `Vec<GrantEntry>` per evitare l'incertezza di serializzare in BSON una `HashMap` con chiave enum, mantenendo lo stesso comportamento osservabile (un numero di moduli per ruolo dell'ordine delle decine, la scansione lineare in `level_for` non è un problema di prestazioni).

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-acl/tests/role.rs`:

```rust
use yggdrasil_acl::{effective_level, GrantEntry, Level, Module, Role};

fn role(slug: &str, priority: u8, grants: Vec<(Module, Level)>) -> Role {
    Role {
        slug: slug.to_string(),
        name: slug.to_string(),
        priority,
        grants: grants
            .into_iter()
            .map(|(module, level)| GrantEntry { module, level })
            .collect(),
        is_system: false,
    }
}

#[test]
fn level_for_returns_nessuno_when_module_not_granted() {
    let r = role("editor", 10, vec![(Module::Extensions, Level::Lettura)]);
    assert_eq!(r.level_for(Module::Trunks), Level::Nessuno);
}

#[test]
fn level_for_returns_granted_level() {
    let r = role("editor", 10, vec![(Module::Extensions, Level::Lettura)]);
    assert_eq!(r.level_for(Module::Extensions), Level::Lettura);
}

#[test]
fn effective_level_with_no_roles_is_nessuno() {
    assert_eq!(effective_level(&[], Module::Extensions), Level::Nessuno);
}

#[test]
fn effective_level_with_one_role_is_its_level() {
    let roles = vec![role("editor", 10, vec![(Module::Extensions, Level::Lettura)])];
    assert_eq!(effective_level(&roles, Module::Extensions), Level::Lettura);
}

#[test]
fn effective_level_is_the_maximum_across_roles() {
    let roles = vec![
        role("a", 10, vec![(Module::Extensions, Level::Scrittura)]),
        role("b", 50, vec![(Module::Extensions, Level::Lettura)]),
    ];
    // La priorità più alta (b, 50) NON vince sulla risoluzione ordinaria:
    // vince il livello più alto tra i ruoli assegnati (Scrittura da 'a').
    assert_eq!(effective_level(&roles, Module::Extensions), Level::Scrittura);
}

#[test]
fn effective_level_for_ungranted_module_across_roles_is_nessuno() {
    let roles = vec![
        role("a", 10, vec![(Module::Extensions, Level::Scrittura)]),
        role("b", 50, vec![(Module::Trunks, Level::Lettura)]),
    ];
    assert_eq!(effective_level(&roles, Module::Cdr), Level::Nessuno);
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-acl --test role`
Expected: FAIL — `Role`, `GrantEntry`, `RoleAssignment`, `effective_level` non esistono/esportati.

- [x] **Step 3: Implementa**

Crea `crates/yggdrasil-acl/src/role.rs`:

```rust
use crate::module::{Level, Module};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantEntry {
    pub module: Module,
    pub level: Level,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Role {
    #[serde(rename = "_id")]
    pub slug: String,
    pub name: String,
    pub priority: u8,
    pub grants: Vec<GrantEntry>,
    pub is_system: bool,
}

impl Role {
    pub fn level_for(&self, module: Module) -> Level {
        self.grants
            .iter()
            .find(|g| g.module == module)
            .map(|g| g.level)
            .unwrap_or(Level::Nessuno)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleAssignment {
    #[serde(rename = "_id")]
    pub user_id: String,
    pub role_slugs: Vec<String>,
}

pub fn effective_level(roles: &[Role], module: Module) -> Level {
    roles
        .iter()
        .map(|r| r.level_for(module))
        .max()
        .unwrap_or(Level::Nessuno)
}
```

Aggiorna `crates/yggdrasil-acl/src/lib.rs`:

```rust
mod error;
mod module;
mod role;

pub use error::AclError;
pub use module::{Level, Module};
pub use role::{effective_level, GrantEntry, Role, RoleAssignment};
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-acl --test role`
Expected: PASS (6 test).

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-acl -- --check && cargo clippy -p yggdrasil-acl --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-acl/src/role.rs crates/yggdrasil-acl/src/lib.rs crates/yggdrasil-acl/tests/role.rs
git commit -m "feat(yggdrasil-acl): aggiungi Role, RoleAssignment, effective_level"
```

---

### Task 5: Config-lock (`Lock`, `can_override`)

**Files:**
- Create: `crates/yggdrasil-acl/src/lock.rs`
- Create: `crates/yggdrasil-acl/tests/lock.rs`
- Modify: `crates/yggdrasil-acl/src/lib.rs`

**Interfaces:**
- Consumes: nulla (tipo standalone, riusabile da altri crate di dominio).
- Produces: `pub struct Lock { pub locked_by_priority: u8, pub locked_at: mongodb::bson::DateTime }`, `pub fn can_override(acting_role_priority: u8, lock: &Lock) -> bool`.

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-acl/tests/lock.rs`:

```rust
use mongodb::bson::DateTime;
use yggdrasil_acl::{can_override, Lock};

fn lock(priority: u8) -> Lock {
    Lock {
        locked_by_priority: priority,
        locked_at: DateTime::now(),
    }
}

#[test]
fn higher_priority_can_override() {
    assert!(can_override(50, &lock(10)));
}

#[test]
fn equal_priority_can_override() {
    assert!(can_override(10, &lock(10)));
}

#[test]
fn lower_priority_cannot_override() {
    assert!(!can_override(5, &lock(10)));
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-acl --test lock`
Expected: FAIL — `Lock`/`can_override` non esistono.

- [x] **Step 3: Implementa**

Crea `crates/yggdrasil-acl/src/lock.rs`:

```rust
use mongodb::bson::DateTime;

#[derive(Debug, Clone, Copy)]
pub struct Lock {
    pub locked_by_priority: u8,
    pub locked_at: DateTime,
}

pub fn can_override(acting_role_priority: u8, lock: &Lock) -> bool {
    acting_role_priority >= lock.locked_by_priority
}
```

Aggiorna `crates/yggdrasil-acl/src/lib.rs`:

```rust
mod error;
mod lock;
mod module;
mod role;

pub use error::AclError;
pub use lock::{can_override, Lock};
pub use module::{Level, Module};
pub use role::{effective_level, GrantEntry, Role, RoleAssignment};
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-acl --test lock`
Expected: PASS (3 test).

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-acl -- --check && cargo clippy -p yggdrasil-acl --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-acl/src/lock.rs crates/yggdrasil-acl/src/lib.rs crates/yggdrasil-acl/tests/lock.rs
git commit -m "feat(yggdrasil-acl): aggiungi config-lock (Lock, can_override)"
```

---

### Task 6: Ruoli built-in (`tenant-admin`, `privacy-admin`) via migrazione

**Files:**
- Create: `crates/yggdrasil-acl/src/seed.rs`
- Create: `crates/yggdrasil-acl/tests/common/mod.rs`
- Create: `crates/yggdrasil-acl/tests/seed.rs`
- Modify: `crates/yggdrasil-acl/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::{MongoContext, MigrationSet, MigrationStep, apply_pending}`, `crate::role::{Role, GrantEntry}`, `crate::module::{Module, Level}`.
- Produces: `pub const SEED_MIGRATIONS: MigrationSet` (owner `"yggdrasil-acl"`). Fixture di test `common::start() -> common::TestMongo { pub ctx: MongoContext, .. }`, riusata da Task 7 e 9.

Docker deve essere raggiungibile per questo task e i successivi che usano `testcontainers-modules` (Task 7, 9).

- [x] **Step 1: Crea la fixture di test**

Crea `crates/yggdrasil-acl/tests/common/mod.rs` (stesso pattern di `yggdrasil-db`, duplicato qui perché `yggdrasil-db` non espone utility di test):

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

- [x] **Step 2: Scrivi il test**

Crea `crates/yggdrasil-acl/tests/seed.rs`:

```rust
mod common;

use yggdrasil_acl::{Level, Module, SEED_MIGRATIONS};
use yggdrasil_db::{apply_pending, TenantSlug};

#[tokio::test]
async fn seeds_tenant_admin_and_privacy_admin() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("acme").unwrap());

    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();

    let coll = db.collection::<yggdrasil_acl::Role>("roles");
    let tenant_admin = coll
        .find_one(mongodb::bson::doc! { "_id": "tenant-admin" })
        .await
        .unwrap()
        .expect("tenant-admin deve esistere dopo il seed");
    let privacy_admin = coll
        .find_one(mongodb::bson::doc! { "_id": "privacy-admin" })
        .await
        .unwrap()
        .expect("privacy-admin deve esistere dopo il seed");

    assert!(tenant_admin.is_system);
    assert_eq!(tenant_admin.level_for(Module::Extensions), Level::Scrittura);
    assert_eq!(tenant_admin.level_for(Module::CallRecordings), Level::Nessuno);
    assert_eq!(tenant_admin.level_for(Module::PersonalData), Level::Nessuno);

    assert!(privacy_admin.is_system);
    assert_eq!(privacy_admin.level_for(Module::CallRecordings), Level::Scrittura);
    assert_eq!(privacy_admin.level_for(Module::PersonalData), Level::Scrittura);
    assert_eq!(privacy_admin.level_for(Module::Extensions), Level::Nessuno);
}

#[tokio::test]
async fn seeding_twice_is_idempotent() {
    let mongo = common::start().await;
    let db = mongo.ctx.tenant(&TenantSlug::parse("beta").unwrap());

    apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();
    let second = apply_pending(&db, &SEED_MIGRATIONS).await.unwrap();

    assert_eq!(second, Vec::<u32>::new());
    let count = db
        .collection::<yggdrasil_acl::Role>("roles")
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!(count, 2);
}
```

- [x] **Step 3: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-acl --test seed`
Expected: FAIL — `SEED_MIGRATIONS` non esiste.

- [x] **Step 4: Implementa**

Crea `crates/yggdrasil-acl/src/seed.rs`:

```rust
use crate::module::{Level, Module};
use crate::role::{GrantEntry, Role};
use futures::future::BoxFuture;
use mongodb::Database;
use yggdrasil_db::{DbError, MigrationSet, MigrationStep};

fn tenant_admin() -> Role {
    Role {
        slug: "tenant-admin".to_string(),
        name: "Tenant Admin".to_string(),
        priority: 90,
        is_system: true,
        grants: vec![
            GrantEntry { module: Module::Extensions, level: Level::Scrittura },
            GrantEntry { module: Module::Trunks, level: Level::Scrittura },
            GrantEntry { module: Module::Queues, level: Level::Scrittura },
            GrantEntry { module: Module::Cdr, level: Level::Scrittura },
            GrantEntry { module: Module::CallRecordings, level: Level::Nessuno },
            GrantEntry { module: Module::PersonalData, level: Level::Nessuno },
        ],
    }
}

fn privacy_admin() -> Role {
    Role {
        slug: "privacy-admin".to_string(),
        name: "Privacy Admin".to_string(),
        priority: 90,
        is_system: true,
        grants: vec![
            GrantEntry { module: Module::Extensions, level: Level::Nessuno },
            GrantEntry { module: Module::Trunks, level: Level::Nessuno },
            GrantEntry { module: Module::Queues, level: Level::Nessuno },
            GrantEntry { module: Module::Cdr, level: Level::Nessuno },
            GrantEntry { module: Module::CallRecordings, level: Level::Scrittura },
            GrantEntry { module: Module::PersonalData, level: Level::Scrittura },
        ],
    }
}

fn seed_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        let coll = db.collection::<Role>("roles");
        for role in [tenant_admin(), privacy_admin()] {
            let exists = coll
                .find_one(mongodb::bson::doc! { "_id": &role.slug })
                .await?
                .is_some();
            if !exists {
                coll.insert_one(role).await?;
            }
        }
        Ok(())
    })
}

fn remove_builtin_roles(db: &Database) -> BoxFuture<'_, Result<(), DbError>> {
    Box::pin(async move {
        db.collection::<Role>("roles")
            .delete_many(mongodb::bson::doc! {
                "_id": { "$in": ["tenant-admin", "privacy-admin"] }
            })
            .await?;
        Ok(())
    })
}

pub const SEED_MIGRATIONS: MigrationSet = MigrationSet {
    owner: "yggdrasil-acl",
    steps: &[MigrationStep {
        version: 1,
        description: "seed ruoli built-in tenant-admin e privacy-admin",
        up: seed_builtin_roles,
        down: remove_builtin_roles,
    }],
};
```

Aggiorna `crates/yggdrasil-acl/src/lib.rs`:

```rust
mod error;
mod lock;
mod module;
mod role;
mod seed;

pub use error::AclError;
pub use lock::{can_override, Lock};
pub use module::{Level, Module};
pub use role::{effective_level, GrantEntry, Role, RoleAssignment};
pub use seed::SEED_MIGRATIONS;
```

- [x] **Step 5: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-acl --test seed`
Expected: PASS (2 test). Richiede Docker attivo.

- [x] **Step 6: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-acl -- --check && cargo clippy -p yggdrasil-acl --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 7: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-acl/src/seed.rs crates/yggdrasil-acl/src/lib.rs crates/yggdrasil-acl/tests/common/mod.rs crates/yggdrasil-acl/tests/seed.rs
git commit -m "feat(yggdrasil-acl): seed ruoli built-in tenant-admin e privacy-admin"
```

---

### Task 7: Dichiarazione permesso + inventario + `import_permissions`

**Files:**
- Create: `crates/yggdrasil-acl/src/permission.rs`
- Create: `crates/yggdrasil-acl/tests/permission.rs`
- Modify: `crates/yggdrasil-acl/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::{MongoContext, TenantSlug}`, `crate::module::{Module, Level}`.
- Produces: `pub struct PermissionDeclaration { pub module: Module, pub level: Level, pub operation: &'static str, pub route: &'static str }` (raccolto via `inventory::collect!`), `pub struct ImportReport { pub created: Vec<String>, pub removed: Vec<String>, pub unchanged: usize }`, `pub async fn import_permissions(ctx: &MongoContext, tenant: &TenantSlug, additional: &[PermissionDeclaration]) -> Result<ImportReport, AclError>`.

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-acl/tests/permission.rs`:

```rust
mod common;

use mongodb::bson::doc;
use yggdrasil_acl::{import_permissions, Level, Module, PermissionDeclaration};
use yggdrasil_db::TenantSlug;

inventory::submit! {
    PermissionDeclaration {
        module: Module::Extensions,
        level: Level::Elenco,
        operation: "extensions.list",
        route: "GET /api/extensions",
    }
}

inventory::submit! {
    PermissionDeclaration {
        module: Module::Extensions,
        level: Level::Scrittura,
        operation: "extensions.delete",
        route: "DELETE /api/extensions/:id",
    }
}

#[tokio::test]
async fn import_creates_permissions_from_inventory() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    let report = import_permissions(&mongo.ctx, &slug, &[]).await.unwrap();

    assert_eq!(report.created.len(), 2);
    assert!(report.created.contains(&"extensions.list".to_string()));
    assert!(report.created.contains(&"extensions.delete".to_string()));

    let count = mongo
        .ctx
        .tenant(&slug)
        .collection::<mongodb::bson::Document>("permissions")
        .count_documents(doc! {})
        .await
        .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn import_is_idempotent_on_second_call() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("beta").unwrap();

    import_permissions(&mongo.ctx, &slug, &[]).await.unwrap();
    let second = import_permissions(&mongo.ctx, &slug, &[]).await.unwrap();

    assert_eq!(second.created.len(), 0);
    assert_eq!(second.unchanged, 2);
}

#[tokio::test]
async fn import_includes_additional_static_permissions() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("gamma").unwrap();

    let additional = [PermissionDeclaration {
        module: Module::Cdr,
        level: Level::Lettura,
        operation: "reports.export",
        route: "static",
    }];

    let report = import_permissions(&mongo.ctx, &slug, &additional).await.unwrap();

    assert!(report.created.contains(&"reports.export".to_string()));
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-acl --test permission`
Expected: FAIL — `PermissionDeclaration`, `import_permissions`, `ImportReport` non esistono.

- [x] **Step 3: Implementa**

Crea `crates/yggdrasil-acl/src/permission.rs`:

```rust
use crate::{
    error::AclError,
    module::{Level, Module},
};
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};
use yggdrasil_db::{MongoContext, TenantSlug};

#[derive(Debug, Clone, Copy)]
pub struct PermissionDeclaration {
    pub module: Module,
    pub level: Level,
    pub operation: &'static str,
    pub route: &'static str,
}

inventory::collect!(PermissionDeclaration);

#[derive(Debug, Serialize, Deserialize)]
struct PermissionRecord {
    #[serde(rename = "_id")]
    operation: String,
    module: Module,
    level: Level,
    route: String,
}

#[derive(Debug, Default)]
pub struct ImportReport {
    pub created: Vec<String>,
    pub removed: Vec<String>,
    pub unchanged: usize,
}

pub async fn import_permissions(
    ctx: &MongoContext,
    tenant: &TenantSlug,
    additional: &[PermissionDeclaration],
) -> Result<ImportReport, AclError> {
    let db = ctx.tenant(tenant);
    let coll = db.collection::<PermissionRecord>("permissions");

    let desired: Vec<&PermissionDeclaration> = inventory::iter::<PermissionDeclaration>()
        .chain(additional.iter())
        .collect();

    let mut existing_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    {
        use futures::stream::TryStreamExt;
        let mut cursor = coll.find(doc! {}).await.map_err(yggdrasil_db::DbError::from)?;
        while let Some(record) = cursor
            .try_next()
            .await
            .map_err(yggdrasil_db::DbError::from)?
        {
            existing_ids.insert(record.operation);
        }
    }

    let mut report = ImportReport::default();
    let desired_ids: std::collections::HashSet<String> =
        desired.iter().map(|d| d.operation.to_string()).collect();

    for decl in &desired {
        let id = decl.operation.to_string();
        if existing_ids.contains(&id) {
            report.unchanged += 1;
            continue;
        }
        let record = PermissionRecord {
            operation: id.clone(),
            module: decl.module,
            level: decl.level,
            route: decl.route.to_string(),
        };
        coll.insert_one(record)
            .await
            .map_err(yggdrasil_db::DbError::from)?;
        report.created.push(id);
    }

    for existing_id in &existing_ids {
        if !desired_ids.contains(existing_id) {
            coll.delete_one(doc! { "_id": existing_id })
                .await
                .map_err(yggdrasil_db::DbError::from)?;
            report.removed.push(existing_id.clone());
        }
    }

    Ok(report)
}
```

Aggiorna `crates/yggdrasil-acl/src/lib.rs`:

```rust
mod error;
mod lock;
mod module;
mod permission;
mod role;
mod seed;

pub use error::AclError;
pub use lock::{can_override, Lock};
pub use module::{Level, Module};
pub use permission::{import_permissions, ImportReport, PermissionDeclaration};
pub use role::{effective_level, GrantEntry, Role, RoleAssignment};
pub use seed::SEED_MIGRATIONS;
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-acl --test permission`
Expected: PASS (3 test). Richiede Docker attivo.

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-acl -- --check && cargo clippy -p yggdrasil-acl --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-acl/src/permission.rs crates/yggdrasil-acl/src/lib.rs crates/yggdrasil-acl/tests/permission.rs
git commit -m "feat(yggdrasil-acl): aggiungi inventario permessi e import_permissions"
```

---

### Task 8: Estrattore Axum (`Authorized`) + app di test 200/403

**Files:**
- Create: `crates/yggdrasil-acl/src/extractor.rs`
- Create: `crates/yggdrasil-acl/tests/extractor.rs`
- Modify: `crates/yggdrasil-acl/src/lib.rs`

**Interfaces:**
- Consumes: `crate::module::{Module, Level}`, `crate::role::{Role, effective_level}`.
- Produces: `pub struct RequiredPermission { pub module: Module, pub level: Level }`, `pub struct EffectiveRoles(pub Vec<Role>)`, `pub struct Authorized`, `pub enum AclRejection` (implementa `IntoResponse`). Non dipende da Mongo/Docker: testabile con un'app Axum in-process (`tower::ServiceExt::oneshot`).

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-acl/tests/extractor.rs`:

```rust
use axum::{body::Body, http::{Request, StatusCode}, routing::get, Extension, Router};
use tower::ServiceExt;
use yggdrasil_acl::{Authorized, EffectiveRoles, GrantEntry, Level, Module, RequiredPermission, Role};

async fn handler(_auth: Authorized) -> StatusCode {
    StatusCode::OK
}

fn app(roles: Vec<Role>, required: RequiredPermission) -> Router {
    Router::new()
        .route("/protected", get(handler))
        .route_layer(Extension(required))
        .layer(Extension(EffectiveRoles(roles)))
}

fn role_with(module: Module, level: Level) -> Role {
    Role {
        slug: "test-role".to_string(),
        name: "Test Role".to_string(),
        priority: 10,
        is_system: false,
        grants: vec![GrantEntry { module, level }],
    }
}

#[tokio::test]
async fn returns_200_when_level_is_sufficient() {
    let required = RequiredPermission { module: Module::Extensions, level: Level::Lettura };
    let app = app(vec![role_with(Module::Extensions, Level::Scrittura)], required);

    let response = app
        .oneshot(Request::builder().uri("/protected").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn returns_200_when_level_matches_exactly() {
    let required = RequiredPermission { module: Module::Extensions, level: Level::Lettura };
    let app = app(vec![role_with(Module::Extensions, Level::Lettura)], required);

    let response = app
        .oneshot(Request::builder().uri("/protected").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn returns_403_when_level_is_insufficient() {
    let required = RequiredPermission { module: Module::Extensions, level: Level::Scrittura };
    let app = app(vec![role_with(Module::Extensions, Level::Lettura)], required);

    let response = app
        .oneshot(Request::builder().uri("/protected").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn returns_403_when_module_not_granted_at_all() {
    let required = RequiredPermission { module: Module::Trunks, level: Level::Elenco };
    let app = app(vec![role_with(Module::Extensions, Level::Scrittura)], required);

    let response = app
        .oneshot(Request::builder().uri("/protected").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-acl --test extractor`
Expected: FAIL — `Authorized`, `EffectiveRoles`, `RequiredPermission`, `AclRejection` non esistono.

- [x] **Step 3: Implementa**

Crea `crates/yggdrasil-acl/src/extractor.rs`:

```rust
use crate::{
    module::{Level, Module},
    role::{effective_level, Role},
};
use axum::{
    extract::{FromRequestParts, Extension},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
};

#[derive(Debug, Clone, Copy)]
pub struct RequiredPermission {
    pub module: Module,
    pub level: Level,
}

#[derive(Debug, Clone)]
pub struct EffectiveRoles(pub Vec<Role>);

pub struct Authorized;

#[derive(Debug)]
pub enum AclRejection {
    MissingContext,
    Forbidden {
        module: Module,
        required: Level,
        actual: Level,
    },
}

impl IntoResponse for AclRejection {
    fn into_response(self) -> Response {
        match self {
            AclRejection::MissingContext => {
                (StatusCode::INTERNAL_SERVER_ERROR, "contesto RBAC mancante").into_response()
            }
            AclRejection::Forbidden { .. } => StatusCode::FORBIDDEN.into_response(),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Authorized {
    type Rejection = AclRejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Extension(required) = Extension::<RequiredPermission>::from_request_parts(parts, state)
            .await
            .map_err(|_| AclRejection::MissingContext)?;
        let Extension(EffectiveRoles(roles)) =
            Extension::<EffectiveRoles>::from_request_parts(parts, state)
                .await
                .map_err(|_| AclRejection::MissingContext)?;

        let actual = effective_level(&roles, required.module);
        if actual >= required.level {
            Ok(Authorized)
        } else {
            Err(AclRejection::Forbidden {
                module: required.module,
                required: required.level,
                actual,
            })
        }
    }
}
```

Aggiorna `crates/yggdrasil-acl/src/lib.rs`:

```rust
mod error;
mod extractor;
mod lock;
mod module;
mod permission;
mod role;
mod seed;

pub use error::AclError;
pub use extractor::{AclRejection, Authorized, EffectiveRoles, RequiredPermission};
pub use lock::{can_override, Lock};
pub use module::{Level, Module};
pub use permission::{import_permissions, ImportReport, PermissionDeclaration};
pub use role::{effective_level, GrantEntry, Role, RoleAssignment};
pub use seed::SEED_MIGRATIONS;
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-acl --test extractor`
Expected: PASS (4 test). Non richiede Docker (nessun Mongo coinvolto).

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-acl -- --check && cargo clippy -p yggdrasil-acl --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-acl/src/extractor.rs crates/yggdrasil-acl/src/lib.rs crates/yggdrasil-acl/tests/extractor.rs
git commit -m "feat(yggdrasil-acl): aggiungi estrattore Axum Authorized (200/403)"
```

---

### Task 9: `platform-breakglass`

**Files:**
- Create: `crates/yggdrasil-acl/src/breakglass.rs`
- Create: `crates/yggdrasil-acl/tests/breakglass.rs`
- Modify: `crates/yggdrasil-acl/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::{MongoContext, TenantSlug}`, `crate::error::AclError`.
- Produces: `pub enum BreakglassScope { Tenant(TenantSlug), Global }`, `pub struct BreakglassGrant { pub activated_by: String, pub elevated_user: String, pub scope: BreakglassScope, pub reason: String, pub expires_at: mongodb::bson::DateTime }`, `pub fn authorize_activation(scope: &BreakglassScope, config_allows_global: bool) -> Result<(), AclError>`, `pub async fn activate_breakglass(ctx: &MongoContext, grant: BreakglassGrant, config_allows_global: bool) -> Result<(), AclError>`, `pub async fn is_elevated(ctx: &MongoContext, user_id: &str, tenant: &TenantSlug) -> Result<bool, AclError>`.

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-acl/tests/breakglass.rs`:

```rust
mod common;

use mongodb::bson::DateTime;
use std::time::Duration;
use yggdrasil_acl::{activate_breakglass, authorize_activation, is_elevated, AclError, BreakglassGrant, BreakglassScope};
use yggdrasil_db::TenantSlug;

fn future_expiry() -> DateTime {
    DateTime::from_system_time(std::time::SystemTime::now() + Duration::from_secs(1800))
}

fn past_expiry() -> DateTime {
    DateTime::from_system_time(std::time::SystemTime::now() - Duration::from_secs(60))
}

#[test]
fn authorize_activation_allows_tenant_scope_always() {
    let slug = TenantSlug::parse("acme").unwrap();
    assert!(authorize_activation(&BreakglassScope::Tenant(slug), false).is_ok());
}

#[test]
fn authorize_activation_rejects_global_without_config_flag() {
    let result = authorize_activation(&BreakglassScope::Global, false);
    assert!(matches!(result, Err(AclError::BreakglassNotAuthorized)));
}

#[test]
fn authorize_activation_allows_global_with_config_flag() {
    assert!(authorize_activation(&BreakglassScope::Global, true).is_ok());
}

#[tokio::test]
async fn activate_breakglass_rejects_global_without_authorization() {
    let mongo = common::start().await;
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Global,
        reason: "incident".to_string(),
        expires_at: future_expiry(),
    };

    let result = activate_breakglass(&mongo.ctx, grant, false).await;

    assert!(matches!(result, Err(AclError::BreakglassNotAuthorized)));
}

#[tokio::test]
async fn is_elevated_is_true_within_window_for_matching_tenant() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Tenant(slug.clone()),
        reason: "incident".to_string(),
        expires_at: future_expiry(),
    };
    activate_breakglass(&mongo.ctx, grant, false).await.unwrap();

    assert!(is_elevated(&mongo.ctx, "alice", &slug).await.unwrap());
}

#[tokio::test]
async fn is_elevated_is_false_for_a_different_tenant() {
    let mongo = common::start().await;
    let slug_a = TenantSlug::parse("acme").unwrap();
    let slug_b = TenantSlug::parse("other").unwrap();
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Tenant(slug_a),
        reason: "incident".to_string(),
        expires_at: future_expiry(),
    };
    activate_breakglass(&mongo.ctx, grant, false).await.unwrap();

    assert!(!is_elevated(&mongo.ctx, "alice", &slug_b).await.unwrap());
}

#[tokio::test]
async fn is_elevated_is_false_after_expiry() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Tenant(slug.clone()),
        reason: "incident".to_string(),
        expires_at: past_expiry(),
    };
    activate_breakglass(&mongo.ctx, grant, false).await.unwrap();

    assert!(!is_elevated(&mongo.ctx, "alice", &slug).await.unwrap());
}

#[tokio::test]
async fn is_elevated_is_true_for_any_tenant_with_global_scope() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    let grant = BreakglassGrant {
        activated_by: "operator".to_string(),
        elevated_user: "alice".to_string(),
        scope: BreakglassScope::Global,
        reason: "incident".to_string(),
        expires_at: future_expiry(),
    };
    activate_breakglass(&mongo.ctx, grant, true).await.unwrap();

    assert!(is_elevated(&mongo.ctx, "alice", &slug).await.unwrap());
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-acl --test breakglass`
Expected: FAIL — i tipi/funzioni non esistono.

- [x] **Step 3: Implementa**

Crea `crates/yggdrasil-acl/src/breakglass.rs`:

```rust
use crate::error::AclError;
use mongodb::bson::{doc, DateTime};
use serde::{Deserialize, Serialize};
use yggdrasil_db::{MongoContext, TenantSlug};

#[derive(Debug, Clone)]
pub enum BreakglassScope {
    Tenant(TenantSlug),
    Global,
}

#[derive(Debug, Clone)]
pub struct BreakglassGrant {
    pub activated_by: String,
    pub elevated_user: String,
    pub scope: BreakglassScope,
    pub reason: String,
    pub expires_at: DateTime,
}

#[derive(Debug, Serialize, Deserialize)]
struct BreakglassRecord {
    activated_by: String,
    elevated_user: String,
    tenant_scope: Option<String>,
    reason: String,
    expires_at: DateTime,
}

pub fn authorize_activation(
    scope: &BreakglassScope,
    config_allows_global: bool,
) -> Result<(), AclError> {
    match scope {
        BreakglassScope::Global if !config_allows_global => Err(AclError::BreakglassNotAuthorized),
        _ => Ok(()),
    }
}

pub async fn activate_breakglass(
    ctx: &MongoContext,
    grant: BreakglassGrant,
    config_allows_global: bool,
) -> Result<(), AclError> {
    authorize_activation(&grant.scope, config_allows_global)?;

    let record = BreakglassRecord {
        activated_by: grant.activated_by,
        elevated_user: grant.elevated_user,
        tenant_scope: match &grant.scope {
            BreakglassScope::Tenant(slug) => Some(slug.as_str().to_string()),
            BreakglassScope::Global => None,
        },
        reason: grant.reason,
        expires_at: grant.expires_at,
    };

    ctx.control()
        .collection::<BreakglassRecord>("breakglass_grants")
        .insert_one(record)
        .await
        .map_err(yggdrasil_db::DbError::from)?;

    Ok(())
}

pub async fn is_elevated(
    ctx: &MongoContext,
    user_id: &str,
    tenant: &TenantSlug,
) -> Result<bool, AclError> {
    let now = DateTime::now();
    let coll = ctx
        .control()
        .collection::<BreakglassRecord>("breakglass_grants");

    let filter = doc! {
        "elevated_user": user_id,
        "expires_at": { "$gt": now },
        "$or": [
            { "tenant_scope": tenant.as_str() },
            { "tenant_scope": null },
        ],
    };

    Ok(coll
        .find_one(filter)
        .await
        .map_err(yggdrasil_db::DbError::from)?
        .is_some())
}
```

Aggiorna `crates/yggdrasil-acl/src/lib.rs`:

```rust
mod breakglass;
mod error;
mod extractor;
mod lock;
mod module;
mod permission;
mod role;
mod seed;

pub use breakglass::{activate_breakglass, authorize_activation, is_elevated, BreakglassGrant, BreakglassScope};
pub use error::AclError;
pub use extractor::{AclRejection, Authorized, EffectiveRoles, RequiredPermission};
pub use lock::{can_override, Lock};
pub use module::{Level, Module};
pub use permission::{import_permissions, ImportReport, PermissionDeclaration};
pub use role::{effective_level, GrantEntry, Role, RoleAssignment};
pub use seed::SEED_MIGRATIONS;
```

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-acl --test breakglass`
Expected: PASS (8 test). Richiede Docker attivo per i test `#[tokio::test]` che usano `common::start()` (i primi 3 test `#[test]` di `authorize_activation` non lo richiedono).

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-acl -- --check && cargo clippy -p yggdrasil-acl --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-acl/src/breakglass.rs crates/yggdrasil-acl/src/lib.rs crates/yggdrasil-acl/tests/breakglass.rs
git commit -m "feat(yggdrasil-acl): aggiungi platform-breakglass"
```

---

### Task 10: Assegnazione ruoli (persistenza) e `resolve_effective_roles`

**Files:**
- Create: `crates/yggdrasil-acl/src/assignment.rs`
- Create: `crates/yggdrasil-acl/tests/assignment.rs`
- Modify: `crates/yggdrasil-acl/src/lib.rs`

**Interfaces:**
- Consumes: `yggdrasil_db::{MongoContext, TenantSlug}`, `crate::role::{Role, RoleAssignment}`.
- Produces: `pub async fn assign_roles(ctx: &MongoContext, tenant: &TenantSlug, user_id: &str, role_slugs: Vec<String>) -> Result<(), AclError>`, `pub async fn get_assignment(ctx: &MongoContext, tenant: &TenantSlug, user_id: &str) -> Result<Option<RoleAssignment>, AclError>`, `pub async fn resolve_effective_roles(ctx: &MongoContext, tenant: &TenantSlug, user_id: &str) -> Result<Vec<Role>, AclError>` — la funzione che un futuro middleware Axum in `yggdrasil-server` chiamerà per popolare `EffectiveRoles` a partire da un identificativo utente reale. Chiude la persistenza di `tenant_{slug}.role_assignments` citata nello spec ma non ancora coperta da nessun task precedente.

- [x] **Step 1: Scrivi il test**

Crea `crates/yggdrasil-acl/tests/assignment.rs`:

```rust
mod common;

use yggdrasil_acl::{assign_roles, get_assignment, resolve_effective_roles, GrantEntry, Level, Module, Role};
use yggdrasil_db::TenantSlug;

async fn insert_role(mongo: &common::TestMongo, tenant: &TenantSlug, slug: &str, module: Module, level: Level) {
    let coll = mongo.ctx.tenant(tenant).collection::<Role>("roles");
    coll.insert_one(Role {
        slug: slug.to_string(),
        name: slug.to_string(),
        priority: 10,
        is_system: false,
        grants: vec![GrantEntry { module, level }],
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn get_assignment_returns_none_when_absent() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    let result = get_assignment(&mongo.ctx, &slug, "alice").await.unwrap();

    assert!(result.is_none());
}

#[tokio::test]
async fn assign_roles_then_get_assignment_round_trips() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    assign_roles(&mongo.ctx, &slug, "alice", vec!["editor".to_string()])
        .await
        .unwrap();

    let result = get_assignment(&mongo.ctx, &slug, "alice").await.unwrap().unwrap();
    assert_eq!(result.role_slugs, vec!["editor".to_string()]);
}

#[tokio::test]
async fn assign_roles_twice_replaces_the_set() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    assign_roles(&mongo.ctx, &slug, "alice", vec!["editor".to_string()])
        .await
        .unwrap();
    assign_roles(&mongo.ctx, &slug, "alice", vec!["viewer".to_string()])
        .await
        .unwrap();

    let result = get_assignment(&mongo.ctx, &slug, "alice").await.unwrap().unwrap();
    assert_eq!(result.role_slugs, vec!["viewer".to_string()]);
}

#[tokio::test]
async fn resolve_effective_roles_returns_empty_when_unassigned() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();

    let roles = resolve_effective_roles(&mongo.ctx, &slug, "alice").await.unwrap();

    assert!(roles.is_empty());
}

#[tokio::test]
async fn resolve_effective_roles_loads_assigned_role_documents() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    insert_role(&mongo, &slug, "editor", Module::Extensions, Level::Scrittura).await;
    assign_roles(&mongo.ctx, &slug, "alice", vec!["editor".to_string()])
        .await
        .unwrap();

    let roles = resolve_effective_roles(&mongo.ctx, &slug, "alice").await.unwrap();

    assert_eq!(roles.len(), 1);
    assert_eq!(roles[0].slug, "editor");
    assert_eq!(roles[0].level_for(Module::Extensions), Level::Scrittura);
}

#[tokio::test]
async fn resolve_effective_roles_skips_role_slugs_that_no_longer_exist() {
    let mongo = common::start().await;
    let slug = TenantSlug::parse("acme").unwrap();
    assign_roles(&mongo.ctx, &slug, "alice", vec!["deleted-role".to_string()])
        .await
        .unwrap();

    let roles = resolve_effective_roles(&mongo.ctx, &slug, "alice").await.unwrap();

    assert!(roles.is_empty());
}
```

- [x] **Step 2: Esegui i test, verifica il fallimento**

Run: `cargo test -p yggdrasil-acl --test assignment`
Expected: FAIL — `assign_roles`, `get_assignment`, `resolve_effective_roles` non esistono.

- [x] **Step 3: Implementa**

Crea `crates/yggdrasil-acl/src/assignment.rs`:

```rust
use crate::{error::AclError, role::{Role, RoleAssignment}};
use mongodb::bson::doc;
use yggdrasil_db::{MongoContext, TenantSlug};

pub async fn get_assignment(
    ctx: &MongoContext,
    tenant: &TenantSlug,
    user_id: &str,
) -> Result<Option<RoleAssignment>, AclError> {
    let coll = ctx.tenant(tenant).collection::<RoleAssignment>("role_assignments");
    Ok(coll
        .find_one(doc! { "_id": user_id })
        .await
        .map_err(yggdrasil_db::DbError::from)?)
}

pub async fn assign_roles(
    ctx: &MongoContext,
    tenant: &TenantSlug,
    user_id: &str,
    role_slugs: Vec<String>,
) -> Result<(), AclError> {
    let coll = ctx.tenant(tenant).collection::<RoleAssignment>("role_assignments");
    let assignment = RoleAssignment {
        user_id: user_id.to_string(),
        role_slugs,
    };
    coll.replace_one(doc! { "_id": user_id }, assignment)
        .upsert(true)
        .await
        .map_err(yggdrasil_db::DbError::from)?;
    Ok(())
}

pub async fn resolve_effective_roles(
    ctx: &MongoContext,
    tenant: &TenantSlug,
    user_id: &str,
) -> Result<Vec<Role>, AclError> {
    let Some(assignment) = get_assignment(ctx, tenant, user_id).await? else {
        return Ok(Vec::new());
    };

    let coll = ctx.tenant(tenant).collection::<Role>("roles");
    let mut roles = Vec::new();
    for slug in &assignment.role_slugs {
        if let Some(role) = coll
            .find_one(doc! { "_id": slug })
            .await
            .map_err(yggdrasil_db::DbError::from)?
        {
            roles.push(role);
        }
    }
    Ok(roles)
}
```

Aggiorna `crates/yggdrasil-acl/src/lib.rs`:

```rust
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
    activate_breakglass, authorize_activation, is_elevated, BreakglassGrant, BreakglassScope,
};
pub use error::AclError;
pub use extractor::{AclRejection, Authorized, EffectiveRoles, RequiredPermission};
pub use lock::{can_override, Lock};
pub use module::{Level, Module};
pub use permission::{import_permissions, ImportReport, PermissionDeclaration};
pub use role::{effective_level, GrantEntry, Role, RoleAssignment};
pub use seed::SEED_MIGRATIONS;
```

Nota: `common::TestMongo` (in `tests/common/mod.rs`, Task 6) ha il campo `ctx` pubblico ma `_container` privato — il test helper `insert_role` sopra prende `&common::TestMongo` e accede solo a `.ctx`, quindi non serve rendere altro pubblico.

- [x] **Step 4: Esegui i test, verifica il successo**

Run: `cargo test -p yggdrasil-acl --test assignment`
Expected: PASS (6 test). Richiede Docker attivo.

- [x] **Step 5: Verifica fmt/clippy**

Run: `cargo fmt -p yggdrasil-acl -- --check && cargo clippy -p yggdrasil-acl --all-targets -- -D warnings`
Expected: puliti.

- [x] **Step 6: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-acl/src/assignment.rs crates/yggdrasil-acl/src/lib.rs crates/yggdrasil-acl/tests/assignment.rs
git commit -m "feat(yggdrasil-acl): aggiungi persistenza role_assignments e resolve_effective_roles"
```

---

### Task 11: Rifinitura API pubblica e verifica finale workspace

**Files:**
- Modify: `crates/yggdrasil-acl/src/lib.rs`
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: tutto quanto prodotto nei Task 1-10.
- Produces: nessuna nuova interfaccia — solo documentazione e verifica finale.

- [x] **Step 1: Sostituisci il doc comment di `crates/yggdrasil-acl/src/lib.rs`**

Sostituisci l'intero contenuto con:

```rust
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
//!
//! [`platform-breakglass`]: crate::activate_breakglass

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
    activate_breakglass, authorize_activation, is_elevated, BreakglassGrant, BreakglassScope,
};
pub use error::AclError;
pub use extractor::{AclRejection, Authorized, EffectiveRoles, RequiredPermission};
pub use lock::{can_override, Lock};
pub use module::{Level, Module};
pub use permission::{import_permissions, ImportReport, PermissionDeclaration};
pub use role::{effective_level, GrantEntry, Role, RoleAssignment};
pub use seed::SEED_MIGRATIONS;
```

- [x] **Step 2: Esegui l'intera suite del crate**

Run: `cargo test -p yggdrasil-acl`
Expected: PASS — tutti i test di Task 2-10 (circa 10 + 6 + 3 + 2 + 3 + 4 + 8 + 6 = 42; conta l'output reale e riportalo nel commit del passo successivo, non fissarti su un numero preciso se differisce di qualche unità per come cargo raggruppa i target).

- [x] **Step 3: Verifica formattazione e lint**

Run: `cargo fmt -p yggdrasil-acl --check`
Expected: nessun output.

Run: `cargo clippy -p yggdrasil-acl --all-targets -- -D warnings`
Expected: nessun warning/errore.

- [x] **Step 4: Verifica l'intero workspace**

Run: `cargo build --workspace`
Expected: successo.

Run: `cargo fmt --check`
Expected: nessun output.

Run: `cargo test --workspace`
Expected: successo (include i 31 test di `yggdrasil-db` più quelli di `yggdrasil-acl`).

- [x] **Step 5: Commit**

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add crates/yggdrasil-acl/src/lib.rs
git commit -m "docs(yggdrasil-acl): doc comment a livello di crate"
```

- [x] **Step 6: Aggiorna il tracciamento di progresso**

Modifica `docs/progress/STATE.md`: sposta "PROSSIMA AZIONE CONCRETA" al prossimo pezzo di Fase 0 (`yggdrasil-asterisk-supervisor`, indipendente da `yggdrasil-acl`/`yggdrasil-db`, oppure il wiring reale in `yggdrasil-server` una volta che entrambi i crate di dominio esistono). Aggiungi una riga a `docs/progress/JOURNAL.md` che riassume il completamento di `yggdrasil-acl` (data odierna, numero di task completati, riferimento a questo file di piano, nota sulla riconciliazione just-a-gate/kickoff discussa nello spec). Poi:

```bash
cd /home/gigi/Scrivania/Projects/YggdrasilPBX
git add docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: yggdrasil-acl completato, aggiorna tracciamento progresso"
```
