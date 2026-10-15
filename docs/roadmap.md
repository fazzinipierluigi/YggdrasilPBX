# Roadmap

Aggiornato: 2026-10-16

Fonte: `docs/kickoff.md` §15 (dodici fasi), con il catalogo funzionale in
`docs/feature-catalog.md` come dettaglio delle fasi 2-8. Stato reale verificato sul codice
il 2026-10-16.

## Regole decise dall'utente

- **2026-10-16**: si procede spediti con lo sviluppo, fase dopo fase, fino alla fine. Il
  backlog (minori di review, voci "a backlog" di STATE e JOURNAL) **non** si chiude fase per
  fase: si chiude tutto nella Fase 11 (Rifinitura), prima del primo rilascio. Il primo
  rilascio avviene solo dopo la Fase 11.
- Ogni fase (o pezzo di fase): brainstorming, spec, piano, esecuzione con sub-agent, review,
  merge fast-forward locale in `develop` dopo conferma dell'utente.

## Dove le decisioni successive correggono il kickoff

Le ADR in `docs/progress/DECISIONS.md` prevalgono su `docs/kickoff.md`:

- solo Linux x86_64 (systemd oppure OpenRC); nessun supporto macOS, nemmeno dev-only
  (ADR-0001, ADR-0002); ARM64 non supportato per ora;
- tag SEMVER senza prefisso `v` (ADR-0001);
- firma zipsign ed25519 obbligatoria su ogni artefatto (ADR-0001, correzione 2026-10-05);
- installazione con `install.sh` portabile; MongoDB a carico dell'utente
  (`docs/mongodb.md`; ADR-0001, correzione 2026-10-06);
- Docker usato solo come strumento di test (container MongoDB della suite, test di
  installazione su matrice di distribuzioni); il prodotto non usa container.

## Fasi

| Fase | Contenuto (kickoff §15) | Stato |
|---|---|---|
| 0 | Fondamenta: workspace, 4 ADR, RBAC minimo, Mongo, supervisor di Asterisk. Uscita: su macchina pulita `yggdrasil` si auto-bootstrappa con Asterisk, **la UI temata risponde**, un accesso senza permesso riceve 403 | Quasi chiusa: manca la UI (Leptos + rust-ui + `style/theme.css`), `yggdrasil-ui` è vuoto |
| 1 | MVP telefonico: chiamate base end-to-end | Da fare |
| 2 | Applicazioni core (catalogo §1-§5 e parti di §9-§11) | Da fare; esistono solo CRUD API di interni, trunk, code |
| 3 | Provisioning e rubriche | Da fare |
| 4 | API/WebSocket/Web CTI | Da fare |
| 5 | Instradamento dinamico e Attuatori (distinzione kickoff §0.1) | Da fare; `yggdrasil-heimdall` vuoto |
| 6 | AI Agents v1: vault, tre tipi di tool, tool di sistema, tre fasi, Agent Studio | Da fare; `yggdrasil-bifrost`, `yggdrasil-vault`, `yggdrasil-sandbox`, `muspell` vuoti |
| 7 | Contact center | Da fare |
| 8 | Servizi avanzati equivalenti a Kalliope | Da fare |
| 9 | Enterprise/operatività, self-update completo con drenaggio (ADR-0004) | Da fare; esiste la primitiva `yggdrasil-updater` |
| 10 | AI Agents v2 | Da fare |
| 11 | Rifinitura; **chiusura di tutto il backlog**; poi primo rilascio | Da fare |

TUI (`ratatui`, kickoff §4.5): l'MVP comprende le chiamate attive, quindi va dopo la Fase 1;
pianificata come pezzo della Fase 1.

## Fatto finora (Fase 0)

Workspace Cargo; ADR-0001..0004 decise; `yggdrasil-db` (database-per-tenant, migrazioni);
`yggdrasil-acl` (RBAC esplicito, breakglass); `yggdrasil-auth`; `yggdrasil-server` (wizard di
setup, login, tenant, TLS, ciclo di vita, CRUD API di interni/trunk/code);
`yggdrasil-telephony` (generazione configurazione Asterisk); `yggdrasil-asterisk-supervisor`;
`yggdrasil-ari` (solo health check); `yggdrasil-updater` (primitiva firmata); packaging
completo in quattro pezzi (build di Asterisk autonomo, `install.sh` portabile, CI e release,
test su quattordici distribuzioni).
