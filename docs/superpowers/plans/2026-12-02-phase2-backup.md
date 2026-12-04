# Backup e ripristino (Fase 2, pezzo 8) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** backup cifrato e pianificabile di MongoDB (controllo e tenant, con gli indici) e dei file sorgente (audio, segreterie), ripristino di un tenant a caldo da pannello, TUI e REST, ripristino completo a freddo da riga di comando, con audit, controllo in `check-security` e prova su Asterisk reale.

**Architecture:**
- Un modulo `backup/` nel server: `catalog.rs` (cosa entra), `archive.rs` (formato tar.gz cifrato con age, manifesto, chiavi, verifica), `mongo.rs` (dump e scrittura di un DB con indici), `ops.rs` (backup, elenco, ripristino di un tenant, lucchetto), `schedule.rs` (pianificatore), `settings.rs` (documento `platform_config` `_id: "backup"`), `cli.rs` (comandi `backup` e `restore`), `rest.rs`.
- Pannello e TUI seguono il modello della sicurezza: servizio unico per web e TUI, testi condivisi in `yggdrasil-ui/src/backup.rs`, audit in `platform_audit`.
- Nessuno strumento esterno: driver `mongodb`, crate `tar`, `flate2`, `sha2` già presenti, più il crate nuovo `age`.

**Tech Stack:** Rust (Axum, Leptos/rust-ui, ratatui), MongoDB (driver 3.x, BSON), `age` (X25519), `tar` + `flate2`, `jiff`, Asterisk 22.11.

**Spec:** `docs/superpowers/specs/2026-12-02-phase2-backup-design.md`

## Global Constraints

- **Git**
  - Branch `feat/phase2-backup`.
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; valori serde e campi JSON in italiano come nella spec.
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità del codice**
  - Nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `cargo fmt --all --check` e `cargo clippy --workspace --all-targets -- -D warnings` puliti, in due chiamate separate.
- **Test**
  - Mai `cargo test` sull'intera workspace o su tutti i test del server: un crate o un file di test alla volta (`-p <crate>`, `--test <file>`, `--lib`).
  - Mai `cargo test` in background, mai due suite insieme, mai due comandi cargo nello stesso comando.
  - Ogni comando cargo con `TMPDIR=$PWD/target/tmp`. Ogni test con MongoDB (testcontainers) sotto `flock target/tmp/testcontainers.lock` e con `RUST_TEST_THREADS=4`, per esempio: `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock cargo test -p yggdrasil-server --test backup_mongo`.
  - Zero container testcontainers rimasti a fine task. Negli agenti in parallelo nessun test con testcontainers.
  - Non toccare container, processi o cartelle `duskterm-*`. Mai `pkill -f`: fermare per PID.
- **Privilegi:** il servizio resta senza privilegi; `packaging/yggdrasil.service`, lo script OpenRC e `install.sh` non cambiano. Sotto `/var/lib/yggdrasil` root non crea né modifica nulla (invariante di `install.sh`).
- **Segreti:** nessuna identità age, password SIP o dei trunk, PIN o `MONGODB_URI` in log, audit, risposte REST, riepiloghi `.yggbak.json` o messaggi d'errore.
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi. Testi, etichette e validazioni condivisi con la TUI in `yggdrasil-ui/src/backup.rs`, come `src/security.rs`. Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Valori**

  | Voce | Valore |
  |---|---|
  | cartella | `/var/lib/yggdrasil/backups`, 0700, creata dal servizio; file 0600, proprietario `yggdrasil` |
  | nome del file | `yggdrasil-AAAAMMGG-HHMMSS-<tipo>.yggbak` (UTC), riepilogo `<nome>.yggbak.json`, temporaneo `<nome>.yggbak.part` |
  | tipi | `pianificato`, `manuale`, `prima_del_ripristino` |
  | chiavi | `backups/chiavi.age-identity`, 0600, un'identità age per riga; si cifra con la prima, si decifra con tutte |
  | lucchetto | `backups/.lock` (`flock`), preso da ogni backup e ripristino, servizio e riga di comando |
  | impostazioni | `platform_config` `_id: "backup"`: `pianificato` (sì), `ora` (`02:30`, `HH:MM` locale), `conserva` (7, da 1 a 90), `includi_segreterie` (sì), `chiave_salvata` (no), `ultimo_esito` |
  | rotazione | solo i `pianificato`, si tengono gli ultimi `conserva` |
  | spazio minimo | il doppio dell'ultimo backup, oppure 100 MiB se non ce n'è uno |
  | formato | `manifest.json` ultimo membro, `formato: 1`; `mongo/<db>/<collezione>.bson`; `files/sounds/<slug>/…`; `files/voicemail/<slug>/…` |
  | DB temporaneo | `tenant_<slug>__ripristino` |
  | escluse (controllo) | `platform_sessions`, `platform_audit`, `security_bans` |
  | escluse (tenant) | `sessions`, `audit_log`, `cdr`, `recordings`, `parked_calls`, `conference_sessions`, `breakglass_grants`, `voicemail_notifications`, `voicemail_written_pins` |
  | `platform_config` per `_id` | `security` sì; `security_runtime` mai; `backup` solo le impostazioni; `asterisk` solo se la destinazione non ne ha uno |
  | audit | `backup.run`, `backup.settings`, `backup.download`, `backup.delete`, `backup.restore.tenant`, `backup.restore.full`, `backup.key.view` |
  | uscite CLI | 0 riuscito, 1 errore, 64 uso sbagliato |
  | `check-security` | errore se pianificato e ultimo backup riuscito più vecchio di 48 h; avviso se `chiave_salvata` è falso o la cartella non è 0700 |

