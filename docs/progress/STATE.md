# STATE

Aggiornato: 2026-09-26

## Fase corrente
Fase 0 — Fondamenta. Scaffolding iniziale completato (workspace Cargo, docs/progress,
CI scaffold, git con branch master/develop).

## Fatto
- Repo git inizializzato, branch `master` e `develop` creati.
- Workspace Cargo con tutti i crate previsti da §4.2 (kickoff prompt), tutti stub vuoti.
- `muspell/` come binario separato nel workspace, stub.
- `asterisk-build/` placeholder, in attesa di ADR-0001.
- `.github/workflows/release.yml` scaffold, non funzionante, in attesa di ADR-0001/ADR-0004.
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
  `BuildInfo`, `AriError`. Testato: 5 test passati (2 unit error tests + 3 client
  integration tests: invalid credentials, malformed body, valid ping).

- **yggdrasil-asterisk-supervisor**: Orchestrazione del ciclo di vita di Asterisk come
  sottoprocesso: assicura l'installazione (via `yggdrasil-updater`), genera una configurazione
  Asterisk minima e fissa, avvia il processo e lo supervisiona con health check periodico
  via `yggdrasil-ari` e restart con backoff esponenziale. L'arresto usa `SIGTERM`
  (stop immediato); lo stop "gracefully" con drenaggio chiamate arriverà col self-update
  reale del binario Asterisk (ADR-0004). Fornisce: `ensure_installed`, `generate_minimal_config`,
  `run`, `SupervisorConfig`, `BackoffConfig`, `next_delay`, `SupervisorError`. Testato:
  12 test passati (2 config + 5 asterisk_config + 3 install + 2 lifecycle, dopo il fix
  finale su versionamento e permessi file). Nota operativa: i test in `tests/lifecycle.rs`
  condividono variabili d'ambiente e vanno eseguiti con
  `cargo test -p yggdrasil-asterisk-supervisor -- --test-threads=1`.

## PROSSIMA AZIONE CONCRETA
Tutti e cinque i crate di dominio Fase 0 (yggdrasil-db, yggdrasil-acl, yggdrasil-updater,
yggdrasil-ari, yggdrasil-asterisk-supervisor) completati e testati (101 test totali nel
workspace). Prossima fase:
il wiring reale in `yggdrasil-server` — integrare i crate di dominio Fase 0 nel server,
esporre API HTTP di controllo, collegare RBAC (ACL extractor Axum) per autorizzazione,
orchestrare il ciclo di vita di Asterisk all'avvio/arresto della app. Rivedere il backlog
"yggdrasil-server" in JOURNAL.md. Disciplina Superpowers obbligatoria (§11): brainstorm,
piano scritto, esecuzione via sub-agent e TDD. Uscita di Fase 0 (§15): `systemctl start yggdrasil`
su macchina pulita produce un sistema in grado di effettuare una chiamata; accesso senza
permesso → 403.
