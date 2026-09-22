# STATE

Aggiornato: 2026-09-22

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

## PROSSIMA AZIONE CONCRETA
Tutto pronto per la validazione utente (§17 punto 7): proposte ADR-0001/0002/0004 scritte
in DECISIONS.md e presentate in chat, `docs/feature-catalog.md` ricostruito (159 righe).
FERMO qui: nessun codice applicativo finché l'utente non valida/corregge le tre ADR.
Alla validazione: aggiornare DECISIONS.md (stato PROPOSTA → DECISA) e passare a Fase 0
vera (RBAC minimo, connessione Mongo, asterisk-supervisor) via brainstorm+piano+subagent.

## Non fare finché non validato
Nessun codice applicativo di dominio (RBAC reale, client Mongo reale, ARI reale,
sandboxing reale) finché ADR-0001/0002/0004 non sono validate dall'utente.
