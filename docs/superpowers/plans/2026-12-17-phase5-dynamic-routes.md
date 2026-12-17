# Instradamento dinamico (Fase 5, pezzo 3) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** secondo dominio del motore dei passi: l'**instradamento dinamico**, una destinazione (`DestinationKind::DynamicRoute`) che esegue gli stessi passi degli attuatori nell'applicazione Stasis `yggdrasil-heimdall` e finisce sempre in un'altra destinazione, con ripiego obbligatorio nell'exten `err`; catene e giri controllati in scrittura; aggiunta del pezzo 3 ad ADR-0007; modulo RBAC `DynamicRoutes` (seed 17); 7 rotte v1; pannello («Automazioni» → «Instradamenti dinamici») e TUI con l'editor dei passi condiviso; scelte vere nelle rotte in entrata; prova end-to-end `f5c` del cattivo pagatore.

**Architecture:**
- **`yggdrasil-wire`**: `DestinationKind::DynamicRoute`; modulo `dynamic_routes` (tipi di vista); `FlowLimits` alias di `ActuatorLimits`; `fallback` e `destination` nelle viste del registro.
- **`yggdrasil-heimdall`**: `Mode::DynamicRoute`, `FlowKind`, `open_ends`, limitatore per (tenant, tipo) con tetto di piattaforma comune, campi `fallback`/`destination` di `FlowRun`. **`yggdrasil-ari`**: `StasisEvent::Start` con `context` e `state`.
- **`yggdrasil-telephony`**: `dynamic_route.rs` (collezione, CRUD, controlli), `config_gen_dynamic_routes.rs` (costanti, context), `dynamic_route_dialplan` in `config_gen_apps.rs`, `Ref::DynamicRoute` e `check_call_graph` (giro e catena) in `references.rs`. **Server**: `flows/session.rs` per due tipi di flusso, `services/dynamic_routes.rs`, `FlowSecretReferences`, `api_v1/dynamic_routes.rs`, `ui_dynamic_routes.rs`, `tui_channel/dynamic_routes.rs`. **UI** e **TUI**: editor dei passi estratto in un componente comune, pagine e schermate nuove, rotte in entrata con `DestinationChoices`.

**Tech Stack:** Rust (axum 0.8, tokio, utoipa 5, serde, mongodb, jiff); Leptos con rust-ui; ratatui; Asterisk 22.11 (ARI); bash, python3 e i telefoni `vmphone.py` per la `f5c`.

**Spec:** `docs/superpowers/specs/2026-12-17-phase5-dynamic-routes-design.md` (autorità; i § e i Ruling numerati senza `P` sono suoi). Precedenti: la spec e il piano del pezzo 2 (`docs/superpowers/plans/2026-12-17-phase5-engine-actuators.md`), ADR-0007 (`docs/progress/DECISIONS.md`), `crates/yggdrasil-server/src/flows/`, `crates/yggdrasil-telephony/src/{actuator.rs,references.rs,config_gen_apps.rs}`. `TELEPHONY_MIGRATIONS` 22, `HEIMDALL_MIGRATIONS` 1 (invariato), seed ACL 17, 27 moduli (23 concedibili).

## Global Constraints

- **Git**
  - Il branch parte da `develop` dopo il commit di spec e piano.
  - Worktree `.claude/worktrees/phase5-dynamic-routes`, branch `feat/phase5-dynamic-routes`. I task paralleli lavorano in due worktree, **A** (quello del branch) e **B** (`.claude/worktrees/phase5-dynamic-routes-b`, da `feat/phase5-dynamic-routes` dopo il task che li precede); B si unisce al branch appena verde e si ricrea per la coppia successiva.
  - **Ogni worktree ha il proprio `target/`**: mai un `CARGO_TARGET_DIR` condiviso fra checkout. `target/site` è una copia vera (`cp -a`). L'archivio di Asterisk (`asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`) si collega in `asterisk-build/dist/` di ogni worktree con `ln -f` dal checkout principale.
  - Commit in italiano, **senza alcuna attribuzione AI**: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - **Nessun push.** Mai `git stash`. A fine branch, merge locale in `develop`. Non toccare i file non tracciati del checkout principale: `uas.out`, `uas.pid`, `.superpowers/`, `.claude/`.
- **Lingua:** testi, commenti, commit e documenti in italiano con gli accenti corretti. Identificatori Rust, percorsi, campi e codici della v1 in inglese (`dynamic_route`, `open_ends`, `chain_too_long`, …).
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali, configurazione, script e file non Rust.
- **Qualità:**
  - Nessun `unwrap`, `expect`, `panic!` o `todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e con `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, puliti, in due chiamate separate. **Mai `cargo fmt --all` senza `--check`**: si formattano solo i file toccati (`rustfmt --edition 2024 <file>`). I task che toccano script chiudono con `bash -n` (e `python3 -m py_compile` per i `.py`); `shellcheck` non è installato: annotarlo nel log del task.
  - Nessun messaggio della v1, del pannello o della TUI riporta il testo di serde, MongoDB, `reqwest` o ARI: testo nostro, dettaglio nel log a livello `debug`.
  - **Segreti mai** in `Debug`, log, audit, errori, risposte o registro delle esecuzioni (corpo della richiesta `null` se il passo ha `auth`, risposta con `***`); mai un numero di telefono, il valore di una variabile, un corpo, il valore di un'intestazione o la query di un URL in un log (§19; dell'URL solo `origin()`).
