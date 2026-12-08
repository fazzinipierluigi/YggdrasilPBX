# Copertura test Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Chiudere sette buchi di copertura test (T1–T7 della spec), senza modificare il codice di produzione.

**Architecture:** Solo aggiunte e rafforzamenti di test in crate esistenti. Ogni test nuovo segue il pattern del test vicino già presente, indicato per nome in ogni task.

**Tech Stack:** Rust, axum 0.8, tokio, reqwest 0.13, mongodb (testcontainers), argon2.

**Spec:** `docs/superpowers/specs/2026-10-03-test-coverage-design.md`

## Global Constraints

- Nessuna modifica a codice fuori dai file di test elencati, eccetto le asserzioni di T3 nei test già elencati.
- Nessun `unwrap`/`expect`/`panic` in `src/` di produzione (nei test è ammesso).
- Se un test nuovo fallisce sul codice attuale: non adattare il codice. Fermarsi, registrare nel ledger, riportare BLOCKED.
- DoD: `cargo test --workspace -- --test-threads=1` exit 0 verificato senza pipe (output su file, `echo EXIT_CODE=$?`), `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`.
- Commenti e messaggi di commit in italiano. Nessun trailer AI nei commit.
- `$SCRATCH` = `/tmp/claude-1000/-home-gigi-Scrivania-Projects-YggdrasilPBX/9a3a19af-cf7a-4c00-81a4-6bd7c4adfe0e/scratchpad`.

## Review Focus

1. Username sconosciuto su `/platform/login` deve dare 401 identico alla password sbagliata (body e status).
2. `PUT` su inesistente deve dare 404 e NON rigenerare la config; `PUT` valido deve rigenerarla.
3. Asserzioni su `ari_username` devono verificare il campo, non un sottostringa che può venire dal `data_dir`.
4. Password di 8 caratteri multibyte deve essere accettata.
5. `role_slugs` vuoto con assignment presente: nessun errore, nessuna query su roles.
6. `Host` non UTF-8: 400 senza `Location`.
7. Shutdown: HTTP e ARI devono rispondere prima dello shutdown, non solo dopo.

---

### Task A: T1, T4, T6 — tre aggiunte di test piccole

**Files:**
- Modify: `crates/yggdrasil-server/tests/platform_auth.rs` (nuovo test)
- Modify: `crates/yggdrasil-auth/src/password.rs` (test nel `mod tests` esistente)
- Modify: `crates/yggdrasil-server/tests/redirect.rs` (nuovo test)

**Interfaces:**
- Consumes: helper esistenti `test_router`, `login_with_wrong_password_returns_401` (platform_auth.rs:110, da copiare come pattern); `hash_password` (password.rs); `start_redirect_server` (redirect.rs).
- Produces: nessuno.

- [x] **Step 1: T1, username sconosciuto su platform**

In `platform_auth.rs`, copia la struttura di `login_with_wrong_password_returns_401` (riga 110) e cambia lo username in uno inesistente. Asserzioni: stesso status (401) e stesso body della password sbagliata per lo username esistente. Il test deve fare due richieste (username sconosciuto, password sbagliata con username esistente) e confrontare status e body.

Nome: `platform_login_unknown_username_returns_same_401_as_wrong_password`.

Run: `cargo test -p yggdrasil-server --test platform_auth -- --test-threads=1 > "$SCRATCH/tA1.log" 2>&1; echo EXIT_CODE=$?` → 0.

- [x] **Step 2: T4, multibyte positivo**

In `crates/yggdrasil-auth/src/password.rs`, nel `mod tests`:

```rust
    #[test]
    fn hash_password_accepts_eight_multibyte_characters() {
        // 8 caratteri scalari, più di 8 byte UTF-8.
        let result = hash_password("àèìòùàèì");
        assert!(result.is_ok());
    }
```

Run: `cargo test -p yggdrasil-auth > "$SCRATCH/tA4.log" 2>&1; echo EXIT_CODE=$?` → 0.

- [x] **Step 3: T6, Host non UTF-8**

In `crates/yggdrasil-server/tests/redirect.rs`, copia la struttura di `request_without_host_gets_400_and_no_location` e invia `Host` con byte non UTF-8:

```rust
#[tokio::test]
async fn request_with_non_utf8_host_gets_400_and_no_location() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let base_url = start_redirect_server().await;
    let addr = base_url.trim_start_matches("http://");
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut request = b"GET /acme HTTP/1.0\r\nHost: ".to_vec();
    request.extend_from_slice(&[0xff, 0xfe]);
    request.extend_from_slice(b"\r\n\r\n");
    stream.write_all(&request).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let raw = String::from_utf8_lossy(&raw).to_string();

    assert!(raw.starts_with("HTTP/1.1 400") || raw.starts_with("HTTP/1.0 400"), "{raw}");
    assert!(!raw.to_ascii_lowercase().contains("location:"), "{raw}");
}
```

