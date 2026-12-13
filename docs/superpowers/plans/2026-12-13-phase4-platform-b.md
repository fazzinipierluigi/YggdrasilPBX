# Migrazione della piattaforma, parte b (Fase 4, pezzo 8b) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** sicurezza (14 rotte), backup e ripristino (9) e SIP TLS (3) nella v1 sotto `/api/v1/platform/…` con la sola sessione della piattaforma, OpenAPI, audit con amministratore e IP; pagina della documentazione `GET /api/v1/docs` con Scalar self-hosted (2 rotte pubbliche); 20 rotte di `security/rest.rs`, `backup/rest.rs` e `sip_tls/rest.rs` tolte con i tre file, il download dei backup passato a `panel_files::platform_router`; `/api/v1/platform/…` «web della piattaforma» per il firewall; inventario unico delle 187 rotte tolte nella Fase 4; test Rust e sezioni end-to-end convertiti. Prova end-to-end `f4j`. Dopo il pezzo `app.rs` monta solo v1, pannello, rotte interne, login, `/healthz` e `/_prov`.

**Architecture:**
- **v1** (`crates/yggdrasil-server/src/api_v1/`): quattro moduli nuovi, `platform_security.rs`, `platform_backup.rs`, `platform_sip_tls.rs` (ciascuno con `ROUTES: &[V1Route]`, `#[derive(OpenApi)] struct Doc`, una `PlatformRoute` per rotta, estrattore `V1Platform`, scritture con `V1Platform::ctx_for_write`) e `docs.rs` (con `docs/scalar-theme.css`, due `PublicRoute`, nessun `Doc`). Il Task 1 li crea vuoti e li unisce in `all_routes()` e `openapi()`: i task paralleli non toccano `mod.rs`. Elenchi in memoria con `page::paginate`, salvo gli eventi (cursore sul `seq` del rilevatore). Tipi v1 propri del §7 della spec nei moduli che li usano.
- **Servizi**: funzioni nuove accanto a quelle di oggi (`security::{patch_access, patch_settings, ban, network}`, `backup::patch_settings`); `EventRow::seq` e `Outcome::name()` nel rilevatore; `require_client_addr` in `platform_auth`. I Task 2 e 3 toccano servizi diversi (`services/security.rs` e `services/backup.rs`).
- **Errori**: codici nuovi `operation_failed` (500) e `restart_required` (409), `LockOut` con l'IP nel messaggio, in tutta la v1 (Task 1); traduzioni locali `backup_error` e `sip_tls_error` nei moduli v1 (Task 3), sul modello di `firmware_error` di 8a.
- **Documentazione**: bundle di `@scalar/api-reference` 1.x vendorizzato in `crates/yggdrasil-server/vendor/scalar/` con `include_bytes!`, script d'avvio e tema nostri, CSP stretta, nessuna risorsa esterna; ripiego Swagger UI 5 (spec §11.3).
- **Rimozione**: i tre file `rest.rs` spariscono nel Task 5; il download del pannello si sposta nel Task 3 (vedi Ruling 3 del piano).

**Tech Stack:** Rust (axum 0.8, tokio, utoipa 5, serde, sha2 già nella workspace), bash per le prove end-to-end, Node con lo strumento di `packaging/dev/ui-screenshots.mjs` per la prova headless (solo macchina di sviluppo). Nessun pacchetto nuovo nel `Cargo.lock`; il bundle di Scalar è un file vendorizzato, non una dipendenza.

**Spec:** `docs/superpowers/specs/2026-12-13-phase4-platform-b-design.md` (autorità; i § citati sono suoi; commit `998e509`). Modello: `docs/superpowers/plans/2026-12-12-phase4-platform-a.md` e le lezioni di 7a, 7b e 8a in `docs/progress/JOURNAL.md`. Nessuna ADR nuova, nessuna migrazione di dati.

## Global Constraints

- **Git**
  - Il branch parte da `develop`, che contiene il merge di 8a (`6baf9b3`) e i commit di spec e piano.
  - Worktree `.claude/worktrees/phase4-platform-b`, branch `feat/phase4-platform-b`. I task paralleli lavorano in due worktree, **A** e **B** (`.claude/worktrees/phase4-platform-b-a`, `…-b`, da `feat/phase4-platform-b` dopo il Task 1), e si uniscono al branch appena verdi.
  - **Ogni worktree ha il proprio `target/`**: mai un `CARGO_TARGET_DIR` condiviso fra checkout. `target/site` è una copia vera (`cp -a`). L'archivio di Asterisk (`asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`) si collega nel worktree con `ln -f` dal checkout principale.
  - Commit in italiano, **senza alcuna attribuzione AI**: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - **Nessun push.** A fine branch, merge locale in `develop`. Non toccare i file non tracciati del checkout principale: `uas.out`, `uas.pid`, `.superpowers/`, `.claude/`.
- **Lingua:** testi, commenti, commit e documenti in italiano con gli accenti corretti. Identificatori Rust, percorsi e campi della v1 in inglese; valori del dominio come sono (`fidata`, `solo_fidate`, `ignorato_fidato`, `manuale`, …).
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali, configurazione, script e file non Rust.
- **Qualità:**
  - Nessun `unwrap`, `expect`, `panic!` o `todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e con `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, puliti, in due chiamate separate. **Mai `cargo fmt --all` senza `--check`**: si formattano solo i file toccati (`rustfmt --edition 2024 <file>`). I task che toccano script chiudono anche con `bash -n` e `shellcheck` sugli script toccati.
  - Nessun messaggio d'errore della v1 riporta il testo di MongoDB, di `age`, di un errore di I/O o di un'altra libreria (spec §4, §17): testo nostro, dettaglio nel log.
  - Mai la chiave di recupero, un PEM, una password, un token o il contenuto di un backup in una risposta JSON, un log, un'audit o un `Debug`.
