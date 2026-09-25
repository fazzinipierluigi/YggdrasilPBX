# STATE

Aggiornato: 2026-09-25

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

## PROSSIMA AZIONE CONCRETA
Entrambi i crate di dominio Fase 0 (yggdrasil-db e yggdrasil-acl) completati e mergiati.
Continuare con: (1) `yggdrasil-asterisk-supervisor` (indipendente da yggdrasil-acl/yggdrasil-db,
capace di scaricare/verificare/avviare Asterisk via ARI), oppure (2) il wiring reale
in `yggdrasil-server` una volta che entrambi i crate di dominio esistono pienamente —
in tal caso rivedere prima il backlog "yggdrasil-server" in JOURNAL.md (2026-09-25).
Disciplina Superpowers obbligatoria (§11): brainstorm, piano scritto, esecuzione via
sub-agent e TDD. Uscita di Fase 0 (§15): `systemctl start yggdrasil` su macchina pulita
produce un sistema in grado di effettuare una chiamata; accesso senza permesso → 403.
