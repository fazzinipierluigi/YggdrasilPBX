# STATE

Aggiornato: 2026-12-08 (Fase 3, pezzo 7 — contatti personali e legame utente-interno — Task 1-9
sul branch `feat/phase3-personal-contacts`, prova 16u verde su debian-12 (4051 verifiche) e
alpine-3.22 (4053 verifiche), suite della workspace 3393 test verdi; prossimo: revisione finale e
merge; Fase 3, pezzo 6 — rubrica condivisa e nome del chiamante — Task 1-8 sul branch
`feat/phase3-contacts`, prova 16t verde su debian-12 (280 verifiche della 16t), alpine-3.22 rinviata
alla fine della Fase 3; prossimo: revisione finale e merge; Fase 3, pezzo 5 — TFTP integrato e guida DHCP, Plug-and-Play rinviato
alla Fase 11 — Task 1-7 sul branch `feat/phase3-tftp-pnp`, prova 16s verde su debian-12 (212
verifiche della 16s), alpine-3.22 rinviata alla fine della Fase 3; prossimo: revisione finale e
merge; Fase 3, pezzo 4 — SIP su TLS e SRTP — Task 1-10 completati sul branch
`feat/phase3-sip-tls`, prova 16r verde su debian-12; prossimo: revisione finale e merge; Fase 3, pezzo 3 — file personalizzati e firmware — Task 1-11 completati
sul branch `feat/phase3-templates-firmware`, revisione finale e ondata di correzioni fatte,
prova end-to-end 16q verde su debian-12; prossimo: merge in `develop`; i pezzi 1 e
2 sono uniti in `develop` dal 2026-12-05, la Fase 2 è chiusa dal 2026-12-04)

## Fase corrente
Fase 3 — Provisioning e rubriche, in pezzi (scomposizione in
`docs/superpowers/specs/2026-12-04-phase3-decomposition.md`). Pezzo 1 (telefoni e provisioning
HTTPS: inventario per tenant, generatori Yealink e Snom, rotta pubblica `/_prov/` solo in HTTPS,
token con rotazione, telefoni sconosciuti, servizio `provisioning`, regola `prov_scan`, limite
di frequenza, controllo 14 di `check-security`; REST, web e TUI; spec
`docs/superpowers/specs/2026-12-04-phase3-provisioning-design.md`) completato e unito in
`develop` il 2026-12-05 (dettaglio nel JOURNAL del 2026-12-04, «Fase 3, pezzo 1»).
Pezzo 2 (catalogo dei modelli e tasti programmabili: 47 modelli di Yealink, Snom, Grandstream,
Fanvil, Poly e Gigaset, basi DECT, linee in più, tasti con modelli dei tasti per tenant, BLF
con hint e `subscribe_context`, fuso, lingua, ora e suoneria con override per telefono; REST,
web e TUI; spec `docs/superpowers/specs/2026-12-05-phase3-catalog-keys-design.md`) completato
e unito in `develop` il 2026-12-05 (dettaglio nel JOURNAL del 2026-12-05, «Fase 3, pezzo 2»).
Pezzo 3 (file personalizzati per modello con template `minijinja` in un processo figlio
limitato, libreria dei firmware della piattaforma con predefinito per modello e scelta del
tenant, stato del firmware dallo User-Agent, controllo 15 di `check-security`; REST, web e TUI;
spec `docs/superpowers/specs/2026-12-05-phase3-templates-firmware-design.md`) completato sul
branch `feat/phase3-templates-firmware`: sezione 16q verde su debian-12 (2935 verifiche dopo
l'ondata finale della revisione) e alpine-3.22 (2914 verifiche, prima dell'ondata); merge in `develop` non ancora eseguito (dettaglio nel JOURNAL
del 2026-12-05, «Fase 3, pezzo 3»). Limiti: nessun telefono fisico né firmware vero; le parti
**[ASSUNZIONE]** delle prove preliminari vanno confermate su hardware.
Pezzo 7 (contatti personali per ogni utente del pannello, anche senza moduli, con la pagina «I miei
contatti» e la REST `/{t}/me`; legame uno a uno utente-interno impostato dall'amministratore, web
e TUI; nome del chiamante dai contatti personali dell'utente dell'interno chiamato, poi dalla
rubrica condivisa, poi dal provider, con una sola `CURL()` per chiamata; pulizia dei dati degli
utenti rimossi; migrazione 19; spec `docs/superpowers/specs/2026-12-07-phase3-personal-contacts-design.md`)
completato sul branch `feat/phase3-personal-contacts`, merge non ancora eseguito (dettaglio nel
JOURNAL del 2026-12-08, «Fase 3, pezzo 7»). Giro completo della prova (sezione 16u) verde su
debian-12 con 4051 verifiche e su alpine-3.22 con 4053; suite della workspace 3393 test verdi.
Limiti: nome personale solo quando la destinazione della rotta è un interno; il nome segue la
chiamata; chi gestisce server, database e backup legge tutto; gestione utenti ancora in MongoDB.
Pezzo 6 (rubrica condivisa del tenant con CSV, REST, pannello e TUI, e nome del chiamante in entrata
dal listener su 127.0.0.1; spec `docs/superpowers/specs/2026-12-07-phase3-contacts-design.md`)
completato sul branch `feat/phase3-contacts`, merge non ancora eseguito (dettaglio nel JOURNAL del
2026-12-08, «Fase 3, pezzo 6»). Limiti: nessun telefono fisico; vCard, Google e Outlook nel backlog;
nome solo in entrata; verbosità di Asterisk da non alzare a 3 o più in produzione (mostra la chiave).
L'esportazione dalla TUI scrive in `/var/lib/yggdrasil/exports/<tenant>/` (Task 10 del piano).
Pezzo 5 (TFTP integrato in sola lettura e guida DHCP con le opzioni 66, 160 e 43; spec
`docs/superpowers/specs/2026-12-07-phase3-tftp-pnp-design.md`) completato sul branch
`feat/phase3-tftp-pnp`, merge non ancora eseguito (dettaglio nel JOURNAL del 2026-12-07, «Fase 3,
pezzo 5»). Il Plug-and-Play SIP (multicast) è nel backlog della Fase 11: Asterisk lega
`0.0.0.0:5060` senza `SO_REUSEADDR` e non c'è modo di unirsi al gruppo senza una patch o senza
legare Asterisk a un indirizzo unicast per interfaccia (prove del Task 1, §2). Limiti: nessun
telefono fisico, valori DHCP con `assumption` da confermare su hardware, host con più indirizzi.

Pezzo 4 (SIP su TLS e SRTP: trasporto TLS su 5061 con un certificato della piattaforma, SDES,
cifratura `nessuna`, `preferita` o `obbligatoria` per interno, trasporto `tls` per telefono e
trunk, guardia `tenant-{slug}-sys_secure` che risponde 488, rinnovo come ricarica, spegnimento
con riavvio di Asterisk, controllo 16 di `check-security`; REST, web e TUI) completato sul
branch `feat/phase3-sip-tls`: sezione 16r verde su debian-12 (3241 verifiche, 306 della 16r);
alpine-3.22 non eseguita (rinviata alla fine della Fase 3). Limiti: nessun telefono fisico;
SRTP provato come deciso dal Task 1 (python con `pylibsrtp`); le parti **[ASSUNZIONE]** del
Task 1 vanno confermate su hardware. Ruling del piano: la 16r gira dentro la `direct_tls` della
16o con interni e telefoni propri (Ruling 7), suite nuove per i blocchi nuovi (3), contratti
tutti nel Task 2 (1), nessuna ondata finale pianificata (8).

Fase 2 (chiusa):
Fase 2 — Applicazioni core, in sette pezzi nell'ordine del catalogo (spec del pezzo 1,
`docs/superpowers/specs/2026-11-01-phase2-extensions-design.md`). Pezzo 1 (interni avanzati:
classi di servizio, più telefoni e cellulare, postazioni condivise; REST, web e TUI) completato
sul branch `feat/phase2-extensions` e chiuso con il merge fast-forward in `develop` il 2026-11-09
(HEAD `3163c8d`; dettaglio
nel JOURNAL del 2026-11-09). Pezzo 2 (instradamento: orari e fuso del tenant, regole delle
rotte in entrata e in uscita, gruppi di trunk con failover e costo, listini e limite di canali;
REST, web e TUI; spec `docs/superpowers/specs/2026-11-09-phase2-routing-design.md`) completato
sul branch `feat/phase2-routing` e chiuso con il merge fast-forward in `develop` il 2026-11-16
(HEAD `c1bba41`; dettaglio
nel JOURNAL del 2026-11-16).
Pezzo 3 (applicazioni di chiamata: audio, suoni di sistema, IVR, ring group, code complete con
operatori dinamici, follow-me, classe per le uscite esterne; REST, web e TUI; spec
`docs/superpowers/specs/2026-11-16-phase2-call-apps-design.md`) completato sul branch
`feat/phase2-call-apps` e chiuso con il merge fast-forward in `develop` il 2026-11-23 (dettaglio
nel JOURNAL del 2026-11-22 e del 2026-11-23; test di installazione verde dopo la fix-wave su
debian-12 e alpine-3.22).
Fuori fase, chiesto dall'utente dopo aver visto la demo il 2026-10-30: rifacimento della UI web
con i componenti e i blocchi del registro rust-ui (spec
`docs/superpowers/specs/2026-10-31-ui-rust-ui-design.md`), completato sul branch
`feature/ui-rust-ui` e chiuso con il merge fast-forward in `develop` il 2026-11-01 (HEAD
`702def0`, nessun push).
Fase 1 — MVP telefonico, in quattro pezzi (spec `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`):
pezzo 1 (chiamate end-to-end) chiuso: merge fast-forward di `feat/phase1-calls` in `develop`
eseguito il 2026-10-18 dopo conferma dell'utente (HEAD `8284150`, nessun push); pezzo 2 (pagine
UI di gestione, più i trunk `ip` approvati dalla piattaforma; spec
`docs/superpowers/specs/2026-10-18-phase1-ui-pages-design.md`) completato sul branch
`feat/phase1-ui-pages` il 2026-10-24 e chiuso con il merge fast-forward in `develop` il
2026-10-29 (HEAD `4a53ea8`, nessun push); pezzo 3 (TUI; spec
`docs/superpowers/specs/2026-10-29-phase1-tui-design.md`) completato sul branch `feat/phase1-tui`
il 2026-10-29 e chiuso con il merge fast-forward in `develop` il 2026-10-30 (HEAD `aeac8db`,
nessun push); pezzo 4 (registro chiamate; spec `docs/superpowers/specs/2026-10-30-phase1-cdr-design.md`)
completato sul branch `feat/phase1-cdr` e chiuso con il merge fast-forward in `develop` il
2026-10-30 (HEAD `11c01ff`, nessun push). Con il pezzo 4 la Fase 1 è chiusa.
Fase 0 — Fondamenta: chiusa il 2026-10-16, merge fast-forward di `feat/phase0-ui` in `develop`
eseguito dopo conferma dell'utente (HEAD `06b0254`, nessun push).
Storico: Scaffolding iniziale completato (workspace Cargo, docs/progress,
CI scaffold, git con branch master/develop).

## Fatto
- Repo git inizializzato, branch `master` e `develop` creati.
- Workspace Cargo con tutti i crate previsti da §4.2 (kickoff prompt), tutti stub vuoti.
- `muspell/` come binario separato nel workspace, stub.
- `.github/workflows/release.yml` era uno scaffold non funzionante: sostituito dal pezzo 3 (vedi "CI e release"), mai eseguito su GitHub.
- `docs/progress/` creata (STATE, JOURNAL, DECISIONS, BLOCKERS, plans/, tasks/).

