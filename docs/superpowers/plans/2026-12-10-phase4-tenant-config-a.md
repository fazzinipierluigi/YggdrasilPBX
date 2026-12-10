# Migrazione della configurazione del tenant, parte a (Fase 4, pezzo 7a) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** interni (con postazioni, follow-me, filtro segretaria, PIN, password SIP, legame con l'utente), trunk, rotte in entrata e in uscita, classi di servizio, orari e impostazioni del tenant nella v1 (66 rotte, OpenAPI, permessi con test 200/401/403, audit con l'attore della credenziale); le 71 rotte della REST di oggi tolte con i loro moduli; test Rust, sezioni end-to-end e demo convertiti alla v1. Prova end-to-end `f4g`.

**Architecture:**
- **v1** (`crates/yggdrasil-server/src/api_v1/`): sei moduli nuovi (`extensions.rs` con le postazioni, `trunks.rs`, `call_routes.rs`, `classes.rs`, `schedules.rs`, `settings.rs`), ciascuno con `ROUTES: &[V1Route]`, `#[derive(OpenApi)] struct Doc` e le sue `PermissionDeclaration`; `all_routes()` unisce le liste per router e inventari, `openapi()` unisce i documenti. Handler sottili, elenchi paginati in memoria con `page::paginate`.
- **Servizi**: funzioni `patch` nuove accanto a quelle di oggi (validano tutto, scrivono, rigenerano una volta); `services::config_audit` per l'audit delle scritture della v1.
- **Dominio**: `ToSchema` sui tipi di `yggdrasil-telephony` usati nei corpi, dietro la feature `openapi`.
- **Rimozione**: `extensions.rs`, `trunks.rs`, `call_routes.rs`, `classes.rs`, `schedules.rs`, `settings.rs` della radice del server spariscono; pannello e TUI non cambiano.

