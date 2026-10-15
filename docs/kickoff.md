# Yggdrasil PBX — Kickoff Prompt (Rust Edition)

> Copia del prompt di kickoff fornita dall'utente il 2026-10-16. Le decisioni successive
> registrate in `docs/progress/DECISIONS.md` (ADR e correzioni) prevalgono su questo testo dove
> divergono; la mappa delle differenze è in `docs/roadmap.md`.

> Questo prompt sostituisce integralmente ogni precedente kickoff basato su PHP/Laravel/Docker.
> È il documento che va dato in pasto al coding agent per iniziare (o riprendere) lo sviluppo.
> Leggilo tutto prima di scrivere una riga di codice.

---

## §0. Pivot completo: cosa cambia e cosa resta

Il progetto Yggdrasil PBX viene ripensato da zero sotto il profilo tecnologico. La versione precedente
(Laravel 13 + Flux UI PRO + Pest + Docker Compose + PostgreSQL + `just-a-gate`) è **abbandonata**. Non
portare avanti nessuna scelta implementativa di quella versione: niente Eloquent, niente Livewire, niente
container, niente Postgres.

Cosa **resta** immutato, perché appartiene al dominio del prodotto e non allo stack:

- Il catalogo funzionale (parità con FreePBX/PBXact e KalliopePBX) — vedi §7.
- La distinzione concettuale, netta e non negoziabile, tra **instradamento dinamico** e **interni attuatore**
  (vedi §0.1 — questo è il punto su cui l'utente ha corretto esplicitamente una versione precedente e non
  deve mai più essere confuso).
- La disciplina di lavoro: uso obbligatorio di Superpowers, sviluppo tramite sub-agent, tracciamento dei
  progressi su file per sopravvivere all'esaurimento del contesto (vedi §11-§14).

### §0.1 Instradamento dinamico vs. Attuatori — non sono la stessa cosa

Sono due entità concettualmente opposte. Non fonderle mai in un'unica astrazione.