## ADR validate 2026-09-22 (con correzioni utente)
- Nessun supporto macOS, in nessuna forma (corregge §2 kickoff: solo Linux, tier-1 unico).
- Tag SEMVER senza prefisso `v` (corregge §8.1 kickoff).
- Repo pubblico. Licenza MIT (`LICENSE` aggiunto, copyright "Yggdrasil PBX contributors" —
  da correggere se l'utente vuole un nome/organizzazione diverso).
- ADR-0001/0002/0004 marcate DECISA in DECISIONS.md.

## Completato
- **yggdrasil-db**: Crate connection manager MongoDB multi-tenant (ADR-0003, pattern
  database-per-tenant, 8 plan tasks completati con subagent-driven-development).
  Fornisce: `MongoContext`, `TenantSlug`, tenant registry (`provision_tenant`,
  `get_tenant`, `list_active_tenants`), migration engine (`MigrationSet`,
  `apply_pending`, `rollback_to`), `DbError`. Testato: 31 test passati (unit + integrazione
  multi-tenant isolamento). Migrazioni namespacate per-owner (evita collisioni tra crate di
  dominio diversi), `provision_tenant` rifiuta la riattivazione di tenant `Suspended`
  (trovato dalla review finale whole-branch, corretto prima del merge). Pronto per riuso
  da parte di altri crate (yggdrasil-acl, yggdrasil-pbx, ecc.).

- **yggdrasil-acl**: RBAC esplicito (modulo+livello 4-tier: Nessuno < Elenco < Lettura < Scrittura).
  Crate di dominio indipendente (11 plan tasks completati con subagent-driven-development).
  Fornisce: `Module`, `Level`, `Role`, permission inventory engine (`import_permissions`),
  extractor Axum per autorizzazione decentralizzata, `BreakglassGrant` per override
  config-level, `resolve_effective_roles` per composizione ruoli multi-tenant.
  Testato: 47 test passati (11 unit + 6 assignment + 11 breakglass + 4 extractor +
  3 lock + 3 permission + 7 role + 2 seed). Dipende da yggdrasil-db per tenant isolation
  e registry. Review finale whole-branch: risoluzione grant sempre per massimo (mai per
  ordine array), audit breakglass con `activated_at` + limite 24h su `expires_at`
  verificato prima di ogni scrittura. Backlog non bloccante (wiring breakglass→risoluzione
  permessi, lettura audit log, macro `declare_permission!`, ecc.) in JOURNAL.md, da
  affrontare quando `yggdrasil-server` diventerà il primo consumer reale.

- **yggdrasil-updater**: Primitiva riusabile di download, verifica firma (ed25519 via
  `zipsign-api`) e installazione versionata (directory `versions/<component>/<version>/` +
  symlink `current`, rename atomico). Pensata per riuso dal provisioning iniziale di
  Asterisk e dal futuro self-update di `yggdrasil` stesso (ADR-0004). Fornisce:
  `install_from_url`, `current_version`, `InstalledVersion`, `VersionedInstall`,
  `UpdaterError`. Testato: 6 test passati (download, verifica firma ed25519, installazione,
  idempotenza, symlink resolution).

- **yggdrasil-ari**: Client REST minimo verso Asterisk ARI, limitato a `GET /ari/asterisk/info`
  per l'health check di `yggdrasil-asterisk-supervisor`. Un client ARI completo
  (WebSocket, eventi, channels, bridges) è fuori scope qui — arriverà come progetto a sé
  per Fase 5 (instradamento dinamico e attuatori). Fornisce: `AriClient`, `AsteriskInfo`,
  `BuildInfo`, `SystemInfo`, `AriError`. Testato: 5 test passati (2 unit error tests + 3 client
  integration tests: invalid credentials, malformed body, valid ping).

- **yggdrasil-asterisk-supervisor**: Orchestrazione del ciclo di vita di Asterisk come
  sottoprocesso: assicura l'installazione (via `yggdrasil-updater`), genera una configurazione
  Asterisk minima e fissa, avvia il processo e lo supervisiona con health check periodico
  via `yggdrasil-ari` e restart con backoff esponenziale. L'arresto usa arresto immediato
  via SIGKILL (nessun drenaggio delle chiamate attive); lo stop "gracefully" con drenaggio
  chiamate arriverà col self-update reale del binario Asterisk (ADR-0004). Fornisce:
  `ensure_installed`, `generate_minimal_config`, `run`, `SupervisorConfig`, `BackoffConfig`,
  `next_delay`, `SupervisorError`. Testato: 12 test passati (2 config + 5 asterisk_config +
  3 install + 2 lifecycle, dopo il fix finale su versionamento e permessi file). Nota
  operativa: dal 2026-10-04 i test in `tests/lifecycle.rs` non usano più variabili
  d'ambiente e non richiedono `--test-threads=1` (vedi "Robustezza dei test lifecycle").

- **yggdrasil-server** (layer di avvio HTTP/TLS): Layer di startup del binario `yggdrasil`:
  carica `config.toml`, valida cert/key TLS quando richiesti, avvia listener TCP giusti per
  la modalità configurata (`direct_http`, `direct_tls` con redirect HTTP→HTTPS, `behind_proxy`
  con trust di X-Forwarded-* headers). Accetta un `axum::Router` opaco dal caller e lo serve
  senza modifiche — nessuna rotta applicativa reale, nessuna estrazione tenant dal path, nessuna
  integrazione con ACL/db/asterisk-supervisor (tutti deferred pezzi di lavoro successivi).
  `main.rs` wiring: parsing `--config`, uso di `tokio::signal::ctrl_c()` per graceful shutdown,
  error handling con `eprintln!`/`std::process::exit(1)`. Fornisce: `Config`, `Mode`,
  `ServerConfigError`, `ClientAddr`, `ClientScheme`, `load_config`, `load_tls_config`, `run`,
  `redirect_router`, `trust_forwarded_headers`. Testato: 18 test passati (8 config + 3 tls +
  1 redirect + 2 proxy + 4 serve).
  Workspace totale: 119 test (101 precedenti crate + 18 yggdrasil-server).

- **yggdrasil-server — risoluzione tenant da path** (5 plan tasks completati): estende
  `yggdrasil-db` con `default_tenant` (query deterministica, primo tenant `Active` ordinato
  per `created_at` crescente), aggiunge la dipendenza `mongodb` e l'harness di test contro
  Mongo reale (`testcontainers-modules`) al crate `yggdrasil-server`, introduce
  `TenantResolutionError` (404 slug sconosciuto/non valido, 403 tenant non `Active`, 503
  nessun tenant di default disponibile, 500 errore db), `TenantContext`/`AppState`/
  `resolve_tenant` (middleware Axum: estrae `{tenant}` dal path se presente, altrimenti
  risolve il default tenant, inietta `TenantContext` come `Extension` sulla request), e
  `mount_with_tenant_prefix` (monta le stesse rotte sia sotto `/{tenant}` sia alla radice).
  `main.rs` ora si connette davvero a MongoDB (variabile d'ambiente `MONGODB_URI`, fallback
  `mongodb://localhost:27017/`, nessuna sezione `[mongo]` in `config.toml` — fuori scope
  estendere lo schema di configurazione in questo piano) e monta `resolve_tenant` +
  `mount_with_tenant_prefix` sopra `/healthz`. Nessuna cache in memoria per la risoluzione
  tenant (YAGNI, come da spec). Testato: 28 test nel crate (8 config + 3 tls + 1 redirect +
  2 proxy + 4 serve + 3 tenant unit + 7 tenant_resolution). Workspace totale: 132 test.

- **Aggancio lifecycle Asterisk al servizio `yggdrasil`** (4 plan tasks completati): il
  binario `yggdrasil` ora avvia e supervisiona Asterisk insieme al server HTTP invece di
  trattarli come due processi indipendenti. `yggdrasil-asterisk-supervisor` guadagna
  `load_config` (legge il documento `platform_config` da Mongo — collection `platform_config`,
  `_id: "asterisk"` — e lo converte in `SupervisorConfig`, con `SupervisorError` esteso per
  base64 non valida, lunghezza chiave errata, documento assente). `yggdrasil-server` guadagna
  `run_with_asterisk` (orchestrazione condivisa: un `CancellationToken` unico via
  `tokio::try_join!` tra il future del server HTTP e quello del supervisore Asterisk, cosicché
  il fallimento fatale di uno ferma anche l'altro, e uno shutdown esterno ferma entrambi
  puliti). `main.rs` collega tutto: connette a Mongo, chiama
  `yggdrasil_asterisk_supervisor::load_config(&mongo.control())` per ottenere la config
  Asterisk, poi `run_with_asterisk(...)` al posto del precedente `run(...)` — stesso stile di
  error handling (`eprintln!` + `std::process::exit(1)`, zero `unwrap`/`panic!`/`expect`).
  Testato: 16 test in yggdrasil-asterisk-supervisor (12 preesistenti + 4 platform_config),
  30 test in yggdrasil-server (28 preesistenti + 2 lifecycle). Workspace totale: 138 test.
  Nota non bloccante: il wizard di setup che scrive davvero il documento `platform_config` in
  produzione non esiste ancora — oggi l'unico modo di popolarlo è un inserimento manuale in
  Mongo.

- **Autenticazione utente + wiring RBAC + wizard primo avvio** (13 plan tasks completati):
  nuovo crate `yggdrasil-auth` (modelli `User` tenant-scoped e `PlatformAdmin` control-scoped,
  hashing password Argon2id, `Session`+CRUD con TTL fisso 24h, `is_platform_bootstrapped` a
  4 condizioni). `yggdrasil-server` guadagna `AppState.key`/`AppState.shutdown`, i middleware
  `authenticate_tenant_user` (popola `Extension<EffectiveRoles>` via
  `yggdrasil_acl::resolve_effective_roles`, mai toccato) e `authenticate_platform_admin` (flag
  sessione valida, nessun RBAC granulare per design), rotte login/logout tenant e piattaforma
  (cookie firmati `ygg_session`/`ygg_platform_session`, `HttpOnly`+`Secure`+`SameSite=Strict`
  +`Path=/`), e un wizard HTTP a 3 step con vere form HTML (`/setup/platform-admin`,
  `/setup/tenant`, `/setup/config`) protetto da una guardia di step fail-closed (rifiuta
  slug/tenant già esistenti in qualunque stato). `main.rs` guadagna il "setup mode": se
  `is_platform_bootstrapped` ritorna `Ok(false)`, monta SOLO il layer HTTP/TLS (mai il
  supervisore Asterisk) con redirect verso `/setup`; a wizard completato il processo termina
  chiedendo un riavvio. Variabile d'ambiente `YGGDRASIL_SESSION_KEY` OBBLIGATORIA (accanto a
  `MONGODB_URI`) — base64 di almeno 64 byte casuali, `openssl rand -base64 64` per generarla;
  il servizio si rifiuta di avviarsi se assente/non valida. Testato: 186 test nel workspace
  (138 precedenti + nuovi in `yggdrasil-auth` e `yggdrasil-server`), `cargo fmt`/`clippy -D
  warnings` puliti. Review finale whole-branch: 3 Critical + 7 Important trovati e risolti
  (cookie senza attributi di sicurezza, wizard senza guardia di step, wizard senza form HTML,
  tra gli altri) in un unico fix-wave; il fix-wave stesso ha introdotto una regressione
  bloccante (step 2 del wizard irrecuperabile su errore prevedibile dopo `provision_tenant`),
  corretta e riverificata in un giro dedicato.

- **Rotte di dominio Extensions/Trunks/Queues** (13 plan tasks + 1 fix round Task13 + 1 fix
  wave finale, completati con subagent-driven-development): nuovo crate `yggdrasil-telephony`
  (modelli `Extension`/`Trunk`/`Queue` tenant-scoped, CRUD, `config_gen::generate_config` che
  genera dinamicamente `pjsip.conf`/`extensions.conf`/`queues.conf` da dati Mongo con
  isolamento multi-tenant su un SINGOLO Asterisk condiviso: ogni sezione PJSIP/dialplan/coda
  è qualificata `{tenant_slug}-{identificatore}`, ogni context dialplan `tenant-{slug}`).
  `yggdrasil-asterisk-supervisor` perde la scrittura statica di `pjsip.conf` (ora esclusiva di
  `yggdrasil-telephony`) e guadagna un canale di reload volontario (`Arc<Notify>`) nel loop di
  supervisione, distinto dal crash/health-check-fallito (nessun backoff sul reload volontario,
  backoff pieno riservato ai crash reali). `yggdrasil-server` guadagna `AppState.asterisk_reload`/
  `AppState.asterisk_config_dir` e 15 rotte CRUD (5 per ciascuna delle 3 entità) protette dal
  RBAC esistente (`yggdrasil-acl`, mai modificato), ognuna delle quali rigenera la
  configurazione e notifica il reload solo dopo una scrittura riuscita. Review finale
  whole-branch: 2 Critical + 2 Important trovati e risolti in un unico fix-wave — mancava
  completamente la sezione `type = transport` in `pjsip.conf` (nessuna socket SIP, nessuna
  chiamata possibile nonostante i test asserissero solo stringhe), gli identificatori erano
  scritti grezzi nel file condiviso (injection di config da un utente con Scrittura su un solo
  tenant, e collisione deliberata di nome qualificato tra tenant tramite slug con trattino +
  id non validato); risolti con una sezione transport fissa e un validatore di charset
  (`[a-zA-Z0-9_]`, niente trattino — dimostrato iniettivo per la qualificazione
  `{slug}-{id}` indipendentemente da cosa contiene lo slug) applicato a tutti gli
  identificatori/valori scritti in configurazione, più `sip_username` ora qualificato per
  tenant e `sip_password` esposta una sola volta nella risposta di creazione (prima non era
  mai recuperabile da un operatore). Backlog non bloccante (identificatori duplicati,
  concorrenza non serializzata su `generate_config`, nessun rollback su Mongo-ok-ma-config-
  fallita, nessuna migrazione live delle chiamate in corso al reload, tra gli altri) in
  JOURNAL.md. Testato: 237 test nel workspace (234 precedenti + nuovi del fix-wave finale),
  `cargo fmt`/`clippy -D warnings` puliti.

