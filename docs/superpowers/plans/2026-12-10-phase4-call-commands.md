# Comandi sulle chiamate (Fase 4, pezzo 5) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** click-to-call, riaggancio, attesa e ripresa, trasferimento cieco e assistito su ogni chiamata controllabile, dalla v1, con il permesso nuovo `CallControl`; i comandi agiscono solo sui canali e sui bridge del server (ADR-0006) e compaiono negli eventi `call.*` e nello storico. Prova end-to-end `f4e`.

**Architecture:**
- **Dialplan** (`yggdrasil-telephony`): context `tenant-{slug}-sys_c2cring` (squillo dell'interno per il click-to-call, con `DIALPLAN_EXISTS` prima), `tenant-{slug}-sys_cmd_{n}` (instradamento come l'interno), `tenant-{slug}-sys_cmdtr_{n}` (cieco: `YGG_CALLER` e `YGG_OUT_CID` dell'interno) e `tenant-{slug}-sys_cmdas_{n}` (identità e registrazioni dell'interno).
- **Server** (`crates/yggdrasil-server/src/calls/`): la sessione del pezzo 4 cresce con due lati simmetrici, bridge d'attesa `holding`, gambe di consultazione e click-to-call; il runner risolve le parti (`BRIDGEPEER`) e scrive i marcatori come eventi utente ARI `YggStep`; il dispatcher riceve i comandi da una coda in `ServicesShared`. Servizio `services::call_control` sopra, handler v1 sottili.
- **Storico ed eventi**: il collettore impara le gambe nuove e i marcatori `click_to_call`, `api_hold`, `api_resume`, `api_transfer`; l'inseguitore del pezzo 3 ne ricava `call.held`, `call.resumed`, `call.transferred`.

**Tech Stack:** Rust (axum 0.8, tokio, utoipa, `yggdrasil-ari`), dialplan di Asterisk 22.11, prova in Python con la sola libreria standard e SIPp come lo spike del pezzo 4. Nessuna dipendenza nuova nel `Cargo.lock`.

**Spec:** `docs/superpowers/specs/2026-12-10-phase4-call-commands-design.md` (autorità; i § citati sono suoi). Decisione: ADR-0006 in `docs/progress/DECISIONS.md` (su ADR-0005). Modello del pezzo precedente: `docs/superpowers/plans/2026-12-10-phase4-stasis-calls.md`.

## Global Constraints

- **Git**
  - Il branch parte da `develop`, che contiene il merge del pezzo 4 (`git log develop --oneline | grep -i "phase4-stasis"`), e dai commit di ADR-0006, spec e piano.
  - Worktree `.claude/worktrees/phase4-call-commands`, branch `feat/phase4-call-commands`. Ogni worktree, anche quelli dei task paralleli, ha il proprio `target/`: mai un `CARGO_TARGET_DIR` condiviso. `target/site` è una copia vera (`cp -a`).
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - Nessun push. A fine branch, merge locale in `develop`. Non toccare i file non tracciati del checkout principale: `uas.out`, `uas.pid`, `.superpowers/`, `.claude/`.
- **Lingua:** testi, commenti, commit e documenti in italiano con gli accenti corretti. Identificatori Rust in inglese. Nomi di context, variabili di canale, argomenti di `Stasis()`, id di bridge e canali, `kind` dei marcatori e `code` degli errori esattamente come nei Valori.
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità:**
  - Nessun `unwrap`, `expect`, `panic!` o `todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e con `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, puliti, in due chiamate separate.