- **Instradamento dinamico**: nodo *di sola lettura* dentro il percorso di una chiamata già in corso.
  Recupera informazioni (tipicamente da un'API esterna, es. un CRM) e in base a delle condizioni decide
  *dove instradare* la chiamata (verso un interno, una coda, un altro instradamento). Non produce mai
  effetti esterni. Esempio dell'utente: "controlla sul CRM se il chiamante è un cattivo pagatore, se sì
  dirottalo all'amministrazione, altrimenti lascialo proseguire verso l'interno desiderato".
- **Attuatori**: sono *interni chiamabili* a tutti gli effetti (hanno un numero come 600) che, quando
  vengono chiamati, eseguono una pipeline di azioni con effetti esterni reali (chiamate HTTP, sleep,
  trasferimento di chiamata, esecuzione di script, hangup, ecc.). Esempio dell'utente: un interno 600 che
  quando chiamato apre un cancello tramite una chiamata API.

Entrambi condividono primitive comuni (motore di step, sandbox di esecuzione script, capability model) ma
restano due domini separati nel modello dati, nella UI e nella documentazione.

---

## §1. Identità del progetto

Il sistema è composto da **due eseguibili precompilati**, entrambi target esclusivamente sistemi Unix-like
(Linux come tier-1, macOS come best-effort/dev-only; nessun supporto Windows):

1. **`yggdrasil`** — il pacchetto principale, quello che scriviamo. Contiene: server web (UI + API +
   WebSocket), l'intero motore RBAC, i client MongoDB, il motore agenti AI, il motore di instradamento
   dinamico e attuatori, il supervisore del processo Asterisk, il meccanismo di self-update. È un unico
   binario.
2. **`asterisk`** — una build di Asterisk 22 LTS compilata dal team (PJSIP + ARI, niente chan_sip/AMI
   legacy salvo quanto strettamente necessario), distribuita come artifact separato su GitHub Releases.
   Viene lanciato e monitorato da `yggdrasil` come sottoprocesso.

### Logica di avvio di `yggdrasil`

All'avvio, `yggdrasil`:

1. Verifica se l'eseguibile `asterisk` è presente e installato nel percorso previsto.
2. Se sì → lo avvia come sottoprocesso e ne monitora lo stato (health check via ARI, restart con backoff
   in caso di crash).
3. Se no → lo scarica dalla release GitHub corrispondente alla versione compatibile, verifica checksum/
   firma, lo configura (file di configurazione PJSIP/ARI generati da `yggdrasil` stesso), poi lo avvia.

Questo comportamento deve essere idempotente e ripetibile ad ogni riavvio del servizio (es. tramite
systemd).

---

## §2. Stack tecnico vincolato

| Area | Scelta | Note |
|---|---|---|
| Linguaggio | Rust, edition 2024, toolchain stable | Niente nightly salvo necessità documentata in ADR |
| Web framework | Axum | HTTP + WebSocket |
| UI | Leptos (SSR + hydration WASM) | |
| Componenti UI | `rust-ui` (https://leptos.rust-ui.com) | Libreria di componenti pronta, stile shadcn, installata via CLI. **Non reinventare a mano componenti che rust-ui già offre.** |
| Build UI | `cargo-leptos` | |
| TUI | `ratatui` | Interfaccia testuale di `yggdrasil`, vedi §4.5 |
| Styling | Tailwind + tema OKLCH fornito dall'utente | Vedi §3 |
| Database | MongoDB 7.x+ — **unico datastore, nessuna eccezione** | Configurazioni, log di sistema, log di chiamata, CDR, tutto |
| AI | `rig` (rig-core) | Libreria agnostica rispetto al provider, tool-calling, streaming |
| MCP client | `rmcp` | Rust MCP SDK, usato dal Tool MCP e dagli script in sandbox |
| Telefonia | Asterisk 22 LTS, PJSIP + ARI | Build custom, distribuita come binario separato (§1) |
| Target | Solo Unix-like | Linux tier-1, macOS best-effort/dev-only, no Windows |
| Distribuzione | Due eseguibili precompilati via GitHub Releases | Niente Docker, niente orchestratori |
| Supervisione processo | systemd (target primario su Linux) | `yggdrasil setup` per il bootstrap iniziale, vedi §8 |

### Cosa non esiste più rispetto alla versione PHP

Niente Docker/Docker Compose (nemmeno in sviluppo), niente PostgreSQL, niente Redis, niente pgvector,
niente `just-a-gate`, niente Laravel Policy/Gate. Se un vecchio documento del progetto li menziona,
trattalo come riferimento storico, non come specifica valida.

---

## §3. Gestione del tema grafico

L'utente ha fornito un tema OKLCH già generato (font Nunito Sans, radius 0.3rem) con blocchi `:root` e
`.dark` completi di token per background/foreground/card/popover/primary/secondary/muted/accent/border/
input/ring/chart-1..5/sidebar-primary, incluso un primary verde (`oklch(0.508 0.118 165.612)`).

Regole:

- Salvare il tema **esattamente come fornito**, senza alterare nessun valore, in un file dedicato (es.
  `style/theme.css`), sia per la modalità chiara che scura.
- Non rigenerare il tema con un generatore diverso, non "migliorarlo", non arrotondare i valori OKLCH.
- Verificare la reale procedura di installazione della CLI di `rust-ui` prima di assumerne il comportamento
  (leggere la documentazione ufficiale su leptos.rust-ui.com prima di scrivere codice di integrazione).

---

## §4. Architettura

### §4.1 Diagramma dei componenti

Un solo processo `yggdrasil` che contiene al suo interno i moduli: web/API, motore RBAC, client Mongo,
modulo agenti AI (nome di lavoro `bifrost`), modulo instradamento/attuatori (nome di lavoro `heimdall`),
modulo credenziali/tool (nome di lavoro `norns`), client ARI, supervisore Asterisk.

Sottoprocessi realmente separati e supervisionati:

- `asterisk` (sempre, per isolamento e ciclo di vita indipendente dal processo telefonico).
- `muspell` — il sandbox di esecuzione per i Tool Script e per gli attuatori di tipo script, lanciato
  **una istanza per esecuzione**, mai persistente. Deve rimanere un processo separato per garanzie di
  isolamento (capability, rlimits/seccomp/Landlock) che non è sicuro applicare al processo principale.

### §4.2 Struttura del workspace Cargo

```
yggdrasil/
├── crates/
│   ├── yggdrasil-server/       # bootstrap, cli, systemd integration, setup
│   ├── yggdrasil-ui/           # Leptos app + rust-ui
│   ├── yggdrasil-tui/          # TUI con ratatui (§4.5)
│   ├── yggdrasil-acl/          # RBAC esplicito (§4.4)
│   ├── yggdrasil-db/           # client Mongo, schema, migrazioni
│   ├── yggdrasil-heimdall/     # instradamento dinamico + attuatori (§0.1)
│   ├── yggdrasil-ari/          # client ARI verso asterisk
│   ├── yggdrasil-asterisk-supervisor/  # download/verify/configure/start/monitor
│   ├── yggdrasil-bifrost/      # agenti AI, 3 fasi (§6.4)
│   ├── yggdrasil-tools/        # Tool MCP / API / Script + tool di sistema (§6.2-6.3)
│   ├── yggdrasil-sandbox/      # muspell client-side, capability model
│   ├── yggdrasil-vault/        # portafoglio credenziali (§6.1)
│   ├── yggdrasil-telephony/    # dominio CDR, code, interni, trunk, ecc.
│   ├── yggdrasil-updater/      # self-update (§6.6, ADR-0004)
│   └── yggdrasil-shared/       # tipi condivisi, errori, config
├── muspell/                    # binario separato, eseguito per singola esecuzione script
├── asterisk-build/             # pipeline di build della distribuzione asterisk custom
├── style/theme.css             # tema OKLCH fornito dall'utente, invariato
└── docs/                       # vedi §12
```

Nota: se un crate per dominio risulti eccessivo in Fase 0 (tempi di compilazione incrementale, non
estetica), è lecito consolidare in un crate con moduli interni — ma questa è una decisione da Fase 0,
documentata, non un default silenzioso.

### §4.3 Multi-tenancy MongoDB — DECISO: database-per-tenant (ADR-0003 confermata)

**Decisione confermata dall'utente, non più una proposta aperta**: **database-per-tenant**. Un database
di controllo `yggdrasil_control` (tenant, utenti globali, licenze, versioni) più un database
`tenant_{slug}` per ciascun tenant (tutto il resto: configurazioni, CDR, log, agenti, credenziali).
Razionale: elimina strutturalmente l'intera classe di bug da "tenant leak" che affliggeva il modello a
singolo DB con `tenant_id` della versione PHP — non serve più ricordarsi il filtro per tenant in ogni
query.

ADR-0003 va comunque scritta e archiviata in `docs/progress/DECISIONS.md` (documentare una decisione
presa non equivale a saltare la disciplina di ADR), ma non richiede più validazione con l'utente: si
procede direttamente all'implementazione di questo pattern.

Restano da definire in Fase 0 (dettagli di implementazione, non la scelta del pattern):

- Uso di collezioni time-series di MongoDB per il CDR.
- Se il vector search per le Knowledge Base degli agenti richieda MongoDB Atlas (Vector Search) o sia
  disponibile in modo sufficiente anche su MongoDB Community self-hosted — non assumere Atlas come target
  di deploy senza verificarlo esplicitamente, dato che il prodotto deve poter essere autoinstallato
  dall'utente finale.

### §4.4 RBAC — ridisegnato, non è più basato su convenzione implicita

La versione Laravel derivava i permessi dal nome del controller. In Rust non esiste un equivalente
altrettanto sicuro: **la dichiarazione del permesso deve essere esplicita** nel punto di registrazione
della route/server-function (guard/extractor Axum, oppure attributo su una `#[server]` function di
Leptos). Nessuna inferenza implicita da nome di modulo o funzione.

Il modello logico di Kalliope resta invariato:

- 4 livelli: `nessuno | elenco | lettura | scrittura`.
- Priorità di ruolo 0-99 per la prevalenza dei config-lock.
- `privacy-admin` è un ruolo separato da `tenant-admin`.
- Solo `platform-breakglass` porta un equivalente di `is_admin` — accessibile solo da CLI, a tempo
  limitato, sempre auditato.

### §4.5 TUI con `ratatui`

Oltre all'interfaccia web (Leptos + rust-ui), `yggdrasil` deve disporre di una **TUI** (interfaccia a
terminale) realizzata con la libreria `ratatui`, esposta come sottocomando del binario stesso (es.
`yggdrasil tui`).

- La TUI parla con lo stesso core applicativo della UI web (stessi client Mongo, stesso motore RBAC,
  stesso client ARI) — non è un client separato che duplica la logica, ma un'altra vista sullo stesso
  processo/stato.
- Ambito minimo della TUI: stato di salute del processo `asterisk` supervisionato (up/down, ultimo
  restart), stato della connessione MongoDB, chiamate attive in tempo reale, log recenti, avvio/arresto
  manuale del sottoprocesso Asterisk. Ambiti ulteriori (gestione interni, code, ecc.) sono un'estensione
  successiva, non bloccante per l'MVP della TUI.
- La TUI è pensata per l'operatore che ha solo accesso SSH alla macchina, senza dover esporre l'interfaccia
  web: deve quindi funzionare anche quando il servizio web è fermo, appoggiandosi direttamente al core e
  non passando dall'HTTP.
- Va collocata in un crate dedicato (es. `yggdrasil-tui`) nel workspace (§4.2).

---

## §5. ADR obbligatorie da apire in Fase 0, prima di scrivere codice applicativo

Non procedere con l'implementazione delle feature finché queste quattro ADR non sono state scritte.
ADR-0003 è già decisa (vedi sotto) e va solo documentata; **ADR-0001, ADR-0002 e ADR-0004 restano da
proporre all'utente e validare** (o correggere in base al suo feedback) prima di procedere:

- **ADR-0001 — Build e distribuzione di Asterisk**: pipeline di compilazione della build custom, come
  viene pubblicata su GitHub Releases, verifica di checksum/firma, sicurezza della supply chain.
- **ADR-0002 — Sandboxing multi-linguaggio senza container**: come isolare l'esecuzione di script.
  **Linguaggi supportati: solo Python e JavaScript** (bash e PHP sono stati esclusi esplicitamente
  dall'utente e non vanno implementati). Ipotesi di partenza da verificare concretamente (maturità delle
  crate, non solo esistenza): interpreti embedded per Python (RustPython) e per JavaScript (`rquickjs`/
  QuickJS o Boa), entrambi eseguiti dentro `muspell` sotto il modello a capability (rlimit, e dove
  disponibile seccomp/Landlock su Linux). Su macOS l'isolamento è necessariamente degradato: va segnalato
  esplicitamente come dev-only/reduced-guarantees, non silenziato.
- **ADR-0003 — Multi-tenancy MongoDB**: **decisa e confermata dall'utente** — pattern database-per-tenant
  (§4.3). L'ADR va scritta per documentare la decisione e i suoi dettagli di implementazione, non per
  metterla in discussione.
- **ADR-0004 — Self-update sicuro**: aggiornamento applicato solo se esplicitamente confermato (o se
  l'utente ha attivato opt-in per l'auto-update), verifica obbligatoria di checksum/firma dei binari
  scaricati, drenaggio delle chiamate attive prima di sostituire il binario, sostituzione tramite
  rename atomico + re-exec, mantenimento del binario precedente per rollback.

---

## §6. Nuove feature rispetto alla versione precedente

### §6.1 Portafoglio credenziali

Crate `yggdrasil-vault`. Permette di configurare una volta le credenziali di accesso ai provider AI e
riutilizzarle su più agenti tramite riferimento (id), mai passando il valore in chiaro nella
configurazione dell'agente. Cifrate at-rest; la strategia di master-key (variabile d'ambiente, file
locale, o integrazione con un secret manager esterno) è da decidere in Fase 0.

