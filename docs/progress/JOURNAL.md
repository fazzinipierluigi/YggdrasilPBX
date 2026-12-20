# JOURNAL

## 2026-09-22 — Sessione 1: kickoff Rust edition
- Ricevuto kickoff prompt completo (pivot da PHP/Laravel a Rust/Axum/Leptos/MongoDB).
- Prima sessione confermata (directory vuota, nessun git).
- git init, branch `master` + `develop` creati (§13).
- Scaffolding workspace Cargo: 15 crate lib + `yggdrasil-server` (bin) + `muspell` (bin
  separato), tutti stub (§4.2).
- `asterisk-build/` placeholder, `.github/workflows/release.yml` scaffold non funzionante
  (§8.1), `docs/progress/` creata (§12).
- Bloccato su `style/theme.css`: il tema OKLCH (§3) non è presente in questa sessione,
  richiesto all'utente — vedi BLOCKERS.md.
- Avviata ricerca per le proposte ADR-0001, ADR-0002, ADR-0004 e ricostruzione catalogo
  funzionale (§7), da presentare per validazione prima di procedere con codice applicativo.
- Utente ha fornito il tema OKLCH reale (blocker B1 risolto): salvato invariato in
  `style/theme.css`. Nota: font-sans reale è Inter, non Nunito Sans come citato nel kickoff.
- Ricerca completata per tutte e tre le ADR + catalogo funzionale (docs/feature-catalog.md,
  159 righe, 11 macro-aree + sezione feature nuove). Proposte scritte in DECISIONS.md,
  stato PROPOSTA in attesa di validazione utente. Sessione ferma qui per §17 punto 7.
- Utente ha validato con 4 correzioni: nessun supporto macOS (in nessuna forma, corregge
  §2 kickoff), tag SEMVER senza prefisso `v` (corregge §8.1), repo pubblico, licenza MIT.
  Applicate: `LICENSE` (MIT), `Cargo.toml` workspace.package.license = "MIT",
  `.github/workflows/release.yml` aggiornato (tag senza `v`, matrice solo linux-x86_64,
  rimosso job macos), ADR-0001/0002/0004 marcate DECISA in DECISIONS.md. Pronta a
  iniziare Fase 0 reale (RBAC, Mongo, asterisk-supervisor).

## 2026-09-23 — yggdrasil-db completato (subagent-driven-development)

Crate `yggdrasil-db` (connection manager MongoDB multi-tenant, ADR-0003) implementato
per intero: brainstorm → spec (`docs/superpowers/specs/2026-09-22-yggdrasil-db-design.md`)
→ piano 8 task (`docs/superpowers/plans/2026-09-22-yggdrasil-db.md`) → esecuzione via
subagent-driven-development in worktree `feat/phase-0-yggdrasil-db`. Tutti gli 8 task
individualmente revisionati e approvati (1 fix round su Task 4, drift `cargo fmt`).
Review finale whole-branch (Opus): 4 finding Important risolti in un'unica fix wave —
namespacing per-owner di `_schema_migrations` (evita collisioni di versione tra crate di
dominio diversi, fatto ora perché il costo è nullo senza consumer/dati reali), messaggi
`DbError` con dettaglio dell'errore sorgente, blocco della riattivazione silenziosa di un
tenant `Suspended` da parte di `provision_tenant`, data `STATE.md` corretta. 31 test finali,
tutti contro MongoDB reale via `testcontainers-modules`, nessun mock.

Backlog minor lasciato per chi implementerà `yggdrasil-acl` (non bloccante, solo nota):
costanti per stringhe letterali ripetute (`"active"`, `"tenants"`, `"_schema_migrations"`)
invece di duplicarle; un helper `TenantDocument::tenant_slug() -> Result<TenantSlug, DbError>`
per evitare un re-parse fallibile nel flusso di avvio; centralizzare le versioni delle
dipendenze in `[workspace.dependencies]` prima che un secondo crate le duplichi;
`provision_tenant` non è sicura per chiamate concorrenti sullo stesso slug nuovo (TOCTOU
documentato in doc comment, non corretto: nessun caller concorrente esiste oggi).

## 2026-09-23 — Sessione 2: yggdrasil-db completato
- Implementati tutti gli 8 task del piano `docs/superpowers/plans/2026-09-22-yggdrasil-db.md`
  via subagent-driven-development:
  - Task 1-7: DbError, TenantSlug, MongoContext, migration engine, tenant registry
    (provision_tenant + read), tenant isolation test (revisati e approvati precedentemente).
  - Task 8 (Rifinitura API pubblica): doc comment a livello di crate, verifica finale.
- Completate verifiche finali: 29 test passati (15 unit + 14 integrazione), `cargo fmt --check` OK,
  `cargo clippy` -D warnings OK, `cargo build --workspace` OK.
- `crates/yggdrasil-db/src/lib.rs` aggiornato con doc comment e re-export list stabilizzato.
- Aggiornati `docs/progress/STATE.md` e `docs/progress/JOURNAL.md` per riflettere completamento.
- Prossimo: yggdrasil-acl (RBAC backend) dipende da questo crate.

## 2026-09-25 — yggdrasil-acl completato (subagent-driven-development)

Crate `yggdrasil-acl` (RBAC esplicito, modulo+livello 4-tier) implementato per intero:
brainstorm → spec (`docs/superpowers/specs/2026-09-23-yggdrasil-acl-design.md`) → piano
11 task (`docs/superpowers/plans/2026-09-23-yggdrasil-acl.md`) → esecuzione via
subagent-driven-development in worktree `feat/phase-0-yggdrasil-acl`. Tutti gli 11 task
individualmente revisionati e approvati. Completate verifiche finali: 42 test passati
(10 lib unit + 6 assignment + 8 breakglass + 4 extractor + 3 lock + 3 permission +
6 role + 2 seed), 31 test di yggdrasil-db invariati, `cargo fmt --check` OK,
`cargo clippy` -D warnings OK, `cargo build --workspace` OK, `cargo test --workspace` OK.
`crates/yggdrasil-acl/src/lib.rs` aggiornato con doc comment. Aggiornati
`docs/progress/STATE.md` e `docs/progress/JOURNAL.md` per riflettere completamento.
Entrambi i crate di dominio Fase 0 (yggdrasil-db e yggdrasil-acl) ora completi e pronti
per integrazione in yggdrasil-server.

## 2026-09-25 — yggdrasil-acl: review finale e fix wave

Review finale whole-branch (Opus): nessun Critical. Le 4 proprietà di sicurezza core
verificate contro il codice reale (non solo i commenti): risoluzione multi-ruolo per
massimo senza mai leggere `priority`, isolamento tenant garantito per costruzione
(nessuna funzione del crate accetta una stringa grezza al posto di `TenantSlug`),
`authorize_activation` sempre prima di qualunque scrittura in `activate_breakglass`,
scadenza `platform-breakglass` verificata a query-time in `is_elevated`.

Fix wave (1 round, tutto risolto, 47 test finali):
- `Role::level_for` usava `.find()` (primo match) invece del massimo tra grant duplicati
  per lo stesso modulo — ora `.filter().max()`, ordine-indipendente.
- `BreakglassRecord` non aveva `activated_at` (audit incompleto) e `activate_breakglass`
  non validava `expires_at` (poteva creare un bypass RBAC permanente e invisibile) — ora
  `activated_at` è sempre `DateTime::now()` al momento dell'attivazione (mai fornito dal
  chiamante), e `expires_at` è validato (non nel passato, non oltre 24h) prima di
  qualunque scrittura su Mongo.
- Rimosso un link-reference morto nel doc comment di `lib.rs`.
- Documentata la priorità `90` condivisa tra `tenant-admin` e `privacy-admin`: poiché
  `can_override` usa `>=`, i due ruoli possono attualmente sovrascriversi a vicenda i
  config-lock — trade-off accettato per Fase 0, ora esplicito nel codice.

**Backlog per chi implementerà `yggdrasil-server`** (non bloccante per questo merge,
segnalato esplicitamente dal reviewer finale come "follow-up", non "merge blocker" —
nessun consumer reale esiste ancora per `yggdrasil-acl`):
- `platform-breakglass` oggi non eleva nulla nella pipeline di risoluzione permessi:
  `is_elevated` esiste ma niente lo consulta in `effective_level`/`Authorized`. Serve una
  funzione tipo `effective_level_with_breakglass(roles, module, elevated: bool) -> Level`
  e un campo su `EffectiveRoles` prima che il meccanismo abbia un effetto reale.
- Nessuna funzione per leggere l'audit log di `breakglass_grants` (solo scrittura).
- `import_permissions` non aggiorna una dichiarazione che cambia modulo/livello a parità
  di `operation` (resta "unchanged" per sempre) — serve un `ImportReport.updated` e un
  `replace_one` incondizionato. Inoltre cancella incondizionatamente ogni permesso non
  nell'inventario del binario corrente: se il binario che esegue l'import non linka tutti
  i crate che dichiarano permessi, la cancellazione è silenziosa — va aggiunta una guardia
  (rifiutare se l'inventario è vuoto) prima di usarlo in produzione.
- La macro `declare_permission!` descritta nello spec non è mai stata implementata — i
  consumer dichiarano permessi con `inventory::submit!` a mano, il che richiede loro di
  dipendere direttamente da `inventory` con la stessa versione: va centralizzata in
  `[workspace.dependencies]` e ri-esportata da `yggdrasil-acl` (`pub use inventory;`)
  prima che un secondo crate la usi.
- `AclError::RoleNotFound` non è mai costruito (nessuna validazione in `assign_roles`);
  `AclError::Forbidden` è duplicato concettualmente da `AclRejection::Forbidden`
  nell'estrattore Axum — da riconciliare (es. `impl From<AclRejection> for AclError`)
  quando esisterà un consumer non-Axum (CLI) che ne ha bisogno.
- `resolve_effective_roles` fa una query Mongo per ogni slug di ruolo (N+1) — da
  convertire in un'unica query `$in` prima che serva traffico reale.
- Nessun indice su `breakglass_grants` (letto a ogni controllo di autorizzazione, se e
  quando il wiring sopra verrà fatto) — serve un compound index `{elevated_user, expires_at}`.
- Nessun middleware che popola `Extension<EffectiveRoles>` per una request reale — va
  documentato esplicitamente il contratto per chi lo implementerà (probabilmente
  yggdrasil-heimdall o yggdrasil-server stesso).

## 2026-09-26 — Asterisk lifecycle completato (12 plan tasks)

Ciclo di vita Asterisk completato: brainstorm → spec (`docs/superpowers/specs/2026-09-26-asterisk-lifecycle-design.md`)
→ piano 12 task (`docs/superpowers/plans/2026-09-26-asterisk-lifecycle.md`) → esecuzione
diretta. Tre crate implementati e testati:

- **yggdrasil-updater** (Task 1-4): primitiva riusabile di download, verifica firma
  ed25519 via `zipsign-api`, installazione versionata con symlink `current` e rename atomico.
  Fornisce: `install_from_url`, `current_version`, `InstalledVersion`, `VersionedInstall`.
  Testato: 6 test (download, firma, installazione, idempotenza, symlink).

- **yggdrasil-ari** (Task 5-6): client REST minimo verso Asterisk ARI, limitato a
  `GET /ari/asterisk/info` per health check. Full ARI client (WebSocket, eventi, channels,
  bridges) rimandato a Fase 5. Fornisce: `AriClient`, `AsteriskInfo`, `BuildInfo`.
  Testato: 5 test (error handling unit + 3 client integration con credentials/body/ping).

- **yggdrasil-asterisk-supervisor** (Task 7-12): orchestrazione ciclo di vita Asterisk:
  installazione via `yggdrasil-updater`, configurazione minima e fissa, avvio processo,
  supervisione con health check periodico via `yggdrasil-ari` e restart con backoff
  esponenziale. Arresto immediato via SIGKILL (nessun drenaggio delle chiamate attive);
  stop "gracefully" con drenaggio rimandato a ADR-0004. Fornisce: `ensure_installed`,
  `generate_minimal_config`, `run`, `SupervisorConfig`, `BackoffConfig`, `next_delay`.
  Testato: 10 test (2 config + 4 asterisk_config + 2 install + 2 lifecycle). Vincolo
  operativo: `tests/lifecycle.rs` condivide variabili d'ambiente e va eseguito con
  `--test-threads=1`.

Completate verifiche finali (Task 12): tutti i test passati (99 test totali nel workspace:
47 yggdrasil-acl + 31 yggdrasil-db + 10 yggdrasil-asterisk-supervisor + 6 yggdrasil-updater
+ 5 yggdrasil-ari), `cargo fmt --check` OK, `cargo clippy -D warnings` OK su tutti i tre
crate, `cargo build --workspace` OK. Nessuna verifica contro un Asterisk reale (bloccata
su `asterisk-build/`/ADR-0001).

Review finale whole-branch (opus, prima del merge in `develop`): 2 difetti bloccanti trovati
e corretti in un unico giro di fix, poi re-verificati:
- `ensure_installed` ignorava `config.version` (controllava solo "esiste un symlink
  `current`?" invece di "la versione richiesta è quella installata?") — un upgrade non
  avrebbe mai scaricato la nuova versione. Fix: verifica ora la directory della versione
  richiesta, aggiunto test con due versioni diverse.
- `ari.conf` (password ARI in chiaro) scritto con permessi di default (~0644, leggibile da
  ogni utente locale). Fix: `0o600` sul file, `0o700` sulla directory di config, aggiunto
  test sul mode.

Dopo il fix: 101 test totali nel workspace (47 yggdrasil-acl + 31 yggdrasil-db + 12
yggdrasil-asterisk-supervisor + 6 yggdrasil-updater + 5 yggdrasil-ari).

Backlog aperto (non bloccante, da riprendere nella fase di wiring in `yggdrasil-server`,
in ordine di priorità):
- Timeout/cap byte mancanti sul download in `yggdrasil-updater::install_from_url` — un
  host che non risponde blocca l'avvio del servizio per sempre.
- Sleep di backoff in `run()` fuori dal `select!` — uno shutdown richiesto durante
  l'attesa di backoff non viene osservato subito e può far nascere un processo Asterisk
  in più prima di terminare.
- `next_delay`/`Duration::mul_f64` può fare panic su un `BackoffConfig` malformato
  (multiplier ≤0/NaN) — nessun costruttore validante.
- `fake_asterisk` è un `[[bin]]` di produzione del crate (non in dev-dependencies/examples
  come da spec) — trascina axum/base64/serde_json nell'albero delle dipendenze normali di
  ogni consumer del crate.
- `base64`/`serde_json`/`tempfile` sfuggiti alla centralizzazione `[workspace.dependencies]`
  di Task 1 di questo piano; due versioni major diverse di `base64` tra yggdrasil-ari (0.23)
  e yggdrasil-asterisk-supervisor (0.22).
- `SupervisorError::ProcessExitedUnexpectedly` dichiarato ma mai costruito.
- `#[allow(dead_code)]` su `AriClient` stantio (tutti i campi ora usati da `ping()`).
- Incoerenze minori di derive tra i tre crate; `AriClient::base_url` non documenta che deve
  includere il prefisso `/ari`.

Prossima fase: wiring reale in `yggdrasil-server`. Tutti i pezzi di dominio Fase 0
(yggdrasil-db, yggdrasil-acl, yggdrasil-updater, yggdrasil-ari, yggdrasil-asterisk-supervisor
— cinque crate) ora pronti per integrazione.

## 2026-09-26 — yggdrasil-server HTTP/TLS layer completato (7 plan tasks)

Layer di avvio HTTP/TLS del binario `yggdrasil` completato: brainstorm → spec
(`docs/superpowers/specs/2026-09-26-yggdrasil-server-http-tls-design.md`) → piano 7 task
(`docs/superpowers/plans/2026-09-26-yggdrasil-server-http-tls.md`) → esecuzione via
subagent-driven-development in worktree `feat/phase-0-yggdrasil-server-http-tls`, con un
giro di fix (fix round) sul Task 3.

**Implementazione (Task 1-6, completati in sessioni precedenti):**
- Task 1: workspace centralization di dipendenze + scaffold crate `yggdrasil-server` (bin).
- Task 2: `config.rs` — parsing TOML di `Config`/`Mode` (direct_http/direct_tls/behind_proxy),
  validazione vincolo `http_port ≠ https_port` in modalità `direct_tls`, reject di
  `tenant_routing = "domain"`, 8 test.
- Task 3: `tls.rs` — carica e valida cert/key PEM con error handling dettagliato (missing files,
  corrupted files), installa il `CryptoProvider` di rustls (backend `aws_lc_rs`, coerente con
  feature `tls-rustls` di axum-server) al di fuori dei test — fix critical trovato dalla review
  finale (il codice di produzione altrimenti avrebbe fatto panic alla prima chiamata reale in
  modalità `direct_tls`), 3 test.
- Task 4: `redirect.rs` — router Axum che genera redirect HTTP→HTTPS 301 (status, Location
  header con host/path/query preservati), 1 test.
- Task 5: `proxy.rs` — estrae client address da X-Forwarded-For (con fallback peer address) e
  schema da X-Forwarded-Proto (con fallback http), middleware trust Axum, 2 test.
- Task 6: `serve.rs` — binder TCP per le tre modalità (direct_http listener singolo,
  direct_tls listener con redirect router su porta http, behind_proxy listener singolo),
  shutdown graceful via `tokio_util::sync::CancellationToken` condiviso e `tokio::try_join!`
  sulle due future dei listener in modalità `direct_tls`, binding error con port-conflict
  detection, 4 test.

**Implementazione (Task 7):**
- `main.rs`: CLI parsing (`--config` flag con default `/etc/yggdrasil/config.toml`), carica
  config con error reporting via `eprintln!` + `std::process::exit(1)` (nessun unwrap/panic/
  expect per il vero entrypoint di produzione), costruisce placeholder router (solo `/healthz`),
  orchestrando graceful shutdown via `tokio::signal::ctrl_c()`. 18 test totali nel crate.
- `lib.rs` doc comment: documenta il layer, le tre modalità di serving, gli export pubblici
  (ServerConfigError, ClientAddr, ClientScheme, e re-export di tipos da moduli privati).

**Verifiche finali (Task 7):**
- `cargo build --workspace`: OK.
- `cargo test -p yggdrasil-server -- --test-threads=1`: 18 test passati (8 config + 3 tls +
  1 redirect + 2 proxy + 4 serve).
- `cargo fmt --check`: OK.
- `cargo clippy --workspace --all-targets -- -D warnings`: OK.
- `cargo test --workspace -- --test-threads=1`: 119 test totali (47 yggdrasil-acl + 31
  yggdrasil-db + 12 yggdrasil-asterisk-supervisor + 6 yggdrasil-updater + 5 yggdrasil-ari +
  18 yggdrasil-server = 119).

**Rischi e limiti espliciti (deferred per design):**
- `tenant_routing = "domain"` rifiutato al parse time ma mai implementato (sezione "Fuori scope"
  della spec: tenant extraction da domain/path arriva dopo).
- ACME per TLS non implementato — solo cert/key forniti manualmente supportati.
- Nessuna rotta applicativa reale (oltre `/healthz`) — routing per-tenant e integrazione con
  yggdrasil-acl/yggdrasil-db/yggdrasil-asterisk-supervisor arrivano in pezzi di lavoro
  successivi.
- Il trust di X-Forwarded-For e X-Forwarded-Proto non ha timeout o cap di byte — se un proxy a
  monte non sanifica questi header, un client remoto potrebbe falsificare il proprio indirizzo IP
  o schema apparenti.

**Backlog e note per chi continuerà:**
- La placeholder router accetta un generico `axum::Router` dal caller di `run()` — non c'è
  wiring ancora tra questo e i crate di dominio (db, acl, asterisk-supervisor).
- Il contratto di `trust_forwarded_headers` (middleware) assume che il peer address reale è
  sempre disponibile come fallback — va documentato per chi integrerà il resto.

**Backlog dalla review finale (12 voci, priorità non ordinata):**
- Manca il log di avviso quando `mode = "behind_proxy"` ha comunque `cert_path`/`key_path`
  settati (richiesto dalla spec, non implementato — nessun layer di logging esiste ancora nel
  workspace).
- Se `tokio::signal::ctrl_c()` fallisce in `main.rs`, lo shutdown scatta subito e silenziosamente
  (exit 0) — un operatore vedrebbe il servizio "avviato" e già morto.
- Nessun cap di durata sul drain delle connessioni nel percorso HTTP in chiaro
  (`direct_http`/`behind_proxy`, e la porta di redirect in `direct_tls`) — un secondo Ctrl+C non
  ha effetto, una connessione keep-alive può bloccare lo shutdown indefinitamente.
- `into_make_service_with_connect_info::<SocketAddr>()` è usato nel listener plain ma non in
  quello HTTPS di `direct_tls` — un futuro handler che dipenda da `ConnectInfo` fallirebbe a
  runtime solo in quella modalità.
- Un redirect con header `Host` assente produce una `Location` malformata (`https:///path`) — da
  decidere se fare fallback su `config.domain` o rispondere 400.
- Il parsing TOML ignora silenziosamente chiavi sconosciute (limite di `#[serde(flatten)]`) e
  accetta `http_port = 0`; inoltre non esiste ancora nessun log all'avvio che stampi gli indirizzi
  effettivamente bindati — un typo di configurazione sarebbe difficile da diagnosticare.
- Il vincolo incrociato "http_port diverso da https_port" vive solo dentro `load_config`, non nel
  tipo `Config` stesso — costruire `Config` a mano (i test lo fanno) può bypassarlo; il percorso di
  produzione reale (main.rs) passa sempre da `load_config`, quindi resta protetto.
- Il campo `Config.domain` è parsato ma non ancora letto da nessuna parte (dichiarato
  "informativo/logging" dalla spec, in attesa che il workspace abbia un layer di logging).
- Tredici crate di dominio (yggdrasil-acl, yggdrasil-db, ecc.) sono già dipendenze di
  `yggdrasil-server` ma non ancora usati — previsto dal piano per il prossimo wiring, oggi solo
  peso di build.
- `load_tls_config` installa il CryptoProvider rustls come effetto collaterale non ovvio dal nome
  della funzione; inoltre sia il backend `aws_lc_rs` sia `ring` risultano compilati nel binario
  finale (`ring` arriva da mongodb/reqwest preesistenti nel workspace) — funzionalmente equivalente
  ma non deterministico su chi si installa per primo.
- L'elenco "Fornisce:" in STATE.md per yggdrasil-server è incompleto (mancano ServerConfigError,
  ClientAddr, ClientScheme rispetto a quanto lib.rs esporta davvero) — se noti questo file, aggiorna
  anche STATE.md per completarlo.
- `load_tls_config` ritorna un tipo (`axum_server::tls_rustls::RustlsConfig`) che il crate non
  ri-esporta, e la variante `ServerConfigError::Bind` è concettualmente un errore di runtime più
  che di configurazione — nomi/API da rivedere se il tipo viene mai usato da un consumer esterno.

Prossima fase: tenant extraction da path/domain query Mongo, RBAC integration via ACL
extractor, orchestrazione Asterisk all'avvio/arresto. Tutti i crate di dominio Fase 0 sono
pronti per integrazione.

## 2026-09-26 — yggdrasil-server: risoluzione tenant da path completata (5 plan tasks)

Risoluzione tenant-da-path in `yggdrasil-server` completata: brainstorm → spec
(`docs/superpowers/specs/2026-09-26-tenant-resolution-design.md`) → piano 5 task
(`docs/superpowers/plans/2026-09-26-tenant-resolution.md`) → esecuzione via
subagent-driven-development in worktree `feat/phase-0-tenant-resolution`.

**Implementazione (Task 1-5):**
- Task 1: `default_tenant` aggiunta a `yggdrasil-db` — query deterministica del primo tenant
  `Active` per `created_at` crescente (nessuna cache, nessuna scelta arbitraria quando più
  tenant sono attivi).
- Task 2: dipendenza `mongodb` e harness di test contro MongoDB reale
  (`testcontainers-modules`, coerente col resto del workspace: nessun mock) aggiunti al
  crate `yggdrasil-server`.
- Task 3: `TenantResolutionError` — 404 slug sconosciuto/non valido (`TenantSlug::parse`
  fallita), 403 tenant risolto ma non `Active` (`Suspended`/`Provisioning` trattati
  identicamente), 503 nessun tenant di default disponibile (nessun tenant `Active` nel
  sistema), 500 errore database generico (loggato via `eprintln!`, mai esposto al client).
- Task 4: `TenantContext { slug, db }`, `AppState { mongo: Arc<MongoContext> }`,
  `resolve_tenant` — middleware Axum che legge `{tenant}` dal path se presente (query
  `get_tenant`), altrimenti risolve il default tenant (query `default_tenant`), rifiuta se
  non `Active`, inietta `TenantContext` come `Extension` sulla request.
- Task 5: `mount_with_tenant_prefix(routes)` — monta le stesse rotte sia sotto `/{tenant}`
  (`.nest`) sia alla radice (`.merge`), verificato che le due risposte siano identiche.
  `main.rs`: `placeholder_app()` ora riceve `AppState` e monta
  `mount_with_tenant_prefix(routes).layer(resolve_tenant).with_state(state)` sopra
  `/healthz`; `main()` si connette davvero a MongoDB prima di costruire lo stato, leggendo
  l'URI da `MONGODB_URI` (fallback `mongodb://localhost:27017/` se assente — nessuna sezione
  `[mongo]` in `config.toml`, fuori scope estendere lo schema di configurazione in questo
  piano), con `eprintln!` + `exit(1)` su fallimento di connessione (stesso stile di error
  handling già in uso nel resto di `main.rs`, zero `unwrap`/`panic!`/`expect` nel path di
  produzione).

**Verifiche finali:**
- `cargo build --workspace`: OK.
- `cargo test -p yggdrasil-server`: 28 test passati (8 config + 3 tls + 1 redirect +
  2 proxy + 4 serve + 3 tenant unit + 7 tenant_resolution).
- `cargo fmt --check`: OK (workspace intero).
- `cargo clippy --workspace --all-targets -- -D warnings`: OK.
- `cargo test --workspace -- --test-threads=1`: 132 test totali nel workspace (119
  precedenti + 3 nuovi in yggdrasil-db (`default_tenant`) + 10 nuovi in yggdrasil-server
  (3 tenant unit + 7 tenant_resolution, contro 18 preesistenti)).

**Rischi e limiti espliciti (deferred per design, YAGNI):**
- Nessuna cache in memoria per la risoluzione tenant — ogni richiesta esegue una query
  Mongo (`get_tenant` o `default_tenant`), esplicitamente richiesto dalla spec.
- `tenant_routing = "domain"` resta rifiutato al parse time, non implementato (solo
  path-based per Fase 0).

**Due pezzi restano esplicitamente deferred, da non lasciare impliciti:**
1. **Autenticazione utente + wiring RBAC**: nessun middleware collega ancora
   `yggdrasil-acl` a `TenantContext` — la request ha un tenant risolto ma nessuna identità
   utente né `Extension<EffectiveRoles>` popolata. Il backlog dettagliato di `yggdrasil-acl`
   (voce 2026-09-25 sopra) resta valido e non affrontato da questo piano.
2. **Aggancio lifecycle di `yggdrasil-asterisk-supervisor`**: il binario `yggdrasil`
   (`yggdrasil-server`) e la supervisione del processo Asterisk restano due percorsi di
   avvio indipendenti — nessun wiring tra `run()` di `yggdrasil-server` e `run()` di
   `yggdrasil-asterisk-supervisor` esiste ancora.

Prossima fase: uno dei due pezzi deferred sopra, a scelta di chi prosegue — entrambi
richiedono un piano proprio (brainstorm → spec → piano) prima dell'esecuzione, per
disciplina Superpowers (§11).

### Backlog dalla review finale (9 voci)

**Priorità alta:**
- Il middleware `resolve_tenant` legge il parametro path `{tenant}` senza discriminazione: da qualunque rotta matchata che contenga un parametro omonimo (oggi nessuna fuori dal prefisso montato da `mount_with_tenant_prefix`). Un futuro endpoint CRUD con un parametro `{tenant}` per il tenant-scoping verrebbe automaticamente intercettato e risolto due volte — nessun duplicato di query oggi, ma rischio di collisione semantica. Serve un nome di capture univoco o una discriminazione esplicita per rotta.
- Liveness probe (`/healthz`) è montato sotto il middleware di risoluzione tenant, quindi ogni controllo di salute esegue una query Mongo (`default_tenant` se nessun slug nel path) e risponde 503 quando nessun tenant è attivo (sistema "spento" dal punto di vista del lease manager di orchestrazione). Contrasta con l'aspettativa di un liveness probe indipendente — va montato fuori dal layer tenant, o separare healthz in liveness (rapida, senza Mongo) e readiness (con Mongo).

**Priorità media:**
- Il middleware gira su tutte le request, incluse quelle che falliscono il routing (404 non trovato). Ogni fallimento di routing triggera comunque una query Mongo prima del 404 finale — amplificazione di costo (N query wasted) su traffico spazzatura non autenticato. Valutare `tower::util::route_layer()` per limitare il middleware alle sole rotte matchate.
- Connessione MongoDB in `main()` è dichiarata come "convalidata all'avvio" nel commento, ma il driver MongoDB usa connessione lazy (valida solo la URI, non raggiunge il server finché non è necessaria una query). Un'installazione con Mongo irraggiungibile non fallisce all'avvio di `yggdrasil`, solo alla prima richiesta reale — operatore potrebbe credere il servizio pronto. Aggiungere un `ping()` esplicito sul db di controllo all'avvio, o correggere la documentazione.
- Nessuna protezione strutturale per garantire che tutte le future rotte applicative passino dal middleware tenant se necessitano del contesto. Verificato fail-closed per handler che accedono `Extension<TenantContext>` (errore 500, nessuna fuga di dati), ma bypass silenzioso per handler che non lo leggono ma dovrebbero (es. per il logging di audit). Da irrobustire con un tipo di contesto non costruibile dal caller di `mount_with_tenant_prefix` — quando arriveranno rotte reali.
- Nessun test asserisce esplicitamente che la query Mongo risolve il database corretto per il tenant (test verifica solo lo slug). Proprietà centrale di sicurezza (isolamento db per tenant) verificata manualmente durante il review, ma senza test di regressione diretto — ogni cambiamento futuro in `TenantContext.db` o `yggdrasil-db::tenant()` potrebbe invalidare l'isolamento senza allarmi.

**Priorità bassa:**
- Piccole incongruenze di stile nel modulo `tenant.rs`: una dipendenza importata con alias locale (`DbTenantStatus`), un blocco di import (`use axum::Router;` ecc.) non in cima al file dopo le unit test (artefatto di accumulo incrementale tra i task, nessun impatto funzionale — da riordinare al prossimo touch).
- L'elenco "Fornisce:" in STATE.md per yggdrasil-server non è stato aggiornato con i nuovi export pubblici di questo pezzo (`AppState`, `TenantContext`, `TenantResolutionError`, `resolve_tenant`, `mount_with_tenant_prefix`) — gap documentale già noto dal backlog della sessione precedente, ancora aperto.
- Query `default_tenant` filtra su una stringa letterale accoppiata alla serializzazione dell'enum `DbTenantStatus` (pattern preesistente, non nuovo), senza indice dedicato — collection scan accettabile a scala attuale (pochi tenant), da rivedere se il numero crescerà significativamente.

## 2026-09-26 — Aggancio lifecycle Asterisk al servizio yggdrasil completato (4 plan tasks)

Aggancio lifecycle di `yggdrasil-asterisk-supervisor` al binario `yggdrasil` completato:
brainstorm → spec (`docs/superpowers/specs/2026-09-26-asterisk-lifecycle-wiring-design.md`)
→ piano 4 task (`docs/superpowers/plans/2026-09-26-asterisk-lifecycle-wiring.md`) →
esecuzione diretta.

**Implementazione (Task 1-4):**
- Task 1: dipendenza `mongodb` e harness di test contro MongoDB reale
  (`testcontainers-modules`) aggiunti a `yggdrasil-asterisk-supervisor`.
- Task 2: `load_config(db: &mongodb::Database) -> Result<SupervisorConfig, SupervisorError>`
  — legge il documento `platform_config`/`_id: "asterisk"`, decodifica le chiavi pubbliche
  ed25519 da base64, con tre nuove varianti di `SupervisorError` per base64 non valida,
  lunghezza chiave errata, documento assente.
- Task 3: `run_with_asterisk` in `yggdrasil-server` — orchestrazione condivisa server
  HTTP/TLS + supervisore Asterisk sotto un unico `CancellationToken`, `tokio::try_join!` tra
  le due future: il fallimento fatale di un sottosistema ferma anche l'altro, uno shutdown
  esterno ferma entrambi puliti.
- Task 4: wiring reale in `main.rs` — connette a MongoDB, chiama
  `yggdrasil_asterisk_supervisor::load_config(&mongo.control())` (importata con alias
  `load_asterisk_config` per evitare l'ambiguità col `load_config` di `yggdrasil-server`
  stesso, stesso nome, crate diversi) per ottenere `SupervisorConfig`, poi
  `run_with_asterisk(config, app, asterisk_config, None, shutdown)` al posto del precedente
  `run(config, app, shutdown)`. Stesso stile di error handling già in uso nel resto di
  `main.rs` (`eprintln!` + `std::process::exit(1)`, zero `unwrap`/`panic!`/`expect` nel path
  di produzione).

**Verifiche finali:**
- `cargo build --workspace`: OK.
- `cargo test -p yggdrasil-asterisk-supervisor -- --test-threads=1`: 16 test passati
  (2 config + 5 asterisk_config + 3 install + 2 lifecycle + 4 platform_config).
- `cargo test -p yggdrasil-server -- --test-threads=1`: 30 test passati (3 tenant unit +
  8 config + 2 lifecycle + 2 proxy + 1 redirect + 4 serve + 7 tenant_resolution + 3 tls).
- `cargo fmt --check` (workspace intero): OK.
- `cargo clippy --workspace --all-targets -- -D warnings`: OK.
- `cargo test --workspace -- --test-threads=1`: 138 test totali nel workspace (132
  precedenti + 6 nuovi: 4 platform_config in yggdrasil-asterisk-supervisor + 2 lifecycle in
  yggdrasil-server).

**Nota esplicita, non bloccante:** non esiste ancora un wizard di setup che scriva davvero
il documento `platform_config` in un deployment di produzione — oggi l'unico modo di
popolare quel documento in Mongo è un inserimento manuale (`mongosh` o equivalente). Finché
quel wizard non esiste, ogni ambiente reale che avvii `yggdrasil` fallirà all'avvio con
`SupervisorError::PlatformConfigMissing` a meno che qualcuno non abbia inserito il documento
a mano.

Prossima fase: l'unico pezzo esplicitamente deferred rimasto è autenticazione utente +
wiring RBAC (collegare `yggdrasil-acl` come extractor Axum reale sopra `TenantContext`,
backlog dettagliato nella voce yggdrasil-acl del 2026-09-25 sopra).

### Backlog dalla review finale (9 voci)

**Priorità alta:**
- Il `tokio::time::sleep` del backoff dopo un riavvio di Asterisk (in `supervisor.rs`,
  codice preesistente da un piano precedente) non è cancellabile da un segnale di shutdown
  — misurato empiricamente durante la review: può ritardare lo shutdown pulito fino al valore
  pieno del backoff corrente, e può far avviare processi Asterisk aggiuntivi DOPO che lo
  shutdown è già stato richiesto. Ora che `max_delay` arriva da un documento Mongo configurabile
  senza limite superiore, e che questo codice è per la prima volta su un percorso di produzione
  reale (prima solo nei suoi test), il rischio è più concreto: la finestra si apre esattamente
  durante un crash-loop, il momento peggiore. Fix indicato: racchiudere quel sleep in un
  `select!` con il segnale di shutdown, e ricontrollare lo shutdown prima di ogni nuovo avvio
  del processo.

**Priorità media:**
- Un array di chiavi pubbliche vuoto (`public_keys: []`) nel documento di configurazione
  Asterisk viene accettato da `load_config` senza obiezioni — a valle la verifica di firma
  fallisce comunque in sicurezza (nessun bypass, verificato), ma l'errore emerge solo al primo
  download reale, e se la versione è già installata la verifica viene saltata del tutto, quindi
  un documento con zero chiavi può restare latente a lungo. Da rifiutare esplicitamente all'avvio.
- Un campo del documento di configurazione Asterisk diverso dalla chiave pubblica, se malformato
  o assente (es. `public_keys` mancante dal documento), produce un errore di database generico
  invece di un errore di configurazione dedicato — un operatore vedrebbe un messaggio che sembra
  un problema di connettività Mongo invece di un problema nel contenuto del documento.
- Il campo `ari_password` di `SupervisorConfig` (e della sua controparte grezza letta da Mongo)
  è ora stampabile in chiaro con `{:?}` per via di un derive Debug aggiunto durante questo pezzo
  — nessun leak reale oggi, ma un rischio se in futuro qualcosa la logga per errore.
- Il binario fittizio usato per testare il fallimento/successo del lifecycle vive sotto `src/bin/`
  del crate che produce il binario di servizio reale — verrebbe impacchettato insieme ad esso
  in una build di release, e le sue due dipendenze (per la codifica base64 e JSON) sono di
  conseguenza dipendenze normali del crate di produzione invece che solo di test.
- Le versioni di quelle due dipendenze non sono allineate tra il fixture di questo crate e il
  suo gemello nell'altro crate — da uniformare.
- Il test che verifica uno shutdown pulito di entrambi i sottosistemi non controlla mai che
  fossero davvero entrambi attivi prima dello shutdown (nessuna richiesta reale ai loro endpoint)
  — passerebbe anche se uno dei due non fosse mai partito.

**Priorità bassa:**
- Un crash-loop del processo Asterisk in produzione non produce alcun log — un'installazione
  potrebbe restare senza servizio telefonico a tempo indefinito senza alcun segnale visibile,
  dato che l'endpoint di health-check placeholder non sa nulla dello stato di Asterisk.
- Il modulo che legge la configurazione Asterisk da Mongo è l'unico nel suo crate senza
  documentazione di modulo/funzione.

## Nota — variabile d'ambiente `YGGDRASIL_SESSION_KEY` (autenticazione utente + wizard)

Il piano "autenticazione utente + wiring RBAC + wizard primo avvio" introduce la variabile
d'ambiente `YGGDRASIL_SESSION_KEY`, OBBLIGATORIA per l'avvio del binario `yggdrasil` (sia in
modalità normale sia in setup mode): deve essere una stringa base64 che decodifica in almeno
64 byte casuali, usata per firmare/verificare i cookie di sessione tramite
`axum_extra::extract::cookie::Key`. Se la variabile è assente, non è base64 valido, o decodifica
in meno di 64 byte, il servizio si rifiuta di avviarsi (`eprintln!` + `std::process::exit(1)`,
stesso stile di error handling già in uso per `MONGODB_URI`). Esempio di generazione:
`openssl rand -base64 64`.

## 2026-09-27 — Autenticazione utente + wiring RBAC + wizard primo avvio completato (13 plan tasks)

Ultimo pezzo esplicitamente deferred di Fase 0 completato: brainstorm → spec
(`docs/superpowers/specs/2026-09-26-auth-rbac-wizard-design.md`) → piano 13 task
(`docs/superpowers/plans/2026-09-26-auth-rbac-wizard.md`) → subagent-driven-development.

**Implementazione (Task 1-13):**
- Task 1-5: nuovo crate `yggdrasil-auth` — `AuthError`, hashing password Argon2id
  (`hash_password`/`verify_password`), `Session`+CRUD (`create_session`/`validate_session`/
  `delete_session`, TTL fisso 24h, nessuna pulizia attiva), `User` tenant-scoped e
  `PlatformAdmin` control-scoped (schema gemello deliberatamente non condiviso, indice unico
  su `username` in entrambi), `is_platform_bootstrapped` (4 condizioni: tenant attivo,
  platform admin, utente nel tenant di default, documento `platform_config`).
- Task 6-8: `yggdrasil-server` guadagna `AppState.key` (`axum_extra::extract::cookie::Key`,
  con `impl FromRef<AppState>`), il middleware `authenticate_tenant_user` (valida la sessione,
  popola `Extension<EffectiveRoles>` via `yggdrasil_acl::resolve_effective_roles` — `yggdrasil-acl`
  mai modificato, solo richiamato), le rotte login/logout tenant-scoped, il middleware
  `authenticate_platform_admin` e le rotte login/logout piattaforma (flag sessione valida,
  nessun RBAC granulare per gli account di gestione piattaforma, per design).
- Task 9-11: "setup mode" in `main.rs` — se `is_platform_bootstrapped` ritorna `Ok(false)`,
  monta solo il layer HTTP/TLS (mai il supervisore Asterisk) con redirect verso `/setup`;
  wizard a 3 step resumibile (`/setup/platform-admin`, `/setup/tenant`, `/setup/config`), il
  terzo step scrive il documento `platform_config` stub e cancella un `CancellationToken`
  condiviso che ferma il servizio e chiede un riavvio.
- Task 12-13: test di integrazione end-to-end (wizard completo → login → richiesta
  autenticata con `EffectiveRoles` risolto), wiring delle rotte reali (`/login`, `/logout`,
  `/platform/login`, `/platform/logout`) nel binario di produzione.

**Review finale whole-branch (opus) — 3 Critical + 7 Important, tutti risolti:**
- C1: i cookie di sessione non avevano `HttpOnly`/`Secure`/`SameSite=Strict`/`Path=/` —
  violazione diretta di un vincolo esplicito di spec e piano (session hijacking via XSS).
- C2: i POST del wizard non verificavano lo step corrente prima di agire — un secondo
  platform admin con username diverso veniva creato comunque, e un `tenant_slug` corrispondente
  a un tenant già esistente (anche non `Active`) produceva un secondo utente `tenant-admin`
  non autorizzato in quel tenant, se la piattaforma fosse tornata in setup mode (es. per un
  intervento manuale su `platform_config`, come la spec stessa richiede).
- C3: nessuna form HTML per il wizard (deciso con l'utente di costruirle subito, non
  rimandarle) — aggiunte 3 form minimali (`format!()`, nessun motore di template) con campo
  email, genera-password e toggle mostra/nascondi.
- I1-I7: `WeakPassword` mappato a 500 invece di 400 nel wizard; nessun `eprintln!` sulle cause
  dei 500; step 3 non idempotente; messaggio finale del wizard che non avvisava di correggere
  a mano `download_url`/`public_keys`/`version` prima del riavvio; test anti-regressione del
  setup mode vacuo; `YGGDRASIL_SESSION_KEY` non documentata; doc comment obsoleti.
- Il fix-wave di questi 10 finding ha introdotto due rotture nuove, trovate da un secondo
  re-reviewer scoped: una BLOCCANTE (la guardia di step di C2 rendeva lo step 2 del wizard
  irrecuperabile se un errore prevedibile — password debole, username duplicato — avveniva
  DOPO `provision_tenant`, che muta già lo stato del tenant a `active`) e una importante non
  bloccante (i pulsanti JS delle form usavano `document.currentScript`, sempre `null` dentro
  un `onclick`). Entrambe corrette e riverificate in un giro dedicato, autorizzato
  esplicitamente dall'utente.

**Verifiche finali:**
- `cargo test --workspace -- --test-threads=1`: 186 test totali, 0 falliti.
- `cargo fmt --check` (workspace intero): OK.
- `cargo clippy --workspace -- -D warnings`: OK.
- Zero `unwrap()`/`expect()`/`panic!()` in qualunque `src/` (permesso solo in `tests/` e
  `#[cfg(test)] mod tests`), verificato con grep mirato ad ogni giro di review.

### Backlog dalla review finale (11 voci)

**Priorità media:**
- `crates/yggdrasil-server/src/auth.rs`: se `TenantContext` manca dalle extension della
  richiesta (bug di ordinamento middleware, non un errore Db/Acl), il middleware ritorna 500
  senza `eprintln!` — unico punto rimasto senza logging esplicito dopo il fix di I2.
- Le rotte di login (tenant e piattaforma) accettano solo `application/x-www-form-urlencoded`;
  la spec dice "form/JSON `{username, password}`" — un client che invia JSON riceve 415.
- `crates/yggdrasil-auth/src/password.rs`: `hash_password` valida la lunghezza minima
  contando byte (`plain.len()`), non caratteri — una password come "àèìòù" (5 caratteri, 10
  byte) supera il minimo di 8 nonostante abbia meno caratteri reali del previsto. Il fix del
  wizard (Task 10, round 2) ha corretto solo il pre-check locale di `tenant_step` (`.chars().count()`),
  non la validazione di fondo in `hash_password` stessa, usata anche da `platform_admin_step`.
- `crates/yggdrasil-server/tests/platform_auth.rs` non ha un test dedicato equivalente a
  `login_with_unknown_username_returns_same_401_as_wrong_password` (già presente lato tenant)
  — il comportamento anti-enumerazione è corretto (dummy hash applicato anche lì), ma non è
  pinnato da un test su questo lato.
- Il middleware di autenticazione non invalida il cookie nella risposta 401 quando la
  sessione è scaduta/non valida — la spec lo prevede esplicitamente ("il cookie viene rimosso
  dalla risposta se presente ma invalido"); il browser continua a rispedire un token morto
  fino alla chiusura.
- `crates/yggdrasil-server/tests/end_to_end_auth.rs`: il test anti-regressione del setup mode
  (riscritto per avviare realmente il binario `yggdrasil`) verifica una porta "ARI simulata"
  libera scelta a caso, non la porta ARI di default reale (8088) — il suo valore
  anti-regressione viene soprattutto dall'asserzione `GET /setup == 200` (che fallirebbe se
  `tokio::try_join!` abbattesse l'HTTP insieme a un ipotetico avvio di Asterisk), non dal
  controllo della porta in sé.

**Priorità bassa:**
- `crates/yggdrasil-auth/src/{user,platform_admin}.rs`: `drop_username_index` hardcoda il
  nome dell'indice (`"username_1"`) invece di derivarlo dai `keys` — corretto in pratica
  (convenzione standard Mongo per un indice singolo campo ascendente), fragile se la
  definizione dell'indice cambiasse senza aggiornare la stringa di drop.
- `create_user`/`create_platform_admin` fanno `insert_one(x.clone())` — clone evitabile,
  innocuo (singolo record, dopo un hash Argon2id che costa già decine di ms).
- `AuthError::InvalidCredentials` non è mai costruita in tutto il workspace (i login usano
  direttamente `StatusCode::UNAUTHORIZED`) — variante morta, da rimuovere o da iniziare a
  usare per coerenza.
- `DUMMY_PASSWORD_HASH` (protezione anti-timing nei login) è duplicata letteralmente tra
  `login.rs` e `platform_auth.rs`, con un doc comment in inglese in un codebase altrimenti
  commentato in italiano, che descrive la tecnica come "constant-time" mentre in realtà rende
  solo il costo comparabile (non costante) tra i due rami.
- `setup_mode_redirect` usa `path().starts_with("/setup")`: una richiesta a `/setupfoo` salta
  il redirect e riceve 404 invece di essere reindirizzata a `/setup`.
- `base64 = "0.23.1"` in `crates/yggdrasil-auth/Cargo.toml` non passa da
  `[workspace.dependencies]` (rispecchia comunque una scelta già presente in
  `yggdrasil-server`) — da uniformare per coerenza, non un difetto funzionale.

## 2026-09-28 — Rotte di dominio Extensions/Trunks/Queues

13 plan task + 1 giro di fix sul Task 13 + 1 fix-wave finale, completati con
subagent-driven-development. Nuovo crate `yggdrasil-telephony` (Extension/Trunk/Queue
tenant-scoped, CRUD, generazione dinamica di `pjsip.conf`/`extensions.conf`/`queues.conf`
con isolamento multi-tenant su un Asterisk condiviso). `yggdrasil-asterisk-supervisor`
guadagna un canale di reload volontario (`Arc<Notify>`, nessun backoff, distinto dal
crash reale). `yggdrasil-server` guadagna 15 rotte CRUD protette da RBAC.

**Verifiche finali:**
- `cargo test --workspace -- --test-threads=1`: 237 test totali, 0 falliti.
- `cargo fmt --check` (workspace intero): OK.
- `cargo clippy --workspace --all-targets -- -D warnings`: OK.
- Zero `unwrap()`/`expect()`/`panic!()` in qualunque `src/` (permesso solo in `tests/`).

**Review finale whole-branch:** 2 Critical + 2 Important, risolti in un unico fix-wave
(verificato con uno scoped re-review indipendente, tutti ADDRESSED, nessuna regressione):
- C1: `generate_config` non scriveva mai una sezione `type = transport` in `pjsip.conf`
  (rimossa dal Task 5, mai reintrodotta dal Task 4) — senza transport nessuna socket SIP,
  nessuna chiamata possibile nonostante i test asserissero solo stringhe. Fix: sezione
  `[transport-udp]` fissa scritta sempre, indipendentemente da tenant/entità presenti.
- C2: nessuna validazione su identificatori/valori scritti in configurazione — un utente con
  Scrittura su un solo tenant poteva iniettare sezioni PJSIP arbitrarie (newline nel numero),
  o collidere deliberatamente col nome di sezione qualificato di un altro tenant (slug con
  trattino + id non validato: tenant "acme"+interno "corp-100" == tenant "acme-corp"+interno
  "100"). Fix: validatore di charset (`[a-zA-Z0-9_]`, niente trattino — dimostrato iniettivo
  per `{slug}-{id}` indipendentemente da cosa contiene lo slug) su number/name/members, e
  charset esteso (niente newline/`[`/`]`/`;`/`=`) su host/username/password del trunk;
  `TelephonyError::InvalidIdentifier` → 400.
- I1: `sip_username` non era qualificato per tenant (collisione credenziali SIP cross-tenant)
  e la password generata non era mai esposta all'operatore in nessuna risposta. Fix:
  `sip_username = "{tenant_slug}-{number}"`, `sip_password` esposta una sola volta nella
  risposta 201 di creazione (mai in GET/list).
- I2: il test del reload senza backoff dimostrava solo che la porta tornava connettibile,
  non che un vero riavvio fosse avvenuto (un reload no-op avrebbe fatto passare il test lo
  stesso). Fix: marker file scritto ad ogni avvio del processo fittizio, il test verifica che
  il conteggio delle righe aumenti dopo il reload.

### Backlog dalla review finale (9 voci)

**Priorità media:**
- `generate_config` esegue tre `std::fs::write` non atomici e non serializzati: due handler
  CRUD concorrenti possono interlacciare le scritture sugli stessi file, e un errore di I/O
  sul secondo file lascia un set di configurazione incoerente. Servirebbe temp-file+rename
  più un mutex/coda attorno alla rigenerazione.
- Se la scrittura Mongo riesce ma `generate_config` fallisce, il client riceve 500 mentre
  l'entità esiste già e il reload non è stato notificato — nessun rollback, nessun modo per
  l'operatore di accorgersene dalla risposta.
- Nessun controllo di collisione tra entità diverse dello stesso tenant: un'Extension "600" e
  una Queue "600" producono due `exten => 600,1,...` nello stesso context — Asterisk tiene il
  primo e logga solo un warning, silenzioso per l'operatore.
- `pjsip.conf` (contiene ora le password SIP di tutti i tenant e le credenziali dei
  provider trunk) è scritto col umask di default, mentre `ari.conf` è esplicitamente a 0600
  — mitigato dalla directory config a 0700, ma incoerente.
- Buchi di copertura HTTP: nessun test su `PUT` per extensions e trunks (solo per queues),
  nessun test negativo esplicito "config NON rigenerata su un 404 di update/delete".

**Priorità bassa:**
- `is_duplicate_key_error` duplicata identica in extension.rs/trunk.rs/queue.rs invece di un
  helper condiviso (stesso pattern già accettato per User/PlatformAdmin in un pezzo
  precedente).
- `create_trunk`/`update_trunk` con `#[allow(clippy::too_many_arguments)]` (6-7 parametri
  posizionali).
- Un `notify_one()` che arriva mentre il supervisore dorme nel backoff lascia un permit
  pendente: al giro successivo il processo appena spawnato viene ucciso immediatamente dal
  ramo reload e respawnato senza backoff — un ciclo extra, l'escalation del backoff resta
  comunque preservata (rumore, non un bypass).
- Trunk non ha `outbound_auth` sulla sezione endpoint: le chiamate uscenti fallirebbero al
  primo 401 — non esercitato oggi (nessun motore di routing dialplan sui trunk, è [F2]).

Nota architetturale non bloccante: il criterio di uscita "una chiamata reale" di Fase 0 è
oggi dimostrato solo a livello di configurazione generata (contenuto dei file verificato con
assert), non con un Asterisk reale che riceve una registrazione SIP end-to-end — verrà
verificato davvero solo col pezzo di packaging/deploy.

## 2026-09-28 — Layer di logging strutturato completato (7 plan task + 1 fix mirato)

Primo dei 5 sotto-pezzi della pulizia backlog (individuati da un triage completo eseguito
prima di questo pezzo: logging, sicurezza, correttezza-robustezza, copertura-test,
stile-debito-tecnico) completato: brainstorm → spec
(`docs/superpowers/specs/2026-09-28-observability-logging-design.md`) → piano 7 task
(`docs/superpowers/plans/2026-09-28-observability-logging.md`) → esecuzione via
subagent-driven-development in worktree `feat/phase-0-observability-logging`.

**Implementazione (Task 1-7 + 1 fix mirato):**
- Task 1: dipendenze `tracing`/`tracing-subscriber` centralizzate in
  `[workspace.dependencies]`, sezione `[logging]` in `config.toml` (`path` obbligatorio,
  `level` opzionale, default `"info"`).
- Task 2: `ReopenableFileWriter` (`Arc<Mutex<File>>`, `open`/`reopen`, `Clone`,
  `impl MakeWriter`) — riapribile su rotazione esterna via logrotate (modalità `create`,
  mai `copytruncate`).
- Task 3: `LoggingHandle`/`build_bootstrap_layer` — reload atomico di writer+livello dietro
  un subscriber `tracing` già inizializzato, tramite
  `tracing_subscriber::reload::Handle::modify` su un layer `Filtered` (non `Handle::reload`,
  verificato a sorgente reale che non funziona su quel tipo di layer).
- Task 4: `spawn_sighup_reopen_task` — task Tokio che ad ogni SIGHUP chiama `reopen()`,
  indipendente dal `CancellationToken` di shutdown del resto del servizio, non fatale su
  fallimento (logga e continua).
- Task 5: wiring in `main.rs` — inizializzazione a due fasi (bootstrap su stderr al primo
  avvio, poi swap atomico sul file reale una volta risolto il path di config), apertura del
  file di log fail-closed, avvio del task SIGHUP, migrazione dei 12 `eprintln!`/`println!`
  di `main.rs` a `tracing`.
- Fix mirato (emerso dalla review del Task 5, proprio giro di re-review scoped): il layer
  `fmt` scriveva codici ANSI anche quando il writer era un file reale (non un terminale) —
  `.with_ansi(false)` aggiunto in entrambi i punti che costruiscono `fmt::layer()`
  (bootstrap e file).
- Task 6: migrazione meccanica dei restanti 43 `eprintln!` in 8 file
  (login/trunks/queues/setup/auth/extensions/platform_auth/tenant) a `tracing::error!`.
- Task 7: 2 test end-to-end su un binario `yggdrasil` reale — reopen su SIGHUP (verificato
  che il file rinominato prima del segnale resti congelato, mentre il path originale
  riprende a crescere), fail-closed su directory di log non scrivibile.

**Risultato:** zero `eprintln!`/`println!` rimasti in `crates/yggdrasil-server/src`
(verificato più volte durante il piano, confermato di nuovo alla verifica finale). Tutte le
review dedicate pulite — nessun fix loop necessario su nessun task, incluso il fix ANSI con
la propria scoped re-review, anch'essa pulita. Nessun Critical/Important aperto in nessun
punto del piano.

**Verifiche finali (Task 8):**
- `cargo test --workspace -- --test-threads=1`: exit code verificato esplicitamente (senza
  pipe/troncamento) — 0. 263 test totali nel workspace, 0 falliti (80 blocchi
  `test result: ok.`, nessuno `FAILED`); 14 nuovi rispetto alla base pre-Task1 (4 parsing
  `[logging]` in `tests/config.rs` + 8 unit in `crates/yggdrasil-server/src/logging.rs` +
  2 end-to-end in `tests/logging_sighup.rs`), confermati anche per conteggio diretto di
  `#[test]`/`#[tokio::test]` nel sorgente (249 alla base, 263 a `HEAD`).
- `cargo fmt --check` (workspace intero): OK.
- `cargo clippy --workspace --all-targets -- -D warnings`: OK.
- `grep -rn "unwrap()\|expect(\|panic!(" crates/yggdrasil-server/src`: solo occorrenze
  preesistenti fuori scope (test `#[cfg(test)]`/`tests/` e il binario di test
  `src/bin/fake_asterisk_lifecycle_test.rs`), nessuna nuova nel path di produzione.
- `grep -rn "eprintln!\|println!" crates/yggdrasil-server/src`: nessuna occorrenza reale
  (un solo falso positivo: un commento in `main.rs` che *menziona* la parola `eprintln!`
  per spiegare perché non ne serve uno di fallback).

Nota di processo: questo giro di verifica ha eseguito `cargo test` con l'output rediretto su
file (non su pipe) proprio per controllare l'exit code reale del comando, dopo che un giro
precedente di questo stesso piano aveva rischiato un falso positivo mascherato da `| tail`.

Prossima fase: uno dei 4 sotto-pezzi rimanenti della pulizia backlog (sicurezza,
correttezza-robustezza, copertura-test, stile-debito-tecnico), a scelta dell'utente — oppure
il pezzo packaging/deploy già concordato in precedenza.

**Review finale whole-branch (opus) — verdetto "With fixes":**
- Important: `ReopenableFileWriter::open`/`reopen` creavano file e directory di log con i
  permessi di default del sistema (umask, tipicamente 0644/0755) — leggibili da qualunque
  account locale sulla macchina PBX. Fix: `set_permissions` esplicito dopo la creazione
  (0640 sul file, 0750 sulla directory padre), stesso pattern già usato per `ari.conf`/
  `config_dir` in `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs`, applicato
  sia in `open` sia in `reopen` (così un file ricreato da logrotate viene comunque
  riportato a 0640 al prossimo reopen). Nota di implementazione: il `set_permissions` sulla
  directory padre è condizionato a `!parent.exists()` prima di `create_dir_all` — un
  `chmod` incondizionato, come inizialmente steso, sovrascriveva anche i permessi di una
  directory già esistente (es. la directory volutamente non scrivibile 0500 del test
  `service_refuses_to_start_when_log_directory_is_not_writable`), riportandola a 0750 e
  quindi ripristinando la scrivibilità — il fail-closed atteso da quel test saltava e il
  processo figlio, avviato con successo, restava bloccato in attesa di un segnale di
  shutdown mai inviato (scoperto perché la suite `cargo test --workspace` si è bloccata
  indefinitamente su quel test durante la verifica finale di questo giro). Il file, invece,
  viene sempre riportato a 0640 incondizionatamente in entrambi i casi (`open`/`reopen`),
  come da fix originale — per il file l'incondizionalità è intenzionale, non un bug.
  Stesso giro: `main.rs` loggava per intero la
  stringa di connessione Mongo, comprese eventuali credenziali incorporate
  (`mongodb://utente:password@host/`) — aggiunta `redact_mongo_uri`, che rimuove tutto tra
  il primo `@` dopo lo schema e lo schema stesso prima del log dell'errore di connessione.
- Minor (rilievo di sicurezza): il messaggio di errore per il fallimento
  dell'installazione del gestore SIGHUP non chiariva che, senza quel gestore, `SIGHUP`
  resta alla disposizione di default del processo — terminarlo — quindi il primo SIGHUP
  reale (es. il primo giro di logrotate) ucciderebbe l'intero servizio PBX, non solo il
  reload del file di log. Fix: solo testo del messaggio, comportamento invariato
  (non-fatale qui, per design già approvato in questo piano).

### Backlog dalla review finale (5 voci)

- Nessun evento di log ad avvio riuscito (corretto per lo scope di questo piano — la spec
  vietava esplicitamente nuovi eventi — ma un operatore che segue il file di log non vede
  nulla finché non succede un errore; da aggiungere nel pezzo packaging/deploy, probabilmente
  un `tracing::info!` dopo il bind riuscito in `serve.rs`).
- `level = "debug"` abiliterebbe debug anche sulle dipendenze (mongodb/hyper/rustls/tokio),
  potenzialmente megabyte al minuto su un PBX attivo — servirebbe un `EnvFilter` con
  direttiva di default tipo `info,yggdrasil_server=debug` invece del `LevelFilter` globale
  attuale, fuori scope per questo pezzo.
- Dopo un `reopen()` fallito, gli eventi restano scritti nel file vecchio (rinominato da
  logrotate) invece che nel nuovo — se logrotate comprime il file vecchio (`compress`)
  mentre è ancora ricevuto in append da un reopen fallito, quegli eventi diventano difficili
  da recuperare — da annotare nel commento della configurazione logrotate quando arriverà il
  pezzo di packaging (usare `nocompress` o `delaycompress`).
- Il test `concurrent_writes_survive_a_concurrent_reopen_without_corrupting_lines` (Task 2)
  si riduce quasi sempre a esecuzione sequenziale de facto — la correttezza resta comunque
  garantita strutturalmente dal `Mutex<File>` condiviso (qualunque interleaving sarebbe
  comunque sicuro), ma il nome del test suggerisce una copertura di regressione più forte di
  quella reale.
- Il test `service_refuses_to_start_when_log_directory_is_not_writable` (Task 7) avvia un
  container Mongo che risulta superfluo (il fail-closed sul file di log scatta prima che
  Mongo venga mai contattato) — nessun bug, solo spreco di tempo nel test.

## 2026-10-03 — Pulizia backlog sicurezza (sotto-pezzo 2 di 5) completata

Pezzo eseguito con subagent-driven-development sul branch `feat/phase-0-security-backlog`,
piano in `docs/superpowers/plans/2026-10-03-security-backlog.md`, spec in
`docs/superpowers/specs/2026-10-03-security-backlog-design.md`. Ogni task con review dedicata.

Task completati:
1. `Elevated(pub bool)` in `yggdrasil-acl`, estratto e consultato da `Authorized` (fallback
   a non elevato se assente): l'elevazione breakglass ora ha effetto reale sulle autorizzazioni.
2. `authenticate_tenant_user` in `yggdrasil-server` chiama `is_elevated` e inietta `Elevated`.
3. `AclError::EmptyPermissionInventory` e guardia in `import_permissions`: un inventario binario
   vuoto viene rifiutato senza scritture né cancellazioni.
4. `ari_password` redatta dal `Debug` di `SupervisorConfig`/`RawSupervisorConfig`
   (`yggdrasil-asterisk-supervisor`).
5. `pjsip.conf` e `queues.conf` scritti a `0600` (`yggdrasil-telephony`).
6. `docs/breakglass.md`: documentazione del meccanismo (6 sezioni: attivazione manuale,
   rischi, fuori scope).

Fix con finestra di esposizione (Task 5): la prima versione scriveva i file con i permessi di
default e restringeva i permessi dopo, lasciando per un breve intervallo segreti in chiaro
leggibili da altri account locali. Risolto con l'helper `write_secret_file`, che crea il file
già a `0600` prima di scriverci dentro. Review dedicata con scope limitato: ADDRESSED.

Verifiche finali (su `feat/phase-0-security-backlog`):
- `cargo test --workspace -- --test-threads=1`: exit code 0, 281 test passati, 0 falliti
  (+18 rispetto ai 263 di STATE al pezzo precedente).
- `cargo fmt --check`: pulito.
- `cargo clippy --workspace --all-targets -- -D warnings`: pulito.
- Grep di `unwrap()`/`expect(`/`panic!(` nei file toccati dal pezzo (acl extractor/permission/
  error, server auth.rs, asterisk-supervisor config/platform_config, telephony config_gen.rs):
  nessuna occorrenza nuova. Le occorrenze in `yggdrasil-acl/src/module.rs` sono in test
  preesistenti e fuori dal pezzo.

### Backlog dalla review

Minor notati nelle review dei task, non bloccanti, da affrontare nei prossimi sotto-pezzi:

- (a) Test di redazione del Task 4 con asserzione debole su `ari_username`: `contains("yggdrasil")`
  è soddisfatto anche dal `data_dir`. Suggerita asserzione più stretta
  `contains("ari_username: \"yggdrasil\"")`.
- (b) Test anti-wipe del Task 3: in mutazione fallisce già alla prima asserzione. La protezione
  è verificata ma non isolata: un test dedicato dovrebbe fallire solo sulla guardia.
- (c) Task 1: il test "elevated" copre solo `Module::Extensions`; gli altri moduli non sono
  coperti dal test di elevazione.

## 2026-10-03 — Pulizia backlog stile-debito-tecnico (sotto-pezzo 3 di 5) completata

Pezzo eseguito con subagent-driven-development sul branch `feat/phase-0-tech-debt-cleanup`,
piano in `docs/superpowers/plans/2026-10-03-tech-debt-cleanup.md` (artefatti di esecuzione in
`.superpowers/sdd/2026-10-03-tech-debt-cleanup-plans/`). Ogni task con review dedicata.

Task completati:
1. Varianti di errore mai costruite rimosse (`AclError::Forbidden`/`RoleNotFound`,
   `AuthError::InvalidCredentials`, `SupervisorError::ProcessExitedUnexpectedly`) e
   `allow(dead_code)` stantio su `AriClient`. Rimossi anche i test che asserivano i messaggi
   delle due varianti di `AclError` (da cui il calo da 281 a 279 test).
2. `is_duplicate_key_error` in `yggdrasil-db` (`pub`): una sola definizione, usata da
   `yggdrasil-auth` (user, platform_admin) e `yggdrasil-telephony` (extension, trunk, queue)
   invece di cinque copie locali.
3. `DUMMY_PASSWORD_HASH` in `yggdrasil-auth` come `pub const`, condivisa da login e
   platform_auth in `yggdrasil-server`.
4. Versioni centralizzate in `[workspace.dependencies]`: `base64` 0.23.1, `serde_json`
   1.0.151, `inventory` 0.3.24; `tempfile` centralizzata. 8 dipendenze spurie rimosse da
   `yggdrasil-server`.
5. Binari fake (`fake_asterisk` in `yggdrasil-asterisk-supervisor`,
   `fake_asterisk_lifecycle_test` in `yggdrasil-server`) dietro la feature non-default
   `test-fixtures`; `cargo build --release` non produce più `fake_asterisk*` in `target/release/`.
6. Import di `tenant.rs` riordinati, alias `DbTenantStatus` rimosso.

Decisioni:
- Pattern self dev-dependency per la feature `test-fixtures`: ogni crate con binari fake
  dichiara se stesso in `[dev-dependencies]` con `features = ["test-fixtures"]`, così
  `cargo test` abilita la feature e i binari sono disponibili agli integration test. Il
  pattern è stato verificato in una scratch separata prima di applicarlo al workspace.
- `axum` tenuto in dev-dependencies di `yggdrasil-asterisk-supervisor` per `tests/install.rs`
  (il server di test di install usa axum direttamente, non solo il binario fake).
- Deviazione accettata dal piano: `serde_json` di `yggdrasil-asterisk-supervisor` ora è
  `workspace = true` e `optional`, abilitato da `test-fixtures` (il binario fake lo usa). Il
  piano prevedeva di lasciarla fuori dalla centralizzazione del Task 4; la modifica è
  confinata al Cargo.toml del crate.
- Ruling su `base64` 0.22.1 residuo nel `Cargo.lock`: è tirato da `bollard` attraverso
  `testcontainers-modules` (dev-dependency), quindi fuori dal controllo di questo pezzo.
  Accettato.

Verifiche finali (su `feat/phase-0-tech-debt-cleanup`, HEAD 18ae8f9):
- `cargo test --workspace -- --test-threads=1`: exit code 0, 279 test passati, 0 falliti
  (81 blocchi `test result: ok`).
- `cargo fmt --all --check`: pulito.
- `cargo clippy --workspace --all-targets -- -D warnings`: pulito. Nota: l'esecuzione finale
  è riportata in cache hit, non come ricompilazione pulita da zero (nessuna azione richiesta).
- `cargo build --release -p yggdrasil-asterisk-supervisor -p yggdrasil-server`: exit code 0,
  zero `fake_asterisk*` in `target/release/`.
- Grep di `unwrap()`/`expect(`/`panic!(` nei file toccati dal pezzo: le sole occorrenze sono
  in `#[cfg(test)]` (`yggdrasil-auth/src/password.rs`); nessuna occorrenza nuova fuori dai test.

### Backlog dalla review

Minor notati nelle review dei task, non bloccanti:

- (a) Il doc comment di `DUMMY_PASSWORD_HASH` in `yggdrasil-auth/src/password.rs` ha perso la
  riga "Generated from" e la nota sul costo Argon2 durante lo spostamento (LOW). Da ripristinare
  in un pezzo di documentazione.
- (b) `#[allow(dead_code)]` preesistenti in `crates/yggdrasil-server/tests/common/mod.rs`
  (righe 15, 17, 49), fuori dallo scope del Task 1 (che ha rimosso solo l'allow stantio su
  `AriClient`). Da valutare in un pezzo successivo.

## 2026-10-03 — Pulizia backlog correttezza e robustezza (sotto-pezzo 4 di 5) completata

Pezzo eseguito sul branch `feat/correctness-robustness` (10 commit sopra `4e69ce3`, che contiene
spec e piano), piano in `docs/superpowers/plans/2026-10-03-correctness-robustness.md`, spec in
`docs/superpowers/specs/2026-10-03-correctness-robustness-design.md`. Ogni voce chiusa con
commit dedicato.

Voci chiuse:
1. C1: errore di ascolto `ctrl_c` loggato invece di ignorato (`316aa5d`).
2. C2: il backoff del supervisor è interrotto dallo shutdown (`7c7fc3d`).
3. C3: redirect HTTPS senza header `Host` risponde 400 (`ee2fc42`).
4. C4: il setup mode ammette come path esenti solo `/setup` e `/setup/*` (`7d2c6e5`).
5. C5: la lunghezza minima della password conta caratteri Unicode, non byte (`31a9fcb`).
6. C6: log su `TenantContext` assente prima del 500 (`4503b2b`).
7. C7: risoluzione dei ruoli in una sola query `$in`, ordine preservato (`792cf91`).
8. C8: download dell'updater con timeout 300 s e cap cumulativo 512 MiB (`900056d`, test del
   timeout sul body e del cap in `e7180fb`).
Style fix `cargo fmt` su `b142df0`.

Decisioni e correzioni rispetto alla spec:
- C7: il contratto di skip dei ruoli mancanti resta invariato (la query `$in` non cambia il
  comportamento osservabile).
- C8: timeout di 300 s, non di 30 s come indicato nella spec.

Verifiche finali (su `feat/correctness-robustness`):
- `cargo test --workspace -- --test-threads=1`: 287 test passati, 0 falliti.
- `cargo clippy --workspace --all-targets -- -D warnings`: pulito.
- `cargo fmt --all --check`: pulito.
- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione.

### Backlog residuo (non risolto in questo pezzo)

Separato in piani dedicati, non incluso nei commit di questo pezzo:
- Drain e graceful shutdown: se `ctrl_c` fallisce lo spegnimento è immediato; un reload
  notificato durante il backoff genera un riavvio extra.
- Lock/lease su `provision_tenant`: resume concorrenti di Provisioning applicano migrazioni in
  parallelo.
- `generate_config` atomico con rollback multi-file: `extensions.conf` viene scritto con
  `fs::write`.
- Healthz sotto `resolve_tenant`: da verificare in `tenant.rs:84`.
- Collisione cross-entità: non verificata.
- Pulizia del file `.download-*.tmp` parziale dopo cap, timeout o errore.

### Minor da portare nel pezzo 5 (copertura test)

- Test positivo con 8 caratteri multibyte (C5).
- Test di lista vuota e di duplicati in `resolve_effective_roles` (C7).
- Test con header `Host` non UTF-8 (C3).
- Over-cap con body multi-chunk: già coperto.

### Nota di processo

- Una build stale della mutazione del re-review (in `target/` del worktree) causava falsi
  fallimenti in `yggdrasil-updater`; risolto con `cargo clean -p`. Per le mutazioni future
  usare un `CARGO_TARGET_DIR` separato.
- Un sub-agent ha usato grep per trovare call site, in violazione di CLAUDE.md (ricerca
  strutturale solo via codebase-memory-mcp).
- Nessun trailer AI nei commit (regola di memoria utente).

## 2026-10-04 — Pulizia backlog copertura test (sotto-pezzo 5 di 5) completata

Pezzo eseguito sul branch `feat/test-coverage`, piano in `docs/superpowers/plans/`, spec in
`docs/superpowers/specs/`. Solo test, nessuna modifica a codice sorgente. Commit di test
(elenco esatto in `git log --oneline develop..HEAD`):
- `9c8fc31`: T1 anti-enumerazione platform con 401; T4 password multibyte positiva; T6 header
  `Host` non UTF-8.
- `f824106`: T2 PUT e 404 senza rigenerazione config per extensions e trunks.
- `4c8613b`: T3 asserzioni `ari_username` strette.
- `e47fec1`: T5 lista ruoli vuota e slug duplicati in `resolve_effective_roles`.
- `8c84c63`: T7 shutdown verificato con probe HTTP e ARI prima di fermarsi.

Guardie di comportamento già corretto (passano subito, dichiarate come da spec): T1, T4, T6.

Deviazioni dalla spec:
- T3: il brief parlava di riga `username = ...` in `ari.conf`, ma il codice scrive
  `[<username>]` come header di sezione. Asserito `[svc-ari]`.
- T2: `display_name` non compare nei file generati. Usata una sentinella nel file.
- T7: probe ARI su `/ari/asterisk/info` invece di `/ari/asterisk/ping`, perché il fake serve
  solo `/info`. Ruling del coordinatore, nessun fake modificato.

Verifiche finali:
- Suite completa: 298 test passati, 0 falliti (prima 287).
- `clippy` e `cargo fmt` puliti.

### Backlog residuo (non risolto in questo pezzo)

- `lifecycle.rs` nei test dei crate `yggdrasil-asterisk-supervisor` e `yggdrasil-server`: race
  `AddrInUse` con test paralleli (`free_port` bind-then-release + `set_var`
  `FAKE_ASTERISK_PORT`). Con `--test-threads=1` passa. Causa probabile, non verificata su HEAD
  pulito. Va risolta con un guard seriale o una porta per test.
- Probe HTTP `/ping` in `lifecycle.rs` senza retry e senza timeout per richiesta: rischio flaky
  su macchina carica.
- Messaggio ARI in `lifecycle.rs` non distingue connessione rifiutata da 401.
- Cookie non invalidato nella risposta 401 con sessione scaduta (fix di correttezza, la spec lo
  prevede).
- Collisione cross-entità: Extension e Queue con stesso numero nello stesso context.
- Drain e graceful shutdown, lock su `provision_tenant`, `generate_config` atomico, healthz
  sotto `resolve_tenant` (da verificare in `tenant.rs:84`), pulizia dei file `.download-*.tmp`.
- Boilerplate ripetuto nei test di `extensions.rs`/`trunks.rs` (helper locale opzionale).

### Chiusura

La pulizia backlog dei 5 pezzi è completa. Prossima azione: merge locale in `develop` dopo
conferma utente, poi il backlog residuo come piani dedicati.

### Nota di processo

- Un sub-agent ha usato grep per trovare call site, in violazione di CLAUDE.md (ricerca
  strutturale solo via codebase-memory-mcp).
- Il brief per `ari.conf` era sbagliato; corretto in esecuzione sul codice reale.
- Nessun trailer AI nei commit (regola di memoria utente).

## 2026-10-04 — Backlog residuo, tema 1: robustezza dei test `lifecycle`

Pezzo eseguito sul branch `feat/lifecycle-test-robustness`, spec in
`docs/superpowers/specs/2026-10-04-lifecycle-test-robustness-design.md`, piano in
`docs/superpowers/plans/2026-10-04-lifecycle-test-robustness.md`. Solo test e fixture.

Triage del backlog residuo (voci a–l) fatto sul codice a HEAD `c377688`. Race riprodotta prima
del fix: supervisor 6 run paralleli falliti su 6, server 1 su 6.
- Causa nel supervisor: `FAKE_ASTERISK_PORT` è globale al processo di test, i processi figli
  ereditano il valore dell'ultimo `set_var` e fanno bind sulla stessa porta.
- Causa nel server: `free_port()` bind-then-release, porta riassegnata a un altro test.

Voci chiuse:
- A1/A2: i fake leggono `http.conf` e `ari.conf` dalla directory passata con `-C`; crash
  simulato tramite il file `.fake_asterisk_exit_after_ms`; nessun `set_var` nei test.
- A3: `free_port()` con registro statico per binario di test.
- A4: polling con scadenza di 5 s al posto di tre attese fisse nel supervisor.
- B: probe HTTP `/ping` con retry e timeout di 1 s.
- C: il messaggio ARI riporta l'ultimo esito (status o errore di connessione).
- L: import ridondante rimosso e timeout body-stall a 1 s in `yggdrasil-updater`.

Decisioni:
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`.
- `BTreeSet` al posto di `HashSet` nel registro delle porte: `HashSet::new` non è `const`.
- Rischio accettato: un processo esterno può occupare la porta tra rilascio e bind.

Scartate nel triage: boilerplate nei test di `extensions.rs`/`trunks.rs` (estetico).
Riclassificata: healthz senza tenant non risponde 404 ma 503/500 (va nel tema 2).
Nuova voce emersa: SIGTERM non gestito in `main.rs` (va nel tema 2).

Verifiche finali: 10 run paralleli verdi per ciascun `lifecycle`; suite completa 298 passati,
0 falliti; `clippy -D warnings` e `cargo fmt --all --check` puliti.

### Review finale whole-branch

Nessun finding critico. Corretti in un unico fix-wave:
- `STATE.md` dichiarava ancora da eseguire il merge di `feat/test-coverage`, già avvenuto:
  sezione "PROSSIMA AZIONE CONCRETA" riscritta e allineata ai temi 2 e 3.
- Test di reload del supervisor: `health_check_interval` portato a 10 s, perché un avvio lento
  del fake (oltre 400 ms) veniva scambiato per un crash e finiva nel backoff di 30 s.
- Probe HTTP `/ping` del server: riprova finché lo status è 200, come il probe ARI.

Stress del reviewer, fuori dal perimetro della spec (molti processi di test insieme):
supervisor 144 run verdi su 144; server 143 su 144 e 191 su 192 in scenario misto. I due
fallimenti nascono da porte condivise tra processi diversi, rischio accettato dalla spec
(il registro di `free_port()` vale per un solo processo; `cargo test` esegue i binari in
sequenza).

Emerso e non risolto: `AriClient::ping` non ha timeout; nell'health check del supervisor un
Asterisk che accetta la connessione e non risponde blocca anche shutdown e reload. Da proporre
con il tema 2.

### Backlog residuo ancora aperto

- Tema 2, correttezza runtime: cookie non rimosso sul 401, collisione Extension/Queue,
  `ctrl_c` fallito, reload durante il backoff, SIGTERM, healthz sotto `resolve_tenant`.
- Da proporre con il tema 2: timeout su `AriClient::ping` nell'health check del supervisor.
- Tema 3, file e persistenza: `generate_config` atomico e serializzato, pulizia dei
  `.download-*.tmp`, lease su `provision_tenant`.
- Poi, come pezzo separato: packaging/deploy.

## 2026-10-04 — Backlog residuo, tema 2: correttezza runtime

Pezzo eseguito sul branch `feat/runtime-correctness`, spec in
`docs/superpowers/specs/2026-10-04-runtime-correctness-design.md`, piano in
`docs/superpowers/plans/2026-10-04-runtime-correctness.md`. Un commit per voce.

Voci chiuse:
- P: `AriClient::ping` con timeout di 2 s (emersa dalla review finale del tema 1).
- F2: il reload durante il backoff del supervisor lo interrompe; nessun riavvio extra.
- E: `create_extension`/`create_queue` rifiutano il numero già usato dall'altra entità;
  guardia in `generate_config` con `warn`.
- D: il 401 dei middleware tenant e platform rimuove il cookie di sessione non valido.
- I: `/healthz` alla radice, fuori da `resolve_tenant`, servito anche in setup mode.
- F1 + SIGTERM: `shutdown_signal()` registra SIGINT e SIGTERM, fail-closed all'avvio.

Decisioni dell'utente:
- F2: il reload interrompe il backoff (non lo attende). L'escalation del backoff resta.
- E: controllo alla creazione più guardia; scartato il registro atomico dei numeri, perché
  richiede una migrazione.
- F1: registrazione dei segnali fail-closed (`exit(1)` se fallisce).
- I: `/healthz` solo alla radice, esente dal redirect in setup mode.

Rischio residuo:
- E: due creazioni simultanee possono passare entrambe il controllo. La guardia rende il
  dialplan deterministico (resta l'interno) e lo segnala nel log.
- F1: il ramo "registrazione fallita" non è coperto da test: non è riproducibile in modo
  deterministico.
- I: il cablaggio di `/healthz` in modalità normale vive in `main.rs` (`placeholder_app`) ed è
  coperto da una copia del router in `tests/telephony_end_to_end.rs`, non dal binario reale.
- D: il cookie `ygg_session` ha `Path=/` ed è unico per tutti i tenant, mentre le sessioni
  vivono nel database del singolo tenant. Un utente loggato su un tenant che apre un URL di un
  altro tenant (o un URL senza prefisso che risolve al tenant di default) riceve un 401 che
  rimuove il cookie e lo disconnette dal tenant corretto. È una conseguenza della spec
  ("token sconosciuto"), non sfruttabile da un altro sito grazie a `SameSite=Strict`.
  Decisione dell'utente (2026-10-04): accettato, resta a backlog, da rivalutare con una UI
  multi-tenant reale.

Verifiche finali: suite completa 313 passati, 0 falliti; `clippy -D warnings` e
`cargo fmt --all --check` puliti.

### Review finale whole-branch

Nessun finding critico. Un finding importante, corretto in un fix-wave:
- Da quando SIGTERM è gestito, uno stop durante l'installazione iniziale di Asterisk restava
  bloccato fino alla fine del download (timeout 300 s): `ensure_installed` non ascoltava lo
  shutdown. Ora `run` del supervisor lo mette in `select!` con lo shutdown. Test:
  `shutdown_interrupts_asterisk_installation`.

Posizione della registrazione dei segnali in `main.rs` (dopo config, log, connessione Mongo e
verifica di bootstrap): confermata dal reviewer finale. In quella finestra non esiste ancora
nulla da fermare e l'azione di default di SIGTERM termina subito il processo; anticiparla
renderebbe non interrompibile la connessione a Mongo.

Emersi e non risolti (fuori dallo scope approvato, da proporre all'utente):
- In setup mode ogni stop logga "Setup completato…", anche su SIGTERM/SIGINT.
- Il graceful shutdown HTTP in modalità plain non ha scadenza (quello TLS ha 10 s).
- Tra la registrazione dei segnali e l'avvio dei servizi, lo stop attende le query Mongo di
  `load_asterisk_config` e `generate_config`; a cancellazione già avvenuta il supervisor avvia
  comunque Asterisk e lo uccide subito.

### Backlog residuo ancora aperto

- Emersi dalla review finale del tema 2 (vedi sopra): messaggio "Setup completato…" su stop,
  scadenza del graceful shutdown HTTP plain, stop differito dalle query Mongo all'avvio,
  disconnessione cross-tenant sul 401.
- Tema 3, file e persistenza: `generate_config` atomico e serializzato, pulizia dei
  `.download-*.tmp`, lease su `provision_tenant`.
- Rinviato: drain delle chiamate attive allo shutdown (ADR-0004).
- Poi, come pezzo separato: packaging/deploy.

## 2026-10-04 — Backlog residuo, tema 3: file e persistenza

Pezzo eseguito sul branch `feat/files-persistence`, spec in
`docs/superpowers/specs/2026-10-04-files-persistence-design.md`, piano in
`docs/superpowers/plans/2026-10-04-files-persistence.md`. Un commit per voce, più un commit di soli test per il round di fix della voce J.

Voci chiuse:
- G: `provision_tenant` serializzata con un lock di processo (`tokio::sync::Mutex` statico).
- J: guardia RAII in `install_from_url` che rimuove download ed estrazione temporanei quando
  l'installazione non si completa, anche per cancellazione del future.
- J, round di fix: il test del download interrotto passava anche senza la guardia, perché
  l'errore arrivava prima della creazione del file. Corretto ritardando l'errore del server di
  test; rosso verificato per mutazione.
- H: `generate_config` scrive ogni file su un temporaneo `.{nome}.tmp`, lo sincronizza e lo
  rinomina; lock di processo sull'intera funzione. Senza il lock il test di concorrenza
  fallisce in 5 run su 5.

Decisioni dell'utente:
- G: lock di processo, non lease nel database.
- H: `extensions.conf` mantiene i permessi di default; solo `pjsip.conf` e `queues.conf` sono
  `0600`. Nessun rollback multi-file.

Rischi dichiarati:
- G: due istanze `yggdrasil` sullo stesso MongoDB non sono coperte dal lock.
- H: se la scrittura di un file fallisce, quelli già sostituiti restano nuovi.

Verifiche finali: suite completa 322 passati, 0 falliti; `clippy -D warnings` e
`cargo fmt --all --check` puliti.

### Review finale whole-branch

Nessun finding critico. Codice di produzione conforme alla spec; nessun deadlock, nessun reload
perso, nessuna cancellazione distruttiva nei percorsi end-to-end. Corretti in un fix-wave di
soli test e documenti:
- Mancava il test del temporaneo residuo con permessi larghi: il ramo che riporta il
  temporaneo a `0600` prima di scrivere i segreti non aveva copertura. Aggiunto
  `leftover_temporary_with_wide_permissions_does_not_widen_the_final_file`, rosso verificato
  per mutazione.
- Il test della scrittura fallita ora verifica anche che il percorso non sostituibile resti
  invariato.
- La spec conteneva una frase in contraddizione con "nessun rollback": corretta.

Emersi e non risolti (fuori dallo scope approvato):
- Una richiesta HTTP cancellata (client disconnesso) tra la scrittura su MongoDB e la
  rigenerazione lascia il dato salvato senza config rigenerata né reload, fino al prossimo
  CRUD o riavvio. Preesistente; il lock allarga la finestra sotto richieste concorrenti.
- I temporanei dell'updater hanno nomi fissi per versione: due `install_from_url` concorrenti
  sulla stessa versione si pesterebbero, e la guardia di una potrebbe cancellare file
  dell'altra. Oggi non raggiungibile (un solo chiamante, un solo supervisor per processo): è
  una precondizione da risolvere prima di aggiungere un secondo chiamante.
- Per il packaging: il rename sostituisce l'inode, quindi `extensions.conf` rinasce a ogni
  rigenerazione con proprietario e umask del processo e un eventuale symlink sul nome finale
  viene rimpiazzato; `open` del temporaneo segue un symlink (valutare `O_NOFOLLOW`).

### Backlog residuo ancora aperto

- Emersi dalla review finale del tema 3 (vedi sopra): richiesta cancellata tra scrittura su
  MongoDB e rigenerazione; nomi temporanei condivisi nell'updater; proprietario, permessi e
  symlink dei file di configurazione, da decidere con il packaging.
- Emersi dalla review finale del tema 2: messaggio "Setup completato…" su stop, scadenza del
  graceful shutdown HTTP plain, stop differito dalle query Mongo all'avvio, disconnessione
  cross-tenant sul 401 (accettata dall'utente, a backlog).
- Rinviato: drain delle chiamate attive allo shutdown (ADR-0004).
- Prossimo pezzo, con spec e piano propri: packaging/deploy (systemd, Asterisk reale).

## 2026-10-04 — Packaging, pezzo 1: build di Asterisk

Riferimenti: spec `docs/superpowers/specs/2026-10-04-asterisk-build-design.md`, piano
`docs/superpowers/plans/2026-10-04-asterisk-build.md`, branch `feat/asterisk-build`.

Realizzato (commit `30bac56`, `544ffce`, `d350754`, `5c21203`, `e6eabac`):
- `yggdrasil-sign` (`gen-key`, `sign`, `verify`) in `yggdrasil-tools`, con pulizia su errore
  di `gen-key` e temporaneo di firma sicuro;
- configurazione minima di Asterisk generata dal supervisor, con il binario
  `yggdrasil-asterisk-config`;
- `asterisk-build/`: `build.sh` e `container-build.sh` (build in container, tarball firmato
  e `runtime-deps.txt`), `smoke-test.sh` e `container-smoke.sh` (prova in container pulito),
  `versions.env`.

Decisioni dell'utente: build in un container Debian 12; la chiave privata di firma resta
fuori dal repository; smoke test in un container pulito; lo strumento di firma vive nel
workspace.

Versione e digest usati: Asterisk 22.11.0 (unica 22.x.y non rc dell'indice di download),
SHA-256 del sorgente `3bd5ee04…c54d94` uguale a quello pubblicato; immagine di build
`debian@sha256:f37a335e…afc26`, immagine dello smoke test `debian@sha256:3783cc01…06251`
(valori completi in `asterisk-build/versions.env`).

Scoperte:
- Build 1 (Task 3): uscita 1 senza messaggio dopo `make install`. Causa: `set -e` silenzioso.
  Modifica: `trap … ERR` che stampa riga e comando.
- Build 2: pipeline delle dipendenze fallita. Causa: `ldd` esce con codice diverso da 0 su
  alcuni file e con `pipefail` la pipeline cadeva. Modifica: `ldd` in un blocco con `|| true`
  e controllo che `runtime-deps.txt` non sia vuoto.
- Build 3: pipeline ancora fallita. Causa: `dpkg -S` non trova il percorso risolto con usrmerge
  (conosce `/lib/…`, non `/usr/lib/…`) e `libc6` mancava. Modifica: `dpkg -S` sul percorso di
  `ldd` con ripiego su `readlink -f`, errore esplicito se nessun pacchetto lo fornisce.
  La build 4 è riuscita (160 s).
- Smoke test 1: `Unable to open pid file` e ASTdb non inizializzato. Causa: `asterisk.conf`
  usava `[directories](!)`, template che Asterisk non legge. Modifica: sezione
  `[directories]` senza `(!)`.
- Smoke test 2: `Couldn't find manager DBGet in XML documentation`, Stasis non parte. Causa: il
  tarball non conteneva la documentazione XML e le definizioni REST di ARI cercate in
  `astdatadir`. Modifica: `container-build.sh` copia `var/lib/asterisk` in `data/` (con
  controllo dei file chiave) e `generate_minimal_config` imposta `astdatadir` nella versione
  installata. Tarball ricostruito e firmato.
- Dalla review del Task 2: le directory di lavoro vengono portate a 0700 anche se già esistenti.

Verifiche finali (log `t5-*` in `.superpowers/sdd/2026-10-04-asterisk-build/logs/`): suite
completa 339 test passati, 0 falliti (prima 322); `cargo clippy --workspace --all-targets
-- -D warnings` e `cargo fmt --all --check` puliti; nessun `unwrap`/`expect`/`panic!`
aggiunto nei `src/` rispetto a `develop`. Smoke test finale: ARI 200 con le credenziali
giuste, 401 con quelle sbagliate, avvio in 1 s; con una chiave sbagliata fallisce la verifica
della firma prima di avviare container. Tarball: 83005522 byte; `runtime-deps.txt`: 93 pacchetti.

Backlog aperto emerso dalle review (aggiornato dopo le correzioni della review finale, voce
successiva): `version`, `ari_username` e `ari_password` non validati in
`generate_minimal_config` (separatori di percorso, a-capo); `yggdrasil-asterisk-config`
accetta opzioni sconosciute o duplicate; `runtime-deps.txt` con 93 pacchetti (whitelist dei
moduli, punto aperto di ADR-0001).

Resta: pezzo 2 (unit systemd e layout di installazione), pezzo 3 (workflow di release in CI,
con la riconciliazione tra ADR-0001 e ADR-0004 sulla firma), whitelist dei moduli, ARM64,
chiamata SIP end-to-end con un Asterisk reale. Merge in `develop` non ancora eseguito, in
attesa di conferma dell'utente.

## 2026-10-04 — Build di Asterisk: correzioni dopo la review finale

Difetto critico trovato dalla review whole-branch: `AriClient::ping` deserializzava
`build.version`, ma in un Asterisk 22 reale `build` non ha `version` (`BuildInfo` ha `os`,
`kernel`, `options`, `machine`, `date`, `user`); la versione è `system.version` (verificato
su `data/rest-api/asterisk.json` del tarball). Con un Asterisk reale ogni health check
sarebbe fallito e il supervisor avrebbe ucciso e riavviato Asterisk all'infinito. Il difetto
non era visibile perché i due fake Asterisk e i test di `yggdrasil-ari` codificavano lo
stesso contratto sbagliato, e lo smoke test guardava solo lo status HTTP (200) di `curl`,
senza far leggere la risposta al client.

Correzione:
- client: `AsteriskInfo { system: SystemInfo { version, entity_id }, build: Option<BuildInfo> }`
  con `BuildInfo` nella forma reale; firma di `ping` invariata; i campi `config` e `status`
  sono ignorati. Test rosso con il body reale (`missing field version`), poi verde;
- i due fake (`fake_asterisk`, `fake_asterisk_lifecycle_test`) e i test di `yggdrasil-ari`
  rispondono nella forma reale;
- nuovo bin `yggdrasil-ari-ping` (`yggdrasil-tools`), che chiama `AriClient::ping`. Lo smoke
  test lo esegue contro l'Asterisk reale e fallisce se il ping non riesce o se la versione
  letta non è quella di `versions.env` (provato per mutazione: con il campo rinominato nel
  client lo smoke test esce con 1). Il bin dell'host non parte nel container Debian 12
  (`GLIBC_2.38 not found`), quindi gira sull'host: ARI ascolta sul loopback del container, un
  relay `socat` nel container lo espone su una porta pubblicata su `127.0.0.1`;
- test in `yggdrasil-tools` con l'updater reale: un tarball con voci `./`, eseguibile 0755,
  sottodirectory e symlink relativo, firmato con `sign_tarball`, viene installato da
  `install_from_url`; con un'altra chiave pubblica l'updater rifiuta. Sono test di
  caratterizzazione (verdi subito), sensibili per mutazione (chiave giusta nel test del
  rifiuto, tarball non firmato nel test dell'installazione);
- script: `ldd` file per file con errore esplicito; `dpkg -S` con più pacchetti; 11 moduli
  aggiunti a `REQUIRED_MODULES` (tutti presenti in 22.11.0); `chown` in `/out` anche su
  errore; tarball con nome provvisorio fino alla firma; smoke test con `--name`, `--init`,
  timeout di 600 s, pulizia su EXIT/INT/TERM (provato con SIGTERM: nessun container e
  nessuna directory `smoke.*` residui), estrazione senza `|| true`.

La riga della spec "gira su … Arch" era un'assunzione, smentita: la glibc basta, ma su Arch
mancano i soname `libxml2.so.2`, `libcrypt.so.1`, `libedit.so.2`, `liburiparser.so.1`.
Supportato e provato solo Debian 12. "Riproducibile" vale per versione del sorgente e
immagini; i pacchetti apt di `install_prereq` e gli mtime del tar non sono fissati.

Numeri dopo le correzioni: suite completa 341 test passati, 0 falliti (prima 339);
tarball 83013376 byte; `runtime-deps.txt` 93 pacchetti; 38 moduli non caricati nello smoke
test (non 39, come scritto prima); avvio di ARI in 1-2 s; build in 158 s.

Corretta anche una frase falsa del backlog: non è vero che il supervisor reale "sarà
collegato" a `generate_config`. `crates/yggdrasil-server/src/main.rs` chiama già
`generate_minimal_config` e poi `generate_config` di telephony nella stessa directory: in
produzione `pjsip.conf`, `extensions.conf` e `queues.conf` esistono sempre. Lo smoke test non
li include, quindi la combinazione reale (autoload + file generati da telephony) non è mai
stata avviata.

Backlog del pezzo 2:
- PRIMA voce: smoke test con la configurazione completa generata da telephony;
- tarball da circa 83 MB contro il timeout di download di 300 s dell'updater
  (`crates/yggdrasil-updater/src/install.rs`), e `data/` copiata per intero;
- `logger.conf` assente (solo log su console) e `astcachedir` non impostato;
- `decode_public_key` non coperta da un test condiviso con `gen-key`;
- già note: validazione di `version`, `ari_username`, `ari_password` in
  `generate_minimal_config`; opzioni sconosciute o duplicate in `yggdrasil-asterisk-config`;
  whitelist dei moduli (93 pacchetti di runtime).

Chiuse da questa correzione: `ldd … || true` e `dpkg -S` multi-pacchetto in
`container-build.sh`.

## 2026-10-05 — Packaging, pezzo 2: installazione e servizio systemd

Spec `docs/superpowers/specs/2026-10-05-install-systemd-design.md`, piano
`docs/superpowers/plans/2026-10-05-install-systemd.md`; branch `feat/install-systemd` da
`cebb0e2`, subagent-driven-development, cinque task. Guida operativa: `packaging/README.md`.

Decisioni dell'utente: lo script di installazione si scarica da GitHub; MongoDB lo installa lo
script (oppure `--mongodb-uri`); il test gira in un container con systemd (`--privileged`
ammesso solo per quel container); i dati della release Asterisk arrivano da una sezione
`[asterisk]` del TOML, letta solo dal wizard. Procedere sul piano, inclusi effetti fuori dal
repository (immagini Docker, download di rustup e MongoDB nei container); nulla installato
sull'host.

Componenti, per commit:
- `7a6ad97`, `e56ea8e` (Task 1): sezione `[asterisk]` e wizard. `load_config` la valida
  (campi tutti obbligatori, chiavi sconosciute rifiutate); `wizard_router_with_release` scrive
  i valori in `platform_config` al passo 3 e chiede un semplice riavvio. Il test del brief
  asseriva `riavvia` minuscolo mentre il messaggio prescritto dice "Riavvia il servizio":
  cambiata l'asserzione, non il messaggio. Dalla review: la validazione delle chiavi non
  applicava `VerifyingKey::from_bytes` come il supervisor, quindi una chiave di 32 byte non
  valida sarebbe stata scritta dal wizard e avrebbe fatto fallire il riavvio. Fix: il
  supervisor esporta `validate_public_key`, usata dal server; test rosso con 32 byte (0x02 e
  31 zeri) che non sono un punto della curva.
- `727c802` (Task 2): `yggdrasil.service`, `build-release.sh`, `container-build-release.sh`,
  `versions.env` (`RUST_TOOLCHAIN=1.99.0`, da `rustc --version`). Prima build 107 s, tarball
  9428620 byte, `ldd` pulito in `debian:12-slim`. La riga `Documentation=` è stata tolta
  perché il repository non ha remote.
- `a51ed17` (Task 3): `install.sh` e correzioni a `build-release.sh` dalla review del Task 2.
  Sintomo: tarball con proprietario uid dell'host e mtime variabile; causa: `tar` senza
  opzioni; modifica: `--owner=0 --group=0 --numeric-owner --sort=name`, mtime da
  `SOURCE_DATE_EPOCH` o dal commit, `gzip -n`, file `VERSION` nel tarball, `cargo run
  --locked`, versione letta solo dalla sezione `[package]`, trap con `INT`/`TERM`, pulizia dei
  residui su errore. Scoperta della prova in container: `PIPESTATUS[1]` dopo l'assegnazione di
  `PIPESTATUS[0]` era vuoto con `set -u`; ora è copiato in un array (il codice 2 di gzip, per
  la firma in coda, è tollerato). Quoting del file env e rifiuto dei caratteri di controllo
  per evitare l'iniezione di altre chiavi.
- `f5b71bf` (Task 4): `install-test.sh`, `test/Dockerfile`, `test/in-container-test.sh`
  e sette correzioni di `install.sh` dalla review del Task 3. Sintomo e causa: con `umask 077`
  di root il keyring e il `.list` di MongoDB sarebbero illeggibili per l'utente `_apt` e
  `apt-get update` fallirebbe; modifica: `chmod 0644` esplicito, provato installando a
  `umask 077`. Le altre: `--verify-tool-sha256` validato (64 cifre esadecimali), `cp --`,
  `curl --connect-timeout 30 --max-time 600`, messaggio distinto per strumento non eseguibile
  (codici 126/127, provato con `TMPDIR` su tmpfs `noexec`), file parziali in `/etc/yggdrasil`
  rimossi dalla trap, `--mongodb-uri ""` rifiutato.

Test di installazione: 57 verifiche, esito OK in due esecuzioni complete del Task 4, nella
riesecuzione indipendente del controller (81 s, `logs/controller-run.log`) e nessuna fallita.
Systemd parte con `--privileged --cgroupns=host`, `/sys/fs/cgroup` rw, `--tmpfs /run` e
`/run/lock` (Docker 29.8, cgroup v2). Ha provato il percorso completo fino ad ARI e i tre
moduli `pbx_config`, `app_queue`, `res_pjsip` con i file di telephony. Non ha trovato difetti
nel codice Rust né nella unit: nessun `src/` toccato nel Task 4, nessun allentamento
dell'hardening. Osservazioni: dopo lo step 3 del wizard il servizio esce con codice 0 e non
viene riavviato; `logger.conf` assente produce un ERROR di Asterisk a ogni avvio; la
directory `keys` assente un WARNING; l'errore per MongoDB irraggiungibile è solo in
`yggdrasil.log`. Prove a mano: con MongoDB fermo il servizio esce con 1 dopo 30 s e riparte
ogni 32 s, poi si riprende da solo; `kill -9` di Asterisk lo fa riavviare al supervisor;
riavvio del container senza unit fallite. La chiave "diversa" della prova negativa sono 32
byte casuali: circa metà delle volte non è un punto della curva, quindi il rifiuto può venire
dalla decodifica e non dal confronto; il messaggio di `install.sh` è lo stesso.

Verifiche finali (Task 5, `HEAD` `f5b71bf` più i documenti): suite completa 349 test passati,
0 falliti (prima 341: +6 nel server e +2 nel supervisor); `cargo clippy --workspace
--all-targets -- -D warnings` e `cargo fmt --all --check` puliti; nessuna riga aggiunta con
`unwrap`/`expect`/`panic!` nel diff dei `src/` rispetto a `develop`.

Chiuso: la prima voce del pezzo 2 (smoke test con la configurazione completa di telephony),
con il limite che il test usa zero interni, zero code, zero trunk.

Resta (pezzo 3 o successivi): `logger.conf` e `keys` non generati; 36 moduli di Asterisk non
caricati per configurazione assente (fra gli altri `res_parking`, `app_confbridge`,
`res_pjsip_notify`); errori di avvio solo in `yggdrasil.log`; riavvio infinito con MongoDB
irraggiungibile (`RestartSec=2`, nessun `StartLimit`), da decidere; `pjsip.conf` con entità
reali e chiamata SIP end-to-end non provati; rustup-init, pacchetti apt e build non
riproducibile bit a bit; default di release vuoti in `install.sh` (pezzo 3); chiave del
repository MongoDB senza fingerprint; gruppo `yggdrasil` esistente senza utente, file
parziali e timeout di `curl` non provati con guasti indotti; nessuna disinstallazione né
aggiornamento provato; più le voci già in STATE (validazione di `version` e credenziali ARI,
timeout di download di 300 s, `astcachedir`). Merge in `develop` non eseguito: solo dopo la
conferma dell'utente, nessun push.

## 2026-10-05 — Installazione e servizio systemd: correzioni dopo la review finale

Review whole-branch di `feat/install-systemd` (`cebb0e2..4b92225`): "pronto dopo le
correzioni", nessun finding critico, cinque importanti, nove minori, più i punti deboli del
test segnalati dalla review del Task 4. Tutto corretto in un unico fix-wave.

I cinque finding importanti:
1. Root scriveva in directory dell'utente di servizio. Sintomo: `/var/lib/yggdrasil` era
   `yggdrasil:yggdrasil` 0750 ed era in `ReadWritePaths`. Causa: la spec elencava l'intera
   directory. Conseguenza: il servizio, o un Asterisk compromesso, poteva sostituire
   `versions`, `asterisk` o `current` con symlink, e alla successiva `install.sh` root
   avrebbe creato directory e file attraverso quei nomi; poteva anche ripuntare `current`.
   Modifica: `/var/lib/yggdrasil`, `versions/`, `versions/VERSIONE` e `current` di
   `root:root`, `ReadWritePaths=/var/lib/yggdrasil/asterisk /etc/yggdrasil/asterisk
   /var/log/yggdrasil`; `install.sh` controlla due volte (prima di ogni modifica, e dopo aver
   ripreso la proprietà della directory) che le directory di installazione non siano symlink
   e che `current` punti dentro `versions/`; corregge i permessi di un'installazione
   precedente. Verificato sul codice che il servizio scrive solo in `data_dir`
   (`/var/lib/yggdrasil/asterisk`), `config_dir` (`/etc/yggdrasil/asterisk`) e nel file di
   log. Scostamento dalla spec, annotato in una sezione finale della spec.
2. `curl` installato con apt prima della verifica della firma, mentre i documenti dicevano
   "nulla è stato modificato". Decisione: l'eccezione resta (senza `curl` nulla è
   scaricabile), comprende sempre `ca-certificates`, è annunciata da una riga `==>` e
   dichiarata nei documenti. Il test ora la esegue: `curl` e `ca-certificates` tolti
   dall'immagine, e l'elenco dei pacchetti aggiunti prima della verifica è confrontato con
   quello atteso (i due pacchetti e nove dipendenze).
3. `ca-certificates` non era garantito e HTTPS non era mai stato provato: il test serviva
   tutto in `http://127.0.0.1`. Ora il test genera una CA locale, la aggiunge allo store di
   sistema e serve gli artefatti su `https://localhost:18443`; tutti gli URL passati a
   `install.sh` sono HTTPS e Asterisk viene scaricato in HTTPS dal servizio sotto la unit.
   Ha funzionato al primo tentativo: nessun limite da dichiarare, salvo che la catena è
   locale e non pubblica.
4. Il wizard ascolta solo su `127.0.0.1:8080` e nessuno diceva come raggiungerlo da un
   server senza desktop: tunnel SSH e avviso su `bind_addr` (wizard senza autenticazione)
   nel messaggio finale e nel README.
5. Dopo un aggiornamento il messaggio finale ripeteva "start, wizard, restart" e il binario
   nuovo non girava finché qualcuno non riavviava. Ora, se `config.toml` esisteva all'inizio,
   il messaggio dice che il binario è aggiornato e che serve `systemctl restart yggdrasil`;
   nessun riavvio automatico (chiamate in corso); avviso che i parametri `--asterisk-*` sono
   ignorati.

Altre correzioni: `MONGODB_URI` accettato dall'ambiente di `install.sh` (non visibile in
`ps`; l'argomento vince; vuoto rifiutato con uscita 2); test Rust per una chiave sconosciuta
nella sezione `[asterisk]` (passava già: caratterizzazione, sensibilità dimostrata togliendo
`deny_unknown_fields`, il test fallisce).

Test di installazione, da 57 a 142 verifiche, 87 s: seconda prova negativa con la chiave
giusta e un byte del tarball alterato (la prima, con 32 byte casuali come chiave, non provava
il confronto della firma); stato "non modificato" esteso a unit, MongoDB e file temporanei;
proprietari nuovi; utente di servizio che non può toccare `/var/lib/yggdrasil`; hardening
verificato da root dentro il mount namespace del servizio; corpo dell'ultimo step del
wizard; processo `asterisk` legato al binario scaricato e `system.version` di ARI; file di
telephony con il contesto `[tenant-acme]`; UDP 5060 attribuita ad `asterisk`; messaggio
della seconda esecuzione; tre casi di symlink rifiutati con bersaglio intatto; segreti
passati a `grep` da un descrittore e non come argomenti, file di log mancante = fallimento;
riga `FALLITO` esplicita se `asterisk` non c'è; `timeout` su tutti i comandi `docker`.
Mutazioni di controllo, ognuna fa fallire il test: firma non verificata per un tarball
locale (fallisce il messaggio del caso "byte alterato"); unit con tutta `/var/lib/yggdrasil`
scrivibile (fallisce la scrittura in `current` dal namespace); symlink non rifiutati
(fallisce l'uscita 1 con `versions` come symlink).

Precisazioni nei documenti: "nessun `StartLimit`" era impreciso, valgono i default di
systemd (`StartLimitBurst=5`, `StartLimitIntervalUSec=10s`, letti con `systemctl show`); solo
il caso MongoDB fermo, con un ciclo di circa 32 s, riprova all'infinito. "Tarball manomesso
rifiutato" ora corrisponde a ciò che il test fa.

Verifiche finali: `build-release.sh` (la unit sta nel tarball), `install-test.sh`, suite
completa 350 test passati e 0 falliti (349 più il test nuovo), clippy e `cargo fmt --all
--check` puliti; prova SIGTERM del test ripetuta (uscita 143, nessun container né directory
residui).

Backlog dichiarato, non risolto: rotazione dei log (manca logrotate, il SIGHUP di riapertura
esiste); MongoDB locale senza autenticazione (chi ha accesso locale può riscrivere
`download_url` e `public_keys` in `platform_config`); nuova release di Asterisk dopo il setup
solo modificando `platform_config`; scrittura in `versions/` da parte del self-update
(ADR-0004); URL pubblico e default di release di `install.sh` (pezzo 3), con la
raccomandazione "scarica, leggi, poi esegui"; HTTPS provato solo con una CA locale;
aggiornamento provato solo con la stessa versione. Merge in `develop` non eseguito.

## 2026-10-05 — Installazione: modello di permessi per il self-update

Decisione dell'utente: il servizio deve poter scrivere `versions/` per il self-update
diretto di ADR-0004 (staging in `/var/lib/yggdrasil/versions/<ver>/`, rename, symlink
`current` ripuntato con un secondo rename). Il rename di `current` avviene in
`/var/lib/yggdrasil`: serve la scrittura sulla directory intera. L'utente accetta che un
servizio compromesso possa sostituire il proprio binario (che gira come `yggdrasil`, mai
come root). Questo sostituisce il modello della voce precedente (directory di root,
`ReadWritePaths` ristretto a `asterisk/`).

Il problema da non riaprire: `install.sh` gira da root, e una directory scrivibile
dall'utente di servizio è ostile per root. Un controllo "non è un symlink" seguito da una
scrittura è una race, quindi i controlli non bastano. Regola adottata: root non crea, non
scrive, non fa `chown`/`chmod` e non rinomina nulla sotto `/var/lib/yggdrasil`, tranne
creare la directory se manca o correggerne proprietario e modo (solo il suo inode: la voce
sta in `/var/lib`, che è di root).

Modifiche:
- `install.sh`: `versions/`, `versions/VERSIONE/`, binario, `current.new`, `current` e
  `asterisk/` creati da uno script eseguito come utente `yggdrasil` (`runuser -u`, perché
  la shell dell'utente è `nologin`), con `cd /`, ambiente vuoto (`env -i`: l'URI di MongoDB
  non passa) e sessione separata (`setsid`: toglie al comando il terminale di CONTROLLO di
  root, non i descrittori aperti; a quelli pensa la correzione descritta in fondo a questa
  voce). Il binario verificato passa sullo stdin: `/dev/stdin` come percorso
  non funziona, perché riaprirlo richiede il permesso di lettura sul file di root. Binario
  e `current` sostituiti con rename. Prima di agire root controlla che `/var/lib`, `/etc` e
  `/var/log` siano suoi e non scrivibili dall'utente `yggdrasil` (controllo sui permessi,
  fatto da root: la risposta di un processo dell'utente di servizio non sarebbe
  affidabile). Dopo, controlla in sola lettura che `current/yggdrasil` sia un file regolare
  eseguibile dentro `versions/`. I controlli preventivi sui symlink restano solo dove root
  agisce (`/var/lib/yggdrasil`, `/etc/yggdrasil`, `/etc/yggdrasil/asterisk`,
  `/var/log/yggdrasil`); dentro `/var/lib/yggdrasil` c'è solo una diagnosi dopo un
  fallimento.
- unit: `ReadWritePaths=/var/lib/yggdrasil /etc/yggdrasil/asterisk /var/log/yggdrasil`.
- test: proprietari nuovi; l'utente di servizio esegue la sequenza del self-update e non
  tocca ciò che è di root; nel mount namespace del servizio, con il suo utente, la
  scrittura in `versions/` riesce; prova di sicurezza con una directory di root bersaglio
  (`/opt/bersaglio`, 0700, con sentinella) e quattro casi di symlink piazzati dall'utente
  di servizio (`versions`, `versions/VERSIONE`, `asterisk`, `current` con `current.new`):
  dopo `install.sh` da root il bersaglio è intatto.

Test di installazione: da 142 a 179 verifiche, 92 s (192 in 94 s dopo la correzione sui
descrittori, vedi sotto). Prima il test (rosso sul primo
controllo dei proprietari), poi il codice: verde alla prima esecuzione completa. Mutazione
di controllo: con le stesse operazioni eseguite da root, senza `runuser`, la prova di
sicurezza fallisce al primo caso (il bersaglio cambia modo e riceve una directory).
`build-release.sh` rieseguito (la unit sta nel tarball); `bash -n` e shellcheck 0.9.0 puliti
sui file toccati. Nessun codice Rust cambiato: suite non rieseguita.

Limiti: `install.sh` non corregge voci non di `yggdrasil` dentro `/var/lib/yggdrasil` (le
nomina ed esce con 1); il controllo finale di `current` e il controllo dei genitori sono
provati a mano in un container, non dal test automatico; le ACL non sono considerate; il
self-update non è ancora scritto. Merge in `develop` non eseguito.

Correzione dopo la re-review di sicurezza (stesso giorno). Sintomo: il comando eseguito come
`yggdrasil` ereditava i descrittori 1 e 2 di root (terminale in lettura e scrittura, oppure
il file o la pipe di una redirezione) e ogni descrittore da 3 in su di chi aveva lanciato
`install.sh`. Causa: il wrapper ripuliva ambiente, directory corrente e terminale di
controllo, ma `setsid` non chiude i descrittori. Conseguenza: un servizio compromesso con lo
stesso utente poteva agganciare quel processo (ptrace, `pidfd_getfd`) e ottenere un
descrittore sul terminale o su un file di root. Modifica: stdout e stderr del comando vanno
su un file nella directory temporanea di root (0700), aperto da root e passato già aperto
(un file e non una pipe: un processo superstite la terrebbe aperta); root lo ristampa
lasciando passare solo ASCII stampabile, tabulazioni e a-capo, fino a 64 KiB; lo stdin è un
file indicato da chi chiama, in sola lettura; i descrittori da 3 in su vengono chiusi.
Test: sezione nuova con una sonda che legge `/proc/PID/fd` dello script eseguito come
`yggdrasil` mentre `install.sh` gira con l'output su un file di root e un descrittore 7 su
un altro file di root. Scoperta durante la scrittura della sonda: dash applica le
redirezioni di un comando nel processo dello script e tiene una copia dello stdout su un
descrittore da 10 in su, quindi la verifica guarda dove punta ogni descrittore, non solo il
numero; e uno SIGSTOP al figlio ferma anche `runuser`, che non riparte da solo (la sonda non
ferma nulla). Mutazioni di controllo: wrapper con descrittori ereditati, la verifica nuova
fallisce; operazioni da root senza `runuser`, la prova di sicurezza fallisce anche partendo
dal caso `versions/VERSIONE` e dal caso `asterisk` (prima c'era il rosso del solo caso
`versions`). Il caso `current`/`current.new` prova le opzioni `-n`/`-T`, non il modello dei
privilegi. Limite dichiarato: la prova di sicurezza è statica, senza sostituzioni
concorrenti né hardlink. Test di installazione: 192 verifiche, 94 s.

## 2026-10-05 — Packaging, pezzo 3: CI e release

Spec `docs/superpowers/specs/2026-10-05-ci-release-design.md`, piano
`docs/superpowers/plans/2026-10-05-ci-release.md`; branch `feat/ci-release` da `bb913ed`,
subagent-driven-development, quattro task. Guida operativa: `packaging/README.md`, sezione
"Rilascio".

Decisioni dell'utente: il repository GitHub non esiste ancora (owner e nome si ricavano a
runtime nel workflow); zipsign resta l'unica prova di autenticità verificata dal codice e
l'attestazione di provenienza è un'aggiunta informativa; una sola chiave di release, privata
come secret di un environment protetto e pubblica committata nel repository. Nessun remote,
nessun push, nessun tag, nessuna chiave di produzione: sono azioni dell'utente.

Componenti, per commit:
- `c183a03` (Task 1): `yggdrasil-sign public-key`, con 4 test contro `public_key_base64`.
  Rosso (E0432, la funzione non esisteva), verde, mutazione (funzione che ritorna `AAAA`)
  fa fallire il test della corrispondenza con `gen-key`.
- `88ec713`, `53d695b`, `49c40fd` (Task 2 e fix round 1): `check-release-tag.sh`,
  `check-release-key.sh`, `render-install.sh`, `assemble-release.sh`,
  `YGGDRASIL_RELEASE_VERSION` in `build-release.sh`, modalità `explicit` e `rendered` di
  `install-test.sh`.
- `914ae7a` (Task 3): `ci.yml` e `release.yml`, tre job (`gate`, `build`, `publish`). La spec
  elencava sette passi come job: vale la struttura a tre job del piano, perché un solo job di
  build evita di caricare la chiave come artefatto e `publish` è l'unico con permessi di
  scrittura.
- Task 4: ADR-0001 (correzione datata: zipsign, attestazione informativa, gate con
  `--test-threads=1`, Debian 12 x86_64) e ADR-0004 (nota datata: dove stanno davvero le
  chiavi pubbliche), README, STATE, questa voce.

Azioni fissate per SHA, da `git ls-remote` sul repository di ciascuna azione, scegliendo il
tag `vN.x.y` più alto con `sort -V`: `actions/checkout` v7.0.1
(`3d3c42e5aac5ba805825da76410c181273ba90b1`), `actions/upload-artifact` v7.0.1
(`043fb46d1a93c77aae656e7c1c64a875d1fc6a0a`), `actions/download-artifact` v8.0.1
(`3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c`), `actions/attest-build-provenance` v4.2.2
(`4d101475d8b20a2381f78447822ac1eab6504dd8`), `softprops/action-gh-release` v3.0.3
(`efb35369e0ad2afab669f228072c1b0d510eae64`, il commit `^{}` del tag annotato). `actionlint`
1.7.12, immagine `rhysd/actionlint@sha256:b1934ee5f1c509618f2508e6eb47ee0d3520686341fec936f3b79331f9315667`:
uscita 0, nessun output.

Scoperte, tutte dalla review dei task:
- `check-release-tag.sh` confrontava `HEAD` con il nome breve `origin/master`, che git risolve
  prima fra i tag: un tag con quel nome sul commit sbagliato aggirava il controllo del ramo
  (riprodotto: lo script vecchio accettava `0.1.0`, uscita 0). Ora usa
  `refs/remotes/origin/master` e `refs/remotes/origin/develop`, e rifiuta valori che non
  iniziano con `refs/`. Leggeva anche la versione del crate dall'albero di lavoro: ora dal
  commit `HEAD`; un `git merge-base` fallito è un errore distinto da "non raggiungibile".
- La sonda dei descrittori del test di installazione (verifica 20, già a backlog come "sonda a
  campione unico") era non atomica: espandeva il glob di `/proc/PID/fd` e leggeva i link uno a
  uno, e poteva fotografare a cavallo della redirezione di dash. Falliva a caso, 2 esecuzioni
  su 5, e il workflow l'avrebbe eseguita a ogni release. Ora una fotografia è un solo `find`
  (elenco e link nello stesso processo) confermato da una seconda lettura; asserzioni
  invariate; 10 esecuzioni su 10 verdi (5 `explicit` da 192 verifiche, 5 `rendered` da 201).
  Resta una finestra teorica dichiarata: due letture identiche in uno stato transitorio
  (fallisce chiuso).
- La validazione dei valori dipendeva dalla lingua: con `it_IT.UTF-8` un intervallo come
  `[A-Za-z]` accettava `é`. Gli script fissano `LC_ALL=C`; provato con `é` in ciascun
  parametro.
- `assemble-release.sh` non verificava nulla della release assemblata: ora controlla le firme
  dei due tarball con lo strumento e la chiave pubblica che pubblica, e il `VERSION` del
  tarball contro il tag.
- Il filtro di tag del workflow (`-canary.*`) è più largo della regola dello script: non è
  un conflitto, il workflow fallisce nel controllo del tag prima di costruire.
- Il passo di rimozione della chiave ha `if: always()`; vale per runner effimeri di GitHub,
  non è garantito su un runner self-hosted in caso di timeout.

Verifiche con numeri reali: suite completa `cargo test --workspace --no-fail-fast --
--test-threads=1`, uscita 0, 354 test passati, 0 falliti (somma dei `N passed` di 88 righe
`test result`; prima 350); clippy `-D warnings` e `cargo fmt --all --check` uscita 0; nel
diff dei `src/` contro `bb913ed` nessuna riga `unwrap`/`expect`/`panic!` aggiunta. Script:
`bash -n` e shellcheck 0.11.0 puliti; drivers di tag, chiave, render, assemble e build con
valori ostili. Simulazione locale del job `build` con il tag fittizio `0.1.0-canary.1`: chiave,
build e smoke test di Asterisk (ARI 200/401), build di `yggdrasil`, test di installazione
`rendered` (201 verifiche), assemblaggio, `sha256sum -c` su 6 file; poi pulizia e build di
default. Nessun container rimasto oltre ai tre preesistenti.

Non provato: i workflow non sono mai stati eseguiti su GitHub (permessi, environment, secret,
runner, container `--privileged` con systemd, tempi, spazio, attestazione, pubblicazione); se
`refs/remotes/origin/master` e `origin/develop` esistano dopo `actions/checkout` con
`fetch-depth: 0` su un push di tag (se mancano, il controllo fallisce in modo sicuro);
`git merge-base` su un clone reale; lo strumento di verifica eseguito su un runner;
l'attestazione; gli URL reali di GitHub nello script generato (la modalità `rendered` usa
`https://localhost:18443`). Limite: `check-release-tag.sh` e i workflow sono letti dal commit
taggato, quindi proteggono dagli errori e non da chi può modificarli nel commit che tagga; la
protezione della chiave è l'environment `release` con revisori obbligatori e regola di
deployment limitata ai tag. Merge in `develop` NON eseguito: solo dopo conferma dell'utente.

Review finale del branch e fix-wave (dopo `973d791`). Workflow: (W1) la chiave privata
restava in `RUNNER_TEMP` durante il test di installazione, che avvia un container
privilegiato con rete e non la usa: il passo di rimozione sta ora subito dopo la build di
`yggdrasil`, ultimo uso (nessuno fra `install-test.sh`, `assemble-release.sh`,
`render-install.sh` e `test/in-container-test.sh` nomina `YGGDRASIL_SIGNING_KEY` o il file
`.priv`); (W2) `install.sh`, radice di fiducia eseguita come root, e `SHA256SUMS` entrano nei
soggetti dell'attestazione; (W3) nuovo job `preflight`, senza environment e in parallelo al
gate, con elenco dei ref remoti a log, controllo del tag e del file pubblico, così gli
errori emergono prima dell'approvazione del revisore (`build` ripete il controllo del tag);
(W4) il commento di testa dichiara il presupposto di runner effimeri di GitHub. Documenti:
(D1) la procedura di primo rilascio diceva `master`, che è 239 commit dietro `develop` e non
ha workflow né script: ora il file pubblico si committa su `develop` e `develop` si porta in
`master` prima del tag stabile; il resto (D2-D10) chiarisce il comando `gen-key`, la
scrittura del file pubblico con `public-key`, i limiti non provati, il percorso
dell'environment, l'autenticità di `install.sh`, il divieto di rieseguire una release
pubblicata e l'ordine di creazione dell'environment. Verifica: `actionlint` senza
segnalazioni; nessuna esecuzione su GitHub. Merge in `develop` NON eseguito.

## 2026-10-15 — Packaging, pezzo 4: installazione portabile (iniziato il 2026-10-06)

Spec `docs/superpowers/specs/2026-10-06-portable-install-design.md` (approvata dall'utente il
2026-10-06), piano `docs/superpowers/plans/2026-10-06-portable-install.md`, branch
`feat/portable-install`, base `aa2359e`, sei task con subagent-driven-development (lavoro
dal 2026-10-06 al 2026-10-15, con interruzioni per i limiti di sessione).

Decisioni dell'utente: `install.sh` non installa MongoDB (alta affidabilità: MongoDB su altre
macchine, amministrato a parte; la guida rimanda alla documentazione ufficiale); il
centralino si installa su qualsiasi distribuzione; tutte le librerie di Asterisk nel tarball;
binari autonomi (`yggdrasil` statico, glibc e loader nel tarball di Asterisk); OpenRC per
Alpine; matrice con le ultime tre versioni supportate di ogni distribuzione (LTS per Ubuntu).

Componenti e scoperte per task:
- Task 1 (`01f7be8`): binari statici musl; basta `musl-tools`; gli strumenti dello smoke test
  diventano statici, quindi lo smoke richiede `build-release.sh` già eseguito.
- Task 2 (`de234da`, fix `8f3b921`, `0222407`): prova di fattibilità superata (stesso tarball
  su Debian 12, Alpine 3.22 senza glibc, AlmaLinux 8 con glibc 2.28). Scoperte: con
  `--argv0 asterisk` il `core restart now` uccideva Asterisk; senza `--inhibit-cache` il
  loader prendeva librerie del sistema da `ld.so.cache`; libsrtp2 apre i plugin di NSS di
  Mozilla con `dlopen`; senza `DF_1_NODEFLIB` (anche su `libc.so.6`) `libnss_myhostname` del
  sistema restava mappata su Debian 12; `patchelf` invalida i `.chk` delle librerie firmate di
  NSS (escluse); gconv, prima escluso, è incluso con `GCONV_PATH` perché sulla famiglia Debian
  entravano moduli del sistema: costo misurato, l'`iconv` del sistema in un figlio di Asterisk
  fallisce su AlmaLinux 8 con la variabile ereditata. HTTPS di `CURL()` senza CA esplicita
  fallisce su AlmaLinux 8 (`/etc/ssl/certs/ca-certificates.crt` assente); su Alpine Asterisk
  resta nella localizzazione `C`. Tarball da 83 a 133 MB.
- Task 3 (`bbcd5d8`, fix `f8acd79`): `install.sh` senza gestori di pacchetti, requisiti tutti
  insieme, URI obbligatorio, OpenRC con `supervise-daemon`. Scoperte: `setsid` di BusyBox non
  ha `-w`; `realpath` di BusyBox non conosce `-e`; su OpenRC un `yggdrasil` ucciso lasciava
  Asterisk orfano (risolto con il lanciatore); `rc_cgroup_cleanup` non funziona in OpenRC
  0.62.6; `supervise-daemon` ha `no_new_privs`. Test con MongoDB in un container separato con
  autenticazione (`mongo:8`, 8.3.11) e password con caratteri speciali.
- Task 4 (`3a03460`..`57a6378`): matrice completa. Scoperte: su Arch `runuser` apre una
  sessione PAM (`system-login`); Ubuntu 26.04 usa `install` di uutils; su Fedora 44 e Arch
  `/usr/sbin` è `bin` (nota sul PATH corretta); archivi CA tutti symlink su rpm e Arch; su
  AlmaLinux 8, 9, 10 manca `/etc/ssl/certs/ca-certificates.crt`; l'immagine di Arch aspetta la
  rete 120 s; `LC_ALL` rifiutato in `yggdrasil.env` su OpenRC.
- Task 5 (`067151a`): release a sei file, `SHA256SUMS` a cinque voci, `release.yml` a sei job
  (`matrix-setup`, `install-test` per sistema senza secret, `publish` dopo tutti).
- Task 6: `docs/mongodb.md` (link ufficiali verificati il 2026-10-15), README di `packaging/`
  e `asterisk-build/`, ADR-0001, spec, stato.

Matrice finale (commit `57a6378`, 28 esecuzioni su 28 verdi; verifiche explicit/rendered,
secondi):

| Sistema | Init | explicit | rendered | s |
|---|---|---|---|---|
| debian-13 | systemd 257 | 350 | 359 | 73 / 58 |
| debian-12 | systemd 252 | 350 | 359 | 73 / 58 |
| ubuntu-26.04 | systemd 259 | 350 | 359 | 78 / 58 |
| ubuntu-24.04 | systemd 255 | 350 | 359 | 76 / 59 |
| ubuntu-22.04 | systemd 249 | 350 | 359 | 74 / 59 |
| fedora-44 | systemd 259 | 350 | 359 | 77 / 60 |
| fedora-43 | systemd 258 | 350 | 359 | 79 / 60 |
| almalinux-10 | systemd 257 | 350 | 359 | 81 / 61 |
| almalinux-9 | systemd 252 | 350 | 359 | 77 / 58 |
| almalinux-8 | systemd 239 | 350 | 359 | 96 / 63 |
| alpine-3.24 | OpenRC 0.63.2 | 340 | 349 | 73 / 67 |
| alpine-3.23 | OpenRC 0.63 | 340 | 349 | 74 / 67 |
| alpine-3.22 | OpenRC 0.62.6 | 340 | 349 | 71 / 64 |
| arch | systemd 262 | 351 | 360 | 192 / 181 |

Numeri: suite 354 test passati, 0 falliti (nessun `src/` cambiato); clippy e fmt puliti;
tarball di `yggdrasil` 9804569 byte, di Asterisk 133319292 byte (1347 file); smoke test di
Asterisk verde su cinque sistemi con 359 moduli identici.

Non provato: SELinux (Fedora, AlmaLinux); macchine vere invece di container; OpenRC fuori da
Alpine (mai provato); OpenRC senza cgroup v2 (solo lo stop, a mano); allocatore di musl sotto carico; TLS di Asterisk
senza CA esplicita fuori dai cinque sistemi dello smoke; FIPS; CET; MongoDB con TLS, replica
set, Atlas, versioni diverse da 8.3.11 e 5.0.6; workflow mai eseguiti su GitHub (quattordici
job di `install-test` compresi); aggiornamento da un'installazione del pezzo 3. Minori di
codice delle review dei task 4 e 5 rinviati alla fix-wave finale. Merge in `develop` NON
eseguito: solo dopo conferma dell'utente, nessun push.

## 2026-10-16 — UI web di Fase 0 (Leptos + rust-ui), chiusura della Fase 0

Spec `docs/superpowers/specs/2026-10-16-phase0-ui-design.md`, piano
`docs/superpowers/plans/2026-10-16-phase0-ui.md`; branch `feat/phase0-ui`, base `c0158e0`;
otto task con subagent-driven-development, ognuno con review (conformità e qualità).

- Task 1 (`96c3fc8`): crate `yggdrasil-ui` con Leptos 0.8.22 e rust-ui, tema
  `style/theme.css` invariato, Inter v4.1 vendorizzato; sito costruito in container
  (`packaging/ui/build-site.sh`, cargo-leptos 0.3.11, wasm-bindgen 0.2.129, wasm-opt 0.116.1,
  Tailwind v4.3.3 standalone). CSS minificato da lightningcss (`oklch(50.8% .118 165.612)`).
- Task 2 (`fb798f7`): asset incorporati nel binario (`rust-embed`, `build.rs` si ferma se il
  sito manca), `no-cache` + ETag; `build-release.sh` costruisce prima il sito; CI con il passo
  del sito e gate a 90 min.
- Task 3 (`9aef5a3`): stato del supervisore di Asterisk su `tokio::sync::watch`, `ping` di
  MongoDB.
- Task 4 (`098aa47`, fix `bd1f5f1`): modulo ACL `Stato` (seed v2), inventario di pagine e
  server function, guardia, 11 slug riservati, 503/404 temati, `/` → login, 405 sulle pagine.
- Task 5 (`69c7e5e`, fix `b709cb1`, `b6d2c64`): guscio, login e logout di tenant e
  piattaforma, 403/404; componenti copiati byte per byte dal registro Leptos di rust-ui;
  controllo d'origine contro il login CSRF; messaggi d'errore da allowlist.
- Task 6 (`594597a`, fix `d5670e2`): dashboard con Asterisk e MongoDB, `system_status` diviso
  in `tenant_system_status` e `platform_system_status`, polling che si ferma su 401/403.
- Task 7 (`1579f9b`, `0a7b5ac`, `05424a1`): wizard di setup in Leptos, server function sotto
  `/setup/api`, marcatore `SetupMode`, controllo d'origine anche sugli handler storici.
- Task 8 (`3c5bebf`): la dashboard servita dal binario installato arrivava interrotta in
  circa tre risposte su quattro (curl con codice 18; 224 su 300 in una prova ripetuta): panic
  "Dereferenced SendWrapper<T> variable from a thread different to the one it has been created
  with" in `on_cleanup` del polling (valore `StoredValue::new_local` letto dal thread che chiude
  la risposta in streaming, sul runtime multi-thread del binario). I test `#[tokio::test]`, a un
  thread, non lo vedevano. Correzione: il polling non fa nulla fuori da wasm32; test nuovo
  `tests/ui_dashboard_multi_thread.rs` (40 richieste concorrenti su runtime a 4 thread, rosso
  3 volte su 3 senza la correzione, verde 5 su 5 con). Osservato solo nei test: con un router
  nuovo per ogni richiesta, costruiti in parallelo, alcune risposte restano bloccate; mai con un
  router condiviso, come nel binario (a backlog). Il tarball di Asterisk in `asterisk-build/dist/`
  del repository principale era quello non autonomo del pezzo 3 (83 MB, `libxml2.so.2` mancante
  sul sistema): ricostruito con `asterisk-build/build.sh` (133346287 byte, 264 s).
- Task 8: sezione 16b del test di installazione (UI servita dal binario installato, asset,
  redirect senza cookie, login come dal browser, dashboard con "In esecuzione", 403 per un
  utente senza `Stato` creato in MongoDB, 403 senza cookie per un `Origin` estraneo);
  `packaging/README.md` ("UI web"), roadmap, spec (stato e scostamenti), questo stato.

Primo giro completo di `build-release.sh` con il sito (chiave di sviluppo, cache calde): 76 s,
`readelf` verde; dopo la correzione della dashboard 57 s, binario 38945608 byte (era 27,7 MB),
tarball 13821261 byte; sito: WASM 936502 byte, JS 25344, CSS 37872, font 740216.

Matrice ridotta con la UI (release con la correzione `3c5bebf`, Asterisk ricostruito, MongoDB
8.3.11), 23 verifiche nella sezione 16b, asserzioni delle altre sezioni invariate:

| Sistema | explicit | rendered | s |
|---|---|---|---|
| debian-12 | 378 | 387 | 79 / 69 |
| alpine-3.22 | 379 | 388 | 76 / 69 |

La prima esecuzione di debian-12 `explicit` è fallita nella sezione 20 ("la sonda ha osservato
il processo sh…": sonda vuota, `install.sh` uscito con 0) mentre sull'host compilavo e
eseguivo la suite di cargo in parallelo: la sonda, un ciclo di `pgrep`, non ha visto in tempo il
processo breve dell'utente `yggdrasil` (fallisce chiusa, finestra già dichiarata nel README).
Ripetuta a host scarico: verde. Log di entrambe in `logs/t8-matrix/` del piano.

Uscita di Fase 0 (kickoff §15): bootstrap con Asterisk scaricato, firmato e supervisionato,
UI temata servita dal binario, 403 senza permesso: provati dal test di installazione. La
chiamata end-to-end (registrazione SIP su Asterisk reale) non è verificata: passa alla Fase 1.

Non provato: idratazione ed esecuzione del WASM in un browser vero (nessun browser
automatico); CI e workflow su GitHub (tempi del gate stimati); matrice completa con la UI (solo
debian-12 e alpine-3.22); proxy inverso reale davanti alla UI. Minori delle review: quelli
marcati per la fix-wave restano per la fix-wave finale del branch; gli altri sono a backlog
per la Fase 11 (STATE, "PROSSIMA AZIONE CONCRETA"). Merge in `develop` NON eseguito: dopo la
review finale e la conferma dell'utente, nessun push.

Fix-wave finale e merge (2026-10-16): la review finale dell'intero branch (nessun Critical o
Important) ha smistato i minori fra fix-wave (16 voci, fra cui sessione di piattaforma valida
solo con amministratore esistente, migrazioni ACL a ogni tenant all'avvio, Host ammessi in
modalità setup contro il DNS rebinding, `crypto.getRandomValues` nel wizard, build del sito con
il repository in sola lettura) e backlog di Fase 11. La re-review ha trovato che senza header
`Host` (HTTP/2, `:authority`) la guardia del setup lasciava passare la richiesta: corretto con
il fallback sull'authority dell'URI (`06b0254`). Verifiche prima del merge: `build-release.sh`
verde, matrice ridotta 4/4 verde (debian-12 378/387, alpine-3.22 379/388), suite 488 passati,
fmt e clippy 0. L'utente ha confermato il merge e il rinvio alla Fase 1 della verifica
end-to-end di una chiamata: merge fast-forward locale in `develop` eseguito, HEAD `06b0254`,
nessun push; worktree e branch rimossi. Fase 0 chiusa; prossima la Fase 1.

## 2026-10-17 — Fase 1, pezzo 1: chiamate base end-to-end (merge NON eseguito)

Spec `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`, piano
`docs/superpowers/plans/2026-10-17-phase1-calls.md`; branch `feat/phase1-calls`, base `60c866e`;
sette task con subagent-driven-development, ognuno con review (ledger
`.superpowers/sdd/2026-10-17-phase1-calls/progress.md`).

- Task 1 (`27c1523`): rotte in uscita e in entrata, trunk `ip`, CallerID in uscita, migrazioni.
- Task 2 (`de28060`, fix `7429a9f`, `e42d934`, `522b4aa`): `pjsip.conf` e dialplan per rotte e
  trunk; host dei trunk validati (niente reti in `match`); trunk con registrazione
  riconosciuti via `line`, `identify` solo per host non condivisi; `s` come `any`, ramo finale
  che prende tutto.
- Task 3 (`116d4a7`): API REST delle rotte, campi nuovi di trunk e interni, 409 su host
  condiviso, moduli RBAC `Routes` e `ActiveCalls`.
- Task 4 (`8a051c2`, fix `9a53d62`): reload via ARI senza riavvio, timeout di 10 s, ripiego sul
  riavvio solo se il reload fallisce.
- Task 5-6 (`046f536`, `a03b629`, fix `e01f9db`): eventi ARI su WebSocket e chiamate attive per
  tenant e piattaforma; attribuzione dei canali su tutti i tenant registrati.
- Task 7: test di installazione con chiamate reali (sezione 16c) contro l'Asterisk installato,
  SIPp `sip-tester` 1:3.6.1-1+b2 in due container sulla rete del test, comandati attraverso
  `/relay`; documenti. Trovato con SIPp: con il `direct_media` di default Asterisk mandava una
  re-INVITE a ciascun lato di ogni chiamata collegata; ora `direct_media = no` su interni e
  trunk. Provato anche il riconoscimento via `line` di un trunk con registrazione (registrar
  SIPp). I moduli necessari erano già nel tarball di Asterisk: aggiunti a `REQUIRED_MODULES`
  senza ricostruire.

Matrice ridotta (86 verifiche nella sezione 16c in ogni esecuzione, tutte verdi):

| Sistema | explicit | rendered |
|---|---|---|
| debian-12 | 464 | 473 |
| alpine-3.22 | 465 | 474 |

Merge in `develop` NON eseguito: in attesa della review finale del branch e della conferma
dell'utente.

Review finale e fix-wave finale (2026-10-17, `5431912`..`22a9878`, più i documenti): C1
critico, il numero composto entrava nell'argomento di `Dial` e con `&` un interno faceva
squillare endpoint di altri tenant; ora `FILTER(0123456789*#+,...)` (anche sul CallerID di
ripiego e sul DID del `Log`), `func_strings` e `app_verbose` fra i moduli richiesti. I1 tenant
di un canale dall'endpoint (`rsplit_once('-')`) e non dal prefisso più lungo; I2 context
`tenant-{slug}-out_{n}` (con `-out-` lo slug `acme-out-1` prendeva il context della rotta 1 di
`acme`); I3 trunk `ip` solo con un IP letterale; I4 opzioni NAT sugli interni; `rtp_timeout`
120/600; validazione dei trunk prima del controllo degli host; `ChannelCallerId`; test HTTP
delle rotte in entrata, shutdown nella finestra di reload a 300 ms, 401 esatto. Nel test di
installazione: 404 esatto, conteggio degli INVITE provato positivo, negativi di frode via
trunk `ip` (numero esterno e interno senza DID: 404 dal ramo finale, nessun INVITE) e di C1
(provato con Asterisk reale: il provider riceve `sip:391100@`, beta-100 nessun INVITE). Con
`rewrite_contact` il REGISTER di SIPp parte dalla porta del Contact. Suite 583 passati, 0
falliti.

| Sistema | explicit | rendered |
|---|---|---|
| debian-12 | 482 | 491 |
| alpine-3.22 | 484 | 493 |

(104 verifiche nella sezione 16c in ogni esecuzione.) Merge NON eseguito: in attesa della
conferma dell'utente.

Merge (2026-10-18): l'utente ha confermato il merge del pezzo 1 della Fase 1: fast-forward
locale di `feat/phase1-calls` in `develop`, HEAD `8284150`, nessun push; worktree e branch
rimossi. Verifiche del controllore prima del merge: suite 583 passati 0 falliti, fmt e clippy
verdi. Decisione dell'utente sui trunk `ip`: creati o approvati solo dalla piattaforma, nel
pezzo 2 della Fase 1.

## 2026-10-24 — Fase 1, pezzo 2: pagine di gestione e trunk IP dalla piattaforma (merge NON eseguito)

Spec `docs/superpowers/specs/2026-10-18-phase1-ui-pages-design.md`, piano
`docs/superpowers/plans/2026-10-18-phase1-ui-pages.md`; branch `feat/phase1-ui-pages`, base
`5977e7b`; otto task con subagent-driven-development, ognuno con review (ledger
`.superpowers/sdd/2026-10-18-phase1-ui-pages/progress.md`). Spec e piano senza revisione per
scelta dell'utente ("nel modo più completo ed esaustivo possibile, user friendly").

- Task 1 (`20ce238`, fix `25cbc33`): strato di servizio condiviso fra API REST e server
  function, rigenerazione della password SIP, riordino delle rotte in uscita (priorità
  temporanea `max+1` con ripristino).
- Task 2 (`31ab306`, fix `c5aec14`): trunk `ip` in attesa, approvati, rifiutati; solo gli
  approvati generati; host occupato solo dai trunk vivi; conflitto d'approvazione con i trunk
  che lo occupano (solo verso la piattaforma); modifica condizionata alla lettura; nuova
  richiesta d'approvazione; migrazione che approva i trunk `ip` esistenti.
- Task 3 (`b764f88`): stato di registrazione degli endpoint da ARI.
- Task 4 (`1ecfbc8`, fix `e29e757`): fondamenta della UI di gestione (componenti rust-ui,
  navigazione per permesso, elenco chiuso dei messaggi imposto in serializzazione, backend).
- Task 5 (`8776e1f`, fix `aded0f6`): pagine di interni e code.
- Task 6 (`885d3ab`, fix `43d7d86`): pagine di trunk e rotte (anteprima, prova di un numero,
  riordino).
- Task 7 (`29d5407`..`108f0df`): chiamate attive del tenant e della piattaforma, dashboard con
  i conteggi, pagina "Trunk IP" della piattaforma (approva, rifiuta, revoca con motivo).
- Task 8 (`5f3a5e3` e i documenti): nel test di installazione il trunk `prov` nasce in attesa;
  prima dell'approvazione niente `match` né endpoint, e il provider che chiama il DID senza
  credenziali riceve 401 o 403 (mutazione: con il trunk approvato prima, il test fallisce su
  quella prova); la piattaforma approva con `POST /api/platform_trunk_approve`; poi le chiamate
  del pezzo 1 passano come prima. Nuova sezione 16d: 15 pagine del tenant 200 con titolo e tema
  per l'amministratore e 403 per un utente con il solo modulo `Stato` (ruolo `solo-stato`
  creato in MongoDB), pagine di piattaforma, `extension_create` via `/api` (403 da un'altra
  origine e senza modulo, 200 con la stessa origine, riletto via REST e pagina).

Suite 724 passati, 0 falliti (log del controllore `logs/ctrl-t7-suite.log`; il Task 8 non
cambia codice Rust). Build di release verde; dimensioni: binario 72537744 byte (38945608 il
2026-10-16), tarball 22160285, WASM 3243408 (1143782 con `gzip -9`), JS 28257, CSS 56562
(ottimizzazione rinviata alla Fase 11). Matrice ridotta (sezione 16c 121 verifiche, 17 in più
del pezzo 1; sezione 16d 82), tutte verdi:

| Sistema | explicit | rendered |
|---|---|---|
| debian-12 | 581 | 590 |
| alpine-3.22 | 582 | 591 |

Minori ancora aperti dopo la fix-wave finale (dal ledger; quelli chiusi dalla fix-wave sono
nel paragrafo seguente): reload non verificato
su `delete_queue`, `update_trunk`, `delete_trunk`; `error!` fuorviante se la rotta è cancellata
in concorrenza durante il ripristino del riordino; nessun test che `move_outbound_route` usi la
temporanea `max+1`; PUT di un trunk cancellato in corsa → 409 `Modified` invece di 404;
`request_approval` rigenera inutilmente; approvazione non atomica rispetto a una creazione
concorrente con registrazione; M4 del Task 2 senza test di servizio dedicato; unit test di
`endpoint_identifier`; client ARI costruito due volte; nessun test lato server con ARI lento o
JSON malformato; test del timeout ARI da circa 2 s; `/` e `.` ammessi nei parametri dei
messaggi; `expect_context` e `aria-label` inglese nei componenti copiati; errore sulle code che
azzera anche i blocchi delle rotte nel dialogo; `queue_get` che fallisce intera se
`list_extensions` fallisce; nome di test `regex_like_th` e import fuori posto; IPv6 fra
parentesi nel campo "Server SIP"; sottotitolo aggiornato non provato nel browser; commento
impreciso "stato 409" e `LIST_CHANGED` senza test d'integrazione; ramo `None` di `test_number`
non più raggiungibile; test stretti mancanti del Task 7 (401 esatto, `TRUNK_MODIFIED` su
rifiuto e revoca, `tenant_dashboard_counts` di `beta`, durata "1:1"); costo O(N×T) di
`approval_conflicts` e `list_ip_trunks` ogni 5 s (backlog Fase 11); `fail(error,
Entity::Extension)` per la lettura degli slug in `ui_calls.rs`; tabella delle chiamate ricreata
ogni 2 s; dal Task 8: porta non verificata nella pagina prima dell'approvazione, assenza di
`href` nella dashboard di `solostato` senza controllo positivo, `reload_ok_since` al secondo,
stderr di `mongosh` scartato nel relay; la crescita del binario (da 38,9 a 72,5 MB) e del WASM,
da ridurre nella Fase 11 (profilo di release, `strip`, LTO, `wasm-opt`). Login e setup hanno
ancora la password in chiaro nel `Debug` generato da `#[server]` (non riguarda i trunk; fuori
dai rilievi).

Fix-wave finale (2026-10-24, base `182d5c9`; rilievi della review finale in
`.superpowers/sdd/2026-10-18-phase1-ui-pages/final-fix-findings.md`, report
`final-fix-report.md`): I1 negli elenchi di interni, code, trunk e rotte il numero o il nome
porta al dettaglio solo con `Lettura` sul modulo, e il membro di una coda all'interno solo con
`Extensions: Lettura`; F1 numero `new` riservato anche per interni e code (REST 400); F2
blocchi dell'eliminazione e messaggio `InUse` con i nomi solo a chi vede il modulo (`Routes`,
`Queues: Elenco`), agli altri il conteggio; F3 password del trunk oscurata in `Debug` in
`NewTrunk`, `TrunkChanges`, moduli REST e server function; F4 documentazione di rifiuto e
revoca non condizionati nel database (direzione sicura); F5 "102 (non esiste)"; documenti
(REST, scostamenti, numerazione del README). Rieseguiti shellcheck sugli script del branch e
le misure: WASM 3256692 (1148761 con `gzip -9`), font 740216. Suite 733 passati, 0
falliti (`logs/ffw-suite.log`); fmt e clippy puliti. Test di installazione non rieseguito: la
matrice ridotta del Task 8 vale per il codice di `182d5c9` (la fix-wave non tocca ciò che il
test esercita: interni e code di nome `new`, blocchi dell'eliminazione, collegamenti degli
elenchi per chi ha solo `Elenco`).

Merge in `develop` NON eseguito: in attesa della conferma dell'utente.

## 2026-10-29 — Fase 1, pezzo 2: merge in `develop`

Re-review mirata della fix-wave finale: tutti i rilievi chiusi, nessuna rottura nuova. Rimasti
aperti (Fase 11): la frase "queste rotte in entrata" nel dialogo d'eliminazione anche quando i
blocchi sono tutti nascosti (`pages/manage.rs`), e la password di login e setup in chiaro nel
`Debug` generato da `#[server]`. Merge fast-forward di `feat/phase1-ui-pages` in `develop`
eseguito (HEAD `4a53ea8`, albero identico a quello della suite da 733 passati; nessun push);
worktree e branch rimossi. Prossimo passo: pezzo 3 (TUI).

## 2026-10-29 — Fase 1, pezzo 3: TUI di amministrazione (merge NON eseguito)

Spec `docs/superpowers/specs/2026-10-29-phase1-tui-design.md`, piano
`docs/superpowers/plans/2026-10-29-phase1-tui.md`; branch `feat/phase1-tui`, base `bc54901`; sette
task con subagent-driven-development, ognuno con review (ledger
`.superpowers/sdd/2026-10-29-phase1-tui/progress.md`).

- Task 1 (`4ce54e0`, fix `751401b`): arresto e avvio di Asterisk su comando dell'operatore
  (`AsteriskState::StoppedByOperator`, "Fermato dall'operatore" nella dashboard web), log di
  Asterisk su file (`logger.conf` con percorso assoluto, `<directory di [logging] path>/asterisk.log`,
  rotazione per copia e svuotamento a 10 MiB in `asterisk.log.1`).
- Task 2 (`a91489f`): protocollo del canale (righe JSON, al massimo 1 MiB, versione nell'`Hello`)
  e lettura e inseguimento dei log.
- Task 3 (`8e50e1b`): canale locale nel servizio, socket Unix `0660` (`[tui] socket`,
  predefinito `/run/yggdrasil/tui.sock`), solo UID 0 o quello del servizio; riusa le funzioni
  `ui_*` della web con un contesto sintetico; un errore di bind non ferma il servizio.
- Task 4 (`8b1b5de`, fix `3d75d1e`): client, gestione del servizio (`systemctl`/`rc-service`),
  sottocomando `yggdrasil tui` con `--raw` e `--logs`.
- Task 5 (`8a1cebb`, fix `3739652`): interfaccia ratatui (guscio, login, stato, chiamate, log,
  trunk IP); il timeout di una chiamata non è più una disconnessione.
- Task 6 (`4e599cc`, `846a50f`, fix `d6263d5`): gestione di interni, code, trunk e rotte, con i
  testi condivisi con la web.
- Task 7 (`064806c` e il commit dei test e dei documenti): `RuntimeDirectory=yggdrasil`
  (`0750`) nella unit, `checkpath` in `start_pre` di OpenRC; sezione 16e del test di
  installazione (socket e directory, login di piattaforma e stato, arresto e avvio di Asterisk
  dalla TUI, login di tenant e creazione di un interno riletto dalla REST, `nobody` respinto
  con codice 3, `asterisk.log` non vuoto, password di login assente dai log); in 17 socket
  ricreato dopo il riavvio; in 18 a servizio fermo socket assente, `--raw` con codice 2,
  `--logs yggdrasil` che stampa righe. Correzione trovata dal test: un utente che non può
  leggere `config.toml` riceveva "Errore di configurazione" con codice 1; ora codice 3 e
  l'invito a usare `sudo` (`064806c`, test unitari rossi prima). Giro di correzioni dalla
  review: ogni invito a `sudo` della TUI ripete il comando lanciato (`argv[0]` e argomenti,
  quotati per la shell), perché il binario installato non è nel `PATH`; test di installazione
  rieseguito su debian-12 explicit (615, verde) con i grep sul testo esatto.

Suite 902 passati, 0 falliti dopo il giro di correzioni del Task 7 (`logs/t7-fix1-suite.log`; 892 prima); fmt, clippy e shellcheck 0.11.0 puliti.
Build di release verde; dimensioni: binario 76081352 byte (72537744 dopo il pezzo 2), tarball
23397402, WASM 3259018. Matrice ridotta (sezione 16e con 27 verifiche, più 2 in 17 e 5 in 18):

| Sistema | explicit | rendered |
|---|---|---|
| debian-12 | 615 | 624 |
| alpine-3.22 | 616 | 625 |

Tutte verdi al primo tentativo, una esecuzione alla volta (log `logs/t7-<sistema>-<modalità>.log`).

La rotazione di `asterisk.log` non è nel test di installazione (Ruling 11: coperta dai test
unitari del supervisore). L'interfaccia a schermo è provata solo con il backend di prova di
`ratatui`.

Minori ancora aperti (dal ledger, backlog della Fase 11): copia e svuotamento del log di
Asterisk che perde le righe scritte fra le due operazioni e copia di 10 MiB nel ramo
dell'health check; test del permesso di reload pendente basato su una corsa; `logtail` con
riga incompleta all'apertura, taglio a 4096 byte a metà carattere, troncamento e ricrescita
fra due letture non rilevabili; `protocol.rs` grande; canale senza timeout di scrittura, di
`Hello` e di inattività (16 posti occupabili da client privilegiati), sessioni lasciate in
MongoDB su chiusura brusca (scadono in 24 h), `[tui] socket` relativo accettato, rifiuti
silenziosi di `SubscribeLog` e `Logout`, sessione dei log ricontrollata ogni 5 s, finestra di
permessi fra bind e chmod (innocua: conta l'UID del processo); `call_id`/`reply_id` duplicati
nel client, timeout del login e `Bye` senza test; login ritentato dopo un timeout che può
prendere la risposta tardiva del primo tentativo; comando andato in timeout ma eseguito non
segnalato; SIGTERM e SIGHUP che non ripristinano il terminale; tasti di sezione attivi con il
focus sul menu; colonna Tenant assente nelle chiamate di piattaforma; riquadro delle credenziali
fisso 72×18; dopo una creazione la TUI resta sull'elenco (la web apre il dettaglio);
destinazione in entrata in una sola select; `wrapped_rows` che ignora gli spazi iniziali o
doppi; nessun test del modulo con introduzione; membro con nome vuoto mostrato come "N · ".
Dal Task 7, chiuso nel giro di correzioni: il suggerimento `sudo` ripete il comando lanciato
(il binario non è nel `PATH`).

Review finale whole-branch (`bc54901..38790ac`) e fix-wave unica (`175ed31`, `c1318e9`,
`dfce358`, `3597118`, `43f3d8c`): Ctrl+L dal login apre i log dal disco (decisione 7 con il
servizio acceso e MongoDB irraggiungibile); risposta oltre 1 MiB sostituita da "servizio non
disponibile" invece della chiusura; peer rifiutato dalle credenziali (per esempio un membro del
gruppo `yggdrasil`) che riceve `Bye` "Serve root o l'utente yggdrasil" e vede il permesso
negato (`--raw` codice 3, provato nel test di installazione); login senza risposta entro 10 s
che chiude e riapre la connessione (chiude il minore "login ritentato dopo un timeout"); nome e
classificazione delle `Op` con `match` esaustivi senza serializzare gli argomenti. Test nuovi
rossi prima. Suite 912 passati, 0 falliti (`logs/ff-suite.log`); fmt, clippy, shellcheck
puliti. Binario 76051896 byte, tarball 23376078, WASM 3259018. Matrice ridotta, sezione 16e con
29 verifiche: debian-12 617 / 626, alpine-3.22 618 / 627 (explicit / rendered), tutte verdi.

Merge in `develop` NON eseguito.

## 2026-10-30 — Fase 1, pezzo 3: merge in `develop`

Merge fast-forward di `feat/phase1-tui` in `develop` eseguito (HEAD `aeac8db`, nessun push), per la
regola dell'utente (a fine branch merge sempre locale su `develop`). Albero identico a quello
verificato dalla fix-wave finale (suite 912 passati, matrice ridotta verde). Worktree
`.claude/worktrees/phase1-tui` e branch rimossi. Prossimo passo: Fase 1, pezzo 4 (CDR).

## 2026-10-30 — Fase 1, pezzo 4: registro chiamate (merge NON eseguito)

Spec `docs/superpowers/specs/2026-10-30-phase1-cdr-design.md`, piano
`docs/superpowers/plans/2026-10-30-phase1-cdr.md`; branch `feat/phase1-cdr`, base `19580ee`; dieci
task con subagent-driven-development, ognuno con review (ledger
`.superpowers/sdd/2026-10-30-phase1-cdr/progress.md`).

- Task 1 (`19580ee..cf1fc19`): normalizzazione dei numeri (crate `phonenumber`), Paese dal
  prefisso, censura (`+39 333 ••• •567`; meno di 7 cifre nazionali: solo le ultime 2, anche con
  il prefisso).
- Task 2 (`..a287208`): record e passaggi in `yggdrasil-telephony::cdr`, collezione `cdr` con
  indice TTL sulla fine (mesi da 30 giorni, `collMod`), impostazioni del tenant (conservazione,
  censura del nome, Paese predefinito), migrazione.
- Task 3 (`..4305e36`): eventi ARI delle chiamate (`CallEvent`), `channelvars =
  CHANNEL(linkedid)` in `ari.conf`, marcatori `UserEvent(YggStep,…)` nel dialplan (rotte e coda).
- Task 4 (`..943dcaf`): collettore puro (gruppo per `linkedid`, ripiego per `Dial`, trasferimenti
  ciechi e con consultazione in un solo record, eventi fuori ordine e tardivi, chiamate
  incomplete e interrotte).
- Task 5 (`..b5524c2`): scrittore asincrono fuori dal percorso della chiamata (canale da 1024,
  svuotamento entro 5 s allo spegnimento), tenant e interni risolti a fine chiamata.
- Task 6 (`..1cacd13`): preferenza della vista del percorso sull'utente.
- Task 7 (`..8721231`): strato di servizio con la censura, server function `cdr_search`,
  `cdr_set_view`, `tenant_settings_get`/`update`, permessi (`Cdr`, `PersonalData`).
- Task 8 (`..0d1196f`): pagine web "Registro chiamate" e "Impostazioni".
- Task 9 (`..c26795c`): sezioni "CDR" e "Impostazioni" della TUI.
- Task 10 (i commit `fix:`, `test:` e `docs:` di oggi): sezione 16f del test di installazione e
  i documenti. È la prima esecuzione del registro contro un Asterisk 22.11 reale; il collettore
  era stato costruito su eventi scritti a mano. Scoperte e correzioni (test rossi prima):
  - `channelvars = CHANNEL(linkedid)` funziona: tutti i canali di tutti gli eventi osservati
    hanno il `linkedid`; il ripiego per `Dial` non è mai servito.
  - Il CANCEL di un chiamante PJSIP mentre squilla chiude con la causa 127 ("Interworking,
    unspecified") e `Dial` finale `CANCEL`: il collettore la classificava "Fallita". Ora un
    ultimo squillo `CANCEL` è "Non risposta" (fixture `internal_no_answer.jsonl` corretta con la
    forma reale).
  - Dialplan: l'exten `h` del context `from-trunk-…` (solo `NoOp()`) faceva eseguire ad Asterisk
    la priorità 2 del ramo finale, `Hangup(1)`: ogni chiamata in entrata finiva con la causa 1
    "Unallocated" al posto di quella vera. Ora `h` è `Hangup()` (lascia la causa).
  - Chiamata in entrata sulla Request-URI senza numero (trunk con registrazione): exten `s` e DID
    vuoto; il chiamato mostrava "s" come numero, ora è vuoto (resta il nome della rotta).
  - app_queue: i `Dial` dei membri hanno il dialstring `PJSIP/acme-101` (gestito), a fine
    attesa del membro arrivano due `Dial` finali (`NOANSWER`, poi `CANCEL`, aggiunto alla
    fixture della coda) e un nuovo tentativo con un canale nuovo; con il chiamante che rinuncia
    non c'è `QUEUESTATUS`. `QUEUESTATUS` non osservato dal vivo (le code non hanno un tempo
    massimo): resta provato dai test unitari.
  - Trasferimento cieco via `REFER` realizzato con SIPp (`uas-refer.xml`): un solo record, passaggio
    `transfer` da 101 a 102. Forma reale: `BridgeBlindTransfer` sul canale di chi trasferisce
    (`is_external: true`), canale distrutto senza `ChannelHangupRequest` (fixture
    `blind_transfer.jsonl` allineata), poi `Dial` nuovo dal canale del chiamante. Asterisk non
    manda il BYE a chi trasferisce: lo manda lo scenario dopo la NOTIFY finale (RFC 5589).
  - Tre fixture registrate dal vivo (solo interni): `blind_transfer_asterisk22.jsonl`,
    `caller_cancel_asterisk22.jsonl`, `lost_in_queue_cancel_asterisk22.jsonl`, con i loro test.
  Scenari SIPp nuovi: `uas-refer.xml`, `call-reinvite.xml` (chiamante che accetta i re-INVITE),
  `call-cancel.xml`, `uas-ring.xml`. Ruolo `registro-completo` creato dal relay di
  `install-test.sh` con mongosh.

Suite 1027 passati, 0 falliti (`logs/t10-suite.log`); fmt, clippy e shellcheck 0.11.0 puliti.
Build di release verde: binario 85792864 byte, tarball 26147495, WASM 3482226. Matrice ridotta
(sezione 16f con 60 verifiche):

| Sistema | explicit | rendered |
|---|---|---|
| debian-12 | 677 | 686 |
| alpine-3.22 | 678 | 687 |

Tutte verdi, una esecuzione alla volta, sul codice dei due commit `fix:` (log
`logs/t10-<sistema>-<modalità>.log`). Prima, nove esecuzioni di prova su debian-12 explicit con
una cattura temporanea degli eventi ARI (non committata) per osservare le forme reali e mettere a
punto gli scenari SIPp.

Decisioni: le righe "Ruling" del ledger sono riportate nella spec, sezione "Scostamenti decisi in
esecuzione", con le scoperte del Task 10.

Minori ancora aperti (dal ledger, backlog della Fase 11): `00` iniziale trattato come
internazionale anche per i Paesi con prefisso nazionale 00; `phonenumber` con le feature
predefinite (circa 15 crate transitivi, valutare `default-features = false`);
`update_settings` che salva prima di `set_retention` (con un errore del TTL
impostazione e indice divergono fino al salvataggio successivo); `set_retention` non atomico
fra chiamate concorrenti; `Raw` di `call_events` che rifiuta l'intero messaggio se un campo
facoltativo ha un tipo inatteso; `as u32` nudo in `calls.rs` (sicuro, i < 3); nessun test
d'integrazione dell'ordine `Connected`/`Disconnected` nella sessione; `BridgeAttendedTransfer`
tardivo filtrato solo sulla prima gamba; `Dial` finale tardivo perso se l'intera chiamata è già
chiusa (voluto dal filtro degli eventi tardivi); evento tardivo dopo lo svuotamento allo
spegnimento ignorato (innocuo); mascheramento difensivo di `from` mai attivo; ogni `InvalidValue` mappato su
`retention_months` (ramo irraggiungibile); `Entity::Settings` usata anche per `cdr_search`, Paesi
ordinati per byte ("Isole Åland" in fondo), conservazione non numerica letta come 0 e poi
rifiutata; interruttore della vista senza JavaScript che non salva, nessun test di
`aria-pressed`/`cdr_set_view`; `PgGiù` ripetuto che invia richieste doppie (scartate dal numero
di sequenza), riga sorgente oltre 100 caratteri in `settings.rs`, vista impostazioni della TUI
senza distinzione fra errore e dati vecchi; test del troncamento di un nome lungo in Da/A rimosso.
Processo: nei Task 2 e 3 RED non registrato.

Fix-wave della review finale (`d848cc1..b67ba69`), test rossi prima dove c'era comportamento da
cambiare:
- natura delle parti dagli interni veri del tenant (più code, DID e CallerID del tenant), non dalla
  direzione: un numero fuori dagli interni non è mai un interno né entra in `search_extensions`;
  canali dell'istantanea ARI in ordine di `creationtime` e context `tenant-{slug}-out_{n}` come
  uscita (fuga dei numeri sulle chiamate viste solo dall'istantanea);
- chiamato in uscita = numero mandato al trunk (primo squillo esterno, dopo `strip`/`prepend`);
- nome esterno con 7 o più cifre o con il numero nazionale censurato anche con la censura del nome
  spenta, per chi non vede i numeri; numeri mostrati dall'E.164 salvato;
- scrittore: un task per record (un panico perde solo quel record), `error!` e riavvio se lo
  scrittore finisce, tutto lo spegnimento dentro i 5 s;
- test di allineamento `as_storage_str`/serde; voce "Impostazioni" della TUI solo con
  `Cdr: Scrittura`; 16f con log non vuoto, `grep` in errore come fallimento e forme E.164.
Suite 1040 passati, 0 falliti; fmt, clippy e shellcheck puliti. Test di installazione explicit:
debian-12 681/681, alpine-3.22 682/682 (16f con 4 verifiche in più).

Re-review della fix-wave: tutto chiuso tranne due punti, parcheggiati per la Fase 11:
- l'invio di una chiamata conclusa allo scrittore nel ciclo vivo (`calls_tx.send` dentro il
  `select!`) è fuori dal timeout: con MongoDB bloccato e la coda di 1024 piena lo spegnimento
  aspetta il kill di systemd/OpenRC. Serve un guasto raro; nessun dato personale esposto;
- i passaggi diversi dal trasferimento tengono la stima `subject_external` del collettore (non
  forzati a esterni se numerici e non interni). Il collettore marca già esterni i numeri composti
  verso i trunk; gli squilli verso gli interni sono identificatori PJSIP.
Minori in più: al riavvio dello scrittore si perdono i record già in coda in quello finito (con
`error!`); lo stderr del panic hook predefinito potrebbe contenere un CallerID se un parser di
terzi andasse in panico.

Merge fast-forward di `feat/phase1-cdr` in `develop` eseguito il 2026-10-30 (HEAD `11c01ff`,
nessun push); worktree e branch rimossi. Fase 1 chiusa. Prossimo: script demo in Docker
(richiesta dell'utente), poi Fase 2.

## 2026-11-01 — Rifacimento della UI web con rust-ui (merge fast-forward in `develop`, HEAD `702def0`)

Spec `docs/superpowers/specs/2026-10-31-ui-rust-ui-design.md` (con la "Revisione del 2026-10-31"
dopo che l'utente ha visto la shell nuova), piano `docs/superpowers/plans/2026-10-31-ui-rust-ui.md`;
branch `feature/ui-rust-ui`, base `b9ea5b9` (merge-base con `develop` `91f0e7f`); undici task
(1-10 più 3b) con subagent-driven-development, ognuno con review (ledger
`.superpowers/sdd/2026-10-31-ui-rust-ui/progress.md`). Motivo: il 2026-10-30 l'utente ha bocciato
la UI della demo ("esteticamente fa schifo", "spreca tantissimo spazio", "non è chiaro come si
modificano i dati"); la libreria rust-ui era usata poco e male.

- Task 1 (`52e617d`): `packaging/ui/rust-ui-add.sh` (fa ciò che fa `ui add` dal registro Leptos
  funzionante, `--check`, `--offline`, `--declare`) e lock `crates/yggdrasil-ui/rust-ui.lock` con
  sha256; componenti reinstallati e aggiunti.
- Task 2 (`b7f7f26`): `run-demo.sh seed` (interni, coda, trunk, rotte, 12 chiamate nel registro)
  e `packaging/dev/ui-screenshots.mjs` (chromium headless via CDP, chiaro/scuro, 1440/390).
- Task 3 (`0c980ce`): shell dal blocco `sidenav07` (`SidenavWrapper`, sidebar a tutta altezza
  riducibile alle icone, gruppi Panoramica/Telefonia/Sistema, menu utente nel piede, breadcrumb,
  Sheet sotto `md`), contesto SSR condiviso nei test (`render::render_ssr`), `@custom-variant dark`.
- Task 3b (`d59b27f`): blocco intermittente dello streaming SSR nei test, causa un flag globale di
  `leptos_server` toccato a ogni costruzione della lista delle rotte; `ui::route_list()` la genera
  una volta per processo. Produzione non colpita.
- Task 4 (`9faa4bf`): login, setup ed errori dal blocco `login03`, `ThemeToggle` del registro.
- Task 5 (`82ce143..66dfde2`, due giri di correzioni): kit delle pagine (Data Grid, Empty, Field,
  SelectNative, Switch, Pagination, Skeleton, Sonner, Dropdown Menu); niente menu per riga, toast
  da un effetto nel browser senza script inline.
- Task 6 (`5693e0c`): dashboard con card e `Status`, chiamate attive, impostazioni, vista
  predefinita del percorso del tenant e scelta personale dal menu utente.
- Task 7 (`6688e75..96d4c58`): registro chiamate con Data Grid e linea del tempo verticale con
  diagramma di Gantt (bozza approvata dall'utente), la pagina aperta segue la vista scelta.
- Task 8 (`fda62ae..c31be44`): interni, code, trunk e trunk IP con Data Grid e pagine di modifica
  (breadcrumb, "Modifica <oggetto>", Salva e Annulla in alto).
- Task 9 (`69065a1`): rotte in uscita e in entrata, guardia `tests/no_raw_controls.rs`.
- Task 10 (`ac19a7e` e questo commit): verifica visiva, correzioni, misure, test di installazione.

Verifica visiva del Task 10: demo ricostruita con `run-demo.sh build`, `reset`, `start`, `seed`
(i dati alterati dalle prove sono tornati quelli d'esempio), `shots` (76 screenshot, uscita 0),
più uno script CDP per le pagine di modifica di ogni tipo, la riga espansa del registro in
entrambe le viste, il menu utente aperto nello Sheet a 390, il toast delle impostazioni, le
pagine 404 e il login di un tenant inesistente. Tutti guardati, chiaro e scuro, 1440 e 390;
nessuno scroll orizzontale della pagina a 390 (misurato su 22 pagine: `scrollWidth` 390),
nessun errore JavaScript. Correzioni (test rossi prima):
- marchio: `TreePine` a 16 px sembrava una campanella; provati `TreeDeciduous` (sembra una
  campanella anche a 20 px) e `Trees` (illeggibile): resta `TreePine` a 20 px (`size-5`), nella
  sidebar, nello Sheet e nelle pagine di login ed errore;
- menu utente: chiuso, il contenuto `fixed` del `DropdownMenu` (riferito allo Sheet, che ha un
  `translate`) allungava lo Sheet di ~240 px, e lo script del registro misurava il menu durante
  l'animazione `scale-95`, che copriva il trigger di 7 px; ora `data-[state=closed]:hidden`
  (classe passata al componente, nessuna modifica al registro): menu 6 px sopra il trigger, Sheet
  alto quanto la finestra. Il "~230 px sopra" del Task 6 era un effetto dello screenshot a pagina
  intera, non dell'uso;
- dashboard: dettagli di Asterisk con `DetailItem` del kit (ora con `data-name`) invece del `<dl>`
  a mano;
- guardia dei controlli grezzi: scansione ricorsiva di `src/pages/`.
Impostazioni: il toast c'era già (`SuccessNotice` del kit include `Toast` dal Task 5); verificato
nel browser ("Modifiche salvate.", "Vista predefinita salvata.").

Misure (build di release locale, `run-demo.sh build`; prima = `develop` al merge-base `91f0e7f`,
ricostruito in un worktree temporaneo):

| | prima | dopo |
|---|---|---|
| binario `yggdrasil` | 85519896 | 99961480 |
| tarball | 26010983 | 29602369 |
| WASM | 3482226 (1229382 con `gzip -9`) | 4343615 (1525187) |
| CSS | 58322 (10435) | 105095 (17372) |
| JS | 28257 | 28693 |

Il binario cresce di 14,4 MB (componenti, icone e asset di Sonner nel sito incorporato, codice SSR
delle pagine nuove), il WASM di 0,86 MB (+24%). Riduzione rinviata alla Fase 11 come le
precedenti.

Suite 1125 passati, 0 falliti, 7 ignorati (`cargo test --workspace --no-fail-fast` dopo
`build-site.sh`); clippy con `-D warnings` pulito; `rust-ui-add.sh --check --offline` ok. Test di
installazione explicit (`install-test.sh`, una esecuzione alla volta): debian-12 681/681,
alpine-3.22 682/682, compresa la verifica del primario `oklch(50.8% .118 165.612)` nel CSS. La
prima esecuzione era fallita su entrambi nella sezione 16d: cercava i titoli "Interno 100",
"Trunk prov", "Rotta in uscita nazionali", "Rotta in entrata reception" e "Interno 102", che dal
Task 8 sono "Modifica <oggetto>" per chi ha `Scrittura`; `in-container-test.sh` aggiornato.
(shellcheck dell'immagine attuale segnala due SC2337 già presenti prima, righe 98 e 1074.)

Decisioni: le righe "Ruling" del ledger e le scelte dei task sono nella spec, sezione
"Scostamenti decisi in esecuzione". In breve: componenti in più installabili da ogni task;
`pagination` da GitHub `rust-ui/ui@34c3013`; Sonner vendorizzato dal sito ufficiale, solo la
variante predefinita; niente menu azioni per riga (pulsante Modifica, eliminazione nella pagina di
modifica); TUI intoccata; tutta larghezza; Task 3b dedicato al blocco SSR; modifiche locali al
registro dichiarate nel lock (`select_native`, `use_pagination`, `use_virtual_scroll`, `sidenav`,
`theme_toggle`, `data_grid`, `pagination`).

Minori rinviati (dal ledger, backlog della Fase 11):
- `rust-ui-add.sh` sovrascrive `pagination` modificato senza `--force`.
- `add_mod` riscrive i `mod.rs` (`sort -u`, toglie righe vuote e commenti).
- `--check` e il test del lock non scoprono file in `components/` senza riga nel lock.
- nota di `use_pagination` nel lock da verificare per completezza.
- `run-demo.sh`: copia saltata in silenzio se `$work` manca; `tenant_demo` scritto a mano invece
  di `tenant_$tenant`.
- `ui-screenshots.mjs`: tetto di 8000 px senza avviso.
- versione di `hydration_context` fissata nel `Cargo.toml` di `yggdrasil-ui`, non dal workspace.
- `CurrentUser` e pulsanti del tema due volte nel DOM (sidebar e Sheet), test dipendenti
  dall'ordine.
- `NavItem` con il campo `icon`: la TUI non potrà costruirlo per letterale (oggi non lo fa).
- doc comment di `route_list()`: dire che ogni rendering passa da un router costruito con essa.
- `theme_toggle.rs` del registro: `// yggdrasil:` solo sull'import, appiattimento CSS non citato
  nella nota del lock.
- `AuthLayout` in `pages/login.rs` importato da setup ed errori (meglio un modulo neutro).
- `components/hooks/use_theme_mode.rs` senza chiamanti (codice morto del registro).
- `show_toast`: `click.forget()` e timer non annullati allo smontaggio (limitati a 15 s); test
  `toast_does_not_build_code_at_runtime` testuale.
- `tenant_settings_update` e `set_default_path_view` leggi-poi-scrivi non atomici.
- registro chiamate: helper di test dipendenti dall'ordine degli attributi; nessun render di pagina
  con una chiamata di giorni; righe non espandibili senza JavaScript; conversazione unica nei
  trasferimenti; elenco a 390 che scorre in orizzontale dentro la griglia.
- trunk IP della piattaforma: `AlertDialog` per riga, ~3-6 KB di script per riga.
- `RadioGroup`, membri e strategie delle code, `Switch` e selettori delle rotte richiedono
  JavaScript.
- guardia: eccezione riconosciuta con `contains` sulla riga.

### Rifacimento UI con rust-ui: correzioni della review finale

Quattro correzioni in un giro, ciascuna con il test scritto prima (RED registrato nel report del
branch):

1. Migrazione `yggdrasil-auth-users` v2: prima di questo branch `create_user` scriveva sempre
   `cdr_path_view: "timeline"` (default obbligatorio), quindi ogni utente esistente risultava aver
   "scelto" la linea del tempo e il default del tenant non valeva per nessuno. Il passo toglie il
   campo dove vale `"timeline"` (`"table"` resta, è certamente una scelta); idempotente. Gli
   `USER_MIGRATIONS` entrano in `TENANT_MIGRATIONS`, quindi girano all'avvio su ogni tenant
   (`migrate_tenants`) e nel provisioning. `create_user` scrive già `None`.
2. Dopo il salvataggio del default del tenant (Impostazioni) il menu utente rilegge le sue
   impostazioni (`PathViewMenuState::refresh`): etichetta "Predefinita del tenant" e vista
   effettiva si aggiornano senza ricaricare. La pagina Impostazioni continua a chiamare
   `cdr_view_settings` per conto suo (il contesto del menu nasce dentro `TenantShell`, dopo il
   corpo della pagina).
3. Clic rapidi sul menu della vista: `SaveGate` spedisce un salvataggio alla volta e tiene in coda
   solo l'ultima scelta (le risposte non possono più arrivare in ordine inverso); l'invariante "il
   primo giro non salva" è invariata.
4. `app_components/lazy_load_sonner.js` e `app_components/sonner.js` entrano nei file verificati
   da `build_site_check.rs` e `build-site.sh`; `packaging/README.md` cita `/app_components/`.

Rinviati alla Fase 11 (minori della review): lettura-poi-scrittura non atomica in
`set_default_path_view`; sonner fuori dal lock del registro.

## 2026-11-09 — Fase 2, pezzo 1: interni avanzati (merge NON eseguito)

Spec `docs/superpowers/specs/2026-11-01-phase2-extensions-design.md` (con "Scostamenti decisi in
esecuzione"), piano `docs/superpowers/plans/2026-11-01-phase2-extensions.md`; branch
`feat/phase2-extensions`, base `eb82392`; sette task con subagent-driven-development, ognuno con
review (ledger `.superpowers/sdd/2026-11-01-phase2-extensions/progress.md`).

- Task 1 (`6438ab9`): dominio — classi di servizio (`classes_of_service`), campi nuovi
  dell'interno (`class_of_service`, `max_devices`, `mobile`, `hot_desk`, `pin_hash`, `occupant`),
  hash del PIN `SHA1("{slug}:{numero}:{pin}")`, regole di validazione.
- Task 2 (`039c80b..cb98da0`): dialplan — context `cos_`, `as_`, `desk_`, `mob_`, `sys_internal`,
  `sys_hotdesk`, `sys_pin`; `*11`/`*12` guidati da toni; blocco dopo 5 PIN sbagliati per
  postazione e per interno; PIN e postazioni solo per numeri di sole cifre.
- Task 3 (`de323f0..c62c109`): servizi, REST, AstDB e specchio delle postazioni. Strada
  cambiata due volte su decisione dell'utente (2026-11-08): ARI `/asterisk/variable` non scrive
  `DB()` senza `live_dangerously` e non lo legge; AMI scartato perché le azioni sul database
  richiedono la classe `system`, che concede anche `GetConfig` (password in `pjsip.conf` e
  `ari.conf`), `Hangup`, `ModuleLoad`, `Reload`. Scelta finale: canali `Local` creati via ARI
  verso il context generato `ygg-astdb` (chiavi forzate sotto `ygg/`, filtrate, esito con
  `UserEvent` correlato), `manager.conf` con `enabled = no`. Orfani cancellati con isteresi
  (stesso valore visto due volte a ≥ 60 s, poi `delif`); `tree` rifiuta elenchi troncati
  (`reason: size`).
- Task 4 (`3ac60be..7cfd0a1`): registro chiamate — passaggio `hotdesk`, chiamante = occupante;
  squillo del cellulare come `ring` della stessa chiamata; ramo `moved` della postazione per le
  parti trasferite (escono con la classe dell'occupante e il proprio CallerID); `answered_by` =
  occupante se risponde la postazione occupata, interno proprietario se risponde il cellulare;
  fixture vere da Asterisk 22.11.
- Task 5 (`78cd4ac..8e69b26`): pannello web — pagine delle classi, sezione "Dispositivi e
  reperibilità", PIN, stato delle postazioni con "Fai entrare" e "Libera postazione".
- Task 6 (`aca87be..06f47f4`): TUI — classi, campi nuovi dell'interno, PIN, postazioni.
- Task 7: prova end-to-end (sezione 16g del test di installazione, SIPp con DTMF RFC 2833),
  demo, documenti. La prova ha trovato un difetto del Task 2, corretto in un commit `fix:` a
  parte su decisione del controllore:
  - `Dial(PJSIP/{slug}-{numero})` chiama **un solo** contatto dell'aor (verificato su
    Asterisk 22.11: due contatti, INVITE solo al primo). Per gli interni con `max_devices` > 1 il
    dialplan legge `PJSIP_AOR(…,contact)` e chiama `PJSIP/{slug}-{numero}/{uri}` per ciascuno
    (al massimo 5), anche nel `Dial` con postazione e cellulare; senza contatti ripiega su
    `PJSIP/{slug}-{numero}`. Non `PJSIP_DIAL_CONTACTS`: provato che un Contact
    `sip:1003&PJSIP/acme-101@…` aggiunge `PJSIP/acme-101` al `Dial`; l'URI passa da un `FILTER`
    senza `&`, `,`, `/`, parentesi, `$`, virgolette (il `;` scritto `\;`, altrimenti in
    `extensions.conf` è un commento). Rotte in entrata verso questi interni via il loro `exten`.
  - Registro chiamate: la destinazione `{slug}-{interno}/sip:…@…` era letta come numero esterno
    (`sip:1001`); ora è l'interno. Gli squilli allo stesso interno aperti insieme dallo stesso
    canale sono un solo passaggio `ring` (dal primo all'ultima chiusura, "risposto" se uno
    risponde); due squilli in sequenza restano due. Fixture vere
    `two_phones_*_asterisk22.jsonl`.
  - Code: un solo telefono per membro (limite documentato nella spec, in `packaging/README.md`
    e nell'aiuto "Telefoni" della UI e della TUI).
  - SIPp: `play_dtmf` manda `telephone-event` sul payload 96 (con 101 Asterisk ignorava le
    cifre); un secondo `play_dtmf` interrompe il primo; un BYE durante una `pause` fa fallire lo
    scenario (per questo `call-closed-by-pbx.xml` a parte per `*12` e per il rifiuto).

Esiti alla chiusura (dopo la correzione, release ricostruita): `cargo test --workspace` 1288
passati, 0 falliti, 8 ignorati; clippy e fmt puliti; test di installazione explicit verde su
debian-12 (741 verifiche) e alpine-3.22 (742), sezione 16g compresa. Demo ricostruita
(`run-demo.sh reset`, `start`, `seed`): classe `italia`, 101 con due telefoni e cellulare dopo
15 s, postazione 104, PIN 2468 di 102; 102 è entrato nella 104 con `*11` da SIPp.

Decisione dell'utente del 2026-11-08: con verbosità di Asterisk ≥ 3 `Read` scrive nel log il
PIN digitato; accettato e documentato in `packaging/README.md`.

Minori rinviati alla Fase 11 (backlog):
- `validate_routes` ammette duplicati nell'elenco delle rotte di una classe;
- una postazione accetta qualsiasi numero composto: un numero inesistente non riceve 404
  all'INVITE (il canale nasce e si chiude);
- `pattern_matches` copia il matching dei pattern di Asterisk (da tenere allineato);
- riallineamento delle postazioni: lettura a pagine di `tree` per tenant con più di circa 800
  chiavi (oggi si ferma con `reason: size` nel log);
- test mancanti del Task 1: risultato `Modified` e azzeramento di `occupant`;
- code con un solo telefono per membro anche con `max_devices` > 1;
- `occupant` validato come identificatore (non come numero di interno di sole cifre);
- il filtro dell'URI dei contatti toglie anche `%`, `~`, `!`, `*`, `'` e `/`: un Contact con
  caratteri codificati o con questi caratteri diventa un URI diverso e quel telefono non squilla.

Revisione finale del branch (correzioni prima del merge, commit `fix:` dopo i due del piano):
`settle_ring` restituisce sempre "non raggiungibile" nell'ultimo ramo (prima dipendeva
dall'ordine di una `HashMap`: un telefono occupato e uno non raggiungibile davano a caso
"occupato"); la postazione è occupata solo se anche `ygg/{slug}/at/{occupante}` la indica (stessa
regola del servizio); `remove_existing = yes` sull'aor di ogni interno (verificato su Asterisk
22.11 con `max_contacts = 2` e tre registrazioni: toglie solo il contatto più vecchio); il secondo
telefono della 16g registra il Contact con `;transport=udp;ob`, così il `\;` del filtro è provato
su Asterisk vero.

## 2026-11-16 — Fase 2, pezzo 2: instradamento (merge NON eseguito)

Spec `docs/superpowers/specs/2026-11-09-phase2-routing-design.md` (con "Scostamenti decisi in
esecuzione"), piano `docs/superpowers/plans/2026-11-09-phase2-routing.md`; branch
`feat/phase2-routing`, base `17798f2` (develop `8f8b1a9` più spec e piano); nove task con
subagent-driven-development, ognuno con review (ledger
`.superpowers/sdd/2026-11-09-phase2-routing/progress.md`).

- Task 1 (`024d5d8..78d17a5`): orari con regole ispirate alle RRULE (fasce semiaperte, giorni
  con ordinale, giorni del mese, mesi, intervalli, date, Pasqua, riferimenti ed esclusioni),
  festività italiane (4 ottobre dal 2026), fuso orario del tenant canonico; `jiff` con tzdb
  incorporato; cicli e profondità dei riferimenti rifiutati in scrittura.
- Task 2 (`f9a0c8c..5b1fdf6`): dominio delle regole delle rotte, gruppi di trunk (`ordered`,
  `cost`), listini, limite di canali; migrazione v5 (rotta in uscita esistente → «altrimenti» =
  `[trunk]`); riordino come permutazione esatta con scrittura condizionata.
- Task 3 (`ef73502..23e5d0f`): orari nel dialplan (`GotoIfTime` nativo con il fuso, fine fascia
  −1 minuto perché Asterisk include il minuto finale; resto espanso su 400 giorni), regole in
  entrata, rigenerazione notturna alle 03:00 fermata allo spegnimento, `warn` dell'orizzonte e
  dei fusi mancanti, nomi lunghi dei context accorciati con hash. Provato su Asterisk 22.11:
  senza tzdata `GotoIfTime` usa UTC senza dirlo.
- Task 4 (`c6a9c91..60c77f3`, più `0b92097` per un lint di rustc 1.100): regole in uscita,
  failover con `DIALSTATUS` (`CHANUNAVAIL`, `CONGESTION`) ma non con `HANGUPCAUSE` 1, 3, 28,
  ordine per costo precalcolato per prefisso, limite di canali con `GROUP` (entrata: `Busy()`).
- Task 5 (`8c0036c..de2845c`): REST di orari, regole, listini, limite e fuso; `PUT
  …/outbound-routes/{name}/fallback` aggiunto (il piano lo ometteva).
- Task 6 (`8e42054..29a41e9`): registro chiamate con i passaggi `schedule`, `trunk_try`,
  `trunk_full`, anche nella linea del tempo web.
- Task 7 (`56eb84e..096c2b0`): pannello web (orari con editor e anteprima, regole con
  trascinamento e pulsanti su/giù, listino e limite, fuso); `drag_and_drop` dal registro.
- Task 8 (`d93e419..876615c`): TUI (Maiusc+↑/↓, una scrittura alla volta fino alla rilettura).
- Task 9: prova end-to-end (sezione 16h del test di installazione), demo, documenti.

Task 9 nel dettaglio:
- Sezione 16h del test di installazione (SIPp): orario `finestra` di 3 ore costruito sull'ora
  corrente di Tokyo, regola `finestra → 102` sulla rotta `reception`; con il fuso del tenant
  `Asia/Tokyo` la chiamata dal DID va a 102, con `Pacific/Honolulu` ad «altrimenti» (100). In
  UTC l'istante è fuori dalla fascia: senza tzdata la prova fallisce. Limite di 1 canale su
  `prov`: la seconda chiamata in entrata riceve 486. Terzo container SIPp `alt` come secondo
  provider (due trunk dello stesso tenant non possono condividere l'host; due trunk `ip` sullo
  stesso host perderebbero anche la `identify`), approvato dalla piattaforma: failover da `alt`
  che risponde 503 a `prov`; per costo 721234 esce da `alt` (100 contro 500) e 729123 da `prov`
  (prefisso più lungo 729 a 50); con `prov` occupato la seconda chiamata in uscita esce da
  `alt`. Registro chiamate verificato su ogni chiamata (passaggi `schedule`, `trunk_full`,
  `trunk_try`, `outbound_trunk`), pulizia finale e PID di Asterisk invariato. Scenari nuovi
  `sipp/uas-congested.xml` e `sipp/call-noauth-busy.xml`.
- Difetti trovati dalla prova, corretti in due commit `fix:` a parte, ognuno con il test rosso
  prima:
  - `4244dd6`: tzdata fra i requisiti di `install.sh` (`/usr/share/zoneinfo/Europe/Rome`; senza,
    Asterisk valuta gli orari in UTC senza dirlo, provato nel Task 3). Prova negativa nella 3b
    (zoneinfo spostata: uscita 1, unica mancanza, sistema intatto); `tzdata` nelle quattro
    immagini di test. RED: `install.sh` di prima su Alpine senza tzdata non lo segnala.
  - `307348f`: cambiare la conservazione del registro usava `collMod`, che richiede `dbAdmin`:
    con l'utente di `docs/mongodb.md` (`readWriteAnyDatabase`) **ogni salvataggio delle
    impostazioni del tenant falliva con 500** (anche dalla Fase 1, pezzo 4: nessuna prova con
    MongoDB autenticato lo copriva), e dal pezzo 2 anche il cambio del fuso. Ora l'indice TTL si
    lascia com'è se la durata non cambia, altrimenti si cancella e si ricrea. Test nuovo con
    MongoDB autenticato e un utente `readWriteAnyDatabase` (RED: `Unauthorized` su `collMod`).
- Demo: seed con il trunk `provider_due`, festività italiane, orari `ufficio` (lun-ven 9-13 e
  14-18, festività escluse) e `pranzo`, `centralino` con due regole (ufficio → coda 800, pranzo
  → 102, altrimenti 103), `esterne` con «altrimenti» per costo sui due trunk e la regola `00`,
  listini su entrambi i trunk, limite di 4 canali su `provider_demo`; tre chiamate nuove nel
  registro d'esempio (regole orarie, failover, trunk pieno).

Esiti alla chiusura: test di installazione explicit verde su debian-12 (834 verifiche) e
alpine-3.22 (835), sezioni 3b (tzdata) e 16h comprese, dopo una prima esecuzione su debian-12
fallita sul cambio del fuso (il difetto di `collMod` sopra); release ricostruita prima della
seconda. `cargo test --workspace --no-fail-fast` 1439
passati, 0 falliti, 8 ignorati; clippy con `-D warnings` e fmt puliti; shellcheck pulito sui
file toccati. Demo ricostruita (`run-demo.sh build`, `reset`, `start`, `seed`
due volte: la seconda non crea nulla di nuovo), 132 screenshot (`shots/task9/shots/`), guardati
quelli delle pagine nuove; demo fermata.

Decisioni: le righe "Ruling" del ledger e le scelte dei task sono nella spec, sezione
"Scostamenti decisi in esecuzione".

Minori rinviati alla Fase 11 (backlog, dal ledger):
- `warn` di zoneinfo con il percorso fisso `/usr/share/zoneinfo`; `warn` dell'orizzonte
  all'avvio con il minimo fra i tenant (può avvisare prima del limite del singolo tenant).
- Limite di canali non atomico (+1 con chiamate quasi simultanee): da scrivere nel doc comment.
- Trunk UDP irraggiungibile → failover dopo circa 32 s (Timer B); `qualify` sui trunk.
- `Set(CALLERID(num)=…YGG_OUT_CID…)` ripetuto e `Dial` della Fase 1 duplicato rispetto a
  `chain` (helper); `Set(YGG_CID)` superfluo prima di `Congestion()`; `config_gen.rs` di circa
  3000 righe, il blocco dell'uscita va in un modulo suo; test del CANCEL nel failover poco
  significativo.
- `set_tariff`/`set_limit` non controllano prima l'esistenza del trunk (422 invece di 404);
  `set_timezone` e `settings_update` leggi-modifica-scrivi non atomici; un fuso salvato non
  valido blocca il salvataggio del modulo «Registro chiamate».
- Anteprima fino a circa 89 000 `schedule_matches` sul runtime async (`spawn_blocking`);
  `days=abc` → 400 di axum in inglese invece di 422 in italiano.
- Controllo degli utilizzatori dell'orario sia nel servizio sia nel dominio; cancellazione
  dell'orario non transazionale; riordino che confronta il BSON esatto (documenti scritti a mano
  → sempre 409); circa 150 righe di helper di test duplicate in `routing_rules.rs` e
  `schedules.rs`; tetto di 20 trunk dell'«altrimenti» senza test HTTP dedicato.
- Registro chiamate: una rotta a un trunk pieno mostra «Uscita dal trunk A» e poi «Trunk A
  pieno» (coerente con la Fase 1); `shared_sentence` di `cdr_path.rs` mette il grassetto sulla
  prima occorrenza dell'oggetto, sbagliato se il soggetto compare prima nel testo.
- Web: `SelectNative` con `id` `String`, modifica dichiarata al componente del registro (da
  seguire negli aggiornamenti); primo trunk in uscita modificabile in due posti (modulo della
  rotta e gruppo); `visible_schedules` forza `SortColumn::Name`.
- TUI: testi solo TUI (`AMOUNT_HINT`, `trunks_hint`, `schedule_hint`…); trunk del gruppo come
  testo separato da virgole (la web ha un selettore); barra dei tasti tagliata a 80 colonne nei
  dettagli di rotte e trunk; `ui/manage.rs` (circa 1270 righe) e `tests/render_manage.rs` (circa
  3650) da dividere; `to_rule` controlla i prefissi prima del gruppo (precedenza dei messaggi
  diversa dalla web); `stale` acceso se `Extra` riceve `ACCESS_DENIED`; doc comment doppio in
  `route_rules.rs`. La «possibile corsa di `Fetch::Extra` partito prima di `DetailSave`» del
  ledger è chiusa: non è raggiungibile (un solo worker con coda FIFO,
  `crates/yggdrasil-tui/src/ui/mod.rs:154`, sessione servita in serie; un riordino su dati
  vecchi è comunque rifiutato con 409 o 422).
- TTL del registro: cambiare la conservazione cancella e ricrea l'indice; due salvataggi
  simultanei possono dare un 500 transitorio, e un errore fra le due operazioni lascia l'indice
  assente fino al riallineamento all'avvio (aggiunto nella correzione finale).
- `check_failover` della 16h accetta sia «congestionato» sia «non disponibile» (l'esito
  registrato ora si stampa nel log anche quando la prova passa).
- Task 2: l'update del servizio delle rotte è leggi-poi-scrivi, vince l'ultima scrittura.
- Task 7: RED registrato solo su `routing_text`; Task 8: test di render scritti dopo il codice
  (prova a mutazione nel report).
- Aggiornamento bloccato senza tzdata (voluto, scritto in `packaging/README.md`).
- Warning «unused workspace dependency» di clippy dal manifest, preesistenti; `yggdrasil-acl
  --test assignment` instabile sotto carico (timeout all'avvio del container MongoDB, verde da
  solo).
- Hot desk (preesistente, `config_gen.rs`): i confronti `FILTER(…)!="{numero}"` e
  `"${YGG_OLD}"="${YGG_USER}"` sono numerici in Asterisk quando i due lati sono di sole cifre,
  quindi «0100» e «100» risultano uguali; da portare al confronto fra stringhe con la `x`.

Revisione finale del branch (correzioni prima del merge, commit `a036032`): all'avvio il servizio
riallinea su ogni tenant l'indice TTL del registro alla conservazione salvata (`warn` per tenant
in caso di errore, avvio mai bloccato); le condizioni sui prefissi delle regole in uscita
accettano un `+` in testa, come il costo; i prefissi si confrontano come stringhe (una `x`
davanti) nelle condizioni e nei salti per costo, perché `$[…]` di Asterisk confronta come
numeri due operandi di sole cifre e «+6» o «6» risultavano uguali a «06»; nota sulla non
atomicità nel doc comment di `below_limit`; la 16h stampa l'esito registrato del failover.

## 2026-11-22 — Fase 2, pezzo 3: applicazioni di chiamata (branch `feat/phase2-call-apps`, in attesa di merge)

Undici task con review: audio e conversione in Rust (symphonia, rubato), suoni di sistema nel
tarball di Asterisk, destinazioni e classe per le uscite esterne, code complete e follow-me nel
dominio, IVR e ring group nel dialplan, code, `*45`/`*46`/`*21`/`*77`, servizi e REST, registro
chiamate, web, TUI, prova end-to-end (sezione 16i del test di installazione).

Decisioni prese in esecuzione (dettaglio nella sezione «Scostamenti decisi in esecuzione» della
spec): R4 giri chiusi solo su archi automatici, R5 follow-me con le rotte dell'interno, R6 uscite
di coda mai `external`, R7 uscita chiusa se manca un'identità ammessa, R8 postazione nei ring
group, R9 letture del follow-me a Elenco, R10 semina di AstDB, R11 tasto 9 in `*77`, R12
importazione dalla TUI solo da `/srv/yggdrasil-import/<tenant>/`; suoni `pm-invalid-option` e
`followme/options` al posto di quelli degli extra sounds; i `.g722` li gestisce `format_pcm`.

Decisioni della revisione del Task 11: R13 «può registrare audio» nelle opzioni dell'interno
(REST, web, TUI, `Extensions: Scrittura`); R14 `send_connected_line = no` sui trunk con
`accepts_foreign_cli = false`; R15 demo dell'utente aggiornata senza reset.

Rinviati alla Fase 11, per task:

- Trasversali: timeout totale di 300 s dell'updater (`install.rs:10`) con il tarball di Asterisk
  da 200 MB (servono circa 5,3 Mbit/s), da sostituire con un timeout di inattività e un tetto alto;
  `collector.rs` oltre 4600 righe, da dividere estraendo i marcatori delle applicazioni; avviso
  MPL-2.0 di symphonia nel README, ma il tarball non porta ancora avvisi di terze parti (decisione
  sulle licenze prima del primo tag, `packaging/README.md`).
- Task 1: ramo del limite per pacchetto non testato; pacchetti danneggiati saltati; audio < 1 ms
  accettato; indice riconosciuto dal testo dell'errore; rollback con `hard_link` senza ripiego su
  copia; nessun test con frequenze dispari; clone inutile quando la frequenza coincide.
- Task 2: riproduzione g722 non provata nello smoke; nessun test sulla lingua conservata da
  `tenant_settings_update` (`ui_cdr.rs:870`); righe lunghe nel README di asterisk-build (223, 257).
- Task 3: `route.rs` circa 1450 righe (`destination.rs`); `update_ivr`/`update_ring_group` su un
  elemento inesistente danno Cycle/NotFound; nessun test del giro misto (opzione → B, B
  `no_input` → A).
- Task 4: test di `on_no_agents` nell'elenco dei campi invalidi ora invalido per `agent_ring_s`;
  controllare se `check_external_class`/`ExternalClassRequired` restano usati; riga lunga di
  commento in `validate_follow_me`; RED rifatto con stash.
- Task 5: `AppTargets::new` con troppi argomenti; l'interprete dei test copia `pattern_matches`;
  nessun test di un gruppo misto (un trunk con consenso, uno senza); `identity()` considera anche
  trunk non utilizzabili (rifiuta in più, mai in meno); interno con CallerID proprio su trunk senza
  consenso e senza ripiego rifiutato (statico, conservativo).
- Task 6: M1 silenzio per chi chiama durante il `Wait` del follow-me con telefoni spenti; M2
  `_*77X!` accetta non numerici e `FILTER` li toglie (`*771#2` diventa 12); M3 chiuso dal Task 7 (I2: operatori orfani tolti
  alla revoca); M4 interfaccia
  `Local` lunga con slug 32 e identificatori 64, possibile limite di `AST_CHANNEL_NAME`; M5 `*45`
  e `*46` non controllano il troncamento di `QUEUE_MEMBER_LIST`; M6 `max_len` fuori intervallo
  diventa `maxlen = 1`, meglio ometterlo; M7 `service_codes` circa 218 righe, `config_gen_apps.rs`
  +1098. Inoltre: pausa AstDB resta 1 se un fisso viene tolto e rimesso; unpause da CLI annullato
  alla chiamata successiva; `ygg-queue read` non risincronizza il `Custom:` prima di leggere;
  postazione che cade con chiamata in attesa e senza `max_wait` lascia la chiamata in attesa;
  `queue show` dice Not in use con postazione occupata fuori coda.
- Task 7: chiavi `qpause` restano alla cancellazione di una coda; forget del follow-me fallito con
  Asterisk giù lascia la chiave a 1 e `sync_tenant` non pulisce le orfane; `extension` non valido
  nel logout dà 503; `answer` in timeout lascia il canale in Stasis; nessuna pulizia all'avvio dei
  `ygg-rec-*` lasciati da un crash; POST audio crea la voce e ricarica Asterisk prima di validare
  il file; upload in attesa del semaforo tengono fino a 20 MB ciascuno, senza limite di richieste;
  registrazione vuota senza nuovo tentativo; WARNING di `app_queue` su code non caricate; RED solo
  di compilazione; `a_dropped_caller_keeps_the_conversion_slot` dipende da una conversione oltre
  30 ms; `sound_recorder::save` chiama `replace_content` senza detached.
- Task 8: `trunk_try` di `ext_out` ignorati (CHANUNAVAIL poi BUSY dà Failed); ring group con sola
  uscita rifiutata finisce NoAnswer, contro il commento di `served_by_app`; `cdr_path.rs:219`
  `split_once` può evidenziare il punto sbagliato; `confirmed_external` non potato in
  `prune_channels`; tetto di 128 canali non assoluto per chi ha risposto o trasferito; riga spezzata
  male nel doc di `collector.rs`.
- Task 9: M1 `queue_app_options` riceve i nomi delle classi senza usarli; M2 uscita per tempo o coda
  piena attiva senza limite scartata in silenzio; M3 dopo «Togli il follow-me» badge e passi restano
  fino al ricaricamento; M4 `play()` rifiutata non rilevata; M5 istruzioni senza il tasto 9; M6
  cambio tipo membro conserva il vecchio numero; M7 utenti in sola lettura caricano `queue_app_get`
  senza vederlo; M9 `ui_call_apps.rs` 1216 righe; musica della coda: svuotando il primo audio si
  perdono gli extra; `InboundRouteDetailPage` nasconde l'avviso se la chiamata fallisce;
  `update_inbound_route_with_class` legge e scrive in due passi. M8 già corretto in `12c054d`.
- Task 10: M1 errori di `queue_exits` sempre su `on_timeout`; M2 limite delle uscite di coda solo in
  TUI, da spostare nella validazione condivisa; M3 timeout client a 180 s con caricamento poi
  riuscito; M4 errore di classe sulle regole senza il campo nei dati della rotta; M5 decodifica
  fallita delle uscite rifiutate nasconde l'avviso R7; M6 `queues.rs` 630 righe; M7 RED dei test di
  render solo di compilazione; ring group con membri identici risolti sul primo; `sound_import_name_ok`
  rifiuta anche `a..wav`; nessun test su file illeggibile nell'importazione; `m`/`x` del ring group
  senza test sulla rilettura; passi del follow-me e impostazioni della coda senza controllo di
  versione; cartella di importazione del tenant non creata in automatico.

Prova end-to-end (Task 11), su Asterisk 22.11 installato davvero: sezione 16i verde su debian-12
(systemd) e alpine-3.22 (OpenRC). DTMF vero sul lato trunk: `play_dtmf` di SIPp manda il payload
96, mentre Asterisk offre il 101; `sipp/uas-confirm.xml` usa il pcap `dtmf_2833_1` di SIPp, che ha
il 101. Correzione della demo: il seed chiedeva ancora il cellulare «dopo 15 s», rifiutato dal
Task 4.

Verificati solo in parte:

- Esiti dell'IVR (verifica 2): `hop_limit` è forzato con `YGG_HOPS=20` da un originate ARI e letto
  solo nel log; di `no_input` e `direct` il registro è controllato su IVR e su chi ha risposto, non
  sul testo del passaggio.
- Registrazione al limite (verifica 6): 598,8 s salvati, solo su debian-12 e fuori dalla suite. Il
  log non mostra che cosa l'ha chiusa; il `#` dello scenario partiva dopo circa 608 s, quindi non è
  stato lui, ed è coerente con `maxDurationSeconds = 598`, senza provarlo.
- Identità dopo la risposta: con `send_connected_line = no` caricato, nessun messaggio ricevuto dal
  trunk porta il numero di chi chiama; un aggiornamento dopo la risposta non è stato osservato,
  nemmeno prima di R14.

Note «per il Task 9» del Task 3: etichette di «in uso» localizzate (`in_use_label`) e conteggio di
chi non vede le rotte separato da IVR e ring group (`split_blockers`): risolte; destinazione non
gestita mostrata come tale e salvataggio bloccato: risolta. **Aperta:** chi non vede gli interni,
cancellando una classe usata solo come `external_class`, legge «usata da N interni» anche se a
usarla sono IVR, ring group o rotte (`ui_classes.rs`, `class_delete`).

Minori del Task 11 per la Fase 11:

- M1 `no_input` e `direct` senza asserzione sul testo del registro.
- M2 `wait_for` con `test` espanso una volta sola nella 16i.
- M3 controllo di `send_pai` non limitato alla sezione dell'endpoint: corretto in questo giro.
- M4 etichetta «`*77` solo per 110» imprecisa.
- M5 ricerca del PAI senza forma normalizzata: corretta in questo giro per il valore atteso.
- M6 `hop_limit` senza asserzione sul registro; `ca_log_lacks` può correre.
- M7 etichetta «un tenant nuovo» imprecisa.
- **M9, BLOCCA IL PRIMO TAG:** MPL-2.0 sezione 3.2(a): l'avviso è nel README, ma serve un
  `THIRD-PARTY-NOTICES` dentro il tarball e installato, perché lo veda chi riceve il binario.
- M10 `in-container-test.sh` circa 4300 righe: spostare la 16i in un file a parte.
- Osservazioni: dopo un salvataggio il pannello mostra insieme avviso in pagina e toast; un ring
  group con la sola uscita rifiutata registra il riaggancio come «chiamante».

## 2026-11-23 — Fase 2, pezzo 3: review finale, fix-wave e merge in `develop`

Review finale dell'intero branch: 8 rilievi importanti e 2 minori, tutti controllati sul codice e
corretti (`e169348`..`4e40f8b`), ciascuno con un test.

- Operatori che squillano o in attesa (`RINGING`, `HOLDINUSE`) risultano al telefono.
- Un header WAV falso non fa più riservare memoria oltre la dimensione del file.
- L'avviso di uscita rifiutata guarda solo la prima rotta generata che corrisponde.
- Le chiavi orfane del follow-me si tolgono nell'allineamento. Una catena nuova toglie prima la
  chiave rimasta: con Asterisk irraggiungibile il salvataggio di una catena **nuova** risponde
  `Unavailable` e nulla cambia.
- Un errore del follow-me non ferma più l'allineamento delle code.
- Cancellare una coda toglie da Asterisk operatori dinamici e pause.
- Salvataggi concorrenti di un audio non mescolano più WAV e `.sln16`.
- I file di un audio cancellato si tolgono anche se la rigenerazione fallisce.
- Il registro riconosce le gambe `Local` con context accorciato.
- Un numero esterno con la forma di `*77`+codice è rifiutato e non entra nel registratore.

Verifica: `cargo fmt --check` e `clippy -D warnings` puliti, 1691 test passati, 0 falliti.

Test di installazione rieseguito dopo la fix-wave su `4445457`, con la release ricostruita:
verde su debian-12 (1096 verifiche) e alpine-3.22 (1097), sezione 16i compresa.

**Non provato su Asterisk reale:** la rimozione degli operatori da `persistentmembers` alla
cancellazione di una coda è provata solo con il finto AstDB. Rischio residuo: se Asterisk è irraggiungibile quando si cancella una coda, operatori e
pause restano e una coda ricreata con lo stesso numero può ereditarli.

## 2026-11-25 — Fase 2, pezzo 4: prova end-to-end dei servizi di chiamata (Task 14)

Sezione 16j nuova del test di installazione, su Asterisk 22 reale: tutti i casi del §8 della spec
e la rigenerazione della configurazione con una chiamata parcheggiata e un paging in corso.
Verde su debian-12 (1405 verifiche, 309 della 16j, 20 minuti) e alpine-3.22 (1406, 309 della
16j, 20 minuti).

Verifica: `cargo test --workspace` 1857 passati, 0 falliti, 8 ignorati; `clippy -D warnings` e
`fmt --check` puliti.

Strumenti nuovi: `packaging/test/sipp/attended.py`, telefono Python per il trasferimento
assistito (due dialoghi e `Replaces`, che SIPp non regge; python3 3.11.2-1+b1 nell'immagine
SIPp, `run.sh pystart`); `call-auth-refused.xml` (chiamata autenticata chiusa con un errore,
contato nei messaggi). La caduta di ARI si provoca chiudendo con `pidfd_getfd` e `shutdown` le
connessioni TCP di `yggdrasil` verso la porta 8088; l'applicazione non connessa con SIGSTOP del
processo più la stessa chiusura. Il test nel container ha ora un'ora di tempo (prima 30 minuti).

Comportamenti mai provati prima su Asterisk reale, tutti confermati: BLF degli slot con
`DEVICE_STATE` via variabile globale ARI e hint; `DIALPLAN_EXISTS` nei context generati;
`CUT(BLINDTRANSFER)` per chi ha parcheggiato; `TIMEOUT(absolute)` sul canale in Stasis (420 s
letti via ARI, 0 dopo la ripresa); `get_variable` di `PJSIP_AOR`, `PJSIP_CONTACT` e
`DEVICE_STATE` (telefoni trovati, occupato saltato); `PJSIP_HEADER(add)` negli INVITE del
paging; `ChannelDestroyed` di un telefono che rifiuta o non risponde; i telefoni del paging senza
ramo di riserva sono chiusi alla caduta di ARI; `ChannelVarset` di `YGG_PARK_STEP` (passaggi
`parked` e `park_timeout`). Riconciliazione dopo la caduta: `resumed: 2, connected: 1`.

Correzioni al registro chiamate trovate dalla prova (ciascuna con un test che falliva prima):
- l'originate ARI dei telefoni del paging produce anche eventi `Dial` senza caller: il record
  mostrava uno squillo per ogni telefono e `answered_by` del primo. Ora i canali `ygg-pm-…` non
  danno squilli né risposta (`page_member_dials_are_not_rings`);
- le segretarie del filtro squillano con un `Local/m{n}@tenant-{slug}-sf_{interno}`: il record
  mostrava uno squillo «1». Il context `sf_` è ora una gamba di applicazione
  (`a_secretary_leg_is_an_app_leg`).

Limiti: la risposta automatica è provata sulle intestazioni ricevute dagli UAS SIPp, non su
telefoni fisici; il silenzio dei membri in `one_way` non è osservato (nessuna analisi RTP); la
«doppia ripresa» è una seconda ripresa mezzo secondo dopo la prima, non due richieste nello
stesso istante. Nel registro il numero di un gruppo di paging o di uno slot chiamato da un
interno è mostrato come numero esterno (censurato): non corretto, a backlog.

## 2026-11-26 — Fase 2, pezzo 5: prova end-to-end di voicemail e conferenze (Task 11)

Sezione 16k nuova del test di installazione, su Asterisk 22 reale: tutti i casi del §7 della
spec e le nove verifiche rimandate dai task precedenti. Verde su debian-12 (1736 verifiche, 331
della 16k) e alpine-3.22 (1737 verifiche, 331 della 16k).

Strumenti nuovi:
- `packaging/test/sipp/vmphone.py`, un telefono Python comandato. Resta acceso per tutta la
  sezione e prende un comando alla volta da `run.sh ctl`. Tiene la registrazione con la MWI fuori
  dialogo, l'RTP continuo e i DTMF RFC 4733 a tempo, che SIPp non regge insieme.
- Lo stesso telefono fa da provider nel container `prov`. Senza audio in arrivo `app_voicemail`
  chiude la registrazione dopo 4 s («No audio available»), e uno scenario SIPp senza RTP non
  basta.
- Il server SMTP finto è Python con la sola libreria standard (`asyncio`), con STARTTLS facoltativo
  su un certificato autofirmato creato con `openssl` nel container.

Esiti delle nove verifiche rimandate:
1. **Bridge della sala.** È `mixing` con `dtmf_events`, perché i tasti `1`, `*` e `#` arrivano con
   tre e con due persone in sala.
2. **Ingresso nella sala.** Il passaggio dall'attesa con la musica al bridge della sala funziona.
   Funzionano anche `play` su un canale nel bridge (`conf-muted`, `conf-lockednow`) e l'annuncio
   `number:1`, ma solo dopo la seconda correzione sotto.
3. **Esito nel registro.** Viene da `VMSTATUS` attraverso `vmend`: «messaggio lasciato» con il
   messaggio, «nessun messaggio» con il riaggancio prima del bip.
4. **Lock dello spool.** Una cancellazione e uno spostamento dalla REST cadono mentre il provider
   registra e la casella è aperta in `VoiceMailMain`. Risultato:
   - nessun messaggio perso e numerazione contigua;
   - `msg_id` distinti e nessun `.lock` rimasto;
   - conteggi uguali in Asterisk e REST;
   - nessun errore di blocco nel log.
5. **Asterisk non root.** Asterisk gira come `yggdrasil`, con la cartella `700` e
   `voicemail.conf` `640`. Al cambio del PIN dal telefono `app_voicemail` riscrive il file sul
   posto: stesso inode, `640`, `;!`, PIN nuovo. Un osservatore a 20 ms lo coglie prima della
   rigenerazione. L'osservatore di `yggdrasil` riporta il PIN nel database e la rigenerazione lo
   conserva. Il PIN non compare nei log di `yggdrasil` né di Asterisk.
6. **Email.** Con SMTP giù l'avviso si ritenta, il messaggio resta e al nuovo tentativo l'avviso
   arriva con il WAV allegato. L'indirizzo non compare nei log.
   - STARTTLS con un certificato autofirmato: il client rifiuta e non spedisce.
   - `starttls` verso un server che non lo offre: nessun invio in chiaro.
   - **Limite:** un invio riuscito con STARTTLS non è provato. `lettre` usa le radici
     `webpki-roots` e accettare un certificato di prova chiederebbe codice di produzione nuovo.
   - L'esito della prova con certificato rifiutato dice «connessione al server non riuscita» e
     non «errore TLS»: la classificazione dell'errore di `lettre` non distingue il caso.
7. **MWI.** La spia si accende con un messaggio nuovo (nessuna risposta e occupato). Si spegne
   dopo la lettura da `*97` (messaggio in `Old`) e dopo una cancellazione dalla REST, entro
   25 s.
8. **Comandi dalla REST.** Silenzia, riattiva, espelli, blocca (chi entra sente `conf-locked`),
   sblocca e chiudi.
9. **PIN della sala.** Tre PIN sbagliati portano a `conf-invalidpin` e al riaggancio. Il PIN del
   moderatore fa entrare come `admin` e libera chi attende.

Altro provato:
- destinazioni `voicemail` da IVR, ring group, filtro segretaria e rotta in entrata, ognuna con il
  suo saluto; `voicemail_main` da rotta;
- `*98` con casella e PIN;
- sala piena;
- riconnessione ARI con la sala viva: la sala ricostruita risponde ai tasti;
- dal trunk `*97`, `*98` e la sala sono rifiutati;
- una rotta verso una sala non raggiungibile da trunk è rifiutata in scrittura;
- isolamento con `beta`: stessa sala 850 e stessa casella 130, ognuna separata;
- registro chiamate controllato su ogni scenario;
- archivio in `deleted/` alla cancellazione dell'interno.

Correzioni al codice di produzione trovate dalla prova, ciascuna con un test che falliva prima:
- **Squillo senza tempo massimo** (`fix: lo squillo dell'interno ha un tempo massimo prima della
  casella`). Il `Dial` dell'interno con la casella non aveva un tempo massimo. Asterisk squilla
  allora per sempre (il predefinito è di 136 anni) e la casella non prendeva mai una chiamata
  senza risposta. Con «nessuna risposta» attiva il `Dial` ha ora 20 s
  (`VOICEMAIL_RING_S`, test `no_answer_rings_for_a_bounded_time`). Il valore è una mia scelta:
  la spec non ne fissa uno e non c'è ancora un campo dell'interno per cambiarlo.
- **Più audio in una riproduzione** (`fix: le riproduzioni ARI con più audio li mandano tutti`).
  `AriClient::play` e `play_on_bridge` mandavano un parametro `media` per ogni audio, e
  Asterisk 22 tiene solo l'ultimo. Dell'annuncio dei presenti si sentiva solo
  `conf-otherinparty`. Ora c'è un solo `media` con le voci separate da virgole (test
  `play_sends_all_media_in_one_parameter` e `play_on_bridge_hits_the_expected_path`).

Limiti e note:
- il silenziato è verificato sulla vista dal vivo e non sull'audio, perché in un bridge `mixing` a
  tre non si separano le sorgenti;
- le opzioni «occupato» e «non registrato» dell'interno si cambiano solo dalla telefonia
  (`set_voicemail_fallbacks`): né REST né pannello le espongono, e la 16k prova i valori
  predefiniti;
- quando il moderatore entra con altri in attesa sente `conf-onlyperson`: chi attende non è
  contato fra i presenti. Non l'ho cambiato e lo segnalo;
- «non registrato» (`CHANUNAVAIL`) non è provato nella 16k.

Verifica:
- `cargo test` di `yggdrasil-telephony`: 445 passati, 0 falliti;
- `cargo test` di `yggdrasil-ari`: 78 passati, 0 falliti, 1 ignorato;
- del server ho rieseguito solo i file toccati dai cambi (interni, dialplan end-to-end,
  applicazioni, conferenze, voicemail): 89 passati, 0 falliti. Il resto della suite del server
  era verde su `2d69b43`;
- `clippy --workspace --all-targets -D warnings` e `fmt --check` puliti.

## 2026-12-01 — Fase 2, pezzo 6: prova end-to-end delle registrazioni (Task 10)

Il pezzo 5 (segreteria nativa e conferenze) è unito in `develop` il 2026-11-30 (fast-forward,
HEAD `a5fd4e5`). Il pezzo 6 (registrazioni ed esportazione del registro; spec
`docs/superpowers/specs/2026-11-30-phase2-recordings-design.md`) chiude con la sezione 16l del
test di installazione: verde su debian-12 (2053 verifiche, 317 della 16l) e alpine-3.22
(2054 verifiche, 317 della 16l).

La 16l usa i telefoni `sipp/vmphone.py` (interni 140-145 e tre telefoni nel container del
provider). `vmphone.py` ha due aggiunte: `--display` mette un nome nel `From` e `refer` fa un
trasferimento cieco. Un canale nuovo del relay (`rec-richiesta`) crea gli utenti `privacy` e
`ascolto`, legge l'audit e invecchia una registrazione. Casi provati, tutti verdi:
1. **Regole e avviso.** Rotta in entrata senza audio del tenant (bip), coda (avviso prima di
   `Queue`), rotta in uscita (`A()` di `Dial`: avviso al chiamato, bip al chiamante), interno
   fra interni sulle chiamate ricevute e su quelle fatte. Un file per chiamata nella cartella
   del giorno UTC, senza numeri nel nome, con durata e dimensione dei metadati uguali al WAV.
2. **Una sola registrazione** (Review Focus 1): rotta, coda e membro registrati danno un file,
   un passo e un avviso, con l'origine della rotta.
3. **Tasto `*1`.** Chiamante (`X`): avvio, arresto, secondo tratto, bip a tutte e due le
   parti, file spostati da `spool/monitor` a chiamata chiusa. Chiamato (`x`): l'hangup handler
   del lato chiamato scrive il passo. Con una regola attiva il `*1` dà `beeperr`.
4. **`U()` annidata e `MASTER_CHANNEL`.** Il chiamante con il tasto verso una coda e un ring
   group il cui membro registra in entrata: l'avviso va al membro, il `*1` del chiamante dà
   `beeperr`, nessun tratto nuovo.
5. **Tasto e trasferimento** (Review Focus 2): tratto aperto, `REFER` verso la coda
   registrata. Il tratto si chiude, la regola apre il suo file, il `*1` dà `beeperr`.
6. **Sala.** Avviso della libreria (`sound:` con percorso assoluto) solo a chi è ammesso,
   registrazione dal primo nel bridge della sala, la stessa dopo la riconnessione ARI. Con la
   sala vuota e un partecipante in attesa il file si raccoglie a `RecordingFinished` (0 s, la
   guardia non scatta). Al rientro c'è una registrazione nuova. Lo stop ARI con il nome
   codificato (`%2F`) risponde 204. Interni e `linkedid` nei metadati, passo `recording` solo
   per gli ammessi.
7. **Accesso.** Ascolto, download, cancellazione e conservazione con e senza permesso,
   mascheramento senza `PersonalData`, audit con utente e id e senza numeri, 404 da `beta`.
8. **CSV.** Censura senza `PersonalData`; `'+39 0699887711` e `'=SOMMA(1;2)` con
   `PersonalData`; colonna «Registrata»; audit con righe e filtri.
9. **Scadenza.** Anteprima, 422 a 0 giorni, giro della pulizia dopo il riavvio: file e
   metadati scaduti e un orfano vecchio cancellati, il resto intatto.

Correzioni al codice di produzione trovate dalla prova, ciascuna con un test che falliva prima:
- `fix: un passo recording per ogni tratto del tasto` (`4be5a10`). Il marcatore del tasto
  arriva una volta per chiamata e dava un solo passo anche con due tratti. Ora il passo si
  espande in uno per file del tasto (`expand_on_demand_steps`, test
  `on_demand_step_is_one_per_segment`).
- `fix: niente passo del tasto senza tratti registrati` (`b7fce5e`). Il chiamante con `X`
  verso un membro che registra per regola: il `*1` dà `beeperr`, ma l'hangup handler scriveva
  lo stesso un passo «tasto» senza file. Test `on_demand_step_without_segments_is_dropped`.
- `fix: dimensione e durata della registrazione a file chiuso` (`b0c47d4`). Il record della
  chiamata arrivava a volte prima che `MixMonitor` chiudesse il file: i metadati dicevano
  10,24 s per un file più lungo. Ora la dimensione si legge quando il file smette di crescere,
  al più 5 s (`settled_size`, test `size_is_read_when_the_file_stops_growing`).

Errori della sezione stessa, corretti nella prova:
- un `rec_mark` mancante;
- il trasferimento cieco: dopo il 202 il dialogo lo chiude il telefono;
- il formato RFC 3339 delle date nell'audit dell'esportazione;
- la variabile del ciclo della 16l si chiamava `target` e cambiava il bersaglio della sezione
  19.
- il `touch` di BusyBox (alpine) non accetta «3 days ago»: la data del file orfano la mette
  Python;
- i controlli sul log di Asterisk riprovano per 5 s e, se falliscono, stampano le
  riproduzioni: su alpine una volta il bip al chiamante della rotta in uscita non era ancora
  nel log al momento del controllo.

Fuori dalla 16l, su alpine tre esecuzioni sono cadute in sezioni che il pezzo non tocca:
- REGISTER dell'interno 120 nella 16j;
- `attended.py` con una password SIP casuale che comincia con `-`, che `argparse` prende per
  un'opzione. Corretto passando `--user=` e `--password=`;
- la copia degli operatori di coda (16i, «entro 40 s»).
Le altre due non le ho corrette: sono rimaste verdi nelle esecuzioni successive.

Limiti:
- lo stop della registrazione che `yggdrasil` fa quando la sala si svuota dipende da una gara:
  Asterisk chiude la registrazione all'uscita dell'ultimo, e `yggdrasil` la trova già fra le
  salvate. Lo stop con il nome codificato è provato con ARI, non dal codice di `yggdrasil`. Il
  codice usa la stessa codifica, coperta dal test del client;
- `RecordingFinished` contro la guardia si distingue solo dal tempo di raccolta;
- `install-test.sh` dura più di 10 minuti e l'ho eseguito in background: non usa cargo.

## 2026-12-01 — Fase 2, pezzo 6 unito in `develop`

Merge locale di `feat/phase2-recordings` in `develop` dopo la review finale whole-branch e la
sua ondata di correzioni (`84cfdbe`), poi `docs: pezzo 6 unito in develop` (`2d0cdab`). Il
pezzo 7 (sicurezza) parte da qui, sul branch `feat/phase2-security`.

## 2026-12-02 — Fase 2, pezzo 7: prova end-to-end della sicurezza (Task 10)

Il pezzo 7 (firewall applicativo, rilevamento delle intrusioni, controllo dell'hardening; spec
`docs/superpowers/specs/2026-12-01-phase2-security-design.md`) chiude con la sezione 16m del
test di installazione: verde su debian-12 (2217 verifiche, 164 della 16m) e alpine-3.22
(2218 verifiche, 164 della 16m).

La 16m usa i tre container SIPp: `SIPP_PHONE_IP` è l'IP da bloccare, `SIPP_ALT_IP` il secondo
IP pulito, `SIPP_PROVIDER_IP` l'host del trunk `prov` (zona implicita fidata). Tre scenari
nuovi: `register-badpass.xml` (rifiutata dopo la sfida, 401 o 403), `register-unknown.xml`
(account inesistente) e `register-blocked.xml` (403 subito, senza sfida: ACL). La REST
`/platform/security/...` si usa da 127.0.0.1; il relay di MongoDB ha l'operazione
`sicurezza`, che legge `security_bans` e `platform_audit`. Casi provati, tutti verdi:
1. **Password errata.** 5 REGISTER con la password sbagliata: blocco `sip_password` di un'ora,
   ambito `sip`; la REGISTER successiva riceve 403 senza sfida; un altro IP si registra.
2. **Sblocco via REST.** La registrazione torna a funzionare; lo storico tiene il blocco.
3. **Rete fidata.** 10 password errate non bloccano; gli eventi dicono «ignorato_fidato».
4. **Scansione.** 3 account inesistenti: blocco `sip_scan`, con recidiva 1 (2 ore) perché è
   il secondo blocco SIP dell'IP in 24 ore.
5. **Reload con una chiamata in corso.** Il blocco del caso 4 arriva durante una chiamata fra
   il provider e `SIPP_ALT_IP`: dopo il reload dell'ACL ci sono ancora due canali e la
   chiamata finisce con il BYE.
6. **Login web.** Il pannello ascolta solo su 127.0.0.1, sempre fidato: per qualche minuto il
   servizio gira in `behind_proxy` su 0.0.0.0 con `trusted_proxies` loopback (due riavvii).
   10 login sbagliati da `$PBX_IP` con un `X-Forwarded-For` falsificato: il blocco
   `web_login` va all'IP vero, l'IP falsificato resta libero; poi 403 «Accesso non consentito
   da questa rete» anche con le credenziali giuste, `/healthz` raggiungibile. Dal proxy
   fidato l'`X-Forwarded-For` vale, in tutte e due le direzioni.
7. **Reti ammesse.** L'interno si registra da `SIPP_ALT_IP/32` ed è rifiutato con 401 da
   un'altra rete, anche con la password giusta; i due `FailedACL` contano per `sip_password`.
8. **Solo fidate per SIP.** `deny = 0.0.0.0/0` più il `permit` del trunk; un IP non fidato
   riceve 403, aggiunto alle fidate si registra.
9. **Scadenza.** Con la durata base a 60 s il blocco sparisce da solo (54 s dopo il controllo
   su debian, 58 su alpine) e la registrazione torna a funzionare.
10. **`yggdrasil check-security`.** Codice 0, 12 controlli tutti `ok`: l'elenco degli avvisi
    attesi nello script è vuoto. La REST `/check` dà lo stesso.
11. **Rotazione.** `security.log` gonfiato oltre 10 MiB: il supervisore lo ruota
    (`security.log.1`, 0600); un account della scansione prima della rotazione e due dopo
    danno il blocco, quindi il conteggio la attraversa.
In più: utenti SIP di prova, account inesistenti, password errata e password SIP assenti dal
log del servizio, da `security_bans` e da `platform_audit`; l'audit ha le cinque azioni
(`security.network.add` e `.remove`, `security.access.set`, `security.ban.remove`,
`security.settings.set`) con l'IP del client.

Correzione al codice di produzione trovata preparando la prova, con un test che falliva prima:
- `fix: un trunk cancellato o revocato esce subito dalle zone implicite` (`d48f38b`).
  `delete_trunk` e il rifiuto o la revoca dell'approvazione rigeneravano la configurazione
  senza aggiornare gli IP dei trunk: l'host restava fidato (escluso dai blocchi, ammesso con
  «solo fidate») fino al giro DNS dei 10 minuti o al riavvio. Nella 16m il trunk `reg` della
  16c ha l'host dei telefoni e si cancella prima dei casi. Test
  `a_revoked_or_deleted_trunk_leaves_the_implicit_zones`.

Altre modifiche:
- la verifica dell'audit dell'esportazione della 16l aspettava ancora `numero=` vuoto: la
  review finale del pezzo 6 l'ha cambiato in `numero=no`/`numero=sì`. Corretta la sezione;
  la prima esecuzione su debian si era fermata lì;
- `install-test.sh` dà al test nel container un'ora e mezza invece di un'ora;
- la diagnostica stampa anche la coda di `asterisk.log` e `security.log`;
- `packaging/README.md` documenta `behind_proxy` e `trusted_proxies`.

Limiti:
- l'ACL globale risponde 403 senza scrivere eventi: le richieste respinte non compaiono fra
  gli eventi (scostamento 1 della spec);
- caso 11: le righe che Asterisk scrive fra la copia e lo svuotamento si perdono (pochi
  millisecondi). Se il primo account cade prima o dopo la rotazione dipende dal giro del
  supervisore: su debian e su alpine era nel file ruotato;
- caso 6: dietro un proxy vero non è provato; il comportamento con un proxy fidato è provato
  con richieste da 127.0.0.1 e l'header scritto a mano;
- il rifiuto delle «Reti ammesse» costa due `FailedACL` per tentativo: un telefono legittimo
  spostato di rete, senza autenticazioni riuscite recenti, si blocca dopo circa 3 tentativi.
- i trunk di un tenant sospeso restano fidati nelle zone HTTP fino al giro DNS (al massimo
  10 min); l'ACL generata li esclude subito.
- `install-test.sh` dura più di 40 minuti per sistema e l'ho eseguito in background: non usa
  cargo.

## 2026-12-02 — Fase 2, pezzo 7: correzioni della revisione finale

La revisione finale del branch (`final-review.md`) ha chiesto due correzioni importanti e
sette minori; più cinque minori della review del Task 10.

**I1, iniezione nel log di sicurezza: confermata su Asterisk 22.11 e corretta.** Prova
`packaging/test/sipp/spike-security/run.sh inject` (esito in
`docs/progress/tasks/2026-12-01-prova-sicurezza.md`, caso 8):
- pjsip decodifica i `%XX` dell'utente del From e `res_security_log` scrive l'`AccountID`
  senza escape, tagliato a 36 caratteri. Un From
  `%22%2CRemoteAddress%3D%22IPV4%2FUDP%2F10.1.2.5%2F5060%22` dà
  `AccountID="",RemoteAddress="IPV4/UDP/10.1.2.5/5",…,RemoteAddress="IPV4/UDP/10.1.2.4/36503"`:
  il parser prendeva la prima `RemoteAddress` e contava l'evento per la vittima. 36 caratteri
  bastano per qualunque IPv4 (`",RemoteAddress="IPV4//198.51.100.9/`).
- `%0A` diventa un ritorno a capo vero: con `%0ASecurityEvent%3D%22SuccessfulAuth%22` la riga
  fisica successiva comincia con `SecurityEvent="SuccessfulAuth"` e il vecchio parser la
  contava come autenticazione riuscita (soglia ×4).
- Correzione: `logger.conf` con `security.log => [json]security` (Asterisk 22.11 lo
  supporta: un oggetto JSON per riga, virgolette e ritorni a capo sotto escape); il parser
  accetta solo il JSON, il tipo è il primo campo del messaggio e l'IP l'ultima
  `RemoteAddress`. Gli eventi con virgolette, `=`, `,` o caratteri di controllo
  nell'`AccountID` contano per il mittente vero. Fixture rifatte in JSON da Asterisk reale;
  caso 12 nuovo nella 16m (tre account forgiati: blocco del mittente, niente per la vittima).

**I2, proxy remoto dopo l'aggiornamento.** All'avvio il servizio scrive con `warn!` l'avviso
del controllo 1 (dietro proxy su un indirizzo non locale con `trusted_proxies` predefinito),
oltre agli errori. Nota d'aggiornamento in `packaging/README.md`: chi ha il proxy su un'altra
macchina deve aggiungerlo a `trusted_proxies` prima di aggiornare, altrimenti ogni client
appare come il proxy e 10 login sbagliati bloccano il pannello a tutti.

Minori: il proxy fidato deve sovrascrivere o accodare `X-Forwarded-For` (README); durata base
non oltre la massima; gli IP noti passano da pulizia e tetto; un evento di una regola spenta
è «ignorato_spento»; dopo un errore di ricostruzione dell'istantanea la scadenza dei blocchi
la riprova; il `warn` di una rete ammessa non valida non scrive il numero dell'interno; test
del rifiuto di un trunk e dell'host condiviso; caso 6 della 16m con il ripristino di
`config.toml` anche su fallimento, caso 11 che verifica il primo account nel file ruotato;
esempi di `trusted_proxies` riformulati. La conservazione di `platform_audit` resta alla
Fase 11.

Prova end-to-end: verde su debian-12 (2227 verifiche, 174 della 16m) e alpine-3.22 (2228
verifiche, 174 della 16m). Il caso 12 manda gli account forgiati da `SIPP_ALT_IP` contro
`SIPP_PHONE_IP`: la finestra `sip_scan` di `SIPP_PHONE_IP` ha ancora gli account del caso 11
(gli eventi letti dopo il blocco ricominciano il conteggio), e con quelli il blocco arrivava
prima dell'ultimo account. Una prima esecuzione su alpine si è fermata nella 16l («il bip a
140»: il bip c'era fra le riproduzioni, controllo arrivato troppo presto), sezione non
toccata; rieseguita, verde.

## 2026-12-04 — Fase 2, pezzo 8: backup e ripristino

Branch `feat/phase2-backup`, spec `docs/superpowers/specs/2026-12-02-phase2-backup-design.md`,
piano `docs/superpowers/plans/2026-12-02-phase2-backup.md` (Task 1-9 più 8b).

**Cosa c'è.** Archivio `tar.gz` cifrato con `age` post-quantistico (`age::pq`), con il
manifesto come ultimo membro e un riepilogo in chiaro `<nome>.yggbak.json`; cartella
`/var/lib/yggdrasil/backups` (0700) con `chiavi.age-identity` (0600) e lucchetto `.lock`.
Backup manuale (pannello, TUI, REST, `yggdrasil backup [--uscita]`), pianificato (ora e
conservazione), «prima del ripristino». Ripristino di un tenant a caldo (DB temporaneo,
`GENERATE_LOCK`, scambio collezione per collezione, ritorno indietro automatico, stato del
tenant conservato) e ripristino completo a freddo da riga di comando (`yggdrasil restore`).
Controllo 13 di `check-security`, audit di piattaforma `backup.*`, chiave di recupero solo
dal pannello con conferma e audit o con `yggdrasil backup chiave`.

**Backup interni opzionali (richiesta dell'utente del 2026-12-03).** `pianificato` è spento di
default: chi usa un sistema esterno non li attiva. Finché sono spenti e la cartella non ha
backup, il servizio non crea né la cartella né la chiave (nemmeno all'avvio), pannello e TUI
mostrano «Backup interni disattivati» e `check-security` dà `ok` con la nota. «Esegui ora»
resta possibile; il backup di sicurezza prima di un ripristino di tenant si fa sempre.
`yggdrasil restore` crea la cartella se manca. Il pianificatore rilegge le impostazioni ogni
60 s.

**Revisione finale (opus).** Un Critical (il servizio costruiva il contesto dei backup
all'avvio, creando cartella e chiave anche da spenti), corretto; inoltre `data_dir` vuoto nel
ripristino completo, testi della pagina e della TUI nel crate condiviso, nota del controllo 13
nel rapporto da riga di comando.

**Prova end-to-end (16n).** Ha trovato un difetto vero: il ripristino completo su un DB vuoto
non ricreava gli indici delle collezioni escluse dal backup (CDR, registrazioni, parcheggio,
notifiche della segreteria, audit; tre unici). Ora il manifesto registra gli indici delle
collezioni escluse senza documenti (`only_indexes`) e i ripristini li ricreano con
`createIndexes`, creando la collezione se manca, senza toccare i dati. Correzioni del test:
cartella temporanea fuori da `/root`, confronto di `tenant_beta` senza gli hash dei PIN
(svuotati per design, §7.4), filtro `--include` di grep prima di `--`.
Esito: debian-12 verde, 2378 verifiche; alpine-3.22 verde, 2379 verifiche (con un `age` 1.3.1
statico, perché quello di Arch è collegato a glibc). Il primo giro su alpine si è fermato nella 16l
(«il bip al chiamante prima del collegamento»), lo stesso difetto intermittente già visto nel pezzo 7;
il secondo giro è verde.

**Test.** Le 81 suite del server una alla volta, gli altri crate, fmt e clippy della workspace
(con `-A clippy::too_many_arguments`: 8 errori preesistenti in `yggdrasil-ui/src/server/*`,
backlog). Screenshot della pagina Backup in chiaro e scuro a 1440 e 390.

**Limiti e backlog.** Una pagina che va in panico durante il rendering lato server lascia la
richiesta appesa (preesistente); nessun test per il ramo `data_dir` vuoto; `ensure_indexes` dà
solo un avviso anche se i dati esistenti violano un indice unico; niente copia remota né
rotazione della chiave (Fase 9 o 11).

## 2026-12-04 — Fase 3, pezzo 1: telefoni e provisioning HTTPS (Task 11, prova end-to-end)

Branch `feat/phase3-provisioning`, spec `docs/superpowers/specs/2026-12-04-phase3-provisioning-design.md`,
piano `docs/superpowers/plans/2026-12-04-phase3-provisioning.md` (Task 1-11).

**Cosa c'è.** Inventario dei telefoni per tenant (`phones`: MAC normalizzato, Yealink o Snom,
modello del catalogo di 17, interno facoltativo, trasporto, etichetta, ultimo scaricamento e
ultimo rifiuto), impostazioni del provisioning per tenant (`provisioning`: token, grazia,
host SIP, risincronizzazione, lingua, reti) e di piattaforma (`public_url`, `sip_host`,
`allow_plain_http`), telefoni sconosciuti con TTL di 7 giorni. Generatori puri Yealink
(`.cfg`) e Snom (XML), con anteprima mascherata. Rotta pubblica `/_prov/{token}/{file}`
(unica senza sessione con `/healthz`, inventario `PublicRoute`), indice dei token per hash,
limitatore di frequenza e contatore dei MAC sconosciuti; servizio `provisioning` nel firewall,
regola `prov_scan`, controllo 14 di `check-security`; REST, pannello (pagina «Telefoni» con le
schede Telefoni, Sconosciuti e Impostazioni; pagina di piattaforma «Provisioning») e TUI;
audit `phone.*` e `provisioning.*`.

**Prova end-to-end (16o).** Configurazione `direct_tls` di breve durata con un certificato
della CA della sezione 4; tre sottocomandi nuovi di `packaging/test/sipp/run.sh` (`prov-ca`,
`prov-get` e `prov-burst` per le raffiche) e tre operazioni del relay di MongoDB
(`telefoni-ruoli`, `stato-tenant`, `prov-registri`). I 19 casi della spec §16 sono verdi; 190
si registra e chiama 191 con le credenziali lette dai file scaricati (Yealink e Snom). La
prova ha trovato un difetto, corretto con un test (`ui_classes_devices`,
`lowering_max_devices_below_the_assigned_phones_is_a_conflict`): abbassare i «Telefoni
registrabili» sotto i telefoni assegnati dava 500, perché `set_extension_options` restituiva
un `Conflict` generico che il servizio degli interni non traduceva; ora è `ExtensionFull` e
diventa 409 con il testo del limite. Correzioni del test: la 16m conta 14 controlli di
`check-security` (era 13); dopo la rotazione immediata il file comune si chiede con il token
nuovo.

Scostamenti della 16o dalla spec: il caso 1 accende, legge l'URL e rispegne (a provisioning
spento la REST non mostra il token); il caso 14 usa un nome di file non riconosciuto, perché il
limitatore conta solo le risposte negative (decisione del Task 7) e un file comune servito non
consuma; il caso 19 sospende beta invece di acme, per non toccare le sessioni usate dagli altri
casi.

Esito: debian-12 verde, 2572 verifiche (194 della 16o); alpine-3.22 verde, 2573 verifiche
(194 della 16o); il primo giro su alpine si è fermato nella 16l («log: l'avviso a 140»,
conferenza con registrazione), un difetto intermittente estraneo al pezzo: il secondo giro è verde.

**Ruling del piano** (dettaglio nel piano):
1. in `direct_tls` il listener HTTPS marca le richieste `ClientScheme::Https` e quello HTTP
   serve `/_prov/` (per il 403), il resto va in 301;
2. lo schema HTTP si controlla prima del token: un token arrivato in chiaro non si elabora;
3. lo stato del tenant si legge a ogni richiesta con un token noto; l'indice dei token si
   ricostruisce all'avvio, a ogni rotazione o salvataggio e ogni 60 s;
4. il token di un tenant sospeso dà 404 senza evento `prov_scan`;
5. il token precedente vale solo finché `previous_until` non è passato, anche nell'indice;
6. il contatore dei MAC sconosciuti usa la finestra della regola `prov_scan`;
7. lo scaricamento rifiutato per le reti del tenant si salva sul telefono (`last_refused`);
8. l'anteprima si genera da un profilo con password e token già mascherati;
9. «nessuna rotta nuda» è l'inventario `PublicRoute` in `yggdrasil-acl`, con un test sull'insieme
   esatto;
10. `prov-get` usa `python3` e la CA arriva come base64 (`prov-ca`);
11. `tenant-admin` riceve `Phones: Scrittura` con la migrazione del seed versione 7;
12. `--raw` della TUI dà la risposta JSON di `phones_list`;
13. i fusi senza codice del produttore usano lo scarto da UTC (Yealink) o `GMT` (Snom);
14. il valore Yealink si taglia a 99 caratteri;
15. il limite per interno usa lo stesso testo anche abbassando `max_devices`;
16. `insta` e `quick-xml` solo come dipendenze di sviluppo di `yggdrasil-telephony`.
In più, decisi durante l'esecuzione: nomi Yealink comuni `y` + 12 cifre e chiavi
`static.auto_provision.*`, Snom TCP con `user_outbound` (prova sulle fonti del Task 1); il
limitatore 60/min conta solo le risposte negative; il MAC nei log resta (non è un segreto);
la gara su `max_devices` è dichiarata, non resa atomica.

**Limiti.** Nessun telefono fisico: la prova usa SIPp e `python3`; se l'utente ha un Yealink o
uno Snom, una prova a mano va nel report del mattino (scaricamento, registrazione,
comportamento davanti a 404/403/429 e a un certificato non pubblico). I rilievi rimandati
all'ondata di correzioni finale (select resettati in `PhoneFields` dopo un errore, `Debug`
derivato su `ProvisioningSettingsView` e `ProvisioningView` con l'URL e il token, i minori del
registro SDD) restano aperti.

## 2026-12-05 — Fase 3, pezzo 2: catalogo dei modelli e tasti programmabili (Task 15, prova end-to-end)

Branch `feat/phase3-catalog-keys`, spec `docs/superpowers/specs/2026-12-05-phase3-catalog-keys-design.md`,
piano `docs/superpowers/plans/2026-12-05-phase3-catalog-keys.md` (Task 1-15), prove preliminari
`docs/progress/tasks/2026-12-05-prova-catalogo-tasti.md`.

**Cosa c'è.** Catalogo di 47 modelli di sei produttori, con linee, tasti, posizioni di linea
(`line_keys`, i VPK fissi Grandstream) e moduli di espansione, servito dal server a REST, web e
TUI. Generatori puri nuovi per Grandstream (`cfg<mac>.xml`, P-value uguali su GRP e GXP, codici
di modalità per famiglia), Fanvil (XML `sysConf` in `<mac>.cfg`, file comune
`F0V0<modello>00000.cfg`), Poly (master `<mac>.cfg` e `<mac>-yggdrasil.cfg`, EFK per chiamate
rapide e codici) e Gigaset (`<MAC>.xml`, `SipAccount.0000N.*`); Yealink e Snom con linee, tasti,
moduli, ora e suoneria; basi DECT Yealink W60B, W70B, W80B con `handset.N.*`. Linee in più per
telefono (contano nel limite per interno, bloccano la cancellazione dell'interno). Tasti linea,
BLF, parcheggio, chiamata rapida e codici di servizio, con un modello dei tasti per tenant e
modello di telefono (`phone_key_templates`) o tasti propri (`inherit`/`custom`); validazione al
salvataggio (422 con la posizione), avviso `tasto_orfano` per un BLF verso un interno cancellato
dopo. Fuso, lingua, formato dell'ora e suoneria del tenant, con override per telefono e `PUT`
parziale. BLF in Asterisk: `hint` di ogni interno nel context `sys_internal` e
`subscribe_context` su tutti gli endpoint degli interni (vincolo V1 del Task 1: prima nessun
endpoint arrivava all'hint di un interno, e la postazione nemmeno a quello dello slot). Profilo
condiviso fra rotta pubblica e anteprima; REST, pannello (scheda «Modelli dei tasti», pagina dei
tasti) e TUI; audit `phone.keys`, `phone_template.set`, `phone_template.delete`; migrazione 14
della telefonia e backup.

**Prova end-to-end (16p).** Gira dentro la 16o, dopo il suo caso 18 e prima della sua pulizia
(Ruling 8): riusa `direct_tls`, la CA nei container SIPp e `prov-get`. Un sottocomando nuovo di
`packaging/test/sipp/run.sh`, `sipp-subscribe`, con lo scenario `subscribe.xml` (`SUBSCRIBE`
`Event: dialog` con digest, 200, primo `NOTIFY` stampato, poi `Expires: 0`); nessuna operazione
nuova del relay di MongoDB (Ruling 10: bastano `telefoni-ruoli` e `prov-registri`). I 18 casi
della spec §16 sono verdi: 192, 193 e 196 si registrano con le credenziali lette dai file
Grandstream, Fanvil e dalla linea 2 del W70B; i file Grandstream, Fanvil, Poly e Gigaset sono XML
ben formati; il `SUBSCRIBE` di 190 e della postazione 193 (context `desk_193`) per 191 e per lo
slot 7161 riceve 200 e un `NOTIFY` `dialog-info` con l'entità giusta, con acme che ha anche le
code (gli hint degli interni stanno pure in `sys_agent`, senza effetto sulla risoluzione). La
prova non ha trovato difetti del prodotto. Ha trovato un difetto del test: i cicli della 16p
usavano `target` e `pair`, e `target` è il bersaglio di root della sezione 19, che falliva su
entrambi i sistemi («l'errore del comando dell'utente yggdrasil è ristampato da root nel log»,
il symlink puntava a `7161`); le variabili della 16p hanno ora il prefisso `kp_`. Ha trovato
anche la causa dei due difetti intermittenti della 16l («log: l'avviso a 140», «log: il bip a
140»), diventati fissi su alpine in questo branch (probabilmente per le righe in più che gli
hint di ogni interno scrivono nel log verboso di Asterisk): `ca_log_has` e `ca_played_on` finivano con `grep -q`, che esce al primo riscontro e
lascia `tail` ucciso da SIGPIPE; con `set -o pipefail` la pipeline falliva anche se la riga
c'era, tanto più spesso quanto più il log era cresciuto dopo `ca_mark`. Ora quel `grep` legge
tutto (`>/dev/null`).

Scostamenti della 16p dalla spec: il «telefono di 190» è il T54W `80:5E:C0:AA:16:09` adottato
nella 16o, perché `80:5E:C0:AA:16:01` è già cancellato dal caso 15 della 16o; `run.sh
sipp-subscribe` ha un quinto argomento, l'indirizzo del PBX (i container SIPp non conoscono
`PBX_IP`); il caso 3 controlla la riga `<RegisterPswd>` del XML Fanvil (V4: niente più testo
`<<VOIP CONFIG FILE>>`); il caso 13 controlla anche Fanvil (`RingType`) e che le basi DECT non
abbiano suoneria; il caso 12 rende orfano un BLF dei tasti propri del telefono di 190; il caso
11 prova la linea 3 su un T31G con il modello dei tasti del T31G e l'interno pieno con la linea
3 del W70B verso 191; il caso 16 apre la scheda con `?scheda=modelli`; la postazione del caso 10
è 193 resa condivisa per la prova e poi riportata normale.

Esito: debian-12 verde, 2733 verifiche (161 della 16p, 194 della 16o); alpine-3.22 verde, 2734
verifiche (161 della 16p, 194 della 16o). Prima delle due correzioni del test i giri si sono
fermati nella sezione 19 (entrambi i sistemi, variabile `target`) e quattro volte su alpine nella
16l (`grep -q` con `pipefail`).

**Ruling del piano** (dettaglio nel piano):
1. il Task 3 crea gli stub dei generatori nuovi e il dispatch, i Task 5-10 toccano solo il loro
   file;
2. una suite di test e una cartella di snapshot per produttore; gli snapshot del pezzo 1 non
   cambiano;
3. il profilo si costruisce in `provisioning/profile.rs`, usato da rotta pubblica e anteprima;
4. `RequestedFile::MacFile` porta i produttori candidati e la parte del file;
5. la verifica BLF del Task 1 è un test sui context generati, la 16p prova il `SUBSCRIBE` vero
   (confermata: Asterisk risolve gli hint come le regole di `include`);
6. il catalogo della UI è una copia fino al Task 13, poi arriva dal server;
7. `PUT` parziale con campi `Option` e `merge_into` nel dominio;
8. la 16p riusa la configurazione `direct_tls` e i sottocomandi della 16o;
9. il caso «pezzo 1 intatto» controlla l'assenza delle chiavi nuove, l'identità byte per byte
   resta agli snapshot;
10. nessuna operazione nuova di `recordings_js`.
In più, dalle prove del Task 1 (V1-V9): hint e `subscribe_context` per il BLF; catalogo
corretto in più righe; Fanvil in XML con il file comune; Poly senza `device.*` e con gli EFK;
Gigaset con `productID="e2"`; Snom con l'attributo `label`; `line_keys` per i VPK Grandstream;
suoneria ignorata da Grandstream e fuso non scritto da Fanvil.

**Limiti.** Nessun telefono fisico: la prova usa SIPp e `python3` sui file; tasti, BLF che si
accende e DECT vanno provati a mano (report del mattino) se l'utente ha uno dei modelli. Le
parti **[ASSUNZIONE]** delle prove preliminari restano da confermare su hardware: chiavi Fanvil
(template FusionPBX), parametri Gigaset (template wazo, firmware 2.48; MAC maiuscolo da un solo
esempio; nessuna lingua né provisioning periodico), file comune del W80B (`y000000000103.cfg`) e
`handset.X.*` nel file con il MAC, indici delle lingue Poly, linee delle basi Gigaset e del
W80B. La base Gigaset va messa a mano nel ruolo «All-in-one». I rilievi rimandati all'ondata di
correzioni finale (fra cui il test a due tenant sull'isolamento BLF e i minori del registro SDD)
restano aperti.

## 2026-12-05 — Fase 3, pezzo 3: file personalizzati e firmware (Task 10, prova end-to-end)

Branch `feat/phase3-templates-firmware`, spec
`docs/superpowers/specs/2026-12-05-phase3-templates-firmware-design.md`, piano
`docs/superpowers/plans/2026-12-05-phase3-templates-firmware.md` (Task 1-10), prove preliminari
`docs/progress/tasks/2026-12-05-prova-template-firmware.md` (i loro «Vincoli per i task
successivi» prevalgono su spec e piano).

**Cosa c'è.** File personalizzati per tenant e modello di telefono (`phone_file_templates`):
template `minijinja` 3.1.0 senza caricatore, `debug()`, macro né `include`, variabili non
definite come errore, `fuel` 150 000, ricorsione 16, sorgente 64 KiB, uscita 1 MiB, escape del
formato (`Cfg` senza a capo e caratteri di controllo, `Xml` con le entità); modi «Aggiunte»
(nel punto del produttore) e «File intero» con `{{ generated }}`. Il rendering gira nel
sottocomando nascosto `yggdrasil render-template` dello stesso binario (`/proc/self/exe`),
riconosciuto prima del runtime di tokio, che si limita con `setrlimit` (`RLIMIT_AS` =
`VmSize` + 128 MiB, `RLIMIT_CPU` 2 s), ucciso dopo 3 s, al massimo 4 insieme. Validazione al
salvataggio con il profilo d'esempio (422 `{"errors": [{line, message}]}`) e con i telefoni
veri (avvisi); ripiego sul file generato con `last_error` e l'avviso
`file_personalizzato_non_valido`; anteprima con il profilo mascherato prima del rendering.
Libreria dei firmware della piattaforma (`/var/lib/yggdrasil/firmware`, `0700`, file
`<sha256>.bin` `0600`, caricamento in streaming con SHA-256, limiti 512 MiB / 8 GiB / 1 GiB
libero, 507 senza spazio), predefinito per modello, scelta del tenant (`platform`, `off`,
`version`); firmware nei file di Yealink, Snom (con `snom<modello>-firmware.htm`), Grandstream
(`P6767`, non `P212`), Poly (master del telefono e comune) e Gigaset; Fanvil senza (422 nella
libreria). Scaricamento da `/_prov/<token>/fw-<short_id>-…` solo se effettivo per il tenant,
sempre 200 col corpo intero (`Range` ignorato), `ETag`, 16 scaricamenti insieme. Stato dallo
User-Agent (`aggiornato`, `da_aggiornare`, `sconosciuto`). REST, pannello (schede «File
personalizzati» e «Firmware», editor, pagina di piattaforma «Firmware»), TUI (senza scrittura
della sorgente né caricamento); audit `phone_file.set`, `phone_file.delete`, `firmware.choice`,
`firmware.upload`, `firmware.update`, `firmware.delete`, `firmware.default`; controllo 15 di
`check-security`; migrazioni telefonia 15 e controllo `yggdrasil-firmware` v1; libreria fuori
dal backup, template dentro.

**Prova end-to-end (16q).** Gira dentro la 16o e prima della pulizia della 16p (Ruling 6): ne
riusa `direct_tls`, la CA nei container SIPp, l'URL del token e i telefoni (T54W di 190, Snom
D785 di 191, GRP2614 di 192, VVX450 di 194). Un sottocomando nuovo di
`packaging/test/sipp/run.sh`, `prov-sum`, scarica in GET o `HEAD` (con un'intestazione in più
facoltativa) e stampa intestazioni, dimensione e SHA-256 del corpo, che non passa dal relay;
nessuna operazione nuova del relay di MongoDB. I 21 casi della spec §17 sono verdi, più: il
sottocomando `render-template` del binario di release (musl statico) risponde in JSON; un
firmware Fanvil è rifiutato con 422; `Range` e `If-None-Match` ricevono 200 col corpo intero.
Il raddoppio di stringhe (40 volte) risponde 422 in meno di 100 ms con il PID del servizio
invariato. V4 del Task 1: il server non dà mai 304 e Yealink non ha chiave di confronto, quindi
un telefono che controlla due volte di fila riceve due volte il file; se il telefono lo
riscarica davvero si sa solo con l'hardware, e README e documenti lo dichiarano come limite.

Difetti trovati dalla prova, tutti del test: la 16m contava 14 controlli di `check-security`
(ora 15, con «Firmware»); le richieste rifiutate prima del corpo con qualche MiB di corpo
tornavano con stato 000 da curl (il servizio risponde 422 senza leggere il corpo e chiude la
connessione mentre curl invia): ora mandano 1 KiB; il token di acme nelle pagine
dell'amministratore del tenant è atteso (l'URL in chiaro per chi ha `Scrittura`, pezzo 1),
quindi si cerca solo nella pagina di piattaforma; su alpine il tempo del raddoppio usciva 0 ms
(il `date` di busybox non ha `%N`): ora si misura con `python3` (95 ms su alpine, 89 ms su
debian con `date`; il giro verde di debian è con la misura precedente, uguale su GNU).

Scostamenti della 16q dalla spec: il «telefono di 190» è il T54W `80:5E:C0:AA:16:09` e il
secondo tenant è beta (non globex); «lo stesso file di nuovo» si carica con un'altra versione
(409, file già presente), perché con la stessa versione per lo stesso modello il servizio
risponde 422 prima del confronto dei file (spec §9.1), provato a parte; il caso 8 alterna gli
IP dei due container SIPp (`last_fetch` si riscrive solo con IP o file cambiati, al più una
volta al minuto); il backup (caso 20) gira prima del ritorno al predefinito (caso 15), quando i
template ci sono, e i segreti (caso 19) alla fine; il nome ostile del caso 11 per Snom è
quello di 191 (il telefono Snom), con `<`, `&`, `"`, a capo e `</phone-settings>`.

Esito: debian-12 verde, 2913 verifiche (180 della 16q); alpine-3.22 verde, 2914 verifiche
(180 della 16q).

**Ruling del piano** (dettaglio nel piano):
1. il Task 2 crea tutti i contratti, così i Task 3-5 e 6-7 lavorano in parallelo;
2. una suite nuova per ogni blocco; gli snapshot dei pezzi 1 e 2 non cambiano;
3. il firmware entra nei sei generatori in un solo task;
4. motore e processo figlio nello stesso task (la sandbox si giudica con entrambi);
5. lato piattaforma e lato tenant si dividono i file del server;
6. la 16q riusa preparazione e telefoni delle 16o e 16p;
7. il raddoppio e i cicli nella 16q si giudicano dal tempo di risposta e dal PID, la memoria
   nei test del Task 3;
8. limiti dei firmware come campi di `ProvisioningShared` sostituibili nei test.
Dal registro SDD: `RLIMIT_AS` dinamico e `fuel` 150 000 misurati sul binario reale; Fanvil senza
firmware e Gigaset con; escape `Cfg` senza taglio a 99 caratteri; anteprima di chi ha `Lettura`
senza template (Ruling 14 della spec) e avviso `file_personalizzato_non_valido` del dettaglio
derivato da `last_error` invece che da un rendering a ogni GET: entrambi per l'ondata finale.

**Limiti.** Nessun telefono fisico e nessun firmware vero: i firmware sono file casuali, i nomi
delle chiavi vengono dalla documentazione dei produttori (prove preliminari). Da confermare su
hardware le parti **[ASSUNZIONE]**: blocco firmware Gigaset (template wazo Nx70),
`APP_FILE_PATH_<modello>` del master Poly comune, «Aggiunte» che ripetono una chiave su Snom,
Grandstream e Gigaset, se Yealink riscarica lo stesso firmware a ogni controllo. Il servizio
chiude la connessione quando rifiuta un caricamento prima di leggerne il corpo: un client che
sta inviando molti MiB può vedere un errore di rete invece del 422. I minori del registro SDD restano per l'ondata di correzioni finale.

**Ondata finale della revisione (Task 11).** Dalla revisione dell'intero branch (I1-I4, M1-M4;
gli altri minori restano nel backlog della Fase 11):
- I2+M2: il dettaglio del telefono non rende più il template; l'avviso
  `file_personalizzato_non_valido` viene da `last_error` quando il MAC è quello del telefono.
  Uno scaricamento riuscito dello stesso telefono toglie `last_error`. Scrittura e pulizia
  avvengono solo sulla versione resa (`updated_at`), così un rendering vecchio non riscrive
  l'errore azzerato da un salvataggio. Limite: `last_error` tiene un solo MAC.
- I3: rendering occupato o processo figlio che non parte → `RenderFailure::Busy`, distinto
  dagli errori del template. La rotta pubblica risponde 503 con `Retry-After: 5`: niente file
  generato al posto di quello personalizzato, niente `last_error`, niente `last_fetch`. Anteprima
  e salvataggio rispondono 503 (`ServiceError::RenderBusy`, testo `RENDER_BUSY`).
- I1 (Ruling 14): l'anteprima del telefono applica il template solo con `Phones: Scrittura`
  (REST, pagina, TUI). Con `Lettura` mostra il file generato e la nota
  `PREVIEW_WITHOUT_TEMPLATE`.
- I4: `POST /platform/firmware/check?…&size=N` senza corpo dà 204 o gli stessi
  422/413/409/507 del caricamento. La pagina controlla la dimensione nel client e chiama il
  controllo prima dell'XmlHttpRequest. Il caricamento tiene i rifiuti prima del corpo come difesa
  contro una corsa e non legge il corpo. Per `curl` il README consiglia
  `--http1.1 -H 'Expect: 100-continue'`: in HTTP/2 curl non aspetta il 100 e riporta 000
  (visto nel primo giro della 16q).
- M1: i testi dell'editor e della libreria sono in `yggdrasil_ui::phones`. M3: «supera l'80% del
  massimo (occupata: N%)». M4: «Ripristina il predefinito» compare dopo il primo salvataggio con
  avvisi.

La 16q ha 22 controlli nuovi: controllo preventivo 204/413/422/409 (con un caricamento lento in
corso), `Expect: 100-continue` in HTTP/1.1 con 3 MiB, anteprima e pagina con `Lettura` senza
template, avviso del dettaglio solo dopo lo scaricamento, tolto dal primo scaricamento riuscito.
Esito: debian-12 verde, 2935 verifiche (202 della 16q). Alpine non è rieseguito, come deciso.


## 2026-12-07 — Fase 3, pezzo 4: prova end-to-end 16r (Task 10)

Sezione 16r di `packaging/test/in-container-test.sh` con i 20 casi della spec §21 più sei
controlli dei revisori: REFER da un interno «obbligatoria», interno chiuso, trunk TLS che non
scende su UDP, chiave 0600 letta da Asterisk, spegnimento che riavvia Asterisk (PID e istante
d'avvio cambiati), nome `sys_secure` nei documenti. Strumento: `packaging/test/sipp/tlsphone.py`
(python3 con `ssl` e `pylibsrtp`, perché SIPp 3.6.1 non ha il TLS), con `run.sh py`, `pystart`
e `put-file`. Esito: debian-12 verde, 3241 verifiche (306 della 16r); alpine-3.22 non
eseguita, rinviata alla fine della Fase 3. Nessun difetto del prodotto trovato.

Cose imparate dalla prova reale:
- A TLS spento il gestore ha già letto il certificato del pannello: `source` è `panel` e
  `active` è valorizzato anche con `enabled: false`.
- `pjsip show contacts` tronca l'URI a «;transpo»: il contatto TLS si riconosce dalla
  connessione stabilita sulla 5061.
- Il contatto di un interno registrato su TLS sparisce quando il telefono chiude la connessione.
- Dopo un rinnovo l'handshake mostra il certificato nuovo con qualche secondo di ritardo.
- Un interno chiuso (senza auth né aor) riceve 401 da Asterisk su REGISTER e INVITE e non è mai
  ammesso; la spec scriveva 403. Asterisk toglie auth e aors dell'endpoint solo dopo la ricarica.
- Con TLS 1.3 l'handshake con un certificato di un'altra CA finisce lato operatore prima che
  Asterisk chiuda: la prova è nessun INVITE arrivato e 503 al chiamante.
- Il controllo 16 avvisa già con 2 giorni alla scadenza: i certificati di rinnovo del test durano 60 giorni.

Limiti: nessun telefono fisico; SRTP provato come deciso dal Task 1; le parti **[ASSUNZIONE]**
del Task 1 sui produttori restano da confermare su hardware. Ruling del piano: 7 (la 16r dentro
la `direct_tls` della 16o), 3 (suite nuove) e 8 (nessuna ondata finale pianificata).

## 2026-12-07 — Fase 3, pezzo 5: prova end-to-end 16s (Task 7)

Sezione 16s di `packaging/test/in-container-test.sh` con i 17 casi della spec §20: spento di
default, accensione (6969 del processo `yggdrasil`, `CapEff` a zero, unità e `pjsip.conf`
invariati), file del telefono con tftp-hpa, curl, busybox e python3 (opzioni, OACK, file comune e
Poly), rete non fidata, token e nomi, configurazione cifrata (ERROR 2), sola lettura e TID
sbagliato, firmware con il semaforo condiviso, reti del tenant, porta 6970 e reindirizzamento
della 69 con una tabella nftables `inet ygg_tftp`, permessi, pannello e TUI, controllo 17,
backup, segreti e spegnimento. Strumenti nuovi: `run.sh tftp-get` (tftp-hpa, curl e il tftp di
busybox nel container SIPp) e `packaging/test/sipp/tftpclient.py` (opzioni a piacere, WRQ, TID
sbagliato). Esito: debian-12 verde con `E2E_SECTIONS=16s` (818 verifiche in tutto, 212 della
16s, 5 min 14 s); alpine-3.22 e la suite intera rinviate alla fine della Fase 3. Nessun difetto
del prodotto trovato. Il controllo 16m di `check-security` passa da 16 a 17 controlli.

Cose imparate dalla prova reale:
- `last_fetch` non si riscrive se IP e file non cambiano: i riferimenti in HTTPS si prendono dal
  container `alt`, così il primo scaricamento in TFTP dal container dei telefoni lo riscrive.
- I riferimenti in HTTPS si chiedono senza User-Agent, come il TFTP: lo stato del firmware e la
  linea del firmware dipendono dalla versione che il telefono dichiara.
- Il tetto di 4 trasferimenti per IP impedisce di arrivare al semaforo dei firmware (16) da un
  solo IP: la prova gira nel container del sistema con sorgenti 127.0.0.1-5.
- tftp-hpa chiede `netascii` e converte i byte: per i firmware serve `-m binary`.
- Il container del sistema in prova gira già con `--privileged`, quindi ha `NET_ADMIN` per la
  regola nftables del caso 12: `install-test.sh` non cambia; `nftables` entra nelle immagini di
  test.
- Un interno ha un solo telefono registrabile: il Poly ha il suo interno (409 «L'interno ha già
  tutti i telefoni»).
- La CLI di `check-security` non vede il listener (gira in un altro processo): l'errore con la
  porta occupata si legge dalla REST `/platform/security/check`.
- Un `PUT` con corpo JSON a una rotta di piattaforma con la sessione del tenant ha dato 000 (curl
  senza risposta): come nella 16r il rifiuto si prova con il corpo di un form.

Limiti: nessun telefono fisico; i valori DHCP con `assumption` restano da confermare su
hardware; con più indirizzi sull'host la risposta esce dall'indirizzo scelto dal routing.
Plug-and-Play SIP nel backlog della Fase 11 (motivo e strada senza patch nel Task 1, §2).
Ruling del piano: 6 (la 16s dentro la `direct_tls` della 16o, `NET_ADMIN` solo al sistema in
prova), 3 (suite nuove e client reali solo nella 16s) e 8 (nessuna ondata finale pianificata).

## 2026-12-08 — Fase 3, pezzo 6: prova end-to-end 16t (Task 8)

Sezione 16t dopo la «16o (fine)»: interni 176 e 177, DID 0612000176 e 0612000177, rotte `ct16t`,
`ct16t2` e `ct16tu`; ruoli e utenti di prova creati da `install-test.sh` (`rubrica-ruoli`,
`rubrica-seed`); scenario SIPp `contacts16t/call-from.xml` e `run.sh invite-from` e
`invite-time` per leggere sul telefono il nome e l'istante dell'INVITE. I 23 casi della spec §19:
seed, CRUD, permessi, ricerca, anteprima e tutto-o-niente, importazione «aggiungi» (Windows-1252,
ID, pagine), esportazione e ritorno, «sostituisci», limiti, nome in entrata (anche con regola
d'orario verso 177, una sola richiesta con `d=extension:177`), forme internazionali, opzioni,
numero sconosciuto, duplicati, caratteri, guasto, listener, configurazione invariata, registro,
Paese, isolamento, pannello e TUI, backup, riservatezza. Esito: debian-12 verde con
`E2E_SECTIONS=16t` (692 verifiche in tutto, 280 della 16t, 4 min 46 s); alpine-3.22 e la suite
intera rinviate alla fine della Fase 3. Latenza misurata: l'INVITE al telefono arriva 7 ms dopo
quello al PBX con il nome trovato e 6 ms con il listener irraggiungibile (la ricerca sui 20 000
contatti si misura nei test del Task 3). Il controllo 16m di `check-security` non cambia (17).

Cose imparate dalla prova reale:
- La riscrittura di `YGG_LOOKUP` ogni 30 s può rimettere l'indirizzo vero fra l'impostazione e la
  chiamata: le prove con l'inoltratore e con la porta chiusa si ripetono fino a 3 volte.
- Un'anteprima con errori riporta in `created` quanti contatti si creerebbero: non è zero.
- Il filtro per numero del registro non trova il DID scritto per intero: la prova legge la prima
  pagina senza filtro.
- Le versioni di migrazione sono `Long` in mongosh: si convertono con `Number` prima di ordinarle.
- Due volte su otto la prova si è fermata prima della 16t (wizard di setup e trunk `reg` della
  16c, stato 000): ritentata, senza relazione con la rubrica.

Difetto trovato (da decidere): `contacts_export_path` della TUI scrive in
`/srv/yggdrasil-import/<tenant>/`, ma l'unità ha `ProtectSystem=strict` con
`ReadWritePaths=/var/lib/yggdrasil /etc/yggdrasil/asterisk /var/log/yggdrasil` e `install.sh` crea la
cartella `root:yggdrasil` 0750: l'esportazione non può riuscire sotto systemd. La 16t fissa
l'errore chiaro sul campo file. Strade: spostare l'esportazione sotto `/var/lib/yggdrasil` o dare
al servizio una cartella scrivibile.

Risolto (Task 10 del piano): l'esportazione scrive in `/var/lib/yggdrasil/exports/<tenant>/`
(cartelle `0700` create dal servizio, file `0600`, pulizia notturna dopo 7 giorni), dentro
`ReadWritePaths` con systemd e scrivibile anche con OpenRC. Il codice ci scriveva già dal commit
`20e6ccf`, ma la 16t aspettava ancora l'errore (e su alpine falliva perché la scrittura riusciva). La risposta della TUI porta anche il percorso completo (`path`), che la
schermata mostra. La 16t ora controlla che l'esportazione riesca (percorso, `yggdrasil:yggdrasil`
0600, intestazione, una riga per contatto) e toglie il file; la sezione 21 controlla i permessi
di `/var/lib/yggdrasil/exports`.

Limiti: nessun telefono fisico; vCard, Google e Outlook nel backlog; nome solo in entrata;
verbosità di Asterisk da non alzare a 3 o più in produzione, perché mostra la chiave del listener
(vincolo 6). Ruling del piano: 8 (la 16t dopo la «16o (fine)» con interni e DID propri), 1 (prove
preliminari come cancello), 9 (i `Gosub` per ramo già scritti) e 10 (nessuna ondata finale
pianificata).

**Chiusura del pezzo 6 (2026-12-08).** Riallineato al nuovo processo di test (un binario per
crate, nextest, pool MongoDB). Giro completo finale: debian-12 verde con 3747 verifiche,
alpine-3.22 verde con 3749 verifiche; suite della workspace 3307 test verdi. Difetti trovati
dai giri completi e corretti:
- esportazione della rubrica dalla TUI: la 16t fissava ancora il vecchio «limite noto», mentre
  il servizio scrive già in `/var/lib/yggdrasil/exports/<slug>/` (cartella `0700`, file `0600`);
  ora la risposta porta anche il percorso completo, che la TUI mostra (Task 10);
- configurazione generata dipendente dall'ordine naturale di MongoDB: interni, code e trunk si
  leggevano senza ordinamento, e il ripristino del tenant della 16t li riscriveva in un altro
  ordine, cambiando `extensions.conf`. Ora `list_extensions`, `list_queues` e `list_trunks`
  ordinano per `_id`, con una prova che reinserisce i documenti al contrario;
- prove end-to-end: le migrazioni attese si cercano fra quelle registrate e non come ultima;
  la 16r aspetta la 5061 dopo il cambio di certificato del caso 18 (la ricarica ricrea il
  trasporto TLS, spec §6.2 del pezzo 4); la 16t stampa il diff di `extensions.conf` se il
  confronto finale non torna.
Ambiente: su alpine serve un `age` statico (`YGGDRASIL_AGE_DIR`), e l'archivio di Asterisk
va collegato nei worktree.

## 2026-12-08 — Fase 3, pezzo 7: prova end-to-end 16u (Task 7)

Sezione 16u subito dopo la 16t, con la sola 16c come dipendenza: interni 178 e 179 (porte 5178 e
5179), 180 (postazione) e 181 (creato e cancellato nel caso 18), ring group `rg16u`, orario
`pc16usempre`, rotte `ct16u`, `ct16u2` (con la regola d'orario verso 178) e `ct16u3` (verso il
ring group) sui DID 0612000178-0612000180; utenti `pc178` e `pc179` senza ruoli e
`pc16u-registro` creati con l'operazione `personali-utenti` di `install-test.sh`. I 23 casi della
spec §18: migrazione 19, accesso senza moduli, legame, CRUD e isolamento fra utenti,
l'amministratore non legge, nome personale prima di quello condiviso (solo personale, scelta
spenta, ring group, regola d'orario con una sola ricerca, opzioni del tenant), registro e
chiamate attive, configurazione invariata, limiti, CSV, «cancella tutti», interno cancellato,
utente rimosso con pulizia al riavvio, backup e ripristino, pannello e TUI, isolamento fra
tenant, riservatezza. Ordine 1-12, 14, 13, 15-23 (il caso 13 vuole zero contatti condivisi).

Esito finale (2026-12-08): giro completo su debian-12 verde con 4051 verifiche, su alpine-3.22
verde con 4053 verifiche; suite della workspace 3393 test verdi. Il controllo 16m di
`check-security` non cambia (17) e il seed delle ACL resta alla versione 8.

Difetti trovati dai giri completi e corretti (il codice del servizio era giusto tranne che nel
primo; gli altri erano nelle prove, quasi tutti nello script della 16u):
- ordine dei controlli del legame: «utente già legato a un altro interno» va controllato prima
  di «interno già legato a un altro utente»; una regressione l'aveva invertito, ripristinato;
- il test del protocollo della TUI contava ancora le operazioni di prima: ora sono 201;
- il ruolo di `pc16u-registro` ha anche Contacts: Lettura, perché senza il registro nasconde
  l'id del contatto (comportamento voluto, spec del pezzo 6, §11);
- prima del confronto finale di `extensions.conf` la 16u rimette nome e opzioni di 178: il nome
  è nel dialplan con `CALLERID(name)` e `max_devices` nei passi di `YGG_DIAL`;
- il contatto personale nel backup si cerca per nome, cognome ed email, che nel BSON sono campi
  separati;
- l'elenco degli utenti legabili si controlla solo su `pc178` e `pc179`;
- la 16u fa un'importazione vera e una cancellazione multipla vera per trovare in audit
  `personal_contacts.import` e `personal_contacts.delete`: il servizio non registra le
  anteprime né le cancellazioni vuote.
Più le correzioni comuni portate dal pezzo 6: ordine stabile di interni, code e trunk (per
`_id`), migrazioni attese cercate fra quelle registrate e non come ultima, attesa della 5061
nella 16r dopo il cambio di certificato del caso 18.

Limiti: nessun telefono fisico; il nome personale si cerca solo quando la destinazione della
rotta (o della regola d'orario) è un interno: ring group, code e IVR usano la rubrica condivisa;
il nome segue la chiamata (cellulare, follow-me, filtro segretaria, trasferimenti, `.txt` della
segreteria); chi gestisce server, database e backup legge tutto; la gestione degli utenti non
esiste, gli utenti oltre al primo si creano ancora in MongoDB.

Ruling del piano: 1 (nessun task di prova preliminare: la prova del pezzo 6 copre Asterisk), 2
(riallineamento su `develop` con i pezzi 4, 5 e 6 prima del Task 1), 3 (dominio da solo prima
del parallelo: un solo filtro per proprietario), 4 (Task 3 e 4 in parallelo su file separati,
effetto combinato provato nel caso 13 della 16u), 5 (snapshot del `Gosub` aggiornati uno per
uno nel Task 4), 6 (test d'origine `no_raw_personal_collection_access`), 7 (suite nuove e solo
test nuovi in fondo a quelle esistenti), 8 (16u subito dopo la 16t con interni 178-181 e DID
propri) e 9 (nessuna ondata finale pianificata).

## 2026-12-08 — Fase 3, pezzo 8: prova end-to-end 16v (Task 8) e chiusura della Fase 3

Sezione 16v dopo la 16u e prima dei controlli finali, con la sola 16c come dipendenza: la «16o
(fine)» rimette `direct_http`, quindi la 16v rifà da sé certificato, CA ai container SIPp,
`direct_tls` e provisioning di piattaforma, e alla fine rimette `config.toml`. Interni 161
(legato a `pd161`), 162 (nome ostile) e 163 (postazione, porta 5163); utenti `pd161` e
`dv16v-tecnico` creati con l'operazione `directory-utenti` di `install-test.sh`; sei telefoni
(Yealink T54W e Snom D785 su 161, Grandstream GRP2614, Fanvil X4U e Poly VVX 450 su 162, Yealink
T46U sulla postazione); rubrica con «Centralino Bianchi», «Bureau Dupont» e 60 contatti
«Prova16v NN», contatto personale «Studio Verdi». I file si validano nel container SIPp con
`packaging/test/sipp/directory16v.py` contro gli esempi del Task 1. I 27 casi della spec §19,
nell'ordine 1-14, 18, 15, 16, 17, 19-23, 25-27, 24. Scostamenti annotati in testa alla sezione:
SHA-256 del caso 2 preso senza il documento delle impostazioni (non c'è un binario del pezzo 7
da confrontare); Fanvil senza chiavi nel file (vincolo 13 del Task 1); ricerca provata sul
minibrowser Snom e sul JSON perché Yealink non fa ricerche remote (vincolo 1); maschera Snom con
`InputToken` (vincolo 6).

Esito finale (2026-12-08): giro completo su debian-12 verde con 4448 verifiche, su alpine-3.22
verde con 4450 verifiche (397 della 16v su entrambi); suite della workspace 3477 test verdi. Il
controllo 16m di `check-security` non cambia (17) e il seed delle ACL resta alla versione 8.

Difetti trovati e corretti:
- codice: il profilo d'esempio con cui si validano i template non aveva gli URL della directory,
  e un file «Aggiunte» con `{{ directory.json_url }}` riceveva 422 «variabile non definita»
  (spec §12.4); ora, con la directory accesa, il profilo d'esempio ha gli URL degli elenchi
  accesi (test `template_validation_sees_directory_variables`);
- pannello: i Badge Success, Warning e Info non avevano colori in nessun tema (token mancanti in
  `crates/yggdrasil-ui/style/main.css`); i Badge dello scaricamento sono ora con la maiuscola
  («Tagliata», «Ricerca», «Invariata»); screenshot chiaro e scuro controllati;
- script 16v: `last_directory` si scrive al più una volta al minuto per IP e file, quindi lo
  scaricamento del Fanvil dopo l'accensione si annota da un IP diverso; `phone_directory` assente
  in `GET /me` vale spenta (il servizio non scrive la scelta spenta);
- il test del protocollo della TUI contava ancora le operazioni di prima: ora sono 203.
Più le correzioni comuni portate dai pezzi 6 e 7: ordine stabile di interni, code e trunk,
migrazioni attese cercate fra quelle registrate, attesa della 5061 nella 16r.

Limiti: nessun telefono fisico; le parti **[ASSUNZIONE]** dei formati (prove preliminari) vanno
confermate su hardware; chi ha token e MAC di un telefono legge quello che legge il telefono,
compresi i personali concessi (l'utente vede l'IP dell'ultimo scaricamento; mTLS nel backlog
della Fase 11); niente personali sulle postazioni e sulle linee oltre la prima.

Ruling del piano: 1 (Task 1 come ricerca sulla documentazione con file d'esempio che diventano
oracoli dei test), 2 (Task 1 prima del riallineamento, Task 2 dopo i merge dei pezzi 4-7), 3
(dominio e formati in parallelo su file separati, incastro provato nel Task 5), 4 (un solo task
server per rotta, `decide`, REST, `/me` e TFTP), 5 (nessuno snapshot esistente cambia: la
directory spenta lascia i file identici), 6 (suite nuove `directory_store`, `directory_formats`,
`directory_http` e solo test nuovi in fondo alle esistenti), 7 (chiusura della Fase 3 nel Task 8,
con l'esito della 16v) e 8 (nessuna ondata finale pianificata).

**Fase 3 chiusa.** Gli otto pezzi coprono i cinque criteri d'uscita della scomposizione (tabella
in `docs/roadmap.md`, «Fase 3 chiusa»), con le eccezioni dichiarate: contatti personali non
nella TUI, utenti oltre al primo in MongoDB, personali non sulle postazioni, Plug-and-Play nella
Fase 11, nessun telefono fisico. La lista delle prove a mano su hardware per il report del
mattino è nella stessa voce della roadmap.

## 2026-12-09 — Fase 4, pezzo 1: utenti e ruoli, scheletro della v1; prova end-to-end f4a (Task 7)

Pezzo 1 della Fase 4 (spec `docs/superpowers/specs/2026-12-08-phase4-users-roles-design.md`,
piano `docs/superpowers/plans/2026-12-08-phase4-users-roles.md`) completato sul branch
`feat/phase4-users-roles`. Task 1: modello di utenti e ruoli, modulo `Users` con il seed 9,
migrazione 3 degli utenti, cookie `<slug>.<token>` e controlli comuni di sessione (utente
attivo, sessione limitata con `PASSWORD_CHANGE_ROUTES`). Task 2: regole di concessione in
`services::users` e `services::roles`, con l'ultimo gestore protetto da un blocco per tenant
(`user_admin_lock`, il pool di test non ha replica set e quindi niente transazioni). Task 3:
scheletro della v1 (errore unico, cursore, estrattore con `Yggdrasil-Tenant`, OpenAPI 3.1).
Task 4: rotte v1 di utenti, ruoli, catalogo dei moduli, `me` e piattaforma da `V1_ROUTES`.
Task 5: pannello (`/{t}/admin/users`, `/{t}/admin/roles`, `/{t}/password`, pagina «Tenant»
della piattaforma). Task 6: TUI con le stesse operazioni.

Task 7: sezione `f4a` dopo la 16v e prima dei controlli finali, con la sola 16c come dipendenza
(`[f4a]=16c` in `e2e_select`). Login propri di `mrossi` e della piattaforma; tutto dalla v1 con
`curl` salvo interni e contatti personali (REST di oggi), la TUI e due operazioni nuove di
`install-test.sh` per MongoDB (`f4a-stato`, `f4a-audit`). Interno 147, utenti `operatore`,
`legato-f4a`, `riserbo-f4a`, ruolo `centralinista`. I casi 1-11 della spec §17 in 135 verifiche,
nell'ordine 1-9, 11, pulizia (409 `in_use` sul ruolo assegnato) e 10 per ultimo. Diagnostica
stampata prima di ogni controllo, con `generated_password` oscurata; nessuna password né cookie
nel log del test.

Scostamenti dalla spec, annotati in testa alla sezione:
- caso 7: chi agisce con `Users: Scrittura` propria è lui stesso un gestore attivo e su di sé
  riceve 403 (§6.4), quindi dal tenant `last_user_manager` non si raggiunge; il 409 si prova con
  la piattaforma (§6.5 vale anche per lei) che toglie i ruoli all'unico gestore di beta;
- caso 8: la piattaforma reimposta la password di `mrossi` di acme con una password scelta;
  `mrossi` rientra con la sessione limitata e rimette `password123`, che le sezioni successive e
  la TUI usano;
- caso 9: «extensions.conf coerente» è lo SHA-256 (senza la data) uguale a quello di prima del
  legame (il legame lo cambia, la cancellazione lo riporta).

Difetti trovati dalla prova: solo negli script, nessuno nel codice. Nella f4a il corpo di
`GET /api/v1/me` ha i campi dell'utente in cima (`#[serde(flatten)]`) e
`DELETE /{t}/extensions/{n}` risponde 200. Nella 16n il giro completo falliva sul confronto di
`tenant_beta` dopo il ripristino completo a freddo: dal pezzo 1 il login scrive `last_login_at`
(spec §7.1) e la 16n rifaceva il login dell'amministratore di beta prima della fotografia; ora
la fotografia di beta si prende subito dopo la ripartenza, prima dei login (comportamento
voluto, non una regressione del ripristino). La 16t, la 16u e la 16v controllavano che il seed delle ACL
finisse alla versione 8: ora finisce alla 9 (modulo `Users`, cambio voluto del pezzo), e i tre
controlli chiedono la 8 seguita dalla 9.

Esito: f4a da sola verde su debian-12 (547 verifiche) e alpine-3.22 (549), 135 della f4a su
entrambi; giro completo verde su debian-12 con 4584 verifiche e su alpine-3.22 con 4585, le 16x
invariate; suite della workspace (`packaging/dev/test.sh --all`) 3600 test verdi.

Limiti: il Bearer per le applicazioni arriva nel pezzo 2; le altre risorse restano sulla REST di
oggi finché i pezzi di migrazione non le portano nella v1; minori rinviati alla Fase 11 nel
ledger del piano (`.superpowers/sdd/2026-12-08-phase4-users-roles/progress.md`).

## 2026-12-09 — Fase 4, pezzo 2: applicazioni, token e prime risorse della v1; prova end-to-end f4b (Task 10)

Pezzo 2 della Fase 4 (spec `docs/superpowers/specs/2026-12-09-phase4-apps-tokens-design.md`,
piano `docs/superpowers/plans/2026-12-09-phase4-apps-tokens.md`) completato sul branch
`feat/phase4-apps-tokens`. Task 1: modulo `Applications` con il seed 10 (`Module::ALL` a 20),
migrazione 4 degli utenti (`applications`, `app_tokens`), forma del token
`yggt_<slug>_<id>_<segreto>` con lo SHA-256 del segreto confrontato a tempo costante,
`V1Caller` e `V1User`, inventario `PanelRoute`. Task 2: regole delle applicazioni in
`services::applications` (nessuna scalata, `Users` e `Applications` mai concessi, 100
applicazioni e 5 token attivi, limiti dentro il blocco del tenant di `services::users`) e
secchielli per token in `services::api_limits`. Task 3: pagine a cursore di rubrica, personali e
storico accanto a quelle a numero, servizio `services::active_calls` con i numeri esterni
mascherati senza `PersonalData: Lettura`. Task 4: ingresso Bearer della v1 (401 con
`WWW-Authenticate: Bearer`, codici `token_expired`, `token_revoked`, `application_disabled`
solo con il segreto giusto, 429 `rate_limited` con `Retry-After`, token sbagliati contati dalla
regola `web_login` con sorgente `api`) e API delle applicazioni con `GET /api/v1/credential`.
Task 5: rubrica, contatti e scelte personali nella v1, REST vecchia tolta, cinque rotte interne
del pannello in `panel_files.rs`. Task 6: storico (istanti RFC 3339, cursore, dettaglio, export)
e chiamate attive del tenant e della piattaforma nella v1. Task 7: pagine «Applicazioni» e
scheda con i token nel pannello. Task 8: applicazioni e token nella TUI. Task 9: sezioni 16c,
16r, 16t, 16u, 16v e f4a convertite alla v1 con gli stessi controlli (la 16l resta sul link del
pannello).

Task 10: sezione `f4b` dopo la f4a con la sola 16c come dipendenza (`[f4b]=16c`), operazione
`f4b-registri` di `install-test.sh` per audit e `app_tokens`. Casi 1-10 della spec §18 nell'ordine
0-7, 9, 8, 10a, pulizia, 10; il token passa a `curl` da un file d'intestazioni e non compare mai
nel log (`f4b_show` oscura `value`, password e token interi). Scostamenti annotati in testa alla
sezione: la chiamata del caso 3 è dal provider al nuovo interno 148 (chiamante esterno da
mascherare); il blocco del caso 8 parte da `$PBX_IP` con `behind_proxy` acceso per breve tempo,
come la 16m; l'elenco del caso 9 si legge dalla server function della pagina.

Difetti trovati dalla prova e dalle revisioni: nella f4b la raffica del caso 7 partiva con il
secchiello non ancora pieno dopo la riattivazione del caso 6 (59 risposte 200 invece di 60): ora
aspetta 7 s (difetto della prova); la 16t non controllava la seconda pagina seguendo
`next_cursor`; la revisione finale ha portato a 400 `validation` su `cursor` ogni cursore
illeggibile della v1 (prima alcune rotte davano 422) e ha provato che le server function
ignorano il Bearer. Il seed delle ACL finisce alla versione 10: i controlli di 16t, 16u e 16v
chiedono 8, 9 e 10.
Nel giro completo la 16l (instabile sotto carico) e la sezione TLS della 16r, con i controlli
`calls_count_is` cambiati nel Task 9, passano al primo colpo su entrambi i sistemi (317 e 311
verifiche); nessun token intero nei log dell'host.

Esito: f4b da sola verde su debian-12 (599 verifiche) e alpine-3.22 (601), 187 della f4b su
entrambi; giro completo verde su debian-12 con 4772 verifiche e su alpine-3.22 con 4773;
suite della workspace (`packaging/dev/test.sh --all`) 3728 test verdi, 1 saltato. Screenshot del pannello delle
applicazioni (elenco, nuova, scheda, token creato) chiari e scuri a 1440 e 390 controllati sulla
demo aggiornata alla release del branch, senza correzioni.

Limiti: token personali degli utenti nel pezzo 10, comandi sulle chiamate nel pezzo 5, eventi
WebSocket nel pezzo 3; limiti di frequenza fissi (60 con 10 al secondo) e in memoria, azzerati
al riavvio; la soglia dei token sbagliati è quella dei login del pannello (`web_login`); un token
revocato dopo un backup torna valido dopo il ripristino e va revocato di nuovo; le altre risorse
restano sulla REST di oggi finché i pezzi 7 e 8 non le portano nella v1.

## 2026-12-09 — Fase 4, pezzo 3: eventi in tempo reale (WebSocket); prova end-to-end f4c (Task 7)

Pezzo 3 della Fase 4 (spec `docs/superpowers/specs/2026-12-10-phase4-events-design.md`, piano
`docs/superpowers/plans/2026-12-10-phase4-events.md`) completato sul branch
`feat/phase4-events`. Task 1: varianti `ChannelHold`, `ChannelUnhold` ed `EndpointStateChange`
di `AriCallEvent`, ignorate dal collettore del registro e dallo specchio delle postazioni;
`Collector::peek` (istantanea non distruttiva di una chiamata aperta) e `call_of_channel`;
modulo `events` con catalogo di otto tipi, busta e dati, `EventBus` in `ServicesShared` (canale
`broadcast`, finestra di ripresa per tenant, istantanea). Task 2: `CallTracker` puro con un
`Collector` suo, risoluzione con `to_record` e `censor` dello storico in due viste e tempo
massimo di 2 s, diramazione `events::fan_out` fra registro chiamate e inseguitore in
`lifecycle.rs`. Task 3: `ExtensionTracker` puro, stato degli interni dai canali dell'endpoint
e dalla registrazione, rilettura degli interni a ogni connessione ad ARI, ogni 60 s e su un
endpoint sconosciuto (al più ogni 10 s). Task 4: `GET /api/v1/events` con i tre modi della
credenziale, sottoscrizione, istantanea e consegna; `GET /api/v1/events/types`; rotte e schemi
nell'OpenAPI, due `SelfRoute`. Task 5: ripresa, heartbeat, limiti delle connessioni e dei
messaggi, rilettura della credenziale ogni 30 s e subito su avviso
(`EventBus::credentials_changed` da `services::applications`), chiusura alla scadenza del token.
Task 6: sezione `f4c` dopo la f4b con la sola 16c come dipendenza (`[f4c]=16c`), client
`/root/f4c-ws.py` con la sola libreria standard, scenario SIPp `uas-hold.xml`; casi 1-13 della
spec §15; scostamenti annotati in testa alla sezione.

Decisioni (ruling del registro del pezzo):
- Ruling: `peek` e le varianti ARI nel Task 1 insieme al bus, così i tre task paralleli partono
  dagli stessi tipi; il Task 1 tocca il registro chiamate solo con aggiunte, provate dai suoi
  test invariati.
- Ruling: Task 2 nel checkout principale e Task 4 in un worktree a parte, in parallelo; Task 3
  dopo il Task 2. Al più due worktree che compilano insieme.
- Ruling: `fan_out` non ascolta lo spegnimento e finisce quando il canale d'ingresso si chiude
  (deroga alla firma del brief): il registro chiamate non deve cambiare comportamento allo
  spegnimento.
- Ruling: pubblicazione di un evento e modifica dell'istantanea atomiche nel bus
  (`TenantEvent.snapshot`), dopo che la revisione del Task 4 ha visto un secondo `subscribe`
  perdere eventi e `Snapshot.seq` non atomico con `publish`.
- Ruling: la §10.7 della spec vince sulla §10.2: il motivo di chiusura è solo il codice.
- Ruling: tempo massimo di 10 s per ogni scrittura sul socket (`ProtocolTimings.write`), e
  abbandono senza chiusura: senza, un client fermo bloccava i timer e teneva il posto.
- Ruling: la consultazione assorbita da un trasferimento assistito e una chiamata il cui
  `call.ended` non si risolve entro 2 s escono dall'istantanea senza `call.ended`: chiuso con
  la documentazione (spec §6.3, README); il client si riallinea con l'istantanea alla
  riconnessione o al `subscribe`. Un evento vero va nel backlog della Fase 11 (per la
  consultazione assorbita non c'è nemmeno un record dello storico).
- L'attesa non è stata spostata al pezzo 4 (Ruling 9 della spec): Asterisk 22.11 pubblica
  `ChannelHold`/`ChannelUnhold` anche per i canali fuori da Stasis, e la f4c lo prova con
  `party` 149 su entrambi i sistemi.

Due comportamenti di Asterisk 22.11 trovati dalla f4c, con un fix del server ciascuno:
- alla REGISTER di un telefono (qualify spento) Asterisk manda solo `PeerStatusChange`
  (`Reachable`) e `ContactStatusChange` (`NonQualified`), con lo stato nel campo `endpoint`, e
  mai `EndpointStateChange`: la registrazione diventava `extension.state` solo alla rilettura
  di 60 s. Ora `yggdrasil-ari` traduce i due eventi in `EndpointStateChange`. Il campo `peer` di
  `PeerStatusChange` non è un canale: tipizzato come `AriChannel` faceva fallire la lettura
  dell'intero evento, e ora si legge come canale solo per `Dial` (test
  `peer_and_contact_status_carry_endpoint_state`);
- nel trasferimento cieco con REFER Asterisk manda un `ChannelUnhold` spurio al canale di chi
  trasferisce, che non era in attesa: il client vedeva `call.resumed` prima di
  `call.transferred`. Ora l'inseguitore tiene i canali in attesa di ogni chiamata e manda
  `call.resumed` solo per un canale in attesa (test `unhold_without_hold_is_ignored`); la f4c
  controlla che nel trasferimento non ci siano `call.held` né `call.resumed`.

Altri difetti trovati dalle prove e dalle revisioni: la f4a confrontava l'elenco esatto delle
rotte dell'OpenAPI e falliva sulle due rotte nuove degli eventi, che ora esclude per percorso
esatto (le prova la f4c); lo spegnimento non interrompeva una lettura lenta di MongoDB o di ARI
nel ciclo dello stato degli interni (`lifecycle::clean_shutdown_stops_both_subsystems_successfully`
andava oltre il tempo massimo).

`tokio-tungstenite` (già nel `Cargo.lock` tramite axum e `yggdrasil-ari`, stessa versione) è
diventato una dipendenza normale del server, non più solo di sviluppo: il lettore del WebSocket
ricava la chiusura 1009 dall'errore `Capacity` di tungstenite.

Corsa ereditata, non introdotta dal pezzo: allo spegnimento il registro chiamate svuota il suo
canale con `try_recv` (`cdr/writer.rs`): prende solo gli eventi già in coda, e quelli ancora in
viaggio a monte (postazioni, diramazione) possono andare persi. La diramazione non la peggiora (finisce solo quando il canale d'ingresso si chiude); la soluzione è
che il registro esca a `recv() == None`. Va nel backlog della Fase 11.

Backlog della Fase 11 dalla revisione finale: evento per le chiamate che escono dall'istantanea
senza `call.ended`; `live_calls` senza limite; chiusura 1011 su un errore transitorio di MongoDB
durante la rilettura della credenziale; un test con il boot vuoto in `bus.rs`; finestre di
ripresa dei tenant fermi potate solo a `publish` e alla lettura; `at` vuoto su un istante fuori
intervallo; `open_full`/`open_masked` ridondanti; doppia rilettura degli interni all'avvio;
`unknown_reloads` mai ripulita; `now_ms` duplicato; commento lungo in `lifecycle.rs`; test
`second_subscribe_keeps_queued_events` e `stalled_writer_frees_slot` legati ai tempi; circa 400
query per avviso con 200 connessioni (accettato dalla §10.6); un client che scrive a gocce sotto
i 10 s per scrittura tiene il task; caso 10 della f4c (ripresa) vicino al caso 5; caso 13 della
f4c debole (il modulo scrive solo in caso di errore); limite di 256 connessioni in attesa di
`auth` senza limite per IP; corsa del registro allo spegnimento (sopra).

Esito: f4c 117 verifiche su debian-12 e su alpine-3.22; giro completo verde su
debian-12 con 4889 verifiche e su alpine-3.22 con 4890; suite della workspace
(`packaging/dev/test.sh --all`) 3842 test verdi (1 saltato). Il primo giro completo di alpine-3.22, in parallelo
con quello di debian-12, è fallito nella 16i su un controllo a tempo che non tocca gli eventi
(«operatore sparito da Asterisk e da AstDB: la copia lo rimette in coda entro 40 s»,
allineamento `sync_tenant` delle code); il secondo giro è passato intero. Lo stesso controllo
non era mai fallito prima: da tenere d'occhio con la 16l fra quelli sensibili al carico.

Limiti: la coda `broadcast` da 4096 è una sola per tutti i tenant, e un tenant molto rumoroso
può portare a 4410 `lagged` i client lenti degli altri; con `*` un tipo che diventa permesso
dopo il `subscribe` non entra da solo; un tenant appena creato entra negli eventi di stato degli
interni entro 60 s; finestra di ripresa, istantanee e contatori in memoria, azzerati al
riavvio; l'attesa fatta dal server e i trasferimenti dall'API arrivano con i pezzi 4 e 5,
webhook nel pezzo 9, Web CTI nel pezzo 11.

## 2026-12-10 — Fase 4, pezzo 4: chiamate degli interni in Stasis; prova end-to-end f4d (Task 7)

Pezzo 4 della Fase 4 (ADR-0005, spec `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`,
piano `docs/superpowers/plans/2026-12-10-phase4-stasis-calls.md`) completato sul branch
`feat/phase4-stasis`. Task 1: prova su Asterisk 22.11 (`packaging/test/sipp/spike-stasis-calls/`,
resoconto `docs/progress/tasks/2026-12-10-prova-stasis-chiamate.md`), nove coppie di fixture
reali delle due strade in `crates/yggdrasil-server/tests/fixtures/cdr/stasis/` e contratti
(`CALLS_APP`, nomi dei context e delle variabili, `LEG_INHERITED_VARS`) in `config_gen.rs`.
Task 2: subroutine `tenant-{slug}-sys_dial` e gamba `tenant-{slug}-sys_dleg` in ogni tenant,
`dial_step` al posto di ogni `Dial(` del generatore (interni, contatti, postazioni, ring group,
follow-me, rotte con i trunk a catena, filtro, ritorno dal parcheggio), `${HANGUPCAUSE}` dopo il
`Dial` diventato `${YGG_DIALCAUSE}`; interprete dei test con `Gosub`, `Return` e `Stasis`
senza server. Task 3: il collettore dello storico tratta le gambe `sys_dleg` come gambe interne,
prende l'interno chiamato da `YGG_SC_ORIGIN` e riconosce i trasferimenti attraverso la gamba;
`cdr_stasis::stasis_path_same_record` ed `events_calls::stasis_path_same_events` sulle nove
coppie. Task 4: `create_channel`, `dial` e `hangup_with_reason` in `yggdrasil-ari`, macchina a
stati pura `calls::session` (nessun I/O). Task 5: applicazione `yggdrasil-calls` (dispatcher,
una sessione per chiamata, runner delle azioni ARI, riconciliazione alla riconnessione,
`CallRegistry` per i pezzi 5 e 11) accanto a `yggdrasil-services` in `lifecycle.rs`. Task 6:
sezione `f4d` (`[f4d]=16c`), scenario SIPp `uas-early.xml` e adattamenti delle 16x alle gambe del
server.

Decisioni (ruling del registro del pezzo):
- Ruling: prova su Asterisk reale prima di ogni riga di codice, con i ripieghi già decisi nella
  spec; nessun ripiego applicato (V1-V7 e V9 realizzabili, V8 e V10 con avvertenza).
- Ruling (V10): ogni `Hangup()` senza argomento raggiungibile da chi chiama dopo il `Gosub`
  diventa `Hangup(${YGG_DIALCAUSE})`, esclusi gli exten `h` e gli hangup handler: senza la causa
  del `Dial` Asterisk chiudeva con 603 al posto di 404 o 486.
- Ruling: `YGG_DIALCAUSE` vuota, non `0`, per la causa 0 e per un esito illeggibile.
- Ruling: le due differenze del record dello storico che vengono da Asterisk (causa 16 invece di
  0 dopo un `Dial()` senza risposta verso la voicemail; squillo di 0 ms invece di 2 ms
  sull'occupato) si accettano e si documentano (spec §9, ADR-0005).
- Ruling: lotti di chiusura eseguiti sempre per intero dal runner, `continue` sempre tentato;
  `DestroyBridge` al posto di `RemoveFromBridge` di chi chiama.
- Ruling: `SHARED(YGG_SC_RESULT)` azzerato dal server dopo lo spegnimento della guardia e, come
  seconda difesa, anche da `sys_dial` a ogni ingresso.
- Ruling: ultima risorsa se il `continue` di chi chiama fallisce due volte: guardia riarmata
  con `TIMEOUT(absolute)=1`, poi chiusura del canale solo se anche questo fallisce.
- Ruling: un esito `ANSWER` chiude chi chiama come il `Dial()` classico senza `g`, nella
  sessione e nella riconciliazione; il server scrive `ANSWER,16` in `SHARED(YGG_SC_RESULT)` alla
  risposta, così una chiamata finita senza esito del `;2` non richiama la destinazione.
- Ruling: `addChannel` della gamba riprovato fino a 20 volte ogni 50 ms su un 422 (sotto).
- Ruling: il server chiude il canale di chi trasferisce dal bridge del server (sotto).
- Ruling: `*1` attraverso la gamba con `EXPORT(${YGG_DIALER},__YGG_REC)` e
  `EXPORT(${YGG_DIALER},__DYNAMIC_FEATURES)` in `sys_recanswer`; `YGG_DIALER` la scrive solo il
  `;2` con il nome del proprio canale.
- Ruling: il tratto a richiesta che resta aperto dopo il trasferimento cieco di chi chiama
  verso una destinazione che registra (16l caso 11) è una differenza accettata (sotto).
- Ruling: 16c caso 2 adattata (la piattaforma vede anche le due gambe `ygg-leg-…`, spec §13); le
  16x chiedono `16d,16f` in testa; 16m con `ari_channels_are` senza le gambe.

Comportamenti di Asterisk 22.11 trovati, oltre a quelli della prova del Task 1:
- `POST /channels/create` risponde prima che il thread del canale metta la gamba in Stasis: un
  `addChannel` subito dopo risponde 422 («Channel not in Stasis application»), circa una
  chiamata su sei nella f4d, mai nello spike in Python (più lento). La chiamata andava al
  `Dial()` classico. Ora il runner riprova il 422 fino a 1 s (la sessione resta sorda per quel
  tempo; uno `sleep` non interrompibile allo spegnimento, al più 50 ms).
- Chi trasferisce alla cieca dal bridge del server resta in Stasis, fermo in `sys_dial`, senza
  `StasisEnd` né `ChannelDestroyed`; con il `Dial()` classico Asterisk lo chiude. Ora il server
  lo chiude alla `StasisStart` con `replace_channel` (un 404 non è un errore).
- `automixmon` (tasto `*1`) avvia `MixMonitor` sull'altro canale del bridge, cioè sul chiamato:
  il tratto a richiesta gira sul chiamato anche in Stasis (V8), e `StopMixMonitor` nel dialplan
  agisce solo sul canale che lo esegue.
- `EXPORT()` è presente in Asterisk 22.11 e scrive una variabile su un altro canale per nome:
  serve a portare `__YGG_REC` e `__DYNAMIC_FEATURES` sul `;2`, che fa il `Dial(…,X)`.
- Dopo il `REFER` di chi chiama il dialogo con il suo telefono lo chiude il `BYE` del telefono:
  che Asterisk aspetti quel `BYE` è una deduzione dal comportamento osservato, non verificata nel
  sorgente.
- `Hangup(0)` scrive `WARNING Invalid cause given to Hangup()` e chiude con 16: per questo
  `YGG_DIALCAUSE` resta vuota con la causa 0.

Differenza accettata (spec §9 e §11, README «Flusso di una chiamata»): se chi chiama ha acceso
il tasto `*1` e trasferisce alla cieca verso una destinazione che registra (16l caso 11, coda
con una regola), Asterisk mette un `Local` al suo posto nel bridge del server e il chiamato resta
nel `Dial` del `;2`; `StopMixMonitor()` di `sys_recstart` e `ygg_recdeny` agiscono sul `Local`.
Il tratto a richiesta resta aperto fino a fine chiamata accanto alla registrazione della coda, e
il `*1` del chiamato dopo il trasferimento non dà il bip d'errore. Nessuna funzione del dialplan
ferma un `MixMonitor` su un altro canale, l'AMI è spento e ARI non ha il comando; si riapre con il
pezzo 5 (trasferimenti dal server) o con un modo di fermare il tratto da ARI.

Esito: f4d 169 verifiche su debian-12 e su alpine-3.22; giro completo verde su
debian-12 con 5055 verifiche e su alpine-3.22 con 5056; suite della workspace
(`packaging/dev/test.sh --all`) 3951 test verdi (1 saltato). Il primo giro completo di debian-12, in parallelo con quello di alpine-3.22, è fallito
nella 16i caso 8b («senza conferma: nessun messaggio ricevuto dal trunk porta il numero del
chiamante», una riga contro zero), mai fallito negli altri giri del pezzo; il secondo giro è passato
intero, con la 16i caso 8c (M-5) verde. Nessun 422 su `addChannel` nei log dei due giri verdi.
Da tenere d'occhio con la 16l e la 16i caso 8c fra i controlli sensibili al carico.

Backlog della Fase 11 dalla revisione finale e dai registri dei task:
- Collettore (`cdr/collector.rs`, ramo `is_server_leg`): il `;2` di una gamba che dopo un
  trasferimento fa un nuovo `Dial` da `sys_dial` usa `YGG_SC_ORIGIN` di chi chiama all'inizio
  invece di `gosub_origins`; oggi senza effetto perché `answered_by` è già fissato. `gosub_origins`
  non è ripulita al `ChannelDestroyed` (vive quanto la chiamata).
- Dialplan (`dial_step`): `${EXTEN}` entra senza filtro come `ARG5` del `Gosub`; con le rotte
  `_0.` può contenere virgole o parentesi, ma l'effetto si ferma all'origine nello storico, che il
  collettore filtra a sole cifre (nessun rischio per `ARG1`-`ARG3`; verificati anche
  `YGG_DIALER`, `YGG_SC_ORIGIN` e `parse_result`).
- Da indagare con la traccia SIP, con priorità perché il controllo riguarda il consenso: la 16i
  caso 8b fallita una volta (una riga col numero del chiamante verso il trunk senza conferma) e la
  16i caso 8c instabile; verificare se succede anche su `develop`.
- Runner: nessun test d'integrazione per gli eventi tardivi e per un hangup fallito; un hangup
  con 404 o 409 andrebbe trattato come riuscito (oggi un `warn` di rumore); il `Transfer` di chi
  chiama mentre la gamba squilla cade nel ramo vuoto della macchina a stati.
- M-4: l'`EXTEN` d'origine passa non filtrato in `ARG5` del `Gosub`; l'effetto è solo nello
  storico, dove il collettore accetta già solo exten di cifre.
- M-5: 16i caso 8c (`P-Asserted-Identity` della rotta) instabile, una volta su quattro su debian.
- Il `;2` di una gamba dopo un trasferimento usa `YGG_SC_ORIGIN` invece di `gosub_origins`
  (oggi senza effetto); `gosub_origins` non viene ripulita su `ChannelDestroyed`.
- La finestra di 50 ms dal primo squillo, con cui il test dello storico confronta gli squilli
  paralleli, può dividere un gruppo.
- Un `;1` `Down` chiuso nella finestra fra la creazione e lo squillo porta al ripiego (accettabile).
- `get_variable` letto prima del ramo `Down` nella riconciliazione (ordine).
- Fine implicita dopo il `Gosub` (autofallthrough) provata solo indirettamente dai codici uguali
  sulle due strade; `YGG_DIALCAUSE` vecchia dopo una `Queue`; trunk senza endpoint non provato in
  Stasis dall'interprete dei test.
- Il cellulare (`mob_`) in Stasis non ha una coppia di fixture (provato dalla f4d caso 4).
- Il `last` vuoto del marcatore `on_demand` attraverso la gamba non ha un controllo dedicato
  nelle 16x.

Limiti: una chiamata servita dal ripiego non si controlla dall'API; con il server fermo ma
connesso la chiamata parte 3 s dopo; due canali `Local` e un bridge in più per chiamata; le code
restano fuori; i comandi (attesa, trasferimento, riaggancio, click-to-call) arrivano con il pezzo
5, la Web CTI con il pezzo 11.

## 2026-12-10 — Fase 4, pezzo 5: comandi sulle chiamate; prova end-to-end f4e (Task 10)

Pezzo 5 della Fase 4 (ADR-0006, spec `docs/superpowers/specs/2026-12-10-phase4-call-commands-design.md`,
piano `docs/superpowers/plans/2026-12-10-phase4-call-commands.md`) completato sul branch
`feat/phase4-call-commands`. Task 1: prova su Asterisk 22.11 (`packaging/test/sipp/spike-call-commands/`,
resoconto `docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`, 156 PASS), dieci fixture
reali in `crates/yggdrasil-server/tests/fixtures/cdr/commands/` e contratti. Task 2: context
`tenant-{slug}-sys_c2cring`, `sys_cmd_{n}`, `sys_cmdtr_{n}` e `sys_cmdas_{n}` per ogni interno
con numero di sole cifre. Task 3: modulo `CallControl` («Controllo delle chiamate») e seed 11
delle ACL, `Module::ALL` a 21. Task 4: `AppOriginate` con `other_channel_id` e `formats`,
`AriClient::user_event`. Task 5: il collettore dello storico e l'inseguitore degli eventi leggono
le gambe nuove e i marcatori `YggStep` (passi `click_to_call` e `transfer`, `call.held`,
`call.resumed`, `call.transferred`). Task 6: macchina a stati pura dei comandi (attesa,
consultazione, cieco, assistito, tono del server, ritorni sugli errori). Task 7: runner,
dispatcher, risoluzione delle parti con `BRIDGEPEER` e riconciliazione delle sessioni con
attesa e consultazione. Task 8: servizio `call_control` con `CallScope` (`All` per la v1, `Only`
per i pezzi 10 e 11), le nove rotte v1, OpenAPI e audit. Task 9: sezione `f4e` (`[f4e]=16c`) e
comando `answer` di `vmphone.py`.

Decisioni (ruling della spec §23 e del registro del pezzo):
- Ruling: due lati nel bridge del server e comandi che spostano solo canali del server; la parte
  di un lato si risolve a ogni comando seguendo `BRIDGEPEER` del `;2` gemello (al più 4 passi).
- Ruling: click-to-call con una gamba d'anello `Local` verso i telefoni dell'interno e una gamba
  verso il numero da `sys_cmdas_{A}`, con la strada controllata da `DIALPLAN_EXISTS` prima dello
  squillo (202 anche senza strada, esito `failed` negli eventi e nello storico).
- Ruling: attesa in un bridge `holding` del server, trasferimenti (anche il cieco) come gambe di
  consultazione del server, marcatori dei comandi come eventi utente ARI `YggStep`.
- Ruling: un'applicazione con `CallControl: Scrittura` agisce su tutti gli interni; `extension`
  obbligatorio nei comandi; attore di `complete`/`cancel` sempre chi ha aperto la consultazione
  (`held_by`).
- Ruling (builder check): chiamate del pezzo 4 registrate già allo squillo (riaggancio anche
  mentre squilla, che interrompe ring group e trunk di riserva); scadenza di 5 s delle richieste,
  comando scaduto scartato, così un 503 vuol dire «non fatto»; REFER durante un comando che
  sostituisce il canale nel suo ruolo.
- Ruling: un errore a metà di un comando riporta allo stato di prima (con `api_resume` in un lotto
  se l'`api_hold` era già partito) o chiude la chiamata.
- Ruling: riconciliazione che riprende chi è in attesa e annulla le consultazioni interrotte; un
  `;1` d'anello rimasto solo si chiude come ogni canale rimasto solo.
- Ruling (revisione finale): interni con numero non di sole cifre senza click-to-call né
  trasferimenti per loro conto (422 su `extension`), coerente con la regola delle parti.
- Ruling: 16l caso 11 resta una differenza accettata, e le registrazioni avviate sul `;2` di una
  gamba seguono la gamba dopo un trasferimento (spec §11.4).

Comportamenti di Asterisk 22.11 trovati (oltre al resoconto del Task 1):
- `POST /channels/create` con `originator` **e** `formats` risponde 400 («Originator and formats
  can't both be specified», `resource_channels.c`). Trovato dalla f4e: la gamba del click-to-call
  non nasceva. Ora `formats` va solo sull'originate della gamba d'anello; gambe e consultazioni
  ereditano il formato con `originator` (commit `0c5355a`).
- Un `Local` creato senza `formats` né `originator` nasce in `slin192`: la voce passa ricampionata
  e attenuata di 6 dB nei due sensi per tutta la chiamata; con `formats=alaw,ulaw` passa intatta.
- Nei pattern del dialplan `!` vale «zero o più caratteri qualsiasi»: `_[*#+0-9]!` vincola solo il
  primo carattere, e `${EXTEN}` può contenere virgole o lettere. Il `Goto` di `sys_cmdtr_{n}` e
  `sys_cmdas_{n}` filtra di nuovo con `${FILTER(0-9*#+,${EXTEN})}`.
- Asterisk non manda un tono di chiamata a un canale già risposto e `tone:ring` senza
  `indications.conf` è muto: il server suona `tone:425/1000,0/4000` prima del `dial` e lo ferma
  al primo `PROGRESS`/`ANSWER` (ripiego di V2).
- `DELETE /bridges/{id}/moh` su un bridge d'attesa già vuoto risponde 409: la musica si ferma
  prima di togliere il canale.
- `POST /events/user` risponde 422 se la sorgente non esiste più: nel click-to-call senza strada
  il marcatore manca e il collettore riconosce la chiamata dalla gamba d'anello.
- Mentre la gamba squilla il `;2` riporta come `BRIDGEPEER` il canale del lato opposto (copiato
  dal `;1`); dopo un REFER la variabile manca (404).

Esito: f4e 166 verifiche su debian-12 e su alpine-3.22 nei giri completi; giro completo verde
su debian-12 con 5221 verifiche e su alpine-3.22 con 5222, nessuna sezione saltata, al secondo
giro; suite della workspace (`packaging/dev/test.sh --all`) 4108 test verdi (1 saltato). Il primo
giro completo, sulle due distribuzioni, si è fermato nella 16t («seed ACL con la versione 8, poi
la 9 e la 10»): le 16t, 16u e 16v cercavano la lista delle versioni del seed delle ACL finita in
`8,9,10`, e il seed 11 di `CallControl` la allunga. Difetto dello script, corretto (`de11a51`);
nel Task 9 queste sezioni non erano nelle prove ridotte. Le attese `wait_for` della f4e, nuove
dopo la revisione finale, sono passate al primo giro vivo; 16i (casi 8b e 8c) e 16l verdi senza
ripetizioni.

Backlog della Fase 11 dalla revisione finale e dai registri dei task:
- Tipo `Media` (o simile) nella richiesta di creazione di un canale al posto dei due campi
  `originator` e `formats`, che Asterisk rifiuta insieme: oggi la regola è difesa solo da un
  `debug_assert`, e i finti di ARI dei test non modellano il 400 di Asterisk.
- `validate_identifier` ammette un numero d'interno che inizia con `_`: l'exten diventerebbe un
  pattern in `sys_internal` e ora anche in `sys_c2cring` (pre-esistente, sicurezza bassa).
- Un trunk con un nome di sole cifre risulta un «interno» nella risoluzione delle parti
  (`PJSIP/{slug}-{n}-…`), come in `extension_of` degli eventi: collisione pre-esistente dei nomi
  PJSIP.
- Helper duplicato fra `command_tests` (unitari del collettore) e `tests/it`.
- Tre nit nei test del Task 4 (`crates/yggdrasil-ari/tests/it/bridges.rs`), parcheggiati dalla
  revisione.
- Fermare un `MixMonitor` da ARI quando Asterisk lo permetterà, o un `*1` mandato dal server alla
  gamba quando il tratto a richiesta è aperto (16l caso 11, registrazioni che seguono la gamba).
- Conferenza a tre durante una consultazione, parcheggio dall'API, risposta automatica del
  telefono nel click-to-call, tono d'occupato prima della chiusura, restrizione di
  un'applicazione a una parte degli interni, classe di musica d'attesa per tenant.

Rimandati ai pezzi 10 e 11 (ambito `Only`, oggi solo nel servizio e nei suoi test):
- l'interno del click-to-call nel `CallHandle`, per riconoscere la chiamata con `Only` prima che
  l'istantanea degli eventi la conosca;
- `side_of` del titolare durante una consultazione con `Only`;
- `list`/`get` filtrati con `scope_of` invece che con l'istantanea degli eventi e `held_by`.

Limiti (README, «Comandi sulle chiamate»): interni con numero non numerico senza click-to-call
né comandi per loro conto; dopo un riavvio del server la ripresa fatta dalla riconciliazione non
arriva agli eventi (§11.3); 16l caso 11; registrazioni che seguono la gamba; niente `*1` nel
click-to-call; tono del server italiano per ogni tenant; chiamate del ripiego, code e servizi non
controllabili.

## 2026-12-10 — Fase 4, pezzo 6: presenza e non disturbare; prova end-to-end f4f (Task 11)

Pezzo 6 della Fase 4 (spec `docs/superpowers/specs/2026-12-10-phase4-presence-dnd-design.md`,
piano `docs/superpowers/plans/2026-12-10-phase4-presence-dnd.md`, nessuna ADR nuova) completato
sul branch `feat/phase4-presence-dnd`. Task 1: prova su Asterisk 22.11
(`packaging/test/sipp/spike-presence-dnd/`, resoconto
`docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`, 149 PASS dopo il fix round del Task 2),
verifica dei parametri dei produttori sulle guide ufficiali, sei fixture reali in
`crates/yggdrasil-server/tests/fixtures/cdr/dnd/`. Task 2: dialplan (controllo nell'exten
dell'interno dopo il filtro e prima del follow-me, uscita di «nessuna risposta», variante di
`phone_steps` con il controllo per ring group, follow-me di altri e segretarie, codici `*76`,
`*78`, `*79` e `*76{n}`, hint sulla spia, `sys_dnd`, `sys_dndset`, passi in `sys_hotdesk`,
control context `ygg-dnd`, device delle code `Custom:ygg-dndq-…`). Task 3: modulo `Presence` e
seed 12 delle ACL, `Module::ALL` a 22. Task 4: documento `presence` in MongoDB e
`AstDbClient::dnd`. Task 5: tasto «Non disturbare» (`ServiceCode::Dnd`, BLF su `*76{linea 1}`) e
non disturbare locale spento nei generatori confermati. Task 6: passo `dnd` dello storico. Task
7: servizio `services::presence` (ambito `All`/`Only`, un solo scrittore della copia, lucchetto
per tenant, riallineamento, audit). Task 8: evento `presence.changed`, `extension.state` con
`dnd` e `desk`, presenza nell'istantanea. Task 9: tre rotte v1 con OpenAPI. Task 10: scheda
«Presenza» del pannello, distintivo nell'elenco, TUI. Task 11: sezione `f4f` (`[f4f]=16c`).

Decisioni (ruling della spec §23 e del registro del pezzo):
- Ruling: un solo non disturbare, quello del centralino, con il non disturbare locale dei
  telefoni spento dal provisioning e un tasto BLF su uno stato `Custom:` — Asterisk 22 non
  gestisce `as-feature-event`; i codici `on_code`/`off_code` allineano in un solo verso.
- Ruling: AstDB fa fede, MongoDB tiene la copia, la spia si scrive nello stesso passo del
  dialplan e solo il dialplan scrive la chiave (modello di follow-me, filtro e postazioni).
- Ruling: in non disturbare la chiamata diretta va all'uscita di «nessuna risposta» (passo
  finale del follow-me attivo, poi casella «non disponibile», poi occupato con 17); il filtro
  segretaria resta prima; paging, intercom, click-to-call e ritorno dal parcheggio squillano.
- Ruling (builder check): il controllo sta in una variante di `phone_steps` usata solo da membri
  dei ring group, passi «interno» del follow-me di un altro interno e segretarie.
- Ruling (builder check): per una coda l'operatore in non disturbare vale come occupato; con
  tutti in non disturbare chi entra aspetta l'uscita a tempo, `joinempty` invariato.
- Ruling (fix round del Task 2): l'hint di `sys_agent` unisce un device solo per le code,
  `Custom:ygg-dndq-{slug}-{n}` (`INUSE` acceso, `UNAVAILABLE` spento), non la spia.
- Ruling (fix round del Task 2): una postazione membro di un ring group squilla anche con
  l'occupante in non disturbare (limite nel README).
- Ruling: P8446 solo dove le fonti lo confermano (Grandstream GRP2612-2616 e GXP21xx); GRP2602,
  GXP16xx, Fanvil e basi DECT Yealink senza riga, Gigaset senza tasto: mai parametri inventati.
- Ruling (builder check): un `PATCH` con `dnd` scrive sempre in Asterisk; audit ed evento solo
  per i cambi veri (`prev` della risposta, copia).
- Ruling (fix round del Task 7): un solo scrittore della copia (il task degli eventi, che
  completa l'attesa della richiesta per `req`), con ripiego dopo 1 s.
- Ruling (fix round del Task 8): la semina della presenza nell'istantanea è legata al numero
  d'ordine del bus, così una lettura vecchia non sovrascrive un evento più recente.
- Ruling: `dnd` e `desk` di `extension.state` con `Extensions: Elenco`; lo stato manuale e
  l'origine solo con `Presence`. Il non disturbare non cambia `status`.
- Ruling: le postazioni escono da `extension.state` (il codice del pezzo 3 le includeva); lo
  stato dell'interno conta la postazione occupata.
- Ruling: audit solo per i cambi da v1, pannello e TUI; quelli dal telefono negli eventi.
- Ruling: il controllo visivo della scheda del pannello (Task 10, Step 5) non fatto
  nell'esecuzione: richiederebbe di ricostruire i container della demo dell'utente.

Comportamenti di Asterisk 22.11 trovati (dettagli nel resoconto del Task 1):
- Nessun gestore per `as-feature-event`: un SUBSCRIBE riceve **489 Bad Event** e lascia un
  avviso «No registered subscribe handler for event as-feature-event» per ogni tentativo. Un
  telefono con la «feature key synchronization» accesa riempirebbe il log: i file generati la
  tengono spenta.
- Nell'unione degli stati di un hint `NOT_INUSE` batte `UNAVAILABLE`: con la spia (`NOT_INUSE`
  da spenta) nell'hint di `sys_agent`, un operatore con il telefono non registrato valeva
  `Idle` dopo il primo spegnimento e `joinempty`/`leavewhenempty` non scattavano più. Da qui il
  device `ygg-dndq` per le code, `UNAVAILABLE` da spento.
- Un device `Custom:` mai scritto vale `UNKNOWN`, che non cambia l'unione dell'hint: un interno
  nuovo non ha bisogno della semina del device delle code.
- Lo stato di un device `Custom:` resta dopo `core restart now` (Asterisk lo tiene in AstDB,
  `CustomDevstate/…`): niente operazione `light` per riscrivere le spie.
- Le risposte di `ygg-dnd` arrivano dal `;1` di `Local/answer@ygg-dnd-…` con due nomi
  (`YggDnd`, `YggDndDesk`); gli errori sono sempre `YggDnd` `status: error`.
- Con tutti i membri di un ring group in non disturbare il `Dial` finisce subito con `BUSY`
  (486 senza squillo); con un membro in non disturbare e gli altri senza risposta, chi chiama
  riceve 486 a fine squillo (la causa 17 della gamba), come con un membro occupato.
- Con un solo operatore irraggiungibile la coda dà `JOINEMPTY`, non `JOINUNAVAIL`.

Esito: f4f 180 verifiche su debian-12 e 180 su alpine-3.22 nei giri completi; giro
completo verde su debian-12 con 5401 verifiche e su alpine-3.22 con 5402, nessuna sezione saltata, al quarto giro; suite della workspace (`packaging/dev/test.sh --all`) 4238 test verdi (1 saltato). Durante
il Task 11 tre correzioni della sola sezione (espressione Python senza `d` legata, `date +%s%N`
di busybox, controllo del PIN come la 16k). Il primo giro completo del Task 12 si è fermato
nella f4a, il secondo nella f4f, il terzo nella 17, sulle due distribuzioni:
- f4a e f4b (difetto dello script, `6290996`): la f4a confrontava le rotte dell'OpenAPI senza
  escludere `/api/v1/presence…` (le prova la f4f), la f4b contava 19 moduli concedibili invece
  di 20. Nel Task 11 queste sezioni non erano nelle prove ridotte.
- f4f (difetto del prodotto, `3485ef6`): un interno diventato postazione dal pannello restava
  nell'istantanea della presenza e di `extension.state` fino alla rilettura periodica (60 s).
  L'avviso al tracciatore partiva da `release_extension`, prima della scrittura del ruolo, e la
  rilettura trovava il ruolo vecchio; ora `apply_options` avvisa di nuovo dopo la scrittura
  (test `presence_service::role_change_reaches_presence_snapshot`). Nelle prove ridotte del
  Task 11 la corsa non si era vista.
- 17 (difetto dello script, `6114520`): il caso 12 della f4f riavvia servizio e Asterisk senza
  aggiornare i PID di riferimento, e la 17 concludeva che `install.sh` aveva riavviato il
  servizio. Ora la f4f li aggiorna, come le altre sezioni che riavviano.
Il quarto giro è verde sulle due distribuzioni, 16l compresa senza ripetizioni. La prima suite
completa ha trovato cinque snapshot di `directory_files` (Yealink T54W con e senza personali,
Grandstream GRP2614, Poly VVX 450, Snom D785) senza la riga del DND locale del Task 5: riaccettati
con la sola riga in più (`7f5423c`); la seconda suite è verde.

Backlog della Fase 11 dalla spec, dalla revisione finale e dai registri dei task:
- Sincronizzazione nativa del non disturbare dei telefoni (`as-feature-event`), se Asterisk la
  offrirà o con un modulo o un proxy SIP (servirebbe un'ADR).
- Presenza sui BLF degli interni (PIDF, stato `dnd` sulla spia dell'interno di un collega).
- Messaggio libero e scadenza dello stato manuale.
- Eccezioni al non disturbare (chi passa comunque, segretaria che lo supera, orari).
- `field` dell'errore 422 per un campo sconosciuto del corpo: manca in tutta la v1.
- Il PIN digitato a `*11` compare in chiaro in `asterisk.log` quando la verbosità di Asterisk è
  alta (dialplan con le cifre): c'è dalla 16k, in esercizio la verbosità è 0.
- `list` della presenza legge a ogni pagina tutti gli interni del tenant e tutti i documenti
  `presence` dopo il cursore, senza limite (`u32::MAX`): da rivedere per i volumi grandi.
- `MORE_INDEX` fisso nella TUI invece che derivato da `more_ops`.
- L'errore del non disturbare resta a video nella TUI dopo un cambio riuscito.
- Test dell'icona `BellOff` del passo `dnd` nel registro chiamate (oggi solo sul testo).
- Follow-me verso un ring group con tutti i membri in non disturbare: nessuna fixture reale.
- La semina (`seed`) non riscrive `dndq` per le chiavi già presenti: un device delle code
  rimasto sporco da prima del fix round resterebbe `UNKNOWN` (il controllo in `sys_agent`
  copre).
- Nit della re-review finale: `list_extensions` a ogni rilascio di postazione, `refresh_desks`
  sequenziale, riga di aiuto della TUI lunga.

Limiti (README, «Presenza e non disturbare»): postazione membro di un ring group che squilla con
l'occupante in non disturbare; non disturbare locale non spento su GRP2602, GXP16xx, Fanvil,
basi DECT Yealink e Gigaset; trasferimento cieco verso `*76`/`*78`/`*79` che cambia il non
disturbare di chi trasferisce; coda con tutti in non disturbare che aspetta l'uscita a tempo;
copia che può restare indietro fino al riallineamento dopo il ripiego di 1 s.

## 2026-12-12 — Fase 4, pezzo 7a: configurazione del tenant nella v1; prova end-to-end f4g (Task 10)

Pezzo 7a della Fase 4 (spec `docs/superpowers/specs/2026-12-10-phase4-tenant-config-a-design.md`,
piano `docs/superpowers/plans/2026-12-10-phase4-tenant-config-a.md`, nessuna ADR nuova)
completato sul branch `feat/phase4-tenant-config-a`. Task 1 (`a8a7f7e`): ricognizione
(`docs/progress/tasks/2026-12-10-ricognizione-config-7a.md`, linee di base di 1.377 asserzioni
per file e dei `check` per sezione, 31 chiamate della demo) e contratti comuni: `paginate`, 422
con campo, mappatura `Malformed` → 422 e `Unavailable` → 503 `unavailable` in tutta la v1,
`ConfigAction` con tutte le azioni del §17.2, feature `openapi` di `yggdrasil-telephony`,
`all_routes()`, fixture v1 e contatore dei reload nei test. Task 2-6 in due worktree paralleli:
interni e postazioni (`52ce1c2`, 22 rotte), rotte in entrata e in uscita (`51d414b`, 18, con il
fix `d01ed45`), trunk (`1693ef6`, 6), classi e orari (`97f94c8`, 12), impostazioni (`ada409a`,
8): 66 rotte con guardia, `PermissionDeclaration`, OpenAPI, audit e una funzione `patch` per
servizio accanto a quelle di oggi. Task 7 (`feb7e68`): tolte le 71 rotte vecchie con i sei
moduli, 14 file di test convertiti, inventario `api_v1_config_inventory`. Task 8 (`1f42d9f`):
26 parti di `in-container-test.sh` e la demo sulla v1. Task 9 (`442032e`): sezione `f4g` e
dipendenze dichiarate in `e2e_select`. Ondata finale (`4c4c88b`).

Decisioni (Ruling della spec §28 e del registro del pezzo):
- Ruling 1: le code vanno in 7b — sono un'applicazione di chiamata come ring group e IVR.
- Ruling 2-3: `POST` con i soli campi della creazione; `PATCH` per i campi scalari, `PUT` per le
  sotto-risorse a lista o annidate (regole, ordine, `fallback`, `record`, listino, follow-me,
  filtro, PIN, occupante).
- Ruling 4: `Malformed` 422 e `Unavailable` 503 `unavailable` in tutta la v1.
- Ruling 5: la risposta non aspetta il reload (accorpato in 500 ms), al più una rigenerazione
  per richiesta.
- Ruling 6: elenchi filtrati e paginati in memoria.
- Ruling 7: audit solo dalla v1, con `config_audit` chiamato dal handler.
- Ruling 8: impostazioni sotto `Cdr`.
- Ruling 9: cellulari e follow-me non mascherati; solo `pass_numbers` del filtro.
- Ruling 10: legame utente-interno solo con la sessione (403 `user_required` col token).
- Ruling 11: rigenerazione della password SIP nella v1.
- Ruling 12: `PATCH` del trunk senza password tiene quella salvata.
- Ruling 13: impostazioni come una risorsa con i campi di `TenantSettings`, registrazioni a 7b.
- Ruling 14-15: niente `mobile_delay`; dettaglio della postazione e occupante come sotto-risorsa.
- Ruling 16: anteprima degli orari da 1 a 366 giorni (`preview_v1` accanto al limite di 62 del
  pannello).
- Ruling 17-18: `ToSchema` nel dominio dietro la feature `openapi`; moduli `api_v1/*` con
  `ROUTES` e `Doc` propri, uniti da `all_routes()`.
- Ruling 19-20: voce d'audit anche per un `PATCH` senza cambi; `f4g` con il trunk `prov`.
- Ruling P1-P17 del preflight: contratti comuni tutti nel Task 1 (campi di `extract.rs`, 422
  con campo, `ConfigAction`, fixture, file di test vuoti registrati), `inventory::submit!` per le
  dichiarazioni, chiavi di `paginate` ordinate come la spec (`{:010}` della priorità per
  l'uscita), 409 `conflict` per l'host di un trunk già usato, f4g sulle impostazioni con la
  sessione, `field` dei campi sconosciuti non asserito.
- Ruling (fix del Task 4): i corpi di primo livello, sotto-risorse comprese, rifiutano i campi
  sconosciuti; i tipi annidati del dominio restano tolleranti (nota del §16).
- Ruling (review finale): nella v1 la prova SMTP dà sempre un errore generico, anche senza server
  configurato; `wrote` vero prima di ogni passo del `patch` dell'interno; test d'isolamento con
  beta su tutti i file v1.

Scostamenti:
- La demo aveva 31 chiamate di 7a, non 18 (P13); tutte convertite, con `seed_one_v1` e
  `seed_put_v1` accanto agli aiuti che restano per 7b.
- `api_v1_core::service_error_mapping` cambiato nel Task 1 (fissava la mappatura vecchia).
- Schemi `ClassInfo` e `ScheduleInfo` al posto di `ClassOfService` e `Schedule` (nota datata
  nella spec): i nomi della spec sono dei tipi d'archivio con `created_at`.
- `packaging/install-test.sh` toccato dai Task 8 e 9 (operazioni `fm-copia` e `f4g-audit` di
  `mongo_rec`), fuori dall'elenco dei file.
- `e2e_select`: dichiarate `[16f]=16d`, `[16g]=16f`, `[16l]=16i`, `[16n]=16k` oltre a
  `[f4g]=16c`; la mappa vince sul ramo `16[d-o]`. I giri ridotti dei Task 8 e 9 fallivano per
  preparazioni fatte da sezioni non scelte.
- Caso 5 della f4g: un orario senza regole d'inclusione non scatta mai, quindi `f4gorario` è un
  orario che vale sempre, con la regola «`f4gorario` → hangup».
- f4a: il confronto esatto delle rotte dell'OpenAPI esclude anche i prefissi di 7a (li prova la
  f4g).
- Demo dal vivo (Task 8, Step 9) fatta nel Task 9 su una demo usa e getta (`ygg-t9prova`, porta
  8097): seminata, seconda semina idempotente, stato controllato dalla v1.

Esito: f4g 129 verifiche su debian-12 e 129 su alpine-3.22 nei giri completi; suite della
workspace (`packaging/dev/test.sh --all`) 4349 test verdi (1 saltato); `cargo fmt --check` e
clippy puliti. I giri completi del Task 10 sono verdi senza la 16s: 5318 verifiche su
debian-12 e 5319 su alpine-3.22, con tutte le 16x, le f4a-f4f convertite e la f4g. La storia:
- il primo giro completo, il 2026-12-12, si è interrotto con un riavvio della macchina;
- il secondo, senza `E2E_SECTIONS`, si è fermato nella 16s su tutte e due le distribuzioni.
  `nft add rule … redirect to :6969` dava «No such file or directory» perché la macchina gira
  con il kernel 7.3.5 ma `/lib/modules` ha solo i moduli del 7.3.8 (pacchetto `linux`
  aggiornato senza riavvio sul kernel nuovo), quindi `nft_redir` non si carica. È un difetto
  dell'ambiente, non del prodotto, e la 16s non tocca le risorse di 7a;
- il terzo giro ha chiesto tutte le sezioni tranne la 16s (`…,16r,16t,…,f4g,post`), in
  parallelo: debian-12 verde; alpine-3.22 fermo nella 16i, caso 8b («senza conferma: nessun
  messaggio ricevuto dal trunk porta il numero del chiamante», una riga invece di zero), la
  16i già nota come instabile sotto carico;
- alpine-3.22 rilanciato da solo con lo stesso elenco: verde.
Nessun segreto in chiaro nei log delle prove. La 16s va rifatta dopo il riavvio sul kernel
7.3.8.

Backlog della Fase 11 (dalla spec, dai registri dei task e dalla review finale; tutto ciò che
non è stato corretto nel pezzo):
- **Da chiudere prima del primo rilascio:** l'anteprima degli orari a 366 giorni gira sul thread
  del runtime; va in `spawn_blocking`, con `reaches_cycle` fuori dal ciclo dei minuti.
- Audit delle scritture di configurazione fatte dal pannello e dalla TUI (Ruling 7): la chiamata
  a `config_audit` va spostata nei servizi.
- Rigenerazione transazionale: oggi, se fallisce, il documento resta scritto e la risposta è 500.
- Elenchi paginati nei servizi invece che in memoria nella v1 (Ruling 6).
- Modulo RBAC dedicato alle impostazioni, oggi sotto `Cdr` (Ruling 8).
- Mascheramento di cellulari e numeri del follow-me senza `PersonalData` (Ruling 9).
- Errori annidati tolleranti: i tipi del dominio nei corpi (`Destination`, regole, condizioni,
  `TariffLine`) accettano e ignorano i campi sconosciuti (nota del §16).
- `field` del 422 per un campo sconosciuto: oggi è il primo campo noto di «expected one of»
  (P16); manca in tutta la v1.
- `validate_trunk_limit` nel dominio; una scrittura unica per limite, CLI estraneo e TLS del
  trunk.
- SMTP: allowlist di host e porte per il server del tenant e un limite di frequenza dedicato
  alla prova d'invio.
- `ReloadCounter` dei test fragile: un contatore unico (per esempio in `ConfigFx`) con `take()`.
- `set_global_default` dei test funziona solo con nextest (un processo per test).
- `PATCH` con lettura, unione e scrittura senza condizione (`ETag`/`If-Match`), compresa la
  corsa sulle impostazioni (già in `set_language`/`set_timezone`).
- Tipi di risposta della v1 che sono struct dei servizi (rotte, classi, orari,
  `RefusedIdentity`); derive `ToSchema` morte sui tipi d'archivio (`ClassOfService`,
  `Schedule`, `FollowMe`).
- Testi dei 404 non uniformi; `DELETE …/follow-me` senza follow-me dà 204, `DELETE
  …/secretary-filter` senza filtro dà 404.
- `limit` e `cursor` non validi danno 400, i filtri non validi 422: da uniformare.
- La risposta della creazione di un interno si perde se fallisce la rilettura dopo la scrittura
  (la password SIP generata non arriva al chiamante).
- Duplicazioni: `double_option`, il messaggio «Indica almeno un campo da cambiare.», i wrapper
  d'audit e gli aiuti `*_not_found` ripetuti per modulo, parametri `_state` inutili; l'aiuto 422
  privato di `presence.rs`.
- Ordine degli errori nel `POST` di una rotta in entrata: la classe esterna è controllata prima
  di nome e DID.
- Test parcheggiati: matrice del follow-me con il lettore; casi CallerID e cifratura in
  `patch_validates_before_writing`; campi sconosciuti nei `POST`; controllo positivo delle rotte
  di 7b in `api_v1_config_inventory`; legame filtro-interno (404 su un interno inesistente);
  `mobile_delay` con un solo caso; 403 e `tenant_mismatch` asseriti esatti; `ca_fm_copy` sullo
  stato `active` della v1; grep del dialplan per l'hangup del caso 5 della f4g; chiave AstDB
  `followme/173` rimossa nella f4g; avviso sul `password_set` dell'SMTP nella f4g; nit vari
  (`present_fields`, oggetto `-` della prova SMTP, codice della validazione del listino).
- 16i e 16l instabili sotto carico: il controllo «la copia lo rimette in coda entro 40 s» della
  16i (code, 7b), il caso 8b della 16i (un messaggio del trunk con il numero del chiamante, visto
  il 2026-12-12 su alpine-3.22) e i controlli a tempo delle registrazioni della 16l falliscono a
  volte con due prove in parallelo; rilanciati da soli passano.

## 2026-12-12 — Fase 4, pezzo 7b: applicazioni di chiamata e code nella v1; prova end-to-end f4h (Task 9)

Pezzo 7b della Fase 4 (spec `docs/superpowers/specs/2026-12-12-phase4-tenant-config-b-design.md`,
piano `docs/superpowers/plans/2026-12-12-phase4-tenant-config-b.md`, nessuna ADR nuova)
completato sul branch `feat/phase4-tenant-config-b`. Task 1 (`5bd464f`): ricognizione e
contratti comuni (campi di `extract.rs`, 36 varianti di `ConfigAction`, derive, moduli vuoti,
file di test registrati, modulo comune delle risposte audio). Task 2-5, in due worktree
paralleli: audio, IVR, ring group e paging (`9f5cc6c`, 22 rotte), parcheggio e conferenze
(`d4c57e8`, con il fix `0fde8d2`, 18 rotte), caselle vocali e registrazioni (`6020150`, 14
rotte), code (`793c0d1`, 10 rotte): 64 rotte in nove moduli `api_v1/*`, ognuna con guardia,
`PermissionDeclaration`, OpenAPI e audit. Task 6 (`26da725`, fix `0e1380e`): tolte le 60 rotte
della REST di prima con i loro moduli, sei rotte del pannello passate a `panel_files.rs`,
test Rust convertiti, inventario `api_v1_call_apps_inventory`. Task 7 (`c1eb8c4`): sezioni
end-to-end e demo sulla v1, dipendenze di `e2e_select`. Task 8 (`d4ee9b6`, `92cdae9`): sezione
f4h. Revisione finale (`92cdae9`): nessun Critical né Important, pronto per il merge.

Decisioni (Ruling della spec §30 e del registro del pezzo):
- Ruling 1: le sei rotte che il browser apre (audio della libreria in lettura e caricamento,
  ascolto e download di registrazioni e messaggi) restano rotte interne del pannello.
- Ruling 2: file nella v1 come corpo grezzo con `Content-Type`, metadati in JSON, niente
  multipart; un audio con file chiede due richieste.
- Ruling 3: tipi di risposta v1 propri per tutte le risorse, senza `_id` né PIN.
- Ruling 4-5: `PATCH` con liste e oggetti annidati come campi, nessuna sotto-risorsa `PUT`; le
  impostazioni della coda confluiscono nel `PATCH` della coda, che ha tutti i campi.
- Ruling 6: PIN di sale e caselle come stringa nel `PATCH` (assente resta, `null` toglie).
- Ruling 7: comandi di conferenza e d'operatore con 204 e stato da `…/live`.
- Ruling 8: messaggi vocali indicati solo con l'`id` stabile (`voicemail::locate`).
- Ruling 9: una sola rotta d'audio per messaggi e registrazioni, con l'audit `*.download`.
- Ruling 10-11: registrazioni a cursore vero (`search_after`); `used_bytes` nelle impostazioni,
  anteprima della conservazione come `GET …/retention-preview`.
- Ruling 12: nella casella vocale il campo assente del `PATCH` resta.
- Ruling 13: tipo di file sbagliato 422 su `file`, non 415.
- Ruling 14: errori di decodifica, ARI e AstDB con testi nostri e dettaglio nel log.
- Ruling 15-17: f4a e f4g aggiornate nel pezzo; f4h con il trunk `prov` (`[f4h]=16c`); REST di
  configurazione del tenant chiusa, provata da `no_old_tenant_config_declarations`.
- Ruling del registro: dipendenza `[16k]=16i` (poi `"16i 16j"`) dichiarata dal Task 7; spareggio
  delle registrazioni come oggi (`started_at` decrescente, `_id`); `PUT …/file` su audio
  inesistente 404; `GET …/file` v1 senza `Range`; filtro `number: null` 422; modifica di
  `api_v1_inventory.rs` accettata nei Task 2 e 3; revisione finale prima del Task 9, senza
  ondata di correzione.
- Ruling T8-1: il caso 11 della f4h cede alla regola globale: il dettaglio della libreria sta
  nel log (Ruling 14), la f4h lo toglie da risposta e audit.
- Ruling: l'audio delle registrazioni vuole solo `CallRecordings: Lettura` (tabella §14 e
  pannello di oggi), non anche `PersonalData`: l'anti-obiettivo §4 si può leggere in modo
  diverso e vince la tabella. Se l'intento era l'altro serve una guardia in più su due rotte e
  una correzione della spec.

Scostamenti:
- Tre aiuti nuovi per la shell (`v1_file`, `rfc3339_ms`, `vm_box_body`) e `seed_sound_v1` nella
  demo; `api`, `seed_one` e `seed_put` tolti dalla demo.
- `packaging/install-test.sh` toccato dai Task 7 e 8 (commento di `E2E_SECTIONS`, operazioni
  `f4h-ruolo`, `f4h-ruolo-via` e `f4h-audit` di `mongo_rec`), fuori dall'elenco dei file.
- `e2e_select` accetta più dipendenze per sezione: `[16k]="16i 16j"`, `[16l]="16i 16j 16f"` (la
  16f per `registro_cookie`, dichiarata dal giro di correzione `92cdae9`), `[f4h]=16c`. Le
  scriveva solo la 16j (`sv-cdr.py`, `sv-cut-ari.py`) e solo la 16f definiva `registro_cookie`.
- Nella f4h `mrossi` non può concedere `CallRecordings` e `PersonalData`: ruolo `f4h-privacy` e
  utente `f4h-admin`, con la cui sessione si cancella la registrazione (il token ha Lettura).
- `wait_for 30 f4f_hints_ok` nella f4f per l'hint, fallito due volte su alpine (corsa non
  dimostrata).
- Cicli di pulizia `for path in …` convertiti in più rispetto al conteggio del Task 1.
- Demo dal vivo (Task 7, Step 9) su una demo usa e getta (`ygg7b-prova*`, porta 8197): seminata,
  seconda semina idempotente, stato controllato dalla v1.
- Paging: i membri non stanno nel dialplan, la f4h controlla `members` dalla v1 e il `Goto` di
  733.

Esiti delle prove:
- Task 7: sezioni convertite verdi su debian-12 (1774 e 2729 verifiche nei due giri) e su
  alpine-3.22. Su alpine la 16i (controllo del PAI del trunk, a tempo) è fallita una volta ed è
  passata al rilancio (1777); la f4f (hint di `*76{n}`) è fallita due volte e passata con
  l'attesa tollerante (724); la 16k è fallita per `/root/sv-cdr.py`, dipendenza non dichiarata.
  Nessuna delle due prove di sezione ha trovato difetti del prodotto.
- Task 8: f4h da sola verde su debian-12 (559 verifiche) e alpine-3.22 (562); sezioni vicine
  `16i,16k,16l,f4f,f4g,f4h` verdi dopo la dipendenza della 16l (2231 e 2234). Un primo
  tentativo in parallelo è stato fermato dal sistema per memoria esaurita, senza esito.
- Task 9: giri completi, in sequenza, con il tarball ricostruito da `92cdae9`, senza la 16s
  (stessa causa e stesso elenco di 7a: kernel 7.3.5 con moduli 7.3.8, `nft_redir` non si
  carica; `E2E_SECTIONS=16c…16r,16t…16v,f4a…f4h,post`): debian-12 verde con 5466 verifiche e
  alpine-3.22 verde con 5467, al primo giro, nessuna sezione ripetuta; f4h 148 verifiche su
  ciascuno. Suite della workspace (`packaging/dev/test.sh --all`) 4444 test verdi (1 saltato).
  Nessun difetto del prodotto, `src/` non toccato. La 16s non è provata sul codice di 7b: da
  rifare dopo un riavvio sul kernel dei moduli installati.

Backlog della Fase 11 (dalla spec, dai registri dei task e dalla revisione finale; tutto ciò
che non è stato corretto nel pezzo). Quelli di 7a ancora aperti sono nella voce del pezzo 7a,
sopra.
- Copie dello stesso messaggio con lo stesso `id` e lo stesso `origtime` in `inbox` e `old`:
  `paginate` salta la seconda al confine di pagina; aggiungere la cartella alla chiave.
- `pin: ""` su una casella spenta toglie il PIN invece di dare 422 (come `non_empty` delle sale).
- Campo dell'errore 422 ricavato dal testo del dominio (`sounds`, `parking`, `conferences`,
  `queues::patch_field`): varianti tipizzate in `TelephonyError` al posto dei prefissi.
- `null` su un campo obbligatorio vale come assente, in tutta la v1: un deserializzatore «non
  null» comune, insieme al `field` dei campi sconosciuti.
- Coda creata ma 500 se la rilettura dopo `create_queue` fallisce: far restituire la `Queue`.
- `members` facoltativo nel `POST` delle code (la spec lo elenca): renderlo obbligatorio o dirlo.
- OpenAPI del caricamento audio solo con `audio/wav`, senza `audio/mpeg`.
- OpenAPI dell'audio dei messaggi fisso su `audio/wav` (lo spool può dare gsm, mp3, ogg).
- `Content-Disposition` dell'audio dei messaggi con l'indice `msgNNNN` che la v1 non espone.
- `ToSchema` sul `VoicemailBoxView` del dominio, omonimo del tipo v1: toglierlo.
- `patch_box` scrive in due tempi (casella, poi ripieghi dell'interno): rientra nella
  rigenerazione transazionale di 7a.
- Nessun caricamento riuscito fra 2 e 20 MiB nei test: un `PUT …/file` di circa 3 MiB → 200 per
  provare `DefaultBodyLimit`.
- `patch_validates_before_writing` dell'IVR senza il contatore dei reload; test del `{}` della
  coda senza `field: "body"`.
- `numbers_visible` duplicata (`voicemail.rs`, `recordings.rs`, in linea in `parking.rs` e
  `conferences.rs`): un metodo di `V1Tenant`.
- `secrets_never_leak` e gli schemi simili con `set_global_default` e `expect`: panico con
  `cargo test` (un processo per binario); un aiuto comune con `OnceLock`.
- Fragilità delle sezioni: `sys_agent` della f4f stampata prima del `wait_for`; un `check` della
  16l con `v1` invece di `v1d`; `vk_rows` con spareggio al secondo; una f4h rilanciata dopo un
  `FALLITO` riparte con 409.
- Le rotte del pannello `GET` e `PUT /{tenant}/sounds/{name}/file` e i lettori dei messaggi non
  hanno una prova end-to-end completa (un `curl` col cookie nella 16i).
- Ramo di `read_file_field` che taglia un corpo oltre `MAX_SOUND_BYTES` senza `Content-Length`
  non provato per il pannello (un `PUT` di `MAX + 1` con corpo entro `MAX + 64 KiB`).
- Pulizia dei test: commento superato in `voicemail_api.rs` (`delete_needs_write`), due aiuti
  quasi uguali in `panel_files.rs` (`requiring` e `with_permission`), nome `kept` in
  `no_old_declarations`.
- `paginate` dà 400 per un `limit` fuori da 1-200 (e non 422): uniformare per tutta la v1.
- Concorrenza dei `PATCH` senza `ETag`; copia in memoria di 20 MiB in `upload`; `messages` e
  `list_boxes` leggono lo spool a ogni richiesta e una `find_extension` per riga.
- Secondo permesso sull'audio delle registrazioni: decidere se `PersonalData` serve anche lì
  (anti-obiettivo §4 contro tabella §14); in caso, una guardia su due rotte e la spec corretta.
- 16s da rifare sul codice di 7b dopo il riavvio sul kernel dei moduli installati.
- Instabili sotto carico, già note: 16i (copia nella coda a 40 s, PAI del trunk, caso 8b), 16l
  (controlli a tempo delle registrazioni) e f4f (hint).

## 2026-12-13 — Fase 4, pezzo 8a: telefoni e provisioning nella v1; prova end-to-end f4i (Task 7 e 8)

Pezzo 8a della Fase 4 (spec `docs/superpowers/specs/2026-12-12-phase4-platform-a-design.md`,
piano `docs/superpowers/plans/2026-12-12-phase4-platform-a.md`, nessuna ADR nuova, nessuna
migrazione) completato sul branch `feat/phase4-platform-a`. Task 1 (`4475e71`): ricognizione e
contratti comuni (mappatura degli errori con `rows`, `insufficient_storage` e `RenderBusy` 503,
campi di `extract.rs`, `V1Platform::ctx_for_write`, derive `ToSchema`, moduli figli di
`services/phones`, `firmware_upload.rs` con `declared_length`, aiuti di test). Task 2-4, tre
worktree paralleli: telefoni, catalogo e modelli dei tasti (`87b10c5`, 13 rotte), impostazioni,
directory, sconosciuti, file personalizzati e firmware del tenant (`c2707c5`, fix `06e23ca`, 14
rotte), provisioning di piattaforma, TFTP e libreria dei firmware (`bb29136`, 13 rotte): 40 rotte
v1 (27 del tenant e 13 della piattaforma), ognuna con guardia, OpenAPI e audit. Task 5
(`6ffda55`): tolte le 36 rotte della REST di prima con `provisioning/rest.rs` e `tftp/rest.rs`,
due rotte del pannello per il caricamento dei firmware in `panel_files::platform_router`, test
Rust convertiti, inventario `api_v1_provisioning_inventory`. Task 6 (`d9114b6`, fix `841ce08`):
sezioni 16o, 16p, 16q, 16r, 16s, 16v e il filtro della f4a sulla v1. Task 7 (`f5e34dd`):
sezione f4i. Revisione finale: nessun Critical, un Important (filtri enum a 400) chiuso
nell'ondata `4316a72`, insieme a M1 (descrizione di `time_format`) e M2 (ordine di
`list_firmware`); M3 (tre contraddizioni fra spec e codice) chiuso con note datate nella spec.

Decisioni (Ruling della spec §32, del piano e del registro):
- Ruling 1-2 della spec: pezzo 8 diviso in 8a e 8b; la pagina `/api/v1/docs` sta in 8b.
- Ruling 3 della spec: approvazione dei trunk per IP e gestione dei tenant dalla piattaforma
  restano senza REST (backlog della Fase 11).
- Ruling 4-8 della spec: `POST /platform/firmware` e `…/check` restano rotte interne del
  pannello; `PATCH` dove oggi c'è un `PUT` che sostituisce (restano `PUT` tasti, modelli dei
  tasti, file personalizzati, scelta del firmware e predefiniti); MAC già presente e interno
  pieno 409 `conflict` con il messaggio del dominio; `/api/v1/phone-models`; scritture della
  piattaforma senza `ClientAddr` 403.
- Ruling 10-16 della spec: `rows` per tasti e file, 507 `insufficient_storage`, 503 con
  `Retry-After: 5` in tutta la v1; `GET /platform/firmware/{id}` e `firmware-storage` nuove;
  controllo preventivo anche nella v1; campo assente del `PATCH` resta; MAC non valido nel
  percorso 404; tipi v1 propri solo per `PhoneView`, `FirmwareEntryView`,
  `FirmwareDefaultView` e `TftpSettingsView`.
- Ruling 17-19 della spec: f4i con `[f4i]=16c`, 16s convertita e provata solo sul kernel giusto;
  f4a aggiornata nel pezzo; `no_old_tenant_declarations` (con Ruling 3 del registro: restano
  `GET /{tenant}/` e le pagine).
- Ruling 4 del registro: «versione già presente nella libreria» resta 422 `validation` su
  `version` (il servizio di oggi), non 409 come dicevano §16 e §19: i 409 restano per
  caricamento in corso, identificativo già presente e libreria piena.
- Ruling 5 del registro: il 413 del firmware oltre il limite porta `field: "file"` (la v1 rimappa
  `TooLarge` in un punto solo; il servizio scrive `size` e non cambia). Il 409 della libreria
  piena **non porta `field`**: la mappatura comune scarta il campo (Minor di backlog).
- Ruling 9-10 del registro: `POST /platform/firmware/check` non vuole `ClientAddr`; `PUT
  firmware-defaults/{vendor}/{model}` vuole la chiave `version` (anche `null`), `{}` è 422.
- Ruling T1-a: l'inventario dei MAC è per tenant (nel codice e nei test): lo stesso MAC in beta
  dà 201, un doppione nello stesso tenant 409. Il caso 3 della f4i è riscritto di conseguenza.
- Ruling T1-b: nessun servizio 8a chiama `regenerate_and_reload`: i test asseriscono
  `settled() == 0`.
- Ruling T1-c: tutti i caricamenti dei firmware della 16q passano alla v1; sul pannello restano
  solo le pagine `/admin/` (scarto dalla spec §26.1: provano il servizio, non la pagina).
- Ruling T3-a: `api_v1_inventory::all_routes_contains_v1_routes` resta rosso fra i Task 3 e 5,
  come in 7b. Ruling T2-a: il Task 2 aggiunge `phones::ROUTES`, i Task 3-5 solo i propri moduli.
- Ruling T3-b: `time_format: null` toglie il campo (`clear_time_format`, `$unset`), come dice
  la spec §10; la prima versione lo lasciava com'era.
- Ruling T7-a: la pulizia incompleta di `f4i_restore` dopo un fallimento a metà (Important della
  revisione del Task 7) è declassata a Minor e parcheggiata: ogni giro di install-test parte da
  un container nuovo; stesso limite di 7b per la f4h.
- Correzioni della revisione finale (note datate nella spec): §16 una query illeggibile dà 400
  `validation` come ogni `V1Query`, non 422; i valori sconosciuti dei filtri (`vendor`, `kind`,
  `outdated`) danno 422 sul campo; §27 caso 3 inventario per tenant; §7 `TftpView` ha un
  `Serialize` a mano (la v1 usa comunque `TftpSettingsView`).

Scostamenti:
- `FirmwareUsageView`, `FirmwareChoiceBody` (struct vera con `deny_unknown_fields`) e
  `PhoneWarningSchema` (copia dello schema delle varianti di `PhoneWarning`) sono tipi v1 propri,
  perché i Task 2-4 non toccano i derive del dominio (Ruling 1 del registro).
- `patch_tftp` prende `port` come `i64` per dare 422 su `port` invece dell'errore di serde.
- `outdated=false` dell'elenco dei firmware del tenant mostra i modelli senza telefoni da
  aggiornare (estensione compatibile).
- La f4i scarica file e directory in HTTP in chiaro da `127.0.0.1` (rete fidata per la durata
  della sezione) invece di riavviare il servizio in `direct_tls` come la 16v.
- `tests/it/provisioning_store.rs` di `yggdrasil-telephony` cambia (import e un'asserzione per
  `clear_time_format`, Ruling T3-b); `packaging/install-test.sh` solo nel commento delle
  dipendenze.

Esiti delle prove:
- Task 6: `E2E_SECTIONS=16o,16p,16q,16r,16v,f4a`, debian-12 1812 verifiche e alpine-3.22 1814,
  in sequenza, nessuna sezione intermittente. Giro di correzione (`841ce08`):
  `E2E_SECTIONS=16p,16r,16v,f4a` verde su entrambe (alpine 1612). La 16s è convertita e **non
  provata**: la macchina gira sul kernel 7.3.5-arch1-1 con i moduli del 7.3.8-arch1-1 e
  `nft_redir` non si carica; le stesse rotte TFTP girano comunque nella 16v e nella f4i.
- Task 7: `E2E_SECTIONS=f4i` debian-12 567 verifiche e alpine-3.22 verde, 155 della f4i;
  `E2E_SECTIONS=16o,16p,16q,16r,16v,f4a,f4h,f4i` (prima prova delle sezioni convertite contro il
  prodotto senza REST del tenant, Ruling 11 del registro): debian-12 2115 e alpine-3.22 2117
  verifiche, nessun `FALLITO`, nessun rilancio.
- Task 8: giri completi, in sequenza, con il tarball ricostruito da `4316a72`, senza la 16s
  (kernel 7.3.5 con moduli 7.3.8; `E2E_SECTIONS=16c…16r,16t…16v,f4a…f4i,post`): debian-12 verde
  con 5621 verifiche e alpine-3.22 verde con 5622, al primo giro, nessuna sezione ripetuta (16i,
  16l e f4f non hanno ceduto). Container, reti e immagini di prova rimossi. Suite della
  workspace (`packaging/dev/test.sh --all`): 4534 test verdi (1 saltato, 2 lenti), contro i 4444
  di 7b. Nessun difetto del prodotto, `src/` non toccato nel task. La 16s non è provata sul
  codice di 7b e di 8a: da rifare dopo un riavvio sul kernel dei moduli installati.

Backlog della Fase 11 (dalla spec, dai registri dei task e dalla revisione finale, file
`final-review.md` del ledger; tutto ciò che non è stato corretto nel pezzo). Quelli di 7a e 7b
ancora aperti sono nelle voci dei due pezzi, sopra.
- Approvazione dei trunk per IP e gestione dei tenant dalla piattaforma: oggi senza REST (Ruling
  3 della spec); un integratore della piattaforma non li fa da API.
- `vendor` (e `outdated`) come stringa libera nello schema delle query dei tre elenchi: il
  vincolo sta nel codice e nella descrizione; un `#[param(value_type = …)]` per i client tipizzati.
- 16s non provata sul codice di 7b e di 8a: da rifare dopo un riavvio sul kernel dei moduli
  installati (7.3.8).
- `PhoneWarningSchema` duplica le varianti di `PhoneWarning` (`api_v1/phones.rs`) e il derive su
  `services/phones.rs:110` è inutile: `#[schema(...)]` sulle varianti `untagged` del tipo vero,
  con un test dello schema.
- `null` su `vendor`, `model`, `transport` ed `expansion_modules` del `PATCH` del telefono vale
  «assente» invece di 422: correggere insieme a tutti i `PATCH` della v1 (come `null` sui campi
  obbligatori di 7a e 7b).
- `q` non trova un MAC scritto senza separatori (`?q=805ec0`): normalizzare togliendo `:` e `-`
  da entrambi i lati.
- Cursori sulla posizione: catalogo dei modelli (`{index:06}`), sconosciuti, file e firmware del
  tenant; un elemento nuovo o tolto fra due pagine sposta di una voce.
- `PATCH` del telefono non atomico (lettura, unione, `update`): due `PATCH` concorrenti su campi
  diversi si sovrascrivono; stesso limite del `PUT` di oggi e dei `PATCH` di 7a e 7b (niente `ETag`).
- `patch_tftp` legge `enabled` e poi chiama `tftp_set` (lettura-modifica-scrittura non atomica,
  finestra minima, come il `PUT` di oggi).
- Finestra non atomica fra `save_settings` e `$unset` di `clear_time_format`: se il secondo passo
  fallisce, 500 con gli altri campi e l'audit già scritti; un nuovo tentativo converge.
- Il 409 della libreria piena non porta `field` (`api_v1/error.rs:323`, `Conflict { message, .. }`
  scarta il campo): aggiungere `size` è compatibile, in `firmware_error`.
- `settled_tftp` non aspetta `!listening` con `enabled: false`: `PATCH {"enabled": false}` può
  rispondere `listening: true`.
- 403 mancante da `#[utoipa::path]` delle letture e del controllo della piattaforma (anche le
  rotte di `api_v1/platform.rs`): un solo passaggio su tutto `/platform/`.
- `list_defaults` scarta in silenzio le chiavi non leggibili (`filter_map`): un `tracing::warn!`
  nel ramo `None`.
- `firmware_check` del pannello ripete la mappatura di `QueryRejection` di `upload_query`
  (`panel_files.rs`): renderla generica su `T`.
- `old_provisioning_routes_gone` accetta 401 e 403 (non distingue «assente» da «rifiutata»);
  il ramo `/platform/` di `api_v1_inventory.rs` prova solo 422 e 401, non un 2xx.
- `into_upload` di `firmware_upload.rs` non ha un test che provi la copia dei sei campi di
  `FirmwareCheckQuery` in `FirmwareUploadQuery` (campi duplicati fra le due).
- `capture_logs` (`tests/it/common/config_v1.rs`) usa `set_global_default(...).expect`: panico con
  `cargo test` se un altro test del binario `it` installa il suo subscriber; vale solo con nextest
  (già nel backlog di 7b: un aiuto con `OnceLock`).
- `tests/it/phones_api.rs` ha un test aggiunto dal Task 1 (la linea di base delle asserzioni
  cambia: 353 poi 354 dopo il Task 5) e `FirmwareUsageView` duplica `FirmwareReference` perché il
  derive nel dominio era fuori dal perimetro: unificare.
- Sezione f4i: la pulizia dopo un `FALLITO` a metà è parziale (`f4i_restore` riporta TFTP,
  piattaforma e reti, non la voce `96.86.0.150`/`.151`, il predefinito, la scelta di acme, le
  impostazioni e la directory), quindi un rilancio nello stesso container fallisce con 422
  (Ruling T7-a); alcuni `check` senza diagnostica prima (da riga 19964); il `PATCH` della
  directory manda anche `"extensions": true` (innocuo); il caso 13 si limita a verificare ciò che
  il caso 9 toglie; `sec_remove_network` toglie `127.0.0.1/32` e il /32 dei telefoni senza
  sapere se c'erano già.
- Sezioni di 8a: commenti di `f4a_routes` e descrizione del `check` aggiornati, ma `v1_show`
  stampa fino a 300 caratteri del corpo (chiavi `url`, `tftp_url`, `value` ora oscurate: altri
  campi con token andrebbero aggiunti a `hide`); la rotazione del token di acme nella f4i non
  si può annullare e resta ruotata (il vecchio vale per il periodo di grazia).
- Instabili sotto carico, già note: 16i (copia nella coda a 40 s, PAI del trunk, caso 8b), 16l
  (controlli a tempo delle registrazioni) e f4f (hint).

## 2026-12-13 — Fase 4, pezzo 8b: sicurezza, backup, SIP TLS e documentazione nella v1; prova end-to-end f4j (Task 7 e 8)

Pezzo 8b della Fase 4 (spec `docs/superpowers/specs/2026-12-13-phase4-platform-b-design.md`,
piano `docs/superpowers/plans/2026-12-13-phase4-platform-b.md`, nessuna ADR nuova, nessuna
migrazione) completato sul branch `feat/phase4-platform-b`; chiude il pezzo 8 e con lui la REST
di prima: il router vecchio è cancellato. Task 1 (`0c77dd6`): ricognizione e contratti comuni
(`operation_failed` e `restart_required`, `LockOut` con l'IP, `Outcome::name`, `EventRow::seq`,
`require_client_addr` in `platform_auth`, derive `ToSchema`, firewall, moduli vuoti,
`NOT_IN_OPENAPI` come elenco). Task 2 (`6008fd5`): sicurezza, 14 rotte (`patch_access`,
`patch_settings`, `ban`, cursore sul `seq`). Task 3 (`5b3a63e`, fix `9daffcb`, worktree B):
backup, ripristino e SIP TLS, 12 rotte, e download dei backup in streaming comune alla v1 e a
`panel_files::platform_router`. Task 4 (`f9a8f04`, fix `bc400c5`): pagina `/api/v1/docs` con
Scalar, 2 rotte. Task 5 (`ace4156`): tolte le 20 rotte della REST di prima con `security/rest.rs`,
`backup/rest.rs` e `sip_tls/rest.rs`, `app.rs` ridotto a ciò che dice il §13.1,
`api_v1_legacy_inventory.rs` con le 187 rotte tolte nella Fase 4 (71 + 60 + 36 + 20). Task 6
(`8a1e7e6`): sezioni 16m, 16n, 16o, 16p, 16q, 16r, 16s, 16t, 16u, 16v, f4a, f4b, f4c e f4i sulla
v1. Task 7 (`52f34d0`): sezione f4j. Revisione finale (nessun Critical né Important, cinque Minor
nuovi) e ondata di correzioni (`0e8c8f0`, `d9e49cb`): controlli di 16p e f4j più stretti, testi
«8b» e «via v1», nota datata sul campo `archive` nella spec. 28 rotte v1 nuove (26 della
piattaforma con la sola sessione della piattaforma e 2 pubbliche della documentazione), 20 rotte
vecchie tolte, 1 rotta interna del pannello (`GET /platform/backup/file/{nome}`).

Decisioni (Ruling della spec §34, del piano e del registro):
- Ruling 1-2 della spec: il pezzo non si divide; tutte le rotte sotto `/api/v1/platform/…` con
  `V1Platform`, nessun Bearer, nessun 429.
- Ruling 3-11 della spec: tipi v1 propri (`NetworkView`, `AccessView`, `BanView`,
  `SecurityEventView`, `RulesView`, `CheckReport`, tipi dei backup); reti in una collezione con
  `implicit` e `reason`; `GET` nuovi per rete, blocco, impostazioni e file dei backup; nessun
  `PATCH` delle reti; blocchi con `started_at`, `ends_at`, `repeat_count`, `created_by`,
  `active`; cursore degli eventi sul `seq`; `…/rules` e non `…/settings`; controllo come oggetto
  `{checks}`; valori del dominio letti come stringa (422 sul campo).
- Ruling 12-16 della spec: backup in tre risorse (stato, impostazioni, file); la chiave di
  recupero non entra mai nella v1; download su `…/files/{name}/file`; rotta vecchia del download
  come rotta interna del pannello; SIP TLS con `PATCH {enabled, confirm_restart?}`.
- Ruling 17-21 della spec: codici nuovi `operation_failed` (500) e `restart_required` (409) e
  `LockOut` con l'IP in tutta la v1; errori dei backup da `failure_message` (nessun testo di
  MongoDB o di `age` verso il client); `require_client_addr` in `platform_auth`;
  `/api/v1/platform/…` è «web della piattaforma» per il firewall; inventario unico delle 187.
- Ruling 22-26 della spec: pagina docs con tabella fissa di tre file; `persistAuth: false`,
  `fetch` con `credentials: "omit"`, `XMLHttpRequest` rifiutato; «nessun URL esterno» come
  «nessuna risorsa caricata da fuori» (CSP, `EXTERNAL_HOSTS`, prova headless); bundle senza
  compressione; link nella pagina delle applicazioni. Ruling 27-28: f4j con `[f4j]=16c` e
  `f4j_restore`; 16s convertita e provata solo sul kernel dei moduli installati.
- Ruling 1-12 del piano: Task 1 da solo con tutti i contratti; due worktree (A: Task 2 e 4, B:
  Task 3); il download dei backup nel Task 3; test convertiti sul posto; `api_v1_inventory.rs`
  toccato dai Task 3 e 4 in punti diversi; costruttori degli errori nuovi nel Task 1; file della
  pagina con `include_str!`; prove su debian-12 e alpine-3.22 in sequenza; 16s non provata se il
  kernel non combacia; filtro della f4a; nessuna voce `NOTICE`.
- Ruling 1-15 del registro (Task 1-3): `write_access` e `write_rules` privati sotto lo stesso
  `WRITE_LOCK` (un `tokio::sync::Mutex` preso due volte dallo stesso task si blocca per sempre);
  `patch_settings` valida l'unione e dà l'errore sul campo che lo causa (`<regola>.threshold`,
  `ban_base_s`, …); `security_error` con 409 `duplicate` e `limit_reached` e 422 su `ip` per un
  IP fidato; il `PATCH` dell'accesso scrive una voce per servizio cambiato; `services::backup::settings`
  senza contesto (il `GET` risponde anche con i backup non disponibili);
  `stream_backup(&AppState, &PlatformCtx, name)`; `GET …/networks/{network}` costruito nel modulo
  v1 sopra `networks()`.
- Ruling 5 del registro, **scarto dal §17.2 della spec**: nessun campo `archive`. Il §17.2
  condizionava il cambio a «pannello e TUI non leggono quel campo», e il codice lo smentisce
  (`yggdrasil_ui::backup::invalid_message("nome")` → `UNREADABLE_BACKUP`, usato da `ui_backup.rs`
  e dalla TUI). La v1 distingue l'archivio illeggibile (`Invalid` su `nome`, prodotto solo da
  `RestoreError::Archive`) dal nome non valido (`Malformed` su `nome`) e dà 422 su `name` con
  il testo fisso; `from_restore_error` non cambia. Nota datata nel §17.2 della spec. Costo: se
  un giorno nasce un altro `Invalid` su `nome` nel servizio, la v1 lo mostrerebbe come archivio
  illeggibile.
- Ruling T1-a e T1-b: 16p e f4c usano `pv_events` e `f4c_api_event_after` della v1 e si
  convertono nel Task 6; `sec_ip_events_since` della 16m confronta `at` RFC 3339.
- Ruling T4-a: le query degli elenchi v1 erano pubblicate `"in": "path"` (`IntoParams` senza
  `parameter_in = Query`, difetto preesistente di tutta la v1: con Scalar il «Send» restava
  bloccato da «Path parameters must have values»). Corretto in questo pezzo con un diff solo di
  attributi su tutti i moduli del tenant (`#[into_params(parameter_in = Query)]` su 40 strutture)
  e con il Bearer messo prima della sessione nelle 185 `security(...)` (la pagina propone la
  prima), più un test dell'OpenAPI (`api_v1_docs::openapi_parameters_and_security_order_fit_the_page`).
  Costo: un diff largo su file di pezzi chiusi.
- Ruling T4-b: `shellcheck` non è installato e il pull dell'immagine è negato: solo `bash -n` su
  `vendor-scalar.sh`, `install-test.sh` e `in-container-test.sh`, tutti puliti. Gli avvisi di
  stile non sono stati visti.
- Ruling T4-c: `public_routes.rs` +2 righe (insieme esatto delle rotte pubbliche).
- Ruling T7-a/b/c: `f4j-app` con `Extensions: Lettura` (`Users` non si concede a un'applicazione,
  422 su `grants`: al caso serve solo un Bearer valido rifiutato); la richiesta non fidata del
  caso 12 parte da `$PBX_IP` con `curl --interface` (il container dei telefoni non raggiunge
  `127.0.0.1`); `install-test.sh` copia `vendor/scalar/SHA256SUMS` in
  `/artifacts/scalar-SHA256SUMS` per confrontare lo SHA-256 del bundle servito.
- Ruling F-1: ondata di correzioni unica prima della prova completa: grep del token finto della
  16p su tutti gli eventi, `f4j_keep` su ogni risposta della f4j (solo le intestazioni per i
  download e per il bundle: un file age comincia con `age-encryption.org/v1`), testi della f4a e
  «via REST» → «via v1», nota datata nella spec e rimandi nel piano, screenshot della pagina
  rigenerati (chiaro e scuro, accento leggibile).
- Ruling F-2: Minor 3, 4 e 5 della revisione finale nel backlog (difesa in profondità, la CSP
  blocca già); nessun cambio di Rust a fine pezzo. Ruling F-3: Minor 1 (MongoDB irraggiungibile)
  e T4-b scritti qui. Ruling F-4: i parcheggiati dei Task 1-7 restano nel backlog (T7 Minor 2 e
  5 erano falsi positivi: `check` esce subito con `exit 1` e la trap EXIT riporta lo stato; la
  rotazione dei backup tocca solo i `-pianificato.yggbak`).

Scostamenti:
- Scalar, non Swagger UI: `@scalar/api-reference` **1.88.0**, MIT (copyright Scalar), ultima
  1.x stabile del giorno (SHA-256 del tarball `89780de0…ade549`, bundle `standalone.js` di
  4 844 745 byte). Nessuna condizione del ripiego del §11.3 è scattata: licenza MIT, nessuna
  richiesta di `'unsafe-eval'` (zod gira `jitless`, impostato dallo script d'avvio), nessuna
  risorsa fuori origine, prove del §11.7 verdi. La CSP è quella esatta del §11.6, senza
  aggiunte. `THIRD_PARTY_NOTICES` del pacchetto (pbkit, Apache-2.0) è vendorizzato con il resto;
  il repository non ha un `NOTICE`, la licenza è citata nel README (Ruling 12 del piano).
  `withDefaultFonts` è deprecata e senza effetto nella 1.88.0 (la passiamo comunque a `false`).
- `vendor/scalar/EXTERNAL_HOSTS` elenca 54 host del bundle con il motivo per cui non si
  caricano (spazi dei nomi, link di documentazione, servizi di Scalar spenti o non configurati,
  dati finti del generatore d'esempi); il test `bundle_hosts_are_listed` fallisce se un
  aggiornamento ne porta uno nuovo. Il limite dell'estrazione (solo `http(s)://` minuscolo) è
  scritto in testa all'elenco.
- Esito della prova headless (Task 4, rifatta nell'ondata finale): la pagina aperta sul demo fa
  solo richieste alla propria origine (pagina, tre file, `openapi.json`, `InterVariable.woff2`,
  `favicon.ico`, le prove); nessuna violazione della CSP in console, nessuna eccezione JS;
  `GET /api/v1/credential` con il token di un'applicazione dalla UI di Scalar 200, senza token 401;
  l'header `Cookie` non è mai presente sulle richieste partite dalla pagina, anche con la
  sessione del pannello aperta; `localStorage` contiene solo `yggdrasil-tema`. Scarto dal piano:
  `GET /api/v1/users` col token è 403 (`Users` non si concede alle applicazioni), e quel 403
  prova che la sessione non è passata; il 200 senza cookie è provato su `/credential` e
  `/extensions`. Screenshot in chiaro e in scuro nel report dell'ondata (non nel repository).
- `public_routes.rs` e `api_v1_inventory.rs` toccati fuori dalla lista della Compatibilità
  (Ruling T4-c e un test nuovo `not_in_openapi_are_public_routes`).
- `panel_firmware_routes_stay` (8a) con il filtro `" /platform/firmware"` invece di
  `" /platform/"` (Ruling 9 del registro): eccezione dichiarata alla Compatibilità.
- Il campo `archive` non c'è (Ruling 5 del registro, sopra).

Esiti delle prove:
- Task 6: `E2E_SECTIONS=16m,16n,16o,16p,16q,16r,16t,16u,16v,f4a,f4b,f4c,f4i`, debian-12 4081
  verifiche e alpine-3.22 4083, in sequenza (il binario aveva ancora le rotte vecchie: Ruling 14
  del registro). Task 7: `f4j` sola 580 verifiche su debian-12 e 582 su alpine-3.22 (168 della
  f4j), le quattordici sezioni convertite più la f4j contro il binario senza REST 4249 e 4251,
  la f4j due volte di fila nello stesso container verde. Ondata finale: `16p,f4j` su debian-12
  935 verifiche.
- Task 8: giri completi, in sequenza, con il tarball di `d9e49cb` (Rust invariato dal Task 7),
  senza la 16s (kernel `7.3.5-arch1-1`, moduli `7.3.8-arch1-1`):
  `E2E_SECTIONS=16c…16r,16t…16v,f4a…f4j,17…21` (con la 19b): debian-12 5789, alpine-3.22
  5790. Nessuna sezione ripetuta (16i, 16l e f4f non hanno ceduto), nessun `FALLITO`. Suite della workspace (`packaging/dev/test.sh --all`): 4592 test verdi (1 saltato, 2 lenti), contro i 4534
  di 8a. `cargo fmt --all --check` e `cargo clippy --workspace --all-targets -- -D warnings`
  puliti.
- **16s non provata** sul codice di 7b, 8a e 8b: la macchina gira sul kernel `7.3.5-arch1-1` con i
  moduli del `7.3.8-arch1-1` (`nft_redir` non si carica); le rotte TFTP girano nella 16v e nella
  f4i, quelle TLS e di sicurezza nella 16r, 16v e f4j. Da rifare dopo il riavvio sul kernel dei
  moduli installati.
- **`shellcheck` non installato** (Ruling T4-b): gli script nuovi o toccati sono controllati
  solo con `bash -n`.
- **MongoDB irraggiungibile durante il backup: non provato** (Minor 1 della revisione finale; il
  ledger lo diceva coperto dal caso 13 della f4j, ma il caso 13 cerca testi vietati e nessun
  punto della f4j né dei test Rust ferma `mongod` durante un backup). Sicuro per costruzione:
  ogni `Failed` dei backup passa da `failure_message` (template fissi) e `backup_error` ha un
  test unitario sui quattro rami. La prova d'iniezione è nel backlog.

Backlog della Fase 11 (dalla spec, dai registri dei task e dalla revisione finale; tutto ciò che
non è stato corretto nel pezzo). Quelli di 7a, 7b e 8a ancora aperti sono nelle voci dei pezzi,
sopra.
- Voci nuove di 8b, dalla spec: `PATCH` delle reti (oggi toglie e rimetti); compressione del
  bundle di Scalar (4,8 MB senza compressione, la cache immutabile lo scarica una volta per
  versione); 403 nelle letture della piattaforma (`#[utoipa::path]` di 8a e di `platform.rs` non
  lo documentano, un solo passaggio su tutto `/platform/`); approvazione dei trunk per IP e
  gestione dei tenant dalla piattaforma restano senza v1; rotazione della chiave di recupero.
- Minor F-2 della revisione finale: `NetworkCreateBody` tratta `"note": null` come assente
  mentre `BanCreateBody` dà 422 su `"scope": null` (`deserialize_with = "present"` anche su
  `note`, o documentarlo nell'OpenAPI); `EventSource` non spento da `boot.js` (un `EventSource`
  verso la stessa origine manda i cookie e `connect-src 'self'` lo lascia passare; la 1.88.0
  non lo usa; difesa in profondità per un aggiornamento del bundle); l'estrazione degli host del
  bundle (`bundle_hosts_are_listed` e `vendor-scalar.sh`) vede solo `http(s)://`: aggiungere
  `wss?://` e `//host` (la CSP blocca comunque).
- Prova di MongoDB irraggiungibile durante un backup (sopra).
- Task 1: fallback di `query_field` con `contains("{field}: ")` sui nomi corti `ip`/`zone`/`scope`
  (in 8b tutti i filtri sono `String`, il ramo non scatta); commento di `BODY_FIELDS` senza i
  pezzi 8a e 8b.
- Task 2: cursore delle reti = posizione (salto se una rete sparisce fra due pagine, al più
  `MAX_NETWORKS` voci); `security::ban` legge due elenchi interi (servirebbe un `find_one` per
  `_id`); il 503 di `check` è provato solo sotto nextest (`OnceLock`); `SecurityEventView.at` con
  frazioni di secondo contro i millisecondi di `users::rfc3339` dei blocchi (entrambi RFC 3339).
- Task 3: messaggi di campo dei backup col testo minuscolo del servizio; `PATCH` delle
  impostazioni dei backup senza lucchetto (due `PATCH` concorrenti, o un `PATCH` e il salvataggio
  del pannello, possono perdere una modifica).
- Task 5: l'eccezione «pagina» di `legacy_routes_gone` ammette ogni 2xx `text/html` (oggi le 187
  danno 404 o 405 e il test le conta tutte); i commenti «servizi della REST» in `ui_security.rs`
  e `ui_backup.rs` restano (il piano vieta diff in `src/ui_*`).
- Task 6: `sec_ban_field` usa Python al posto di `date -d`; `|| true` dopo `python3` inghiotte gli
  errori (vale anche per `f4j_pyeval`: un controllo negativo potrebbe passare a vuoto su un JSON
  rotto; da rivedere in blocco); `bk_get` fa tre GET per poll; `sec_events_fetch` ha un tetto di
  2000 eventi (l'anello ne tiene 500).
- Task 7: `f4j_gone` ammette un 2xx HTML per i `GET`; `f4j_restore` con un login fallito non
  avvisa (un `echo` diagnostico); il controllo del caso 1 sulla rotta del pannello è debole ma
  ridondante col caso 9; liste di campi duplicate nella f4j.
- Una sezione rilanciata dopo un `FALLITO` a metà nello stesso container può trovare stato sporco
  (come la f4i); la `f4j` rilanciata di fila su un container sano è verde.
- Instabili sotto carico, già note: 16i (copia nella coda a 40 s, PAI del trunk, caso 8b), 16l
  (controlli a tempo delle registrazioni) e f4f (hint).

## 2026-12-13 — Fase 4, pezzo 9: webhook; prova end-to-end f4k (Task 1-9)

Pezzo 9 della Fase 4 (spec `docs/superpowers/specs/2026-12-13-phase4-webhooks-design.md`, piano
`docs/superpowers/plans/2026-12-13-phase4-webhooks.md`, nessuna ADR nuova) completato sul branch
`feat/phase4-webhooks`: sottoscrizioni per applicazione, consegna firmata, motore con tentativi,
sospensione e registro, reti interne aperte dalla piattaforma, pannello, TUI e prova f4k. Nove
task invece degli otto del §31 della spec (Ruling 1 del piano). Task 1 (`5148a2f`): contratti,
ricognizione di `reqwest` 0.13.5, gusci di `net.rs`, migrazione 5, moduli vuoti. Task 2
(`498d062`, worktree A): rete in uscita, firma e attese (`net.rs`, `sign.rs`, `policy.rs`). Task 3
(`995094e`, worktree B): servizio, cache e registro. Task 4 (`e7d46ce`, `0d8ff8b`, `9bd8e26`,
`5961e48`): motore delle consegne (`dispatch`, `worker`, prova e nuovo tentativo) con un giro di
correzioni. Task 5 (`b292d71`): 12 rotte v1 (10 del tenant e 2 della piattaforma). Task 6
(`ebb7e59`, `c05998d`): pannello. Task 7 (`83049b5`, `31deefd`): TUI. Task 8 (`543c2a7`): sezione
f4k, 197 verifiche. Revisione finale (nessun Critical, 1 Important, 6 Minor nuovi) e ondata di
correzioni F-1 (`88a0306`..`f045973`, 5 commit). Task 9: prove complete e documenti.

Decisioni (Ruling della spec, del piano e del registro):
- Ruling 1-14 della spec: pezzo non diviso; webhook gestiti da chi ha `Applications:
  Scrittura`, non dall'applicazione col suo token (Ruling 5, backlog); consegna almeno una volta e
  senza ordine; firma Standard Webhooks con segreto `whsec_` di 32 byte mostrato una volta e
  rotazione con 24 ore di segreto precedente; attese di otto tentativi (tabella del §10.4),
  sospensione a 10 consegne fallite di fila, registro di 7 giorni fuori dal backup; reti interne
  aperte dalla piattaforma per tenant (`/api/v1/platform/webhook-networks`), `http://` solo
  verso reti interne aperte, nessun proxy (Ruling 14), nessun redirect, risolutore nostro che
  classifica ogni indirizzo a ogni connessione.
- Ruling 1-11 del piano: nove task con il servizio (Task 3) e il motore (Task 4) separati; i
  gusci di `net`, `WebhooksShared`, registro, coda e cache nel Task 1 e i file di test nuovi
  creati vuoti; la TUI dopo il pannello; due worktree al più (A e B) con le coppie 2∥3, 5∥6,
  7∥8; prove end-to-end del Task 8 a Task 7 fermo; token di `f4k-app` nella preparazione;
  `numbers_visible` passato dal chiamante a `get_delivery`; **ultimo tentativo circa 20 h 36 min
  dopo il primo** (74 170 s, somma della tabella; il §10.4 della spec dice «20 h 46 min», vale la
  tabella e il README dice il numero giusto); ordine dei controlli alla connessione: prima
  `blocked_address`, poi `insecure_url`.
- Ruling P1-P14 della scansione pre-flight: il loopback della politica di prova conta come rete
  interna aperta solo sotto `cfg(any(test, feature = "test-fixtures"))` e `validate_url` non lo
  ammette mai (P1); il risolutore conosce lo schema e il client è per (tenant, https/http) (P2);
  `secret_key` accetta qualunque base64 non vuoto dopo `whsec_` (il vettore pubblicato ha 24
  byte, P3); `OpenNetwork` con le derive già nel Task 1 (P4); i bit dell'host di una rete dei
  webhook si azzerano come in `Cidr::parse` e il doppione si controlla dopo (P5); ogni
  aggiornamento di una consegna filtra sullo stato atteso, mai `upsert` (P6); dopo la sospensione
  il worker invalida la cache (P7); `retry_delivery` prende `numbers_visible` e la prova si salva
  `masked` (P8); la prova salta il controllo del tipo e non tocca i contatori (P9);
  `backlog_respects_concurrency_limits` con almeno 9 webhook (P10); `WebhookUpdateInput.enabled`
  è `Option<bool>` e il servizio scrive nell'audit solo i campi che cambiano (P13).
- Ruling dei task: T1-d e T2-a (IPv6 incorporati, `64:ff9b:1::/48`, SIIT e credenziali nell'URL
  rifiutati in `deliver`: difesa SSRF), T3-d, T4-a/b/c (ripresa all'avvio su ogni tenant
  registrato, contatore oltre 10 per al più tre tentativi già in volo), T5-a, T6-a/b/c, T7-a,
  T8-a/b/c.
- Ruling T6-a: **prova visiva del pannello non fatta.** Manca il target `wasm32` per la release
  idratata e la demo (`yggdrasil-demo*`) non si tocca: il controllo visivo della scheda
  dell'applicazione, del dialogo del segreto, della pagina del webhook (`Sheet` dei tentativi,
  filtro dello stato) e della pagina della sicurezza resta **all'utente**, come nel pezzo 7.
  Costo: un difetto di resa nel browser scoperto dopo il merge.
- Ruling F-1: ondata unica di correzioni dopo la revisione finale: I1 (chiudere una rete aperta
  non fermava le connessioni keep-alive già nel pool: `set_networks` ora svuota `ClientCache` se
  l'elenco cambia, con `closing_network_drops_pooled_connections`; chiude anche T2-5), prova di
  P7 non più probabilistica (T4-1), codice `tls` asserito (T4-6), `timeout` nel ciclo del ping
  (T5-3), ramo positivo di P8 e corpi con tipo sbagliato (T5-4), f4k con i soli `webhook.ping`
  (T8-1) e segreti cercati in tutte le risposte tranne il campo `secret` (T8-2), commenti senza i
  nomi dei task (T1-5), M3 (commento dell'audit), M4 (il `debug!` delle scritture senza il nome
  dell'applicazione) e M5 (due test che uscivano dall'host: `unresolvable_name_is_dns` e
  `client_per_tenant_reads_networks_live` ora col risolutore di prova).
- Ruling F-2: M1, M2 e M6 della revisione finale e il Minor 3 del Task 3 nel backlog (sotto): rari,
  nessuna fuga di dati. Il Minor 3 del Task 3 (`enabled: Some(true)` azzera sempre il contatore) è
  conforme alla lettera del §8.4: pannello e TUI mandano `enabled` solo se cambia, l'effetto
  resta ai client v1 che lo mandano sempre.

Scostamenti:
- `reqwest` 0.13.5 passa fra le `[dependencies]` di `yggdrasil-server` (era dev) e `hmac` 0.12.1
  nel workspace, entrambi già nel `Cargo.lock` (una riga). La chiamata scelta per la **radice di
  prova** è `ClientBuilder::tls_certs_merge`: aggiunge la radice accanto al verificatore della
  piattaforma, quindi non serve il ripiego «solo radice di prova» del §11.5 (prova:
  `https_with_test_root` 2xx e `https_without_root_is_tls` `tls`). Il client di produzione non
  cambia, e `test-fixtures` non entra nel binario di rilascio (feature non di default, attiva
  solo come dev-dependency; verificato nel Task 1 e nella revisione dell'ondata, con
  `container-build-release.sh` e `build-site.sh` senza `--features`).
- La f4k (Task 8): nel caso 14 `f4kquery` non si cerca nel campo `url` delle risposte che portano
  il webhook (è la risorsa) e i segreti nelle risposte salvo il campo `secret` di creazione e
  rotazione; `/full` si cancella prima della lettura dell'audit; dopo la pulizia il servizio si
  riavvia ancora perché non ricordi la CA di prova (la sezione si ripete nello stesso container).
  La f4a ha il prefisso `/api/v1/platform/webhook-networks` in più (confronta l'OpenAPI esatto).
- Il Task 5 tocca `tests/it/api_v1_inventory.rs` (due righe, Ruling T5-a) e il Task 1
  `tenant_migrations_startup::user_migration_4_creates_app_indexes` (4 → 5 passi, Ruling T1-a); il
  conteggio di `op_name_is_the_wire_tag_for_every_variant` va da 232 a 244.
- Il §10.4 della spec dice «20 h 46 min» per l'ultimo tentativo: vale la tabella, 20 h 36 min
  (Ruling 7 del piano).

Esiti delle prove (Task 9):
- Giri completi, in sequenza (debian-12 poi alpine-3.22), con il tarball costruito dopo
  `f045973` e senza la 16s (kernel `7.3.5-arch1-1`, moduli `7.3.8-arch1-1`):
  `E2E_SECTIONS=16c…16r,16t…16v,f4a…f4k,17…21` (con la 19b): debian-12 5986 verifiche, alpine-3.22 5987, nessun `FALLITO`, nessuna sezione ripetuta (16i, 16l e f4f non hanno ceduto), sola 16s `SALTATA`. Le sezioni f4a e f4k sono verdi su entrambe (f4k 197 verifiche per distro).
- Il caso 9 della f4k su alpine-3.22: verde, `failed` con `tls` senza la CA, poi `delivered` dopo `update-ca-certificates` (identico a debian, `/etc/ssl/certs/ca-certificates.crt`) e il riavvio del servizio: nessuna divergenza fra le due distro.
- Suite della workspace (`packaging/dev/test.sh --all`): 4751 test verdi (1 saltato, 2 lenti), contro i 4592 di 8b. `cargo fmt --all --check` e
  `cargo clippy --workspace --all-targets -- -D warnings` puliti.
- **16s non provata**: kernel `7.3.5-arch1-1` con i moduli del `7.3.8-arch1-1` (`nft_redir` non si
  carica). Da rifare dopo il riavvio sul kernel dei moduli installati.
- **`shellcheck` non installato**: `in-container-test.sh`, `install-test.sh` e `whreceiver.py`
  sono controllati solo con `bash -n` e `python3 -m py_compile`.
- **Prova visiva del pannello dei webhook non fatta** (Ruling T6-a, sopra): resta all'utente.
- **Sospensione, ripresa all'avvio e arresto**: provate solo dai test Rust (`webhooks_delivery`),
  non dalla f4k: la sezione non uccide né riavvia il servizio durante una consegna in coda
  (riavvia solo per la CA di prova), e la sospensione a 10 consegne fallite di fila avrebbe
  richiesto circa 21 ore con le attese vere.

Backlog della Fase 11 (dalla spec, dai registri dei task e dalle revisioni; tutto ciò che non è
stato corretto nel pezzo). Quelli dei pezzi 7a, 7b, 8a e 8b ancora aperti sono nelle voci dei pezzi,
sopra.
- Voci della spec (§3): gestione dei webhook da parte dell'applicazione stessa con il suo token;
  intestazioni personalizzate, autenticazione HTTP del destinatario e certificato client (mTLS);
  proxy in uscita configurabile; avviso per email all'amministratore quando un webhook si
  sospende (oggi audit, log e stato in pannello, TUI e v1); webhook della piattaforma (eventi di
  tutti i tenant); nessuna garanzia di ordine né «esattamente una volta».
- Minor F-2 della revisione finale:
  - M1, un tentativo in volo può scrivere il suo esito su una consegna rimessa `pending` a mano
    (`store.rs` `record_attempt`: servirebbe `schedule_step` nel filtro o un gettone);
  - M2, una cancellazione concorrente allo smistamento lascia consegne `pending` orfane fino al
    TTL di 7 giorni (il worker chiude `webhook_missing` e non cancella il documento);
  - M6, il conteggio delle `pending` a ogni evento non ha un indice proprio (`{webhook_id: 1,
    status: 1}` in una migrazione futura, o un conteggio in coda);
  - Minor 3 del Task 3: `enabled: true` azzera sempre il contatore (voce `webhook.update` con
    `consecutive_failures` se va da >0 a 0, facoltativa).
- Minor della ri-revisione dell'ondata: finestra stretta fra `client_for` e `send` che può
  riusare una connessione del pool appena svuotato (equivale a una richiesta in volo); il nome e
  il commento di `client_per_tenant_reads_networks_live` promettono la rilettura dal vivo delle
  reti, che il test non prova più (`set_networks` svuota la cache): rinominare; il confronto in
  `set_networks` dipende dall'ordine (lo stesso insieme in ordine diverso svuota il pool,
  innocuo).
- Parcheggiati da lasciare (dalla revisione finale):
  - Task 1: asserire la caduta di tutti gli indici nella `down` della migrazione 5 (T1-2), T1-3, T1-4;
  - Task 2: firma vuota in silenzio con un segreto malformato (`warn!` senza valori, T2-3),
    lucchetto di `ClientCache` tenuto durante `build_client`, sincrono e bloccante (T2-4), T2-6,
    T2-8 (`8.8.8.8` su una regressione di due test, ora solo `insecure_url` li ferma);
  - Task 3: T3-4, commento sbagliato in un test (T3-7), test di proprietà per `check_internal`
    (T3-9);
  - Task 4: un panico in `attempt_task` perde un posto di concorrenza (guard con `Drop`, T4-3); le
    credenziali nell'URL danno `Internal` non definitivo e quindi otto tentativi inutili (T4-4 e
    T2-2: non raggiungibile dalle rotte, che le rifiutano);
  - Task 5: T5-1, T5-5, T5-6 (`{}`/`null` 422 prima di 404/403 nell'aggiornamento, `http://` nel
    test di validazione asserisce il 409 del limite, `numbers_visible_to` con un `V1Caller` finto);
  - Task 6: testi d'errore scelti cercando parole nel messaggio, con ripiego sicuro (T6-2: un
    codice di rifiuto strutturato), T6-3, e il token nel percorso mostrato nell'elenco del
    pannello (T6-4, scritto nel README);
  - Task 7: scheda ferma su «Lettura in corso…» se si apre una consegna presto (T7-2), «1 tipi»
    (T7-3), T7-5;
  - Task 8: refuso nel commento (T8-6); `f4k` lasciata sporca se uccisa (CA residua) e il
    `accept` del destinatario che si può bloccare (T8-3..T8-5, T8-7);
  - note da lasciare: T1-6, T2-7, T3-5 (un solo processo), T3-8, T3-10 (il worker chiude
    `application_disabled`), T4-2, T4-5 (l'ordine lo fissano i test della v1), T4-7 e T4-8
    (`ServiceError::internal` logga il testo del driver a livello `error`, convenzione del
    progetto), T6-5, T7-1, T7-4, T7-6.
- Messi da parte dalla revisione finale: IPv6 ISATAP (`…:5efe:a.b.c.d`) e 6rd con IPv4
  incorporato, fuori dalla tabella del §11.1 (servono un router ISATAP o 6rd sull'host); una prova
  (`ping`) con l'applicazione sospesa parte lo stesso (il §9.5 parla solo di webhook spento o
  sospeso).
- Più istanze del servizio sullo stesso database non sono previste (coda in memoria,
  `NETWORKS_LOCK`): un solo processo, come il resto.
- Una sezione rilanciata dopo un `FALLITO` a metà nello stesso container può trovare stato sporco
  (come la f4i); la `f4k` rilanciata di fila su un container sano è verde.
- Instabili sotto carico, già note: 16i (copia nella coda a 40 s, PAI del trunk, caso 8b), 16l
  (controlli a tempo delle registrazioni) e f4f (hint).

## 2026-12-13 — Fase 4, pezzo 10: token personali; prova end-to-end f4l (Task 1-9)

Pezzo 10 della Fase 4 (spec `docs/superpowers/specs/2026-12-13-phase4-personal-tokens-design.md`,
piano `docs/superpowers/plans/2026-12-13-phase4-personal-tokens.md`, nessuna ADR nuova) completato
sul branch `feat/phase4-personal-tokens`: token `yggp_…` creati dall'utente per sé, ingresso nella
v1 e nel WebSocket, comandi e presenza solo sul proprio interno, ciclo di vita con l'utente,
amministratore che vede e revoca, pannello, TUI e prova f4l. Nove task invece degli otto del §30
della spec (Ruling 1 del piano). Task 1 (`edd79af`): contratti, modulo `PersonalTokens`, seed 13,
migrazione 6, ricognizione. Task 2 (`c191fd4`): servizio e ciclo di vita. Task 3 (`8bb1b62`,
`9f5a6d4`, worktree A): ingresso v1, estrattori, WebSocket. Task 4 (`e5e0e71`): `scope_of` con
`Only` per chiamate e presenza. Task 5 (`5aeafe0`): 7 rotte v1. Task 6 (`e7bd93b`, `9581c50`,
worktree B): pannello. Task 7 (`4f265a2`, `6a7822c`): TUI, con un giro di correzioni. Task 8
(`75bd173`): sezione f4l. Revisione finale (nessun Critical, 2 Important, 3 Minor) e ondata di
correzioni F-1 (`3d59065`, `43be48a`, `de0e7d3`). Task 9: prove complete e documenti.

Decisioni (Ruling della spec, del piano e del registro):
- Ruling 1-23 della spec: pezzo non diviso; modulo RBAC `PersonalTokens` con il solo `Scrittura`
  significativo (seed 13: `tenant-admin`); scadenza obbligatoria entro 366 giorni; livello
  effettivo = minimo fra le voci del token e i livelli **correnti** dei ruoli dell'utente,
  «tutti i miei permessi» dinamico, mai il breakglass; `Users`, `Applications` e `PersonalTokens`
  mai concessi e gestione di identità e token solo con la sessione (`session_required`);
  disattivazione e perdita di `PersonalTokens` sospendono, reimpostazione della password revoca,
  cancellazione cancella, cambio della propria password non tocca; proprio interno = interno
  legato (`extensions.user_id`); presenza: scritture solo sul proprio, letture di tutti; `me_access`
  fuori dal RBAC; prefisso `yggp_`, collezione `personal_tokens`, chiave `personal:<id>` per
  secchiello e ultimo uso, attore d'audit `personale:<user_id>:<token_id>`; 10 token attivi per
  utente e 500 per tenant; nessun `PATCH`; pannello con scadenze fisse (7, 30, 90, 180, 365) e due
  pagine, TUI con le stesse due schermate.
- Ruling 1-12 del piano: nove task con pannello (Task 6) e TUI (Task 7) separati; la navigazione
  della TUI in `menu_for` e non in `tenant_nav`; i test del WebSocket in
  `tests/it/api_v1_events_conn.rs`; `scope_of` prende il livello della rotta e restituisce
  `Result<CallScope, ScopeDenied>` (anche `presence::scope_of`); un token personale 403 da
  `scope_of` fra il Task 3 e il 4; i file nuovi e `ScopeDenied` creati nel Task 1; coppie parallele
  3∥6, 4∥5, 7∥8; prove f4l dopo il Task 7; `personal_token.revoke_all` solo se si revoca almeno un
  token; le 13 rotte su `V1Me` con `bearer` e `session` nell'OpenAPI; `user_levels` e
  `require_within` `pub(super)`; prove su debian-12 e alpine-3.22 in sequenza e 16s esclusa.
- Ruling P1-P16 della scansione pre-flight: i tre test che contano i moduli concedibili alle
  applicazioni aggiornati (P1); `me_tokens::ROUTES` e `personal_tokens::ROUTES` nell'inventario
  (P2); attese dei gruppi del pannello (P3); testi dei dialoghi in `yggdrasil-ui/src/users.rs`
  (P4); mappatura degli errori propria del pannello, senza `manage_error` delle applicazioni (P5);
  `TokenShown` `pub(crate)` con `value: String` (P6); i controlli e2e esistenti che contano seed e
  moduli portati a 13 e a 23 (P7); descrizione dello schema `bearer` nel Task 5 (P8);
  `personal_bearer_never_reaches_session_only` con un codice esatto per rotta (P9); ordine
  permesso → corpo → limiti (P10); «token inutile» dopo aver tolto le voci `Nessuno` (P11); il
  Task 8 chiude con `bash -n` (P12); test della TUI e del canale nel Task 7 (P13); sonda delle
  server function nel Task 6 (P14); elenco e dettaglio delle chiamate restano `All` per un token
  fra il Task 3 e il 4 (P15, chiuso dal Task 4); «I miei token» in ogni menu della TUI salvo il
  cambio obbligatorio della password (P16).
- Ruling dei task: T1-a/b/c (aggiornamenti ai test che contano moduli e versioni, file di test con
  la sola riga `//!`, i punti di `events/ws.rs` al Task 3), T3-a (attore d'audit dei contatti
  personali col token, correzione `9f5a6d4`), T3-b (il WebSocket con `password_change_required`
  chiude 4401), **T4-a** (409 `not_a_party`, sotto), T5-a/b, T6-a/b/c, T7-a, T8-a.
- **Ruling T4-a: 409 `not_a_party`, non 404.** Un comando su una chiamata **registrata** di un
  altro interno dà 409 `not_a_party` e non 404 come dice la parentesi del §10.1 della spec: la
  semantica è quella di `Only` del pezzo 5 (§9.2), per cui il 404 vale per il riaggancio, il
  dettaglio, l'elenco e le chiamate fuori dal registro. Un precontrollo darebbe 404 a una parte
  vera di una chiamata appena registrata e non ancora nell'istantanea. Costo: l'esistenza di una
  chiamata registrata di un altro interno si scopre per tentativi (409 contro 404), senza vederne
  parti né numeri, e l'utente la vede già con la sessione. Scritto nel README; un test che fissa il
  409 è nel backlog.
- **Ruling T6-a: prova visiva del pannello dei token personali non fatta.** Manca il target
  `wasm32` per la release idratata e la demo (`yggdrasil-demo*`) non si tocca: il controllo
  visivo di «I miei token» (elenco, dialogo «Nuovo token» con `Select` della scadenza, editor dei
  permessi con i livelli disabilitati, dialogo del valore), di «Token personali» (filtri, `Sheet`
  del dettaglio, «Revoca») e dei dialoghi di reimpostazione e disattivazione degli utenti, in chiaro
  e in scuro, resta **all'utente**. Costo: un difetto di resa nel browser scoperto dopo il merge.
- Ruling T6-c: il Minor 4 della revisione del Task 6 (titoli, liste e descrizioni a mano, stato
  vuoto senza `Empty`) trattato come Important (regola «rust-ui alla lettera»): giro di correzione
  con tre `SectionCard`, `Field`, `Alert` e `EmptyState`.
- Ruling F-1: ondata unica di correzioni dopo la revisione finale. I1: `revoke_all_of_user`
  restituisce `Result<u64, ServiceError>`; in `reset_password` l'ordine è audit, revoca di massa,
  chiusura delle sessioni, `credentials_changed` sempre e poi gli errori (la revoca prima delle
  sessioni): **un errore della revoca arriva come 500** e l'amministratore ripete la
  reimpostazione, idempotente sui token; l'avviso della disattivazione in `update_user` parte
  prima del `?` sulle sessioni (chiude T2-1 e T2-5). I2: `create_token` rilegge l'utente sotto
  `with_admin_lock` e rifiuta (403) se manca, è disattivato o ha l'obbligo di cambio password,
  così una creazione concorrente alla reimpostazione non sopravvive alla revoca di massa
  (`create_rereads_user_in_lock`). T3-2: `rejection_codes` prova che i cinque rifiuti dopo il
  segreto consumano il secchiello `personal:<id>`. M1: il 403 di `POST /api/v1/me/password`
  nell'OpenAPI. M2: il dettaglio di un token orfano risponde come l'elenco (non utilizzabile, motivo
  `user_disabled`, permessi `Nessuno`) invece di 404. M3: `revoked_by` documentato come nome
  d'attore (id dell'utente o `piattaforma:<id>`; chiude T2-2).

Scostamenti:
- Nove task invece degli otto della spec (§30, §31); i test del WebSocket in
  `api_v1_events_conn.rs` e la navigazione della TUI in `menu_for` (Ruling 2 e 3 del piano).
- `create_token` con un utente cancellato dà 403 `forbidden`, non 404 (rilettura sotto il blocco,
  I2): il caso è irraggiungibile in pratica e il 403 è già nell'OpenAPI della rotta.
- Il dettaglio di un token orfano non è 404 (M2) e il suo motivo è `user_disabled` per non
  allargare l'insieme chiuso del §8.3 della spec.
- La f4l (Task 8): il caso 3 usa «crm» senza `grants`, la creazione del token breve è anticipata
  all'inizio del caso 10 e il caso 12 prova il prefisso con le server function e la TUI (le pagine
  caricano l'elenco dal client). La f4a, la f4e e la f4f contano 23 moduli e le espressioni del
  seed arrivano a 13 (Ruling P7 e T8-a); la f4b (20 concedibili) invariata.
- Una sola riga di doc di 94 colonne in `services/personal_tokens.rs` (`create_token`), fuori
  dall'a capo delle righe vicine: estetica, `rustfmt` non la tocca.

Esiti delle prove (Task 9):
- Giri completi, in sequenza (debian-12 poi alpine-3.22), con il tarball costruito da `HEAD`
  (`de0e7d3`) e senza la 16s: `E2E_SECTIONS=16c…16r,16t…16v,f4a…f4l,17…21` (con la 19b):
  debian-12 6183 verifiche, alpine-3.22 6184, nessun `FALLITO`, nessuna sezione ripetuta
  (16i, 16l e f4f non hanno ceduto), sola 16s `SALTATA`. Le sezioni f4a (135 verifiche) e f4l (197
  verifiche) sono verdi su entrambe; i controlli di altre sezioni aggiornati dal Task 8 (le espressioni
  `…,12,13`, i 23 moduli) non hanno ceduto.
- **16s non provata**: kernel `7.3.5-arch1-1` con i moduli del `7.3.8-arch1-1` (`nft_redir` non si
  carica). Da rifare dopo il riavvio sul kernel dei moduli installati.
- **`shellcheck` non installato**: `in-container-test.sh` e `install-test.sh` sono controllati solo
  con `bash -n`.
- **Seconda f4l di fila non eseguibile**: `e2e_select` tiene `e2e_on` in una mappa e deduplica gli
  id, quindi `E2E_SECTIONS=f4l,f4l` gira una volta sola; la sezione si ripete solo in un container
  nuovo (nota della revisione del Task 8). La f4l ripulisce da sé (`f4l_restore` anche su `FALLITO`).
- **Prova visiva del pannello dei token personali non fatta** (Ruling T6-a, sopra): resta
  all'utente.
- Suite della workspace (`packaging/dev/test.sh --all`): 4862 test verdi (1 saltato, 2 lenti), contro i
  4751 del pezzo 9. Il primo giro ne aveva 2 rossi per un contatore non aggiornato dal Task 1:
  `tenant_migrations_startup::seed_10_grants_applications_to_tenant_admin_only` (`SEED_MIGRATIONS` ha 13
  passi, non 12) e `user_migration_4_creates_app_indexes` (`USER_MIGRATIONS` ne ha 6, non 5). Corrette le
  due asserzioni sui conteggi, nessun codice di produzione cambiato. Dopo, il file `tenant_migrations_startup`
  è verde (10 test) e il resto del giro era già verde. `cargo fmt --all --check` e
  `cargo clippy --workspace --all-targets -- -D warnings` puliti.

Note per la spec del pezzo 11 (Web CTI): il suo permesso dedicato è il candidato naturale per i
comandi e la presenza sul proprio interno **senza** `CallControl` e `Presence` del tenant; se la
sua spec lo decide, lo stesso permesso vale anche per `scope_of` dei token personali
(`call_control::scope_of` e `presence::scope_of`, che prendono il livello della rotta e restituiscono
`Result<_, ScopeDenied>`), con una nota datata nella spec dei token personali (§32). Fino ad allora
un utente senza `CallControl` non fa click-to-call col token, e dare `CallControl` a un utente gli
dà con la sessione tutti gli interni (Ruling 9 della spec).

Backlog della Fase 11 (dalla spec, dai registri dei task e dalle revisioni; tutto ciò che non è
stato corretto nel pezzo). Quelli dei pezzi 7a, 7b, 8a, 8b e 9 ancora aperti sono nelle voci dei
pezzi, sopra.
- Voci della spec (§3, §32): gestione degli utenti con un token (integrazione HR); revoca del
  token corrente da sé; rinnovo di un token; avviso di scadenza (per email o nel pannello);
  nessun `PATCH` dei token (cambiare l'etichetta vuol dire un token nuovo).
- Minor del giro di correzioni e della sua ri-revisione: la riga di doc di 94 colonne in
  `create_token` (a capo); `create_token` dà 403 e non 404 per un utente cancellato (annotato,
  irraggiungibile); nessun test RED per I1 (la fixture non simula un guasto del database a metà).
- Parcheggiati da lasciare (dalle revisioni dei task e dal triage della revisione finale):
  - Task 1: T1-1…5 (processo e estetica), chiusi.
  - Task 2: T2-4 (`concurrent_creations_respect_limit` dipende da `ADMIN_LOCK_WAIT` di 10 s: può
    uscire `Busy` sotto carico e rompere l'asserzione `(10, 2)`; tollerare `Busy` o annotarlo
    come instabile); T2-3 chiuso (pannello e TUI mandano `None` per l'etichetta vuota, la v1 la
    vuole stretta).
  - Task 3: T3-1 (l'attore `personale:…` non è provato su `bulk-delete`, `delete-all` e `import`),
    T3-3 (il Bearer non è provato sulle rotte interne del pannello e su una dei ruoli), T3-4
    (`me_access: false` provato solo su `GET`, manca una scrittura), T3-5 (`ws_token_role` non
    aggiunge nulla), T3-6 (il ramo `Application` di `get_me` è irraggiungibile: un commento).
  - Task 4: T4-1 (**test che fissa il 409 `not_a_party`**, Ruling T4-a), T4-2 (il modulo di test
    `call_control::tests` è `pub(crate)` e `presence.rs` lo usa: un modulo di supporto condiviso),
    T4-3 (`PATCH` della presenza con corpo vuoto 422 prima di 403 `extension_required`, già così
    prima del pezzo).
  - Task 5: T5-1 (`admin_revoke_rules` dice «senza nuova voce» senza asserirlo), T5-2 (`Location`
    non asserita assente sulle letture), T5-3 (`status` come stringa nello schema: perde l'enum,
    come le applicazioni), T5-4 (`Location` omessa in silenzio se `HeaderValue::from_str` fallisse:
    impossibile con un id esadecimale), T5-5, T5-6.
  - Task 6: `<div>`, `<p>` e `<form>` di layout come le altre pagine; T6-5 (`DELETE_USER_DESCRIPTION`
    non nomina i token, che si cancellano con l'utente); T6-6 (a capo dei commenti di
    `users_nav_group` e `tenant_nav_groups`); T6-8 (`days` con `unwrap_or(0)`, sicuro: il server dà
    422 e un `Select` non lo produce); il tetto di 200 utenti nel filtro dell'amministratore.
  - Task 7: i testi italiani nella TUI e `day()` che dipende da `format_restart`.
  - Task 8: T8-1 (il controllo «`GET /calls` ha solo la chiamata di A» passerebbe anche senza il
    filtro: serve una seconda chiamata fra altri interni), T8-2 (`f4l_restore` non toglie
    `/root/f4l-token-*.hdr` e `$f4l_tmp` dopo un `FALLITO`), T8-3 (`umask 077` a inizio sezione),
    T8-4 (`f4l_take` termina con `|| true`: un 201 senza `value` passa fino al primo uso), T8-5
    (l'attore dell'amministratore è `.+` nel caso 14), T8-6 (`cat … | grep -c … || true`), T8-7
    (il caso 12 non verifica il titolo della pagina: un 200 con la pagina di login passerebbe),
    T8-8 (il `14` fisso dei token del caso 12). La seconda f4l di fila non è eseguibile (sopra).
- Il costo di quattro letture del database per richiesta (§27) è accettato dalla spec (Ruling 2):
  nessuna cache, nessuna misura fatta.
- `GET /api/v1/permissions/modules` resta della sola sessione (`V1User`): un token personale ci
  riceve 403 `session_required`, la spec non chiede di aprirla.
- Instabili sotto carico, già note: 16i (copia nella coda a 40 s, PAI del trunk, caso 8b), 16l
  (controlli a tempo delle registrazioni) e f4f (hint).

## 2026-12-14 — Fase 4, pezzo 11: Web CTI dell'utente; prova end-to-end f4m (Task 1-8)

Pezzo 11 della Fase 4 (spec `docs/superpowers/specs/2026-12-13-phase4-web-cti-design.md`, piano
`docs/superpowers/plans/2026-12-13-phase4-web-cti.md`, nessuna ADR nuova) completato sul branch
`feat/phase4-web-cti`: pagina «Il mio telefono» sul solo proprio interno, modulo RBAC `WebCti`
(24 in tutto, seed 14), 15 server function, 2 rotte interne del pannello (WebSocket di avvisi e
audio della segreteria), 0 rotte v1 nuove, servizio `services::cti`, filtro per interno e
`user_linked_at` per lo storico, `WebCti: Scrittura` aperto ai token personali sul proprio
interno, prova f4m. Otto task come da §31 (pezzo non diviso). Task 1 (`5edf941`): contratti,
modulo, seed 14, ricognizione. Task 2 (`f3bd534`): servizio e storico dal legame. Task 5
(`6adebb8`, worktree B): `WebCti` ai token personali. Task 3 (`2e947ea`): server function. Task 4
(`e0bafdf`, B): avvisi in tempo reale e audio. Task 6 (`97eadd9`, `84ac9a9`): pagina. Task 7
(`c4450ae`..`2766d49`, B): sezione f4m. Correzione fuori piano del trasferimento (`6fcd6dc`,
`f263af9`, `8b3bc1a`). Revisione finale (opus) e fix wave (`bbd9ad0`..`c575b5f`). Task 8: prove
complete e documenti. Coppie parallele 2∥5, 3∥4, 6∥7 in due worktree.

Decisioni (Ruling della spec, del pre-flight, del piano e dei task):
- Ruling 1-21 della spec: pezzo non diviso; modulo `WebCti` con il solo `Scrittura` significativo
  (a `tenant-admin`, nessun ruolo di sistema: l'amministratore crea «Scrivania»), non concedibile
  alle applicazioni, concedibile ai token personali; tutto solo sul proprio interno (anche con
  `CallControl`/`Presence` sul tenant); numeri in chiaro sulle proprie chiamate senza
  `PersonalData`; WebSocket di soli avvisi senza dati e rilettura con una server function; chiamate
  del ripiego `Dial()` «Non comandabile»; storico dal momento del legame (`user_linked_at`);
  `WebCti: Scrittura` ai token personali con una guardia alternativa (`OwnExtensionRoute`) sulle 10
  rotte; al più 5 WebSocket per utente, polling a 10 s senza e a 60 s con; segreteria con ascolto,
  segna letto/nuovo e cancella, niente download; nessuna azione d'audit nuova, nessuna TUI,
  nessuna rotta v1 nuova.
- Ruling del piano 1-11: rubrica aziendale con `Contacts ≥ Elenco` **oppure** directory dei telefoni
  accesa, altrimenti `available: false` con un testo nuovo (Ruling 14 adattato); `user_linked_at`
  scritto in `link_user` e fuori da `Extension`; `require_web_cti` a 3 elementi; `ManageError`
  senza codici (test sui testi); tetto di 5 con `try_connect_limited`; `mode` non valido → «Filtro
  non valido.»; coppie parallele con file disgiunti; `UI_PAGES` col Task 6 e `UI_SERVER_FNS` col
  Task 1; f4m dopo il Task 6; client WebSocket della f4c copiato; prove in sequenza su debian-12
  e alpine-3.22 con la 16s esclusa (kernel 7.3.5, moduli 7.3.8).
- Le tre verifiche in cima al piano e il pre-flight (P1-P17): test che contano moduli e seed
  aggiornati nel Task 1 (P1); filtro di test per `ui_server_fn_access` (P2); 14 testi del §19 in
  `MANAGE_MESSAGES` (P3); `extension: None` nei letterali di `CdrFilter` (P4); `search_extensions`
  come AND implicito (P5); `user_linked_at` non rinnovato da un salvataggio idempotente (P6);
  autenticazione a mano nelle rotte interne, 404 per un tenant non attivo (P8); guardie in
  `api_v1/mod.rs` (P9); `personal_web_cti_only_own` con i codici di oggi (P10, 409 `not_a_party`
  per le chiamate registrate di altri); inventari con il riferimento al modulo (P16); scostamenti
  di firma accettati (`topic_of` con `known_call`, `received_at` in RFC 3339, P17).
- Ruling dei task: T1-a/b/c (dichiarazioni `ui.cti.*` in `ui_cti.rs`, rotte provvisorie escluse
  dal ciclo d'inventario e rimesse dal Task 4, due test di non concedibilità); T2-a/b; T3-a
  (404 uniforme, 422, 409), T3-b, T3-c; T4-a (`audio_modified_409` unitario, `ws_heartbeat` con
  tempi accorciati), T4-b (`check_permission` con il breakglass come Scrittura); T5-a; T7-a, T7-b,
  T7-c (giro doppio della f4m non eseguibile), T7-d (sostituita dalla fix wave); F-1 (una sola
  fix wave).
- **Correzione fuori piano del trasferimento.** La prova f4m ha trovato un difetto del prodotto:
  dopo un trasferimento cieco `call_control::in_snapshot` teneva ancora chi aveva trasferito come
  parte (il `caller` della vista non cambia), quindi la chiamata restava visibile e comandabile,
  anche dalla v1 con `CallScope::Only` (rischio: riagganciare la chiamata altrui). Corretto in
  `data.call` con `transferred_out` (chi ha lasciato la chiamata trasferendola) e `transferred_in`
  (chi l'ha ricevuta e non l'ha ceduta); `in_snapshot` esclude il primo e include il secondo;
  contano **solo i passi `transfer` con esito `Success`** (un trasferimento fallito, non valido o
  senza esito non cambia le parti: rivisto in un giro di correzione). Note datate nelle spec dei
  pezzi 3 (eventi) e 10 (§32) e nella spec della Web CTI (§34).
- **Fix wave dopo la revisione finale.** Important 1: l'altra parte di chi è in linea dopo un
  trasferimento (`sides`: l'ultimo interno di `transferred_in`, altrimenti chiamante o chiamato che
  non è lui né chi ha trasferito) e il controllo `other` rimesso nella f4m; Minor: 1008 sui frame
  troppo grandi, `call.ended` non perso dalla lista degli avvisati, log senza `ServiceError`,
  isolamento fra tenant e fra permessi (token con il solo `WebCti`), `is_party` con `held_by` e
  `transferred_out`, `maxlength` delle ricerche, composizione svuotata solo dalla composizione,
  «Trasferisci» disabilitato a destinazione vuota, testi «oggi»/«ieri»/«Interno» come costanti,
  intestazione senza separatore in coda, pulizia di `/var/tmp/f4m`, commenti dell'inventario.
- Task 8: `tenant_migrations_startup::seed_10_grants_applications_to_tenant_admin_only` contava
  13 passi del seed, ora 14: corretta l'asserzione (nessun codice di produzione cambiato).

Verifica (Task 8): tarball ricostruito da `c575b5f`. Giri completi con tutte le sezioni **tranne
la 16s** (kernel 7.3.5 contro moduli 7.3.8), `SALTATA 16s (E2E_SECTIONS)`: debian-12 6401
verifiche, alpine-3.22 6402, 0 FALLITO nei giri finali; la f4m ha 218 verifiche su ciascuna, con
f4a, f4l e il resto verdi. Il primo giro su alpine-3.22 si è fermato alla 16i («ring group: il PAI
è il CallerID della rotta», instabile sotto carico, già nota): la 16i da sola è verde (676
verifiche) e il giro completo rifatto è verde. Suite della workspace 4955 test verdi (1 saltato),
`cargo fmt --all --check` e `cargo clippy --workspace --all-targets -- -D warnings` puliti.
**La 16s non è provata** sul codice di 7b, 8a, 8b, 9, 10 e 11: da rifare dopo il riavvio sul
kernel dei moduli installati. `shellcheck` non è installato. La f4m si lancia con la f4a
(`E2E_SECTIONS=f4a,f4m`): da sola, dopo il riavvio dell'install-test, il ricaricamento dopo gli
interni può correre col riavvio. Il giro doppio della f4m non è eseguibile (`e2e_select`
deduplica gli id): la pulizia è coperta dai controlli finali.

**Prova visiva non fatta** (manca il target `wasm32` e la demo non si tocca): resta all'utente,
con `packaging/dev/run-demo.sh` (127.0.0.1:8090), in chiaro e in scuro:
1. «Il mio telefono» con un interno collegato e senza (stato vuoto «Nessun interno collegato»);
2. voce «Il mio telefono» in cima a «Personale» solo con `WebCti: Scrittura`;
3. «Il mio interno» (indicatore di stato, «Stato non aggiornato» con il tooltip a bus fermo) e
   «Presenza» (interruttore, `Select` dello stato con la spunta giusta, notifiche);
4. «Chiamate in corso» (durata che scorre, bottoni, «Non comandabile» per il ripiego) e la
   composizione con Invio e lo spinner; il numero scritto non si cancella con un click-to-call
   da contatti, storico o segreteria;
5. dialogo «Trasferisci la chiamata» (campo, «Subito»/«Dopo aver parlato», bottone disabilitato a
   campo vuoto, chiusura);
6. le tre schede: contatti (due schede interne, ricerca a 40 caratteri, numeri cliccabili, «Carica
   altri»), storico (tre `Select` che si aprono, filtri, «Richiama»), segreteria (badge dei nuovi,
   «Ascolta», **menu ⋮ della riga che si apre**, conferma «Cancella», un messaggio in ascolto non
   si ferma quando finisce un'altra chiamata);
7. `Alert` di riconnessione fermando il server, con i secondi, e ripresa senza ricaricare;
8. uscita dalla pagina: nessuna connessione `cti/events` aperta (scheda Rete).

Per il pezzo 12 (WebRTC nella Web CTI): i punti d'aggancio sono nella spec del pezzo 11 (§16):
una `Card` «Telefono nel browser» nella prima riga, un bottone «Rispondi» sulle righe `Ringing`,
`ui_cti_dial` invariato (squilla prima il proprio interno, un dispositivo WebRTC sullo stesso
interno squillerebbe insieme al fisico), il SIP su WebSocket sicuro **non** passa da
`/{tenant}/cti/events`.

Backlog (dalla spec, dai registri dei task e dalle revisioni; tutto ciò che non è stato corretto
nel pezzo):
- Postazioni condivise: se il `from` del trasferimento è il numero della postazione e non
  l'interno, chi trasferisce da una postazione resta parte (Ruling T7-b).
- Storico che mostra chi ha trasferito: per chi ha ricevuto il trasferimento «Con» resta chi ha
  trasferito, perché il CDR è unico (Minor 8 della revisione finale).
- Interno entrato per trasferimento senza nome: «Interno 214» perché l'istantanea non porta il
  display name; servirebbe una lettura degli interni in `overview`.
- Record vecchi senza esito: i passi `transfer` scritti prima del pezzo non hanno `outcome` e non
  contano per le parti.
- «Trasferisci» disabilitato a destinazione vuota senza test automatico (comportamento del
  browser, nella prova visiva); stesso per lo svuotamento della composizione (Minor 11).
- Giro doppio della f4m non eseguibile (T7-c); f4m da sola subito dopo il riavvio che corre col
  riavvio (usare `f4a,f4m`).
- Dalla revisione finale: Minor 7 (`transferred_out` accetta un `from` che non è un interno:
  filtrare come `censor_step`), 9 (`on_start` del `ListenButton` anche quando l'audio non parte:
  usare l'evento `playing`), 15 (markup minimo a mano e `title=`), 17 (trasferimento con
  consultazione non provato end-to-end nei test Rust), 18 (costante propria per il valore
  sconosciuto di `call_state_label`/`source_label`); più i Minor accettati dei Task 2 (N+1 in
  `voicemail_view`, corsa teorica su `user_linked_at`, `get_str("_id")`) e 3 (`invalid_to`
  fittizio, `rfc3339` vuoto).
- Dal Task 6: date relative nel fuso del browser, prima dell'idratazione l'orologio è `None`
  («—» per la durata); script di `Dialog`, `AlertDialog`, `Select` e `DropdownMenu` non partono
  se il componente nasce nel client (dialoghi della pagina uno per pagina, resi dal server).
- Dalla spec: rubrica aziendale vuota per chi ha solo `WebCti` su un tenant senza directory; nome
  e numeri dei clienti in chiaro ai dipendenti (un'impostazione del tenant, se servisse); lo
  squillo di gruppo senza il chiamante prima della risposta (`ring` per passo nell'istantanea);
  nessuna rotta v1 «mio storico»/«mia segreteria»; messaggi della segreteria solo ascoltati, non
  scaricati.
- Instabili sotto carico, già note: 16i (copia nella coda a 40 s, PAI del trunk, caso 8b: ha
  fermato il primo giro su alpine-3.22 di questo pezzo), 16l (controlli a tempo delle registrazioni)
  e f4f (hint).

## 2026-12-14 — Fase 4, pezzo 12a: WebRTC lato centralino; prova end-to-end f4n (Task 1-7)

Pezzo 12a della Fase 4 (spec `docs/superpowers/specs/2026-12-14-phase4-webrtc-design.md`, piano
`docs/superpowers/plans/2026-12-14-phase4-webrtc-a.md`, nessuna ADR, seed 14 invariato, nessuna
migrazione) completato sul branch `feat/phase4-webrtc-a`: campo `webrtc` dell'interno (v1, pannello,
TUI), endpoint PJSIP `{slug}-{n}.web` nella configurazione di Asterisk, `device_of` come funzione
unica per i parser di canali ed endpoint, `extension.state.devices { phone, browser }` con
`registered = phone || browser`, proxy SIP su WebSocket `GET /{tenant}/cti/sip` con firma del digest
nel server (il browser non conosce mai la password), sezione f4n (casi 1-14). **Il pezzo 12b**
(libreria SIP nel browser, client, interfaccia, prova visiva) **è da fare: fino ad allora nessuna
pagina usa il campo**. Sette task, coppie parallele 2∥3 e 5∥6 in due worktree.

Commit: Task 1 `7beb57c`, `10b05ef` (contratti e prova su Asterisk); Task 2 `7437029`
(configurazione dell'interno); Task 3 `6f7ad8b` in B, unito `5e2d2c5` (Asterisk); Task 4 `c5db710`
(eventi, chiamate, storico); Task 5 `4488257`, fix 1 `4f8be34`, fix 2 `5a372ef` (proxy); Task 6
`a56a686`, `0892497` in B, unito `fe5307c` (f4n); fix wave `e95bbb4` (cancellare l'interno chiude il
telefono nel browser); Task 7 `0cb25d1` (caso 12) e i documenti. Revisione finale (opus): nessun
Critical né Important.

Esito dei cinque Dubbi (Task 1, registro `docs/progress/tasks/2026-12-14-prova-webrtc.md`): tutti
andati bene, nessun ripiego scritto. Nome con il punto (`.web`) valido ovunque; contatto tolto alla
chiusura del WebSocket in meno di 0,2 s (nessun `REGISTER` di chiusura, nessuna deregistrazione
firmata); sfida solo MD5; `res_pjsip_transport_websocket` nel tarball (ora fra i moduli richiesti);
`ClientScheme` e `ClientAddr` letti dalle estensioni, `client_addr_layer` sopra tutto `app_router`.

Decisioni (Ruling del piano, dei task e della revisione finale):
- P1: `generate_web_password` (32 caratteri `Alphanumeric`); `generate_sip_password` dà base64
  URL-safe con `-` e `_` e non passerebbe `web_active`.
- P2: `yggdrasil_ari` riesporta `WEB_DEVICE_SUFFIX`, `Device`, `device_of`, `web_endpoint`;
  `yggdrasil-telephony` dipende da `yggdrasil-ari`.
- P3: i test del Task 3 usano il pool MongoDB, quindi solo dal `flock`.
- P4: `[transport-ws]` sempre in `pjsip_header`; `no_browser_text_unchanged` toglie solo quel blocco.
- P5: la rotazione al cambio di legame sta nel dominio (`contacts/personal.rs`); `purge_orphans_all`
  avvisa e rigenera.
- P6: `notice_on_changes`; `hot_desk: true` su interno acceso dà 422 e nessun avviso.
- P7: audit con il solo `subject`: `webrtc.connect` `extension <n> ip <ip> replaced true|false`,
  `webrtc.refused` `extension <n> ip <ip> reason <motivo>`; mai la password.
- P8/P9: `webrtc` non in `ExtensionOptions`; 422 su `hot_desk` in `apply_options` sullo stato
  risultante; `ExtensionSettingsInput.webrtc: Option<bool>` (`None` = resta com'è).
- P10: i test SSR in `yggdrasil-ui/tests/it`.
- P11: `CtiDevicesView` nella UI (il nome `ExtensionDevices` è già della pagina degli interni).
- P12: `channel_parsers_inventory` come test unitario con elenco di eccezioni esplicito.
- P13: hint di `sys_agent` in `config_gen_apps.rs`; `sys_c2cring`, parcheggio e segretaria
  ereditano da `phone_steps`.
- P14: `Set(YGG_WEB=…)` prima di `contacts_steps`/`desk_steps`, `${YGG_WEB}` subito dopo il telefono
  nel `Dial`.
- P15: la rotta legge `Option<Extension<ClientAddr>>` e `ClientScheme`; senza, «non sicuro».
- P16: `OwnExtension` con `webrtc`, `hot_desk`, `allowed_networks`; una sola `web_active`.
- P17: `md-5` nel workspace. P18: filtro `audit_actions_webrtc`. P19: la f4n gira con
  `E2E_SECTIONS=f4a,f4m,f4n`, «riparte pulita» con `f4n_restore` idempotente nel caso 14. P20: il
  vincolo UI vale per il markup.
- T4-a: `services::registration::states` resta solo telefono; il browser è in
  `extension.state.devices` (una colonna in più nella pagina degli interni è per 12b o backlog).
- T5-a: nel `REGISTER` l'utente del `Contact` deve essere `{slug}-{n}.web` (altrimenti 1008
  `identity`): Asterisk mette il dispositivo nel `To` delle chiamate in entrata e il controllo stretto
  del `From` resta valido. **Il client di 12b registra il Contact con quell'utente** (JsSIP
  `contact_uri`).
- T5-b: primo giro di correzione del proxy (`4f8be34`): I1 via T5-a, M1 (il tetto degli `INVITE`
  conta solo gli iniziali con credenziali), M3 (se l'audit d'apertura fallisce niente 4409 alla
  connessione vecchia: `claim`/`confirm`/`undo`, chiusura 1011 `upstream_unavailable`), M6 (tre test).
- Secondo giro (`5a372ef`): la rilettura trovò N1, tre aperture concorrenti dello stesso utente; la
  presa in carico è `take_over` con un mutex per utente (`TURNS`) su claim, audit e conferma; test
  `take_over_serialized_three_opens`.
- F-1: fix wave = solo il Minor 1 della revisione finale (`credentials_changed` alla cancellazione
  dell'interno, `e95bbb4`); al Task 7 il caso 12 della f4n con `contacts == 0` e la vecchia password
  non più in `pjsip.conf`, la tabella «Valori» del piano su `generate_web_password`, l'esempio nginx con
  il proxy dichiarato fidato; il resto qui sotto.

Dopo lo spegnimento ARI può ancora elencare `acme-215.web` (offline, senza contatti): è l'endpoint
persistente di Stasis, che `res_pjsip` non distrugge al reload. Non è un problema di sicurezza: la
sezione `auth` sparisce da `pjsip.conf` e la password da MongoDB (`$unset`), l'ACL ammette solo il
loopback, il proxy rifiuta l'apertura e non firma più. Il caso 12 accetta «offline o assente», con
`contacts == 0` e la vecchia password non più in `pjsip.conf`.

Cosa deve sapere il pezzo 12b:
- **Avviso prima della rigenerazione.** `credentials_changed` parte prima di `regenerate_and_reload`
  (`apply_webrtc`, `set_user_link`): per le chiusure è un vantaggio, ma un browser che apre in quella
  finestra firma con la password nuova mentre Asterisk ha ancora la vecchia (o nessuna sezione `.web`)
  e riceve 401/403. Il client di 12b deve **ritentare dopo un `REGISTER` fallito**.
- **JsSIP e i metodi vietati.** Il proxy lascia passare solo `REGISTER`, `INVITE`, `ACK`, `BYE`,
  `CANCEL`: JsSIP manda `INFO` per i DTMF e `UPDATE` per i session timer, che chiuderebbero la
  connessione con 1008 `method`. In 12b servono i DTMF in RFC 2833 e i timer spenti.
- Il `Contact` del `REGISTER` con utente `{slug}-{n}.web` (T5-a); il valore `;line=` del Request-URI.
- Prefisso di file statici `/webphone/` nuovo: va aggiunto agli slug riservati (vedi il backlog).

Backlog (dalla revisione finale, dai Task 2-6):
- Risposte del browser senza tetto (M5): la frequenza conta solo le richieste, le risposte passano
  oltre i 16 KiB per frame; un secondo contatore (60 ogni 10 s) le limiterebbe.
- Pong di Asterisk non atteso (M2): un Asterisk bloccato con il TCP vivo non dà 1011 finché una
  scrittura non va in timeout.
- Campo `header` di `DigestFields` scritto e mai letto (M4); host del `Contact` libero (sul
  trasporto WS Asterisk risponde sulla connessione); presa in carico scartata allo spegnimento.
- Indurimento: rifiutare `;line=` nel Request-URI (`endpoint_identifier_order = line,username,ip`) e
  `Replaces` negli `INVITE` come `malformed`; oggi non sfruttabili.
- Audit di accensione e spegnimento solo dalla v1 (il pannello e la TUI non scrivono `config_audit` per
  il salvataggio dell'interno, come prima); `web_allowed` duplicata in `yggdrasil-ui`
  (`pages/extensions.rs`).
- Task 3: ramo `Extension` di `InboundTargets` mai raggiunto, `&PJSIP/<web>` composto a mano in tre
  punti, `warn` generico sulla password non valida, test citofono e ordine della segretaria.
- Task 4: inventario dei parser solo sul letterale `rsplit_once('-')`, `enclosing_fn` fragile,
  `search_extensions` provato in modo indiretto.
- Task 6: caso 8 senza la destinazione «nessuna risposta», testi 401/404/403 non verificati in
  italiano nel corpo, testo «riparte pulita», caso 7 per conteggio; la f4n non si rilancia di fila
  (id deduplicati) e va con la f4a (`f4a,f4n`).
- **Fuori pezzo:** gli slug `brand` e `app_components` (prefissi di file statici del pannello, come
  `pkg` e `fonts`) **non** sono in `RESERVED_TENANT_SLUGS` (`yggdrasil-db/src/slug.rs`): un tenant con
  quello slug si scontrerebbe con la rotta dei file; da riservarli, insieme a `webphone` di 12b.
- Instabili sotto carico, già note: 16i, 16l e f4f.

Prove: tarball ricostruito con `packaging/build-release.sh`; prova f4n verde (204 verifiche della sezione) su
debian-12 e alpine-3.22; giri completi verdi senza la 16s: **6605 verifiche su debian-12 e 6606 su
alpine-3.22** (`E2E_SECTIONS` con tutte le sezioni tranne la 16s). Sul primo giro di alpine-3.22 è
caduta la 16i («il PAI dell'INVITE è il numero dell'interno 113», instabile sotto carico già nota); il
giro rifatto per intero è passato. Suite della workspace (`packaging/dev/test.sh --all`): 5034 test
verdi (1 saltato). `cargo fmt --all --check` e `cargo clippy --workspace --all-targets -- -D warnings`
puliti.

Correzione dopo il `--all`: `ui_auth::tests::cti_server_fns_declared` contava 15 server function `ui.cti.*` e il percorso `/api/ui_cti_{azione}`; con `ui_webrtc_config` (voluta, percorso `/api/ui_webrtc_config`) sono 16; corretti il conteggio e l'eccezione del percorso, `ui_auth` 22/22 verdi.

Esito e dubbi: **16s non provata** (kernel 7.3.5-arch1-1 dell'host e moduli 7.3.8: la prova di
riavvio dell'Asterisk non è affidabile); `shellcheck` non è installato, quindi gli script nuovi sono
controllati solo con `bash -n`. Prova visiva: nessuna (nessuna pagina usa il campo prima di 12b).
Prossima azione: piano del pezzo 12b (Telefono nel browser).

## 2026-12-14 — Fase 4, pezzo 12b: telefono nel browser (Task 1-5)

Pezzo 12b della Fase 4 (spec `docs/superpowers/specs/2026-12-14-phase4-webrtc-design.md`, piano
`docs/superpowers/plans/2026-12-14-phase4-webrtc-b.md`, nessuna ADR, seed 14 invariato, nessuna
migrazione) completato sul branch `feat/phase4-webrtc-b`: JsSIP 3.10.10 vendorizzata e servita da
`/webphone/` (`nosniff`), strato `webphone.js`, contesto `WebPhone` nel guscio del tenant e
`ui_webrtc_config`, `Card` «Telefono nel browser» e barra del telefono, f4n casi 15-17. Con il 12a
il pezzo 12 è chiuso. Cinque task, coppia parallela 3∥4 in due worktree, revisione finale (opus) e
una tornata di correzioni (13 finding su 13 corretti), ri-revisione senza Critical né Important.

Commit: Task 1 `031d50a` (JsSIP, `/webphone/`, testi); Task 2 `049efa5`, fix `1d30518` (strato JS,
contesto, `ui_webrtc_config`); Task 4 `2fb4023` in B (f4n 15-17), unito `02b905b`; Task 3 `0f1855c`
(pagina e barra); correzioni della revisione finale `0c2bee9`; Task 5 i documenti.

Esito dei Dubbi (registro `docs/progress/tasks/2026-12-14-jssip.md`):
- J1 (bundle): va, ma dal tag git 3.10.10 e non da npm (Ruling 1, PF10). J2 (codice di chiusura):
  `ua.on('disconnected')` dà `code`. J3 (richieste spontanee): nessuna con la configurazione dei Valori.
- J4 (telefono fra le pagine): chiuso dal Ruling 2 (nuova scheda e specchio, non la stessa scheda).
- J5 (Firefox e permesso del microfono): chiuso da `autostart_rules` e dal Ruling 10; la prova in
  Firefox è alla prova visiva.
- J6 (`Select` «Microfono»): ripiego, creato nel client con `arm_scripts`; il `Popover` «Tastiera» è
  reso dal server (PF6). Il clic sulle opzioni è alla prova visiva.

Decisioni, «Ruling:» del ledger (`progress.md`):
- Ruling: PF1-PF12 del preflight accettati come scritti (sotto) — appoggiati alla spec e al codice
  attuale — costo: rifacimento locale nel task che li tocca.
- Ruling: PF8 `REGISTER_RETRIES = 10` (30 s) al posto del 5 dei Valori — il ricaricamento di
  Asterisk nella f4n arriva a 30 s — costo: 15 s di tentativi in più se Asterisk rifiuta davvero.
- Ruling: J2/J3 del registro accettati senza rifarli — li esercitano il controllo node del Task 2 e
  la f4n del Task 4 — costo: difetto scoperto due task dopo.
- Ruling: Task 4 passi 3-4 (debian e alpine finali) nel giro completo del Task 5, in A dopo l'unione
  di B e del Task 3 — il caso 17 dipende dal Task 3 — costo: un giro f4n in più se il 17 resta rosso.
- Ruling: `place_call` è `Callback<String, Placed>` (Browser/Server/Refused) invece di
  `Callback<String>` — serve a svuotare la composizione solo sulla strada del browser — costo: firma
  da cambiare se un'origine ne ha bisogno diversa.
- Ruling: `PhoneError::Failed` usa il testo `BROKEN` con «Riprova» — il §20 non ha testo per la
  registrazione fallita — costo: testo da ritoccare.
- Ruling: rifiuti di `place_call` (`ALREADY_IN_CALL`, `ERR_INVALID_NUMBER`) come toast sonner —
  quattro origini uniformi — costo: basso.
- Ruling: riga «Browser» sempre presente, «Non registrato» se `browser_enabled` è falso (§16.2) —
  costo: nessuno.
- Ruling: I-2 della revisione finale, opzione (a): un errore del microfono su «Rispondi» o «Chiama»
  ferma lo strato, la chiamata in squillo è rifiutata e «Riprova» riparte — notifica coerente con il
  bottone — costo: una chiamata persa con il microfono guasto (l'opzione (b) avrebbe lasciato un
  testo «premi Riprova» senza il bottone).
- Ruling: N-1 (`rt.calling` resta in specchio dopo un rifiuto del leader) e N-2 (`pagehide` manda
  `Off` anche con la pagina nel bfcache) reali ma improbabili, al JOURNAL e alla prova visiva —
  costo: notifica fuorviante rara; specchio che chiamano dal server dopo un «indietro».

Ruling del piano (1-13) e del preflight (PF1-PF12):
- Ruling 1: JsSIP **3.10.10** dal bundle `dist/jssip.min.js` del tag git, da `raw.githubusercontent.com`
  con SHA-256 fissato (nessun tarball npm da 3.9.4 a 3.14.2 ha un bundle per il browser, il 3.12.0 ne
  ha uno sbagliato) — costo: non è l'ultima 3.x e la fonte non è npm; un aggiornamento chiede un
  bundle costruito da noi.
- Ruling 2: il telefono vive in **una scheda** (lock `ygg-webphone:{tenant}:{user_id}`), le altre
  lo mostrano in specchio con `BroadcastChannel`; in squillo o in chiamata i collegamenti interni si
  aprono in una nuova scheda e F5 chiede conferma; un cambio di pagina senza chiamata ricarica e
  riaccende — il pannello naviga ricaricando le pagine (`rel="external"`) — costo: ogni cambio di
  pagina riapre il SIP (una voce `webrtc.connect` e un'apertura del tetto di 10 al minuto: oltre,
  429 e nuovo tentativo); una scheda in più durante una chiamata; un testo nuovo.
- Ruling 3: contratto di `webphone.js` allargato (`contactUri`, `user`, `audioContext`, eventi
  `ringer` e `media`, `leader` e `channel`, nuovi tentativi del `REGISTER`); il controllo «browser non
  adatto» passa al WASM e `supported()` non c'è — costo: contratto da tenere allineato fra JS e Rust,
  verificato da `webphone-check.mjs`.
- Ruling 4: `WebPhoneSetup.user_id` nella vista di `ui_webrtc_config` (non è un segreto) — costo: un
  campo in più rispetto al §17.2.
- Ruling 5: `dialable` passa a `yggdrasil_ui::cti` e il server la usa — costo: `services::cti::dialable`
  è un involucro, con un test che le due strade concordino.
- Ruling 6: «Il mio telefono» legge `ui_webrtc_config` con la pagina (SSR `Async`) e `CtiBody` riceve
  `phone`; la barra la legge solo nel browser e solo con la chiave «on» — costo: una prop nuova in
  `CtiBody` e nei test esistenti.
- Ruling 7: verifica del contratto JS con node (`webphone-check.mjs`), solo sviluppo, fuori da
  `test.sh` — costo: node richiesto a chi tocca `webphone.js`.
- Ruling 8: i casi f4n 15-17 stanno prima della pulizia del caso 14 e preparano da sé il loro stato;
  «solo fidate» e `NotSecure` da `$PBX_IP` — costo: numerazione dei casi fuori ordine nel file.
- Ruling 9: `X-Content-Type-Options: nosniff` su ogni asset di `serve_asset` — costo: un'intestazione
  in più su `/pkg/`, `/fonts/`, `/app_components/`, `/brand/`.
- Ruling 10: avvio automatico con il permesso `granted` o con una query che fallisce, mai con
  `denied` o `prompt` (J5) — costo: in Firefox, senza il permesso ricordato, la richiesta del
  microfono a ogni pagina.
- Ruling 11: coppia parallela 3∥4, nient'altro — costo: le prove della f4n aspettano il Task 3.
- Ruling 12: testo nuovo «Il telefono nel browser è attivo in un'altra finestra.» per le schede
  specchio — costo: una nota datata nel §20.
- Ruling 13: valore di `localStorage` in JSON `{"on":true,"mic":…}` — costo: nessuno.
- PF1: `Cti.dial` resta l'`Action` di `ui_cti_dial`; i quattro siti (composizione, `DialButton`,
  segreteria) chiamano `place_call`, che instrada (la Verifica 6 dimenticava la segreteria, `pages/cti.rs`).
- PF2: regola componibile in `yggdrasil_ui::cti` (`MAX_TARGET_DIGITS`, `valid_target`), riesportata da
  `services::call_control`. PF3: `call_from` con `ClientAddr` e `ClientScheme` nei test di
  `ui_webrtc_config` (`Ok` da loopback, `NotSecure`, `Network`). PF4: «conteggio di `UI_SERVER_FNS`»
  letto come test `webrtc_config_declared` più il binario `declared_server_fns`. PF5: `keep_page` con
  il `target`. PF6: `Popover` «Tastiera» sempre dal server, `Select` del microfono creato nel client e
  armato con `arm_scripts`. PF7: casi 15-17 dopo il 13 e prima del 14. PF8: 10 tentativi da 3 s. PF9:
  il Ruling 2 attua §15.1 e §34.2.3 (note datate nella spec). PF10: JsSIP dal tag git (nota nel §14).
  PF11: `JsSIP.debug.disable()` prima dell'UA e nessun messaggio SIP in console. PF12: `SHA256SUMS`
  di `webphone/` fra i file obbligatori di `install-test.sh`.
- `webphone` è uno **slug riservato** (`yggdrasil-db/src/slug.rs`): `/webphone/` è un prefisso di file
  statici, come `pkg` e `fonts`; un tenant con quello slug si scontrerebbe con la rotta.

Scostamenti dalla spec (note datate nella spec): il telefono non resta nella stessa scheda al cambio
di pagina (§15.1 e §34.2.3, PF9); JsSIP dal tag git e non dall'ultima 3.x di npm (§14.1, PF10);
contratto di `webphone.js` allargato (§14.3, Ruling 3); `user_id` nella vista (§17.2, Ruling 4);
testo nuovo per lo specchio (§20, Ruling 12).

Revisione finale e correzioni (`0c2bee9`): I-1 (WebSocket chiuso in chiamata: sessione rilasciata,
`ended failed` prima di `connecting`, caso `disconnect_releases_session`), I-2 (errore del microfono:
opzione (a)), I-3 (`pagehide` del leader pubblica `Off`; in specchio «Chiamata avviata dal browser.»
solo all'eco di `Outgoing`), I-4 (titolo della barra in `CardHeader`/`CardTitle`), M-1 (f4n 17 cerca
`data-name="WebPhoneCard"`), M-2 (`activate` con motivo), M-3 (notifica solo se `call` parte) e i minor
2, 4, 5, 6, 7, 8 dei task (4410 con `recheck` `Ok`, `route` pura, SSR della `Card` con `Unavailable`,
body di anna nel caso 16, pw-3 diversa da pw-2, `nosniff` sul 304).

Minor rimandati (non corretti):
- M-4: `retrying`, `ringer_blocked` e `notice` non passano alle specchio: lì mancano «scollegato» e
  l'esito delle chiamate partite dalla specchio (un `call()` rifiutato dal leader non dà esito).
- N-1: in specchio `rt.calling` resta valorizzato dopo un rifiuto del leader (lo stato resta `Ready`):
  una chiamata verso lo stesso numero partita da un'altra scheda mostra «Chiamata avviata dal browser.»
  per una chiamata non chiesta. Correzione possibile: azzerare `calling` a ogni comando o con un timeout.
- N-2: `pagehide` pubblica `Off` anche con `event.persisted` (bfcache): tornando dalla cache il telefono
  è ancora acceso ma le specchio sono passate a `Off` e chiamano dal server. Improbabile (in Chromium il
  Web Lock tenuto esclude dal bfcache); correzione possibile: ripubblicare lo stato su `pageshow`.
- **Limite di I-3:** una scheda che si chiude senza `pagehide` (arresto o crash del browser) lascia le
  specchio orfane su «Pronto» finché lo stato non cambia: i comandi vanno a nessuno.
- **Effetto di I-2 (a):** con il microfono guasto lo strato si ferma, la chiamata in squillo si perde e il
  telefono resta spento fino a «Riprova» (lock e chiave «on» restano).
- T1: `&bundle[..512]` nel test (solo test, messaggio poco chiaro con un bundle troncato); rosso visto
  solo per `yggdrasil-ui`; licenze delle dipendenze dichiarate per «versioni recenti» (le versioni
  incluse nel bundle minificato non si ricavano).
- T2: `halt()` durante lo squillo con `UA.stop()` rimandato di 2 s e `_reconnect` a 2 s (fragile, non
  coperto dal finto node, va nella prova visiva); `webphone.rs` a oltre 2 000 righe, il modulo `browser`
  da spostare in un file suo; dopo 10 `REGISTER` falliti il lock si rilascia con `on: true` e ogni
  scheda rifà 30 s; con il 4401 manca `set_state(Off)` prima del login (la pagina naviga via).
- T3: `CtiPage` legge overview e `webrtc_config` in serie e un `Err` toglie la pagina (stesso guard,
  guasti correlati); `bump` duplica `WebPhone::notify`; tasti della tastiera non disattivati prima
  dell'idratazione (il `Popover` è nascosto fuori da `InCall`); `MicSelect` incrementa `built` nel
  render e lo script `Select` ritenta all'infinito se l'elemento sparisce.
- T4: `f4n_restore` ripristina anche l'accesso di piattaforma (voluto, nessuna azione).

**Prova visiva lasciata all'utente** (§26 con le modifiche del piano; demo locale
`packaging/dev/run-demo.sh` su 127.0.0.1:8090, o `yggdrasil.local` in HTTPS, un interno con «Telefono
nel browser» acceso e un telefono o un secondo browser per chiamare):
1. `Card` «Telefono nel browser» in chiaro e in scuro: non disponibile (interno senza browser, senza
   interno, pannello non in HTTPS), spento, collegamento, pronto; barra non sovrapposta alla navigazione
   in scuro e su mobile.
2. Attivazione: richiesta del microfono, `Spinner` e «Collegamento…», «Pronto» e toast «Telefono nel
   browser attivo.»; spegnimento con toast; permesso negato o nessun microfono → `Alert` con «Riprova»;
   `AudioContext` avviato dal clic di «Attiva» e suoneria muta fino al primo clic con il testo che lo dice.
3. Entrata: suoneria udibile, telefono fisico e browser che squillano insieme, titolo della scheda,
   «Rispondi» nella `Card` e sulla riga di «Chiamate in corso», «Rifiuta» (rosso) che lascia squillare il
   telefono, audio **nei due versi con l'impronta DTLS in maiuscolo** (SDP), il telefono fisico che smette.
4. In chiamata: durata, «Muto» (badge «Microfono spento», l'altro non sente), tastiera DTMF dal `Popover`
   verso `*97` (la segreteria risponde ai tasti), «Attesa»/«Riprendi» e trasferimenti dalla riga,
   «Riaggancia»; una chiamata di **oltre 30 minuti senza chiusura 1008**.
5. Uscita dalla composizione, dalla rubrica, dallo storico e dalla segreteria («Chiamata avviata dal
   browser.», composizione svuotata); numero occupato e inesistente con i testi giusti; «Chiama» durante
   una chiamata («Sei già in chiamata nel browser: riaggancia prima.»).
6. **Cambio di pagina durante una chiamata: «Apri Il mio telefono» e i collegamenti si aprono in una
   nuova scheda con la barra in specchio e i comandi che funzionano**; chiamata in arrivo mentre si è su
   un'altra pagina; **F5 con la conferma** (`beforeunload`) in squillo e in chiamata; **titolo della
   scheda** durante lo squillo.
7. Ricarica senza chiamata: il telefono si riaccende da solo; **prima registrazione subito dopo
   l'accensione del campo** (nuovi tentativi del `REGISTER` per tutta la finestra del ricaricamento).
8. **«Attiva» nella seconda scheda e «Usa questa finestra» senza rimpallo; chiusura della scheda che
   tiene il telefono → un'altra lo prende**; il comando dato da una specchio (Chiama, Rispondi, Muto,
   Riaggancia) arriva alla scheda che tiene il telefono.
9. Server fermato e ripartito: `Alert` di riconnessione, poi «Pronto» senza ricaricare; logout da un'altra
   scheda → login; **4409** (seconda finestra) anche durante lo squillo, con «Usa questa finestra»;
   `halt()` in squillo: dopo un 4409 in squillo nessuna nuova connessione (`UA.stop()` rimandato di 2 s).
10. Scelta del microfono con due dispositivi: il `Select` «Microfono» creato nel client si apre, risponde
    ai clic e ricorda la scelta (J6); `Popover` «Tastiera» si apre in chiamata.
11. **Firefox con il permesso del microfono non ricordato** (J5: la richiesta a ogni pagina), Chrome o Edge
    almeno; Safari se disponibile; **bfcache** (indietro/avanti con il telefono acceso, N-2).
12. Scheda Rete: nessuna richiesta a host esterni, gli script `/webphone/` caricati solo dopo
    l'attivazione; **nessuna password nei frame del WebSocket `cti/sip` e in `localStorage`** (solo
    `{"on":…,"mic":…}`).

Prove: tarball ricostruito (`packaging/ui/build-site.sh`, poi `packaging/build-release.sh`); f4n casi
15-17 (con le correzioni M-1, minor 6 e 7 e il caso 14 di pulizia dopo i nuovi casi) e giri completi con
tutte le sezioni tranne la 16s: 6633 verifiche su debian-12 e 6634 su alpine-3.22 (f4n con i casi 15-17 verdi in entrambi; 0 FALLITO). Suite della workspace
(`packaging/dev/test.sh --all`): 5078 test verdi (1 saltato); `node --check` di `webphone.js` pulito e
`node packaging/dev/webphone-check.mjs` `OK 11/11`. `cargo fmt --all --check` e `cargo clippy --workspace --all-targets -- -D warnings` puliti.

Esito e dubbi: **16s non provata** (kernel 7.3.5-arch1-1 dell'host, moduli installati 7.3.8-arch1-1:
`nft_redir` non si carica e la prova di riavvio dell'Asterisk non è affidabile); `shellcheck` non è
installato, gli script sono controllati solo con `bash -n`; 16i, 16l e f4f instabili sotto carico, già
note. Prossima azione: **Fase 5, in attesa dell'utente**, e la prova visiva sopra.

## 2026-12-16 — Revisione del codice (audit 2026-12-14), chiusura: instabilità nuove e bomba TTL dei CDR

- **Install-test, nuova instabilità nella sezione TLS** (`tr-to185`, `packaging/test/in-container-test.sh:9750`):
  nel primo giro su debian-12 del Task 12 il controllo «la chiamata verso 185 ha avuto una risposta di
  errore» è fallito con `codice nessuna` (`test: nessuna: integer expression expected`). Il telefono di
  prova 187 non ha ricevuto nessuna risposta finale all'INVITE verso 185 (registrato solo su UDP) entro i
  suoi 40 s (`RISPOSTE prima=401 finale=401 dopo=nessuna`). Il giro completo rifatto è verde: 6845
  verifiche su debian-12, 6846 su alpine-3.22. La sezione è fuori dal diff della revisione (nessun
  `sleep` tolto, nessun helper `tr_*`/`tp_*` cambiato): da tenere d'occhio insieme a 16i, 16l e f4f,
  instabili sotto carico.
- **Bomba a orologeria dei CDR con data fissa nei test** (Task 13, c10f515): l'indice TTL `ended_at_1`
  (90 giorni, dalla migrazione della telefonia) faceva cancellare dal monitor TTL di MongoDB, che gira
  ogni 60 s, i CDR dei test con data fissa ormai più vecchia di 90 giorni: `api_v1_cdr` instabile dal
  2026-09-13. `common::insert_cdr` toglie l'indice prima di inserire; usato da `api_v1_cdr`, `ui_cdr` e
  `resource_pages` (c10f515) e, dopo la revisione finale, anche da `tui_channel` e `tui_contract` (data
  del 2026-10-30: a rischio dal 2027-01-28) e dall'inserimento in blocco di `cdr_export_over_limit_422`
  (`common::drop_cdr_ttl_index`; data del 2026-06-15, già esposta). L'indice tolto non torna: i test della
  conservazione (`set_retention`, `reconcile_cdr_retention`) non devono usare questi helper.

## 2026-12-17 — Fase 5, pezzo 1: portafoglio credenziali (Task 1-8)

- **Cosa:** crate `yggdrasil-vault` (XChaCha20-Poly1305, chiave per tenant con HKDF-SHA256 e info
  `yggdrasil-vault/v1/<slug>`, AAD `slug\0id\0key_version`, nonce casuale a 24 byte, `Debug` a mano
  ovunque); chiave di macchina `/var/lib/yggdrasil/vault/master.key` (riga
  `yggdrasil-vault-key v1 1 <base64>`, file 0600, cartella 0700, scrittura atomica), generata solo
  alla prima scrittura e mai se esistono segreti (503 `vault_unavailable`); servizio con limite di 500
  segreti per tenant, nome unico senza maiuscole, `in_use` 409; modulo `Vault` (seed 15, 25 moduli);
  sei rotte v1 `/api/v1/vault/secrets…`; pannello «Automazioni → Credenziali» (`/:tenant/admin/vault`);
  schermo TUI «Credenziali»; migrazione `VAULT_MIGRATIONS` v1; backup con la chiave e ripristino a tre
  casi (macchina senza chiave, stessa chiave, chiave diversa: ricifratura idempotente con la chiave
  locale, compare-and-swap sul nonce); controllo di sicurezza 18; prova end-to-end f5a.
- **Revisione finale (opus): con correzioni, tutte fatte** (`500e36a`, `d476591`): chiave spostata
  da `/var/lib/yggdrasil/asterisk/vault/` alla posizione della spec; ripristino a caldo con file
  assente e chiave in memoria (si riscrive la chiave in memoria, mai quella dell'archivio; file
  diverso dalla memoria: avviso «riavvia il servizio», nessuna ricifratura); log controllati anche
  sulle rotte v1 con errori e corpi malformati, cattura verificata da un assert positivo; elenco del
  pannello senza N+1 (`list_with_status`); 413 nell'OpenAPI; suggerimento del valore per tipo nella TUI.
- **Prove:** f5a verde (616 verifiche su debian-12, 618 su alpine-3.22); giri completi con tutte le
  sezioni, 16s compresa (kernel 7.3.8 allineato): 6914 verifiche su debian-12 e 6915 su alpine-3.22,
  0 FALLITO. Suite della workspace: 5280 test. Correzioni di prove vecchie trovate nei giri: la f4b
  conta 21 moduli concedibili (con `Vault`); f4n caso 17 e `ui_cti::page_renders_for_web_cti` cercano
  la barra e la voce di menu fuori da «Il mio telefono», che dal commit e7e5d68 non ha il guscio.
- **Instabilità:** `webrtc_proxy::violations_close_1008_with_audit` (BYE contati 30 invece di 3 nella
  suite completa, verde da solo); install-test alpine «ring group: il PAI è il CallerID della rotta»
  fallito una volta, verde al giro dopo. Da tenere d'occhio con 16i, 16l, f4f e tr-to185.
- **Deviazioni dalla spec (annotate in §14 e §16.2):** azioni a icone invece del `DropdownMenu`
  (`ListGrid` non ammette menu); `in_use` nel dialogo invece che nel toast; descrizione con `Input`;
  nessun gruppo «Automazioni» nella TUI (menu piatto); la ricerca `q` guarda nome e descrizione; il
  controllo 18 dopo un ripristino può dare `avviso` (chiave più recente dell'ultimo backup).
- **Pezzo 2:** `ServiceError::SecretInUse` con i nomi strutturati invece del testo analizzato da
  pannello e TUI.
- **Backlog della Fase 11:** lock tenuto durante `write_key`; test 403 su id sconosciuto; `Textarea`
  per la descrizione; valore che resta nel segnale dopo un errore; testo «Elenco parziale» scritto
  nella TUI; PEM su più righe non inseribile dalla TUI; `Debug` derivato degli argomenti delle server
  function con segreti (anche `ui_users`: newtype `#[serde(transparent)]` con `Debug` a mano); cartella
  `vault/` 0700 nel controllo 18; percorso relativo della chiave in setup; chiave comparsa nel file
  dopo l'avvio caricata solo alla prima scrittura; finestra in cui il tenant ripristinato è attivo
  prima della ricifratura; uid separato per Asterisk (oggi legge ogni file del servizio).

## 2026-12-17 — Fase 5, pezzo 2: motore dei passi e attuatori (Task 1-11)

- **Cosa:** ADR-0007 (prova ARI su Asterisk 22.11: 128 verifiche; `continue` verso un exten assente
  risponde 204 e riaggancia, quindi `DIALPLAN_EXISTS` prima di ogni `continue` ed exten `i` verso
  `err`); passi in `yggdrasil-wire` (`Destination` spostata da telephony); crate `yggdrasil-heimdall`
  con compilazione, modelli (URL solo da `render_url`, segmenti `.`/`..` rifiutati, autorità e
  intestazioni controllate), condizioni, motore e registro `flow_runs` (TTL 7 giorni); attuatori in
  telephony (numero fisso, `allowed_extensions`, contesto con `s`, `g…`, `err`, `T`, `i`); applicazione
  Stasis `yggdrasil-heimdall` (rete di sicurezza `TIMEOUT(absolute)`, guardia di rete dei webhook,
  niente redirect, 256 KiB, permessi 20 per tenant e 200 per la piattaforma); modulo `Actuators`
  (seed 16, 26 moduli, 22 concedibili); 7 rotte v1; pagina «Attuatori» nel pannello e schermata nella
  TUI con l'editor dei passi; `used_by` del portafoglio e `SecretInUse` strutturato (pannello e TUI
  leggono l'elenco); prova end-to-end f5b (20 casi).
- **Decisioni del controllore (Ruling):** il corpo della richiesta non entra nel registro se il passo
  usa una credenziale, quello della risposta sì, mascherato; **scrivere un `auth` richiede
  `Vault: Scrittura`** (revisione finale: con `Actuators: Scrittura` e `Vault: Elenco` si poteva
  mandare un segreto a un host proprio e leggerlo); l'URL dei passi nel registro solo con
  `PersonalData`; markup di sola lettura (`ul`, `p`, `pre`) ammesso nel pannello, vietati i controlli
  nativi; errori dei passi tutti in cima all'editor col percorso.
- **Difetti trovati dalle revisioni e corretti:** segreto riflesso dentro le variabili (`extract`);
  percorso con `..` da una variabile; nomi audio non validi senza riga; interni cancellati rimasti in
  `allowed_extensions`; `interrupt_all` che marcava `interrupted` corse vive; ripristino che rifiutava i
  backup (migrazioni di heimdall sconosciute); riaggancio durante un audio registrato `completed`.
- **Prove:** suite della workspace 5480 test verdi (2 saltati); f4a, f5a, f5b verdi (849 verifiche su
  debian-12, 851 su alpine-3.22); giri completi verdi con tutte le sezioni, 16s compresa (7147 verifiche su debian-12 e 7148 su alpine-3.22).
- **Deviazioni dalla spec (§27 della spec):** URL nel registro sempre senza query e frammento; ordine
  reale dell'ammissione e controllo del `CONTEXT`; destinazione «attuatore» a testo libero nelle rotte
  in entrata fino al pezzo 3; `HANGUP_GRACE` di 1,5 s quando un audio finisce prima della durata nota.
- **Pezzo 3:** `dialplan.context` preso da `StasisStart` invece di `get_variable`; attuatori in
  `InboundFormOptions`; la sessione da rifare per ammettere più tipi di flusso.
- **Backlog della Fase 11:** riavvio di Asterisk registrato `caller_hangup` invece di `interrupted`;
  strumenti della prova ARI fuori dal repo; e2e di `basic` col base64; `merged_issues` con errori di
  dominio e righe dei segreti; test della TUI su `Vault: Scrittura` al salvataggio; tipo di conferma
  locale al posto di `Then::Quit`; chiamata durante l'avvio e orfani al riavvio in e2e; codice v1
  dedicato invece di `forbidden` per l'`auth` senza `Vault: Scrittura`.
- **Instabilità:** nessuna nuova.

## 2026-12-17 — Fase 5, pezzo 3: instradamento dinamico (Task 1-9)

- **Cosa:** collezione `dynamic_routes` (nome identificatore immutabile, ripiego obbligatorio, tempi
  e passi come gli attuatori), `DestinationKind::DynamicRoute` scelto ovunque si sceglie una
  destinazione (14 punti, follow-me escluso); ADR-0007 con un paragrafo nuovo: l'exten `err` del
  context `tenant-{slug}-dyn_{nome}` è il ripiego, e ogni uscita anomala (server giù o fermo,
  tempo scaduto, rifiuto, ramo senza «Vai a», instradamento spento) ci arriva senza codice nuovo
  nel server; `check_call_graph` al posto di `reject_cycle` in ogni scrittore di un nodo (giri
  vietati, al massimo 3 instradamenti su un cammino automatico, 409 `chain_too_long`);
  cancellazione di un instradamento usato rifiutata con `users`; `StasisStart` con `context` e
  `state` (la sessione non li legge più con `get_variable`); una sola sessione Stasis per i due
  tipi di flusso, limitatore per tipo (20 attuatori, 50 instradamenti per tenant, 200 in comune);
  registro con `fallback` e destinazione finale; modulo `DynamicRoutes` (seed 17, 27 moduli, 23
  concedibili); 7 rotte v1; pagina «Instradamenti dinamici» nel pannello e schermata nella TUI con
  l'editor dei passi comune, l'avviso di sola lettura e i rami aperti; rotte in entrata con le
  scelte comuni (attuatori e instradamenti veri, non più a testo libero); prova f5c (cattivo
  pagatore con un CRM di prova, 178 verifiche).
- **Decisioni del controllore (Ruling):** ramo senza «Vai a» = avviso, non errore (al ripiego a
  chiamata in corso, come dice la scomposizione); nessun campo `fallback` in `Mode`; il ripiego
  si registra solo se il canale arriva davvero a `err`; il numero di un ripiego `external` è
  nascosto nell'elenco senza `PersonalData`; un riaggancio del chiamante manda ancora `hangup`
  all'ARI (innocuo); il registro degli attuatori mostra la destinazione in italiano.
- **Difetti trovati dalle revisioni e corretti:** salvare un attuatore che allunga una catena
  diceva «servizio non disponibile» nel pannello e nella TUI; gli orfani riconciliati non erano
  registrati come ripiego; un errore di esposizione al trunk del ripiego finiva sul campo
  `steps`; l'avviso di sola lettura perdeva l'ultima riga nei terminali stretti.
- **Prove:** suite della workspace 5584 test verdi (2 saltati); f5c verde su debian-12 e
  alpine-3.22; giri completi verdi con tutte le sezioni, 16s compresa (7325 verifiche su debian-12 e 7326 su alpine-3.22).
- **Deviazioni:** soglie di tempo di f5c più larghe di 1 s (`SECONDS` intero e ritardo del relay
  SIPp); caso 11 a 6-8 s: con il server fermo il ripiego verso un interno attraversa anche la
  rete di sicurezza di `sys_dial` (3 s + 3 s, ADR-0005); P9 col comando del telefono in coda
  (il relay SIPp serve una richiesta alla volta).
- **Fuori dal pezzo, in `develop` (CI di GitHub di nuovo verde):** lettore di `security.log` con
  un solo file aperto per giro (evento contato due volte a una rotazione); chiusura completa
  verso Asterisk nel proxy WebRTC (un RST faceva perdere frame già inoltrati); tetto di 10 minuti
  per le sonde delle server function, di 150 per il job, test sui tempi ripetuti nella CI, test
  del rate limit senza ricarica.
- **Backlog della Fase 11:** campo dell'errore dal testo del messaggio e `merged_issues` che
  scarta errori non di validazione (attuatori e instradamenti); `open_ends` duplicato lato
  client; uscite del filtro segretaria e ripiego dei parcheggi fuori dal grafo delle catene;
  controllo del grafo non atomico fra scrittori diversi (IVR, code, ring group senza
  `with_admin_lock`); filtro `fallback` del registro in pannello e TUI; `leave_from_channel` col
  context dello `StasisStart` di trasferimento; elenco leggero per i selettori (N+1 di
  `last_outcome`); destinazioni `external` mascherate anche nel dettaglio e nei `goto`; PATCH
  senza cambi che riscrive `updated_at`; esecuzione di prova senza chiamata; codice v1 dedicato
  per `auth` senza `Vault: Scrittura`.

## 2026-12-18 — Fase 5, pezzo 4a: `muspell`, isolamento e JavaScript (Task 1-13)

- **Cosa:** passo `script` negli attuatori e negli instradamenti dinamici, con script JavaScript
  (QuickJS-NG via `rquickjs` =0.15.0, senza moduli std/os né import) salvati come entità del
  tenant (`scripts`, revisione e SHA-256 del codice, sintassi controllata al salvataggio da
  `muspell check`). Un processo `muspell` per passo, statico (musl) nel tarball, protocollo a
  cornici JSON con lunghezza su stdin/stdout. Isolamento (ADR-0008): `no_new_privs`, rlimit
  (256 MiB di spazio, CPU, file 0), Landlock senza regole (nessun file), seccomp a elenco con
  uccisione del processo (niente socket, open, fork, exec, segnali ad altri, `PROT_EXEC`, stat
  per percorso), heap QuickJS di 64 MiB e interruzione a scadenza. La rete passa dal server:
  elenco esatto di schema, host e porta, guardia SSRF dei webhook, credenziali del portafoglio
  per riferimento verso i soli host elencati, risposte mascherate prima che lo script le veda.
  Sonda all'avvio in background (ritenti a 1, 5 e 30 minuti, poi ogni 6 ore): senza sonda
  riuscita nessuno script parte. Limitatore 32 processi di piattaforma e 8 per tenant; controllo
  19 «Isolamento degli script»; modulo `Scripts` (seed 18, 28 moduli, 24 concedibili); 7 rotte
  v1; pagina «Script» nel pannello e schermata nella TUI con campo multilinea; prova f5d (22 casi,
  226 verifiche).
- **Decisioni dell'utente (2026-12-18, spec §31):** senza Landlock o seccomp gli script non girano
  e nessuna opzione li forza; nessun permesso fa mai leggere a uno script il valore di un segreto;
  l'amministratore della piattaforma vede il codice quando approva un `ExecGrant` (4b);
  l'approvazione di un `ExecGrant` non dipende dall'impronta del file del programma (4b).
- **Decisioni del controllore (Ruling):** `newfstatat` e `statx` tolti dall'elenco di seccomp (più
  stretto della spec: un percorso assoluto ignora il descrittore e Landlock non media stat, quindi
  trapelerebbero i metadati di qualunque file); `tkill` e `tgkill` solo verso sé; `muspell` con lo
  stesso proprietario di `yggdrasil` come dice la spec (l'utente di servizio può già sostituire il
  server; binari di sola lettura nel backlog); errore di sintassi come «riga R, colonna C: errore
  di sintassi.» senza il testo del motore; cambiare schema, host o porta di un host citato da una
  credenziale richiede `Vault: Scrittura`; tetto di 1 MiB al testo dei passi `script` nel registro
  per corsa; risposte compresse rifiutate (`network`), `Accept-Encoding` e `TE` riservate.
- **Difetti trovati dalle revisioni e corretti:** test della memoria che non provava i 64 MiB
  (passava anche senza limite); una sonda fallita dal controllo di sicurezza spegneva gli script
  per 6 ore; risposta arrivata all'ultimo momento persa; prima sonda che bloccava l'avvio fino a
  5 s; maschera dell'eco aggirabile in quattro modi, chiusi uno dopo l'altro (forme JSON-escaped
  e `\uXXXX` di caratteri ASCII come il `+` di ASP.NET, gzip, segreti annidati coperti a metà,
  base64 delle credenziali `basic` escapato); cambio da https a http di un host di una credenziale
  senza `Vault: Scrittura`; idratazione dell'avviso dell'isolamento nel pannello.
- **Prove:** suite della workspace 5774 test verdi (2 saltati); giri completi verdi con tutte le
  sezioni (7553 verifiche su debian-12, 7554 su alpine-3.22); f5d rifatto sulla versione finale
  della maschera: 640 verifiche verdi su debian-12 e 642 su alpine-3.22.
- **Deviazioni:** in f5d interni 692/693 al posto di 696/697, statico controllato con `PT_INTERP`,
  soglie +1 s come in f5c, limite inferiore di 2,5 s nel caso 13 e attesa del limitatore misurata
  sul passo più lungo nel caso 18; la cornice `init` della sonda pesa 293 byte.
- **Fuori dal pezzo, in `develop`:** barre di scorrimento nel colore del tema (anche nel menu
  laterale, che nel tema scuro mostrava la barra di sistema chiara).
- **Backlog della Fase 11:** trasformazioni arbitrarie del segreto nell'eco (invertito, hash,
  base64 del solo valore, entità HTML) non coperte; stato della sonda con ultima riuscita e ultimo
  errore e sonda ripetibile dal pannello; posti del limitatore separati per `check` e corse,
  equità fra tenant; `test.sh` col `muspell` musl rilasciato; vincoli sul percorso `[scripts]
  muspell`; binari di sola lettura per l'utente di servizio; testo di QuickJS ripulito per i soli
  errori di sintassi; 413 nell'OpenAPI delle rotte `V1Json`; campo multilinea della TUI per
  colonne (CJK); host IDN in Unicode; porta scelta una volta a inizio sessione.

## 2026-12-19 — Fase 5, pezzo 4b: `ExecGrant`, programmi approvati dalla piattaforma

- **Cosa:** uno script lancia un programma con `exec.run(nome, args, { stdin })` solo se
  l'amministratore della piattaforma ha approvato la richiesta per **quel** codice e **quella**
  richiesta (percorso, regole degli argomenti, `read_paths`). Il programma gira nel lanciatore
  separato `muspell exec`: `O_PATH` con controllo di `dev` e `ino`, rlimit, Landlock di sola
  esecuzione e lettura, seccomp a lista negata con `EPERM`, niente rete né file scrivibili,
  `execveat`. Raccolta `script_exec_approvals` nel database di controllo (`SANDBOX_MIGRATIONS` 1) con
  ciclo degli stati (in attesa, approvata, rifiutata, revocata, sostituita, ritirata);
  `yggdrasil-heimdall` con `exec_rules` (validazione, ancoraggio delle regex, `request_sha256`) ed
  `exec_approvals`; controlli sul file del programma nel server (`realpath`, antenati e collegamenti di
  root, ELF con `PT_INTERP`, `#!`, impronte); 5 rotte v1 della piattaforma, pagina «Approvazioni degli
  script» (schede, badge dei pendenti) e schermata della TUI con il campo «Programmi» a blocchi, `Card`
  «Programmi» nell'editor degli script; controllo 19 esteso; addendum «Pezzo 4b» dell'ADR-0008; prova
  f5d casi 23-34.
- **Decisioni (spec §16 e §31, la §16.6 prevale sulla §29):** l'amministratore vede il codice quando
  approva; l'approvazione non dipende dall'impronta del file del programma; senza approvazione `exec`
  risponde `not_granted`.
- **Decisioni del controllore (Ruling):** profilo seccomp `exec` a lista negata più stretto della
  spec (`pidfd_*`, x32 con `EPERM` a mano, `setpriority` e `ioprio_set` solo sul proprio processo,
  `socketpair` solo `AF_UNIX` a flusso, `CLONE_PARENT` negato); convenzione per gli script `#!`
  (`exec` = interprete ELF, `script` = programma richiesto, `argv0` come scritto); ogni collegamento
  risolto (percorso, `PT_INTERP`, `#!`) deve essere di root e gli antenati non scrivibili da altri;
  `read_path` rosso saltato in esecuzione (con debug) e non `exec_missing`; lettura
  dell'approvazione fallita: `not_granted` con avviso (fallisce chiuso); il server decide dalle
  cornici e non dal codice d'uscita; il gruppo del processo muore prima della raccolta del capo; 400
  per query errate e 422 per i corpi nella v1; caratteri di controllo nel `reason` rifiutati; su
  alpine `/bin/ls` è busybox, lo stesso file dell'interprete approvato, quindi l'exec vietato si prova
  con `/sbin/apk`; `data_dir` di Asterisk configurabile fuori da `/var/lib/yggdrasil` non vietato,
  al backlog.
- **Difetti trovati dalle revisioni e corretti:** parentesi sbilanciate che rompevano l'ancoraggio
  `(x)|(y)`; `socketpair` `DGRAM` che raggiungeva `/dev/log`; regole Landlock non legate al `PathRef`;
  collegamenti nel percorso non controllati come di root; figlio in background sopravvissuto alla
  raccolta del capo; `approve` su record già sostituito che dava `not_pending`; errore exec mostrato
  col testo di host e credenziali; `reason` con a capo che bloccava il modulo. Revisione finale (1
  Critical, 2 Important, 9 Minor), ondata di correzioni in tre giri:
  - **C1** (`640f23c6`): il profilo `exec` non negava le chiamate che cambiano i metadati dei file
    (`chmod`, `chown`, xattr, `utime`, `truncate`, `ftruncate`, più `ioctl` `FS_IOC_SETFLAGS`,
    `FS_IOC_FSSETXATTR`, verity e cifratura): con Landlock ABI < 3 il kernel controlla il proprietario
    e non il modo d'apertura, quindi bastava un descrittore in sola lettura (`chmod` di `master.key`,
    setuid sul binario del server). Negate con `EPERM`, anche `setxattrat` e `removexattrat` con i
    numeri del kernel.
  - **I1** (`e230b5f6`): `fcntl` `F_SETOWN`, `F_SETOWN_EX` e `F_SETSIG` e `ioctl` `FIOSETOWN` e
    `SIOCSPGRP` mandavano segnali al server aggirando le regole di `kill`; negati.
  - **I2** (`3d278049`): `/srv/yggdrasil-import` mancava dalle cartelle vietate ai `read_paths`
    (importazioni di tutti i tenant); aggiunta, con giro su `packaging/` per le altre cartelle dei dati.
  - Secondo giro (`a2dfa429`): `open` e `openat` con `O_RDONLY|O_TRUNC` troncavano il file senza
    Landlock ABI 3; negati solo in sola lettura (le shell aprono `2>/dev/null` con
    `O_WRONLY|O_CREAT|O_TRUNC`, e il solo file scrivibile è `/dev/null`); `openat2` risponde `ENOSYS`
    così la libc ripiega su `openat`; `EXT4_IOC_SETVERSION` negato.
  - Terzo giro (`418b8cb8`): `O_TRUNC` con modo d'accesso 3 troncava davvero (9 byte a 0); ora
    `ReadOnlyTrunc` ha due `MaskedEq`, per i modi 0 e 3, e dà `EPERM`.
- **Prove:** suite `--all` 5952 test verdi (2 saltati); giri completi con tutte le sezioni: debian-12
  7628 verifiche OK, 0 FALLITO; alpine-3.22 7629 verifiche OK, 0 FALLITO al secondo giro (il primo si era fermato su un controllo di telefonia instabile, il PAI dell'INVITE del trunk con registrazione, codice non toccato dal pezzo). Prova f5d: casi 23-34 verdi (715 verifiche su
  debian-12 e 717 su alpine-3.22 prima dell'ondata di correzioni), con `f5d-exec-pulizia` in
  `install-test.sh` per cancellare le approvazioni del caso 34.
- **Backlog della Fase 11:**
  - `data_dir` di Asterisk configurabile fuori da `/var/lib/yggdrasil` non vietato: vietare a runtime
    le cartelle della configurazione effettiva nei controlli di `scripts/program.rs`;
  - voci `exec` del registro non esposte da `ScriptRunRow` nella v1;
  - un cgroup per ogni `exec` (`pids.max`, `cgroup.kill`): copre la fork bomb sull'uid del server e i
    nipoti orfani alla morte violenta del server (m3);
  - altre chiamate da valutare nel profilo `exec`: `F_SETLEASE` e `flock`, `inotify_add_watch`,
    `mq_open` e IPC SysV, `syslog`, API di montaggio nuova;
  - m1 rifiutare i `read_paths` che coprono la cartella del programma o dello script `#!` (TOCTOU
    residuo); m2 `Execute` sul caricatore equivale a eseguire qualunque ELF leggibile, da scrivere
    nell'ADR insieme alle applet di busybox; m4 ADR da completare (x32, `socketpair`, `CLONE_PARENT`,
    `setpriority`, `/dev/urandom`, convenzione `#!`); m5 `sync_requests` dopo il ripristino di un solo
    tenant e avviso sulle approvazioni tornate dal backup completo; m6 scheda «Rifiutate» limitata a 200
    con ordine per `_id` (paginare per `decided_at` decrescente); m7 testo `CODE_STALE` da rendere
    neutro e istantanea del codice approvato nel record; m8 messaggi della nota obbligatoria da
    allineare fra v1, pannello e TUI; m9 id dello script nel soggetto dell'audit;
  - `code_sha256` da ricalcolare a inizio passo; N+1 sul database di controllo nell'elenco degli
    script (una query con `$in`); quarto `exec` di un passo senza voce nel registro;
  - prova su un kernel con Landlock < 6 (VM Debian 12 col kernel di serie): i container condividono il
    kernel dell'host e non vedono I1 né la parte `truncate` di C1;
  - minori parcheggiati nel registro dei task 1, 3, 4, 5, 6 e 7 (`.superpowers/sdd/2026-12-18-phase5-exec-grant/progress.md`).

## 2026-12-19 — Fase 5, pezzo 5: Python con RustPython in `muspell`

- **Cosa:** uno script può essere scritto in Python 3.14 (RustPython 0.6.0) oltre che in JavaScript.
  Lo stesso binario `muspell` ospita un interprete per processo, costruito **dopo Landlock e prima
  di seccomp**; il codice dello script gira solo dopo il filtro, che resta identico a quello di
  JavaScript. Libreria standard congelata in `muspell/pylib/` (elenco chiuso di 14 moduli: `json`,
  `re`, `datetime`, `time`, `math`, `base64`, `binascii`, `hashlib`, `string`, `struct`,
  `collections`, `functools`, `itertools`, `operator`), moduli nativi registrati per nome e importati
  prima del filtro; `Api` comune estratta da `lib_api.rs`; API dello script uguale a quella di
  JavaScript (`vars`, `log`, `http`, `exec`, `outputs`, `destinations`) con eccezioni `HttpError` ed
  `ExecError`; allocatore con tetto (`alloc.rs`). Campo `language` (`javascript` | `python`)
  scelto in creazione e **immutabile** (l'approvazione `exec` resta legata ai byte del codice),
  controllo della sintassi per linguaggio, passo `script` e registro con il linguaggio; pannello
  (`Select` solo in creazione, `Badge`, riquadro dei limiti, dialogo del cambio di modello), TUI
  (colonna e campo «Linguaggio»), v1 (`ApprovalDetailBody.language`, `python_modules` e
  `python_version` nei limiti), audit `script.create` col soggetto «<nome> (<linguaggio>)»; build
  musl con la `libm.a` vuota, budget di 36 MiB per `muspell`, licenze nel tarball; addendum «Pezzo 5»
  dell'ADR-0008; prova f5e (17 casi della §26.2).
- **Decisioni dell'utente (§29 della spec), tutte con l'opzione raccomandata:** (1) superficie del
  codice non fidato più grande accettata come per JavaScript (+31,8 MB al binario, +12,6 % al
  tarball; un difetto dell'interprete darebbe codice nativo nel processo, chiuso da Landlock e
  seccomp); (2) interprete costruito dopo Landlock e prima di seccomp (`getcwd`, `stat`, `open` di
  `getpath` e di `time`); (3) l'elenco degli `import` è una comodità e non una barriera (per
  introspezione si raggiungono solo moduli già nel binario). **LGPL-3.0 di `malachite`**
  (`malachite-*` 0.12.0, collegato staticamente e obbligatorio in RustPython 0.6.0): decisione
  «**avvisi + sorgente pubblico**» (2026-12-19). Il tarball porta `licenses/LGPL-3.0`,
  `licenses/GPL-3.0` e `licenses/THIRD-PARTY.md` (malachite con versioni, `mt19937` con l'avviso BSD,
  paragrafo sul ricollegamento: il sorgente MIT completo con `Cargo.lock` è su GitHub).
- **Decisioni del controllore (Ruling):**
  - build musl: `pymath` collega `-lm` e prendeva la libm di glibc; la release usa una cartella con
    la sola `libm.a` vuota e `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="-L native=…"`;
  - `Cargo.lock` allineato a quello pubblicato di RustPython 0.6.0 (una risoluzione fresca non
    compila); `py_freeze!` con `dir = "../pylib"`;
  - `TZ=UTC0` prima dell'interprete (glibc rilegge `/etc/localtime` a ogni `mktime`): l'ora resta
    UTC; tolti anche `time.clock_getres`, `clock_settime`, `clock_settime_ns`; `strptime` dà
    `ImportError` (`_strptime` non congelato);
  - memoria: tetto = byte vivi a `set_cap` più `heap_mb`, interprete compreso (~8,3 MiB, restano
    ~55,7 MiB allo script); SIGABRT con «memory allocation of » su **qualunque riga** dei primi 16
    KiB di stderr → `memory` (P10), solo per Python;
  - elenco reale dei moduli nativi fissato dal test (`_imp`, `_interpreters`, `_interpchannels`,
    `_interpqueues`, `_types`, `_sysconfigdata_*`, `_testinternalcapi`); `_testinternalcapi` è
    raggiungibile per introspezione e rientra nel rischio accettato al punto 1;
  - `Op::ScriptCheck.language` con `serde(default)`; nella TUI il cambio di linguaggio in creazione
    non ha dialogo (sostituisce il modello solo se il codice è ancora il modello); dialogo del
    pannello senza «Annulla» (chiudere = tieni il codice);
  - soggetto dell'audit di `script.create` «<nome> (<linguaggio>)» anche per JavaScript (f5d
    aggiornata); `install.sh` rifiuta un tarball senza `licenses/`.
- **Revisione finale (0 Critical, 3 Important, 11 Minor) e correzioni:**
  - **I1** (`95c1212d`): `malachite` (LGPL-3.0) e `mt19937` collegati nel binario senza testo né
    avviso; aggiunti `LGPL-3.0`, `GPL-3.0` e `THIRD-PARTY.md` al tarball e a `install.sh`, spec §25
    e ADR corretti (la spec diceva «RustPython è MIT» senza vedere il grafo);
  - **I2** (`2f8ea2fb`): lo stderr di Python può contenere testo scelto dallo script (`__del__`,
    avvisi con le variabili della chiamata) e finiva nel log a `debug`; ora per JavaScript e Python
    il log ha solo l'esito e `stderr_bytes`, con prova in `scripts_logs.rs` (cattura a `trace`);
  - **I3** (`608fd47b`): la libreria sotto il filtro non era mai provata col `muspell` musl
    installato (musl differisce proprio sul tempo); aggiunto in f5e lo script di
    `python_stdlib_survives_the_filter`, con `f5e_no_sigsys`, su debian-12 e alpine-3.22.
  Altri difetti trovati dalle revisioni dei task: `ApprovalDetailBody` della v1 senza `language`
  (Task 8), `NaN`, `timeout` infinito, intestazioni non stringa e mutabili nella libreria `http`
  (Task 5), `libm` di glibc nel collegamento musl (Task 4).
- **Misure:** `muspell` release 33 734 776 B = **32,17 MiB** sotto il budget di 36 MiB (era 2,0
  MiB); tarball 100 462 705 B; avvio fino a `ready` al 95° percentile **28,5-28,9 ms** sul binario
  musl della release (driver proprio, 100 corse, budget 40 ms); prima cornice `http` 35,2 ms in
  sviluppo. Prove: f5e **608 verifiche OK su debian-12 e 611 su alpine-3.22**, 0 FALLITO; suite
  `--all` 6034 passati, 2 saltati; giri completi con tutte le sezioni: debian-12 7823 OK (al terzo giro: i primi due si erano fermati su controlli di telefonia instabili, il numero del chiamante dal trunk e la coda rimessa da AstDB), alpine-3.22 7824 OK.
- **Backlog della Fase 11:**
  - un `__del__` che lancia un'eccezione fa andare in panico `muspell` (`rustpython-vm` 0.6.0,
    `vm/mod.rs:1656`): il passo finisce in `script`/crash, sempre isolato;
  - `_testinternalcapi` e gli altri moduli nativi da ricontrollare a ogni aggiornamento di
    RustPython (se a monte arriva un modo per escludere `builtin_module_defs`, toglierli);
  - impronta dell'approvazione `exec` su linguaggio + codice (minor 9); stderr di `muspell` letto in
    parallelo alla conversazione (oltre 64 KiB lo script si blocca fino a `timeout`, minor 10);
  - test che lega `ALLOWED_MODULES`, `PYTHON_MODULES`, i testi della UI e `PYTHON_VERSION` a
    `sys.version` (`python_allowed_modules_match_heimdall`, P9, minor 5);
  - controllo in `container-build-release.sh` che la `libm.a` copiata sia vuota (`ar t`);
  - avvisi di terze parti completi per tutti i crate (MIT, Apache, BSD, MPL) con uno strumento tipo
    `cargo-about` e un controllo in build;
  - minori della revisione finale: `f5e_no_sigsys` solo al caso 8 (1), `fileio` solo fra le
    sottoclassi dirette di `object` e `dettagli` non controllato (2), commento di testa f5e con
    `/etc/hosts` (3), prova che `licenses/PSF-LICENSE` installata sia uguale a quella del tarball
    (4), `python_modules`/`python_version` senza `serde(default)` in `ScriptLimitsView` (8),
    ripristino o downgrade verso un binario senza Python che non legge gli script `python` (11);
  - controllo visivo del dialogo del cambio di linguaggio con `run-demo.sh`; le voci della §31 della
    spec (moduli in più, analisi statica degli `import`, interruzione cooperativa, `time.sleep`
    mediato, riduzione dei nativi, `strip`, prova dal pannello);
  - **pagina «Crediti» nel sito docsify**, con i ringraziamenti e le licenze di ogni progetto su cui
    si regge Yggdrasil (richiesta dell'utente; il README ha già la sezione «Ringraziamenti e crediti»);
  - minori parcheggiati nel registro (`.superpowers/sdd/2026-12-19-phase5-python/progress.md`).

## 2026-12-20 — Fase 5, pezzo 6: database negli script

- **Cosa:** uno script (JavaScript o Python) legge e scrive su PostgreSQL, MySQL/MariaDB, SQL
  Server e MongoDB con `db.query`, `execute`, `batch` (SQL) e `find`, `count`, `insert`, `update`,
  `delete` (MongoDB). I driver girano **nel server**; il processo dello script resta senza rete e
  manda un messaggio `db` (protocollo di `muspell` alla **versione 2**, `init.db_grants`,
  `max_db` 20). Il permesso è `DatabaseGrant { name, secret_id, hosts }` (al più 4 per script), legato
  a un segreto `database` del portafoglio (stringa di connessione); i problemi del dettaglio sono
  `db_secret_missing`, `db_secret_invalid`, `db_host_not_granted`. Lista della piattaforma
  `script_db_networks` per ammettere reti interne, loopback e link-local (solo con porte esplicite e
  tenant); audit `script_db.networks.set`; ogni scrittura nell'audit **prima** di eseguirla;
  registro con `script.db`; pannello (schede «Database» dello script e «Database degli script» in
  Sicurezza), TUI, v1; prova end-to-end f5f; job `db` nella CI con il pool `db-pool.sh`; addendum
  «Pezzo 6» dell'ADR-0008.
- **Driver (versioni fissate, senza le feature predefinite):** `tokio-postgres` 0.7.19
  (`postgres-types` 0.2.15), `mysql_async` 0.37.1 (`mysql_common` 0.37.3), `tiberius` 0.13.0 (`tds73`,
  `rustls`), `mongodb` 3.9.1 con `socks5-proxy` (`fast-socks5` 0.10.0). Un solo `rustls` (0.23.45) e
  un solo `tokio-rustls` (0.26.5); niente native-tls, OpenSSL né zlib C; 20 crate nuovi nel grafo
  Linux, tutti MIT, Apache-2.0 o BSL-1.0 in alternativa. `THIRD-PARTY.md` invariato (nessuna licenza
  nuova che chieda testi o avvisi).
- **Decisioni dell'utente (2026-12-19):** lettura e scrittura con audit; basta il tenant (nessun
  permesso della piattaforma per ogni database); reti private e locali chiuse salvo la lista della
  piattaforma.
- **Misure:** tarball 102 522 998 B contro un budget di **107 207 991 B** (misura della sonda del
  Task 1, 102 102 848 B, più 5 %; i 110 000 000 provvisori della spec sono sostituiti); `yggdrasil`
  ridotto +3,47 MB (+1,59 %) alla sonda; `muspell` invariato. Prove: suite `--all` **6233 passati, 2
  saltati** (i 2 storici, non dei database né di `muspell`) prima dell'ondata di correzioni; f5f
  **569 OK su debian-12, 571 su alpine-3.22**; f5e+f5f 763 OK; 0 FALLITO.
  Giro completo e2e (dopo l'ondata di correzioni, tarball 102 712 986 B): debian-12 5861 OK e
  alpine-3.22 5863 OK con un solo FALLITO ciascuno, la f4j che cercava `mongodb://` nelle risposte
  (ora nominato dall'OpenAPI): il controllo cerca un URI con le credenziali; f4j rifatta 582 OK su
  debian-12, 584 su alpine-3.22, 0 FALLITO. I crate toccati dall'ondata sono stati riprovati con
  filtro.
- **Ruling P1-P12 del piano:**
  - P1 pool persistente `db-pool.sh` (non testcontainers) e `testkit::db`; P2 prova delle forme
    come test permanente `script_db_forms.rs` sui driver nudi;
  - P3 `DbReplyError.index` per `batch`; P4 moduli `scripts/db/{mod,uri,connect,bridge,own_mongo,pg,
    mysql,mssql,mongo,value,audit}.rs`; P5 `db_networks` e `own_mongo` in `ScriptsShared`, `own_mongo`
    ricalcolato ogni 5 minuti;
  - P6 una sola maschera per corsa (`Mediator::add_masked`); P7 risultato immutabile (`_DbResult`
    in Python, `Object.freeze` profondo in JavaScript); P8 `ScriptOrigin` nell'audit;
  - P9 adattatore TLS di PostgreSQL in `pg.rs` con le radici del sistema (come i webhook);
    `tiberius` non accetta un `ClientConfig`; P10 CA di prova della f5f nell'archivio di sistema del
    centralino (vale per PostgreSQL e SQL Server); P11 immagini della f5f uguali a quelle del pool;
    P12 scheda «Database degli script» in Sicurezza dopo «Reti dei webhook».
- **Ruling principali del controllore:**
  - **`query` in sola lettura su ogni motore SQL:** solo parole iniziali di lettura, transazione
    `READ ONLY`, sempre `ROLLBACK` (Task 8 I1; PostgreSQL corretto dalla revisione finale: aveva
    `COMMIT` e nessuna lista di parole, I1);
  - **lexer fedeli a ciascun server**, nel dubbio rifiutare: `--` di PostgreSQL chiuso a `\n` o `\r`,
    quelli di MySQL solo a `\n`, `/*!` e `/*M!` rifiutati, commenti annidati di PostgreSQL e T-SQL,
    parole attaccate a un numero; le query preparate hanno un solo enunciato;
  - **MongoDB senza scoperta:** un client diretto per ogni host elencato, primario cercato fra gli
    elencati, nessun membro non elencato mai contattato (Task 10 C1/I1); il ponte SOCKS5 ricalcola
    permesso, ammissione e piano TLS a ogni `CONNECT`;
  - **SQL Server, TLS:** `VerifyCa` e `trust_server_certificate` danno verifica completa (catena e
    nome); un autofirmato in LAN solo con `encrypt=false` verso indirizzi interni;
  - **`money` di SQL Server** esatto fino a ±2⁵⁰/10⁴, oltre `unsupported_type`;
  - **indizio del portafoglio** (`value_hint`) dei segreti `database`: solo schema canonico, utente
    se presente e primo host, mai gli ultimi caratteri della stringa (I2);
  - **filtri del log** per `tokio_postgres`, `mysql_async`, `mongodb`, `tiberius`, `fast_socks5` (I3);
  - **una sola risoluzione:** nessun driver riceve un nome; `mysql_async` con IP letterale,
    nome TLS imposto e `prefer_socket(false)`; `own_mongo` mai risolto chiude per difetto, anche
    sulla prima risoluzione parziale (M4);
  - utente del database sempre dalla stringa; chiusura della connessione al drop di abort;
    verbi di controllo delle transazioni rifiutati in `execute` e `batch`; ammissione per
    famiglia di indirizzi del MongoDB del centralino; test dei database nella CI, SQL Server compreso.
- **Scostamenti dalla spec:**
  - `query` di PostgreSQL e MySQL chiude con `ROLLBACK` e ammette solo parole di lettura (la spec
    diceva `COMMIT`; §18.1 e Ruling 15 corretti);
  - MongoDB senza scoperta (la spec ammetteva i membri annunciati);
  - SQL Server: verifica sempre completa (la spec ammetteva la sola catena); `money` limitato;
  - `value_hint` dei segreti `database` nuovo (spec §12.4); §14.1 con la regola dell'indirizzo
    dell'host sulla porta del MongoDB del centralino (R2);
  - soglia del tarball 107 207 991 B al posto di 110 000 000; `max_allowed_packet` di MySQL a 4 MiB
    per pacchetto (non per operazione).
- **Revisione finale (0 Critical, 4 Important, 7 Minor) e correzioni** (ondata `b8f011c4`..`e73e8374`):
  I1 PostgreSQL `query` (parole di lettura e `ROLLBACK`), I2 `value_hint`, I3 log di `tokio_postgres`,
  I4 `<label>` nativo attorno a `Checkbox` (`CheckRow` comune e componente `HostChecks`), M1 prova dal
  router dei problemi `db_*`, M2 spec, M3 `unwrap` di MySQL, M4 prima risoluzione parziale, M7 caso 8
  della f5f.
- **Backlog della Fase 11 (§33 della spec e minori rimandati):**
  - **rischio residuo di MongoDB con TLS (2 GiB):** il driver riserva il buffer di un messaggio dalla
    lunghezza dell'header, fino a `maxMessageSizeBytes` del server; in chiaro il ponte taglia, con TLS
    non vede gli header. La riserva è virtuale e mai toccata (RSS invariato su glibc e musl); il
    processo fa abort solo se il kernel rifiuta lo spazio virtuale (overcommit 2, RAM+swap sotto
    2 GiB, `RLIMIT_AS` basso: con `ulimit -v` 1 GiB si ha abort 134). Rimedio: patch al driver
    (`min(maxMessageSizeBytes, conto)` in `Message::read_from`, da proporre a monte) o avviso di
    avvio con `vm.overcommit_memory=2`. **Da riferire all'utente alla pausa**;
  - **nessuna guida dell'operatore esiste**: per il sito docsify scrivere TLS di SQL Server
    (`VerifyCa`/`trust_server_certificate` = verifica completa; autofirmato in LAN solo con
    `encrypt=false` verso interni), `money` ±2⁵⁰/10⁴, rischio del TLS di MongoDB, «elenca tutti i
    membri nell'URI» (anche per il MongoDB del centralino), limiti noti di `query` (`SET GLOBAL` da
    funzione, `INTO OUTFILE`, `dblink`, effetti fuori transazione di SQL Server), `secondary` che
    legge dal primario se elencato, `money` di PostgreSQL con `lc_monetary` a 0 o 3 decimali;
  - driver in un processo isolato (`muspell db`) e contatore di byte per MySQL; `mongodb+srv://`;
    `aggregate`, `replace`, `findOneAndUpdate`; parametri binari e tipi di PostgreSQL in forma
    propria; riepilogo non segreto dei segreti `database`; riuso di connessioni fra corse (Tool
    Script della Fase 6); certificati client e CA private per tenant; autenticazione integrata di
    SQL Server; controllo di `check-security` sugli indirizzi locali ammessi; statistiche per
    tenant; ripristino o ritorno a un binario senza `databases` (campo perso alla prima scrittura);
  - minori rimandati della revisione finale: M5 (membri dell'`hello` del centralino in `own_mongo`),
    M6 (`needs_vault_write` con `same_host`), R1 (messaggio senza «indirizzo di questo host»), R3
    (socket con porta TCP diversa da 27017), R4 (rotte locali IPv6 larghe), T11 M2-M5 e controllo
    visivo di `HostChecks` nella demo, T12 M3 e test a 80 colonne del modulo, T14 M2-M5 (negativo sul
    giornale vuoto, password di prova in stderr, `curl --data`, `update-ca-trust`), T9 M1 (finto
    server TDS per il reindirizzamento) e N4 (falsi positivi di `query`), T10 N2/N4/N5/N6 (sondaggio
    vecchio dopo step-down, host muto senza tetto per `hello`, segreti con escape JSON, semaforo sul
    DNS), T7 n1/n2, THIRD-PARTY.md e un bundle completo degli avvisi MIT/Apache (`cargo-about`);
  - minori parcheggiati nel registro (`.superpowers/sdd/2026-12-19-phase5-db/progress.md`).
