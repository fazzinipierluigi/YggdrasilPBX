# Presenza e non disturbare (Fase 4, pezzo 6) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** non disturbare lato centralino per interno (chiamate all'uscita di «nessuna risposta», codici `*76`/`*78`/`*79`, tasto BLF con la spia su `Custom:ygg-dnd-…`, DND locale dei telefoni spento dove il produttore lo permette), stato manuale informativo, postazioni condivise, evento `presence.changed` e campi `dnd`/`desk` di `extension.state`, rotte v1 `/api/v1/presence…` con il permesso nuovo `Presence`, pannello e TUI. Prova end-to-end `f4f`.

**Architecture:**
- **Dialplan** (`yggdrasil-telephony`): controllo `GotoIf` sulla chiave AstDB `ygg/{slug}/dnd/{n}` nell'exten dell'interno (dopo il filtro, prima del follow-me) e nella variante di `phone_steps` per membri di ring group, passi del follow-me di altri interni e segretarie; hint di `sys_agent` combinato con `Custom:`; context `tenant-{slug}-sys_dnd` (codici) e `tenant-{slug}-sys_dndset` (subroutine che scrive chiave, spia, spia della postazione e `UserEvent(YggDnd,…)`); control context `ygg-dnd` per il server; due passi in `sys_hotdesk`.
- **Server**: `services::presence` (copia in MongoDB, collezione `presence`, ambito `PresenceScope`, audit, riallineamento, task `run_presence_events` sugli `YggDnd`), eventi (`presence.changed`, `extension.state` con `dnd` e `desk`, istantanea), handler v1 sottili, server function del pannello e canale della TUI.
- **Provisioning**: `ServiceCode::Dnd` risolto in `KeyAction::Blf { number: "*76{linea 1}" }`; riga del DND locale per i produttori confermati dal Task 1.

**Tech Stack:** Rust (axum 0.8, tokio, utoipa, leptos con rust-ui, ratatui, `yggdrasil-ari`), dialplan di Asterisk 22.11, prova in Python con la sola libreria standard e SIPp come gli spike dei pezzi 4 e 5. Nessuna dipendenza nuova nel `Cargo.lock`.

**Spec:** `docs/superpowers/specs/2026-12-10-phase4-presence-dnd-design.md` (autorità; i § citati sono suoi). Nessuna ADR nuova (spec §21.4). Modello del pezzo precedente: `docs/superpowers/plans/2026-12-10-phase4-call-commands.md`.

## Global Constraints

- **Git**
  - Il branch parte da `develop`, che contiene il merge del pezzo 5 (`git log develop --oneline | grep -i "phase4-call-commands"`), e dai commit di spec e piano.
  - Worktree `.claude/worktrees/phase4-presence-dnd`, branch `feat/phase4-presence-dnd`. Ogni worktree, anche quelli dei task paralleli, ha il proprio `target/`: mai un `CARGO_TARGET_DIR` condiviso. `target/site` è una copia vera (`cp -a`).
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - Nessun push. A fine branch, merge locale in `develop`. Non toccare i file non tracciati del checkout principale: `uas.out`, `uas.pid`, `.superpowers/`, `.claude/`.
- **Lingua:** testi, commenti, commit e documenti in italiano con gli accenti corretti. Identificatori Rust in inglese. Nomi di context, chiavi AstDB, stati di device, eventi del dialplan, `code` degli errori, valori di `status` e `source` esattamente come nei Valori.
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità:**
  - Nessun `unwrap`, `expect`, `panic!` o `todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e con `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, puliti, in due chiamate separate.
