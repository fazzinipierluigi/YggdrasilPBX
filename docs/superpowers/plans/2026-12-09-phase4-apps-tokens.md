# Applicazioni, token e prime risorse della v1 (Fase 4, pezzo 2) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** applicazioni del tenant con permessi granulari senza scalata, token con hash mostrati una volta (rotazione, scadenza, ultimo uso, revoca) da API v1, pannello e TUI; ingresso Bearer nella v1 con limitazione di frequenza (429) e token sbagliati contati dal rilevamento delle intrusioni; rubrica condivisa, contatti e scelte personali, storico chiamate e chiamate attive migrati nella v1, rotte REST vecchie tolte (salvo cinque rotte interne del pannello); prova end-to-end `f4b` e sezioni 16x convertite.

**Architecture:**
- **Dominio**: `crates/yggdrasil-auth/src/app_token.rs` (forma, hash e lettura del token, documenti, migrazione 4), `crates/yggdrasil-acl/src/{module.rs,seed.rs,grants.rs,permission.rs}` (modulo `Applications`, seed 10, moduli concedibili, `PanelRoute`).
- **Regole**: `crates/yggdrasil-server/src/services/{applications.rs,api_limits.rs,active_calls.rs,page.rs}` e le pagine a cursore in `services/{contacts.rs,personal_contacts.rs,cdr.rs}`; v1, pannello e TUI chiamano solo questi.
- **v1**: `api_v1/extract.rs` (`V1Caller`, `V1User`, Bearer, limiti), rotte nuove in `api_v1/{applications.rs,credential.rs,contacts.rs,personal.rs,cdr.rs,calls.rs}`; `panel_files.rs` per le cinque rotte interne del pannello; via `contacts/rest.rs`, `personal/rest.rs`, `cdr/rest.rs` e il router di `active_calls.rs`.
- **UI e TUI**: testi in `crates/yggdrasil-ui/src/applications.rs`; pagine `pages/applications.rs`; server function in `yggdrasil-ui/src/server/applications.rs` e `yggdrasil-server/src/ui_applications.rs`; TUI in `yggdrasil-tui/src/ui/applications.rs`, `protocol.rs`, `yggdrasil-server/src/tui_channel/applications.rs`.

**Tech Stack:** Rust (Axum 0.8, Leptos/rust-ui, ratatui), MongoDB (driver 3.x), `utoipa` 5, `sha2` 0.10 e `rand` già dirette, `subtle` 2.6 (già nel `Cargo.lock`, diventa diretta di `yggdrasil-auth`: unica dipendenza diretta nuova).

**Spec:** `docs/superpowers/specs/2026-12-09-phase4-apps-tokens-design.md` (autorità). Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`. Modello del pezzo precedente: `docs/superpowers/plans/2026-12-08-phase4-users-roles.md`.

## Global Constraints

- **Git**
  - Worktree `.claude/worktrees/phase4-apps-tokens`, branch `feat/phase4-apps-tokens` da `develop` dopo il commit di questo piano. Ogni worktree (anche quelli dei task paralleli) ha il proprio `target/` (mai `CARGO_TARGET_DIR` condiviso); `target/site` è una copia vera (`cp -a`), mai un collegamento.
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - Nessun push. A fine branch, merge locale in `develop`. Non toccare i file non tracciati `uas.out`, `uas.pid`, `.superpowers/` del checkout principale.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; campi JSON e codici d'errore esattamente come nei Valori.
- **Ricerche:** quelle strutturali (dove è definita o chiamata una funzione) con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità del codice**
  - Nessun `unwrap`/`expect`/`panic!`/`todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings` puliti, in due chiamate separate.
- **Test**
  - **Solo** con `packaging/dev/test.sh -p <crate> <filtro>` (per il server i test d'integrazione sono moduli di `crates/yggdrasil-server/tests/it/`; un file nuovo si registra in `tests/it/main.rs`). `--all` una volta sola, a fine pezzo (Task 10).
  - Mai test in background, mai due giri di test insieme fra agenti o fra worktree (il pool MongoDB è condiviso): chi arriva dopo aspetta.
  - Se sccache dà l'errore «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f`: fermare per PID.
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **v1:** ogni rotta v1 nuova sta in `V1_ROUTES`, ha il suo `#[utoipa::path]` in `ApiDoc`, una dichiarazione (`PermissionDeclaration`, `SelfRoute`, `PublicRoute` o `PlatformRoute`) e test 200/401/403 (403 dove la rotta ha un permesso o rifiuta le applicazioni); il test d'inventario (`api_v1_inventory::`) resta verde dopo ogni task che tocca la v1.
- **Servizi:** la logica (regole di concessione, stato dei token, censura dei numeri, pagine a cursore) sta nei servizi condivisi da v1, pannello e TUI; handler v1, server function e operazioni TUI non decidono permessi oltre alla guardia di rotta.
- **Segreti:** il valore del token e il segreto mai in log, audit, `Debug`, messaggi d'errore, query string, backup; escono una sola volta, nel campo `value` della risposta di creazione (v1, server function, operazione TUI). Nel DB solo `secret_hash`. Confronto a tempo costante.
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli HTML nativi (guardia `crates/yggdrasil-ui/tests/no_raw_controls.rs`). Testi condivisi fra web e TUI nel crate `yggdrasil-ui`; ogni messaggio che arriva al browser in `MANAGE_MESSAGES` (`crates/yggdrasil-ui/src/server/manage.rs`). Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **End-to-end:** la prova nuova è la sezione `f4b` di `packaging/test/in-container-test.sh`, su debian-12 e alpine-3.22; le sezioni convertite restano con gli stessi controlli di oggi.
- **Compatibilità:** cambiano di proposito l'insieme di `self_routes`, `ui_routes_declared`, `public_routes` se tocca, il conteggio di `op_name_is_the_wire_tag_for_every_variant` (221 → 228), il test del seed delle ACL (versione 10), `Module::ALL` (20), i test REST convertiti alla v1 (Task 5 e 6) e il suggerimento CSV della TUI; ogni altro test esistente modificato è un errore. Nessuno snapshot `insta` della configurazione cambia.
- **Valori**

  | Voce | Valore |
  |---|---|
  | modulo | `Module::Applications`, «Applicazioni», descrizione «Applicazioni del tenant e loro token per l'API.»; seed 10: `tenant-admin` Scrittura, `privacy-admin` Nessuno; mai concedibili a un'applicazione: `Users`, `Applications` |
  | applicazione | `id` uuid v4 stringa; `name` 1-60 unico (indice `name_1` su `applications`); `description` ≤ 200; `grants` un modulo al più una volta; `active` default `true`; `created_at`, `updated_at`, `created_by` |
  | token | `yggt_<slug>_<id>_<segreto>`; `<id>` 16 esadecimali minuscoli; `<segreto>` 43 caratteri `[A-Za-z0-9]` da `rand::rngs::OsRng`; prefisso `yggt_<slug>_<id>`; `secret_hash` = SHA-256 esadecimale minuscolo del segreto; `label` ≤ 60; `expires_at` facoltativa e futura; `status` `active` / `expired` / `revoked` |
  | collezioni | `applications`, `app_tokens` (`_id` = id del token, indice `app_id_1`), entrambe in `TENANT_INCLUDED` |
  | limiti | 100 applicazioni per tenant, 5 token attivi per applicazione → 409 `limit_reached`; secchiello 60 richieste, 10 al secondo, ≤ 10.000 token tracciati; `last_used_at` al più ogni 60 s |
  | migrazioni | `USER_MIGRATIONS` v4 (indici); seed ACL v10 (`Applications`) |
  | errori v1 nuovi | `user_required` 403, `token_expired` 401, `token_revoked` 401, `application_disabled` 401, `rate_limited` 429 (con `Retry-After`), `limit_reached` 409, `import_rejected` 422 (con `"rows": [...]` dentro `error`); ogni 401 con `WWW-Authenticate: Bearer` |
  | sicurezza | `Observation::ApiToken(ip)` contata con `RuleId::WebLogin`, sorgente `"api"` (etichetta «API»); contano solo i 401 `unauthenticated` dovuti a un Bearer |
  | audit | `application.create`, `application.update`, `application.disable`, `application.enable`, `application.delete`, `application.token_create`, `application.token_revoke`; soggetto: nome dell'applicazione (token: `<nome>: <id del token>` e l'etichetta); attore di una richiesta con token `applicazione:<id>` |
  | cursori | applicazioni: `name`; contatti: `sort_key` + `_id`; storico: `started_at` (ms) + `_id` decrescenti; chiamate attive: `channel_id`; chiavi composte unite da `\u{1f}` |
  | rotte interne del pannello | `GET /{tenant}/contacts/export`, `POST /{tenant}/contacts/import`, `GET /{tenant}/me/contacts/export`, `POST /{tenant}/me/contacts/import`, `GET /{tenant}/cdr/export` (`PanelRoute`, solo cookie) |
  | e2e | sezione `f4b`, `[f4b]=16c` in `e2e_select`, dopo la `f4a` e prima della 17 |

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (contratti) da solo.
- **Task 2** (servizi delle applicazioni e limiti) e **Task 3** (servizi delle risorse: cursori, storico, chiamate attive) **in parallelo** in worktree separati dopo il Task 1: non toccano gli stessi file; i giri di test non si sovrappongono.
- **Task 4** (ingresso Bearer, rotte delle applicazioni) dopo il Task 2.
- **Task 7** (pannello) e **Task 8** (TUI) **in parallelo** dopo il Task 2 (usano i servizi, non la v1), anche mentre girano i Task 4-6; il Task 7 committa per primo testi condivisi e tipi delle server function (Step 1), il Task 8 parte da quel commit.
- **Task 5** (rubrica e personali nella v1) e **Task 6** (storico e chiamate attive nella v1) **in parallelo** dopo i Task 3 e 4. Toccano entrambi `api_v1/mod.rs` (`V1_ROUTES`, `ApiDoc`, dichiarazioni), `api_v1/extract.rs` (`QUERY_FIELDS`, `BODY_FIELDS`) e `app.rs`: conflitti solo in queste liste, risolti da chi fa il merge per secondo.
- **Task 9** (conversione delle sezioni 16x e `f4a`) dopo i Task 5 e 6, in parallelo ai Task 7 e 8 se ancora aperti.
- **Task 10** (`f4b`, prove complete, `--all`, documenti, merge) alla fine, da solo.

