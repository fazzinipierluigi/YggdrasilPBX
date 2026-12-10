# Chiamate degli interni in Stasis (Fase 4, pezzo 4) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ogni `Dial()` del dialplan di un tenant eseguito da un canale vero passa per l'applicazione Stasis `yggdrasil-calls`, che crea un bridge `mixing` e chiama i destinatari con una gamba `Local` che esegue lo stesso `Dial()`. Il ripiego è il `Dial()` classico. Storico, eventi del pezzo 3 e comportamento verso telefoni e chiamanti restano invariati. Prova end-to-end `f4d` (ADR-0005).

**Architecture:**
- **Dialplan** (`yggdrasil-telephony`): l'aiuto `dial_step` scrive `Gosub(tenant-{slug}-sys_dial,s,1(D,T,O,${CONTEXT},${EXTEN}))` al posto di ogni `Dial(`. La subroutine entra in `Stasis(yggdrasil-calls,dial,{slug})` con la guardia di 3 s, oppure fa il `Dial()` classico. Il context `tenant-{slug}-sys_dleg` è la gamba che esegue lo stesso `Dial()` e rimanda l'esito con `SHARED(YGG_SC_RESULT)`.
- **Server** (`crates/yggdrasil-server/src/calls/`): macchina a stati pura `CallSession`, `runner` sopra `ServicesAri`, dispatcher `run_calls` su un WebSocket `yggdrasil_ari::stasis` dedicato, riconciliazione e `CallRegistry` in `ServicesShared`.
- **Storico ed eventi**: il collettore impara le gambe `sys_dleg`, il bridge del server e `YGG_SC_ORIGIN`. Gli eventi del pezzo 3 seguono lo stesso collettore.

**Tech Stack:** Rust (axum 0.8, tokio, `yggdrasil-ari`), dialplan di Asterisk 22.11, prova in Python con la sola libreria standard e SIPp come la prova del 2026-11-24. Nessuna dipendenza nuova nel `Cargo.lock`.

**Spec:** `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md` (autorità; i § citati sono suoi). Decisione: ADR-0005 in `docs/progress/DECISIONS.md`. Modello del pezzo precedente: `docs/superpowers/plans/2026-12-10-phase4-events.md`.

## Global Constraints

- **Git**
  - Il branch parte da `develop`, che contiene già il merge del pezzo 3 (`git log develop --oneline | grep -i "phase4-events"`), e dal commit di questo piano.
  - Worktree `.claude/worktrees/phase4-stasis-calls`, branch `feat/phase4-stasis-calls`. Ogni worktree, anche quelli dei task paralleli, ha il proprio `target/`: mai un `CARGO_TARGET_DIR` condiviso. `target/site` è una copia vera (`cp -a`).
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - Nessun push. A fine branch, merge locale in `develop`. Non toccare i file non tracciati del checkout principale: `uas.out`, `uas.pid`, `.superpowers/`, `.claude/`.
- **Lingua:** testi, commenti, commit e documenti in italiano con gli accenti corretti. Identificatori Rust in inglese. Nomi di context, variabili di canale, argomenti di `Stasis()` e id di bridge e canali esattamente come nei Valori.
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità:**
  - Nessun `unwrap`, `expect`, `panic!` o `todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e con `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, puliti, in due chiamate separate.