- **Test**
  - **Solo** con `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p <crate> <filtro>` (d'ora in poi «`T -p <crate> <filtro>`»: il comando intero va scritto ogni volta). Per il server, i test d'integrazione sono moduli di `crates/yggdrasil-server/tests/it/`, e un file nuovo si registra in `tests/it/main.rs`. `--all` una volta sola, nel Task 12.
  - Mai test in background, mai due giri di test insieme fra agenti o fra worktree: il pool MongoDB è condiviso.
  - Se sccache dà «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f`: fermare per PID.
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **UI:** solo componenti e blocchi rust-ui (nessun controllo nativo, nessuna shell scritta a mano); testi nel crate condiviso `yggdrasil-ui`; TUI con le stesse regole e permessi.
- **Invarianti:**
  - La chiave `ygg/{slug}/dnd/{n}` la scrive solo il dialplan (`sys_dndset`, `ygg-dnd`), mai `ygg-astdb`.
  - Il server valida slug (`check_slug`) e interno (`check_identifier`) prima di ogni richiesta a `ygg-dnd`; il dialplan filtra di nuovo con `FILTER`.
  - Nessuna rotta v1 risponde 200 a un cambio di `dnd` prima del `YggDnd` con il suo `req`.
  - Nessun parametro di provisioning che il Task 1 non abbia confermato su una fonte ufficiale del produttore.
  - Nessun numero esterno in log, audit ed eventi del pezzo.
- **Compatibilità:**
  - Cambiano di proposito: il testo del dialplan (controlli, context, codici, hint, `sys_hotdesk`, hint di `sys_agent`, `ygg-dnd`: snapshot `insta` riaccettati con le sole aggiunte), `SERVICE_CODES`, `Module::ALL` da 21 a 22 e i test che contano i moduli, il seed delle ACL a 12, `ServiceCode` (variante `Dnd`) e i file generati dei produttori confermati, `CATALOG` da 8 a 9 tipi, `ExtensionStateData` (campi `dnd`, `desk`) con i test degli eventi che ne confrontano la forma, il catalogo del backup (collezione `presence`).
  - Ogni altro test esistente modificato è un errore, in particolare `cdr::collector`, `cdr_stasis`, `cdr_commands`, `calls_app`, `call_services_*`, `hotdesk`, `follow_me`, `secretary`, `api_v1_calls`, `api_v1_call_commands`.
- **End-to-end:** sezione nuova `f4f` di `packaging/test/in-container-test.sh`, su debian-12 e alpine-3.22. Nessun pacchetto nuovo nelle immagini di prova. Le 16x, la f4c, la f4d e la f4e restano verdi.
- **Valori**

  | Voce | Valore |
  |---|---|
  | modulo | `Presence`, «Presenza», «Non disturbare e stato manuale degli interni.»; `Module::ALL` = 22 (ultimo); seed 12: `tenant-admin` Scrittura, `privacy-admin` Nessuno |
  | chiave AstDB | `ygg/{slug}/dnd/{n}`: `1` attivo, `0` spento, assente = spento |
  | stato di device | `Custom:ygg-dnd-{slug}-{n}` (interni e postazioni), `INUSE` / `NOT_INUSE` |
  | codici | `*76` inverte, `*78` attiva, `*79` disattiva (in `SERVICE_CODES`), `*76{n}` inverte (tasto, exten esatto per interno e postazione) |
  | hint | `exten => *76{n},hint,Custom:ygg-dnd-{slug}-{n}` nel context interno; `sys_agent`: device di oggi `&Custom:ygg-dnd-{slug}-{n}` |
  | context | `tenant-{slug}-sys_dnd` (exten = interno, variabile `YGG_DND_OP` = `toggle`/`on`/`off`); `tenant-{slug}-sys_dndset` (subroutine, exten = interno, `ARG1` `0`/`1`, `ARG2` origine, `ARG3` `req`); `ygg-dnd` (`YGG_REQ`, `YGG_SLUG`, `YGG_EXT`, `YGG_OP` = `on`/`off`/`seed`/`desk`/`clear`, `YGG_SRC` = `api`/`panel`/`tui`/`sync`) |
  | eventi del dialplan | `UserEvent(YggDnd,slug: …,extension: …,dnd: 0\|1,prev: 0\|1,source: phone\|api\|panel\|tui\|sync,req: …)`; `UserEvent(YggDndDesk,req: …,status: ok\|error)`; errore `UserEvent(YggDnd,req: …,status: error)` |
  | storico | `UserEvent(YggStep,kind: dnd,extension: {n})`; passo `dnd`; registro «L'interno {n} era in non disturbare», colonne `Non disturbare` / `interno {n}` |
  | uscita «nessuna risposta» | passo finale del follow-me attivo; altrimenti casella con `Greeting::Unavailable` se esiste e `vm_on_no_answer`; altrimenti `Hangup(17)` |
  | suoni | `do-not-disturb` poi `activated` / `de-activated` (ripiego V8: solo i secondi) |
  | tasto | `ServiceCode::Dnd` (serde `dnd`), etichetta «Non disturbare», `KeyAction::Blf { number: "*76{linea 1}" }`, orfano «nessun interno sulla linea 1» |
  | collezione | `presence` (DB del tenant), `_id` = interno, `dnd`, `dnd_changed_at`, `dnd_source`, `status`, `status_changed_at`; backup: stato |
  | stati manuali | `available` «Disponibile» (predefinito), `away` «Assente», `meeting` «In riunione», `break` «In pausa», `out_of_office` «Fuori ufficio» |
  | origini | `phone` «dal telefono», `api` «dall'API», `panel` «dal pannello», `tui` «dalla TUI», `sync` «riallineamento» |
  | rotte | `GET /api/v1/presence` (Elenco; `limit`, `cursor`, `dnd`, `status`), `GET /api/v1/presence/{extension}` (Lettura), `PATCH /api/v1/presence/{extension}` (Scrittura; `{"dnd"?, "status"?}`) |
  | errori | `presence_unavailable` (503); 404 `not_found` per interno inesistente, postazione, altro tenant o fuori da `Only`; 422 `validation` |
  | audit | `presence.dnd` (`extension`, `dnd`), `presence.status` (`extension`, `status`); solo cambi veri da v1, pannello, TUI |
  | evento | `presence.changed` (`Presence: Elenco`; `extension`, `name`, `dnd`, `status`, `changed`, `source`); `extension.state` + `dnd: bool`, `desk: string \| null` |
  | code | operatore in DND = occupato (hint `INUSE`); `joinempty`/`leavewhenempty` invariati |
  | tempi | risposta di `ygg-dnd` entro 5 s, poi 503; riallineamento a ogni connessione ad ARI e ogni 300 s; chiave orfana cancellata dopo due giri |
  | e2e | sezione `f4f`, `[f4f]=16c` in `e2e_select`, dopo la `f4e` e prima della 17; interni 166 (con casella), 167, 168, postazione 169; porte 5118-5121; applicazioni `f4f-crm` (`Presence: Scrittura`, `Extensions: Elenco`, `Cdr: Lettura`) e `f4f-lettore` (`Extensions: Elenco`); prefisso `f4f_` |

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (prova su Asterisk, verifica dei produttori, fixture, contratti) da solo, per primo. Gli altri partono solo con il resoconto scritto e i ripieghi applicati a spec e piano (Step 7 del Task 1).
- Dopo il Task 1, **in parallelo** in worktree separati (al più due che compilano insieme, giri di test in fila con il `flock`):
  - **Task 2**: dialplan, solo `crates/yggdrasil-telephony/src/config_gen*`;
  - **Task 3**: modulo `Presence` e seed 12, `crates/yggdrasil-acl` e i test che contano i moduli;
  - **Task 4**: dominio `presence` in `yggdrasil-telephony` e `AstDbClient::dnd` in `yggdrasil-ari`;
  - **Task 5**: provisioning, `crates/yggdrasil-telephony/src/provisioning/`;
  - **Task 6**: storico, `cdr/collector.rs` e registro chiamate.

  Conflitti attesi solo in `tests/it/main.rs` dei due crate; li risolve chi fa il merge per secondo.
- **Task 7** (servizio, riallineamento, postazioni) dopo i Task 2 e 4.
- **Task 8** (eventi) dopo il Task 7.
- **Task 9** (v1) dopo i Task 3 e 8. **Task 10** (pannello e TUI) dopo i Task 3, 5 e 7; i Task 9 e 10 in parallelo.
- **Task 11** (prova `f4f`) dopo tutti. **Task 12** (suite completa, prove complete, documenti, merge) alla fine, da solo.

## Review Focus

1. **Stati divergenti fra chiave, copia e spia**: `YggDnd` perso (server fermo durante un `*76`), Asterisk riavviato, backup ripristinato su un Asterisk vuoto, interno cancellato con il DND attivo. Atteso: un giro di riallineamento allinea copia e spia alla chiave, semina la chiave dalla copia solo se manca, pulisce le orfane al secondo giro. Test nel Task 7 (`reconcile_follow_key`, `reconcile_seed_from_copy`, `reconcile_orphan_two_rounds`, `missed_phone_event_recovered`, `delete_extension_clears`).
2. **Squilli in non disturbare per strade laterali**: postazione occupata, cellulare «insieme», più contatti, consultazione o trasferimento del pezzo 5 verso l'interno, passo «interno» del follow-me di un collega. Atteso: nessun squillo; il click-to-call dell'interno stesso squilla. Test nel Task 2 (`dnd_check_before_desk_and_mobile`, `dnd_check_in_phone_steps`, `no_dnd_check_in_c2cring`, `cmd_contexts_reach_dnd_check`).
3. **Chi comanda dal telefono**: `*76166` composto da 167, da un trunk, da una postazione libera, da `acme-1` quando esiste `acme`. Atteso: rifiuto, nessuna scrittura. Test nel Task 2 (`dnd_toggle_key_only_owner`, `dnd_codes_reject_trunk_and_free_desk`) e caso 9 della f4f.
4. **Doppioni e corse degli eventi**: richiesta v1 e codice dal telefono quasi insieme; stesso `req` ricevuto due volte; `PATCH` con lo stesso valore mentre la copia è indietro. Atteso: la copia segue l'ordine degli `YggDnd`, un evento per cambio della copia, audit solo con `prev` diverso, il `PATCH` scrive sempre in Asterisk. Test nel Task 7 (`duplicate_req_not_republished`, `set_dnd_same_value_still_written`, `stale_copy_patch_realigns`, `concurrent_api_and_phone_ordered`).
5. **Provisioning sbagliato**: parametro del DND locale non confermato, feature key sync accesa, tasto senza linea 1, tasto su una base DECT. Atteso: nessuna riga non confermata, `feature_key_sync` mai a `1`, tasto orfano con avviso. Test nel Task 5 (`feature_key_sync_never_enabled`, `dnd_key_orphan_without_line`, `dnd_key_not_on_dect`, `local_dnd_only_confirmed_vendors`).

---

### Task 1: Prova su Asterisk 22.11, verifica dei produttori, fixture e contratti

**Files:**
- Create: `packaging/test/sipp/spike-presence-dnd/` (`Dockerfile`, `run.sh`, `inside.sh`, `pjsip.conf`, `extensions.conf` con i context del §6.3-§6.4 e i passi del §6.2 scritti a mano, `spike.py` driver ARI e SIPp sul modello di `packaging/test/sipp/spike-call-commands/`, uno scenario SIPp `subscribe-feature.xml` per V1), `docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`
- Create: `crates/yggdrasil-server/tests/fixtures/cdr/dnd/<scena>.jsonl` (le sei scene del §17)
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs` (solo i contratti, senza usarli)

**Interfaces:**
- Produces (`yggdrasil_telephony::config_gen`): `pub fn dnd_key(slug: &str, number: &str) -> String` (`ygg/{slug}/dnd/{number}`), `pub fn dnd_device(slug: &str, number: &str) -> String` (`Custom:ygg-dnd-{slug}-{number}`), `pub fn dnd_context(slug: &str) -> String` (`tenant-{slug}-sys_dnd`), `pub fn dnd_set_context(slug: &str) -> String` (`tenant-{slug}-sys_dndset`), `pub const DND_CONTROL_CONTEXT: &str = "ygg-dnd"`, `pub const DND_EVENT: &str = "YggDnd"`, `pub const DND_DESK_EVENT: &str = "YggDndDesk"`, `pub const DND_TOGGLE_CODE: &str = "*76"`, `pub const DND_ON_CODE: &str = "*78"`, `pub const DND_OFF_CODE: &str = "*79"`, `pub const MARKER_DND: &str = "dnd"`.
- Produces: fixture JSONL nel formato di `tests/fixtures/cdr/commands/*.jsonl`, scene `dnd_voicemail`, `dnd_busy`, `dnd_follow_me_final`, `dnd_ring_group_member`, `dnd_queue_agent`, `dnd_toggle_code`.
- Produces: il resoconto con una riga per V1-V9 (verdetto **REALIZZABILE**, **REALIZZABILE CON AVVERTENZA** o **IRREALIZZABILE**), la tabella dei produttori (parametro del DND locale, fonte ufficiale con URL e versione del firmware, oppure «non confermato»), e i vincoli per i task.

- [x] **Step 1: Codici liberi.** Con grep sul generatore e sulla validazione: `*76`, `*78`, `*79` non sono codici né pattern esistenti; nessun interno può cominciare con `*` (`validate_identifier`). Annotare nel resoconto.
- [x] **Step 2: Prova V1 e V2** (`as-feature-event` → 489; hint su `Custom:` con NOTIFY `confirmed`/`terminated`, persistenza dopo `core restart now`). Se V1 mostra che Asterisk accetta il pacchetto, fermarsi e chiedere al coordinatore con l'evidenza (log SIPp e di Asterisk).
- [x] **Step 3: Prova V3, V4 e V6** (`ygg-dnd` via ARI; chiamata diretta in DND con casella, senza casella, con follow-me attivo e passo finale, con `yggdrasil-calls` connessa e un finto server ARI che registra gli `StasisStart`; membro di ring group). Se uno fallisce, fermarsi e chiedere.
- [x] **Step 4: Prova V5, V7 e V8** (operatore di coda con l'hint combinato, anche con tutti gli operatori in DND e `max_wait_s`: chi chiama esce a tempo; postazione `*11`/`*12`/`*76`; suoni installati per `it` ed `en`). Se una fallisce, applicare il ripiego del §17.
- [x] **Step 5: Fixture (V9).** Registrare le sei scene; togliere gli indirizzi IP della rete di prova.
- [x] **Step 6: Produttori.** Per Yealink, Poly, Snom, Grandstream e Fanvil cercare il parametro che spegne il DND locale nella guida dell'amministratore o nel riferimento dei parametri del produttore (non forum, non fornitori terzi); per Yealink e Poly anche il parametro della feature key sync e il suo valore predefinito. Scrivere fonte e parametro nel resoconto; «non confermato» dove manca una fonte ufficiale.
- [x] **Step 7: Resoconto e ripieghi.** Scrivere il resoconto (ambiente, tabella degli esiti, tabella dei produttori, vincoli). Per ogni voce non **REALIZZABILE** applicare il ripiego del §17 con una nota datata nella spec (§17 e i § toccati, §8.3 per i produttori) e nei passi dei Task 2, 5, 6, 7 e 11 di questo piano.
- [x] **Step 8: Contratti.** Aggiungere a `config_gen.rs` funzioni e costanti dei Produces, con il test unitario `dnd_contract_values` che le confronta con i Valori. Eseguire `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony dnd_contract`. Atteso: PASS.
- [x] **Step 9: fmt e clippy puliti**
- [x] **Step 10: Commit.** `test: prova su Asterisk del non disturbare, produttori, fixture e contratti`

### Task 2: Dialplan del non disturbare (parallelo ai Task 3, 4, 5 e 6)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs` (`extension_exten`, `SERVICE_CODES`, `is_internal_number`, hint, `hotdesk_context`, `ygg-dnd` accanto agli altri control context), `config_gen_apps.rs` (una variante di `phone_steps` con il controllo, usata solo da membri dei ring group, passi «interno» del follow-me di un altro interno e gambe delle segretarie in `config_gen_services.rs`; ritorno dal parcheggio, follow-me dell'interno stesso e `sys_c2cring` restano senza; `sys_agent` exten e hint), un modulo nuovo `config_gen_dnd.rs` figlio di `config_gen` per `sys_dnd`, `sys_dndset` e `ygg-dnd`
- Test: crea `crates/yggdrasil-telephony/tests/it/dnd_dialplan.rs` (registrato in `tests/it/main.rs`); snapshot riaccettati

**Interfaces:**
- Consumes: i contratti del Task 1; `follow_me_on_test`, `vm::box_goto`, `caller_steps`, `DENIED_SOUND`, `exten_block`.
- Produces: nel dialplan di ogni tenant con almeno un interno che non è una postazione: i controlli del §6.2, `sys_dnd`, `sys_dndset`, gli exten `*76`, `*78`, `*79`, `*76{n}` e i loro hint, i passi di `sys_hotdesk` del §7; una volta sola nel file, `[ygg-dnd]`.

- [x] **Step 1: Test** in `dnd_dialplan.rs` (tenant `acme`, interno `101` con casella e `vm_on_no_answer`, `102` senza casella, `103` con follow-me attivo e passo finale coda `500`, postazione `190`):
  - `dnd_check_after_filter_before_follow_me`: nell'exten di `101` con filtro e follow-me, l'ordine è `filter_check`, `GotoIf($["${DB(ygg/acme/dnd/101)}"="1"]?dnd)`, `follow_me_check`, …, `(dnd)UserEvent(YggStep,kind: dnd,extension: 101)`;
  - `dnd_exit_voicemail` (`101`: dopo il marcatore il `Goto` della casella con il saluto «non disponibile»), `dnd_exit_busy` (`102`: `Hangup(17)`), `dnd_exit_follow_me_final_step` (`103`: `GotoIf` sul follow-me attivo verso i passi della coda `500`, altrimenti l'uscita come senza follow-me);
  - `dnd_check_before_desk_and_mobile`: il controllo precede `desk_steps`, `contacts_steps` e il `Dial` con `mob_`;
  - `dnd_check_in_phone_steps`: membro `101` di un ring group, passo «interno» `101` del follow-me di `102` e segretaria `101` di un filtro: il `GotoIf` porta a un `Hangup(17)` prima del `Gosub(tenant-acme-sys_dial`;
  - `no_dnd_check_on_park_return` (ritorno dal parcheggio a `101`) e `no_dnd_check_in_own_follow_me_phones`;
  - `no_dnd_check_in_c2cring`; `cmd_contexts_reach_dnd_check` (`sys_cmdtr_`/`sys_cmdas_` arrivano a `sys_internal`, quindi al controllo);
  - `sys_agent_hint_has_dnd_state` (`&Custom:ygg-dnd-acme-101`) e `sys_agent_exten_checks_dnd`;
  - `dnd_codes_and_hints`: `*76`, `*78`, `*79` con `caller_steps` e `Goto(tenant-acme-sys_dnd,${YGG_AGENT},1)` con `YGG_DND_OP`; `*76101` con il controllo `YGG_AGENT` = `101`; `*76190` (postazione) verso l'occupante; `exten => *76101,hint,Custom:ygg-dnd-acme-101` e `*76190`; `sys_dndset` con i passi e l'ordine del §6.3 (`YGG_PREV` letto prima della scrittura, `prev` nell'evento);
  - `dnd_toggle_key_only_owner`, `dnd_codes_reject_trunk_and_free_desk` (rifiuto con `DENIED_SOUND`);
  - `dnd_codes_are_service_codes`: `*76`, `*78`, `*79` in `SERVICE_CODES`; `*76101` è un numero interno per `is_internal_number`;
  - `hotdesk_login_logout_copy_dnd`; `ygg_dnd_control_context` (operazioni, `FILTER`, `DIALPLAN_EXISTS` su `sys_dndset`, `clear` senza controllo d'esistenza); `no_dnd_for_desks` (nessun controllo nell'exten di `190`, nessun exten di `190` in `sys_dnd`);
  - i test del pezzo 4 `no_bare_dial`, `hangup_keeps_dial_cause`, `inherited_vars_complete`, `no_g_or_f_options` sul tenant completo.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony dnd_dialplan::`. Atteso: FAIL.
- [x] **Step 3: Implementare** controlli, context, codici, hint e control context secondo §6.2-§6.4 e §7, con i ripieghi del Task 1.
- [x] **Step 4: Snapshot e test esistenti.** `cargo insta review` deve mostrare solo le aggiunte. Eseguire `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony config_gen stasis_dialplan commands_dialplan dnd_dialplan queue_followme_dialplan secretary_filter recording`. Atteso: PASS.
- [x] **Step 5: Il server compila e i suoi test sul dialplan passano.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server config:: telephony_end_to_end`. Atteso: PASS.
- [x] **Step 6: fmt e clippy puliti**
- [x] **Step 7: Commit.** `feat: non disturbare nel dialplan, codici *76 *78 *79 e spia del telefono`

Nota del 2026-12-10 (Task 1). Tutte le voci sono riuscite e nessun ripiego si applica. Resoconto: `docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`.
- `ygg-dnd` non ha `light`.
- Gli errori sono sempre `UserEvent(YggDnd,req: …,status: error)`, anche per `desk` con un
  numero che non è una postazione.
- `clear` non controlla che l'interno esista.
- `seed` a chiave presente risponde `YggDnd` con `dnd` = `prev` = valore e `source: sync`.
- `YGG_SRC` si filtra con `FILTER(a-z,…)`.
- I due `DEVICE_STATE` in `sys_hotdesk` funzionano (V7). Per i codici da una postazione basta il
  `YGG_CALLER` del context `as_`.
- Con tutti i membri in DND, il `Dial` del ring group finisce subito con `BUSY`: chi chiama
  riceve 486 (V6).

### Task 3: Modulo `Presence` e seed 12 (parallelo ai Task 2, 4, 5 e 6)

**Files:**
- Modify: `crates/yggdrasil-acl/src/module.rs`, `crates/yggdrasil-acl/src/seed.rs` (versione 12, come la 11 di `CallControl`), i test che contano i moduli (quelli toccati dal Task 3 del pezzo 5) e gli altri che il compilatore o i test segnalano

**Interfaces:**
- Produces: `Module::Presence` (serializzato `"Presence"`), ultimo di `Module::ALL: [Module; 22]`; seed 12 con `PRESENCE_GRANTS = [("tenant-admin", Module::Presence, Level::Scrittura), ("privacy-admin", Module::Presence, Level::Nessuno)]`, aggiunta idempotente e rimozione come la 11.

- [x] **Step 1: Test.** `presence_module` (etichetta e descrizione dei Valori, ultimo, `ALL.len() == 22`); `seed_12_grants_presence` (grant dopo il seed, secondo giro invariato, rimozione); `presence_grantable_to_applications`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-acl presence seed_12`. Atteso: FAIL.
- [x] **Step 3: Implementare** variante, etichette e seed 12.
- [x] **Step 4: Aggiornare i conteggi** (21 → 22 e gli elenchi attesi). Eseguire `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-acl` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_applications:: api_v1_users:: users_service:: roles_service:: tui_channel:: seed`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: modulo Presence per la presenza e il non disturbare, seed 12`

### Task 4: Dominio della presenza e richiesta a `ygg-dnd` (parallelo ai Task 2, 3, 5 e 6)

**Files:**
- Create: `crates/yggdrasil-telephony/src/presence.rs` (registrato in `lib.rs`)
- Modify: `crates/yggdrasil-ari/src/astdb.rs` (`AstDbClient::dnd`, `dnd_desk`), `crates/yggdrasil-server/src/services/astdb.rs` (trait `AstDb` e finto)
- Test: crea `crates/yggdrasil-telephony/tests/it/presence_store.rs`; aggiunte in `crates/yggdrasil-ari/tests/it/astdb.rs` (o il file dei test del client AstDB)

**Interfaces:**
- Produces (`yggdrasil_telephony::presence`): `pub const PRESENCE_COLLECTION: &str = "presence"`; `pub enum PresenceStatus { Available, Away, Meeting, Break, OutOfOffice }` (serde `snake_case`, `Default` = `Available`, `label_it()`); `pub enum PresenceSource { Phone, Api, Panel, Tui, Sync }` (serde `snake_case`, `label_it()`); `pub struct PresenceDoc { pub extension: String /* _id */, pub dnd: bool, pub dnd_changed_at: Option<DateTime>, pub dnd_source: Option<PresenceSource>, pub status: PresenceStatus, pub status_changed_at: Option<DateTime> }`; `pub async fn get(db, extension) -> Result<PresenceDoc, TelephonyError>` (predefiniti se assente), `pub async fn list(db, after: Option<&str>, limit: u32) -> …`, `pub async fn set_dnd_copy(db, extension, dnd, source, at) -> Result<bool /* cambiata */, …>`, `pub async fn set_status(db, extension, status, at) -> Result<bool, …>`, `pub async fn delete(db, extension)`.
- Produces (`yggdrasil_ari::AstDbClient`): `pub async fn dnd(&self, slug: &str, extension: &str, op: DndOp, source: &str) -> Result<DndReply, AstDbError>` con `pub enum DndOp { On, Off, Seed, Clear }` e `pub struct DndReply { pub req: String, pub dnd: bool, pub prev: bool }`; `pub async fn dnd_desk(&self, slug: &str, desk: &str) -> Result<(), AstDbError>`. Stessi controlli e tempo massimo di `follow_me_op`.
- Produces (server): metodi `dnd` e `dnd_desk` nel trait `AstDb` di `services/astdb.rs` e nel suo finto, che registra le richieste e risponde con un valore configurabile.

- [x] **Step 1: Test.** `presence_store.rs`: `defaults_when_missing`, `set_dnd_copy_reports_change` (stesso valore → `false`), `set_status_roundtrip`, `list_cursor_by_number`, `delete_removes`; serde `status_wire_names` (i cinque valori), `source_wire_names`. ARI: `dnd_control_request` (variabili `YGG_OP`, `YGG_SRC`, `YGG_SLUG`, `YGG_EXT` sul canale `Local/answer@ygg-dnd`; risposta `YggDnd` con lo stesso `req` → `DndReply`; `status: error` → `AstDbError::Failed`; nessuna risposta → `Timeout`; slug o interno non validi rifiutati senza richiesta).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony presence_store::` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-ari dnd_control`. Atteso: FAIL.
- [x] **Step 3: Implementare** modulo, client e trait con il finto.
- [x] **Step 4: Eseguire e vedere passare.** Gli stessi comandi, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server hotdesk follow_me secretary`. Atteso: PASS, test esistenti invariati salvo il finto.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: documento della presenza e richieste al context ygg-dnd`

Nota del 2026-12-10 (Task 1, V3). Resoconto: `docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`.
- La risposta arriva dal `;1` di `Local/answer@ygg-dnd-XXXXXXXX`.
- `ygg-dnd` va in `CONTROL_CONTEXTS`, e `YggDnd` e `YggDndDesk` vanno in `deliver` (ruling del
  preflight, confermato dal vivo).
- Per ogni operazione il client accetta tutti e due i nomi d'evento con il proprio `req`:
  `status: error` arriva sempre come `YggDnd`.
- Un `YggDnd` di successo non ha `status`: si riconosce da `dnd` e `prev`.
- Nessun `DndOp::Light`: V2 è riuscita.

### Task 5: Provisioning — tasto «Non disturbare» e DND locale spento (parallelo ai Task 2, 3, 4 e 6)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/keys.rs` (`ServiceCode::Dnd`, risoluzione con la linea 1), i generatori dei produttori confermati dal Task 1 (`yealink.rs`, `poly.rs`, `snom.rs`, `grandstream.rs`, `fanvil.rs`)
- Test: unitari in `keys.rs`; aggiunte nei test dei generatori (`crates/yggdrasil-telephony/tests/it/provisioning_*.rs`)

**Interfaces:**
- Consumes: la tabella dei produttori del resoconto del Task 1; `DND_TOGGLE_CODE`.
- Produces: `ServiceCode::Dnd` (`code()` = `*76`, `default_label()` = «Non disturbare»); in `resolve_keys`, `KeyKind::Service { code: Dnd }` → `KeyAction::Blf { number: format!("*76{n}") }` con `n` il numero della linea 1 del profilo, o `KeyWarning::Orphan { reason: "nessun interno sulla linea 1" }`.

- [x] **Step 1: Test.** `dnd_key_resolves_to_blf_on_line_one` (linea 1 `101` → `Blf { number: "*76101" }`, etichetta «Non disturbare»; postazione `190` → `*76190`); `dnd_key_orphan_without_line`; `dnd_key_not_on_dect` (base Gigaset: nessun tasto, comportamento di oggi per `keys = 0`); `dnd_key_label_fits`; per ogni produttore confermato `local_dnd_disabled_<produttore>` (la riga esatta del resoconto nel file generato, prima delle righe aggiuntive dei template); `local_dnd_only_confirmed_vendors` (nessuna riga per un produttore «non confermato»); `feature_key_sync_never_enabled` (Yealink: nessun `account.X.feature_key_sync = 1`; Poly: nessun `voIpProt.SIP.serverFeatureControl.dnd="1"`, o i parametri del resoconto); il tasto BLF `*76101` nel formato di ogni generatore (Yealink tipo 16, Snom `blf sip:*76101@…`, Fanvil `*76101@1/bc`, Grandstream BLF, Poly `attendant.resourceList`).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony keys:: provisioning`. Atteso: FAIL sui test nuovi.
- [x] **Step 3: Implementare** variante, risoluzione e righe del DND locale.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server phones provisioning phone_keys`. Atteso: PASS; gli snapshot dei file generati cambiano solo per la riga del DND locale.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: tasto Non disturbare e DND locale spento nel provisioning dei telefoni`

Nota del 2026-12-10 (Task 1, produttori). Resoconto: `docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`.
- Righe del DND locale confermate:
  - Yealink: `features.dnd.allow = 0`;
  - Poly: `feature.doNotDisturb.enable = 0`;
  - Snom: `no_dnd` = `on` (`<no_dnd perm="…">on</no_dnd>`);
  - Grandstream: `P8446 = 0`, nei modelli GRP261x, GRP26xx e GXP21xx.
- **Fanvil non confermato**: nessuna riga, e `local_dnd_only_confirmed_vendors` lo controlla.
- `feature_key_sync_never_enabled` usa i nomi ufficiali, assenti o `0`:
  - Yealink: `features.feature_key_sync.enable` e `account.X.feature_key_sync.enable`, non
    `account.X.feature_key_sync`;
  - Poly: `voIpProt.SIP.serverFeatureControl.dnd`.

### Task 6: Storico — passo `dnd` (parallelo ai Task 2, 3, 4 e 5)

**Files:**
- Modify: `crates/yggdrasil-server/src/cdr/collector.rs` (marcatore `kind: dnd`), il registro chiamate del pannello (`crates/yggdrasil-ui/src/pages/cdr_path.rs`) e della TUI (`crates/yggdrasil-tui/src/ui/cdr.rs`), i testi nel crate condiviso
- Test: unitari in `collector.rs`; crea `crates/yggdrasil-server/tests/it/cdr_dnd.rs`

**Interfaces:**
- Consumes: le fixture `cdr/dnd/` e `MARKER_DND` del Task 1.
- Produces: passo `dnd` (subject l'interno, esito `Success`) nei record; nessuna API nuova.

- [x] **Step 1: Test.** Unitario `dnd_marker_opens_step`; `cdr_dnd.rs` un test per fixture: `dnd_voicemail` (passi `dnd` poi casella, `outcome` della casella), `dnd_busy` (`dnd`, `outcome` `busy`), `dnd_follow_me_final` (`dnd` poi i passi della coda), `dnd_ring_group_member` (nessun passo `dnd` né `ring` per il membro in DND), `dnd_queue_agent` (nessun passo per l'operatore in DND), `dnd_toggle_code` (nessun record di chiamata o un record di servizio come per `*21`, secondo la fixture: il test fissa quello che l'esistente fa per `*21`). Pannello e TUI: `dnd_step_phrase` («L'interno 101 era in non disturbare», colonne `Non disturbare` / `interno 101`).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server cdr::collector cdr_dnd::`. Atteso: FAIL.
- [x] **Step 3: Implementare** il passo e le frasi.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `cdr_stasis:: cdr_commands:: cdr_writer:: events_calls::` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-ui cdr` e `-p yggdrasil-tui cdr`. Atteso: PASS, test esistenti invariati.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: lo storico mostra le chiamate arrivate a un interno in non disturbare`

Nota del 2026-12-10 (Task 1, fixture). Resoconto: `docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`.
- In `dnd_follow_me_final` il passo finale è il **ring group 600**, non una coda. Il test
  aspetta `dnd` e poi i passi del ring group.
- `dnd_ring_group_member` non ha alcun marcatore `dnd`: il membro 102 si vede solo dalla gamba
  `Local/m1@…` chiusa con `cause: 17`.
- In `dnd_queue_agent` l'operatore in DND non compare affatto.
- In `dnd_busy` il canale di chi chiama chiude con `cause: 17`.
- In `dnd_toggle_code` c'è solo un `YggDnd` dal canale `PJSIP/acme-100-…`, nessun `YggStep`.
- Con tutti i membri di un ring group in DND, il `no_answer` arriva subito.

### Task 7: Servizio della presenza, eventi del dialplan e riallineamento (dopo i Task 2 e 4)

**Files:**
- Create: `crates/yggdrasil-server/src/services/presence.rs`; Modify: `crates/yggdrasil-server/src/services/mod.rs`, `services/hotdesk.rs` (`dnd_desk` dopo accesso e uscita dal pannello, riallineamento), la cancellazione degli interni (`services/extensions.rs` o dove sta), l'avvio dei task (accanto a `run_hotdesk_events`), `crates/yggdrasil-server/src/backup/catalog.rs` (`presence` come stato)
- Test: crea `crates/yggdrasil-server/tests/it/presence_service.rs`

**Interfaces:**
- Consumes: `presence::*` e `AstDb::dnd`/`dnd_desk` (Task 4), `services::audit`, `EventBus` del pezzo 3 (solo `publish`: i tipi nuovi li aggiunge il Task 8; qui il servizio chiama una funzione `events::presence::announce(state, tenant, change)` che il Task 8 riempie, oggi vuota con un test che ne fissa la chiamata).
- Produces:
  - `pub enum PresenceScope { All, Only(String) }`; `pub fn scope_of(caller: &V1Caller) -> Option<PresenceScope>`;
  - `pub struct PresenceView { extension, name, dnd, dnd_changed_at, status, status_changed_at }` (lo `state` lo aggiunge il Task 8);
  - `pub async fn get(state: &AppState, ctx: &TenantContext, scope: &PresenceScope, extension: &str) -> Result<PresenceView, ServiceError>`, `list(…, scope, filter: PresenceFilter, page) -> Result<Page<PresenceView>, ServiceError>`, `set_dnd(…, actor: &Actor, scope, extension, dnd: bool, source: PresenceSource) -> Result<PresenceView, ServiceError>`, `set_status(…, actor, scope, extension, status: PresenceStatus, source) -> Result<PresenceView, ServiceError>`, `patch(…, dnd: Option<bool>, status: Option<PresenceStatus>, source)` (prima `dnd`, poi `status`);
  - `pub struct PresenceChange { pub tenant: String, pub extension: String, pub name: String, pub dnd: bool, pub status: PresenceStatus, pub changed: Vec<&'static str>, pub source: PresenceSource }`;
  - `pub async fn run_presence_events(…)` (task sequenziale sugli `YggDnd`, come `run_hotdesk_events`), `pub async fn reconcile_presence(state)` (§6.5), chiamato dove gira `reconcile_hotdesk`;
  - errore `ServiceError::Unavailable` con `code` `presence_unavailable` per i 503.

- [x] **Step 1: Test** in `presence_service.rs` (finto `AstDb`, MongoDB del pool):
  - `scope_all_and_only` (con `Only("101")`: `102` → `NotFound`; l'elenco ha solo `101`); `desk_or_unknown_not_found`;
  - `set_dnd_waits_for_reply` (la copia cambia solo dopo la risposta con il `req`), `set_dnd_same_value_still_written` (richiesta inviata; con `prev` uguale nessun audit e nessun `announce`), `stale_copy_patch_realigns` (copia `false`, chiave `1`, `PATCH {"dnd": true}` → richiesta, `prev` `1`, nessun audit, copia `true`, `announce` con `source: Sync`), `set_dnd_unavailable_changes_nothing` (timeout → 503 `presence_unavailable`, copia invariata), `status_without_asterisk`, `patch_both_dnd_first` (503 sul `dnd` → `status` invariato);
  - `phone_event_updates_copy_and_publishes` (`YggDnd` con `source: phone` → copia, un `announce` con `source: Phone`, nessun audit), `duplicate_req_not_republished`, `concurrent_api_and_phone_ordered`, `foreign_slug_ignored` (slug `acme-1` con tenant `acme`: ignorato), `invalid_values_ignored`;
  - `reconcile_follow_key`, `reconcile_seed_from_copy`, `reconcile_orphan_two_rounds`, `reconcile_desk_lights` (una richiesta `dnd_desk` per postazione), `missed_phone_event_recovered`;
  - `desk_login_from_panel_refreshes_light`, `delete_extension_clears` (documento cancellato, richiesta `Clear`);
  - `audit_only_real_changes` (voci `presence.dnd` e `presence.status` con attore e dettagli dei Valori, nessuna per i noop e per il telefono);
  - `backup_catalog_has_presence`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server presence_service::`. Atteso: FAIL.
- [x] **Step 3: Implementare** servizio, task, riallineamento, aggancio a postazioni, cancellazione e backup; lucchetto per tenant sulle scritture del DND (§11.3).
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `hotdesk follow_me secretary backup extensions_service`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: servizio della presenza con copia in MongoDB e riallineamento da AstDB`

Nota del 2026-12-10 (Task 1). Resoconto: `docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`.
- Un `YggDnd` del telefono arriva dal canale `PJSIP/…` di chi chiama, con `source: phone` e
  `req` presente ma **vuoto**: è un cambio dal telefono, mai una risposta.
- Le risposte hanno `req` pieno e vengono dai canali `Local/answer@ygg-dnd-…`.
- La spia `Custom:` sopravvive al riavvio di Asterisk (V2): la riconciliazione non riscrive le
  spie degli interni, e il `desk` delle postazioni resta come da spec.

### Task 8: Eventi — `presence.changed`, `extension.state` con `dnd` e `desk` (dopo il Task 7)

**Files:**
- Modify: `crates/yggdrasil-server/src/events/catalog.rs` (nono tipo), `events/model.rs` (`ExtensionStateData` con `dnd`, `desk`; `PresenceChangedData`), `events/extensions.rs` (copia `dnd`, occupazione delle postazioni, attività e registrazione dell'occupante), `events/bus.rs` (istantanea con la presenza), un modulo `events/presence.rs` (`announce`), l'OpenAPI degli eventi
- Test: aggiunte in `crates/yggdrasil-server/tests/it/events_extensions.rs`; crea `crates/yggdrasil-server/tests/it/events_presence.rs`

**Interfaces:**
- Consumes: `PresenceChange` e l'aggancio `announce` del Task 7; lo specchio `Extension::occupant`.
- Produces: `presence.changed` nel catalogo (`Module::Presence`, `Level::Elenco`, descrizione del §10.1); `ExtensionTracker::set_dnd(tenant, extension, dnd)` e `ExtensionTracker::set_desks(tenant, occupancy: BTreeMap<String /* postazione */, String /* occupante */>)`; `pub fn state_of(&self, tenant, extension) -> Option<ExtensionStateData>` per la risorsa v1 (Task 9).

- [x] **Step 1: Test.**
  - `events_presence.rs`: `presence_changed_catalog` (nome, permesso, descrizione; `presence.*` ora si sottoscrive, un tipo sconosciuto `presence.x` resta rifiutato); `presence_changed_shape` (campi del §10.1); `presence_snapshot_only_with_permission`; `other_tenant_never_receives`; `no_event_without_change`.
  - `events_extensions.rs`: `extension_state_dnd_and_desk` (campi nuovi, evento al cambio di `dnd`); `desk_activity_counts_for_occupant` (canale `Ringing` sull'endpoint `acme-190` con `102` seduto → `102` `ringing`); `desk_registered_counts_for_occupant`; `desk_release_restores` (dopo l'uscita `desk: null` e solo l'endpoint di `102`); i test del pezzo 3 aggiornati solo per i due campi nuovi nella forma.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server events_presence:: events_extensions::`. Atteso: FAIL.
- [x] **Step 3: Implementare** catalogo, modello, tracciatore, istantanea e `announce`.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `events_calls:: events_ws:: api_v1_events presence_service:: api_v1_openapi`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: evento presence.changed e stato degli interni con non disturbare e postazione`

### Task 9: Rotte v1 della presenza (dopo i Task 3 e 8, parallelo al Task 10)

**Files:**
- Create: `crates/yggdrasil-server/src/api_v1/presence.rs`; Modify: `crates/yggdrasil-server/src/api_v1/mod.rs` (`V1_ROUTES`, `ApiDoc`), le `PermissionDeclaration`
- Test: crea `crates/yggdrasil-server/tests/it/api_v1_presence.rs`

**Interfaces:**
- Consumes: `services::presence` (Task 7), `ExtensionTracker::state_of` (Task 8), `Module::Presence` (Task 3).
- Produces: `Presence` della v1 come nel §9.4 della spec, con `ToSchema`; tre rotte dei Valori; `PresencePatch { dnd: Option<bool>, status: Option<PresenceStatus> }` con `deny_unknown_fields`.

- [x] **Step 1: Test** in `api_v1_presence.rs`: per ogni rotta 200 con la sessione dell'amministratore e con un'applicazione `Presence: Scrittura`, 401 senza credenziale, 403 senza `Presence` (e con `Presence: Elenco` su `PATCH` e su `GET /{extension}`); `not_found_cases` (inesistente, postazione, interno di `beta`); `validation_cases` (`status` sconosciuto con `field` `status`, `dnd` stringa, corpo `{}`, campo sconosciuto, filtro `dnd=forse`); `unavailable_without_ari` (503 `presence_unavailable` per `dnd`, 200 per il solo `status`); `list_cursor_and_filters`; `state_field` (`null` senza tracciatore, presente con); audit visibile dopo un `PATCH`; inventario OpenAPI verde.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server api_v1_presence::`. Atteso: FAIL.
- [x] **Step 3: Implementare** handler sottili, `#[utoipa::path]`, `PermissionDeclaration`.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `api_v1_openapi ui_routes_declared permissions api_v1_calls::`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: presenza e non disturbare nella v1 con il permesso Presence`

### Task 10: Pannello e TUI (dopo i Task 3, 5 e 7, parallelo al Task 9)

**Files:**
- Create: `crates/yggdrasil-ui/src/pages/presence.rs` (scheda «Presenza»)
- Modify: `crates/yggdrasil-ui/src/pages/extensions.rs` (scheda sotto il follow-me, distintivo nell'elenco), `pages/phone_keys.rs` (tipo di tasto), le server function in `crates/yggdrasil-ui/src/server` e `crates/yggdrasil-server/src/ui_*.rs`, `crates/yggdrasil-tui/src/ui/extensions.rs` e `ui/phone_keys.rs`, il canale della TUI nel server
- Test: crea `crates/yggdrasil-server/tests/it/ui_presence.rs`; aggiunte nei test della TUI e del canale

**Interfaces:**
- Consumes: `services::presence` (con `PresenceScope::All`, `source` `Panel` o `Tui`), `PresenceStatus::label_it`, `PresenceSource::label_it`, `ServiceCode::Dnd`.
- Produces: server function `PresenceRead`, `PresenceSetDnd`, `PresenceSetStatus` (nomi a scelta del costruttore, dichiarate nell'inventario delle rotte del pannello); messaggi del canale TUI per leggere e scrivere.

- [x] **Step 1: Test.** `ui_presence.rs`: scheda visibile con `Presence: Lettura` in sola lettura, nascosta senza, con interruttore e scelta con `Scrittura`; `set_dnd_from_panel` (`source` `panel`, audit); `unavailable_message` (testo di `ASTERISK_UNAVAILABLE` delle postazioni o uno equivalente della presenza); distintivo «Non disturbare» nell'elenco con `Presence: Elenco`; il tipo di tasto «Non disturbare» nella pagina dei tasti; inventario delle server function verde. TUI: righe «Non disturbare» e «Stato», `d` e `p` con `Scrittura`, ignorati senza; colonna «DND»; canale con i permessi.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server ui_presence:: tui_channel::` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-tui extensions`. Atteso: FAIL.
- [x] **Step 3: Implementare** con i soli componenti rust-ui già usati nelle schede dell'interno (`SectionCard`, `ToggleField`, `Badge`, la scelta usata dal follow-me o dalle destinazioni).
- [x] **Step 4: Eseguire e vedere passare.** Gli stessi comandi, più `ui_routes_declared ui_call_apps:: phone_keys`. Atteso: PASS.
- [x] Saltato (2026-12-10): controllo visivo non fatto, servirebbe ricostruire i container yggdrasil-demo* dell'utente; da vedere sulla demo dopo il merge
- [x] **Step 6: fmt e clippy puliti**
- [x] **Step 7: Commit.** `feat: presenza e non disturbare nel pannello e nella TUI`

### Task 11: Prova end-to-end f4f (dopo i Task 1-10)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f4f`; intestazione con l'elenco delle sezioni e le dipendenze; `known` e `deps` di `e2e_select` con `[f4f]=16c`)
- Create: scenari SIPp solo se nessuno di quelli esistenti (`subscribe.xml`, `uas.xml`, `uas-ring.xml`, `call-rejected.xml`, `call-desk-login.xml`, `vmphone.py`) basta

**Interfaces:**
- Consumes: il prodotto completo; gli aiuti `sipp_relay`, `v1`, `ari_curl`, `check`, `/root/f4c-ws.py` (riscritto dalla sezione se la `f4c` è saltata).
- Aiuti della sezione: `f4f_api` (`v1` con il token di `f4f-crm` da un file d'intestazioni), `f4f_show` (diagnostica con i token oscurati), `f4f_sub` (SUBSCRIBE su `*76{n}` e stato dell'ultimo NOTIFY), `f4f_db` (`database show ygg/acme/dnd`).

- [x] **Step 1: Sezione f4f.** I casi 1-13 della spec §18, in quest'ordine, con la diagnostica stampata **prima** di ogni `check`. Interni, postazione, porte e applicazioni dei Valori, verificati liberi con grep sull'intero script (se non lo sono, si cambiano qui e nella spec con una nota datata). I ripieghi del Task 1 cambiano i casi che toccano (per esempio il caso 12 con il ripiego di V2).
- [x] **Step 2: Prova debian.** `E2E_SECTIONS=f4f`, con `YGGDRASIL_VERIFY_KEY` e `YGGDRASIL_AGE_DIR` esportati (riferimento `memory/reference_install-test-env.md`). Atteso: tutte le verifiche OK.
- [x] **Step 3: Prova alpine.** La stessa sezione, in parallelo alla debian, con i nomi dei container legati al PID. Atteso: OK.
- [x] **Step 4: Sezioni vicine.** `E2E_SECTIONS=16d,16f,16h,16i,16j,16l,16p,16q,f4c,f4d,f4e` su debian-12 e alpine-3.22 (chiamate, postazioni, BLF, code, eventi, comandi). Atteso: tutte le verifiche OK.

Nota del 2026-12-10 (Task 1). Nessun ripiego cambia i casi della §18: V2 è riuscita, e il caso 12
resta com'è. Resoconto: `docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`.
- Un SUBSCRIBE `as-feature-event` riceve 489 e lascia nel log di Asterisk l'avviso
  `No registered subscribe handler for event as-feature-event from {endpoint}`.
- `f4f` non conta questo avviso come errore.
- [x] **Step 5: Commit.** `test: prova end-to-end f4f della presenza e del non disturbare`
- [x] Step 6: Ondata finale della review: M1-M5, M7, T10-M1, note della spec, nit astdb; test verdi
- [x] Step 7: Commit. fix: ondata finale del pezzo 6 (spie, upsert, note)

### Task 12: Suite completa, prove complete, documenti, merge

**Files:**
- Modify: `README.md`, `packaging/README.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`, `docs/roadmap.md`
- Modify: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`, solo se la prova o l'esecuzione hanno cambiato il perimetro di un pezzo successivo

- [x] **Step 1: Prova completa.** Debian-12 e alpine-3.22 senza `E2E_SECTIONS`. Atteso: tutte le sezioni OK, in particolare le 16x, la f4c, la f4d, la f4e e la f4f.
- [x] **Step 2: Suite completa.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh --all`. Atteso: tutto verde.
- [x] **Step 3: Documenti.**
  - README: presenza e non disturbare (modello a una sola fonte, codici, tasto e spia, uscita di «nessuna risposta», ring group, code, follow-me, filtro, postazioni, paging e click-to-call; tabella dei produttori con chi resta fuori o è allineato solo col tasto; stato manuale; permesso `Presence`; eventi).
  - packaging/README: sezione `f4f`, prova `spike-presence-dnd`.
  - JOURNAL: decisioni, comportamenti di Asterisk trovati, esiti, backlog della Fase 11 (sincronizzazione nativa, presenza sui BLF degli interni, messaggio e scadenza dello stato, eccezioni al DND).
  - STATE, con la prossima azione: pezzo 7 (migrazione della configurazione del tenant).
  - roadmap: Fase 4, pezzo 6 chiuso.
- [x] **Step 4: Commit e merge.** Commit `docs: presenza e non disturbare nei documenti del pezzo 6`; merge locale in `develop`; worktree e branch rimossi.

## Ruling del piano

1. Ruling: prova su Asterisk e verifica documentale dei produttori come Task 1 — hint su `Custom:`, `as-feature-event` e i parametri dei produttori decidono il resto, e non ci sono telefoni veri nelle prove — costo: un task senza codice di prodotto prima degli altri.
2. Ruling: cinque task paralleli dopo il Task 1 (dialplan, RBAC, dominio e ARI, provisioning, storico) — toccano crate o moduli diversi — costo: conflitti solo in `tests/it/main.rs`.
3. Ruling: il servizio (Task 7) prima degli eventi (Task 8), con l'aggancio `announce` vuoto — il servizio si prova senza il bus, e il Task 8 cambia solo il pezzo 3 — costo: una funzione vuota per un task.
4. Ruling: v1 e pannello/TUI in parallelo dopo il servizio — usano lo stesso servizio con ambiti e origini diversi — costo nullo.
5. Ruling: le risposte del builder check (variante di `phone_steps` con il controllo, operatore di coda in DND come occupato, visibilità di `dnd` in `extension.state`, `PATCH` sempre scritto in Asterisk con `prev`) sono nella spec con note datate e qui nei test dei Task 2, 4 e 7 — costo nullo.
6. Ruling: il Task 11 prova anche le sezioni vicine (chiamate, postazioni, BLF, code, eventi, comandi) prima del giro completo — un difetto si vede in un'ora — costo: due giri in più per sistema.
