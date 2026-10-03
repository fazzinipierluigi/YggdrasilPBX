# Pulizia backlog — debito tecnico (stile)

Stato: bozza, in attesa di approvazione utente (brainstorming 2026-10-03).

## Contesto

Pezzo 3 di 5 della pulizia backlog (dopo logging e sicurezza, entrambi mergiati in
`develop`). Il triage è stato rifatto da zero su `docs/progress/JOURNAL.md` e verificato
contro il codice reale (HEAD eb6bf99): 28 voci di natura stile/debito tecnico. Nessuna
risultava già risolta; una (il `clone` in `insert_one` di `auth`) era un claim errato e
viene scartata. Le restanti sono state divise in incluse e scartate.

Obiettivo: pulizia **mirata**. Ogni modifica deve togliere un costo reale (drift di
versioni, dipendenze spurie nel release, codice morto che confonde, duplicazione che
può divergere). Niente refactor estetici.

## Voci incluse

**G1 — Dipendenze (Cargo.toml)**
- `base64`: `0.22` in `yggdrasil-asterisk-supervisor`, `0.23.1` in ari/auth/server. Due
  versioni compilate nel workspace. Allineare a una sola, centralizzata in
  `[workspace.dependencies]`.
- `serde_json`: `1` in `yggdrasil-asterisk-supervisor`, `1.0.151` altrove. Stesso trattamento.
- `inventory` (`0.3.24` letterale in `yggdrasil-acl` e `yggdrasil-server`) e `tempfile`
  (letterale in `yggdrasil-asterisk-supervisor` e `yggdrasil-updater`): centralizzare in
  `[workspace.dependencies]` e usare `{ workspace = true }`.
- 8 dipendenze di dominio dichiarate in `yggdrasil-server` ma mai usate in `src/` né in
  `tests/`: `yggdrasil-shared`, `yggdrasil-heimdall`, `yggdrasil-bifrost`,
  `yggdrasil-tools`, `yggdrasil-sandbox`, `yggdrasil-vault`, `yggdrasil-tui`,
  `yggdrasil-updater`. Rimuoverle. Verificare con `cargo build` che nessun crate dipenda
  transitivamente in modo che serva la dichiarazione diretta.

**G2 — Varianti di errore morte** (costruite mai, o solo nei test)
- `AclError::Forbidden` (duplicata concettualmente da `AclRejection::Forbidden`, mai
  costruita fuori dai test).
- `AclError::RoleNotFound` (mai costruita fuori dai test; il test di messaggio in
  `error.rs` va aggiornato o rimosso insieme).
- `AuthError::InvalidCredentials` (mai costruita).
- `SupervisorError::ProcessExitedUnexpectedly` (mai costruita).
- `#[allow(dead_code)]` stantio su `AriClient` (`yggdrasil-ari/src/client.rs`): tutti i
  campi sono ora usati da `ping()`; rimuovere l'allow.

**G3 — Duplicazioni**
- `is_duplicate_key_error`: copiata identica in 5 file (`auth/src/user.rs`,
  `auth/src/platform_admin.rs`, `telephony/src/{trunk,extension,queue}.rs`). Spostare in
  `yggdrasil-db` come funzione pubblica; `yggdrasil-auth` e `yggdrasil-telephony` la
  importano già come dipendenza diretta di `yggdrasil-db`.
- `DUMMY_PASSWORD_HASH`: costante identica in `yggdrasil-server/src/login.rs` e
  `yggdrasil-server/src/platform_auth.rs`. Spostare in `yggdrasil-auth` come costante
  pubblica, usata da entrambi.

**G4 — Binari di test nel release**
- `yggdrasil-asterisk-supervisor/src/bin/fake_asterisk.rs` e
  `yggdrasil-server/src/bin/fake_asterisk_lifecycle_test.rs` sono compilati nel build di
  release. I test li richiedono via `env!("CARGO_BIN_EXE_...")`, quindi devono restare
  `[[bin]]`.
- Approccio scelto con l'utente: feature non-default `test-fixtures`, `required-features`
  sul `[[bin]]`, e il crate si auto-dichiara in `[dev-dependencies]` con
  `features = ["test-fixtures"]`. `cargo test` attiva la feature da solo; il build di
  release no. Nessun cambio ai comandi di test.
- Le dipendenze usate solo dal binario fake (`axum` e `serde_json` in
  `yggdrasil-asterisk-supervisor`) diventano `optional = true`, attivate dalla feature.

**Singola**
- `yggdrasil-server/src/tenant.rs`: alias `DbTenantStatus` e blocco di `use` dopo
  `#[cfg(test)] mod tests`. Riordinare in testa al file, rimuovere l'alias se non
  necessario.

## Voci scartate

- Letterali `"active"`, `"tenants"`, `"_schema_migrations"` ripetuti in `yggdrasil-db`:
  rischio nullo, beneficio estetico.
- Helper `TenantDocument::tenant_slug()`: solo 2 call site (YAGNI).
- Macro `declare_permission!`: mai implementata, ma `inventory::submit!` funziona senza
  problemi. Non serve.
- `drop_username_index` con nome indice hardcoded: indice stabile, nessun cambio previsto.
- `#[allow(clippy::too_many_arguments)]` su `create_trunk`/`update_trunk`: refactor a
  struct = churn per beneficio minimo.
- `Config.domain` letto solo nei test: campo previsto dallo spec, rimuoverlo cambia il
  contratto.
- Doc di modulo mancante in `platform_config.rs`: estetica.
- `CryptoProvider` side effect in `load_tls_config`; naming di `ServerConfigError::Bind`:
  cosmetica, nessun consumer esterno.
- Vincolo `http_port ≠ https_port` solo in `load_config`: il percorso di produzione passa
  sempre da `load_config`.
- `default_tenant` con stringa letterale senza indice dedicato: scala trascurabile.
- Voci dubbie ("incoerenze di derive", "STATE.md Fornisce incompleto"): non attuabili
  senza dettagli puntuali.
- `insert_one(x.clone())` "evitabile": il clone è necessario, il valore viene restituito
  dopo l'insert.

## Verifica

- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace -- --test-threads=1` verdi, exit code verificato senza pipe.
- Nessun `unwrap`/`expect`/`panic!` introdotto in `src/`.
- Dopo G4: `cargo build --release -p yggdrasil-asterisk-supervisor` e
  `cargo build --release -p yggdrasil-server` non devono produrre i binari `fake_*`. Verificare
  con `ls target/release/` (assenza di `fake_asterisk*`).
- Dopo G1: `cargo tree -d` (dipendenze duplicate) non deve mostrare più `base64` o
  `serde_json` in due versioni nel workspace.

## Fuori scope

- Refactor di `ServerConfigError` o delle strutture di config.
- Riallineamento di `ari.conf` alla finestra di esposizione (già annotato nel backlog
  sicurezza, pezzo separato).
- Qualunque voce di correttezza/robustezza o copertura test (pezzi 4 e 5).