### §6.2 Tool per gli agenti AI — 3 tipologie configurabili

- **Tool MCP**: un client MCP (via `rmcp`) utilizzabile dagli agenti su cui è configurato.
- **Tool API**: chiamata HTTP a un endpoint configurato, per lettura o per operazioni mirate (scrittura),
  con supporto ad autenticazione, timeout, retry, e redazione dei dati sensibili nei log.
- **Tool Script**: esegue codice (**Python o JavaScript, a scelta dell'utente — nessun altro linguaggio**:
  bash e PHP sono esclusi esplicitamente) dentro `muspell` (§4.1), con librerie di base preinstallate per:
  richieste HTTP, connessione a database (MySQL/MariaDB, PostgreSQL, SQL Server, MongoDB), client MCP.
  Esecuzione sempre sotto il modello a capability (vedi ADR-0002): default-deny, grant dichiarati ed
  esplicitamente approvati per rete in uscita, accesso API interne del PBX, esecuzione di binari esterni,
  filesystem, segreti, limiti di risorse. Questo modello deve permettere — se esplicitamente concesso — di
  effettuare chiamate telefoniche o eseguire eseguibili dallo script, perché è un caso d'uso legittimo
  segnalato esplicitamente dall'utente; il default-deny non deve diventare un blocco totale che rende lo
  script inutile per questi casi.

