# Migrazione della configurazione del tenant, parte b (Fase 4, pezzo 7b) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** audio, IVR, ring group, paging, parcheggio, conferenze, caselle vocali (con la casella dell'interno), registrazioni (con le loro impostazioni) e code nella v1 (64 rotte, OpenAPI, permessi con test 200/401/403, audit con l'attore della credenziale); 60 rotte della REST di oggi tolte con i loro moduli, 6 rotte aperte dal browser del pannello passate a `panel_files.rs`; test Rust, sezioni end-to-end e demo convertiti alla v1. Prova end-to-end `f4h`. Dopo il pezzo la REST di configurazione del tenant non esiste più.

**Architecture:**
- **v1** (`crates/yggdrasil-server/src/api_v1/`): nove moduli nuovi (`sounds.rs`, `ivrs.rs`, `ring_groups.rs`, `paging.rs`, `parking.rs`, `conferences.rs`, `voicemail.rs`, `recordings.rs`, `queues.rs`), ciascuno con `ROUTES: &[V1Route]`, `#[derive(OpenApi)] struct Doc`, `PermissionDeclaration` con `inventory::submit!` e tipi di risposta v1 propri; `all_routes()` e `openapi()` li uniscono (Task 1). Elenchi in memoria con `page::paginate`, salvo le registrazioni (cursore nel dominio).
- **Servizi**: funzioni `patch` nuove accanto a quelle di oggi; `voicemail::{patch_box, locate}`; `recordings::search` con `recording::search_after` nel dominio; `config_audit::ConfigAction` con le 36 azioni nuove.
- **File**: corpo grezzo con `Content-Type` nella v1; modulo comune per le risposte audio (`Range`) usato dalla v1 e da `panel_files.rs`.
- **Rimozione**: `sounds.rs`, `ivrs.rs`, `ring_groups.rs`, `paging.rs`, `parking.rs`, `conferences.rs`, `queues.rs`, `voicemail/rest.rs`, `recordings/rest.rs` spariscono; le sei rotte del pannello vanno in `panel_files.rs`; pannello e TUI non cambiano.

**Tech Stack:** Rust (axum 0.8, tokio, utoipa 5, serde), bash per le prove end-to-end, SIPp già nelle immagini di prova. Nessun pacchetto nuovo nel `Cargo.lock`.

**Spec:** `docs/superpowers/specs/2026-12-12-phase4-tenant-config-b-design.md` (autorità; i § citati sono suoi). Modello: `docs/superpowers/plans/2026-12-10-phase4-tenant-config-a.md` e il suo registro archiviato `.superpowers/archive/sdd-2026-12-10-phase4-tenant-config-a/progress.md` (Ruling P1-P17 e lezioni della review finale). Nessuna ADR nuova.

## Global Constraints

- **Git**
  - Il branch parte da `develop`, che contiene il merge del pezzo 7a (`1397838`, `git log develop --oneline | grep -i "tenant-config-a"`), e dai commit di spec e piano.
  - Worktree `.claude/worktrees/phase4-tenant-config-b`, branch `feat/phase4-tenant-config-b`. Ogni worktree, anche quelli dei task paralleli, ha il proprio `target/`: mai un `CARGO_TARGET_DIR` condiviso. `target/site` è una copia vera (`cp -a`).
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - Nessun push. A fine branch, merge locale in `develop`. Non toccare i file non tracciati del checkout principale: `uas.out`, `uas.pid`, `.superpowers/`, `.claude/`.
- **Lingua:** testi, commenti, commit e documenti in italiano con gli accenti corretti. Identificatori Rust in inglese. Percorsi, `code` degli errori, azioni d'audit e valori dei campi esattamente come nei Valori e nella spec.
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali, configurazione e script.
- **Qualità:**
  - Nessun `unwrap`, `expect`, `panic!` o `todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e con `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, puliti, in due chiamate separate. I task che toccano script chiudono anche con `shellcheck` sugli script toccati.
  - Nessun messaggio d'errore della v1 riporta il testo di una libreria (decodifica audio, multipart, ARI, AstDB, MongoDB): testo italiano nostro, dettaglio nel log (spec §6, Ruling 14).
- **Test**
  - **Solo** con `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p <crate> <filtro>`: il comando intero va scritto ogni volta. I test d'integrazione del server sono moduli di `crates/yggdrasil-server/tests/it/`. `--all` una volta sola, nel Task 9.
  - Mai test in background, mai due giri di test insieme fra agenti o fra worktree: il pool MongoDB è condiviso.
  - Se sccache dà «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f`: fermare per PID.
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
  - «Una notifica di reload» si conta con il contatore dei reload di `tests/it/common/` (Ruling P1 di 7a), mai con `reload_notified` (un `Notify` non accumula).
- **UI:** pannello e TUI non cambiano (spec §22). Un diff in `crates/yggdrasil-ui`, `crates/yggdrasil-tui`, `crates/yggdrasil-server/src/ui_*.rs` o `src/tui_channel/` è un errore. Le sei rotte del pannello (spec §16) cambiano file, non percorso né comportamento.
- **Invarianti:**
  - Ogni rotta v1 nuova ha guardia `v1_permission`, `PermissionDeclaration` con il percorso v1, `#[utoipa::path]` con 401, 403 e 429, ed è in `ROUTES` del suo modulo.
  - Un `PATCH` valida tutti i campi prima della prima scrittura e fa al più una `regenerate_and_reload`; un campo assente non cambia, `null` toglie; `{}` è 422.
  - Corpi di primo livello con `deny_unknown_fields`; tipi del dominio annidati tolleranti (nota del §16 della spec di 7a).
  - PIN di sale e caselle mai in risposte, audit, log o `Debug`; numeri e nomi esterni solo con `PersonalData: Lettura`, mai nell'audit.
  - Audio dei messaggi vocali solo con `Voicemail: Elenco` **e** `PersonalData: Lettura`; ogni lettura d'audio di messaggi e registrazioni scrive la voce d'audit del servizio con `V1Caller::audit_name()`.
  - Risposte con tipi v1 propri, mai tipi d'archivio (`_id`, `created_at`, PIN).
  - Le funzioni di servizio usate da pannello e TUI non cambiano firma né comportamento.