## Review Focus

1. **Token che sopravvive**: una richiesta subito dopo revoca, sospensione, cancellazione dell'applicazione, sospensione del tenant, scadenza (anche con il secchiello o `last_used_at` in memoria). Atteso: 401 al primo uso, nessuna cache dell'esito. Test nel Task 4 (`revoked_token_refused_next_request`, `disabled_app_refused_next_request`, `deleted_app_refused`, `suspended_tenant_bearer_401`, `expired_token_401`).
2. **Applicazione fuori perimetro**: personali, `me`, rotte della piattaforma, rotte interne del pannello, server function, altro tenant con `Yggdrasil-Tenant`, moduli `Users`/`Applications`. Atteso: 403 `user_required`, 401 o 403 `tenant_mismatch`/`forbidden`, mai dati. Test nel Task 4 (`bearer_on_me_403_user_required`, `bearer_on_platform_401`, `bearer_on_server_fn_ignored`, `tenant_header_mismatch_bearer`) e nel Task 5 (`app_cannot_read_personal_contacts`, `api_v1_inventory::every_panel_route_exists_and_refuses_bearer`).
3. **Numeri che il token non deve vedere**: ricerca per numero esterno nello storico senza `PersonalData` (oracolo), export CSV, dettaglio, chiamate attive. Atteso: numeri esterni mascherati, ricerca per numero esterno senza risultati. Test nel Task 3 (`active_calls_masked_without_personal_data`) e nel Task 6 (`app_without_personal_data_sees_masked_cdr`, `cdr_number_search_is_not_an_oracle`, `active_calls_masked_for_app`).
4. **Blocco sbagliato**: forza bruta sui token non bloccata, oppure un token scaduto o revocato che fa bloccare l'IP. Atteso: solo i 401 `unauthenticated` contano (regola `WebLogin`), le reti fidate mai. Test nel Task 1 (`api_token_counts_as_web_login`) e nel Task 4 (`wrong_secret_reported_to_detector`, `expired_or_revoked_not_reported`).
5. **Segreti che escono**: valore del token in `Debug`, log catturato, audit, risposta di dettaglio o elenco, server function o operazione TUI diverse dalla creazione, backup. Test nel Task 1 (`parsed_token_debug_hides_secret`, `backup_ops::tenant_backup_has_token_hash_only`), nel Task 2 (`audit_and_logs_have_no_secret`, `value_only_on_creation`) e nel Task 7 (`token_value_only_in_create_response`).

---

### Task 1: Contratti — modulo e seed 10, token, migrazione 4, `V1Caller`, sicurezza e catalogo

**Files:**
- Modify: `crates/yggdrasil-acl/src/{module.rs,seed.rs,grants.rs,permission.rs,lib.rs}`
- Create: `crates/yggdrasil-auth/src/app_token.rs`; Modify: `crates/yggdrasil-auth/src/{lib.rs,user.rs}`, `crates/yggdrasil-auth/Cargo.toml` (`subtle`), `Cargo.toml` del workspace
- Create: `crates/yggdrasil-server/src/services/{page.rs,applications.rs}` (stub con le firme del Task 2); Modify: `services/{mod.rs,users.rs,error.rs,audit.rs}`
- Modify: `crates/yggdrasil-server/src/api_v1/{extract.rs,error.rs,mod.rs,users.rs,roles.rs,me.rs}`
- Modify: `crates/yggdrasil-server/src/security/{detector.rs,runner.rs,mod.rs}`, `crates/yggdrasil-ui/src/security.rs` (etichetta «API»), `crates/yggdrasil-server/src/backup/catalog.rs`
- Test: unitari in `grants.rs`, `app_token.rs`, `detector.rs`, `catalog.rs`; `crates/yggdrasil-server/tests/it/{tenant_migrations_startup.rs,backup_ops.rs,api_v1_core.rs}`