- **Test**
  - **Solo** con `packaging/dev/test.sh -p <crate> <filtro>`. Per il server, i test d'integrazione sono moduli di `crates/yggdrasil-server/tests/it/`, e un file nuovo si registra in `tests/it/main.rs`. `--all` una volta sola, nel Task 7.
  - Mai test in background, mai due giri di test insieme fra agenti o fra worktree: il pool MongoDB è condiviso e lo script fa `flock`.
  - Se sccache dà «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f`: fermare per PID.
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **Invarianti:**
  - Il server non legge né costruisce la stringa del `Dial()` (spec §12).
  - Nessun numero, nome o CallerID nei log del modulo `calls`: solo id di canali, `linkedid`, slug, stati e codici.
  - Nessuna rotta v1, vista, tipo di evento, collezione, migrazione o seed nuovi.
- **Compatibilità:**
  - Cambiano di proposito il testo del dialplan generato (`Dial(` → `Gosub(`, i due context nuovi, `${HANGUPCAUSE}` → `${YGG_DIALCAUSE}` dopo i `Dial`), quindi gli snapshot `insta` e le asserzioni sul testo del dialplan nei test di `yggdrasil-telephony`.
  - Cambia di proposito il trait `ServicesAri`, con tre metodi nuovi e i finti aggiornati.
  - Ogni altro test esistente modificato è un errore, in particolare quelli di `cdr::collector`, `cdr_writer`, `events_calls`, `events_extensions` e `call_services_*`.
- **End-to-end:** sezione nuova `f4d` di `packaging/test/in-container-test.sh`, su debian-12 e alpine-3.22. Nessun pacchetto nuovo nelle immagini di prova. Le 16x restano verdi.
- **Valori**

  | Voce | Valore |
  |---|---|
  | applicazione | `yggdrasil-calls` (`CALLS_APP`); argomenti `dial,{slug}` (chi chiama) e `leg,{slug}` (gamba) |
  | subroutine | `tenant-{slug}-sys_dial`, exten `s`; `ARG1` destinazioni, `ARG2` timeout, `ARG3` opzioni, `ARG4` `${CONTEXT}`, `ARG5` `${EXTEN}`; estensione `T`; etichette `plain` e `done` |
  | gamba | context `tenant-{slug}-sys_dleg`, exten `_X.` = `uniqueid` di chi chiama; `Local/{uniqueid}@tenant-{slug}-sys_dleg/n`; `channelId=ygg-leg-{uniqueid}`, `otherChannelId=ygg-leg-{uniqueid}-2` |
  | bridge | `mixing`, id `ygg-call-{uniqueid}` |
  | guardia | `TIMEOUT(absolute)=3` (`DIAL_GUARD_S`); il server scrive `TIMEOUT(absolute)=0` come prima azione |
  | variabili | `YGG_SC_DIAL`, `YGG_SC_TIMEOUT`, `YGG_SC_OPTIONS`, `YGG_SC_ORIGIN` (`<context>,<exten>`), `YGG_SC_HANDLED` (`1`), `YGG_SC_FROM` (sulla gamba), `SHARED(YGG_SC_RESULT)` = `<DIALSTATUS>,<HANGUPCAUSE>`, `DIALSTATUS`, `YGG_DIALCAUSE` |
  | variabili ereditate dalla gamba | `DYNAMIC_FEATURES`, `TOUCH_MIXMONITOR`, `TOUCH_MIXMONITOR_FORMAT`, `TOUCH_MIXMONITOR_MESSAGE_START`, `TOUCH_MIXMONITOR_MESSAGE_STOP`, `TOUCH_MIXMONITOR_PREFIX`, `YGG_FM_EXT`, `YGG_FM_OUT`, `YGG_REC`, `YGG_REC_TRUNK`, `YGG_XCLASS` (`LEG_INHERITED_VARS`, 11) |
  | ARI | `POST /channels/create` (`endpoint`, `app`, `appArgs`, `channelId`, `otherChannelId`, `originator`); `POST /channels/{leg}/dial?caller={chi chiama}` senza `timeout`; fine con `DELETE /channels/{id}?reason=normal` |
  | esito illeggibile | `DIALSTATUS=CHANUNAVAIL`, `YGG_DIALCAUSE=` (vuota; Ruling del coordinatore 2026-12-09: `Hangup(0)` scrive un avviso) |
  | e2e | sezione `f4d`, `[f4d]=16c` in `e2e_select`, dopo la `f4c` e prima della 17; interni 152, 153 e 154 (porte 5111, 5112 e 5113), DID `0612000152`, chiamante `0699887755`, applicazione `f4d-eventi`, variabili e file con il prefisso `f4d_` |

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (prova su Asterisk, fixture, contratti) da solo, per primo. Gli altri task partono solo con il resoconto della prova scritto e con i ripieghi applicati alla spec (Step 6 del Task 1).
- Dopo il Task 1, **in parallelo** in worktree separati:
  - **Task 2**: dialplan, solo `crates/yggdrasil-telephony` e gli snapshot;
  - **Task 3**: storico ed eventi, `cdr/collector.rs` e i test `cdr`/`events`;
  - **Task 4**: ARI e macchina a stati, `crates/yggdrasil-ari`, `call_services/mod.rs` (trait) e `calls/session.rs`.

  I conflitti attesi sono solo in `crates/yggdrasil-server/tests/it/main.rs`, dove i Task 3 e 4 registrano moduli nuovi, e li risolve chi fa il merge per secondo. Al più due worktree che compilano insieme; i giri di test restano in fila.
- **Task 5** (runner, dispatcher, riconciliazione, registro, avvio) dopo il Task 4.
- **Task 6** (prova `f4d`) dopo i Task 2, 3 e 5.
- **Task 7** (suite completa, prove complete, documenti, merge) alla fine, da solo.

## Review Focus

1. **Doppio bridge o ricorsione**: un `Local` che rientra in `sys_dial` (gamba, ring group, cellulare, uscita esterna, `;2` trasferito), lo stesso chiamante con più `Dial` in fila (ring group in ordine, trunk di riserva). Atteso: un solo bridge del server per ogni `Dial` del canale vero, mai uno per un `Local`, e `YGG_SC_HANDLED` azzerata a ogni ingresso. Test nel Task 2 (`local_channel_goes_plain`, `handled_reset_each_entry`) e nel Task 5 (`sequential_dials_one_bridge_each`).
2. **Guardia scaduta mentre il server agisce**: `StasisStart` letto dopo la scadenza, risposta di `TIMEOUT(absolute)=0` con 404 o 409, server che riparte dopo un `SIGSTOP`. Atteso: nessuna gamba creata per un canale già uscito, nessun errore che fermi il dispatcher. Test nel Task 4 (`guard_failed_abandons`) e nel Task 5 (`late_start_after_timeout_ignored`); caso 8 della f4d.
3. **Esito della gamba perso o sbagliato**: gamba distrutta senza `SHARED(YGG_SC_RESULT)`, esito con una causa vuota, chi chiama che riaggancia mentre il server legge l'esito. Atteso: `CHANUNAVAIL` con causa vuota e `continue`, nessun `continue` su un canale distrutto, nessuna sessione appesa. Test nel Task 4 (`result_unreadable_is_chanunavail`, `caller_gone_before_result`).
4. **Tenant sbagliato in Stasis**: slug di un altro tenant negli argomenti, tenant sospeso, slug prefisso di un altro (`acme` e `acme-100`). Atteso: `continue` senza `YGG_SC_HANDLED` (Dial classico), nessun bridge. Test nel Task 4 (`tenant_mismatch_falls_back`) e nel Task 5 (`prefix_slug_rejected`).
5. **Storico diverso per strada**: trasferimento del chiamato con il `;2` come trasferito, trasferimento di chi chiama dentro il bridge del server, chiamata non risposta verso la voicemail, ring group, cellulare. Atteso: record e sequenza di `call.*` uguali alla strada del `Dial()` classico. Test nel Task 3 (`stasis_path_same_record`, `stasis_path_same_events` su ogni coppia).

---

### Task 1: Prova su Asterisk 22.11, fixture e contratti

**Files:**
- Create: `packaging/test/sipp/spike-stasis-calls/` (`Dockerfile`, `run.sh`, `inside.sh`, `pjsip.conf`, `extensions.conf` con `sys_dial` e `sys_dleg` scritti a mano come nella spec §7, `spike.py` driver ARI dell'app, sul modello di `packaging/test/sipp/spike-services/`), `docs/progress/tasks/2026-12-10-prova-stasis-chiamate.md`
- Create: `crates/yggdrasil-server/tests/fixtures/cdr/stasis/<scena>-{stasis,dial}.jsonl` (le nove scene della spec §17)
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs` (solo le costanti e le funzioni del §7.4, senza usarle)

**Interfaces:**
- Produces (`yggdrasil_telephony::config_gen`): `pub const CALLS_APP: &str = "yggdrasil-calls"`, `pub const DIAL_GUARD_S: u32 = 3`, `pub fn dial_subroutine(slug: &str) -> String`, `pub fn dial_leg_context(slug: &str) -> String`, `pub const SC_DIAL_VAR`, `SC_TIMEOUT_VAR`, `SC_OPTIONS_VAR`, `SC_ORIGIN_VAR`, `SC_HANDLED_VAR`, `SC_RESULT_VAR`, `SC_FROM_VAR`, `DIAL_CAUSE_VAR: &str` (valori della tabella), `pub const LEG_INHERITED_VARS: [&str; 11]`.
- Produces: fixture JSONL nel formato di `tests/fixtures/cdr/internal_answered.jsonl` (un evento ARI per riga, come lo riceve `run_events` con `subscribeAll`). Le scene sono `internal_answered`, `internal_no_answer_voicemail`, `busy`, `outbound_answered`, `inbound_answered`, `callee_blind_transfer`, `caller_blind_transfer`, `callee_attended_transfer` e `ring_group_all`. Ognuna ha la variante `-stasis` e la variante `-dial`, con la subroutine forzata a `plain`.
- Produces: il resoconto, con una riga per V1-V10 (spec §17) e un verdetto **REALIZZABILE**, **REALIZZABILE CON AVVERTENZA** o **IRREALIZZABILE**, più i vincoli per i task successivi.

- [x] **Step 1: Prova V2, V4 e V5 per prime** (guardia con il WebSocket aperto, creazione e `dial` della gamba, `HANGUPCAUSE` non scrivibile). Sono le tre da cui dipende la forma della subroutine. Atteso: comportamenti del §17. Se uno fallisce, si applica il suo ripiego.
- [x] **Step 2: Prova V1, V3, V6, V8, V9 e V10.** Per V1 e V6 si contano i pacchetti RTP verso chi chiama, come nella prova del 2026-11-24. Per V10 si confronta il codice SIP finale delle due strade.
- [x] **Step 3: Prova V7** (quattro trasferimenti) **e registrazione delle nove coppie di fixture.** Dalle fixture si tolgono gli indirizzi IP della rete di prova, come per le fixture esistenti.
- [x] **Step 4: Resoconto** in `docs/progress/tasks/2026-12-10-prova-stasis-chiamate.md`, con la tabella degli esiti, l'ambiente, il registro della prova e i vincoli per i task.
- [x] **Step 5: Contratti.** Aggiungere a `config_gen.rs` le costanti e le due funzioni, con il test unitario `calls_contract_values`, che confronta i valori con la tabella. Eseguire `packaging/dev/test.sh -p yggdrasil-telephony calls_contract`. Atteso: PASS.
- [x] **Step 6: Ripieghi.** Per ogni voce non **REALIZZABILE**, applicare il ripiego del §17: una nota datata nella spec (§17 e la riga del §11 toccata), in ADR-0005 se cambia il ripiego o il perimetro, e nei passi dei Task 2, 4, 5 e 6 di questo piano. Se V7 o V10 sono **IRREALIZZABILI**, o se un esito non ha ripiego, fermarsi e chiedere al coordinatore con l'evidenza (eventi ARI grezzi, log SIPp).
- [x] **Step 7: fmt e clippy puliti**
- [x] **Step 8: Commit.** `test: prova su Asterisk delle chiamate in Stasis, fixture e contratti`

### Task 2: Dialplan — subroutine, gamba e `Gosub` al posto di ogni `Dial` (parallelo ai Task 3 e 4)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs` (`dial_step`, i due context in ogni tenant, `extension_exten`, `contacts_steps` solo per l'uso, `Attempts::chain`, `outbound_route_context`), `config_gen_apps.rs` (`phone_steps`, ring group, follow-me, membri esterni), `config_gen_services.rs` (filtro, ritorno dal parcheggio), `config_gen_recording.rs` solo se `dial_tail` cambia firma
- Test: `crates/yggdrasil-telephony/tests/it/{config_gen.rs,config_gen_recording.rs,config_gen_voicemail.rs,queue_followme_dialplan.rs,contacts_dialplan.rs,call_services_dialplan.rs}` aggiornati; crea `crates/yggdrasil-telephony/tests/it/stasis_dialplan.rs` (registrato in `tests/it/main.rs`); snapshot riaccettati

**Interfaces:**
- Consumes: i contratti del Task 1.
- Produces: `fn dial_step(slug: &str, destinations: &str, timeout: &str, options: &str) -> String` (privato al generatore e ai suoi moduli figli). Restituisce `Gosub(tenant-{slug}-sys_dial,s,1({destinations},{timeout},{options},${CONTEXT},${EXTEN}))`. `fn dial_subroutine_text(slug: &str) -> String` e `fn dial_leg_text(slug: &str) -> String` danno il testo dei §7.1 e §7.2. Le due sezioni stanno in ogni tenant.

- [x] **Step 1: Test.** Nel file `stasis_dialplan.rs`:
  - `dial_subroutine_text`: passi e ordine del §7.1, con `Stasis(yggdrasil-calls,dial,acme)`, `TIMEOUT(absolute)=3`, `T` che salta a `plain` e `Set(YGG_DIALCAUSE=${HANGUPCAUSE})` dopo il `Dial` classico;
  - `dial_leg_text`: `_X.`, `IMPORT` di `CALLERID(all)`, di `CALLERID(pres)` e delle 11 variabili, il `Dial` con i tre `IMPORT` e `SHARED(YGG_SC_RESULT,${YGG_SC_FROM})`;
  - `local_channel_goes_plain`: il controllo di `CHANNEL(channeltype)` precede `Stasis`;
  - `handled_reset_each_entry`: il primo passo azzera `YGG_SC_HANDLED`;
  - `every_dial_goes_through_gosub`: un caso per sito, con le destinazioni, il timeout e le opzioni di oggi negli argomenti. I siti sono l'interno semplice, i contatti multipli, la postazione con l'etichetta `(dial)`, il cellulare, la casella vocale con il timeout, le registrazioni (`A()`, `U()`, `X`), il ring group in ognuno dei tre modi, il membro esterno, il follow-me, la rotta semplice, la rotta a catena con `b()`, il filtro e il ritorno dal parcheggio;
  - `no_bare_dial`: il tenant di prova completo non ha `Dial(` fuori da `sys_dial` e `sys_dleg`;
  - `no_g_or_f_options`: nessuna opzione `g`, `G(` o `F(` negli argomenti dei `Gosub`;
  - `inherited_vars_complete`: ogni `Set(__X=` e `Set(_X=` del dialplan generato ha `X` in `LEG_INHERITED_VARS`;
  - `trunk_try_reads_dial_cause`: i marcatori `trunk_try` e i `GotoIf` del trunk successivo leggono `${YGG_DIALCAUSE}`, mai `${HANGUPCAUSE}`, fuori da `sys_dial` e `sys_dleg`;
  - `tenant_without_extensions_has_contexts`;
  - `hangup_keeps_dial_cause` (Ruling V10 del Task 1, nota del 2026-12-09): nessun `Hangup()` senza argomento nei context del tenant fuori dagli exten `h` e dalle subroutine degli hangup handler; al loro posto `Hangup(${YGG_DIALCAUSE})`.
- [x] **Step 2: Eseguire e vedere fallire.** `packaging/dev/test.sh -p yggdrasil-telephony stasis_dialplan::`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
  - Ogni `format!("…Dial(…)")` dei siti passa per `dial_step`. Gli argomenti sono gli stessi di oggi: le destinazioni, poi il timeout e le opzioni separati come in `rec::dial_tail`, vuoti se assenti.
  - I due context si aggiungono nella costruzione del dialplan del tenant, accanto a `sys_internal`.
  - Il Task 1 non ha applicato il ripiego di V8 (prova del 2026-12-09): nessun salto a `plain` per `YGG_OD_DIAL`.
  - Ruling V10 del Task 1: `Hangup()` → `Hangup(${YGG_DIALCAUSE})` nei context del tenant raggiungibili da chi chiama dopo il `Gosub` (rotte in uscita, destinazione «riaggancia», fine degli exten), esclusi gli exten `h` e gli hangup handler. Con il `Dial()` classico il codice SIP resta quello di oggi; con Stasis evita il 603.
- [x] **Step 4: Aggiornare i test esistenti e gli snapshot.** Si aggiornano solo le stringhe `Dial(` diventate `Gosub(`, i due context e `YGG_DIALCAUSE`. `cargo insta review` deve mostrare solo questi cambi. Eseguire `packaging/dev/test.sh -p yggdrasil-telephony` con i filtri `config_gen`, `contacts_dialplan`, `queue_followme_dialplan`, `call_services_dialplan`, `call_apps_dialplan`, `blf_context`, `stasis_dialplan` e `recording`. Atteso: PASS.
- [x] **Step 5: Il server compila e i suoi test sul dialplan passano.** `packaging/dev/test.sh -p yggdrasil-server config:: telephony_end_to_end`. Atteso: PASS.
- [x] **Step 6: fmt e clippy puliti**
- [x] **Step 7: Commit.** `feat: ogni Dial del dialplan passa dalla subroutine verso l'applicazione yggdrasil-calls`

### Task 3: Storico ed eventi con le gambe del server (parallelo ai Task 2 e 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/cdr/collector.rs` (`is_app_leg` con `sys_dleg`, gamba come chiamante del `Dial`, `YGG_SC_ORIGIN` per `dialed_extension`, bridge `ygg-call-*` ignorato, trasferimenti con il `;2` o con un `Local` al posto di chi chiama)
- Test: unitari in `collector.rs`; crea `crates/yggdrasil-server/tests/it/cdr_stasis.rs`; aggiunte in `tests/it/events_calls.rs` e in `tests/it/events_extensions.rs`

**Interfaces:**
- Consumes: le fixture e `dial_leg_context` del Task 1, e i nomi `SC_ORIGIN_VAR` e `ygg-call-` dei Valori.
- Produces: nessuna API nuova. Il `Collector` dà lo stesso `CompletedCall` normalizzato per le due strade.
- Produces (test): l'aiuto `normalized(record: &CdrRecord) -> serde_json::Value` in `tests/it/common`. Toglie `id`, gli istanti e le durate, e controlla che le durate siano > 0 dove lo sono nell'altra strada.

- [x] **Step 1: Test.**
  - Unitari: `dleg_is_app_leg` (le due gambe, con o senza hash nel context); `server_bridge_not_a_step`; `dialed_extension_from_origin` (`YGG_SC_ORIGIN=tenant-acme-sys_internal,153` → `153`); `origin_of_other_channel_ignored`.
  - `cdr_stasis.rs`: `stasis_path_same_record`, su ognuna delle nove coppie (`to_record` delle due fixture, poi `normalized` uguali); `callee_transfer_via_leg` e `caller_transfer_in_server_bridge` (passo `transfer` con `from` e `subject` di oggi); `answered_by_is_phone_not_leg`.
  - `events_calls.rs`: `stasis_path_same_events` (stessa sequenza di tipi e stessi `data.call` normalizzati per le due strade di ogni coppia; nessun `call.started` in più).
  - `events_extensions.rs`: `local_legs_ignored` (canali `Local/…@tenant-acme-sys_dleg-…;1` e `;2` nel `watch` non cambiano `extension.state`).
- [x] **Step 2: Eseguire e vedere fallire.** `packaging/dev/test.sh -p yggdrasil-server cdr::collector cdr_stasis:: events_calls:: events_extensions::`. Atteso: FAIL sui test nuovi.
- [x] **Step 3: Implementare.**
  - Regole del §9 della spec, solo in aggiunta. `YGG_SC_ORIGIN` si legge dai `ChannelVarset` del canale di chi chiama, già ricevuti dal collettore.
  - La gamba `;2` si lega a chi chiama per `linkedid` e per l'exten del suo context (`uniqueid`).
  - Dalla prova del Task 1: il `Dial` **senza `caller`** con `peer` = il `;1` di una gamba `sys_dleg` (dialstring `{uid}@tenant-{slug}-sys_dleg/n`) è l'operazione `dial` di ARI e non apre passi; il canale del telefono chiamato ha come exten l'`uniqueid` di chi chiama; `YGG_SC_ORIGIN` vale `<context>,<exten>` con la virgola.
  - Nessun ramo esistente cambia comportamento.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `cdr_writer:: hotdesk recordings_purge::`. Atteso: PASS, con i test esistenti invariati.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: lo storico e gli eventi riconoscono le gambe e il bridge delle chiamate in Stasis`

### Task 4: ARI e macchina a stati della chiamata (parallelo ai Task 2 e 3)

**Files:**
- Modify: `crates/yggdrasil-ari/src/bridges.rs` (o il file del client che ospita le chiamate di canale), `crates/yggdrasil-ari/src/lib.rs`, `crates/yggdrasil-ari/tests/it/` (test delle richieste)
- Modify: `crates/yggdrasil-server/src/call_services/mod.rs` (trait `ServicesAri` e implementazione per `AriClient`), il finto in `crates/yggdrasil-server/tests/it/services_fake/`
- Create: `crates/yggdrasil-server/src/calls/{mod.rs,session.rs}`; Modify: `crates/yggdrasil-server/src/lib.rs`
- Test: unitari in `session.rs`

**Interfaces:**
- Consumes: i contratti del Task 1.
- Produces (ari):
  - `pub struct AppCreate { pub endpoint: String, pub app: String, pub app_args: Vec<String>, pub channel_id: String, pub other_channel_id: String, pub originator: Option<String> }`;
  - `AriClient::create_channel(&self, request: &AppCreate) -> Result<String, AriError>`;
  - `AriClient::dial(&self, channel: &str, caller: Option<&str>) -> Result<(), AriError>`;
  - `AriClient::remove_from_bridge(&self, bridge: &str, channel: &str) -> Result<(), AriError>`, se manca;
  - `AriClient::hangup_with_reason(&self, channel: &str, reason: &str)`, se `hangup` non accetta un motivo.
- Produces (`ServicesAri`): `create_channel<'a>(&'a self, request: &'a AppCreate) -> AriFuture<'a, String>`, `dial<'a>(&'a self, channel: &'a str, caller: Option<&'a str>) -> AriFuture<'a, ()>`, `remove_from_bridge<'a>(&'a self, bridge: &'a str, channel: &'a str) -> AriFuture<'a, ()>`.
- Produces (`calls::session`, puro):
  - `pub enum Input { Start { caller: String, uniqueid: String, channel_name: String, args: Vec<String> }, GuardCleared, GuardFailed, TenantChecked { active: bool }, AriFailed, LegAnswered, LegDestroyed, CallerDestroyed, Result(Option<(String, String)>), Transfer { channel: String, replaced: String } }`;
  - `pub enum Action { ClearGuard, CheckTenant { slug: String }, CreateBridge { id: String }, AddToBridge { channel: String }, CreateLeg(AppCreate), DialLeg, Answer, Register, Unregister, RemoveFromBridge { channel: String }, DestroyBridge, ReadResult, SetVar { name: &'static str, value: String }, Continue, Hangup { channel: String }, Abandon }`;
  - `pub struct CallSession` con `pub fn new() -> Self` e `pub fn on(&mut self, input: Input) -> Vec<Action>`. Gli stati e le transizioni sono quelli della tabella del §8.2; gli id e i nomi vengono dai Valori.
  - `pub fn leg_request(slug: &str, caller_id: &str, uniqueid: &str) -> AppCreate`;
  - `pub fn parse_result(raw: &str) -> Option<(String, String)>`, che restituisce `None` se il valore è vuoto o se manca la virgola.

- [x] **Step 1: Test ARI.** Sul server finto di `yggdrasil-ari`:
  - `create_channel_request`: percorso `/ari/channels/create` e query esatta con `endpoint=Local/1795506737.1@tenant-acme-sys_dleg/n`, `app=yggdrasil-calls`, `appArgs=leg,acme`, `channelId`, `otherChannelId` e `originator`;
  - `dial_request`: `/ari/channels/ygg-leg-1795506737.1/dial?caller=…`, senza `timeout`;
  - `remove_from_bridge_request`.
- [x] **Step 2: Test della macchina a stati.** Una prova per riga del §8.2, e in più:
  - `guard_cleared_before_any_ari_call`: la prima azione di `Start` è `ClearGuard`, l'unica;
  - `guard_failed_abandons`;
  - `tenant_mismatch_falls_back`: `Continue` senza `SetVar YGG_SC_HANDLED`;
  - `create_leg_failure_falls_back`: `DestroyBridge` e `Continue` senza `YGG_SC_HANDLED`;
  - `answer_registers`;
  - `no_answer_sets_status_and_continues`: `SetVar DIALSTATUS=BUSY`, `YGG_DIALCAUSE=17`, `YGG_SC_HANDLED=1`, poi `Continue`, in quest'ordine;
  - `result_unreadable_is_chanunavail`;
  - `caller_gone_before_result`: nessun `Continue`;
  - `caller_hangup_while_ringing`: `Hangup` della gamba e `DestroyBridge`;
  - `talking_hangup_closes_other_side`;
  - `transfer_replaces_caller`: dopo `Transfer` la sessione non si chiude e la fine del canale sostituito non chiude l'altra parte; il canale **nuovo** (quello dello `StasisStart` con `replace_channel`) entra nella sessione e la sua uscita conta come quella di una parte (prova del Task 1);
  - `leg_start_not_a_session`;
  - `parse_result_cases`;
  - `leg_request_values`.
- [x] **Step 3: Eseguire e vedere fallire.** `packaging/dev/test.sh -p yggdrasil-ari channels` e `packaging/dev/test.sh -p yggdrasil-server calls::session`. Atteso: FAIL.
- [x] **Step 4: Implementare.**
  - La macchina a stati non fa I/O e non legge l'orologio.
  - I metodi nuovi di `ServicesAri` delegano ad `AriClient`.
  - Il finto dei servizi registra le chiamate e risponde con valori configurabili, come gli altri metodi.
- [x] **Step 5: Eseguire e vedere passare.** Gli stessi comandi, più `packaging/dev/test.sh -p yggdrasil-server call_services`. Atteso: PASS, con i test dei servizi invariati salvo il finto.
- [x] **Step 6: fmt e clippy puliti**
- [x] **Step 7: Commit.** `feat: richieste ARI per le gambe e macchina a stati delle chiamate in Stasis`

### Task 5: Applicazione `yggdrasil-calls` — runner, dispatcher, riconciliazione, registro, avvio

**Files:**
- Create: `crates/yggdrasil-server/src/calls/{runner.rs,reconcile.rs}`; Modify: `crates/yggdrasil-server/src/calls/mod.rs`, `crates/yggdrasil-server/src/call_services/mod.rs` (`ServicesShared` con il registro), `crates/yggdrasil-server/src/lifecycle.rs` (WebSocket `app=yggdrasil-calls` e task `run_calls`)
- Test: crea `crates/yggdrasil-server/tests/it/calls_app.rs`; `tests/it/lifecycle.rs` solo se un test d'avvio conta i task

**Interfaces:**
- Consumes: il Task 4 (`CallSession`, `Input`, `Action`, `ServicesAri`) e il Task 1 (`CALLS_APP`, i nomi delle variabili).
- Produces:
  - `pub async fn run_calls(mongo: Arc<MongoContext>, ari: Arc<dyn ServicesAri>, registry: CallRegistry, events: UnboundedReceiver<StasisMessage>, shutdown: impl Future<Output = ()>)`, il dispatcher: una sessione per chi chiama, la gamba legata prima di crearla, `Transfer` alla sessione del canale sostituito, `Connected` che avvia la riconciliazione;
  - `pub async fn reconcile(ari: &dyn ServicesAri, registry: &CallRegistry, sessions: &…) -> CallsReconcileReport`, con i quattro casi del §8.4;
  - `#[derive(Clone, Default)] pub struct CallRegistry` con `calls_of(&self, tenant: &str) -> Vec<CallHandle>` e `by_linkedid(&self, linkedid: &str) -> Option<CallHandle>`; `pub struct CallHandle { pub tenant: String, pub linkedid: String, pub bridge_id: String, pub caller_channel: String, pub leg_channel: String, pub answered: bool }`;
  - `ServicesShared::calls(&self) -> &CallRegistry`.
- Il runner traduce le `Action` in chiamate ARI e le risposte in `Input`. Un 404 o un 409 su `ClearGuard` dà `GuardFailed` (la prova del Task 1 ha visto 409 sulla scrittura tardiva).
- Dalla prova del Task 1: la fine di una parte si riconosce da `StasisEnd` oltre che da `ChannelDestroyed`, perché dopo `StasisEnd` l'app non riceve più `ChannelDestroyed` di quel canale (caso `Local/_attended;2`); con una consultazione anch'essa in Stasis, un trasferimento assistito lega due sessioni con un `Local/_attended` e ognuna si chiude quando nel suo bridge resta un canale solo; dopo la risposta della gamba Asterisk ha già risposto a chi chiama (`answer` idempotente, 204). `CheckTenant` usa la lettura del tenant attivo di `call_services::tenant_db` e, per un canale `PJSIP/…`, `tenant_of`. `ReadResult` legge `SHARED(YGG_SC_RESULT)` con `get_variable`.

- [x] **Step 1: Test.** Nel file `calls_app.rs` (finto `ServicesAri`, DB di prova con i tenant `acme`, `acme-100` e un tenant sospeso):
  - `answered_call_full_flow`: ordine delle chiamate ARI dei Valori, registro con la chiamata, svuotato alla fine;
  - `no_answer_flow_continues_with_status`;
  - `suspended_tenant_falls_back`;
  - `prefix_slug_rejected`: canale `PJSIP/acme-100-…` con lo slug `acme` → ripiego;
  - `late_start_after_timeout_ignored`: `ClearGuard` con 409 → nessun'altra chiamata;
  - `create_channel_error_falls_back`;
  - `sequential_dials_one_bridge_each`: due ingressi dello stesso canale, uno dopo l'altro, danno due bridge distinti, mai insieme;
  - `transfer_keeps_session`;
  - `unknown_args_continue`;
  - `reconcile_lonely_bridge_closed`;
  - `reconcile_empty_bridge_destroyed`;
  - `reconcile_waiting_caller_gets_result`;
  - `reconcile_waiting_caller_without_result_falls_back`;
  - `reconcile_rebuilds_talking_session`;
  - `logs_have_no_numbers`: le righe di log catturate del modulo `calls` non contengono il CallerID del finto;
  - `lifecycle` (esistente) verde, con il task nuovo che si ferma allo spegnimento.
- [x] **Step 2: Eseguire e vedere fallire.** `packaging/dev/test.sh -p yggdrasil-server calls_app::`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
  - L'avvio in `lifecycle.rs` sta accanto a `yggdrasil-services`, con lo stesso modello di riconnessione (attese da 1 s a 30 s).
  - Il registro va in `ServicesShared`, senza campi nuovi in `AppState`.
  - Ogni log riporta solo id di canali, `linkedid`, slug e codici.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `lifecycle call_services shutdown_signals`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: applicazione yggdrasil-calls che crea i bridge e chiama i destinatari, con ripiego e riconciliazione`

### Task 6: Prova end-to-end f4d

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f4d`; intestazione con l'elenco delle sezioni e le dipendenze; `known` e `deps` di `e2e_select`, con `[f4d]=16c`)
- Create: `packaging/test/sipp/uas-early.xml` (riceve l'INVITE, risponde 183 con SDP, manda 2 s di RTP, poi 200, ACK e BYE), solo se nessuno scenario esistente lo fa

**Interfaces:**
- Consumes: i Task 2, 3 e 5 (prodotto completo). Gli aiuti esistenti: `sipp_relay`, `v1`, `ari_curl`, `check`, `/root/f4c-ws.py` (riscritto dalla sezione se la `f4c` è saltata, come fa la `f4c` con i suoi aiuti).
- Aiuti della sezione: `f4d_bridges` (`asterisk -rx "bridge show all"` filtrato su `ygg-call-`), `f4d_show` (diagnostica con i token oscurati, come `f4c_show`), `f4d_pid` (PID del servizio `yggdrasil` letto da systemd o OpenRC).

- [x] **Step 1: Sezione f4d.**
  - I casi 1-9 della spec §18, in quest'ordine, con la diagnostica stampata **prima** di ogni `check`.
  - Interni, porte, DID e chiamante dei Valori, verificati liberi con grep sull'intero script.
  - Il caso 8 mette `kill -CONT` in una `trap` della sezione, così un errore non lascia il server fermo.
  - Il Task 1 non ha applicato ripieghi per V1 e V2 (prova del 2026-12-09): i casi 4 e 8 restano come nella spec. Per il Ruling V10, il caso 5 verifica anche il codice SIP di una chiamata in uscita con il trunk occupato (486, non 603).
- [x] **Step 2: Prova debian.** `E2E_SECTIONS=f4d`, con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR` esportati (riferimento `memory/reference_install-test-env.md`). Atteso: tutte le verifiche OK.
- [x] **Step 3: Prova alpine.** La stessa sezione, in parallelo alla debian, con i nomi dei container legati al PID. Atteso: OK.
- [x] **Step 4: Le 16x del flusso di chiamata.** `E2E_SECTIONS=16h,16i,16j,16k,16l,16n,16q,16t,f4c` su debian-12 e su alpine-3.22. Atteso: tutte le verifiche OK.
- [x] **Step 5: Commit.** `test: prova end-to-end f4d delle chiamate in Stasis`

### Task 7: Suite completa, prove complete, documenti, merge

**Files:**
- Modify: `README.md`, `packaging/README.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`, `docs/roadmap.md`
- Modify: `docs/progress/DECISIONS.md` (nota datata in ADR-0005) e `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`, solo se la prova o l'esecuzione hanno cambiato un punto

- [x] **Step 1: Prova completa.** Debian-12 e alpine-3.22 senza `E2E_SECTIONS`. Atteso: tutte le sezioni OK, in particolare le 16x, che dimostrano il comportamento invariato.
- [x] **Step 2: Suite completa.** `packaging/dev/test.sh --all`. Atteso: tutto verde.
- [x] **Step 3: Documenti.**
  - README: flusso di chiamata con `yggdrasil-calls`, ripiego e guardia, code fuori, limiti dei ripieghi applicati.
  - packaging/README: sezione `f4d`, prova `spike-stasis-calls`, `uas-early.xml`.
  - JOURNAL: decisioni, comportamenti di Asterisk trovati, esiti, backlog della Fase 11.
  - STATE, con la prossima azione: pezzo 5.
  - roadmap: Fase 4, pezzo 4 chiuso.
- [x] **Step 4: Commit e merge.** Commit `docs: chiamate in Stasis nei documenti del pezzo 4`; merge locale in `develop`; worktree e branch rimossi.

## Ruling del piano

1. Ruling: prova su Asterisk reale come Task 1, prima di ogni riga di codice, con i ripieghi già decisi nella spec — metà dei comportamenti è nuova (bridge prima della risposta, `T` con il WebSocket aperto, `SHARED` e `IMPORT` per `uniqueid`, `*1` attraverso la gamba) e un errore lì cambierebbe la subroutine dopo tre task paralleli — costo: un task senza codice di prodotto e una pausa solo se V7 o V10 falliscono.
2. Ruling: le fixture delle due strade registrate nel Task 1 — «stesso record» si prova solo confrontando la stessa scena, e il Task 3 può partire in parallelo senza Asterisk — costo: nove coppie di file da tenere.
3. Ruling: contratti (nomi di app, context e variabili) nel Task 1 — i Task 2, 3 e 4 partono insieme dagli stessi nomi — costo: costanti inutilizzate per un task.
4. Ruling: macchina a stati pura (Task 4) separata dal runner e dalla riconciliazione (Task 5) — un revisore può accettare le transizioni e rifiutare la gestione degli errori ARI, e le transizioni si provano senza finti — costo: il Task 5 dipende dal 4 e non è parallelo.
5. Ruling: il Task 6 prova anche le 16x del flusso di chiamata prima del giro completo — un difetto del flusso si vede in un'ora invece che a fine pezzo — costo: due giri in più per sistema.
6. Ruling: il server fermo si prova con `SIGSTOP` del processo di `yggdrasil` — Asterisk è un processo figlio e resta acceso, il WebSocket resta aperto ed è proprio il caso della guardia — costo: per qualche secondo anche l'HTTP del server è fermo; il caso non chiama la v1 mentre il server è fermo e la `trap` lo riprende.
7. Ruling: il ripiego con l'applicazione non connessa (`STASISSTATUS=FAILED`) si prova nel Task 1 e non nella f4d — chiudere solo il WebSocket di un'applicazione dall'esterno non è affidabile nei container — costo: in prodotto quel ramo si prova solo nella prova di Asterisk e nei test sul testo del dialplan.
8. Ruling: ogni `Hangup()` senza argomento raggiungibile da chi chiama dopo il Gosub diventa `Hangup(${YGG_DIALCAUSE})`, esclusi gli exten `h` e gli hangup handler (aggiunto dal Task 1, accettato dal coordinatore) — su Stasis `Hangup()` dopo un Dial fallito dà 603 invece di 404/486 (prova V10) — costo: più punti del dialplan cambiati nel Task 2, provati da `hangup_keeps_dial_cause` e dal caso 5 della f4d.
