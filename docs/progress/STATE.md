# STATE

Aggiornato: 2026-09-23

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

## PROSSIMA AZIONE CONCRETA
Iniziare yggdrasil-acl (RBAC minimo funzionante): backend Axum con estrattore RBAC,
dipende da yggdrasil-db per tenant isolation e registry. In parallelo: `asterisk-supervisor`
capace di scaricare/verificare/avviare Asterisk via ARI. Disciplina Superpowers
obbligatoria (§11): brainstorm, piano scritto, esecuzione via sub-agent e TDD.
Uscita di Fase 0 (§15): `systemctl start yggdrasil` su macchina pulita produce un sistema
in grado di effettuare una chiamata; accesso senza permesso → 403.
