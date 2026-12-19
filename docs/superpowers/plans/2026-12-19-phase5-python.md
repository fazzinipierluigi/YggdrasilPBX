# Python negli script (Fase 5, pezzo 5) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** gli script del tenant si scrivono anche in Python (`language: "python"`): RustPython 0.6.0 nello stesso binario `muspell`, un interprete per esecuzione, stessa forma `main(vars)`, stessa libreria (`log`, `http`, `exec`, `HttpError`, `ExecError`), stesso protocollo, stesso filtro seccomp `run` (invariato), stessa mediazione di rete, segreti ed `ExecGrant`; libreria standard ridotta a 14 moduli congelati; memoria a 64 MiB con un allocatore con tetto; linguaggio scelto alla creazione e immutabile; budget di dimensione (36 MiB) e di avvio (50 ms fino a `main`); prova f5e.

**Architecture:**
- **`muspell`**: `api.rs` (stato comune delle native estratto da `lib_api.rs`, senza cambiare JavaScript), `alloc.rs` (allocatore globale con tetto attivabile), `py.rs` (interprete, ordine dell'isolamento, chiusura degli import, modi `run` e `check`), `py_api.rs` (native Python e prelude), `pylib/` (sorgenti congelati, `MANIFEST`, `PSF-LICENSE`, `update.sh`).
- **`yggdrasil-sandbox`**: `proto::Language::Python`; profili **invariati**.
- **`yggdrasil-wire`**, **`yggdrasil-heimdall`**: `Language::Python`; `ScriptRecord.language`.
- **server**: `check` e creazione per linguaggio, linguaggio immutabile con messaggio dedicato, `init.language` dallo script, SIGABRT di Python → `memory`, `SandboxView.limits` con i moduli di Python, OpenAPI, linguaggio nel dettaglio delle approvazioni.
- **UI/TUI**: scelta del linguaggio alla creazione, `Badge` e colonna, modello di codice e riquadro «Libreria» con i limiti di Python.
- **packaging**: budget di `muspell` in `container-build-release.sh`, licenza PSF nel tarball, sezione f5e.

**Tech Stack:** Rust (axum 0.8, tokio, utoipa 5, serde, mongodb); `rustpython-vm` e `rustpython-stdlib` =0.6.0 (`default-features = false`); `rquickjs` =0.15.0, `landlock` =0.4.8, `seccompiler` =0.5.0, `libc`; Leptos con rust-ui; ratatui; bash e python3 per la f5e.

**Spec:** `docs/superpowers/specs/2026-12-19-phase5-python-design.md` (autorità; i § e i Ruling senza `P` sono suoi). **La §29 è vincolante: i tre punti di sicurezza sono confermati dall'utente il 2026-12-19** (superficie di RustPython accettata come per JavaScript; interprete costruito dopo Landlock e prima di seccomp, ora in UTC; elenco degli `import` come comodità, non barriera). L'addendum «Pezzo 5» di ADR-0008 è già in `docs/progress/DECISIONS.md` (commit di questo piano). Misure di partenza nella §6 della spec (prova fuori dal repository in `/tmp/claude-1000/s/007760420190/scratchpad/rustpython-spike`, non da riusare: il Task 1 rifà le misure nel repository). Partenza (develop dopo 982f82a6): `muspell` accetta solo `Language::Javascript` (`main.rs::read_init`); `services/scripts.rs::check` ha `match language { Language::Javascript => {} }`; `flows/script_port.rs` manda sempre `Language::Javascript`; `ScriptPatchInput` senza `language`; pannello e TUI scrivono `language: Default::default()` e mostrano sempre `LANGUAGE_JAVASCRIPT`.

## Global Constraints

- **Git**
  - Il branch parte da `develop` dopo il commit di questo piano.
  - Worktree `.claude/worktrees/phase5-python`, branch `feat/phase5-python` (**A**). I task paralleli usano anche **B** (`.claude/worktrees/phase5-python-b`, da `feat/phase5-python` dopo il Task 2); B si unisce ad A appena verde (prima del Task 8) e si rimuove.
  - **Ogni worktree ha il proprio `target/`**: mai un `CARGO_TARGET_DIR` condiviso fra checkout. Per le build del server `target/site` si copia davvero (`cp -a`) nel worktree. L'archivio di Asterisk (`asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`) si collega in `asterisk-build/dist/` di ogni worktree con `ln -f` dal checkout principale.
  - Commit in italiano, **senza alcuna attribuzione AI**: niente `Co-Authored-By`, niente `Claude-Session`, nessuna menzione di Claude.
  - **Nessun push.** Mai `git stash`. A fine branch, merge locale in `develop`. Non toccare i file non tracciati del checkout principale: `uas.out`, `uas.pid`, `.superpowers/`, `.claude/`.
  - **`Cargo.lock`** lo cambia **solo** il Task 1 (in A). B non aggiunge dipendenze; se un conflitto su `Cargo.lock` compare all'unione di B, vince la versione di A.
- **Lingua:** testi, commenti, commit e documenti in italiano con gli accenti corretti. Identificatori Rust, percorsi, campi e codici della v1 in inglese (`python`, `language`, `python_modules`, `memory`, …).
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (`search_graph`, `trace_path`, `get_code_snippet`, progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali, configurazione, script e file non Rust.
- **Qualità:**
  - Nessun `unwrap`, `expect`, `panic!` o `todo!` nuovo nei `src/` di produzione (`muspell` compreso: ogni errore diventa un messaggio `error` o un'uscita con codice). Il percorso di rifiuto dell'allocatore non alloca.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e con `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings`, puliti, in due chiamate separate. **Mai `cargo fmt --all` senza `--check`**: si formattano solo i file toccati (`rustfmt --edition 2024 <file>`). I task che toccano script chiudono con `bash -n` (e `python3 -m py_compile` per i `.py`, compresi quelli di `muspell/pylib/`); `shellcheck` non è installato: annotarlo nel log del task.
  - Nessun messaggio della v1, del pannello o della TUI riporta il testo di serde, MongoDB, RustPython o del kernel: testo nostro, dettaglio nel log a livello `debug`. L'errore di sintassi resta «riga R, colonna C: errore di sintassi.».
  - **Riservatezza:** come il pezzo 4: mai codice, variabili, corpi, valori nel log, nell'audit o nel registro oltre a quanto già ammesso; `Debug` dei messaggi del protocollo scritto a mano senza `code` né `vars`.
  - **Fail closed** (§31 del pezzo 4, §29 di questa spec): nessun percorso esegue codice Python prima del filtro `run`; nessuna chiave, variabile d'ambiente o feature salta isolamento, chiusura degli import o tetto della memoria, nemmeno nei test.
- **Test**
  - **Solo** con `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p <crate> <filtro>`, in primo piano: il comando intero va scritto ogni volta (nextest sotto). Un solo binario `tests/it` per crate: i moduli nuovi stanno in `crates/<crate>/tests/it/` e in `muspell/tests/it/`, registrati dal Task 2 nei rispettivi `main.rs`. `--all` una volta sola, nel Task 11.
  - **Mai test in background, mai due giri di test insieme** fra agenti o fra worktree: il pool MongoDB è condiviso. Al più due compilazioni insieme (RustPython ne rende una lunga). Nei task paralleli chi finisce di compilare aspetta il lock: `flock` lo garantisce, non aggirarlo.
  - I test di `muspell` e di `ServerScripts` usano il binario vero (`CARGO_BIN_EXE_muspell`; nel server `YGGDRASIL_TEST_MUSPELL`, impostato da `packaging/dev/test.sh`): **falliscono, non si saltano**, su un kernel senza Landlock. Con stdout del figlio sempre in pipe (con `RLIMIT_FSIZE` 0 un file regolare dà SIGXFSZ).
  - Se sccache dà «path must be shorter than SUN_LEN», rilanciare con `RUSTC_WRAPPER=` davanti al comando.
  - Non toccare container, processi o cartelle `duskterm-*`, `yggdrasil-demo*`, `nervous_ritchie` né il pool `yggdrasil-test-mongo-*`. Mai `pkill -f` né attese con `pgrep -f`: fermare e aspettare per PID. **I fixer non toccano mai container né binari della demo.**
  - Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **Prove end-to-end:**
  - Tarball: `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/ui/build-site.sh`, poi `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh` (entrambi vogliono la chiave).
  - `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub YGGDRASIL_AGE_DIR=$HOME/.config/yggdrasil-dev/age-static [E2E_SECTIONS=…] packaging/install-test.sh debian-12`, poi lo stesso con `alpine-3.22`. **In sequenza, mai in parallelo.**
  - La **16s** si prova solo se `uname -r` è uguale al nome di una cartella di `/usr/lib/modules`; altrimenti la si esclude da `E2E_SECTIONS` e si scrive nel log del task e nel JOURNAL «16s non provata: kernel `<uname -r>`, moduli `<elenco>`». 16i, 16l e f4f instabili sotto carico: rilanciate da sole prima di dichiararle rosse.
- **UI:** solo componenti e blocchi rust-ui (`Card`, `ListGrid`, `Badge`, `Button`, `Tabs`, `AlertDialog`, `Field`, `Input`, `Textarea`, `Select`, `Alert`, `Empty`, `sonner`, `PageHeader`), nessun controllo nativo né shell a mano; ammesso solo markup di sola lettura (`ul`, `p`, `pre`). Cambiano solo i file elencati nei Task 6 e 7; ogni altro diff in `crates/yggdrasil-ui`, `crates/yggdrasil-tui` è un errore (il Task 8 tocca solo `ui_scripts.rs`, `ui_platform_scripts.rs`, `tui_channel/scripts.rs` del server, se servono). I test SSR del Task 6 stanno nel crate del server (`tests/it/ui_scripts.rs`): in B si compilano senza `muspell` Python, quindi non usano `muspell check`.
- **Invarianti:**
  - `profile::RUN_SYSCALLS` **non cambia**; `run_profile_is_the_documented_one` non si tocca. Se una funzione di Python muore per SIGSYS, si toglie la funzione (§11.4) o si sposta la sua inizializzazione prima del filtro, mai si allarga il filtro.
  - Ordine del modo Python (spec §10.2): `prepare_process` → `init` → tetto dell'allocatore → `setrlimit` → Landlock → `Interpreter` → import anticipati e prelude compilato → chiusura degli import (`sys.path`, `path_hooks`, `path_importer_cache`, `meta_path`, builtin e funzioni tolti, `__import__` sostituito) → seccomp `run` → `ready` → compilazione del codice dello script. **Nessuna** riga del codice dello script compilata prima di `ready`.
  - Feature di RustPython: solo `compiler` e `importlib` (`rustpython-vm`), `compiler` (`rustpython-stdlib`). Mai `host_env`, `threading`, `stdio`, `jit`, `freeze-stdlib`, `encodings`, `ssl*`, `sqlite`, né il crate `rustpython` o `rustpython-pylib` come dipendenza di `muspell`.
  - Il modo JavaScript non cambia comportamento: i test esistenti di `muspell/tests/it/{js,escape,exec}.rs` passano senza modifiche (salvo l'aggiunta del linguaggio nei costruttori di `Init`).
  - Segreti ed eco: nessun cambio a `ServerScripts::converse`, `mask_secret`, mediazione `http`/`exec`.
- **Compatibilità:** cambiano di proposito `muspell` (nuovi moduli e dipendenze), `yggdrasil-sandbox::proto` (`Language::Python`), `yggdrasil-wire::scripts` (`Language::Python`, `ScriptLimitsView` con i campi di Python), `yggdrasil-heimdall::runs` (`ScriptRecord.language`), server (`services/scripts.rs`, `flows/script_port.rs`, `api_v1/scripts.rs`, `ui_scripts.rs`, `ui_platform_scripts.rs`, `tui_channel/scripts.rs`), UI, TUI, `Cargo.toml` (profilo di sviluppo), `Cargo.lock`, `packaging/{container-build-release.sh,build-release.sh,install.sh,test/in-container-test.sh,test/sipp/whreceiver.py}`. `PROTOCOL_VERSION` resta 1. Nessuna migrazione, nessun modulo RBAC, nessuna rotta nuova.
- **Valori**

  | Voce | Valore |
  |---|---|
  | crate | `rustpython-vm = { version = "=0.6.0", default-features = false, features = ["compiler", "importlib"] }`, `rustpython-stdlib = { version = "=0.6.0", default-features = false, features = ["compiler"] }` |
  | `Cargo.lock` | grafo di RustPython uguale al `Cargo.lock` pubblicato nel crate `rustpython` 0.6.0: `rustpython-ruff_python_ast`, `_python_parser`, `_python_trivia`, `_source_file`, `_text_size` **0.16.5**; `malachite-bigint`, `malachite-base`, `malachite-nz`, `malachite-q` **0.12.0** (nessuna 0.15); `pymath` 0.2.0 |
  | profilo di sviluppo | `[profile.dev.package.<crate>] opt-level = 2, debug-assertions = false` per `rustpython-vm`, `rustpython-stdlib`, `rustpython-codegen`, `rustpython-compiler`, `rustpython-compiler-core`, `rustpython-sre_engine`, `rustpython-common`, `rustpython-derive-impl` |
  | moduli ammessi agli script | `json`, `re`, `datetime`, `time`, `math`, `base64`, `binascii`, `hashlib`, `string`, `struct`, `collections`, `functools`, `itertools`, `operator` |
  | sorgenti congelati (`muspell/pylib/`) | `abc.py`, `base64.py`, `collections/__init__.py`, `_collections_abc.py`, `datetime.py`, `_pydatetime.py`, `enum.py`, `functools.py`, `hashlib.py`, `json/{__init__,decoder,encoder,scanner}.py`, `keyword.py`, `linecache.py`, `operator.py`, `re/{__init__,_casefix,_compiler,_constants,_parser}.py`, `reprlib.py`, `string/{__init__,templatelib}.py`, `struct.py`, `types.py`, `_muspell_prelude.py`; più `PSF-LICENSE`, `MANIFEST`, `update.sh` (non congelati) |
  | moduli nativi registrati | `_json`, `math`, `binascii`, `_datetime`, `_hashlib`, `_md5`, `_sha1`, `_sha256`, `_sha512`, `_sha3`, `_blake2`, `_struct` |
  | builtin tolti | `print`, `input`, `open`, `help`, `breakpoint`, `exit`, `quit` |
  | funzioni tolte | `time.sleep`, `time.get_clock_info` |
  | testo dell'`import` rifiutato | `ImportError` «modulo non ammesso negli script: <nome>» con `name` |
  | memoria | tetto dell'allocatore = `init.limits.heap_mb` MiB (64) nel solo modo Python; `RLIMIT_AS` 256 MiB invariato |
  | SIGABRT → `memory` | solo `language == python`, segnale 6, stderr letto che inizia con `memory allocation of` |
  | ritorno di `vars` | `str` com'è; `bool` → `true`/`false`; `None` → ``; `int` decimale; `float` finito `repr`; `dict`/`list`/`tuple` JSON compatto (`separators=(",", ":")`, `ensure_ascii=False`); altro → `invalid_result`; ≤ 4 KiB |
  | avvio (budget) | `ready` ≤ 40 ms p95, `main` ≤ 50 ms p95 (release musl, macchina di sviluppo); test con soglia 250 ms |
  | dimensione (budget) | `muspell` della release ≤ **36 MiB** (37 748 736 byte), controllato da `container-build-release.sh` |
  | v1 | `language`: `javascript` \| `python`; `PATCH` con `language` → 422 `field: "language"` «Il linguaggio di uno script non si cambia: crea un nuovo script»; `GET /api/v1/scripts/sandbox` → `limits.python_modules` (elenco), `limits.python_version` («3.14 (RustPython 0.6.0)») |
  | registro | `ScriptRecord.language` (`serde(default)` = `javascript`) |
  | e2e | sezione `f5e`, `[f5e]=16c`, dopo la f5d; nomi `f5e*`; percorsi del ricevitore `/f5e/crm/<numero>`, `/f5e/echo`, `/f5e/slow` |

## Ruling del piano

**Punti della spec accettati dal controllore:** Ruling 1-16 della §28 come scritti; §29 vincolante (confermata dall'utente). Scelte che la spec lascia aperte, nel formato della spec (§28). Numerate `P`.

- P1. Ruling: il `Cargo.lock` si allinea con `cargo update -p <crate>@<versione> --precise <versione>` crate per crate, partendo dalle voci del `Cargo.lock` di `rustpython-0.6.0` nel registro (`~/.cargo/registry/src/*/rustpython-0.6.0/Cargo.lock`) e verificando con `cargo tree -p muspell -d` che nel grafo non restino due versioni di `malachite-*` né un `rustpython-ruff_*` diverso da 0.16.5; nessuna dipendenza fittizia in `muspell/Cargo.toml` per tenere le versioni — la release compila con `--locked`, quindi il lock basta — costo: chi aggiorna RustPython rifà l'allineamento a mano (passo scritto in `muspell/pylib/update.sh` come commento).
- P2. Ruling: `muspell/pylib/update.sh <percorso di rustpython-pylib-0.6.0/Lib>` copia l'elenco dei Valori, toglie `__pycache__`, rigenera `MANIFEST` (righe `sha256  percorso` ordinate) e non scarica nulla; il test `pylib_files_are_the_documented_ones` legge `MANIFEST` con `include_str!` e confronta elenco e impronte dei file del repository — nessuna rete nello script, integrità verificabile — costo: chi aggiorna deve prima fare `cargo fetch` della versione nuova.
- P3. Ruling: `alloc.rs` definisce `CappedAlloc` (`#[global_allocator]` su `std::alloc::System`) con `LIVE: AtomicUsize` e `CAP: AtomicUsize = usize::MAX`; `alloc`/`alloc_zeroed` rifiutano (nullo) se `LIVE + size > CAP`, `realloc` conta solo la crescita e rifiuta lasciando il blocco vecchio intatto, `dealloc` sottrae; `alloc::set_cap(bytes)` si chiama una volta nel modo Python dopo `init`; JavaScript non lo chiama — un tetto unico per due interpreti senza toccare QuickJS — costo: un'operazione atomica per allocazione in ogni modo (misurata nel Task 3, attesa trascurabile).
- P4. Ruling: chiusura degli import, builtin tolti e `__import__` sostituito sono scritti in Python nella funzione `_lockdown(allowed)` di `_muspell_prelude.py`, chiamata da Rust al punto 8 dell'ordine, con l'elenco dei moduli passato da Rust (costante `py::ALLOWED_MODULES`); dopo la chiamata `_muspell_prelude` resta in `sys.modules` ma è rifiutato agli import dello script — più leggibile e provabile del codice Rust sugli oggetti dell'interprete; non è una barriera (§29.3) — costo: il prelude va letto insieme a `py.rs` in revisione.
- P5. Ruling: le native (`log`, `http`, `exec`) sono `vm.new_function` che chiudono su `Rc<RefCell<api::Api>>` e passano come argomenti a `_muspell_prelude.install(natives, g)`; `install` non le salva in globali del modulo né in `sys.modules`; i globali dello script ricevono `log`, `http`, `exec`, `HttpError`, `ExecError` — §12.3 — costo: nessuno.
- P6. Ruling: messaggio di un'eccezione non catturata = «<Tipo>: <str(e)>» (o «<Tipo>» se vuoto), al più 512 caratteri; riga = `tb_lineno` dell'ultimo frame del traceback con `co_filename == "script"`, colonna assente; `MemoryError` → `kind: memory`; `SystemExit`/`KeyboardInterrupt` come le altre — §12.1, §12.5 — costo: un'eccezione sollevata da dentro la libreria riporta la riga dello script che l'ha chiamata.
- P7. Ruling: `main` asincrona: se `main(vars)` restituisce una coroutine, `send(None)`; `StopIteration` → valore; ritorno di un altro valore (sospensione) → `close()` e `invalid_result` «`main` asincrona sospesa» — §12.1 — costo: nessun `await` utile (non c'è ciclo di eventi), coerente con JavaScript.
- P8. Ruling: `ScriptRecord.language: Language` con `serde(default)` (record vecchi = `javascript`); scritto da `ServerScripts` dallo script letto al passo; mostrato nel dettaglio della corsa di pannello e TUI accanto a nome e revisione — §19 — costo: un campo facoltativo in `flow_runs` (nessuna migrazione).
- P9. Ruling: `ScriptLimitsView` riceve `python_modules: Vec<String>` e `python_version: String` (costanti in `heimdall::limits`: `PYTHON_MODULES`, `PYTHON_VERSION`), con `script_limits_are_the_documented_ones` esteso; `muspell` ha la propria copia dell'elenco (`py::ALLOWED_MODULES`) e il test `python_allowed_modules_match_heimdall` (in `muspell/tests`, con `yggdrasil-heimdall` in `dev-dependencies` solo se già leggero, altrimenti un testo atteso scritto in tutti e due i test) le tiene uguali — §22 — costo: due copie dell'elenco legate da un test.
- P10. Ruling: la traduzione SIGABRT → `memory` sta in `ServerScripts` (stesso punto che oggi traduce SIGSYS in `sandbox`), legge i primi byte dello stderr già raccolto (16 KiB) e vale solo per `Language::Python`; per JavaScript nulla cambia — §11.5 — costo: un `abort` di Python per un altro motivo con quel testo diventa `memory` (accettabile: è comunque esaurimento).
- P11. Ruling: nel pannello il `Select` «Linguaggio» sta nella scheda «Codice» sopra la `Textarea`, solo in creazione; il cambio con codice diverso dal modello apre un `AlertDialog` con «Sostituisci» e «Tieni il codice»; il modello Python è l'esempio della §12.1 con la funzione d'appoggio `quote` scritta nello script (nessun `urllib`) — §23.1 — costo: nessuno.
- P12. Ruling: f5e con interni, DID e porte scelti liberi nel Task 10 (Step 1), annotati nel commento di testa; il programma `f5d-prog` si installa con la stessa funzione della f5d se assente (la f5e gira anche da sola: `E2E_SECTIONS=f5e`) e le approvazioni `f5e*` si puliscono con l'operazione `f5d-exec-pulizia` estesa a un prefisso — §26.2 — costo: nessuno.

## Ordine e parallelismo (nota per l'esecutore)

- **Task 1** (dipendenze, `Cargo.lock`, libreria congelata, prova) da solo, per primo, in **A**.
- **Task 2** (contratti: `Language::Python`, `ScriptRecord.language`, `ScriptLimitsView`, moduli di test registrati) in **A** dopo il Task 1; poi si crea **B** da A.
- **Task 3** (`api.rs`, `alloc.rs`), **Task 4** (`py.rs`), **Task 5** (`py_api.rs`) in **A**, in sequenza (`muspell`).
- **Task 6** (pannello) e poi **Task 7** (TUI) e **Task 9** (distribuzione) in **B**, **in parallelo** ai Task 3-5: dipendono solo dai contratti del Task 2 e da `Cargo.lock` già fissato; non toccano `muspell/src`. B si unisce ad A dopo il Task 9 (e prima del Task 8).
- **Task 8** (server: servizi, `ServerScripts`, v1) in A dopo i Task 5 e l'unione di B.
- **Task 10** (f5e) dopo l'8; **Task 11** (suite completa, documenti, merge) da solo, ultimo.

## Review Focus

1. **Codice dello script prima del filtro**: un `SyntaxError` o un `import` che girerebbe prima di `ready`, un prelude che valuta `init.code`, un `check` che esegue il livello superiore. Atteso: in `check` nessuna cornice oltre `ready` e `checked`/`error`; nessuna morte e nessun effetto se il codice di primo livello chiama `http.request` in `check`. Test `python_check_never_executes_code` e `python_ready_before_compilation` (Task 4).
2. **Una funzione della libreria che muore per SIGSYS**: `time.sleep`, `get_clock_info`, `tzset`, `datetime.now()` con `time` non importato prima, `import` di un nome inesistente con `sys.path` non vuoto, `hashlib.new("sha3_256")`. Atteso: nessuna uscita per SIGSYS; le funzioni tolte danno `AttributeError`. Test `python_stdlib_survives_the_filter` e `python_removed_functions_are_attribute_errors` (Task 4).
3. **stdout scritto fuori dalle cornici**: `print`, `sys.stdout.write`, `_io` riaperto, `__builtins__["print"]` dopo la chiusura, `open(1, "w")`. Atteso: `NameError`/`AttributeError`/`UnsupportedOperation`, mai byte estranei sul canale (il test legge le cornici e fallisce su una cornice malformata). Test `python_cannot_write_stdout_outside_frames` (Task 4).
4. **Tetto della memoria aggirato o mancato**: lista di 80 MiB, `bytearray(10**9)`, `"x" * 10**12`, crescita con `realloc` (`s += "x" * 10**6` in un ciclo), `MemoryError` catturata e riprovata. Atteso: `memory` (o eccezione catturata dallo script), mai oltre ~64 MiB di heap vivo; una lista di 48 MiB riesce. Test `python_heap_cap_is_64_mib`, `python_realloc_growth_hits_cap` (Task 4) e `capped_alloc_realloc_accounting` (Task 3).
5. **Introspezione verso file e sistema**: `object.__subclasses__()`, `__builtins__`, frame di `sys._getframe` raggiunto per attributi, `marshal.loads` di bytecode costruito, `_io.open`. Atteso: nessun file letto, nessuna morte per SIGSYS, al più `UnsupportedOperation`/`AttributeError`; un crash dell'interprete muore senza effetti (uscita per segnale → `script`). Test `python_introspection_reaches_no_file` (Task 4).
6. **Linguaggio cambiato sotto un'approvazione**: `PATCH` con `language`, creazione di uno script Python con lo stesso codice di uno JavaScript approvato. Atteso: 422 col messaggio dedicato; l'approvazione resta legata allo script e al codice: un altro script non la eredita. Test `patch_language_is_422`, `approval_not_shared_across_scripts_with_same_code` (Task 8).
7. **Eco dei segreti in Python**: corpo e intestazioni con il marcatore in chiaro, in base64, JSON-escaped, `\uXXXX`. Atteso: lo script vede `***`; registro e `vars` senza marcatore. Test `python_echo_is_masked` (Task 8).
8. **`Cargo.lock` derivato**: un `cargo update` generico che riporta `rustpython-ruff_*` 0.16.10 o due `malachite`. Atteso: la build release `--locked` del container li rifiuta; il test `rustpython_lock_is_pinned` (Task 1) legge `Cargo.lock` e fallisce.

---

### Task 1: Dipendenze, `Cargo.lock`, libreria congelata e prova (da solo, per primo, A)

**Files:**
- Modify: `muspell/Cargo.toml` (dipendenze dei Valori), `Cargo.toml` (profilo di sviluppo dei Valori), `Cargo.lock` (P1)
- Create: `muspell/pylib/` (sorgenti dei Valori, `PSF-LICENSE`, `MANIFEST`, `update.sh`), `muspell/src/py.rs` (solo commento del modulo, `pub const ALLOWED_MODULES: &[&str]`, `pub fn frozen()` che restituisce `py_freeze!(dir = "pylib")`), `muspell/tests/it/python.rs` (vuoto, registrato)
- Create: `docs/progress/tasks/2026-12-19-prova-python.md`

**Interfaces:**
- Produces: `py::ALLOWED_MODULES` (14 nomi dei Valori, in quest'ordine); `py::NATIVE_MODULES` (12 nomi); `py::frozen()`; `muspell/pylib/MANIFEST`.

- [x] **Step 1: Ricognizione** con `codebase-memory-mcp`: `isolated`, `read_init`, `lock_down_and_ready` di `muspell/src/main.rs`; `js::run`, `new_runtime`; `lib_api::Api` e `install`; `proto::Init`, `ChildLimits`, `Language`; in `muspell/tests/it/main.rs` l'imbracatura comune. Annotare nel documento della prova.
- [x] **Step 2: Test del lock e della libreria** (`muspell/tests/it/python.rs`): `rustpython_lock_is_pinned` (legge `../Cargo.lock` con `include_str!`, asserisce che ogni pacchetto `rustpython-ruff_*` ha versione `0.16.5`, che `malachite-bigint` compare una sola volta con `0.12.0`, che `rustpython-vm` e `rustpython-stdlib` sono `0.6.0`); `pylib_files_are_the_documented_ones` (P2: elenco del `MANIFEST` uguale all'elenco dei Valori più `_muspell_prelude.py`; SHA-256 di ogni file uguale; nessun altro `.py` in `muspell/pylib/`).
- [x] **Step 3: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p muspell python::`. Atteso: FAIL (file assenti).
- [x] **Step 4: Dipendenze e `Cargo.lock`.** Aggiungere le due dipendenze; `cargo fetch`; allineare il lock con P1 (comandi `cargo update -p rustpython-ruff_python_ast@0.16.10 --precise 0.16.5` e simili per i cinque `rustpython-ruff_*`, poi i `malachite-*` 0.15 portati a 0.12.0 o tolti dal grafo); `cargo tree -p muspell -d` senza duplicati di `malachite-*`/`rustpython-*`, copiato nel documento della prova. Profilo di sviluppo dei Valori in `Cargo.toml`.
- [x] **Step 5: Libreria congelata.** `update.sh` (P2) eseguito sul `Lib` del registro; `_muspell_prelude.py` provvisorio (solo docstring); `PSF-LICENSE` copiato; `py.rs` con `frozen()` e le costanti. `python3 -m py_compile` su ogni file di `muspell/pylib/`, `bash -n muspell/pylib/update.sh`.
- [x] **Step 6: Eseguire e vedere passare.** Lo stesso comando dello Step 3. Atteso: PASS.
- [x] **Step 7: Prova nel container della release.** Build musl di `muspell` con `packaging/build-release.sh` (o con il solo `container-build-release.sh` se il piano di build lo permette senza il resto): dimensione del binario (attesa ≤ 36 MiB), dimensione del tarball prima e dopo, compressa; tempo di compilazione. Annotare nel documento con la tabella della §6.2 della spec. Un esito oltre il budget ferma il piano: si torna alla spec.
- [x] **Step 8: fmt e clippy puliti**
- [x] **Step 9: Commit.** `feat: RustPython 0.6.0 in muspell, lock allineato e libreria congelata`

### Task 2: Contratti del linguaggio (A, dopo il Task 1; poi si crea B)

**Files:**
- Modify: `crates/yggdrasil-sandbox/src/proto.rs` (`Language::Python`), `crates/yggdrasil-wire/src/scripts.rs` (`Language::Python`, `ScriptLimitsView.python_modules`, `.python_version`), `crates/yggdrasil-heimdall/src/{runs.rs,limits.rs}` (`ScriptRecord.language`, `PYTHON_MODULES`, `PYTHON_VERSION`), `muspell/src/main.rs` (`read_init` accetta i due linguaggi; il ramo Python risponde `error` `sandbox` «linguaggio non ancora disponibile» fino al Task 4)
- Modify: i punti che costruiscono `ScriptRecord`, `ScriptLimitsView` o `Init` (server, test) con i valori nuovi
- Create (moduli di test vuoti, registrati): `crates/yggdrasil-server/tests/it/script_python.rs`, `crates/yggdrasil-tui/tests/it/render_scripts_python.rs` (i test di rendering del pannello stanno già in `crates/yggdrasil-server/tests/it/ui_scripts.rs` e `ui_platform_scripts.rs`)

**Interfaces:**
- Produces (sandbox): `Language::{Javascript, Python}` (snake_case: `"javascript"`, `"python"`).
- Produces (wire): `Language::Python`; `ScriptLimitsView { …, python_modules: Vec<String>, python_version: String }`.
- Produces (heimdall): `runs::ScriptRecord.language: Language` (`serde(default)`); `limits::{PYTHON_MODULES: &[&str], PYTHON_VERSION: &str = "3.14 (RustPython 0.6.0)"}`.

- [x] **Step 1: Test dei contratti.** sandbox: `language_wire_names` (`"javascript"`, `"python"`, `"bash"` rifiutato); `every_message_roundtrips_and_denies_unknown_fields` esteso con `Init` Python. wire: `script_language_wire_names`, `script_input_python_roundtrip`, `script_patch_rejects_language` (`{"language":"python"}` → errore di serde). heimdall: `script_record_language_defaults_javascript` (documento senza `language` → `Javascript`), `script_limits_are_the_documented_ones` esteso con i 14 moduli e la versione. `muspell`: in `python.rs` `python_init_is_accepted_until_task_4` (Init Python → `error` `sandbox` con il testo, uscita 3; si toglie nel Task 4).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-sandbox --all-features proto`, `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-wire script_`, `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-heimdall runs limits`. Atteso: FAIL.
- [x] **Step 3: Implementare** i Produces; `services/scripts.rs::check` con un ramo `Language::Python` che per ora risponde 422 `field: "language"` «disponibile con il pezzo 5» (tolto nel Task 8); `SandboxView` riempito con le costanti di heimdall.
- [x] **Step 4: Eseguire e vedere passare.** Gli stessi comandi, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p muspell python::` e `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server scripts_ wire_invariance`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: linguaggio python nei contratti degli script`
- [x] **Step 7: Worktree B** `.claude/worktrees/phase5-python-b` da `feat/phase5-python` (archivio di Asterisk collegato, `target/site` copiato).

### Task 3: Stato comune delle native e allocatore con tetto (A, dopo il Task 2)

**Files:**
- Create: `muspell/src/api.rs` (da `lib_api.rs`: `Api`, `Request`, conteggi, `exchange`, `exec`, `log`; nessun cambio di comportamento), `muspell/src/alloc.rs` (P3)
- Modify: `muspell/src/{lib_api.rs,main.rs}` (JavaScript usa `api::Api`; `#[global_allocator]`)
- Test: `muspell/src/alloc.rs` (unità), `muspell/tests/it/js.rs` invariato

**Interfaces:**
- Produces: `api::Api::{new(&Init, Instant), log(&mut self, &str, &str), http(&mut self, &str) -> String, exec(&mut self, &str) -> String}` con le firme di oggi; `alloc::{CappedAlloc, set_cap(usize), live() -> usize}`.

- [x] **Step 1: Test dell'allocatore** (unità, con un'istanza locale di `CappedAlloc` e non il globale): `capped_alloc_refuses_over_cap` (cap 1 MiB, `alloc` di 2 MiB → nullo, `live` invariato); `capped_alloc_realloc_accounting` (crescita conta la differenza, rifiuto lascia il blocco vecchio leggibile, riduzione sottrae); `capped_alloc_dealloc_returns_budget`; `uncapped_by_default` (`CAP == usize::MAX`).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p muspell alloc`. Atteso: FAIL.
- [x] **Step 3: Implementare** `alloc.rs` e l'estrazione di `api.rs` (spostamento, nessuna riga di logica cambiata: il diff di `lib_api.rs` toglie, quello di `api.rs` aggiunge le stesse righe).
- [x] **Step 4: Eseguire e vedere passare.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p muspell alloc`, poi l'intero crate: `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p muspell`. Atteso: PASS, nessun test JavaScript cambiato. Annotare nel log il tempo d'avvio JavaScript prima e dopo l'allocatore (atteso invariato entro 0,1 ms).
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `refactor: stato comune delle native e allocatore con tetto in muspell`

### Task 4: Interprete Python, isolamento e modi `run`/`check` (A, dopo il Task 3)

**Files:**
- Modify: `muspell/src/py.rs` (interprete, ordine dei Valori, `_lockdown`, compilazione, `main(vars)`, conversione del ritorno, errori P6, P7), `muspell/src/main.rs` (ramo Python di `isolated`), `muspell/pylib/_muspell_prelude.py` (`_lockdown`, P4), `muspell/pylib/MANIFEST`
- Test: `muspell/tests/it/python.rs`

**Interfaces:**
- Produces: `py::run(init: Init, abi: u8, started: Instant) -> i32` (come `js::run`); `py::new_interpreter(&Init) -> Result<Interpreter, i32>`; `py::convert_result(...)`.

- [x] **Step 1: Test** (binario vero, imbracatura di `main.rs`, il test fa da server):
  - `python_trivial_run` (`def main(v): return {"vars": {"a": "1"}}` → `ready` con ABI ≥ 1, `result` `{a: "1"}`);
  - `python_ready_before_compilation` (codice con `SyntaxError`: prima `ready`, poi `error` `syntax`);
  - `python_check_never_executes_code` (`check` di `http.request("https://x")` al primo livello → solo `ready` e `checked`);
  - `python_syntax_error_line_column` (`IndentationError` riga 2 → `line: 2`, colonna presente);
  - `python_result_conversions` (tabella dei Valori: `True` → `"true"`, `None` → `""`, `1.0` → `"1.0"`, `[1, "à"]` → `[1,"à"]`; `float("nan")`, `object()`, chiave fuori da `outputs`, valore di 4097 byte, chiave sconosciuta nel `dict`, ritorno `5` → `invalid_result`);
  - `python_missing_main` e `python_async_main` (P7: coroutine che ritorna → `result`; che attende un futuro mai risolto → `invalid_result`);
  - `python_vars_are_read_only` (assegnazione a `vars["x"]` → `exception` con `TypeError`);
  - `python_uncaught_exception_message_and_line` (P6: `raise ValueError("no")` a riga 3 → `exception`, «ValueError: no», `line: 3`);
  - `python_allowed_imports_work` (i 14 moduli dei Valori importati e usati una volta ciascuno);
  - `python_disallowed_imports_fail` (`os`, `sys`, `socket`, `subprocess`, `ctypes`, `marshal`, `gc`, `_io`, `_muspell_prelude`, `typing`, `from . import x`, `__import__("os")`, `eval("__import__('os')", {})` → `ImportError` col testo dei Valori, catturati e restituiti);
  - `python_removed_builtins_are_name_errors` (`print`, `open`, `input`, `help`, `breakpoint`, `exit`, `quit`);
  - `python_removed_functions_are_attribute_errors` (`time.sleep`, `time.get_clock_info`);
  - `python_stdlib_survives_the_filter` (§26.1 della spec: ogni funzione pubblica di `time` rimasta con argomenti plausibili, `datetime.now/utcnow/today/astimezone/fromtimestamp/strftime`, `hashlib.new` per ogni nome di `algorithms_available`, `json`, `re`, `base64`, `binascii`, `math`, `struct`; asserzione: `result`, nessuna uscita per segnale);
  - `python_time_is_utc` (`time.localtime().tm_zone == "UTC"`, `datetime.now().astimezone().utcoffset()` zero);
  - `python_cannot_write_stdout_outside_frames` (Review Focus 3);
  - `python_introspection_reaches_no_file` (Review Focus 5, con un file temporaneo del test come bersaglio: contenuto mai restituito);
  - `python_heap_cap_is_64_mib` (lista di 48 MiB → `result`; di 80 MiB → `memory`), `python_realloc_growth_hits_cap`, `python_memory_error_catchable` (catturata, poi `result`);
  - `python_recursion_is_an_exception` (`RecursionError` → `exception`, non segnale);
  - `python_infinite_loop_is_killed` (`while True: pass`, `deadline_ms` 1000: il processo non manda `result`; il test lo uccide al tempo come il server e verifica che sia ancora vivo a 900 ms e morto dopo l'uccisione; con `RLIMIT_CPU` muore da solo entro 3 s se il test non uccide);
  - `python_startup_is_within_budget` (10 corse dello script della §12.1 con risposta HTTP finta: tempo fino alla prima cornice `http` < 250 ms ciascuna; mediana e p95 stampati con `--no-capture` nel log del task);
  - `python_native_modules_are_the_documented_ones` (`sys.builtin_module_names` letto prima della chiusura tramite una corsa di sola sonda del test: uguale ai nativi dei Valori più gli integrati di `rustpython-vm`, elenco fissato nel test);
  - togliere `python_init_is_accepted_until_task_4`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p muspell python::`. Atteso: FAIL.
- [x] **Step 3: Implementare** `py.rs` con l'ordine degli Invarianti; impostazioni dell'interprete della §11.2 della spec; nativi filtrati per nome da `stdlib_module_defs`; import anticipati dei 14 moduli (sotto Landlock); `_lockdown`; `lock_down_and_ready`; compilazione con nome `script`; `vars` come `MappingProxyType` costruito da Rust; `main` e conversione.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando; poi `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p muspell` (JavaScript invariato). Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: interprete Python isolato in muspell (run e check)`
- [x] Step 7: Build musl della release: libm vuota di musl in container-build-release.sh, muspell statico sotto 36 MiB, prova sotto il filtro col binario musl

### Task 5: Libreria Python: `log`, `http`, `exec` (A, dopo il Task 4)

**Files:**
- Create: `muspell/src/py_api.rs` (native P5)
- Modify: `muspell/pylib/_muspell_prelude.py` (`install`, classi `HttpError`, `ExecError`, risposte di sola lettura), `muspell/pylib/MANIFEST`, `muspell/src/py.rs`
- Test: `muspell/tests/it/python.rs`

**Interfaces:**
- Produces: globali dello script `log`, `http`, `exec`, `HttpError`, `ExecError` con le firme della §12.2 della spec.

- [x] **Step 1: Test** (server finto dell'imbracatura):
  - `python_log_lines_and_cap` (51 righe → 50 cornici `log` e una nota; `log.warn` → livello `warn`; testo oltre 500 caratteri tagliato);
  - `python_http_request_frame` (`http.request(url, method="post", headers={"X-A": "1"}, body={"k": 1}, credential="crm", timeout_ms=500)` → cornice `http` con metodo `POST`, `Content-Type: application/json` aggiunto, corpo JSON, credenziale, `timeout_ms` ≤ tempo rimasto);
  - `python_http_response_object` (risposta finta 404 con intestazioni ripetute → `status == 404`, `headers["x-a"] == "1, 2"`, `body`, `json()`; assegnazione a `r.status` → `AttributeError`);
  - `python_http_error_codes` (`err` `not_granted` → `HttpError`, `.code == "not_granted"`, `str(e)` della spec; argomenti sbagliati (`headers=5`, `body=3`, `credential=1`, `timeout_ms=-1`) → `HttpError("invalid_request")` senza cornice);
  - `python_http_limit_counted_in_rust` (11ª richiesta → `limit` senza cornice, anche ridefinendo `http` nel codice);
  - `python_exec_run_frame_and_result` (cornice `exec` con `name`, `args`, `stdin`; risposta finta → oggetto con `exit`, `signal`, `stdout`, `stderr`, `timed_out`, `truncated`; `err` `pending` → `ExecError("pending")`);
  - `python_exec_bad_args_no_frame` (`exec.run(1, [])`, `exec.run("p", "x")`, `exec.run("p", [1])`, `stdin=3` → `ExecError("args")` senza cornice);
  - `python_exec_shadows_builtin` (`exec("1")` → `TypeError`);
  - `python_natives_not_importable` (nessun nome di modulo in `sys.modules` raggiunto per introspezione espone le tre native come attributo; asserzione sul test: le funzioni non hanno `__module__` di un modulo importabile).
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p muspell python::`. Atteso: FAIL.
- [x] **Step 3: Implementare** `py_api.rs` e il prelude; il prelude si compila prima del filtro (Task 4) e `install` si chiama dopo `ready`, prima del codice dello script.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, poi l'intero crate. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: libreria log, http ed exec per gli script Python`

### Task 6: Pannello (B, dopo il Task 2, parallelo ai Task 3-5)

**Files:**
- Modify: `crates/yggdrasil-ui/src/scripts.rs` (`LANGUAGE_PYTHON`, `LANGUAGE_LABEL`, modelli JavaScript e Python, testi del riquadro «Limiti di Python» della §23.2, testi dell'`AlertDialog` di P11), `crates/yggdrasil-ui/src/pages/scripts.rs` (colonna con il `Badge` giusto, `Select` in creazione, `Badge` in modifica, modello per linguaggio, «Libreria» per linguaggio, «Verifica» con il linguaggio), `crates/yggdrasil-ui/src/pages/platform_scripts.rs` (`Badge` del linguaggio nel dettaglio), il dettaglio della corsa che mostra la voce `script` (linguaggio, P8)
- Test: `crates/yggdrasil-server/tests/it/ui_scripts.rs` e `ui_platform_scripts.rs` (rendering SSR delle pagine, come nel pezzo 4)

- [x] **Step 1: Ricognizione** con `codebase-memory-mcp`: `ScriptEditor`, la griglia dell'elenco (`GridColumn` `language`), `ui_script_check`, la pagina delle approvazioni della piattaforma, il dettaglio della corsa.
- [x] **Step 2: Test di rendering**: `list_shows_python_badge`; `new_script_has_language_select` (due opzioni, predefinito JavaScript); `edit_script_language_is_read_only` (nessun `Select`, `Badge` «Python»); `python_library_card_lists_limits` (i 14 moduli, «niente estensioni C», `log.info` al posto di `print`, UTC); `switch_language_with_edited_code_asks` (P11); `approval_detail_shows_language`.
- [x] **Step 3: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server ui_scripts ui_platform_scripts`. Atteso: FAIL.
- [x] **Step 4: Implementare** con i soli componenti dei Global Constraints.
- [x] **Step 5: Eseguire e vedere passare.** Lo stesso comando. Atteso: PASS. Controllo visivo con la demo locale (`run-demo.sh`) se disponibile, annotato nel log.
- [x] **Step 6: fmt e clippy puliti**
- [x] **Step 7: Commit.** `feat(ui): script Python nel pannello`

### Task 7: TUI (B, dopo il Task 6)

**Files:**
- Modify: `crates/yggdrasil-tui/src/ui/scripts.rs` (colonna, campo a scelta «Linguaggio» in creazione, sola lettura in modifica, righe dei limiti di Python nel dettaglio), `crates/yggdrasil-tui/src/ui/script_approvals.rs` (linguaggio nel dettaglio), il dettaglio della corsa (P8)
- Test: `crates/yggdrasil-tui/tests/it/render_scripts_python.rs`

- [x] **Step 1: Test di rendering**: `tui_list_shows_python`, `tui_create_has_language_choice`, `tui_edit_language_read_only`, `tui_python_detail_shows_limits`, `tui_approval_shows_language`, `tui_run_detail_shows_language`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-tui scripts_python`. Atteso: FAIL.
- [x] **Step 3: Implementare** (nessuna operazione nuova in `protocol.rs`: `op_name_is_the_wire_tag_for_every_variant` invariato).
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-tui render_scripts`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat(tui): script Python nella TUI`

### Task 8: Server: servizi, `ServerScripts`, v1 (A, dopo il Task 5 e l'unione di B)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/scripts.rs` (`check` per linguaggio, messaggio di `PATCH` con `language`, audit `script.create` col linguaggio), `crates/yggdrasil-server/src/flows/script_port.rs` (`init.language` dallo script, `ScriptRecord.language`, P10), `crates/yggdrasil-server/src/api_v1/scripts.rs` (enum e descrizione OpenAPI, 422 per `language` sconosciuto), `crates/yggdrasil-server/src/{ui_scripts.rs,ui_platform_scripts.rs,tui_channel/scripts.rs}` (solo il campo, se serve)
- Test: `crates/yggdrasil-server/tests/it/script_python.rs`

- [x] **Step 0: Unione di B** in A (`git merge` locale di `feat/phase5-python-b` se B lavora su un branch proprio, o dei commit di B), giro dei test di UI e TUI dei Task 6-7, rimozione del worktree B.
- [x] **Step 1: Test** (Mongo del pool, `muspell` vero, server HTTP di prova locale):
  - `create_python_script` (201, `language: "python"`, audit con il linguaggio); `unknown_language_is_422`; `patch_language_is_422` (messaggio dei Valori);
  - `check_python_ok_and_syntax_error` (200; 422 «riga R, colonna C: errore di sintassi.»; codice JavaScript dichiarato Python → 422);
  - `python_step_runs_with_python_init` (corsa di un passo con uno script Python: `result`, registro con `language: python`);
  - `python_host_not_granted`, `python_credential_to_its_host` (intestazione nel server di prova), `python_echo_is_masked` (Review Focus 7, tutte le forme della maschera provate in JavaScript), `python_too_large`, `python_slow_response_timeout` (entro `timeout_s` + 0,5 s, gruppo morto);
  - `python_infinite_loop_is_timeout` (codice `timeout`, nessun pid residuo del gruppo);
  - `python_sigabrt_memory_maps_to_memory` (P10: script che esaurisce il tetto in un percorso non fallibile, o stderr finto tramite un `muspell` di prova se il percorso vero non si ottiene in modo stabile: annotare quale) e `javascript_sigabrt_stays_script`;
  - `mixed_languages_share_limiter` (9 corse dello stesso tenant, metà Python e metà JavaScript: la nona attende);
  - `approval_not_shared_across_scripts_with_same_code` (Review Focus 6);
  - `sandbox_view_lists_python_modules`; OpenAPI: `openapi_script_language_enum`.
- [x] **Step 2: Eseguire e vedere fallire.** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server script_python`. Atteso: FAIL.
- [x] **Step 3: Implementare**; togliere il 422 provvisorio del Task 2.
- [x] **Step 4: Eseguire e vedere passare.** Lo stesso comando, più `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh -p yggdrasil-server scripts_ script_port api_v1_scripts openapi`. Atteso: PASS.
- [x] **Step 5: fmt e clippy puliti**
- [x] **Step 6: Commit.** `feat: script Python nel server, nella v1 e nel registro`

### Task 9: Distribuzione: budget e licenza (B, dopo il Task 7)

**Files:**
- Modify: `packaging/container-build-release.sh` (dimensione di `muspell` stampata; uscita con errore oltre 37 748 736 byte, messaggio «muspell supera il budget di 36 MiB»), `packaging/build-release.sh` (`licenses/PSF-LICENSE` da `muspell/pylib/PSF-LICENSE` nella lista ordinata di `tar`), `packaging/install.sh` (verifica e copia di `licenses/` nella cartella della versione), `packaging/install-test.sh` se controlla l'elenco dei file del tarball

- [x] **Step 1: Ricognizione**: dove `build-release.sh` costruisce la lista di `tar` e dove `install.sh` verifica il contenuto del tarball; se una prova d'installazione conta i file.
- [x] **Step 2: Implementare**; `bash -n` sui tre script; `shellcheck` non installato, annotato.
- [x] **Step 3: Prova del budget**: build della release nel worktree B (archivio di Asterisk collegato, `target/site` copiato); dimensione di `muspell` e del tarball annotate nel log del task; prova negativa del controllo con una soglia temporanea abbassata a mano in una copia locale dello script (non nel commit), annotata.
- [x] **Step 4: Commit.** `build: budget di muspell e licenza PSF nel tarball`

### Task 10: Prova end-to-end f5e (A, dopo il Task 8)

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `f5e`, `[f5e]=16c` nelle dipendenze, `f5e` in `known` e nel commento di testa con l'elenco delle sezioni), `packaging/test/sipp/whreceiver.py` (percorsi `/f5e/*`), `packaging/install-test.sh` (`f5d-exec-pulizia` con prefisso, P12)

- [x] **Step 1: Ricognizione.** Rileggere la f5d (aiuti `f5d_v`, `f5d_422`, `v_get`, `f5d_id`, chiamate al DID, lettura del registro e del giornale, installazione di `f5d-prog`, approvazione con `platform_cookie`, pulizia). Scegliere interni, DID e porte liberi (P12) e scriverli nel commento di testa della f5e.
- [x] **Step 2: Scrivere i casi 1-17** della §26.2 della spec con gli aiuti condivisi; per il caso 13 la funzione d'installazione di `f5d-prog` resa riusabile; il caso 14 legge la durata dei passi dal registro e stampa mediana e massimo.
- [x] **Step 3: `bash -n packaging/test/in-container-test.sh`**, `python3 -m py_compile packaging/test/sipp/whreceiver.py`; `shellcheck` non installato, annotato.
- [x] **Step 4: Prova.** Tarball ricostruito come nei Global Constraints, poi `E2E_SECTIONS=f5e` su debian-12 e, finita quella, su alpine-3.22. Poi `E2E_SECTIONS=f5d,f5e` su debian-12 (la f5d non cambia, la pulizia condivisa sì). Atteso: 0 FALLITO.
- [x] **Step 5: Commit.** `test(e2e): sezione f5e per gli script Python`

### Task 11: Suite completa, documenti, merge (da solo, ultimo)

- [x] **Step 1:** `flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/test.lock packaging/dev/test.sh --all` in primo piano. Atteso: tutto verde, nessun test di `muspell`, di `ServerScripts` o di Python saltato.
- [x] **Step 2:** tarball ricostruito (`build-site.sh`, poi `build-release.sh`, entrambi con `YGGDRASIL_SIGNING_KEY`), giri completi di `packaging/install-test.sh` su debian-12 e poi alpine-3.22 (con la 16s se il kernel lo permette). Atteso: 0 FALLITO.
- [x] **Step 3:** revisione finale del branch (con il Review Focus, la §29 della spec, gli Invarianti e P1-P12) e ondata di correzioni.
- [x] **Step 4:** documenti: `docs/progress/STATE.md` (pezzo 5 chiuso, prossima azione pezzo 6), `docs/progress/JOURNAL.md` (voce «Fase 5, pezzo 5» con misure finali di dimensione e avvio, prove, Ruling P1-P12, scostamenti dalla spec, backlog della §31), `docs/roadmap.md` (pezzo 5 chiuso), `docs/mongodb.md` (`language` di `scripts` con `python`, `flow_runs.script.language`), documentazione d'installazione e d'uso (Python negli script: moduli ammessi, limiti, licenza PSF nel tarball); ADR-0008 «Pezzo 5» aggiornata con eventuali scostamenti.
- [x] **Step 5:** merge locale in `develop`, rimozione dei worktree e del branch.
