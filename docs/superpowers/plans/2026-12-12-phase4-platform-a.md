# Migrazione della piattaforma e del provisioning, parte a (Fase 4, pezzo 8a) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** telefoni, tasti, catalogo dei modelli, impostazioni del provisioning e token, directory, telefoni sconosciuti, file personalizzati, firmware del tenant, provisioning di piattaforma, TFTP e libreria dei firmware nella v1 (40 rotte: 27 del tenant, 13 della piattaforma; OpenAPI, permessi con test 200/401/403, audit con l'attore della credenziale); 36 rotte di `provisioning/rest.rs` e `tftp/rest.rs` tolte con i due file, 2 rotte che il browser della pagina dei firmware apre passate a `panel_files.rs`; errore unico completato (`rows` di tasti e file, `insufficient_storage`, render occupato 503); test Rust e sezioni end-to-end convertiti alla v1. Prova end-to-end `f4i`. Dopo il pezzo la REST del tenant non esiste più.

**Architecture:**
- **v1** (`crates/yggdrasil-server/src/api_v1/`): quattro moduli nuovi (`phones.rs`, `provisioning.rs`, `phone_files.rs`, `platform_provisioning.rs`), ciascuno con `ROUTES: &[V1Route]`, `#[derive(OpenApi)] struct Doc`, `PermissionDeclaration` (`declare!`) per le rotte del tenant e `PlatformRoute` per quelle della piattaforma; `all_routes()` e `openapi()` li uniscono (Task 1). Elenchi in memoria con `page::paginate`. Tipi v1 propri solo `PhoneView`, `FirmwareEntryView`, `FirmwareDefaultView`, `TftpSettingsView` (spec §7); gli altri tipi del servizio con `ToSchema`.
- **Servizi**: le funzioni `patch` nuove stanno in moduli figli di `services/phones.rs` (`services/phones/{phone_patch,settings_patch,platform_patch}.rs`, ri-esportati), così i task paralleli non toccano lo stesso file; il codice comune del caricamento dei firmware (query → `UploadParams`) esce da `provisioning/rest.rs` in `crates/yggdrasil-server/src/firmware_upload.rs`, usato dalla v1 e dal pannello.
- **Errori**: `From<ServiceError> for ApiError` porta le righe di `KeyErrors` e `TemplateErrors` in `error.rows`, `NoSpace` a 507 `insufficient_storage`, `RenderBusy` a 503 `unavailable` con `Retry-After: 5`, in tutta la v1 (Task 1).
- **Rimozione**: `provisioning/rest.rs` e `tftp/rest.rs` spariscono; `POST /platform/firmware` e `POST /platform/firmware/check` passano a `panel_files::platform_router`; pannello e TUI non cambiano, salvo i testi `TUI_SOURCE_READ_ONLY` e `TUI_UPLOAD_ELSEWHERE`.

**Tech Stack:** Rust (axum 0.8, tokio, utoipa 5, serde), bash per le prove end-to-end, SIPp e client TFTP già nelle immagini di prova. Nessun pacchetto nuovo nel `Cargo.lock`.

**Spec:** `docs/superpowers/specs/2026-12-12-phase4-platform-a-design.md` (autorità; i § citati sono suoi). Modello: `docs/superpowers/plans/2026-12-12-phase4-tenant-config-b.md` e le lezioni di 7a e 7b in `docs/progress/JOURNAL.md`. Nessuna ADR nuova.

## Global Constraints

- **Git**
  - Il branch parte da `develop`, che contiene il merge del pezzo 7b (`6fb5e5c`) e i commit di spec e piano.
  - Worktree `.claude/worktrees/phase4-platform-a`, branch `feat/phase4-platform-a`. Ogni worktree, anche quelli dei task paralleli, ha il proprio `target/`: mai un `CARGO_TARGET_DIR` condiviso. `target/site` è una copia vera (`cp -a`). L'archivio di Asterisk (`asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`) si collega nel worktree con `ln -f` dal checkout principale.
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - Nessun push. A fine branch, merge locale in `develop`. Non toccare i file non tracciati del checkout principale: `uas.out`, `uas.pid`, `.superpowers/`, `.claude/`.
- **Lingua:** testi, commenti, commit e documenti in italiano con gli accenti corretti. Identificatori Rust in inglese. Percorsi, `code` degli errori, azioni d'audit e valori dei campi esattamente come nei Valori e nella spec.
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali, configurazione e script.
- **Qualità:**
  - Nessun `unwrap`, `expect`, `panic!` o `todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e con `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, puliti, in due chiamate separate. I task che toccano script chiudono anche con `shellcheck` sugli script toccati.
  - Nessun messaggio d'errore della v1 riporta il testo di una libreria (render del file personalizzato, lettura del corpo del firmware, MongoDB, serde): testo italiano nostro, dettaglio nel log (spec §4).
- **Test**
  - **Solo** con `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p <crate> <filtro>`: il comando intero va scritto ogni volta. I test d'integrazione del server sono moduli di `crates/yggdrasil-server/tests/it/`. `--all` una volta sola, nel Task 8.
  - Mai test in background, mai due giri di test insieme fra agenti o fra worktree: il pool MongoDB è condiviso.
  - Se sccache dà «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f` né attese con `pgrep -f`: fermare e aspettare per PID.
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
  - «Una notifica di reload» si conta con il `ReloadCounter` di `tests/it/common/config_v1.rs`, mai con `reload_notified`.
  - I test che catturano il log con `set_global_default` usano l'aiuto comune del Task 1 (`OnceLock`), non un `expect` per test (backlog di 7b).
- **Prove end-to-end:** `packaging/install-test.sh <sistema>` con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR=$HOME/.config/yggdrasil-dev/age-static` esportati. Debian-12 e alpine-3.22 **in sequenza, mai in parallelo** (in 7b due prove insieme hanno esaurito la memoria). La 16s si prova solo se `uname -r` è uguale al nome di una cartella di `/usr/lib/modules` (il 2026-12-12: kernel 7.3.5, moduli 7.3.8, quindi no); altrimenti la si esclude da `E2E_SECTIONS` e la si segna come non provata nel JOURNAL.
- **UI:** pannello e TUI non cambiano (spec §23). Un diff in `crates/yggdrasil-tui`, `crates/yggdrasil-server/src/ui_*.rs` o `src/tui_channel/` è un errore; in `crates/yggdrasil-ui` è ammesso solo il testo delle due costanti `TUI_SOURCE_READ_ONLY` e `TUI_UPLOAD_ELSEWHERE` di `src/phones.rs` (Task 5). Le due rotte del pannello (spec §17) cambiano file, non percorso né comportamento.
- **Invarianti:**
  - Ogni rotta v1 nuova del tenant ha guardia `v1_permission`, `PermissionDeclaration` con il percorso v1, `#[utoipa::path]` con 401, 403 e 429, ed è in `ROUTES` del suo modulo. Ogni rotta `/api/v1/platform/…` ha l'estrattore `V1Platform`, una `PlatformRoute`, `#[utoipa::path]` con 401 (niente 429).
  - Un `PATCH` valida tutti i campi prima della prima scrittura, scrive una volta e fa al più una rigenerazione; un campo assente non cambia, `null` toglie dove la spec lo ammette; `{}` è 422.
  - Corpi di primo livello con `deny_unknown_fields`; tipi del dominio annidati tolleranti (nota del §16 della spec di 7a).
  - Il token di provisioning in chiaro solo con `Phones: Scrittura`; sorgente dei file personalizzati solo con `Scrittura`; password SIP e token mascherati nelle anteprime; `Cache-Control: no-store` su ogni risposta con token, sorgente o anteprima. Mai token, password, sorgente o contenuto di un firmware in audit, log o `Debug`.
  - Il messaggio del 409 sul MAC già presente in un altro tenant è il testo di oggi, fissato dal Task 1 (anti-obiettivo §4).
  - Scritture della piattaforma con `PlatformCtx { admin, ip }` dall'IP del `ClientAddr`; senza `ClientAddr` 403 `forbidden`.
  - Le funzioni di servizio usate da pannello e TUI non cambiano firma né comportamento.
