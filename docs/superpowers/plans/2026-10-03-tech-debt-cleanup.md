# Pulizia backlog debito tecnico Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Togliere il debito tecnico mirato individuato nel backlog: dipendenze non allineate o non centralizzate, dipendenze di test compilate nel release, varianti di errore morte, duplicazioni di helper, un alias di import confuso.

**Architecture:** Nessuna modifica di comportamento. Spostamenti di helper in crate già dipendenti (`is_duplicate_key_error` in `yggdrasil-db`, `DUMMY_PASSWORD_HASH` in `yggdrasil-auth`), rimozione di varianti mai costruite, centralizzazione delle versioni in `[workspace.dependencies]`, e una feature `test-fixtures` non-default che rende i binari fake disponibili solo ai test tramite self dev-dependency.

**Tech Stack:** Rust, Cargo (feature, `required-features`, `dep:`), `mongodb`, `base64`, `serde_json`, `inventory`, `tempfile`, `axum`.

**Spec:** `docs/superpowers/specs/2026-10-03-tech-debt-cleanup-design.md`

## Global Constraints

- Nessuna modifica di comportamento osservabile: la suite di test esistente deve passare invariata (nessun test rimosso, eccetto i due test di messaggio di varianti rimosse, Task 1).
- `base64` allineata a `0.23.1` in tutto il workspace (`[workspace.dependencies]`), nessuna dipendenza diretta con versione letterale diversa.
- `serde_json` allineata a `1.0.151`, `inventory` a `0.3.24`, `tempfile` a `3.27.0`, tutte via `workspace = true`.
- Il feature di test si chiama `test-fixtures`, è NON-default, e si attiva nei test solo tramite self dev-dependency: `<crate> = { path = ".", features = ["test-fixtures"] }`.
- `cargo build --release` non deve produrre i binari `fake_asterisk` né `fake_asterisk_lifecycle_test`.
- Zero `unwrap()`/`expect()`/`panic!()` introdotti in `src/`.
- `cargo test --workspace -- --test-threads=1` exit 0 verificato senza pipe, `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` verdi a ogni task.
- Nessun `Co-Authored-By`/riferimento Claude/Anthropic in nessun commit.

## Review Focus

- **Il self dev-dependency deve attivare la feature per `cargo test` ma NON per `cargo build --release`** — verificato in scratch. Test: Task 5, controllo esplicito di `target/release/` dopo build release (assenza dei binari fake).
- **Un duplicate-key (11000) deve restare mappato a `AlreadyExists`/409 dopo lo spostamento di `is_duplicate_key_error`** — i test di integrazione esistenti (user/platform_admin/extension/trunk/queue duplicati) lo coprono; Task 2 li esegue esplicitamente.
- **`DUMMY_PASSWORD_HASH` deve restare identico nei due punti di uso** (anti-enumerazione: un hash diverso rende il tempo di risposta non uniforme). Test: login/platform_auth con utente sconosciuto già presenti; Task 3 li esegue.
- **`base64` 0.22 → 0.23.1: il comportamento su input invalido non deve cambiare** — `invalid_base64_public_key_gives_a_clear_error` in `crates/yggdrasil-asterisk-supervisor/tests/platform_config.rs` lo copre; Task 4 lo esegue.
- **Rimuovere `AclError::Forbidden`/`RoleNotFound` non deve rompere un match esterno** — il compilatore verifica (nessun match esaustivo fuori dal crate per queste varianti, verificato con grep: solo costruzioni nei test del file stesso). Task 1.

---

## File Structure

