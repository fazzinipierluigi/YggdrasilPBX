# Pulizia backlog — copertura test

Stato: bozza, in attesa di approvazione utente (brainstorming 2026-10-03).

## Contesto

Pezzo 5 di 5 della pulizia backlog (logging, sicurezza, debito tecnico e correttezza-robustezza
mergiati in `develop`). Il triage è stato fatto contro i file di test reali, voce per voce.
Scope scelto dall'utente: tutti e 7 gli INCLUDI.

Obiettivo: chiudere i buchi di copertura che possono far passare regressioni reali. Nessun
refactor dei test esistenti, nessuna rinomina. Ogni test nuovo deve fallire sul codice che
protegge (o essere dichiarato come guardia di comportamento già corretto).

## Voci incluse

**T1 — Anti-enumerazione lato platform** (`crates/yggdrasil-server/tests/platform_auth.rs`)
- Oggi: esiste `login_with_wrong_password_returns_401` (riga 110). Manca il caso username
  sconosciuto. Il tenant ha già `login_with_unknown_username_returns_same_401_as_wrong_password`.
- Test: username inesistente su `/platform/login` → 401, stesso body e stesso status della
  password sbagliata.

**T2 — Update via PUT e 404 senza rigenerazione** (`tests/extensions.rs`, `tests/trunks.rs`)
- Oggi: `queues.rs:238` testa l'update con `PUT`. Extensions e trunks no (le route `put(update_handler)`
  esistono in `src/extensions.rs:247` e `src/trunks.rs:239`).
- Test: `PUT` valido → 200 e config rigenerata. `PUT` su numero/nome inesistente → 404 e
  config NON rigenerata (verificare il file `extensions.conf` / `pjsip.conf` con mtime o
  contenuto invariato). Stesso per `DELETE` su inesistente.

**T3 — Assertion `ari_username` strette** (`crates/yggdrasil-asterisk-supervisor/src/config.rs:90`,
`src/platform_config.rs:142`, `tests/asterisk_config.rs:46`)
- Oggi: `contains("yggdrasil")`, soddisfatto anche dal `data_dir` che contiene il nome del progetto.
- Fix: asserzione sulla riga esatta del campo, es. `contains("ari_username: \"yggdrasil\"")`
  per Debug, e `contains("username=yggdrasil")` o forma reale per il file ari.conf. Verificare la
  forma reale prima di scrivere l'asserzione.

**T4 — C5, multibyte positivo** (`crates/yggdrasil-auth/src/password.rs`, test module)
- Test: 8 caratteri multibyte (es. "àèìòùàèì" con 8 scalari) → `Ok`. Complementa il test negativo
  a 7 caratteri.

**T5 — C7, lista vuota e duplicati** (`crates/yggdrasil-acl/tests/assignment.rs`)
- Test A: assignment presente con `role_slugs = []` → `resolve_effective_roles` restituisce
  `Vec` vuoto (early return, nessuna query su roles).
- Test B: `role_slugs = ["a", "a"]` → contratto attuale: due Role identici, nell'ordine di
  `role_slugs`. Il test fissa il contratto, non lo cambia (decisione del pezzo 4).

**T6 — C3, `Host` non UTF-8** (`crates/yggdrasil-server/tests/redirect.rs`)
- Test: richiesta raw con header `Host` contenente byte non UTF-8 → 400 senza `Location`.
  Stessa tecnica del test `request_without_host_gets_400_and_no_location`.

**T7 — Shutdown verifica sottosistemi attivi** (`crates/yggdrasil-server/tests/lifecycle.rs:103`)
- Oggi: `clean_shutdown_stops_both_subsystems_successfully` controlla solo `result.is_ok()`.
  Non verifica che HTTP e Asterisk fossero attivi prima dello shutdown.
- Fix: prima di inviare lo shutdown, `GET /ping` sulla porta HTTP → `pong`, e richiesta ARI
  autenticata (`/ari/asterisk/ping` con le credenziali di `asterisk_config`) → 200. Solo dopo,
  `shutdown_tx.send(())`.

## Voci scartate (con motivo)

- Anti-wipe (backlog b): già isolato. `crates/yggdrasil-acl/tests/permission_empty_inventory.rs:50`
  (`does_not_wipe_permissions_created_by_a_previous_non_empty_import`) fallisce solo sulla guardia.
- Elevazione per modulo (backlog c): il bypass di `extractor.rs` non dipende dal modulo. Il gap è
  teorico.
- Rinomina di `concurrent_writes_survive_a_concurrent_reopen_without_corrupting_lines`: churn senza
  beneficio. La correttezza è garantita dal `Mutex<File>`.
- Test di log-dir con container Mongo superfluo: costo di esecuzione, nessun rischio di regressione.
- Porta ARI casuale nel test setup: già annotata, valore basso.

## Voci separate (non sono test)

- Cookie non invalidato nella risposta 401 con sessione scaduta (spec dice che va rimosso).
  È un fix di correttezza: piano separato dopo questo pezzo.
- Collisione cross-entità (Extension e Queue con stesso numero nello stesso context): già nel
  backlog correttezza, non testabile senza decidere il comportamento.

## Testing

Il pezzo è solo test, nessuna modifica al codice di produzione. Se un test nuovo fallisce sul
codice attuale, non lo si adatta al codice: si ferma il pezzo, si registra il bug e si decide
(nuovo piano o ruling esplicito nel ledger).

Definition of Done: `cargo test --workspace -- --test-threads=1` exit 0 verificato senza pipe
(output su file, `echo EXIT_CODE=$?`), `cargo fmt --all -- --check`, `cargo clippy --workspace
--all-targets -- -D warnings`. Zero `unwrap`/`expect`/`panic` introdotti in `src/` di produzione.
Il conteggio test sale rispetto a 287: il numero esatto va riportato in JOURNAL.

## Fuori scope

- Qualunque modifica al codice di produzione.
- Cookie su 401 e collisione cross-entità (sezione "Voci separate").
