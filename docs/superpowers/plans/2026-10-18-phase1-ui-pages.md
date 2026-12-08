# Pagine di gestione della UI e trunk IP dalla piattaforma (Fase 1, pezzo 2) — piano

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** pagine web complete e facili da usare per interni, code, trunk, rotte e chiamate attive
del tenant, e approvazione dei trunk IP da parte della piattaforma.

**Architecture:** uno strato di servizio in `yggdrasil-server` (`services/`) concentra le regole
oggi negli handler REST; handler REST e backend delle server function Leptos lo usano entrambi.
Le pagine stanno sotto `/{t}/admin/...` e `/platform/admin/...`, separate dalle API REST.
I trunk `ip` hanno uno stato di approvazione; solo gli approvati entrano nella configurazione.

**Tech Stack:** Rust 2024, Leptos 0.8 (SSR + hydrate), rust-ui (copiato dal registro Leptos),
Axum 0.8, MongoDB, Asterisk 22 ARI.

**Spec:** `docs/superpowers/specs/2026-10-18-phase1-ui-pages-design.md`

## Global Constraints

- Nessun `unwrap`/`expect`/`panic!` nei `src/` di produzione.
- Suite: `cargo test --workspace -- --test-threads=1`; più `cargo fmt --all --check` e
  `cargo clippy --workspace --all-targets -- -D warnings`. Output su file in `logs/` del
  workspace SDD, seguito da `echo EXIT_CODE=$? >> log`; niente pipe nei comandi cargo.
- Macchina con poca memoria: mai due compilazioni o una compilazione e un test di installazione
  in parallelo.
- Strumenti della UI (`cargo-leptos`, Tailwind, target wasm) solo in container
  (`packaging/ui/build-site.sh`); dopo modifiche alla UI rilanciare `build-site.sh` prima dei test
  del server (il binario incorpora `target/site`).
- Componenti rust-ui: copia byte per byte dal registro Leptos (stesso metodo della Fase 0,
  sorgente e sha256 nel report); `SidenavWrapper`/`SidenavTrigger` restano vietati.
- `style/theme.css` invariato; nessuna risorsa da CDN.
- Ricerche strutturali: codebase-memory-mcp prima di grep (il grafo indicizza il repository
  principale, non il worktree).
- Nulla installato sull'host; Docker solo per test; non toccare `sad_carson`, `gifted_moore`,
  `eloquent_yalow`; Docker pulito a fine task. Chiave privata
  `~/.config/yggdrasil-dev/asterisk-signing.priv` solo come percorso.
- Commit in italiano (`feat:`/`fix:`/`test:`/`docs:`), nessun trailer né riferimento AI; nessun
  push, tag, remote.
- Risposte REST esistenti invariate (codici, corpi, campi), salvo il campo nuovo `approval` dei
  trunk in lettura. Ogni asserzione esistente cambiata va elencata e motivata nel report.
- Testi della UI in italiano, con accenti corretti.
- Percorsi delle pagine: `/{t}/admin/extensions`, `/{t}/admin/extensions/new`,
  `/{t}/admin/extensions/{numero}`, analoghi per `queues`, `trunks`, `outbound-routes`,
  `inbound-routes`; `/{t}/admin/calls`; `/platform/admin/trunks`, `/platform/admin/calls`.
  `admin` non è uno slug ammesso come secondo segmento di nessuna API: nessuna collisione.
- Ogni pagina ha una voce in `UI_PAGES`, ogni server function in `UI_SERVER_FNS`, con
  `(Module, Level)`: elenco `Elenco`, dettaglio `Lettura`, modifica `Scrittura`; la piattaforma
  `PlatformSession`.

## Review Focus

1. Un utente con `Elenco` ma senza `Lettura`/`Scrittura`: vede l'elenco, non il dettaglio né i
   pulsanti; le server function di modifica rispondono 403 (test nei task 5-7).
2. Credenziali SIP: mostrate solo nella risposta di creazione e di rigenerazione, mai negli
   elenchi, nei dettagli, nei log o nell'HTML idratato di altre pagine (test nel task 5).
3. Isolamento fra tenant nelle server function: un id di un altro tenant nell'argomento non
   produce mai dati né modifiche di quel tenant (sonda + test nei task 5-7).