Se hyper rifiuta la richiesta prima del router (400 da hyper, senza il nostro handler), il test resta valido solo se la risposta è 400 senza `Location`. Documenta nel report se il 400 arriva da hyper o dal handler.

Run: `cargo test -p yggdrasil-server --test redirect > "$SCRATCH/tA6.log" 2>&1; echo EXIT_CODE=$?` → 0.

- [x] **Step 4: Commit**

```bash
git add crates/yggdrasil-server/tests/platform_auth.rs crates/yggdrasil-auth/src/password.rs crates/yggdrasil-server/tests/redirect.rs
git commit -m "test: copre anti-enumerazione platform, password multibyte e Host non UTF-8"
```

---

### Task B: T2 — PUT e 404 senza rigenerazione

**Files:**
- Modify: `crates/yggdrasil-server/tests/extensions.rs` (test nuovi)
- Modify: `crates/yggdrasil-server/tests/trunks.rs` (test nuovi)

**Interfaces:**
- Consumes: pattern di `queues.rs:238` (`update_with_scrittura_permission_replaces_members`) per il PUT valido; `get_unknown_number_returns_404` (extensions.rs:225) per il 404 e per lo scenario di setup.
- Produces: nessuno.

- [x] **Step 1: PUT valido per extensions**

Copia la struttura di `queues.rs:238` adattandola a extension: crea un'extension, `PUT` con un campo modificato (es. display name), asserzione 200 e che il valore sia aggiornato in lettura. Asserzione aggiuntiva: il file `extensions.conf` nella config dir è stato rigenerato (contenuto cambiato rispetto a prima del PUT).

Nome: `put_valid_extension_updates_and_regenerates_config`.

- [x] **Step 2: PUT su inesistente non rigenera**

Stessa struttura. Prima del PUT leggi il contenuto di `extensions.conf`. Esegui `PUT` su un numero inesistente. Asserzioni: status 404; contenuto di `extensions.conf` identico al precedente.

Nome: `put_unknown_extension_returns_404_and_does_not_regenerate_config`.

- [x] **Step 3: DELETE su inesistente non rigenera**

Stesso schema con `DELETE`. Nome: `delete_unknown_extension_returns_404_and_does_not_regenerate_config`.

- [x] **Step 4: Stessi tre test per trunks**

Ripeti i tre test in `trunks.rs` sul file `pjsip.conf`. Nomi analoghi con `trunk`. Il file da controllare è quello che `write_secret_file` produce per trunks (verifica il path nel test esistente o in `config_gen.rs` tramite grep sul nome del file).

- [x] **Step 5: Verifica**

Run: `cargo test -p yggdrasil-server --test extensions --test trunks -- --test-threads=1 > "$SCRATCH/tB.log" 2>&1; echo EXIT_CODE=$?` → 0.

Se il 404 non rigenera non è vero nel codice, il test fallisce: NON adattare il codice. BLOCKED con output.

- [x] **Step 6: Commit**

```bash
git add crates/yggdrasil-server/tests/extensions.rs crates/yggdrasil-server/tests/trunks.rs
git commit -m "test: copre update via PUT e 404 senza rigenerazione config per extensions e trunks"
```

---

### Task C: T3 — asserzioni ari_username strette

**Files:**
- Modify: `crates/yggdrasil-asterisk-supervisor/src/config.rs` (solo il test module, riga ~90)
- Modify: `crates/yggdrasil-asterisk-supervisor/src/platform_config.rs` (solo il test module, riga ~142)
- Modify: `crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs` (riga ~46)

**Interfaces:**
- Consumes: la forma reale dei campi nei file generati (verificare prima).
- Produces: nessuno.

- [x] **Step 1: Verifica forma reale**

Leggi i punti dove il valore viene serializzato: `Debug` impl a mano di `config.rs` e `platform_config.rs` (il campo `ari_username`), e la generazione di `ari.conf` in `asterisk_config.rs` (grep del campo `username` o `ari_username` nel sorgente di `yggdrasil-asterisk-supervisor/src/`). Annota la forma esatta (es. `ari_username: "yggdrasil"` in Debug, `username = yggdrasil` in ari.conf).

- [x] **Step 2: Asserzione stretta**

Sostituisci ogni `contains("yggdrasil")` con un'asserzione sulla riga del campo con la forma verificata. Ad esempio, per Debug: `contains("ari_username: \"yggdrasil\"")`. Per ari.conf: la riga esatta del campo username.

Verifica di non vacuità: scegli uno username diverso dal nome del progetto (es. `"svc-ari"`) nel test e asserisci la riga con quel valore. Così una `contains` su `data_dir` non passa.

- [x] **Step 3: Verifica**

Run: `cargo test -p yggdrasil-asterisk-supervisor > "$SCRATCH/tC.log" 2>&1; echo EXIT_CODE=$?` → 0.

- [x] **Step 4: Commit**