**Tech Stack:** Rust (axum 0.8, tokio, utoipa 5, serde), bash per le prove end-to-end, SIPp già nelle immagini di prova. Nessun pacchetto nuovo nel `Cargo.lock` (cambia solo l'elenco delle dipendenze di `yggdrasil-telephony`).

**Spec:** `docs/superpowers/specs/2026-12-10-phase4-tenant-config-a-design.md` (autorità; i § citati sono suoi). Nessuna ADR nuova. Modello: `docs/superpowers/plans/2026-12-10-phase4-presence-dnd.md`.

## Global Constraints

- **Git**
  - Il branch parte da `develop`, che contiene il merge del pezzo 6 (`d5ddd01`, `git log develop --oneline | grep -i "phase4-presence-dnd"`), e dai commit di spec e piano.
  - Worktree `.claude/worktrees/phase4-tenant-config-a`, branch `feat/phase4-tenant-config-a`. Ogni worktree, anche quelli dei task paralleli, ha il proprio `target/`: mai un `CARGO_TARGET_DIR` condiviso. `target/site` è una copia vera (`cp -a`).
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - Nessun push. A fine branch, merge locale in `develop`. Non toccare i file non tracciati del checkout principale: `uas.out`, `uas.pid`, `.superpowers/`, `.claude/`.
- **Lingua:** testi, commenti, commit e documenti in italiano con gli accenti corretti. Identificatori Rust in inglese. Percorsi, `code` degli errori, azioni d'audit e valori dei campi esattamente come nei Valori e nella spec.
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali, configurazione e script.
- **Qualità:**
  - Nessun `unwrap`, `expect`, `panic!` o `todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e con `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, puliti, in due chiamate separate. I task che toccano script chiudono anche con `shellcheck` sugli script toccati.
- **Test**
  - **Solo** con `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p <crate> <filtro>`: il comando intero va scritto ogni volta. Per il server i test d'integrazione sono moduli di `crates/yggdrasil-server/tests/it/`; un file nuovo si registra in `tests/it/main.rs`. `--all` una volta sola, nel Task 10.
  - Mai test in background, mai due giri di test insieme fra agenti o fra worktree: il pool MongoDB è condiviso.
  - Se sccache dà «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f`: fermare per PID.
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **UI:** pannello e TUI non cambiano (spec §20). Un diff in `crates/yggdrasil-ui`, `crates/yggdrasil-tui`, `crates/yggdrasil-server/src/ui_*.rs` o `src/tui_channel/` è un errore.
- **Invarianti:**
  - Ogni rotta v1 nuova ha guardia `v1_permission`, `PermissionDeclaration` con il percorso v1, `#[utoipa::path]` con 401, 403 e 429, ed è in `ROUTES` del suo modulo.
  - Un `PATCH` valida tutti i campi prima della prima scrittura e fa al più una `regenerate_and_reload`; un campo assente non cambia, `null` toglie.
  - Password SIP (fuori da `POST /api/v1/extensions` e `POST …/sip-password`), PIN, password del trunk e dell'SMTP mai in risposte, audit, log o `Debug`.
  - Le due rotte del legame utente-interno estraggono `V1User`: un'applicazione riceve 403 `user_required`.
  - Le funzioni di servizio usate da pannello e TUI non cambiano firma né comportamento.
  - Nessuna rotta v1 dichiara `/api/v1/extensions/{number}/voicemail` né `/api/v1/settings/recordings` (riservate a 7b).
- **Compatibilità:**
  - Cambiano di proposito: la mappatura comune della v1 (`Malformed` → 422 `validation`, `Unavailable` → 503 `unavailable`; spec §6.4) e i test che la fissano; gli inventari (`all_routes()` al posto di `V1_ROUTES`); i 14 file di test del §22 della spec; le sezioni end-to-end del §23; `packaging/dev/demo-provision.sh`.
  - Ogni altro test esistente modificato è un errore, in particolare `ui_*`, `tui_channel`, `presence_service`, `events_*`, `api_v1_calls`, `api_v1_call_commands`, `api_v1_presence`, `api_v1_contacts`, `queues`.
- **End-to-end:** sezione nuova `f4g` di `packaging/test/in-container-test.sh`, su debian-12 e alpine-3.22. Nessun pacchetto nuovo nelle immagini di prova. Tutte le sezioni convertite restano verdi.
- **Valori**

  | Voce | Valore |
  |---|---|
  | moduli v1 | `api_v1/extensions.rs` (22 rotte: §7 e §8), `api_v1/trunks.rs` (6), `api_v1/call_routes.rs` (18), `api_v1/classes.rs` (5), `api_v1/schedules.rs` (7), `api_v1/settings.rs` (8); totale 66 |
  | permessi | come le tabelle §7-§14; legame utente-interno anche `V1User` |
  | elenchi | `limit` 1-200 (predefinito 50), cursore opaco; ordine: interni per `number`, postazioni per `desk`, trunk, rotte in entrata, classi e orari per `name`, rotte in uscita per `(priority, name)`, identità rifiutate per `route` |
  | filtri | interni `q`, `hot_desk`, `class_of_service` (vuoto = senza classe); postazioni `occupied`; trunk `q`, `auth_mode`; uscita `trunk`; entrata `trunk`, `did`; classi e orari `q`; valore non valido 422 sul campo |
  | errori nuovi della mappatura | `Malformed` → 422 `validation` con `field`; `Unavailable { message }` → 503 `unavailable` con il messaggio |
  | stati | `POST` 201, `PATCH` e `PUT` 200 con la risorsa, `DELETE` 204, `POST …/sip-password` 200 `{"sip_password"}`, `POST …/italian-holidays` 201, `POST /settings/smtp/test` 200 `{"sent","error"}` |
  | anteprima orari | `from` `AAAA-MM-GG` (predefinito oggi nel fuso del tenant), `days` 1-366 (predefinito 7); risposta `{"days": [{"date","times"}]}` |
  | audit | azioni del §17.2 della spec, enum `ConfigAction` in `services::config_audit`; attore `V1Caller::audit_name()` |
  | feature | `yggdrasil-telephony` feature `openapi` (`utoipa` facoltativa, `workspace = true`), attivata da `yggdrasil-server` |
  | test nuovi | `api_v1_extensions.rs`, `api_v1_trunks.rs`, `api_v1_call_routes.rs`, `api_v1_classes_schedules.rs`, `api_v1_settings.rs`, `api_v1_config_inventory.rs` |
  | e2e | sezione `f4g`, `[f4g]=16c` in `e2e_select`, dopo la `f4f` e prima della 17; interni 173, 174, postazione 175; porte 5122-5124; applicazioni `f4g-config` (`Extensions`, `Trunks`, `Routes`: Scrittura; `Cdr`: Lettura) e `f4g-lettore` (`Extensions: Elenco`); trunk `f4gtrunk`, rotte `f4gout`/`f4gin`, classe `f4gclasse`, orario `f4gorario`; prefisso `f4g_` |

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (ricognizione e contratti) da solo, per primo. Gli altri partono solo con il resoconto scritto e i contratti committati nel branch.
- Dopo il Task 1, **in parallelo** in worktree separati (al più due che compilano insieme, giri di test in fila con il `flock`):
  - **Task 2**: interni e postazioni (`services/extensions.rs`, `api_v1/extensions.rs`);
  - **Task 3**: trunk (`services/trunks.rs`, `api_v1/trunks.rs`);
  - **Task 4**: rotte in entrata e in uscita (`services/routes.rs`, `api_v1/call_routes.rs`);
  - **Task 5**: classi e orari (`services/classes.rs`, `services/schedules.rs`, `api_v1/classes.rs`, `api_v1/schedules.rs`);
  - **Task 6**: impostazioni (`services/cdr.rs`, `services/settings.rs` solo se serve, `api_v1/settings.rs`).

  Conflitti attesi solo in `tests/it/main.rs` e in `services/config_audit.rs` se un task aggiunge una variante mancante; li risolve chi fa il merge per secondo.
- **Task 7** (rotte vecchie tolte, test Rust convertiti) e **Task 8** (sezioni end-to-end e demo convertite) dopo i Task 2-6, **in parallelo** fra loro: file diversi.
- **Task 9** (prova `f4g`) dopo i Task 7 e 8. **Task 10** (suite completa, prove complete, documenti, merge) alla fine, da solo.

## Review Focus

1. **`PATCH` che scrive a metà o cambia l'assente**: interno con nome nuovo e `max_devices` 9; rotta in entrata con destinazione buona e classe esterna inesistente; trunk con limite valido e host condiviso con un trunk `ip`; impostazioni con fuso buono e Paese sbagliato. Atteso: 422 sul campo, risorsa invariata, nessuna notifica di reload; un campo assente resta, `null` toglie. Test `patch_validates_before_writing`, `patch_absent_keeps_null_clears`, `patch_one_reload` nei Task 2-6.
2. **Conversioni che controllano meno**: un `PUT …/options` di oggi che azzerava `hot_desk` convertito in un `PATCH` senza `hot_desk`; un elenco letto con il `limit` predefinito (50) quando acme ha più interni; un `DELETE` che controllava 200; un 400 diventato 422. Atteso: stesso numero di `check` per sezione e di asserzioni per file rispetto alla linea di base del Task 1, regole del §23.2 applicate. Verifica nei Task 7 e 8 (conteggi confrontati, grep dei residui).
3. **Segreti**: password SIP nel dettaglio o nell'audit della rigenerazione, PIN nel `Debug` del corpo, password del trunk tenuta dal `PATCH` che finisce nella risposta, password SMTP nel log della prova d'invio. Atteso: mai. Test `secrets_never_leak` nei Task 2, 3 e 6; caso 11 della `f4g`.
4. **Identità e tenant**: un'applicazione con `Extensions: Scrittura` che lega un interno a un utente; `Yggdrasil-Tenant: beta`; un interno di beta chiesto con la sessione di acme. Atteso: 403 `user_required`, 403 `tenant_mismatch`, 404. Test `user_link_session_only`, `other_tenant_not_found` nel Task 2; casi 9 e 10 della `f4g`.
5. **Rotte vecchie e pannello**: una rotta vecchia ancora montata (per esempio da un router di 7b che ne riusava una), una `PermissionDeclaration` vecchia rimasta, un test `ui_*` cambiato. Atteso: `old_config_routes_gone` e `no_old_declarations` verdi, nessun diff fuori dai file ammessi. Test nel Task 7.

---

### Task 1: Ricognizione e contratti

**Files:**
- Create: `docs/progress/tasks/2026-12-10-ricognizione-config-7a.md`
- Modify: `crates/yggdrasil-telephony/Cargo.toml` (feature `openapi`), i tipi di dominio usati nei corpi (`route.rs`, `trunk.rs`, `schedule.rs`, `recording.rs`, `sip_tls.rs`, `extension.rs`, `settings.rs` e i moduli di follow-me e filtro segretaria: dove stanno lo dice la ricognizione), `crates/yggdrasil-server/Cargo.toml` (attiva la feature)
- Modify: `crates/yggdrasil-server/src/api_v1/mod.rs` (`all_routes()`, unione dei `Doc`, dichiarazione dei sei moduli), `api_v1/page.rs` (`paginate`), `api_v1/error.rs` (mappatura), `crates/yggdrasil-server/tests/it/api_v1_inventory.rs` (usa `all_routes()`)
- Create: `crates/yggdrasil-server/src/api_v1/{extensions,trunks,call_routes,classes,schedules,settings}.rs` (vuoti: `ROUTES = &[]`, `Doc` senza percorsi), `crates/yggdrasil-server/src/services/config_audit.rs` (registrato in `services/mod.rs`)

**Interfaces:**
- Produces (`api_v1`): `pub fn all_routes() -> impl Iterator<Item = &'static V1Route>` (`V1_ROUTES` poi i sei `ROUTES`), usata da `router` e dagli inventari; `openapi()` unisce `ApiDoc` e i sei `Doc`.
- Produces (`api_v1::page`): `pub(crate) fn paginate<T>(items: Vec<T>, key: impl Fn(&T) -> String, query: ListQuery) -> Result<ListResponse<T>, ApiError>` (`items` già ordinati per `key`; cursore = chiave dell'ultima voce; riparte dopo la chiave anche se l'elemento non c'è più).
- Produces (`api_v1::error`): `ServiceError::Malformed { field, message }` → 422 `validation` con `field`; `ServiceError::Unavailable { message }` → 503 `unavailable` con `message`.
- Produces (`services::config_audit`): `pub enum ConfigAction` con una variante per ogni azione del §17.2 della spec e `pub fn as_str(self) -> &'static str`; `pub async fn record(ctx: &TenantContext, actor: &str, action: ConfigAction, subject: &str)` (errore nel log, mai propagato).
- Produces (`yggdrasil-telephony`, feature `openapi`): `#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]` su ogni tipo che i corpi della spec §7-§14 usano; campi `jiff` con `#[cfg_attr(feature = "openapi", schema(value_type = String, format = …))]`.
- Produces: il resoconto (§ sotto, Step 1-4).

- [ ] **Step 1: Ricognizione dei test Rust.** Per ognuno dei 14 file del §22 della spec: ogni test che chiama una rotta di 7a, la rotta, la sostituta v1 e il numero di asserzioni (`grep -c 'assert'`) del file, come linea di base. Cercare con grep anche gli URI costruiti con `format!`. Annotare i test che elencano `PermissionDeclaration` e quelli che montano router di 7a insieme a router di 7b.
- [ ] **Step 2: Ricognizione end-to-end e demo.** Per ogni sezione del §23.1 della spec: righe, funzioni d'aiuto, conversione secondo il §23.2, e il numero di `check` della sezione come linea di base. Per `packaging/dev/demo-provision.sh`: le 18 chiamate e la loro forma v1. Un conteggio diverso da quello della spec si annota con il motivo.
- [ ] **Step 3: Valori della f4g.** Con grep sull'intero script: interni 173-175, porte 5122-5124, nomi `f4g*` liberi; scegliere un DID libero per `f4gin`. Se un valore è occupato, cambiarlo qui, nei Valori del piano e nel §24 della spec con una nota datata.
- [ ] **Step 4: Fallback delle rotte vecchie.** Con un test usa-e-getta (non committato) sul router completo: lo stato e il tipo di corpo che il pannello dà oggi a `GET /acme/percorso-inesistente` e a `POST` sullo stesso percorso con la sessione dell'amministratore. Annotarlo: è l'atteso di `old_config_routes_gone` (Task 7).
- [ ] **Step 5: Test dei contratti.** Unitari: `page::tests::paginate_walks_all` (5 voci, `limit` 2: tre pagine, l'ultima con `next_cursor` `null`), `paginate_resumes_after_deleted_key`, `paginate_rejects_bad_cursor` (400 `validation` su `cursor`), `paginate_limit_bounds`; `error::tests::malformed_is_422_with_field`, `unavailable_is_503_unavailable`; `config_audit::tests::action_names` (ogni variante col nome del §17.2, nessun doppione). Integrazione: `api_v1_inventory::all_routes_contains_v1_routes`.
- [ ] **Step 6: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1::page api_v1::error config_audit api_v1_inventory::`. Atteso: FAIL.
- [ ] **Step 7: Implementare** contratti, moduli vuoti, feature e derive. Verificare che lo schema di ogni tipo derivato compaia in `openapi()` solo quando un `Doc` lo usa (nessun percorso ancora: nessuno schema nuovo pubblicato).
- [ ] **Step 8: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony route schedule trunk`. Atteso: PASS; nessun test v1 esistente cambia salvo quelli che fissavano 400 per `Malformed` o `internal` per `Unavailable` (la ricognizione dice se ce ne sono: atteso nessuno).
- [ ] **Step 9: Resoconto.** Scrivere `docs/progress/tasks/2026-12-10-ricognizione-config-7a.md`: tabelle degli Step 1-2 con le linee di base, valori dello Step 3, fallback dello Step 4, scostamenti dalla spec.
- [ ] **Step 10: fmt e clippy puliti**
- [ ] **Step 11: Commit.** `feat: contratti della migrazione della configurazione nella v1 e ricognizione`

### Task 2: Interni e postazioni nella v1 (parallelo ai Task 3, 4, 5 e 6)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/extensions.rs` (`ExtensionPatch`, `patch`), `crates/yggdrasil-server/src/api_v1/extensions.rs` (creato vuoto dal Task 1), `services/config_audit.rs` solo per varianti mancanti
- Test: crea `crates/yggdrasil-server/tests/it/api_v1_extensions.rs` (registrato in `tests/it/main.rs`)

**Interfaces:**
- Consumes: Task 1 (`paginate`, mappatura, `ConfigAction`, feature `openapi`); `services::{extensions, follow_me, secretary, hotdesk}`; `api_v1::users::double_option`.
- Produces (servizio): `pub struct ExtensionPatch { pub display_name: Option<String>, pub outbound_caller_id: Option<Option<String>>, pub encryption: Option<Encryption>, pub class_of_service: Option<Option<String>>, pub max_devices: Option<u8>, pub mobile_number: Option<Option<String>>, pub hot_desk: Option<bool>, pub can_record_sounds: Option<bool>, pub record_mode: Option<ExtensionRecordMode>, pub record_on_demand: Option<bool>, pub allowed_networks: Option<Vec<String>> }`; `pub async fn patch(state: &AppState, ctx: &TenantContext, number: &str, patch: ExtensionPatch) -> Result<ExtensionInfo, ServiceError>` (opzioni attraverso `apply_options`).
- Produces (v1): le 22 rotte delle tabelle §7.1 e §8; schemi `Extension`, `ExtensionDetail` (con `user`), `CreatedExtension` (con `sip_password`), `HotDesk`, `FollowMe`, `SecretaryFilterView` e i corpi (`deny_unknown_fields`, `Debug` che oscura `pin`).

- [ ] **Step 1: Test** in `api_v1_extensions.rs` (MongoDB del pool, finto `AstDb` dove serve, sessione dell'amministratore e applicazione con `Extensions: Scrittura` e una con `Extensions: Elenco`):
  - servizio: `patch_absent_keeps_null_clears` (`outbound_caller_id: null` toglie, `class_of_service` assente resta), `patch_validates_before_writing` (`display_name` nuovo e `max_devices` 9 → 422 su `max_devices`, interno invariato, nessuna notifica), `patch_one_reload` (nome e classe insieme → una notifica), `patch_hot_desk_like_panel` (diventare postazione passa da `apply_options`: lo specchio della presenza e delle postazioni si aggiorna come in `presence_service::role_change_reaches_presence_snapshot`);
  - permessi: `permissions_matrix` su ciascuna delle 22 rotte (200/201/204 con la sessione e con l'applicazione giusta, 401 senza credenziale, 403 con `Extensions: Elenco` sulle scritture e sul dettaglio, 403 senza `Extensions` sugli elenchi);
  - interni: `create_returns_sip_password_once` (201 con `sip_password`, dettaglio ed elenco senza), `list_filters_and_cursor` (`q`, `hot_desk`, `class_of_service=` vuoto, `hot_desk=forse` 422, giro con `limit=1`), `detail_has_user`, `delete_204_and_in_use_409` (interno destinazione di una rotta: 409 `in_use` con `users`), `malformed_number_is_422`, `unknown_field_and_empty_patch_422`, `other_tenant_not_found`;
  - PIN e password: `pin_set_and_clear` (`has_pin`), `sip_password_regenerated`, `secrets_never_leak` (PIN e password SIP assenti dall'audit e dal `Debug` dei corpi);
  - legame: `user_link_session_only` (applicazione → 403 `user_required` su `linkable-users` e `…/user`; sessione 200, audit `extension.user_link`);
  - follow-me e filtro: `follow_me_cycle` (404 senza, `PUT`, `GET` con `active`, `PATCH {"active": true}` con il finto, `DELETE` 204, 404 dopo), `follow_me_active_unavailable` (senza backend AstDB: 503 `unavailable`, copia invariata), `secretary_masks_without_personal_data` (sessione con `PersonalData: Lettura` vede i numeri, applicazione senza no);
  - postazioni: `desks_list_detail_occupant` (`occupied`, dettaglio, 404 per un interno che non è postazione, `PUT …/occupant` 200, `DELETE` 204 anche se libera), `desk_unavailable_503`;
  - audit: `audit_entries_with_actor` (`extension.create`, `extension.update`, `extension.sip_password`, `hot_desk.login` con `user_id` e con `applicazione:<id>`);
  - `openapi_lists_extension_routes` (le 22 nel documento, schemi presenti).
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_extensions::`. Atteso: FAIL.
- [ ] **Step 3: Implementare** `patch` (lettura, unione, validazione di modifica e opzioni, scrittura, una rigenerazione) e gli handler secondo §7-§8.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: presence_service:: hotdesk ui_extensions_queues follow_me secretary`. Atteso: PASS, test esistenti invariati.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat: interni e postazioni nella v1`

### Task 3: Trunk nella v1 (parallelo ai Task 2, 4, 5 e 6)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/trunks.rs` (`TrunkPatch`, `patch`), `crates/yggdrasil-server/src/api_v1/trunks.rs`
- Test: crea `crates/yggdrasil-server/tests/it/api_v1_trunks.rs`

**Interfaces:**
- Consumes: Task 1; `services::trunks` (validazioni, `TrunkTls`, host condiviso, approvazione).
- Produces: `pub struct TrunkPatch { display_name, host, port, auth_mode, username, password: Option<String>, caller_id: Option<Option<String>>, transport, encryption, max_channels: Option<Option<u32>>, accepts_foreign_cli: Option<bool> }` (gli altri `Option<T>`); `pub async fn patch(state, ctx, name, patch: TrunkPatch) -> Result<TrunkInfo, ServiceError>` (password assente = quella salvata; chiesta solo se il trunk passa a registrazione senza averne una); sei rotte del §9.

- [ ] **Step 1: Test** in `api_v1_trunks.rs`: `permissions_matrix` (sei rotte, `Trunks` Elenco/Lettura/Scrittura); `create_rules` (registrazione senza password 422 su `password`, `ip` senza credenziali 201 con `approval` `pending`); `patch_absent_keeps_null_clears`; `patch_keeps_stored_password` (`PATCH` del solo `max_channels` su un trunk con registrazione: 200, la password nel `pjsip.conf` generato non cambia); `patch_ip_to_registration_needs_password`; `patch_validates_before_writing` (limite valido e host condiviso → 409 o 422 del servizio, nulla scritto, nessuna notifica); `patch_one_reload` (limite e CLI insieme); `ip_trunk_back_to_pending` (host cambiato); `tariff_put` (200 con il trunk, valori sbagliati 422); `delete_204_and_in_use`; `list_filters_and_cursor` (`q`, `auth_mode`); `secrets_never_leak` (password assente da risposte, audit e `Debug`); `audit_entries_with_actor`; `openapi_lists_trunk_routes`.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_trunks::`. Atteso: FAIL.
- [ ] **Step 3: Implementare** `patch` e gli handler secondo §9.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: platform_trunks ui_trunks_routes`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat: trunk nella v1`

### Task 4: Rotte in entrata e in uscita nella v1 (parallelo ai Task 2, 3, 5 e 6)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/routes.rs` (`OutboundRoutePatch`, `InboundRoutePatch`, `patch_outbound`, `patch_inbound`), `crates/yggdrasil-server/src/api_v1/call_routes.rs`
- Test: crea `crates/yggdrasil-server/tests/it/api_v1_call_routes.rs`

**Interfaces:**
- Consumes: Task 1; `services::routes` (regole, riordino, gruppo «altrimenti», registrazione, classe esterna, identità rifiutate).
- Produces: `pub async fn patch_outbound(state, ctx, name, patch: OutboundRoutePatch) -> Result<OutboundRouteInfo, ServiceError>` (`priority`, `pattern`, `strip`, `prepend`, `trunk`, `caller_id: Option<Option<String>>`); `pub async fn patch_inbound(state, ctx, name, patch: InboundRoutePatch) -> Result<InboundRouteInfo, ServiceError>` (`trunk`, `did`, `destination`, `external_class: Option<Option<String>>`, una scrittura e una rigenerazione); 18 rotte del §10 e §11.

- [ ] **Step 1: Test** in `api_v1_call_routes.rs`: `permissions_matrix` (18 rotte; dettaglio con `Routes: Lettura`, elenchi e `refused-identity` con `Elenco`); uscita: `create_and_order` (elenco per `(priority, name)`, cursore stabile), `duplicate_priority_409`, `patch_absent_keeps_null_clears`, `patch_trunk_replaces_first_only`, `rules_put_and_order` (riordino con regole diverse 422, regole cambiate nel frattempo 409 `conflict`), `fallback_put`, `record_put`, `refused_identity_collection`, `filter_trunk`; entrata: `create_with_destination_object`, `duplicate_trunk_did_409`, `external_destination_needs_class`, `patch_validates_before_writing` (destinazione buona e classe esterna inesistente → 422 su `external_class`, rotta invariata, nessuna notifica), `patch_one_reload` (destinazione e classe insieme), `filters_trunk_did`; comuni: `delete_204`, `unknown_field_and_empty_patch_422`, `audit_entries_with_actor`, `openapi_lists_route_routes` (schemi `InboundRule`, `OutboundRule`, `TrunkGroup`, `RecordOption`, `Destination` presenti).
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_call_routes::`. Atteso: FAIL.
- [ ] **Step 3: Implementare** le due `patch` e gli handler secondo §10-§11.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: ui_routing ui_trunks_routes ui_route_list_concurrency`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat: rotte in entrata e in uscita nella v1`

### Task 5: Classi di servizio e orari nella v1 (parallelo ai Task 2, 3, 4 e 6)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/classes.rs` (`ClassPatch`, `patch`), `crates/yggdrasil-server/src/services/schedules.rs` (`SchedulePatch`, `patch`), `crates/yggdrasil-server/src/api_v1/{classes,schedules}.rs`
- Test: crea `crates/yggdrasil-server/tests/it/api_v1_classes_schedules.rs`

**Interfaces:**
- Consumes: Task 1; `services::{classes, schedules}` (anteprima, festività italiane, controlli d'uso e di circolarità).
- Produces: `classes::patch(state, ctx, name, ClassPatch { description: Option<Option<String>>, allowed_routes: Option<Vec<String>> })` e `schedules::patch(state, ctx, name, SchedulePatch { description: Option<Option<String>>, rules: Option<Vec<ScheduleRule>> })`, che rendono lo stesso tipo di `classes::get` e `schedules::get`; cinque rotte del §12 e sette del §13.

- [ ] **Step 1: Test** in `api_v1_classes_schedules.rs`: classi: `permissions_matrix` (dettaglio con `Routes: Elenco`), `allowed_routes_is_a_list`, `unknown_route_422`, `patch_absent_keeps_null_clears`, `in_use_409_with_users` (classe di un interno), `delete_204`; orari: `permissions_matrix`, `create_and_italian_holidays_201`, `patch_rules_replace`, `circular_reference_422`, `in_use_409_with_users` (al posto di `in_use_by`), `preview_defaults_and_bounds` (`days` 0 e 367 → 422 su `days`, `from` `2026-13-01` → 422 su `from`, predefinito 7 giorni da oggi nel fuso), `preview_shape` (`{"days": [{"date","times"}]}`); comuni: `list_filters_and_cursor` (`q`), `patch_one_reload`, `audit_entries_with_actor`, `openapi_lists_class_and_schedule_routes` (schema `ScheduleRule` presente).
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_classes_schedules::`. Atteso: FAIL.
- [ ] **Step 3: Implementare** le due `patch` e gli handler secondo §12-§13.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: ui_classes_devices ui_routing`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat: classi di servizio e orari nella v1`

### Task 6: Impostazioni del tenant nella v1 (parallelo ai Task 2, 3, 4 e 5)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/cdr.rs` (`SettingsPatch`, `settings_patch`), `crates/yggdrasil-server/src/api_v1/settings.rs`
- Test: crea `crates/yggdrasil-server/tests/it/api_v1_settings.rs`

**Interfaces:**
- Consumes: Task 1; `services::cdr::settings_update` (regole e rigenerazione solo con fuso o lingua cambiati), `services::settings` (SMTP, prova, modello).
- Produces: `pub struct SettingsPatch { timezone, language, default_country, cdr_retention_months, mask_external_names, cdr_default_path_view }` (tutti `Option`); `pub async fn settings_patch(state, ctx, patch: SettingsPatch) -> Result<TenantSettings, ServiceError>`; otto rotte del §14; schema `Settings` senza i campi delle registrazioni.

- [ ] **Step 1: Test** in `api_v1_settings.rs`: `permissions_matrix` (otto rotte, `Cdr` Lettura e Scrittura); `get_has_general_fields_only` (nessun `recording_*`); `patch_timezone_reloads_once`, `patch_country_no_reload`; `patch_validates_before_writing` (fuso buono e Paese `ZZZ` → 422 su `default_country`, fuso invariato); `smtp_get_404_when_missing`; `smtp_put_keeps_password` (assente con stessi host e utente: `password_set` resta vero; host cambiato senza password: 422 del servizio); `smtp_delete_204`; `smtp_test_shape` (`sent`, `error` senza il testo del server); `email_template_roundtrip`; `secrets_never_leak` (password SMTP mai in risposte, audit, log del test); `audit_entries_with_actor` (`settings.update` con i nomi dei campi, `settings.smtp` con l'host); `openapi_lists_settings_routes`.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_settings::`. Atteso: FAIL.
- [ ] **Step 3: Implementare** `settings_patch` e gli handler secondo §14.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: ui_cdr ui_voicemail voicemail_notify`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat: impostazioni del tenant nella v1`

### Task 7: Rotte vecchie tolte e test Rust convertiti (dopo i Task 2-6, parallelo al Task 8)

**Files:**
- Delete: `crates/yggdrasil-server/src/{extensions,trunks,call_routes,classes,schedules,settings}.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (le sei dichiarazioni), `crates/yggdrasil-server/src/app.rs` (i sei `merge` e il commento)
- Modify: i 14 file di `crates/yggdrasil-server/tests/it/` del §22 della spec
- Test: crea `crates/yggdrasil-server/tests/it/api_v1_config_inventory.rs`

**Interfaces:**
- Consumes: le rotte v1 dei Task 2-6; il fallback del pannello annotato nel resoconto del Task 1 (Step 4); le linee di base delle asserzioni (Step 1).
- Produces: `old_config_routes_gone` (le 71 rotte del §15 con valori concreti, contro `app_router` con la sessione dell'amministratore: mai 2xx, mai un corpo JSON); `no_old_declarations` (nessuna `PermissionDeclaration` con un percorso `/{tenant}/` delle sei famiglie, salvo `/{tenant}/extensions/{number}/voicemail` e `/{tenant}/settings/recordings` di 7b).

- [ ] **Step 1: Test.** Scrivere `api_v1_config_inventory.rs` con i due test dei Produces.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_config_inventory::`. Atteso: FAIL (le rotte vecchie rispondono).
- [ ] **Step 3: Togliere** i sei moduli, le dichiarazioni in `lib.rs` e i `merge` in `app.rs`. Il compilatore elenca i test da convertire.
- [ ] **Step 4: Convertire i test** secondo il resoconto del Task 1 e il §23.2 della spec: router v1 al posto dei router di 7a (le parti di 7b restano sui loro router), corpi JSON, stati della v1, `items` negli elenchi, dichiarazioni attese con i percorsi v1. Nessuna asserzione tolta: il numero di `assert` per file è almeno quello della linea di base, salvo i casi annotati nel resoconto con il motivo.
- [ ] **Step 5: Eseguire e vedere passare.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_config_inventory:: extensions:: hotdesk:: trunks:: call_routes:: routing_rules:: classes:: schedules:: telephony_end_to_end:: voicemail_spool:: api_v1_personal:: call_apps_api:: call_services_api:: recordings_api:: voicemail_api:: api_v1_inventory:: app_router public_routes ui_routes_declared`. Atteso: PASS.
- [ ] **Step 6: Pannello e TUI invariati.** `git diff --stat develop -- crates/yggdrasil-ui crates/yggdrasil-tui 'crates/yggdrasil-server/src/ui_*' crates/yggdrasil-server/src/tui_channel` vuoto. Eseguire `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server ui_ tui_channel::` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-tui manage`. Atteso: PASS.
- [ ] **Step 7: Residui.** Grep sui sorgenti e sui test del server per `"/{tenant}/(extensions|hot-desks|trunks|outbound-routes|inbound-routes|classes-of-service|schedules|settings/(timezone|language|smtp|email-template))"` e per `/acme/` con gli stessi segmenti: nessun risultato fuori da `api_v1_config_inventory.rs` e dalle due rotte di 7b.
- [ ] **Step 8: fmt e clippy puliti**
- [ ] **Step 9: Commit.** `refactor: tolte le rotte REST di interni, trunk, rotte, classi, orari e impostazioni; test sulla v1`

### Task 8: Sezioni end-to-end e demo sulla v1 (dopo i Task 2-6, parallelo al Task 7)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (preambolo, funzioni d'aiuto del §23.1 della spec, sezioni 16c-16v e f4a-f4f), `packaging/dev/demo-provision.sh`

**Interfaces:**
- Consumes: le rotte v1 dei Task 2-6; il resoconto del Task 1 (conversioni e linee di base dei `check`).
- Produces: chiamate di 7a solo con `v1` (sessione); eventuali aiuti piccoli accanto a `v1` (per esempio una lettura di `items` con `limit=200`); `api` resta per le rotte di 7b; nella demo un aiuto `v1` accanto ad `api`.

- [ ] **Step 1: Convertire le funzioni d'aiuto** dell'elenco del §23.1 (`skip_prepare`, `set_timezone`, `desk_occupant`, …) secondo il §23.2: `set_timezone` diventa un `PATCH /api/v1/settings` seguito da `reload_ok_since`, come oggi.
- [ ] **Step 2: Convertire le sezioni 16c-16k.** Ogni chiamata alla v1 con la sessione, con la diagnostica stampata **prima** del `check`; i `PUT` che azzeravano campi con i campi espliciti; elenchi con `?limit=200`; `DELETE` 204; 422 dove era 400; `in_use` con `error.users`.
- [ ] **Step 3: Convertire le sezioni 16l-16v.** Stesse regole.
- [ ] **Step 4: Convertire le sezioni f4a-f4f.** Stesse regole; nella `f4a` il legame utente-interno resta con la sessione (con un token sarebbe 403 `user_required`).
- [ ] **Step 5: Demo.** Convertire le 18 chiamate di `demo-provision.sh`; `seed_one` riconosce la risorsa con un `GET` v1; code e casella vocale restano su `api`.
- [ ] **Step 6: Controlli statici.** `bash -n` e `shellcheck` sui due script; grep dei residui con lo stesso schema del Task 7 (Step 7) sugli script: nessuna riga salvo `/extensions/{n}/voicemail` e `/settings/recordings`; numero di `check` per sezione uguale alla linea di base del Task 1, salvo i casi annotati.
- [ ] **Step 7: Prova debian.** In tre giri, con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR` esportati (riferimento `memory/reference_install-test-env.md`): `E2E_SECTIONS=16c,16d,16e,16g,16h,16i,16j,16k`, poi `E2E_SECTIONS=16l,16m,16n,16o,16p,16q,16r,16s`, poi `E2E_SECTIONS=16t,16u,16v,f4a,f4b,f4c,f4d,f4e,f4f`. Atteso: tutte le verifiche OK.
- [ ] **Step 8: Prova alpine.** Gli stessi tre giri, in parallelo alla debian, con i nomi dei container legati al PID. Atteso: OK.
- [ ] **Step 9: Demo dal vivo.** `packaging/dev/run-demo.sh` su una demo nuova (seme completo) e di nuovo sulla stessa (tutto «già presente»), con le pagine di interni, trunk, rotte, classi e orari uguali a prima. Se la demo dell'utente è in uso, usare un nome di demo diverso da `yggdrasil-demo*` o saltare lo Step con una nota datata.
- [ ] **Step 10: Commit.** `test: sezioni end-to-end e demo sulla v1 per la configurazione del tenant`

### Task 9: Prova end-to-end f4g (dopo i Task 7 e 8)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f4g`; intestazione con l'elenco delle sezioni e le dipendenze; `known` e `deps` di `e2e_select` con `[f4g]=16c`)
- Create: scenari SIPp solo se nessuno di quelli esistenti (`register.xml`, `uas.xml`, `call-auth.xml`, `invite-noauth.xml`, `call-rejected.xml`) basta

**Interfaces:**
- Consumes: il prodotto completo; gli aiuti `v1`, `sipp_relay`, `check`, `reload_ok_since`, `ari_curl`, `json_get`; il trunk `prov` della 16c.
- Aiuti della sezione: `f4g_api` (`v1` col token di `f4g-config` da un file d'intestazioni, come `f4f_api`), `f4g_show` (diagnostica con token e segreti oscurati), `f4g_err` (codice e campo dell'errore).

- [ ] **Step 1: Sezione f4g.** I casi 1-11 della spec §24, in quest'ordine, con la diagnostica stampata **prima** di ogni `check`; valori del resoconto del Task 1 (Step 3). Nessun segreto stampato: la password SIP si passa a SIPp da un file e si confronta con `grep -c`.
- [ ] **Step 2: Prova debian.** `E2E_SECTIONS=f4g`, con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR` esportati. Atteso: tutte le verifiche OK.
- [ ] **Step 3: Prova alpine.** La stessa sezione, in parallelo alla debian, con i nomi dei container legati al PID. Atteso: OK.
- [ ] **Step 4: Sezioni vicine.** `E2E_SECTIONS=16c,16g,16h,16i,16r,f4f,f4g` su debian-12 e alpine-3.22 (interni, classi, rotte, orari, trunk, postazioni). Atteso: tutte le verifiche OK.
- [ ] **Step 5: Commit.** `test: prova end-to-end f4g della configurazione del tenant nella v1`

### Task 10: Suite completa, prove complete, documenti, merge

**Files:**
- Modify: `README.md`, `packaging/README.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`, `docs/roadmap.md`
- Modify: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md` (pezzo 7: 7a chiuso, le code in 7b; nessun altro cambio)

- [ ] **Step 1: Prova completa.** Debian-12 e alpine-3.22 senza `E2E_SECTIONS`. Atteso: tutte le sezioni OK, in particolare le 16x, le f4a-f4f convertite e la f4g.
- [ ] **Step 2: Suite completa.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh --all`. Atteso: tutto verde.
- [ ] **Step 3: Documenti.**
  - README: sezione API con le risorse di configurazione (percorsi, `PATCH` e sotto-risorse, password SIP solo alla creazione e alla rigenerazione, legame utente-interno solo con la sessione, impostazioni sotto `Cdr`, reload asincrono), elenco delle rotte vecchie tolte, i percorsi riservati a 7b.
  - packaging/README: sezione `f4g`, conversioni delle sezioni, demo sulla v1.
  - JOURNAL: decisioni (Ruling della spec), scostamenti, esiti delle prove, backlog della Fase 11 (audit delle scritture dal pannello e dalla TUI, rigenerazione transazionale, elenchi paginati nei servizi, modulo RBAC delle impostazioni, mascheramento dei cellulari, `field` per i campi sconosciuti se ancora assente).
  - STATE, con la prossima azione: spec e piano del pezzo 7b (audio, IVR, ring group, parcheggio, paging, voicemail, conferenze, registrazioni, code).
  - roadmap: Fase 4, pezzo 7a chiuso.
  - scomposizione: nota datata nel pezzo 7 (code in 7b, Ruling 1 della spec di 7a).
- [ ] **Step 4: Commit e merge.** Commit `docs: migrazione della configurazione del tenant, parte a, nei documenti`; merge locale in `develop`; worktree e branch rimossi.

## Ruling del piano

1. Ruling: Task 1 di ricognizione e contratti da solo — 301 righe end-to-end, 14 file di test e la demo vanno mappati prima, e i contratti comuni (paginazione, errori, audit, feature `openapi`, moduli vuoti) evitano che cinque task paralleli li inventino diversi — costo: un task senza rotte nuove.
2. Ruling: cinque task paralleli per famiglia di risorse, ciascuno con il suo servizio e il suo modulo v1 — file diversi grazie ad `all_routes()` e ai `Doc` separati — costo: conflitti solo in `tests/it/main.rs`.
3. Ruling: test di servizio e HTTP nello stesso file per famiglia — un file nuovo per task in `main.rs` — costo: file di test lunghi.
4. Ruling: rimozione delle rotte vecchie in un task unico dopo le rotte nuove — molti test montano più router di 7a insieme, e togliere un modulo alla volta romperebbe i task paralleli — costo: un task grande e meccanico.
5. Ruling: conversione end-to-end in parallelo alla rimozione — file diversi, e le sezioni convertite funzionano con o senza le rotte vecchie montate — costo: il grep dei residui va rifatto dopo il merge dei due.
6. Ruling: le prove end-to-end del Task 8 in tre giri per sistema prima del giro completo — un difetto di conversione si trova nella sezione giusta in un'ora — costo: sei giri in più.
7. Ruling: linee di base dei `check` e delle asserzioni nel resoconto del Task 1 — sono la misura che una conversione non ha perso controlli (Review Focus 2) — costo: un conteggio da tenere aggiornato se una sezione cambia.
