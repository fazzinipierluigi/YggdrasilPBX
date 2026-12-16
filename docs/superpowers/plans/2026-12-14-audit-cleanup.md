# Revisione del codice 2026-12-14 — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** applicare tutte le correzioni approvate del report `docs/audit-codice-2026-12-14.md` (duplicati, obsoleti, ridondanze, percorsi non ottimizzati) senza cambiare il comportamento visibile, salvo dove il report lo dice (durate della UI, etichetta vuota dei token).

**Architecture:** un task per lotto del report (§8), ognuno un branch `refactor/audit-<n>-<nome>` con worktree proprio, merge locale in `develop` appena verde. Il Task 11 (tipi condivisi fra server, UI e TUI) ha prima una spec propria, da scrivere con l'utente.

**Tech Stack:** Rust 2024 (axum 0.8, Leptos 0.8, mongodb 3, tokio, ratatui), bash per `packaging/`.

**Spec:** `docs/audit-codice-2026-12-14.md` (gli ID S1-xx, S2-xx, S3-xx, T-xx, U-xx, V-xx sono suoi: ogni finding ha file, righe e intervento). Decisioni dell'utente del 2026-12-14 sulla §6 del report:

| § 6 | Decisione |
|---|---|
| 1 crate segnaposto | **niente**: crate, voci di `[workspace.dependencies]` e dipendenza di `muspell` da `yggdrasil-shared` restano come sono |
| 2 registro rust-ui | in attesa di risposta (vedi Task 9, passo U-07) |
| 3 doppia autenticazione di piattaforma | ridurre: `require_platform` riusa il `PlatformAdminId` messo dalla guardia |
| 4 rotte form di login/logout | rimuovere (usate solo da test e install-test, non dall'API, che usa token Bearer) |
| 5 Collector doppio | restano due; gli eventi passano come `Arc<CallEvent>` |
| 6 etichetta vuota dei token | non voluta: una regola sola, quella della spec dei token personali (§ «`label` vuota → 422 `validation`») |
| 7 DTO della TUI | tipi condivisi |
| 8 DTO della UI | unire dove possibile (Task 11, spec prima) |

## Global Constraints

- **Git:** un branch per task da `develop` aggiornato, worktree in `.claude/worktrees/audit-<n>` con il **proprio `target/`** (mai `CARGO_TARGET_DIR` condiviso; `target/site` copiato con `cp -a`, archivio di Asterisk collegato con `ln -f`). Commit in italiano, **senza alcuna attribuzione AI** (niente `Co-Authored-By`, niente `Claude-Session`). Nessun push, mai `git stash`. Merge locale in `develop` fatto dal controllore a task verde.
- **Comportamento:** refactoring a comportamento invariato. JSON delle API, testi della UI, formato dei documenti Mongo, nomi dei file generati e dialplan restano identici byte per byte, salvo le eccezioni dichiarate nel task. Un test esistente che cambia attesa fuori da quelle eccezioni è un errore.
- **Ricerche:** strutturali con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`), grep per letterali e script.
- **Qualità:** nessun `unwrap`/`expect`/`panic!`/`todo!` nuovo in `src/`. Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, in due chiamate. Mai `cargo fmt --all` senza `--check`: `rustfmt --edition 2024 <file>` sui file toccati. Script: `bash -n`.
- **Test:** solo `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p <crate> <filtro>`, in primo piano. Mai in background, mai due giri insieme. `--all` solo nel Task 13. Test nuovi come moduli di `tests/it/main.rs`. Con «path must be shorter than SUN_LEN»: `RUSTC_WRAPPER=` davanti.
- **Pulizia:** `cargo clean` fra un task e l'altro se `target/` supera ~300 GB, mai durante una compilazione. Non toccare container `duskterm-*`, `yggdrasil-demo*`, il pool `yggdrasil-test-mongo-*`. Mai `pkill -f` né attese con `pgrep -f`.
- **UI:** solo componenti rust-ui alla lettera.
- **Prove end-to-end:** solo i task che toccano `packaging/test/in-container-test.sh` o le rotte di login (Task 6, Task 12): `packaging/install-test.sh debian-12`, poi alpine-3.22, in sequenza.

## Review Focus

1. **Autorizzazione dopo il Task 1:** un utente senza il permesso aggiuntivo non vede le parti protette (chiamate in corso, rotte, IVR). Pagine e server function si comportano come prima, rifiuti e 403 compresi. Copertura: `ui_server_fn_access`, `ui_call_apps`, `ui_routes`.
2. **Configurazione non scritta (Task 3):** se il testo non cambia, Asterisk non si ricarica. Il primo avvio però scrive sempre. Se un file manca su disco ma il testo «non è cambiato», si riscrive comunque.
3. **CDR con eventi Varset a raffica (Task 4):** i segnali live (`Ended`, `compare`) restano gli stessi con e senza il salto di `peek`. Test di equivalenza su tutte le fixture JSONL.
4. **Webhook sotto carico (Task 2):** il conteggio delle consegne in attesa resta uguale prima e dopo la nuova aggregazione, compreso il limite delle pending.
5. **Login dopo la rimozione delle rotte form (Task 6):** install-test e test Rust ottengono i cookie dalle server function `/api/tenant_login` e `/api/platform_login`. Una richiesta a `POST /{t}/login` risponde come una rotta inesistente.

---

### Task 1: Autenticazione della UI senza N+1 (S1-01, S1-02, S1-05, S1-06, S1-07, S1-10)

**Files:** `crates/yggdrasil-server/src/{ui_manage.rs,ui_auth.rs,auth.rs,login.rs,cti_routes.rs,tenant.rs}`, tutti gli `ui_*.rs` che chiamano `also_allowed`, `user_call`, `tenant_call`, `tenant_admin`, `require_platform`.

**Interfaces (Produces):**
- `TenantPrincipal` ha in più `username: String`. `tenant_principal` non rilegge l'utente: `authenticate_tenant` non fa più il secondo `User find_one`.
- `ui_manage::tenant_guard(tenant: &str, required: Option<RequiredPermission>) -> Result<TenantGuard, ServerFnError>`, con `pub struct TenantGuard { pub state: AppState, pub ctx: TenantContext, pub principal: TenantPrincipal }`. Ha i metodi `allowed(&self, RequiredPermission) -> bool`, puro (`check_permission(&principal.roles, principal.elevated, req)`), `actor(&self) -> Actor` e `user_id(&self) -> &str`. Sostituisce `user_call` (4 copie), `tenant_call` (×4), `tenant_admin`, `require_tenant`/`require_platform` di `ui_manage` e le 8 varianti `require_tenant_*` di `ui_auth.rs:3372-3505`, dove la semantica coincide. `require_web_cti` resta, appoggiata su `tenant_guard`.
- `also_allowed` scompare: i chiamanti usano `guard.allowed(..)`. `Visibility::of` prende `&TenantGuard`.
- `tenant::active_tenant(state, slug) -> Result<Tenant, ActiveTenantError>`, spostata da `login.rs:215` e usata da `authenticate_tenant` e `cti_routes::authorize`.
- `require_platform` legge prima `PlatformAdminId` dalle estensioni della richiesta messe dalla guardia (`ui_auth.rs:3758`). Solo se manca rifà `authorize_platform`.
- Helper in `ui_manage.rs`: `unix_seconds(DateTime) -> i64` (con `div_euclid`; corregge `ui_firmware.rs:55`), `non_empty(&str) -> Option<String>`, `first_rejected`, `fail(ServiceError) -> ServerFnError`. Le copie locali di S1-10 si rimuovono. I due `cursor` restano separati, perché la semantica è diversa, con un commento ciascuno.

- [x] **Passo 1:** test nuovo `it::ui_auth_reads::ivr_get_authenticates_once`. Conta le operazioni Mongo con il `CommandMonitor` del driver: un `find` su `users` per richiesta a `ivr_get`. Prima della modifica fallisce (ne fa ≥ 9).
- [x] **Passo 2:** `username` in `TenantPrincipal` ed eliminazione della seconda lettura (S1-02).
- [x] **Passo 3:** `TenantGuard` e migrazione di tutti i chiamanti (S1-01, S1-05). `Visibility::of`, `choices` e `refused` in `ui_call_apps.rs`, più `ui_routes.rs`, senza I/O aggiuntivo.
- [x] **Passo 4:** `active_tenant` in `tenant.rs` (S1-07), `require_platform` con `PlatformAdminId` (S1-06) e helper comuni (S1-10).
- [x] **Passo 5:** `test.sh -p yggdrasil-server ui_` e `test.sh -p yggdrasil-server ui_server_fn_access`, verdi; il test del Passo 1 passa.
- [x] **Passo 6:** fmt, clippy e commit `refactor: autenticazione della UI una volta per richiesta`.

### Task 2: Percorsi caldi di MongoDB (S2-01, S2-09, S2-10, S3-03, S3-04, S3-07, S3-06, S1-08, S1-03)

**Files:** `yggdrasil-auth/src/user.rs` (indici), `server/src/webhooks/{store,dispatch}.rs`, `services/webhooks.rs`, `security/check.rs`, `cdr/writer.rs`, `recordings/{mod,purge}.rs`, `voicemail/notify.rs`, `yggdrasil-telephony/src/voicemail.rs`, `events/pipeline.rs`, `lifecycle.rs`, `ui_dashboard.rs`, `ui_platform.rs`, `services/platform_trunks.rs`, `yggdrasil-telephony/src/trunk.rs`.

**Interfaces (Produces):**
- Indice `{webhook_id: 1, status: 1}` su `webhook_deliveries`, creato insieme agli altri (`user.rs:305-327`).
- `webhooks::store::count_pending_many(coll, ids: &[ObjectId]) -> Result<HashMap<ObjectId, u64>>`: una sola aggregazione `$match`+`$group`. Il dispatcher la chiama una volta per evento; `list_webhooks` una volta per pagina. `count_pending` resta solo dove serve un id singolo.
- `services::webhooks`: per controllare che l'applicazione esista si usa `applications::find_app` più i grants, non `get_application` (S2-10).
- `security/check.rs:1354`: aggiungere `.projection(doc!{"_id": 1})`.
- `cdr::numbers::TenantNumbers` (file nuovo `cdr/numbers.rs`): `async fn load(db: &Database, slug: &TenantSlug) -> Result<TenantNumbers>` e `fn classify(&self, number: &str) -> Party`. Sostituisce i due blocchi di `writer.rs:253-336` e `recordings/mod.rs:235-298`, con un solo `push_unique`. Niente cache in questo task: l'estrazione basta a togliere la copia. La cache con TTL resta fuori, per il rischio di dati stantii.
- Segreteria: `voicemail::notified_keys(db, keys: &[String]) -> Result<HashSet<String>>` (un `find {$in}`); insert solo dei mancanti. Su evento inotify, `scan_mailbox(slug, mailbox)` della sola casella del percorso ricevuto; la scansione completa resta ogni 60 s.
- Purge delle registrazioni: rimozioni dei file in `spawn_blocking`, poi `delete_many({_id: {$in: batch}})` a blocchi di 500. Orfani con `find({file: {$in: chunk}})` a blocchi di 500, invece di un `count_documents` per file.
- `events::pipeline`: il canale porta `Arc<CallEvent>` (decisione 5). Il fan-out verso i 4 consumatori clona l'`Arc`; i consumatori leggono per riferimento.
- `ui_dashboard`: `count_documents` per code, rotte e trunk (con filtro dove serve), proiezioni sugli interni, `tokio::try_join!` sui riquadri.
- `ui_platform::platform_ip_trunks`: un'istantanea `HashMap<TenantSlug, Vec<Trunk>>` letta una volta. `trunk::host_holders(snapshot, host) -> Vec<..>` è pura ed estratta da `ensure_host_available`, che la usa a sua volta.

- [x] **Passo 1:** test d'equivalenza `it::webhooks_delivery::pending_count_matches_per_webhook` (aggregazione e conteggio singolo danno gli stessi numeri su 3 webhook con stati misti), poi indice e `count_pending_many`. Infine S2-09 e S2-10.
- [x] **Passo 2:** `TenantNumbers`. I test esistenti `it::cdr_writer` e `it::recordings` restano verdi senza modifiche.
- [x] **Passo 3:** segreteria. Test `it::voicemail_notify::rescan_inserts_only_new`: due scansioni sugli stessi 3 messaggi danno 3 insert, non 6 tentativi, contando con il `CommandMonitor`.
- [x] **Passo 4:** purge delle registrazioni (i test `it::recordings_purge` restano verdi).
- [x] **Passo 5:** `Arc<CallEvent>` (i test `it::events_calls` e `it::cdr_*` restano verdi).
- [x] **Passo 6:** dashboard e trunk di piattaforma. Test d'equivalenza `host_holders_matches_ensure_host_available` su 3 tenant con host in conflitto, approvati e no.
- [x] **Passo 7:** test filtrati sui moduli toccati, fmt, clippy e commit per passo.

### Task 3: Rigenerazione della configurazione (T-01, T-02, T-12)

**Files:** `yggdrasil-telephony/src/config_gen.rs`, `config_gen_recording.rs`, `config_gen_voicemail.rs`, `server/src/services/mod.rs`, `server/src/lifecycle.rs`.

**Interfaces (Produces):**
- `load_tenant`: letture indipendenti con `tokio::try_join!`; i tenant con `futures::future::try_join_all`. Ordine dell'output invariato: si ordina come oggi dopo il join.
- Scrittura: tutta la fase di I/O (`write_atomic`, `write_temp`, `ensure_dir`, `voicemail.conf`) dentro un solo `tokio::task::spawn_blocking`.
- `fn unchanged(path: &Path, new: &str) -> bool`: confronta con il file su disco ignorando **solo** la prima riga di `extensions.conf` (quella con `now`). Un file non si riscrive se è invariato. Il reload di Asterisk parte solo se almeno un file è cambiato. Se un file manca su disco, conta come cambiato.
- Accorpamento: `regenerate_and_reload` con single-flight. Se una rigenerazione è in corso, chi arriva aspetta la successiva, che parte una volta sola per tutti quelli in attesa. Ogni chiamante riceve l'esito di una rigenerazione partita **dopo** la sua richiesta.
- `lifecycle.rs`: un solo `AriClient` e un solo URL `ws://…/ari/events`, clonati nei 5 punti.

- [x] **Passo 1:** test `it::config_gen::unchanged_config_skips_reload`: due generazioni consecutive senza modifiche danno un solo reload, contato dal supervisore finto. Test `it::config_gen::missing_file_is_rewritten`.
- [x] **Passo 2:** letture concorrenti e `spawn_blocking`. Gli snapshot `insta` di `it::config_gen` restano identici.
- [x] **Passo 3:** confronto prima di scrivere e reload condizionato.
- [x] **Passo 4:** single-flight. Test `it::services_regenerate::concurrent_requests_coalesce`: 10 richieste concorrenti danno al più 2 generazioni, e ognuna vede l'ultima modifica.
- [x] **Passo 5:** `AriClient` unico. Test `-p yggdrasil-telephony config_gen` e `-p yggdrasil-server lifecycle`, fmt, clippy e commit.

### Task 4: CDR (S3-01, S3-02, S3-10, struttura di `collector.rs`)

**Files:** `server/src/cdr/collector.rs` → `cdr/collector/{mod.rs,names.rs,markers.rs,tests.rs}`, `cdr/writer.rs`, `calls/reconcile.rs`, `events/calls.rs`, `yggdrasil-telephony/src/config_gen.rs` (più il nuovo `context_names.rs`).

**Interfaces (Produces):**
- `yggdrasil_telephony::context_names`: `pub fn tenant_of(context: &str) -> Option<TenantRef>` e `pub fn parse(context: &str) -> Option<ContextKind>`. Gestiscono anche i nomi accorciati con hash (20 cifre esadecimali). Le funzioni `dial_leg_context`, `c2c_ring_context` e `context_name` vengono spostate lì e riesportate da `config_gen`. Collector, writer e reconcile usano solo questo modulo.
- `OpenCall` ha in più `version: u64`, incrementato da ogni modifica che può cambiare l'istantanea. `CallTracker` memorizza l'ultima versione vista per chiave e chiama `peek` solo se la versione è cambiata.
- `RawStep.kind: StepKind` e `outcome: StepOutcome`, enum. La stringa nasce solo in `to_step`, identica a oggi.
- Test inline spostati in `collector/tests.rs`; parser dei nomi in `names.rs`; gestori dei marcatori (oggi alle righe 2132-2290) in `markers.rs`. Nessuna modifica di logica in questo spostamento.

- [x] **Passo 1:** spostamento meccanico dei file, in un commit a sé; i 110 test del collector restano verdi.
- [x] **Passo 2:** test `context_names::round_trip` su ogni generatore, con un nome lungo e accorciato, poi il modulo. Il test `c2c_tenant_of_hashed_context` fallisce prima e passa dopo.
- [x] **Passo 3:** `version` e salto di `peek`. Test `peek_skipped_signals_equal`: su tutte le 12 fixture JSONL, i segnali con il salto sono uguali a quelli calcolati a ogni evento.
- [x] **Passo 4:** `StepKind`/`StepOutcome`. I documenti salvati restano identici, verificati dai test esistenti di `cdr_writer`.
- [x] **Passo 4b:** `Collector::apply` e il tracker degli eventi live prendono `&CallEvent` (o `Arc<CallEvent>`): niente più `unwrap_or_clone` per evento (residuo di S3-06 dal Task 2). Test `cdr_*` ed `events_calls` verdi.
- [x] **Passo 5:** test `-p yggdrasil-server cdr` e `-p yggdrasil-telephony context_names`, fmt, clippy e commit.

### Task 5: Fixture e helper dei test (S2-04, V-02, V-05, V-06 guardia, V-10, V-11 commenti)

**Files:** `server/src/tenant.rs`, i 169 punti con `contacts_lookup: Default::default()`, `server/tests/it/common/{mod.rs,ui.rs}`, `yggdrasil-testkit/src/lib.rs`, `tui/tests/it/{main.rs,common.rs}`, gli 11 `tests/it/main.rs`.

**Interfaces (Produces):**
- `AppState::for_tests(mongo: MongoHandles) -> AppState` sotto `#[cfg(any(test, feature = "test-fixtures"))]`. I letterali diventano `AppState { campo: x, ..AppState::for_tests(m) }` oppure la sola chiamata. I punti di produzione (`nightly.rs:104`, `setup.rs`, `backup/ops.rs`) usano un costruttore non di test, `AppState::new(..)`, se il letterale è in codice di produzione.
- `server/tests/it/common/ui.rs`: `signed_cookie(name, value)`, `platform_cookie`, `add_tenant`, `user_with`, `login_session_cookie`, `tenant_db`, ognuno nella forma della copia più diffusa. Le varianti si coprono con parametri, non con nuove copie.
- `yggdrasil_testkit::free_port() -> u16` e `yggdrasil_testkit::assert_all_test_files_compiled(manifest_dir: &Path, main_rs: &str, separate: &[&str])`. `TestMongo` resta duplicato (V-06: ciclo con `yggdrasil-db`).
- `tui/tests/it/common.rs`: `press`, `env`, `screen`, `type_text`, `open`, `json`, `ops`, `login`.
- V-10: `start_paused`/`time::advance` in `voicemail_notify` e `call_services_conference`, solo dove i timer sono di tokio.
- V-11: commenti «MongoDB con testcontainers» corretti nei 12 file.

- [x] **Passo 1:** `AppState::for_tests` e sostituzione dei 169 letterali.
- [x] **Passo 2:** `common/ui.rs` e migrazione dei file di `server/tests/it`.
- [x] **Passo 3:** testkit (`free_port`, guardia) e i 4 test del supervisore.
- [x] **Passo 4:** `common.rs` della TUI.
- [x] **Passo 5:** V-10 e V-11.
- [x] **Passo 6:** `test.sh -p yggdrasil-tui`, `-p yggdrasil-server ui_`, `-p yggdrasil-server api_v1`, `-p yggdrasil-asterisk-supervisor`, verdi. Fmt, clippy e commit per passo.

### Task 6: Obsoleti e dipendenze (§4, §5 del report, decisione 4)

**Files:** `yggdrasil-telephony/src/provisioning/poly.rs`, `server/src/calls/mod.rs`, i file della UI di U-08, `packaging/test/sipp/spike-*`, `packaging/test/in-container-test.sh`, `server/src/{app.rs,login.rs,platform_auth.rs}`, i test che usano `POST /{t}/login`, `yggdrasil-acl/Cargo.toml`, `yggdrasil-ui/Cargo.toml`, `asterisk-supervisor/Cargo.toml`, i `Cargo.toml` con `tokio`/`tower`/`rustix` scritti in chiaro.

- [x] **Passo 1:** rimuovere `poly::master_file` (T-13) e `calls::wait_reply` (S3-08: i test passano a `reply_within`). Marcare `CallRegistry::by_linkedid` e `ServicesShared::is_attached` con `#[cfg(any(test, feature = "test-fixtures"))]`, se usati solo dai test.
- [x] **Passo 2:** U-08. Prima `grep` dei valori delle costanti nei test `texts_match_spec`; si rimuovono solo quelle senza riferimenti, anche per valore. `MOBILE_DELAY_HINT` si rimuove insieme al commento.
- [x] **Passo 3:** rotte form (decisione 4). Rimuovere da `app.rs` `POST /{t}/login|logout` e `/platform/login|logout`, poi gli handler e gli helper rimasti senza uso (`session_token`, `pub use INVALID_CREDENTIALS`). I 4 corpi di logout si riducono a quello delle server function (S1-12). I test Rust ottengono il cookie con `POST /api/tenant_login` e `/api/platform_login`: helper in `common/ui.rs` del Task 5. `in-container-test.sh:2204-2210` passa alle server function. Test nuovo `it::login::form_routes_are_gone`: `POST /acme/login` → 404 o 405, come qualunque rotta inesistente.
- [x] **Passo 4:** script e spike. Rimuovere `vk_count`, `tr_closed_section`, `f4c_code` (V-03b) e gli 8 spike di V-07 (`spike-recordings`, `-voicemail`, `-services`, `-security`, `-tls`, `-tftp-pnp`, `-contacts`, `-webrtc`); aggiornare i riferimenti in `packaging/README.md` e nei docstring dei `.py` rimasti. Un solo Dockerfile per `spike-stasis-calls`, `-call-commands` e `-presence-dnd`. `adopt-loose-tests.py` e `clean-test-containers.sh` restano. `docs/progress/plans/.gitkeep` resta.
- [x] **Passo 5:** dipendenze (§5). Rimuovere `http` da acl e `leptos_axum` da ui. Centralizzare `asterisk-supervisor` (`workspace = true`), `tokio` nelle dev-dependencies, `tower` e `rustix`. **Non** toccare crate segnaposto, voci workspace inutilizzate e `muspell` (decisione 1).
- [x] **Passo 6:** lint extra di clippy (§5). Correggere `redundant_clone`, `needless_collect`, `unnecessary_wraps` e `implicit_clone` elencati nel report, con `cargo clippy --fix` crate per crate e revisione del diff. Non si aggiungono i lint alla configurazione.
- [x] **Passo 7:** `test.sh -p yggdrasil-server login`, `-p yggdrasil-ui`, `-p yggdrasil-telephony provisioning`, verdi; `bash -n` sullo script; `install-test.sh debian-12` con `E2E_SECTIONS` che comprenda la sezione 16 del login, poi alpine-3.22. Fmt, clippy e commit per passo.

### Task 7: Duplicazione strutturale del server (S2-02, S2-03, S2-05, S2-06, S2-07, S2-08, S3-05, S3-09, S3-11, S3-12, S1-09, S1-11, S1-12, S1-13, S1-14)

**Interfaces (Produces):**
- `services::contacts_common` (o `contacts/common.rs`): gli 8 helper, più `import_csv` e il CRUD generici su `trait ContactScope { fn store(..); fn limits() -> Limits; fn audit(..) }`, con due impl (shared e personal).
- `services::tokens_common`: `authenticate_bearer<T: TokenDoc>(state, slug, raw, kind) -> Result<(TenantSlug, Database, T)>`, `touch_last_used(coll, key, id)`, `validate_label(Option<&str>) -> Result<Option<String>, ServiceError>`. La regola è quella della spec dei token personali: `None` → `None`; dopo il `trim`, vuota o oltre 60 caratteri → 422 `validation` su `label` (decisione 6). La UI delle applicazioni manda `None` se il campo è vuoto. Si verifica e, se serve, si allinea.
- `yggdrasil_db::list_tenant_slugs`/`list_active_tenants` usate in `tenant_migrations.rs` e `personal_contacts.rs` (S2-05). Il ramo `InvalidSlug` che ferma l'avvio resta.
- S2-06: niente `get` dopo `update` dove il dominio non normalizza. Va verificato modulo per modulo, guardando la funzione `update_*` di telephony.
- `ServiceError::invalid(field, msg)`, `services::page::Page::from_overfetch(vec, limit, key)`, `V1Tenant::audit(action, subject)`, `ListQuery::page()`/`From`, `ApiError::not_found(msg)` più `impl From<ServiceError> for ApiError`, un solo `rfc3339` in `api_v1` (si verifica il formato di `sip_tls.rs:170` e lo si lascia se diverso, con un commento), un solo `now_ms`, un solo `hex` senza `format!` per byte (in `yggdrasil-tools`, se già dipendenza; altrimenti in `server/src/util.rs`).
- S2-08: `publish_at` destruttura `TenantEvent` (niente clone); serializzazione fuori dal lock; frame full e masked precostruiti nel `PublishedEvent`, condivisi dai subscriber.
- S3-05: `calls_common::SessionRegistry<E>` e `retry_with_backoff(start, max, f)`, usati da `calls/` e `call_services/`.
- S3-09: `tui_channel::json(value, what)` e `TenantContext::new(&state, slug)`.
- S3-11: `SEEN` e `LOCKS` di `voicemail/spool.rs` limitati (LRU da 4096, oppure rimozione della voce a fine operazione). `allow_open` pulisce solo la voce dell'utente.
- S3-12: un solo `lock_unpoisoned(&Mutex<T>)` nel crate. Validazione del MAC solo con `Mac::parse`. `sip_tls` con un `Mutex<State>`.
- S1-09: `as_str()` e `FromStr` sugli enum di telephony, allineati a serde, con test `as_str_matches_serde` per ogni enum. Le copie locali di `ui_*.rs` si rimuovono.
- S1-11: `cdr_filter` unico in `ui_cdr.rs`, usato da `panel_files.rs`; costante `PERSONAL_DATA_LETTURA` unica.
- S1-13: varianti `ServiceError::PasswordUnchanged`, `TokenLimit`, `ExternalClassRequired` al posto del confronto sul testo.
- S1-14: un handler `embedded_asset(prefix)` per i 5 di `ui.rs`.

- [x] **Passo 1:** S2-02 contatti. `it::contacts*` e `it::personal_contacts*` restano verdi.
- [x] **Passo 2:** S2-03 token, con il test `empty_label_rejected_for_both`. È un'eccezione dichiarata: cambia la risposta delle applicazioni con `label: ""`.
- [x] **Passo 3:** S2-05, S2-06, S2-07.
- [x] **Passo 4:** S2-08 bus. I test `it::events_*` restano verdi.
- [x] **Passo 5:** S3-05, S3-09, S3-11, S3-12.
- [x] **Passo 6:** S1-09, S1-11, S1-12 (helper rimasti), S1-13, S1-14.
- [x] **Passo 7:** test filtrati per ogni modulo toccato, fmt, clippy e commit per passo.

### Task 8: Duplicazione in telephony (T-03…T-11, T-18)

**Interfaces (Produces):**
- `provisioning::xml::xml_text(&str) -> String`: filtra i caratteri di controllo e fa l'escape in una passata. `xml_escape` passa da `snom.rs` a `provisioning/xml.rs`.
- `yggdrasil_acl::seed::{grant_modules(db, &[(slug, Module, Level)]), revoke_modules(db, &[Module])}`. I 13 passi restano con numero di versione e descrizione invariati.
- `yggdrasil_db::collect_sorted::<T>(coll, filter, sort)`, oppure `try_collect`, per i 20 cicli di T-05.
- `config_gen::desk_check_steps(slug, who, label) -> Vec<Step>` e `telephony::astdb` con `family_at(slug)`, `family_hotdesk(slug)` e le altre famiglie usate dal server: tutte le stringhe delle chiavi AstDB passano da lì, anche nel server.
- `provisioning::tz::{offsets_jan_jul(zone), offset_now_secs(zone)}`.
- `GeneratedFile::xml(body)` e `GeneratedFile::text(body)`.
- `trunk::order_by_cost(&[&Trunk]) -> Vec<usize>` (indici). Niente clone in `group_orders`.
- `exten_block_into(&mut String, ..)` con `write!`; intestazione del dialplan scritta prima nel buffer; `#![warn(clippy::format_push_string)]` nel crate.
- `references::uses`: letture con `try_join!`, `sort_by_cached_key`, nomi spostati e non clonati, parametro `skip_inbound: bool` per `destination_blockers`.
- T-18: `yggdrasil_tools::random_token(bytes) -> String` per le 4 copie (se `tools` non è già dipendenza dei crate, si aggiunge con `workspace = true`); `app_token` hex senza `format!` per byte; blocco «premi 1» in un helper condiviso fra ring group e follow-me.

- [x] **Passo 1:** T-03, T-07, T-08 (provisioning). Gli snapshot `insta` restano invariati.
- [x] **Passo 2:** T-04 seed. Test esistenti dell'ACL verdi; test nuovo `seed_versions_unchanged`, che confronta numero e descrizione di ogni passo con l'elenco attuale.
- [x] **Passo 3:** T-05, T-06. Dialplan identico byte per byte (snapshot).
- [x] **Passo 4:** T-09, T-10, T-11. Snapshot invariati; i test di `routing` restano verdi.
- [x] **Passo 5:** T-18 e T-17 (il parsing dei due `fake_asterisk` condiviso con `#[path]`).
- [x] **Passo 6:** `test.sh -p yggdrasil-telephony`, `-p yggdrasil-acl`, `-p yggdrasil-server presence hotdesk`, fmt, clippy e commit per passo.

### Task 9: UI (U-01…U-06, U-09…U-12, U-14, U-15, U-07 dopo la decisione 2)

**Interfaces (Produces):**
- `manage::RowList<T: Clone + Serialize + 'static>`: `new(initial: Vec<T>)`, `add(T)`, `remove(id)`, `payload() -> String`, `changed() -> Signal<bool>`. Il componente `RepeatableRows` usa `<For key=id>`. Le 8 pagine di U-01 migrano.
- `pages::mod`: `go(path)`, `ActionError`, `ConfirmActionDialog { title, description, action: Action<(), Result<(), ManageError>>, done_href }`. `RevokeTokenDialog` usa `ConfirmActionDialog`.
- `manage::TextInput` unico (U-03).
- `Polled::current(&self) -> Signal<Option<T>>`; `last_valid` aggiornato senza un doppio clone (U-04).
- U-05: il dettaglio dell'interno usa il primo valore del poll come `detail`, quindi una sola chiamata al caricamento. Server function nuova `extension_status(tenant, id) -> ExtensionStatus { registration, calls, active_calls, devices }` per il poll.
- U-06: la chiave del `<For>` in `ListGrid` diventa `row_key` più un hash da `#[derive(Hash)]` sulle righe, non più `format!("{row:?}")`. La paginazione lato server degli elenchi grandi **non** fa parte di questo piano: cambierebbe il comportamento e richiede una spec.
- `manage::{WarningAlert, DestructiveAlert}` con le classi di oggi, uniformate sulla variante `/60`. I 17 contenitori `rounded-md border p-3` passano a `Card` (U-09, U-10). È un'eccezione dichiarata: piccole differenze visive.
- `utils::clock(seconds) -> String`: `m:ss` sotto l'ora, `h:mm:ss` sopra. È un'eccezione dichiarata: cambia il testo della CTI e delle app oltre i 60 minuti (U-11).
- `tab_of(TABS, value, allowed)`, `state_badge`, `when`, `status_badge`, `query_string(&[(k, v)])` e un solo `notice(Option<String>)` (U-12).
- U-14: `OnceResource` dove la risorsa non ha dipendenze, verificando SSR e idratazione con i test `render_*`.
- U-15: un `Memo<HashMap<id, bool>>` condiviso.
- U-07: **in attesa della decisione 2.** Raccomandazione: rimuovere solo `use_theme_mode.rs`, con la sua riga in `rust-ui.lock`. `data_grid.rs`, `use_virtual_scroll.rs` e `use_cell_edit.rs` restano come vengono dal registro.

- [x] **Passo 1:** U-02, U-03, U-12 (helper e dialoghi).
- [x] **Passo 2:** U-01 (`RowList`).
- [x] **Passo 3:** U-04, U-05, U-06.
- [x] **Passo 4:** U-09, U-10, U-11.
- [x] **Passo 5:** U-14, U-15, U-07.
- [x] **Passo 6:** `test.sh -p yggdrasil-ui`, `-p yggdrasil-server ui_extensions` e `no_raw_controls`, `rust_ui_lock`, verdi. Fmt, clippy e commit per passo.

### Task 10: Inventario dei permessi (S1-04)

**Interfaces (Produces):**
- Macro `ui_server_fn!(path: "/api/x", access: Tenant(PERM) | Platform | ..., op: "ui.manage.x", probe: ..)`. Genera la voce di `UI_SERVER_FNS` e, per `Tenant(PERM)`, il `inventory::submit!{PermissionDeclaration}`, con `route` = `"POST " + path` e `module`/`level` presi da `PERM`.
- Test nuovo `ui_server_fns_match_declarations`: ogni voce `Tenant(_)` ha esattamente una `PermissionDeclaration` con la stessa operazione e la stessa rotta, e viceversa.

- [x] **Passo 1:** test di corrispondenza sul codice attuale (deve passare, o mostrare derive già presenti: si correggono e si annotano nel log).
- [x] **Passo 2:** macro e migrazione delle circa 311 voci, file per file.
- [x] **Passo 3:** `test.sh -p yggdrasil-server ui_server_fn_access`, `api_v1_inventory`, `ui_auth`, verdi. Fmt, clippy e commit.

### Task 11: Tipi condivisi fra server, UI e TUI (V-01, U-13, decisioni 7 e 8)

- [x] **Passo 1:** spec `docs/superpowers/specs/2026-12-15-shared-wire-types-design.md`, scritta con `superpowers:brainstorming` insieme all'utente. Crate nuovo e separato `crates/yggdrasil-wire` (decisione dell'utente del 2026-12-14: non `yggdrasil-shared`), solo serde, compilabile in WASM. Contenuto: criteri per unire una struct, conversioni che restano, migrazione per moduli. Si parte dal censimento delle 298 struct di `yggdrasil-ui/src/server` e dei 48 tipi della TUI, divisi fra gemelli esatti, gemelli con conversione e tipi propri.
- [x] **Passo 2:** piano dalla spec (`superpowers:writing-plans`), con i suoi task. Si aggiungono a questo piano come sotto-caselle.
- [x] **11.W1:** crate `yggdrasil-wire`, `Timestamp`, nucleo del MAC, prove di invarianza (piano `docs/superpowers/plans/2026-12-15-shared-wire-types.md`, Task W1).
- [x] **11.W2:** dominio telefoni, V-01 (Task W2).
- [x] **11.W3:** file dei telefoni, tasti, firmware, provisioning (Task W3).
- [x] **11.W4:** segreteria, registrazioni, conferenze (Task W4).
- [x] **11.W5:** test di contratto della TUI (Task W5).
- [x] **11.W6:** gemelli UI-server e involucri (Task W6).

