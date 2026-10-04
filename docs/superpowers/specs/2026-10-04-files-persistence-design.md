# Backlog residuo, tema 3 — file e persistenza

Stato: approvata dall'utente il 2026-10-04 (brainstorming 2026-10-04).

## Contesto

Tema 3 di 3 del backlog residuo (tema 1, robustezza dei test `lifecycle`, e tema 2, correttezza
runtime, mergiati in `develop` a `57a2e59`). Dopo questo tema resta solo il packaging/deploy,
con un piano proprio.

Scope scelto dall'utente: voci h, j, g. Riferimenti `file:riga` riletti su `develop`.

Obiettivo: tre scritture su disco e su database diventano sicure rispetto a interruzioni e a
chiamate concorrenti. Nessun refactor.

## Vincoli

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione.
- Ogni fix ha almeno un test che fallisce senza il fix. I comandi di test usano
  `--no-fail-fast`, così l'evidenza copre ogni test nuovo.
- Nessuna rinomina e nessuna modifica a codice non elencato.
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`.

## Voci incluse

**H — `generate_config` atomico e serializzato**
(`crates/yggdrasil-telephony/src/config_gen.rs`)
- Oggi: `pjsip.conf` e `queues.conf` sono scritti da `write_secret_file` (`:21-33`), che tronca
  il file esistente e poi scrive; `extensions.conf` da `std::fs::write` (`:133`). Un lettore, o
  un crash a metà, può vedere un file vuoto o parziale. Due richieste CRUD simultanee possono
  intrecciare lettura da Mongo e scrittura.
- Fix, scrittura atomica: ogni file è scritto in un file temporaneo nella stessa directory,
  sincronizzato su disco (`sync_all`), poi rinominato sul nome finale. Il nome temporaneo è
  `.{nome}.tmp` (per esempio `.pjsip.conf.tmp`).
- Permessi: per `pjsip.conf` e `queues.conf` il temporaneo nasce `0600` e viene riportato a
  `0600` prima della scrittura se esisteva già con permessi diversi; il file finale non è mai
  esposto con permessi più ampi. `extensions.conf` mantiene i permessi di default, come oggi.
- Errore durante la scrittura o il rename: il temporaneo viene rimosso e l'errore propagato;
  il file finale preesistente resta intatto.
- Fix, serializzazione: un lock async di processo copre l'intera `generate_config` (lettura
  da Mongo e scrittura dei tre file). Tutti i tenant condividono la stessa directory di
  configurazione, quindi il lock è unico.
- Nessun rollback multi-file: se la scrittura del terzo file fallisce, i primi due restano
  nuovi. Rischio dichiarato.
- Test (`crates/yggdrasil-telephony/tests/config_gen.rs`):
  - scrittura fallita (file finale reso non sostituibile) → ogni file resta intero (quello
    vecchio o quello nuovo), il percorso non sostituibile resta invariato e non resta alcun
    `.tmp`;
  - temporaneo residuo con permessi larghi (`0644`) → i file finali con segreti restano `0600`;
  - dopo una generazione riuscita non resta alcun file `.tmp` nella directory;
  - più chiamate concorrenti a `generate_config` → tutte `Ok`, file finali completi e uguali
    tra loro per contenuto atteso;
  - i test esistenti sui permessi (`:205`, `:234`) restano verdi.

**J — Pulizia dei temporanei dell'updater** (`crates/yggdrasil-updater/src/install.rs`)
- Oggi: se `download_to_file` fallisce (`:69-76`: errore HTTP, timeout, cap superato) resta
  `.download-{version}.tar.gz.tmp`, fino a 512 MiB. Se l'estrazione fallisce (`:96`) restano
  sia il download sia `.extract-{version}.tmp`. Dal tema 2 lo shutdown può anche cancellare il
  future a metà download.
- Fix: in `install_from_url` una guardia rimuove il file di download e la directory di
  estrazione quando esce dallo scope senza successo, quindi anche su cancellazione del future.
  A installazione riuscita non resta alcun temporaneo (come oggi).
- La pulizia vive in `install_from_url`, non in `download_to_file`: il test esistente
  `download_body_stall_hits_timeout` (`:230-259`) legge il file parziale e resta valido.
- Errori di pulizia: ignorati (non devono mascherare l'errore originale).
- Test (`crates/yggdrasil-updater/tests/install.rs`): dopo download fallito per errore HTTP,
  dopo archivio non estraibile e dopo cancellazione del future a metà download, la directory
  del componente non contiene alcun file o directory `.tmp`.

**G — `provision_tenant` serializzato** (`crates/yggdrasil-db/src/tenant.rs`)
- Oggi: tra `find_one` (`:85`) e `insert_one` (`:102`) c'è una finestra TOCTOU, e due resume
  concorrenti di un tenant `Provisioning` applicano le migrazioni in parallelo (`:106-107`).
  Il doc comment (`:69-76`) dichiara la funzione non sicura per chiamanti concorrenti.
- Fix: un lock async di processo attorno all'intera funzione. Due chiamate concorrenti
  vengono eseguite in sequenza: la seconda trova il tenant `Active` e ritorna `Ok(())`.
- Decisione dell'utente: lock di processo, non lease nel database. Non copre due istanze
  `yggdrasil` sullo stesso MongoDB, scenario non previsto: il doc comment lo dichiara.
- Test (`crates/yggdrasil-db/tests/provisioning.rs`): due chiamate concorrenti sullo stesso
  slug nuovo → entrambe `Ok`, tenant `Active`, ogni migrazione eseguita una sola volta
  (contatore nella migrazione di test).

## Dipendenze

- `tokio` con la sola feature `sync` aggiunta a `yggdrasil-db` e `yggdrasil-telephony`
  (già nel workspace).

## Fuori scope

- Rollback multi-file di `generate_config`.
- Lease nel database per il provisioning tra più istanze.
- Estrazione del tar fuori dal runtime async (`spawn_blocking`).
- Le quattro voci emerse dalla review finale del tema 2 (messaggio "Setup completato…" sugli
  stop, scadenza del graceful shutdown HTTP plain, stop differito dalle query Mongo all'avvio,
  disconnessione cross-tenant sul 401): restano a backlog.
- Packaging e deploy.

## Documentazione

- `docs/progress/STATE.md`: voce di completamento e sezione "PROSSIMA AZIONE CONCRETA"
  aggiornata (backlog residuo chiuso salvo le voci a backlog; prossimo pezzo: packaging).
- `docs/progress/JOURNAL.md`: voce di chiusura con decisioni e rischi dichiarati.

## Verifica

- `cargo test --workspace -- --test-threads=1`: tutti i test passano. Il totale sale rispetto
  a 313; il numero esatto va riportato nei documenti di stato.
- `cargo clippy --workspace --all-targets -- -D warnings` e `cargo fmt --all --check` puliti.
- Nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.
- Per ogni voce: evidenza che i test nuovi falliscono senza il fix.
- Output di build e test su file, con `echo EXIT_CODE=$?`.