### §6.3 Tool di sistema — disponibili out of the box, nessuna configurazione richiesta

- **Timezone**: restituisce all'agente data, ora e timezone corrente.
- **Mail**: invio email tramite un server SMTP configurato a livello di tenant.
- **Webhook**: permette di chiamare un webhook esterno.
- **CDR**: recupera dal CDR le chiamate (entranti, uscenti, non risposte, ecc.) che coinvolgono il numero
  di telefono dell'interlocutore corrente della chiamata in corso.

### §6.4 Modello a tre fasi degli agenti AI

Implementato in `yggdrasil-bifrost` come tre configurazioni `rig` distinte, orchestrate in sequenza:

1. **precall** (opzionale — saltata se non è configurato un prompt): l'agente può chiamare uno o più tool
   per recuperare informazioni sulla chiamata, identificare l'interlocutore, chiamare webhook/API per
   operazioni preliminari. Produce un output strutturato che alimenta la fase `call`. Supporta un
   messaggio di attesa pronunciabile e interrompibile: se il precall termina prima che il messaggio finisca
   di essere pronunciato, il messaggio viene troncato. La sincronizzazione tra completamento del precall e
   troncamento della riproduzione audio deve essere gestita in modo asincrono e affidabile.
2. **call**: il cuore della conversazione tra l'agente e l'interlocutore; l'agente ha accesso ai tool
   indicati dal prompt e li richiama secondo necessità durante la conversazione.