- **Layer di logging strutturato in `yggdrasil-server`** (7 plan task + 1 fix mirato,
  completati con subagent-driven-development — sotto-pezzo 1 di 5 della pulizia backlog):
  dipendenze `tracing`/`tracing-subscriber` + sezione `[logging]` in `config.toml` (`path`
  obbligatorio, `level` opzionale default "info"). `ReopenableFileWriter`
  (`Arc<Mutex<File>>`, `open`/`reopen`/`Clone`/`impl MakeWriter`) riapribile su rotazione
  esterna via logrotate (modalità `create`). `LoggingHandle`/`build_bootstrap_layer`: reload
  atomico di writer+livello dietro un subscriber `tracing` già inizializzato, via
  `tracing_subscriber::reload::Handle::modify` su un layer `Filtered` (non `Handle::reload`,
  verificato a sorgente reale che non funziona su quel tipo). `spawn_sighup_reopen_task`:
  task che ad ogni SIGHUP chiama `reopen()`, indipendente dal `CancellationToken` di
  shutdown, non fatale su fallimento. `main.rs` guadagna un'inizializzazione a due fasi
  (bootstrap su stderr, poi swap sul file reale), apertura fail-closed, avvio del task
  SIGHUP. Fix mirato emerso dalla review del Task 5: il layer `fmt` scriveva codici ANSI
  anche su un file reale (non un terminale) — `.with_ansi(false)` aggiunto in entrambi i
  punti che costruiscono `fmt::layer()`. Migrati tutti i 55 `eprintln!`/`println!`
  preesistenti nel crate (12 in `main.rs` + 43 nel resto: login/trunks/queues/setup/auth/
  extensions/platform_auth/tenant) a `tracing`: **zero `eprintln!`/`println!` rimasti in
  `crates/yggdrasil-server/src`**. Tutte le review dedicate pulite, nessun fix loop
  necessario su nessun task (solo il fix ANSI, con la propria scoped re-review, anch'essa
  pulita). Testato: 14 test nuovi (4 parsing `[logging]` + 8 unit
  `ReopenableFileWriter`/`LoggingHandle`/SIGHUP + 2 end-to-end su binario `yggdrasil` reale:
  SIGHUP+reopen col file rinominato che resta congelato, fail-closed su directory di log non
  scrivibile). Workspace totale: 263 test, 0 falliti; `cargo fmt`/`clippy -D warnings`
  puliti.

- **Pulizia backlog sicurezza** (6 plan task + 1 fix, completati con subagent-driven-development
  — sotto-pezzo 2 di 5 della pulizia backlog): l'elevazione breakglass è ora realmente
  consultata da `Authorized` tramite il nuovo estrattore `Elevated` (fallback a non elevato
  se assente), `authenticate_tenant_user` la popola da `is_elevated`. `import_permissions`
  rifiuta un inventario binario vuoto (`AclError::EmptyPermissionInventory`) senza scritture
  né cancellazioni. `ari_password` è redatta dal `Debug` di `SupervisorConfig`/
  `RawSupervisorConfig`. `pjsip.conf` e `queues.conf` sono scritti a permessi `0600` tramite
  l'helper `write_secret_file`, che chiude la finestra in cui il file avrebbe avuto i permessi
  di default con segreti in chiaro (emersa dalla review del Task 5, risolta con fix dedicato e
  scoped re-review pulita). Nuova documentazione `docs/breakglass.md` (attivazione manuale,
  rischi, fuori scope). Workspace totale: 281 test, 0 falliti; `cargo fmt`/`clippy -D
  warnings` puliti. Backlog minor da review in JOURNAL.md.

- **Pulizia backlog stile-debito-tecnico** (7 task incluso la verifica finale, completati con
  subagent-driven-development — sotto-pezzo 3 di 5 della pulizia backlog): duplicazioni rimosse
  (`is_duplicate_key_error` ora una sola definizione in `yggdrasil-db`, usata da auth e
  telephony; `DUMMY_PASSWORD_HASH` pubblica in `yggdrasil-auth`, condivisa da login e
  platform_auth). Varianti di errore mai costruite rimosse (`AclError::Forbidden`/
  `RoleNotFound`, `AuthError::InvalidCredentials`, `SupervisorError::ProcessExitedUnexpectedly`)
  e `allow(dead_code)` stantio su `AriClient`. Versioni centralizzate in
  `[workspace.dependencies]` (`base64` allineata a 0.23.1, `serde_json`, `inventory`,
  `tempfile`); 8 dipendenze spurie rimosse da `yggdrasil-server`. Binari fake
  (`fake_asterisk`, `fake_asterisk_lifecycle_test`) dietro la feature non-default
  `test-fixtures`: `cargo build --release` non li produce più. Import di `tenant.rs` riordinati
  e alias `DbTenantStatus` rimosso. Testato: 279 test passati, 0 falliti (81 blocchi
  `test result: ok`, 2 test in meno rispetto ai 281 del pezzo precedente per le due varianti
  di messaggio rimosse insieme a `Forbidden`/`RoleNotFound`); `cargo fmt --check` e
  `cargo clippy -D warnings` puliti. Backlog minor in JOURNAL.md.

- **Pulizia backlog correttezza e robustezza** (8 voci chiuse + fmt fix, completato come
  sotto-pezzo 4 di 5 della pulizia backlog; branch `feat/correctness-robustness`, 10 commit
  sopra `4e69ce3` spec+piano, elenco in `git log --oneline 4e69ce3..HEAD`): C1 errore di
  ascolto `ctrl_c` ora loggato invece di ignorato (`316aa5d`); C2 il backoff del supervisor
  è interrotto dallo shutdown (`7c7fc3d`); C3 redirect HTTPS senza header `Host` risponde
  400 (`ee2fc42`); C4 il setup mode ammette come path esenti solo `/setup` e `/setup/*`
  (`7d2c6e5`); C5 la lunghezza minima della password conta caratteri, non byte (`31a9fcb`);
  C6 log su `TenantContext` assente prima del 500 (`4503b2b`); C7 risoluzione dei ruoli in
  una sola query `$in`, ordine preservato (`792cf91`); C8 download dell'updater con timeout
  300 s e cap cumulativo 512 MiB (`900056d`, test in `e7180fb`); style fix `cargo fmt` su
  `b142df0`. Correzioni rispetto alla spec: C7 mantiene il contratto di skip dei ruoli
  mancanti; C8 timeout di 300 s e non di 30 s come da spec.
  Testato: `cargo test --workspace -- --test-threads=1` 287 passati, 0 falliti;
  `cargo clippy --workspace --all-targets -- -D warnings` pulito; `cargo fmt --all --check`
  pulito; zero `unwrap`/`expect`/`panic!` nei `src/` di produzione.

- **Pulizia backlog copertura test** (5 task, sotto-pezzo 5 di 5 della pulizia backlog; branch
  `feat/test-coverage`, elenco in `git log --oneline develop..HEAD`): sola copertura, nessuna
  modifica a codice sorgente. T1 anti-enumerazione platform con 401 (`9c8fc31`); T2 PUT e 404
  senza rigenerazione config per extensions e trunks (`f824106`); T3 asserzioni `ari_username`
  strette (`4c8613b`); T4 password multibyte positiva (`9c8fc31`); T5 lista ruoli vuota e slug
  duplicati in `resolve_effective_roles` (`e47fec1`); T6 header `Host` non UTF-8 (`9c8fc31`); T7
  shutdown verificato con probe HTTP e ARI prima di fermarsi (`8c84c63`). Guardie di
  comportamento già corretto (passano subito, dichiarate come da spec): T1, T4, T6.
  Deviazioni dalla spec: (1) T3, il brief parlava di riga `username = ...` in `ari.conf`, ma il
  codice scrive `[<username>]` come header di sezione: asserito `[svc-ari]`; (2) T2,
  `display_name` non compare nei file generati: usata sentinella nel file; (3) T7, probe ARI su
  `/ari/asterisk/info` invece di `/ari/asterisk/ping`, perché il fake serve solo `/info`
  (ruling del coordinatore, nessun fake modificato).
  Testato: suite completa 298 test passati, 0 falliti (prima 287); clippy e `cargo fmt` puliti.

- **Robustezza dei test `lifecycle`** (backlog residuo, tema 1 di 3; branch
  `feat/lifecycle-test-robustness`, elenco in `git log --oneline develop..HEAD`): solo test e
  fixture, nessuna modifica al comportamento di produzione. I due binari fake leggono porta e
  credenziali da `http.conf` e `ari.conf` nella directory passata con `-C`, non più da
  variabili d'ambiente di processo; spariti `set_var` e blocchi `unsafe`. `free_port()` non
  consegna due volte la stessa porta nello stesso binario di test. Tre attese a tempo fisso
  del supervisor sostituite da polling con scadenza di 5 s. Probe HTTP `/ping` con retry e
  timeout di 1 s; il messaggio ARI riporta l'ultimo esito. Updater: import ridondante
  rimosso, timeout del test body-stall a 1 s. Causa della race verificata su HEAD `c377688`
  prima del fix: supervisor 6 run paralleli falliti su 6 (`AddrInUse`), server 1 su 6.
  Testato: 10 run paralleli consecutivi verdi per ciascuno dei due `lifecycle`; suite completa
  298 test passati, 0 falliti; clippy e `cargo fmt` puliti.

- **Correttezza runtime** (backlog residuo, tema 2 di 3; branch `feat/runtime-correctness`,
  elenco in `git log --oneline cad2250..feat/runtime-correctness`): otto fix. Ogni fix ha un
  test che fallisce senza di esso, con due eccezioni dichiarate: il test SIGINT era già verde
  prima (guardia) e il ramo "registrazione dei segnali fallita" non è testabile.
  `AriClient::ping` ha un timeout di 2 s: un Asterisk che accetta la connessione
  e non risponde non blocca più health check, shutdown e reload. Un reload notificato durante
  il backoff del supervisor lo interrompe e fa ripartire il processo una sola volta.
  `create_extension` e `create_queue` rifiutano un numero già usato dall'altra entità
  (`AlreadyExists`, 409); `generate_config` scrive un solo `exten` se trova comunque un
  doppione e lo segnala con un `warn`. Il 401 dei middleware di autenticazione tenant e
  platform rimuove il cookie di sessione scaduto, sconosciuto o manomesso. `/healthz` è alla
  radice, fuori da `resolve_tenant`, e risponde anche in setup mode; `/{tenant}/healthz` non
  esiste più. `shutdown_signal()` registra SIGINT e SIGTERM all'avvio (fail-closed) e
  sostituisce i due blocchi `ctrl_c` di `main.rs`: `systemctl stop` produce ora uno shutdown
  ordinato. Lo shutdown interrompe anche l'installazione iniziale di Asterisk nel supervisor
  (download fino a 300 s), emerso dalla review finale. Rischio residuo dichiarato: due creazioni simultanee di interno e coda con lo
  stesso numero possono passare entrambe il controllo; interviene la guardia di
  `generate_config`.
  Testato: suite completa 313 test passati, 0 falliti (prima 298); clippy e `cargo fmt`
  puliti; nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.