### Task 12: Script e CI (V-03, V-04, V-08)

- [x] **Passo 1:** V-03. Helper generici `v_get`, `v_login`, `v_v1`, `v_call` con il prefisso come primo argomento; le copie `f4*_*` si sostituiscono. Il polling CDR condiviso resta dinamico per `ct_cdr_*_once`.
- [x] **Passo 2:** V-04. Si rimuovono solo i `sleep` subito dopo un `wait_for` riuscito; le attese negative restano. Ogni rimozione si annota nel log.
- [x] **Passo 3:** V-08. Cache di `~/.cargo` e `target` nella CI con un'action fissata per SHA; nextest a versione fissata in `packaging/versions.env`.
- [x] **Passo 4:** `bash -n`, poi `install-test.sh debian-12` completo e alpine-3.22, in sequenza. Commit.

### Task 13: Chiusura

- [x] **Passo 1:** `flock … packaging/dev/test.sh --all`, una volta, verde.
- [x] **Passo 2:** rilanciare il clippy con i lint extra del report: nessun nuovo `redundant_clone`, `needless_collect` o `unnecessary_wraps`.
- [x] **Passo 3:** aggiornare `docs/audit-codice-2026-12-14.md` con lo stato di ogni finding (fatto, saltato con motivo, rimandato al Task 11).
- [x] Revisione finale, giro di correzioni: I-1 (insert_cdr in tui_channel/tui_contract)
- [x] Revisione finale: M-1 envelope_tail senza panic sulla stringa vuota
- [x] Revisione finale: M-2 origin_extension con slug che finisce in -cnam
- [x] Revisione finale: M-3, M-4, M-5 (link di doc, blocchi OnceResource, nota su insert_cdr)
- [x] Revisione finale: voce nel JOURNAL (flake TLS e bomba TTL dei CDR)
- [x] Revisione finale: fmt, clippy, check, test mirati verdi
- [ ] **Passo 4:** archiviare il ledger SDD in `.superpowers/archive/sdd-2026-12-14-audit-cleanup` e spuntare le caselle rimaste.