- **Test**
  - **Solo** con `packaging/dev/test.sh -p <crate> <filtro>`. Per il server, i test d'integrazione sono moduli di `crates/yggdrasil-server/tests/it/`, e un file nuovo si registra in `tests/it/main.rs`. `--all` una volta sola, nel Task 10.
  - Mai test in background, mai due giri di test insieme fra agenti o fra worktree: il pool MongoDB è condiviso e lo script fa `flock`.
  - Se sccache dà «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f`: fermare per PID.
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **UI:** nessuna pagina nuova; se un test o una vista del pannello elenca i moduli, solo componenti e blocchi rust-ui (nessun controllo nativo).
- **Invarianti:**
  - Il server non costruisce né legge stringhe di `Dial()`; negli `endpoint` dei `Local` entrano solo lo slug, il numero dell'interno (identificatore) e `to` validato con `^\+?[0-9*#]{1,32}$`.
  - Nessun numero esterno né CallerID nei log dei moduli `calls` e `call_control`, nelle variabili dei marcatori e nei dettagli dell'audit.
  - I comandi non chiamano mai ARI su canali che non sono della sessione (canali dei telefoni dietro un `;2`), salvo le letture di `BRIDGEPEER` e dei nomi per la risoluzione delle parti.
  - Nessun tipo di evento nuovo, nessuna collezione, nessuna migrazione degli utenti, nessuna pagina del pannello o della TUI.
- **Compatibilità:**
  - Cambiano di proposito: il testo del dialplan (solo i tre context nuovi, quindi gli snapshot `insta`), `Module::ALL` da 20 a 21 e i test che contano i moduli, il seed delle ACL a 11, `AppOriginate` (campo `other_channel_id`), il trait `ServicesAri` (metodo `user_event`) e i suoi finti, il `CallRegistry` (registrazione già allo squillo, campi nuovi di `CallHandle`) con i test di `calls_app` che lo leggono.
  - Ogni altro test esistente modificato è un errore, in particolare quelli di `cdr::collector`, `cdr_stasis`, `cdr_writer`, `events_calls`, `events_extensions`, `call_services_*` e `api_v1_calls` (`GET /api/v1/calls/active`).
- **End-to-end:** sezione nuova `f4e` di `packaging/test/in-container-test.sh`, su debian-12 e alpine-3.22. Nessun pacchetto nuovo nelle immagini di prova. Le 16x e la f4d restano verdi.
- **Valori**

  | Voce | Valore |
  |---|---|
  | modulo | `CallControl`, «Controllo delle chiamate», «Click-to-call, riaggancio, attesa e trasferimento delle chiamate degli interni.»; `Module::ALL` = 21 (ultimo); seed 11: `tenant-admin` Scrittura, `privacy-admin` Nessuno |
  | context | `tenant-{slug}-sys_c2cring` (exten = numero dell'interno); `tenant-{slug}-sys_cmd_{n}` (`include => {plan.outgoing}`); `tenant-{slug}-sys_cmdtr_{n}` e `tenant-{slug}-sys_cmdas_{n}` (exten `_[*#+0-9]!`) |
  | variabile | `YGG_C2C_TO` (`C2C_TO_VAR`), scritta dal server come `_YGG_C2C_TO` |
  | gamba d'anello | `Local/{A}@tenant-{slug}-sys_c2cring/n`, `channelId=ygg-c2c-{k}`, `otherChannelId=ygg-c2c-{k}-2`, `{k}` 16 cifre esadecimali, `appArgs=c2c,{slug}`, `callerId={D}`, `timeout=30` (`C2C_RING_TIMEOUT_S`) |
  | gamba verso `D` | `Local/{D}@tenant-{slug}-sys_cmdas_{A}/n`, `ygg-leg-ygg-c2c-{k}` e `-2`, `appArgs=leg,{slug}`, `originator=ygg-c2c-{k}` |
  | consultazione | `ygg-cns-{uniqueid}-{j}` e `-2` (`j` da 1); cieco verso `sys_cmdtr_{A}`, assistito verso `sys_cmdas_{A}`; `appArgs=leg,{slug}` |
  | bridge | `ygg-call-{uniqueid}` (`mixing`), `ygg-hold-{uniqueid}` (`holding`); per il click-to-call `{uniqueid}` = `ygg-c2c-{k}` |
  | marcatori | `POST /ari/events/user/YggStep?application={ARI_APP}&source=channel:{id}`, corpo `{"variables": {…}}`; `kind` = `click_to_call` (`extension`), `api_hold` (`party`), `api_resume` (`party`), `api_transfer` (`from`, `mode`) |
  | rotte | `POST /api/v1/calls`, `GET /api/v1/calls`, `GET /api/v1/calls/{id}`, `DELETE /api/v1/calls/{id}`, `POST /api/v1/calls/{id}/hold`, `…/resume`, `…/transfer`, `…/transfer/complete`, `…/transfer/cancel` |
  | errori | spec §9.5: `extension_not_allowed`, `call_not_controllable`, `call_not_answered`, `not_a_party`, `already_held`, `not_held`, `transfer_in_progress`, `no_transfer`, `click_to_call_pending`, `too_many_pending`, `call_control_unavailable` |
  | limiti | 1 click-to-call in corso di avvio per interno (finché `D` non risponde o la chiamata finisce), 10 per tenant; risposta della sessione entro 5 s e scadenza della richiesta 5 s (comando scaduto scartato); `BRIDGEPEER` al più 4 passi |
  | registro | una chiamata del pezzo 4 si registra allo squillo della gamba (`answered: false`), un click-to-call all'originate |
  | audit | `calls.click_to_call`, `calls.hangup`, `calls.hold`, `calls.resume`, `calls.transfer`, `calls.transfer_complete`, `calls.transfer_cancel` |
  | e2e | sezione `f4e`, `[f4e]=16c` in `e2e_select`, dopo la `f4d` e prima della 17; interni 156, 157 e 158 (porte 5115, 5116 e 5117), numero esterno `0699887756`, applicazioni `f4e-crm` e `f4e-lettore`, prefisso `f4e_` |

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (prova su Asterisk, fixture, contratti) da solo, per primo. Gli altri partono solo con il resoconto scritto e i ripieghi applicati alla spec e al piano (Step 6 del Task 1).
- Dopo il Task 1, **in parallelo** in worktree separati (al più due che compilano insieme, giri di test in fila):
  - **Task 2**: dialplan, solo `crates/yggdrasil-telephony`;
  - **Task 3**: modulo `CallControl` e seed 11, `crates/yggdrasil-acl` e i test che contano i moduli;
  - **Task 4**: ARI, `crates/yggdrasil-ari` e il trait `ServicesAri` con i finti;
  - **Task 5**: storico ed eventi, `cdr/collector.rs`, `events/calls.rs` e i loro test.

  Conflitti attesi solo in `crates/yggdrasil-server/tests/it/main.rs`; li risolve chi fa il merge per secondo.
- **Task 6** (macchina a stati) dopo il Task 4.
- **Task 7** (runner, dispatcher, riconciliazione, registro) dopo il Task 6.
- **Task 8** (servizio e v1) dopo i Task 3 e 7.
- **Task 9** (prova `f4e`) dopo i Task 2, 5 e 8.
- **Task 10** (suite completa, prove complete, documenti, merge) alla fine, da solo.

## Review Focus

1. **Parte isolata dopo un errore a metà**: `remove_from_bridge` riuscito e `add_to_bridge` nel bridge d'attesa fallito; consultazione creata e `dial` fallito; marcatore fallito. Atteso: ritorno allo stato di prima o chiusura dell'intera chiamata, 503 `call_control_unavailable`, mai una parte fuori da ogni bridge. Test nel Task 6 (`failed_move_rolls_back`, `failed_consult_dial_restores`) e nel Task 7 (`ari_error_mid_command_never_isolates`).
2. **Chiusura in cascata sbagliata**: la fine del lato di chi trasferisce, della consultazione, del lato in attesa o di un canale già chiuso dal server. Atteso: solo le transizioni del §11.2 della spec; mai la chiusura del trasferito per l'uscita di chi trasferisce. Test nel Task 6 (`leaving_channel_does_not_close_call`, `actor_gone_completes`, `transferee_gone_keeps_consult`) e nel Task 7 (`blind_transfer_events_in_any_order`).
3. **Tenant e ambito**: `id` di un altro tenant, slug prefisso (`acme`, `acme-100`), `extension` di un altro tenant o di una postazione, applicazione senza `CallControl`, ambito `Only` con un altro interno. Atteso: 404, 403 o 422 e nessuna chiamata ARI. Test nel Task 7 (`other_tenant_not_found`, `prefix_slug_not_found`) e nel Task 8 (`scope_all_and_only`, `extension_validation`, `foreign_call_404`).
4. **Classe aggirata o numero sporco**: `to` con `,`, `&`, `(`, lettere, spazi, `@`, più di 32 caratteri; numero che la classe dell'interno non permette. Atteso: 422 su `to` per il formato, nessuno squillo dell'interno senza strada (`DIALPLAN_EXISTS`). Test nel Task 8 (`to_validation`) e nel Task 2 (`c2c_ring_checks_route_before_dial`); caso 9 della f4e.
5. **Storico ed eventi dei comandi**: `caller` del click-to-call, `transfer` dall'API uguale a quello dal telefono, nessun `call.started` per le gambe nuove, nessun numero nei marcatori. Test nel Task 5 (`cdr_commands::*`, `events_calls::api_markers`, `markers_carry_no_numbers`).

---

### Task 1: Prova su Asterisk 22.11, fixture e contratti

**Files:**
- Create: `packaging/test/sipp/spike-call-commands/` (`Dockerfile`, `run.sh`, `inside.sh`, `pjsip.conf`, `extensions.conf` con `sys_dial`, `sys_dleg` del pezzo 4 e i tre context del §6.2 scritti a mano, `spike.py` driver ARI sul modello di `packaging/test/sipp/spike-stasis-calls/`), `docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`
- Create: `crates/yggdrasil-server/tests/fixtures/cdr/commands/<scena>.jsonl` (le dieci scene del §17)
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs` (solo i contratti, senza usarli)

**Interfaces:**
- Produces (`yggdrasil_telephony::config_gen`): `pub fn c2c_ring_context(slug: &str) -> String` (`tenant-{slug}-sys_c2cring`), `pub fn cmd_context(slug: &str, number: &str) -> String` (`tenant-{slug}-sys_cmd_{number}`), `pub fn cmdtr_context(slug: &str, number: &str) -> String` (`tenant-{slug}-sys_cmdtr_{number}`), `pub fn cmdas_context(slug: &str, number: &str) -> String` (`tenant-{slug}-sys_cmdas_{number}`), `pub const C2C_TO_VAR: &str = "YGG_C2C_TO"`, `pub const C2C_RING_TIMEOUT_S: u32 = 30`, `pub const STEP_EVENT: &str = "YggStep"` (se non esiste già una costante equivalente: in quel caso si riusa), `pub const MARKER_CLICK_TO_CALL`, `MARKER_API_HOLD`, `MARKER_API_RESUME`, `MARKER_API_TRANSFER: &str` (i `kind` dei Valori).
- Produces: fixture JSONL nel formato di `tests/fixtures/cdr/stasis/*.jsonl`, scene `c2c_external_answered`, `c2c_internal_answered`, `c2c_extension_no_answer`, `c2c_no_route`, `c2c_destination_busy`, `api_hold_resume`, `api_blind_by_callee`, `api_blind_by_caller`, `api_attended_complete`, `api_attended_cancel`.
- Produces: il resoconto con una riga per V1-V9 (spec §17), verdetto **REALIZZABILE**, **REALIZZABILE CON AVVERTENZA** o **IRREALIZZABILE**, e i vincoli per i task.

- [x] **Step 1: Verifica dei prefissi.** Con grep sul generatore: nessun context generato da un nome scelto dall'utente può cominciare con `sys_`. Annotare l'esito nel resoconto.
- [x] **Step 2: Prova V1, V4, V5 e V8** (originate del `Local` d'anello, eventi utente ARI, `BRIDGEPEER`, `DIALPLAN_EXISTS` con `include`): da queste dipendono la forma del click-to-call, dei marcatori e della risoluzione delle parti. Se una fallisce, si applica il suo ripiego.
- [x] **Step 3: Prova V2, V3, V6 e V7.** Per V2 e V3 si contano i pacchetti RTP verso il telefono e verso il provider, come nella prova del pezzo 4.
- [x] **Step 4: Registrazione delle dieci fixture (V9).** Dalle fixture si tolgono gli indirizzi IP della rete di prova; i marcatori si scrivono con l'evento utente ARI (o con il ripiego di V4).
- [x] **Step 5: Contratti.** Aggiungere a `config_gen.rs` le funzioni e le costanti, con il test unitario `commands_contract_values` che le confronta con i Valori. Eseguire `packaging/dev/test.sh -p yggdrasil-telephony commands_contract`. Atteso: PASS.
- [x] **Step 6: Resoconto e ripieghi.** Scrivere il resoconto (tabella degli esiti, ambiente, registro, vincoli). Per ogni voce non **REALIZZABILE** applicare il ripiego del §17: nota datata nella spec (§17 e i § toccati), in ADR-0006 se cambia il meccanismo, e nei passi dei Task 2, 5, 6, 7 e 9 di questo piano. Se V6 o V7 sono **IRREALIZZABILI**, o se un esito non ha ripiego, fermarsi e chiedere al coordinatore con l'evidenza (eventi ARI grezzi, log SIPp).
- [x] **Step 7: fmt e clippy puliti**
- [x] **Step 8: Commit.** `test: prova su Asterisk dei comandi sulle chiamate, fixture e contratti`

### Task 2: Dialplan — squillo del click-to-call e context «come l'interno» (parallelo ai Task 3, 4 e 5)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs` (i tre context nella costruzione del tenant, accanto a `sys_dial` e `sys_dleg`), `config_gen_apps.rs` (una variante di `phone_steps` senza le opzioni di registrazione, o un parametro che le esclude)
- Test: crea `crates/yggdrasil-telephony/tests/it/commands_dialplan.rs` (registrato in `tests/it/main.rs`); snapshot riaccettati

**Interfaces:**
- Consumes: i contratti del Task 1; `phone_steps`, `caller_profile`, `recording.occupant_steps`, `plan.outgoing`, `dial_step`.
- Produces: nel dialplan di ogni tenant `[tenant-{slug}-sys_c2cring]` (sempre) e, per ogni interno con numero identificatore, non postazione e non chiuso, `[tenant-{slug}-sys_cmd_{n}]`, `[tenant-{slug}-sys_cmdtr_{n}]` e `[tenant-{slug}-sys_cmdas_{n}]` con i passi del §6.2.

- **Nota del 2026-12-10 (Task 1, resoconto `docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`)**: V8 REALIZZABILE, nessun ripiego. `DIALPLAN_EXISTS(tenant-…-sys_cmd_{n},${YGG_C2C_TO},1)` segue `include` e pattern (`_0X.` della classe, interno di `sys_internal`), è falso con una classe senza rotte e con un numero senza strada; `Hangup(1)` del `;2` chiude senza far squillare l'interno. Il context d'anello resta quello del §6.2; i passi `Set(CALLERID(num)=…)` di `sys_cmdas_` danno alla destinazione l'identità dell'interno (provato).
- [x] **Step 1: Test** in `commands_dialplan.rs`:
  - `c2c_ring_text`: per l'interno `101` di `acme`, nell'ordine: `Set(YGG_C2C_TO=${FILTER(0-9*#+,${YGG_C2C_TO})})`, `GotoIf` su `LEN` verso `refuse`, `GotoIf` su `DIALPLAN_EXISTS(tenant-acme-sys_cmd_101,${YGG_C2C_TO},1)` verso `refuse`, i passi di `phone_steps` con `Gosub(tenant-acme-sys_dial,…)`, `Hangup(${YGG_DIALCAUSE})`, `(refuse)Hangup(1)`;
  - `c2c_ring_checks_route_before_dial`: il `DIALPLAN_EXISTS` precede il primo `Gosub(tenant-acme-sys_dial`;
  - `c2c_ring_without_recording_options`: con una regola di registrazione «in entrata» per `101`, gli argomenti delle opzioni del `Gosub` nel context d'anello sono vuoti;
  - `c2c_ring_with_desk_and_contacts`: interno a più contatti e con postazione occupabile → `contacts_steps` e `desk_steps` come in `phone_steps`;
  - `cmd_context_includes_outgoing`: senza classe `include => tenant-acme`; con la classe `base` `include => tenant-acme-cos_base`; con una classe sparita il solo context interno (come `plan.outgoing`);
  - `cmdtr_sets_caller_and_out_cid_only`: `Set(YGG_CALLER=101)`, `Set(YGG_OUT_CID=…)` (il CallerID in uscita di `101`, vuoto senza), `Goto(tenant-acme-sys_cmd_101,${EXTEN},1)`; nessun `Set(CALLERID(`;
  - `cmdas_sets_profile_then_goto`: `Set(CALLERID(num)=101)`, `Set(CALLERID(name)=…)`, `Set(YGG_OUT_CID=…)`, `Set(YGG_CALLER=101)`, i passi di `occupant_steps`, `Goto(tenant-acme-sys_cmd_101,${EXTEN},1)`;
  - `no_cmd_for_desks_or_closed`: nessun `sys_cmd_`/`sys_cmdtr_`/`sys_cmdas_` per una postazione, per un interno chiuso e per un numero che non è un identificatore;
  - `tenant_without_extensions_has_c2cring`;
  - i test del pezzo 4 `no_bare_dial`, `hangup_keeps_dial_cause`, `inherited_vars_complete`, `no_g_or_f_options` sul tenant completo, che ora contiene i context nuovi.
- [x] **Step 2: Eseguire e vedere fallire.** `packaging/dev/test.sh -p yggdrasil-telephony commands_dialplan::`. Atteso: FAIL.
- [x] **Step 3: Implementare** i tre context secondo il §6.2 e i Valori; nessun `UserEvent` in questi context.
- [x] **Step 4: Snapshot e test esistenti.** `cargo insta review` deve mostrare solo i context aggiunti. Eseguire `packaging/dev/test.sh -p yggdrasil-telephony` con i filtri `config_gen`, `stasis_dialplan`, `commands_dialplan`, `contacts_dialplan`, `queue_followme_dialplan`, `recording`. Atteso: PASS.
- [x] **Step 5: Il server compila e i suoi test sul dialplan passano.** `packaging/dev/test.sh -p yggdrasil-server config:: telephony_end_to_end`. Atteso: PASS.
- [x] **Step 6: fmt e clippy puliti**
- [x] **Step 7: Commit.** `feat: context del dialplan per il click-to-call e per instradare come un interno`

### Task 3: Modulo `CallControl` e seed 11 (parallelo ai Task 2, 4 e 5)

**Files:**
- Modify: `crates/yggdrasil-acl/src/module.rs` (variante, `ALL`, `label_it`, `description_it`), `crates/yggdrasil-acl/src/seed.rs` (versione 11, come la 10 di `Applications`), i test che contano i moduli (`yggdrasil-acl/src/grants.rs`, `crates/yggdrasil-server/tests/it/{api_v1_applications.rs,api_v1_users.rs,users_service.rs,roles_service.rs,tui_channel.rs}`, `crates/yggdrasil-server/src/services/roles.rs` se ha un conteggio), più gli altri che il compilatore o i test segnalano
- Test: unitari in `module.rs` e `seed.rs`

**Interfaces:**
- Produces: `Module::CallControl` (serializzato `"CallControl"`), ultimo di `Module::ALL: [Module; 21]`; seed 11 con `CALL_CONTROL_GRANTS = [("tenant-admin", Module::CallControl, Level::Scrittura), ("privacy-admin", Module::CallControl, Level::Nessuno)]`, l'aggiunta idempotente e la rimozione da tutti i ruoli del tenant, come la 10.

- [x] **Step 1: Test.** `call_control_module` (etichetta e descrizione dei Valori, ultimo in `ALL`, `ALL.len() == 21`); `seed_11_grants_call_control` (dopo il seed `tenant-admin` ha Scrittura, `privacy-admin` Nessuno; un secondo giro non cambia nulla; la rimozione toglie le grant da tutti i ruoli); `call_control_grantable_to_applications` (un'applicazione può ricevere `CallControl`, a differenza di `Users` e `Applications`).
- [x] **Step 2: Eseguire e vedere fallire.** `packaging/dev/test.sh -p yggdrasil-acl call_control seed_11`. Atteso: FAIL.
- [x] **Step 3: Implementare** variante, etichette e seed 11.
- [x] **Step 4: Aggiornare i conteggi.** Solo i numeri 20 → 21 e gli elenchi dei moduli attesi. Eseguire `packaging/dev/test.sh -p yggdrasil-acl` e `packaging/dev/test.sh -p yggdrasil-server api_v1_applications:: api_v1_users:: users_service:: roles_service:: tui_channel:: seed`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: modulo CallControl per il controllo delle chiamate, seed 11`

### Task 4: ARI — eventi utente e `otherChannelId` dell'originate (parallelo ai Task 2, 3 e 5)

**Files:**
- Modify: `crates/yggdrasil-ari/src/bridges.rs` (`AppOriginate`, `originate_to_app`, `user_event`), `crates/yggdrasil-ari/src/lib.rs` (riesportazioni), `crates/yggdrasil-ari/tests/it/channels.rs`
- Modify: `crates/yggdrasil-server/src/call_services/mod.rs` (trait `ServicesAri` e implementazione per `AriClient`), il finto in `crates/yggdrasil-server/tests/it/services_fake/`, gli altri usi di `AppOriginate` (paging e servizi) con `other_channel_id: None`

**Interfaces:**
- Produces (ari): campo `pub other_channel_id: Option<String>` di `AppOriginate` (query `otherChannelId`); `AriClient::user_event(&self, name: &str, application: &str, source_channel: &str, variables: &BTreeMap<String, String>) -> Result<(), AriError>` (`POST /events/user/{name}?application=…&source=channel:{id}`, corpo `{"variables": …}`).
- Produces (`ServicesAri`): `user_event<'a>(&'a self, name: &'a str, application: &'a str, source_channel: &'a str, variables: &'a BTreeMap<String, String>) -> AriFuture<'a, ()>`; il finto registra la chiamata e risponde con un valore configurabile, come gli altri metodi.

- **Nota del 2026-12-10 (Task 1, resoconto `docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`)**: V1 con avvertenza: `AppOriginate` ha in più `pub formats: Option<String>` (query `formats`, assente con `None`; gli altri usi passano `None`), perché la gamba d'anello va originata con `formats=alaw,ulaw` (senza, il `Local` nasce in `slin192` e la voce passa attenuata di 6 dB). Test in più: `originate_formats`. V4: `POST /events/user` risponde 204, e 422 se `source` non esiste più.
- [x] **Step 1: Test** sul server finto di `yggdrasil-ari`: `user_event_request` (percorso `/ari/events/user/YggStep`, query `application=yggdrasil&source=channel%3A1795506737.1` o la codifica equivalente, corpo `{"variables":{"kind":"api_hold","party":"101"}}`); `originate_other_channel_id` (`otherChannelId=ygg-c2c-0123456789abcdef-2` in query; assente quando `None`).
- [x] **Step 2: Eseguire e vedere fallire.** `packaging/dev/test.sh -p yggdrasil-ari channels`. Atteso: FAIL.
- [x] **Step 3: Implementare** i due cambi, il metodo del trait e il finto.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `packaging/dev/test.sh -p yggdrasil-server call_services calls_app paging`. Atteso: PASS, con i test esistenti invariati salvo il finto.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: eventi utente ARI e otherChannelId nell'originate verso un'applicazione`

### Task 5: Storico ed eventi dei comandi (parallelo ai Task 2, 3 e 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/cdr/collector.rs` (§10.3), `crates/yggdrasil-server/src/events/calls.rs` (marcatori `api_hold`, `api_resume`)
- Test: unitari in `collector.rs`; crea `crates/yggdrasil-server/tests/it/cdr_commands.rs`; aggiunte in `tests/it/events_calls.rs` e `tests/it/events_extensions.rs`

**Interfaces:**
- Consumes: le fixture e i contratti del Task 1 (nomi dei context e dei `kind`).
- Produces: nessuna API nuova; il `Collector` e il `CallTracker` danno i record e gli eventi del §10.2-§10.3.

- **Nota del 2026-12-10 (Task 1, resoconto `docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`)**: le fixture sono in `tests/fixtures/cdr/commands/`. Il marcatore del server ha la stessa forma di `UserEvent()` del dialplan (`userevent` con anche `eventname: YggStep`). In `c2c_no_route` il marcatore `click_to_call` **manca** (422: il `;1` era già sparito): il collettore riconosce il click-to-call dal `;2` in `sys_c2cring` (exten = `A`, `ChannelVarset` di `YGG_C2C_TO` = `D`) e dà comunque `caller` = `A`, `outcome` `failed`, passo `click_to_call`; test in più `c2c_without_marker`. Nelle fixture ci sono i playback del tono del server (`PlaybackStarted`/`PlaybackFinished` sul canale del lato risposto) e il bridge `holding`, da ignorare.
- [x] **Step 1: Test.**
  - Unitari: `c2c_legs_are_app_legs` (`sys_c2cring`, `sys_cmd_101`, `sys_cmdtr_101`, `sys_cmdas_101`, con o senza hash nel context); `cmd_leg_dial_is_call_dial`; `c2c_ring_is_not_a_ring_step`; `hold_bridge_not_a_step` (`ygg-hold-*`).
  - `cdr_commands.rs`: un test per fixture con i valori della tabella del §10.3 (`caller`, `callee`, `outcome`, `direction` e i `kind` dei passi nell'ordine); `api_transfer_step_like_phone` (passo `transfer` di `api_blind_by_callee` con gli stessi campi del passo della fixture `stasis/callee_blind_transfer-stasis` a parte i numeri e gli istanti).
  - `events_calls.rs`: `api_markers` (dalle fixture: `call.held` e `call.resumed` con `party.number` = l'interno del marcatore, `call.transferred` con `transfer` = `mode`, `step.from` e `step.subject`; nessun `call.started` in più per le gambe nuove; per `c2c_external_answered` `call.started` con `caller.number` = `A`); `markers_carry_no_numbers` (le variabili dei marcatori nelle fixture non contengono il numero esterno).
  - `events_extensions.rs`: `c2c_and_cmd_legs_ignored`.
- [x] **Step 2: Eseguire e vedere fallire.** `packaging/dev/test.sh -p yggdrasil-server cdr::collector cdr_commands:: events_calls:: events_extensions::`. Atteso: FAIL sui test nuovi.
- [x] **Step 3: Implementare** le regole del §10.3 e i marcatori del §10.2, solo in aggiunta; nessun ramo esistente cambia comportamento.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `cdr_stasis:: cdr_writer:: hotdesk recordings_purge::`. Atteso: PASS, con i test esistenti invariati.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: lo storico e gli eventi riconoscono click-to-call, attese e trasferimenti dall'API`

### Task 6: Macchina a stati dei comandi (dopo il Task 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/calls/session.rs` (o un modulo figlio `calls/control.rs` usato da `CallSession`, scelta del costruttore)
- Test: unitari

**Interfaces:**
- Consumes: `AppOriginate` con `other_channel_id` (Task 4); i contratti del Task 1.
- Produces (puro, nessun I/O, nessun orologio):
  - `pub enum Side { Caller, Leg }` (i due lati del bridge principale dopo la risposta; dopo un trasferimento il lato sostituito cambia canale, non nome);
  - `pub enum Command { Hold, Resume, Transfer { to: String, mode: TransferMode }, Complete, Cancel, Hangup }`, `pub enum TransferMode { Blind, Attended }`;
  - `pub enum CommandError { NotAnswered, NotAParty, AlreadyHeld, NotHeld, TransferInProgress, NoTransfer, Unavailable }` (codici del §9.5);
  - `Input::Command` e le richieste portano la scadenza come istante astratto confrontato da chi chiama: la macchina resta senza orologio; il runner scarta prima di passarlo un comando scaduto (`expired_command_skipped` nel Task 7);
  - ingressi nuovi di `Input`: `Originate { slug: String, extension: String, to: String, id: String }`, `OriginateFailed`, `C2cAnswered`, `Command { command: Command, side: Option<Side> }` (`None` per i comandi senza interno: `Hangup`, `Complete`, `Cancel`), `PartyGone { channel: String }`, `ConsultAnswered`;
  - azioni nuove di `Action`: `Originate(AppOriginate)`, `MoveToHold { channel: String }`, `MoveToMain { channel: String }`, `StartHoldMusic`, `StopHoldMusic`, `Marker { kind: &'static str, vars: Vec<(&'static str, String)> }`, `CreateConsult(AppCreate)`, `DialConsult { caller: String }`, `UpdateRegistry`, `Reply(Result<(), CommandError>)`;
  - `pub fn c2c_request(slug: &str, extension: &str, to: &str, k: &str) -> AppOriginate`, `pub fn consult_request(slug: &str, actor: &str, to: &str, uniqueid: &str, j: u32, mode: TransferMode, originator: &str) -> AppCreate`, `pub fn hold_bridge_id(uniqueid: &str) -> String`;
  - `CallSession::control_state(&self) -> ControlState` con `pub enum ControlState { Ringing, Talking, Consulting, Transferring }`, `held_by(&self) -> Option<Side>`, `channels(&self) -> Vec<String>` (ogni canale del server della sessione).

- **Nota del 2026-12-10 (Task 1, resoconto `docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`)**: ripiego di V2. Azioni in più `StartRingTone { channel: String, ringing: String }` (`play` di `tone:425/1000,0/4000` con id di playback della sessione) e `StopRingTone`; ingresso in più `LegProgress { channel }` (evento `Dial` con `dialstatus` `PROGRESS` o `ANSWER` del `;1` di una gamba o consultazione). Il tono parte **prima del `dial`**: prima di `DialLeg` del click-to-call (sul `;1` d'anello), prima di `DialConsult` del cieco (su `T`, dopo il ritorno dall'attesa) e dell'assistito (sul lato di chi agisce); si ferma al primo `PROGRESS`/`ANSWER` della gamba (`LegProgress`) o alla sua fine (avviato dopo, un 183 immediato lo lascia acceso sopra l'audio del provider); `Complete` con la consultazione che squilla lo sposta su `T`. V3: `StopHoldMusic` **prima** di `MoveToMain` (con il bridge d'attesa vuoto `DELETE …/moh` dà 409). V4: il marcatore `click_to_call` fallito non annulla il click-to-call. Test in più: `ring_tone_before_dial` (`StartRingTone` emessa prima di `DialLeg`/`DialConsult`, `StopRingTone` a `LegProgress`), `ring_tone_until_progress`, `resume_stops_music_first`.
- [x] **Step 1: Test.** Una prova per riga della tabella del §11.2 della spec, e in più:
  - `click_to_call_flow`: `Originate` → `Originate(c2c_request(...))` con i Valori, `Marker click_to_call` con `extension`, `Register`, `Reply(Ok)`; `C2cAnswered` → bridge, `AddToBridge(ygg-c2c-…)`, gamba verso `Local/{D}@tenant-acme-sys_cmdas_101/n`, `DialLeg`;
  - `c2c_extension_no_answer`: `PartyGone(ygg-c2c-…)` in `Originating` → `Unregister`, nessun `Hangup`;
  - `c2c_destination_busy_closes_extension`: `LegDestroyed` dopo `C2cAnswered` → lotto con `Hangup(ygg-c2c-…)`, `DestroyBridge`, `Unregister`; nessun `ReadResult`, nessun `Continue`;
  - `hold_moves_other_side`: `Command(Hold, Some(Caller))` in `Talking` → `MoveToHold { channel: leg }`, `StartHoldMusic`, `Marker api_hold` con `party` vuoto lasciato al runner (il runner mette l'interno risolto), `UpdateRegistry`, `Reply(Ok)`;
  - `hold_twice_same_side_is_noop`; `hold_other_side_conflict` (`Reply(Err(AlreadyHeld))`); `resume_without_hold_conflict` (`NotHeld`);
  - `blind_hangs_up_actor_and_dials`: ordine `Hangup(lato A)`, `CreateConsult(consult_request(..., Blind, ...))` verso `sys_cmdtr_`, `AddToBridge`, `DialConsult { caller: T }`, `Marker api_transfer` con `mode: blind`, `Reply(Ok)`; stato `Transferring`;
  - `blind_failed_closes_transferee`: `PartyGone(consultazione)` in `Transferring` → lotto con `Hangup(T)`, `DestroyBridge`, `Unregister`;
  - `attended_complete`, `attended_cancel`, `consult_gone_cancels`, `actor_gone_completes`, `transferee_gone_keeps_consult`;
  - `leaving_channel_does_not_close_call`: `PartyGone` del lato chiuso dal cieco non produce azioni;
  - `hangup_closes_everything`: `Command(Hangup)` in `Consulting` → lotto con `Hangup` di ognuno di `channels()`, `DestroyBridge` del principale e di quello d'attesa, `Unregister`, `Reply(Ok)`;
  - `command_while_ringing_conflict` (`NotAnswered` per `Hold`, `Resume`, `Transfer`; `Hangup` accettato);
  - `failed_move_rolls_back`: `AriFailed` dopo `MoveToHold` → `MoveToMain` del lato, `Reply(Err(Unavailable))`, stato `Talking` senza attesa;
  - `failed_consult_dial_restores`: `AriFailed` dopo `CreateConsult` nell'assistito → `Hangup(consultazione)`, `MoveToMain(T)`, `StopHoldMusic`, `Reply(Err(Unavailable))`;
  - `phone_transfer_replaces_any_side`: `Transfer { channel, replaced: leg }` del pezzo 4 sostituisce il canale del lato `Leg`;
  - `refer_during_hold_swaps_in_place`: con il lato `Leg` in attesa, `Transfer { replaced: leg }` mette il canale nuovo nel ruolo «in attesa»; `Resume` poi sposta il canale nuovo; idem per la consultazione in `Consulting`;
  - `phone_call_registered_while_ringing`: `TenantChecked { active: true }` → dopo `DialLeg` l'azione `Register`; `LegAnswered` → `UpdateRegistry`, nessun secondo `Register`; `LegDestroyed` in `Ringing` → `Unregister` prima di `ReadResult`;
  - `hangup_while_ringing_closes_caller_without_continue`: `Command(Hangup)` in `Ringing` del pezzo 4 → lotto con `Hangup(gamba)`, `Hangup(chi chiama)`, `DestroyBridge`, `Unregister`; nessun `Continue`, nessun `ReadResult`;
  - i test del pezzo 4 restano verdi (le transizioni fino a `Talking` non cambiano).
- [x] **Step 2: Eseguire e vedere fallire.** `packaging/dev/test.sh -p yggdrasil-server calls::session`. Atteso: FAIL sui test nuovi.
- [x] **Step 3: Implementare.** Le azioni dei comandi che cambiano lo stato sono passi (un errore dà `AriFailed`, e la sessione torna indietro come nei test); chiusure e annullamenti sono lotti `Close`, con il contratto del runner del pezzo 4.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando. Atteso: PASS, test del pezzo 4 compresi.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: macchina a stati dei comandi sulle chiamate (attesa, trasferimenti, click-to-call)`

### Task 7: Runner, dispatcher, riconciliazione e registro dei comandi (dopo il Task 6)

**Files:**
- Modify: `crates/yggdrasil-server/src/calls/{mod.rs,runner.rs,reconcile.rs}`, `crates/yggdrasil-server/src/call_services/mod.rs` (`ServicesShared::call_control`), `crates/yggdrasil-server/src/lifecycle.rs` (coda dei comandi collegata a `run_calls`, nome di `ARI_APP` passato per i marcatori)
- Test: crea `crates/yggdrasil-server/tests/it/calls_commands.rs`; aggiornamenti mirati in `tests/it/calls_app.rs` solo dove il registro cambia di proposito

**Interfaces:**
- Consumes: Task 6 (tipi della sessione), Task 4 (`user_event`, `other_channel_id`).
- Produces:
  - `pub struct ControlRequest { pub tenant: String, pub call_id: String, pub extension: Option<String>, pub command: Command, pub deadline: tokio::time::Instant, pub reply: tokio::sync::oneshot::Sender<Result<(), CommandError>> }` e `pub struct OriginateRequest { pub tenant: String, pub extension: String, pub to: String, pub deadline: tokio::time::Instant, pub reply: oneshot::Sender<Result<String, CommandError>> }` (risposta: l'`id` `ygg-c2c-{k}`), in una `pub enum ControlMessage { Command(ControlRequest), Originate(OriginateRequest) }`;
  - `#[derive(Clone)] pub struct CallControlLink` con `send(&self, message: ControlMessage) -> Result<(), CommandError>` (`Unavailable` se il dispatcher non c'è); `ServicesShared::call_control(&self) -> Option<CallControlLink>`;
  - `run_calls(…, control: UnboundedReceiver<ControlMessage>, events_app: String, …)`: inoltra un comando alla sessione del bridge trovato con `CallRegistry::by_linkedid` **e** tenant uguale, altrimenti `Err(NotFound)` (variante interna, la v1 la rende 404); apre la sessione del click-to-call con l'id già legato;
  - `CallHandle` con in più `pub origin: CallOrigin` (`Phone`, `ClickToCall`), `pub state: ControlState`, `pub held_by: Option<String>`, `pub consultation: Option<(String, bool)>` (destinazione e risposta); registrazione già in `Ringing` con `answered: false`;
  - `pub(crate) async fn resolve_party(ari: &dyn ServicesAri, astdb: …, slug: &str, channel: &str) -> Option<String>` (regole del §6.1, al più 4 passi).
    Nota del 2026-12-10 (Task 7): la funzione è `pub` (la chiama il test d'integrazione) e ha in più `session: &CallSession`, che porta l'interno del click-to-call e i canali della sessione per la regola V5.
- Il runner, prima di passare `Command` alla sessione, risolve l'`extension` in un `Side` (`NotAParty` se nessun lato; il lato di chi chiama se entrambi); scrive i marcatori con `user_event(STEP_EVENT, events_app, source, vars)` mettendo in `party`/`from` l'interno che agisce; aspetta la fine delle azioni prima di rispondere.

- **Nota del 2026-12-10 (Task 1, resoconto `docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`)**: V5 con avvertenza: mentre la gamba squilla il `;2` ha il `BRIDGEPEER` del suo `;1` (il lato opposto del bridge del server, copiato dal `Local` alla chiamata), e dopo un REFER, mentre il `;2` richiama, `GET …/variable` dà **404** (variabile non scritta). `resolve_party` tratta come vuoto il 404 e un `BRIDGEPEER` che nomina un canale della stessa sessione o un canale che non esiste più; casi in più in `party_resolution`. `addChannel` della gamba appena creata riprovato sul 422 (come il pezzo 4). Il runner tratta 409 di `stop_bridge_moh` come riuscito, ignora il 404 di `stop_playback` (tono già finito) e il 422 del marcatore `click_to_call`. L'originate del click-to-call passa `formats=alaw,ulaw`.
- [x] **Step 1: Test** in `calls_commands.rs` (finto `ServicesAri`, DB di prova con i tenant `acme`, `acme-100` e un tenant sospeso):
  - `party_resolution`: `PJSIP/acme-101-0001` → `101`; postazione `PJSIP/acme-201-…` con AstDB `ygg/acme/hotdesk/201=101` e `ygg/acme/at/101=201` → `101`; trunk → `None`; `ygg-c2c-…` → l'interno della sessione; `Local/…@tenant-acme-mob_101-…;1` → `101`; `Local/…;1` con il `;2` che ha `BRIDGEPEER=PJSIP/acme-102-0002` → `102`; `;2` che squilla con `BRIDGEPEER` = il lato opposto della stessa sessione (copiato dal `;1`) → vale vuoto, `None`; `GET …/variable` con 404 → `None`; catena di cinque `Local` → `None`;
  - `command_routed_by_linkedid_and_tenant`; `other_tenant_not_found`; `prefix_slug_not_found` (registro di `acme-100`, richiesta di `acme`);
  - `click_to_call_end_to_end_with_fake`: ordine delle chiamate ARI dei Valori (originate, marcatore con `application` = l'app degli eventi, bridge, gamba, dial), registro `ringing` poi `talking`;
  - `hold_resume_with_fake`: `remove_from_bridge` dal principale, `create_bridge(ygg-hold-…, holding)` una volta sola, `add_to_bridge`, `start_bridge_moh`, marcatore `api_hold` con `party` = l'interno che agisce; `resume` al contrario;
  - `blind_transfer_events_in_any_order`: la fine del lato chiuso arriva prima o dopo lo `StasisStart` della consultazione; la chiamata resta;
  - `ari_error_mid_command_never_isolates`: `add_to_bridge` nel bridge d'attesa fallisce → il lato torna nel principale, risposta `Unavailable`;
  - `session_reply_timeout` (sessione bloccata: la richiesta riceve `Unavailable` dopo 5 s, con il tempo di tokio in pausa);
  - `expired_command_skipped` (un comando in coda oltre la scadenza non produce chiamate ARI e la sessione resta com'era);
  - `c2c_start_without_session_hung_up`;
  - `reconcile_resumes_held_party`, `reconcile_cancels_interrupted_consultation`, `reconcile_hold_bridge_without_main`, `reconcile_c2c_ring_without_bridge`, `reconcile_cns_like_leg`;
  - `logs_have_no_numbers` (righe di log catturate dei moduli `calls`: nessun numero esterno né CallerID del finto);
  - in `calls_app.rs`: `answered_call_full_flow` (e gli altri test che leggono il registro) aggiornati al registro già popolato in squillo (`answered: false` poi `true`), nessun'altra asserzione toccata.
- [x] **Step 2: Eseguire e vedere fallire.** `packaging/dev/test.sh -p yggdrasil-server calls_commands::`. Atteso: FAIL.
- [x] **Step 3: Implementare.** La coda dei comandi nasce in `lifecycle.rs` accanto a `run_calls_app`; senza ARI configurato `call_control()` è `None`. Ogni log riporta solo id di canali, `linkedid`, slug, interni e codici.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `calls_app:: lifecycle call_services shutdown_signals`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: comandi sulle chiamate nell'applicazione yggdrasil-calls, con riconciliazione`

### Task 8: Servizio `call_control` e rotte v1 (dopo i Task 3 e 7)

**Files:**
- Create: `crates/yggdrasil-server/src/services/call_control.rs`; Modify: `crates/yggdrasil-server/src/services/mod.rs`
- Modify: `crates/yggdrasil-server/src/api_v1/calls.rs` (handler, corpi, `ControlledCall`), `crates/yggdrasil-server/src/api_v1/mod.rs` (`V1_ROUTES`, `ApiDoc`), le `PermissionDeclaration`
- Test: crea `crates/yggdrasil-server/tests/it/api_v1_call_commands.rs` e `tests/it/call_control_service.rs`

**Interfaces:**
- Consumes: `Module::CallControl` (Task 3), `CallControlLink`, `ControlMessage`, `CallHandle` (Task 7), l'istantanea degli eventi del pezzo 3 (`state.services.events()`), `services::audit`.
- Produces:
  - `pub enum CallScope { All, Only(String) }` e `pub fn scope_of(caller: &V1Caller) -> Option<CallScope>` (`All` con `CallControl: Scrittura`; `Only` resta per i pezzi 10 e 11);
  - `pub async fn click_to_call(state: &AppState, ctx: &TenantContext, actor: &Actor, scope: &CallScope, extension: Option<&str>, to: &str) -> Result<ControlledCallView, ServiceError>`, e `hangup`, `hold`, `resume`, `transfer(…, to, mode)`, `complete`, `cancel`, `list(…, numbers_visible, page)`, `get(…, id, numbers_visible)` con la stessa forma;
  - `pub fn valid_target(to: &str) -> bool` (`^\+?[0-9*#]{1,32}$`, senza dipendenze nuove);
  - `ControlledCall` della v1 come nel §9.4 della spec, con `ToSchema`.
- Mappature: `NotFound` → 404 `not_found`; chiamata nell'istantanea degli eventi del tenant ma non nel registro → 409 `call_not_controllable`; `CommandError` → i `code` dei Valori; link assente o risposta oltre 5 s → 503 `call_control_unavailable`.

- [x] **Step 1: Test.**
  - `call_control_service.rs`: `audit_after_late_reply` (sessione che risponde dopo i 5 s: la v1 ha già dato 503, la voce d'audit c'è lo stesso); `scope_all_and_only` (con `Only("101")`: `extension` assente vale `101`, `102` → 403 `extension_not_allowed`, `list` mostra solo le chiamate di `101`); `to_validation` (accettati `0612345678`, `+390612345678`, `*97`, `#1`; rifiutati vuoto, 33 cifre, `06 12`, `06,12`, `06&12`, `06(1)`, `abc`, `06@x`); `extension_validation` (inesistente, postazione, altro tenant → 422 su `extension`); `pending_limits` (secondo click-to-call dallo stesso interno in squillo → 409 `click_to_call_pending`; l'undicesimo nel tenant → 409 `too_many_pending`); `not_controllable_vs_not_found`; `audit_without_numbers` (voce `calls.click_to_call` con attore, `id`, interno; nessun `to`).
  - `api_v1_call_commands.rs`: per ogni rotta 2xx con la sessione dell'amministratore e con un'applicazione `CallControl: Scrittura`, 401 senza credenziale, 403 con un'applicazione senza `CallControl` (e con `CallControl: Elenco` sulle scritture); `foreign_call_404`; i 409 e 422 del §9.5; `unavailable_without_calls_app` (503); `GET /api/v1/calls/active` invariato; `GET /api/v1/calls` a cursore con `numbers_visible` (numero esterno mascherato in `consultation.to` senza `PersonalData: Lettura`); `Location` del 202; inventario OpenAPI verde (test esistente).
- [x] **Step 2: Eseguire e vedere fallire.** Saltato (2026-12-10): l'implementatore ha scritto il codice prima dei test, nessun giro rosso; i test ci sono e passano (rivisti nel Task 8 e nella revisione finale).
- [x] **Step 3: Implementare** servizio e handler sottili; le rotte nuove in `V1_ROUTES` con `v1_permission(Module::CallControl, …)`, `#[utoipa::path]` in `ApiDoc`, `PermissionDeclaration` per ognuna.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `api_v1_calls:: api_v1_openapi ui_routes_declared permissions`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: click-to-call, riaggancio, attesa e trasferimenti nella v1 con il permesso CallControl`

### Task 9: Prova end-to-end f4e (dopo i Task 2, 5 e 8)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f4e`; intestazione con l'elenco delle sezioni e le dipendenze; `known` e `deps` di `e2e_select`, con `[f4e]=16c`)
- Create: scenari SIPp solo se nessuno di quelli esistenti (`uas.xml`, `uas-ring.xml`, `uas-hold.xml`, `uas-refer.xml`, `call-rejected.xml`, `vmphone.py`) basta

**Interfaces:**
- Consumes: il prodotto completo; gli aiuti `sipp_relay`, `v1`, `ari_curl`, `check`, `/root/f4c-ws.py` (riscritto dalla sezione se la `f4c` è saltata), gli aiuti della f4d per `vmphone.py` (`f4d_ctl`, `f4d_call`) o loro copie `f4e_`.
- Aiuti della sezione: `f4e_bridges` (`bridge show all` filtrato su `ygg-`), `f4e_show` (diagnostica con i token oscurati), `f4e_pid`, `f4e_api` (`v1` con il token di `f4e-crm` da un file d'intestazioni).

- **Nota del 2026-12-10 (Task 1, resoconto `docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`)**: nessun caso tolto. Per V2 il tono lo suona il server: dove la sezione controlla il tono (click-to-call, cieco), si contano i pacchetti RTP verso il telefono risposto mentre la destinazione squilla; il caso 9 (numero senza strada) resta con il controllo `DIALPLAN_EXISTS` (V8 riuscita) e senza marcatore `click_to_call` nello storico.
- [x] **Step 1: Sezione f4e.** I casi 1-11 della spec §18, in quest'ordine, con la diagnostica stampata **prima** di ogni `check`. Interni, porte, numero esterno e applicazioni dei Valori, verificati liberi con grep sull'intero script (se non lo sono, si cambiano qui e nella spec con una nota datata). Il caso 10 mette `kill -CONT` in una `trap` della sezione. I ripieghi del Task 1 cambiano i casi che toccano (per esempio il caso 9 senza il controllo della strada se V8 è fallita).
- [x] **Step 2: Prova debian.** `E2E_SECTIONS=f4e`, con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR` esportati (riferimento `memory/reference_install-test-env.md`). Atteso: tutte le verifiche OK.
- [x] **Step 3: Prova alpine.** La stessa sezione, in parallelo alla debian, con i nomi dei container legati al PID. Atteso: OK.
- [x] Step 4: Le sezioni del flusso di chiamata. E2E_SECTIONS=16d,16f,16h,16i,16j,16k,16l,16m,16q,f4c,f4d su debian-12 e su alpine-3.22 (ruling del coordinatore). Atteso: tutte le verifiche OK.
- [x] **Step 5: Commit.** `test: prova end-to-end f4e dei comandi sulle chiamate`

### Task 10: Suite completa, prove complete, documenti, merge

**Files:**
- Modify: `README.md`, `packaging/README.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`, `docs/roadmap.md`
- Modify: `docs/progress/DECISIONS.md` (nota datata in ADR-0006) e `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`, solo se la prova o l'esecuzione hanno cambiato un punto

- [x] **Step 1: Prova completa.** Debian-12 e alpine-3.22 senza `E2E_SECTIONS`. Atteso: tutte le sezioni OK, in particolare le 16x, la f4d e la f4e.
- [x] **Step 2: Suite completa.** `packaging/dev/test.sh --all`. Atteso: tutto verde.
- [x] **Step 3: Documenti.**
  - README: comandi sulle chiamate (modello a due lati, click-to-call, attesa, trasferimenti, permesso `CallControl`, chiamate non controllabili, limiti: 16l caso 11, registrazioni che seguono la gamba dopo un trasferimento, niente `*1` nel click-to-call, ripieghi applicati dal Task 1).
  - packaging/README: sezione `f4e`, prova `spike-call-commands`.
  - JOURNAL: decisioni, comportamenti di Asterisk trovati, esiti, backlog della Fase 11.
  - STATE, con la prossima azione: pezzo 6 (presenza e non disturbare).
  - roadmap: Fase 4, pezzo 5 chiuso.
- [x] **Step 4: Commit e merge.** Commit `docs: comandi sulle chiamate nei documenti del pezzo 5`; merge locale in `develop`; worktree e branch rimossi.
- [x] Correzioni della revisione finale (click_to_call nello storico, api_resume del ritorno, riconciliazione, validazione del trasferimento, spec, f4e): commit b20fadb e d4187bd

## Ruling del piano

1. Ruling: prova su Asterisk come Task 1, con i ripieghi già decisi nella spec — originate di un `Local` verso l'app, eventi utente ARI, `BRIDGEPEER` e spostamenti fra bridge sono nuovi, e un errore lì cambierebbe sessione e collettore dopo quattro task paralleli — costo: un task senza codice di prodotto e una pausa solo se V6 o V7 falliscono.
2. Ruling: fixture registrate nel Task 1 — il Task 5 parte in parallelo senza Asterisk e i record attesi si confrontano con sequenze vere — costo: dieci file da tenere.
3. Ruling: modulo e seed in un task a sé (Task 3) — tocca molti test che contano i moduli, e un revisore può accettarlo da solo — costo: un worktree in più nella prima ondata.
4. Ruling: macchina a stati pura (Task 6) separata da runner, dispatcher e riconciliazione (Task 7) — come nel pezzo 4, le transizioni si provano senza finti — costo: i Task 6 e 7 sono in fila.
5. Ruling: le risposte del builder check (cieco con `sys_cmdtr_`, registrazione allo squillo, scadenza delle richieste, registrazioni che seguono la gamba, REFER durante un comando) sono già nella spec con note datate e qui nei test dei Task 2, 6, 7 e 8 — costo nullo.
6. Ruling: il servizio e la v1 insieme nel Task 8 — gli handler sono sottili e i test v1 provano il servizio dall'esterno — costo: un task più grande.
7. Ruling: il Task 9 prova anche le sezioni del flusso di chiamata prima del giro completo — un difetto si vede in un'ora — costo: due giri in più per sistema.