3. **postcall**: eseguita a chiamata terminata, con un proprio prompt indipendente; può inviare email
   (anche con la trascrizione della chiamata), richiamare webhook o API, e in generale richiamare
   qualunque tool configurato.

### §6.5 Storage

Tutte le informazioni — configurazioni, log di sistema, log delle chiamate, CDR, stato degli agenti —
sono memorizzate in MongoDB. Nessuna eccezione, nessun datastore secondario introdotto senza ADR.

### §6.6 Aggiornamento da GitHub

Una sezione del pannello controlla se esistono nuove versioni della piattaforma su GitHub (sia di
`yggdrasil` che della build di `asterisk`) e consente di effettuare l'aggiornamento scaricando
direttamente da GitHub, rispettando in tutto e per tutto le garanzie di sicurezza definite in ADR-0004.

---

## §7. Catalogo funzionale — riuso dal lavoro precedente

Se nel progetto è disponibile un documento di catalogo funzionale della versione PHP (es.
`docs/feature-catalog.md`), copialo e adattalo:

- Sostituisci le voci relative a Docker Compose con voci relative alla distribuzione a due eseguibili
  (§1, §8).
- Mantieni sostanzialmente inalterate le voci relative alle API REST/WebSocket/Web CTI.
- Aggiungi come nuove righe le feature elencate al §6.

Se il documento non è disponibile in questa sessione, ricostruiscilo con lo stesso metodo usato in
precedenza: ricerca sistematica delle pagine funzionali di FreePBX/PBXact e della wiki di KalliopePBX,
per garantire la parità di feature richiesta dal progetto.

---

## §8. Modello di distribuzione e processo (sostituisce Docker Compose)

Layout filesystem proposto:

```
/etc/yggdrasil/          # configurazione
/var/lib/yggdrasil/      # dati persistenti locali (non Mongo), binario asterisk scaricato
/var/log/yggdrasil/      # log
```

- systemd è il target primario di supervisione su Linux (unit file per `yggdrasil`; `yggdrasil` stesso
  supervisiona `asterisk` come sottoprocesso, non systemd direttamente).
- `yggdrasil setup` è il sottocomando CLI per il bootstrap alla prima installazione (creazione directory,
  prima configurazione Mongo, generazione configurazione Asterisk iniziale).
- Il criterio di uscita della Fase 0 non è più "un file compose funziona" ma: **`systemctl start
  yggdrasil` su una macchina pulita produce un sistema in grado di effettuare una chiamata**.