**Interfaces:**
- Produces (acl): `Module::Applications`; `Module::ALL: [Module; 20]`; `pub fn grantable_to_applications(module: Module) -> bool`; `pub struct PanelRoute { pub route: &'static str, pub reason: &'static str }` con `inventory::collect!`.
- Produces (auth, `app_token`): `pub const APPLICATIONS_COLLECTION: &str = "applications"`, `pub const APP_TOKENS_COLLECTION: &str = "app_tokens"`; `pub struct ApplicationDoc { id: String /* _id */, name, description: Option<String>, grants: Vec<GrantEntry>, active: bool, created_at: DateTime, updated_at: DateTime, created_by: String }`; `pub struct AppTokenDoc { id: String /* _id */, app_id, label: Option<String>, secret_hash: String, created_at, created_by, expires_at: Option<DateTime>, last_used_at: Option<DateTime>, revoked_at: Option<DateTime>, revoked_by: Option<String> }` (`Debug` a mano senza `secret_hash`); `pub struct NewTokenValue { pub id: String, pub value: String, pub secret_hash: String }` (`Debug` senza `value`); `pub fn generate_token(slug: &TenantSlug) -> NewTokenValue`; `pub struct ParsedToken<'a> { pub slug: &'a str, pub id: &'a str, secret: &'a str }` (`Debug` senza il segreto); `pub fn parse_token(raw: &str) -> Option<ParsedToken<'_>>`; `pub fn token_prefix(slug: &str, id: &str) -> String`; `pub fn hash_secret(secret: &str) -> String`; `impl ParsedToken { pub fn matches(&self, secret_hash: &str) -> bool }` (a tempo costante).
- Produces (server): `services::page::{PageRequest, Page<T>, join_key(a: &str, b: &str) -> String, split_key(key: &str) -> Option<(&str, &str)>}` (spostati da `services::users`, che li riesporta); `ServiceError::LimitReached { message: String }` (409, `limit_reached` nella v1); costanti d'audit dei Valori; `ApiError` con `rows: Option<Vec<serde_json::Value>>` e `retry_after: Option<u64>` e i costruttori `user_required()`, `token_expired()`, `token_revoked()`, `application_disabled()`, `rate_limited(secs: u64)`, `import_rejected(rows)`; `WWW-Authenticate: Bearer` su ogni 401.
- Produces (v1): `pub enum V1Caller { Session { principal: TenantPrincipal, token: String }, Application(AppPrincipal) }` con `fn audit_name(&self) -> String` (`user_id` o `applicazione:<id>`), `fn level(&self, module: Module) -> Level` (sessione: effettivo con breakglass; applicazione: `grants`), `fn permits(&self, module: Module, level: Level) -> bool`; `pub struct V1Tenant { pub ctx: TenantContext, pub caller: V1Caller }`; `pub struct V1User { pub ctx: TenantContext, pub principal: TenantPrincipal, pub token: String }` (estrattore: sessione richiesta, `Application` → 403 `user_required`); `AppPrincipal` definito nello stub di `services::applications` (`app_id, app_name, token_id, prefix, expires_at: Option<DateTime>, grants: Vec<GrantEntry>`). In questo task l'unica credenziale resta il cookie: il Bearer arriva nel Task 4. Gli handler di utenti, ruoli e `me` passano a `V1User` senza cambiare comportamento.
- Produces (sicurezza): `Observation::ApiToken(IpAddr)`; `pub async fn report_api_token_failure(state: &AppState, ip: IpAddr)` e `pub(crate) fn spawn_api_token_failure(state: &AppState, ip: Option<IpAddr>)`.

- [ ] **Step 1: Test unitari** — `grants.rs`: `applications_and_users_not_grantable` (`grantable_to_applications` falso solo per i due), `module_all_has_twenty`; `app_token.rs`: `generate_parse_roundtrip` (forma dei Valori, `matches` vero con l'hash generato), `parse_rejects_bad_shapes` (prefisso diverso, slug non valido, id di 15 o 17 caratteri o maiuscolo, segreto di 42 caratteri o con `-`, parti mancanti o in più), `wrong_secret_does_not_match`, `parsed_token_debug_hides_secret` (né il segreto né il valore in `format!("{:?}")` di `ParsedToken`, `NewTokenValue`, `AppTokenDoc`); `detector.rs`: `api_token_counts_as_web_login` (soglia `WebLogin` raggiunta con sole `ApiToken` → `Ban { rule: WebLogin, scope: Web }`, evento con sorgente `"api"`; IP fidato → `IgnoredTrusted`); `catalog.rs`: `applications_and_tokens_are_backed_up`.
- [ ] **Step 2: Test d'integrazione** — `tenant_migrations_startup::user_migration_4_creates_app_indexes` (indici `name_1` unico e `app_id_1`), `seed_10_grants_applications_to_tenant_admin_only`; `backup_ops::tenant_backup_has_token_hash_only` (applicazione e token scritti con `generate_token`: l'archivio del tenant contiene `secret_hash` e non contiene il valore né il segreto; il ripristino rimette i due documenti uguali); `api_v1_core::` esistenti invariati più `cookie_session_is_session_caller` (rotta di prova: `V1Caller::Session` con `audit_name` = `user_id`) e `unauthenticated_has_www_authenticate`.
- [ ] **Step 3: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-acl grants`, `packaging/dev/test.sh -p yggdrasil-auth app_token`, `packaging/dev/test.sh -p yggdrasil-server security::detector backup::catalog tenant_migrations_startup:: backup_ops:: api_v1_core::`. Atteso: FAIL (simboli mancanti).
- [ ] **Step 4: Implementare** — modulo e seed 10 sul modello del passo 9 (`Users`); migrazione 4 con i due indici; token come nei Valori (`subtle::ConstantTimeEq` sui byte dell'esadecimale); `services::page` con `pub use` in `services::users`; stub di `services::applications` con le firme del Task 2 che restituiscono `Err(ServiceError::Internal)`; `V1Caller`/`V1User` e conversione meccanica degli handler; `v1_permission` chiede `caller.permits`; osservazione `ApiToken` instradata alla regola `WebLogin`; etichetta «API» per la sorgente nella pagina e nella TUI della sicurezza.
- [ ] **Step 5: Eseguire e vedere passare** — stessi comandi dello Step 3, più `packaging/dev/test.sh -p yggdrasil-server api_v1_users:: api_v1_platform:: api_v1_inventory:: security_detection::`. Atteso: PASS.
- [ ] **Step 6: fmt e clippy puliti**
- [ ] **Step 7: Commit** — `feat: modulo e token delle applicazioni, migrazione 4, seed 10 e chiamante della v1`

### Task 2: Servizi delle applicazioni e limiti (parallelo al Task 3)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/applications.rs` (corpi), `services/audit.rs`, `security/mod.rs` (`SecurityShared` con `api_limits`)
- Create: `crates/yggdrasil-server/src/services/api_limits.rs`
- Test: crea `crates/yggdrasil-server/tests/it/applications_service.rs`; unitari in `api_limits.rs`