- **Test**
  - **Solo** con `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p <crate> <filtro>`, in primo piano: il comando intero va scritto ogni volta (nextest sotto). Un solo binario `tests/it` per crate: i moduli nuovi del server stanno in `crates/yggdrasil-server/tests/it/` e quelli di telephony in `crates/yggdrasil-telephony/tests/it/`, registrati tutti dal Task 1 nei rispettivi `main.rs`. `--all` una volta sola, nel Task 9.
  - **Mai test in background, mai due giri di test insieme** fra agenti o fra worktree: il pool MongoDB è condiviso. Al più due compilazioni insieme. Nei task paralleli chi finisce di compilare aspetta il lock: `flock` lo garantisce, non aggirarlo.
  - Server HTTP di prova solo sul loopback con la politica dei test di `webhooks::net`.
  - Se sccache dà «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*`, `yggdrasil-demo*`, `nervous_ritchie` né il pool `yggdrasil-test-mongo-*`. Mai `pkill -f` né attese con `pgrep -f`: fermare e aspettare per PID. **I fixer non toccano mai container né binari della demo.**
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **Prove end-to-end:**
  - Tarball: `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/ui/build-site.sh`, poi `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh` (entrambi vogliono la chiave).
  - `packaging/install-test.sh <sistema>` con `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub` e `YGGDRASIL_AGE_DIR=$HOME/.config/yggdrasil-dev/age-static` esportati, sezioni ridotte con `E2E_SECTIONS`. **Debian-12, poi alpine-3.22, in sequenza, mai in parallelo.**
  - La **16s** si prova solo se `uname -r` è uguale al nome di una cartella di `/usr/lib/modules`; altrimenti la si esclude da `E2E_SECTIONS` e si scrive nel log del task e nel JOURNAL «16s non provata: kernel `<uname -r>`, moduli `<elenco>`». 16i, 16l e f4f instabili sotto carico: rilanciate da sole prima di dichiararle rosse.
- **UI:** solo componenti e blocchi rust-ui (`Card`, `Table`/`ListGrid`, `Badge`, `Button`, `Tabs`, `Sheet`, `AlertDialog`, `DropdownMenu`, `Collapsible`, `Popover`, `Switch`, `Checkbox`, `Field`, `Input`, `Textarea`, `Select`, `Alert`, `Empty`, `sonner`, `PageHeader`, `drag_and_drop`), nessun controllo nativo né shell a mano; ammesso solo markup di sola lettura (`ul`, `p`, `pre`). Cambiano solo i file elencati nei Task 1, 6 e 7; ogni altro diff in `crates/yggdrasil-ui`, `crates/yggdrasil-tui`, `src/ui_*.rs` o `src/tui_channel/` è un errore.
- **Invarianti:**
  - Ogni uscita anomala di un instradamento (fine senza `goto`, `failed`, `timed_out`, `rejected`, `goto` non raggiungibile, server assente o fermo, `T`, `i`, `STASISSTATUS=FAILED`, `YGG_FLOW_HANDLED` vuoto, orfani della riconciliazione, spento) porta all'exten `err`, cioè al ripiego. Solo `hangup` chiude e `CallerHangup` non fa nulla.
  - `TIMEOUT(absolute)=0` è il primo passo di `err` e di ogni `g…` anche nel context nuovo, e il server lo scrive prima di ogni `continue`.
  - Il tenant e il flusso vengono solo dagli argomenti di `Stasis()` (`route,{slug},{id}` o `actuator,{slug},{id}`) e il context dello `StasisStart` deve essere quello atteso; `None` non passa (→ `leave_in_place`).
  - Il controllo di giri e catene (`check_call_graph`) lo chiamano **tutti** gli scrittori di un nodo.
  - Nessuna rotta v1, server function o operazione TUI esegue un passo: l'inventario `no_ui_route_calls_resolve` del pezzo 1 resta verde.
- **Compatibilità:** cambiano di proposito `yggdrasil-wire` (`destination`, `actuators`, `dynamic_routes`), `yggdrasil-heimdall` (`compile`, `concurrency`, `runs`, `limits`), `yggdrasil-ari` (`stasis`) e i consumatori di `StasisEvent::Start` (solo `..`), `yggdrasil-telephony` (`references`, `route`, `follow_me`, `config_gen*`, `migrations.rs`, i cinque chiamanti di `reject_cycle`), `yggdrasil-acl` (`Module::ALL` +1, seed 17), `backup/catalog.rs`, `services/{mod,audit,error,actuators}.rs`, `api_v1/{mod,error}.rs`, `flows/`, `tenant.rs` e `main.rs` (`FlowSecretReferences`), le rotte in entrata di UI e TUI. Aggiornare solo i test esistenti che contano moduli, versioni, migrazioni, collezioni del backup, operazioni della TUI o tipi di destinazione.
- **e2e esistente da aggiornare (Task 8):** le tre righe di controllo del seed ACL di `packaging/test/in-container-test.sh` (`grep -qE '^migrazioni yggdrasil-acl (.*,)?8,9,10,11,12,13,14,15,16$'`, oggi alle righe ~11521, ~12424, ~13306) diventano `…,15,16,17$` con il testo del `check` aggiornato; la f4b conta **23** moduli concedibili (oggi `= "(22, set())"`, riga ~14747, e il testo del `check`).
- **Valori**

  | Voce | Valore |
  |---|---|
  | argomenti Stasis | `route,{slug},{id}` (`ROUTE_ARG = "route"`); attuatori invariati |
  | context | `tenant-{slug}-dyn_{nome}` (`context_name` se lungo); exten `s`, `g` + 12 esadecimali, `err` (ripiego), `T`, `i` |
  | `flow.kind` | `dynamic_route` nel registro, nella v1 e nei `Reference` del portafoglio |
  | collezione | `dynamic_routes` (telephony, `TENANT_INCLUDED`, indice unico `name_1`) |
  | migrazioni | `TELEPHONY_MIGRATIONS` 22 «instradamenti dinamici: indice unico di dynamic_routes»; `down` lo toglie; heimdall invariato |
  | limiti | 200 instradamenti per tenant (`MAX_DYNAMIC_ROUTES_PER_TENANT`); catena 3 (`MAX_DYNAMIC_CHAIN`); 50 esecuzioni per tenant (`MAX_ROUTE_RUNS_PER_TENANT`); attuatori 20; piattaforma 200 in comune; `total_s` 10-900 (120); passi come il pezzo 2 |
  | nome | `validate_identifier` (ASCII, cifre, `_`, 1-64), non `new`, unico, non modificabile |
  | modulo | `DynamicRoutes`, «Instradamenti dinamici», «Destinazioni che decidono dove va la chiamata con una sequenza di passi: chiamate HTTP, condizioni, audio, cifre»; ultimo in `Module::ALL`; seed 17 `grant_dynamic_routes_to_builtin_roles`: `Scrittura` a `tenant-admin`; concedibile ad applicazioni e token personali (27 moduli, 23 concedibili) |
  | audit | `dynamic_route.create` (soggetto `<nome>`), `dynamic_route.update` (campi cambiati, `steps` come «passi»), `dynamic_route.delete` |
  | operazioni v1 | `api_v1.dynamic_routes.list` / `.create` / `.read` / `.update` / `.delete` / `.runs.list` / `.runs.read`; tag `dynamic-routes` |
  | errori nuovi | `TelephonyError::ChainTooLong(Vec<String>)` → 409 `chain_too_long` con `users`; ripiego assente o inesistente → 422 `field: "fallback"` |
  | riferimento | `Ref::DynamicRoute(nome)`, testo `dynamic_route <nome>`; vault: `Reference { kind: "dynamic_route", id, name: <nome> }`, etichetta «Instradamento dinamico {nome}» |
  | pannello | gruppo «Automazioni», voce «Instradamenti dinamici» dopo «Attuatori», `/:tenant/admin/dynamic-routes` e `/:tenant/admin/dynamic-routes/:id`, `DynamicRoutes: Elenco`; avviso del §17.1 testuale |
  | TUI | `dynamic_routes_list`, `dynamic_route_get`, `dynamic_route_create`, `dynamic_route_update`, `dynamic_route_delete`, `dynamic_route_runs_list`, `dynamic_route_run_get` |
  | e2e | sezione `f5c` dopo la `f5b` e prima della 17, `[f5c]=16c`; prefisso `f5c`; proposti (da verificare liberi, Task 8 Step 1): interni 694 (A) e 695 (B), DID 0612000700, chiamanti del trunk 0699887701 (moroso) e 0699887702 (buono), porte 5146-5149 e 18111, nomi `f5c*`, audio `f5c_attesa`, segreto `f5c-crm`, coda `f5c-coda` |

## Ruling del piano

**Punti aperti della spec, decisi dal controllore:** si accettano il Ruling 2 (nessun campo `fallback` in `Mode`: il ripiego è l'exten `err`), il Ruling 4 (rami aperti non bloccanti, avviso `open_ends`, ripiego a tempo di chiamata; coerente con la scomposizione), il Ruling 10 (rotte in entrata con `DestinationChoices` condivise in pannello e TUI) e il Ruling 11 (`try_acquire(tenant, kind)`, 50 per tenant per gli instradamenti).

Scelte che la spec lascia aperte, nel formato della spec (§22). Numerate `P`.

- P1. Ruling: `heimdall::runs::FlowKind { Actuator, DynamicRoute }` con `as_str()` (`"actuator"`, `"dynamic_route"`), `stasis_arg()` (`"actuator"`, `"route"`) e `from_stasis_arg(&str) -> Option<FlowKind>`; `FlowRef.kind` resta `String` scritto da `as_str` — un solo posto per i due nomi del Ruling 1, nessuna migrazione dei documenti — costo: nessuno.
- P2. Ruling: `ConcurrencyLimiter::new(actuator_per_tenant: usize, route_per_tenant: usize, platform: usize)`, `try_acquire(&self, tenant: &str, kind: FlowKind) -> Option<Permit>`, contatori per `(String, FlowKind)` e uno di piattaforma; `Permit` ricorda il tipo — Ruling 11 — costo: nessuno.
- P3. Ruling: `open_ends(steps: &[Step]) -> Vec<String>`: lista vuota → il suo percorso; ultimo passo `goto`/`hangup` → nulla; ultimo passo `if` → si scende in `then` ed `else` (percorsi `"{i}.then"`, `"{i}.else"`, prefissati da quello della lista padre con `.`); altrimenti il percorso della lista. Lista principale `""`; un `if` che non è l'ultimo passo non produce voci (i suoi rami proseguono); `on_error` non si visita — l'esempio della spec (`else` vuoto → `["0.else"]`) ne discende — costo: una lista con un `if` finale annota i rami e non la lista.
- P4. Ruling: tipi di vista in `yggdrasil-wire/src/dynamic_routes.rs`: `DynamicRouteSummary { id, name, description, enabled, fallback: Destination, step_count, last_outcome }`, `DynamicRouteDetail { …, external_class, limits: FlowLimits, steps, problems, open_ends, created_at, updated_at }`, `DynamicRouteInput`, `DynamicRoutePatchInput` (senza `name`); `FlowRunSummary` riceve `fallback: bool` e `FlowRunDetail` anche `destination: Option<Destination>` (in `actuators.rs`, `#[serde(default)]`) — come P10 del pezzo 2 — costo: nessuno.
- P5. Ruling: `references::check_call_graph(db, from: Ref, steps: &[CallStep<'_>]) -> Result<(), TelephonyError>` sostituisce `reject_cycle` (che sparisce) e fa prima il giro (`Cycle`) poi la catena: grafo dei passi automatici con la modifica applicata, per ogni nodo il massimo numero di `Ref::DynamicRoute` su un cammino che lo attraversa (DFS con memo dei massimi in avanti e all'indietro), oltre `MAX_DYNAMIC_CHAIN` → `ChainTooLong(percorso)` — §11 — costo: un passaggio di grafo in più per scrittura.
- P6. Ruling: la sessione decide la fine con `FlowKind`: `fn leave(ari, channel, context, kind, end) -> (RunEnd, bool /* fallback */)`; per `DynamicRoute` `Completed` → `to_err` con `fallback: true`; `finish_run` riceve `fallback` e, se vero, la `destination` del ripiego letta all'ammissione — §10.2-§10.3 — costo: nessuno.
- P7. Ruling: `list_runs` riceve `fallback: Option<bool>`; v1 filtro `fallback` sulle rotte degli instradamenti, assente su quelle degli attuatori — §16 — costo: nessuno.
- P8. Ruling (e2e caso 11): il «server fermo» si fa come la f5b caso 15, con `kill -STOP "$(svc_pid)"` e `kill -CONT`, non con `svc_stop`/`systemctl stop`: fermare il servizio ferma anche Asterisk (nota 3 in testa alla f5b), mentre il caso vuole Asterisk vivo; «riavvio» = `kill -CONT` e `wait_for 30 health_is_200` — è ciò che la spec intende con «come la f5b caso 15» — costo: nessuno.
- P9. Ruling (e2e caso 4): la risposta pigra si prova come la f5b caso 3, contando con `sipp_count prov <telefono> 'SIP/2.0 180'` prima e dopo; in più il chiamante resta senza `200` all'`INVITE` finché A squilla in modo `ring` (la `call` del chiamante gira in una subshell in background attesa per PID, A `incoming` e poi `answer`) — `call` di `vmphone.py` torna solo al 2xx — costo: nessuno.
- P10. Ruling (ricevitore di prova): `whreceiver.py` riceve un ottavo argomento facoltativo, il file dei numeri morosi (un numero per riga, riletto a ogni richiesta, nella `/work` del container alt, scritto con `run.sh put-file`); `/f5c/crm/<numero>` (ogni metodo) risponde 200 `{"moroso": true}` se il numero è nel file, `{"moroso": false}` altrimenti; `/f5c/slow/<numero>` risponde `{"moroso": false}` dopo 10 s (la riga del registro è scritta prima dell'attesa, come `/f5b/slow`); la f5c avvia un proprio ricevitore `f5c-rx` sulla porta 18111 e lo ferma con `sipp_relay alt stop f5c-rx` (caso 7) — §20.2, §23 — costo: nessuno.

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (ADR e contratti) da solo, per primo.
- **Task 2** (heimdall: `open_ends`, limitatore per tipo; worktree **B**) e **Task 3** (telephony; worktree **A**) **in parallelo** dopo il Task 1: crate disgiunti; il Task 2 tocca in più solo `crates/yggdrasil-server/src/flows/{mod.rs,session.rs}` per la nuova firma del limitatore (`FlowKind::Actuator`), file che il Task 3 non tocca.
- **Task 4** (sessione, worktree **A**) e **Task 5** (servizio, v1, `FlowSecretReferences`, worktree **B**) **in parallelo** dopo che 2 e 3 sono nel branch: file disgiunti (Task 4: `src/flows/`, `tests/it/flows_*.rs`; Task 5: `services/{dynamic_routes,actuators,error,mod}.rs`, `api_v1/{dynamic_routes,error}.rs`, `tenant.rs`, `main.rs`, `tests/it/{dynamic_routes_service,api_v1_dynamic_routes,vault_service,api_v1_vault}.rs`).
- **Task 6** (pannello, worktree **B** ricreato) parte appena il Task 5 è nel branch, anche se il Task 4 è ancora in A.
- **Task 7** (TUI) dopo i Task 4 e 6. **Task 8** (`f5c`) dopo il 7. **Task 9** (suite completa, documenti, merge) da solo, ultimo.

## Review Focus

1. **`Completed` di un instradamento mappato sul riaggancio** (lo sbaglio più facile del refactor della sessione), e ogni altra uscita anomala: atteso `continue` verso `err` con `fallback: true`. Test `route_completed_goes_to_fallback`, `route_failures_go_to_err` (Task 4) e `fallback_err_resets_timeout_first` (Task 3).
2. **Context dello `StasisStart` assente o diverso** (evento senza `dialplan`, canale `;2` di una consultazione): atteso `leave_in_place` senza documento quando non coincide, nessuna `get_variable` di `CONTEXT`/`CHANNEL(state)`. Test `start_without_dialplan_has_no_context` (Task 1), `route_context_mismatch_left_in_place`, `no_context_or_state_reads_on_entry` (Task 4).
3. **Catena allungata da un nodo intermedio** (IVR o coda modificati fra due instradamenti, senza giri): atteso 409 `chain_too_long` anche salvando l'IVR. Test `chain_of_four_rejected_via_ivr_update` (Task 3).
4. **`open_ends` con `if` annidati, rami vuoti, `on_error` con `goto`, `if` finale con un solo ramo terminale**: atteso l'elenco di P3, esatto. Test `open_ends_rules` (Task 2).
5. **Permesso rilasciato nel contatore sbagliato** (drop o panic di una sessione di instradamento): atteso posto liberato fra gli instradamenti e sulla piattaforma, attuatori intatti. Test `permits_by_kind_released_on_drop_and_panic` (Task 2).

---

### Task 1: ADR, contratti, migrazione, modulo e `StasisStart` (da solo, per primo)

**Files:**
- Create: `crates/yggdrasil-wire/src/dynamic_routes.rs`; `crates/yggdrasil-telephony/src/{dynamic_route.rs,config_gen_dynamic_routes.rs}` (solo costanti e tipi del Produces); `crates/yggdrasil-server/src/services/dynamic_routes.rs` (solo tipi); `crates/yggdrasil-server/src/api_v1/dynamic_routes.rs` (`ROUTES = &[]`, `Doc` vuoto); `crates/yggdrasil-server/src/ui_dynamic_routes.rs` (commento del modulo); `crates/yggdrasil-server/tests/it/{dynamic_routes_service,api_v1_dynamic_routes,ui_dynamic_routes,dynamic_routes_backup}.rs` (vuoti, registrati in `tests/it/main.rs`); `crates/yggdrasil-telephony/tests/it/dynamic_routes.rs` (vuoto, registrato)
- Modify: `docs/progress/DECISIONS.md` (ADR-0007, paragrafo «**Pezzo 3 — instradamento dinamico**» col testo del §7 della spec); `crates/yggdrasil-wire/src/{destination.rs,actuators.rs,lib.rs}`; `crates/yggdrasil-heimdall/src/{compile.rs,limits.rs,runs.rs}`; `crates/yggdrasil-ari/src/stasis.rs` e i consumatori di `StasisEvent::Start` (pattern con `..`); `crates/yggdrasil-telephony/src/{lib.rs,references.rs,route.rs,migrations.rs,config_gen_apps.rs,config_gen.rs,follow_me.rs}`; `crates/yggdrasil-acl/src/{module,grants,seed}.rs`; `crates/yggdrasil-server/src/{lib.rs,backup/catalog.rs,services/mod.rs,services/audit.rs,api_v1/mod.rs}`; i `match` su `DestinationKind` in UI (`crates/yggdrasil-ui/src/pages/destination.rs`, `crates/yggdrasil-ui/src/server/{call_apps,routes}.rs`, `crates/yggdrasil-server/src/{ui_call_apps,ui_routes}.rs`) e TUI (`crates/yggdrasil-tui/src/ui/destination.rs`) solo per l'etichetta «Instradamento dinamico» (gli elenchi veri arrivano nei Task 6 e 7)

**Interfaces:**
- Produces (wire): `DestinationKind::DynamicRoute` (`as_storage_str` → `"dynamic_route"`; `number` = nome); `pub type FlowLimits = ActuatorLimits`; i tipi di P4.
- Produces (heimdall): `Mode::DynamicRoute` (compila come `Actuator`); `FlowKind` di P1; `limits::{MAX_DYNAMIC_ROUTES_PER_TENANT = 200, MAX_DYNAMIC_CHAIN = 3, MAX_ROUTE_RUNS_PER_TENANT = 50}`; `FlowRun { …, #[serde(default)] fallback: bool, #[serde(default)] destination: Option<Destination> }`; commento di `FlowRef::kind` corretto in `dynamic_route`.
- Produces (ari): `StasisEvent::Start { channel: String, args: Vec<String>, context: Option<String>, state: Option<String> }` da `channel.dialplan.context` e `channel.state`.
- Produces (telephony): `dynamic_route::{DYNAMIC_ROUTES_COLLECTION = "dynamic_routes", DynamicRoute { id, name, description, enabled, fallback: Destination, external_class: Option<String>, limits: FlowLimits, steps: Vec<Step>, created_at, updated_at }}`; `config_gen_dynamic_routes::{ROUTE_ARG = "route", pub fn dynamic_route_context(slug: &str, name: &str) -> String}`; `Ref::DynamicRoute(String)` (`is_call_step` vero, testo `dynamic_route <nome>`, `target_of` lo restituisce); `validate_destination` accetta `DynamicRoute` con `validate_identifier`; follow-me rifiuta `dynamic_route` (Ruling 9); `TELEPHONY_MIGRATIONS` 22; in `destination_goto` e `AppTargets::steps` il ramo `DynamicRoute` → `Goto(dynamic_route_context,s,1)` se `exists` (falso finché il Task 3 non carica gli instradamenti, quindi `or_hangup`); `InboundTargets::steps` come `Actuator`.
- Produces (acl): `Module::DynamicRoutes` ultimo, concedibile ad applicazioni e token personali; seed 17 con `down`.
- Produces (server): `dynamic_routes` in `TENANT_INCLUDED`; costanti d'audit `DYNAMIC_ROUTE_CREATE`/`_UPDATE`/`_DELETE`.

- [x] **Step 1: Ricognizione** con `codebase-memory-mcp`: i consumatori di `StasisEvent::Start`; i punti del §9 della spec (righe citate da verificare su `develop`); `actuator_dialplan` e `AppTargets::new` in `config_gen_apps.rs`; i cinque chiamanti di `reject_cycle`; `admit`, `leave`, `reject`, `reconcile` di `flows/`; `ActuatorSecretReferences` in `tenant.rs` e `main.rs`; `InboundFormOptions` e `inbound_route_options`. Esito in `docs/progress/tasks/2026-12-17-ricognizione-instradamenti.md` (scostamenti dalla spec compresi).
- [x] **Step 2: ADR.** Paragrafo del §7 della spec in fondo ad ADR-0007 con data 2026-12-17.
- [x] **Step 3: Test dei contratti.** wire: `destination_json_unchanged` con un documento `dynamic_route`, `dynamic_route_detail_roundtrip`, `flow_run_fallback_defaults_false`. heimdall: `goto_exten_of_dynamic_route_is_stable` (valore scritto a mano), `flow_kind_names` (`as_str`, `stasis_arg`, `from_stasis_arg("route")`), `route_mode_compiles_like_actuator`. ari: `start_carries_context_and_state` (`StasisStart` con `dialplan.context` = `tenant-acme-dyn_x`, `state` = `Ring`), `start_without_dialplan_has_no_context` (→ `None`). acl: `dynamic_routes_module_listed_and_grantable` (27 moduli, 23 concedibili), seed 17 accanto al 16. telephony: `follow_me_rejects_dynamic_route`, `dynamic_route_destination_validated` (nome non identificatore → errore). server: `wire_invariance` (schema di `DestinationKind` invariato salvo `dynamic_route`), `dynamic_routes_backed_up` in `dynamic_routes_backup.rs`, conteggi di `Module::ALL`, migrazioni e collezioni aggiornati.
- [x] **Step 4: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-wire` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-ari stasis`. Atteso: FAIL.
- [x] **Step 5: Implementare** i Produces.
- [x] **Step 6: Eseguire e vedere passare.** Gli stessi comandi, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-heimdall`, `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-acl dynamic_routes seed`, `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony route references follow_me config_gen` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server wire_invariance api_v1_inventory:: backup_ dynamic_routes_backup:: tenant_migrations flows_`. Atteso: PASS, snapshot del dialplan invariati.
- [x] **Step 7: fmt e clippy puliti**
- [x] **Step 8: Commit.** `feat: contratti dell'instradamento dinamico e context nello StasisStart`

### Task 2: `open_ends` e limitatore per tipo (heimdall, worktree B, dopo il Task 1, parallelo al Task 3)

**Files:**
- Create: `crates/yggdrasil-heimdall/src/open_ends.rs`
- Modify: `crates/yggdrasil-heimdall/src/{concurrency.rs,lib.rs}`, `crates/yggdrasil-server/src/flows/{mod.rs,session.rs}` (solo la nuova firma: `ConcurrencyLimiter::new(MAX_RUNS_PER_TENANT, MAX_ROUTE_RUNS_PER_TENANT, MAX_RUNS_PLATFORM)` e `try_acquire(tenant, FlowKind::Actuator)`)
- Test: unitari nei file

**Interfaces:**
- Consumes: Task 1 (`FlowKind`, limiti, `Step`).
- Produces: `pub fn open_ends(steps: &[Step]) -> Vec<String>` (P3); `ConcurrencyLimiter` di P2.

- [ ] **Step 1: Test.** `open_ends_rules`: `[http, goto]` → `[]`; `[http]` → `[""]`; `[]` → `[""]`; `[if{then:[goto], else:[]}]` → `["0.else"]`; `[http, if{then:[hangup], else:[set]}]` → `["1.else"]`; `[if{then:[goto], else:[goto]}, set]` → `[""]`; `[http{on_error:[goto]}]` → `[""]`; cinque `if` annidati con il ramo più interno aperto → `["0.then.0.then.0.then.0.then.0.else"]`; `[if{then:[if{then:[goto],else:[goto]}], else:[goto]}]` → `[]`. `permits_by_kind_released_on_drop_and_panic`: con `new(20, 50, 200)`, 50 `try_acquire(t, DynamicRoute)` riusciti e il 51° `None`, poi 20 `Actuator` riusciti per lo stesso tenant; drop di un permesso di instradamento e panic di un task che ne tiene un altro → due posti liberi fra gli instradamenti, nessuno fra gli attuatori; `platform_cap_shared_across_kinds` (con `new(200, 200, 200)`: 150 instradamenti + 50 attuatori, il successivo di entrambi i tipi `None`). I test esistenti del limitatore aggiornati alla firma nuova.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-heimdall open_ends concurrency`. Atteso: FAIL.
- [ ] **Step 3: Implementare** i Produces e adeguare i due file del server.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server flows_app::`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat(heimdall): rami aperti e concorrenza per tipo di flusso`

### Task 3: Instradamenti in telephony (worktree A, dopo il Task 1, parallelo al Task 2)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/{dynamic_route.rs,config_gen_dynamic_routes.rs,config_gen_apps.rs,config_gen.rs,references.rs,route.rs,error.rs,lib.rs,actuator.rs,ivr.rs,queue.rs,follow_me.rs,ring_group.rs}`
- Test: `crates/yggdrasil-telephony/tests/it/dynamic_routes.rs`, snapshot del dialplan in `crates/yggdrasil-telephony/tests/it/snapshots/`

**Interfaces:**
- Consumes: Task 1 (`DynamicRoute`, costanti, `Ref::DynamicRoute`, `Mode::DynamicRoute`, `goto_exten`), `compile` e `CompiledFlow::{sounds, destinations}` del pezzo 2.
- Produces (`dynamic_route`): `create_dynamic_route(db: &Database, route: &DynamicRoute) -> Result<ObjectId, TelephonyError>`; `update_dynamic_route(db, &DynamicRoute) -> Result<bool, TelephonyError>` (`name` invariato); `delete_dynamic_route(db, id: &ObjectId) -> Result<bool, TelephonyError>` (`InUse` se citato); `find_dynamic_route(db, id) -> Result<Option<DynamicRoute>, TelephonyError>`; `find_dynamic_route_by_name`; `list_dynamic_routes`; `count_dynamic_routes`; `check_dynamic_route` (nome con `validate_identifier` e diverso da `new`, unico → `AlreadyExists`; `compile(…, Mode::DynamicRoute)`; audio e destinazioni esistenti; ripiego validato ed esistente → `TelephonyError::InvalidFallback(String)` (422 `field: "fallback"`); `external_class` obbligatoria se un `goto` o il ripiego sono `external`; limite 200 → `LimitReached`; `check_call_graph`), righe dei passi in `InvalidSteps` come gli attuatori.
- Produces (`references`): `check_call_graph` di P5 al posto di `reject_cycle` nei cinque chiamanti di oggi e negli instradamenti; `TelephonyError::ChainTooLong(Vec<String>)`; `collect_uses` dagli instradamenti (audio di `play` e `read_digits.prompt`, destinazioni dei `goto`, ripiego, classe esterna); `call_steps` con l'instradamento come nodo e `goto` più ripiego come passi automatici; `ensure_destination_exists` usa `find_dynamic_route_by_name`.
- Produces (dialplan): `dynamic_route_dialplan(&self, route: &DynamicRoute) -> String` accanto ad `actuator_dialplan`: `s` (`hop_guard`, `Set(YGG_FLOW_HANDLED=)`, `Set(TIMEOUT(absolute)=3)`, `Stasis(yggdrasil-heimdall,route,{slug},{id})`, i due `GotoIf` verso `err`); spento: `s` solo `Goto(err,1)`; un `g…` per destinazione distinta (`RESET_TIMEOUT` per primo); `err` = `Set(TIMEOUT(absolute)=0)` più `AppTargets::steps` del ripiego (classe esterna compresa; ripiego sparito → `Hangup` con `warn` nel log del generatore); `T` e `i` → `err`. `AppTargets` carica gli instradamenti e `exists` riconosce `DynamicRoute`.

- [ ] **Step 1: Test** in `tests/it/dynamic_routes.rs`: `crud_roundtrip_name_immutable`; `name_rules` (`new`, `a-b`, 65 caratteri → errore; doppio → `AlreadyExists`); `limit_200`; `fallback_required_and_existing` (inesistente → `InvalidFallback`); `external_class_required_by_fallback`; `invalid_steps_rows`; `in_use_from_every_place` (rotta in entrata, regola oraria, opzione, `no_input` e `invalid` di IVR, ring group, tre uscite di coda, lotto di parcheggio, filtro segretaria, `goto` di un attuatore, `goto` e ripiego di un altro instradamento → `InUse` con `dynamic_route <nome>` fra gli utenti); `cycles_rejected` (A → A via ripiego, A → B → A, A → IVR `no_input` → A, attuatore → A → attuatore); `ivr_option_does_not_count`; `chain_of_three_allowed`, `chain_of_four_rejected_on_route_save`, `chain_of_four_rejected_via_ivr_update` (c1 → IVR → c2 → c3 ammessa; poi `no_input` di un IVR fra c3 e un c4 nuovo che allunga la catena → `ChainTooLong` salvando l'IVR); dialplan: `dynamic_route_context_snapshot`, `goto_extens_one_per_distinct_destination`, `fallback_err_resets_timeout_first` (prima riga di `err` e di ogni `g…` = `Set(TIMEOUT(absolute)=0)`), `disabled_goes_straight_to_fallback`, `t_and_i_go_to_err`, `missing_fallback_hangs_up`, `inbound_and_ivr_goto_dynamic_route_context`.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony dynamic_routes::`. Atteso: FAIL.
- [ ] **Step 3: Implementare** i Produces.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony` (snapshot esistenti invariati, giri di IVR, code, follow-me, ring group e attuatori verdi). Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat(telephony): instradamenti dinamici, catene e dialplan del ripiego`

### Task 4: Sessione per due tipi di flusso (worktree A, dopo i Task 2 e 3, parallelo al Task 5)

**Files:**
- Modify: `crates/yggdrasil-server/src/flows/{session.rs,reconcile.rs,mod.rs}`
- Test: `crates/yggdrasil-server/tests/it/{flows_app,flows_logs}.rs`

**Interfaces:**
- Consumes: Task 1 (`StasisEvent::Start` con `context`/`state`, `FlowKind`, `FlowRun.fallback`), Task 2 (limitatore), Task 3 (`find_dynamic_route`, `dynamic_route_context`, `ROUTE_ARG`).
- Produces: `admit(mongo, args) -> Option<Admitted>` con `struct Admitted { slug, db, flow: FlowRef, context: String, enabled: bool, steps: Vec<Step>, mode: Mode, total_s: u32, kind: FlowKind, fallback: Option<Destination> }`; controllo `context` dello `Start` = `Admitted.context` (`None` o diverso → `leave_in_place`, nessun documento); stato del canale da `state` (non risposto → `ring`); `leave` di P6; `finish_run` con `fallback`/`destination`; `reject` con `fallback: true` per gli instradamenti; riconciliazione: orfani degli instradamenti → `err` come gli attuatori; log `info` di fine con `kind` e `fallback`, prefisso «flussi:».

- [ ] **Step 1: Test** in `flows_app.rs` (ARI finto, Mongo del pool): `route_admitted`; `route_context_mismatch_left_in_place` (context diverso e `None`); `no_context_or_state_reads_on_entry` (il finto non riceve `get_variable` di `CONTEXT` né `CHANNEL(state)`); `route_goto_continues_to_hashed_exten`; `route_completed_goes_to_fallback` (fine senza `goto` → `continue` a `err`, `completed`, `fallback: true`, `destination` = ripiego); `route_failures_go_to_err` (`failed`, `timed_out`, `goto` mancante → `err`, `fallback: true`); `route_rejected_over_50` (51ª sessione dello stesso tenant → `rejected`, `fallback: true`, mentre un attuatore entra ancora); `route_hangup_step_hangs_up`; `every_continue_resets_timeout` esteso agli instradamenti; `reconcile_route_orphan_to_err`; i test degli attuatori esistenti restano verdi (`Completed` → riaggancio). In `flows_logs.rs`: `route_never_logs_secret_or_number` (cattura a `trace`, marcatore di segreto e numero assenti; assert positivo sulla riga `info` di fine con `kind=dynamic_route`).
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server flows_`. Atteso: FAIL.
- [ ] **Step 3: Implementare** i Produces.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server call_services_ lifecycle`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat: sessione dei flussi per attuatori e instradamenti dinamici`

### Task 5: Servizio, `FlowSecretReferences` e rotte v1 (worktree B, dopo i Task 2 e 3, parallelo al Task 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/{dynamic_routes.rs,actuators.rs,error.rs,mod.rs}`, `crates/yggdrasil-server/src/api_v1/{dynamic_routes.rs,error.rs,actuators.rs}` (`fallback` nei corpi del registro), `crates/yggdrasil-server/src/{tenant.rs,main.rs}`, `crates/yggdrasil-heimdall/src/runs.rs` (solo il filtro di P7)
- Test: `crates/yggdrasil-server/tests/it/{dynamic_routes_service,api_v1_dynamic_routes}.rs`; `vault_service.rs` e `api_v1_vault.rs` aggiornati

**Interfaces:**
- Consumes: Task 3 (CRUD di telephony, `ChainTooLong`, `InvalidFallback`), Task 2 (`open_ends`), `list_runs`/`get_run`, il servizio degli attuatori come modello (`may_use_secrets`, righe a tre strati, mascheramento del registro).
- Produces (`services::dynamic_routes`): `list(state, tenant, page, q, enabled) -> Page<DynamicRouteSummary>`; `get(state, tenant, id) -> DynamicRouteDetail` (con `problems` e `open_ends`); `create(state, tenant, actor, DynamicRouteInput, may_use_secrets: bool) -> DynamicRouteDetail`; `update(state, tenant, actor, id, DynamicRoutePatchInput, may_use_secrets: bool) -> DynamicRouteDetail`; `delete(state, tenant, actor, id)`; `runs(state, tenant, id, page, outcome, since, fallback: Option<bool>, personal_data: bool) -> Page<FlowRunSummary>`; `run(state, tenant, id, run_id, personal_data) -> FlowRunDetail`; risoluzione per nome per pannello e TUI (`get_by_name`).
- Produces: `pub struct FlowSecretReferences` (attuatori e instradamenti; `Reference { kind: "dynamic_route", id, name }`) al posto di `ActuatorSecretReferences` in `tenant.rs` e `main.rs`; `ServiceError::ChainTooLong { path }` → 409 `chain_too_long` con `users`; `InvalidFallback` → 422 `field: "fallback"`.
- Produces (v1): le 7 rotte del §16 con le operazioni dei Valori; `name` nel `PATCH` → 422 `field`; schemi `DynamicRouteBody`, `DynamicRouteDetailBody`, `NewDynamicRouteBody`, `DynamicRoutePatchBody`; `FlowRunBody`/`FlowRunDetailBody` con `fallback` (e `destination` nel dettaglio); tag `dynamic-routes` con la descrizione del §16 e il testo del §17.1.

- [ ] **Step 1: Test** in `dynamic_routes_service.rs`: `create_get_update_delete_with_audit` (soggetto `f5c_moroso`, `steps` come «passi»); `open_ends_in_response`; `rows_merge_three_layers`; `auth_requires_vault_write` (`may_use_secrets: false` con `auth` → 403, anche per un `PATCH` di `steps` che aggiunge un `auth`; `PATCH` senza `steps` → ok); `runs_masked_without_personal_data`; `secret_in_use_lists_dynamic_route`. In `api_v1_dynamic_routes.rs`: `crud_and_codes` (200, 201 con `Location`, 204, 404, 409 `conflict` sul nome, `in_use` con `users`, `limit_reached`, `cycle`, `chain_too_long`; 422 con `rows`, `field: "fallback"`, `name` nel `PATCH`; 403 senza modulo e con `auth` senza `Vault: Scrittura`); `runs_filter_fallback_and_cursor`; `vault_delete_in_use_has_dynamic_route` (409 con `users` che contiene `dynamic_route f5c_moroso`); gli inventari delle rotte v1 passano.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server dynamic_routes_service:: api_v1_dynamic_routes:: api_v1_inventory::`. Atteso: FAIL.
- [ ] **Step 3: Implementare** i Produces.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server vault_service:: api_v1_vault:: actuators_service:: api_v1_actuators::`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat: servizio e rotte v1 degli instradamenti dinamici`

### Task 6: Pannello (worktree B, dopo il Task 5; può sovrapporsi alla coda del Task 4)

**Files:**
- Create: `crates/yggdrasil-ui/src/dynamic_routes.rs` (testi, avviso del §17.1), `crates/yggdrasil-ui/src/pages/{flow_steps.rs,dynamic_routes.rs,dynamic_route_runs.rs}`, `crates/yggdrasil-ui/src/server/dynamic_routes.rs` (`DynamicRoutesBackend` e server function)
- Modify: `crates/yggdrasil-ui/src/{app.rs,layout.rs,lib.rs,vault.rs,server/mod.rs,server/manage.rs,server/call_apps.rs,server/routes.rs,pages/mod.rs,pages/actuator_steps.rs,pages/actuators.rs,pages/actuator_runs.rs,pages/destination.rs,pages/inbound_routes.rs,pages/inbound_rules.rs}`, `crates/yggdrasil-server/src/{ui_dynamic_routes.rs,ui_manage.rs,ui_call_apps.rs,ui_routes.rs}`
- Test: `crates/yggdrasil-server/tests/it/ui_dynamic_routes.rs`; `ui_routing.rs` e `ui_call_apps.rs` aggiornati

**Interfaces:**
- Consumes: Task 5 (`services::dynamic_routes::*`), tipi di P4, `ui_call_apps::choices`, la traduzione dei percorsi di `crates/yggdrasil-ui/src/actuators.rs`.
- Produces: `pages/flow_steps.rs` con l'editor estratto da `actuator_steps.rs` (parametri: scelte, funzione di salvataggio, modalità `FlowKind`; in modalità instradamento `Alert` dell'avviso non chiudibile, `Alert` dei rami aperti tradotti «Passo 3 → Altrimenti: finisce senza destinazione, la chiamata va al ripiego» con bordo d'avviso sull'ultima `Card` del ramo, `Badge` «Scrive?» sugli `http` non `GET`/`HEAD`, «Riaggancia» con la descrizione «Chiude la chiamata senza destinazione»); `actuator_steps.rs` diventa un sottile involucro; `DestinationChoices.dynamic_routes` con `DynamicRoutes: Elenco`; `DestinationType` con «Instradamento dinamico» e `href` `/{t}/admin/dynamic-routes/{nome}`; `InboundFormOptions { trunks, choices: DestinationChoices }` (Ruling 10) e pagine delle rotte e delle regole con il selettore condiviso (`full_editor` falso per un tipo non elencato, come oggi); voce di menu, elenco, pagina con `Tabs` «Passi»/«Impostazioni»/«Esecuzioni» (colonna «Ripiego» con `Badge` «Sì», destinazione finale nel `Sheet`); etichetta «Instradamento dinamico {nome}» nell'elenco «usato da» del portafoglio.

- [ ] **Step 1: Test.** `ui_dynamic_routes_requires_module`; `ui_dynamic_routes_crud_rows_and_open_ends`; `ui_runs_masked_without_personal_data`; `inbound_options_choices_by_permission` (`inbound_route_options` elenca attuatori e instradamenti solo con `Actuators: Elenco` e `DynamicRoutes: Elenco`, caselle e sale coi loro moduli); `vault_used_by_label_dynamic_route`; `ui_routes_declared` e `ui_server_fns_match_declarations` passano; i test di rendering di `ui_actuators.rs` restano verdi dopo l'estrazione dell'editor.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server ui_dynamic_routes:: ui_routing:: ui_routes ui_server_fns`. Atteso: FAIL.
- [ ] **Step 3: Implementare** con soli componenti rust-ui: prima l'estrazione dell'editor (attuatori invariati), poi le pagine nuove e le rotte in entrata.
- [ ] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server ui_actuators:: ui_vault:: ui_call_apps::` e `timeout -s KILL 900 cargo check -p yggdrasil-ui --features ssr` (e `hydrate` se il target `wasm32` è installato; altrimenti scriverlo nel resoconto). Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat(ui): pagina Instradamenti dinamici, editor dei passi comune, scelte delle rotte in entrata`

### Task 7: TUI (dopo i Task 4 e 6)

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/{flow_steps.rs,dynamic_routes.rs}`, `crates/yggdrasil-server/src/tui_channel/dynamic_routes.rs`
- Modify: `crates/yggdrasil-tui/src/{protocol.rs,ui/mod.rs,ui/manage.rs,ui/shell.rs,ui/actuator_steps.rs,ui/actuators.rs,ui/destination.rs,ui/inbound_routes.rs,ui/route_rules.rs,ui/vault.rs}`, `crates/yggdrasil-server/src/tui_channel/{mod.rs,dispatch.rs}`
- Test: test della TUI accanto a quelli degli attuatori; `crates/yggdrasil-server/tests/it/{tui_channel,tui_contract}.rs`

**Interfaces:**
- Consumes: Task 6 (`DynamicRoutesBackend`, `InboundFormOptions.choices`, traduzione dei percorsi), Task 4 (registro con `fallback`).
- Produces: operazioni `DynamicRoutesList`, `DynamicRouteGet`, `DynamicRouteCreate`, `DynamicRouteUpdate`, `DynamicRouteDelete`, `DynamicRouteRunsList`, `DynamicRouteRunGet` coi tag dei Valori; `ui/flow_steps.rs` con l'albero estratto da `actuator_steps.rs` e la modalità (riquadro dell'avviso in cima, rami aperti con `!` e una riga in fondo, metodo non di lettura segnato); schermata «Instradamenti dinamici» accanto ad «Attuatori» (elenco, dettaglio con ripiego, `problems`, `open_ends`, impostazioni col selettore condiviso per il ripiego, cancellazione con `in_use`, registro con «ripiego»); rotte in entrata e regole orarie con `InboundFormOptions.choices`; «instradamento dinamico» nel selettore e nell'elenco «usato da» del portafoglio.

- [ ] **Step 1: Test.** `op_name_is_the_wire_tag_for_every_variant` (+7); gemello del test che filtra i nomi `actuator*` (`protocol.rs` ~3137) per `dynamic_route*`; `tui_dynamic_routes_requires_module` e `tui_dynamic_routes_rows` nel canale; schermata: `route_editor_shows_notice_and_open_ends`, `destination_picker_offers_dynamic_route`, `inbound_route_uses_shared_choices`; i test di `actuator_steps` restano verdi.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-tui dynamic_route protocol inbound` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server tui_channel tui_contract`. Atteso: FAIL.
- [ ] **Step 3: Implementare.**
- [ ] **Step 4: Eseguire e vedere passare.** Gli stessi comandi, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-tui actuator`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat(tui): schermata Instradamenti dinamici e scelte delle rotte in entrata`

### Task 8: Prova end-to-end f5c (dopo il Task 7)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f5c` dopo la `f5b`, `[f5c]=16c` in `deps`, `f5c` in `known` dopo `f5b`, commento in testa alla sezione coi dati verificati liberi; righe del seed ACL e conteggio della f4b dei Global Constraints), `packaging/test/sipp/whreceiver.py` (P10)

- [ ] **Step 1: Ricognizione.** Grep sull'intero script: verificare liberi i dati proposti nei Valori (interni, DID, chiamanti, porte, nomi) o sceglierne altri, e scriverli nel commento della sezione. Rileggere nella f5b il caso 3 (risposta pigra contata con `sipp_count … 'SIP/2.0 180'`), il caso 15 (`kill -STOP "$(svc_pid)"`, `kill -CONT`, `wait_for 30 health_is_200`) e la nota 3 in testa alla f5b, gli aiuti `f5b_ph`/`f5b_pv`, `f5b_rx_mark`/`f5b_rx_is`, `f5b_nruns`/`f5b_new_run_is`, l'avvio di `whreceiver.py` con `sipp_relay alt pystart` e il suo arresto con `sipp_relay alt stop`; confermare P8 e P9 prima di scrivere i casi 4 e 11.
- [ ] **Step 2: Ricevitore.** In `whreceiver.py` l'ottavo argomento facoltativo e i percorsi `/f5c/crm/<numero>` e `/f5c/slow/<numero>` di P10 (docstring aggiornata; percorsi della f5b invariati). `python3 -m py_compile packaging/test/sipp/whreceiver.py`.
- [ ] **Step 3: Scrivere la sezione** con i casi 1-17 del §20.2 della spec: telefoni A e B nel container dei telefoni, due `vmphone.py` nel container del provider (`--user` moroso e buono) che chiamano dal trunk prov; ricevitore `f5c-rx` sulla 18111 col file dei morosi; caso 4 con P9 (180 in più, nessun `200` finché A squilla, poi `answer`) e `Authorization: Bearer <marcatore>` col numero nel percorso; caso 7 con `sipp_relay alt stop f5c-rx` e riavvio del ricevitore dopo; caso 11 con P8; registro letto con `fallback`, `outcome`, codice, durata del passo; caso 3 anche dalle opzioni del modulo del pannello (`inbound_route_options` elenca `f5c_moroso`); casi 12-16 come scritti; pulizia completa nel caso 17.
- [ ] **Step 4: Righe esistenti.** Le tre righe del seed ACL passano a `…,15,16,17$` (testo del `check` aggiornato con il seed 17 «DynamicRoutes»); la f4b conta 23 (`= "(23, set())"` e testo «… più Vault, Actuators e DynamicRoutes della Fase 5»).
- [ ] **Step 5: `bash -n packaging/test/in-container-test.sh`**; `shellcheck` non installato, annotato nel log.
- [ ] **Step 6: Prova.** Tarball ricostruito come nei Global Constraints, poi `E2E_SECTIONS=f4a,f4b,f5a,f5b,f5c` su debian-12 e, finita quella, su alpine-3.22. Atteso: 0 FALLITO.
- [ ] **Step 7: Commit.** `test(e2e): sezione f5c dell'instradamento dinamico`

### Task 9: Suite completa, documenti, merge (da solo, ultimo)

- [ ] **Step 1:** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh --all` in primo piano. Atteso: tutto verde.
- [ ] **Step 2:** tarball ricostruito (`build-site.sh`, poi `build-release.sh`, entrambi con `YGGDRASIL_SIGNING_KEY`), giri completi di `packaging/install-test.sh` su debian-12 e poi alpine-3.22 (con la 16s se il kernel lo permette). Atteso: 0 FALLITO.
- [ ] **Step 3:** revisione finale del branch e ondata di correzioni.
- [ ] **Step 4:** documenti: `docs/progress/STATE.md`, `docs/progress/JOURNAL.md` (voce «Fase 5, pezzo 3» con prove, Ruling P8-P10, backlog del §24 della spec), `docs/roadmap.md` (pezzo 3 chiuso), `docs/mongodb.md` (`dynamic_routes`, campi `fallback` e `destination` di `flow_runs`).
- [ ] **Step 5:** merge locale in `develop`, rimozione dei worktree e del branch.
