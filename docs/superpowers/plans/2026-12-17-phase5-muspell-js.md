# `muspell`, isolamento e JavaScript (Fase 5, pezzo 4a) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** passo **Script** in JavaScript per attuatori e instradamenti dinamici, eseguito da `muspell` (un processo per passo, Landlock senza regole, seccomp a lista ammessa con `KILL_PROCESS`, `rlimit`, `no_new_privs`), con rete e credenziali **mediate dal server**; entità Script del tenant con permessi di rete e di credenziale; ADR-0008; modulo RBAC `Scripts` (seed 18, 28 moduli, 24 concedibili); controllo 19 «Isolamento degli script»; 7 rotte v1; pannello e TUI; `muspell` statico nel tarball; prova end-to-end f5d casi 1-22. **Solo 4a**: `ExecGrant` (4b) ha un piano suo; qui `exec` esiste nel modello ed è sempre 422.

**Architecture:**
- **`yggdrasil-sandbox`**: protocollo (cornici da 4 byte + JSON, messaggi del §9.3, versione 1) senza dipendenze pesanti; profilo seccomp `run` come dati puri; feature **`apply`** (Landlock, seccomp con `seccompiler`, `rlimit`, `prctl`) per `muspell`; feature **`client`** (tokio: avvio, cornici asincrone, uccisione del gruppo, sonda) per il server.
- **`muspell`**: binario sincrono a un thread, modi `probe` (con `--attempt` di sola sonda), `check`, `run`; rquickjs senza `std`/`os`/loader; libreria `log`, `http` (messaggio al server), `exec` (sempre `ExecError` `not_granted` in 4a).
- **`yggdrasil-wire`** (`Step::Script`, `scripts.rs`), **`yggdrasil-heimdall`** (`ScriptPort`, `CStep::Script`, codici `script`/`memory`/`sandbox`, limiti, `scripts.rs` con la collezione e `HEIMDALL_MIGRATIONS` 2), **`yggdrasil-telephony`** (exten `g…` e grafo per le destinazioni dello script, `Ref::Script`), **server** (`flows/script_port.rs` con mediazione HTTP e maschere, stato della sonda e limitatore, controllo 19, `services/scripts.rs`, `api_v1/scripts.rs`, `ui_scripts.rs`, `tui_channel/scripts.rs`, `FlowSecretReferences` con le credenziali degli script), **UI/TUI**, **packaging**.

**Tech Stack:** Rust (axum 0.8, tokio, utoipa 5, serde, mongodb, jiff); rquickjs (QuickJS-NG), `landlock`, `seccompiler`, `libc` (versioni fissate nel Task 1); Leptos con rust-ui; ratatui; musl statico; bash, python3, `strace`, `vmphone.py` per la f5d.

**Spec:** `docs/superpowers/specs/2026-12-17-phase5-muspell-js-design.md` (autorità; i § e i Ruling numerati senza `P` sono suoi; **solo la parte 4a**). La §31 registra le scelte di sicurezza confermate dall'utente il 2026-12-18 e **non si riaprono**: niente script senza Landlock e seccomp (nessuna opzione per forzarli); nessun permesso fa mai leggere a uno script il valore di una credenziale; il codice è visibile alla piattaforma nell'approvazione (4b); l'approvazione `ExecGrant` non dipende dall'impronta del file (4b). Precedenti: piano del pezzo 3 (`docs/superpowers/plans/2026-12-17-phase5-dynamic-routes.md`), ADR-0002 e ADR-0007 (`docs/progress/DECISIONS.md`), `crates/yggdrasil-heimdall/src/{engine,ports,compile,limits,error,mask}.rs`, `crates/yggdrasil-server/src/{flows,webhooks/net.rs,security/check.rs}`. Partenza: seed ACL 17, 27 moduli (23 concedibili), `HEIMDALL_MIGRATIONS` 1, controlli 1-18 (`CHECK_TEXTS: [_; 18]`).

## Global Constraints

- **Git**
  - Il branch parte da `develop` dopo il commit di spec e piano.
  - Worktree `.claude/worktrees/phase5-muspell-js`, branch `feat/phase5-muspell-js`. I task paralleli lavorano in due worktree, **A** (quello del branch) e **B** (`.claude/worktrees/phase5-muspell-js-b`, da `feat/phase5-muspell-js` dopo il task che li precede); B si unisce al branch appena verde e si ricrea per la coppia successiva.
  - **Ogni worktree ha il proprio `target/`**: mai un `CARGO_TARGET_DIR` condiviso fra checkout. Per le build del server `target/site` si copia davvero (`cp -a`) nel worktree. L'archivio di Asterisk (`asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`) si collega in `asterisk-build/dist/` di ogni worktree con `ln -f` dal checkout principale.
  - Commit in italiano, **senza alcuna attribuzione AI**: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - **Nessun push.** Mai `git stash`. A fine branch, merge locale in `develop`. Non toccare i file non tracciati del checkout principale: `uas.out`, `uas.pid`, `.superpowers/`, `.claude/`.