- **Compatibilità:**
  - Cambiano di proposito: i 9 file di test del §24 della spec; le sezioni end-to-end del §25 (comprese f4a e f4g per i filtri dell'OpenAPI); `packaging/dev/demo-provision.sh`; `api_v1_config_inventory.rs` (percorsi di 7b da riservati a presenti) e `api_v1_settings.rs` (asserzione su `/api/v1/settings/recordings` rovesciata).
  - Ogni altro test esistente modificato è un errore, in particolare `ui_*`, `tui_channel`, `presence_service`, `events_*`, `api_v1_calls`, `api_v1_call_commands`, `api_v1_presence`, `api_v1_contacts`, `api_v1_extensions`, `api_v1_trunks`, `api_v1_call_routes`, `api_v1_classes_schedules`.
- **End-to-end:** sezione nuova `f4h` di `packaging/test/in-container-test.sh`, su debian-12 e alpine-3.22. Nessun pacchetto nuovo nelle immagini di prova. Tutte le sezioni convertite restano verdi.
- **Valori**

  | Voce | Valore |
  |---|---|
  | moduli v1 | `api_v1/sounds.rs` (7), `ivrs.rs` (5), `ring_groups.rs` (5), `paging.rs` (5), `parking.rs` (6), `conferences.rs` (12), `voicemail.rs` (7), `recordings.rs` (7), `queues.rs` (10); totale 64 |
  | rotte del pannello | `GET`/`PUT /{tenant}/sounds/{name}/file`, `GET /{tenant}/recordings/{id}/audio` e `…/download`, `GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio` e `…/download`, in `panel_files.rs` con `PanelRoute` |
  | permessi | tabelle §7-§15 della spec; audio dei messaggi anche `PersonalData: Lettura` (403 `forbidden`) |
  | elenchi | `limit` 1-200 (predefinito 50); audio, IVR, ring group, paging, parcheggio per `name`; conferenze e code per `number`; caselle per `extension`; messaggi dal più recente (`received_at`, `id`); registrazioni dal più recente con cursore nel dominio (`started_at` in ms e `_id`) |
  | filtri | audio `q`, `origin`; IVR, parcheggio, conferenze `q`; ring group, paging `q`, `member`; code `q`, `member`; caselle `enabled`; messaggi `folder`; registrazioni `from`, `to` (RFC 3339), `number`, `extension`, `origin`; valore non valido 422 sul campo |
  | stati | `POST` 201, `PATCH`/`PUT` 200 con la risorsa, `DELETE` 204, comandi 204, `PUT /api/v1/sounds/{name}/file` 200, file oltre il limite 413 `validation` su `file`, `Range` fuori 416 |
  | date | RFC 3339 UTC: `updated_at`, `started_at`, `ended_at`, `received_at` |
  | audit | azioni del §19.2 della spec (36 varianti nuove di `ConfigAction`); servizi: `voicemail.download`, `recording.download`, `recording.delete` con `audit_name()` |
  | test nuovi | `api_v1_sounds_apps.rs` (Task 2), `api_v1_parking_conferences.rs` (Task 3), `api_v1_voicemail_recordings.rs` (Task 4), `api_v1_queues.rs` (Task 5), `api_v1_call_apps_inventory.rs` (Task 6) |
  | e2e | sezione `f4h`, `[f4h]=16c` in `e2e_select`, dopo la `f4g` e prima della 17; interni 182 e 184; porte 5125-5128; ring group 731, IVR 732, paging 733, lotto 735 (slot 736-737), coda 831, sala 862; applicazioni `f4h-app` e `f4h-lettore`; nomi con prefisso `f4h`; DID scelto nel Task 1 |

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (ricognizione e contratti) da solo, per primo. Gli altri partono solo con il resoconto scritto e i contratti committati nel branch.
- Dopo il Task 1, **in parallelo** in worktree separati (al più due che compilano insieme, giri di test in fila con il `flock`):
  - **Task 2**: audio, IVR, ring group, paging (22 rotte);
  - **Task 3**: parcheggio e conferenze (18);
  - **Task 4**: caselle vocali e registrazioni (14);
  - **Task 5**: code (10).

  Ondate proposte: worktree A Task 2 poi Task 4; worktree B Task 3 poi Task 5 (≈36 e ≈28 rotte). Ogni task si unisce al branch appena verde. Nessun file comune fra i Task 2-5 dopo i contratti del Task 1; conflitti attesi zero.
- **Task 6** (rotte vecchie tolte, rotte del pannello spostate, test Rust convertiti) e **Task 7** (sezioni end-to-end e demo) dopo i Task 2-5, **in parallelo** fra loro: file diversi. Il Task 7 lancia le prove solo quando il Task 6 non compila.
- **Task 8** (prova `f4h`) dopo i Task 6 e 7. **Task 9** (suite completa, prove complete, documenti, merge) alla fine, da solo.

## Review Focus

1. **`PATCH` che scrive a metà o cambia l'assente**: coda con `display_name` nuovo e `on_timeout` verso una destinazione inesistente; IVR con `greeting` nuovo e un tasto verso un ring group inesistente; lotto con meno slot e slot occupati; casella con `pin` nuovo e `max_seconds` fuori dai limiti. Atteso: 422 (o 409 `in_use` per gli slot), risorsa invariata, nessuna notifica di reload. Test `patch_validates_before_writing`, `patch_absent_keeps_null_clears`, `patch_one_reload` nei Task 2-5.
2. **Privacy**: messaggio vocale ascoltato da un'applicazione senza `PersonalData`; numero del chiamante in un messaggio, in una registrazione, in una vista dal vivo o nell'audit; PIN di sala o di casella nel `Debug` o nell'audit. Atteso: 403, numeri censurati, mai un segreto. Test `personal_data_gate`, `secrets_never_leak` nei Task 3 e 4; casi 7 e 11 della `f4h`.
3. **Rotte del pannello**: un link di ascolto o di download o il caricamento dell'audio che smette di funzionare, una rotta del pannello che accetta un Bearer, un test `ui_*` cambiato. Atteso: `panel_routes_stay` verde, `ui_recordings` e `ui_voicemail` invariati e verdi. Task 6.
4. **Conversioni che controllano meno**: un `PUT` di oggi che accendeva le opzioni della casella o azzerava un campo convertito in un `PATCH` senza quel campo; l'elenco delle registrazioni letto con `recordings`/`has_more`; un `DELETE` della coda che controllava 200. Atteso: stesso numero di `check` per sezione e di asserzioni per file rispetto alla linea di base del Task 1. Task 6 e 7.
5. **Confronti esatti dell'OpenAPI**: la f4g che vede `/api/v1/extensions/{number}/voicemail` e `/api/v1/settings/recordings` sotto i prefissi di 7a; la f4a senza i prefissi di 7b. Atteso: verdi tutte e due. Task 7.
6. **Errori con testo di libreria**: file audio rotto, multipart, ARI giù, AstDB giù. Atteso: testo nostro, dettaglio nel log. Test `library_text_never_leaks` nei Task 2, 3 e 5.

---

### Task 1: Ricognizione e contratti

**Files:**
- Create: `docs/progress/tasks/2026-12-12-ricognizione-config-7b.md`
- Modify: i tipi di dominio di `yggdrasil-telephony` usati nei corpi e nelle risposte di 7b (`ring_group.rs`, `page_group.rs`, `parking.rs`, `conference.rs`, `queue.rs`, `sound.rs`, `extension.rs`, `voicemail.rs`, `recording.rs` e quanto la ricognizione trova), con `#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]`; `crates/yggdrasil-server/src/voicemail/spool.rs` (`Folder`, `Greetings`: derive diretta)
- Modify: `crates/yggdrasil-server/src/api_v1/mod.rs` (nove moduli, `all_routes()`, unione dei `Doc`), `api_v1/extract.rs` (`BODY_FIELDS` e `QUERY_FIELDS` con tutti i campi dei corpi e dei filtri del §7-§15), `services/config_audit.rs` (36 varianti), `crates/yggdrasil-server/tests/it/main.rs` e `tests/it/common/` (fixture se serve)
- Create: `crates/yggdrasil-server/src/api_v1/{sounds,ivrs,ring_groups,paging,parking,conferences,voicemail,recordings,queues}.rs` (vuoti: `ROUTES = &[]`, `Doc` senza percorsi); `crates/yggdrasil-server/src/audio_file.rs` (o nome scelto nel task: modulo comune delle risposte audio con `Range`, spostato da `recordings/rest.rs` senza cambiarne il comportamento); `tests/it/api_v1_{sounds_apps,parking_conferences,voicemail_recordings,queues}.rs` vuoti e registrati

**Interfaces:**
- Produces (`api_v1`): `all_routes()` e `openapi()` con i nove moduli.
- Produces (`services::config_audit`): le varianti del §19.2 della spec con `as_str()`; `action_names` aggiornato con le stringhe scritte a mano dalla tabella (mai rilette da `as_str`).
- Produces (modulo comune audio): `parse_range(value: Option<&HeaderValue>, len: u64) -> ByteRange` e una risposta audio (`audio/wav`, `Accept-Ranges`, `Cache-Control: no-store`, `Content-Disposition` facoltativa, 206/416) usate da `recordings/rest.rs` oggi, dalla v1 (Task 4) e da `panel_files.rs` (Task 6).
- Produces (`extract.rs`): campi `name`, `description`, `phone_code`, `file`, `origin`, `number`, `greeting`, `options`, `timeout_s`, `timeout_repeats`, `no_input`, `invalid_sound`, `invalid_attempts`, `invalid`, `direct_dial`, `external_class`, `strategy`, `members`, `ring_s`, `no_answer`, `cid_prefix`, `confirm_external`, `mode`, `skip_busy`, `auto_answer`, `max_seconds`, `allowed_classes`, `first_slot`, `slot_count`, `on_timeout`, `fallback`, `music_class`, `announce_slot`, `user_pin`, `admin_pin`, `max_members`, `wait_for_admin`, `end_on_admin_leave`, `muted_on_join`, `announce_count`, `join_leave_sound`, `trunk_reachable`, `record`, `record_announce_sound`, `enabled`, `pin`, `email`, `attach`, `delete_after_email`, `language`, `max_messages`, `skip_pin_on_own_phone`, `on_no_answer`, `on_busy`, `on_unavailable`, `ring_seconds`, `folder`, `retention_days`, `announce_sound`, `display_name`, `moh`, `join_sound`, `announce_every_s`, `announce_position`, `announce_holdtime`, `periodic_sound`, `max_wait_s`, `max_len`, `on_full`, `on_no_agents`, `agent_ring_s`, `retry_s`, `wrapup_s`, `dynamic_agents`, `member`, `extension`, `from`, `to` (quelli già presenti non si ripetono).
- Produces: il resoconto (Step 1-5).

- [ ] **Step 1: Ricognizione dei test Rust.** Per ognuno dei 9 file del §24 della spec: ogni test che chiama una rotta di 7b, la rotta, la sostituta (v1 o rotta del pannello) e il numero di asserzioni (`grep -c 'assert'`) come linea di base; gli URI costruiti con `format!`; i test che elencano `PermissionDeclaration`; quelli che provano ascolto e download (restano sulle rotte del pannello). Cercare anche altri file che montano i router di 7b (atteso: nessuno oltre ai 7 del §24).
- [ ] **Step 2: Ricognizione end-to-end e demo.** Per ogni sezione del §25.1 della spec: chiamate (non righe), funzioni d'aiuto dell'intestazione che usano percorsi di 7b, conversione secondo il §25.1, numero di `check` della sezione come linea di base; i falsi positivi (pagine `/admin/…`) esclusi con il motivo. I filtri dell'OpenAPI di f4a e f4g da cambiare, con le righe. Per `demo-provision.sh`: le 9 chiamate e la loro forma v1. Un conteggio diverso da quello della spec si annota con il motivo.
- [ ] **Step 3: Dipendenze delle sezioni.** Per ogni sezione del §25.1: le risorse di 7b che usa e che non crea (code, audio, ring group, conferenze, caselle); la sezione che le crea; se manca in `deps` di `e2e_select`, la dipendenza da dichiarare nel Task 7.
- [ ] **Step 4: Valori della f4h e comportamenti da fissare.** Con grep sull'intero script: interni 182 e 184, porte 5125-5128, numeri 731-737, 831, 862 e nomi `f4h*` liberi; scegliere un DID libero per `f4hin`. Se un valore è occupato, cambiarlo qui, nei Valori del piano e nel §26 della spec con una nota datata. Fissare dal codice: ordine di ogni elenco di oggi (spec §6), risposta di `room_command(lock)` su una sala vuota (caso 6 della f4h), messaggi d'errore di oggi che riportano testo di librerie (decodifica audio, ARI, AstDB) da sostituire nella v1.
- [ ] **Step 5: Test dei contratti.** `config_audit::tests::action_names` con le 36 stringhe nuove scritte a mano; test unitari del modulo comune audio spostati con il codice (`parse_range`: intero, intervallo, suffisso, fuori file 416, più intervalli = intero); `api_v1_inventory::all_routes_contains_v1_routes` invariato.
- [ ] **Step 6: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server config_audit`. Atteso: FAIL sulle varianti mancanti.
- [ ] **Step 7: Implementare** contratti, moduli vuoti, campi di `extract.rs`, derive (nessuno schema nuovo pubblicato finché un `Doc` non lo usa), modulo comune audio usato da `recordings/rest.rs` (stesso comportamento), file di test vuoti registrati.
- [ ] **Step 8: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_ recordings_api ui_recordings` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony ring_group page_group parking conference queue sound`. Atteso: PASS, nessun test esistente cambiato.
- [ ] **Step 9: Resoconto.** Scrivere `docs/progress/tasks/2026-12-12-ricognizione-config-7b.md`: tabelle degli Step 1-3 con le linee di base, valori e comportamenti dello Step 4, scostamenti dalla spec.
- [ ] **Step 10: fmt e clippy puliti**
- [ ] **Step 11: Commit.** `feat: contratti della migrazione delle applicazioni di chiamata nella v1 e ricognizione`

### Task 2: Audio, IVR, ring group e paging nella v1 (parallelo ai Task 3, 4 e 5)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/{sounds,ivrs,ring_groups,paging}.rs` (`…Patch`, `patch`), `crates/yggdrasil-server/src/api_v1/{sounds,ivrs,ring_groups,paging}.rs`
- Test: `crates/yggdrasil-server/tests/it/api_v1_sounds_apps.rs` (creato vuoto dal Task 1)

**Interfaces:**
- Consumes: Task 1 (contratti, campi, `ConfigAction`, derive); `services::{sounds, ivrs, ring_groups, paging}`; `api_v1::users::double_option`.
- Produces (servizi): `sounds::patch(state, ctx, name, SoundPatch { description: Option<Option<String>>, phone_code: Option<Option<String>> }) -> Result<SoundInfo, ServiceError>`; `ivrs::patch(state, ctx, name, IvrPatch) -> Result<IvrInfo, ServiceError>`; `ring_groups::patch(…) -> Result<RingGroupInfo, ServiceError>`; `paging::patch(…) -> Result<PageGroup, ServiceError>` (la v1 ne fa `PageGroupView`). Ogni `patch` legge, unisce, valida con il dominio, scrive e rigenera una volta.
- Produces (v1): le 22 rotte dei §7-§10 della spec; schemi `SoundView`, `IvrView`, `RingGroupView`, `PageGroupView` e i corpi (`deny_unknown_fields`); `PUT /api/v1/sounds/{name}/file` con corpo grezzo e `DefaultBodyLimit` sul limite dell'audio.

- [ ] **Step 1: Test** in `api_v1_sounds_apps.rs` (fixture v1 di `tests/it/common/`, sessione dell'amministratore, applicazione con la scrittura dei quattro moduli e una con `Elenco`):
  - permessi: `permissions_matrix` sulle 22 rotte (200/201/204 con la sessione e con l'applicazione giusta, 401 senza credenziale, 403 con `Elenco` sulle scritture, 403 senza modulo sugli elenchi);
  - audio: `create_pending_then_upload` (`POST` JSON 201 in attesa, `PUT …/file` WAV 200 con `duration_ms` > 0, `GET …/file` `audio/wav`), `upload_wrong_type_422`, `upload_too_large_413` (dal `Content-Length` e da un corpo che supera senza dichiararlo), `upload_broken_file_422_no_library_text`, `file_of_pending_404`, `sound_in_use_409`, `updated_at_rfc3339`;
  - IVR, ring group, paging: `create_and_list_order` (per `name`, `limit=1` con cursore), `filters` (`q`, `member`, valore non valido 422), `duplicate_number_409`, `missing_destination_422`, `delete_204_and_in_use_409`, `page_group_has_no_id` (nessun `_id` nella risposta);
  - comuni: `patch_absent_keeps_null_clears` (per ciascuna famiglia: `number: null` toglie, campi assenti restano), `patch_validates_before_writing` (IVR con `greeting` nuovo e un tasto verso un ring group inesistente → 422, IVR invariato, nessuna notifica), `patch_one_reload`, `unknown_field_and_empty_patch_422` (senza asserire `field`, Ruling P16 di 7a), `other_tenant_not_found` (beta), `audit_entries_with_actor` (`sound.create`, `sound.upload`, `ivr.update`, `ring_group.delete`, `page_group.create` con `user_id` e `applicazione:<id>`), `openapi_lists_routes_and_schemas`.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_sounds_apps::`. Atteso: FAIL.
- [ ] **Step 3: Implementare** le quattro `patch` e gli handler secondo §7-§10.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: call_apps_api ui_call_apps`. Atteso: PASS, test esistenti invariati.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat: audio, IVR, ring group e paging nella v1`

### Task 3: Parcheggio e conferenze nella v1 (parallelo ai Task 2, 4 e 5)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/{parking,conferences}.rs` (`ParkingLotPatch`, `RoomPatch`, `patch`), `crates/yggdrasil-server/src/api_v1/{parking,conferences}.rs`
- Test: `crates/yggdrasil-server/tests/it/api_v1_parking_conferences.rs`

**Interfaces:**
- Consumes: Task 1; `services::{parking, conferences}` (viste dal vivo, comandi, regole dei PIN).
- Produces: `parking::patch(state, ctx, name, ParkingLotPatch) -> Result<ParkingLot, ServiceError>` (slot occupati tolti: `InUse` come `update`); `conferences::patch(state, ctx, number, RoomPatch) -> Result<ConferenceRoomView, ServiceError>` (`user_pin`, `admin_pin`: `Option<Option<String>>`); 18 rotte dei §11-§12; schemi `ParkingLotView`, `ParkingLive`, `ConferenceRoomView`, `ConferenceLive`.

- [ ] **Step 1: Test** in `api_v1_parking_conferences.rs`: `permissions_matrix` (18 rotte); parcheggio: `create_list_detail` (nessun `_id`), `patch_absent_keeps_null_clears`, `patch_busy_slots_409` (slot occupati simulati come nei test di oggi), `live_masks_without_personal_data`, `delete_204`; conferenze: `create_with_pins_never_returned`, `patch_pin_set_clear_keep` (stringa, `null`, assente), `pin_rules_422` (PIN non numerico su `user_pin`, sala raggiungibile dai trunk senza PIN su `trunk_reachable`), `commands_204` (con l'applicazione ARI finta dei test di oggi), `commands_without_ari_503`, `command_unknown_channel_404`, `live_masks_without_personal_data`; comuni: `patch_validates_before_writing` (sala con `name` nuovo e `max_members` fuori dai limiti → 422, invariata, nessuna notifica), `patch_one_reload`, `commands_no_reload`, `unknown_field_and_empty_patch_422`, `other_tenant_not_found`, `secrets_never_leak` (PIN assenti da risposte, audit, `Debug` dei corpi), `library_text_never_leaks` (errore ARI finto: testo nostro), `audit_entries_with_actor` (`parking_lot.update`, `conference_room.create`, `conference_room.mute` con soggetto `<sala> ← <canale>`), `openapi_lists_routes_and_schemas`.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_parking_conferences::`. Atteso: FAIL.
- [ ] **Step 3: Implementare** le due `patch` e gli handler secondo §11-§12.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: call_services_api conferences_api call_services_conference ui_call_apps`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat: parcheggio e conferenze nella v1`

### Task 4: Caselle vocali e registrazioni nella v1 (parallelo ai Task 2, 3 e 5)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/voicemail.rs` (`BoxPatch`, `patch_box`, `locate`), `crates/yggdrasil-server/src/services/recordings.rs` (`search`, `RecordingsSettingsPatch` o equivalente), `crates/yggdrasil-telephony/src/recording.rs` (`search_after`), `crates/yggdrasil-server/src/api_v1/{voicemail,recordings}.rs`
- Test: `crates/yggdrasil-server/tests/it/api_v1_voicemail_recordings.rs`

**Interfaces:**
- Consumes: Task 1 (modulo comune audio, derive); `services::{voicemail, recordings}`; `services::page::{PageRequest, Page}` e il modello di `services::cdr::search` (chiave `started_at` e `_id`).
- Produces: `voicemail::patch_box(state, ctx, number, BoxPatch) -> Result<BoxStatus, ServiceError>`; `voicemail::locate(state, ctx, number, id) -> Result<MessageRef, ServiceError>` (`NotFound` se l'`id` non c'è); `recordings::search(state, ctx, filter, PageRequest, numbers_visible) -> Result<Page<RecordingView>, ServiceError>`; `recording::search_after(db, filter, after: Option<(i64, String)>, limit) -> (Vec<RecordingMeta>, bool)`; 14 rotte dei §13-§14; schemi `VoicemailBoxView` (v1), `BoxSummary`, `VoicemailMessage`, `RecordingView` (v1), `RecordingsSettings` (v1).

- [ ] **Step 1: Test** in `api_v1_voicemail_recordings.rs` (spool finto come in `voicemail_api.rs`, metadati di registrazioni come in `recordings_api.rs`):
  - permessi: `permissions_matrix` (14 rotte: casella dell'interno con `Extensions`, caselle e messaggi con `Voicemail`, registrazioni con `CallRecordings`);
  - casella: `box_patch_absent_keeps` (le opzioni assenti restano, diversamente dal `PUT` di oggi), `box_pin_set_clear` (`pin_set`), `box_validates_before_writing` (`pin` nuovo e `max_seconds` fuori → 422, casella invariata), `box_unknown_extension_404`;
  - messaggi: `messages_order_and_cursor` (dal più recente, `limit=1`), `messages_mask_without_personal_data`, `message_by_id_after_renumbering` (un messaggio cancellato rinumera gli altri, l'`id` resta valido), `message_audio_needs_personal_data` (403 senza, 200 con, voce `voicemail.download` con `applicazione:<id>`), `message_move_and_delete` (`PATCH {"folder": "old"}` 200 col messaggio riletto, `DELETE` 204, `id` assente 404), `message_row_changed_409`;
  - registrazioni: `search_cursor_walks_all` (più pagine senza ripetere né saltare, anche con `started_at` uguali), `search_filters_rfc3339` (`from`/`to` RFC 3339, `origin` non valido 422), `search_masks_without_personal_data`, `recording_audio_range` (200 intero, 206 con `Range`, 416 fuori, `Content-Disposition`, voce `recording.download`), `recording_file_missing_404`, `recording_delete_204_with_audit`;
  - impostazioni: `recordings_settings_get_has_used_bytes`, `recordings_settings_patch` (`announce_sound: null` = bip, cambio d'audio → una notifica, solo `retention_days` → nessuna), `retention_preview` (nessuna scrittura), `openapi_settings_recordings_present`;
  - comuni: `unknown_field_and_empty_patch_422`, `other_tenant_not_found`, `secrets_never_leak` (PIN della casella e numeri del chiamante assenti da audit e log), `audit_entries_with_actor` (`voicemail_box.update`, `voicemail.message_delete`, `settings.recordings`), `openapi_lists_routes_and_schemas`.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_voicemail_recordings::`. Atteso: FAIL.
- [ ] **Step 3: Implementare** servizi, ricerca nel dominio e handler secondo §13-§14 (l'audio delle registrazioni con il modulo comune del Task 1).
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: voicemail_api recordings_api ui_voicemail ui_recordings voicemail_spool` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony recording`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat: caselle vocali e registrazioni nella v1`

### Task 5: Code nella v1 (parallelo ai Task 2, 3 e 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/queues.rs` (`QueuePatch`, `patch`), `crates/yggdrasil-server/src/api_v1/queues.rs`
- Test: `crates/yggdrasil-server/tests/it/api_v1_queues.rs`

**Interfaces:**
- Consumes: Task 1; `services::{queues, queue_agents}` (`update_queue_settings`, `queue_references`, `live`, comandi d'operatore).
- Produces: `queues::patch(state, ctx, number, QueuePatch) -> Result<QueueSettings, ServiceError>` (unione con la coda salvata, poi `update_queue_settings`: controlli del dominio e uscita degli operatori tolti nella stessa richiesta, una rigenerazione); 10 rotte del §15; schemi `QueueView` (numero più i campi di `QueueSettings`), `QueueLive`.

- [ ] **Step 1: Test** in `api_v1_queues.rs`: `permissions_matrix` (10 rotte; dettaglio con `Queues: Lettura`, elenco e `…/live` con `Elenco`); `create_with_members_list` (201, `members` lista JSON); `list_has_full_settings` (elenco e dettaglio con tutti i campi); `filters` (`q`, `member` su `members` e `dynamic_agents`); `patch_absent_keeps_null_clears` (`max_wait_s: null` toglie, `record` assente resta); `patch_validates_before_writing` (`display_name` nuovo e `on_timeout` verso una destinazione inesistente → 422, coda invariata, nessuna notifica); `patch_one_reload` (membri, musica e uscite insieme); `patch_removed_member_leaves_queue` (come `update_queue_settings`); `delete_204_and_in_use_409` (coda in una rotta in entrata o in un IVR creati col dominio, Ruling P10 di 7a); `agent_commands_204` (finto AstDB dei test di oggi; `…/live` mostra lo stato), `agent_not_member_422`, `agent_astdb_down_503` (testo nostro); `commands_no_reload`; `unknown_field_and_empty_patch_422`; `other_tenant_not_found`; `library_text_never_leaks`; `audit_entries_with_actor` (`queue.create`, `queue.update`, `queue.agent_pause` con soggetto `<coda> ← <interno>`); `openapi_lists_routes_and_schemas`.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_queues::`. Atteso: FAIL.
- [ ] **Step 3: Implementare** `patch` e gli handler secondo §15.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: queues ui_extensions_queues presence_service`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat: code nella v1`

### Task 6: Rotte vecchie tolte, rotte del pannello spostate, test Rust convertiti (dopo i Task 2-5, parallelo al Task 7)

**Files:**
- Delete: `crates/yggdrasil-server/src/{sounds,ivrs,ring_groups,paging,parking,conferences,queues}.rs`, `crates/yggdrasil-server/src/voicemail/rest.rs`, `crates/yggdrasil-server/src/recordings/rest.rs`
- Modify: `crates/yggdrasil-server/src/panel_files.rs` (le sei rotte del §16 con `PermissionDeclaration` e `PanelRoute`), `crates/yggdrasil-server/src/lib.rs`, `crates/yggdrasil-server/src/app.rs` (i `merge`), `voicemail/mod.rs` e `recordings/mod.rs` (dichiarazioni), commenti che citano i moduli tolti (per esempio la nota su `NumberPath` di `queues.rs`, Ruling P14 di 7a)
- Modify: i 9 file di `crates/yggdrasil-server/tests/it/` del §24 della spec
- Test: `crates/yggdrasil-server/tests/it/api_v1_call_apps_inventory.rs` (registrato in `main.rs`)

**Interfaces:**
- Consumes: le rotte v1 dei Task 2-5; il modulo comune audio del Task 1; le linee di base dello Step 1 del Task 1.
- Produces: `old_call_apps_routes_gone` (60 rotte con valori concreti contro `app_router` con la sessione dell'amministratore: mai 2xx, mai JSON); `panel_routes_stay` (le 6 del §16: risposta di oggi con la sessione, 401 con un Bearer valido, `PanelRoute` dichiarata); `no_old_tenant_config_declarations` (nessuna `PermissionDeclaration` `/{tenant}/…` delle famiglie di 7a e 7b salvo le 6 rotte del pannello).

- [ ] **Step 1: Test.** Scrivere `api_v1_call_apps_inventory.rs` con i tre test dei Produces.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_call_apps_inventory::`. Atteso: FAIL (le rotte vecchie rispondono).
- [ ] **Step 3: Spostare** le sei rotte del pannello in `panel_files.rs` (stessi percorsi, permessi, multipart, `Range`, audit con l'utente, 403 senza `PersonalData`), poi **togliere** i nove moduli, le dichiarazioni e i `merge`. Il compilatore elenca i test da convertire.
- [ ] **Step 4: Convertire i test** secondo il resoconto del Task 1 e il §25.1 della spec (regole di conversione valide anche per Rust): router v1 al posto dei router di 7b, ascolto e download sul router del pannello, corpi JSON, stati della v1, `items` negli elenchi, messaggi per `id`, dichiarazioni attese con i percorsi v1. `api_v1_config_inventory.rs`: i due percorsi di 7b da riservati a presenti; `api_v1_settings.rs`: l'asserzione su `/api/v1/settings/recordings` rovesciata. Nessuna asserzione tolta: il numero di `assert` per file è almeno quello della linea di base, salvo i casi annotati.
- [ ] **Step 5: Eseguire e vedere passare.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_call_apps_inventory:: api_v1_config_inventory:: api_v1_settings:: call_apps_api:: call_services_api:: conferences_api:: queues:: recordings_api:: voicemail_api:: telephony_end_to_end:: api_v1_inventory:: app_router public_routes ui_routes_declared`. Atteso: PASS.
- [ ] **Step 6: Pannello e TUI invariati.** `git diff --stat develop -- crates/yggdrasil-ui crates/yggdrasil-tui 'crates/yggdrasil-server/src/ui_*' crates/yggdrasil-server/src/tui_channel` vuoto. Eseguire `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server ui_ tui_channel::` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-tui manage`. Atteso: PASS.
- [ ] **Step 7: Residui.** Grep sui sorgenti e sui test del server per `"/{tenant}/(sounds|ivrs|ring-groups|page-groups|parking-lots|conference-rooms|voicemail-boxes|recordings|queues|settings/recordings)"`, `/{tenant}/extensions/{number}/voicemail` e per `/acme/` con gli stessi segmenti: nessun risultato fuori da `api_v1_call_apps_inventory.rs`, dalle sei rotte del pannello e dai loro test (`ui_recordings`, `ui_voicemail`, `recordings_api`, `voicemail_api`).
- [ ] **Step 8: fmt e clippy puliti**
- [ ] **Step 9: Commit.** `refactor: tolte le rotte REST delle applicazioni di chiamata e delle code; rotte dei file nel pannello; test sulla v1`

### Task 7: Sezioni end-to-end e demo sulla v1 (dopo i Task 2-5, parallelo al Task 6)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (funzioni d'aiuto trovate dal Task 1, sezioni 16f, 16i, 16j, 16k, 16l, 16n, 16p, 16u, f4d, f4f; filtri dell'OpenAPI di f4a e f4g; `deps` di `e2e_select`), `packaging/dev/demo-provision.sh`

**Interfaces:**
- Consumes: le rotte v1 dei Task 2-5; il resoconto del Task 1 (conversioni, linee di base dei `check`, dipendenze).
- Produces: chiamate di 7b solo con `v1` (sessione); le rotte del pannello provate restano su `api` con il cookie; nella demo `seed_one_v1`/`seed_put_v1` (`PATCH`) e un aiuto per il file grezzo; `api`, `seed_one`, `seed_put` tolti dalla demo se non hanno più chiamate.

- [ ] **Step 1: Funzioni d'aiuto e dipendenze.** Convertire gli aiuti dell'intestazione elencati dal resoconto; dichiarare in `deps` le dipendenze trovate dallo Step 3 del Task 1.
- [ ] **Step 2: Convertire le sezioni 16f, 16i, 16j, 16k.** Ogni chiamata alla v1 con la sessione, con la diagnostica stampata **prima** del `check`; `PUT` che accendevano o azzeravano campi con i campi espliciti; code in JSON con `members` lista e `…/settings` nel `PATCH`; audio con `POST` JSON e `PUT …/file`; messaggi per `id`; elenchi con `?limit=200`; `DELETE` 204; 422 dove era 400; comandi 204.
- [ ] **Step 3: Convertire le sezioni 16l, 16n, 16p, 16u, f4d, f4f.** Stesse regole; registrazioni con `items`/`next_cursor` e date RFC 3339; `dry_run` → `GET …/retention-preview`; ascolto e download delle registrazioni restano sulle rotte del pannello.
- [ ] **Step 4: Filtri dell'OpenAPI.** f4a: prefissi di 7b aggiunti all'esclusione; f4g: dal confronto esatto escluse `/api/v1/extensions/{number}/voicemail` e `/api/v1/settings/recordings*`, così le 66 rotte di 7a restano confrontate esattamente.
- [ ] **Step 5: Demo.** Convertire le 9 chiamate; l'audio `benvenuto` con `POST` JSON e `PUT …/file`; togliere gli aiuti senza più chiamate.
- [ ] **Step 6: Controlli statici.** `bash -n` e `shellcheck` sui due script; grep dei residui con lo schema del Task 6 (Step 7) sugli script: nessuna riga salvo le rotte del pannello; numero di `check` per sezione uguale alla linea di base del Task 1, salvo i casi annotati.
- [ ] **Step 7: Prova debian.** In due giri, con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR` esportati (riferimento `memory/reference_install-test-env.md`): `E2E_SECTIONS=16f,16i,16j,16k,16l`, poi `E2E_SECTIONS=16n,16p,16u,f4a,f4d,f4f,f4g`. Atteso: tutte le verifiche OK. Una sezione rossa per una preparazione mancante è una dipendenza da dichiarare, non un giro da allargare.
- [ ] **Step 8: Prova alpine.** Gli stessi due giri, in parallelo alla debian, con i nomi dei container legati al PID. Atteso: OK (16i e 16l instabili sotto carico: rilanciate da sole prima di dichiararle rosse, come in 7a).
- [ ] **Step 9: Demo dal vivo.** Su una demo usa e getta con un nome diverso da `yggdrasil-demo*` e una porta libera: semina, seconda semina idempotente, stato controllato dalla v1; demo poi tolta. La demo dell'utente non si tocca.
- [ ] **Step 10: Commit.** `test: sezioni end-to-end e demo sulla v1 per le applicazioni di chiamata e le code`

### Task 8: Prova end-to-end f4h (dopo i Task 6 e 7)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f4h`; intestazione con l'elenco delle sezioni; `known` e `deps` di `e2e_select` con `[f4h]=16c`), `packaging/install-test.sh` solo se serve un'operazione nuova di `mongo_rec` (come in 7a)
- Create: scenari SIPp solo se nessuno di quelli esistenti basta (DTMF verso l'IVR: riusare quello della 16i se c'è)

**Interfaces:**
- Consumes: il prodotto completo; gli aiuti `v1`, `sipp_relay`, `check`, `reload_ok_since`, `ari_curl`, `json_get`; il trunk `prov` della 16c.
- Aiuti della sezione: `f4h_api` (token di `f4h-app` da un file d'intestazioni, come `f4g_api`), `f4h_show` (diagnostica con token, PIN e numeri oscurati), `f4h_err` (codice e campo dell'errore).

- [ ] **Step 1: Sezione f4h.** I casi 1-12 della spec §26, in quest'ordine, con la diagnostica stampata **prima** di ogni `check`; valori e comportamenti del resoconto del Task 1 (Step 4). Nessun segreto stampato: PIN e numeri del chiamante si confrontano con `grep -c`. La pulizia (caso 12) in ordine inverso alle dipendenze, ogni passo con il suo `check`.
- [ ] **Step 2: Prova debian.** `E2E_SECTIONS=f4h`, con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR` esportati. Atteso: tutte le verifiche OK.
- [ ] **Step 3: Prova alpine.** La stessa sezione, in parallelo alla debian. Atteso: OK.
- [ ] **Step 4: Sezioni vicine.** `E2E_SECTIONS=16i,16k,16l,f4f,f4g,f4h` su debian-12 e alpine-3.22 (code, audio, caselle, registrazioni, confronti dell'OpenAPI). Atteso: tutte le verifiche OK.
- [ ] **Step 5: Commit.** `test: prova end-to-end f4h delle applicazioni di chiamata e delle code nella v1`

### Task 9: Suite completa, prove complete, documenti, merge

**Files:**
- Modify: `README.md`, `packaging/README.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`, `docs/roadmap.md`
- Modify: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md` (pezzo 7: 7b chiuso; nessun altro cambio)

- [ ] **Step 1: Prova completa.** Debian-12 e alpine-3.22 senza `E2E_SECTIONS` (la 16s solo se la macchina gira sul kernel dei moduli installati, nota del JOURNAL di 7a). Atteso: tutte le sezioni OK, in particolare quelle convertite e la f4h.
- [ ] **Step 2: Suite completa.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh --all`. Atteso: tutto verde.
- [ ] **Step 3: Documenti.**
  - README: sezione API con le applicazioni di chiamata (percorsi, `PATCH`, file come corpo grezzo, comandi 204, registrazioni a cursore, messaggi per `id`, secondo permesso per l'audio dei messaggi), le rotte interne del pannello, l'elenco delle rotte vecchie tolte, la REST di configurazione chiusa.
  - packaging/README: sezione `f4h`, conversioni delle sezioni, demo.
  - JOURNAL: decisioni (Ruling della spec), scostamenti, esiti delle prove, backlog della Fase 11 (voci nuove di 7b più quelle di 7a ancora aperte).
  - STATE, con la prossima azione: spec e piano del pezzo 8 (piattaforma e provisioning).
  - roadmap: Fase 4, pezzo 7 chiuso.
  - scomposizione: nota datata nel pezzo 7 (7b chiuso).
- [ ] **Step 4: Commit e merge.** Commit `docs: migrazione della configurazione del tenant, parte b, nei documenti`; merge locale in `develop`; worktree e branch rimossi.

## Ruling del piano

1. Ruling: Task 1 di ricognizione e contratti da solo, con tutti i contratti comuni (campi di `extract.rs`, 36 varianti di `ConfigAction`, derive, moduli vuoti, file di test registrati, modulo comune audio) — lezioni P2-P9 del registro di 7a: ogni contratto lasciato ai task paralleli diventa un conflitto o una copia — costo: un task senza rotte nuove.
2. Ruling: quattro task paralleli bilanciati per rotte e file (22, 18, 14, 10), ciascuno con servizi e moduli v1 suoi — nessun file comune dopo il Task 1 — costo: il Task 2 copre quattro famiglie in un file di test.
3. Ruling: il modulo comune delle risposte audio nasce nel Task 1 spostando il codice di `recordings/rest.rs` senza cambiarlo — lo usano il Task 4 (v1) e il Task 6 (pannello), che altrimenti lo copierebbero — costo: un refactor in un task di contratti.
4. Ruling: le rotte del pannello passano a `panel_files.rs` nel task di rimozione, non prima — prima della rimozione i moduli vecchi le servono già, e spostarle insieme evita due versioni montate — costo: un task di rimozione più grande.
5. Ruling: conversione end-to-end in parallelo alla rimozione, prove solo quando il Task 6 non compila — file disgiunti, e due compilazioni insieme sono il limite — costo: il grep dei residui si rifà dopo il merge dei due.
6. Ruling: dipendenze delle sezioni cercate nel Task 1 e dichiarate nel Task 7 — in 7a tre dipendenze undichiarate sono emerse solo nei giri ridotti dei Task 8 e 9 — costo: una ricerca in più nella ricognizione.
7. Ruling: filtri dell'OpenAPI di f4a e f4g nel Task 7, non nel Task 8 — la f4g diventa rossa appena le rotte di 7b esistono, e il Task 7 la fa girare — costo: due sezioni di pezzi chiusi toccate.
8. Ruling: demo dal vivo nel Task 7 su una demo usa e getta — in 7a lo Step 9 fu saltato e recuperato nel Task 9 — costo: una demo in più da creare e togliere.
9. Ruling: test `library_text_never_leaks` nei task con decodifica, ARI e AstDB — lezione della prova SMTP di 7a — costo: un errore finto per task.