### §8.1 CI/CD — build automatica su nuovo tag e pubblicazione degli artefatti

Vanno prodotte automazioni GitHub Actions (workflow in `.github/workflows/`) che, quando viene creato un
nuovo tag Git nel repository, compilano **sia `yggdrasil` che `asterisk`** e pubblicano i binari risultanti
come artefatti pronti per il download da parte dell'autoupdater (§6.6, ADR-0004).

Requisiti concreti:

- **Trigger**: push di un tag che segue una convenzione semantica (es. `v*`, tipo `v1.4.0`). Tag su
  `master` e su `develop` possono avere semantiche diverse (release stabile vs. prerelease/canary) — da
  definire in ADR-0001 insieme alla pipeline di build di Asterisk, ma il meccanismo di pubblicazione degli
  artefatti è lo stesso per entrambi i binari.
- **Matrice di build**: almeno Linux x86_64 (tier-1); valutare Linux ARM64 e macOS (best-effort) secondo
  quanto deciso per il supporto Unix-like (§2). Ogni combinazione target produce un artefatto separato e
  nominato in modo non ambiguo (binario + piattaforma + architettura + versione).
- **Compilazione di `yggdrasil`**: build Rust in modalità release del workspace Cargo (§4.2), incluse le
  parti UI (Leptos via `cargo-leptos`) e TUI (`ratatui`), producendo l'eseguibile finale.
- **Compilazione di `asterisk`**: esecuzione della pipeline di build custom definita in ADR-0001
  (`asterisk-build/`), producendo il binario Asterisk 22 LTS con PJSIP+ARI.
- **Verifica integrità**: generazione di checksum (es. SHA-256) e, se previsto da ADR-0001/ADR-0004, firma
  dei binari, prima della pubblicazione — l'autoupdater deve poter verificare ogni artefatto scaricato
  senza eccezioni.
- **Pubblicazione**: gli artefatti (binari + checksum/firme + eventuale changelog) vengono attaccati alla
  GitHub Release corrispondente al tag, nel formato e con la struttura di naming che l'`updater`
  (`yggdrasil-updater`, §6.6) si aspetta di trovare quando interroga le release via API GitHub.
- **Test prima della pubblicazione**: il workflow non pubblica nulla se `cargo test --workspace`,
  `cargo fmt --check` e `cargo clippy -- -D warnings` non sono verdi (stessa barra della Definition of
  Done, §9).
- Questa pipeline è materia di **ADR-0001** (che quindi si estende anche alla distribuzione/CI, non solo
  alla build locale di Asterisk) — va proposta all'utente insieme al resto di ADR-0001 prima di essere
  implementata definitivamente, ma lo scaffolding del workflow può essere preparato in Fase 0.

---

## §9. Definition of Done (Rust edition)

- `cargo test --workspace` verde.
- Test di isolamento tenant coerente con quanto deciso in ADR-0003.
- Test di snapshot (crate `insta`) per la generazione della configurazione Asterisk.
- Test che verifichi che ogni route/server-function abbia un permesso esplicitamente dichiarato (nessuna
  route "nuda").
- Test di autorizzazione 200/403 per ogni endpoint sensibile.
- Test di contratto per le API pubbliche.
- `cargo fmt --check` e `cargo clippy -- -D warnings` senza errori.
- Migrazioni di schema Mongo documentate, con percorso di rollback.
- CHANGELOG e voci ADR aggiornate.

---

## §10. Cosa NON fare

- Non introdurre Docker o container, nemmeno in sviluppo.
- Non eseguire mai codice utente fuori da `muspell`.
- Non saltare mai la verifica di checksum/firma sui binari scaricati o auto-aggiornati.
- Non reintrodurre un meccanismo di derivazione implicita dei permessi.
- Non assumere pieno supporto Unix-like senza che sia stata presa la decisione esplicita di Fase 0 su cosa
  significhi "supportato" per macOS.
- Non costruire la Knowledge Base degli agenti assumendo MongoDB Atlas Vector Search senza aver prima
  verificato i requisiti per l'equivalente self-hosted Community.
- Non anticipare feature fuori fase rispetto alla roadmap (§15).
- Non fondere mai instradamento dinamico e attuatori in una singola astrazione (§0.1).