```bash
git add crates/yggdrasil-asterisk-supervisor/src/config.rs crates/yggdrasil-asterisk-supervisor/src/platform_config.rs crates/yggdrasil-asterisk-supervisor/tests/asterisk_config.rs
git commit -m "test: asserzioni ari_username sulla riga del campo, non sottostringa"
```

---

### Task D: T5 — assignment, lista vuota e duplicati

**Files:**
- Modify: `crates/yggdrasil-acl/tests/assignment.rs`

**Interfaces:**
- Consumes: `insert_role` (assignment.rs:8), `resolve_effective_roles` (src, firma invariata), pattern di `resolve_effective_roles_preserves_assignment_order_and_skips_missing` (riga ~110).
- Produces: nessuno.

- [x] **Step 1: Lista vuota con assignment presente**

Assegna un utente con `role_slugs = []` (via `assign_roles` con `vec![]`). Chiama `resolve_effective_roles`. Asserzione: `Ok` con `Vec` vuoto.

Nome: `resolve_effective_roles_returns_empty_for_assignment_with_no_slugs`.

- [x] **Step 2: Slug duplicati (contratto attuale)**

Inserisci il ruolo `a`. Assegna `role_slugs = ["a", "a"]`. Asserzione: due Role con slug `a`, nell'ordine di `role_slugs`. Il test fissa il contratto attuale (decisione del pezzo 4: duplicato preservato). Commento in italiano che lo dice esplicitamente.

Nome: `resolve_effective_roles_keeps_duplicate_slugs_as_assigned`.

- [x] **Step 3: Verifica**

Run: `cargo test -p yggdrasil-acl --test assignment -- --test-threads=1 > "$SCRATCH/tD.log" 2>&1; echo EXIT_CODE=$?` → 0.

- [x] **Step 4: Commit**

```bash
git add crates/yggdrasil-acl/tests/assignment.rs
git commit -m "test: copre lista ruoli vuota e slug duplicati in resolve_effective_roles"
```

---

### Task E: T7 — shutdown verifica sottosistemi attivi

**Files:**
- Modify: `crates/yggdrasil-server/tests/lifecycle.rs` (test `clean_shutdown_stops_both_subsystems_successfully`, riga ~103)

**Interfaces:**
- Consumes: `run_with_asterisk` (invariato), `test_asterisk_config`, `test_http_config`, `free_port` (helper già nel file).
- Produces: nessuno.

- [x] **Step 1: Aggiungi check pre-shutdown**

Nel test esistente, dopo il `sleep(300ms)` e PRIMA di `shutdown_tx.send(())`:
1. HTTP: `reqwest::get(format!("http://127.0.0.1:{http_port}/ping"))` → status 200, body `pong`.
2. ARI: GET `http://127.0.0.1:{asterisk_config.ari_port}/ari/asterisk/ping` con `basic_auth(asterisk_config.ari_username, Some(asterisk_config.ari_password))` → 200. Il fake asterisk può impiegare un po' ad avviarsi: ripeti in un loop limitato (es. fino a 5 s, ogni 100 ms) prima di asserire.

Asserzioni con messaggi in italiano, es. `"ARI non risponde prima dello shutdown"`.

Il valore di `asterisk_config` va clonato o letto prima che venga mosso in `run_with_asterisk` (verifica il borrow: usa `ari_port`, `ari_username`, `ari_password` copiati prima dello spawn).

- [x] **Step 2: Verifica**

Run: `cargo test -p yggdrasil-server --test lifecycle -- --test-threads=1 > "$SCRATCH/tE.log" 2>&1; echo EXIT_CODE=$?` → 0.

- [x] **Step 3: Commit**

```bash
git add crates/yggdrasil-server/tests/lifecycle.rs
git commit -m "test: lo shutdown verifica che HTTP e ARI rispondano prima di fermarsi"
```

---

### Task F: verifica finale e documentazione

**Files:**
- Modify: `docs/progress/STATE.md`, `docs/progress/JOURNAL.md`

- [x] **Step 1: Suite completa**

```bash
cargo test --workspace -- --test-threads=1 > "$SCRATCH/final-test.log" 2>&1; echo EXIT_CODE=$?
cargo clippy --workspace --all-targets -- -D warnings > "$SCRATCH/final-clippy.log" 2>&1; echo EXIT_CODE=$?
cargo fmt --all -- --check > "$SCRATCH/final-fmt.log" 2>&1; echo EXIT_CODE=$?
```
Tutti devono dare 0. Conta i test passati (`grep "^test result"`), attesi più di 287.

- [x] **Step 2: Docs**

Aggiorna STATE.md e JOURNAL.md: pezzo 5 completato, elenco commit, conteggio test, backlog residuo (cookie su 401, collisione cross-entità, e i deferred dei pezzi precedenti). Segna la pulizia backlog completa dei 5 pezzi.

- [x] **Step 3: Commit docs**

```bash
git add docs/progress/STATE.md docs/progress/JOURNAL.md
git commit -m "docs: stato pezzo 5 copertura test, pulizia backlog completa"
```