- **File e persistenza** (backlog residuo, tema 3 di 3; branch `feat/files-persistence`): tre
  fix (elenco in `git log --oneline 0256201..feat/files-persistence`). `provision_tenant` è serializzata da un lock di processo: due provisioning concorrenti
  dello stesso tenant si comportano come due chiamate in sequenza (chiusi il TOCTOU
  sull'inserimento e le migrazioni applicate in parallelo). `install_from_url` rimuove i
  temporanei `.download-*.tmp` e `.extract-*.tmp` quando l'installazione non si completa:
  errore, timeout, limite superato, archivio non estraibile e cancellazione del future (lo
  shutdown che interrompe il download). `generate_config` sostituisce `pjsip.conf`,
  `extensions.conf` e `queues.conf` in modo atomico (temporaneo, `sync_all`, rename) ed è
  serializzata nel processo, lettura da MongoDB compresa. Rischi dichiarati: nessun rollback
  tra i tre file di configurazione; il lock di `provision_tenant` non copre due istanze
  `yggdrasil` sullo stesso MongoDB.
  Testato: suite completa 322 test passati, 0 falliti (prima 313); clippy e `cargo fmt`
  puliti; nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.

- **Build di Asterisk** (packaging, pezzo 1; branch `feat/asterisk-build`): pipeline in
  `asterisk-build/` che produce un tarball firmato di Asterisk 22.11.0 (x86_64). Nuovo binario
  `yggdrasil-sign` (`gen-key`, `sign`, `verify`, ed25519) in `yggdrasil-tools`. `build.sh`
  compila in un container Debian 12 con versione, SHA-256 del sorgente e digest delle immagini
  fissati in `versions.env`. Layout del tarball: `asterisk`, `lib/`, `modules/`, `data/`;
  rilocabile (rpath `$ORIGIN`, verificato con `ldd` file per file senza `LD_LIBRARY_PATH`);
  83013376 byte; `runtime-deps.txt` con 93 pacchetti. Provato solo su Debian 12: su altre
  distribuzioni con glibc ≥ 2.36 i soname delle librerie di sistema differiscono (su Arch
  mancano `libxml2.so.2`, `libcrypt.so.1`, `libedit.so.2`, `liburiparser.so.1`), oggi non
  supportate. `generate_minimal_config` ora scrive la sezione
  `[directories]` non template, imposta `astdatadir` nella versione installata e crea le
  directory di lavoro a 0700 anche se preesistenti. `smoke-test.sh` verifica firma,
  estrazione, configurazione generata dal codice reale e avvio in un container
  `debian:12-slim` pulito: ARI risponde 200 con le credenziali giuste e 401 con quelle
  sbagliate (avvio ARI in 1-2 s) e il client reale (`AriClient::ping`, tramite il nuovo bin
  `yggdrasil-ari-ping`) legge la versione dalla risposta. Correzioni dopo la review finale:
  il client ARI leggeva `build.version`, che un Asterisk reale non ha (la versione è
  `system.version`): ogni health check sarebbe fallito e il supervisor avrebbe riavviato
  Asterisk all'infinito; corretti client, i due fake Asterisk e i test. Aggiunto un test che
  installa con l'updater reale (`install_from_url`) un tarball firmato da `sign_tarball`.
  Script: `ldd` file per file, `dpkg -S` con più pacchetti, tarball con nome provvisorio fino
  alla firma, `chown` anche su errore, smoke test con container nominato, `--init`, timeout
  e pulizia su INT/TERM; 21 moduli richiesti (ARI, PJSIP, RTP), tutti presenti in 22.11.0.
  Testato: suite completa 341 test passati, 0 falliti (prima 322; 339 prima delle
  correzioni della review finale); clippy e `cargo fmt` puliti; nessun
  `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione. Backlog aperto (pezzo 2):
  (a) CHIUSA dal pezzo 2 (test di installazione, con il limite zero interni/code/trunk, vedi
  la voce "Installazione e servizio systemd"): smoke test con la configurazione completa
  generata da telephony. In produzione `pjsip.conf`, `extensions.conf` e `queues.conf` esistono sempre
  (`yggdrasil-server` chiama `generate_minimal_config` e poi `generate_config` di telephony
  nella stessa directory); lo smoke test non li include, quindi la combinazione reale
  (autoload + file generati da telephony) non è mai stata avviata. Nello smoke test 38
  moduli non si caricano per configurazione assente, tra cui `pbx_config` e `app_queue`;
  (b) `version`, `ari_username`, `ari_password` non validati in `generate_minimal_config`
  (separatori di percorso, a-capo); (c) `yggdrasil-asterisk-config` accetta opzioni
  sconosciute o duplicate; (d) `runtime-deps.txt` con 93 pacchetti perché `install_prereq`
  abilita molti moduli opzionali, si riduce con la whitelist dei moduli (punto aperto di
  ADR-0001); (e) tarball da circa 83 MB contro il timeout di download di 300 s dell'updater
  (`crates/yggdrasil-updater/src/install.rs`), e `data/` copiata per intero nel tarball;
  (f) `logger.conf` assente (solo log su console; `logger.conf` chiuso dalla Fase 1 pezzo 3, log in `/var/log/yggdrasil/asterisk.log`) e `astcachedir` non impostato;
  (g) `decode_public_key` non coperta da un test condiviso con `gen-key`.

- **Installazione e servizio systemd** (packaging, pezzo 2; branch `feat/install-systemd`;
  spec `docs/superpowers/specs/2026-10-05-install-systemd-design.md`, piano
  `docs/superpowers/plans/2026-10-05-install-systemd.md`): cinque task con
  subagent-driven-development. (1) `7a6ad97`, `e56ea8e`: sezione facoltativa `[asterisk]` di
  `config.toml` (`download_url`, `version`, `public_keys`, validata in `load_config`) e wizard
  (`wizard_router_with_release`): con la sezione il passo 3 scrive i valori reali in
  `platform_config` e chiede un semplice riavvio; la chiave pubblica è validata con la stessa
  funzione del supervisor (`validate_public_key`), non con un controllo duplicato. (2) `727c802`
  e (3) `a51ed17`: `packaging/yggdrasil.service` (hardening: `NoNewPrivileges`,
  `ProtectSystem=strict`, `ProtectHome`, `PrivateTmp`; `ReadWritePaths` su tre directory),
  `build-release.sh` (tarball firmato con `VERSION`, `runtime-deps.txt`, binario e unit,
  proprietario 0/0; 107 s la prima build, 31 s con cache calda) e `install.sh` (Debian 12
  x86_64, verifica della firma prima di ogni modifica salvo `curl` e `ca-certificates`,
  MongoDB 8.0 locale oppure `MONGODB_URI`/`--mongodb-uri`, utente `yggdrasil`, `env` e `config.toml` creati solo se assenti). (4)
  `f5b71bf`: `packaging/install-test.sh`, test in un container Debian 12 con systemd
  (`--privileged`, solo per quel container): 57 verifiche in 81 s prima della review finale,
  142 in 87 s dopo le correzioni, 192 in 94 s con il modello di permessi per il self-update
  (vedi sotto). Percorso provato: chiave sbagliata e tarball
  con un byte alterato rifiutati, installazione, avvio, wizard in tre POST, riavvio, download e avvio di
  Asterisk 22.11.0 come utente `yggdrasil`, ARI 200 con le credenziali di `platform_config`,
  `pbx_config`, `app_queue` e `res_pjsip` in esecuzione con i file generati da telephony,
  UDP 5060, seconda `install.sh` idempotente. Il test non ha trovato difetti nel codice Rust
  né nella unit (nessun allentamento dell'hardening); ha fatto correggere sette punti di
  `install.sh` emersi dalla review del Task 3 (permessi del keyring di MongoDB con umask 077,
  validazione dello SHA-256, `cp --`, timeout di `curl`, messaggio per `noexec`, file
  parziali, `--mongodb-uri` vuoto). Guida: `packaging/README.md`.
  Correzioni dopo la review finale whole-branch (cinque finding importanti, nessun critico):
  (I1) `/var/lib/yggdrasil` era dell'utente di servizio ed era in `ReadWritePaths`: il
  servizio poteva sostituire `versions`, `current` o `asterisk` con symlink e far scrivere
  root altrove alla successiva `install.sh`. Soluzione finale, dopo la decisione dell'utente
  del 2026-10-05 (il servizio deve poter scrivere `versions/` e ripuntare `current` per il
  self-update di ADR-0004): `/var/lib/yggdrasil` resta dell'utente di servizio
  (`yggdrasil:yggdrasil` 0750, tutto il contenuto suo) e in `ReadWritePaths`
  (`/var/lib/yggdrasil /etc/yggdrasil/asterisk /var/log/yggdrasil`), ma `install.sh` non
  scrive da root sotto `/var/lib/yggdrasil`: root crea la directory o ne corregge
  proprietario e modo (la voce sta in `/var/lib`, di root), e `versions/`, il binario,
  `current` e `asterisk/` sono creati come utente `yggdrasil` con `runuser` (binario sullo
  stdin); alla fine root controlla in sola lettura che `current/yggdrasil` sia un file
  eseguibile dentro `versions/`. Conseguenza accettata dall'utente: un servizio compromesso
  può sostituire il proprio binario, che gira come `yggdrasil`, mai come root. Scostamento
  dalla spec annotato nella spec. Il test lo prova: l'utente di servizio sostituisce con
  symlink `versions`, `versions/VERSIONE`, `asterisk`, `current`, root esegue `install.sh`
  e una directory di root bersaglio resta intatta. (I2) `curl` e `ca-certificates`
  installati con apt prima della verifica della firma: eccezione mantenuta, dichiarata nei
  documenti e nel messaggio `==>`, ed eseguita davvero dal test (tolti dall'immagine). (I3)
  `ca-certificates` sempre installato (serve all'updater a runtime) e download di Asterisk
  provato in HTTPS sotto la unit, con una CA locale nello store di sistema. (I4) wizard solo
  su `127.0.0.1:8080`: tunnel SSH e avviso su `bind_addr` nel messaggio finale e nel README.
  (I5) aggiornamento: se `config.toml` esisteva, il messaggio finale chiede `systemctl
  restart yggdrasil` (nessun riavvio automatico) e avvisa che `--asterisk-*` sono ignorati.
  In più: `MONGODB_URI` accettato dall'ambiente (l'argomento vince, vuoto rifiutato); test
  con tarball alterato di un byte, hardening verificato dentro il mount namespace del
  servizio, file di telephony e contesto `[tenant-acme]`, UDP 5060 attribuita ad `asterisk`,
  processo legato al binario scaricato, `system.version` di ARI, segreti mai negli argomenti
  dei comandi; mutazioni di controllo fanno fallire il test (fra queste: `install.sh` che
  opera da root sotto `/var/lib/yggdrasil` fa fallire la prova di sicurezza; `install.sh`
  che lascia ereditare i propri descrittori al comando dell'utente di servizio fa fallire
  la verifica dei descrittori). Il comando eseguito come `yggdrasil` non riceve descrittori
  di root: stdin dal binario in sola lettura, stdout e stderr su un file nella directory
  temporanea di root, ristampato filtrato; descrittori da 3 in su chiusi.
  Testato: suite completa 350 test passati, 0 falliti (prima 341: +6 nel server per la
  sezione `[asterisk]` e il wizard, +2 nel supervisor per `validate_public_key`, +1 per le
  chiavi sconosciute nella sezione `[asterisk]`); clippy e `cargo fmt --all --check` puliti;
  nessun `unwrap`/`expect`/`panic!` nuovo nei `src/`.
  Backlog aperto (pezzo 3 o successivi): (a) `logger.conf` e directory `keys` non generati:
  un ERROR di Asterisk a ogni avvio e log di Asterisk solo nel journal; (b) 36 moduli di
  Asterisk non caricati per configurazione assente (fra gli altri `res_parking`,
  `app_confbridge`, `res_pjsip_notify`; elenco nel report del Task 4); (c) gli errori di
  avvio di `yggdrasil` finiscono in `yggdrasil.log`, non nel journal; (d) con MongoDB non
  raggiungibile il servizio riprova all'infinito: il ciclo è di circa 32 s e il limite di
  default di systemd (5 avvii in 10 s), che vale per gli altri errori di avvio, non scatta:
  da decidere; (e) il test copre zero interni, zero code, zero trunk: `pjsip.conf` con entità
  reali non provato contro Asterisk reale, nessuna chiamata SIP end-to-end; (f) rustup-init
  non fissato per versione/hash nella build di release, pacchetti apt non fissati, build non
  identica bit a bit; (g) default di release vuoti in `install.sh` (URL, hash, chiavi): chiusa dal pezzo 3
  (`render-install.sh`); (h) chiave del repository MongoDB non verificata per fingerprint: chiusa dal pezzo 4
  (`install.sh` non installa più MongoDB); (i)
  `install.sh`: gruppo `yggdrasil` esistente senza utente non gestito (chiusa dal pezzo 4:
  errore dichiarato fra i requisiti), rimozione dei file
  parziali e timeout di `curl` non provati con guasti indotti; (j) nessuna disinstallazione;
  l'aggiornamento è provato solo rieseguendo `install.sh` con la stessa versione, non da una
  versione a un'altra; (k) rotazione dei log assente: `yggdrasil.log` cresce senza limite, il
  SIGHUP di riapertura esiste nel codice ma manca la configurazione di logrotate; (l) MongoDB
  locale senza autenticazione: chi ha accesso locale può riscrivere `download_url` e
  `public_keys` in `platform_config` (chiusa dal pezzo 4: MongoDB è esterno, la guida
  `docs/mongodb.md` prescrive autenticazione e un'istanza dedicata); (m) nuova release di Asterisk dopo il setup: solo
  modificando `platform_config` a mano; (n) self-update di ADR-0004 non ancora scritto (i
  permessi lo consentono); `install.sh` non corregge voci non di `yggdrasil` dentro
  `/var/lib/yggdrasil`, le nomina ed esce con 1; (o) HTTPS provato solo con una CA locale e un
  server su `localhost`; (p) URL pubblico di `install.sh` e raccomandazione "scarica, leggi,
  poi esegui": chiusa dal pezzo 3 (l'URL è quello della release, ancora da pubblicare).

- **CI e release** (packaging, pezzo 3; branch `feat/ci-release`; spec
  `docs/superpowers/specs/2026-10-05-ci-release-design.md`, piano
  `docs/superpowers/plans/2026-10-05-ci-release.md`): quattro task con subagent-driven-development.
  (1) `c183a03`: `yggdrasil-sign public-key FILE-PRIVATA` stampa la chiave pubblica derivata
  (funzione `public_key_base64` con 4 test). (2) `88ec713`, `53d695b`, `49c40fd`: script
  `check-release-tag.sh`, `check-release-key.sh`, `render-install.sh` (i sette `DEFAULT_*`),
  `assemble-release.sh`, `YGGDRASIL_RELEASE_VERSION` in `build-release.sh`, modalità
  `explicit`/`rendered` di `install-test.sh` (192 e 201 verifiche). (3) `914ae7a`:
  `.github/workflows/ci.yml` (gate: fmt, clippy, test) e `release.yml` (gate, build firmata
  nell'environment `release`, publish con attestazione e release). (4) ADR-0001 e ADR-0004
  corretti con note datate, `packaging/README.md` con la sezione "Rilascio", questo stato.
  La firma è zipsign, l'unica verificata dal codice; l'attestazione è informativa;
  `SHA256SUMS` è un controllo di trasporto. Una sola chiave di release: privata come secret
  `YGGDRASIL_SIGNING_KEY_B64` dell'environment `release`, pubblica in
  `packaging/release-signing.pub.b64` (non esiste: la crea l'utente). La review dei task ha
  fatto correggere: `check-release-tag.sh` usa riferimenti completi `refs/remotes/origin/...`
  (un tag chiamato `origin/master` aggirava il controllo del ramo); la sonda dei descrittori
  del test di installazione era non atomica e falliva 2 volte su 5 (ora una lettura confermata
  da una seconda, 10 su 10 verdi); la validazione dei valori dipendeva dalla lingua
  (`LC_ALL=C`); `assemble-release.sh` verifica le firme e `VERSION` della release assemblata.
  Testato: suite completa 354 test passati, 0 falliti (350 più 4 di `public-key`); clippy
  `-D warnings` e `cargo fmt --all --check` puliti; nessun `unwrap`/`expect`/`panic!` nuovo nei
  `src/`; `actionlint` 1.7.12 senza segnalazioni; simulazione locale del job `build` con un tag
  canary fittizio. Merge in `develop` eseguito il 2026-10-06 (fast-forward, HEAD `0edd58d`,
  nessun push). Non provato: i workflow non sono mai
  stati eseguiti su GitHub (elenco in `packaging/README.md`, "Cosa non è stato provato").
  Backlog nuovo: workflow mai eseguiti; rotazione della chiave manuale per le installazioni
  esistenti; ARM64. Review finale del branch e fix-wave (W1-W4 sui workflow, D1-D13 sui
  documenti): la chiave privata è rimossa subito dopo la build di `yggdrasil`, prima del test
  di installazione (container privilegiato con rete); `install.sh` e `SHA256SUMS` sono nei
  soggetti dell'attestazione; nuovo job `preflight` (senza environment, in parallelo al gate)
  con elenco dei ref remoti a log, controllo del tag e del file pubblico prima
  dell'approvazione; `build` ripete il controllo del tag; la procedura di "Primo rilascio" in
  `packaging/README.md` porta `develop` in `master` prima del tag stabile (`master` è 239
  commit indietro), dichiara che una release pubblicata non si riesegue e aggiunge limiti non
  provati. Backlog nuovo dalla review finale: `--locked` mancante in `asterisk-build/build.sh`
  e `asterisk-build/smoke-test.sh`; `render-install.sh` accetta anche `http://`; il binario
  potrebbe non esporre la versione canary (da verificare); passo della toolchain duplicato
  fra i due workflow; `cancel-in-progress: true` anche sui push a `master` e `develop`;
  finestra teorica della sonda dei descrittori; prova negativa di `assemble-release.sh` solo
  su yggdrasil; `install-test.sh` in modalità `explicit` senza confronto di `VERSION`; minori
  del Task 1. Limite: `check-release-tag.sh` e i workflow sono letti dal
  commit taggato e non proteggono da chi può modificarli nel commit che tagga; la protezione
  della chiave è la configurazione dell'environment `release`.

- **Installazione portabile** (packaging, pezzo 4; branch `feat/portable-install`; spec
  `docs/superpowers/specs/2026-10-06-portable-install-design.md`, piano
  `docs/superpowers/plans/2026-10-06-portable-install.md`): sei task con
  subagent-driven-development, base `aa2359e`. Decisione dell'utente del 2026-10-06:
  `install.sh` non installa MongoDB e funziona su qualsiasi distribuzione. (1) `01f7be8`:
  `yggdrasil`, `yggdrasil-sign` e gli strumenti dello smoke test statici (musl), controllo
  `readelf` nella build. (2) `de234da`, `8f3b921`, `0222407`: tarball di Asterisk autonomo
  (glibc 2.36, loader, 93 pacchetti Debian in `LIBRARIES.txt`, plugin NSS di Mozilla, gconv con
  `GCONV_PATH`), wrapper `sh` con `--inhibit-cache`, `DF_1_NODEFLIB` su ogni ELF tranne il
  loader e le quattro librerie firmate di NSS, `check-closure.sh`; smoke test verde su Debian
  12, Alpine 3.22, AlmaLinux 8, Debian 13, Ubuntu 24.04 con 359 moduli identici; 133 MB.
  (3) `bbcd5d8`, `f8acd79`: `install.sh` senza gestori di pacchetti né MongoDB, requisiti
  controllati tutti insieme, URI obbligatorio, utente con `useradd` o `adduser` di BusyBox,
  servizio OpenRC con lanciatore che termina gli Asterisk orfani; test con MongoDB 8 in un
  container separato con autenticazione. (4) `3a03460`..`57a6378`: matrice di quattordici
  sistemi (`packaging/test/systems.txt`), 28 esecuzioni su 28 verdi (350/359 verifiche su
  systemd, 340/349 su OpenRC, 351/360 su Arch), `install-test-matrix.sh`. (5) `067151a`:
  release a sei file (`SHA256SUMS` con cinque voci), `release.yml` a sei job con
  `matrix-setup` e `install-test` per sistema senza secret. (6) guida `docs/mongodb.md`,
  README, ADR-0001 (correzione 2026-10-06), note di superamento nelle spec dei pezzi 1-3,
  questo stato. Testato: suite 354 test passati, 0 falliti; clippy e fmt puliti (nessun `src/`
  cambiato). Non provato: SELinux, macchine vere, OpenRC fuori da Alpine, TLS di Asterisk senza
  CA esplicita fuori dallo smoke, MongoDB con TLS o replica set, workflow su GitHub (elenchi in
  `packaging/README.md`, `asterisk-build/README.md`, `docs/mongodb.md`).

- **UI web di Fase 0** (branch `feat/phase0-ui`, base `c0158e0`; spec
  `docs/superpowers/specs/2026-10-16-phase0-ui-design.md`, piano
  `docs/superpowers/plans/2026-10-16-phase0-ui.md`): otto task con subagent-driven-development
  (dettaglio in JOURNAL, 2026-10-16). `yggdrasil-ui` in Leptos 0.8 con componenti rust-ui, tema
  invariato, Inter; sito costruito in container e incorporato nel binario musl; guscio, login
  e logout di tenant e piattaforma, dashboard (Asterisk e MongoDB), 403/404/503, wizard in
  Leptos; modulo ACL `Stato`, guardia con inventario e sonda delle server function, controllo
  d'origine sui POST. Test di installazione con la UI (sezione 16b) sulla matrice ridotta.
  Suite 478 test passati, 0 falliti; fmt e clippy puliti; matrice ridotta 4 esecuzioni su 4 verdi
  (debian-12 378/387, alpine-3.22 379/388; la prima debian-12 `explicit` fallita nella sonda
  della sezione 20 con l'host carico, ripetuta verde). Corretto nel Task 8 (`3c5bebf`): la
  dashboard servita dal binario si interrompeva in streaming (panic in `on_cleanup` sul runtime
  multi-thread). Scostamenti dalla spec nella sua ultima sezione. Dopo la review finale e la
  fix-wave finale (2026-10-16, 13 commit): suite 487 test passati, 0 falliti; fmt e clippy
  puliti; `build-site.sh` verde; test di installazione non rieseguito (script di installazione
  e test invariati).

- **Fase 1, pezzo 1: chiamate end-to-end** (branch `feat/phase1-calls`, base `60c866e`; piano
  `docs/superpowers/plans/2026-10-17-phase1-calls.md`): sette task con
  subagent-driven-development (dettaglio in JOURNAL, 2026-10-17). Rotte in uscita e in entrata
  (modello, migrazioni, API REST, modulo RBAC `Routes`), trunk `ip` accanto a `registration`,
  CallerID in uscita; configurazione con identificazione `line,username,ip`, UDP e TCP,
  `alaw,ulaw`, `direct_media = no`; reload via ARI senza riavvio; chiamate attive da eventi ARI
  (`/{tenant}/calls/active`, `/platform/calls/active`, modulo `ActiveCalls`). Test di
  installazione con chiamate reali SIPp (sezione 16c, 86 verifiche): matrice ridotta 4 su 4
  verde. Scostamenti dalla spec nella sua ultima sezione.

- **Fase 1, pezzo 2: pagine di gestione e trunk IP dalla piattaforma** (branch
  `feat/phase1-ui-pages`, base `5977e7b`; piano
  `docs/superpowers/plans/2026-10-18-phase1-ui-pages.md`): otto task con
  subagent-driven-development (dettaglio in JOURNAL, 2026-10-24). Strato di servizio condiviso
  fra REST e server function (risposte REST invariate salvo i campi d'approvazione `approval`/`rejection_reason` in
  lettura, il nome riservato `new` (ora anche per interni e code) e il 409 `Modified` su un PUT
  in corsa); pagine `/{tenant}/admin/{extensions,queues,trunks,
  outbound-routes,inbound-routes}` (elenco, `/new`, dettaglio), `/{tenant}/admin/calls`,
  dashboard con conteggi; `/platform/admin/trunks` (approva, rifiuta, revoca) e
  `/platform/admin/calls`. Trunk `ip` in attesa finché la piattaforma non li approva (non
  instradano). Review finale e fix-wave finale fatte (2026-10-24: collegamenti al dettaglio solo
  con `Lettura`, `new` riservato anche per interni e code, blocchi dell'eliminazione e
  messaggio `InUse` filtrati per permesso, password del trunk oscurata in `Debug`). Suite
  733 passati, 0 falliti; fmt e clippy puliti; test di installazione (16c con
  l'approvazione, 16d nuova) verde su debian-12 e alpine-3.22, explicit e rendered, sul codice
  di `182d5c9` (non rieseguito dopo la fix-wave). Merge fast-forward in `develop` eseguito il
  2026-10-29 (HEAD `4a53ea8`).

- **Fase 1, pezzo 3: TUI di amministrazione** (branch `feat/phase1-tui`, base `bc54901`; piano
  `docs/superpowers/plans/2026-10-29-phase1-tui.md`): sette task con
  subagent-driven-development (dettaglio in JOURNAL, 2026-10-29). Arresto e avvio di Asterisk
  su comando dell'operatore (`StoppedByOperator`), log di Asterisk su file con rotazione a 10
  MiB; protocollo e canale locale su socket Unix (`/run/yggdrasil/tui.sock`, solo root e
  `yggdrasil`) che riusa le funzioni della web; client, gestione del servizio, sottocomando
  `yggdrasil tui` con `--raw` e `--logs`; interfaccia ratatui con tutte le sezioni della web,
  log in tempo reale, avvio e arresto. Packaging: `RuntimeDirectory=` e `checkpath`. Test di
  installazione con la sezione 16e (TUI) e controlli a servizio riavviato e fermo. Fix-wave della
  review finale applicata. Suite 912
  passati, 0 falliti; fmt, clippy e shellcheck puliti; test di installazione verde su debian-12 (617 / 626) e alpine-3.22 (618 / 627), explicit e rendered. Scostamenti dalla spec
  nella sua ultima sezione. Merge fast-forward in `develop` eseguito il 2026-10-30 (HEAD `aeac8db`).

- **Fase 1, pezzo 4: registro chiamate** (branch `feat/phase1-cdr`, base `19580ee`; piano
  `docs/superpowers/plans/2026-10-30-phase1-cdr.md`): dieci task con
  subagent-driven-development (dettaglio in JOURNAL, 2026-10-30). Record per chiamata nel database
  del tenant (collezione `cdr`, TTL configurabile, default 3 mesi) dagli eventi ARI raggruppati per
  `linkedid` e dai marcatori `UserEvent` del dialplan, con il percorso dei passaggi; collettore puro
  e scrittore asincrono nel servizio; censura dei numeri esterni senza `PersonalData: Lettura` e
  del nome esterno per impostazione, applicata nello strato di servizio; pagine
  `/{tenant}/admin/cdr` e `/{tenant}/admin/settings`, sezioni "CDR" e "Impostazioni" della TUI.
  Test di installazione con la sezione 16f (coda, trasferimento cieco via `REFER`, chiamate
  annullate, web e TUI, censurati e completi): il primo confronto con Asterisk 22.11 reale ha
  corretto il CANCEL del chiamante (causa 127, ora "Non risposta"), la causa delle chiamate in
  entrata (exten `h` del dialplan) e il chiamato "s" delle chiamate senza numero. Suite 1027
  passati, 0 falliti; fmt, clippy e shellcheck puliti; matrice ridotta verde. Scostamenti dalla
  spec nella sua ultima sezione. Merge in `develop` non ancora eseguito.

- **Rifacimento della UI web con rust-ui** (branch `feature/ui-rust-ui`, base `b9ea5b9`,
  merge-base con `develop` `91f0e7f`; piano `docs/superpowers/plans/2026-10-31-ui-rust-ui.md`):
  undici task con subagent-driven-development (dettaglio in JOURNAL, 2026-11-01), dopo che
  l'utente ha bocciato la UI della demo. Componenti installati dal registro Leptos con
  `packaging/ui/rust-ui-add.sh` e lock con sha256 (modifiche locali dichiarate); shell dal blocco
  `sidenav07` (sidebar a tutta altezza riducibile alle icone, gruppi, menu utente, breadcrumb,
  Sheet su mobile), login/setup/errori dal blocco `login03`; tutte le liste con Data Grid, pagine
  di modifica dedicate con Salva e Annulla in alto, toast Sonner; registro chiamate con linea del
  tempo verticale e diagramma di Gantt (bozza approvata), vista del percorso predefinita del
  tenant e scelta personale dal menu utente; guardia sui controlli grezzi; demo con dati
  d'esempio e screenshot automatici. Tema invariato, TUI intoccata. Verifica visiva di tutte le
  pagine (chiaro/scuro, 1440/390) con correzioni; suite 1125 passati, 0 falliti, 7 ignorati;
  clippy pulito; test di installazione explicit verde su debian-12 (681) e alpine-3.22 (682).
  WASM da 3,48 a 4,34 MB, binario da 85,5 a 100,0 MB. Scostamenti dalla spec nella sua ultima
  sezione. Merge in `develop` non ancora eseguito.

## PROSSIMA AZIONE CONCRETA
Fase 3, pezzo 2 (catalogo dei modelli e tasti programmabili; spec
`docs/superpowers/specs/2026-12-05-phase3-catalog-keys-design.md`, piano
`docs/superpowers/plans/2026-12-05-phase3-catalog-keys.md`) completato sul branch
`feat/phase3-catalog-keys` il 2026-12-05: quindici task e la prova end-to-end (sezione 16p),
verde su debian-12 (2733 verifiche, 161 della 16p) e alpine-3.22 (2734 verifiche, 161 della
16p). La prova non ha trovato difetti del prodotto; il `SUBSCRIBE` di un telefono e di una
postazione arriva agli hint di un interno e di uno slot. Revisione finale su opus: «pronto con correzioni», 2 Important e nessun Critical; corretti
nell'ondata finale (test a due tenant sull'isolamento BLF; «Personalizza partendo dal modello»
copia solo i tasti validi per il telefono e segnala gli altri; scelta del modo dei tasti con i
componenti rust-ui), confermati da una re-review mirata. Unito in `develop` il 2026-12-05 con un
fast-forward, senza push. Minori rimandati alla Fase 11 (registro in
`.superpowers/archive/2026-12-05-phase3-catalog-keys-final-review.md`). Limiti dichiarati: nessun telefono fisico (prova a mano di tasti, BLF e DECT nel report
del mattino se l'utente ha uno dei modelli); le parti **[ASSUNZIONE]** del Task 1 (chiavi
Fanvil, parametri Gigaset, file comune del W80B, indici delle lingue Poly) vanno confermate su
hardware. Poi il pezzo 3 della Fase 3.

Pezzo 1 della Fase 3, per riferimento:
Fase 3, pezzo 1 (telefoni e provisioning HTTPS; spec
`docs/superpowers/specs/2026-12-04-phase3-provisioning-design.md`, piano
`docs/superpowers/plans/2026-12-04-phase3-provisioning.md`) completato sul branch
`feat/phase3-provisioning` il 2026-12-04: undici task e la prova end-to-end (sezione 16o), verde
su debian-12 (2572 verifiche, 194 della 16o) e alpine-3.22 (2573 verifiche, 194
della 16o). La prova ha trovato un difetto, corretto con un test: abbassare i «Telefoni
registrabili» sotto i telefoni assegnati dava 500 invece di 409 (JOURNAL del 2026-12-04).
Prossimo: l'ondata di correzioni finale prima del merge in `develop` (i due rilievi Important
del Task 9 rimandati: select resettati in `PhoneFields` dopo un errore, `Debug` derivato su
`ProvisioningSettingsView` e `ProvisioningView` con URL e token; i minori del registro SDD), poi
la revisione finale e il merge. Limite dichiarato: nessun telefono fisico provato; se l'utente
ha un Yealink o uno Snom, una prova a mano va nel report del mattino. Poi il pezzo 2 (catalogo
dei modelli e tasti programmabili, sezione 16p).

Pezzo 8 della Fase 2, per riferimento:
Fase 2, pezzo 8 (backup e ripristino: archivio cifrato con `age` post-quantistico, backup
manuale, pianificato e «prima del ripristino», ripristino di un tenant a caldo e completo a
freddo da riga di comando, chiave di recupero, controllo 13 di `check-security`; REST, web e
TUI; spec `docs/superpowers/specs/2026-12-02-phase2-backup-design.md`, piano
`docs/superpowers/plans/2026-12-02-phase2-backup.md`) completato sul branch
`feat/phase2-backup` il 2026-12-04. I backup interni sono opzionali e spenti di default
(richiesta dell'utente): da spenti non nascono cartella né chiave e `check-security` dà `ok`.
La prova 16n ha trovato un difetto, corretto con test: il ripristino completo non ricreava gli
indici delle collezioni escluse dal backup (JOURNAL del 2026-12-04). Prova end-to-end verde su
debian-12 (2378 verifiche) e alpine-3.22 (2379; il primo giro su alpine si è fermato nella 16l sul
«bip al chiamante», lo stesso difetto intermittente del pezzo 7). **Unito in `develop` il 2026-12-04.** La Fase 2 è chiusa; prossimo: Fase 3 (provisioning e rubriche). Backlog: 8 errori clippy `too_many_arguments`
preesistenti in `yggdrasil-ui/src/server/*`, richiesta appesa se una pagina va in panico nel
rendering lato server.

Pezzo 7, per riferimento:
Fase 2, pezzo 7 (sicurezza: firewall applicativo con reti fidate e bloccate, accesso per
servizio, rilevamento delle intrusioni dal `security.log` di Asterisk e dai login web, blocchi
automatici e manuali nell'ACL SIP e nel firewall HTTP, «Reti ammesse» per interno, audit di
piattaforma, `yggdrasil check-security`; REST, web e TUI; spec
`docs/superpowers/specs/2026-12-01-phase2-security-design.md`, piano
`docs/superpowers/plans/2026-12-01-phase2-security.md`) completato sul branch
`feat/phase2-security` il 2026-12-02. Dieci task con review e la prova end-to-end (sezione
16m), verde su debian-12 (2217 verifiche, 164 della 16m) e alpine-3.22 (2218 verifiche, 164 della 16m).

La prova ha trovato un difetto, corretto con un test (JOURNAL del 2026-12-02): un trunk
cancellato, rifiutato o revocato restava fidato fino al giro DNS dei 10 minuti.

Scelte del piano e scostamenti (spec, «Scostamenti decisi in esecuzione»):
- l'ACL globale (`[ygg-firewall] type = acl`) risponde 403 senza sfida e non scrive eventi;
- password errata = `ChallengeResponseFailed`; «Reti ammesse» = 401 con `FailedACL`, due per
  tentativo, contati per `sip_password`;
- `security.log` creato 0600 dal supervisore e ruotato come `asterisk.log`;
- `X-Forwarded-For` da un proxy fidato con una voce illeggibile: 403 (si chiude per default).

La revisione finale ha trovato un'iniezione nel log di sicurezza, confermata su Asterisk reale
e corretta (JOURNAL del 2026-12-02, «correzioni della revisione finale»): `security.log` ora è
nel formato `[json]` e l'IP è l'ultima `RemoteAddress`. Corretti anche l'avviso all'avvio per
il proxy remoto senza `trusted_proxies` e sette rilievi minori.

Limiti dichiarati: le richieste respinte dall'ACL globale non compaiono fra gli eventi; le
righe di `security.log` scritte fra copia e svuotamento si perdono; `behind_proxy` è provato
con richieste da 127.0.0.1, non con un proxy vero; un telefono legittimo spostato fuori dalle
reti ammesse si blocca dopo circa 3 tentativi; i trunk di un tenant sospeso restano fidati
nelle zone HTTP fino al giro DNS (al massimo 10 min), mentre l'ACL generata li esclude subito;
l'audit di piattaforma non ha ancora un limite di conservazione (Fase 11); il parser di
`security.log` si basa sulla prova su Asterisk 22.11: rifare `spike-security/run.sh inject` a
ogni aggiornamento di Asterisk.

Dopo le correzioni della revisione finale la prova end-to-end è verde su debian-12 (2227
verifiche, 174 della 16m) e alpine-3.22 (2228, 174).

**Unito in `develop` il 2026-12-02.** Prossimo: backup e restore (catalogo §11).

Storico (pezzo 6):
Fase 2, pezzo 6 (registrazioni ed esportazione del registro chiamate; spec
`docs/superpowers/specs/2026-11-30-phase2-recordings-design.md`) completato sul branch
`feat/phase2-recordings` il 2026-12-01. Dieci task con review e la prova end-to-end (sezione
16l), verde su debian-12 (2053 verifiche, 317 della 16l) e alpine-3.22 (2054 verifiche, 317 della 16l).

La prova ha corretto tre difetti, descritti nel JOURNAL del 2026-12-01:
- due tratti del tasto `*1` davano un solo passo `recording`;
- il tasto negato da una regola lasciava un passo «tasto» senza file;
- i metadati potevano avere la dimensione di un file che `MixMonitor` non aveva ancora chiuso.

Limiti dichiarati:
- lo stop della registrazione di una sala che si svuota dipende da una gara con Asterisk, che
  la chiude da sé; lo stop con il nome codificato è provato con ARI;
- `RecordingFinished` contro la guardia di 10 s si distingue solo dal tempo di raccolta;
- due avvii di `*1` nello stesso secondo nella stessa chiamata (un arresto e un nuovo avvio
  rapidi, oppure chiamante e chiamato insieme) scrivono lo stesso file in `spool/monitor`: il
  primo tratto si perde o due `MixMonitor` scrivono lo stesso file (scostamento 4 della spec).

Review finale whole-branch fatta il 2026-12-01, con un'ondata di correzioni: scrittore del
registro che non aspetta i file in serie, pulizia degli spool dopo 24 ore, audit della TUI con
l'id dell'utente, conferma della conservazione per i giorni mostrati, ricerca degli orfani
dalle date più vecchie, numero cercato fuori dall'audit dell'esportazione.

Backlog per la Fase 11 (dal pezzo 6):
- nome per avvio dei tratti del tasto (`applicationmap` con `MixMonitor`, per esempio
  `${EPOCH}`, `${UNIQUEID}` e un contatore), da provare su Asterisk: chiude il limite dei due
  `*1` nello stesso secondo;
- flake della prova end-to-end su alpine-3.22, in sezioni non toccate dal pezzo 6: la
  registrazione SIP della 16j (REGISTER) e la sincronizzazione della coda «entro 40 s» della
  16i. Da indagare e rendere stabili.

**Unito in `develop` il 2026-12-01.** Prossimo: sicurezza (catalogo §9), poi backup (§11).

Storico (pezzo 5):
Fase 2, pezzo 5 (segreteria nativa e conferenze via ARI) unito in `develop` il 2026-11-30
(fast-forward, HEAD `a5fd4e5`), dopo la review finale. Il testo che segue è quello del
completamento sul branch.
Fase 2, pezzo 5 (segreteria nativa e conferenze via ARI; spec
`docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`) completato sul branch
`feat/phase2-voicemail-conf` il 2026-11-26. Ci sono undici task con review e la prova end-to-end
(sezione 16k), verde su debian-12 (1736 verifiche) e alpine-3.22 (1737).

La prova ha corretto due difetti, descritti nel JOURNAL del 2026-11-26:
- lo squillo dell'interno non aveva un tempo massimo e la casella non prendeva le chiamate
  senza risposta. Ora sono 20 s;
- le riproduzioni ARI con più audio facevano sentire solo l'ultimo.

Limiti dichiarati:
- un invio con STARTTLS riuscito non è provato: `lettre` accetta solo le radici
  `webpki-roots`;
- il silenziato in sala è verificato sulla vista dal vivo e non sull'audio;
- le opzioni «occupato» e «non registrato» dell'interno non sono esposte in REST né nel
  pannello.

**Non è ancora unito in `develop`.** Prossimo: review finale whole-branch e merge locale in
`develop`.

Storico (pezzo 4):
Fase 2, pezzo 4 (servizi di chiamata: parcheggio, paging, filtro segretaria via ARI; spec
`docs/superpowers/specs/2026-11-24-phase2-call-services-design.md`) completato sul branch
`feat/phase2-call-services` il 2026-11-25: tredici task con review e la prova end-to-end
(sezione 16j) verde su debian-12 (1405 verifiche) e alpine-3.22 (1406). La prova ha corretto due
difetti del registro chiamate (squilli dei telefoni del paging e della gamba `Local` delle
segretarie). Limiti dichiarati: risposta automatica provata sulle intestazioni SIP e non su
telefoni fisici; silenzio dei membri `one_way` non osservato; numero di gruppo o slot mostrato
come esterno nel registro (a backlog). **Non è ancora unito in `develop`.** Prossimo: review
finale whole-branch e merge locale in `develop`.

Storico (pezzo 3):
Fase 2, pezzo 3 (applicazioni di chiamata) completato sul branch `feat/phase2-call-apps` il
2026-11-22: undici task con review, prova end-to-end SIPp (sezione 16i) verde su debian-12 e
alpine-3.22. **Non è ancora unito in `develop`.** Prossimo: review finale whole-branch e merge
locale in `develop` (regola dell'utente). Prima del primo tag: avviso MPL-2.0 dentro il tarball
(M9 nel JOURNAL del 2026-11-22, con gli altri minori per la Fase 11). Poi pezzo 4 (parcheggio,
paging, filtro segretaria), dal brainstorming.

Demo `yggdrasil-demo` aggiornata il 2026-11-22 senza reset e senza cancellare dati, e lasciata
accesa (prima era ferma). Sostituiti il binario (copia in `versions/0.1.0/yggdrasil.prima-task11`)
e Asterisk 22.11 con il tarball che ha i suoni italiani (il precedente spostato in
`/var/lib/yggdrasil/asterisk/versioni-prima-task11/`). Copie sull'host in
`packaging/dist/demo-backup-task11/`: binario, dump di MongoDB, AstDB e audio, vecchio tarball.
La migrazione 8 aveva già trasformato il cellulare «dopo 15 s» di 101 in un follow-me (squillo
iniziale 15 s, un passo esterno), e il seed lo conserva. `run-demo.sh seed` è girato due volte:
ha aggiunto l'interno 105 e ha **riscritto** le impostazioni della coda 800, le regole di
`centralino` (ufficio → IVR `menu`) e il follow-me di 103. IVR `menu`, ring group `commerciale` e
audio `benvenuto` c'erano già e sono rimasti com'erano. Il follow-me di 101 mostra l'avviso R7:
il trunk non accetta numeri altrui e la rotta non ha un CallerID.

Controllo visivo della demo (2026-11-22), guardate una per una in chiaro e scuro, a 1440 e 390
(4 combinazioni per pagina): Audio (elenco e dettaglio `benvenuto`), IVR (elenco e `menu`), ring
group (elenco e `commerciale`), coda 800 con gli operatori, interno 101 (follow-me e «Può
registrare audio»), rotta in entrata `centralino` con le regole orarie. La rotta in entrata con
regole **e** avviso R7 non esiste nei dati della demo: guardata nelle 4 combinazioni su una demo
usa-e-getta, poi rimossa. Elenchi IVR e ring group e coda 800 sono riguardati dopo la correzione
`12a58f0`; le altre pagine sono state guardate sul binario precedente, che per loro non cambia.
Nessuna pagina ha scroll orizzontale a 390. **Non guardati:** pagine di creazione («nuovo»), altri
interni e altre code, stati con una chiamata in corso o un operatore in pausa, toast su questo
binario. Dalla prova: la scheda «Operatori autorizzati» era vuota per chi vede gli interni e i
riepiloghi dicevano «1 opzioni» e «1 membri», corretti in `12a58f0`. Binario della demo aggiornato
a `12a58f0` (copia in `versions/0.1.0/yggdrasil.prima-task11-r2`), dati invariati (`dbHash` uguale
su interni, code, IVR, ring group, audio, rotte, trunk e registro); demo lasciata accesa.

Storico (pezzo 2 della Fase 2):
Fase 2, pezzo 2 (instradamento) completato sul branch `feat/phase2-routing` il 2026-11-16: nove
task con review, prova end-to-end SIPp (sezione 16h, terzo container SIPp) verde su debian-12 e
alpine-3.22, due difetti corretti dalla prova (tzdata fra i requisiti di `install.sh`;
conservazione del registro senza `collMod`, che con l'utente `readWriteAnyDatabase` faceva
fallire ogni salvataggio delle impostazioni), demo aggiornata. Prossimo: review finale
whole-branch e merge locale in `develop` (regola dell'utente), poi pezzo 3 (applicazioni di
chiamata), dal brainstorming. Minori rinviati nel JOURNAL del 2026-11-16 (backlog della Fase 11).

Storico (pezzo 1 della Fase 2):
Fase 2, pezzo 1 (interni avanzati) completato sul branch `feat/phase2-extensions` il 2026-11-09:
sette task con review, prova end-to-end SIPp (sezione 16g) verde su debian-12 e alpine-3.22,
demo aggiornata. Prossimo: review finale whole-branch e merge locale in `develop` (regola
dell'utente), poi pezzo 2 (instradamento: condizioni orarie, festività, failover multi-trunk),
dal brainstorming. Minori rinviati nel JOURNAL del 2026-11-09 (backlog della Fase 11).

Storico (rifacimento UI):
Rifacimento della UI web con rust-ui completato sul branch `feature/ui-rust-ui` (2026-11-01):
verifica visiva, misure, test di installazione, review finale e correzioni fatti; merge
fast-forward in `develop` il 2026-11-01 (HEAD `702def0`, nessun push). L'utente controlla la UI
nel browser e poi la TUI. Minori rinviati nel JOURNAL del 2026-11-01 (backlog della Fase 11). Poi Fase 2,
dal brainstorming.

Storico (pezzo 4 e demo):
Fase 1 chiusa: pezzo 4 (registro chiamate) con review finale whole-branch e fix-wave fatte,
merge fast-forward di `feat/phase1-cdr` in `develop` eseguito il 2026-10-30 (HEAD `11c01ff`,
nessun push); worktree e branch rimossi. Minori e due punti parcheggiati della review finale nel
JOURNAL del 2026-10-30 (backlog della Fase 11). Prossimo passo, chiesto dall'utente il
2026-10-30: script di sviluppo in Docker per lanciare Yggdrasil in locale e vedere la UI
(proxy httpd locale `yggdrasil.local` verso 127.0.0.1:8090; la 8080 è di Webmin). Poi Fase 2,
dal brainstorming.

Storico (pezzo 3):
Fase 1, pezzo 3 (TUI) chiuso: review finale whole-branch e fix-wave fatte, merge fast-forward di
`feat/phase1-tui` in `develop` eseguito il 2026-10-30 (HEAD `aeac8db`, nessun push); worktree e
branch rimossi. Minori aperti nel JOURNAL del 2026-10-29 (backlog della Fase 11). Prossimo passo:
Fase 1, pezzo 4 (CDR in MongoDB per tenant, ricerca, visibile in web e TUI; decisione 5 della spec
della TUI), poi la Fase 1 è completa.

Storico (pezzo 2):
Fase 1, pezzo 2 chiuso: merge fast-forward di `feat/phase1-ui-pages` in `develop` eseguito il
2026-10-29 (HEAD `4a53ea8`, nessun push); worktree e branch rimossi. Prossimo passo: pezzo 3
(TUI), dal brainstorming. Minori ancora aperti (non presi dalla fix-wave) in JOURNAL del
2026-10-24; sono backlog della Fase 11. Regola dell'utente: a fine branch merge sempre locale su
`develop`.

Storico (pezzo 1):
Fase 1, pezzo 1 chiuso: merge fast-forward di `feat/phase1-calls` in `develop` eseguito il
2026-10-18 (HEAD `8284150`, nessun push); worktree e branch rimossi. Verifiche del controllore
prima del merge: suite 583 passati, fmt e clippy verdi; matrice ridotta 4/4 verde dal fix-wave.
Prossimo passo: pezzo 2 (pagine UI di interni, trunk e rotte), dal brainstorming.

Decisione dell'utente (2026-10-18): i trunk `ip` (riconosciuti dal solo indirizzo, senza
autenticazione) vanno creati o approvati solo dalla piattaforma; si fa nel pezzo 2 della Fase 1.
Oggi li crea qualunque tenant con `Trunks: Scrittura` e chi crea per primo un trunk `ip` su un IP
se lo prende (409 agli altri).

Fix-wave finale del pezzo 1 (fatta, 2026-10-17): C1 (numero composto e CallerID filtrati con
`FILTER` negli argomenti del dialplan: con `&` un interno chiamava endpoint di altri tenant),
I1 (tenant di un canale dall'endpoint, non dal prefisso più lungo), I2 (context
`tenant-{slug}-out_{n}`), I3 (trunk `ip` solo con un IP letterale), I4 (`rtp_symmetric`,
`force_rport`, `rewrite_contact` sugli interni), `rtp_timeout` 120/600 su interni e trunk,
T3-M2 (validazione prima del controllo degli host), T3-M7, T4-M-b, T5-M2
(`ChannelCallerId`), codice esatto 401 nel test di T6, T7-M1/M2/M3 (404 esatto, conteggio
degli INVITE provato positivo e fallito se il file manca, negativi di frode via trunk `ip` e
di C1 con SIPp). Dettagli: `.superpowers/sdd/2026-10-17-phase1-calls/final-fixwave-report.md`.

Backlog per la Fase 11 (minori della Fase 1, pezzo 1, non presi dalla fix-wave): M1 pattern
`_.` e `_!` delle rotte in uscita prendono anche `h`, `i`, `t`; M2 il 409 sull'host di un
trunk `ip` rivela a un tenant che un altro tenant usa quell'host (oracolo); M3 slug legacy che
oggi sono riservati bloccano l'avvio; T2-M-a hostname e IP a cui risolve non riconosciuti come
stesso host; T2-M-b IPv6 con zone id confrontato in minuscolo; T2-M-c trunk `ip` su un host
condiviso senza chiamate in entrata (documentare in README/UI); T3-M3 PUT di un trunk bloccato
da un conflitto preesistente anche senza cambiare host; T3-M4 scansione di tutti i trunk con le
password (proiettare) e slug legacy riservato → 500; T3-M5 CallerID e nome dell'interno in due
update separati; T3-M6 helper `non_empty` duplicato; inventario REST che verifica le
dichiarazioni e non il `route_layer`; T4-M-a `EXIT_GRACE` non coperta da test; T4-M-c test
degli health check sensibile ai tempi; T4-M-d reload bloccato che trattiene il supervisor fino
a 30 s; T5-M3 `since_unix` di ripiego instabile; T5-M4 niente `Unavailable` allo shutdown;
T5-M5 canali `Local/`; T5-M6 test mancanti degli eventi (backoff, JSON malformato, shutdown nel
backoff, evento prima dell'istantanea); T6-M3 warn rumorosi all'avvio degli eventi; lettura di
tutta la collezione `tenants` per richiesta; T7-M4 `run.sh stop` sempre 0; T7-M5 pausa fissa
di 8 s nel registrar; T7-M6 password SIP in chiaro nel file del relay e negli argomenti di
`docker exec`; T7-M7 pin di `sip-tester` su un mirror vivo; `sip_ports_of` non verifica
`0.0.0.0`; nel test di installazione niente RTP, niente chiamata su TCP, niente NAT reale;
`update_trunk` (API di Fase 0, usata solo dai test) può dare un nome a un trunk `ip`
esistente (la generazione lo salta).

Storico (Fase 0):
Fase 0 chiusa: merge fast-forward di `feat/phase0-ui` in `develop` eseguito il 2026-10-16 dopo
conferma dell'utente (HEAD `06b0254`, nessun push); worktree e branch rimossi. Verifiche del
controllore prima del merge: build-release.sh verde, matrice ridotta 4/4 verde (debian-12 e
alpine-3.22, explicit e rendered), suite 488 passati. Prossimo passo: Fase 1 (MVP telefonico,
chiamate base end-to-end, più la TUI), a partire dal brainstorming.

Confermato dall'utente il 2026-10-16 insieme al merge (decisione T8-M5): la verifica end-to-end di una chiamata (kickoff §8,
registrazione SIP su un Asterisk reale) è rinviata alla Fase 1, che è l'MVP telefonico; l'uscita
di Fase 0 del kickoff §15 (bootstrap con Asterisk, UI temata, 403 senza permesso) è provata dal
test di installazione.

Fix-wave finale del branch (fatta, 2026-10-16): N1 (la sessione di piattaforma vale solo se
l'amministratore esiste ancora), migrazioni ACL (`Stato`) applicate a ogni tenant (attivi e
sospesi) all'avvio in modalità normale, con arresto dell'avvio se falliscono, T2-M1
(`build-site.sh` con il repository in sola lettura), T2-M3 (`site_root` esplicito), T2-M4
(`build.rs` rifiuta asset vuoti), T3-M1 (`Installing` provato), T3-M3 (attese su condizione nel
test di `Restarting`), T6-N2 (sonda `Tenant` con il cookie di un altro tenant con permesso
pieno), T7-M1 (GET storici del wizard → 303 `/setup`), T7-M2 (`POST /setup/config` con il
marcatore `SetupMode`, POST del wizard 404 in modalità normale), T7-M4 (in modalità setup solo
`Host` IP o `localhost`), T7-M8 (`crypto.getRandomValues` al posto di `Math.random()`), T8-M1
(timeout di 30 s per risposta nel test multi-thread), T8-M6 e N2 (documenti). Dettagli e
verifiche: `.superpowers/sdd/2026-10-16-phase0-ui/final-fixwave-report.md`.

Backlog per la Fase 11 (regola dell'utente del 2026-10-16, minori di review della UI non presi
dalla fix-wave): T1-M1 (dimensione del CSS misurata sul build precedente), T1-M6 (test SSR
senza verifica di tema/Inter e senza mutazioni per "Yggdrasil PBX" e URL esterni), ramo "file
mancante" e trap di `build-site.sh` non provati, clippy per `wasm32` mai eseguito; T2-M5
(warning `dropping unsupported crate type cdylib` nella build musl, accettabile); T3-M2 (nessun
test per `last_health_ok = Some(false)`, `Restarting` da health check, shutdown in backoff);
T3-M4 (`last_health_ok` conserva il valore del processo precedente allo spawn); errore BSON
incapsulato come `DbError::Connection` in `crates/yggdrasil-acl/src/seed.rs`; T4-M2 (fallback
404 HTML anche sui percorsi API sconosciuti); T4-M3 (la sonda POST-only darebbe una violazione
falsa su una server function GET); T5-M5 (un nuovo login non invalida la sessione precedente
del cookie fino al TTL); GET sugli endpoint `/api/*_logout` non provato (atteso 405); T5-N2 (il
controllo d'origine non confronta lo schema http/https); T5-N3 (un futuro form protetto che
riceve 403 manda al login con "Accesso negato"); T7-M3 (ramo 403 di `ui_guard` legato al
wizard per stato HTTP, non per `UiAccess::SetupMode`); T7-M5 (corsa fra POST concorrenti ai
passi 1-2, mutex del wizard); T7-M6 (password in strutture con `Debug` derivato); T7-M7 (passo
3 senza JS: rispondere 200 con l'esito invece del redirect); T7-M9 (percorsi delle server
function del wizard scritti tre volte); T7-M10 (test del passo 3 in modalità normale verifica
solo 403); T8-M2 (nessun divieto in `clippy.toml` per `StoredValue::new_local`); T8-M3
(verifica grant-stato=0 tautologica nel test di installazione); T8-M4 (`Location` del login di
`senzastato` non verificata); N3 (un downgrade a un binario senza `Module::Stato` richiede
prima `rollback_to` alla versione 1 delle migrazioni ACL con il binario nuovo: da scrivere nel
README di packaging); sidebar nascosta sotto `md` senza menu alternativo; nei test, con un
router nuovo per ogni richiesta costruiti in parallelo su runtime multi-thread alcune risposte
della dashboard restano bloccate (mai con un router condiviso, come nel binario; causa non
individuata); polling, `on_cleanup` e idratazione mai provati in un browser; CI su GitHub mai
eseguita con la UI (tempi del gate stimati); matrice completa di installazione con la UI
(provati solo debian-12 e alpine-3.22). Chiusi: T1-M4 (le dipendenze `tw_merge`, `icons`,
`leptos_ui` sono usate dai componenti), dal Task 8 T5-N1 (`Host` conservato dal proxy, scritto
in `packaging/README.md`) e `build-release.sh` intero con il sito (eseguito, `readelf` verde).

Precedente (2026-10-16):
Roadmap ricostruita dal kickoff (`docs/kickoff.md`, `docs/roadmap.md`, 2026-10-16). Decisione
dell'utente: sviluppo spedito fase per fase fino alla Fase 11; tutto il backlog si chiude solo
nella Fase 11, poi il primo rilascio. Prossimo pezzo: chiusura della Fase 0 con la UI
(Leptos + rust-ui + `style/theme.css`, `yggdrasil-ui` oggi vuoto), poi Fase 1 (MVP telefonico).

Pezzo 4 (installazione portabile) completato e mergiato in `develop` il 2026-10-16
(fast-forward, HEAD `c9a41ec`; worktree e branch `feat/portable-install` rimossi; nessun
push). Fix-wave finale eseguita (2026-10-15): nota sul `PATH`,
valori di `HOME`/`USER`/`LOGNAME` nella sezione 20 del test, commento della prova CA,
`install-test` del workflow con `SHA256SUMS` e versione del tag, `head` sotto `pipefail` negli
smoke di Asterisk, messaggio di build sui plugin di NSS, `IFS= read -rs` ed esempio dell'URI
che non nasce con password vuota, lanciatore OpenRC con il prefisso di Asterisk risolto
(`/var` o `/var/lib` come symlink), nomi della glibc (`GLIBC_TUNABLES`, `GCONV_PATH`,
`LOCPATH`, `MALLOC_*`, `NLSPATH`, `HOSTALIASES`, `RES_OPTIONS`) rifiutati in `yggdrasil.env`
su OpenRC, licenze e versione del tarball di Asterisk documentate. Riprovata su debian-12,
fedora-44, alpine-3.22 e arch, entrambe le modalità. Restano a backlog: T4-M4 (`docker image
rm` ignorato e nome d'immagine fisso in `install-test-matrix.sh`), T5-M2 (variabile impostata
ma vuota in `install-test.sh`), T5-M4 (prova negativa senza il tarball di Asterisk),
`yggdrasil-sign` copiato due volte in `packaging/container-build-release.sh`, minori dello
smoke di Asterisk già documentati. Backlog chiuso dal pezzo 4: MongoDB locale senza
autenticazione; `--locked` in `asterisk-build` (`build.sh` lo usa, `smoke-test.sh` non usa più
`cargo`); supporto solo Debian 12; chiave del repository MongoDB non verificata; gruppo
`yggdrasil` senza utente. Backlog nuovo: SELinux su Fedora e AlmaLinux (non provabile in
container); prestazioni dell'allocatore di musl (nessuna misura); aggiornamenti di sicurezza
delle librerie incluse nel tarball di Asterisk (solo con una nuova release, nessun
automatismo); obblighi di ridistribuzione delle licenze dei 93 pacchetti inclusi (decisione
dell'utente prima di pubblicare); sistemi eventualmente non provabili in container (macchine
vere, OpenRC fuori da Alpine, senza cgroup v2); automatismo di aggiornamento della matrice
(oggi una riga di `systems.txt` a mano); controllo degli Asterisk orfani nel supervisor,
indipendente dall'init; `patchelf` più recente (`PT_GNU_PROPERTY`, `.dynamic` fuori da
RELRO); PAM di `runuser` su Arch (`setpriv` come alternativa); TLS di Asterisk senza CA
esplicita sulla famiglia RHEL; tarball di 133 MB contro il timeout di 300 s dell'updater;
suffisso di revisione nella versione del tarball di Asterisk quando il contenuto cambia (oggi
il 22.11.0 autonomo ha la stessa versione di quello del pezzo 3, e l'updater non riscarica se
la directory della versione esiste: rimedio a mano in `packaging/README.md`, "Aggiornamento").

Packaging, pezzo 1 (build di Asterisk) e pezzo 2 (installazione e servizio systemd)
completati e mergiati in `develop`. Merge di `feat/install-systemd` eseguito il 2026-10-05
(fast-forward, HEAD `25c84a7`, nessun push); worktree e branch rimossi; artefatti in
`packaging/dist/` e `asterisk-build/dist/` (git-ignored). Pezzo 3 (CI e release) completato e
mergiato in `develop` il 2026-10-06 (fast-forward, HEAD `0edd58d`; worktree e branch
`feat/ci-release` rimossi; nessun remote, nessun push, nessun tag). Il pezzo 4,
deciso dall'utente il 2026-10-06 (`install.sh` senza MongoDB, qualsiasi distribuzione,
librerie di Asterisk nel tarball), è completato e mergiato in `develop` il 2026-10-16 (vedi
sopra). Il packaging è concluso, salvo la decisione sulle licenze e il primo
rilascio reale, che richiede azioni dell'utente: repository GitHub, coppia di chiavi di
release, `packaging/release-signing.pub.b64`, environment `release` con il secret, push dei
rami e del tag (procedura in `packaging/README.md`, sezione "Rilascio"). Backlog chiuso dal
pezzo 3: default di release vuoti di `install.sh`, gate dell'ADR senza `--test-threads=1`,
riconciliazione ADR-0001/ADR-0004. Backlog nuovo: i workflow non sono mai stati eseguiti su
GitHub (elenco di ciò che non è provato nel README); la rotazione o sostituzione della chiave
di release è manuale per le installazioni esistenti; ARM64 non supportato. Il backlog del
pezzo 2 qui sopra resta; le voci (g) e (p) sono marcate chiuse, non cancellate. Minori dell'ultima re-review di sicurezza di `install.sh`, non corretti,
a backlog: output dei comandi eseguiti come `yggdrasil` ristampato senza prefisso (un
servizio compromesso può falsificare righe di testo); chiusura dei descrittori fail-open se
`/proc/$BASHPID/fd` non è leggibile; `service-output` creato con la umask di root; nessun
timeout su `runuser` (uno SIGSTOP blocca `install.sh`); nel test, sonda dei descrittori: la fotografia
era a campione unico e non atomica (fallimenti a caso); il pezzo 3 l'ha corretta (una sola lettura
confermata da una seconda, asserzioni invariate), resta una finestra teorica dichiarata che
fallisce chiusa; verifica "directory root:root 700" non discriminante, descrittori >9 provati
solo a mano.
Passi successivi:
- merge di `feat/asterisk-build` in `develop` eseguito il 2026-10-04 (fast-forward, HEAD
  `dc5295f`, nessun push); worktree e branch rimossi. Tarball firmato e `runtime-deps.txt`
  dell'ultima build in `asterisk-build/dist/` (git-ignored); chiave di sviluppo fuori dal
  repository;
