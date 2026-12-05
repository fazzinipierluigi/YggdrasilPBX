# File personalizzati e firmware dei telefoni (Fase 3, pezzo 3) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** file personalizzati per tenant e per modello con `minijinja` sandboxato (modi «Aggiunte» e «File intero», variabili documentate, escape per formato, rendering in un processo figlio con limiti), anteprima mascherata, validazione, ritorno al predefinito; libreria dei firmware della piattaforma (caricamento in streaming nel `data_dir` con SHA-256), versione desiderata per modello dalla piattaforma con la scelta del tenant, firmware serviti dalla rotta di provisioning con lo stesso token e citati dai file di ogni produttore; gestione da REST, web, TUI e audit; prova end-to-end 16q.

**Architecture:**
- **Dominio** in `crates/yggdrasil-telephony/src/provisioning/`: file nuovi `firmware.rs` (tipi, nomi `fw-<short_id>-…`, firmware effettivo, stato dallo User-Agent), `firmware_store.rs` (libreria e predefiniti nel DB di controllo, migrazioni del controllo), `custom.rs` (motore, variabili, escape, modi, controlli dell'uscita, profilo d'esempio, ripulitura dei segreti), `file_templates.rs` (archivio dei template e scelte dei firmware del tenant); `catalog.rs` (nomi nuovi), `model.rs` (`firmware` nel profilo), generatori dei sei produttori (chiavi del firmware).
- **Server** in `crates/yggdrasil-server/src/provisioning/`: `render.rs` (sottocomando `render-template` e lanciatore del processo figlio), `firmware_files.rs` (cartella, caricamento in streaming, cancellazione), `profile.rs` (firmware effettivo e template), `http.rs` (firmware, stato Snom, template con ripiego); `services/firmware.rs` (piattaforma), `services/phones.rs` e `provisioning/rest.rs` (tenant e piattaforma); `security/check.rs` (controllo 15).
- **UI e TUI** sul modello dei pezzi 1 e 2: testi condivisi in `crates/yggdrasil-ui/src/phones.rs`.

**Tech Stack:** Rust (Axum 0.8, Leptos/rust-ui, ratatui), MongoDB (driver 3.x), `minijinja` 3.1.0 (nuovo), `quick-xml` 0.41.0 (da dipendenza di sviluppo a normale in `yggdrasil-telephony`), `sha2` 0.10.9, `tokio-util` 0.7.19, `rustix` 1.1.5 (`setrlimit`), `insta`, Asterisk 22 e python3 nei container della prova.

**Spec:** `docs/superpowers/specs/2026-12-05-phase3-templates-firmware-design.md` (autorità). Se l'esecutore la sposta, aggiorna questo riferimento nello stesso commit.

## Global Constraints

- **Git**
  - Branch `feat/phase3-templates-firmware` da `develop` (`2a08606`); spec e piano sono i primi commit.
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, niente riferimenti a Claude.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; valori serde e campi JSON come nella spec (`extra`, `replace`, `platform`, `off`, `version`, `aggiornato`, `da_aggiornare`, `sconosciuto`, `file_personalizzato_non_valido`, `firmware_mancante`).
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità del codice**
  - Nessun `unwrap`/`expect`/`panic!`/`todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings` puliti, in due chiamate separate.