4. Trunk `ip` in attesa usato da una rotta: rotta salvabile, nessun instradamento, avviso nella UI
   (test nei task 2 e 6).
5. MongoDB o ARI giù mentre la pagina è aperta: le parti dipendenti mostrano "non disponibile",
   la pagina resta usabile (test nei task 3, 5, 7).

---

### Task 1: Strato di servizio condiviso, rigenerazione della password SIP, riordino delle rotte

**Files:** create `crates/yggdrasil-server/src/services/{mod.rs,extensions.rs,queues.rs,trunks.rs,routes.rs,error.rs}`;
modify `crates/yggdrasil-server/src/{extensions,queues,trunks,call_routes,lib}.rs`,
`crates/yggdrasil-telephony/src/{extension.rs,route.rs}`. Test: `crates/yggdrasil-server/tests/services.rs`,
test del crate telefonia.

**Interfaces (produces):**
- `services::ServiceError` = `{ Invalid { field: &'static str, message: String }, NotFound,
  ReferenceMissing { field: &'static str }, Duplicate { field: &'static str },
  InUse { by: Vec<String> }, HostUnavailable, Internal }`; `impl ServiceError { fn status(&self) -> StatusCode }`
  che riproduce i codici REST attuali (400/422/404/409/500 come oggi, per entità).
- Per ogni entità funzioni `list/get/create/update/delete` con firma
  `async fn create_extension(state: &AppState, tenant: &TenantContext, input: NewExtension) -> Result<CreatedExtension, ServiceError>`
  e analoghe; ogni scrittura riuscita chiama la rigenerazione con reload.
- `delete_*` restituisce `InUse { by }` con i nomi delle rotte che bloccano (il dominio oggi dà
  solo `Conflict`: aggiungere in `yggdrasil-telephony` le funzioni che elencano i riferimenti).