- **Compatibilità:**
  - Cambiano di proposito: i file di test del §25 della spec (`phones_api.rs`, `directory_http.rs`, `firmware_api.rs`, `tftp_api.rs`, `ui_firmware.rs`, `api_v1_inventory.rs`); `api_v1_core.rs` (`service_error_mapping` fissa la mappatura vecchia di `RenderBusy`, `NoSpace`, `KeyErrors`, `TemplateErrors`: cambia nel Task 1, come in 7a); le sezioni end-to-end del §26 (compresa la f4a per il filtro dell'OpenAPI).
  - Ogni altro test esistente modificato è un errore, in particolare `ui_phones`, `ui_tftp`, `tui_channel`, `provisioning_http`, `provisioning_routing`, `tftp_server`, `public_routes`, i test della TUI (`render_phone_files` usa le costanti, non il testo) e gli inventari di 7a e 7b (`api_v1_config_inventory`, `api_v1_call_apps_inventory`).
- **End-to-end:** sezione nuova `f4i` di `packaging/test/in-container-test.sh`, su debian-12 e alpine-3.22. Nessun pacchetto nuovo nelle immagini di prova. Tutte le sezioni convertite restano verdi.
- **Valori**

  | Voce | Valore |
  |---|---|
  | moduli v1 | `api_v1/phones.rs` (13: telefoni 8, catalogo 1, modelli dei tasti 4), `provisioning.rs` (7: impostazioni e token 3, directory 2, sconosciuti 2), `phone_files.rs` (7: file personalizzati 5, firmware del tenant 2), `platform_provisioning.rs` (13: provisioning 2, TFTP 2, libreria 7, predefiniti 2); totale 40 |
  | rotte del pannello | `POST /platform/firmware` (senza `DefaultBodyLimit`) e `POST /platform/firmware/check`, in `panel_files::platform_router` con `authenticate_platform_admin`, `require_client_addr` e `PanelRoute` |
  | permessi | tabelle §8-§14 della spec (`Phones`: Elenco, Lettura, Scrittura); secondo controllo `V1Caller::permits(Module::Phones, Level::Scrittura)` per token, sorgente e file personalizzato nell'anteprima; piattaforma con `V1Platform` |
  | elenchi | `limit` 1-200 (predefinito 50), ordine di oggi verificato dal Task 1; filtri: telefoni `q`, `vendor`, `model`, `extension`; catalogo `vendor`, `kind`; modelli dei tasti, file, sconosciuti `vendor`; firmware del tenant `vendor`, `outdated`; libreria `vendor`, `model`; valore non valido 422 sul campo |
  | stati | `POST` 201, `PATCH`/`PUT` 200 con la risorsa, `DELETE` 204, controllo preventivo 204, MAC non valido nel percorso 404, firmware oltre il limite 413 `validation` su `file`, spazio insufficiente 507 `insufficient_storage`, render occupato 503 `unavailable` con `Retry-After: 5`, firmware usato 409 `in_use` con `users` |
  | errori con righe | tasti `rows = [{"module", "index", "message"}]`; file personalizzato `rows = [{"line", "message"}]` (`line` può essere `null`) |
  | audit | voci di oggi dei servizi (spec §20.2), attore `V1Caller::audit_name()` per il tenant, amministratore e IP per la piattaforma; nessuna azione nuova |
  | test nuovi | `api_v1_phones.rs` (Task 2), `api_v1_provisioning.rs` (Task 3), `api_v1_platform_provisioning.rs` (Task 4), `api_v1_provisioning_inventory.rs` (Task 5) |
  | e2e | sezione `f4i`, `[f4i]=16c` in `e2e_select`, dopo la `f4h` e prima della 17; interni 155 e 160; MAC `805ec0aaf401` (Yealink T54W), `000b82aaf402` (Grandstream), `805ec0aaf499` (sconosciuto), `805ec0aaf403` (beta); applicazioni `f4i-app` (`Phones: Scrittura`, `Extensions: Scrittura`) e `f4i-lettore` (`Phones: Lettura`); prefisso `f4i`; versione del firmware, porta del TFTP e rete fidata scelte nel Task 1 |

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (ricognizione e contratti) da solo, per primo. Gli altri partono solo con il resoconto scritto e i contratti committati nel branch.
- Dopo il Task 1, **in parallelo** in worktree separati (al più due che compilano insieme, giri di test in fila con il `flock`):
  - **Task 2**: telefoni, catalogo e modelli dei tasti (13 rotte);
  - **Task 3**: impostazioni, token, directory, sconosciuti, file personalizzati, firmware del tenant (14);
  - **Task 4**: provisioning di piattaforma, TFTP, libreria e predefiniti dei firmware (13).

  Ondate proposte: worktree A Task 2 poi Task 4; worktree B Task 3. Ogni task si unisce al branch appena verde. Nessun file comune fra i Task 2-4 dopo i contratti del Task 1; conflitti attesi zero.
- **Task 5** (rotte vecchie tolte, rotte del pannello spostate, test Rust convertiti) e **Task 6** (sezioni end-to-end) dopo i Task 2-4, **in parallelo** fra loro: file diversi. Il Task 6 lancia le prove solo quando il Task 5 non compila.
- **Task 7** (prova `f4i`) dopo i Task 5 e 6. **Task 8** (suite completa, prove complete, documenti, merge) alla fine, da solo.

## Review Focus

1. **`PATCH` che cambia l'assente o scrive a metà**: impostazioni della directory con il solo `enabled` (oggi `max_entries`, `refresh_min`, `outside_prefix` tornano ai predefiniti); provisioning di piattaforma con il solo `allow_plain_http` (oggi `public_url` sparisce); telefono con `model` nuovo e `extra_lines` non validi per quel modello. Atteso: campi assenti invariati; 422 e risorsa invariata, nessuna notifica di reload. Test `patch_absent_keeps_null_clears`, `patch_validates_before_writing`, `patch_one_reload` nei Task 2, 3 e 4.
2. **Segreti**: token in chiaro con `Phones: Lettura` (impostazioni, URL d'esempio della directory), sorgente del file personalizzato con `Lettura` (dettaglio e anteprima del telefono), password SIP nell'anteprima, token o sorgente nell'audit, nel log o nel `Debug` dei corpi. Atteso: mascherati o 403, `Cache-Control: no-store`, mai nel log. Test `token_only_with_write`, `source_only_with_write`, `secrets_never_leak` nei Task 2 e 3; casi 5, 8 e 12 della `f4i`.
3. **Rotte della piattaforma**: una rotta `/api/v1/platform/…` che accetta un Bearer o la sessione di un tenant; una scrittura senza `ClientAddr` che passa senza IP nell'audit. Atteso: 401, 403 `forbidden`. Test `platform_session_only`, `write_without_client_addr_403` nel Task 4; caso 2 della `f4i`.
4. **Caricamento dei firmware dal pannello**: la pagina che smette di caricare (rotta spostata con un limite del corpo, senza `ClientAddr`, con un Bearer accettato). Atteso: `panel_firmware_routes_stay` verde, `ui_firmware` verde sulla rotta del pannello, caricamento di 1 MiB 201 col cookie della piattaforma e 401 col Bearer. Task 5; caso 9 della `f4i`.
5. **Conversioni che controllano meno**: un `PUT` della directory o della piattaforma convertito in un `PATCH` senza i campi che prendevano il predefinito; il totale della libreria letto dall'elenco; il 409 del firmware letto da `in_use_by`; la f4a senza i prefissi di 8a. Atteso: stesso numero di `check` per sezione e di asserzioni per file rispetto alla linea di base del Task 1, f4a verde. Task 5 e 6.
6. **Errori con testo di libreria**: corpo del firmware interrotto a metà, render del file personalizzato che fallisce, corpo della rotazione che non è JSON. Atteso: testo nostro, dettaglio nel log. Test `library_text_never_leaks` nei Task 3 e 4.

---

### Task 1: Ricognizione e contratti

**Files:**
- Create: `docs/progress/tasks/2026-12-12-ricognizione-piattaforma-8a.md`
- Modify: i tipi del dominio dei telefoni in `crates/yggdrasil-telephony/src/provisioning/` usati nei corpi e nelle risposte (`Vendor`, `Transport`, `ExtraLine`, `Key` e i suoi tipi, `PhoneOverrides`, `ProvLanguage`, `TimeFormat`, `Ringtone`, `TemplateMode`, `DeviceKind`, `PlatformProvisioning`, `FirmwareChoice`, `KeyError`, `TemplateError` e quanto la ricognizione trova) con `#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]`; i tipi del server (`PhoneRow`, `PhoneKeysView`, `TemplateRow`, `ModelRow`, `ProvisioningView`, `DirectorySettingsView`, `DirectorySettingsInput`, `UnknownRow`, `FileTemplateRow`, `FileTemplateView`, `FirmwareRow`) con `ToSchema` diretta
- Modify: `crates/yggdrasil-server/src/api_v1/mod.rs` (quattro moduli, `all_routes()`, unione dei `Doc`), `api_v1/error.rs` (mappatura del §19), `api_v1/extract.rs` (`QUERY_FIELDS` e `BODY_FIELDS`; `V1Platform::ctx_for_write`), `crates/yggdrasil-server/src/services/phones.rs` (solo le dichiarazioni dei tre moduli figli), `crates/yggdrasil-server/src/provisioning/rest.rs` (usa `firmware_upload`), `crates/yggdrasil-server/src/lib.rs`, `crates/yggdrasil-server/tests/it/main.rs`, `tests/it/common/config_v1.rs`, `tests/it/api_v1_core.rs` (`service_error_mapping`)
- Create: `crates/yggdrasil-server/src/api_v1/{phones,provisioning,phone_files,platform_provisioning}.rs` (vuoti: `ROUTES = &[]`, `Doc` senza percorsi); `crates/yggdrasil-server/src/services/phones/{phone_patch,settings_patch,platform_patch}.rs` (vuoti); `crates/yggdrasil-server/src/firmware_upload.rs`; `tests/it/api_v1_{phones,provisioning,platform_provisioning,provisioning_inventory}.rs` vuoti e registrati

**Interfaces:**
- Produces (`api_v1`): `all_routes()` e `openapi()` con i quattro moduli.
- Produces (`api_v1::error`): `ApiError::from(ServiceError::KeyErrors(v))` → 422 `validation`, messaggio di oggi, `rows` = `[{"module", "index", "message"}]`; `TemplateErrors(v)` → 422 `validation`, `rows` = `[{"line", "message"}]`; `NoSpace { message }` → 507 `insufficient_storage` con `message`; `RenderBusy` → 503 `unavailable` con `retry_after = Some(5)`. `ErrorDetail` documenta `rows` per i tre usi e il codice `insufficient_storage`.
- Produces (`api_v1::extract`): `impl V1Platform { pub fn ctx_for_write(&self, client: Option<&ClientAddr>) -> Result<PlatformCtx, ApiError> }` (403 `forbidden` senza `ClientAddr`); `QUERY_FIELDS` in fondo con `vendor`, `model`, `kind`, `extension`, `outdated`, `version`, `models`, `file_name`, `sha256`, `note`, `size` (quelli già presenti non si ripetono); `BODY_FIELDS` con i campi dei corpi del §8-§16 (`mac`, `vendor`, `model`, `extension`, `transport`, `label`, `extra_lines`, `expansion_modules`, `overrides`, `keys`, `mode`, `source`, `sip_host`, `resync_min`, `language`, `networks`, `timezone`, `time_format`, `ringtone`, `immediate`, i campi di `DirectorySettingsInput`, `type`, `version`, `public_url`, `allow_plain_http`, `enabled`, `port`, `models`, `note`).
- Produces (`firmware_upload`): `pub struct FirmwareUploadQuery` e `pub struct FirmwareCheckQuery` (spostati, `Deserialize`, `IntoParams` per la v1), `pub fn upload_params(query: FirmwareUploadQuery) -> services::firmware::UploadParams`, `pub fn check_size(query: &FirmwareCheckQuery) -> Result<u64, ServiceError>`; `provisioning/rest.rs` li usa con lo stesso comportamento.
- Produces (`services::phones`): `mod phone_patch; mod settings_patch; mod platform_patch;` con `pub use …::*;` (moduli vuoti, riempiti dai Task 2, 3 e 4).
- Produces (`tests/it/common/config_v1.rs`): `ConfigFx::platform_cookie(&self) -> String` (sessione dell'amministratore della piattaforma) e l'app di prova con lo strato di `ClientAddr` (`x-test-ip` come in `firmware_api.rs`) e una variante senza; `capture_logs() -> LogCapture` con `OnceLock` per i test `secrets_never_leak` e `library_text_never_leaks`.
- Produces: il resoconto (Step 1-5).

- [x] **Step 1: Ricognizione dei test Rust.** Per ognuno dei file del §25 della spec: ogni test che chiama una rotta di 8a, la rotta, la sostituta (v1 o rotta del pannello) e il numero di asserzioni (`grep -c 'assert'`: oggi `phones_api` 349, `directory_http` 233, `firmware_api` 129, `tftp_api` 48, `ui_firmware` 33) come linea di base; gli URI costruiti con `format!`; i test che elencano `PermissionDeclaration` o `PanelRoute`. Cercare altri file che montano `provisioning::rest` o `tftp::rest` (atteso: nessuno oltre a quelli del §25; `provisioning_http` e `provisioning_routing` usano solo `/_prov`). Elencare ogni `PermissionDeclaration` con percorso `/{tenant}/…` che resterà dopo 8a (atteso: solo `PanelRoute` e pagine `/{tenant}/admin/…`), per `no_old_tenant_declarations`.
- [x] **Step 2: Ricognizione end-to-end.** Per le sezioni 16o, 16p, 16q, 16r, 16s, 16v e i blocchi «(seguito)» e «(fine)» dopo la 16s (pulizia della 16p e della 16o): chiamate di 8a (non righe), funzioni d'aiuto dell'intestazione e delle sezioni che usano percorsi di 8a (dal §26.1: `pv_url`, `pv_platform`, `pv_events`, `kp_phone`, `kp_keys`, `fq_upload`, `fq_put_template`, `fq_default`, `fq_choice`, `fq_check`, `ts_put`, `ts_stato`, `ts_upload`, `ts_phone`, `ts_rest17`, `dv_put`, `dv_detail`, `pv_phone` e le altre), conversione secondo il §26.2, numero di `check` per sezione come linea di base; i caricamenti della 16q che provano la pagina (restano sulla rotta del pannello) separati da quelli che provano la REST; le righe di 8b escluse. Riga del filtro della f4a (oggi la 13961) e prefissi da aggiungere. Un conteggio diverso dalla spec si annota con il motivo.
- [x] **Step 3: Dipendenze delle sezioni.** Per ogni sezione dello Step 2: le risorse di 8a che usa e non crea (telefoni, modelli dei tasti, voci della libreria, impostazioni, file in `/root/`); la sezione che le crea; se manca in `deps` di `e2e_select` (oggi `[16p]=16o`, `[16q]=16p`, `[16r]=16o`, `[16s]=16o`, `[16v]=16c`; più valori separati da spazi), la dipendenza da dichiarare nel Task 6.
- [x] **Step 4: Valori della f4i e comportamenti da fissare.** Con grep sull'intero script: interni 155 e 160, i quattro MAC e il prefisso `f4i` liberi; scegliere versione del firmware, porta TFTP libera (non 69, 5060, 5061 né quelle delle altre sezioni) e rete fidata del container dei telefoni. Se un valore è occupato, cambiarlo qui, nei Valori del piano e nel §27 della spec con una nota datata. Fissare dal codice: ordine di ogni elenco di oggi (spec §7); testo del 409 sul MAC già in un altro tenant; quali servizi di 8a rigenerano Asterisk (spec §21); come i test di oggi provocano `RenderBusy` e `NoSpace` (quota piccola); i messaggi di oggi che riportano testo di librerie (render, lettura del corpo, serde della rotazione) da sostituire nella v1; se ogni tipo della spec §7 è davvero senza `_id`, con date RFC 3339 e senza segreti (se no, tipo v1 nuovo, nota nel resoconto).
- [x] **Step 5: Test dei contratti.** In `api_v1/error.rs` (`#[cfg(test)]`): `key_errors_have_rows` (`rows[0]` = `{"module": 1, "index": 3, "message": …}`), `template_errors_have_rows` (`line` `null` per un errore senza riga), `no_space_is_507` (`code` `insufficient_storage`, messaggio del servizio), `render_busy_is_503_retry_after_5`. In `api_v1_core::service_error_mapping`: le stesse quattro attese al posto di quelle vecchie. In `firmware_upload`: `upload_params_splits_models` (`"T54W,T46U"` → due modelli), `check_size_needs_bytes` (assente o `"abc"` → `Invalid` su `size`). In `extract.rs`: `ctx_for_write_needs_client_addr`.
- [x] **Step 6: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1::error api_v1_core::service_error_mapping firmware_upload`. Atteso: FAIL.
- [x] **Step 7: Implementare** mappatura, moduli vuoti, campi di `extract.rs`, `ctx_for_write`, derive (nessuno schema nuovo pubblicato finché un `Doc` non lo usa), `firmware_upload.rs` usato da `provisioning/rest.rs` (stesso comportamento), moduli figli vuoti di `services::phones`, aiuti dei test, file di test vuoti registrati.
- [x] **Step 8: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_ phones_api firmware_api tftp_api ui_firmware directory_http` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony provisioning`. Atteso: PASS; nessun test esistente cambiato salvo `service_error_mapping`.
- [x] **Step 9: Resoconto.** Scrivere `docs/progress/tasks/2026-12-12-ricognizione-piattaforma-8a.md`: tabelle degli Step 1-3 con le linee di base, valori e comportamenti dello Step 4, scostamenti dalla spec.
- [x] **Step 10: fmt e clippy puliti**
- [x] **Step 11: Commit.** `feat: contratti della migrazione del provisioning nella v1 e ricognizione`

### Task 2: Telefoni, catalogo e modelli dei tasti nella v1 (parallelo ai Task 3 e 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/phones/phone_patch.rs` (`PhonePatch`, `patch`), `crates/yggdrasil-server/src/api_v1/phones.rs`
- Test: `crates/yggdrasil-server/tests/it/api_v1_phones.rs` (creato vuoto dal Task 1)

**Interfaces:**
- Consumes: Task 1 (contratti, campi, mappatura di `KeyErrors` e `RenderBusy`, derive); `services::phones::{list, get, create, update, delete, preview, models, keys, set_keys, templates, template, put_template, delete_template}`; `api_v1::users::double_option`.
- Produces (servizio): `phones::patch(state: &AppState, tenant: &TenantContext, user: &str, mac: &str, patch: PhonePatch) -> Result<PhoneDetail, ServiceError>` con `PhonePatch { vendor: Option<Vendor>, model: Option<String>, extension: Option<Option<String>>, transport: Option<Transport>, label: Option<Option<String>>, extra_lines: Option<Vec<ExtraLine>>, expansion_modules: Option<u8>, overrides: Option<PhoneOverrides> }` (tipi esatti quelli di `PhoneInput`): legge il telefono, unisce in un `PhoneInput`, poi le regole di `update` (validazione, `check_secure_sip`, una scrittura, voce `phone.update` una volta).
- Produces (v1): le 13 rotte dei §8-§9 della spec; schemi `PhoneView` (campi di `PhoneRow` e di `PhoneDetail` allo stesso livello), `PhoneCreateBody`, `PhonePatchBody`, `KeysBody`, `TemplateBody` (`deny_unknown_fields`); anteprima `text/plain; charset=utf-8`.

- [x] **Step 1: Test** in `api_v1_phones.rs` (fixture v1 di `tests/it/common/`, sessione dell'amministratore, applicazione con `Phones: Scrittura`, una con `Lettura`, una con `Elenco`):
  - permessi: `permissions_matrix` sulle 13 rotte (2xx con la sessione e con l'applicazione giusta, 401 senza credenziale, 403 con il livello sotto quello della tabella);
  - telefoni: `list_order_filters` (ordine di oggi, `q` su MAC ed etichetta senza maiuscole, `vendor`, `model`, `extension`, `vendor=xyz` 422 su `vendor`, `limit=1` con cursore); `create_201_flat_view` (nessuna chiave `phone`, `lines` con una linea, `transport` `udp` predefinito); `create_errors` (MAC non valido 422 `mac`, modello fuori catalogo 422 `model`, MAC ripetuto 409 `conflict`, interno pieno 409); `mac_conflict_other_tenant_message` (beta crea lo stesso MAC: 409, messaggio uguale al testo fissato dal Task 1, senza `acme`); `path_mac_forms` (`805ec0aa1601`, `80:5e:c0:aa:16:01`, `80-5E-C0-AA-16-01` → stesso telefono, risposta `80:5e:c0:aa:16:01`; `zz` → 404); `patch_absent_keeps_null_clears` (`label` cambia e il resto resta; `extension: null` toglie la linea; `label: null` la toglie); `patch_mac_in_body_422` (422 su `mac`); `patch_validates_before_writing` (`model` di un modello con meno linee e `extra_lines` oltre → 422, telefono invariato, nessuna notifica); `patch_one_reload`; `unknown_field_and_empty_patch_422`; `delete_204_then_404`;
  - anteprima: `preview_text_masked_no_store` (`text/plain`, `Cache-Control: no-store`, `********` al posto della password, `<token>` al posto del token); `preview_custom_file_only_with_write` (con un file personalizzato `extra`: la riga c'è con `Scrittura`, non con `Lettura`); `preview_render_busy_503` (come lo Step 4 del Task 1 dice di provocarlo; `Retry-After: 5`; se non si può provocare dal test, la mappatura resta provata dal Task 1 e lo si annota);
  - tasti e modelli: `keys_inherit_custom` (`GET` → `mode`, `keys`, `effective`, `warnings`; `PUT` `custom` 200; ritorno a `inherit`); `keys_invalid_rows` (422 `validation`, `rows[0]` con `module`, `index`, `message`); `catalog_filters` (sei produttori, `vendor`, `kind`, ordine del catalogo); `templates_crud` (elenco con `phones`, `GET` 404 fuori catalogo e per un modello senza tasti, `PUT` 200, `DELETE` 204 poi 404); `template_shows_in_inherited_keys`;
  - comuni: `other_tenant_not_found` (beta), `secrets_never_leak` (password SIP e token assenti da audit, log e `Debug` dei corpi), `audit_entries_with_actor` (`phone.create`, `phone.update`, `phone.delete`, `phone.keys`, `phone_template.set`, `phone_template.delete` con `user_id` e `applicazione:<id>`), `openapi_lists_routes_and_schemas`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_phones::`. Atteso: FAIL.
- [x] **Step 3: Implementare** `patch` e gli handler secondo §8-§9 (MAC del percorso con `Mac::parse`, errore → 404).
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: phones_api ui_phones`. Atteso: PASS, test esistenti invariati.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: telefoni, catalogo e modelli dei tasti nella v1`

### Task 3: Impostazioni, directory, sconosciuti, file personalizzati e firmware del tenant nella v1 (parallelo ai Task 2 e 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/phones/settings_patch.rs` (`SettingsPatch`, `patch_settings`, `DirectorySettingsPatch`, `patch_directory_settings`), `crates/yggdrasil-server/src/api_v1/{provisioning,phone_files}.rs`
- Test: `crates/yggdrasil-server/tests/it/api_v1_provisioning.rs`

**Interfaces:**
- Consumes: Task 1 (mappatura di `TemplateErrors` e `RenderBusy`, campi, `capture_logs`); `services::phones::{settings, save_settings, rotate, directory_settings, save_directory_settings, unknown, delete_unknown, file_templates, file_template, put_file_template, delete_file_template, preview_file_template, firmware, set_firmware_choice}`.
- Produces (servizi): `phones::patch_settings(state, tenant, user: &str, patch: SettingsPatch) -> Result<ProvisioningView, ServiceError>` (`sip_host`, `timezone`, `time_format`: `Option<Option<_>>`; `resync_min`, `language`, `networks`, `ringtone`: `Option<_>`; unione con le impostazioni salvate, poi `save_settings`: una voce `provisioning.settings`); `phones::patch_directory_settings(state, tenant, user: &str, patch: DirectorySettingsPatch) -> Result<DirectorySettingsView, ServiceError>` (ogni campo di `DirectorySettingsInput` come `Option`, unione con quelle salvate, poi `save_directory_settings`: una voce `provisioning.directory.set`).
- Produces (v1): le 14 rotte dei §10-§14; corpi `ProvisioningPatchBody`, `RotateBody` (`immediate: Option<bool>`, corpo assente = `false`), `DirectoryPatchBody`, `FileTemplateBody` e `FilePreviewBody` con `Debug` che non mostra `source`, `FirmwareChoiceBody`.

- [x] **Step 1: Test** in `api_v1_provisioning.rs`:
  - permessi: `permissions_matrix` (14 rotte; dettaglio del file personalizzato con `Scrittura`);
  - impostazioni: `token_only_with_write` (`Lettura`: `url_masked: true` e nessun token nel corpo; `Scrittura`: URL col token; `Cache-Control: no-store` su tutte e due); `settings_patch_absent_keeps_null_clears` (`time_format` e `ringtone` cambiano, `resync_min` e `networks` restano; `sip_host: null` torna a quello della piattaforma; `timezone: null` al fuso del tenant); `settings_patch_validates_before_writing` (`language` valida e `resync_min` fuori → 422 su `resync_min`, impostazioni invariate); `rotate_grace_and_immediate` (senza corpo → `previous_until` presente; `{"immediate": true}` → assente; `{"immediate": "sì"}` e `{"x": 1}` 422 su `immediate`, testo nostro);
  - directory: `directory_masks_for_reader`; `directory_patch_absent_keeps` (`{"enabled": true, "personal": false}` → `max_entries`, `refresh_min`, `outside_prefix` invariati); `directory_patch_422_field` (`max_entries: 0` → `field` `max_entries`); `directory_updated_by_actor` (`updated_by` `applicazione:<id>`);
  - sconosciuti: `unknown_list_filter_delete` (filtro `vendor`, ordine di oggi, `DELETE` 204, poi 404, MAC non valido 404);
  - file: `files_list_no_source`; `source_only_with_write` (`GET` del file 403 con `Lettura`, 200 con `Scrittura` e `no-store`); `file_put_warnings` (200 `{template, warnings}`); `file_put_invalid_rows` (422 `validation`, `rows[0].line` e `rows[0].message`); `file_preview_errors_are_result` (sorgente con errore → 200 con `errors` non vuoto); `file_preview_bad_mac_422`; `file_delete_204`; `body_debug_hides_source`;
  - firmware del tenant: `firmware_list_filters` (`vendor`, `outdated=true`, ordine del catalogo); `firmware_choice_put` (`platform`, `off`, `version` 200 con la riga; versione assente dalla libreria 422 su `version`; Fanvil 422 su `vendor`);
  - comuni: `unknown_field_and_empty_patch_422`, `patch_one_reload` (se lo Step 4 del Task 1 dice che le impostazioni rigenerano; altrimenti nessuna notifica), `other_tenant_not_found`, `secrets_never_leak` (token e sorgente assenti da audit e log), `library_text_never_leaks` (render del file che fallisce, corpo della rotazione illeggibile: testo nostro, dettaglio solo nel log), `audit_entries_with_actor` (`provisioning.settings`, `provisioning.token.rotate`, `provisioning.directory.set`, `provisioning.unknown.delete`, `phone_file.set`, `phone_file.delete`, `firmware.choice`), `openapi_lists_routes_and_schemas`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_provisioning::`. Atteso: FAIL.
- [x] **Step 3: Implementare** le due `patch` e gli handler secondo §10-§14.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: phones_api directory_http provisioning_http ui_phones`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: impostazioni del provisioning, directory, file personalizzati e firmware del tenant nella v1`

### Task 4: Provisioning di piattaforma, TFTP e libreria dei firmware nella v1 (parallelo ai Task 2 e 3)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/phones/platform_patch.rs` (`PlatformPatch`, `patch_platform`), `crates/yggdrasil-server/src/api_v1/platform_provisioning.rs`
- Test: `crates/yggdrasil-server/tests/it/api_v1_platform_provisioning.rs`

**Interfaces:**
- Consumes: Task 1 (`V1Platform::ctx_for_write`, `firmware_upload`, mappatura di `NoSpace`, `ConfigFx::platform_cookie`, app con e senza `ClientAddr`); `services::phones::{platform, save_platform}`; `services::tftp::{tftp_get, tftp_set}`; `services::firmware::{library, check_upload, upload, update, delete, defaults, set_default, entry_row}`.
- Produces (servizio): `phones::patch_platform(state: &AppState, ctx: &PlatformCtx, patch: PlatformPatch) -> Result<PlatformProvisioning, ServiceError>` (`public_url`, `sip_host`: `Option<Option<String>>`; `allow_plain_http: Option<bool>`; unione con `platform`, poi `save_platform`: una voce `provisioning.settings.set` con i campi cambiati).
- Produces (v1): le 13 rotte dei §15-§16; schemi `TftpSettingsView` (`enabled`, `port`, `status { listening, error, since (RFC 3339), transfers, refused_untrusted }`), `FirmwareEntryView` (`id` = `short_id`, `uploaded_at` RFC 3339), `FirmwareStorageView { total_size, quota }`, `FirmwareDefaultView { vendor, model, version }`; corpi `PlatformPatchBody`, `TftpPatchBody`, `FirmwarePatchBody`, `FirmwareDefaultBody` (`version: Option<String>`, `null` toglie); caricamento con `request_body(content_type = "application/octet-stream")` e `DefaultBodyLimit::disable()` sulla sola rotta.

- [x] **Step 1: Test** in `api_v1_platform_provisioning.rs`:
  - accesso: `platform_session_only` (ognuna delle 13 rotte: 401 senza credenziale, 401 col Bearer di un'applicazione, 401 con la sessione di un tenant; 2xx col cookie della piattaforma); `write_without_client_addr_403` (`PATCH` del TFTP sull'app senza strato: 403 `forbidden`, nulla cambia);
  - provisioning: `platform_provisioning_patch_keeps_absent` (solo `allow_plain_http` → `public_url` e `sip_host` invariati; `public_url: null` toglie; `{}` 422); `platform_provisioning_invalid_422` (URL non valido, campo `public_url`);
  - TFTP: `tftp_patch_port_rules` (80, 5060, 5061, 70000 → 422 su `port`, niente cambia); `tftp_patch_keeps_absent` (solo `port` → `enabled` invariato); `tftp_patch_returns_status_after_restart` (`status.listening` dopo l'accensione su una porta libera); `tftp_since_rfc3339`;
  - libreria: `upload_raw_201` (corpo grezzo, query `vendor`, `version`, `models=T54W,T46U`, `file_name`; 201 con `id`, `size`, `uploaded_at`); `upload_errors` (dati non validi 422 sul campo, `Content-Length` oltre il limite 413 su `file`, versione già presente 409 `conflict`, SHA-256 diverso 422 su `sha256`, query illeggibile 422 sul campo); `upload_no_space_507` (quota piccola come i test di oggi: 507 `insufficient_storage`, messaggio con lo spazio, senza percorso); `check_204_and_same_errors` (204; con `size` oltre la quota lo stesso 507 del caricamento; `size` assente 422 su `size`); `list_get_by_id` (filtri `vendor`, `model`, ordine di oggi, `GET …/{id}` 200 e 404); `storage_totals` (`total_size` cresce dopo un caricamento); `patch_models_note` (`models` intera, `note: null` toglie, `models: []` 422, `{}` 422); `delete_in_use_409_users` (voce predefinita: 409 `in_use`, `users` con i testi di oggi); `delete_file_missing_ok` (file tolto dal disco: 204); `defaults_collection` (`items` di `{vendor, model, version}` in ordine `vendor/model`, solo modelli con predefinito); `put_default_null_clears`; `default_errors` (modello fuori catalogo 404, Fanvil 422, versione assente 422);
  - comuni: `library_text_never_leaks` (corpo che si interrompe a metà: testo nostro, dettaglio nel log), `audit_platform_entries` (`provisioning.settings.set`, `tftp.settings.set`, `firmware.upload`, `firmware.update`, `firmware.delete`, `firmware.default` con l'amministratore e l'IP di `x-test-ip`), `openapi_lists_routes_and_schemas` (nessun 429 sulle 13 rotte).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_platform_provisioning::`. Atteso: FAIL.
- [x] **Step 3: Implementare** `patch_platform` e gli handler secondo §15-§16 (`ctx_for_write` su ogni scrittura; caricamento con il `Content-Length` dichiarato come oggi).
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: api_v1_platform firmware_api tftp_api tftp_server ui_firmware ui_tftp`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: provisioning di piattaforma, TFTP e libreria dei firmware nella v1`

### Task 5: Rotte vecchie tolte, rotte del pannello spostate, test Rust convertiti (dopo i Task 2-4, parallelo al Task 6)

**Files:**
- Delete: `crates/yggdrasil-server/src/provisioning/rest.rs`, `crates/yggdrasil-server/src/tftp/rest.rs`
- Modify: `crates/yggdrasil-server/src/panel_files.rs` (`platform_router` con le due rotte del §17 e le loro `PanelRoute`), `crates/yggdrasil-server/src/app.rs` (`merge` di `panel_files::platform_router` al posto di `provisioning::rest::router`), `provisioning/mod.rs` e `tftp/mod.rs` (dichiarazioni), commenti che citano `provisioning::rest` (per esempio l'intestazione di `services/phones.rs`)
- Modify: `crates/yggdrasil-ui/src/phones.rs` (solo il testo di `TUI_SOURCE_READ_ONLY` e `TUI_UPLOAD_ELSEWHERE`, Ruling 9 della spec)
- Modify: `crates/yggdrasil-server/tests/it/{phones_api,directory_http,firmware_api,tftp_api,ui_firmware,api_v1_inventory}.rs`
- Test: `crates/yggdrasil-server/tests/it/api_v1_provisioning_inventory.rs`

**Interfaces:**
- Consumes: le rotte v1 dei Task 2-4; `firmware_upload` del Task 1; `security::rest::require_client_addr` (resta lì fino a 8b); le linee di base dello Step 1 del Task 1.
- Produces: `pub fn panel_files::platform_router(state: AppState) -> Router` (stessi handler di oggi per caricamento e controllo, `authenticate_platform_admin`, `require_client_addr`, caricamento senza `DefaultBodyLimit`); `old_provisioning_routes_gone` (le 36 rotte con valori concreti contro `app_router` con la sessione adatta: mai 2xx, mai JSON); `panel_firmware_routes_stay` (caricamento piccolo 201 col cookie della piattaforma, controllo 204, 401 con un Bearer valido, `PanelRoute` dichiarate); `no_old_tenant_declarations` (nessuna `PermissionDeclaration` `/{tenant}/…` fuori dalle `PanelRoute` e dalle pagine `/{tenant}/admin/…`).

- [x] **Step 1: Test.** Scrivere `api_v1_provisioning_inventory.rs` con i tre test dei Produces.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_provisioning_inventory::`. Atteso: FAIL (le rotte vecchie rispondono, `platform_router` non esiste).
- [x] **Step 3: Spostare** le due rotte in `panel_files::platform_router` (stessi percorsi, stessa sessione, stesso comportamento), poi **togliere** i due file, le dichiarazioni e il `merge`; cambiare il testo delle due costanti della TUI con le rotte v1 (`PUT /api/v1/phone-files/{vendor}/{model}`, `POST /api/v1/platform/firmware`). Il compilatore elenca i test da convertire.
- [x] **Step 4: Convertire i test** secondo il resoconto del Task 1 e il §26.2 della spec (regole valide anche per Rust): router v1 al posto di quello del provisioning, `PATCH` con i campi espliciti dove il `PUT` prendeva il predefinito, `items` negli elenchi, `rows`, `in_use` con `users`, totale e quota da `firmware-storage`; `directory_http` converte solo la preparazione, le richieste `/_prov/…` restano; `ui_firmware` passa a `panel_files::platform_router` e resta uguale nel resto; `api_v1_inventory::every_panel_route_exists_and_refuses_bearer` impara le due rotte `/platform/…` (cookie della piattaforma → risposta di oggi, Bearer → 401). Nessuna asserzione tolta: il numero di `assert` per file è almeno quello della linea di base, salvo i casi annotati.
- [x] **Step 5: Eseguire e vedere passare.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_provisioning_inventory:: api_v1_inventory:: api_v1_config_inventory:: api_v1_call_apps_inventory:: phones_api:: directory_http:: firmware_api:: tftp_api:: ui_firmware:: provisioning_http provisioning_routing public_routes app_router ui_routes_declared`. Atteso: PASS.
- [x] **Step 6: Pannello e TUI invariati.** `git diff --stat develop -- crates/yggdrasil-tui 'crates/yggdrasil-server/src/ui_*' crates/yggdrasil-server/src/tui_channel` vuoto; `git diff develop -- crates/yggdrasil-ui` tocca solo le due costanti. Eseguire `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server ui_ tui_channel::` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-tui render_phone_files manage`. Atteso: PASS.
- [x] **Step 7: Residui.** Grep sui sorgenti e sui test del server per `"/{tenant}/(phones|phone-templates|phone-files|provisioning|firmware)"`, `/platform/(provisioning|tftp|firmware)` e per `/acme/` con gli stessi segmenti: nessun risultato fuori da `api_v1_provisioning_inventory.rs`, dalle due rotte del pannello e dai loro test (`ui_firmware`, `api_v1_inventory`), dalle rotte pubbliche `/_prov/…` e dai commenti storici annotati.
- [x] **Step 8: fmt e clippy puliti**
- [x] **Step 9: Commit.** `refactor: tolte le rotte REST del provisioning e del TFTP; caricamento dei firmware nel pannello; test sulla v1`

### Task 6: Sezioni end-to-end sulla v1 (dopo i Task 2-4, parallelo al Task 5)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (funzioni d'aiuto trovate dal Task 1; sezioni 16o, 16p, 16q, 16r, 16s, 16v e i loro blocchi di seguito e di fine; filtro dell'OpenAPI della f4a; `deps` di `e2e_select`), `packaging/install-test.sh` solo se serve un'operazione nuova di `mongo_rec`

**Interfaces:**
- Consumes: le rotte v1 dei Task 2-4; il resoconto del Task 1 (conversioni, linee di base dei `check`, dipendenze).
- Produces: chiamate di 8a del tenant solo con `v1` (sessione), quelle della piattaforma con un aiuto `v1p` (o nome scelto nel task) col `$platform_cookie`; i caricamenti che provano la pagina restano sulla rotta del pannello con `api`.

- [x] **Step 1: Funzioni d'aiuto e dipendenze.** Convertire gli aiuti elencati dal resoconto; dichiarare in `deps` le dipendenze trovate dallo Step 3 del Task 1 (più valori separati da spazi).
- [x] **Step 2: Convertire 16o, 16p e 16r.** Ogni chiamata alla v1 con la diagnostica stampata **prima** del `check`; `PUT` del telefono e delle impostazioni in `PATCH` con i campi che il corpo mandava; `PUT /platform/provisioning` in `PATCH` con i tre campi espliciti; catalogo da `/api/v1/phone-models?limit=200`; elenchi con `?limit=200` e `items`; `DELETE` 204; 422 con `d["error"]["rows"]` per i tasti. Le righe di 8b restano com'erano.
- [x] **Step 3: Convertire 16q, 16s e 16v.** Stesse regole; file personalizzati con `rows`; libreria con `/api/v1/platform/firmware?limit=200` e `…/firmware-storage`; predefiniti da `…/firmware-defaults?limit=200`; 409 `in_use` con `d["error"]["users"]`; `PATCH /api/v1/platform/tftp`; `PATCH /api/v1/provisioning/directory` con **tutti** i campi, quelli che prendevano il predefinito espliciti; `d["error"]["field"]` per la directory.
- [x] **Step 4: Filtro dell'OpenAPI della f4a.** Aggiungere all'esclusione `/api/v1/phones`, `/api/v1/phone-models`, `/api/v1/phone-templates`, `/api/v1/phone-files`, `/api/v1/provisioning`, `/api/v1/firmware`, `/api/v1/platform/provisioning`, `/api/v1/platform/tftp`, `/api/v1/platform/firmware` (prefisso che copre anche `firmware-storage` e `firmware-defaults`). Verificare con grep che nessun altro confronto esatto (f4c, f4e, f4f, f4g, f4h) veda i prefissi di 8a.
- [x] **Step 5: Controlli statici.** `bash -n` e `shellcheck` sugli script toccati; grep dei residui con lo schema del Task 5 (Step 7) sugli script: nessuna riga salvo le rotte del pannello e `/_prov/…`; numero di `check` per sezione uguale alla linea di base del Task 1, salvo i casi annotati.
- [x] **Step 6: Prova debian.** `E2E_SECTIONS=16o,16p,16q,16r,16v,f4a`. Atteso: tutte le verifiche OK. Una sezione rossa per una preparazione mancante è una dipendenza da dichiarare, non un giro da allargare.
- [x] **Step 7: Prova alpine.** Lo stesso giro, **dopo** la debian. Atteso: OK.
- [x] **Step 8: 16s.** Se `uname -r` è uguale a una cartella di `/usr/lib/modules`: `E2E_SECTIONS=16s` su debian-12, poi su alpine-3.22. Altrimenti annotare nel resoconto del task «16s convertita, non provata: kernel <uname -r>, moduli <elenco>» per il JOURNAL.
- [x] **Step 9: Commit.** `test: sezioni end-to-end del provisioning sulla v1`

### Task 7: Prova end-to-end f4i (dopo i Task 5 e 6)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f4i` dopo la `f4h` e prima della 17; intestazione con l'elenco delle sezioni; `known` e `deps` di `e2e_select` con `[f4i]=16c`), `packaging/install-test.sh` solo se serve un'operazione nuova di `mongo_rec` (per esempio `f4i-audit`)

**Interfaces:**
- Consumes: il prodotto completo; gli aiuti `v1`, `check`, `json_get`, `wait_for`, `ts_get` della 16s (TFTP), lo scaricamento `/_prov/<token>/…` della 16v; i telefoni SIPp e il trunk `prov` della 16c.
- Aiuti della sezione: `f4i_api` (token di `f4i-app` da un file d'intestazioni, come `f4h_api`), `f4i_read` (token di `f4i-lettore`), `f4i_plat` (`$platform_cookie`), `f4i_show` (diagnostica con token, password e sorgente oscurati), `f4i_err` (codice, campo e `rows` dell'errore).

- [x] **Step 1: Sezione f4i.** I casi 1-13 della spec §27, in quest'ordine, con la diagnostica stampata **prima** di ogni `check`; valori del resoconto del Task 1 (Step 4). Nessun segreto stampato: token, password SIP e sorgente si confrontano con `grep -c`. Il provisioning di piattaforma e il TFTP si leggono all'inizio e si riportano com'erano alla fine (caso 13), ogni passo della pulizia con il suo `check`, così una sezione rilanciata riparte pulita.
- [x] **Step 2: Prova debian.** `E2E_SECTIONS=f4i`. Atteso: tutte le verifiche OK.
- [x] **Step 3: Prova alpine.** La stessa sezione, **dopo** la debian. Atteso: OK.
- [x] **Step 4: Sezioni vicine.** `E2E_SECTIONS=16o,16q,16v,f4a,f4h,f4i` su debian-12, poi su alpine-3.22 (provisioning, firmware, directory, confronti dell'OpenAPI). Atteso: tutte le verifiche OK.
- [x] **Step 5: Commit.** `test: prova end-to-end f4i del provisioning nella v1`

### Task 8: Suite completa, prove complete, documenti, merge

**Files:**
- Modify: `README.md`, `packaging/README.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`, `docs/roadmap.md`
- Modify: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md` (pezzo 8: nota datata, 8a chiuso; nessun altro cambio)

- [x] **Step 1: Prova completa.** Debian-12, poi alpine-3.22, senza `E2E_SECTIONS` se `uname -r` combacia con `/usr/lib/modules`; altrimenti con tutte le sezioni tranne la 16s (`E2E_SECTIONS=16c,…,16r,16t,…,16v,f4a,…,f4i,post`). Atteso: tutte le sezioni OK, in particolare quelle convertite e la f4i. 16i, 16l e f4f instabili sotto carico: rilanciate da sole prima di dichiararle rosse.
- [x] **Step 2: Suite completa.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh --all`. Atteso: tutto verde.
- [x] **Step 3: Documenti.**
  - README: sezione API con telefoni e provisioning (percorsi, `PATCH`, MAC nel percorso, firmware come corpo grezzo, controllo preventivo, `rows` di tasti e file, `insufficient_storage`, render occupato, rotte della piattaforma con la sola sessione della piattaforma), le due rotte interne del pannello, l'elenco delle 36 rotte vecchie tolte, la REST del tenant chiusa.
  - packaging/README: sezione `f4i`, conversioni delle sezioni.
  - JOURNAL: decisioni (Ruling della spec e del piano), scostamenti, esiti delle prove (16s provata o no, con il motivo), backlog della Fase 11 (voci nuove di 8a).
  - STATE, con la prossima azione: spec e piano del pezzo 8b.
  - roadmap: Fase 4, pezzo 8a chiuso.
  - scomposizione: nota datata nel pezzo 8 (8a chiuso).
- [x] **Step 4: Commit e merge.** Commit `docs: migrazione della piattaforma e del provisioning, parte a, nei documenti`; caselle del piano tutte spuntate; merge locale in `develop`; worktree e branch rimossi; ledger `.superpowers/sdd/2026-12-12-phase4-platform-a` spostato in `.superpowers/archive/sdd-2026-12-12-phase4-platform-a`.

## Ruling del piano

1. Ruling: Task 1 di ricognizione e contratti da solo, con tutti i contratti comuni (mappatura degli errori del §19, campi di `extract.rs`, `ctx_for_write`, derive, moduli vuoti, file di test registrati, `firmware_upload.rs`, aiuti dei test per la piattaforma e il log) — lezione di 7a e 7b: ogni contratto lasciato ai task paralleli diventa un conflitto o una copia — costo: un task senza rotte nuove.
2. Ruling: tre task paralleli bilanciati per rotte (13, 14, 13), divisi come i moduli v1 della spec §22 (`provisioning.rs` e `phone_files.rs` insieme nel Task 3) — nessun file comune dopo il Task 1 — costo: il Task 3 copre sei famiglie in un file di test.
3. Ruling: le funzioni `patch` nuove in moduli figli di `services/phones.rs` (`services/phones/{phone_patch,settings_patch,platform_patch}.rs`, ri-esportati, creati vuoti dal Task 1) — i tre task paralleli scriverebbero tutti in `services/phones.rs` (2530 righe), e i moduli figli vedono le funzioni private del padre — costo: tre file piccoli in più; i nomi pubblici restano quelli della spec (`phones::patch`, …).
4. Ruling: il codice comune del caricamento dei firmware nasce nel Task 1 in `crates/yggdrasil-server/src/firmware_upload.rs`, spostato da `provisioning/rest.rs` senza cambiarlo — lo usano il Task 4 (v1) e il Task 5 (pannello), che altrimenti lo copierebbero (precedente: il modulo audio di 7b) — costo: un refactor in un task di contratti.
5. Ruling: la mappatura degli errori del §19 (`rows`, `insufficient_storage`, `RenderBusy` 503) cambia nel Task 1 per tutta la v1, con `api_v1_core::service_error_mapping` aggiornato — i Task 2-4 la usano tutti, e 7a ha fatto lo stesso con `Malformed` e `Unavailable` — costo: un test esistente cambiato di proposito.
6. Ruling: `V1Platform::ctx_for_write(&self, client: Option<&ClientAddr>) -> Result<PlatformCtx, ApiError>`, con l'handler che prende `Option<Extension<ClientAddr>>` — la spec lascia il nome a chi costruisce, e un aiuto unico evita 403 diversi fra le scritture — costo: se 8b vuole l'IP anche nelle letture, un secondo aiuto.
7. Ruling: le due rotte del pannello passano a `panel_files::platform_router` nel task di rimozione, non prima — prima della rimozione `provisioning/rest.rs` le serve già, e spostarle insieme evita due versioni montate (precedente: Ruling 4 del piano di 7b) — costo: un task di rimozione più grande.
8. Ruling: conversione end-to-end in parallelo alla rimozione, prove solo quando il Task 5 non compila — file disgiunti, e due compilazioni insieme sono il limite — costo: il grep dei residui si rifà dopo il merge dei due.
9. Ruling: prove su debian-12 e alpine-3.22 in sequenza in ogni task — in 7b due prove insieme hanno esaurito la memoria e il giro è andato perso — costo: tempo di prova doppio.
10. Ruling: la 16s convertita nel Task 6 e provata solo se `uname -r` combacia con una cartella di `/usr/lib/modules`, altrimenti segnata non provata nel JOURNAL, con le stesse rotte nel caso 10 della f4i — il 2026-12-12 la macchina gira sul 7.3.5 con i moduli del 7.3.8 e `nft_redir` non si carica (spec §26.3, Ruling 17) — costo: la conversione della 16s può restare non provata fino al riavvio.
11. Ruling: dipendenze delle sezioni cercate nel Task 1 e dichiarate nel Task 6 in `deps` di `e2e_select`, con più valori dove servono — in 7a e 7b le dipendenze non dichiarate sono emerse solo nei giri ridotti — costo: una ricerca in più nella ricognizione.
12. Ruling: filtro dell'OpenAPI della f4a nel Task 6, non nel Task 7 — la f4a diventa rossa appena le rotte di 8a esistono, e il Task 6 la fa girare (Ruling 18 della spec) — costo: una sezione di un pezzo chiuso toccata.
13. Ruling: test `library_text_never_leaks` nei Task 3 (render, corpo della rotazione) e 4 (corpo del firmware interrotto), `secrets_never_leak` nei Task 2 e 3 — lezione della prova SMTP di 7a e del caso 11 della f4h — costo: un errore finto per task.
14. Ruling: cattura del log nei test con un aiuto comune (`OnceLock`) del Task 1 — il backlog di 7b segnala che `set_global_default` con `expect` va in panico con `cargo test` — costo: un aiuto in `tests/it/common/`.
15. Ruling: nessuna demo da convertire — la spec §5 verifica che `demo-provision.sh` e `run-demo.sh` non usano rotte di 8a (la demo semina con `mongosh`) — costo: se la ricognizione trova una chiamata, la conversione va nel Task 6.
16. Ruling: il test di `RenderBusy` dalla v1 dipende da come i test di oggi lo provocano (Task 1, Step 4); se non si può provocare, la mappatura resta provata dai test unitari del Task 1 e lo si annota — un render occupato è difficile da ottenere in un test d'integrazione senza un aggancio nuovo nel servizio — costo: il 503 dell'anteprima provato solo a livello di mappatura.