- confermato dall'utente il 2026-10-04: solo Debian 12 supportato (superato il 2026-10-06:
  pezzo 4, Linux x86_64 con systemd oppure OpenRC); lo smoke test con la
  configurazione completa di telephony era la prima voce del pezzo 2: chiusa dal test di
  installazione (`pbx_config`, `app_queue`, `res_pjsip` in esecuzione con i file generati da
  telephony), con il limite zero interni/code/trunk;
- backlog residuo NON risolto, da affrontare in piani dedicati (scope scelto dall'utente il
  2026-10-04):
  - emerso dalla review finale del tema 2, non nello scope approvato, da proporre all'utente:
    in setup mode ogni stop logga "Setup completato…" anche su SIGTERM/SIGINT (`main.rs`);
    il graceful shutdown HTTP in modalità plain non ha scadenza, a differenza di quello TLS
    (`serve.rs`); tra la registrazione dei segnali e l'avvio dei servizi lo stop attende le
    query Mongo di `load_asterisk_config` e `generate_config`; il 401 su un tenant diverso da
    quello della sessione rimuove il cookie `ygg_session`, unico per tutti i tenant, e
    disconnette l'utente dal tenant corretto (accettato dall'utente il 2026-10-04: resta a
    backlog, da rivalutare con una UI multi-tenant reale);
  - emerso dalla review finale del tema 3, non nello scope approvato: una richiesta HTTP
    cancellata tra la scrittura su MongoDB e la rigenerazione lascia la config non rigenerata
    fino al prossimo CRUD o riavvio; i temporanei dell'updater hanno nomi fissi per versione
    (da risolvere prima di un secondo chiamante di `install_from_url`); proprietario, permessi
    e symlink dei file di configurazione sostituiti con rename, da decidere con il packaging;
  - rinviato: drain delle chiamate attive allo shutdown (ADR-0004);
  - scartato: boilerplate nei test di `extensions.rs`/`trunks.rs` (estetico).
Packaging: i quattro pezzi sono scritti e mergiati; resta il primo
rilascio reale. Il criterio di uscita di Fase 0 end-to-end (una registrazione SIP su un Asterisk reale) resta
non verificato: oggi è coperto a livello di configurazione generata e, per il pezzo 1, fino
a ARI con la sola configurazione minima.

Note pregresse ancora valide: `tenant_routing = "domain"` rifiutato in CONFIG parse (non
implementato per Fase 0, solo path-based), ACME per TLS (manual cert provisioning solo).
Disciplina Superpowers obbligatoria (§11).
Uscita di Fase 0 (§15): `systemctl start yggdrasil` su macchina pulita produce un sistema in
grado di effettuare una chiamata; accesso senza permesso → 403.