- **Test**
  - Sempre `timeout -s KILL 900` davanti a cargo.
  - Mai `cargo test` sull'intera workspace o su tutti i test del server: un crate, un file di test (`--test <nome>`) o `--lib` alla volta.
  - Mai `cargo test` in background, mai due suite insieme, mai due comandi cargo nello stesso comando.
  - Ogni comando cargo con `TMPDIR=$PWD/target/tmp`. Ogni suite con MongoDB (testcontainers) sotto lucchetto e con 4 thread, una alla volta, per esempio:
    `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test firmware_api`
  - Zero container testcontainers rimasti a fine task (`docker ps --filter label=org.testcontainers=true -q` vuoto). Negli agenti in parallelo nessun test con testcontainers nello stesso momento: chi arriva dopo aspetta il lucchetto.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f`: fermare per PID.
  - Worktree con il proprio `target/` (lucchetto in `target/tmp` del worktree principale, percorso assoluto): mai `CARGO_TARGET_DIR` condiviso fra checkout. Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **Privilegi:** il servizio resta senza privilegi; `packaging/yggdrasil.service`, lo script OpenRC e `install.sh` non cambiano. Il processo figlio si limita da solo con `setrlimit` (nessuna capability). Se il Task 1 trova un conflitto con l'hardening, ci si ferma e si chiede.
- **Segreti:**
  - Password SIP (di ogni linea), token di provisioning e **sorgente dei template** mai in log, audit, eventi di sicurezza, risposte REST di `Lettura` né nell'HTML delle pagine di chi non ha `Scrittura`.
  - Anteprima: il profilo si maschera **prima** del rendering (`provisioning::preview`).
  - Messaggi d'errore del motore ripuliti con `custom::redact` (password delle linee e token → `********`) prima di log, pagina e `last_error`.
  - `Debug` scritto a mano dal primo commit su `FirmwareRef` (`mask_url`), `RenderRequest` (niente valori), `FileTemplate` (lunghezza della sorgente, non il testo), e su ogni tipo che li contiene; un test `…_debug_hides_secrets` per tipo con `{:?}` e `{:#?}`.
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi (guardia `crates/yggdrasil-ui/tests/no_raw_controls.rs`). Testi condivisi fra web e TUI in `crates/yggdrasil-ui/src/phones.rs`. Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Compatibilità dei pezzi 1 e 2:** gli snapshot `insta` esistenti (`crates/yggdrasil-telephony/tests/snapshots/provisioning_{files,yealink,snom,grandstream,fanvil,poly,gigaset}__*.snap`) non cambiano in nessun task. Un `.snap` esistente modificato è un errore, non un aggiornamento da accettare.
- **Valori**

  | Voce | Valore |
  |---|---|
  | motore | `minijinja = { version = "3.1.0", default-features = false, features = ["builtins", "fuel", "adjacent_loop_items", "std_collections", "serde"] }` (`serde` aggiunta dal Task 1, V1); globale `debug` tolta con `remove_global` |
  | limiti del template | sorgente 64 KiB, uscita 1 MiB (`render_captured_to` in un `Write` limitato), ricorsione 16, `fuel` 150 000 (tarato dal Task 1, V2: un template realistico ne usa l'8,3%), `UndefinedBehavior::Strict` |
  | processo figlio | `yggdrasil render-template`, `RLIMIT_AS` = `VmSize` + 128 MiB (256 MiB senza `/proc`), `RLIMIT_CPU` 2 s (tarati dal Task 1, V3), riconosciuto in un `fn main` sincrono prima del runtime di tokio, ingresso al massimo 4 MiB, ucciso dopo 3 s, al massimo 4 insieme |
  | collezioni nuove | tenant `phone_file_templates` (`_id "<vendor>/<modello>"`, `mode`, `source`, `updated_at`, `updated_by`, `last_error?`), inclusa nel backup; documento `provisioning/_id: "firmware"` (`choices`); controllo `firmware` (`_id` SHA-256, `short_id`, `vendor`, `models`, `version`, `file_name`, `size`, `uploaded_at`, `uploaded_by`, `note`), esclusa dal backup; `platform_config/_id: "firmware"` (`defaults`) |
  | migrazioni | tenant 15 (nessun indice; down cancella `phone_file_templates` e `provisioning/firmware`); controllo `FIRMWARE_MIGRATIONS` owner `yggdrasil-firmware` v1 (indice unico `short_id`, indice `vendor`; down cancella `firmware` e `platform_config/firmware`) |
  | cartella | `/var/lib/yggdrasil/firmware` (`0700`), file `<sha256>.bin` (`0600`), parziali `.upload-<casuale>.part` |
  | nome servito | `fw-<short_id>-<file_name>`; `short_id` = 16 cifre esadecimali minuscole; `file_name` ripulito, al massimo 44 caratteri |
  | limiti dei firmware | 512 MiB per file, 8 GiB di libreria, 1 GiB libero residuo, un caricamento alla volta, 16 scaricamenti insieme (oltre 503 `Retry-After: 120`) |
  | versione | `^[0-9A-Za-z._-]{1,40}$` |
  | scelte del tenant | `{"type":"platform"}` (toglie), `{"type":"off"}`, `{"type":"version","version":…}` |
  | ACL | modulo `Phones`: elenco dei template e firmware con `Lettura`; sorgente, anteprima del template, scritture con `Scrittura`; seed invariato (versione 7) |
  | audit | tenant `phone_file.set`, `phone_file.delete`, `firmware.choice`; piattaforma `firmware.upload`, `firmware.update`, `firmware.delete`, `firmware.default` |
  | avvisi nuovi | `file_personalizzato_non_valido`, `firmware_mancante` |
  | `check-security` | controllo 15 «Firmware», solo avvisi |
  | prova | sezione `16q` di `packaging/test/in-container-test.sh`, dopo la 16p, su debian-12 e alpine-3.22 |

## Ordine e parallelismo (nota per l'esecutore)

- Il **Task 1** è il cancello: le sue risposte fissano feature e limiti del motore (Task 3), chiavi del firmware per produttore (Task 4) e taratura del processo figlio (Task 3).
- Il **Task 2** (contratti: tipi, nomi, campi del profilo, stub, cablaggio di `main.rs` e di `ProvisioningShared`) viene da solo.
- Dopo il Task 2, **in parallelo** in worktree separati:
  - **Task 3** (motore dei template e processo figlio) — puro più una suite del server senza Mongo;
  - **Task 4** (firmware nei sei generatori e stato dallo User-Agent) — puro;
  - **Task 5** (archivio: template, scelte, libreria, migrazioni, backup) — l'unico con testcontainers del gruppo.
  Ognuno tocca solo i file elencati nel suo blocco. `provisioning/mod.rs`, `main.rs`, `backup/mongo.rs` e `ProvisioningShared` li scrive il Task 2: gli altri non li modificano.
- Dopo i Task 3-5, **in parallelo**:
  - **Task 6** (libreria dei firmware lato piattaforma: cartella, caricamento, REST, audit, controllo 15) — può partire appena finito il Task 5;
  - **Task 7** (lato tenant: profilo, rotta pubblica, REST del tenant, audit) — dopo i Task 3, 4 e 5.
  Le loro suite Mongo girano una alla volta, sotto lucchetto. Il Task 6 non tocca `http.rs`, `profile.rs` né `services/phones.rs`; il Task 7 non tocca `firmware_files.rs` né `services/firmware.rs`.
- Il **Task 8** (web) e il **Task 9** (TUI) dopo i Task 6 e 7, **in parallelo**. Il Task 8 scrive e committa per primo i testi condivisi e i tipi delle server function (Step 1); il Task 9 parte da quel commit.
- Il **Task 10** (prova end-to-end e documenti) alla fine.

## Review Focus

1. **Template ostili** (ciclo annidato su `range(100000)`, `{% set a = a ~ a %}` quaranta volte, ricorsione, `include`, `debug()`): atteso 422 entro 5 secondi con «limiti di tempo o di memoria» o l'errore del motore, il processo del servizio vivo e la memoria del servizio invariata. Test nel Task 3 (`hostile_templates_are_contained`, suite `template_render` con il binario vero).
2. **Segreti indiretti** (`{{ lines[0].password|reverse }}`, `{{ generated }}`, `{{ lines[0].password|int }}` che produce un errore con il valore): atteso nessuna password né token nell'anteprima, nei messaggi d'errore, nel log e in `last_error`. Test nel Task 3 (`errors_are_redacted`) e nel Task 7 (`preview_never_shows_passwords`).
3. **Template valido al salvataggio che fallisce su un telefono vero** (usa `lines[1]`, il telefono ha una linea): atteso salvataggio con avviso, file generato servito con 200, `last_error` registrato una volta, avviso nel dettaglio, nessun 500. Test nel Task 7 (`failing_template_falls_back_to_generated`).
4. **Caricamento interrotto, troppo grande, doppio o con SHA-256 sbagliato**: atteso nessun `.part` né `<sha256>.bin` rimasto, nessun documento, 413/409/422; un `.part` rimasto da un crash sparisce all'avvio. Test nel Task 6 (`upload_limits_and_cleanup`).
5. **Firmware in uso o rotto**: cancellare un firmware usato da un predefinito o da un tenant → 409 con i riferimenti; voce senza file sul disco → 404 al telefono e avviso nel controllo 15, mai 500; un `PUT /{slug}/provisioning` senza i campi dei firmware non cambia le scelte. Test nel Task 6 (`delete_in_use_is_refused`) e nel Task 7 (`missing_firmware_file_is_404_not_500`, `provisioning_put_keeps_firmware_choices`).

---

### Task 1: Prove preliminari (cancello del piano)

**Files:**
- Create: `docs/progress/tasks/2026-12-05-prova-template-firmware.md`
- Create: `crates/yggdrasil-telephony/tests/template_sandbox.rs`
- Create: `crates/yggdrasil-telephony/tests/fixtures/provisioning/firmware/` (esempi registrati: `yealink-t54w-firmware.cfg`, `snom-d785-firmware.htm`, `snom-d785-firmware.xml`, `grandstream-grp2614-firmware.xml`, `fanvil-x4u-firmware.xml`, `poly-master-firmware.cfg`, `poly-common-firmware.cfg`, `gigaset-n870-firmware.xml` se esiste)
- Modify: `Cargo.toml` (dipendenza di workspace `minijinja`), `crates/yggdrasil-telephony/Cargo.toml` (`minijinja` normale; `quick-xml` da sviluppo a normale)

Domande, ognuna con l'evidenza (fonte, comando e output) nel documento. Dove la documentazione tace, la risposta è **[ASSUNZIONE]**; i fixture composti a mano lo dicono nel commento in testa.
1. **`minijinja` 3.1.0**: le feature dei Valori compilano? Che cosa offrono `builtins` (funzioni globali, filtri, test)? Esiste una funzione che legge il contesto o lo stato (`debug`, `self`, `namespace`)? `include`, `import`, `extends`, `macro` senza `multi_template`/`macros` sono errori di sintassi? `set_formatter` riceve i valori `safe` separati? Esiste `render_to_write` (o equivalente) per un `Write` limitato? Quanta memoria usa il raddoppio di una stringa con `fuel` 100 000? I messaggi d'errore citano valori? Che `fuel` consuma un template realistico (300 righe, ciclo sui tasti di un T57W con tre moduli)?
2. **Processo figlio**: memoria virtuale e tempo d'avvio di `yggdrasil render-template` (il binario di release, su debian-12 e alpine-3.22 nei container della prova), effetto di `setrlimit(RLIMIT_AS)` e `RLIMIT_CPU` con l'hardening di `packaging/yggdrasil.service`.
3. **Firmware per produttore** (spec §9.4 e §18.3), con lo User-Agent di ognuno.
4. **Punti d'inserimento delle «Aggiunte»** (spec §8.5): elemento ripetuto dopo vince?
5. **`Range`** e dimensioni tipiche dei firmware del catalogo.

- [x] **Step 1: Aggiungere `minijinja`** con le feature dei Valori e scrivere `template_sandbox.rs` (puro): `features_compile`, `include_import_extends_are_errors`, `no_global_reads_state` (elenco delle globali e dei filtri stampato nel documento), `strict_undefined`, `formatter_escapes_unsafe_values_only`, `capped_writer_stops_output`, `fuel_stops_nested_loops`, `doubling_memory_is_measured` (registra la memoria, non asserisce), `error_messages_and_values` (registra se un errore cita un valore).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test template_sandbox -- --nocapture` e riportare l'uscita nel documento.
- [x] **Step 3: Rispondere alle domande 2-5** nel documento, con i fixture.
- [x] **Step 4: Se una risposta contraddice la spec o questo piano**, scriverlo in fondo al documento sotto «Vincoli per i task successivi», con la correzione e il task che la applica (feature, limiti, chiavi, produttori senza firmware, Ruling 28-30 della spec).
- [x] **Step 5: Commit** `test: prove preliminari dei template e dei firmware`.

### Task 2: Contratti — tipi, nomi dei file, profilo, stub e cablaggio

**Files:**
- Create: `crates/yggdrasil-telephony/src/provisioning/firmware.rs`, `crates/yggdrasil-telephony/src/provisioning/custom.rs` (tipi e stub), `crates/yggdrasil-telephony/src/provisioning/file_templates.rs` (tipi e stub), `crates/yggdrasil-telephony/src/provisioning/firmware_store.rs` (tipi, costanti, `FIRMWARE_MIGRATIONS` senza passi), `crates/yggdrasil-server/src/provisioning/render.rs` (stub), `crates/yggdrasil-server/src/provisioning/firmware_files.rs` (stub)
- Modify: `crates/yggdrasil-telephony/src/provisioning/mod.rs` (moduli, ri-esportazioni, `CommonProfile.firmware`), `catalog.rs` (`RequestedFile::Firmware`, `FirmwareStatus`), `model.rs` (`PhoneProfile.firmware`), i sei generatori (solo i campi nuovi a `None`/vuoto, nessuna uscita diversa), `crates/yggdrasil-server/src/provisioning/mod.rs` (`ProvisioningShared` con `Default` a mano), `crates/yggdrasil-server/src/provisioning/http.rs` (i due nomi nuovi → 404 senza evento fino al Task 7), `crates/yggdrasil-server/src/provisioning/profile.rs` (`firmware: None`), `crates/yggdrasil-server/src/main.rs` (sottocomando nascosto `render-template` verso `render::child_main`, `FIRMWARE_MIGRATIONS` all'avvio dopo `SECURITY_MIGRATIONS`, pulizia dei `.part` con `firmware_files::clean_partial`), `crates/yggdrasil-server/src/backup/mongo.rs` (`known_migrations` con 6 insiemi)
- Test: unitari in `firmware.rs`, `catalog.rs`, `model.rs`; `crates/yggdrasil-telephony/tests/provisioning_files.rs` e le suite dei produttori (solo i costruttori dei profili con `firmware: None`/`vec![]`; snapshot invariati)

**Interfaces:**
- Consumes: Task 1 (vincoli).
- Produces (in `yggdrasil_telephony::provisioning`):
  - `firmware.rs`:
    - `pub const SHORT_ID_LEN: usize = 16;` `pub const MAX_FILE_NAME: usize = 44;`
    - `struct FirmwareRef { short_id: String, sha256: String, version: String, file_name: String, url: String }` (`Debug` a mano con `mask_url`); `fn served_name(short_id, file_name) -> String` (`fw-<short_id>-<file_name>`); `fn firmware_url(public_url, token, short_id, file_name) -> String`;
    - `struct ModelFirmware { model: &'static ModelInfo, firmware: FirmwareRef }`;
    - `enum FirmwareChoice { Off, Version { version: String } }` (`#[serde(tag = "type", rename_all = "snake_case")]`); `enum FirmwareSource { Platform, Tenant, Off, None }`;
    - `struct FirmwareEntry { sha256 (_id), short_id, vendor, models: Vec<String>, version, file_name, size: u64, uploaded_at, uploaded_by: String, note: Option<String> }`;
    - `fn validate_version(&str) -> Result<(), InvalidSetting>`, `fn clean_file_name(&str) -> String`, `fn validate_entry_models(vendor, &[String]) -> Result<(), InvalidSetting>`;
    - `fn effective_firmware(model: &ModelInfo, choice: Option<&FirmwareChoice>, platform_default: Option<&str>, library: &[FirmwareEntry]) -> (Option<&FirmwareEntry>, FirmwareSource, Option<FirmwareWarning>)` con `enum FirmwareWarning { Missing { version } }` (serde `firmware_mancante`);
    - `fn firmware_path(dir: &Path, sha256: &str) -> PathBuf` (`<dir>/<sha256>.bin`, rifiuta un `sha256` non esadecimale di 64 caratteri);
    - `fn firmware_from_user_agent(vendor: Vendor, ua: &str) -> Option<String>` (stub `None`, Task 4);
    - `enum FirmwareStatus { Aggiornato, DaAggiornare, Sconosciuto }` e `fn firmware_status(desired: Option<&str>, current: Option<&str>) -> FirmwareStatus`.
  - `catalog.rs`: `RequestedFile::Firmware { short_id: String }` (`fw-` + 16 esadecimali minuscoli + `-` + almeno un carattere) e `RequestedFile::FirmwareStatus { model: &'static ModelInfo }` (`snom<modello>-firmware.htm`, senza distinzione di maiuscole).
  - `model.rs`: `PhoneProfile.firmware: Option<FirmwareRef>`; `mod.rs`: `CommonProfile.firmware: Vec<ModelFirmware>`; `Debug` a mano estesi.
  - `custom.rs` (stub, Task 3): `enum TemplateMode { Extra, Replace }`; `enum FileFormat { Cfg, Xml }`, `fn format_of(vendor) -> FileFormat`; `struct TemplateError { line: Option<u32>, message: String }`; `struct RenderRequest { format, mode, source: String, vars: serde_json::Value, generated: String }` (`Serialize`/`Deserialize`, `Debug` a mano); `fn render(req: &RenderRequest) -> Result<String, TemplateError>`; `fn template_vars(profile: &PhoneProfile, tenant_slug: &str, tenant_name: &str, label: Option<&str>) -> serde_json::Value`; `fn sample_profile(model: &'static ModelInfo, base: &PhoneProfile) -> PhoneProfile`; `fn check_output(vendor, mode, text: &str) -> Result<(), TemplateError>`; `fn apply(vendor, mode, generated: &str, rendered: &str) -> Result<String, TemplateError>`; `fn redact(message: &str, profile: &PhoneProfile) -> String`; costanti `MAX_SOURCE`, `MAX_OUTPUT`, `FUEL`, `RECURSION`.
  - `file_templates.rs` (tipi; funzioni nel Task 5): `PHONE_FILE_TEMPLATES_COLLECTION = "phone_file_templates"`, `FIRMWARE_DOC_ID = "firmware"`, `struct FileTemplate { id, mode: TemplateMode, source, updated_at, updated_by, last_error: Option<TemplateFailure> }` (`Debug` a mano: lunghezza della sorgente), `struct TemplateFailure { at, mac, message }`, `struct FirmwareChoices { choices: BTreeMap<String, FirmwareChoice> }`.
  - `firmware_store.rs` (tipi; funzioni nel Task 5): `FIRMWARE_COLLECTION = "firmware"`, `PLATFORM_FIRMWARE_ID = "firmware"`, `struct FirmwareDefaults { defaults: BTreeMap<String, String> }`, `pub const FIRMWARE_MIGRATIONS: MigrationSet` (owner `yggdrasil-firmware`, `steps: &[]`).
- Produces (server):
  - `ProvisioningShared` in più: `firmware_dir: PathBuf` (predefinito `/var/lib/yggdrasil/firmware`), `firmware_limits: FirmwareLimits { max_file: u64, max_library: u64, min_free: u64, max_downloads: usize }`, `downloads: Arc<tokio::sync::Semaphore>`, `upload_lock: Arc<tokio::sync::Mutex<()>>`, `renders: Arc<tokio::sync::Semaphore>` (4), `render_binary: Option<PathBuf>` (`None` = `std::env::current_exe()`); `Default` scritto a mano.
  - `render.rs`: `pub fn child_main() -> std::process::ExitCode` (stub: esce con errore) e `pub async fn render_in_child(shared: &ProvisioningShared, req: &RenderRequest) -> Result<String, TemplateError>` (stub: errore).
  - `firmware_files.rs`: `pub async fn clean_partial(dir: &Path)` (stub: niente).

- [x] **Step 1: Scrivere i test falliti:** `firmware.rs`: `served_name_and_url`, `clean_file_name_rules` (spazi, `/`, `..`, Unicode, 60 caratteri → 44), `version_rules`, `effective_firmware_order` (off batte tutto; versione del tenant; predefinito; mancante → avviso; modello non fra i `models` → nessuno), `firmware_path_rejects_bad_hash`, `status_rules`, `firmware_ref_debug_hides_token`; `catalog.rs`: `firmware_names` (`fw-0123456789abcdef-T54W-96.86.0.70.rom`, `fw-0123456789abcdef-grp2600fw.bin` → `Firmware`; `fw-0123456789ABCDEF-x`, `fw-0123-x`, `fw-0123456789abcdef-` → `None`; `snomD785-firmware.htm` e `SNOMd785-FIRMWARE.HTM` → `FirmwareStatus`); `model.rs`: `profile_debug_hides_firmware_token`; `render_request_debug_hides_values`, `file_template_debug_hides_source`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --lib provisioning`. Atteso: FAIL.
- [x] **Step 3: Implementare** tipi, funzioni pure, stub, cablaggio del server (spec §5: `http.rs` risponde 404 senza evento ai nomi nuovi; `main.rs` riconosce `render-template` prima di leggere la configurazione).
- [x] **Step 4: Eseguire** lo Step 2, poi `… -p yggdrasil-telephony --test provisioning_files`, e una alla volta `--test provisioning_yealink`, `provisioning_snom`, `provisioning_grandstream`, `provisioning_fanvil`, `provisioning_poly`, `provisioning_gigaset`; sotto lucchetto `… -p yggdrasil-server --test provisioning_http` e `--test backup_mongo`. Atteso: PASS e `git status` senza `.snap` modificati.
- [x] **Step 5: Commit** `feat: contratti dei file personalizzati e dei firmware`.

### Task 3: Motore dei template e processo figlio (parallelo ai Task 4 e 5)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/custom.rs`, `crates/yggdrasil-server/src/provisioning/render.rs`
- Create: `crates/yggdrasil-telephony/tests/provisioning_custom.rs` (snapshot `provisioning_custom__*.snap`), `crates/yggdrasil-server/tests/template_render.rs`

**Interfaces:**
- Consumes: Task 1 (feature, globali da togliere, `fuel`, limiti del figlio), Task 2 (tipi e firme di `custom.rs` e `render.rs`).
- Produces:
  - `custom::render`: ambiente nuovo per richiesta, `set_fuel(Some(FUEL))`, `set_recursion_limit(RECURSION)`, `UndefinedBehavior::Strict`, nessun caricatore, globali del Task 1 tolte, formatter per `FileFormat` (spec §8.4: `yealink_value` o pulizia più `xml_escape`; `none` → vuoto; `safe` senza escape), `generated` come stringa sicura, uscita in un `Write` limitato a `MAX_OUTPUT`; errori con la riga.
  - `custom::template_vars` con i nomi della spec §8.3; `custom::sample_profile` (spec §8.6, punto 3); `custom::apply` (inserimento delle «Aggiunte» per produttore, spec §8.5; «File intero» = uscita); `custom::check_output` (spec §8.6, punto 4); `custom::redact`.
  - `pub fn validate_template(vendor, mode, source, sample: &PhoneProfile, ...) -> Result<String, Vec<TemplateError>>` in processo (usata dai test del dominio); il server passa sempre dal figlio.
  - `render::child_main`: `setrlimit` di `RLIMIT_AS` e `RLIMIT_CPU` con `rustix`, lettura di stdin (al massimo 4 MiB), `custom::render`, JSON su stdout; codice d'uscita 0 anche per un errore del template (l'errore è nel JSON).
  - `render::render_in_child`: permesso di `renders` (attesa al massimo 3 s, poi «troppi rendering in corso»), `tokio::process::Command` sul binario (`render_binary` o `current_exe`), `env_clear`, `current_dir("/")`, stderr a null, `kill_on_drop`, scadenza 3 s; uscita anomala, segnale o scadenza → `TemplateError` «Il template ha superato i limiti di tempo o di memoria».

- [x] **Step 1: Scrivere i test falliti** (`provisioning_custom.rs`, puro): `extra_yealink_appends_lines` (snapshot), `extra_inserts_before_closing_tag` (Snom, Grandstream, Fanvil, Poly, Gigaset; snapshot per produttore), `replace_uses_generated`, `variables_match_the_spec` (ogni nome della §8.3 rende), `hostile_values_are_escaped` (nome con `\naccount.1.password = x` e `" attr="x` in `Cfg` e `Xml`: nessuna riga o attributo in più, XML ben formato), `safe_filter_skips_escape`, `strict_undefined_reports_the_line`, `include_and_debug_are_refused`, `fuel_stops_loops`, `output_cap`, `source_cap`, `check_output_rules` (riga Yealink senza `=`, prima riga del «File intero» Yealink, radice XML sbagliata, frammento malformato), `sample_profile_fits_the_model` (T31G una linea, W70B senza tasti), `errors_are_redacted` (errore con `lines[0].password|int`), `no_time_variables`; (`template_render.rs`, server, senza Mongo, con `render_binary = env!("CARGO_BIN_EXE_yggdrasil")`): `child_renders_and_returns_json`, `hostile_templates_are_contained` (Review Focus 1: raddoppio quaranta volte, cicli annidati; risposta entro 5 s con l'errore dei limiti; il processo di test vivo), `child_has_empty_environment` (`{{ HOME }}`, `{{ env }}` → errore di variabile non definita), `concurrency_is_capped` (5 rendering lenti: il quinto aspetta o fallisce dopo 3 s).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_custom` e `… -p yggdrasil-server --test template_render`. Atteso: FAIL.
- [x] **Step 3: Implementare.** Accettare i nuovi snapshot con `cargo insta review` solo dopo averli letti.
- [x] **Step 4: Eseguire** lo Step 2 e `… -p yggdrasil-telephony --lib provisioning`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: motore dei file personalizzati in un processo figlio`.

### Task 4: Firmware nei generatori e stato dallo User-Agent (parallelo ai Task 3 e 5)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/yealink.rs`, `snom.rs` (più `pub fn firmware_status_file(model, &FirmwareRef) -> GeneratedFile`), `grandstream.rs`, `fanvil.rs`, `poly.rs`, `gigaset.rs` (solo se il Task 1 ha trovato il meccanismo), `firmware.rs` (solo `firmware_from_user_agent`)
- Create: `crates/yggdrasil-telephony/tests/provisioning_firmware.rs` (snapshot `provisioning_firmware__*.snap`)

**Interfaces:**
- Consumes: Task 1 (chiavi, fixture, User-Agent), Task 2 (`FirmwareRef`, `ModelFirmware`, campi del profilo).
- Produces: con `profile.firmware = Some(_)` o `common.firmware` non vuoto, le chiavi della tabella della spec §9.4 corrette dal Task 1; con `None`/vuoto, uscita identica a prima. Snom: `update_policy` `auto_update` e `firmware_status` solo con firmware; `snom::firmware_status_file` per `RequestedFile::FirmwareStatus`. Grandstream: `P238` 1 con firmware, 2 senza (come oggi). Poly: `APP_FILE_PATH` relativo nel master del telefono, chiavi per modello nel master comune. `firmware_from_user_agent` per i sei produttori.

- [x] **Step 1: Scrivere i test falliti** (`provisioning_firmware.rs`): snapshot `yealink_t54w_firmware`, `snom_d785_firmware`, `snom_d785_firmware_status`, `grandstream_grp2614_firmware`, `grandstream_common_firmware`, `poly_master_firmware`, `poly_common_firmware_two_models`, `gigaset_n870_firmware` (nessuno snapshot Fanvil: Task 1, V6); `fanvil_ignores_forced_firmware` (file Fanvil con un firmware forzato identico al pezzo 2); `no_firmware_output_is_unchanged` (per ogni produttore: profilo con `firmware: None` uguale byte per byte al file del pezzo 2); `poly_master_has_no_token`; `grandstream_prefix_matches_served_name` (il nome che il telefono chiederà passa da `parse_file_name` come `Firmware` con lo stesso `short_id`); `firmware_url_is_escaped_in_xml`; `matches_task1_examples`; `user_agent_versions` (stringhe del Task 1).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_firmware`. Atteso: FAIL.
- [x] **Step 3: Implementare.** Nessun `.snap` esistente cambia.
- [x] **Step 4: Eseguire** lo Step 2 e, una alla volta, `--test provisioning_files` e le sei suite dei produttori. Atteso: PASS.
- [x] **Step 5: Commit** `feat: firmware nei file dei produttori`.

### Task 5: Archivio — template, scelte, libreria, migrazioni e backup (parallelo ai Task 3 e 4)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/file_templates.rs`, `crates/yggdrasil-telephony/src/provisioning/firmware_store.rs`, `crates/yggdrasil-telephony/src/migrations.rs` (versione 15), `crates/yggdrasil-server/src/backup/catalog.rs`
- Test: `crates/yggdrasil-telephony/tests/provisioning_store.rs` (Mongo), nuovo `crates/yggdrasil-telephony/tests/firmware_store.rs` (Mongo), `crates/yggdrasil-server/tests/backup_mongo.rs`

**Interfaces:**
- Consumes: Task 2 (tipi e costanti).
- Produces:
  - `file_templates.rs`: `async fn get_file_template(db, vendor, model) -> Result<Option<FileTemplate>, TelephonyError>`, `list_file_templates(db)`, `put_file_template(db, model: &ModelInfo, mode, source, user, now) -> Result<FileTemplate, _>` (azzera `last_error`), `delete_file_template(db, vendor, model) -> Result<bool, _>`, `record_template_failure(db, id, mac, message, now) -> Result<bool, _>` (scrive solo se il messaggio cambia o è passato un minuto; `true` se ha scritto); `get_firmware_choices(db) -> Result<FirmwareChoices, _>` (assente = vuoto), `set_firmware_choice(db, model: &ModelInfo, choice: Option<FirmwareChoice>) -> Result<FirmwareChoices, _>` (`None` toglie la chiave).
  - `firmware_store.rs` (DB di controllo): `list_firmware(control)`, `find_firmware_by_short_id(control, short_id)`, `insert_firmware(control, entry) -> Result<(), TelephonyError>` (`Conflict` se SHA-256 o `short_id` esistono; `InvalidValue` se un modello condivide la versione con un'altra voce), `update_firmware(control, short_id, models, note)`, `delete_firmware_entry(control, short_id) -> Result<Option<FirmwareEntry>, _>`, `get_defaults(control) -> FirmwareDefaults`, `set_default(control, model: &ModelInfo, version: Option<&str>, library: &[FirmwareEntry])` (422 se la versione non c'è per il modello), `async fn firmware_references(mongo: &MongoContext, entry: &FirmwareEntry) -> Result<Vec<FirmwareReference>, _>` con `enum FirmwareReference { Platform { model: String }, Tenant { slug: String, model: String } }` (scorre i tenant registrati); `FIRMWARE_MIGRATIONS` versione 1 come nei Valori.
  - Migrazione del tenant 15 come nei Valori.
  - Backup: `"phone_file_templates"` in `TENANT_INCLUDED`, `"firmware"` in `CONTROL_EXCLUDED`.

- [x] **Step 1: Scrivere i test falliti:** (`provisioning_store.rs`) `file_templates_crud_and_last_error_throttle`, `firmware_choices_round_trip_and_platform_removes`, `settings_save_does_not_touch_firmware_choices` (Review Focus 5, livello archivio), `migration_15_up_and_down`; (`firmware_store.rs`) `insert_rejects_duplicates_and_shared_versions`, `short_id_lookup`, `defaults_require_a_library_version`, `references_cover_platform_and_tenants` (due tenant), `update_models_round_trip`, `firmware_migration_1_up_and_down`; (`backup_mongo.rs`) `every_collection_is_classified_exactly_once` verde con le collezioni nuove.
- [x] **Step 2: Eseguire**, una alla volta e sotto lucchetto, `… -p yggdrasil-telephony --test provisioning_store`, `… --test firmware_store`, `… -p yggdrasil-server --test backup_mongo`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** le tre suite dello Step 2. Atteso: PASS.
- [x] **Step 5: Commit** `feat: archivio dei file personalizzati e della libreria dei firmware`.

### Task 6: Libreria dei firmware sulla piattaforma (parallelo al Task 7)

**Files:**
- Modify: `crates/yggdrasil-server/src/provisioning/firmware_files.rs`, `crates/yggdrasil-server/src/provisioning/rest.rs` (solo `platform_router`), `crates/yggdrasil-server/src/backup/ops.rs` (`free_space` reso `pub(crate)` e usabile con un percorso), `crates/yggdrasil-server/src/security/check.rs` (controllo 15), `crates/yggdrasil-server/src/services/audit.rs` (azioni di piattaforma) se le azioni sono enumerate lì
- Create: `crates/yggdrasil-server/src/services/firmware.rs`, `crates/yggdrasil-server/tests/firmware_api.rs` (Mongo)
- Test: `crates/yggdrasil-server/tests/firmware_api.rs`, `crates/yggdrasil-server/tests/security_check.rs`

**Interfaces:**
- Consumes: Task 2 (`ProvisioningShared`, `firmware_path`, `clean_file_name`), Task 5 (`firmware_store`).
- Produces:
  - `firmware_files.rs`: `async fn ensure_dir(dir) -> io::Result<()>` (`0700`); `async fn receive(shared, body: axum::body::Body, declared: Option<u64>) -> Result<Received { sha256, size, part_path }, UploadError>` (streaming, SHA-256 incrementale, limite, parziale `0600` cancellato a ogni errore o caduta della connessione); `async fn commit(dir, received) -> io::Result<PathBuf>` (`fsync`, `rename`); `async fn remove(dir, sha256)`; `clean_partial` vero; `fn file_present(dir, sha256) -> bool`; `fn orphan_files(dir, library) -> Vec<String>`.
  - `services/firmware.rs`: `struct UploadParams { vendor, version, models: Vec<String>, file_name, sha256: Option<String>, note: Option<String> }`; `library(state) -> LibraryView { entries: Vec<EntryRow { …, file_present, used_by: Vec<FirmwareReference> }>, total_size, quota }`; `upload(state, ctx: &PlatformCtx, params, body, declared_len) -> Result<FirmwareEntry, ServiceError>` (ordine della spec §9.1; `upload_lock.try_lock` → 409; audit `firmware.upload`); `update(…)` (409 se si toglie un modello in uso), `delete(…)` (409 con i riferimenti, poi documento e file), `defaults(state)`, `set_default(…)` (audit `firmware.default`).
  - REST di piattaforma della spec §11.2: `POST /platform/firmware` con `DefaultBodyLimit::disable()` solo lì; errori 400/409/411 se serve/413/422/507 con messaggi in italiano.
  - Controllo 15 «Firmware» (spec §16) in `security/check.rs`, con `CheckInput` che porta cartella, libreria e quota.

- [x] **Step 1: Scrivere i test falliti** (`firmware_api.rs`, con `firmware_dir` in una `tempfile::TempDir` e limiti piccoli): `upload_streams_and_hashes` (file da 3 MiB: SHA-256 come `sha2`, permessi `0600`/`0700`, 201); `upload_limits_and_cleanup` (Review Focus 4: `Content-Length` oltre il limite → 413 prima del corpo; corpo in streaming oltre il limite → 413; SHA-256 dichiarato sbagliato → 422; stesso file → 409; secondo caricamento contemporaneo → 409; caduta della connessione a metà; libreria piena → 409; spazio libero insufficiente con `free_space_override` → 507; in ogni caso nessun `.part` né `.bin` in più e nessun documento); `bad_params_are_422_before_the_body`; `partial_files_are_removed_at_startup`; `delete_in_use_is_refused` (Review Focus 5: predefinito di piattaforma e scelta di un tenant → 409 con entrambi; senza riferimenti → 204 e file cancellato); `update_models_in_use_is_refused`; `defaults_require_library_version`; `library_shows_missing_files_and_usage`; `platform_audit_has_firmware_actions`; `tenant_session_cannot_reach_platform_firmware`; `every_platform_route_requires_admin`; (`security_check.rs`) `firmware_check_ok_and_warnings` (cartella `0755`, voce senza file, file senza voce, libreria all'85%).
- [x] **Step 2: Eseguire** sotto lucchetto `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test firmware_api`, poi `… --test security_check`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** le due suite dello Step 2, poi sotto lucchetto `… --test backup_api` (spazio libero condiviso). Atteso: PASS.
- [x] **Step 5: Commit** `feat: libreria dei firmware della piattaforma`.

### Task 7: Lato tenant — profilo, rotta pubblica, REST e audit (parallelo al Task 6)

**Files:**
- Modify: `crates/yggdrasil-server/src/provisioning/profile.rs`, `crates/yggdrasil-server/src/provisioning/http.rs`, `crates/yggdrasil-server/src/services/phones.rs`, `crates/yggdrasil-server/src/provisioning/rest.rs` (solo `tenant_router`), `crates/yggdrasil-server/src/services/audit.rs` (azioni del tenant) se le azioni sono enumerate lì
- Test: `crates/yggdrasil-server/tests/provisioning_http.rs` (Mongo), `crates/yggdrasil-server/tests/phones_api.rs` (Mongo)

**Interfaces:**
- Consumes: Task 2 (contratti), Task 3 (`render_in_child`, `apply`, `check_output`, `template_vars`, `sample_profile`, `redact`), Task 4 (generatori, `firmware_status_file`, `firmware_from_user_agent`), Task 5 (archivio).
- Produces:
  - `profile.rs`: `build_profile` riempie `firmware` (`effective_firmware` con scelte del tenant, predefiniti e libreria letti dal DB di controllo; URL con `firmware_url`) e `BuiltProfile` porta in più `firmware_source: FirmwareSource` e `firmware_warning: Option<FirmwareWarning>`; `pub async fn common_firmware(state, db, model, url_base, token) -> Result<Vec<ModelFirmware>, _>` (il modello; per Poly comune tutti i modelli Poly); `pub async fn render_phone_file(state, db, built: &BuiltProfile, part, tenant) -> Result<(GeneratedFile, Option<TemplateError>), TelephonyError>` (file generato, poi template se c'è: `render_in_child`, `apply`, `check_output`; in caso d'errore il file generato e l'errore già ripulito).
  - `http.rs`:
    - `RequestedFile::Firmware` dopo il passo 7: voce per `short_id`, effettiva per almeno un modello del tenant (altrimenti 404 senza evento), file presente (altrimenti 404 e `error` nel log), `downloads.try_acquire_owned` (altrimenti 503 `Retry-After: 120`, senza limitatore né evento), corpo `ReaderStream` che porta il permesso fino alla fine, intestazioni della spec §9.3; `HEAD` senza aprire il corpo;
    - `RequestedFile::FirmwareStatus`: `snom::firmware_status_file` se il modello ha un firmware effettivo, altrimenti 404 senza evento;
    - file con MAC: `render_phone_file`; con un errore, `warn` nel log (tenant, modello, MAC) e `record_template_failure`;
    - file comuni con `common_firmware`.
  - `services/phones.rs`: `preview` con il template (profilo mascherato prima del rendering); `PhoneDetail` con `file_template`, `firmware: FirmwareDetail { desired, source, current, status }` e gli avvisi nuovi; `struct FileTemplateRow { vendor, model, mode, updated_at, error: bool, phones }`; `file_templates(state, tenant)`, `file_template(…)`, `put_file_template(state, tenant, user, vendor, model, input: FileTemplateInput { mode, source }) -> Result<SavedTemplate { template, warnings: Vec<String> }, ServiceError>` (spec §8.6; 422 `{"errors":[{line, message}]}`; audit `phone_file.set`), `delete_file_template` (audit `phone_file.delete`), `preview_file_template(state, tenant, vendor, model, input, mac: Option<Mac>) -> Result<TemplatePreview { text, errors, warnings }, _>`; `struct FirmwareRow { vendor, model, platform_default, choice, effective, available, phones, outdated }`; `firmware(state, tenant)`, `set_firmware_choice(state, tenant, user, vendor, model, input)` (audit `firmware.choice`; 422 per versione assente o produttore senza firmware).
  - REST del tenant della spec §11.1, ognuna con `RequiredPermission` e la sua `PermissionDeclaration`.

- [x] **Step 1: Scrivere i test falliti:** (`provisioning_http.rs`) `firmware_download_streams_with_headers` (200, `Content-Length`, `ETag`, stesso SHA-256; `HEAD` senza corpo), `firmware_not_effective_is_404_without_event`, `firmware_with_unknown_token_is_an_event`, `missing_firmware_file_is_404_not_500` (Review Focus 5), `firmware_downloads_are_capped` (limite 1 nei test: secondo scaricamento contemporaneo → 503 con `Retry-After`), `snom_firmware_status_file`, `files_point_to_effective_firmware` (Yealink, Grandstream, Poly comune; dopo `off` le chiavi spariscono), `template_extra_is_applied`, `failing_template_falls_back_to_generated` (Review Focus 3: 200 con il file generato, `last_error` scritto una volta per due richieste ravvicinate, log senza la password), `logs_never_contain_passwords_or_source`; (`phones_api.rs`) `file_templates_crud_and_validation_errors_with_line`, `save_warns_for_real_phones_that_fail`, `preview_never_shows_passwords` (Review Focus 2: `|reverse`, `generated`, errore con `|int`), `delete_restores_the_generated_file` (byte per byte), `firmware_choices_and_effective_view`, `provisioning_put_keeps_firmware_choices` (Review Focus 5), `detail_shows_firmware_status_and_new_warnings` (User-Agent `Yealink SIP-T54W 96.85.0.5 …` → `da_aggiornare`), `audit_has_file_and_firmware_actions_without_source`, `permissions` (`Lettura`: elenco 200, sorgente/anteprima del template/`PUT` 403; senza `Phones` 403 ovunque), `every_phone_route_declares_its_permission` (esteso alle rotte nuove).
- [x] **Step 2: Eseguire** sotto lucchetto `… -p yggdrasil-server --test provisioning_http`, poi `… --test phones_api`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** le due suite dello Step 2, poi sotto lucchetto `… --test public_routes` (le `PublicRoute` restano due). Atteso: PASS.
- [x] **Step 5: Commit** `feat: file personalizzati e firmware sulla rotta di provisioning`.

### Task 8: Pannello web (parallelo al Task 9)

**Files:**
- Modify: `crates/yggdrasil-ui/src/phones.rs` (testi condivisi), `crates/yggdrasil-ui/src/server/phones.rs` (tipi e server function del tenant), `crates/yggdrasil-ui/src/pages/phones.rs` (schede «File personalizzati» e «Firmware», riga del firmware e avvisi nella pagina del telefono), `crates/yggdrasil-server/src/ui_phones.rs`, `crates/yggdrasil-server/src/ui_auth.rs` (`UI_PAGES`, `UI_SERVER_FNS`), il file della navigazione di piattaforma
- Create: `crates/yggdrasil-ui/src/pages/phone_files.rs` (editor), `crates/yggdrasil-ui/src/pages/firmware.rs` (pagina di piattaforma), `crates/yggdrasil-ui/src/server/firmware.rs`
- Test: `crates/yggdrasil-server/tests/ui_phones.rs` (Mongo), nuovo `crates/yggdrasil-server/tests/ui_firmware.rs` (Mongo), `crates/yggdrasil-server/tests/ui_routes_declared.rs`, `crates/yggdrasil-ui/tests/no_raw_controls.rs`

**Interfaces:**
- Consumes: Task 6 e Task 7 (servizi e tipi).
- Produces: in `yggdrasil_ui::phones` almeno `TAB_FILES = "File personalizzati"`, `TAB_FIRMWARE = "Firmware"`, `MODE_EXTRA = "Aggiunte"`, `MODE_REPLACE = "File intero"`, `fn insertion_point(vendor: &str) -> &'static str` (spiegazione per produttore), `START_FROM_GENERATED = "Parti dal file generato"`, `RESET_TEMPLATE = "Ripristina il predefinito"`, `VARIABLES: [(&str, &str); N]` (nome e descrizione della §8.3), `SAMPLE_PHONE = "Telefono di esempio"`, `CHOICE_PLATFORM = "Come la piattaforma"`, `CHOICE_OFF = "Non gestire"`, `FIRMWARE_STATUS: [(&str, &str); 3]`, le etichette dei due avvisi nuovi, `fn validate_version(&str) -> Result<(), &'static str>`, `fn firmware_size_label(u64) -> String`, `NO_FIRMWARE_VENDOR` (testo per i produttori senza firmware); i messaggi d'errore del caricamento per 409/413/422/507.

- [x] **Step 1: Scrivere e committare per primi** i testi di `yggdrasil-ui/src/phones.rs` e i tipi di `server/phones.rs` e `server/firmware.rs` (commit `feat: testi condivisi dei file personalizzati e dei firmware`): il Task 9 parte da qui.
- [x] **Step 2: Scrivere i test falliti:** (`ui_phones.rs`) scheda «File personalizzati» 200 con `Lettura` senza sorgente nell'HTML e senza «Modifica»; editor 200 con `Scrittura`, 403 con `Lettura`; salvataggio con lo stesso errore per riga della REST; anteprima per il telefono di esempio e per un telefono vero, senza password nell'HTML; ripristino; scheda «Firmware» con la scelta e il ritorno a «Come la piattaforma»; pagina del telefono con la riga del firmware e gli avvisi; (`ui_firmware.rs`) pagina `/platform/admin/firmware` 200 per l'amministratore di piattaforma e rifiutata per un utente del tenant; libreria, «File mancante», predefiniti, cancellazione con il 409 mostrato; il caricamento dalla pagina usa la rotta REST (stessi errori).
- [x] **Step 3: Eseguire** sotto lucchetto `… --test ui_phones`, poi `… --test ui_firmware`, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test ui_routes_declared` e `… -p yggdrasil-ui --test no_raw_controls`. Atteso: FAIL.
- [x] **Step 4: Implementare** con Data Grid, Tabs, Radio Group, Textarea, Collapsible, Select, Checkbox, Input (anche di tipo file), Progress, Badge, Alert, Dialog, AlertDialog e toast Sonner (spec §13), a tutta larghezza; il caricamento con un `XmlHttpRequest` che manda il file come corpo, come `pages/sounds.rs`.
- [x] **Step 5: Eseguire i test.** Atteso: PASS. Screenshot chiaro e scuro a 1440 e a 390 dell'editor con un errore e un'anteprima, della scheda «Firmware», della pagina di piattaforma durante un caricamento e con un 409; guardati, correggere quello che si taglia o esce dalla scheda.
- [x] **Step 6: Commit** `feat: file personalizzati e firmware nel pannello`.

### Task 9: TUI (parallelo al Task 8, dopo il suo Step 1)

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/phone_files.rs`, `crates/yggdrasil-tui/src/ui/firmware.rs`, `crates/yggdrasil-tui/tests/render_phone_files.rs`
- Modify: `crates/yggdrasil-tui/src/protocol.rs` (operazioni e nomi), `crates/yggdrasil-tui/src/ui/phones.rs` (viste nuove, dettaglio), `crates/yggdrasil-tui/src/ui/mod.rs`, `crates/yggdrasil-server/src/tui_channel/phones.rs`, `crates/yggdrasil-server/src/tui_channel/dispatch.rs`
- Test: `crates/yggdrasil-tui/tests/render_phone_files.rs`, `crates/yggdrasil-server/tests/tui_channel.rs` (Mongo)

**Interfaces:**
- Consumes: Task 6 e 7 (servizi), Task 8 Step 1 (`yggdrasil_ui::phones`).
- Produces: `Op::PhoneFilesList`, `PhoneFileGet { vendor, model }`, `PhoneFilePreview { vendor, model, mac: Option<String> }` (anteprima del template salvato), `PhoneFileDelete { vendor, model }`, `FirmwareList`, `FirmwareChoiceSet { vendor, model, choice }`, `FirmwareLibrary`, `FirmwareDefaultSet { vendor, model, version: Option<String> }`, `FirmwareDelete { short_id }`; nomi `phone_files_list`, `phone_file_get`, `phone_file_preview`, `phone_file_delete`, `firmware_list`, `firmware_choice_set`, `firmware_library`, `firmware_default_set`, `firmware_delete` in `Op::name`. Le operazioni del tenant passano da `require_tenant(&t, PHONES_…)` con i livelli della REST (sorgente e anteprima con `Scrittura`); quelle di piattaforma dalla sessione di piattaforma della TUI. Nessuna operazione di scrittura della sorgente né di caricamento (spec §14).

- [x] **Step 1: Scrivere i test falliti:** render dell'elenco dei template con l'errore, della sorgente in sola lettura con lo scorrimento, dell'elenco dei firmware per modello con lo stato, della libreria di piattaforma; il ripristino e la cancellazione di un firmware chiedono conferma; in `tui_channel.rs` ogni operazione nuova passa dal servizio con gli stessi permessi e messaggi della REST, `phone_file_get` con `Lettura` è rifiutata, e `phone_files_list` e `firmware_library` danno il JSON che usa la prova.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-tui --test render_phone_files`, poi sotto lucchetto `… -p yggdrasil-server --test tui_channel`. Atteso: FAIL.
- [x] **Step 3: Implementare** con i testi di `yggdrasil-ui/src/phones.rs`.
- [x] **Step 4: Eseguire i test,** più `… -p yggdrasil-tui --test render_phones` e `--test render_phone_keys`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: file personalizzati e firmware nella TUI`.

### Task 10: Prova end-to-end 16q e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `16q` dopo la 16p, prima del ritorno della configurazione della 16o), `packaging/install-test.sh` (operazioni nuove di `recordings_js` solo se servono), `README.md` e `packaging/README.md` (variabili dei template, modi, limiti, esempio `curl` di caricamento, limite del corpo dietro un proxy, firmware e backup, produttori senza firmware), `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`

**Interfaces:**
- Consumes: tutto.
- Produces: la sezione 16q con i 21 casi della spec §17; riuso di `prov-ca`, `prov-get` e della configurazione `direct_tls` della 16o (con lo stesso ripristino finale); helper `prov-head` se `prov-get` non basta per `HEAD`.

- [x] **Step 1: Scrivere la sezione 16q**: preparazione (SHA-256 dei quattro file con MAC, quattro firmware finti con `head -c … /dev/urandom` e `sha256sum`, sessione di piattaforma) e i 21 casi; controlli XML con `python3 -c 'import xml.etree.ElementTree'`; il caso 12 misura il tempo di risposta e verifica che il PID del servizio non cambi.
- [x] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [x] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0, 16o, 16p e 16q verdi.
- [x] **Step 4: Lo stesso su `alpine-3.22`.** Atteso: exit 0, 16o, 16p e 16q verdi.
- [x] **Step 5: Eseguire i test per crate e per suite, uno alla volta, più clippy e fmt.** Atteso: 0 falliti, nessun container rimasto, nessun `.snap` esistente modificato.
- [x] **Step 6: Aggiornare README, `packaging/README.md`, roadmap, JOURNAL e STATE** con esiti, numero di verifiche per sistema, limiti reali (nessun telefono fisico né firmware vero; parti **[ASSUNZIONE]** del Task 1 da confermare su hardware) e i Ruling di questo piano.
- [x] **Step 7: Commit** `test: prova end-to-end dei file personalizzati e dei firmware`.

---

### Task 11: Ondata finale della revisione

- [x] **Step 1: I2+M2 — avviso del dettaglio da `last_error`, pulizia dopo render riuscito, guardia `updated_at`**
- [x] **Step 2: I3 — render occupato: 503 con `Retry-After` sulla rotta pubblica, errore distinto, niente `last_error`**
- [x] **Step 3: I1 — anteprima senza template per Lettura (REST, web, TUI)**
- [x] **Step 4: I4 — controllo preventivo senza corpo `POST /platform/firmware/check` e controllo dimensione nel client**
- [x] **Step 5: M1, M3, M4 — testi in MESSAGES, «al N%», «Ripristina il predefinito» dopo il primo salvataggio**
- [x] **Step 6: nuovi controlli 16q, prova su debian-12, test per crate, clippy e fmt**
- [x] **Step 7: commit**

## Ruling del piano

1. Ruling: il Task 2 crea tutti i contratti (tipi, stub, campi del profilo, cablaggio di `main.rs`, `backup/mongo.rs` e `ProvisioningShared`) — così i Task 3, 4 e 5 e poi 6 e 7 lavorano in parallelo senza toccare gli stessi file — costo: fra il Task 2 e il Task 7 il branch risponde 404 ai nomi nuovi, ma il branch non va in `develop` prima della fine.
2. Ruling: una suite nuova per ogni blocco (`template_sandbox`, `provisioning_custom`, `provisioning_firmware`, `firmware_store`, `template_render`, `firmware_api`, `ui_firmware`, `render_phone_files`) invece di allargare quelle esistenti — i task paralleli non toccano lo stesso file e gli snapshot dei pezzi 1 e 2 restano in suite che nessuno modifica — costo: otto file di test in più.
3. Ruling: i generatori ricevono il firmware in un solo task (Task 4) invece di sei — ogni produttore aggiunge poche righe e una tabella del Task 1; un task per produttore costerebbe più revisioni che lavoro — costo: il Task 4 tocca sei file; se diventa lungo, si divide per produttore senza cambiare le interfacce.
4. Ruling: il motore (puro, testato in processo) e il processo figlio (testato con il binario vero, `CARGO_BIN_EXE_yggdrasil`) nello stesso task — la sandbox si giudica solo con entrambi — costo: il Task 3 compila il binario del server per i suoi test.
5. Ruling: il lato piattaforma (Task 6) e il lato tenant (Task 7) si dividono i file del server (`firmware_files.rs` e `services/firmware.rs` contro `http.rs`, `profile.rs` e `services/phones.rs`); `rest.rs` lo toccano entrambi ma in due funzioni diverse (`platform_router`, `tenant_router`) — il merge è meccanico — costo: un conflitto di poche righe in `rest.rs` da risolvere a mano.
6. Ruling: la 16q riusa preparazione e telefoni delle 16o e 16p — meno tempo di prova e un solo ripristino — costo: la 16q dipende dalle due sezioni precedenti.
7. Ruling: la prova del raddoppio di stringhe e dei cicli nella 16q controlla il tempo di risposta e il PID del servizio, non la memoria — la memoria in un container è rumorosa; la misura vera sta nel test del Task 3 — costo nullo.
8. Ruling: limiti dei firmware come campi di `ProvisioningShared` sostituibili nei test — un test non può caricare 512 MiB — costo: un campo in più nello stato condiviso.