**Interfaces:**
- Consumes: Task 1 (`app_token`, `grantable_to_applications`, `grants_within`, `own_levels`, `Actor`, `PageRequest`, `Page`, `ServiceError::LimitReached`).
- Produces (`services::applications`):
  - `ApplicationView { id, name, description: Option<String>, grants: Vec<GrantEntry> /* tutti i moduli concedibili, ordine di Module::ALL */, active: bool, created_at, updated_at, created_by, active_tokens: u32, last_used_at: Option<DateTime>, tokens: Vec<TokenView> /* vuoto nell'elenco */ }`; `TokenView { id, label: Option<String>, prefix, created_at, created_by, expires_at, last_used_at, revoked_at, status: TokenStatus }`; `enum TokenStatus { Active, Expired, Revoked }` (serde `snake_case`).
  - `NewApplication { name, description: Option<String>, grants: Vec<GrantEntry> }`; `ApplicationPatch { name: Option<String>, description: Option<Option<String>>, grants: Option<Vec<GrantEntry>>, active: Option<bool> }`; `ApplicationFilter { q: Option<String>, active: Option<bool> }`; `NewToken { label: Option<String>, expires_at: Option<DateTime> }`; `CreatedToken { token: TokenView, value: String }` (`Debug` senza `value`).
  - `list_applications(state, tenant: &TenantContext, filter, page: PageRequest) -> Result<Page<ApplicationView>, ServiceError>`; `get_application(state, tenant, id: &str) -> Result<ApplicationView, ServiceError>`; `create_application(state, tenant, actor: &Actor, new) -> Result<ApplicationView, ServiceError>`; `update_application(state, tenant, actor, id, patch) -> Result<ApplicationView, ServiceError>`; `delete_application(state, tenant, actor, id) -> Result<(), ServiceError>`; `create_token(state, tenant, actor, app_id: &str, new: NewToken) -> Result<CreatedToken, ServiceError>`; `revoke_token(state, tenant, actor, app_id: &str, token_id: &str) -> Result<(), ServiceError>`.
  - `AppPrincipal { app_id, app_name, token_id, prefix, expires_at: Option<DateTime>, grants: Vec<GrantEntry> }`; `enum TokenRejection { Unknown, Expired, Revoked, Disabled, Internal }`; `authenticate_token(state, raw: &str) -> Result<(TenantContext, AppPrincipal), TokenRejection>` (forma, slug, tenant attivo, documento, hash, poi revoca, scadenza, applicazione esistente e attiva; `Expired`/`Revoked`/`Disabled` solo con l'hash giusto; applicazione cancellata → `Unknown`).
  - `touch_last_used(state, tenant, token_id: &str)` (scrive `last_used_at` solo se `ApiLimits::should_touch`).
- Produces (`services::api_limits`): `pub struct ApiLimits` (`Default`) con `pub fn check(&mut self, token_id: &str, now: Instant) -> Result<(), Duration>` (`Err` = attesa prima del prossimo gettone) e `pub fn should_touch(&mut self, token_id: &str, now: Instant) -> bool`; costanti `BURST = 60`, `REFILL_PER_SEC = 10`, `MAX_TRACKED = 10_000`, `TOUCH_EVERY = 60 s`; `SecurityShared.api_limits: Arc<Mutex<ApiLimits>>` (nessun campo nuovo in `AppState`).
- Regole: `Actor::Platform` → `Forbidden`; ogni scrittura chiede `Applications: Scrittura` propria; grants nuovi e (per update) vecchi entro i livelli propri; ogni altra scrittura con le voci attuali entro i livelli propri (spec §6).

- [ ] **Step 1: Test delle regole** — `applications_service.rs`: `create_above_own_is_forbidden` (tenant-admin con `PersonalData: Lettura` → `Forbidden`); `users_and_applications_not_grantable` (→ `Invalid { field: "grants" }`); `duplicate_module_in_grants_invalid`; `edit_checks_old_and_new_grants` (applicazione con `CallRecordings: Scrittura` scritta direttamente nel DB: tenant-admin non la modifica nemmeno abbassandola); `token_on_stronger_app_forbidden` (`create_token`, `revoke_token`, `delete_application`, `update_application` con solo `active` → `Forbidden`); `breakglass_does_not_grant` (`Actor::tenant` con ruoli vuoti → `Forbidden` su ogni scrittura); `platform_actor_forbidden`; `name_rules_and_duplicate` (vuoto, 61 caratteri → 422 `name`; stesso nome → `Duplicate { field: "name" }`); `limits` (sesto token attivo → `LimitReached`; un token revocato o scaduto non conta; centunesima applicazione → `LimitReached`); `expires_at_in_past_invalid`.
- [ ] **Step 2: Test dei token e del registro** — `value_only_on_creation` (`CreatedToken.value` ha la forma dei Valori; `get_application` e `list_applications` non contengono il valore né il segreto in nessun campo serializzato; il documento ha `secret_hash` = `hash_secret(segreto)`); `authenticate_token_cases` (giusto → `AppPrincipal` con i grants; segreto sbagliato, id sconosciuto, slug di un altro tenant, tenant sospeso, applicazione cancellata → `Unknown`; scaduto → `Expired`; revocato → `Revoked`; applicazione sospesa → `Disabled`; scaduto con segreto sbagliato → `Unknown`); `revoke_is_idempotent` (seconda revoca `Ok`, una sola voce `application.token_revoke`); `delete_removes_all_tokens`; `list_paginates_by_name` (7 applicazioni, `limit 3` → 3+3+1, filtri `q` e `active`); `status_and_counts` (`active_tokens`, `status` `expired` dopo la scadenza); `audit_and_logs_have_no_secret` (ogni azione scrive la costante dei Valori con il soggetto dei Valori; nessuna voce d'audit e nessuna riga del log catturato contiene il valore, il segreto o l'hash).
- [ ] **Step 3: Test dei limiti** — unitari in `api_limits.rs`: `burst_then_wait` (60 `Ok`, la 61ª `Err(d)` con `d` ≤ 100 ms), `refills_ten_per_second`, `tokens_are_independent`, `evicts_oldest_over_max_tracked`, `touch_once_per_minute`.
- [ ] **Step 4: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server applications_service:: services::api_limits`. Atteso: FAIL.
- [ ] **Step 5: Implementare** — corpi sulle firme; scritture di creazione e limite dentro il blocco del tenant già usato da `services::users` (`ADMIN_LOCK_COLLECTION`) perché due creazioni concorrenti non superino i limiti; `active_tokens` e `last_used_at` dell'elenco con un'aggregazione su `app_tokens`.
- [ ] **Step 6: Eseguire e vedere passare** — stesso comando dello Step 4. Atteso: PASS.
- [ ] **Step 7: fmt e clippy puliti**
- [ ] **Step 8: Commit** — `feat: regole delle applicazioni e dei token nei servizi, limiti di frequenza`

### Task 3: Servizi delle risorse — cursori, storico, chiamate attive (parallelo al Task 2)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/contacts/store.rs` (`list_after`), `crates/yggdrasil-telephony/src/cdr/store.rs` (`search_after`, `get`)
- Modify: `crates/yggdrasil-server/src/services/{contacts.rs,personal_contacts.rs,cdr.rs,mod.rs}`; crea `services/active_calls.rs`
- Modify: `crates/yggdrasil-server/src/{active_calls.rs,ui_calls.rs,ui_dashboard.rs}` (le due funzioni passano nel servizio; il router REST resta fino al Task 6)
- Test: unitari in `services/active_calls.rs`; crea `crates/yggdrasil-server/tests/it/resource_pages.rs`; `tests/it/ui_calls_platform.rs` o il test esistente della pagina «Chiamate»

**Interfaces:**
- Consumes: Task 1 (`PageRequest`, `Page`, `join_key`, `split_key`).
- Produces (telephony): `ContactStore::list_after(&self, q: &str, after: Option<(&str, ObjectId)>, limit: u32) -> Result<(Vec<Contact>, bool), TelephonyError>` (ordine `sort_key`, `_id`; il `bool` dice se ce ne sono altri); `store::search_after(db, filter: &CdrFilter, after: Option<(DateTime, &str)>, limit: u32) -> Result<(Vec<CdrRecord>, bool), TelephonyError>` (ordine `started_at` e `_id` decrescenti, nessuno `skip`); `store::get(db, id: &str) -> Result<Option<CdrRecord>, TelephonyError>`.
- Produces (server):
  - `services::contacts::list_page(state, tenant, level: Level, q: &str, page: PageRequest) -> Result<Page<Contact>, ServiceError>` (stessa censura `strip_for`); `services::personal_contacts::list_page(state, tenant, user_id: &str, q: &str, page: PageRequest) -> Result<Page<Contact>, ServiceError>`.
  - `services::cdr::search_page(state, tenant, filter: CdrFilter, page: PageRequest, numbers_visible: bool) -> Result<Page<CdrRecord>, ServiceError>`; `services::cdr::get_record(state, tenant, id: &str, numbers_visible: bool) -> Result<CdrRecord, ServiceError>` (censurato, `NotFound` se manca).
  - `services::active_calls::{calls_of_tenant, calls_with_tenants}` (spostate, stessa firma); `pub fn mask_call(call: ActiveCall, country: &str) -> ActiveCall` (`caller` e `connected` con 7 o più cifre → `mask_number(&normalize(..))`; il resto invariato); `tenant_calls(state, tenant, numbers_visible: bool) -> Result<Option<Vec<ActiveCall>>, ServiceError>` (`None` = ARI non disponibile); `platform_calls(state) -> Result<Option<Vec<(ActiveCall, Option<String>)>>, ServiceError>` (senza censura).
  - `ui_calls::active_calls_list` usa `tenant_calls` con `numbers_visible` = `PersonalData: Lettura` dell'utente (pannello e TUI).

- [ ] **Step 1: Test** — unitari `active_calls.rs`: `masks_external_numbers` (`+39 333 1234567` e `0612345678` mascherati come nello storico), `keeps_extensions_and_names` (`101`, `Mario Rossi` invariati), `visible_keeps_everything`. `resource_pages.rs`: `contacts_cursor_no_repeats_with_equal_sort_keys` (5 contatti con lo stesso `sort_key`, `limit 2` → 2+2+1 senza ripetizioni); `contacts_list_page_strips_below_lettura`; `personal_list_page_only_own`; `cdr_cursor_orders_and_ties` (record con lo stesso `started_at`: ordine per `_id` decrescente, nessuna ripetizione, `next_after` `None` in fondo); `cdr_search_page_censors` (senza `numbers_visible` numeri esterni mascherati e ricerca per numero esterno vuota); `cdr_get_record_censored_and_not_found`. Pagina «Chiamate»: `active_calls_masked_without_personal_data` (tenant-admin vede mascherato un `caller` esterno dell'istantanea finta; con un ruolo con `PersonalData: Lettura` completo).
- [ ] **Step 2: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server services::active_calls resource_pages:: ui_calls`. Atteso: FAIL.
- [ ] **Step 3: Implementare** — keyset con `$or` su `(sort_key > a) ∨ (sort_key = a ∧ _id > b)` (e l'analogo decrescente per lo storico); `limit + 1` letti per sapere se ce ne sono altri; chiave del cursore con `join_key`; Paese per la censura dalle impostazioni del tenant (`default_country`).
- [ ] **Step 4: Eseguire e vedere passare** — stesso comando, più `packaging/dev/test.sh -p yggdrasil-server ui_cdr:: ui_contacts:: ui_personal_contacts:: ui_dashboard`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit** — `feat: pagine a cursore di rubrica e storico, servizio delle chiamate attive con i numeri mascherati`

### Task 4: Ingresso Bearer, limiti e rotte delle applicazioni nella v1

**Files:**
- Modify: `crates/yggdrasil-server/src/api_v1/{extract.rs,mod.rs,roles.rs}`
- Create: `crates/yggdrasil-server/src/api_v1/{applications.rs,credential.rs}`
- Test: crea `crates/yggdrasil-server/tests/it/api_v1_bearer.rs`, `api_v1_applications.rs`

**Interfaces:**
- Consumes: Task 1 (`V1Caller`, `V1User`, `ApiError` nuovi, `spawn_api_token_failure`), Task 2 (`authenticate_token`, `TokenRejection`, `ApiLimits`, `touch_last_used`, servizi delle applicazioni).
- Produces: `authenticate_tenant` legge prima `Authorization: Bearer` (§9.1 della spec): `TokenRejection::Unknown` → 401 `unauthenticated` e `spawn_api_token_failure` con l'IP di `ClientAddr`; `Expired`/`Revoked`/`Disabled` → 401 coi codici dei Valori, senza segnalazione; poi `ApiLimits::check` → 429 `rate_limited` con `Retry-After` = secondi arrotondati per eccesso (≥ 1); poi `touch_last_used`; nessun controllo d'origine per il Bearer; `Authorization` con schema diverso da `Bearer` → 401. Rotte di spec §10 con i permessi della tabella; corpi = `ApplicationView`, `TokenView`, `CreatedToken` serializzato come `TokenView` + `value`; `GET /api/v1/credential` (`SelfRoute` con motivo «qualunque credenziale del tenant: descrive sé stessa») con `{kind, user_id?, username?, application?: {id, name}, token?: {id, prefix, expires_at}, permissions: {<Module>: <Level>}}`; `ModuleInfo` con `grantable_to_applications`; schema di sicurezza `bearer` (HTTP bearer) nell'OpenAPI accanto a `session`.

- [ ] **Step 1: Test dell'ingresso** — `api_v1_bearer.rs` (token creati con i servizi del Task 2, rotte reali della v1): `bearer_ok_and_permissions` (applicazione con `Users` assente: `GET /api/v1/users` 403 `forbidden`; `GET /api/v1/credential` 200 `kind: "application"`); `wrong_secret_reported_to_detector` (401 `unauthenticated`, `WWW-Authenticate: Bearer`, evento con sorgente `api` nel rilevatore); `malformed_bearer_401_reported`; `expired_or_revoked_not_reported` (401 `token_expired` / `token_revoked` / `application_disabled`, nessun evento); `revoked_token_refused_next_request` (200, revoca, 401 subito dopo); `disabled_app_refused_next_request`; `deleted_app_refused`; `suspended_tenant_bearer_401`; `expired_token_401`; `bearer_wins_over_cookie` (cookie valido + Bearer sbagliato → 401); `tenant_header_mismatch_bearer` (403 `tenant_mismatch`); `bearer_on_me_403_user_required` (`GET /api/v1/me`, `POST /api/v1/me/password`); `bearer_on_platform_401`; `bearer_on_server_fn_ignored` (una server function con solo il Bearer risponde come senza sessione); `token_in_query_ignored` (`?access_token=` → 401); `no_origin_check_for_bearer` (`Sec-Fetch-Site: cross-site` su `POST` con Bearer → non 403); `rate_limited_429_retry_after` (61 richieste di fila → l'ultima 429 con `Retry-After` ≥ 1); `last_used_updated_once` (`last_used_at` scritto alla prima, non riscritto entro il minuto). La prova dell'attore `applicazione:<id>` nell'audit sta nei Task 5 e 6, dove esistono le prime scritture permesse a un token.
- [ ] **Step 2: Test delle rotte** — `api_v1_applications.rs`: `crud_roundtrip` (201, 200, `PATCH` parziale, 204); `create_token_value_once` (201 con `value`; il `GET` dopo non lo contiene; il token funziona su `GET /api/v1/credential`); `revoke_then_listed_as_revoked`; `permissions_200_401_403` (senza sessione 401; ruolo con `Applications: Elenco` vede l'elenco, 403 su dettaglio e scritture); `service_rules_surface_as_v1_codes` (scalata 403 `forbidden`, `Users` nei grants 422 `validation` su `grants`, sesto token 409 `limit_reached`, nome doppio 409 `duplicate`); `credential_for_session` (`kind: "session"`, `user_id`, `permissions` con breakglass contato); `modules_catalog_flags_grantable`; `openapi_lists_applications_and_bearer` (le 8 rotte nell'OpenAPI, schema `bearer` presente).
- [ ] **Step 3: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server api_v1_bearer:: api_v1_applications::`. Atteso: FAIL.
- [ ] **Step 4: Implementare** — handler sottili: estrattore → servizio → `ApiError`/JSON; `Actor::tenant` dai ruoli della sessione (`V1User` per le scritture delle applicazioni: una richiesta con token non arriva qui, la guardia la ferma prima perché `Applications` non è concedibile).
- [ ] **Step 5: Eseguire e vedere passare** — stesso comando più `api_v1_core:: api_v1_users:: api_v1_platform:: api_v1_inventory::`. Atteso: PASS.
- [ ] **Step 6: fmt e clippy puliti**
- [ ] **Step 7: Commit** — `feat: ingresso Bearer nella v1 con limiti di frequenza e blocco dei token sbagliati, API delle applicazioni`

### Task 5: Rubrica condivisa, contatti e scelte personali nella v1 (parallelo al Task 6)

**Files:**
- Create: `crates/yggdrasil-server/src/api_v1/{contacts.rs,personal.rs}`, `crates/yggdrasil-server/src/panel_files.rs`
- Modify: `crates/yggdrasil-server/src/api_v1/{mod.rs,extract.rs}`, `crates/yggdrasil-server/src/{app.rs,lib.rs}`, `crates/yggdrasil-server/src/contacts/mod.rs`, `crates/yggdrasil-server/src/personal/mod.rs`
- Delete: `crates/yggdrasil-server/src/contacts/rest.rs`, `crates/yggdrasil-server/src/personal/rest.rs` (le funzioni di vista che servono ancora, `detail` e simili, passano in `api_v1/contacts.rs` o in `panel_files.rs`)
- Test: `crates/yggdrasil-server/tests/it/contacts_api.rs` → `api_v1_contacts.rs`, `personal_api.rs` → `api_v1_personal.rs` (rinominati e convertiti), `self_routes.rs`, `directory_http.rs`, `app_router.rs`, `api_v1_inventory.rs` (test sulle `PanelRoute`)

**Interfaces:**
- Consumes: Task 3 (`list_page` di rubrica e personali), Task 4 (Bearer, `V1Caller::level`, `V1User`).
- Produces: le rotte di spec §11.1 (11) e §11.2 (12) con i permessi delle tabelle; le `SelfRoute` dei personali con `V1User`; `PATCH /api/v1/me/settings` con `caller_name` e `phone_directory` facoltativi; import con corpo `text/csv`, `DefaultBodyLimit` a 5 MiB (rubrica) e 1 MiB (personali), 413 col corpo unico (`validation`, `field: "file"`), 422 `import_rejected` con `rows`; export `text/csv` con `Content-Disposition` come oggi; `PanelRoute` per le quattro rotte interne di rubrica e personali, servite da `panel_files.rs` con l'autenticazione di oggi (`authenticate_tenant_user` + `resolve_tenant`) e le loro `PermissionDeclaration`/`SelfRoute`; attore dei servizi = `caller.audit_name()`.

- [ ] **Step 1: Convertire i test della REST** — ogni caso di `contacts_api.rs` e `personal_api.rs` diventa il caso equivalente sulla v1 (stessi dati, stessi esiti; `page` → `limit`/`cursor`; `PUT` del contatto → `PATCH`; `POST .../delete` → `bulk-delete`; corpi d'errore → codici dei Valori); un caso senza equivalente si elenca nel report del task con il motivo. Aggiungere: `contacts_200_401_403_per_route` (per ogni rotta §11.1: 200/201/204 col permesso, 401 senza credenziale, 403 al livello sotto); `app_writes_contacts_with_app_actor` (token con `Contacts: Scrittura`: crea, modifica, import; voci d'audit con attore `applicazione:<id>`); `app_cannot_read_personal_contacts` (ogni rotta §11.2 con Bearer → 403 `user_required`); `personal_owner_is_session_only` (id di un altro utente → 404 uguale a inesistente); `me_settings_patch_partial`; `import_too_large_413_json`; `import_errors_422_rows`.
- [ ] **Step 2: Test delle rotte interne** — `api_v1_inventory::every_panel_route_exists_and_refuses_bearer` (per ogni `PanelRoute`: con il cookie la rotta risponde come oggi; con il solo Bearer valido 401); `app_router::` e `self_routes::` aggiornati all'insieme nuovo; `directory_http::` sulle rotte v1.
- [ ] **Step 3: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server api_v1_contacts:: api_v1_personal:: api_v1_inventory:: app_router:: self_routes:: directory_http::`. Atteso: FAIL.
- [ ] **Step 4: Implementare** — handler sottili sui servizi; vista del contatto (elenco senza email e note, dettaglio con `e164`, `duplicates` dopo creazione e modifica) con gli stessi campi di oggi e `ToSchema`; montare `panel_files::router` in `app.rs` al posto dei due router vecchi; aggiungere i campi nuovi a `QUERY_FIELDS` (`q`, `number`, `mode`, `dry_run`) e `BODY_FIELDS` (`first_name`, `last_name`, `company`, `numbers`, `notes`, `ids`, `caller_name`, `phone_directory`).
- [ ] **Step 5: Eseguire e vedere passare** — stesso comando dello Step 3, più `ui_contacts:: ui_personal_contacts:: ui_routes_declared:: public_routes::`. Atteso: PASS.
- [ ] **Step 6: fmt e clippy puliti**
- [ ] **Step 7: Commit** — `feat: rubrica, contatti e scelte personali nella v1, REST vecchia tolta`

### Task 6: Storico chiamate e chiamate attive nella v1 (parallelo al Task 5)

**Files:**
- Create: `crates/yggdrasil-server/src/api_v1/{cdr.rs,calls.rs}`
- Modify: `crates/yggdrasil-server/src/api_v1/{mod.rs,extract.rs}`, `crates/yggdrasil-server/src/{app.rs,lib.rs,active_calls.rs,panel_files.rs}` (rotta interna dell'export dello storico; se il Task 5 non è ancora unito, `panel_files.rs` nasce qui e il merge unisce i due), `crates/yggdrasil-server/src/cdr/mod.rs`
- Delete: `crates/yggdrasil-server/src/cdr/rest.rs`; il router di `active_calls.rs` (il file sparisce se resta vuoto)
- Modify: `crates/yggdrasil-tui/src/ui/cdr.rs` (suggerimento `GET /api/v1/cdr/export?...` con istanti RFC 3339), `crates/yggdrasil-tui/tests/it/render_recordings.rs`
- Test: `crates/yggdrasil-server/tests/it/cdr_export_api.rs` → `api_v1_cdr.rs`, `active_calls.rs` → `api_v1_calls.rs` (rinominati e convertiti), `app_router.rs`

**Interfaces:**
- Consumes: Task 3 (`search_page`, `get_record`, `export`, `tenant_calls`, `platform_calls`), Task 4 (Bearer, `V1Caller::permits(PersonalData, Lettura)`).
- Produces: rotte di spec §11.3 e §11.4; filtri dello storico con `from`/`to` RFC 3339 (`to` escluso; altrimenti 400 `validation` sul campo), `direction`, `outcome`, `number`; `CdrView` (record censurato, date RFC 3339, `total_ms`, `talk_ms`, mai `search_numbers`/`search_extensions`; `steps` solo nel dettaglio); `CallView { channel_id, endpoint, caller, connected, state, started_at, tenant? }`; `GET /api/v1/platform/calls/active` come `PlatformRoute`; `PanelRoute` per `GET /{tenant}/cdr/export` (filtri del pannello `AAAA-MM-GG`, invariata); `export` con attore `caller.audit_name()`.

- [ ] **Step 1: Convertire i test della REST** — ogni caso di `cdr_export_api.rs` e `active_calls.rs` diventa il caso equivalente sulla v1 (`calls` → `items`, `available` invariato; rotta della piattaforma con la sessione della piattaforma); casi senza equivalente elencati nel report. Aggiungere: `cdr_200_401_403_per_route`; `cdr_cursor_walks_all_records`; `cdr_rfc3339_filters` (`to` escluso; `2026-12-01` senza ora → 400 `validation` su `from`); `cdr_detail_has_steps_and_no_search_fields`; `app_without_personal_data_sees_masked_cdr` (ricerca, dettaglio ed export CSV); `cdr_number_search_is_not_an_oracle` (token senza `PersonalData`: ricerca per numero esterno → nessun record); `cdr_export_audit_actor_is_application`; `cdr_export_over_limit_422`; `active_calls_200_401_403`; `active_calls_masked_for_app` (con `PersonalData: Lettura` completi); `active_calls_unavailable`; `platform_calls_refuse_tenant_and_bearer` (401).
- [ ] **Step 2: Test della TUI** — `render_recordings::` aggiornato al suggerimento nuovo.
- [ ] **Step 3: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server api_v1_cdr:: api_v1_calls:: app_router:: api_v1_inventory::` e `packaging/dev/test.sh -p yggdrasil-tui render_recordings`. Atteso: FAIL.
- [ ] **Step 4: Implementare** — handler sottili sui servizi; export in streaming come oggi; `QUERY_FIELDS` con `from`, `to`, `direction`, `outcome`.
- [ ] **Step 5: Eseguire e vedere passare** — stessi comandi, più `ui_cdr:: ui_recordings:: ui_calls_platform:: ui_dashboard`. Atteso: PASS.
- [ ] **Step 6: fmt e clippy puliti**
- [ ] **Step 7: Commit** — `feat: storico chiamate e chiamate attive nella v1, REST vecchia tolta`

### Task 7: Pannello web delle applicazioni (parallelo al Task 8)

**Files:**
- Create: `crates/yggdrasil-ui/src/applications.rs` (testi), `crates/yggdrasil-ui/src/pages/applications.rs`, `crates/yggdrasil-ui/src/server/applications.rs`, `crates/yggdrasil-server/src/ui_applications.rs`
- Modify: `crates/yggdrasil-ui/src/{layout.rs,app.rs,lib.rs,server/manage.rs,server/mod.rs,pages/mod.rs,pages/roles.rs}` (editor dei permessi riusabile con un filtro dei moduli), `crates/yggdrasil-server/src/{ui_auth.rs,ui_manage.rs,lib.rs}`
- Test: crea `crates/yggdrasil-server/tests/it/ui_applications.rs`

**Interfaces:**
- Consumes: Task 2 (servizi delle applicazioni).
- Produces: pagine `/{t}/admin/applications` (`Applications: Elenco`) e `/{t}/admin/applications/{id}` (`Applications: Lettura`); voce «Applicazioni» nel gruppo «Utenti e ruoli» di `tenant_nav_groups`; server function `ui_applications_list`, `ui_applications_get`, `ui_applications_create`, `ui_applications_update`, `ui_applications_delete`, `ui_applications_token_create` (risposta con `value`, l'unica), `ui_applications_token_revoke`, raggiungibili dalla TUI attraverso `ManageBackend`; testi e messaggi d'errore per ogni codice dei Valori in `yggdrasil-ui/src/applications.rs`.

- [ ] **Step 1: Testi condivisi e tipi delle server function** — `yggdrasil-ui/src/applications.rs` (etichette, stati dei token, avviso «Copia il token adesso: non sarà più visibile», messaggi per `forbidden`, `limit_reached`, `duplicate`, `validation` su `grants`) e firme delle server function con i tipi di risposta; commit `feat: testi e tipi condivisi delle applicazioni` (punto di partenza del Task 8).
- [ ] **Step 2: Test** — `ui_applications.rs`: `pages_declared_with_permissions`; `nav_shows_applications_only_with_permission`; `list_and_detail_render` (nome, stato, token attivi, ultimo uso, prefisso; nessun valore né hash nell'HTML); `token_value_only_in_create_response` (la risposta di `ui_applications_token_create` ha `value`; `ui_applications_get` dopo no; gli argomenti della server function non contengono segreti); `actions_hidden_when_forbidden` (applicazione con `CallRecordings: Scrittura` senza azioni per tenant-admin); `grants_editor_hides_users_and_applications_and_disables_above_own`; `revoke_and_disable_roundtrip`.
- [ ] **Step 3: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server ui_applications:: ui_routes_declared::`. Atteso: FAIL.
- [ ] **Step 4: Implementare** — pagine con soli componenti rust-ui (tabella, scheda, dialogo, interruttore, selettore del livello, conferma), sul modello di `pages/users.rs` e `pages/roles.rs`; il dialogo del token sul modello di quello della password generata del pezzo 1, con copia.
- [ ] **Step 5: Eseguire e vedere passare** — stesso comando più `packaging/dev/test.sh -p yggdrasil-ui no_raw_controls`. Atteso: PASS.
- [ ] **Step 6: Screenshot** — chiaro e scuro, 1440 e 390, di elenco, scheda con token, dialogo del token nuovo; guardati.
- [ ] **Step 7: fmt e clippy puliti**
- [ ] **Step 8: Commit** — `feat: pagine delle applicazioni e dei loro token nel pannello`

### Task 8: TUI delle applicazioni (parallelo al Task 7, dopo il suo Step 1)

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/applications.rs`, `crates/yggdrasil-server/src/tui_channel/applications.rs`
- Modify: `crates/yggdrasil-tui/src/{protocol.rs,ui/mod.rs,ui/app.rs,ui/layout.rs}`, `crates/yggdrasil-server/src/tui_channel/{mod.rs,dispatch.rs}`
- Test: `crates/yggdrasil-server/tests/it/tui_channel.rs`, unitari in `crates/yggdrasil-tui/src/ui/applications.rs`

**Interfaces:**
- Consumes: Task 7 Step 1 (testi, server function), Task 2 (servizi via `ManageBackend`).
- Produces: `Op::{ApplicationsList, ApplicationGet, ApplicationCreate, ApplicationUpdate, ApplicationDelete, ApplicationTokenCreate, ApplicationTokenRevoke}` (nomi sul filo `applications_list`, `application_get`, `application_create`, `application_update`, `application_delete`, `application_token_create`, `application_token_revoke`); nessuna `is_platform()`; conteggio di `op_name_is_the_wire_tag_for_every_variant` a 228.

- [ ] **Step 1: Test** — `tui_channel::applications_ops_follow_permissions` (Elenco vede, Scrittura scrive, regole del servizio come errori leggibili); `tui_channel::token_value_only_on_create`; unitari del form (nome 1-60, `Users` e `Applications` assenti dai moduli, livelli sopra i propri non selezionabili, scadenza nel passato rifiutata).
- [ ] **Step 2: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server tui_channel::` e `packaging/dev/test.sh -p yggdrasil-tui applications`. Atteso: FAIL.
- [ ] **Step 3: Implementare** — schermate sul modello di `ui/roles.rs` e `ui/users.rs`; il token nuovo si mostra in un riquadro finché l'utente non lo chiude, poi non è più raggiungibile.
- [ ] **Step 4: Eseguire e vedere passare** — stessi comandi. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit** — `feat: applicazioni e token nella TUI`

### Task 9: Conversione delle sezioni end-to-end alla v1

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezioni `16c`, `16l`, `16r`, `16t`, `16u`, `16v`, `f4a`)

**Interfaces:**
- Consumes: Task 5 e 6 (rotte v1, rotte interne del pannello).
- Produces: un aiutante comune `v1 <nome> <metodo> <percorso> <cookie|-> [JSON]` (sul modello di `f4a_v1`, con `Yggdrasil-Tenant` facoltativo via variabile `v1_tenant_header`) che le sezioni convertite usano; `calls_count` legge `items` da `GET /api/v1/calls/active` (tenant dal cookie: `/beta/calls/active` col cookie di beta diventa `/api/v1/calls/active` con lo stesso cookie) e da `GET /api/v1/platform/calls/active`.

- [ ] **Step 1: Convertire** — ogni chiamata a una rotta tolta passa alla v1 con la sessione, con lo stesso controllo e la stessa diagnostica stampata **prima** del `check`: `16c` e `16r` (chiamate attive), `16l` (`/cdr/export` usato come link del pannello: resta sulla rotta interna; se un controllo prova l'API, passa a `GET /api/v1/cdr/export` con istanti RFC 3339), `16t` (rubrica: `page` → `limit`/`cursor`, `PUT` → `PATCH`, `/contacts/delete` → `/contacts/bulk-delete`, import con `Content-Type: text/csv`; l'export resta provato sia sulla rotta interna sia sulla v1), `16u` (personali e `me`: `GET /{t}/me` → `GET /api/v1/me` per utente e interno, `GET /api/v1/me/settings` per le scelte; `PUT /me/settings` → `PATCH /api/v1/me/settings`; il caso «pc178 su /beta/me → 401» diventa «`Yggdrasil-Tenant: beta` → 403 `tenant_mismatch`»), `16v` (scelte personali e contatti), `f4a` (un contatto personale e una scelta; aggiornare il commento d'intestazione e `f4a_routes_expected` solo se elenca rotte che cambiano). I conteggi delle verifiche di ogni sezione restano uguali salvo i casi riscritti, elencati nel report.
- [ ] **Step 2: Prova debian delle sezioni convertite** — `E2E_SECTIONS=16c,16l,16r,16t,16u,16v,f4a` con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR` esportati (riferimento `memory/reference_install-test-env.md`); atteso: tutte le verifiche OK.
- [ ] **Step 3: Prova alpine delle sezioni convertite** — stesse sezioni, in parallelo alla debian (nomi dei container legati al PID); atteso: OK.
- [ ] **Step 4: Commit** — `test: sezioni end-to-end di rubrica, personali, storico e chiamate attive sulla v1`

### Task 10: Prova end-to-end f4b, suite completa, documenti, merge

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f4b`, `known` e `deps` di `e2e_select`: `[f4b]=16c`), `packaging/install-test.sh` se serve, `README.md`, `packaging/README.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`, `docs/roadmap.md`, `docs/superpowers/specs/2026-12-08-phase4-decomposition.md` (solo se l'esecuzione cambia qualcosa del pezzo 2)

- [ ] **Step 1: Sezione f4b** — i casi 1-10 di spec §18 con `curl` (`Authorization: Bearer` dal valore preso dalla risposta di creazione, mai stampato: una funzione `f4b_show` oscura `value` come `f4a_show` oscura le password); chiamata SIPp per le chiamate attive sul modello della `16c`; blocco dei token sbagliati dal relay (IP non fidato) e sblocco come nella sezione della sicurezza; `mongosh` dal relay solo per i controlli di backup e audit; diagnostica prima di ogni `check`. Variabili e file con il prefisso `f4b_`, applicazioni con nomi `f4b-…`, verificati liberi nell'intero script.
- [ ] **Step 2: Prova debian** — `E2E_SECTIONS=f4b`; atteso: tutte le verifiche OK.
- [ ] **Step 3: Prova alpine** — stessa sezione, in parallelo alla debian; atteso: OK.
- [ ] **Step 4: Prova completa** — debian e alpine senza `E2E_SECTIONS`; atteso: tutte le sezioni OK.
- [ ] **Step 5: Suite completa** — `packaging/dev/test.sh --all`; atteso: tutto verde.
- [ ] **Step 6: Documenti** — README (applicazioni, token e rotazione, limiti e 429, blocco dei token sbagliati, risorse della v1 con esempi `curl`, rotte interne del pannello, ripristino e token), packaging/README (sezione `f4b`, sezioni convertite), JOURNAL, STATE (prossima azione: pezzo 3), roadmap (Fase 4: pezzo 2 chiuso).
- [ ] **Step 7: Commit e merge** — `test: prova end-to-end f4b e documenti del pezzo 2`; merge locale in `develop`; worktree e branch rimossi.

## Ruling del piano

1. Ruling: `V1Caller` e `V1User` nascono nel Task 1, prima del Bearer — gli handler di utenti, ruoli e `me` cambiano una volta sola e i task paralleli partono dallo stesso tipo — costo: il Task 1 tocca handler che non cambiano comportamento.
2. Ruling: lo stato dei limiti dentro `SecurityShared` e non in un campo nuovo di `AppState` — `AppState` si costruisce a mano in 162 punti dei test, `SecurityShared` ha già `Default` — costo: i limiti stanno accanto al rilevatore anche se non sono un blocco.
3. Ruling: pagine a cursore accanto a quelle a numero nei servizi di rubrica e storico — il pannello continua con le sue pagine senza cambiare in questo pezzo — costo: due funzioni d'elenco per risorsa finché il pannello non passa al cursore.
4. Ruling: i test REST convertiti sono rinominati `api_v1_*` e non riscritti da zero — ogni caso di oggi deve avere un equivalente, e il report elenca quelli che non l'hanno — costo: file lunghi da rileggere in revisione.
5. Ruling: limiti di creazione dentro il blocco del tenant già usato da `services::users` — evita una seconda forma di blocco per lo stesso DB — costo: creazioni di utenti e applicazioni dello stesso tenant si mettono in fila.
6. Ruling: Task 7-8 subito dopo il Task 2 — pannello e TUI usano i servizi, non la v1, quindi non aspettano Bearer e migrazione — costo: fino a quattro worktree aperti insieme (i giri di test restano in fila).