---

## §11. Superpowers e sub-agent — disciplina obbligatoria

- Usa sempre Superpowers per lo sviluppo: TDD red-green-refactor, metodologia di debug a quattro fasi,
  `/superpowers:brainstorm` prima di progettare parti architetturalmente delicate (compilatore di
  configurazione Asterisk, meccanismo di sandboxing, modello di tenancy Mongo, orchestrazione a tre fasi
  degli agenti, meccanismo di self-update), `/superpowers:write-plan` prima di eseguire, revisione a due
  stadi, ricerca nelle skill prima di scrivere codice da zero se esiste già una skill pertinente.
- L'agente principale è un orchestratore, non un manovale: delega a sub-agent con contesto pulito
  l'implementazione, la lettura di file grandi, la revisione, l'esplorazione. Regola pratica: oltre 200
  righe di codice non-architetturale da leggere vanno delegate a un sub-agent.
- Ruoli tipici da usare: `implementer`, `reviewer`, `explorer`, `test-writer`, `doc-writer`, `debugger`.
- Convenzioni Rust-specifiche: comandi di verifica `cargo test`, `cargo clippy`; naming dei branch
  `feat/phase-0-<slug>`.

---

## §12. Tracciamento dei progressi

Mantieni sempre aggiornata questa struttura:

```
docs/progress/
├── STATE.md         # stato corrente, sotto le 40 righe. Il campo più importante è
│                    # "PROSSIMA AZIONE CONCRETA": deve permettere di riprendere il lavoro
│                    # senza dover rileggere tutta la sessione precedente.
├── JOURNAL.md        # diario cronologico di cosa è stato fatto
├── DECISIONS.md       # decisioni prese (incluse le ADR di Fase 0 e successive)
├── BLOCKERS.md        # blocchi correnti, con contesto sufficiente a essere risolti da chiunque
├── plans/              # piani di lavoro per fase/feature
└── tasks/               # task tracciati singolarmente
```

Aggiorna `STATE.md` ad ogni checkpoint significativo, non solo a fine sessione.

---

## §13. Git come checkpoint

- **Modello di branching**: alla creazione del repository (prima sessione, vedi §17) vanno creati due
  branch permanenti: **`master`** (release stabili, corrispondenti ai tag che triggerano la CI/CD di
  §8.1) e **`develop`** (branch di integrazione, dove confluisce il lavoro delle varie fasi/feature prima
  di essere promosso su `master`). Il lavoro di sviluppo quotidiano avviene su branch derivati da
  `develop` (es. `feat/phase-0-<slug>`, coerente con la convenzione di naming di §11) e viene fuso in
  `develop` via merge/PR; solo `develop` viene promosso su `master` in occasione di una release.
- Ogni unità di lavoro completata e verificata (`cargo test --workspace` verde) va committata.
- In caso di divergenza tra lo stato di git e `STATE.md`, **git vince sempre**: `STATE.md` va corretto per
  riflettere lo stato reale del repository, non il contrario.
- Non lasciare mai lavoro non commitato a lungo; un crash o un riavvio di sessione non deve poter perdere
  lavoro completato.

---

## §14. Esaurimento del contesto e protocollo di ripresa

- Quando l'utilizzo del contesto raggiunge circa il 75-80% (non aspettare il 95%), avvia la procedura di
  handoff: aggiorna `STATE.md` con il massimo dettaglio possibile sulla "PROSSIMA AZIONE CONCRETA",
  commit di tutto il lavoro completato e verificato, poi segnala che è necessario un riavvio.
- L'agente non può riavviarsi letteralmente da solo: deve essere l'essere umano ad apire una nuova sessione.
  Non fingere altrimenti nella comunicazione con l'utente.
- Ad ogni sessione non-prima (ripresa), il protocollo è: leggere `STATE.md`, verificare lo stato reale del
  repository con git, eseguire `cargo test --workspace` per confermare la baseline, poi riprendere
  esattamente dalla "PROSSIMA AZIONE CONCRETA" indicata.
- Se la sessione precedente si è interrotta a metà di una compattazione del contesto, verificare
  esplicitamente cosa è stato effettivamente scritto su disco prima di assumere che un'azione sia stata
  completata (non fidarsi del solo output testuale di una chiamata a strumento).

---

