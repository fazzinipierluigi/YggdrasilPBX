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
`style/theme.css` creato (tema fornito dall'utente, invariato). Presentare le proposte
ADR-0001, ADR-0002, ADR-0004 (ADR-0003 già decisa) e attendere validazione utente prima
di scrivere codice applicativo (§17 punto 7 del kickoff). Ricerca completata per tutte e
tre; in attesa anche del catalogo funzionale (§7).

## Non fare finché non validato
Nessun codice applicativo di dominio (RBAC reale, client Mongo reale, ARI reale,
sandboxing reale) finché ADR-0001/0002/0004 non sono validate dall'utente.
