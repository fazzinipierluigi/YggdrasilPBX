# Portafoglio credenziali (Fase 5, pezzo 1) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** portafoglio credenziali del tenant: segreti (`token`, `basic`, `database`) con valore cifrato XChaCha20-Poly1305 sotto una chiave per tenant derivata (HKDF-SHA256) da una chiave maestra in `<data_dir>/vault/master.key` fuori da MongoDB; valore scritto e sostituito ma mai riletto da nessuna interfaccia; `resolve` interno per i pezzi 2-6; backup con la chiave e ricifratura al ripristino; modulo RBAC `Vault` (seed 15); 6 rotte v1; pannello («Automazioni» → «Credenziali») e TUI; controllo 18 di `check-security`; prova end-to-end `f5a`.

**Architecture:**
- **`yggdrasil-vault`** (crate oggi vuoto): crittografia pura (`crypto.rs`), file della chiave maestra (`keyfile.rs`), documento e migrazioni (`store.rs`), tipi `SecretKind`, `SecretValue`, `VaultError`, stato `Vault` (chiave caricata o assente), trait `SecretReferences`. Nessuna dipendenza dal server.
- **Servizio** `services::vault` nel server (validazione, CRUD, limiti, audit, `decryptable`, `used_by`), usato da v1, pannello e TUI; `Vault` nello stato del server, caricato all'avvio.
- **v1** `api_v1/vault.rs`; **pannello** `ui_vault.rs` + `yggdrasil-ui/src/{vault.rs,server/vault.rs}`; **TUI** via `MANAGE_BACKEND` come webhook e token personali; **backup** (`backup/catalog.rs`, file della chiave nel manifesto, ricifratura nel ripristino); **controllo 18** in `security/check.rs`.

**Tech Stack:** Rust (axum 0.8, tokio, utoipa 5, serde, mongodb); crate nuovi `chacha20poly1305` (XChaCha20Poly1305), `hkdf`, `zeroize` (con `Zeroizing`), più `sha2`, `rand 0.8`, `base64` già nel workspace (verificare `base64`; se manca, aggiungerlo); Leptos con rust-ui; ratatui; bash e python3 per la `f5a`.

**Spec:** `docs/superpowers/specs/2026-12-16-phase5-vault-design.md` (autorità; i § citati sono suoi). Scomposizione: `docs/superpowers/specs/2026-12-16-phase5-decomposition.md`. Modelli: il piano del pezzo 10 (`docs/superpowers/plans/2026-12-13-phase4-personal-tokens.md`) e del pezzo 9 (webhook, che custodisce già un segreto), le lezioni in `docs/progress/JOURNAL.md`. Nessuna ADR. Seed delle ACL 15, `VAULT_MIGRATIONS` versione 1, controllo 18.

## Global Constraints

- **Git**
  - Il branch parte da `develop`, che contiene la scomposizione della Fase 5 (`16b038a`) e i commit di spec e piano.
  - Worktree `.claude/worktrees/phase5-vault`, branch `feat/phase5-vault`. I task paralleli lavorano in due worktree, **A** (quello del branch) e **B** (`.claude/worktrees/phase5-vault-b`, da `feat/phase5-vault` dopo il task che li precede); B si unisce al branch appena verde e si ricrea per la coppia successiva.
  - **Ogni worktree ha il proprio `target/`**: mai un `CARGO_TARGET_DIR` condiviso fra checkout. `target/site` è una copia vera (`cp -a`). L'archivio di Asterisk (`asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`) si collega nel worktree con `ln -f` dal checkout principale.
  - Commit in italiano, **senza alcuna attribuzione AI**: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - **Nessun push.** Mai `git stash`. A fine branch, merge locale in `develop`. Non toccare i file non tracciati del checkout principale: `uas.out`, `uas.pid`, `.superpowers/`, `.claude/`.
- **Lingua:** testi, commenti, commit e documenti in italiano con gli accenti corretti. Identificatori Rust, percorsi, campi e codici della v1 in inglese (`value_set`, `vault_unavailable`, …).
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali, configurazione, script e file non Rust.
- **Qualità:**
  - Nessun `unwrap`, `expect`, `panic!` o `todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e con `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, puliti, in due chiamate separate. **Mai `cargo fmt --all` senza `--check`**: si formattano solo i file toccati (`rustfmt --edition 2024 <file>`). I task che toccano script chiudono con `bash -n` sugli script toccati; `shellcheck` non è installato: annotarlo nel log del task.
  - Nessun messaggio della v1, del pannello o della TUI riporta il testo di serde o MongoDB (spec §4): testo nostro, dettaglio nel log.
  - **Mai** il valore di un segreto, la chiave maestra, la chiave del tenant, il nonce o `value_hint` in un log, nell'audit, in un `Debug`, in un messaggio d'errore o in una risposta (spec §12). Nei log solo id, nome del segreto, slug. Nessun `#[derive(Debug)]` su una struttura che porta un valore o una chiave: `Debug` scritto a mano che scrive `***`.
