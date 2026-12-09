# Utenti e ruoli del tenant, scheletro della v1 (Fase 4, pezzo 1) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** utenti del tenant (creazione con password temporanea, modifica, disattivazione, cancellazione, reimpostazione, ruoli) e ruoli personalizzati, senza scalata dei permessi, da API v1, pannello e TUI; cambio della password obbligatorio dopo creazione e reimpostazione; recupero dalla piattaforma; scheletro della v1 (`/api/v1`, tenant dalla credenziale, errore unico, cursore, OpenAPI con `utoipa`, test d'inventario); prova end-to-end `f4a`.

**Architecture:**
- **Dominio**: `crates/yggdrasil-auth/src/user.rs` (campi nuovi, migrazione 3, funzioni d'accesso), `crates/yggdrasil-auth/src/session.rs` (sessioni di un utente), `crates/yggdrasil-acl/src/{module.rs,role.rs,seed.rs,grants.rs}` (modulo `Users`, `description`, seed 9, confronto dei livelli).
- **Regole**: `crates/yggdrasil-server/src/services/{users.rs,roles.rs,actor.rs}`; tutte le regole della spec §6-§8 stanno qui, una volta sola, per v1, pannello e TUI.
- **Autenticazione comune**: `auth.rs` (REST di oggi), `ui_auth.rs` (pannello e TUI), `login.rs` (cookie `<slug>.<token>`, utente attivo, `last_login_at`) applicano utente attivo e sessione limitata.
- **v1**: modulo nuovo `crates/yggdrasil-server/src/api_v1/` (`mod.rs` router e OpenAPI, `error.rs`, `page.rs`, `extract.rs`, `users.rs`, `roles.rs`, `me.rs`, `platform.rs`).
- **UI e TUI**: testi in `crates/yggdrasil-ui/src/users.rs`; pagine `pages/users.rs`, `pages/roles.rs`, `pages/password.rs`, `pages/platform_tenants.rs`; server function in `yggdrasil-ui/src/server/`; TUI in `yggdrasil-tui/src/ui/{users.rs,roles.rs,password.rs}`, `protocol.rs`, `yggdrasil-server/src/tui_channel/users.rs`.

**Tech Stack:** Rust (Axum 0.8, Leptos/rust-ui, ratatui), MongoDB (driver 3.x), `utoipa` 5 (+ `utoipa-axum` se serve) — unica dipendenza nuova —, `argon2` già presente, `rand` già presente per la password generata.

**Spec:** `docs/superpowers/specs/2026-12-08-phase4-users-roles-design.md` (autorità). Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`.

## Global Constraints

- **Git**
  - Worktree `.claude/worktrees/phase4-users-roles`, branch `feat/phase4-users-roles` da `develop` (`8c08f4c` o successivo); il piano è il primo commit del branch. Il worktree ha il proprio `target/` (mai `CARGO_TARGET_DIR` condiviso); `target/site` è una copia vera (`cp -a`), mai un collegamento.
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, niente riferimenti a Claude.
  - Nessun push. A fine branch, merge locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; campi JSON e codici d'errore come nella spec (`username`, `display_name`, `email`, `active`, `auth_source`, `kind`, `local`, `must_change_password`, `roles`, `grants`, `module`, `level`, `priority`, `description`, `is_system`, `items`, `next_cursor`, `error`, `code`, `message`, `field`, `password`, `current_password`, `new_password`, `generated_password`).
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità del codice**
  - Nessun `unwrap`/`expect`/`panic!`/`todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings` puliti, in due chiamate separate.
- **Test**
  - Solo con `packaging/dev/test.sh` e un filtro: `packaging/dev/test.sh -p <crate> <modulo>::` (per il server i test d'integrazione sono moduli di `crates/yggdrasil-server/tests/it/`, un file nuovo si registra in `tests/it/main.rs`). `--all` una volta sola, a fine branch (Task 7).
  - Mai test in background, mai due giri di test insieme fra agenti (il pool MongoDB è condiviso): chi arriva dopo aspetta.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f`: fermare per PID.
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **Sicurezza (regola del pezzo):**
  - Le regole di spec §6 stanno **solo** in `services::users`, `services::roles` e `services::actor`; handler v1, server function e operazioni TUI non decidono permessi oltre alla guardia di rotta.
  - Password, hash, password temporanee e token di sessione mai in log, audit, `Debug`, messaggi d'errore. La password generata esce una sola volta, nella risposta di creazione o reimpostazione.
  - Il breakglass non conta per i livelli propri né per l'ultimo gestore (spec §6.1, §6.5).
  - Login di un utente disattivato o inesistente: stessa risposta e stesso costo (argon2 fittizio) delle credenziali errate.
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi (guardia `crates/yggdrasil-ui/tests/no_raw_controls.rs`). Testi condivisi fra web e TUI nel crate `yggdrasil-ui`; ogni messaggio che arriva al browser in `MANAGE_MESSAGES` (`crates/yggdrasil-ui/src/server/manage.rs`). Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Compatibilità:** le rotte REST di oggi e le server function restano con lo stesso comportamento, salvo i due controlli nuovi (utente attivo, sessione limitata) e il cookie `<slug>.<token>` che accettano accanto a quello vecchio. Utenti senza i campi nuovi si leggono come attivi, locali, senza obbligo di cambio (default serde **e** migrazione 3). Nessuno snapshot `insta` della configurazione cambia. Cambiano di proposito: l'insieme di `self_routes` e `ui_routes_declared` (rotte nuove), il conteggio di `op_name_is_the_wire_tag_for_every_variant`, il test del seed delle ACL (versione 9); ogni altro test esistente modificato è un errore.
- **Valori**

  | Voce | Valore |
  |---|---|
  | modulo | `Module::Users`, nome «Utenti e ruoli»; seed 9: `tenant-admin` Scrittura, `privacy-admin` Nessuno |
  | utente | `username` 3-64 `^[a-z0-9][a-z0-9._-]{2,63}$` immutabile; `display_name` 1-100; `email` facoltativa (`local@dominio` con un punto nel dominio, ≤ 254); `active` (default `true`); `auth_source: {kind: "local"}`; `must_change_password` (default `false`); `updated_at`, `last_login_at` facoltativi |
  | ruolo | `slug` 3-40 `^[a-z0-9][a-z0-9-]{2,39}$` immutabile, diverso da `tenant-admin`/`privacy-admin`; `name` 1-60 unico (indice `name_1` unico, seed 9); `description` ≤ 200; `priority` 0-99, default 10 |
  | password | minimo 8 caratteri (`hash_password` di oggi); generata: 20 caratteri dall'alfabeto `abcdefghjkmnpqrstuvwxyzABCDEFGHJKMNPQRSTUVWXYZ23456789`, generatore crittografico; nuova ≠ vecchia |
  | cookie | `ygg_session` = `<slug>.<token>` (firmato come oggi); il vecchio (solo token) valido sulle rotte di oggi, 401 sulla v1 |
  | paginazione | `limit` default 50, max 200 (oltre: 400 `validation`, `field: "limit"`); `cursor` base64url senza padding dell'ultima chiave (`username` per gli utenti, `_id` per i ruoli); cursore illeggibile: 400 `validation`, `field: "cursor"` |
  | errori v1 | `{"error":{"code","message","field"?}}`; codici: `unauthenticated` 401, `forbidden` 403, `tenant_mismatch` 403, `password_change_required` 403, `not_found` 404, `validation` 400/422, `conflict` 409, `duplicate` 409, `in_use` 409 (con `"users": [...]` dentro `error`), `last_user_manager` 409, `unsupported_auth_source` 409, `internal` 500 |
  | OpenAPI | `GET /api/v1/openapi.json`, OpenAPI 3.1, `info.version` = versione del pacchetto, pubblica (`PublicRoute`) |
  | audit tenant | `user.create`, `user.update`, `user.disable`, `user.enable`, `user.delete`, `user.roles`, `user.password_reset`, `user.password_change`, `role.create`, `role.update`, `role.delete`; soggetto `username` o `slug` (per `role.update` e `user.roles` anche prima → dopo, senza password) |
  | audit piattaforma | stesse costanti con prefisso `tenant_` (`tenant_user.create`, `tenant_user.roles`, `tenant_user.password_reset`), soggetto `<slug>/<username>`; la voce va anche nell'audit del tenant con attore `piattaforma:<id amministratore>` |
  | migrazioni | `USER_MIGRATIONS` v3 (campi di default sugli utenti esistenti); seed ACL v9 (`Users` + indice `name_1` su `roles`) |

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (contratti) da solo.
- **Task 2** (regole nei servizi) e **Task 3** (scheletro v1: errore, cursore, estrattore, OpenAPI) **in parallelo** in worktree separati dopo il Task 1: il Task 3 usa le firme di `services::users`/`roles` scritte come stub nel Task 1 e non ne tocca i corpi. I giri di test non si sovrappongono.
- **Task 4** (rotte v1 di utenti, ruoli, me, piattaforma) dopo 2 e 3.
- **Task 5** (web) e **Task 6** (TUI) in parallelo dopo il Task 4; il Task 5 committa per primo i testi condivisi in `yggdrasil-ui/src/users.rs` e i tipi delle server function (Step 1), il Task 6 parte da quel commit.
- **Task 7** (prova `f4a`, documenti, `--all`) alla fine, da solo.

## Review Focus

1. **Scalata attraverso un'altra strada**: assegnare un ruolo alla creazione, modificare un ruolo già assegnato, togliere un ruolo potente a un altro, agire da breakglass, agire su un utente con un ruolo creato dalla piattaforma. Atteso: 403 `forbidden` in ogni caso. Test nel Task 2 (`create_with_role_above_own_is_forbidden`, `edit_role_checks_old_and_new_grants`, `cannot_remove_stronger_role`, `breakglass_does_not_grant`, `cannot_touch_privacy_admin_holder`).
2. **Utente fermato ma ancora dentro**: sessione aperta dopo disattivazione, cancellazione, reimpostazione; sessione vecchia sulla REST di oggi, nel pannello e nella TUI. Atteso: 401 al primo uso. Test nel Task 1 (`disabled_user_rest_401`, `deleted_user_rest_401`, `ui_disabled_user_unauthenticated`) e Task 2 (`reset_closes_all_sessions`).
3. **Password temporanea come accesso pieno**: con `must_change_password` la REST di oggi, una server function qualunque, la v1 e la TUI rispondono 403/limitato; il cambio e il logout funzionano. Test nel Task 1 (`must_change_blocks_rest`, `must_change_blocks_server_fn`) e Task 4 (`must_change_blocks_v1_except_password`).
4. **Tenant chiuso fuori**: l'ultimo gestore attivo con `Users: Scrittura` propria non si disattiva, non si cancella, non perde il ruolo, il ruolo non perde `Users: Scrittura`; due richieste concorrenti non lo aggirano. Test nel Task 2 (`last_manager_guard_on_every_path`, `last_manager_guard_concurrent`).
5. **Ingresso sbagliato della v1**: cookie vecchio, cookie di un tenant sospeso, `Yggdrasil-Tenant` diverso, cookie di piattaforma sulle rotte del tenant e viceversa. Atteso: 401 o 403 col corpo unico, mai 500 né dati. Test nel Task 3 (`legacy_cookie_401_on_v1`, `suspended_tenant_401`, `tenant_header_mismatch_403`, `platform_cookie_not_tenant`).

---

### Task 1: Contratti — modello, seed 9, migrazione 3, cookie e autenticazione comune

**Files:**
- Modify: `crates/yggdrasil-acl/src/module.rs` (`Users`), `role.rs` (`description: Option<String>` con `serde(default, skip_serializing_if)`), `seed.rs` (passo 9), crea `grants.rs` (confronti)
- Modify: `crates/yggdrasil-auth/src/user.rs` (campi, migrazione 3, funzioni), `session.rs`
- Modify: `crates/yggdrasil-server/src/{auth.rs,login.rs,ui_auth.rs}`, `services/mod.rs`; crea gli stub `services/{users.rs,roles.rs,actor.rs}`
- Test: `crates/yggdrasil-acl/src/grants.rs` (unitari), `crates/yggdrasil-server/tests/it/{auth.rs,login.rs,ui_auth.rs,tenant_migrations_startup.rs}`

**Interfaces:**
- Produces (acl): `Module::Users`; `pub fn own_levels(roles: &[Role]) -> BTreeMap<Module, Level>`; `pub fn grants_within(grants: &[GrantEntry], own: &BTreeMap<Module, Level>) -> bool`; `pub fn levels_within(target: &BTreeMap<Module, Level>, own: &BTreeMap<Module, Level>) -> bool`; `Module::ALL: [Module; 19]`, `Module::label_it(self) -> &'static str`, `Module::description_it(self) -> &'static str`.
- Produces (auth): `User { .., active: bool, auth_source: AuthSource, must_change_password: bool, updated_at: Option<DateTime>, last_login_at: Option<DateTime> }`; `enum AuthSource { Local }` serializzato `{kind: "local"}`; `find_user_by_id(db, id) -> Result<Option<User>, AuthError>`; `delete_user_sessions(db, user_id: &str, except_token: Option<&str>) -> Result<u64, AuthError>`; `pub fn session_cookie_value(slug: &TenantSlug, token: &str) -> String`; `pub fn split_session_cookie(value: &str) -> (Option<&str>, &str)` (slug facoltativo, token).
- Produces (server): `TenantPrincipal { user_id, roles, elevated, must_change_password: bool }`; `AuthRejection::PasswordChangeRequired` (403); stub con le firme del Task 2 (`unimplemented` vietato: gli stub restituiscono `Err(ServiceError::Internal)`).

- [x] **Step 1: Test del confronto dei livelli** — in `grants.rs`: `own_levels` prende il massimo per modulo; `grants_within` falso se una voce supera, vero con voci `Nessuno` su moduli assenti; `levels_within` vero per insiemi uguali (pari) e falso se un solo modulo supera.
- [x] **Step 2: Test del modello e delle migrazioni** — `tenant_migrations_startup::user_migration_3_backfills_fields` (utente scritto senza i campi → dopo la 3 `active: true`, `auth_source.kind == "local"`, `must_change_password: false`, `updated_at == created_at`); `seed_9_grants_users_to_tenant_admin_only`; `role_name_unique_index` (due ruoli con lo stesso `name` → duplicato); `setup_wizard::first_user_active_without_forced_change` (spec §16); `backup_ops::tenant_restore_keeps_user_fields` (`active`, `must_change_password`, `auth_source`, `description` dei ruoli tornano uguali dopo esportazione e ripristino del tenant).
- [x] **Step 3: Test dell'autenticazione comune** — `auth::disabled_user_rest_401`, `auth::deleted_user_rest_401`, `auth::must_change_blocks_rest` (403, corpo vuoto come le 403 di oggi), `auth::must_change_allows_logout`; `login::cookie_carries_slug` (valore `<slug>.<token>`), `login::legacy_cookie_still_valid_on_rest`, `login::cookie_slug_must_match_path` (401), `login::disabled_user_login_like_wrong_password` (stesso stato e corpo), `login::login_sets_last_login_at`; `ui_auth::ui_disabled_user_unauthenticated`, `ui_auth::must_change_blocks_server_fn`.
- [x] **Step 4: Eseguire i test e vederli fallire** — `packaging/dev/test.sh -p yggdrasil-acl grants` e `packaging/dev/test.sh -p yggdrasil-server auth:: login:: ui_auth:: tenant_migrations_startup::`. Atteso: FAIL (simboli mancanti).
- [x] **Step 5: Implementare** — modulo e seed 9 sul modello dei passi 7-8 (`grant_users_to_builtin_roles` / `revoke_users_from_all_roles`, più indice `name_1`); campi utente con default serde e migrazione 3; `split_session_cookie` divide sull'**ultimo** `.` solo se la parte prima è uno slug valido; `tenant_principal` legge l'utente (`find_user_by_id`), rifiuta assente o `active == false`, riporta `must_change_password`; `authenticate_tenant_user` e la guardia di `ui_auth` bloccano con `must_change_password` tutto salvo logout e le rotte di cambio password (`SelfRoute` del Task 4 e la server function del Task 5, elencate in una costante `PASSWORD_CHANGE_ROUTES`); `create_tenant_session` rifiuta `active == false` dopo la verifica (stesso costo), scrive `last_login_at`; il login emette il cookie nuovo. Gli stub dei servizi con le firme del Task 2.
- [x] **Step 6: Eseguire i test e vederli passare** — stessi comandi dello Step 4. Atteso: PASS; poi `packaging/dev/test.sh -p yggdrasil-server ui_routes_declared:: self_routes:: public_routes:: setup_wizard::` verdi.
- [x] **Step 7: fmt e clippy puliti**
- [x] **Step 8: Commit** — `feat: modello di utenti e ruoli, seed 9, migrazione 3 e controlli comuni di sessione`

### Task 2: Regole — servizi di utenti e ruoli (parallelo al Task 3)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/{actor.rs,users.rs,roles.rs,audit.rs}`, `services/platform_audit.rs`
- Modify (solo se serve una funzione d'accesso): `crates/yggdrasil-auth/src/user.rs`, `crates/yggdrasil-acl/src/assignment.rs`, `crates/yggdrasil-telephony/src/contacts/personal.rs` (`purge_user_data` già esistente)
- Test: crea `crates/yggdrasil-server/tests/it/users_service.rs`, `roles_service.rs`

**Interfaces:**
- Consumes: Task 1 (`own_levels`, `grants_within`, `levels_within`, `find_user_by_id`, `delete_user_sessions`).
- Produces (`services::actor`): `pub enum Actor { Tenant { user_id: String, own: BTreeMap<Module, Level>, priority: u8 }, Platform { admin_id: String } }`; `Actor::tenant(user_id: &str, roles: &[Role]) -> Actor` (ignora il breakglass); `Actor::audit_name(&self) -> String` (`user_id` o `piattaforma:<id>`).
- Produces (`services::users`): `UserView { id, username, display_name, email, active, auth_source, must_change_password, roles: Vec<String>, extension: Option<String>, created_at, updated_at, last_login_at }`; `UserFilter { q: Option<String>, active: Option<bool>, role: Option<String> }`; `PageRequest { limit: u32, after: Option<String> }`; `Page<T> { items: Vec<T>, next_after: Option<String> }`; `NewUser { username, display_name, email: Option<String>, password: Option<String>, roles: Vec<String> }`; `UserPatch { display_name: Option<String>, email: Option<Option<String>>, active: Option<bool> }`; `CreatedUser { user: UserView, generated_password: Option<String> }` (`Debug` a mano senza la password).
  - `list_users(state, tenant: &TenantContext, filter, page) -> Result<Page<UserView>, ServiceError>`
  - `get_user(state, tenant, id: &str) -> Result<UserView, ServiceError>`
  - `create_user(state, tenant, actor: &Actor, new: NewUser) -> Result<CreatedUser, ServiceError>`
  - `update_user(state, tenant, actor, id, patch: UserPatch) -> Result<UserView, ServiceError>`
  - `delete_user(state, tenant, actor, id) -> Result<(), ServiceError>`
  - `set_user_roles(state, tenant, actor, id, roles: Vec<String>) -> Result<UserView, ServiceError>`
  - `reset_password(state, tenant, actor, id, password: Option<String>) -> Result<Option<String>, ServiceError>`
  - `change_own_password(state, tenant, user_id, current: &str, new: &str, keep_token: &str) -> Result<(), ServiceError>`
  - `me(state, tenant, user_id) -> Result<MeView, ServiceError>` con `MeView { user: UserView, permissions: BTreeMap<Module, Level> }` (permessi effettivi, breakglass compreso).
- Produces (`services::roles`): `RoleView { slug, name, description, priority, grants: Vec<GrantEntry> /* tutti i moduli, in ordine di Module::ALL */, is_system, users: u64 }`; `NewRole { slug, name, description, priority: Option<u8>, grants: Vec<GrantEntry> }`; `RolePatch { name, description: Option<Option<String>>, priority, grants: Option<Vec<GrantEntry>> }`; `list_roles(state, tenant, page) -> Page<RoleView>`, `get_role`, `create_role(state, tenant, actor, NewRole)`, `update_role(state, tenant, actor, slug, RolePatch)`, `delete_role(state, tenant, actor, slug)`; `ModuleInfo { module, label, description, levels: [Level; 4] }`, `pub fn module_catalog() -> Vec<ModuleInfo>`.
- Produces: nuovi `ServiceError` solo se servono (`Forbidden`, `LastUserManager`, `PasswordChangeRequired`, `UnsupportedAuthSource`), mappati in `status()` (403, 409, 403, 409).

- [x] **Step 1: Test delle regole di concessione** — `roles_service.rs`: `create_role_above_own_is_forbidden` (tenant-admin con `PersonalData: Lettura` → `Forbidden`); `edit_role_checks_old_and_new_grants` (ruolo con `CallRecordings: Scrittura` creato da `Actor::Platform` non si modifica da tenant-admin nemmeno abbassandolo); `system_roles_read_only`; `delete_role_in_use_lists_users` (`InUse { by: ["operatore"] }`); `priority_above_own_is_forbidden`; `slug_rules` (`tenant-admin` riservato, maiuscole rifiutate); `module_catalog_has_every_module` (`Module::ALL.len()` voci, `Users` compreso).
- [x] **Step 2: Test delle regole sugli utenti** — `users_service.rs`: `create_with_role_above_own_is_forbidden`; `generated_password_shape` (20 caratteri dell'alfabeto dei Valori, `must_change_password: true`); `chosen_password_too_short` (422 `password`); `username_rules_and_duplicate` (409 `duplicate`); `cannot_touch_privacy_admin_holder` (update, disable, delete, reset, ruoli → `Forbidden` da tenant-admin; tutto permesso a un pari tenant-admin); `cannot_act_on_self` (disable, delete, ruoli → `Forbidden`); `cannot_remove_stronger_role`; `breakglass_does_not_grant` (`Actor::tenant` costruito con ruoli vuoti ma breakglass attivo → `Forbidden` su ogni scrittura); `last_manager_guard_on_every_path` (disable, delete, ruoli, modifica del ruolo che toglie `Users: Scrittura`, piattaforma che toglie i ruoli → `LastUserManager`); `last_manager_guard_concurrent` (due disattivazioni di due gestori in `tokio::join!` → una riesce, una `LastUserManager`); `reset_closes_all_sessions`; `change_own_password_keeps_current_session` (le altre sessioni sparite, quella di `keep_token` resta; vecchia password sbagliata → 422 `current_password`; nuova uguale → 422 `new_password`); `delete_cleans_everything` (assegnazione, sessioni, `personal_contacts`, `personal_settings`, legame dell'interno tolto e configurazione rigenerata); `list_paginates_without_repeats` (7 utenti, `limit 3` → 3+3+1, nessuna ripetizione, `next_after` `None` alla fine); `filters_q_active_role`; `platform_assigns_privacy_admin`; `audit_has_no_secrets` (ogni azione scrive la costante dei Valori; nessuna voce e nessuna riga del log catturato contiene la password usata).
- [x] **Step 3: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server users_service:: roles_service::`. Atteso: FAIL.
- [x] **Step 4: Implementare** — regole di spec §6-§8 sulle firme sopra. Ultimo gestore: l'operazione e il controllo dentro una transazione MongoDB (il pool di test è un replica set? verificare; altrimenti un documento di blocco per tenant `user_admin_lock` aggiornato con `findOneAndUpdate` intorno all'operazione) — scelta documentata nel commit. Cancellazione: riusa la pulizia dei personali (`purge_user_data`) e lo scollegamento di `set_user_link` (rigenerazione). Password generata con `rand::rngs::OsRng`.
- [x] **Step 5: Eseguire e vedere passare** — stesso comando dello Step 3. Atteso: PASS.
- [x] **Step 6: fmt e clippy puliti**
- [x] **Step 7: Commit** — `feat: regole di utenti e ruoli nei servizi, senza scalata dei permessi`

### Task 3: Scheletro della v1 — errore, cursore, estrattore, OpenAPI (parallelo al Task 2)

**Files:**
- Modify: `Cargo.toml` del workspace e di `yggdrasil-server` (`utoipa`), `crates/yggdrasil-server/src/{lib.rs,app.rs}`
- Create: `crates/yggdrasil-server/src/api_v1/{mod.rs,error.rs,page.rs,extract.rs}`
- Test: crea `crates/yggdrasil-server/tests/it/api_v1_core.rs`, `api_v1_inventory.rs`

**Interfaces:**
- Consumes: Task 1 (`split_session_cookie`, `tenant_principal`, `TenantPrincipal`).
- Produces: `pub struct ApiError { status: StatusCode, code: &'static str, message: String, field: Option<&'static str>, users: Option<Vec<String>> }` con `IntoResponse` e `impl From<ServiceError> for ApiError` (un solo punto di traduzione); `pub struct Cursor` con `encode(key: &str) -> String` e `decode(s: &str) -> Result<String, ApiError>`; `pub struct ListQuery { limit: Option<u32>, cursor: Option<String> }` con `to_page_request(self) -> Result<PageRequest, ApiError>`; `pub struct ListResponse<T> { items: Vec<T>, next_cursor: Option<String> }`; estrattori `V1Tenant { ctx: TenantContext, principal: TenantPrincipal, token: String }` (cookie `<slug>.<token>`, header `Yggdrasil-Tenant`, tenant attivo, origine sui metodi che scrivono, `must_change_password` → 403 `password_change_required` salvo le rotte in `PASSWORD_CHANGE_ROUTES`) e `V1Platform { admin_id }`; `pub fn v1_permission(module, level)` come `route_layer` che risponde col corpo unico; `pub fn router(state: AppState) -> Router` e `pub fn openapi() -> utoipa::openapi::OpenApi`; `GET /api/v1/openapi.json`.

- [x] **Step 1: Test dello scheletro** — `api_v1_core.rs` con una rotta di prova montata solo nei test (`GET /api/v1/_probe`, `Users: Elenco`): `no_cookie_401_body` (corpo `{"error":{"code":"unauthenticated",...}}`); `legacy_cookie_401_on_v1`; `suspended_tenant_401`; `tenant_header_mismatch_403` (`tenant_mismatch`); `tenant_header_match_ok`; `forbidden_body` (utente senza ruoli → 403 `forbidden`); `platform_cookie_not_tenant` (401); `cross_site_write_refused` (`Sec-Fetch-Site: cross-site` su `POST` → 403); `cursor_roundtrip_and_garbage` (400 `validation`, `field: "cursor"`); `limit_over_200_is_400`; `service_error_mapping` (ogni variante di `ServiceError` dà il codice dei Valori).
- [x] **Step 2: Test d'inventario** — `api_v1_inventory.rs`: `openapi_is_public_and_valid_3_1` (200 senza sessione, `openapi` inizia con `3.1`); `every_v1_route_is_documented_and_vice_versa` (percorsi e metodi del router `/api/v1` contro `paths` dell'OpenAPI, eccetto `openapi.json` e `_probe`); `every_v1_route_declares_permission` (ogni rotta ha `PermissionDeclaration`, `SelfRoute` o `PublicRoute`); `server_fn_prefix_never_v1` (nessuna server function registrata sotto `/api/v1`).
- [x] **Step 3: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server api_v1_core:: api_v1_inventory::`. Atteso: FAIL.
- [x] **Step 4: Implementare** — router `/api/v1` montato in `app.rs` prima del router del pannello; documento OpenAPI costruito con `utoipa` (`#[derive(ToSchema)]` sui tipi di risposta, `#[utoipa::path]` sulle rotte); il test d'inventario legge i percorsi dal router con la stessa tabella usata per montarli (una sola lista `V1_ROUTES` di `(metodo, percorso)` da cui nascono router e controllo), così non serve introspezione di axum.
- [x] **Step 5: Eseguire e vedere passare** — stesso comando. Atteso: PASS; `packaging/dev/test.sh -p yggdrasil-server app_router:: public_routes::` verdi.
- [x] **Step 6: fmt e clippy puliti**
- [x] **Step 7: Commit** — `feat: scheletro dell'API v1 con errore unico, cursore e OpenAPI`

### Task 4: Rotte v1 di utenti, ruoli, me e piattaforma

**Files:**
- Create: `crates/yggdrasil-server/src/api_v1/{users.rs,roles.rs,me.rs,platform.rs}`
- Modify: `crates/yggdrasil-server/src/api_v1/mod.rs`
- Test: crea `crates/yggdrasil-server/tests/it/api_v1_users.rs`, `api_v1_platform.rs`

**Interfaces:**
- Consumes: Task 2 (servizi), Task 3 (estrattori, `ApiError`, `ListQuery`, `ListResponse`).
- Produces: le rotte di spec §10.2 e §10.3 con i permessi della tabella; corpi JSON = `UserView`, `RoleView`, `MeView`, `ModuleInfo` serializzati con i nomi dei Valori; `POST /api/v1/users` e `password-reset` rispondono `{"user": ..., "generated_password": "..."}` solo se generata (campo assente altrimenti); `PASSWORD_CHANGE_ROUTES` contiene `POST /api/v1/me/password` e `GET /api/v1/me`.

- [x] **Step 1: Test delle rotte del tenant** — `api_v1_users.rs`: `crud_users_roundtrip` (201, 200, `PATCH` parziale, 204); `create_returns_generated_password_once` (il `GET` dopo non la contiene); `list_with_cursor` (`limit=1` porta a tutti, `next_cursor: null` in fondo); `roles_crud_and_catalog`; `must_change_blocks_v1_except_password` (`GET /api/v1/users` → 403 `password_change_required`; `GET /api/v1/me` 200 con `must_change_password: true`; `POST /api/v1/me/password` 204, poi `GET /api/v1/users` passa la guardia); `service_rules_surface_as_v1_codes` (scalata 403 `forbidden`, ultimo gestore 409 `last_user_manager`, ruolo in uso 409 `in_use` con `users`); `permissions_200_403` (un ruolo con `Users: Elenco` vede l'elenco, 403 sul dettaglio e sulle scritture); `openapi_lists_users_roles_me`.
- [x] **Step 2: Test delle rotte della piattaforma** — `api_v1_platform.rs`: `platform_creates_user_with_roles`; `platform_assigns_privacy_admin_then_tenant_admin_cannot_touch`; `platform_reset_closes_sessions`; `platform_routes_refuse_tenant_cookie` (401); `platform_audit_both_sides` (voce nell'audit della piattaforma e del tenant, attore `piattaforma:<id>`); `platform_last_manager_guard`.
- [x] **Step 3: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server api_v1_users:: api_v1_platform::`. Atteso: FAIL.
- [x] **Step 4: Implementare** — handler sottili: estrattore → servizio → `ApiError`/JSON; `Actor::tenant` dai ruoli del principale, `Actor::Platform` dal `V1Platform`.
- [x] **Step 5: Eseguire e vedere passare** — stesso comando più `api_v1_inventory::`. Atteso: PASS.
- [x] **Step 6: fmt e clippy puliti**
- [x] **Step 7: Commit** — `feat: API v1 di utenti, ruoli e profilo, e recupero dalla piattaforma`

### Task 5: Pannello web (parallelo al Task 6)

**Files:**
- Create: `crates/yggdrasil-ui/src/users.rs` (testi), `crates/yggdrasil-ui/src/pages/{users.rs,roles.rs,password.rs,platform_tenants.rs}`, server function in `crates/yggdrasil-ui/src/server/users.rs`, `crates/yggdrasil-server/src/ui_users.rs`
- Modify: `crates/yggdrasil-ui/src/{layout.rs,app.rs,lib.rs,server/manage.rs,server/mod.rs}`, `crates/yggdrasil-server/src/ui_auth.rs` (pagine e server function nell'inventario)
- Test: crea `crates/yggdrasil-server/tests/it/ui_users.rs`

**Interfaces:**
- Consumes: Task 2 (servizi), Task 1 (`PASSWORD_CHANGE_ROUTES`).
- Produces: pagine `/{t}/admin/users`, `/{t}/admin/roles`, `/{t}/password` (`TenantSelf`, raggiungibile con la sessione limitata), `/platform/admin/tenants` (elenco dei tenant con la sezione utenti); voce «Utenti e ruoli» in `tenant_nav_groups` con `Users: Elenco`, voce «Tenant» in `platform_nav`; server function con i nomi `ui_users_*`, `ui_roles_*`, `ui_change_password`, `ui_platform_tenant_users_*` (la TUI le chiama attraverso `ManageBackend`).

- [x] **Step 1: Testi condivisi e tipi delle server function** — `yggdrasil-ui/src/users.rs` (etichette, messaggi d'errore per ogni codice dei Valori, nomi dei moduli presi da `Module::label_it`) e firme delle server function; commit `feat: testi e tipi condivisi di utenti e ruoli` (punto di partenza del Task 6).
- [x] **Step 2: Test** — `ui_users.rs`: `pages_declared_with_permissions`; `nav_shows_users_only_with_permission`; `forced_change_redirects_to_password_page` (dopo il login con `must_change_password` ogni pagina porta a `/{t}/password`); `password_page_changes_and_unlocks`; `generated_password_dialog_shown_once`; `actions_hidden_when_forbidden` (righe dell'utente con `privacy-admin` senza azioni per tenant-admin); `role_editor_disables_levels_above_own`; `platform_tenant_users_section`.
- [x] **Step 3: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server ui_users:: ui_routes_declared::`. Atteso: FAIL.
- [x] **Step 4: Implementare** — pagine con soli componenti rust-ui (tabella, scheda, dialogo, select dei livelli), sul modello di `pages/contacts.rs` ed `extension_link.rs`.
- [x] **Step 5: Eseguire e vedere passare** — stesso comando, più `no_raw_controls` di `yggdrasil-ui`. Atteso: PASS.
- [x] **Step 6: Screenshot** — chiaro e scuro, 1440 e 390, delle quattro pagine e del dialogo della password; guardati.
- [x] **Step 7: fmt e clippy puliti**
- [x] **Step 8: Commit** — `feat: pagine di utenti, ruoli, cambio password e utenti dei tenant della piattaforma`

### Task 6: TUI (parallelo al Task 5, dopo il suo Step 1)

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/{users.rs,roles.rs,password.rs}`, `crates/yggdrasil-server/src/tui_channel/users.rs`
- Modify: `crates/yggdrasil-tui/src/{protocol.rs,ui/mod.rs,ui/app.rs,ui/layout.rs}`, `crates/yggdrasil-server/src/tui_channel/{mod.rs,dispatch.rs}`
- Test: `crates/yggdrasil-server/tests/it/tui_channel.rs`, unitari in `crates/yggdrasil-tui/src/ui/users.rs`

**Interfaces:**
- Consumes: Task 5 Step 1 (testi, server function), Task 2 (servizi via `ManageBackend`).
- Produces: `Op::{UsersList, UserGet, UserCreate, UserUpdate, UserDelete, UserSetRoles, UserResetPassword, RolesList, RoleGet, RoleCreate, RoleUpdate, RoleDelete, ModuleCatalog, PasswordChange, PlatformTenantUsersList, PlatformTenantUserCreate, PlatformTenantUserSetRoles, PlatformTenantUserResetPassword}`; `is_platform()` vero solo per le quattro `PlatformTenantUser*`; conteggio di `op_name_is_the_wire_tag_for_every_variant` aggiornato al nuovo totale.

- [x] **Step 1: Test** — `tui_channel::users_ops_follow_permissions` (Elenco vede, Scrittura scrive, regole del servizio come errori leggibili); `tui_channel::must_change_password_only_allows_change`; `tui_channel::platform_user_ops_need_platform_session`; unitari del form (username valido, password ≥ 8, livelli sopra i propri non selezionabili).
- [x] **Step 2: Eseguire e vedere fallire** — `packaging/dev/test.sh -p yggdrasil-server tui_channel::` e `packaging/dev/test.sh -p yggdrasil-tui users`. Atteso: FAIL.
- [x] **Step 3: Implementare** — schermate sul modello di `ui/contacts.rs` e `ui/form.rs`; dopo il login con `must_change_password` la TUI apre solo la schermata del cambio.
- [x] **Step 4: Eseguire e vedere passare** — stessi comandi. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit** — `feat: utenti, ruoli e cambio password nella TUI`

### Task 7: Prova end-to-end f4a, documenti, suite completa

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f4a`, `known` e `deps` di `e2e_select`: `[f4a]=16c`), `packaging/install-test.sh` se serve, `README.md`, `packaging/README.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`, `docs/roadmap.md`, `docs/superpowers/specs/2026-12-08-phase4-decomposition.md` (se l'esecuzione cambia qualcosa)

- [x] **Step 1: Sezione f4a** — i casi 1-11 di spec §17, con `curl` sulla v1 (cookie `<slug>.<token>` dal login), il login di `operatore`, `GET /api/v1/openapi.json`, `docker`/`mongosh` dal relay solo per i controlli di cancellazione; diagnostica stampata **prima** di ogni `check` (che esce al primo errore).
- [x] **Step 2: Prova debian** — `E2E_SECTIONS=f4a` con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR` esportati (riferimento `memory/reference_install-test-env.md`); atteso: tutte le verifiche OK.
- [x] **Step 3: Prova alpine** — stessa sezione, in parallelo alla debian (nomi dei container legati al PID); atteso: OK.
- [x] **Step 4: Prova completa** — debian e alpine senza `E2E_SECTIONS`; atteso: tutte le sezioni OK, con le 16x invariate.
- [x] **Step 5: Suite completa** — `packaging/dev/test.sh --all`; atteso: tutto verde.
- [x] **Step 6: Documenti** — README (utenti, ruoli, regole di concessione, recupero dalla piattaforma, v1 e OpenAPI), packaging/README (sezione `f4a`), JOURNAL, STATE (prossima azione: pezzo 2), roadmap (eccezione «utenti oltre al primo in MongoDB» chiusa; Fase 4 in corso).
- [x] **Step 7: Commit e merge** — `test: prova end-to-end f4a e documenti del pezzo 1`; merge locale in `develop`; worktree e branch rimossi.

## Ruling del piano

1. Ruling: `PASSWORD_CHANGE_ROUTES` come unica lista delle eccezioni alla sessione limitata — una lista sola letta da REST, v1, pannello e TUI evita che una superficie ne dimentichi una — costo: una costante condivisa fra moduli.
2. Ruling: una sola tabella `V1_ROUTES` da cui nascono router e test d'inventario — axum non espone l'elenco delle rotte — costo: le rotte v1 si dichiarano in un punto solo.
3. Ruling: la guardia dell'ultimo gestore in transazione o con un blocco per tenant, scelta dal Task 2 dopo aver verificato il pool di test — la regola deve reggere richieste concorrenti — costo: un documento di blocco in più se il replica set non c'è.
4. Ruling: pagina «Tenant» nuova nella piattaforma — oggi non esiste una pagina del tenant dove mettere la sezione utenti della spec §11 — costo: una voce di menu in più.