- **Test**
  - **Solo** con `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p <crate> <filtro>`, in primo piano: il comando intero va scritto ogni volta. I test d'integrazione del server sono moduli di `crates/yggdrasil-server/tests/it/`. `--all` una volta sola, nel Task 8.
  - **Mai test in background, mai due giri di test insieme** fra agenti o fra worktree: il pool MongoDB è condiviso. Al più due compilazioni insieme.
  - Se sccache dà «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f` né attese con `pgrep -f`: fermare e aspettare per PID.
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
  - Le app di prova della piattaforma vengono da `tests/it/common/config_v1.rs` (`ConfigFx::platform_cookie`, app con lo strato `x-test-ip` e variante senza, `capture_logs`), già nate in 8a.
- **Prove end-to-end:** `packaging/install-test.sh <sistema>` con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR=$HOME/.config/yggdrasil-dev/age-static` esportati, sezioni ridotte con `E2E_SECTIONS`. **Debian-12 e alpine-3.22 in sequenza, mai in parallelo.** La **16s** si prova solo se `uname -r` è uguale al nome di una cartella di `/usr/lib/modules` (il 2026-12-13: kernel 7.3.5, moduli 7.3.8, quindi no); altrimenti la si esclude da `E2E_SECTIONS` e si scrive nel log del task e nel JOURNAL «16s non provata: kernel `<uname -r>`, moduli `<elenco>`».
- **UI:** solo componenti e blocchi rust-ui, nessun controllo nativo né shell a mano. Il pannello e la TUI non cambiano (spec §16) salvo: il link «Documentazione dell'API» nella pagina delle applicazioni del tenant (`crates/yggdrasil-ui/src/pages/applications.rs`, Task 4), `ui_security.rs` che usa `Outcome::name()` (Task 1), `ui_backup.rs` e i commenti di `yggdrasil-ui/src/server/{security,backup}.rs` (Task 3 e 5). Ogni altro diff in `crates/yggdrasil-tui`, `crates/yggdrasil-ui`, `src/ui_*.rs` o `src/tui_channel/` è un errore. Il link «Scarica» dei backup resta `/platform/backup/file/{nome}`.
- **Invarianti:**
  - Ogni rotta `/api/v1/platform/…` nuova: estrattore `V1Platform`, una `PlatformRoute`, `#[utoipa::path]` con tag `platform`, `security(("platform_session" = []))`, 401 su tutte, 403 sulle scritture, nessun 429; scritture con `ctx_for_write` (403 `forbidden` senza `ClientAddr`).
  - Un `PATCH` valida tutto prima di scrivere, scrive una volta, scrive l'audit della funzione su cui poggia una volta; campo assente invariato, `null` 422 (nessun campo di 8b lo ammette), `{}` 422, `deny_unknown_fields` sui corpi di primo livello; gli oggetti annidati delle regole si sostituiscono interi.
  - Valori del dominio letti come stringa nei corpi e nei filtri (`zone`, `scope`, i quattro campi dell'accesso, `kind`, `history`, `implicit`, `source`, `outcome`): un valore sconosciuto è 422 `validation` sul campo con un testo nostro.
  - Date RFC 3339 in UTC.
  - Le funzioni di servizio usate da pannello e TUI non cambiano firma né comportamento (il campo `archive` di `from_restore_error`, previsto in origine dalla spec §17.2, non c'è: vedi la nota datata 2026-12-13 al §17.2, Ruling 5).
- **Compatibilità:**
  - Cambiano di proposito: `security_api.rs`, `backup_api.rs`, `sip_tls_api.rs`, `ui_backup.rs`, `api_v1_inventory.rs`, le dichiarazioni delle liste in `api_v1_config_inventory.rs`, `api_v1_call_apps_inventory.rs`, `api_v1_provisioning_inventory.rs` (solo `pub(crate)`, contenuto invariato), `security_firewall.rs` o il test unitario di `firewall.rs`, `api_v1_core::service_error_mapping` (solo `LockOut` e i codici nuovi), le sezioni end-to-end del §24 della spec (compresa la f4a).
  - Ogni altro test esistente modificato è un errore, in particolare `ui_security`, `ui_sip_tls`, `security_*` (salvo il firewall), `backup_{archive,cli,mongo,ops}`, `tui_channel` e i test della TUI.
- **Valori**

  | Voce | Valore |
  |---|---|
  | moduli v1 | `api_v1/platform_security.rs` (14), `platform_backup.rs` (9), `platform_sip_tls.rs` (3), `docs.rs` (2); totale 28 (26 `PlatformRoute`, 2 `PublicRoute`) |
  | rotte | tabella del §22 della spec, percorsi esatti |
  | rotta del pannello | `GET /platform/backup/file/{nome}` in `panel_files::platform_router`, sessione della piattaforma, anche senza `ClientAddr`, errori in testo semplice, `PanelRoute { route, reason }` |
  | elenchi | `limit` 1-200 (predefinito 50); filtri: reti `zone`, `implicit`; blocchi `history`, `scope`; eventi `source`, `outcome`, `ip` (cursore = `seq` dell'ultimo evento, pagina dopo con `seq` minore, `seq` uscito dall'anello → pagina vuota); file dei backup `kind` |
  | stati | `POST` 201 (backup `run` 202 con `Location: /api/v1/platform/backup/files/{name}`), `PATCH` 200 con la vista riletta, `DELETE` 204, ripristino 200, reload 200; tabelle del §10 e del §17 della spec |
  | codici nuovi | `operation_failed` (500), `restart_required` (409); `LockOut` → 409 `conflict` «Il salvataggio escluderebbe il tuo indirizzo <ip> dal pannello della piattaforma.» |
  | audit | voci del §18 della spec, amministratore e IP del `ClientAddr`; nessuna azione nuova |
  | documentazione | `GET /api/v1/docs` (`text/html; charset=utf-8`, `no-cache`, CSP del §11.6 esatta), `GET /api/v1/docs/{asset}` con `scalar-<SCALAR_VERSION>.js` (`public, max-age=31536000, immutable`), `docs-<CARGO_PKG_VERSION>.js` e `.css` (`no-cache`); tutte con `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`; altro nome 404 `not_found` |
  | CSP | `default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'` (aggiunte solo come dice §11.6) |
  | test nuovi | `api_v1_docs.rs` (Task 4), `api_v1_legacy_inventory.rs` (Task 5), creati vuoti e registrati dal Task 1 |
  | e2e | sezione `f4j`, `[f4j]=16c` in `e2e_select`, dopo la `f4i` e prima della 17; reti `198.51.100.0/24` (bloccata) e `192.0.2.0/24` (fidata), IP `203.0.113.77`, prefisso `f4j`, applicazione `f4j-app` (`Users: Lettura`); valori verificati dal Task 1 |

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (ricognizione e contratti) da solo, per primo, nel worktree del branch. Gli altri partono solo con il resoconto scritto e i contratti committati.
- Dopo il Task 1, **in parallelo** in due worktree (al più due compilazioni insieme, giri di test in fila con il `flock`):
  - **worktree A**: Task 2 (sicurezza, 14 rotte), poi Task 4 (documentazione);
  - **worktree B**: Task 3 (backup e SIP TLS, 12 rotte).
  
  File comuni fra i Task 2-4 dopo il Task 1: solo `tests/it/api_v1_inventory.rs`, in punti diversi (Task 3: la `PanelRoute` del download; Task 4: le due voci delle eccezioni). Conflitti attesi: al più due righe vicine, da unire a mano.
- **Task 5** (rimozione, inventario) nel worktree A e **Task 6** (sezioni end-to-end) nel worktree B dopo i Task 2-4, **in parallelo**: file disgiunti. Il Task 6 lancia le prove end-to-end solo quando il Task 5 non compila.
- **Task 7** (`f4j`) dopo i Task 5 e 6. **Task 8** (suite completa, documenti, merge) alla fine, da solo.

## Review Focus

1. **`PATCH` che riapre o rimette i predefiniti**: `PATCH …/security/access {"provisioning": "solo_fidate"}` con `sip` a `solo_fidate` salvato (oggi il `PUT` lo rimette a `"tutti"`); `PATCH …/backup/settings {"keep": 5}` (oggi `pianificato`, `ora` e `includi_segreterie` tornano ai predefiniti); `PATCH …/rules` con la sola `ban_base_s`. Atteso: assenti invariati, una voce d'audit. Test `access_patch_keeps_absent`, `rules_patch_keeps_absent` (Task 2), `backup_settings_patch_keeps_absent` (Task 3); casi 4, 7, 9 della `f4j`.
2. **Anti-chiusura dalla v1**: `PATCH …/access {"web_platform": "solo_fidate"}`, `POST …/networks` di una rete `bloccata` che contiene l'IP della richiesta, `POST …/bans` dell'IP della richiesta. Atteso: 409 `conflict` con l'IP nel messaggio, nulla scritto. Test `lockout_409_with_ip` (Task 2) con l'IP di `x-test-ip`.
3. **Testi di libreria e segreti nei backup**: ripristino da un archivio cifrato con un'altra chiave, backup su un disco pieno, MongoDB non raggiungibile durante il backup; risposta di stato con la chiave. Atteso: 422 su `name` col testo fisso, 507, 500 `operation_failed` col testo di `failure_message`; nessun testo di `age`/MongoDB/I/O nella risposta, nessuna chiave. Test `library_text_never_leaks`, `recovery_key_never_in_v1` (Task 3); caso 13 della `f4j`.
4. **Pagina della documentazione che fa uscire la sessione o carica da fuori**: una prova dalla pagina con il cookie del pannello nello stesso browser; un bundle nuovo con un host non elencato; il token salvato in `localStorage`. Atteso: nessun header `Cookie` nella prova, nessuna richiesta fuori origine, test degli host rosso, `persistAuth: false`. Test `bundle_hosts_are_listed`, `boot_script_has_no_proxy_and_no_external_url` (Task 4) e prova headless (Task 4, Step 7).
5. **Rotte della piattaforma raggiungibili da fuori**: con `web_piattaforma: solo_fidate` una chiamata v1 della piattaforma da una rete non fidata; un Bearer o la sessione di un tenant su una rotta della piattaforma; una scrittura senza `ClientAddr`. Atteso: 403 dal firewall, 401, 403 `forbidden`. Test `v1_platform_paths_are_platform` (Task 1), `platform_session_only` e `write_without_client_addr_403` (Task 2 e 3); casi 2 e 12 della `f4j`.

---

### Task 1: Ricognizione e contratti comuni

**Files:**
- Create: `docs/progress/tasks/2026-12-13-ricognizione-piattaforma-8b.md`
- Create: `crates/yggdrasil-server/src/api_v1/{platform_security,platform_backup,platform_sip_tls,docs}.rs` (vuoti: `ROUTES = &[]`, `Doc` senza percorsi nei primi tre); `crates/yggdrasil-server/tests/it/{api_v1_docs,api_v1_legacy_inventory}.rs` vuoti e registrati in `tests/it/main.rs`
- Modify: `crates/yggdrasil-server/src/api_v1/mod.rs` (moduli, `all_routes()`, `openapi()`), `api_v1/error.rs` (§17.1), `api_v1/extract.rs` (`QUERY_FIELDS`, `BODY_FIELDS`)
- Modify: `crates/yggdrasil-server/src/platform_auth.rs` (`require_client_addr` spostata da `security/rest.rs`), `security/rest.rs`, `backup/rest.rs`, `sip_tls/rest.rs`, `panel_files.rs` (usano la nuova posizione), `security/detector.rs` (`Outcome::name`, `EventRow::seq`), `ui_security.rs` (usa `Outcome::name`), `security/firewall.rs` (§14), `services/backup.rs` (`archive` in `from_restore_error`, solo quella riga)
- Modify: derive `ToSchema` del §21 della spec: `Zone`, `Access`, `BanScope`, `BanRule`, `RuleId`, `RuleSettings`, `TenantTlsUse`, `CertSource` in `crates/yggdrasil-telephony` dietro `#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]`; diretta su `SipTlsStatus`, `ActiveCertView`, `LastErrorView`, `CheckResult`, `BackupKind` nel server
- Modify: `tests/it/api_v1_config_inventory.rs`, `api_v1_call_apps_inventory.rs`, `api_v1_provisioning_inventory.rs` (le liste delle rotte tolte diventano `pub(crate) const`, contenuto invariato), `tests/it/api_v1_core.rs` (`service_error_mapping`: `LockOut` e codici nuovi), `tests/it/api_v1_inventory.rs` (`NOT_IN_OPENAPI` da `&str` a elenco `&[&str]` con il solo `/api/v1/openapi.json`)

**Interfaces:**
- Produces (`api_v1`): `all_routes()` e `openapi()` con i quattro moduli; `docs::ROUTES` entra in `all_routes()`, non in `openapi()`.
- Produces (`api_v1::error`): `ApiError::from(ServiceError::LockOut { ip })` → 409 `conflict`, messaggio «Il salvataggio escluderebbe il tuo indirizzo <ip> dal pannello della piattaforma.»; costruttori `ApiError::operation_failed(message: impl Into<String>) -> ApiError` (500) e `ApiError::restart_required(field: &str, message: impl Into<String>) -> ApiError` (409, `field`); `ErrorDetail` elenca i due codici nuovi. `ServiceError::Failed` resta `internal`.
- Produces (`api_v1::extract`): `QUERY_FIELDS` con in fondo `zone`, `implicit`, `history`, `scope`, `source`, `outcome`, `ip` (quelli già presenti, come `kind`, non si ripetono); `BODY_FIELDS` con i campi dei corpi dei §8-§10 (`network`, `zone`, `note`, `sip`, `web_tenant`, `web_platform`, `provisioning`, `ip`, `duration_s`, `scope`, `sip_password`, `sip_scan`, `web_login`, `prov_scan`, `ban_base_s`, `ban_max_s`, `repeat_memory_s`, `scheduled`, `time`, `keep`, `include_voicemail`, `tenant`, `enabled`, `confirm_restart`; i presenti non si ripetono).
- Produces (`platform_auth`): `pub async fn require_client_addr(request: Request, next: Next) -> Response` (stesso comportamento di oggi; `security::rest` non la definisce più).
- Produces (`security::detector`): `impl Outcome { pub fn name(self) -> &'static str }` (i nomi di oggi di `outcome_name`); `EventRow { seq: u64, … }` assegnato crescente dall'anello (parte da 1, riparte col processo).
- Produces (`security::firewall`): `service_of("/api/v1/platform/…") == Some(Service::WebPlatform)`; `/api/v1/docs`, `/api/v1/openapi.json` e le altre `/api/v1/…` restano `WebTenant`.
- Produces (`services::backup`): l'archivio illeggibile in `from_restore_error` dà `Invalid` sul campo `archive` (testo di oggi invariato, letto solo dal log). Nota 2026-12-13: nessun campo `archive`, vedi la nota al §17.2 della spec (Ruling 5).
- Produces (test): `pub(crate) const` delle liste di 7a (71), 7b (60), 8a (36: le due liste `TENANT_GONE` e `PLATFORM_GONE`), con i nomi che il Task 1 sceglie e scrive nel resoconto per il Task 5.
- Produces: il resoconto (Step 1-4).

- [x] **Step 1: Ricognizione dei test Rust.** Per `security_api.rs`, `backup_api.rs`, `sip_tls_api.rs`, `ui_backup.rs`: ogni test, le rotte che chiama, la sostituta (v1 o rotta del pannello) e le asserzioni (`grep -c assert`: oggi 155, 124, 145, 68) come linea di base; altri file che montano `security::rest`, `backup::rest` o `sip_tls::rest` (atteso: nessuno). Verificare campo per campo che `RuleSettings`, `CheckResult`, `SipTlsStatus`, `ActiveCertView`, `LastErrorView`, `TenantTlsUse` abbiano nomi inglesi, date RFC 3339 e nessun segreto (spec §7); se no, tipo v1 nuovo, annotato. Mappare ogni variante di `SecurityError` e di `SipTlsServiceError` al campo e al codice della v1 (§8.5, §10). Verificare che pannello e TUI non leggano il campo `nome` dell'errore dell'archivio illeggibile (§17.2).
- [x] **Step 2: Ricognizione end-to-end.** Per 16m, 16n, 16o, 16q, 16r, 16s, 16t, 16u, 16v, f4b, f4i: chiamate di 8b (non righe; la spec conta 108 righe), aiuti con percorsi di 8b (`sec_send`, `sec_add_network`, `sec_remove_network`, `bk_send` e quelli dentro le sezioni), dove si converte ognuno, conversione secondo §24.2, numero di `check` per sezione come linea di base; i download che provano la pagina (restano sulla rotta del pannello) separati da quelli che provano la REST. Riga del filtro dei prefissi della f4a. Un conteggio diverso dalla spec si annota con il motivo.
- [x] **Step 3: Dipendenze delle sezioni.** Per ogni sezione dello Step 2: le risorse di 8b che usa e non crea (reti, blocchi, backup, stato del SIP TLS, file in `/root/`), la sezione che le crea, e se manca in `deps` di `e2e_select` (oggi `[16r]=16o [16s]=16o [16t]=16c [16u]=16c [16v]=16c`, …), la dipendenza da dichiarare nel Task 6.
- [x] **Step 4: Valori della f4j e comportamenti.** Grep sull'intero script: `198.51.100.0/24`, `192.0.2.0/24`, `203.0.113.77`, `f4j` liberi (se occupati: cambiarli qui, nei Valori del piano e nel §25 della spec con nota datata). Dal codice: ordine di oggi di reti, blocchi, eventi, file; testi di `reason` delle zone implicite; come i test di oggi provocano disco pieno, backup in corso e archivio illeggibile; come lo stato del SIP TLS del container è lasciato dalla 16r (fonte presente o no).
- [x] **Step 5: Test dei contratti.** In `api_v1/error.rs` (`#[cfg(test)]`): `lockout_message_has_ip` (`LockOut { ip: "198.51.100.7" }` → 409 `conflict`, messaggio uguale al testo dei Valori), `operation_failed_is_500`, `restart_required_is_409_with_field`. In `api_v1_core::service_error_mapping` la nuova attesa di `LockOut`. In `security/detector.rs`: `outcome_names_are_stable` (sei nomi del §8.4), `event_seq_increases` (tre eventi → `seq` 1, 2, 3; oltre 500 il più vecchio esce e `seq` continua). In `security/firewall.rs`: `v1_platform_paths_are_platform` (`/api/v1/platform/security/access` → `WebPlatform`; `/api/v1/docs`, `/api/v1/users` → `WebTenant`). In `tests/it/api_v1_legacy_inventory.rs`: `old_lists_have_expected_sizes` (71, 60, 36 dalle costanti esposte).
- [x] **Step 6: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1::error security::detector security::firewall api_v1_core::service_error_mapping api_v1_legacy_inventory::`. Atteso: FAIL.
- [x] **Step 7: Implementare** mappatura e costruttori, moduli vuoti, campi di `extract.rs`, `require_client_addr` spostata (i tre `rest.rs` e `panel_files.rs` la importano da `platform_auth`), `Outcome::name` (anche `security/rest.rs` la usa), `EventRow::seq`, firewall, campo `archive`, derive (nessuno schema pubblicato finché un `Doc` non lo usa), liste `pub(crate)`, `NOT_IN_OPENAPI` come elenco, file di test vuoti registrati.
- [x] **Step 8: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_ security_ backup_ sip_tls_api ui_security ui_backup ui_sip_tls panel_files` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony security`. Atteso: PASS; nessun test esistente cambiato salvo quelli della Compatibilità.
- [x] **Step 9: Resoconto.** Scrivere `docs/progress/tasks/2026-12-13-ricognizione-piattaforma-8b.md`: tabelle degli Step 1-3 con le linee di base, mappature degli errori, valori e comportamenti dello Step 4, nomi delle costanti esposte, scostamenti dalla spec.
- [x] **Step 10: fmt e clippy puliti**
- [x] **Step 11: Commit.** `feat: contratti della migrazione della piattaforma, parte b, e ricognizione`

### Task 2: Sicurezza nella v1 (worktree A, dopo il Task 1, parallelo al Task 3)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/security.rs` (`AccessPatch`, `patch_access`, `RulesPatch`, `patch_settings`, `ban`, `network`), `crates/yggdrasil-server/src/api_v1/platform_security.rs`
- Test: `crates/yggdrasil-server/tests/it/security_api.rs` (convertito alla v1)

**Interfaces:**
- Consumes: Task 1 (`V1Platform::ctx_for_write`, `LockOut`, `Outcome::name`, `EventRow::seq`, campi, derive); `services::security::{networks, add_network, remove_network, access, set_access, bans, add_ban, remove_ban, events, settings, set_settings, check}` (nomi esatti dal resoconto).
- Produces (servizi): `security::patch_access(state: &AppState, ctx: &PlatformCtx, patch: AccessPatch) -> Result<ServiceAccess, ServiceError>` con `AccessPatch { sip, web_tenant, web_platform, provisioning: Option<Access> }`, sotto `WRITE_LOCK`, una chiamata a `set_access` (anti-chiusura e `security.access.set` di oggi); `security::patch_settings(state, ctx, patch: RulesPatch) -> Result<RulesInput, ServiceError>` con ogni campo di `RulesInput` come `Option` (regole intere), sopra `set_settings` (`security.settings.set` una volta); `security::ban(state, id: &str) -> Result<Ban, ServiceError>` (attivo o finito negli ultimi 30 giorni, altrimenti `NotFound`); `security::network(state, cidr: &str) -> Result<NetworkView, ServiceError>` sopra `networks()` (salvate e implicite).
- Produces (v1): le 14 rotte del §8; viste `NetworkView { network, zone, note, implicit, reason }`, `AccessView { sip, web_tenant, web_platform, provisioning }`, `BanView { id, ip, rule, scope, started_at, ends_at, repeat_count, created_by, active }`, `SecurityEventView { seq, at, source, rule, ip, outcome, detail }`, `RulesView` (con `repeat_memory_s`), `CheckReport { checks: Vec<CheckResult> }`; corpi `NetworkCreateBody`, `AccessPatchBody`, `BanCreateBody { ip, duration_s, scope? }`, `RulesPatchBody` (`deny_unknown_fields`, valori del dominio come `String`).

- [x] **Step 1: Test** in `security_api.rs`, convertendo i test di oggi secondo il resoconto (asserzioni ≥ 155) e aggiungendo:
  - accesso: `platform_session_only` (ognuna delle 14 rotte: 401 senza credenziale, col Bearer di un'applicazione, con la sessione di un tenant; 2xx col cookie della piattaforma); `write_without_client_addr_403` (`POST …/networks` senza strato: 403 `forbidden` con corpo dell'errore unico, nulla cambia);
  - reti: `networks_collection_with_implicit` (salvate prima, poi `127.0.0.0/8` con `implicit: true`, `zone: "fidata"`, `reason` del resoconto; filtri `zone=bloccata`, `implicit=false`, `implicit=forse` 422 su `implicit`); `network_create_errors` (CIDR illeggibile 422 `network`, ripetuta 409 `duplicate` su `network`, elenco pieno 409 `limit_reached`, nota troppo lunga 422 `note`, `zone: "aperta"` 422 `zone`, nota vuota = assente); `network_get_and_delete` (`GET …/192.0.2.0%2F24` 200, zona implicita 200, illeggibile 404; `DELETE` 204 poi 404; `DELETE …/127.0.0.0%2F8` 404);
  - accesso ai servizi: `access_patch_keeps_absent` (con `sip: solo_fidate` salvato, `PATCH {"provisioning": "solo_fidate"}` → `sip` resta `solo_fidate`; una voce `security.access.set`); `access_patch_errors` (`{}` 422, `{"sip": null}` 422 `sip`, `{"sip": "a_volte"}` 422 `sip`, campo sconosciuto 422);
  - anti-chiusura: `lockout_409_with_ip` (`PATCH {"web_platform": "solo_fidate"}` con `x-test-ip` fuori dalle fidate, rete `bloccata` che contiene l'IP, blocco dell'IP: 409 `conflict`, messaggio con l'IP, nulla scritto);
  - blocchi: `ban_create_view` (201, `started_at`/`ends_at` RFC 3339 a `duration_s` di distanza, `repeat_count`, `created_by` = amministratore, `active: true`, `scope` predefinito `tutti`); `ban_create_errors` (IP non valido 422 `ip`, IP fidato 422 `ip`, `duration_s` 59 e 2592001 422 `duration_s`, `scope: "fax"` 422 `scope`); `ban_get_delete_history` (`GET …/{id}` 200, id illeggibile 404, `DELETE` 204, `DELETE` di nuovo 404, `?history=true` con `active: false`, `GET …/{id}` del finito 200, `history=forse` 422);
  - eventi: `events_seq_cursor` (tre eventi; `limit=2` → due con `seq` decrescenti e `next_cursor`; pagina dopo → il terzo; cursore con `seq` uscito → pagina vuota; filtri `source`, `outcome=ignorato_fidato`, `ip`; `outcome=boh` 422; `at` RFC 3339; nessun AccountID né token nel corpo);
  - regole: `rules_patch_keeps_absent` (solo `ban_base_s` → il resto invariato; una voce `security.settings.set`); `rules_patch_errors_on_field` (ogni variante di `SecurityError` del resoconto sul suo campo: `sip_scan.threshold`, `sip_scan.window_min`, `ban_base_s`, `ban_max_s`, `repeat_memory_s`, base sopra il massimo su `ban_base_s`; `{}` 422; regola parziale `{"sip_scan": {"enabled": true}}` 422);
  - controllo: `check_report_object` (`checks` nell'ordine di oggi con `id`, `level`, `title`, `remedy`; contesto non disponibile 503 `unavailable` se il resoconto dice come provocarlo);
  - comuni: `audit_platform_entries` (le sei voci `security.*` con amministratore e IP di `x-test-ip`), `openapi_lists_routes_and_schemas` (14 percorsi, tag `platform`, 401 ovunque, 403 sulle scritture, nessun 429).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server security_api::`. Atteso: FAIL.
- [x] **Step 3: Implementare** i servizi e gli handler secondo §8 (rete del percorso con `%2F` decodificato, illeggibile → 404; id del blocco esadecimale, illeggibile → 404; IP fidato del servizio riscritto su `ip`).
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: security_ ui_security`. Atteso: PASS, test esistenti invariati.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: sicurezza della piattaforma nella v1`

### Task 3: Backup, ripristino e SIP TLS nella v1; download nel pannello (worktree B, dopo il Task 1, parallelo ai Task 2 e 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/backup.rs` (`BackupSettingsPatch`, `patch_settings`), `crates/yggdrasil-server/src/api_v1/{platform_backup,platform_sip_tls}.rs`
- Create: `crates/yggdrasil-server/src/backup/download.rs` (streaming comune)
- Modify: `crates/yggdrasil-server/src/backup/{mod,rest}.rs` (la rotta del download esce da `rest.rs`), `crates/yggdrasil-server/src/panel_files.rs` (`GET /platform/backup/file/{nome}` in `platform_router` con la sua `PanelRoute`)
- Test: `crates/yggdrasil-server/tests/it/{backup_api,sip_tls_api,ui_backup}.rs` (convertiti), `tests/it/api_v1_inventory.rs` (`every_panel_route_exists_and_refuses_bearer` impara la rotta)

**Interfaces:**
- Consumes: Task 1 (`ctx_for_write`, `operation_failed`, `restart_required`, campo `archive`, derive, `platform_auth::require_client_addr`); `services::backup::{status, settings, save_settings, run, files, delete, restore_tenant}`, `services::sip_tls::{status, set_enabled, reload}` (nomi esatti dal resoconto); `yggdrasil_ui::backup::failure_message`.
- Produces (servizio): `backup::patch_settings(state: &AppState, ctx: &PlatformCtx, patch: BackupSettingsPatch) -> Result<BackupSettings, ServiceError>` (ogni campo `Option`, unione con quelle salvate, poi `save_settings`: una voce `backup.settings`).
- Produces (`backup::download`): `pub async fn stream_backup(state: &AppState, name: &str, admin: &str, ip: Option<IpAddr>) -> Result<Response, ServiceError>` (corpo in streaming, `application/octet-stream`, `Content-Length`, `Content-Disposition: attachment; filename="<name>"`, `Cache-Control: no-store`, audit `backup.download` con l'IP se c'è); la usano la v1 (errori JSON) e il pannello (errori in testo semplice come oggi).
- Produces (v1): le 9 rotte del §9 e le 3 del §10; `fn backup_error(error: ServiceError) -> ApiError` e `fn sip_tls_error(error: SipTlsServiceError) -> ApiError` private ai moduli (tabelle §10 e §17.2); viste `BackupStatusView { recovery_key_saved, last_run, next_run_at, disabled }`, `BackupSettingsView { scheduled, time, keep, include_voicemail }`, `BackupFileView { name, kind, created_at, size, version, tenants, includes_voicemail, readable }`, `BackupRunView { name }`, `RestoreView { tenant, name, safety_backup, warnings }`; corpi `BackupSettingsPatchBody`, `RestoreBody { tenant }`, `SipTlsPatchBody { enabled: bool, confirm_restart: Option<bool> }` (`deny_unknown_fields`); `run` e `reload` rifiutano un corpo non vuoto con 422.

- [x] **Step 1: Test** convertendo i test di oggi secondo il resoconto (asserzioni ≥ 124, 145, 68) e aggiungendo:
  - `backup_api.rs`: `platform_session_only` (9 rotte) e `write_without_client_addr_403`; `status_view_no_key` (`last_run` in inglese, `started_at` RFC 3339, nessun campo che contenga la chiave oltre a `recovery_key_saved`; contesto non costruito 503); `backup_settings_patch_keeps_absent` (`{"keep": 5}` → gli altri invariati; `time: "25:00"` 422 `time`; `keep: 0` e `91` 422 `keep`; `{}` 422; `null` 422); `run_202_location` (202, `name`, `Location`; corpo `{"x":1}` 422; un secondo `run` durante il primo 409 `conflict`); `files_collection_and_get` (ordine dal più recente, `kind` `manuale`, filtro `kind`, `kind=boh` 422, file illeggibile con `kind: null` e `readable: false`, `GET …/files/{name}` 200 e 404, `nome sbagliato` 422 `name`); `download_v1_headers` (`Content-Length` = `size`, `Content-Disposition`, `no-store`, audit `backup.download` con IP); `delete_204_404_409`; `restore_errors` (tenant assente 422 `tenant`, migrazioni sconosciute 422 `migrations` con i nomi, archivio di un'altra chiave 422 `name` con «Il backup non si legge: file danneggiato o cifrato con un'altra chiave.», spazio 507, `Failed` 500 `operation_failed` col testo di `failure_message`); `restore_200_view` (`safety_backup` col nome del backup di sicurezza); `library_text_never_leaks` (gli errori sopra: nessun testo di `age`, MongoDB o I/O nel corpo, presente nel log con `capture_logs`); `recovery_key_never_in_v1` (la chiave letta dal fixture non compare in nessuna risposta né nell'audit); `audit_platform_entries` (`backup.settings`, `backup.run`, `backup.download`, `backup.delete`, `backup.restore.tenant`); `openapi_lists_routes_and_schemas` (download `application/octet-stream`, 507 e 503 documentati);
  - `sip_tls_api.rs`: `platform_session_only` (3 rotte) e `write_without_client_addr_403`; `status_keys` (chiavi di `SipTlsStatus`, nessun PEM); `patch_enabled_required` (`{}` e `{"confirm_restart": true}` 422 su `enabled`); `patch_errors_table` (ogni riga della tabella del §10: nessuna fonte 422 su `enabled`, coppia non valida 422 senza percorsi, 409 `in_use` con `users` e `rows` `[{tenant, extensions, phones, trunks}]`, 409 `restart_required` su `confirm_restart`, riavvio non confermato 503, rigenerazione non riuscita 500 `operation_failed`); `reload_no_body_200` (corpo non vuoto 422; nessuna fonte 422 senza campo); `audit_entries` (`sip_tls.enable`, `sip_tls.disable`, `sip_tls.reload` solo se riesce);
  - `ui_backup.rs`: il download sulla rotta del pannello (`panel_files::platform_router`), anche senza `ClientAddr` (audit senza IP), errori in testo semplice;
  - `api_v1_inventory.rs`: `every_panel_route_exists_and_refuses_bearer` conosce `GET /platform/backup/file/{nome}` (cookie della piattaforma → file; Bearer → 401).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server backup_api:: sip_tls_api:: ui_backup::`. Atteso: FAIL.
- [x] **Step 3: Implementare** `patch_settings`, `backup::download`, la rotta del pannello (tolta da `backup/rest.rs` nello stesso commit: mai due rotte uguali montate), `backup_error`, `sip_tls_error` e gli handler secondo §9-§10. Nel ripristino il task gira fino in fondo anche se il client chiude (come oggi).
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: backup_ ui_sip_tls panel_files`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: backup, ripristino e SIP TLS della piattaforma nella v1; download dei backup nel pannello`

### Task 4: Pagina della documentazione (worktree A, dopo il Task 2)

**Files:**
- Create: `packaging/dev/vendor-scalar.sh`; `crates/yggdrasil-server/vendor/scalar/{standalone.js,package.json,LICENSE,VERSION,SHA256SUMS,EXTERNAL_HOSTS}` (più le note di licenza del bundle se il pacchetto le ha); `crates/yggdrasil-server/src/api_v1/docs/{index.html,boot.js,scalar-theme.css}`
- Modify: `crates/yggdrasil-server/src/api_v1/docs.rs`, `crates/yggdrasil-ui/src/pages/applications.rs` (link), `tests/it/api_v1_inventory.rs` (eccezioni `/api/v1/docs`, `/api/v1/docs/{asset}`)
- Test: `crates/yggdrasil-server/tests/it/api_v1_docs.rs`

**Interfaces:**
- Consumes: Task 1 (`docs::ROUTES` in `all_routes()`, `NOT_IN_OPENAPI` come elenco); `PublicRoute`; `style/theme.css` (`include_str!`); `/fonts/InterVariable.woff2`.
- Produces: `pub const SCALAR_VERSION: &str` (uguale a `vendor/scalar/VERSION`); rotte `GET /api/v1/docs` e `GET /api/v1/docs/{asset}` con tabella fissa di tre nomi (`scalar-{SCALAR_VERSION}.js`, `docs-{CARGO_PKG_VERSION}.js`, `docs-{CARGO_PKG_VERSION}.css`); CSS servito = `theme.css` + `scalar-theme.css`.

- [x] **Step 1: Vendoring.** Scrivere `packaging/dev/vendor-scalar.sh <versione> <sha256 del tarball>` (§11.2: cartella temporanea vuota, verifica SHA-256 prima di estrarre, solo i file dell'elenco, nessun `npm`, verifica `"license": "MIT"` e versione, scrive `VERSION` e `SHA256SUMS`); `shellcheck` pulito. Scegliere l'ultima `1.x` stabile di `@scalar/api-reference` di oggi, lanciare lo script, verificare nel bundle i nomi delle opzioni del §11.4 e delle variabili del §11.5, `'unsafe-eval'` (`new Function`, `eval(`) e le risorse che carica. Se una condizione del §11.3 fallisce, ripiego Swagger UI 5 con le stesse regole e annotazione nel JOURNAL. Scrivere `EXTERNAL_HOSTS` (un host per riga con il motivo per cui non si carica).
- [x] **Step 2: Test** in `api_v1_docs.rs`: `vendor_license_and_version` (`package.json`: `name`, `license == "MIT"`, `version == SCALAR_VERSION`); `vendor_checksums_match` (SHA-256 di ogni file contro `SHA256SUMS`); `served_bundle_is_vendored` (byte per byte); `bundle_hosts_are_listed` (host estratti da `https?://<host>` nel bundle ⊆ `EXTERNAL_HOSTS`); `page_headers` (200 `text/html; charset=utf-8`, CSP esatta dei Valori, `nosniff`, `no-referrer`, `no-cache`); `assets_headers_and_cache` (tre file: `Content-Type`, cache dei Valori); `no_external_url_in_page_script_css` (nessun `http://` né `https://`); `boot_script_has_no_proxy_and_no_external_url` (nessuna chiave `proxyUrl`, presenti `withDefaultFonts: false`, `persistAuth: false`, `credentials: "omit"`, `url: "/api/v1/openapi.json"`); `page_has_no_inline_script` (nessun `<script>` senza `src`); `unknown_asset_404` (`altro.js` → 404 `not_found` JSON); `public_without_session` (200 senza cookie né Bearer); `firewall_treats_docs_as_tenant_web`. In `api_v1_inventory.rs` le due eccezioni con la loro `PublicRoute`.
- [x] **Step 3: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_docs::`. Atteso: FAIL.
- [x] **Step 4: Implementare** `docs.rs` e i tre file secondo §11.4-§11.6: script d'avvio con tema da `localStorage["yggdrasil-tema"]` come `THEME_INIT_SCRIPT`, `fetch` con `credentials: "omit"` anche dentro un `Request`, `XMLHttpRequest.prototype.send` che rifiuta, avvio a `DOMContentLoaded` con la configurazione del §11.4 e un commento che elenca ogni opzione di rete della versione fissata col valore scelto; tema che mappa le variabili del pannello su quelle di Scalar in chiaro e in `.dark`, `@font-face` di Inter da `/fonts/`.
- [x] **Step 5: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_inventory:: public_routes security_firewall`. Atteso: PASS.
- [x] **Step 6: Link nel pannello.** «Documentazione dell'API» nell'intestazione di `pages/applications.rs` con il componente rust-ui del link-pulsante già usato dal pannello, testo in `yggdrasil-ui`, `href="/api/v1/docs"`, `target="_blank"`, `rel="noopener"`. `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-ui applications` e `-p yggdrasil-server ui_applications`. Atteso: PASS.
- [x] **Step 7: Prova headless.** Demo locale (`packaging/dev/run-demo.sh`, 127.0.0.1:8090) e lo strumento di `packaging/dev/ui-screenshots.mjs`: la pagina fa solo richieste alla propria origine; nessuna violazione della CSP in console; con la sessione del pannello aperta nello stesso browser, una prova di `GET /api/v1/users` col token di un'applicazione → 200 e richiesta **senza** header `Cookie`; senza token → 401; nessuna chiave del token in `localStorage`. Screenshot in chiaro e in scuro in `target/tmp/docs-shots/`. Esito, versione e scelta Scalar/Swagger nel log del task per il JOURNAL. Se una prova fallisce senza rimedio nella configurazione: ripiego (§11.3) e Step 2-7 di nuovo.
- [x] **Step 8: fmt, clippy e shellcheck puliti**
- [x] **Step 9: Commit.** `feat: pagina della documentazione della v1 con Scalar self-hosted`

### Task 5: Router vecchio cancellato e inventario delle 187 rotte (worktree A, dopo i Task 2-4, parallelo al Task 6)

**Files:**
- Delete: `crates/yggdrasil-server/src/security/rest.rs`, `backup/rest.rs`, `sip_tls/rest.rs`
- Modify: `security/mod.rs`, `backup/mod.rs`, `sip_tls/mod.rs` (dichiarazioni), `crates/yggdrasil-server/src/app.rs` (§13.1, commenti riscritti), commenti che nominano la REST vecchia (`services/{backup,security,sip_tls}.rs`, `crates/yggdrasil-ui/src/server/{security,backup}.rs`)
- Test: `crates/yggdrasil-server/tests/it/api_v1_legacy_inventory.rs`

**Interfaces:**
- Consumes: le costanti `pub(crate)` del Task 1; le rotte v1 dei Task 2-4; la `PanelRoute` del download del Task 3.
- Produces: `const PLATFORM_B_GONE: [(&str, &str); 20]` (allegato A della spec senza la #16, valori concreti); `legacy_routes_are_187` (quattro liste, 71 + 60 + 36 + 20, nessun doppione); `legacy_routes_gone` (ognuna contro `app_router` con la sessione adatta: mai 2xx, mai `application/json`; eccezioni: le `PanelRoute` e una pagina del pannello che riusa il percorso con `text/html`); `every_declaration_is_known` (ogni `PermissionDeclaration` è una rotta v1 di `all_routes`, una pagina di `UI_PAGES`, una server function o una `PanelRoute`; ogni `PlatformRoute` è una rotta v1; ogni `PublicRoute` sotto `/api/v1` è `openapi.json`, `docs` o `docs/{asset}`).

- [x] **Step 1: Test.** Scrivere i tre test dei Produces in `api_v1_legacy_inventory.rs`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_legacy_inventory::`. Atteso: FAIL (le 20 rotte rispondono).
- [x] **Step 3: Togliere** i tre file, le dichiarazioni e i `merge` in `app.rs`; riscrivere i commenti. `app.rs` monta solo ciò che dice il §13.1.
- [x] **Step 4: Eseguire e vedere passare.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_legacy_inventory:: api_v1_inventory:: api_v1_config_inventory:: api_v1_call_apps_inventory:: api_v1_provisioning_inventory:: security_api:: backup_api:: sip_tls_api:: ui_backup:: public_routes app_router ui_routes_declared panel_files`. Atteso: PASS.
- [x] **Step 5: Pannello e TUI.** `git diff --stat develop -- crates/yggdrasil-tui crates/yggdrasil-server/src/tui_channel` vuoto; `git diff develop -- crates/yggdrasil-ui 'crates/yggdrasil-server/src/ui_*'` tocca solo ciò che dice la riga UI dei Global Constraints. `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server ui_ tui_channel::`. Atteso: PASS.
- [x] **Step 6: Residui.** Grep sui sorgenti e sui test del server e dell'UI per `security::rest`, `backup::rest`, `sip_tls::rest`, `/platform/security`, `/platform/backup`, `/platform/sip-tls` fuori da `/api/v1/platform/`: nessun risultato salvo `api_v1_legacy_inventory.rs`, la rotta del pannello del download e i suoi test, il link «Scarica» e commenti storici annotati.
- [x] **Step 7: fmt e clippy puliti**
- [x] **Step 8: Commit.** `refactor: tolte le rotte REST di sicurezza, backup e SIP TLS; inventario delle rotte tolte nella Fase 4`

### Task 6: Sezioni end-to-end sulla v1 (worktree B, dopo i Task 2-4, parallelo al Task 5)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (aiuti trovati dal Task 1; sezioni 16m, 16n, 16o, 16q, 16r, 16s, 16t, 16u, 16v, f4b, f4i; filtro dei prefissi della f4a; `deps` di `e2e_select`), `packaging/install-test.sh` solo se serve un'operazione nuova di `mongo_rec`

**Interfaces:**
- Consumes: le rotte v1 dei Task 2-4; il resoconto del Task 1 (conversioni, linee di base dei `check`, dipendenze); l'aiuto della piattaforma di 8a (`v1p` o il nome che ha) col `$platform_cookie`.
- Produces: ogni chiamata di 8b sulla v1 della piattaforma, salvo i download che provano la pagina (rotta del pannello).

- [x] **Step 1: Aiuti e dipendenze.** Convertire `sec_send`, `sec_add_network`, `sec_remove_network`, `bk_send` e gli altri del resoconto (un aiuto convertito converte tutte le sezioni che lo usano); dichiarare in `deps` le dipendenze dello Step 3 del Task 1.
- [x] **Step 2: Convertire 16m, 16n, 16o e f4i.** Regole del §24.2 della spec; diagnostica stampata **prima** di ogni `check`; `PATCH` dell'accesso con i campi che il `PUT` mandava e quelli che contava su `"tutti"` espliciti; tempi RFC 3339 confrontati con `date -d`; 403 `forbidden` dove oggi c'è il 403 senza corpo.
- [x] **Step 3: Convertire 16q, 16r, 16t, 16u, 16v, f4b e 16s.** Stato, impostazioni e file dei backup nelle tre risorse; `PATCH …/backup/settings` con tutti i campi espliciti dove il `PUT` contava sui predefiniti; `…/files/{name}/restore`; `PATCH /api/v1/platform/sip-tls {enabled, confirm_restart}`; 409 `in_use` con `d["error"]["users"]` e `rows`; 409 `restart_required`; 422 su `name` al posto del 400.
- [x] **Step 4: Filtro della f4a.** Aggiungere al filtro dei prefissi `/api/v1/platform/security`, `/api/v1/platform/backup`, `/api/v1/platform/sip-tls`. Grep: nessun altro confronto esatto (f4c, f4e, f4f, f4g, f4h, f4i) vede i prefissi di 8b.
- [x] **Step 5: Controlli statici.** `bash -n` e `shellcheck` sugli script toccati; grep dei residui `/platform/(security|backup|sip-tls)` fuori da `/api/v1/`: nessuna riga salvo i download della pagina; `check` per sezione uguali alla linea di base del Task 1, salvo i casi annotati.
- [x] **Step 6: Prova debian.** Quando il Task 5 non compila: `E2E_SECTIONS=16m,16n,16o,16q,16r,16t,16u,16v,f4a,f4b,f4i` su debian-12. Atteso: tutte le verifiche OK. Una sezione rossa per una preparazione mancante è una dipendenza da dichiarare, non un giro da allargare.
- [x] **Step 7: Prova alpine.** Lo stesso giro su alpine-3.22, **dopo** la debian. Atteso: OK.
- [x] **Step 8: 16s.** Se `uname -r` è uguale a una cartella di `/usr/lib/modules`: `E2E_SECTIONS=16s` su debian-12, poi su alpine-3.22. Altrimenti saltarla e scrivere nel log del task «16s convertita, non provata: kernel `<uname -r>`, moduli `<elenco>`» per il JOURNAL.
- [x] **Step 9: Commit.** `test: sezioni end-to-end di sicurezza, backup e SIP TLS sulla v1`

### Task 7: Prova end-to-end f4j (dopo i Task 5 e 6)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f4j` dopo la `f4i` e prima della 17; intestazione con l'elenco delle sezioni; `known` e `deps` di `e2e_select` con `[f4j]=16c`; copia di `SHA256SUMS` nel container con lo script di prova), `packaging/install-test.sh` solo se serve un'operazione nuova di `mongo_rec` (per esempio `f4j-audit`)

**Interfaces:**
- Consumes: il prodotto completo; `v1`, `check`, `json_get`, `wait_for`, il `$platform_cookie`, il container dei telefoni SIPp della 16c come rete non fidata.
- Aiuti della sezione: `f4j_plat` (cookie della piattaforma), `f4j_api` (token di `f4j-app` da un file d'intestazioni), `f4j_err` (codice e campo dell'errore), `f4j_show` (diagnostica senza segreti), `f4j_restore` (riporta accesso, regole, reti e impostazioni dei backup lette all'inizio; chiamata anche su `FALLITO`).

- [x] **Step 1: Sezione f4j.** I casi 1-14 del §25 della spec, in quest'ordine, con la diagnostica stampata **prima** di ogni `check`; valori del resoconto del Task 1. Accesso, regole, reti e impostazioni dei backup letti all'inizio e riportati alla fine, ogni passo della pulizia con il suo `check`. Chiave di recupero, PEM e testi di MongoDB/`age` confrontati con `grep -c`, mai stampati.
- [x] **Step 2: Prova debian.** `E2E_SECTIONS=f4j` su debian-12. Atteso: tutte le verifiche OK.
- [x] **Step 3: Prova alpine.** La stessa sezione su alpine-3.22, **dopo** la debian. Atteso: OK.
- [x] **Step 4: Sezioni vicine.** `E2E_SECTIONS=16m,16n,16r,16v,f4a,f4i,f4j` su debian-12, poi su alpine-3.22. Atteso: tutte le verifiche OK; una seconda `f4j` di fila verde (la sezione riparte pulita).
- [x] **Step 5: shellcheck pulito**
- [x] **Step 6: Commit.** `test: prova end-to-end f4j di sicurezza, backup, SIP TLS e documentazione nella v1`

### Task 8: Suite completa, documenti, merge

**Files:**
- Modify: `README.md`, `packaging/README.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`, `docs/roadmap.md`
- Modify: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md` (pezzo 8: nota datata, 8b chiuso, router vecchio cancellato; nessun altro cambio)

- [x] **Step 1: Prova completa.** Debian-12, poi alpine-3.22, senza `E2E_SECTIONS` se `uname -r` combacia con `/usr/lib/modules`; altrimenti con tutte le sezioni tranne la 16s, col motivo nel log. Atteso: tutte le sezioni OK, in particolare quelle convertite e la f4j. 16i, 16l e f4f instabili sotto carico: rilanciate da sole prima di dichiararle rosse.
- [x] **Step 2: Suite completa.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh --all`. Atteso: tutto verde.
- [x] **Step 3: Documenti** (§26 della spec).
  - README: sezione API con sicurezza, backup e SIP TLS nella v1 (percorsi, `PATCH`, rete con `%2F`, cursore degli eventi, download), pagina `/api/v1/docs`, codici `operation_failed` e `restart_required`, `/api/v1/platform/…` «web della piattaforma» per il firewall, la REST di oggi non c'è più; sezione dei backup con il download del pannello e della v1.
  - packaging/README: sezione `f4j`, conversioni, `packaging/dev/vendor-scalar.sh`.
  - Licenze di terze parti: Scalar (MIT) nell'elenco del repository se esiste (oggi nessun `NOTICE`: una riga nel README accanto alla pagina della documentazione, con il percorso di `vendor/scalar/LICENSE`).
  - JOURNAL: Ruling della spec e del piano, scostamenti, Scalar o Swagger UI e perché, esito della prova headless, 16s provata o no col motivo, backlog della Fase 11 (voci nuove di 8b: `PATCH` delle reti, compressione del bundle, 403 nelle letture della piattaforma).
  - STATE, con la prossima azione: pezzo 9.
  - roadmap: Fase 4, pezzo 8 chiuso.
  - scomposizione: nota datata nel pezzo 8 (8b chiuso, router vecchio cancellato).
- [x] **Step 4: Commit e merge.** Commit `docs: migrazione della piattaforma, parte b, nei documenti`; caselle del piano tutte spuntate; merge locale in `develop`; worktree e branch rimossi; ledger `.superpowers/sdd/2026-12-13-phase4-platform-b` spostato in `.superpowers/archive/sdd-2026-12-13-phase4-platform-b`.

## Ruling del piano

1. Ruling: Task 1 di ricognizione e contratti da solo, con tutti i contratti comuni (mappatura del §17.1, campi di `extract.rs`, moduli vuoti, `require_client_addr` in `platform_auth`, `Outcome::name`, `EventRow::seq`, firewall, campo `archive`, derive, liste `pub(crate)`, `NOT_IN_OPENAPI` come elenco, file di test registrati) — lezione di 7a, 7b e 8a: ogni contratto lasciato ai task paralleli diventa un conflitto o una copia — costo: un task senza rotte nuove.
2. Ruling: due worktree, A con Task 2 poi Task 4, B con Task 3 — 14 rotte contro 12, e il Task 4 non ha testcontainers pesanti ma vendoring e prova headless; al più due compilazioni insieme — costo: il Task 4 aspetta il Task 2.
3. Ruling: il download dei backup passa a `panel_files::platform_router` nel Task 3, togliendo nello stesso commit la rotta da `backup/rest.rs`, come dice il §31 della spec (diverso dal Ruling 7 del piano di 8a) — la rotta è una sola e lo streaming comune nasce lì; spostarla insieme alla v1 evita di convertire `ui_backup.rs` due volte — costo: `backup/rest.rs` resta per un task con cinque rotte su sei.
4. Ruling: `security_api.rs`, `backup_api.rs` e `sip_tls_api.rs` convertiti sul posto invece di file `api_v1_platform_*` nuovi — la spec §23 li converte, e le asserzioni della linea di base si contano sullo stesso file — costo: nomi dei file meno uniformi con gli altri test della v1.
5. Ruling: `tests/it/api_v1_inventory.rs` toccato dai Task 3 e 4 in punti diversi, dopo che il Task 1 ha reso `NOT_IN_OPENAPI` un elenco — le eccezioni e la `PanelRoute` nascono con le loro rotte, e un test d'inventario rosso fra un task e l'altro bloccherebbe i giri — costo: un'unione a mano di poche righe.
6. Ruling: costruttori `ApiError::operation_failed` e `ApiError::restart_required` nel Task 1 — li usano i soli moduli dei backup e del SIP TLS, ma i codici appartengono a tutta la v1 e `ErrorDetail` li documenta una volta — costo: due funzioni senza chiamanti fino al Task 3.
7. Ruling: file della pagina (`index.html`, `boot.js`, `scalar-theme.css`) in `api_v1/docs/` con `include_str!`, non stringhe nel codice — si leggono e si provano come file, e i test cercano gli URL esterni nei file serviti — costo: tre file in più.
8. Ruling: conversione end-to-end in parallelo alla rimozione, prove solo quando il Task 5 non compila — file disgiunti, e due compilazioni insieme sono il limite — costo: il grep dei residui si rifà dopo l'unione dei due.
9. Ruling: prove su debian-12 e alpine-3.22 in sequenza in ogni task — in 7b due prove insieme hanno esaurito la memoria — costo: tempo di prova doppio.
10. Ruling: la 16s convertita nel Task 6 e provata solo se `uname -r` combacia con una cartella di `/usr/lib/modules`, altrimenti saltata col motivo nel log e nel JOURNAL, con le stesse rotte nella 16r, 16v e f4j — il 2026-12-13 la macchina gira sul 7.3.5 con i moduli del 7.3.8 (Ruling 28 della spec) — costo: la conversione della 16s può restare non provata fino al riavvio.
11. Ruling: filtro della f4a nel Task 6 — la f4a diventa rossa appena le rotte di 8b esistono, e il Task 6 la fa girare (Ruling 29 della spec) — costo: una sezione di un pezzo chiuso toccata.
12. Ruling: nessuna voce `NOTICE` nuova se il repository non ne ha una; la licenza di Scalar sta in `vendor/scalar/LICENSE` e una riga del README la cita — il §26 della spec la chiede solo «se il repository ne ha uno» — costo: nessuno.