- **Test**
  - **Solo** con `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p <crate> <filtro>`, in primo piano: il comando intero va scritto ogni volta. I test d'integrazione del server sono moduli di `crates/yggdrasil-server/tests/it/` (quelli nuovi registrati tutti dal Task 1). `--all` una volta sola, nel Task 8.
  - **Mai test in background, mai due giri di test insieme** fra agenti o fra worktree: il pool MongoDB è condiviso. Al più due compilazioni insieme.
  - Se sccache dà «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*`, `yggdrasil-demo*`, `nervous_ritchie` né il pool `yggdrasil-test-mongo-*`. Mai `pkill -f` né attese con `pgrep -f`: fermare e aspettare per PID. **I fixer non toccano mai container né binari della demo.**
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **Prove end-to-end:** `packaging/install-test.sh <sistema>` con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR=$HOME/.config/yggdrasil-dev/age-static` esportati, sezioni ridotte con `E2E_SECTIONS`. **Debian-12 e alpine-3.22 in sequenza, mai in parallelo.** La **16s** si prova solo se `uname -r` è uguale al nome di una cartella di `/usr/lib/modules` (il 2026-12-16: kernel 7.3.8-arch1-1 e moduli 7.3.8-arch1-1, quindi **sì**: la 16s rientra nei giri completi del Task 8); altrimenti la si esclude da `E2E_SECTIONS` e si scrive nel log del task e nel JOURNAL «16s non provata: kernel `<uname -r>`, moduli `<elenco>`». 16i, 16l e f4f instabili sotto carico: rilanciate da sole prima di dichiararle rosse.
- **UI:** solo componenti e blocchi rust-ui (`Card`, `Table`, `Badge`, `Button`, `Dialog`, `AlertDialog`, `Sheet`, `Switch`, `Checkbox`, `Field`, `Input`, `Select`, `Alert`, `Empty`, `sonner`, `PageHeader`), nessun controllo nativo né shell a mano. Cambiano solo i file elencati nei Task 4 e 6; ogni altro diff in `crates/yggdrasil-ui`, `crates/yggdrasil-tui`, `src/ui_*.rs` o `src/tui_channel/` è un errore.
- **Invarianti:**
  - Chiave del tenant = HKDF-SHA256(ikm = chiave maestra 32 byte, salt vuoto, info = `"yggdrasil-vault/v1/" + slug`), 32 byte. AAD = `slug` `\0` `id` `\0` `key_version` (decimale). Nonce casuale di 24 byte (`OsRng`) a **ogni** cifratura.
  - La chiave maestra non si genera **mai** se esiste almeno un documento in `vault_secrets` di un tenant qualunque: in quel caso ogni operazione che cifra o decifra dà `VaultError::KeyMissing` → 503 `vault_unavailable`.
  - Nessuna rotta v1, server function o operazione TUI chiama `Vault::resolve` (test d'inventario del Task 3).
  - Il valore non esce mai: le risposte portano `value_set`, `value_hint`, `value_updated_at`, mai `value`.
  - Corpi `deny_unknown_fields`; `kind` letto come stringa, sconosciuto → 422 `validation` su `kind` con testo nostro.
- **Compatibilità:** cambiano di proposito `yggdrasil-acl` (`Module::ALL` +1, seed 15), `tenant_migrations.rs` (`TENANT_MIGRATIONS` 3 → 4), `backup/catalog.rs`, `backup/` (manifesto e ripristino), `security/check.rs` (controllo 18), `services/{mod,audit}.rs`, `api_v1/{mod,error,extract}.rs`, lo stato del server (`Vault`), `Cargo.toml` di workspace e di `yggdrasil-vault`/`yggdrasil-server`. Aggiornare solo i test esistenti che contano moduli, versioni, migrazioni, controlli o collezioni del backup.
- **Valori**

  | Voce | Valore |
  |---|---|
  | collezione | `vault_secrets` (in `TENANT_INCLUDED`); indici `name_lower_1` (unico) e `created_at_-1__id_-1` |
  | migrazioni | `VAULT_MIGRATIONS`, proprietario `yggdrasil-vault`, versione 1 «indici del portafoglio credenziali» |
  | chiave | file `<data_dir>/vault/master.key`, cartella 0700, file 0600, una riga `yggdrasil-vault-key v1 1 <base64 standard di 32 byte>\n`; nel backup al percorso relativo `vault/master.key` |
  | documento | `{_id, name, name_lower, description, kind, username, value: {v: 1, key_version: 1, nonce: Binary(24), ciphertext: Binary}, value_hint, value_updated_at, created_at, updated_at}` |
  | limiti | nome 1-64 dopo il `trim`, caratteri `[A-Za-z0-9 _.-]` e lettere accentate; descrizione 0-500; utente 0-256; valore 1-8192 byte, nessun carattere di controllo salvo `\n` e `\r` per `token`; 500 segreti per tenant; `limit` 1-200, predefinito 50 |
  | `value_hint` | ultimi 4 caratteri se il valore ha ≥ 16 caratteri, altrimenti `""` |
  | tipi | `token` («Token»), `basic` («Utente e password»), `database` («Database»); `username` ammesso solo con `basic` (altrimenti 422 su `username`) |
  | modulo | `Vault`, «Credenziali», «Segreti usati da attuatori, instradamenti dinamici e script.»; seed 15: `Scrittura` a `tenant-admin`; concedibile ad applicazioni e token personali |
  | codici | 409 `conflict` (nome duplicato: «Esiste già una credenziale con questo nome.»), 409 `in_use` («La credenziale è usata da: <elenco>.»), 409 `limit_reached` («Al massimo 500 credenziali per tenant.»), 503 `vault_unavailable` («Chiave del portafoglio mancante: ripristinala dal backup.») |
  | audit | `vault.secret.create` (soggetto `<name> (<kind>)`), `vault.secret.update` (soggetto `<name>`, dettaglio i nomi dei campi cambiati), `vault.secret.value`, `vault.secret.delete` (soggetto `<name>`) |
  | operazioni v1 | `api_v1.vault.secrets.list` / `.create` / `.read` / `.update` / `.value` / `.delete`; tag `vault` |
  | pannello | gruppo «Automazioni», voce «Credenziali», `/:tenant/admin/vault`, `Vault: Elenco` |
  | TUI | `vault_secrets_list`, `vault_secret_get`, `vault_secret_create`, `vault_secret_update`, `vault_secret_set_value`, `vault_secret_delete` |
  | controllo | 18 «Portafoglio credenziali» (§13 della spec) |
  | e2e | sezione `f5a`, dopo la `f4n` e prima della 17, prerequisito `f4a`; prefisso `f5a` per utenti, file `/root/f5a-*`, variabili `f5a_` |

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (contratti, crittografia, ricognizione) da solo, per primo.
- **Task 2** (servizio e stato) da solo, dopo il Task 1.
- **Task 3** (v1, worktree **A**) e **Task 4** (pannello, worktree **B**) **in parallelo** dopo il Task 2: file disgiunti (Task 3: `api_v1/vault.rs`, `tests/it/api_v1_vault.rs`, righe di `api_v1/mod.rs` già registrate dal Task 1; Task 4: `crates/yggdrasil-ui/…`, `src/ui_vault.rs`, `tests/it/ui_vault.rs`).
- **Task 5** (backup e controllo 18, worktree **A**) e **Task 6** (TUI, worktree **B**) **in parallelo** dopo che 3 e 4 sono nel branch: file disgiunti (Task 5: `backup/…`, `security/check.rs`, `tests/it/{backup_vault,check_security_vault}.rs`; Task 6: `crates/yggdrasil-tui/…`, `src/tui_channel/…`).
- **Task 7** (`f5a`) dopo 5 e 6. **Task 8** (suite completa, documenti, merge) da solo, ultimo.

## Review Focus

1. **Chiave mancante con segreti presenti** (file cancellato, cartella dati nuova, ripristino a metà): atteso nessuna rigenerazione, 503 `vault_unavailable` su creazione e sostituzione, elenco funzionante, dettaglio `decryptable: false`, controllo 18 in errore. Test `missing_key_never_regenerates` (Task 2).
2. **Ciphertext spostato** fra due segreti dello stesso tenant o fra tenant (copia del documento con `mongosh`): atteso `Undecryptable`, mai il valore dell'altro. Test `ciphertext_bound_to_tenant_and_id` (Task 1) e `copied_secret_is_undecryptable` (Task 2).
3. **Valore nei log o nelle risposte**: creazione, sostituzione, errore di validazione del valore (troppo lungo, caratteri di controllo), richiesta con corpo malformato che contiene il valore. Atteso: il marcatore non compare in nessun corpo di risposta, nel log catturato a livello `trace` né nell'audit. Test `value_never_leaves` (Task 3) e `never_logs_value` (Task 2).
4. **Nomi in conflitto con maiuscole e spazi** (`CRM`, ` crm `, `Crm` creati insieme): atteso un solo segreto, gli altri 409 `conflict`, anche con creazioni concorrenti. Test `concurrent_same_name` (Task 2).
5. **Ripristino su macchina con una chiave diversa**: atteso segreti ricifrati e decifrabili, chiave locale invariata, segreti degli altri tenant intatti. Test `restore_reencrypts_with_local_key` (Task 5).

---

### Task 1: Contratti, crittografia e ricognizione

**Files:**
- Create: `docs/progress/tasks/2026-12-16-ricognizione-portafoglio.md`
- Create: `crates/yggdrasil-vault/src/{crypto,keyfile,store,error}.rs`; `crates/yggdrasil-server/src/services/vault.rs` (solo tipi del Produces); `crates/yggdrasil-server/src/api_v1/vault.rs` (`ROUTES = &[]`, `Doc` vuoto); `crates/yggdrasil-server/src/ui_vault.rs` (commento del modulo); `crates/yggdrasil-server/tests/it/{vault_service,api_v1_vault,ui_vault,backup_vault,check_security_vault}.rs` (vuoti, registrati in `tests/it/main.rs`)
- Modify: `Cargo.toml` (workspace: `chacha20poly1305`, `hkdf`, `zeroize`), `crates/yggdrasil-vault/{Cargo.toml,src/lib.rs}`, `crates/yggdrasil-acl/src/{module,grants,seed}.rs`, `crates/yggdrasil-server/{Cargo.toml,src/lib.rs,src/tenant_migrations.rs,src/services/mod.rs,src/services/audit.rs,src/backup/catalog.rs,src/api_v1/mod.rs,src/api_v1/error.rs,src/api_v1/extract.rs}`

**Interfaces:**
- Produces (`yggdrasil_vault::crypto`): `pub const KEY_LEN: usize = 32`; `pub struct MasterKey(Zeroizing<[u8; 32]>)` con `Debug` = `MasterKey(***)`, `MasterKey::generate() -> MasterKey`, `MasterKey::from_bytes([u8; 32])`; `pub fn tenant_key(master: &MasterKey, slug: &str) -> Zeroizing<[u8; 32]>`; `pub struct Sealed { pub v: u32, pub key_version: u32, pub nonce: [u8; 24], pub ciphertext: Vec<u8> }`; `pub fn seal(master: &MasterKey, slug: &str, id: &str, plaintext: &[u8]) -> Sealed`; `pub fn open(master: &MasterKey, slug: &str, id: &str, sealed: &Sealed) -> Result<Zeroizing<Vec<u8>>, VaultError>` (`v` o `key_version` ≠ 1 → `Undecryptable`).
- Produces (`yggdrasil_vault::keyfile`): `pub fn key_path(data_dir: &Path) -> PathBuf` (`data_dir/vault/master.key`); `pub fn read_key(path: &Path) -> Result<Option<MasterKey>, VaultError>` (`None` se il file non c'è; riga malformata o versione sconosciuta → `KeyFileInvalid`); `pub fn write_key(path: &Path, key: &MasterKey) -> Result<(), VaultError>` (cartella 0700, temporaneo 0600, `fsync`, `rename`, `fsync` della cartella); `pub fn key_file_mode_ok(path: &Path) -> io::Result<bool>` (permessi esattamente 0600 e proprietario = euid).
- Produces (`yggdrasil_vault::error`): `#[derive(Debug, thiserror)] pub enum VaultError { KeyMissing, KeyFileInvalid, Undecryptable, Io(io::Error), Db(DbError) }` (messaggi senza dati).
- Produces (`yggdrasil_vault::store`): `VAULT_SECRETS_COLLECTION = "vault_secrets"`; `#[derive(Clone, Serialize, Deserialize)] SecretDoc` coi campi dei Valori (`Debug` a mano senza `value`); `#[serde(rename_all = "snake_case")] pub enum SecretKind { Token, Basic, Database }` con `as_str` e `label_it`; `VAULT_MIGRATIONS: MigrationSet` (versione 1, indici dei Valori; `down` li toglie).
- Produces (`yggdrasil_vault` radice): `pub struct SecretValue { pub kind: SecretKind, pub username: Option<String>, pub value: Zeroizing<String> }` con `Debug` senza `value`; `pub struct Reference { pub kind: &'static str, pub id: String, pub name: String }`; `#[async_trait] pub trait SecretReferences: Send + Sync { async fn used_by(&self, db: &Database, secret_id: &str) -> Result<Vec<Reference>, VaultError>; }` e `pub struct NoReferences;` che restituisce sempre `vec![]`.
- Produces (`yggdrasil_acl`): `Module::Vault` in fondo a `Module::ALL`, etichetta e descrizione dei Valori; concedibile ad applicazioni e token personali; seed versione 15 `grant_vault_to_builtin_roles` (`tenant-admin` `Scrittura`) con `down`.
- Produces (server): `TENANT_MIGRATIONS: [&MigrationSet; 4]` con `&yggdrasil_vault::VAULT_MIGRATIONS` in coda; `vault_secrets` in `TENANT_INCLUDED`; costanti d'audit `VAULT_SECRET_CREATE`/`_UPDATE`/`_VALUE`/`_DELETE`; `ApiError::in_use(msg)`, `ApiError::vault_unavailable()` (503); `BODY_FIELDS` con `value`, `kind`, `username` dove mancano; `services::vault` con i tipi `VaultSecretView { id, name, description, kind, username, value_set, value_hint, value_updated_at, created_at, updated_at }`, `VaultSecretDetail { view, decryptable: bool, used_by: Vec<Reference> }`, `NewVaultSecret { name, description, kind, username, value: Zeroizing<String> }`, `VaultSecretPatch { name: Option<String>, description: Option<String>, username: Option<String> }` (con `Debug` a mano dove c'è `value`), `MAX_SECRETS_PER_TENANT: u64 = 500`, `MAX_VALUE_BYTES: usize = 8192`.

- [x] **Step 1: Ricognizione del codice.** Con `codebase-memory-mcp`: dove lo stato del server tiene i servizi (per aggiungere `Vault`), come `backup` scrive il manifesto e colloca i file (`place_files`, `effective_data_dir`), come il ripristino sceglie i tenant, come un controllo di `check-security` legge file e Mongo (`check_backup`, `check_tftp`), come pannello e TUI si agganciano a `ManageBackend` e `MANAGE_BACKEND` (webhook del pezzo 9), il nome del gruppo di navigazione in `tenant_nav`, come un test cattura i log (`capture_logs`).
- [x] **Step 2: Ricognizione end-to-end.** Grep su `packaging/test/in-container-test.sh`: dove si dichiara una sezione e il suo prerequisito (`f4n`), come la `f4k` crea un utente con `tenant-admin` e fa le richieste v1 con la sessione, come si legge il log del servizio e si fa un backup e un ripristino da riga di comando nella sezione del backup.
- [x] **Step 3: Test dei contratti.** In `yggdrasil-vault`: `seal_open_roundtrip`, `nonce_changes_every_seal`, `ciphertext_bound_to_tenant_and_id` (altro slug → `Undecryptable`; altro id → `Undecryptable`), `unknown_versions_are_undecryptable`, `tenant_keys_differ`, `keyfile_roundtrip_and_modes` (cartella 0700, file 0600, contenuto con il prefisso `yggdrasil-vault-key v1 1 `), `keyfile_invalid_lines` (base64 rotto, 31 byte, versione `v2` → `KeyFileInvalid`), `missing_keyfile_is_none`, `debug_hides_secrets` (`format!("{:?}")` di `MasterKey`, `SecretValue`, `SecretDoc` senza il valore). In `yggdrasil-acl`: `vault_module_listed_and_grantable`, seed 15 accanto al 14 (`tenant-admin` `Scrittura`, `down` lo toglie). Nel server: test che contano `TENANT_MIGRATIONS` e le collezioni del backup aggiornati, `vault_secrets_are_backed_up`.
- [x] **Step 4: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-vault` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-acl vault seed`. Atteso: FAIL.
- [x] **Step 5: Implementare** i Produces.
- [x] **Step 6: Eseguire e vedere passare.** Gli stessi comandi, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: backup_ tenant_migrations`. Atteso: PASS.
- [x] **Step 7: Resoconto** in `docs/progress/tasks/2026-12-16-ricognizione-portafoglio.md`: risultati degli Step 1-2, scostamenti dalla spec.
- [x] **Step 8: fmt e clippy puliti**
- [x] **Step 9: Commit.** `feat: contratti e crittografia del portafoglio credenziali`

### Task 2: Servizio e stato del portafoglio (dopo il Task 1, da solo)

**Files:**
- Modify: `crates/yggdrasil-vault/src/lib.rs` (stato `Vault`), `crates/yggdrasil-server/src/services/vault.rs`, lo stato del server (file dalla ricognizione) e l'avvio (caricamento della chiave)
- Test: unitari in `services/vault.rs`; `crates/yggdrasil-server/tests/it/vault_service.rs`

**Interfaces:**
- Consumes: Task 1 (crittografia, file della chiave, documento, tipi, audit, errori); `services::page::{PageRequest, Page}`, `Actor`, `record_audit`, `with_admin_lock` (o il lock usato dai webhook per i limiti).
- Produces (`yggdrasil_vault::Vault`): `pub struct Vault` (`Clone`, dentro `Arc<RwLock<Option<MasterKey>>>` e `key_path`), `Vault::load(data_dir: &Path) -> Result<Vault, VaultError>` (legge il file se c'è; non genera); `fn has_key(&self) -> bool`; `async fn key_for_write(&self, any_secret_exists: impl Future<Output = Result<bool, VaultError>>) -> Result<MasterKey, VaultError>` (chiave presente → quella; assente e nessun segreto in nessun tenant → genera, scrive, tiene; assente con segreti → `KeyMissing`); `fn seal(&self, slug, id, plaintext) -> Result<Sealed, VaultError>` e `fn open(&self, slug, id, &Sealed) -> Result<Zeroizing<Vec<u8>>, VaultError>`; `async fn resolve(&self, db: &Database, slug: &str, id: &str) -> Result<SecretValue, VaultError>` (`NotFound` se il documento non c'è: aggiungere `VaultError::NotFound`); `fn install_key(&self, key: MasterKey)` (per il ripristino, Task 5).
- Produces (`services::vault`, `async`, `Result<_, ServiceError>`): `list(state, tenant, page: PageRequest, kind: Option<SecretKind>, q: Option<String>) -> Page<VaultSecretView>`; `get(state, tenant, id) -> VaultSecretDetail`; `create(state, tenant, actor, NewVaultSecret) -> VaultSecretView`; `update(state, tenant, actor, id, VaultSecretPatch) -> VaultSecretView`; `set_value(state, tenant, actor, id, Zeroizing<String>) -> VaultSecretView`; `delete(state, tenant, actor, id) -> ()`; `pub fn validate_value(kind: SecretKind, value: &str) -> Result<(), ServiceError>`; `pub fn value_hint(value: &str) -> String`. `ServiceError` impara `Unavailable` → 503 `vault_unavailable` se non c'è già una variante adatta; `in_use` come `Conflict` con codice.
- Produces: `SecretReferences` nello stato del server (`Arc<dyn SecretReferences>`, `NoReferences` per ora; un setter per i test).
- Regola del controllo «esiste un segreto in qualche tenant»: `list_tenant_slugs` + `count_documents` limitato a 1 per tenant, solo quando la chiave manca.

- [x] **Step 1: Test unitari.** `value_hint_rules` (15 caratteri → `""`, 16 → ultimi 4, caratteri multibyte contati come caratteri), `validate_value_rules` (vuoto, 8192 byte ok, 8193 no, `\n` ammesso solo in `token`, `\u{0}` mai), validazione del nome (vuoto dopo il `trim`, 65 caratteri, `/`).
- [x] **Step 2: Test d'integrazione** in `vault_service.rs`: `create_then_get_never_returns_value` (documento con ciphertext che non contiene il valore in chiaro, `value_set`, `value_hint`, audit `vault.secret.create`); `list_cursor_and_filters`; `concurrent_same_name` (`CRM`, ` crm `, `Crm` in parallelo: uno solo riesce, 409 `conflict`); `limit_500` (inserire 500 documenti direttamente, il 501° → `limit_reached`); `patch_rejects_kind_and_value`; `username_only_for_basic`; `set_value_changes_hint_and_date`; `delete_in_use` (`SecretReferences` di prova con un riferimento → `in_use` con il nome nel messaggio; senza → cancellato, audit); `first_secret_generates_key` (cartella dati temporanea: niente file → dopo la prima creazione file 0600); `missing_key_never_regenerates` (segreto creato, file cancellato, `Vault::load` di nuovo: `create` e `set_value` → `Unavailable`, file ancora assente, `list` ok, `get` con `decryptable: false`); `copied_secret_is_undecryptable` (documento copiato in un altro tenant e con altro `_id`: `get` → `decryptable: false`, `resolve` → `Undecryptable`); `resolve_roundtrip_and_cross_tenant_not_found`; `never_logs_value` (`capture_logs` a `trace` durante creazione, sostituzione e `resolve`: marcatore assente).
- [x] **Step 3: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server services::vault vault_service::`. Atteso: FAIL.
- [x] **Step 4: Implementare** il servizio, lo stato e il caricamento all'avvio (errore `KeyFileInvalid` all'avvio: log d'errore e portafoglio senza chiave, mai un arresto del servizio).
- [x] **Step 5: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-vault`. Atteso: PASS.
- [x] **Step 6: fmt e clippy puliti**
- [x] **Step 7: Commit.** `feat: servizio del portafoglio credenziali e chiave maestra`

### Task 3: Rotte v1 (worktree A, dopo il Task 2, parallelo al Task 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/api_v1/vault.rs`
- Test: `crates/yggdrasil-server/tests/it/api_v1_vault.rs`

**Interfaces:**
- Consumes: Task 2 (`services::vault::*`), estrattori e `PermissionDeclaration` come `api_v1/webhooks.rs`, `ApiError::{in_use, vault_unavailable}`.
- Produces: le 6 rotte del §11 della spec con le operazioni dei Valori; corpi `NewVaultSecretBody { name, description?, kind, username?, value }`, `VaultSecretPatchBody { name?, description?, username? }`, `VaultSecretValueBody { value }` (tutti `deny_unknown_fields`, `Debug` a mano dove c'è `value`; `value` `writeOnly` nell'OpenAPI); risposte `VaultSecretBody` e `VaultSecretDetailBody`; tag `vault` con la descrizione del modello; `201` con `Location`.

- [x] **Step 1: Test.** `crud_and_codes` (201, 200, 204, 404 per id sconosciuto e malformato, 409 `conflict`, 422 su `kind` sconosciuto con testo nostro, 422 su `value` nel `PATCH`, 403 senza modulo e con `Vault: Elenco` sulla creazione); `value_never_leaves` (marcatore casuale: in nessun corpo di tutte le risposte della sequenza, compresi gli errori di validazione su un valore di 8193 byte che contiene il marcatore, e nemmeno nell'audit letto dal DB); `vault_unavailable_is_503` (chiave tolta come nel Task 2); `no_ui_route_calls_resolve` (inventario semplice: il sorgente di `src/api_v1/`, `src/ui_*.rs`, `src/tui_channel/` non contiene `resolve(` di `Vault`; leggere i file con `include_str!` o da `CARGO_MANIFEST_DIR`); gli inventari esistenti dell'OpenAPI e dei permessi passano.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_vault:: api_v1_inventory::`. Atteso: FAIL.
- [x] **Step 3: Implementare** le rotte.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: rotte v1 del portafoglio credenziali`

### Task 4: Pannello (worktree B, dopo il Task 2, parallelo al Task 3)

**Files:**
- Create: `crates/yggdrasil-ui/src/vault.rs` (testi), `crates/yggdrasil-ui/src/server/vault.rs` (`VaultBackend` e server function), la pagina (posizione come le pagine dei webhook)
- Modify: `crates/yggdrasil-ui/src/{app.rs,server/mod.rs,server/manage.rs,lib.rs}` e la navigazione del tenant (gruppo «Automazioni», condiviso con la TUI attraverso `tenant_nav` se è lì), `crates/yggdrasil-server/src/ui_vault.rs` (`BACKEND`), `crates/yggdrasil-server/src/ui_manage.rs` (o il file dove si registra `ManageBackend`)
- Test: `crates/yggdrasil-server/tests/it/ui_vault.rs`

**Interfaces:**
- Consumes: Task 2; il modello delle pagine dei webhook (pezzo 9) e dei token personali (pezzo 10).
- Produces: `VaultBackend` (campo `vault` di `ManageBackend`) con le sei operazioni sul servizio; la pagina del §14 della spec; il gruppo «Automazioni» nella navigazione, che i pezzi 2 e 3 estenderanno.

- [x] **Step 1: Test.** `ui_vault_requires_module` (senza `Vault: Elenco` la voce non c'è e le server function rispondono 403); `ui_vault_crud_never_returns_value` (creazione, elenco, dettaglio, sostituzione, cancellazione dalle server function; il marcatore non compare nelle risposte); `ui_routes_declared` passa con le server function nuove.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server ui_vault:: ui_routes`. Atteso: FAIL.
- [x] **Step 3: Implementare** pagina, dialoghi («Nuova credenziale», «Modifica», «Sostituisci valore», `AlertDialog` di «Elimina»), `Alert` per `vault_unavailable` e badge «Non decifrabile», con soli componenti rust-ui; campi del valore svuotati dopo ogni salvataggio.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `timeout -s KILL 900 cargo check -p yggdrasil-ui --features ssr` (e `hydrate` se il target `wasm32` è installato; altrimenti scriverlo nel resoconto). Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat(ui): pagina Credenziali nel gruppo Automazioni`

### Task 5: Backup, ripristino e controllo 18 (worktree A, dopo i Task 3 e 4, parallelo al Task 6)

**Files:**
- Modify: `crates/yggdrasil-server/src/backup/…` (manifesto, raccolta dei file, ripristino), `crates/yggdrasil-server/src/security/check.rs`, README del packaging, `docs/mongodb.md`
- Test: `crates/yggdrasil-server/tests/it/{backup_vault,check_security_vault}.rs`

**Interfaces:**
- Consumes: Task 1 (`keyfile`, `crypto`), Task 2 (`Vault::install_key`, `has_key`).
- Produces: `vault/master.key` nell'archivio quando esiste; nel ripristino, dopo i tenant: i tre casi del §10 della spec (assente → `write_key` e `install_key`; uguale → niente; diversa → per ogni tenant ripristinato `open` con la chiave dell'archivio e `seal` con la locale, aggiornando `value`); conteggio dei non decifrabili nel riepilogo del ripristino; `pub fn check_vault(input: &CheckInput) -> CheckResult` (controllo 18, §13), con `CheckInput` che impara quanto serve (presenza e modo del file, conteggi per tenant dei segreti e dei non decifrabili, data del file della chiave, data dell'ultimo backup riuscito).

- [x] **Step 1: Test.** In `backup_vault.rs`: `backup_contains_key_when_present` e `backup_without_key_when_absent`; `restore_on_fresh_machine_writes_key`; `restore_same_key_noop`; `restore_reencrypts_with_local_key` (chiave locale diversa con un segreto di un altro tenant: dopo il ripristino il segreto ripristinato si risolve, la chiave locale è invariata, quello dell'altro tenant si risolve ancora); `restore_reports_undecryptable` (un documento manomesso nell'archivio: ripristino riuscito, riepilogo con 1); `old_backup_without_vault_untouched`. In `check_security_vault.rs`: un caso per ogni riga del §13 (ok senza segreti, ok con tutto in ordine, avviso senza backup dopo la chiave, errore chiave mancante, errore modo 0644, errore non decifrabili con solo slug e numero nell'output).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server backup_vault:: check_security_vault:: security::check`. Atteso: FAIL.
- [x] **Step 3: Implementare** backup, ripristino, controllo 18 e i due documenti (§10 della spec: chi ha archivio e chiave di recupero ha anche i segreti).
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server backup_`. Atteso: PASS, test esistenti invariati.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: chiave del portafoglio nel backup, ricifratura al ripristino e controllo 18`

### Task 6: TUI (worktree B, dopo i Task 3 e 4, parallelo al Task 5)

**Files:**
- Modify: `crates/yggdrasil-tui/…` (schermata «Credenziali» nel gruppo «Automazioni»), `crates/yggdrasil-server/src/tui_channel/…` (operazioni su `MANAGE_BACKEND`), `protocol.rs` (sei operazioni dei Valori)
- Test: test della TUI e del canale accanto a quelli dei webhook

**Interfaces:**
- Consumes: Task 4 (`VaultBackend`).
- Produces: operazioni `VaultSecretsList`, `VaultSecretGet`, `VaultSecretCreate`, `VaultSecretUpdate`, `VaultSecretSetValue`, `VaultSecretDelete` con i tag dei Valori; schermata con elenco, dettaglio (`decryptable`, `used_by`), creazione con input mascherato, modifica, sostituzione, cancellazione con conferma.

- [x] **Step 1: Test.** `op_name_is_the_wire_tag_for_every_variant` col conteggio aggiornato; test del canale `tui_vault_never_returns_value`; test della schermata (stato iniziale, input mascherato che non mostra il valore nel buffer di rendering).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-tui vault` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server tui_channel tui_contract`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire e vedere passare.** Gli stessi comandi. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat(tui): schermata Credenziali`

### Task 7: Prova end-to-end f5a (dopo i Task 5 e 6)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f5a`, prerequisito `f4a`), eventuali helper di `packaging/test/`

- [x] **Step 1: Scrivere la sezione** con i passi del §16.2 della spec: creazione con marcatore casuale; marcatore assente da risposte, log del servizio, audit, `mongoexport` di `vault_secrets`; modi di file e cartella e proprietario; `PATCH`, `PUT …/value`, `DELETE`, 409, 403; controllo 18 `ok`; backup, chiave cancellata e servizio riavviato, controllo 18 in errore e 503 sulla sostituzione, ripristino, controllo 18 `ok` e `decryptable: true`; pulizia.
- [x] **Step 2: `bash -n`** sullo script.
- [x] **Step 3: Prova** `E2E_SECTIONS=f4a,f5a` su debian-12, poi su alpine-3.22, in sequenza. Atteso: 0 FALLITO.
- [x] **Step 4: Commit.** `test(e2e): sezione f5a del portafoglio credenziali`

### Task 8: Suite completa, documenti, merge (da solo, ultimo)

- [x] **Step 1:** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh --all` in primo piano. Atteso: tutto verde.
- [x] **Step 2:** tarball ricostruito (`packaging/ui/build-site.sh`, poi `packaging/build-release.sh`), giri completi di `packaging/install-test.sh` su debian-12 e poi alpine-3.22 (con la 16s se il kernel lo permette, vedi Prove end-to-end). Atteso: 0 FALLITO.
- [x] **Step 3:** revisione finale del branch e ondata di correzioni.
- [x] **Step 4:** documenti: `docs/progress/STATE.md`, `docs/progress/JOURNAL.md` (voce «Fase 5, pezzo 1» con prove, backlog e minori rimandati), `docs/roadmap.md` (Fase 5 «In corso», pezzo 1 chiuso), README del packaging se non già fatto.
- [x] **Step 5:** merge locale in `develop`, rimozione dei worktree e del branch.