- Nuove operazioni di dominio: `regenerate_sip_password(db, number) -> Result<Extension, TelephonyError>`;
  `move_outbound_route(db, name, direction: Up|Down) -> Result<(), TelephonyError>` che scambia le
  priorità con due scritture passando per una priorità temporanea libera (nessuna violazione
  dell'indice unico, idempotente se la rotta è già in cima/in fondo).
- Gli handler REST diventano adattatori sottili sullo strato di servizio; nessuna risposta REST
  esistente cambia (i test REST esistenti restano verdi senza modifiche alle asserzioni).

- [x] Test rossi: `services.rs` copre per ogni entità valido/invalido/duplicato/riferimento
  mancante/in uso (con nomi), rigenera password (password diversa, username uguale, config
  rigenerata), riordino (su, giù, estremi, nessuna violazione d'indice).
- [x] Implementazione; suite completa verde (test REST invariati).
- [x] Commit `feat: strato di servizio condiviso fra API e UI, rigenerazione della password SIP, riordino delle rotte in uscita`.

### Task 2: Trunk IP approvati dalla piattaforma

**Files:** modify `crates/yggdrasil-telephony/src/{trunk.rs,migrations.rs,config_gen.rs}`,
`crates/yggdrasil-server/src/services/trunks.rs`, `crates/yggdrasil-server/src/trunks.rs`; create
`crates/yggdrasil-server/src/services/platform_trunks.rs`. Test: `crates/yggdrasil-telephony/tests/{trunk,config_gen}.rs`,
`crates/yggdrasil-server/tests/platform_trunks.rs`.

**Interfaces (produces):**
- `enum TrunkApproval { Pending, Approved, Rejected }` (serde `snake_case`), campo
  `Trunk.approval: Option<TrunkApproval>` (`None` per `registration`), `Trunk.rejection_reason:
  Option<String>`.
- Creazione di un trunk `ip` → `Pending`; modifica di host, porta o modo di un trunk `ip` →
  `Pending`; un trunk che passa a `registration` → `None`.
- `generate_config` salta i trunk `ip` non `Approved` (warn), come i trunk non validi.
- `services::platform_trunks::{list_ip_trunks(state) -> Vec<PlatformIpTrunk { tenant, name, host, port, approval, reason, created_at }>,
  approve(state, tenant, name), reject(state, tenant, name, reason), revoke(state, tenant, name)}`;
  `approve` controlla l'unicità dell'host sulla piattaforma (409 `HostUnavailable`) e rigenera.
- Messaggio di host non disponibile verso il tenant senza nomi di altri tenant (oracolo M2).
- Migrazione `TELEPHONY_MIGRATIONS` v2: trunk `ip` senza `approval` → `approved`; `down` toglie
  i campi.
- API REST dei trunk: `approval` e `rejection_reason` in lettura; nessun campo scrivibile nuovo.

- [x] Test rossi: pending non generato, approved generato, cambio host → pending, revoca,
  conflitto all'approvazione, messaggio senza tenant altrui, migrazione up/down, isolamento.
- [x] Implementazione; suite verde.
- [x] Commit `feat: trunk IP approvati dalla piattaforma`.

### Task 3: Stato di registrazione da ARI

**Files:** modify `crates/yggdrasil-ari/src/{client.rs,lib.rs}`; create
`crates/yggdrasil-server/src/services/registration.rs`. Test: `crates/yggdrasil-ari/tests/client.rs`,
`crates/yggdrasil-server/tests/registration.rs`.

**Interfaces (produces):**
- `AriClient::endpoints(&self) -> Result<Vec<AriEndpoint { technology, resource, state }>, AriError>`
  (`GET /endpoints/PJSIP`, timeout 2 s).
- `services::registration::states(state: &AppState, tenant: &str) -> RegistrationStates`
  = `Unavailable` | `Known(HashMap<String /*identificatore*/, Registration { Online, Offline, Unknown }>)`,
  filtrato sul tenant con la stessa regola di `tenant_of` (endpoint `{slug}-{id}` esatto).
  Credenziali ARI dalla stessa fonte di `run_events`.

- [x] Test rossi (server ARI di prova: online/offline, ARI giù → `Unavailable`, isolamento).
- [x] Implementazione; test verdi.
- [x] Commit `feat: stato di registrazione degli endpoint da ARI`.

### Task 4: Fondamenta della UI di gestione

**Files:** `crates/yggdrasil-ui/src/components/ui/*` (componenti nuovi dal registro), `layout.rs`,
`server/mod.rs` (nuovi messaggi d'errore e tipo di errore con campo), nuovo
`crates/yggdrasil-ui/src/server/manage.rs` (tipi condivisi e `ManageBackend`),
`crates/yggdrasil-server/src/{ui.rs,ui_auth.rs}` (registrazione del backend, voci di pagine e
server function), `crates/yggdrasil-ui/src/app.rs` (rotte). Test: SSR della shell, sonda.

**Interfaces (produces):**
- Componenti copiati dal registro (almeno quelli disponibili fra: table, dialog/alert-dialog,
  select, badge, tabs, textarea, checkbox, toast/sonner); elenco e sha256 nel report.
- `AppShell` con navigazione multipla: `nav: Vec<NavItem { href, label, active }>` costruita da
  `tenant_nav(tenant, permissions)` / `platform_nav()`; voci filtrate per permesso (il server
  mette nel contesto i livelli dei moduli dell'utente corrente, calcolati dalla guardia);
  menu apribile su schermi stretti senza `SidenavTrigger`.
- Errori: `ManageError { field: Option<String>, message: String }` serializzabile verso il
  client; i messaggi solo da un elenco chiuso (`MANAGE_MESSAGES`) con eventuali parametri
  sanificati (numeri e identificatori già validati); `error_message` esteso.
- `ManageBackend` nel contesto di Leptos come gli altri backend: una funzione per operazione,
  implementata in `yggdrasil-server` sopra lo strato di servizio dei task 1-3.
- Pagine vuote con titolo per tutti i percorsi del Global Constraints (riempite nei task 5-7),
  dichiarate in `UI_PAGES`.

- [x] Test rossi: SSR della shell con le voci attese per un admin, voci filtrate per un utente
  con soli alcuni moduli, ogni pagina nuova 200 / 403 / redirect come da dichiarazione.
- [x] Implementazione; `build-site.sh`; suite verde.
- [x] Commit `feat: fondamenta della UI di gestione (componenti, navigazione, errori, backend)`.

### Task 5: Pagine di interni e code

**Files:** `crates/yggdrasil-ui/src/pages/{extensions.rs,queues.rs}`, server function in
`server/manage.rs`, backend in `yggdrasil-server`. Test: SSR, server function, isolamento.

Requisiti: quelli della spec (sezione "Pagine del tenant", Interni e Code): elenco con ricerca,
ordinamento, stato vuoto, stato di registrazione e chiamate in corso per gli interni; modulo con
validazione e errori per campo; credenziali SIP mostrate una sola volta dopo creazione e
rigenerazione con copia; conferma di eliminazione con l'elenco dei blocchi; multi-selezione dei
membri della coda con ricerca; strategie con descrizione.

- [x] Test rossi (Review Focus 1, 2, 3, 5).
- [x] Implementazione; `build-site.sh`; suite verde.
- [x] Commit `feat: pagine di interni e code`.

### Task 6: Pagine di trunk e rotte

**Files:** `crates/yggdrasil-ui/src/pages/{trunks.rs,outbound_routes.rs,inbound_routes.rs}`,
funzione pura `route_preview(pattern, strip, prepend, numero) -> Option<String>` in
`crates/yggdrasil-ui/src/` (stessa regola del dialplan: corrispondenza del pattern Asterisk,
FILTER delle cifre, strip, prepend), server function e backend.

Requisiti: spec, Trunk e Rotte: stato del trunk (registrazione o approvazione) con badge,
password mai mostrata e campo vuoto = invariata, spiegazione dell'approvazione per i trunk `ip`,
riordino su/giù, trasformazione in chiaro, anteprima del numero, aiuto sulla sintassi dei pattern,
"qualsiasi numero" per il DID, select di trunk e destinazioni, avviso sulle rotte che usano un
trunk non approvato.

- [x] Test rossi: `route_preview` (tabella di casi: `_0X.`, `_00X.`, `_NXX`, `_[2-5]X.`, `!`,
  strip, prepend, numero non preso), SSR, server function, isolamento, Review Focus 4.
- [x] Implementazione; `build-site.sh`; suite verde.
- [x] Commit `feat: pagine di trunk e rotte`.

### Task 7: Chiamate attive, dashboard, pagine della piattaforma

**Files:** `crates/yggdrasil-ui/src/pages/{calls.rs,platform_trunks.rs}`, `dashboard.rs`, server
function e backend.

Requisiti: spec, Chiamate attive (aggiornamento ogni 2 s, arresto su 401/403, "non disponibili",
stato in italiano, durata), Dashboard (conteggi che portano alle pagine), piattaforma: Trunk IP
(in attesa con Approva/Rifiuta con motivo, approvati con Revoca), Chiamate attive di tutti i
tenant con colonna tenant.

- [x] Test rossi: SSR, server function (piattaforma `PlatformSession`, tenant isolato), funzione
  pura della durata e della traduzione degli stati.
- [x] Implementazione; `build-site.sh`; suite verde.
- [x] Commit `feat: chiamate attive, dashboard con conteggi, approvazione dei trunk IP nella UI`.

### Task 8: Test di installazione, release, documenti

**Files:** `packaging/test/in-container-test.sh` (e `packaging/install-test.sh` se serve),
`packaging/README.md`, `docs/roadmap.md`, `docs/progress/{STATE,JOURNAL}.md`, la spec.

- [x] Il flusso end-to-end del pezzo 1 crea il trunk `ip`, lo fa approvare dalla piattaforma (API
  della server function o REST di piattaforma) e solo dopo esegue le chiamate; verifica che prima
  dell'approvazione il provider non sia riconosciuto.
- [x] Le pagine nuove rispondono 200 con il tema per l'amministratore e 403 per un utente senza il
  modulo; una server function di creazione via `/api/...` con Origin corretto funziona.
- [x] `build-release.sh` (chiave come percorso), matrice ridotta debian-12 e alpine-3.22,
  explicit e rendered, uno alla volta.
- [x] Documenti: README (approvazione dei trunk IP), roadmap (pezzo 2 completato sul branch,
  merge in attesa), STATE e JOURNAL (merge NON eseguito), spec con stato e "Scostamenti decisi in
  esecuzione" da tutte le righe "Ruling:" del ledger. Dimensioni di binario e WASM misurate.
- [x] Suite, fmt, clippy, shellcheck verdi; Docker pulito.
- [x] Commit `test: pagine di gestione nel test di installazione, documenti (Fase 1, pezzo 2)`.