## Ordine e parallelismo (nota per l'esecutore)

- Il Task 1 è il cancello: le sue risposte possono cambiare i Task 3 e 4.
- Il Task 2 (archivio) e il Task 3 (MongoDB) sono indipendenti dopo lo Step 0 del Task 2 (tipi del manifesto): in parallelo, in worktree separati. Il Task 2 non usa testcontainers; i test Mongo del Task 3 girano nel suo worktree solo se il Task 2 non ne sta usando (il Task 2 non ne usa), uno alla volta.
- Il Task 4 dopo il 2 e il 3.
- Il Task 5 (riga di comando) e il Task 6 (REST, audit, `check-security`) dopo il 4, in parallelo; i test Mongo di uno dei due girano dopo il merge dell'altro.
- Il Task 7 (web) e il Task 8 (TUI) dopo il 6, in parallelo. `yggdrasil-ui/src/backup.rs` e i tipi condivisi li scrive il Task 7 come primo passo e li committa prima che il Task 8 parta.
- Il Task 9 alla fine.

## Review Focus

1. **Collezioni nuove nei prossimi pezzi:** qualcuno aggiunge una collezione e non la classifica. Atteso: il test di copertura fallisce in CI; a runtime la collezione entra nel backup con un avviso (test nel Task 3).
2. **Ripristino che fallisce a metà:** un indice unico violato o MongoDB che cade mentre si copia. Atteso: il tenant torna da solo allo stato di prima dal backup «prima del ripristino»; se non ci riesce resta sospeso con il nome del file da usare (test nel Task 4, con un guasto iniettato).
3. **Ora del backup nel cambio d'ora:** `02:30` il giorno del passaggio all'ora legale e il giorno del ritorno in Europe/Rome. Atteso: un solo backup per giornata, mai saltato (test nel Task 4).
4. **File copiati a mano nella cartella:** un `.yggbak` senza riepilogo, uno troncato, un file con un nome strano (`../x`, spazi). Atteso: il primo si elenca decifrandolo, il secondo compare come illeggibile senza bloccare l'elenco, il terzo non si elenca né si scarica (test nel Task 4 e nel Task 6).
5. **Riavvio del servizio durante un backup:** resta un `.part`. Atteso: il backup successivo lo cancella; l'elenco non lo mostra; `ultimo_esito` non dice «riuscito» (test nel Task 4).

---

### Task 1: Prove preliminari (cancello del piano)

**Files:**
- Create: `docs/progress/tasks/2026-12-02-prova-backup.md`
- Modify: `Cargo.toml` (workspace: `age`), `crates/yggdrasil-server/Cargo.toml`

Domande a cui rispondere, ognuna con l'evidenza (comando e output) nel documento:
1. **`age` su musl:** il crate `age` (ultima versione stabile, senza feature `ssh`/`plugin`) compila nel binario statico. Prova: aggiungere la dipendenza, un test unitario minimo cifra e decifra 1 MiB in streaming, poi `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh` esce con 0. Annotare l'aumento di dimensione del binario.
2. **Permessi MongoDB:** con un utente con il solo ruolo `readWriteAnyDatabase` (come `docs/mongodb.md`), funzionano `listCollections`, `listIndexes`, `createIndexes` su un DB nuovo, `drop` di una collezione e la scomparsa del DB temporaneo quando l'ultima collezione è cancellata? `dropDatabase` è permesso? Prova con un testcontainer con autenticazione o con un `mongosh` nel container della prova; il risultato decide come il Task 3 cancella il DB temporaneo.
3. **PIN di segreteria:** leggere `import_from_file` (`crates/yggdrasil-telephony/src/config_gen_voicemail.rs`) e il suo chiamante in `config_gen.rs`. Rispondere: senza hash in `voicemail_written_pins` e con un `voicemail.conf` presente, l'import sovrascrive i PIN di MongoDB? E senza file? Indicare il punto esatto in cui il Task 4 deve saltare l'import a caldo (nome della funzione e del parametro da aggiungere).
4. **Sessioni e stato del tenant:** dove si legge `TenantStatus::Suspended` (`yggdrasil-db/src/tenant.rs`, `server/src/tenant.rs`) e cosa vede un utente del tenant (login, pannello, REST, TUI). Serve una funzione `set_tenant_status`? Esiste già un modo di cancellare tutte le sessioni di un tenant?