- **Modify** `crates/yggdrasil-acl/src/error.rs` — rimuovere `Forbidden`, `RoleNotFound` e i relativi test.
- **Modify** `crates/yggdrasil-auth/src/error.rs` — rimuovere `InvalidCredentials`.
- **Modify** `crates/yggdrasil-asterisk-supervisor/src/error.rs` — rimuovere `ProcessExitedUnexpectedly`.
- **Modify** `crates/yggdrasil-ari/src/client.rs` — rimuovere `#[allow(dead_code)]`.
- **Modify** `crates/yggdrasil-db/src/error.rs`, `crates/yggdrasil-db/src/lib.rs` — `is_duplicate_key_error` pubblica.
- **Modify** `crates/yggdrasil-auth/src/{user,platform_admin}.rs`, `crates/yggdrasil-telephony/src/{extension,trunk,queue}.rs` — importano `yggdrasil_db::is_duplicate_key_error`, funzione locale rimossa.
- **Modify** `crates/yggdrasil-auth/src/password.rs`, `crates/yggdrasil-auth/src/lib.rs` — `DUMMY_PASSWORD_HASH` pubblica.
- **Modify** `crates/yggdrasil-server/src/{login,platform_auth}.rs` — costante locale rimossa, importata da `yggdrasil_auth`.
- **Modify** `Cargo.toml` (root), e i `Cargo.toml` di acl, auth, telephony, ari, server, asterisk-supervisor, updater — versioni centralizzate e dipendenze spurie rimosse.
- **Modify** `crates/yggdrasil-asterisk-supervisor/Cargo.toml`, `crates/yggdrasil-server/Cargo.toml` — feature `test-fixtures`, `required-features`, self dev-dependency.
- **Modify** `crates/yggdrasil-server/src/tenant.rs` — import riordinato, alias rimosso.
- **Modify** `docs/progress/STATE.md`, `docs/progress/JOURNAL.md` — Task 7.

---

### Task 1: Rimuovere varianti di errore morte e `allow(dead_code)` su `AriClient`

**Files:**
- Modify: `crates/yggdrasil-acl/src/error.rs`
- Modify: `crates/yggdrasil-auth/src/error.rs`
- Modify: `crates/yggdrasil-asterisk-supervisor/src/error.rs`
- Modify: `crates/yggdrasil-ari/src/client.rs:15`

**Interfaces:**
- Consumes: nessuna interfaccia da task precedenti (primo task).
- Produces: `AclError` senza `Forbidden`/`RoleNotFound`; `AuthError` senza `InvalidCredentials`; `SupervisorError` senza `ProcessExitedUnexpectedly`. Consumato da nessuno (le varianti non sono costruite).

- [x] **Step 1: Verifica che le varianti non siano costruite fuori dai test**

Run: `grep -rn "AclError::Forbidden\|AclError::RoleNotFound\|InvalidCredentials\|ProcessExitedUnexpectedly" crates/`
Expected: solo occorrenze in `crates/yggdrasil-acl/src/error.rs` (costruzioni nei test di messaggio), `crates/yggdrasil-auth/src/error.rs` (definizione), `crates/yggdrasil-asterisk-supervisor/src/error.rs` (definizione). Se compare altro, fermati e riporta.

- [x] **Step 2: Rimuovi le varianti da `yggdrasil-acl/src/error.rs`**

Elimina dall'enum `AclError` le due varianti (il blocco `Forbidden { module, required, actual }` e `RoleNotFound(String)`), lasciando invariate le altre (`Db`, `BreakglassExpired`, `BreakglassNotAuthorized`, `BreakglassInvalidDuration`, `EmptyPermissionInventory`). Elimina nel modulo `#[cfg(test)] mod tests` i due test `role_not_found_message_includes_slug` e `forbidden_message_includes_module_and_levels`, con i loro corpi.

- [x] **Step 3: Rimuovi `InvalidCredentials` da `yggdrasil-auth/src/error.rs`**

Elimina la riga:
```rust
    #[error("credenziali non valide")]
    InvalidCredentials,
```
(insieme al blocco `#[error]` sopra, e la riga vuota che lo separa dal successivo).

- [x] **Step 4: Rimuovi `ProcessExitedUnexpectedly` da `yggdrasil-asterisk-supervisor/src/error.rs`**

Elimina:
```rust
    #[error("il processo Asterisk è terminato inaspettatamente")]
    ProcessExitedUnexpectedly,
```
(e la riga vuota che lo separa dal successivo).

- [x] **Step 5: Rimuovi `#[allow(dead_code)]` da `AriClient`**

In `crates/yggdrasil-ari/src/client.rs`, elimina la riga 15 `#[allow(dead_code)]` che precede `pub struct AriClient {`. Tutti i campi (`base_url`, `username`, `password`, `http`) sono usati da `ping()`.

- [x] **Step 6: Esegui i test e il lint dei tre crate**