- **Lingua:** testi, commenti, commit e documenti in italiano con gli accenti corretti. Identificatori Rust, percorsi, campi e codici della v1 in inglese (`script_id`, `not_granted`, `sandbox_unavailable`, …).
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali, configurazione, script e file non Rust.
- **Qualità:**
  - Nessun `unwrap`, `expect`, `panic!` o `todo!` nuovo nei `src/` di produzione (`muspell` compreso: ogni errore diventa un messaggio `error` o un'uscita con codice).
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e con `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, puliti, in due chiamate separate. **Mai `cargo fmt --all` senza `--check`**: si formattano solo i file toccati (`rustfmt --edition 2024 <file>`). I task che toccano script chiudono con `bash -n` (e `python3 -m py_compile` per i `.py`); `shellcheck` non è installato: annotarlo nel log del task.
  - Nessun messaggio della v1, del pannello o della TUI riporta il testo di serde, MongoDB, `reqwest`, QuickJS o del kernel: testo nostro, dettaglio nel log a livello `debug`.
  - **Segreti mai** in `Debug`, log, audit, errori, risposte v1/pannello/TUI o registro delle esecuzioni: il valore di una credenziale esiste solo in `Zeroizing`/`PreparedRequest` dentro il server e ogni testo che torna dallo script o dalla rete passa per `mask_secret` con **tutte** le credenziali risolte nella corsa (§15.2). `ScriptRun`, `Init` e gli altri messaggi del protocollo hanno `Debug` scritto a mano senza `code`, `vars`, corpi né intestazioni. Mai nel log codice, variabili, corpi, valori di intestazione, query di un URL (dell'URL solo `origin()`), numeri di telefono; stderr di `muspell` solo a `debug`, mascherato, al più 16 KiB.
  - **Fail closed** (Ruling 4, §31): nessun percorso di codice avvia `muspell run` se `SandboxStatus.available` è falso; nessuna chiave di configurazione, variabile d'ambiente o feature salta l'isolamento, nemmeno nei test.
- **Test**
  - **Solo** con `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p <crate> <filtro>`, in primo piano: il comando intero va scritto ogni volta (nextest sotto). Un solo binario `tests/it` per crate: i moduli nuovi stanno in `crates/<crate>/tests/it/` e in `muspell/tests/it/`, registrati dal Task 2 nei rispettivi `main.rs`. `--all` una volta sola, nel Task 13.
  - **Mai test in background, mai due giri di test insieme** fra agenti o fra worktree: il pool MongoDB è condiviso. Al più due compilazioni insieme. Nei task paralleli chi finisce di compilare aspetta il lock: `flock` lo garantisce, non aggirarlo.
  - I test di `muspell` e di `ServerScripts` usano il binario vero (`CARGO_BIN_EXE_muspell`; nel server `YGGDRASIL_TEST_MUSPELL`, impostato da `packaging/dev/test.sh`): **falliscono, non si saltano**, su un kernel senza Landlock.
  - Server HTTP di prova solo sul loopback con la politica dei test di `webhooks::net`.
  - Se sccache dà «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*`, `yggdrasil-demo*`, `nervous_ritchie` né il pool `yggdrasil-test-mongo-*`. Mai `pkill -f` né attese con `pgrep -f`: fermare e aspettare per PID. **I fixer non toccano mai container né binari della demo.**
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **Prove end-to-end:**
  - Tarball: `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/ui/build-site.sh`, poi `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh` (entrambi vogliono la chiave).
  - `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub YGGDRASIL_AGE_DIR=$HOME/.config/yggdrasil-dev/age-static [E2E_SECTIONS=…] packaging/install-test.sh debian-12`, poi lo stesso con `alpine-3.22`. **In sequenza, mai in parallelo.**
  - La **16s** si prova solo se `uname -r` è uguale al nome di una cartella di `/usr/lib/modules`; altrimenti la si esclude da `E2E_SECTIONS` e si scrive nel log del task e nel JOURNAL «16s non provata: kernel `<uname -r>`, moduli `<elenco>`». 16i, 16l e f4f instabili sotto carico: rilanciate da sole prima di dichiararle rosse.
- **UI:** solo componenti e blocchi rust-ui (`Card`, `Table`/`ListGrid`, `Badge`, `Button`, `Tabs`, `Sheet`, `AlertDialog`, `DropdownMenu`, `Collapsible`, `Popover`, `Switch`, `Checkbox`, `Field`, `Input`, `Textarea`, `Select`, `Alert`, `Empty`, `sonner`, `PageHeader`), nessun controllo nativo né shell a mano; ammesso solo markup di sola lettura (`ul`, `p`, `pre`). Cambiano solo i file elencati nei Task 2, 7, 10 e 11; ogni altro diff in `crates/yggdrasil-ui`, `crates/yggdrasil-tui`, `src/ui_*.rs` o `src/tui_channel/` è un errore.
- **Invarianti:**
  - Ordine dell'isolamento in `muspell` (§10.2): `prctl` e chiusura dei descrittori → lettura di `init` → `setrlimit` → Landlock `restrict_self` → runtime QuickJS → filtro seccomp → `ready` → **solo dopo** compilazione o esecuzione di `code`. Il server non scrive nulla dopo `init` finché non ha controllato `ready` (`landlock_abi ≥ 1`, `seccomp: true`, `no_new_privs: true`).
  - Il processo dello script non apre mai un socket né un file: rete e credenziali passano dal server.
  - Ogni via d'uscita del server (tempo del passo, tempo complessivo, riaggancio, errore di protocollo, panico del task, caduta del futuro) uccide **il gruppo** (`kill(-pgid, SIGKILL)`); `muspell` ha `PR_SET_PDEATHSIG`.
  - Nessuna rotta v1, server function o operazione TUI esegue uno script: la sola via è il passo; `check` compila senza eseguire.
- **Compatibilità:** cambiano di proposito `yggdrasil-wire` (`flow`, `scripts` nuovo), `yggdrasil-heimdall` (`ports`, `compile`, `engine`, `error`, `limits`, `runs`, `scripts` nuovo; la firma di `run` riceve `&dyn ScriptPort`), `yggdrasil-sandbox`, `muspell` (non dipende più da `yggdrasil-shared`), `yggdrasil-telephony` (`references`, `config_gen_apps`), `yggdrasil-acl` (`Module::ALL` +1, seed 18), `backup/catalog.rs`, `services/{mod,audit,error}.rs`, `api_v1/{mod,error}.rs`, `flows/`, `security/check.rs`, `config.rs`, `tenant.rs` e `main.rs` (`FlowSecretReferences`), `CHECK_TEXTS` (18 → 19). Aggiornare solo i test esistenti che contano moduli, controlli, versioni, migrazioni, collezioni del backup, operazioni della TUI o varianti di `Step`.
- **e2e esistente da aggiornare (Task 12):** in `packaging/test/in-container-test.sh` le tre righe del seed ACL (`grep -qE '^migrazioni yggdrasil-acl (.*,)?8,9,10,11,12,13,14,15,16,17$'`, oggi alle righe ~11531, ~12434, ~13316) diventano `…,16,17,18$` con il testo del `check` («… e la 18 di Scripts»); i conteggi dei moduli **27 → 28** nella f4a (~14209, `(27, [...])` e testo), nella f4e (~17218, `27)` e testo) e nella f4f (~18095, testo e valore); la f4b conta **24** concedibili (`= "(23, set())"` alla ~14757 → `"(24, set())"`, testo «… Vault, Actuators, DynamicRoutes e Scripts della Fase 5»); l'elenco delle esclusioni di `f4a_routes` (OpenAPI, ~14157) riceve `"/api/v1/scripts"`.
- **Valori**

  | Voce | Valore |
  |---|---|
  | protocollo | cornice `u32` big-endian + JSON UTF-8, massimo **1 MiB** (`MAX_FRAME = 1 << 20`), `PROTOCOL_VERSION = 1`; messaggi del §9.3 con `deny_unknown_fields`, campo `t` |
  | modi | `muspell probe [--attempt <open:PERCORSO\|socket\|fork\|exec\|kill\|proc>]`, `muspell check`, `muspell run`; `exec` (4b) → uscita 2 «modo non disponibile» |
  | ambiente del figlio | `env_clear`, solo `LANG=C.UTF-8`; cartella `/`; `process_group(0)`; `kill_on_drop(true)`; stdin/stdout/stderr in pipe |
  | `rlimit` `run` | `AS` 256 MiB; `CPU` `timeout_s`+1 s morbido, +2 s rigido; `NOFILE` 8; `FSIZE` 0; `CORE` 0; `MEMLOCK` 0; niente `NPROC` |
  | QuickJS | memoria 64 MiB, pila 512 KiB, soglia GC 8 MiB, interruzione a `deadline_ms − 100 ms`; valutazione come script (non modulo) |
  | limiti (`heimdall::limits`) | `MAX_SCRIPTS_PER_TENANT = 200`; `MAX_SCRIPT_CODE_BYTES = 65536`; rete/credenziali/`exec` per script 10/10/4; host per credenziale 10; `timeout_s` 1-30 (5); verifica 2 s; richieste HTTP per corsa 10; corpo richiesta/risposta 16 KiB/256 KiB; log 50 × 500 caratteri; `outputs`/`destinations` 16/10; valore restituito 4 KiB; processi 32 piattaforma, 8 per tenant; uscita al più 200 ms dopo il messaggio finale |
  | codici nuovi | `StepErrorCode::{Script, Memory, Sandbox}` → `"script"`, `"memory"`, `"sandbox"`; `HttpError.code`: `not_granted`, `invalid_request`, `limit`, `timeout`, `network`, `blocked`, `insecure`, `tls`, `too_large`, `secret_unavailable` |
  | collezione | `scripts` (heimdall, `TENANT_INCLUDED`); `HEIMDALL_MIGRATIONS` 2 «script: indice unico di scripts» (`name_1`), `down` lo toglie |
  | modulo | `Scripts`, «Script», «Codice JavaScript eseguito in isolamento dai passi Script di attuatori e instradamenti dinamici, con permessi di rete, credenziali e programmi»; ultimo in `Module::ALL`; seed 18 `grant_scripts_to_builtin_roles` (`Scrittura` a `tenant-admin`); concedibile (28 moduli, 24 concedibili) |
  | audit | `script.create` (soggetto `<nome>`), `script.update` (campi cambiati; `code` come «codice, revisione N»), `script.delete` |
  | operazioni v1 | `api_v1.scripts.list` / `.create` / `.read` / `.update` / `.delete` / `.check` / `.sandbox`; tag `scripts` |
  | riferimenti | `Ref::Script(id)` testo `script <nome>`; uso da un passo: `actuator <numero> <nome>`, `dynamic_route <nome>` in `users`; vault: `Reference { kind: "script", id, name }`, etichetta «Script {nome}» |
  | controllo 19 | «Isolamento degli script»: §26 della spec (senza le voci 4b) |
  | pannello | gruppo «Automazioni», voce «Script» dopo «Instradamenti dinamici», `/:tenant/admin/scripts` e `/:tenant/admin/scripts/:id` (`new` compreso), `Scripts: Elenco` |
  | TUI | `scripts_list`, `script_get`, `script_create`, `script_update`, `script_delete`, `script_check`, `script_sandbox` |
  | configurazione | `config.toml` `[scripts] muspell = "<percorso>"` facoltativo; senza, `muspell` accanto a `/proc/self/exe` risolto |
  | e2e | sezione `f5d` dopo la `f5c` e prima della 17, `[f5d]=16c`; prefisso `f5d`; proposti (da verificare liberi, Task 12 Step 1): interni 696 (A) e 697 (B), DID 0612000800, chiamanti 0699887801 (moroso) e 0699887802 (buono), porte del ricevitore 18112 (concessa) e 18113 (non concessa), nomi `f5d*`, segreto `f5d-crm` |

## Ruling del piano

**Punti della spec accettati dal controllore:** Ruling 1-16 della §30 come scritti, salvo ciò che il Task 1 smentisce (P1). La §31 è vincolante.

Scelte che la spec lascia aperte, nel formato della spec (§30). Numerate `P`.

- P1. Ruling (prove del Task 1 fallite): il Task 1 annota ogni esito in `docs/progress/tasks/2026-12-17-prova-muspell.md` **prima** che parta il Task 2. Esiti e conseguenze già decisi: (a) rquickjs non compila per musl con le binding pregenerate → feature `bindgen` più `libclang-dev` nel container della release (§11, §25), nessun cambio di spec; se nemmeno così compila, **stop** (BLOCKED) con l'errore: il controllore scrive un Ruling nella §30 della spec (versione diversa di rquickjs o un altro motore) prima del Task 2. (b) Landlock non attivo nel kernel dell'host di sviluppo o dei container → **stop**: i test di `muspell` non si possono saltare. (c) Landlock compilato ma non fra gli LSM predefiniti di un kernel **di serie** (debian-12 6.1, alpine-3.22 6.12) → nessun cambio (fail closed confermato dall'utente, §31.1): il testo del rimedio del controllo 19 e la documentazione d'installazione dicono come attivarlo (`lsm=…,landlock`). (d) `strace` mostra chiamate fuori dalla lista del §10.3 → si aggiungono al profilo con il motivo nel commento e in `run_profile_is_the_documented_one`, purché nessuna apra file, socket o processi né porti `PROT_EXEC`; se ne serve una di queste, **stop** con il controllore. (e) Avvio di `muspell run` oltre 20 ms → si annota; oltre 100 ms il controllore decide (il pool resta fuori dal pezzo, §3). (f) Il binario oltre i 3 MB attesi → solo annotazione — un'ipotesi smentita non entra di nascosto nei task successivi — costo: un'attesa del controllore nei casi di stop.
- P2. Ruling: il prototipo del Task 1 **resta** come base di `muspell` (dipendenze fissate in `muspell/Cargo.toml`, modo `probe` minimo); il Task 5 lo completa — nessun lavoro buttato, versioni fissate una volta — costo: nessuno.
- P3. Ruling (protocollo): `yggdrasil_sandbox::proto::{ServerMsg, ChildMsg}` (enum con `#[serde(tag = "t", rename_all = "snake_case")]`), `Init { v, mode: Mode, language: Language, code, vars: BTreeMap<String, String>, deadline_ms: u64, limits: ChildLimits, outputs, destinations, http_grants: Vec<String>, exec_grants: Vec<String> }`, `ChildLimits { heap_mb, stack_kb, max_http, max_exec, max_log_lines }`; `frame::{encode(&impl Serialize) -> Result<Vec<u8>, FrameError>, read_sync(&mut impl Read) -> Result<Vec<u8>, FrameError>}`; `FrameError { TooLarge, Truncated, Json }` — §9 — costo: nessuno.
- P4. Ruling (profilo come dati): `yggdrasil_sandbox::profile::{RUN_SYSCALLS: &[SyscallRule], SyscallRule { name: &'static str, nr: i64, cond: ArgCond }, ArgCond { Any, FdAtMost(2), NoProtExec, OwnPid, EmptyPathFd0To2, IoctlTcgets }}`; `apply::seccomp_run(own_pid: i32) -> Result<(), ApplyError>` lo traduce in `seccompiler` con azione predefinita `KillProcess` e controllo di architettura — un elenco leggibile e provato in unità, separato dal codice che lo carica — costo: nessuno.
- P5. Ruling (porta del motore): `ScriptRun { script_id: String, vars: BTreeMap<String, String>, outputs: Vec<String>, destinations: Vec<String> }`; `ScriptOutcome { vars: BTreeMap<String, String>, destination: Option<String>, record: ScriptRecord }`; `ScriptFailure { code: StepErrorCode, record: ScriptRecord }` (il registro serve anche per gli errori); `ScriptRecord` è il tipo del §19 in `heimdall::runs` (`#[serde(default)]` in `StepRecord`); `run(…, scripts: &dyn ScriptPort)`. Fino al Task 7 il server passa `UnavailableScripts` (sempre `sandbox`) — fail closed anche a metà branch — costo: nessuno.
- P6. Ruling (stato e limitatore nel server): `scripts::sandbox::{SandboxStatus { available, abi: Option<u8>, reason: Option<String>, checked_at }, SandboxState}` con `status() -> SandboxStatus`, `probe_now()`, ciclo ogni 6 ore e dopo un aggiornamento; `ScriptLimiter::acquire(&self, tenant: &str, until: Instant) -> Option<ScriptPermit>` (semafori tokio, 32 di piattaforma e 8 per tenant, attesa fino a `until`) — Ruling 8 — costo: nessuno.
- P7. Ruling (sonda): in `probe` i percorsi da aprire arrivano in `init.code` uno per riga (il server mette `<data_dir>/vault/master.key` e `/etc/passwd`); `ready` porta in più `probe: [{ path, errno }]`; `--attempt` è accettato **solo** in `probe` e solo come secondo argomento — §10.5, §28.2 — costo: un campo facoltativo in `ready`.
- P8. Ruling (`Vault: Scrittura`): il servizio riceve `may_use_secrets: bool` come gli attuatori; serve se cambia `credentials` (confronto per valore della lista intera) o se il `PATCH` di `network` toglie un host citato da una credenziale; il solo `code` non lo chiede — §13.3 — costo: nessuno.
- P9. Ruling (TUI): `form.rs` riceve `FieldKind::Multiline { rows: u16 }` (testo con a capo, scorrimento verticale, `Ctrl+S` per salvare, `Esc` per uscire) sopra i componenti di ratatui esistenti — §24 — costo: un campo in più da mantenere.
- P10. Ruling (ricevitore della f5d): `whreceiver.py` serve `/f5d/crm/<numero>` (JSON con `fatture` e `premium`, moroso se il numero è nel file dei morosi già introdotto dalla f5c), `/f5d/echo` (rimanda `Authorization` nel corpo e nell'intestazione `X-Echo`), `/f5d/slow` (10 s), `/f5d/big` (300 KiB); la f5d avvia due ricevitori sulle porte 18112 e 18113 — §28.2 — costo: nessuno.

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (prova del kernel e di musl) da solo, per primo; **Task 2** (ADR e contratti) da solo, dopo che il Task 1 ha scritto gli esiti e il controllore ha chiuso gli eventuali stop di P1.
- **Task 3** (`yggdrasil-sandbox`, worktree **B**) e **Task 4** (heimdall: motore e collezione, worktree **A**) **in parallelo** dopo il Task 2: crate disgiunti; il Task 4 tocca in più solo `crates/yggdrasil-server/src/flows/session.rs` per la firma di `run` (P5).
- **Task 5** (`muspell`, B, dopo il 3) e **Task 6** (telephony, A, dopo il 4) **in parallelo**.
- **Task 7** (server: `ServerScripts`, sonda, limitatore, controllo 19; A) e **Task 8** (distribuzione; B) **in parallelo** dopo 5 e 6: il Task 8 tocca solo `packaging/` (escluso `in-container-test.sh`).
- **Task 9** (servizio e v1) dopo il 7; **Task 10** (pannello) dopo il 9; **Task 11** (TUI) dopo il 10; **Task 12** (f5d) dopo l'11 e l'8; **Task 13** (suite completa, documenti, merge) da solo, ultimo.

## Review Focus

1. **Segreto che torna allo script per un'altra via** (eco in un'intestazione della risposta, in `Location`, nel messaggio d'errore di `reqwest`, credenziale risolta per una richiesta precedente della stessa corsa): atteso `***` ovunque, nessun marcatore in `http_reply`, `result`, registro, log. Test `echo_masked_in_body_and_headers`, `earlier_credential_masked_in_later_reply`, `error_text_never_carries_secret` (Task 7).
2. **URL scritto in modo diverso dal permesso** (`HTTPS://CRM.example.com.:443/`, `user@host`, porta implicita, IDN, IP in forma decimale o IPv6 tra parentesi): atteso confronto dopo la normalizzazione, esatto su schema, host e porta; credenziali nell'URL → `invalid_request`. Test `grant_match_after_normalisation` (Task 7).
3. **`muspell` che non manda `ready` o lo manda incompleto** (binario vecchio o sostituito, ABI 0, `seccomp: false`, `result` prima di `ready`, cornice oltre 1 MiB, tipo sconosciuto): atteso uccisione del gruppo, codice `sandbox` (o `script` per la cornice), nessun `http_reply` scritto. Test `ready_required_before_anything`, `oversized_frame_kills` (Task 7) con un finto `muspell` scritto in shell.
4. **Processo orfano** dopo tempo del passo, riaggancio, tempo complessivo o panico del task del server: atteso nessun pid del gruppo vivo dopo 1 s. Test `group_killed_on_every_exit` (Task 7).
5. **Fuga dal processo isolato con una chiamata non pensata** (`openat` via `/proc/self/fd`, `mprotect(PROT_EXEC)`, `tgkill` verso il server, `ioctl` diverso da `TCGETS`, `write` sul descrittore 3): atteso SIGSYS o `EACCES`. Test `escape_attempts_fail` (Task 5) e `run_profile_is_the_documented_one` (Task 3).

---

### Task 1: Prova del kernel e di musl (da solo, per primo)

**Files:**
- Create: `docs/progress/tasks/2026-12-17-prova-muspell.md` (esiti)
- Modify: `muspell/Cargo.toml` (dipendenze fissate: `rquickjs` con `default-features = false`, `landlock`, `seccompiler`, `libc`, `serde_json`; via `yggdrasil-shared`), `muspell/src/main.rs` (prototipo: modo `probe` che applica `rlimit`, Landlock senza regole, seccomp con un filtro provvisorio, valuta un JavaScript fisso con `log`/`http` finti su stdout), `Cargo.lock`, `packaging/container-build-release.sh` (solo `-p muspell` e `CC_x86_64_unknown_linux_musl=musl-gcc`, più `libclang-dev` se serve la feature `bindgen`)

**Interfaces:**
- Produces: versioni fissate in `muspell/Cargo.toml`; elenco delle chiamate di sistema osservate (per il Task 3); esiti di P1 nel file di prova.

- [x] **Step 1: Versioni.** `cargo info rquickjs`, `cargo info landlock`, `cargo info seccompiler`: scegliere le ultime stabili (rquickjs attesa ≥ 0.9), controllare che `rquickjs` senza feature non porti `loader`, `futures`, `dyn-load` né `quickjs-libc`. Annotare.
- [x] **Step 2: Build musl.** Prototipo compilato con `cargo build --release --target x86_64-unknown-linux-musl -p muspell` sull'host e con `packaging/container-build-release.sh` (debian 12, `musl-tools`); `file` dice «statically linked»; dimensione del binario e aumento del tarball annotati. Se le binding pregenerate mancano: P1 (a).
- [x] **Step 3: Kernel di sviluppo.** `muspell probe` sull'host: ABI di Landlock (`landlock::ABI` più alta accettata), `/sys/kernel/security/lsm`, `open` di un file → `EACCES`, `socket` → morte per SIGSYS (`$?` 159). Se Landlock manca: P1 (b).
- [x] **Step 4: Container di prova.** Copiare il binario in un container debian-12 e in uno alpine-3.22 avviati come in `packaging/install-test.sh` (`--privileged`, kernel dell'host) e ripetere lo Step 3 come utente non root (`runuser`/`su` verso un utente creato al volo). Atteso: stesso esito su entrambi.
- [x] **Step 5: Kernel di serie.** Nel container debian-12 `apt-get download linux-image-amd64` (e il pacchetto della versione puntata), nel container alpine-3.22 `apk fetch linux-lts`: estrarre `config-*` e annotare `CONFIG_SECURITY_LANDLOCK`, `CONFIG_LSM`, `CONFIG_SECCOMP_FILTER` e la versione. Landlock non in `CONFIG_LSM` → P1 (c), con la riga di comando del kernel da proporre.
- [x] **Step 6: Lista del filtro.** Prototipo senza filtro (variante locale, non committata: il commit tiene il filtro `KILL_PROCESS`) sotto `strace -f -c` e `strace -f -o`, con Landlock applicato: uno script che usa ogni funzione della §12 (log, `http` finto, `JSON`, `Date`, `Math.random`, `Promise`, eccezione, ciclo fino all'interruzione, memoria fino al limite). Annotare chiamate e argomenti; confronto con il §10.3; differenze secondo P1 (d).
- [x] **Step 7: Tempo d'avvio.** 100 esecuzioni di `muspell probe` (senza `strace`): mediana e 95° percentile annotati; P1 (e).
- [x] **Step 8: Esiti** scritti nel file di prova con una riga «ipotesi confermate / smentite» per ciascuna delle §11, §10.3, §25, §31.1; se uno stop di P1 scatta, fermarsi qui e riferire.
- [x] **Step 9: fmt e clippy puliti**
- [x] **Step 10: Commit.** `chore(muspell): prova di rquickjs su musl, Landlock e seccomp`

### Task 2: ADR-0008 e contratti (da solo, dopo il Task 1)

**Files:**
- Create: `crates/yggdrasil-wire/src/scripts.rs`; `crates/yggdrasil-heimdall/src/scripts.rs` (solo tipi e costanti); `crates/yggdrasil-server/src/{services/scripts.rs,api_v1/scripts.rs,ui_scripts.rs,flows/script_port.rs,scripts/mod.rs}` (solo tipi, `ROUTES = &[]`, `Doc` vuoto, commenti del modulo); moduli di test vuoti registrati: `crates/yggdrasil-server/tests/it/{scripts_service,api_v1_scripts,ui_scripts,scripts_backup,script_port,scripts_logs}.rs`, `crates/yggdrasil-telephony/tests/it/scripts.rs`, `crates/yggdrasil-heimdall/tests/it/scripts.rs` (o nei test unitari se il crate non ha `tests/it`), `muspell/tests/it/{main.rs,escape.rs,js.rs}`
- Modify: `docs/progress/DECISIONS.md` (ADR-0008 col testo del §8, data 2026-12-17, più la nota «Conferme dell'utente 2026-12-18» della §31 e gli esiti del Task 1); `crates/yggdrasil-wire/src/{flow.rs,lib.rs}`; `crates/yggdrasil-heimdall/src/{error.rs,limits.rs,ports.rs,runs.rs,lib.rs}`; `crates/yggdrasil-acl/src/{module,grants,seed}.rs`; `crates/yggdrasil-server/src/{lib.rs,backup/catalog.rs,services/mod.rs,services/audit.rs,api_v1/mod.rs,config.rs}`; i `match` su `Step` in UI/TUI (`crates/yggdrasil-ui/src/pages/flow_steps.rs`, `crates/yggdrasil-tui/src/ui/flow_steps.rs`) solo con un ramo «Script» in sola lettura (l'editor vero nei Task 10 e 11)

**Interfaces:**
- Produces (wire): `Step::Script(ScriptStep { script_id: String, timeout_s: u32 /* default 5 */, outputs: Vec<String>, destinations: Vec<ScriptDestination { key: String, destination: Destination }>, on_error: Option<Vec<Step>> })` anche in `StepIn`, `deny_unknown_fields`; `scripts::{Language::Javascript, NetworkGrant { host, scheme: Scheme, port: Option<u16> }, Scheme { Https, Http }, CredentialGrant { name, secret_id, mode: CredentialMode, hosts: Vec<String> }, CredentialMode { Bearer, Basic, Header { header_name }, Query { param } }, ExecGrant { name, path, args: Vec<ArgRule>, read_paths, reason }, ArgRule { Literal(String), Pattern(String) }, GrantStatus { Pending, Approved, Refused, Revoked }, ScriptSummary, ScriptDetail { …, code, code_sha256, revision, network, credentials, exec, used_by: Vec<String>, problems: Vec<String> }, ScriptInput, ScriptPatchInput, SandboxView { available, landlock_abi, reason, checked_at, limits }}`; `mode: "read"`, `pbx_api`, `fs` non deserializzano (messaggi dedicati nel Task 9).
- Produces (heimdall): `StepErrorCode::{Script, Memory, Sandbox}`; costanti dei Valori in `limits.rs`; `ports::{ScriptPort, ScriptRun, ScriptOutcome, ScriptFailure}` (P5) con `Debug` a mano senza `vars`; `runs::ScriptRecord { id, name, revision, sha, http: Vec<ScriptHttpRecord>, exec: Vec<ScriptExecRecord>, logs: Vec<ScriptLogRecord>, error: Option<ScriptErrorRecord> }`; `scripts::{SCRIPTS_COLLECTION = "scripts", Script { id, name, description, language, code, code_sha256, revision, network, credentials, exec, created_at, updated_at, updated_by }}`; `HEIMDALL_MIGRATIONS` 2.
- Produces (acl): `Module::Scripts` ultimo, concedibile; seed 18 con `down`.
- Produces (server): `scripts` in `TENANT_INCLUDED`; costanti d'audit `SCRIPT_CREATE`/`_UPDATE`/`_DELETE`; `Config.scripts: ScriptsConfig { muspell: Option<PathBuf> }`.

- [x] **Step 1: Ricognizione** con `codebase-memory-mcp`: `run` di `engine.rs` e i suoi chiamanti; `StepIn` e i `match` su `Step` (wire, heimdall, telephony, server, UI, TUI); `HEIMDALL_MIGRATIONS` e chi le applica; `mask_secret`; `TenantResolver`, `check_addresses`, `send_step` in `webhooks/net.rs`; `ServerHttp`, `VaultSecrets`; `FlowSecretReferences`; `CheckInput` e `CHECK_TEXTS`; `form.rs` della TUI. Esito in `docs/progress/tasks/2026-12-17-ricognizione-muspell.md` (scostamenti dalla §5 della spec compresi).
- [x] **Step 2: ADR-0008** in `docs/progress/DECISIONS.md`.
- [x] **Step 3: Test dei contratti.** wire: `script_step_roundtrip`, `script_step_rejects_unknown_fields`, `credential_mode_read_rejected`, `grant_fields_pbx_api_and_fs_rejected`. heimdall: `codes_have_stable_names` esteso (`script`, `memory`, `sandbox`), `script_limits_are_the_documented_ones`, `script_run_debug_hides_vars`, `step_record_script_defaults_none`. acl: `scripts_module_listed_and_grantable` (28 moduli, 24 concedibili), seed 18 accanto al 17. server: `scripts_backed_up` in `scripts_backup.rs`, conteggi di `Module::ALL`, migrazioni e collezioni aggiornati, `config_scripts_section_optional`.
- [x] **Step 4: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-wire script` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-acl scripts`. Atteso: FAIL.
- [x] **Step 5: Implementare** i Produces.
- [x] **Step 6: Eseguire e vedere passare.** Gli stessi comandi, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-heimdall codes limits script`, `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-acl seed` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server wire_invariance backup_ scripts_backup:: tenant_migrations config`. Atteso: PASS.
- [x] **Step 7: fmt e clippy puliti**
- [x] **Step 8: Commit.** `feat: ADR-0008 e contratti degli script`

### Task 3: `yggdrasil-sandbox` (worktree B, dopo il Task 2, parallelo al Task 4)

**Files:**
- Modify: `crates/yggdrasil-sandbox/{Cargo.toml,src/lib.rs}`
- Create: `crates/yggdrasil-sandbox/src/{proto.rs,frame.rs,profile.rs,apply.rs,client.rs}`
- Test: unitari nei file

**Interfaces:**
- Consumes: esiti del Task 1 (elenco delle chiamate), `heimdall::limits` (solo valori copiati: il crate non dipende da heimdall).
- Produces: P3 e P4; `apply::{prepare_process() -> Result<(), ApplyError> /* pdeathsig, dumpable 0, no_new_privs, close_range */, set_run_rlimits(timeout_s: u32), landlock_deny_all() -> Result<u8 /* abi */, ApplyError>, seccomp_run(own_pid: i32)}` (feature `apply`); `client::{ScriptChild::spawn(muspell: &Path, mode: Mode) -> io::Result<ScriptChild>, ScriptChild::send(&ServerMsg), ScriptChild::recv() -> Result<ChildMsg, ClientError>, ScriptChild::kill_group(), ScriptChild::wait_exit(Duration) -> ExitInfo { code, signal }, read_stderr_capped(16 * 1024)}` con `Drop` che uccide il gruppo (feature `client`).

- [x] **Step 1: Test.** `frame_roundtrip`, `frame_rejects_over_1_mib`, `frame_truncated`, `frame_invalid_json`; `every_message_roundtrips_and_denies_unknown_fields` (tutti i tipi del §9.3); `init_debug_hides_code_and_vars`; `run_profile_is_the_documented_one` (elenco esatto con le condizioni, ognuna motivata); `run_profile_never_allows_open_socket_or_process` (nessun `open*`, `socket*`, `connect`, `fork`, `vfork`, `clone*`, `execve*`, `ptrace`, `kill`, `process_vm_*`); client: `drop_kills_whole_group` (figlio `sh -c 'sleep 30 & sleep 30'`, nessun pid del gruppo dopo il drop), `stderr_capped_at_16_kib`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-sandbox --all-features`. Atteso: FAIL.
- [x] **Step 3: Implementare** i Produces; `apply.rs` con `CompatLevel::HardRequirement` per `AccessFs::from_all(ABI::V1)` e `BestEffort` per le ABI successive, la rete (ABI ≥ 4) e gli ambiti (ABI ≥ 6); `mmap`/`mprotect` con maschera su `PROT_EXEC`; `tgkill` con il pid costante.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat(sandbox): protocollo, profilo run e client dei processi isolati`

### Task 4: Passo Script nel motore e collezione (heimdall, worktree A, dopo il Task 2, parallelo al Task 3)

**Files:**
- Modify: `crates/yggdrasil-heimdall/src/{compile.rs,engine.rs,scripts.rs,runs.rs,open_ends.rs,lib.rs}`, `crates/yggdrasil-server/src/flows/session.rs` (solo `UnavailableScripts` di P5)
- Test: unitari in `compile.rs`/`engine.rs`; `crates/yggdrasil-heimdall/tests/it/scripts.rs` (Mongo del pool)

**Interfaces:**
- Consumes: Task 2.
- Produces: `CStep::Script { script_id, timeout: Duration, outputs, destinations: Vec<(String, Destination)>, on_error }`; `outputs` contati come assegnati e nel tetto di 64 variabili; `CompiledFlow::destinations` comprende quelle degli script; `open_ends`: uno `script` non chiude mai una lista; nel motore: orologio del passo e complessivo, assegnazione delle `vars` con le regole del pezzo 2 §9.1, `destination` → `RunEnd::Goto` col percorso del passo, `on_error` con `error.code`; `scripts::{create_script, update_script, delete_script, find_script, find_script_by_name, list_scripts, count_scripts}` con `code_sha256` e `revision` calcolati qui; migrazione 2.

- [x] **Step 1: Test.** compile: `script_outputs_count_as_assigned`, `script_rejects_duplicate_outputs`, `script_17_outputs_rejected`, `script_11_destinations_rejected`, `script_duplicate_keys_rejected`, `script_timeout_0_and_31_rejected`, `script_destinations_collected`, `open_ends_script_last_is_open`. engine con `FakeScripts`: `script_success_sets_vars`, `script_destination_is_goto_with_path`, `script_on_error_gets_code` (per `script`, `memory`, `sandbox`, `timeout`), `script_error_without_on_error_fails`, `script_step_timeout_drops_future`, `script_total_timeout_drops_future`, `script_hangup_drops_future` (il finto registra la caduta), `script_record_written_on_failure`. collezione: `crud_revision_and_sha` (revisione +1 solo se cambia `code`; SHA-256 dei byte esatti), `name_unique_and_renamable`, `limit_200`, `migration_2_up_down`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-heimdall script`. Atteso: FAIL.
- [x] **Step 3: Implementare** i Produces e adeguare `session.rs`.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-heimdall` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server flows_`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat(heimdall): passo script, codici nuovi e collezione scripts`

### Task 5: `muspell` (worktree B, dopo il Task 3, parallelo al Task 6)

**Files:**
- Modify: `muspell/{Cargo.toml,src/main.rs}`, `packaging/dev/test.sh` (dopo i controlli degli argomenti: `cargo build -p muspell` ed `export YGGDRASIL_TEST_MUSPELL=<target>/debug/muspell`)
- Create: `muspell/src/{js.rs,lib_api.rs,probe.rs,io.rs}`
- Test: `muspell/tests/it/{escape.rs,js.rs}`

**Interfaces:**
- Consumes: Task 3 (`proto`, `frame`, `apply`).
- Produces: i tre modi dei Valori con l'ordine del §10.2; `main(vars)` con `vars` congelato; ritorno validato (§12.1: `undefined`/`null`, solo `vars` e `destination`, chiavi fra `outputs`, valori convertiti, 4 KiB, destinazione dichiarata); `log` (50 righe, 500 caratteri, nota oltre); `http.request` sincrona (`HttpError` con `code`; `json()` sulla risposta); `exec.run` → `ExecError` `not_granted`; errori `exception` (512 caratteri, riga, colonna), `memory`, `interrupted`, `invalid_result`, `syntax`; promesse risolte con `execute_pending_job`; sonda di P7.

- [x] **Step 1: Test** in `escape.rs` (binario vero, un processo per caso): `probe_succeeds_and_dies_by_sigsys`; `run_trivial_sends_ready_then_result`; `escape_attempts_fail` (`--attempt open:<file temporaneo leggibile>` → `EACCES`, `proc` → `EACCES`, `socket`/`fork`/`exec`/`kill` → SIGSYS, più `mprotect(PROT_EXEC)` e `ptrace` con due voci di sola prova di `--attempt`); `argv_other_than_mode_rejected`. In `js.rs`: `globals_absent` (`require`, `process`, `std`, `os`, `fetch`, `setTimeout`, `console` → `undefined`); `dynamic_import_rejected`; `static_import_is_syntax_error_in_check` (riga e colonna); `infinite_loop_interrupted` (entro `deadline + 200 ms`); `memory_limit` (array enorme e stringhe crescenti → `memory`); `deep_recursion_is_exception`; `invalid_results` (`main` mancante, chiave sconosciuta, variabile fuori da `outputs`, valore oltre 4 KiB, destinazione non dichiarata); `promise_from_main_resolved`; `vars_frozen`; `log_51_lines_keeps_50_and_a_note`; `http_roundtrip_through_frames` (il test fa da server: risponde a `http` con `http_reply`); `exec_run_not_granted`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p muspell`. Atteso: FAIL.
- [x] **Step 3: Implementare** i Produces.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando. Atteso: PASS, nessun test saltato.
- [x] **Step 5: fmt e clippy puliti**; `bash -n packaging/dev/test.sh`.
- [x] **Step 6: Commit.** `feat(muspell): JavaScript isolato con Landlock e seccomp`

### Task 6: Script in telephony (worktree A, dopo il Task 4, parallelo al Task 5)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/{references.rs,config_gen_apps.rs,actuator.rs,dynamic_route.rs,lib.rs}`
- Test: `crates/yggdrasil-telephony/tests/it/scripts.rs`, snapshot in `crates/yggdrasil-telephony/tests/it/snapshots/`

**Interfaces:**
- Consumes: Task 4 (`CStep::Script`, `CompiledFlow::destinations`), `heimdall::scripts::find_script`.
- Produces: exten `g…` per ogni destinazione distinta dei passi `script` (stesso `goto_exten`); `collect_uses` e `call_steps` vedono le destinazioni degli script come passi automatici (giri e catene del pezzo 3); `Ref::Script(ObjectId)` con `script_users(db, id) -> Result<Vec<String>, TelephonyError>` (attuatori e instradamenti che lo citano, anche dentro `if`/`on_error`); `check_actuator`/`check_dynamic_route` rifiutano un `script_id` inesistente con la riga del passo.

- [x] **Step 1: Test.** `script_destinations_get_goto_extens` (snapshot), `cycle_through_script_destination_rejected`, `chain_through_script_counts`, `script_users_lists_actuator_and_route` (con passo annidato in `on_error`), `missing_script_id_is_step_row`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony scripts::`. Atteso: FAIL.
- [x] **Step 3: Implementare** i Produces.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-telephony` (snapshot esistenti invariati). Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat(telephony): destinazioni degli script nel dialplan e nel grafo`

### Task 7: `ServerScripts`, sonda, limitatore e controllo 19 (worktree A, dopo i Task 5 e 6, parallelo al Task 8)

**Files:**
- Modify: `crates/yggdrasil-server/src/{flows/script_port.rs,flows/session.rs,flows/mod.rs,scripts/mod.rs,security/check.rs,security/runner.rs,main.rs,lib.rs}`, `crates/yggdrasil-server/src/webhooks/net.rs` (solo se serve esporre una funzione già esistente), `crates/yggdrasil-ui/src/security.rs` (`CHECK_TEXTS` a 19 voci) e `crates/yggdrasil-ui/tests/it/security_text.rs`, `crates/yggdrasil-tui/src/ui/security.rs` se conta i controlli
- Create: `crates/yggdrasil-server/src/scripts/{sandbox.rs,limiter.rs,mediate.rs}`
- Test: `crates/yggdrasil-server/tests/it/{script_port,scripts_logs}.rs`; test del controllo accanto a quelli esistenti

**Interfaces:**
- Consumes: Task 3 (`client`), Task 4 (`ScriptPort`, `find_script`), Task 5 (binario), `webhooks::net` (`TenantResolver`, `check_addresses`, `send_step`, reti aperte), `Vault::resolve`, `mask_secret`.
- Produces: `ServerScripts` (P5) che legge lo script al momento del passo, acquisisce il permesso (P6) dentro `timeout_s`, avvia `muspell run`, controlla `ready`, media `http` (§15.1 nell'ordine, codici del §15.3; credenziale risolta solo al punto 4, in `PreparedRequest`), maschera (§15.2) risposte, `log`, errori e `vars` con tutte le credenziali risolte, compone `ScriptRecord` (al più 10 `http`, 50 `logs`; URL senza query né frammento), traduce gli esiti (§14.4: SIGSYS → `sandbox` con `warn`), risponde `err` `not_granted` a `exec`; `SandboxState` (P6, P7) avviato in `main.rs` in background e ogni 6 ore; controllo 19 (§26 senza le voci 4b) con `CheckInput.scripts: ScriptsCheckInput { probe: Option<SandboxStatus>, muspell_present: bool, scripts_total: u64, scripts_used: u64 }`; `log` `info` di fine passo (tenant, script id e revisione, esito, durata, richieste).

- [x] **Step 1: Test** in `script_port.rs` (`muspell` vero da `YGGDRASIL_TEST_MUSPELL`, server HTTP di prova sul loopback): `host_not_granted`, `port_or_scheme_mismatch_not_granted`, `grant_match_after_normalisation` (maiuscole, punto finale, porta implicita, `user@host` → `invalid_request`, IPv6); `credential_only_to_its_hosts` (altrove `not_granted`, verso il suo l'intestazione arriva); `echo_masked_in_body_and_headers`; `earlier_credential_masked_in_later_reply`; `error_text_never_carries_secret`; `redirect_not_followed`; `response_over_256_kib_too_large`; `eleventh_request_limit`; `slow_response_times_out_step` (entro `timeout_s` + 0,5 s); `group_killed_on_every_exit` (tempo, caduta del futuro, panico del task: nessun pid del gruppo dopo 1 s); `limiter_ninth_waits` (8 corse dello stesso tenant, la nona parte quando una finisce); `unavailable_sandbox_never_spawns` (sonda finta falsa, nessun processo, `sandbox`); `ready_required_before_anything` e `oversized_frame_kills` (finto `muspell` in shell indicato al posto del vero); `sigsys_is_sandbox_with_warn`; `exec_message_answered_not_granted`. In `scripts_logs.rs`: `run_never_logs_secret_or_number` (cattura a `trace`, marcatore ed eco assenti, stderr di `muspell` compreso; assert positivo sulla riga `info` di fine). Controllo: `check_19_ok_probe_ok`, `check_19_ok_no_scripts`, `check_19_warning_unused`, `check_19_error_used_or_missing_binary`, `check_texts_have_nineteen_numbered_entries` (rinominato da `…seventeen…`).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server script_port:: scripts_logs:: security_check`. Atteso: FAIL.
- [x] **Step 3: Implementare** i Produces; in `session.rs` `UnavailableScripts` lascia il posto a `ServerScripts`.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server flows_ webhooks` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-ui security_text`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: esecuzione degli script con rete mediata, sonda e controllo 19`

### Task 8: Distribuzione di `muspell` (worktree B, dopo i Task 5 e 6, parallelo al Task 7)

**Files:**
- Modify: `packaging/container-build-release.sh` (copia in `/out/muspell`, controllo «statically linked» che fa fallire la build), `packaging/build-release.sh` (`muspell` 0755 nel tarball, lista ordinata di `tar`), `packaging/assemble-release.sh` se elenca i file, `packaging/install.sh` (verifica della presenza, installazione in `versions/<ver>/muspell` con proprietario e modo di `yggdrasil`), `packaging/install-test.sh` (presenza ed eseguibilità di `current/muspell`; `muspell probe` come `yggdrasil` riesce), `packaging/README.md`

- [x] **Step 1: Ricognizione** di come `yggdrasil` entra nel tarball, nell'installazione, nel self-update e nei controlli di `install-test.sh`; annotare i punti nel log del task.
- [x] **Step 2: Implementare** le modifiche elencate.
- [x] **Step 3:** `bash -n` su ogni script toccato; `shellcheck` non installato, annotato.
- [x] **Step 4: Prova.** Tarball ricostruito come nei Global Constraints (copiare prima `target/site` nel worktree); `E2E_SECTIONS=16c` su debian-12 e, finita quella, su alpine-3.22. Atteso: 0 FALLITO, `muspell` presente e sonda riuscita su entrambi; dimensione del tarball confrontata con quella annotata nel Task 1.
- [x] **Step 5: Commit.** `build: muspell statico nel tarball e nell'installazione`

### Task 9: Servizio, `FlowSecretReferences` e rotte v1 (dopo i Task 7 e 8)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/{scripts.rs,actuators.rs,dynamic_routes.rs,error.rs,mod.rs}`, `crates/yggdrasil-server/src/api_v1/{scripts.rs,error.rs,mod.rs}`, `crates/yggdrasil-server/src/{tenant.rs,main.rs}`
- Test: `crates/yggdrasil-server/tests/it/{scripts_service,api_v1_scripts}.rs`; `vault_service.rs`, `api_v1_vault.rs`, `actuators_service.rs`, `dynamic_routes_service.rs` aggiornati

**Interfaces:**
- Consumes: Task 4 (CRUD), Task 6 (`script_users`), Task 7 (`SandboxState`, `ScriptLimiter`, `ScriptChild` per `check`), `webhooks::net` (classi vietate per gli IP letterali).
- Produces (`services::scripts`): `list(state, tenant, page, q) -> Page<ScriptSummary>`; `get(state, tenant, id) -> ScriptDetail` (`used_by`, `problems`: `sandbox_unavailable`, `not_checked`, `secret_missing:<nome>`, `host_without_network:<nome>`); `create(state, tenant, actor, ScriptInput, may_use_secrets: bool)`; `update(state, tenant, actor, id, ScriptPatchInput, may_use_secrets: bool)` (P8); `delete(state, tenant, actor, id)` (409 `in_use` con `users`); `check(state, tenant, language, code) -> Result<(), ServiceError>` (`muspell check`, 2 s, limitatore con attesa di 2 s; 503 `sandbox_unavailable` se manca l'isolamento); `sandbox(state) -> SandboxView`. Validazione §13.1-§13.4 con `field`/`rows` (`network.1.host`); 422 dedicati per `mode: read` («le credenziali non sono leggibili dagli script»), `pbx_api` («Le API del centralino per gli script arrivano con gli agenti (Fase 6)»), `fs` («L'accesso ai file non è disponibile per gli script»), `exec` non vuoto («disponibile con il pezzo 4b»), host jolly, IP in classe vietata, credenziale verso un host fuori da `network`, `secret_id` inesistente o incompatibile, codice oltre 64 KiB o con NUL; i passi `script` di attuatori e instradamenti validano `script_id` nel tenant.
- Produces: `FlowSecretReferences` legge anche `scripts.credentials` (`Reference { kind: "script", id, name }`); le 7 rotte del §22 con le operazioni dei Valori, risposte del §22, tag `scripts` con isolamento, libreria (§12), permessi e comportamento senza kernel adatto; schema `ScriptStep` nel tag `actuators`.

- [x] **Step 1: Test** in `scripts_service.rs`: `create_get_update_delete_with_audit` (`script.update` con «codice, revisione 2», mai il contenuto); `syntax_error_has_line_and_column`; `sandbox_unavailable_saves_with_problem`; `limiter_full_saves_not_checked`; `vault_write_rules` (P8: 403 per ogni cambio di `credentials` e per la rimozione di un host citato; 200 per il solo `code`); `dedicated_422_messages` (tutti quelli dei Produces); `in_use_lists_users`; `secret_in_use_lists_script`; `runs_script_entry_masked_without_personal_data` (attuatori e instradamenti: `url`, `logs`, `error.message` e valori delle `vars` a `null` senza `PersonalData: Lettura`). In `api_v1_scripts.rs`: `crud_and_codes` (200, 201 con `Location`, 204, 404, 409 `conflict`/`in_use`/`limit_reached`, 413, 422 con `field` e `rows`, 403 senza modulo); `check_route` (ok, 422 `field: "code"`, 503); `sandbox_route`; `vault_delete_in_use_has_script` (409 con `script f5d_moroso`); inventari delle rotte v1 e `no_ui_route_calls_resolve` verdi.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server scripts_service:: api_v1_scripts:: api_v1_inventory::`. Atteso: FAIL.
- [x] **Step 3: Implementare** i Produces.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server vault_service:: api_v1_vault:: actuators_service:: api_v1_actuators:: dynamic_routes_service:: api_v1_dynamic_routes:: api_v1_docs::`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: servizio e rotte v1 degli script`

### Task 10: Pannello (dopo il Task 9)

**Files:**
- Create: `crates/yggdrasil-ui/src/scripts.rs` (testi, libreria in breve, avviso dell'isolamento), `crates/yggdrasil-ui/src/pages/scripts.rs`, `crates/yggdrasil-ui/src/server/scripts.rs` (`ScriptsBackend` e server function)
- Modify: `crates/yggdrasil-ui/src/{app.rs,layout.rs,lib.rs,vault.rs,server/mod.rs,pages/mod.rs,pages/flow_steps.rs,pages/actuator_runs.rs,pages/dynamic_route_runs.rs}`, `crates/yggdrasil-server/src/{ui_scripts.rs,ui_manage.rs}`
- Test: `crates/yggdrasil-server/tests/it/ui_scripts.rs`

**Interfaces:**
- Consumes: Task 9 (`services::scripts::*`), tipi del Task 2.
- Produces: voce di menu, elenco e pagina del §23 (4a: la `Card` «Programmi» mostra solo «Disponibile con l'approvazione della piattaforma», nessun controllo); credenziali in sola lettura con una nota senza `Vault: Scrittura`; `Alert` non chiudibile dell'isolamento in cima a «Script» e sulla scheda del passo; scheda del passo `script` in `flow_steps.rs` (`Select` dello script con `Scripts: Elenco`, altrimenti `Input` dell'id; `timeout_s`; `outputs`; `destinations` con il selettore condiviso; `on_error` come `http`); voce `script` nel dettaglio di un'esecuzione (nome e revisione con collegamento, richieste, righe di log, errore); etichetta «Script {nome}» nell'elenco «usato da» del portafoglio.

- [x] **Step 1: Test.** `ui_scripts_requires_module`; `ui_scripts_crud_and_check`; `credentials_read_only_without_vault_write`; `sandbox_alert_rendered_when_unavailable`; `script_step_in_editor_roundtrip`; `run_detail_shows_script_entry_masked_without_personal_data`; `vault_used_by_label_script`; `ui_routes_declared` e `ui_server_fns_match_declarations` passano.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server ui_scripts:: ui_routes ui_server_fns`. Atteso: FAIL.
- [x] **Step 3: Implementare** con soli componenti rust-ui.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server ui_actuators:: ui_dynamic_routes:: ui_vault::` e `timeout -s KILL 900 cargo check -p yggdrasil-ui --features ssr` (e `hydrate` se il target `wasm32` è installato; altrimenti scriverlo nel resoconto). Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat(ui): pagina Script e passo script nell'editor`

### Task 11: TUI (dopo il Task 10)

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/scripts.rs`, `crates/yggdrasil-server/src/tui_channel/scripts.rs`
- Modify: `crates/yggdrasil-tui/src/{protocol.rs,ui/mod.rs,ui/manage.rs,ui/shell.rs,ui/form.rs,ui/flow_steps.rs,ui/vault.rs}`, `crates/yggdrasil-server/src/tui_channel/{mod.rs,dispatch.rs}`
- Test: test della TUI accanto a quelli degli instradamenti; `crates/yggdrasil-server/tests/it/{tui_channel,tui_contract}.rs`

**Interfaces:**
- Consumes: Task 10 (`ScriptsBackend`).
- Produces: le 7 operazioni dei Valori; `FieldKind::Multiline` (P9); schermata «Script» accanto a «Instradamenti dinamici» (§24, senza le voci 4b); passo `script` nell'albero; riquadro dell'isolamento non disponibile; «script» nell'elenco «usato da» del portafoglio.

- [ ] **Step 1: Test.** `op_name_is_the_wire_tag_for_every_variant` (+7); gemello del filtro dei nomi per `script*`; `tui_scripts_requires_module` e `tui_scripts_rows` nel canale; schermata: `multiline_field_edits_and_scrolls`, `script_editor_shows_sandbox_notice`, `credentials_read_only_without_vault_write`, `flow_tree_edits_script_step`.
- [ ] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-tui script protocol form` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server tui_channel tui_contract`. Atteso: FAIL.
- [ ] **Step 3: Implementare.**
- [ ] **Step 4: Eseguire e vedere passare.** Gli stessi comandi, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-tui actuator dynamic_route`. Atteso: PASS.
- [ ] **Step 5: fmt e clippy puliti**
- [ ] **Step 6: Commit.** `feat(tui): schermata Script e campo multilinea`

### Task 12: Prova end-to-end f5d, casi 1-22 (dopo i Task 8 e 11)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f5d` dopo la `f5c`, `[f5d]=16c` in `deps`, `f5d` in `known` dopo `f5c`, commento in testa coi dati verificati liberi; righe esistenti dei Global Constraints), `packaging/test/sipp/whreceiver.py` (P10)

- [ ] **Step 1: Ricognizione.** Grep sull'intero script: verificare liberi i dati proposti nei Valori o sceglierne altri, e scriverli nel commento della sezione. Rileggere nella f5c gli aiuti (`f5c_*`), il file dei morosi del ricevitore, l'avvio e l'arresto con `sipp_relay alt pystart`/`stop`, il controllo `pgrep -u yggdrasil -x` (non `-f`) e come la f5c legge il registro e il giornale del servizio.
- [ ] **Step 2: Ricevitore.** Percorsi di P10 in `whreceiver.py` (docstring aggiornata; percorsi della f5b e della f5c invariati). `python3 -m py_compile packaging/test/sipp/whreceiver.py`.
- [ ] **Step 3: Scrivere la sezione** con i casi 1-22 del §28.2 della spec: caso 1 con `runuser -u yggdrasil -- …/current/muspell probe`, `file` «statically linked», `GET /api/v1/scripts/sandbox` e controllo 19 `ok`; caso 2 con ogni `--attempt` come `yggdrasil` e server e Asterisk vivi dopo; casi 3-22 come scritti (caso 12 con `pgrep -u yggdrasil -x muspell` vuoto dopo 1 s; caso 21 con `mongoexport` di `scripts` e `flow_runs` e il giornale del servizio senza marcatore; caso 22 con backup e ripristino); pulizia completa in fondo.
- [ ] **Step 4: Righe esistenti.** Le tre righe del seed ACL a `…,16,17,18$` col testo aggiornato; moduli 27 → 28 nella f4a, f4e e f4f (valori e testi); f4b `"(24, set())"` e testo; `"/api/v1/scripts"` fra le esclusioni di `f4a_routes`.
- [ ] **Step 5: `bash -n packaging/test/in-container-test.sh`**; `shellcheck` non installato, annotato nel log.
- [ ] **Step 6: Prova.** Tarball ricostruito come nei Global Constraints (archivio di Asterisk collegato e `target/site` copiato nel worktree), poi `E2E_SECTIONS=f4a,f4b,f4e,f4f,f5a,f5b,f5c,f5d` su debian-12 e, finita quella, su alpine-3.22. Atteso: 0 FALLITO.
- [ ] **Step 7: Commit.** `test(e2e): sezione f5d degli script isolati`

### Task 13: Suite completa, documenti, merge (da solo, ultimo)

- [ ] **Step 1:** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh --all` in primo piano. Atteso: tutto verde, nessun test di `muspell` o di `ServerScripts` saltato.
- [ ] **Step 2:** tarball ricostruito (`build-site.sh`, poi `build-release.sh`, entrambi con `YGGDRASIL_SIGNING_KEY`), giri completi di `packaging/install-test.sh` su debian-12 e poi alpine-3.22 (con la 16s se il kernel lo permette). Atteso: 0 FALLITO.
- [ ] **Step 3:** revisione finale del branch (con il Review Focus e la §29 della spec, voci 4b escluse) e ondata di correzioni.
- [ ] **Step 4:** documenti: `docs/progress/STATE.md`, `docs/progress/JOURNAL.md` (voce «Fase 5, pezzo 4a» con prove, esiti del Task 1, Ruling P1-P10, backlog della §33 della spec), `docs/roadmap.md` (pezzo 4a chiuso, 4b aperto), `docs/mongodb.md` (`scripts`, voce `script` di `flow_runs`), documentazione d'installazione con i requisiti del kernel (Landlock fra gli LSM, seccomp).
- [ ] **Step 5:** merge locale in `develop`, rimozione dei worktree e del branch.