- [x] **Step 1: Rispondere alle quattro domande** nel documento.
- [x] **Step 2: Se una risposta contraddice la spec**, scriverlo in fondo al documento sotto «Vincoli per i task successivi», con la correzione proposta.
- [x] **Step 3: Commit** `test: prove preliminari del backup` (dipendenza `age`, test minimo, documento).

### Task 2: Archivio cifrato, manifesto e chiavi

**Files:**
- Create: `crates/yggdrasil-server/src/backup/mod.rs`, `crates/yggdrasil-server/src/backup/manifest.rs`, `crates/yggdrasil-server/src/backup/archive.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (o `main.rs`, dove stanno i moduli)
- Test: unitari in `archive.rs` e `crates/yggdrasil-server/tests/backup_archive.rs` (senza Mongo)

**Interfaces:**
- Produces (in `crate::backup::manifest`, Step 0; il resto in `crate::backup::archive`):
  - `pub const FORMAT: u32 = 1;`
  - `enum BackupKind { Scheduled, Manual, PreRestore }`, serde `pianificato` / `manuale` / `prima_del_ripristino`.
  - `struct Manifest { formato: u32, versione: String, creato: jiff::Timestamp, tipo: BackupKind, segreterie: bool, databases: Vec<DbEntry>, members: Vec<MemberEntry> }`; `DbEntry { name: String, tenant: Option<String>, migrations: Vec<String> /* "owner:version" */, collections: Vec<CollectionEntry> }`; `CollectionEntry { name: String, documents: u64, indexes: Vec<mongodb::bson::Document> }`; `MemberEntry { path: String, size: u64, sha256: String }`.
  - `struct Summary { tipo, creato, versione, dimensione: u64, tenants: Vec<String>, segreterie: bool }` (il riepilogo `.yggbak.json`).
  - `struct KeyRing`: `load_or_create(dir: &Path) -> Result<KeyRing, ArchiveError>` (crea il file 0600 con una nuova identità se manca), `recipient() -> age::pq::Recipient` (della prima), `primary_secret() -> secrecy::SecretString` (per `backup chiave`), `add_front(dir, identity_text: &str) -> Result<bool, ArchiveError>` (true se aggiunta), `parse_identity(text) -> Result<age::pq::Identity, ArchiveError>` (tipi `age::pq`, ibridi ML-KEM-768 + X25519: le API X25519 sono deprecate in age 0.13; togliere la feature `legacy` se non serve).
  - `struct ArchiveWriter`: `create(dir: &Path, name: &str, recipient) -> Result<Self, _>` (scrive `<name>.part`), `add_bytes(path: &str, data: &[u8])`, `add_file(path: &str, src: &Path)`, `finish(self, manifest_without_members: Manifest) -> Result<FinishedArchive { path, size, manifest }, _>`: aggiunge `manifest.json` con i `members` raccolti, chiude, rinomina in `.yggbak`, scrive il riepilogo 0600.
  - `fn verify(path: &Path, keys: &KeyRing) -> Result<Manifest, ArchiveError>`: decifra in streaming, ricalcola gli SHA-256 di ogni membro, confronta con il manifesto (membri mancanti, in più o diversi = errore).
  - `fn for_each_member(path, keys, f: impl FnMut(&str, &mut dyn Read) -> Result<(), ArchiveError>) -> Result<(), ArchiveError>`: secondo passaggio, per chi applica il contenuto.
  - `fn file_name(kind: BackupKind, at: jiff::Timestamp) -> String` e `fn is_valid_name(name: &str) -> bool` (regex esatta `^yggdrasil-\d{8}-\d{6}-(pianificato|manuale|prima_del_ripristino)\.yggbak$`).
  - `enum ArchiveError` con varianti tipizzate, messaggi in italiano senza segreti: `WrongKey`, `Corrupt { member }`, `Truncated`, `UnknownFormat(u32)`, `Io(...)`.

- [x] **Step 0: Scrivere e committare per primi** `backup/mod.rs` e `backup/manifest.rs` (solo tipi serde: `FORMAT`, `BackupKind`, `Manifest`, `DbEntry`, `CollectionEntry`, `MemberEntry`, `Summary`), commit `feat: tipi del manifesto dei backup`. Il Task 3 parte da questo commit.
- [x] **Step 1: Scrivere i test falliti:**
  - `round_trip_preserves_members_and_manifest`
  - `manifest_is_the_last_member_and_lists_every_other_member`
  - `tampered_byte_is_rejected` (un byte cambiato a metà del file → `Corrupt` o errore di age, mai `Ok`)
  - `truncated_file_is_rejected`
  - `wrong_key_is_rejected_with_wrong_key_error`
  - `second_identity_in_keyring_still_decrypts` (cifrato con la vecchia prima, poi `add_front` di una nuova: si decifra)
  - `keyring_file_is_created_0600`
  - `summary_has_no_secrets_and_is_0600`
  - `part_file_is_renamed_only_on_finish`
  - `names_are_validated` (`../x.yggbak`, `a b.yggbak`, `yggdrasil-20261202-023000-manuale.yggbak` valido)
  - `plaintext_secret_does_not_appear_in_the_file` (un membro con `segreto-sip-123`: il file cifrato non contiene quella stringa)
- [x] **Step 2: Eseguire `TMPDIR=$PWD/target/tmp cargo test -p yggdrasil-server --test backup_archive`: FAIL**
- [x] **Step 3: Implementare** con `tar` + `flate2` (gzip, livello predefinito) dentro lo stream di `age`, tutto in streaming (niente archivio intero in memoria). Gli SHA-256 con `sha2`.
- [x] **Step 4: Eseguire i test: PASS.**
- [x] **Step 5: Commit** `feat: archivio cifrato dei backup con manifesto e chiavi`

### Task 3: Catalogo delle collezioni e dump/scrittura dei DB

**Files:**
- Create: `crates/yggdrasil-server/src/backup/catalog.rs`, `crates/yggdrasil-server/src/backup/mongo.rs`
- Modify: `crates/yggdrasil-server/src/backup/mod.rs`
- Test: `crates/yggdrasil-server/tests/backup_mongo.rs` (Mongo)

**Interfaces:**
- Consumes: i tipi di `crate::backup::manifest` (Step 0 del Task 2: `DbEntry`, `CollectionEntry`).
- Produces (in `crate::backup::catalog` e `crate::backup::mongo`):
  - `enum DbKind { Control, Tenant }`; `const CONTROL_INCLUDED`, `CONTROL_EXCLUDED`, `TENANT_INCLUDED`, `TENANT_EXCLUDED: &[&str]`; `fn classify(kind: DbKind, name: &str) -> Classification { Included, Excluded, Unknown }`. Le esclusioni sono quelle della tabella dei Valori; le inclusioni tutte le altre collezioni create dalle migrazioni oggi.
  - `const PLATFORM_CONFIG_NEVER: &[&str] = &["security_runtime"];`
  - `async fn dump_database(db: &Database, kind: DbKind, sink: &mut dyn FnMut(&str, Vec<u8>) -> Result<(), BackupDbError>) -> Result<Vec<CollectionEntry>, BackupDbError>`: per ogni collezione inclusa o `Unknown` (con `tracing::warn!` per le `Unknown`), legge in ordine di `_id` a blocchi e passa a `sink` il percorso `mongo/<db>/<collezione>.bson` e i documenti BSON concatenati (blocchi multipli allo stesso percorso sono ammessi solo se il sink li concatena: scegliere un solo membro per collezione, accumulando in un file temporaneo se serve, non in memoria). Raccoglie `listIndexes` tranne `_id_` e il conteggio. In `platform_config` salta gli `_id` di `PLATFORM_CONFIG_NEVER`.
  - `async fn write_collection(db: &Database, entry: &CollectionEntry, docs: &mut dyn Read) -> Result<u64, BackupDbError>`: svuota la collezione (`delete_many({})`), crea gli indici del backup che mancano, inserisce a blocchi da 1000; ritorna i documenti scritti; errore se diverso da `entry.documents`. Serve al ripristino a freddo e al DB temporaneo.
  - `async fn swap_collection(client, temp_db: &str, target_db: &str, name: &str) -> Result<(), BackupDbError>`: `renameCollection` dal DB temporaneo al DB vero con `dropTarget: true` (comando sul DB `admin`; permesso a `readWriteAnyDatabase`, prova del Task 1).
  - `fn migrations_of(db: &Database) -> Vec<String>` (async) e `fn unknown_migrations(entry_migrations: &[String], known: &[(&str, u32)]) -> Vec<String>`; `fn known_migrations() -> Vec<(&'static str, u32)>` raccoglie tutti i `MigrationSet` del binario (tenant: `TENANT_MIGRATIONS`; controllo: `SECURITY_MIGRATIONS`, `PLATFORM_ADMIN_MIGRATIONS`).
  - `async fn drop_temp_database(client, name)`: cancella le collezioni una per una (il DB sparisce quando è vuoto). Mai `Database::drop`: `dropDatabase` è negato al ruolo `readWriteAnyDatabase` e i testcontainer senza autenticazione non lo scoprirebbero; un test controlla che il codice non lo chiami (per esempio cercando `.drop(` sul tipo `Database` nel modulo).

- [x] **Step 1: Scrivere i test falliti** (Mongo):
  - `every_collection_is_classified_exactly_once`: crea il DB di controllo con tutte le sue migrazioni e un tenant con `TENANT_MIGRATIONS`, inserisce un documento in ogni collezione nota, e verifica che ogni collezione presente sia in esattamente uno dei due elenchi.
  - `unknown_collection_is_included_with_a_warning`
  - `dump_and_write_round_trip_documents_and_indexes`: un DB con un indice unico e un indice TTL; dopo `write_collection` su un DB vuoto, documenti uguali (tipi BSON compresi: `ObjectId`, date, `Decimal128`, binari) e indici uguali.
  - `write_refuses_when_document_count_differs`
  - `platform_config_security_runtime_is_never_dumped`
  - `unknown_migration_is_reported_by_name`
  - `temp_database_is_dropped`
- [x] **Step 2: Eseguire `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock cargo test -p yggdrasil-server --test backup_mongo`: FAIL**
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire i test: PASS.**
- [x] **Step 5: Commit** `feat: catalogo delle collezioni e dump dei DB per il backup`

### Task 4: Operazioni — backup, elenco, ripristino di un tenant, pianificatore

**Files:**
- Create: `crates/yggdrasil-server/src/backup/settings.rs`, `ops.rs`, `schedule.rs`
- Modify: `crates/yggdrasil-server/src/main.rs` (creazione della cartella all'avvio, chiavi, avvio del pianificatore con lo shutdown come `nightly.rs`); `crates/yggdrasil-db/src/tenant.rs` (`set_tenant_status(control, slug, from, to) -> Result<bool, _>` compare-and-set; il controllo di bootstrap `is_platform_bootstrapped` conta i tenant in qualunque stato); `crates/yggdrasil-auth/src/session.rs` (`delete_all_sessions(tenant_db)`).
- Test: `crates/yggdrasil-server/tests/backup_ops.rs` (Mongo), unitari in `schedule.rs`

**Interfaces:**
- Consumes: Task 2 (`ArchiveWriter`, `verify`, `for_each_member`, `KeyRing`, `Summary`, `file_name`, `is_valid_name`), Task 3 (`dump_database`, `write_collection`, `unknown_migrations`, `known_migrations`, `drop_temp_database`, catalogo).
- Produces:
  - `settings.rs`: `struct BackupSettings { pianificato: bool, ora: String, conserva: u32, includi_segreterie: bool }` con `Default` dei Valori e `validate()`; `struct BackupState { chiave_salvata: bool, ultimo_esito: Option<Outcome> }`; `struct Outcome { at: Timestamp, riuscito: bool, durata_ms: u64, dimensione: Option<u64>, file: Option<String>, errore: Option<String> }`; `load(control)`, `save_settings(control, &BackupSettings)`, `set_key_saved(control, bool)`, `record_outcome(control, &Outcome)`.
  - `ops.rs`:
    - `struct BackupCtx { mongo: MongoContext, dir: PathBuf, data_dir: PathBuf, config_dir: PathBuf, keys: KeyRing }` e `BackupCtx::from_platform(mongo, dir)` (legge `platform_config` `_id: "asterisk"` per i percorsi).
    - `struct BackupLock` con `try_acquire(dir) -> Result<BackupLock, Busy>` (`flock` non bloccante su `.lock`, via `rustix`).
    - `async fn run_backup(ctx: &BackupCtx, kind: BackupKind) -> Result<FinishedBackup { name, size }, BackupError>`: lucchetto, cancellazione dei `.part` rimasti, controllo dello spazio, dump di controllo e tenant, file audio e segreterie, `finish`, `verify` (se fallisce: cancella e errore), rotazione dei `pianificato`, `record_outcome`.
    - `fn list_backups(dir, keys) -> Vec<Listing { name, summary: Option<Summary>, leggibile: bool }>` (dal riepilogo; se manca si decifra; se illeggibile `leggibile: false`), ordinati dal più recente.
    - `fn delete_backup(dir, name) -> Result<(), BackupError>` (anche il riepilogo).
    - `async fn restore_tenant(ctx: &BackupCtx, regen: &dyn Regenerate, name: &str, slug: &str) -> Result<RestoreReport { safety_backup: String }, RestoreError>` con i passi del §7.2 della spec; in caso di errore dal passo 6 al 9 ripristina dal backup di sicurezza e restituisce `RestoreError::RolledBack { cause, safety_backup }` o `RestoreError::StuckSuspended { cause, safety_backup }`.
    - `trait Regenerate { async fn regenerate_after_restore(&self, slug: &str) -> Result<(), String>; }`: l'implementazione vera esegue le migrazioni del tenant e la rigenerazione normale con reload (gli hash dei PIN del tenant sono già vuoti, quindi l'import non tocca i suoi PIN); i test usano un finto che può fallire a comando.
    - Ordine dei passi 5-8 del §7.2: preso `GENERATE_LOCK` → `Suspended` (compare-and-set) → `swap_collection` per ogni collezione inclusa → scambio dei file → svuota `voicemail_written_pins` del tenant → `Active` → rilascio del lucchetto → `regenerate_after_restore` → `delete_all_sessions`. Nessuna rigenerazione può girare con il tenant sospeso.
    - `enum BackupError`/`RestoreError` tipizzati, con `Busy` (→ 409), `NotFound`, `UnknownMigrations(Vec<String>)`, `NoSpace { need, free }`, `TenantNotInBackup`.
  - `schedule.rs`: `fn next_run(now: &jiff::Zoned, ora: jiff::civil::Time) -> jiff::Zoned` con disambiguazione `compatible`; `async fn run_backup_scheduler(ctx, shutdown)`: dorme fino a `next_run` o al massimo 1 h, rilegge le impostazioni, non esegue se `ultimo_esito` riuscito è della stessa giornata locale.

- [x] **Step 1: Scrivere i test falliti:**
  - unitari: `next_run_on_spring_forward_day_runs_once_after_the_gap`, `next_run_on_fall_back_day_runs_once`, `next_run_after_todays_success_is_tomorrow`, `settings_default_and_limits` (`conserva` 0 e 91 rifiutati, `ora` `24:00` e `2:3` rifiutate)
  - Mongo: `backup_contains_control_tenants_sounds_and_voicemail`, `backup_without_voicemail_when_disabled`, `scheduled_backups_rotate_and_manual_ones_stay`, `leftover_part_is_removed_and_not_listed`, `second_backup_while_locked_is_busy`, `not_enough_space_fails_cleanly` (spazio simulato con una soglia iniettata), `listing_handles_missing_summary_truncated_file_and_bad_names`
  - Mongo: `restore_tenant_brings_back_config_files_and_indexes`, `restore_tenant_leaves_other_tenants_and_platform_untouched`, `restore_tenant_keeps_excluded_collections`, `restore_tenant_clears_web_sessions`, `restore_tenant_makes_a_safety_backup_first`, `restore_tenant_failure_rolls_back` (il finto `Regenerate` fallisce: il tenant torna come prima, `Active`), `restore_tenant_refuses_unknown_migrations`, `restore_tenant_creates_a_missing_tenant`, `restore_tenant_pins_come_from_the_backup` (PIN cambiato dopo il backup e `voicemail.conf` su disco con il PIN nuovo: dopo il ripristino vale quello del backup), `restore_tenant_keeps_other_tenants_phone_changed_pins`, `no_regeneration_runs_while_the_tenant_is_suspended`, `platform_stays_bootstrapped_with_the_only_tenant_suspended`
- [x] **Step 2: Eseguire `… cargo test -p yggdrasil-server --test backup_ops` e `… --lib backup::schedule`: FAIL**
- [x] **Step 3: Implementare.** Il pianificatore parte in `main.rs` accanto a `nightly`; la cartella e le chiavi non si preparano all'avvio: nascono al primo uso (i backup interni sono spenti di default).
- [x] **Step 4: Eseguire i test: PASS.** Poi i test esistenti toccati dalla modifica alla rigenerazione (`--test voicemail_api`, `--test config`) e `--lib`.
- [x] **Step 5: Commit** `feat: backup, elenco e ripristino di un tenant con pianificatore`

### Task 5: Riga di comando — `backup`, `backup chiave`, `restore`

**Files:**
- Create: `crates/yggdrasil-server/src/backup/cli.rs`
- Modify: `crates/yggdrasil-server/src/main.rs` (rami `backup` e `restore` prima di `service_main`, come `check-security`)
- Test: unitari in `cli.rs` (parsing), `crates/yggdrasil-server/tests/backup_cli.rs` (Mongo)

**Interfaces:**
- Consumes: Task 4 (`BackupCtx`, `run_backup`, `BackupLock`), Task 2 (`KeyRing`, `verify`, `for_each_member`), Task 3 (`write_collection`, `unknown_migrations`).
- Produces:
  - `fn parse_backup_args(&[String]) -> Result<BackupCommand, UsageError>`: `backup [--config P] [--uscita DIR]`, `backup chiave [--config P]`.
  - `fn parse_restore_args(&[String]) -> Result<RestoreArgs { file, chiave: Option<PathBuf>, config, si: bool }, UsageError>`.
  - `async fn full_restore(ctx: &BackupCtx, args: &RestoreArgs, confirm: &mut dyn FnMut(&Summary) -> bool) -> Result<FullRestoreReport { orphan_tenant_dbs: Vec<String> }, RestoreError>` con i passi del §7.3: rifiuta se il socket della TUI (`[tui] socket` di `config.toml`) risponde; verifica; regole di `platform_config` per `_id`; DB dei tenant non nel backup elencati e lasciati; file estratti; identità aggiunta in cima se nuova; hash dei PIN (`voicemail_written_pins`) dei tenant ripristinati svuotati; audit `backup.restore.full` con utente `cli`.
  - Controllo dell'utente: tutti e tre i comandi rifiutano (uscita 1) se l'utente effettivo non è il proprietario di `/var/lib/yggdrasil/backups`, con il suggerimento `runuser -u yggdrasil -- yggdrasil …` (`su -s /bin/sh yggdrasil -c '…'` su Alpine).

- [x] **Step 1: Scrivere i test falliti:** parsing (`--si`, `--chiave`, argomenti sconosciuti → 64); Mongo: `full_restore_rebuilds_dbs_indexes_and_files`, `full_restore_keeps_target_asterisk_document`, `full_restore_restores_backup_settings_but_not_outcome`, `full_restore_lists_orphan_tenant_dbs_without_dropping`, `full_restore_adds_the_used_identity_first`, `full_restore_refuses_when_service_socket_answers`, `full_restore_writes_the_audit_entry`, `backup_cli_output_dir_writes_a_verifiable_file`, `commands_refuse_a_different_user` (con un proprietario simulato).
- [x] **Step 2: Eseguire i test: FAIL.**
- [x] **Step 3: Implementare.** `backup chiave` stampa solo l'identità, senza altro testo su stdout (per poterla redirigere).
- [x] **Step 4: Eseguire i test: PASS.**
- [x] **Step 5: Commit** `feat: comandi backup e restore`

### Task 6: REST, audit e `check-security`

**Files:**
- Create: `crates/yggdrasil-server/src/backup/rest.rs`, `crates/yggdrasil-server/src/services/backup.rs`
- Modify: `crates/yggdrasil-server/src/services/platform_audit.rs` (azioni), `crates/yggdrasil-server/src/security/check.rs` (controllo «backup»), router della piattaforma
- Test: `crates/yggdrasil-server/tests/backup_api.rs`, `crates/yggdrasil-server/tests/security_check.rs`

**Interfaces:**
- Consumes: Task 4.
- Produces:
  - Servizio unico per REST, web e TUI in `services/backup.rs`: `status`, `save_settings`, `run_now`, `delete`, `restore_tenant`, `mark_key_saved`, `reveal_key` (solo web, mai REST né TUI), ognuno con `PlatformCtx` e audit.
  - Rotte (autenticazione di piattaforma, come `security/rest.rs`): `GET /platform/backup`, `PUT /platform/backup/impostazioni`, `POST /platform/backup/esegui` (202 con il nome; il backup gira in un task), `GET /platform/backup/file/{nome}` (download in streaming, `Content-Disposition: attachment`), `DELETE /platform/backup/file/{nome}`, `POST /platform/backup/file/{nome}/ripristina` con `{"tenant": "slug"}`. Nome non valido → 400; inesistente → 404; lucchetto preso → 409; migrazioni sconosciute → 422 con i nomi.
  - `check-security`: controllo nuovo «backup» secondo la riga dei Valori; il numero dei controlli passa da 12 a 13.

- [x] **Step 1: Scrivere i test falliti:** `status_lists_backups_and_settings`, `settings_validation_returns_422`, `run_now_returns_202_and_the_file_appears`, `run_now_while_busy_is_409`, `download_streams_the_file_and_audits`, `bad_names_are_400_and_never_touch_the_disk` (`..%2Fx`, `%2Fetc%2Fpasswd`), `delete_audits_and_removes_summary`, `restore_endpoint_restores_and_audits`, `rest_never_returns_the_key` (nessuna rotta contiene `AGE-SECRET-KEY`), `non_platform_user_gets_401_or_403`; in `security_check.rs`: `backup_check_errors_after_48h`, `backup_check_warns_when_key_not_saved`, `backup_check_warns_on_dir_mode`.
- [x] **Step 2: Eseguire i test: FAIL.**
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire i test: PASS.**
- [x] **Step 5: Commit** `feat: REST, audit e controllo dei backup`

### Task 7: Pannello web

**Files:**
- Create: `crates/yggdrasil-ui/src/backup.rs` (testi, etichette, validazioni condivisi), `crates/yggdrasil-ui/src/pages/backup.rs`, `crates/yggdrasil-ui/src/server/backup.rs`, `crates/yggdrasil-server/src/ui_backup.rs`
- Modify: navigazione di piattaforma, `pages/mod.rs`, registrazione delle server function
- Test: `crates/yggdrasil-server/tests/ui_backup.rs`

- [x] **Step 1: Scrivere e committare per primi** `yggdrasil-ui/src/backup.rs` e i tipi di `server/backup.rs`, così il Task 8 può partire.
- [x] **Step 2: Scrivere i test falliti:** la pagina risponde solo agli amministratori di piattaforma; «Esegui ora» crea un file; il salvataggio delle impostazioni valida come la REST; il ripristino richiede lo slug digitato uguale; «Mostra chiave di recupero» scrive `backup.key.view` e la risposta contiene la chiave solo dopo la conferma; «Ho salvato la chiave» toglie l'avviso; il download usa la rotta del Task 6 con la sessione del pannello.
- [x] **Step 3: Eseguire i test: FAIL.**
- [x] **Step 4: Implementare** la pagina «Backup» del §8.3 della spec: schede «Stato» e «Pianificazione», tabella «Backup» con Scarica / Ripristina un tenant / Cancella, dialoghi di conferma rust-ui, toast Sonner per gli esiti. Il ripristino avvisa che le chiamate del tenant possono cadere.
- [x] Step 5: Eseguire i test: PASS. Screenshot chiaro e scuro a 1440 e a 390 delle tre parti, guardati; correggere quello che si taglia o esce dalla scheda. (Test verdi; screenshot finali non riusciti, chromium bloccato sulla navigazione: vedi task-7-report.md)
- [x] **Step 6: Commit** `feat: pannello dei backup`

### Task 8: TUI

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/backup.rs`, `crates/yggdrasil-server/src/tui_channel/backup.rs`
- Modify: `crates/yggdrasil-tui/src/protocol.rs` (`Op::PlatformBackup*`), `ui/mod.rs`, `tui_channel/dispatch.rs`
- Test: `crates/yggdrasil-tui` (render e protocollo), `crates/yggdrasil-server/tests/tui_channel.rs`

- [x] **Step 1: Scrivere i test falliti:** render della sezione con un elenco e con l'avviso «chiave non salvata»; esegui, cancella e ripristina passano dal servizio del Task 6; il ripristino chiede lo slug digitato; nessuna operazione di download o di lettura della chiave nella TUI.
- [x] **Step 2: Eseguire i test: FAIL.**
- [x] **Step 3: Implementare** con i testi di `yggdrasil-ui/src/backup.rs`.
- [x] **Step 4: Eseguire i test: PASS.**
- [x] **Step 5: Commit** `feat: backup nella TUI`

### Task 8b: Backup interni opzionali, disattivati di default

Richiesta dell'utente (2026-12-03): chi usa un sistema di backup esterno non attiva quello
interno. Spec §1 punto 7, §6.1 «Backup interni disattivati», §8.3, §8.6.

**Files:** `backup/settings.rs`, `backup/schedule.rs`, `backup/ops.rs` (o `backup/mod.rs` per
`BackupShared`), `services/backup.rs`, `backup/view.rs`, `security/check.rs`,
`crates/yggdrasil-ui/src/backup.rs` e `server/backup.rs`, `pages/backup.rs`,
`yggdrasil-tui/src/ui/backup.rs`; test in `tests/backup_ops.rs`, `tests/backup_api.rs`,
`tests/security_check.rs`, `tests/ui_backup.rs`, `render_backup.rs`.

- [x] **Step 1: Test** — `BackupSettings::default().pianificato == false`; il pianificatore con
  impostazioni spente non crea cartella né chiave; `check_backup` con `scheduled=false` e
  nessun file → `ok` con nota «Backup interni disattivati», senza avvisi su chiave e cartella;
  con spento ma un file presente → avvisi come prima; `BackupStatusView` espone `disabled`
  (spento e nessun backup) e la pagina/TUI mostrano il testo condiviso `DISABLED_NOTICE` al
  posto dell'avviso sulla chiave.
- [x] **Step 2: Implementazione** — default `pianificato: false`; il pianificatore legge le
  impostazioni da Mongo prima di `backup.ctx()` e non costruisce il contesto se spento; lo
  stato per pagina e TUI si calcola senza creare il contesto quando spento; testo condiviso
  in `yggdrasil-ui/src/backup.rs`.
- [x] **Step 3: Suite toccate** (una alla volta, regole dei test) e commit
  `feat: backup interni opzionali, disattivati di default`.

### Task 9: Prova end-to-end e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `16n`, dopo la 16m e prima della 17; sezione 21 per permessi e segreti dei backup); `packaging/README.md`; `docs/mongodb.md` (sezione Backup); `docs/roadmap.md`; `docs/progress/JOURNAL.md`; `docs/progress/STATE.md`.

- [x] **Step 1: Scrivere la sezione 16n** con i 9 casi del §9 della spec. I comandi da riga di comando girano con `runuser -u yggdrasil --` su Debian e `su -s /bin/sh yggdrasil -c` su Alpine. Il caso 5 imposta `ora` a un minuto avanti e aspetta al massimo 3 minuti. Il caso 8 costruisce il backup con la migrazione inventata decifrando, cambiando il manifesto e ricifrando con l'identità della macchina (uno script nel test, non una funzione del prodotto).
- [x] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [x] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0 e 16n verde.
- [x] **Step 4: Lo stesso su `alpine-3.22`.**
- [x] **Step 5: Eseguire i test per crate, uno alla volta, più clippy e fmt.** Atteso: 0 falliti e nessun container rimasto.
- [x] **Step 6: Aggiornare README (sezione backup: cosa c'è, cosa no, chiave di recupero, `yggdrasil.env` e `config.toml` da salvare a parte, ripristino su macchina nuova passo per passo), `docs/mongodb.md`, roadmap, JOURNAL e STATE** con esiti, limiti reali e le scelte del piano.
- [x] **Step 7: Commit** `test: prova end-to-end del backup e ripristino`