Run:
```bash
cargo test -p yggdrasil-acl -p yggdrasil-auth -p yggdrasil-asterisk-supervisor -p yggdrasil-ari -- --test-threads=1 > /tmp/t1-crates.log 2>&1; echo "EXIT_CODE=$?"
cargo clippy --workspace --all-targets -- -D warnings
```
Expected: `EXIT_CODE=0`, clippy pulito. Se clippy segnala `dead_code` su un campo di `AriClient`, il campo non è davvero usato: fermati e riporta (non rimettere l'allow).

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-acl/src/error.rs crates/yggdrasil-auth/src/error.rs crates/yggdrasil-asterisk-supervisor/src/error.rs crates/yggdrasil-ari/src/client.rs
git commit -m "refactor: rimuovi varianti di errore mai costruite e allow stantio su AriClient"
```

---

### Task 2: `is_duplicate_key_error` in `yggdrasil-db`

**Files:**
- Modify: `crates/yggdrasil-db/src/error.rs`
- Modify: `crates/yggdrasil-db/src/lib.rs:21-22`
- Modify: `crates/yggdrasil-auth/src/user.rs`, `crates/yggdrasil-auth/src/platform_admin.rs`
- Modify: `crates/yggdrasil-telephony/src/extension.rs`, `crates/yggdrasil-telephony/src/trunk.rs`, `crates/yggdrasil-telephony/src/queue.rs`

**Interfaces:**
- Consumes: nessuna interfaccia da task precedenti.
- Produces: `pub fn yggdrasil_db::is_duplicate_key_error(error: &mongodb::error::Error) -> bool`, consumato dai 5 file sopra.

- [x] **Step 1: Verifica il corpo identico delle 5 copie**

Run: `grep -rn -A7 "^fn is_duplicate_key_error" crates/yggdrasil-auth/src crates/yggdrasil-telephony/src`
Expected: 5 occorrenze con corpo identico (matches! su `error.kind.as_ref()`, `WriteFailure::WriteError`, `code == 11000`). Se un corpo differisce, fermati e riporta.

- [x] **Step 2: Aggiungi la funzione pubblica a `yggdrasil-db/src/error.rs`**

Aggiungi in fondo al file (prima dell'eventuale `#[cfg(test)]`, se presente):

```rust
/// Riconosce un errore di chiave duplicata MongoDB (codice 11000) su una scrittura.
pub fn is_duplicate_key_error(error: &mongodb::error::Error) -> bool {
    matches!(
        error.kind.as_ref(),
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write_error))
            if write_error.code == 11000
    )
}
```

- [x] **Step 3: Re-esporta da `yggdrasil-db/src/lib.rs`**

Sostituisci la riga `pub use error::DbError;` con:
```rust
pub use error::{DbError, is_duplicate_key_error};
```

- [x] **Step 4: Sostituisci le 5 copie locali**

In ciascuno dei 5 file, (a) elimina la funzione locale `fn is_duplicate_key_error(...)` (7 righe incluse la graffa di chiusura: verifica con `sed -n` prima), (b) aggiungi `use yggdrasil_db::is_duplicate_key_error;` nel blocco `use` in testa al file, in ordine coerente con gli altri `use`. Le chiamate esistenti restano invariate (stesso nome, stessa firma).

File: `crates/yggdrasil-auth/src/user.rs`, `crates/yggdrasil-auth/src/platform_admin.rs`, `crates/yggdrasil-telephony/src/extension.rs`, `crates/yggdrasil-telephony/src/trunk.rs`, `crates/yggdrasil-telephony/src/queue.rs`.

- [x] **Step 5: Esegui i test di integrazione che coprono i duplicati**

Run:
```bash
cargo test -p yggdrasil-db -p yggdrasil-auth -p yggdrasil-telephony -- --test-threads=1 > /tmp/t2-dup.log 2>&1; echo "EXIT_CODE=$?"
grep -c "test result: ok" /tmp/t2-dup.log
```
Expected: `EXIT_CODE=0`. I test di duplicato (username/extension/trunk/queue già esistenti, es. `create_user` su username duplicato → `UsernameTaken`, `create_extension` duplicato → `AlreadyExists`) devono passare invariati.

- [x] **Step 6: Lint**

Run: `cargo clippy --workspace --all-targets -- -D warnings`
Expected: exit 0. Se clippy segnala import inutilizzati nei 5 file, rimuovili.

- [x] **Step 7: Commit**

```bash
git add crates/yggdrasil-db/src/error.rs crates/yggdrasil-db/src/lib.rs crates/yggdrasil-auth/src/user.rs crates/yggdrasil-auth/src/platform_admin.rs crates/yggdrasil-telephony/src/extension.rs crates/yggdrasil-telephony/src/trunk.rs crates/yggdrasil-telephony/src/queue.rs
git commit -m "refactor: is_duplicate_key_error in yggdrasil-db invece di 5 copie"
```

---

### Task 3: `DUMMY_PASSWORD_HASH` in `yggdrasil-auth`

**Files:**
- Modify: `crates/yggdrasil-auth/src/password.rs`
- Modify: `crates/yggdrasil-auth/src/lib.rs:13`
- Modify: `crates/yggdrasil-server/src/login.rs:21`
- Modify: `crates/yggdrasil-server/src/platform_auth.rs:24`

**Interfaces:**
- Consumes: nessuna interfaccia da task precedenti.
- Produces: `pub const yggdrasil_auth::DUMMY_PASSWORD_HASH: &str`, consumato da `login.rs` e `platform_auth.rs`.

- [x] **Step 1: Verifica che i due valori siano identici**

Run: `grep -n "DUMMY_PASSWORD_HASH: &str" crates/yggdrasil-server/src/login.rs crates/yggdrasil-server/src/platform_auth.rs`
Expected: due righe. Confronta le stringhe (devono essere uguali carattere per carattere). Se differiscono, fermati e riporta.

- [x] **Step 2: Aggiungi la costante in `password.rs` e re-esportala**

In `crates/yggdrasil-auth/src/password.rs` aggiungi (sopra le funzioni, dopo gli `use`), copiando il valore esatto da `login.rs:21`:
```rust
/// Hash fittizio usato per far costare a un login con utente sconosciuto lo
/// stesso tempo di una verifica reale (anti-enumerazione).
pub const DUMMY_PASSWORD_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$Al25+p6PHu7rvG+tgf7xpg$qD5dngLO8KnHmUAPBB5yqF/pI5xwYnZ8VZdh7CVKA/I";
```

In `crates/yggdrasil-auth/src/lib.rs`, sostituisci `pub use password::{hash_password, verify_password};` con:
```rust
pub use password::{DUMMY_PASSWORD_HASH, hash_password, verify_password};
```

- [x] **Step 3: Rimuovi le due costanti locali e importa quella pubblica**

In `crates/yggdrasil-server/src/login.rs` elimina la riga 21 (`const DUMMY_PASSWORD_HASH: ...`) e aggiungi `use yggdrasil_auth::DUMMY_PASSWORD_HASH;` nel blocco `use` (o estendi un `use yggdrasil_auth::...` già presente). Fai lo stesso in `crates/yggdrasil-server/src/platform_auth.rs` (riga 24). Le chiamate `verify_password(&form.password, DUMMY_PASSWORD_HASH)` restano invariate.

- [x] **Step 4: Esegui i test di login**

Run:
```bash
cargo test -p yggdrasil-server --test login --test platform_auth -- --test-threads=1 > /tmp/t3-login.log 2>&1; echo "EXIT_CODE=$?"
```
Expected: `EXIT_CODE=0`. In particolare il test di login con utente sconosciuto che restituisce lo stesso 401 di password errata deve passare.

- [x] **Step 5: Lint**

Run: `cargo clippy --workspace --all-targets -- -D warnings`
Expected: exit 0.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-auth/src/password.rs crates/yggdrasil-auth/src/lib.rs crates/yggdrasil-server/src/login.rs crates/yggdrasil-server/src/platform_auth.rs
git commit -m "refactor: DUMMY_PASSWORD_HASH in yggdrasil-auth, condivisa dai due login"
```

---

### Task 4: Centralizzare versioni in `[workspace.dependencies]` e allineare `base64` a 0.23.1

**Files:**
- Modify: `Cargo.toml` (root, sezione `[workspace.dependencies]`)
- Modify: `crates/yggdrasil-acl/Cargo.toml:16`
- Modify: `crates/yggdrasil-auth/Cargo.toml:18`
- Modify: `crates/yggdrasil-telephony/Cargo.toml:15`
- Modify: `crates/yggdrasil-ari/Cargo.toml:16-17`
- Modify: `crates/yggdrasil-server/Cargo.toml:37-40`
- Modify: `crates/yggdrasil-asterisk-supervisor/Cargo.toml:15-16,25`
- Modify: `crates/yggdrasil-updater/Cargo.toml:21`
- Modify: `Cargo.lock` (rigenerato da cargo)

**Interfaces:**
- Consumes: nessuna interfaccia da task precedenti.
- Produces: `[workspace.dependencies]` con `base64 = "0.23.1"`, `serde_json = "1.0.151"`, `inventory = "0.3.24"`. Nessuna API pubblica cambia.

- [x] **Step 1: Verifica il drift attuale**

Run: `grep -A1 '^name = "base64"$' Cargo.lock`
Expected: due versioni (`0.22.1` e `0.23.1`). Questo è il drift da eliminare.

- [x] **Step 2: Aggiungi le voci in `[workspace.dependencies]` della root**

Nel `Cargo.toml` radice, in fondo alla sezione `[workspace.dependencies]` (non è ordinata alfabeticamente, aggiungi in fondo), aggiungi:
```toml
base64 = "0.23.1"
serde_json = "1.0.151"
inventory = "0.3.24"
```
(`tempfile = "3.27.0"` è già presente.)

- [x] **Step 3: Converti le dipendenze letterali a `workspace = true`**

- `crates/yggdrasil-acl/Cargo.toml`: `inventory = "0.3.24"` → `inventory = { workspace = true }`
- `crates/yggdrasil-auth/Cargo.toml`: `base64 = "0.23.1"` → `base64 = { workspace = true }`
- `crates/yggdrasil-telephony/Cargo.toml`: `base64 = "0.23.1"` → `base64 = { workspace = true }`
- `crates/yggdrasil-ari/Cargo.toml`: `serde_json = "1.0.151"` → `serde_json = { workspace = true }`; `base64 = "0.23.1"` → `base64 = { workspace = true }`
- `crates/yggdrasil-server/Cargo.toml`: `base64 = "0.23.1"` → `base64 = { workspace = true }`; `serde_json = "1.0.151"` → `serde_json = { workspace = true }`; `inventory = "0.3.24"` → `inventory = { workspace = true }`
- `crates/yggdrasil-asterisk-supervisor/Cargo.toml`: `base64 = "0.22"` → `base64 = { workspace = true }`; `tempfile = "3.27.0"` (in `[dev-dependencies]`) → `tempfile = { workspace = true }`. NON toccare `serde_json` e `axum` in questo task (li gestisce il Task 5).
- `crates/yggdrasil-updater/Cargo.toml`: `tempfile = "3.27.0"` (in `[dev-dependencies]`) → `tempfile = { workspace = true }`

- [x] **Step 4: Rimuovi le 8 dipendenze mai usate da `yggdrasil-server`**

Verificato con grep: nessun riferimento in `crates/yggdrasil-server/src` né `tests`. Elimina da `[dependencies]` di `crates/yggdrasil-server/Cargo.toml` queste righe: `yggdrasil-shared`, `yggdrasil-heimdall`, `yggdrasil-bifrost`, `yggdrasil-tools`, `yggdrasil-sandbox`, `yggdrasil-vault`, `yggdrasil-tui`, `yggdrasil-updater`. NON rimuovere `yggdrasil-acl`, `yggdrasil-db`, `yggdrasil-ari`, `yggdrasil-asterisk-supervisor`, `yggdrasil-telephony`, `yggdrasil-auth`.

Prima di rimuovere, ri-verifica: `grep -rn "yggdrasil_shared\|yggdrasil_heimdall\|yggdrasil_bifrost\|yggdrasil_tools\|yggdrasil_sandbox\|yggdrasil_vault\|yggdrasil_tui\|yggdrasil_updater" crates/yggdrasil-server/` — deve essere vuoto.

- [x] **Step 5: Rigenera il lockfile e verifica il drift**

Run:
```bash
cargo build --workspace > /tmp/t4-build.log 2>&1; echo "BUILD_EXIT=$?"
grep -A1 '^name = "base64"$' Cargo.lock
```
Expected: `BUILD_EXIT=0`. Nel lockfile ora compare una sola `base64` (`0.23.1`). Se la build fallisce per un'API di base64 0.22 usata in `yggdrasil-asterisk-supervisor/src/platform_config.rs` (`base64::engine::general_purpose::STANDARD` + `.decode`), verificato compatibile con 0.23.1 nel sorgente del controller: riporta l'errore esatto e fermati.

- [x] **Step 6: Verifica le dipendenze duplicate**

Run: `cargo tree -d 2>/dev/null | grep -E "^base64|^serde_json" ; echo "DUP_CHECK_DONE"`
Expected: nessuna riga `base64`/`serde_json` con due versioni nel workspace.

- [x] **Step 7: Test completo**

Run: `cargo test --workspace -- --test-threads=1 > /tmp/t4-test.log 2>&1; echo "EXIT_CODE=$?"`
Expected: `EXIT_CODE=0`. In particolare `invalid_base64_public_key_gives_a_clear_error` (`crates/yggdrasil-asterisk-supervisor/tests/platform_config.rs`) deve passare invariato.

- [x] **Step 8: Lint e formattazione**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: exit 0.

- [x] **Step 9: Commit**

```bash
git add Cargo.toml Cargo.lock crates/yggdrasil-acl/Cargo.toml crates/yggdrasil-auth/Cargo.toml crates/yggdrasil-telephony/Cargo.toml crates/yggdrasil-ari/Cargo.toml crates/yggdrasil-server/Cargo.toml crates/yggdrasil-asterisk-supervisor/Cargo.toml crates/yggdrasil-updater/Cargo.toml
git commit -m "chore: centralizza base64/serde_json/inventory/tempfile, rimuovi dipendenze spurie di server"
```

---

### Task 5: Feature `test-fixtures` per i binari fake (G4)

**Files:**
- Modify: `crates/yggdrasil-asterisk-supervisor/Cargo.toml`
- Modify: `crates/yggdrasil-server/Cargo.toml`

**Interfaces:**
- Consumes: Task 4 (versioni centralizzate: `axum` e `serde_json` sono già `workspace = true` o da marcare optional qui).
- Produces: feature `test-fixtures` in entrambi i crate. Il bin `fake_asterisk` (supervisor) e `fake_asterisk_lifecycle_test` (server) esistono solo con la feature. Nessun cambiamento alle API pubbliche.

- [x] **Step 1: Verifica quali deps usa il bin fake e i test del supervisor**

Run:
```bash
grep -rln "serde_json\|axum" crates/yggdrasil-asterisk-supervisor/src | grep -v "/bin/"
grep -n "serde_json\|axum" crates/yggdrasil-asterisk-supervisor/tests/*.rs
```
Expected: la prima non stampa nulla (lib non usa axum/serde_json). La seconda mostra `axum` in `tests/install.rs` (quindi `axum` serve anche come dev-dependency). Se `serde_json` compare nei test, serve anche come dev-dependency.

- [x] **Step 2: Aggiungi la feature e il bin gated al supervisor**

In `crates/yggdrasil-asterisk-supervisor/Cargo.toml`:

Modifica le due righe in `[dependencies]`:
```toml
axum = { workspace = true, optional = true }
serde_json = { workspace = true, optional = true }
```

Aggiungi dopo `[dependencies]` (prima di `[dev-dependencies]`):
```toml
[features]
test-fixtures = ["dep:axum", "dep:serde_json"]

[[bin]]
name = "fake_asterisk"
path = "src/bin/fake_asterisk.rs"
required-features = ["test-fixtures"]
```

In `[dev-dependencies]` aggiungi:
```toml
yggdrasil-asterisk-supervisor = { path = ".", features = ["test-fixtures"] }
axum = { workspace = true }
serde_json = { workspace = true }
```
(`serde_json` in dev-deps solo se lo Step 1 lo ha mostrato nei test; altrimenti ometterlo.)

- [x] **Step 3: Verifica che i test vedano il bin**

Run: `cargo test -p yggdrasil-asterisk-supervisor --test lifecycle -- --test-threads=1 > /tmp/t5-sup.log 2>&1; echo "EXIT_CODE=$?"`
Expected: `EXIT_CODE=0`. `env!("CARGO_BIN_EXE_fake_asterisk")` in `tests/lifecycle.rs` deve risolvere (la self dev-dep attiva la feature).

- [x] **Step 4: Aggiungi la feature e il bin gated al server**

In `crates/yggdrasil-server/Cargo.toml`, aggiungi dopo la sezione `[[bin]] name = "yggdrasil"`:
```toml
[[bin]]
name = "fake_asterisk_lifecycle_test"
path = "src/bin/fake_asterisk_lifecycle_test.rs"
required-features = ["test-fixtures"]

[features]
test-fixtures = []
```

In `[dev-dependencies]` aggiungi:
```toml
yggdrasil-server = { path = ".", features = ["test-fixtures"] }
```

- [x] **Step 5: Verifica che i test vedano il bin server**

Run: `cargo test -p yggdrasil-server --test lifecycle -- --test-threads=1 > /tmp/t5-srv.log 2>&1; echo "EXIT_CODE=$?"`
Expected: `EXIT_CODE=0`. `env!("CARGO_BIN_EXE_fake_asterisk_lifecycle_test")` in `tests/lifecycle.rs:109` deve risolvere.

- [x] **Step 6: Verifica che il release NON produca i bin fake**

Run:
```bash
cargo build --release -p yggdrasil-asterisk-supervisor -p yggdrasil-server > /tmp/t5-rel.log 2>&1; echo "REL_EXIT=$?"
ls target/release/ | grep -c "fake_asterisk" ; echo "FAKE_COUNT_DONE"
```
Expected: `REL_EXIT=0` e `FAKE_COUNT_DONE` preceduto da `0` (nessun file `fake_asterisk*` in `target/release/`). Il binario `yggdrasil` deve invece esistere (`ls target/release/yggdrasil`).

- [x] **Step 7: Test completo, fmt, clippy**

Run:
```bash
cargo test --workspace -- --test-threads=1 > /tmp/t5-test.log 2>&1; echo "EXIT_CODE=$?"
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings; echo "LINT_EXIT=$?"
```
Expected: `EXIT_CODE=0`, `LINT_EXIT=0`.

- [x] **Step 8: Commit**

```bash
git add crates/yggdrasil-asterisk-supervisor/Cargo.toml crates/yggdrasil-server/Cargo.toml Cargo.lock
git commit -m "build: binari fake dietro feature test-fixtures, non nel release"
```

---

### Task 6: Riordinare import e rimuovere alias in `tenant.rs`

**Files:**
- Modify: `crates/yggdrasil-server/src/tenant.rs`

**Interfaces:**
- Consumes: nessuna interfaccia da task precedenti.
- Produces: nessuna interfaccia nuova.

- [x] **Step 1: Leggi le righe di import e il punto d'uso**

Run: `sed -n '1,5p;36,40p;56,70p' crates/yggdrasil-server/src/tenant.rs` e `grep -n "DbTenantStatus" crates/yggdrasil-server/src/tenant.rs`.
Expected: import di `TenantStatus` già presente in testa (riga 4: `use yggdrasil_db::{DbError, TenantStatus};`), un secondo blocco `use yggdrasil_db::{ MongoContext, TenantSlug, TenantStatus as DbTenantStatus, default_tenant, get_tenant, };` dopo `#[cfg(test)] mod tests` (righe 59-65), e uso di `DbTenantStatus` alla riga ~100.

- [x] **Step 2: Unifica gli import in testa e rimuovi l'alias**

Sostituisci la riga 4 con il blocco unificato:
```rust
use yggdrasil_db::{DbError, MongoContext, TenantSlug, TenantStatus, default_tenant, get_tenant};
```
Elimina il blocco di import dopo `#[cfg(test)] mod tests` (le righe `use axum::Router;` … `};` che includono `TenantStatus as DbTenantStatus`), spostando i `use` rimanenti (`axum::Router`, `axum::extract::{Path, Request, State}`, `axum::middleware::Next`, `std::collections::HashMap`) in testa al file, nello stesso blocco di `use` axum/std. Sostituisci `DbTenantStatus` con `TenantStatus` in tutto il file (uso alla riga ~100: `document.status != DbTenantStatus::Active`).

Verifica che non resti nessun `DbTenantStatus` (grep). Se `TenantSlug` o `MongoContext` risultano già importati altrove nel file, evita duplicati.

- [x] **Step 3: Compila e testa il crate**

Run:
```bash
cargo test -p yggdrasil-server --lib --test tenant_resolution -- --test-threads=1 > /tmp/t6-tenant.log 2>&1; echo "EXIT_CODE=$?"
grep -n "DbTenantStatus" crates/yggdrasil-server/src/tenant.rs; echo "ALIAS_GREP_DONE"
```
Expected: `EXIT_CODE=0`, grep senza risultati prima di `ALIAS_GREP_DONE`.

- [x] **Step 4: Lint e formattazione**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`
Expected: exit 0.

- [x] **Step 5: Commit**

```bash
git add crates/yggdrasil-server/src/tenant.rs
git commit -m "refactor: riordina import di tenant.rs, rimuovi alias DbTenantStatus"
```

---

### Task 7: Verifica finale e aggiornamento documentazione di progetto

**Files:**
- Modify: `docs/progress/STATE.md`
- Modify: `docs/progress/JOURNAL.md`

**Interfaces:**
- Consumes: tutto quanto dai Task 1-6.
- Produces: nessuna interfaccia.

- [x] **Step 1: Verifica finale completa**

Run:
```bash
cargo test --workspace -- --test-threads=1 > /tmp/t7-final.log 2>&1; echo "EXIT_CODE=$?"
grep -c "test result: ok" /tmp/t7-final.log
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings; echo "LINT_EXIT=$?"
grep -rn "unwrap()\|expect(\|panic!(" crates/yggdrasil-db/src/error.rs crates/yggdrasil-auth/src/password.rs crates/yggdrasil-server/src/tenant.rs crates/yggdrasil-server/src/login.rs crates/yggdrasil-server/src/platform_auth.rs crates/yggdrasil-acl/src/error.rs; echo "UNWRAP_GREP_DONE"
```
Expected: `EXIT_CODE=0`, `LINT_EXIT=0`, nessun `unwrap`/`expect`/`panic` nuovo (il grep fuori da `#[cfg(test)]` non deve trovare occorrenze). Riporta il conteggio test.

- [x] **Step 2: Aggiorna `docs/progress/STATE.md`**

Aggiungi una voce "Completato" per questo pezzo (stile delle voci precedenti; leggi l'ultima per lo stile): duplicazioni rimosse (`is_duplicate_key_error` in yggdrasil-db, `DUMMY_PASSWORD_HASH` in yggdrasil-auth), varianti morte rimosse, versioni centralizzate e `base64` allineata a 0.23.1, dipendenze spurie di server rimosse, binari fake dietro feature `test-fixtures`. "PROSSIMA AZIONE CONCRETA": sotto-pezzo 3 di 5 completato, restano 2 (correttezza-robustezza, copertura-test). Data in cima: 2026-10-03.

- [x] **Step 3: Aggiorna `docs/progress/JOURNAL.md`**

Voce datata per il pezzo (task completati, verifiche finali, decisioni: pattern self dev-dependency per la feature test-fixtures verificato in scratch; `axum` tenuto in dev-deps per `tests/install.rs`).

- [x] **Step 4: Commit**

```bash
git add docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: aggiorna STATE/JOURNAL per la pulizia backlog debito tecnico"
```

---

## Self-Review

**1. Spec coverage:** G1 (dipendenze, 8 spurie, base64/serde_json/inventory/tempfile, axum/serde_json optional) → Task 4 e Task 5. G2 (varianti morte, allow AriClient) → Task 1. G3 (is_duplicate_key_error, DUMMY_PASSWORD_HASH) → Task 2 e Task 3. G4 (feature test-fixtures) → Task 5. Singola (tenant.rs) → Task 6. Verifica/docs → Task 7. Nessuna gap.

**2. Placeholder scan:** nessun TBD/TODO. Le istruzioni "verifica con sed/grep prima di..." sono controlli concreti con comandi e risultato atteso, non placeholder.

**3. Type consistency:** `is_duplicate_key_error(&mongodb::error::Error) -> bool` definita in Task 2 e usata con la stessa firma. `DUMMY_PASSWORD_HASH: &str` definita in Task 3 e importata con lo stesso nome. Feature `test-fixtures` nominata identicamente in Task 5 e Global Constraints. `axum`/`serde_json` optional in Task 5 dopo che Task 4 le ha già centralizzate (Task 4 esplicitamente non le tocca per il supervisor, Step 3).

**4. Review Focus:** ogni riga ha il suo test o controllo nel task owner (Task 5 Step 6 per release; Task 2 Step 5 per duplicati; Task 3 Step 4 per login; Task 4 Step 7 per base64 invalido; Task 1 Step 1-2 per varianti).

Ordine: Task 1 (codice, indipendente), 2 e 3 (spostamenti), 4 (Cargo.toml), 5 (feature, dopo 4 perché tocca gli stessi Cargo.toml), 6 (tenant.rs), 7 (verifica/docs). Ogni task termina con commit verde.