## §15. Roadmap (12 fasi)

- **Fase 0 — Fondamenta**: scaffolding del workspace Cargo, validazione delle 4 ADR (§5), RBAC minimo
  funzionante, connessione Mongo, `asterisk-supervisor` capace di scaricare/avviare/verificare lo stato di
  Asterisk via ARI. **Uscita**: su una macchina pulita, `yggdrasil` si auto-bootstrappa insieme ad
  Asterisk, la UI temata risponde, un accesso senza permesso riceve 403.
- **Fase 1 — MVP telefonico**: chiamate base funzionanti end-to-end.
- **Fase 2 — Applicazioni core**: funzionalità equivalenti alle applicazioni base di FreePBX/Kalliope.
- **Fase 3 — Provisioning e rubriche**.
- **Fase 4 — API/WebSocket/Web CTI**.
- **Fase 5 — Instradamento dinamico e Attuatori**: mantenendo rigorosamente la distinzione di §0.1.
- **Fase 6 — AI Agents v1**: portafoglio credenziali, 3 tipologie di tool, tool di sistema, modello a tre
  fasi, Agent Studio nella UI.
- **Fase 7 — Contact center**.
- **Fase 8 — Servizi avanzati equivalenti a Kalliope**.
- **Fase 9 — Enterprise/operatività**: incluso il self-update completo con drenaggio delle chiamate
  secondo ADR-0004.
- **Fase 10 — AI Agents v2**: raffinamenti oltre l'MVP di Fase 6.
- **Fase 11 — Rifinitura**.

Per ogni fase: brainstorm → piano scritto → esecuzione via TDD e sub-agent → revisione a due stadi →
aggiornamento della documentazione di progresso → commit. Non anticipare lavoro di fasi successive anche
se sembra comodo farlo "mentre si è lì".

---

## §16. Quando fermarsi e chiedere

Fermati e chiedi esplicitamente all'utente quando incontri:

- Un vuoto architetturale non coperto da nessuna ADR esistente.
- Un'ADR che si rivela sbagliata nella pratica (es. la sandboxing scelta in ADR-0002 non regge un caso
  reale).
- Credenziali o hardware mancanti necessari per procedere.
- Un criterio di uscita di fase che risulta irraggiungibile con l'approccio corrente.
- Una dipendenza che esce dallo stack vincolato (§2) e richiederebbe un'eccezione.

Non fermarti per chiedere il permesso di fare lavoro già pianificato nella roadmap: quello va eseguito, non
autorizzato di nuovo.

---

## §17. Adesso

1. Leggi per intero questo documento prima di scrivere qualunque file.
2. Verifica se esiste già una struttura di progetto parziale (repository, `docs/progress/STATE.md`) prima
   di assumere che questa sia la prima sessione. Se `STATE.md` esiste, segui il protocollo di ripresa
   (§14) invece di ripartire da zero.
3. Se è la prima sessione: inizializza il repository git e crea i due branch permanenti **`master`** e
   **`develop`** (§13) prima di qualunque altro passo — questo va fatto anche prima dello scaffolding,
   perché tutto il resto del lavoro deve nascere già dentro il modello di branching corretto.
4. Crea lo scaffolding del workspace Cargo (§4.2, incluso il crate `yggdrasil-tui`), il file
   `style/theme.css` con il tema fornito invariato (§3), lo scaffolding dei workflow GitHub Actions per la
   CI/CD su tag (§8.1), e la struttura `docs/progress/` (§12).
5. Recupera o ricostruisci il catalogo funzionale (§7).
6. Apri le quattro ADR di Fase 0 (§5): scrivi ADR-0003 come decisione già confermata (database-per-tenant),
   e prepara una proposta concreta per ADR-0001 (che comprende anche la pipeline CI/CD di §8.1),
   ADR-0002 (limitata a Python/JavaScript) e ADR-0004, basata sulla verifica reale delle librerie/
   tecnologie coinvolte (non su supposizioni).
7. **Fermati qui.** Presenta le proposte di ADR-0001, ADR-0002 e ADR-0004 all'utente per la validazione
   prima di scrivere qualsiasi codice applicativo. Solo dopo la sua validazione (o correzione) procedi con
   l'implementazione della Fase 0 secondo Superpowers e la disciplina di sub-agent descritta al §11.

Parti.
