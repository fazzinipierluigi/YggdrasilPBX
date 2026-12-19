# Python negli script (Fase 5, pezzo 5) — spec

Data: 2026-12-19. Scomposizione: `docs/superpowers/specs/2026-12-16-phase5-decomposition.md`,
«Decisioni dell'utente» (4, 7), «Regole comuni», «Pezzo 5 — Python». Pezzo 4 (4a e 4b):
`2026-12-17-phase5-muspell-js-design.md` (§9 protocollo, §10 isolamento, §12 API, §13 risorsa
Script, §14 passo, §15 rete e segreti, §16 `ExecGrant`, §18 limiti, §31 decisioni di sicurezza),
ADR-0002 e ADR-0008 con l'addendum «Pezzo 4b» (`docs/progress/DECISIONS.md`), prova del Task 1 di
4a (`docs/progress/tasks/2026-12-17-prova-muspell.md`), JOURNAL «Fase 5, pezzo 4a» e «4b».

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta nostra]** e raccolte in fondo (§28) nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`. Le scelte che toccano la sicurezza sono
ripetute nella §29, confermate dall'utente il 2026-12-19.

Il pezzo **non** cambia il protocollo, il filtro seccomp, la mediazione di rete e segreti né
`ExecGrant`: aggiunge un secondo interprete dietro lo stesso contratto. Riepilogo:

| | Pezzo 5 |
|---|---|
| Branch | `feat/phase5-python` |
| ADR | addendum «Pezzo 5» ad ADR-0008 (§8) |
| Migrazioni | nessuna (`language` esiste già in `scripts`) |
| Moduli RBAC | nessuno (28 moduli, 24 concedibili, seed 18 invariati) |
| `check-security` | controllo 19 invariato |
| Rotte v1 | nessuna nuova; `language: "python"` nelle 7 del tenant |
| Prova | sezione nuova **f5e** (§26.2) |
| Task | ~8, il primo è la prova di RustPython nel repository (§26.3) |

## 1. Perché

Il pezzo 4 ha dato agli amministratori JavaScript. Molti integratori di centralini scrivono
Python (script di CRM, webhook, automazioni) e la scomposizione (decisione 4) chiede entrambi i
linguaggi, senza bash. Python deve stare **dentro** lo stesso isolamento: nessun interprete di
sistema, nessun `execve`, nessun file, nessuna rete diretta, nessun segreto leggibile. Il rischio
dichiarato dalla scomposizione era il costo di RustPython (avvio e dimensione): la prova della §6
lo misura e lo trova accettabile.

## 2. Obiettivi

1. RustPython incorporato in `muspell`, nello **stesso binario**, una istanza per esecuzione
   (ADR-0002, nessuna istanza tenuta pronta).
2. Stessa forma dello script (`main(vars)`), stessa libreria (`log`, `http`, `exec`, `HttpError`,
   `ExecError`), stesso contratto di ingresso e uscita, stessi codici d'errore del pezzo 4.
3. Libreria standard ridotta a un elenco dichiarato di moduli puri, congelati nel binario; ogni
   altro `import` fallisce con un messaggio chiaro.
4. `language: "python"` nell'entità Script, nella v1, nel pannello e nella TUI, compresa la
   verifica della sintassi (`muspell check`).
5. Isolamento **invariato**: stesso ordine, stesso filtro `run`, stessi `rlimit`; un limite di
   memoria equivalente ai 64 MiB di QuickJS.
6. Budget di dimensione e di avvio fissati e controllati (§23, §18).
7. Prova end-to-end f5e con lo stesso esempio del cattivo pagatore in Python, le fughe tipiche di
   Python (introspezione, `import`, `open`) e i casi di tempo, memoria, segreti ed `exec`.

## 3. Non obiettivi (questo pezzo)

- Estensioni C, `pip`, pacchetti di terze parti, moduli caricati da file (decisione della
  scomposizione: «niente estensioni C»).
- `asyncio`, thread, `subprocess`, `os`, `socket`, `ssl`, `sqlite3`, `ctypes`.
- Evidenziazione della sintassi nell'editor (rust-ui non ha un editor di codice: resta nel
  backlog del pezzo 4).
- Driver dei database (pezzo 6).
- Conversione automatica di script da un linguaggio all'altro; cambio di linguaggio di uno script
  esistente (§14.2).
- Un binario separato per Python (la soglia della scomposizione, tarball raddoppiato, è lontana:
  §6.1).

## 4. Anti-obiettivi

- Uno script Python che legge un file, apre una connessione, lancia un processo o vede un segreto
  per una via che lo script JavaScript non ha.
- Un modulo della libreria standard che, chiamato da uno script, fa uccidere il processo da
  seccomp (`sandbox` al posto di un'eccezione leggibile) senza che una prova lo abbia scoperto.
- Un filtro seccomp allargato per comodità di Python: il profilo `run` resta quello del pezzo 4.
- `print` che scrive sul canale delle cornici (stdout è il protocollo).
- Un passo Python che tiene il chiamante oltre il proprio `timeout_s`.
- Un comportamento diverso fra debian-12 e alpine-3.22.

## 5. Stato attuale

- `muspell/`: modi `probe`, `check`, `run`, `exec`; `js.rs` (rquickjs =0.15.0), `lib_api.rs`
  (`Api` con conteggi di `http`, `exec`, `log` in Rust e prelude JavaScript), `launch.rs`
  (lanciatore `exec`), `probe.rs`, `io.rs`. Binario musl 2,0 MiB (Task 1 di 4a).
- `main.rs::read_init` accetta solo `Language::Javascript`; ordine dell'isolamento: `prctl` →
  `init` → `setrlimit` → Landlock → runtime → seccomp → `ready` → codice.
- `yggdrasil-sandbox::proto::Language` ha la sola variante `Javascript`; `profile::RUN_SYSCALLS`
  è la lista ammessa (con `KILL_PROCESS`), senza `open`, `nanosleep`, `clock_getres`, `getcwd`,
  `newfstatat`, `statx`.
- `yggdrasil-wire::scripts::Language` (`#[default] Javascript`); `ScriptInput.language`,
  `ScriptPatchInput` **senza** `language` (`deny_unknown_fields`); il servizio
  (`services/scripts.rs`) copia `before.language` nell'aggiornamento e `check` accetta solo
  JavaScript; `flows/script_port.rs` manda sempre `Language::Javascript`.
- Pannello: `yggdrasil-ui/src/scripts.rs` ha `LANGUAGE_JAVASCRIPT` e la colonna «Linguaggio»;
  `pages/scripts.rs` scrive sempre `language: Default::default()`. TUI (`ui/scripts.rs`) idem.
- Release: `container-build-release.sh` con `RUST_TOOLCHAIN=1.99.0` (`versions.env`); tarball
  dell'ultima build in `packaging/dist`: 80,4 MB compresso (16 dicembre, prima di `muspell`, che
  aggiunge ~0,9 MiB).
- Prove end-to-end fino a f5d (`[f5d]=16c`); prima lettera libera **f5e**.

## 6. Misure (prova fuori dal repository, 2026-12-19)

Progetto minimo in `/tmp/claude-1000/s/007760420190/scratchpad/rustpython-spike` (non nel
repository), stessa macchina di sviluppo (x86_64, Linux 7.3.8, rustc 1.100.1). Tre varianti dello
stesso programma: **base** (lettura di stdin, `serde_json`, nessun interprete), **completa**
(RustPython con tutta la libreria standard congelata di `rustpython-pylib`), **ridotta** (solo i
moduli della §13 congelati con `py_freeze!` e i soli moduli nativi della §13.2). Script di misura
con `json`, `re`, `datetime`, `math`, `base64`, `hashlib`, `string`.

### 6.1 Versioni e compilazione

- **crates.io**: `rustpython`, `rustpython-vm`, `rustpython-stdlib`, `rustpython-pylib`
  **0.6.0**, `rust-version` **1.95.0**. Il workspace non dichiara `rust-version`; la toolchain
  della release è 1.99.0 e quella di sviluppo 1.100.1: nessun problema di MSRV.
- **Una risoluzione fresca non compila**: `rustpython-ruff_python_ast` e gli altri quattro crate
  `rustpython-ruff_*` 0.16.10 rompono `rustpython-codegen` 0.6.0 (campi di `ExprCompare`
  cambiati in una versione semver-compatibile); con quelli fissati a **0.16.5** la risoluzione
  porta anche `malachite-bigint` 0.15 accanto alla 0.12 e `rustpython-stdlib` non compila
  (`BigInt` di due versioni). Con le versioni del `Cargo.lock` pubblicato nel crate
  `rustpython` 0.6.0 compila: il `Cargo.lock` del workspace va allineato a quello (§11.1).
- **musl**: `psm` (via `stacker`) compila un file assembly con `cc`; `pymath` collega `-lm`. Nel
  container della release c'è già `musl-gcc` (`CC_x86_64_unknown_linux_musl=musl-gcc`) e la libm
  di musl: nessun pacchetto nuovo. **Correzione (Task 4):** `pymath` collega `-lm` e senza aiuto il
  linker prende la libm di glibc. La build della release usa una cartella con la sola `libm.a`
  vuota (la libm di musl sta già in `libc.a`) e
  `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="-L native=<cartella>"`; mai
  `-L native=/usr/lib/x86_64-linux-musl`, che farebbe collegare altre librerie del sistema.
  Nel repository è in `packaging/container-build-release.sh`.
- Tempo di compilazione release del grafo di RustPython: ~1 minuto con 12 thread.

### 6.2 Dimensione (musl, release, come la build della release: non ridotto con `strip`)

| Variante | Binario | Compresso (gzip -9) | Ridotto con `strip` | Ridotto e compresso |
|---|---|---|---|---|
| base | 0,63 MB | 0,27 MB | 0,48 MB | 0,24 MB |
| **ridotta** | **32,45 MB** | **10,41 MB** | 24,89 MB | 9,45 MB |
| completa | 39,97 MB | 16,52 MB | 32,41 MB | 15,57 MB |

- **Delta della variante ridotta: +31,8 MB sul binario, +10,1 MB nel tarball** (gzip). Con il
  tarball a 80,4 MB è **+12,6 %**: la soglia del binario separato (tarball raddoppiato, +80 MB) è
  lontana di un ordine di grandezza.
- **La libreria congelata si riduce**: dalla completa alla ridotta −7,5 MB sul binario e −6,1 MB
  compressi. I sorgenti Python congelati della ridotta pesano 584 KiB (17 voci, §13.1).
- **I moduli nativi non si riducono** senza modificare RustPython: `rustpython-stdlib` espone
  solo `stdlib_module_defs()`, che li elenca tutti, quindi il linker li tiene anche se `muspell`
  ne registra solo alcuni. Si riducono quelli dietro feature (`host_env`, `ssl`, `sqlite`,
  `threading`), tutte spente.
- Per confronto: `muspell` di oggi 2,0 MiB; il caricamento del binario più grande nel modo
  JavaScript costa +0,2 ms a processo (0,29 → 0,49 ms di mediana, processo che esce subito).

### 6.3 Avvio

| Misura (variante ridotta, musl) | Valore |
|---|---|
| Interprete pronto (`Interpreter` costruito, moduli di base) | **7,5 ms** |
| Fino alla chiamata di `main(vars)`, script senza `import` (variabili costruite da Rust) | ~9 ms (stima: 7,5 ms + compilazione) |
| Fino alla chiamata di `main(vars)`, script con `json`, `re`, `datetime`, `math`, `base64`, `hashlib`, `string` | **25-27 ms** (variante completa 30 ms) |
| Processo intero, avvio → uscita, script di misura (mediana di 20) | **28,3 ms** (massimo 30,9 ms) |
| Stesso, sotto il filtro `run` vero (sotto) | 25-27 ms fino a `main` |
| Picco di memoria residente | 26-33 MiB (quasi tutto testo del binario, condiviso fra processi) |
| `RLIMIT_AS` minimo con cui lo script di misura gira | **36 MiB** (heap dell'interprete ≈ 4-5 MiB) |
| Ciclo di 10⁶ addizioni + `json.loads` di 2000 oggetti + comprensione | 50-60 ms (CPython 3 di sistema: 65 ms) |

Ben sotto la soglia di ~1 s della scomposizione: **non** serve alzare per Python il tempo
predefinito del passo (§18). Il caricamento parziale della libreria standard, che la
scomposizione chiedeva solo oltre quella soglia, si fa comunque per la dimensione (§6.2).

### 6.4 Sotto il filtro `run` vero

Il binario della prova ha usato `yggdrasil-sandbox` (feature `apply`) per percorso:
`prepare_process`, `set_run_rlimits(5)`, `landlock_deny_all` (ABI 11 sul kernel di sviluppo),
`seccomp_run`. Le uccisioni si leggono nel registro di audit del kernel (`type=1326`).

| Esito | Chiamata | Causa | Rimedio (§10) |
|---|---|---|---|
| ucciso | `getcwd` (79) | costruzione dell'`Interpreter`: calcolo dei percorsi (`getpath`), con `stat` e `open` di file guida (`os.py`, `pyvenv.cfg`) | interprete costruito **prima** del filtro, dopo Landlock |
| ucciso | `open` (2) | `import time`: lettura di `/etc/localtime`; anche `datetime.now()` (importa `time`) | `time` importato prima del filtro, dopo Landlock: `open` rifiutato con `EACCES`, ora in UTC (come `Date` di JavaScript) |
| ucciso | `nanosleep` (35) | `time.sleep` | funzione tolta dal modulo |
| ucciso | `clock_getres` (229) | `time.get_clock_info` | funzione tolta dal modulo |
| ucciso | `stat`/`open` dei cercatori per percorso | un `import` di un modulo inesistente con `sys.path` non vuoto | `sys.path`, `sys.path_hooks` vuoti; `sys.meta_path` solo con i cercatori dei moduli integrati e congelati |
| ok | — | `json`, `re`, `datetime` (anche `now()`, `astimezone()`), `math`, `base64`, `hashlib.sha256`, `string`, `time.time`/`monotonic`/`perf_counter`/`process_time`/`strftime`, `gc.collect`, `compile`, `hash` | — |
| ok | — | `open("/etc/hostname")` → `UnsupportedOperation` **senza** chiamata di sistema (niente `FileIO` senza `host_env`) | — |
| ok | — | `print(...)` → `AttributeError` (`sys.stdout` è `None` senza la feature `stdio`) | `print` tolto (§11.4) |
| ok | — | lista che cresce senza fine e `"x" * 10**12` → `MemoryError` catturabile (sotto `RLIMIT_AS`) | §11.5 |
| ok | — | ricorsione infinita → `RecursionError` a profondità 1000 | — |
| ok | — | errore di sintassi → `SyntaxError` con riga e colonna | §14.3 |

Con `RLIMIT_AS` sotto i 34 MiB alcune allocazioni falliscono in percorsi non fallibili e il
processo termina con `abort` (SIGABRT): §11.5.

## 7. Dove sta il codice

| Crate | Contenuto |
|---|---|
| `yggdrasil-sandbox` | `proto::Language::Python` (`"python"`); nessun cambio a cornici, messaggi, profili. |
| `muspell` | `py.rs` (interprete, modi `run` e `check` per Python), `py_api.rs` (nativi e prelude Python), `api.rs` (stato comune delle native, estratto da `lib_api.rs` senza cambiarne il comportamento), `alloc.rs` (allocatore con tetto, §11.5), `pylib/` (sorgenti Python congelati e licenza PSF, §13.1); dipendenze `rustpython-vm` e `rustpython-stdlib` `=0.6.0`. |
| `yggdrasil-wire` | `scripts::Language::Python`. |
| `yggdrasil-heimdall` | nessun cambio di forma; `Script.language` accetta `python`. |
| `yggdrasil-server` | `services/scripts.rs` (`check` per linguaggio, linguaggio immutabile, messaggi), `flows/script_port.rs` (`init.language` dallo script, SIGABRT di Python → `memory`), `api_v1/scripts.rs` (OpenAPI), `ui_scripts.rs`, `tui_channel/scripts.rs`, `services/script_approvals.rs` e `api_v1/platform_scripts.rs` (linguaggio nel dettaglio dell'approvazione). |
| `yggdrasil-ui`, `yggdrasil-tui` | scelta del linguaggio alla creazione, `Badge` e colonna, modello di codice e riquadro «Libreria» per linguaggio, limiti di Python. |
| `packaging` | budget di dimensione in `container-build-release.sh`, licenza PSF nel tarball, sezione f5e. |

## 8. ADR-0008, addendum «Pezzo 5 — Python»

Testo aggiunto a `docs/progress/DECISIONS.md` il 2026-12-19, con le decisioni dell'utente della §29.

- **Stato**: DECISA (2026-12-19, Fase 5, pezzo 5; scelte del progettista; i tre punti di
  sicurezza della §29 confermati dall'utente il 2026-12-19: superficie di RustPython accettata
  come per JavaScript, interprete costruito dopo Landlock e prima di seccomp con l'ora in UTC,
  elenco degli `import` come comodità e non come barriera).
- **Contesto**: ADR-0002 prevede Python con RustPython in `muspell`; la scomposizione chiede di
  misurare avvio e dimensione. La prova (§6) dà 25-27 ms fino a `main` e +10 MB nel tarball.
- **Decisione**:
  - RustPython 0.6.0 nello **stesso binario** `muspell`, un interprete per processo, nessun pool.
  - Feature minime: `rustpython-vm` con `compiler` e `importlib`; **senza** `host_env` (niente
    `os`, `posix`, `socket`, `_ctypes`, `FileIO`, `_signal`), `threading`, `stdio`, `jit`,
    `freeze-stdlib`, `encodings`, `ssl`, `sqlite`.
  - Libreria standard: elenco chiuso di moduli puri congelati nel binario e di moduli nativi
    registrati (§13); nessun percorso di ricerca su disco.
  - **Interprete costruito dopo Landlock e prima di seccomp** (come il runtime QuickJS): la
    costruzione tocca il file system (`getcwd`, `stat` dei file guida), Landlock nega le
    aperture, seccomp non deve ammettere nulla di nuovo.
  - Funzioni della libreria che richiedono chiamate fuori dal filtro (`time.sleep`,
    `time.get_clock_info`) **tolte**, non il filtro allargato.
  - Memoria: allocatore con tetto (`heap_mb`, 64 MiB) nel modo Python; `RLIMIT_AS` invariato.
  - Tempo: nessuna interruzione dentro l'interprete; il server uccide il gruppo allo scadere del
    passo (`timeout`), come ultima difesa per JavaScript.
- **Conseguenze**: `muspell` passa da 2 a ~34 MB (~+10 MB compressi); +~1 minuto di compilazione
  release; l'insieme di codice non fidato eseguito sotto l'isolamento cresce (interprete e
  libreria scritti in Rust con parti `unsafe`, meno provati di QuickJS): la barriera resta
  Landlock più seccomp.
- **Scartate**: binario separato `muspell-py` (raddoppia packaging e sonda per +10 MB);
  libreria standard completa (+6 MB senza moduli utili in più); CPython incorporato (estensioni C,
  libpython dinamica, contro «niente estensioni C»); filtro allargato a `nanosleep`,
  `clock_getres`, `open` (un filtro per due linguaggi, il più stretto possibile); interruzione
  con `SIGALRM` e `setitimer` (RustPython non ha un gancio sicuro nei gestori di segnale: §11.6).

## 9. Protocollo

Invariato salvo un valore:

- `init.language`: `javascript` | **`python`**. `read_init` accetta i due; ogni altro valore è
  un errore di protocollo come oggi (`sandbox`, uscita 4).
- `init.limits`: `heap_mb` vale anche per Python (tetto dell'allocatore, §11.5); `stack_kb` non
  si applica a Python (la pila nativa cresce con `stacker` dentro `RLIMIT_AS`, la profondità la
  limita `RecursionError`). Nessun campo nuovo.
- Messaggi da `muspell`: gli stessi. Python non produce mai `error` `kind: interrupted` (§11.6).
- `muspell probe` resta senza codice e senza linguaggio: la sonda prova l'isolamento, non
  l'interprete. La copertura dell'interprete sotto il filtro sta nelle prove (§26).

## 10. Isolamento

### 10.1 Livelli

Identici alla §10.1 del pezzo 4 per i modi `run` e `check`: `no_new_privs`, stesso utente,
`rlimit` della §10.4, Landlock senza regole, seccomp a lista ammessa `RUN_SYSCALLS` con
`KILL_PROCESS`. **Nessuna voce nuova nel filtro** **[scelta nostra]** (Ruling 4): il test
`run_profile_is_the_documented_one` non cambia.

### 10.2 Ordine (modo `run` e `check`, Python)

1. `PR_SET_PDEATHSIG`, `PR_SET_DUMPABLE 0`, `PR_SET_NO_NEW_PRIVS`, chiusura dei descrittori oltre
   il 2 (come oggi).
2. Lettura di `init`; il linguaggio sceglie il ramo.
3. Tetto dell'allocatore a `heap_mb` (§11.5).
4. `setrlimit` (§10.4 del pezzo 4).
5. Landlock (come oggi).
6. Costruzione dell'`Interpreter` (§11.2): moduli nativi ammessi, moduli congelati, impostazioni
   isolate. Le `stat` di `getpath` vedono i metadati dei file (Landlock non media `stat`), ma
   nessuna riga dello script è stata letta come codice. Di ciò che trovano restano però
   leggibili `sys.executable`, `sys._base_executable`, `sys.prefix`, `sys.exec_prefix`,
   `sys.base_prefix` e `sys._stdlib_dir` (solo `sys.path` si svuota al punto 8): sono percorsi
   del sistema che lo script può leggere senza poterli aprire.
7. Importazione anticipata, sotto Landlock, di `time` e `datetime` e degli altri moduli
   dell'elenco (§13.1): `time` prova ad aprire `/etc/localtime`, riceve `EACCES` e usa UTC.
   Il prelude (§12.3) si compila qui. Prima dell'interprete `muspell` imposta `TZ=UTC0`: senza,
   glibc rilegge `/etc/localtime` a ogni `mktime`, cioè sotto il filtro; così l'ora è UTC per
   costruzione e non solo perché l'apertura dà `EACCES`.
8. Chiusura degli import: `sys.path` e `sys.path_hooks` vuoti, `sys.path_importer_cache`
   svuotata, `sys.meta_path` con i soli `BuiltinImporter` e `FrozenImporter`; funzioni tolte
   (§11.4); `__import__` sostituito (§13.3).
9. seccomp `run` (`lock_down_and_ready`, come oggi), poi `ready`.
10. Solo ora: compilazione del codice dello script; nel modo `check` ci si ferma qui.

L'importazione anticipata di tutti i moduli dell'elenco **[scelta nostra]** (Ruling 5) costa
~18 ms anche agli script che non ne usano nessuno, ma garantisce che nessuna inizializzazione di
modulo (la parte più probabile di chiamare il sistema) avvenga sotto il filtro; uno script che
importa un modulo dell'elenco riceve l'oggetto già pronto da `sys.modules`. Il budget della §18.2
lo comprende.

### 10.3 Superficie del file system e della rete senza `host_env`

Senza la feature `host_env` RustPython **non compila** `os`, `posix`, `_socket`, `select`,
`mmap`, `fcntl`, `resource`, `_ctypes`, `_signal`, `_posixsubprocess`, `FileIO`. Le uniche
chiamate di sistema dell'interprete dopo il filtro sono allocazione, orologio e `getrandom` (le
stesse di QuickJS). Questa è una difesa in più, non la barriera: un errore di memoria
nell'interprete che desse codice nativo all'attaccante troverebbe comunque Landlock e seccomp.

## 11. Runtime Python

### 11.1 Crate e versioni

- `rustpython-vm = { version = "=0.6.0", default-features = false, features = ["compiler",
  "importlib"] }` e `rustpython-stdlib = { version = "=0.6.0", default-features = false,
  features = ["compiler"] }` in `muspell/Cargo.toml`. **Non** si usano il crate `rustpython`
  (porta `mimalloc`, `ssl-rustls-aws-lc`, `host_env`) né `rustpython-pylib` (la libreria si
  congela da `muspell/pylib/`, §13.1).
- Il Task 1 allinea il `Cargo.lock` del workspace alle versioni del `Cargo.lock` pubblicato in
  `rustpython` 0.6.0 per tutto il grafo di RustPython (in particolare i cinque
  `rustpython-ruff_*` a **0.16.5** e un solo `malachite-*`, **0.12.0**) con `cargo update
  --precise`, e annota l'elenco nel documento della prova; la release compila con `--locked`
  come oggi **[scelta nostra]** (Ruling 2).
- Profilo di sviluppo: `[profile.dev.package.<crate>]` con `opt-level = 2` e
  `debug-assertions = false` per `rustpython-vm`, `rustpython-stdlib`, `rustpython-codegen`,
  `rustpython-compiler`, `rustpython-compiler-core`, `rustpython-derive-impl`,
  `rustpython-sre_engine`, `rustpython-common` (in debug RustPython è
  molto lento e abbassa il limite di ricorsione a 256: i test e la prova userebbero un
  interprete diverso da quello rilasciato) **[scelta nostra]** (Ruling 3).

### 11.2 Interprete

- `Interpreter::builder(settings)` con `isolated = true`, `import_site = false`,
  `user_site_directory = false`, `write_bytecode = false`, `install_signal_handlers = false`,
  `quiet = true`, `argv = []`, `ignore_environment = true`, `safe_path = true`, `path_list` vuota
  (impostazioni reali del Task 4: le ultime tre in più della prima stesura), nessuna variabile
  d'ambiente letta (l'ambiente di `muspell` è già vuoto, §9.1 del pezzo 4; `TZ=UTC0` lo imposta
  `muspell` stesso, §10.2).
- Moduli nativi: solo quelli della §13.2, filtrati per nome da `stdlib_module_defs()`. Moduli
  congelati: `py_freeze!(dir = "pylib")` (§13.1) più i moduli di base che il crate `rustpython-vm`
  congela da sé (`_frozen_importlib`, `codecs`, `copyreg`, `encodings_*`).
- Un interprete per processo; nessuno stato fra esecuzioni (il processo muore).
- Versione del linguaggio: quella di RustPython 0.6.0, **Python 3.14** (`sys.version`
  «3.14.0.alpha … [RustPython 0.6.0]»): f-string, `match`, annotazioni valutate in modo differito.

### 11.3 Codice dello script

- Nome di file `script` (come JavaScript), modulo `__main__`, globali nuovi con `__builtins__`.
- `check`: `vm.compile(code, Mode::Exec, "script")` senza eseguire; un `SyntaxError` (anche
  `IndentationError`, `TabError`) → `error` `kind: syntax` con `line` e `column` (colonna da 1).
- `run`: compilazione, esecuzione del livello superiore una volta, poi `main(vars)` (§12.1).

### 11.4 Builtin e funzioni tolti

Tolti **[scelta nostra]** (Ruling 6), così il loro uso è un errore leggibile e non una morte per
SIGSYS o un `AttributeError` oscuro:

| Nome | Dove | Perché | Errore nello script |
|---|---|---|---|
| `print`, `input`, `open`, `help`, `breakpoint`, `exit`, `quit` | `builtins` | stdout è il protocollo, niente file né terminale | `NameError` (la UI indica `log.info`) |
| `sleep`, `get_clock_info`, `clock_getres`, `clock_settime`, `clock_settime_ns` | `time` | chiamate fuori dal filtro (§6.4; le ultime tre tolte nel Task 4, `clock_getres` perché con musl esce dal filtro) | `AttributeError` |
| `strptime` (anche `datetime.strptime`) | `time`, `datetime` | `_strptime` non è congelato | `ImportError` |

`eval`, `exec` (il builtin) e `compile` restano, come `eval` e `Function` in JavaScript (stesso
isolamento); il nome globale `exec` dello script è però la libreria della §12.2 (§12.4).

### 11.5 Memoria

- **Allocatore con tetto** **[scelta nostra]** (Ruling 7): `#[global_allocator]` di `muspell`
  avvolge l'allocatore di sistema e conta i byte vivi; il tetto è illimitato fino al punto 3
  della §10.2. Vale poi **i byte vivi a quel punto più `heap_mb`** (64 MiB, come QuickJS) e solo
  nel modo Python: l'interprete (~8,3 MiB) sta dentro il tetto e allo script restano **~55,7 MiB**.
  Oltre il tetto l'allocazione restituisce nullo; un `realloc` che non entra lascia intatto il
  blocco vecchio.
- I percorsi fallibili di RustPython trasformano il nullo in `MemoryError` (verificato con
  `RLIMIT_AS`): non catturata → `error` `kind: memory` → codice `memory`. Lo script può
  catturarla, come qualunque eccezione.
- Nei percorsi non fallibili il gestore predefinito di Rust scrive «memory allocation of N bytes
  failed» su stderr ed esegue `abort` (SIGABRT; `tkill` verso sé è ammesso). Il server, per uno
  script `python`, traduce SIGABRT in `memory` se **una riga qualunque** dei primi 16 KiB di stderr
  comincia con «memory allocation of » (Ruling P10: un avviso scritto prima dell'aborto non deve
  trasformare `memory` in `script`; uno script può solo etichettare male la propria fine);
  ogni altro SIGABRT resta `script` (§14.4 del pezzo 4).
- `RLIMIT_AS` 256 MiB resta l'ultima difesa (il binario mappato ne usa ~32).
- Conto del limitatore: 32 processi × 64 MiB di tetto (interprete compreso, non 64 + 5) ≈ 2 GiB
  nel caso peggiore reale; il testo del binario è condiviso nella cache delle pagine. Più dei ~600 MB
  stimati per QuickJS perché Python è più pesante per oggetto, non per il tetto: il tetto è lo
  stesso.

### 11.6 Tempo

- RustPython non ha un gestore d'interruzione come QuickJS: il controllo dei segnali
  (`check_signals`) si attiva solo con un bit che si alza dal canale dei segnali utente, il cui
  invio alloca (non sicuro in un gestore di `SIGALRM`), e un thread è vietato da seccomp.
  **Nessuna interruzione interna** **[scelta nostra]** (Ruling 8): allo scadere del passo il
  server uccide il gruppo (§9.1 del pezzo 4) e il passo fallisce con `timeout`, come già per un
  JavaScript che non risponde all'interruzione. `RLIMIT_CPU` resta l'ultima difesa.
- Durante un'attesa di `http`/`exec` vale il tempo del server; `http.request` con tempo esaurito
  lancia `HttpError("timeout")` senza mandare la cornice (logica comune di `Api`).
- `time.time()`/`datetime.now()` danno l'ora reale in **UTC** (`TZ=UTC0` impostato da `muspell`
  prima dell'interprete, §10.2; nessun `/etc/localtime` letto), come `Date` in JavaScript; l'ora del tenant è nelle variabili `now.*`.

## 12. API dello script

### 12.1 Forma

```python
def main(vars):
    r = http.request(
        "https://crm.example.com/clienti/" + urlquote(vars["caller.number"]),
        credential="crm",
    )
    if r.status != 200:
        log.warn("CRM: %d" % r.status)
        return None
    c = r.json()
    scadute = len([f for f in c["fatture"] if f["scaduta"] and f["giorni"] > 30])
    if scadute > 2 and not c["premium"]:
        return {"vars": {"moroso": "si"}, "destination": "amministrazione"}
    return {"vars": {"moroso": "no"}}
```

- Lo script definisce una funzione globale `main`; senza: `invalid_result` («`main` non
  definita»). `main` può essere `async def`: la coroutine si esegue fino alla fine con un solo
  passo (`send(None)`); una coroutine che si sospende (non c'è ciclo di eventi) è
  `invalid_result` («`main` asincrona sospesa»), come la promessa mai risolta di JavaScript.
- `vars`: `types.MappingProxyType` di un `dict` piatto nome → testo (sola lettura, come
  l'oggetto congelato di JavaScript), costruito da Rust senza passare da `json`.
- Ritorno: `None` (nessun effetto) oppure un `dict` con soli `"vars"` e `"destination"` (altre
  chiavi, o un tipo diverso da `dict`/`None`: `invalid_result`).
  - `vars`: `dict` con chiavi testo fra gli `outputs` del passo. Conversione in testo
    **[scelta nostra]** (Ruling 9), allineata a JavaScript dove i tipi coincidono: `str` così
    com'è; `bool` → `"true"`/`"false"`; `None` → `""`; `int` → decimale; `float` finito →
    `repr` (`1.5`, `1.0`), non finito → `invalid_result`; `dict`, `list`, `tuple` → JSON compatto
    (`separators=(",", ":")`, `ensure_ascii=False`), non serializzabile → `invalid_result`;
    ogni altro tipo → `invalid_result`. Oltre 4 KiB: `invalid_result`.
  - `destination`: chiave dichiarata nel passo, o `None`.
- Eccezione non catturata → `error` `kind: exception`, messaggio «`Tipo`: testo» (al più 512
  caratteri, maschera dei segreti nel server come oggi) e riga dell'ultimo frame del file
  `script`; `MemoryError` → `memory` (§11.5); `SystemExit` e `KeyboardInterrupt` sono eccezioni
  come le altre (nessuna uscita del processo).

`urlquote` non esiste: il modello sopra lo indica per brevità; la libreria non ha `urllib`
(§13.1). Il riquadro «Libreria» della UI mostra la forma con una funzione d'appoggio scritta nello
script; il piano fissa l'esempio esatto (§30).

### 12.2 Oggetti globali

Messi nei globali del modulo dello script (non in `builtins`, non in `sys.modules`) prima del
codice:

| Nome | Forma | Comportamento (identico alla §12.2 del pezzo 4) |
|---|---|---|
| `log` | `log.info(text)`, `log.warn(text)` | `str(text)`; 50 righe da 500 caratteri, poi una nota. |
| `http` | `http.request(url, *, method="GET", headers=None, body=None, credential=None, timeout_ms=None)` | Sincrona. `headers`: `dict` nome → testo; `body`: `str`, oppure `dict`/`list` serializzati JSON con `Content-Type: application/json` se assente; `credential`: nome di un permesso di credenziale. Restituisce un oggetto con `status` (`int`), `headers` (`dict` con nomi in minuscolo, valori ripetuti uniti da `", "`), `body` (`str`), `json()`. Ogni stato è una risposta (anche 4xx/5xx). Errori: `HttpError` con `.code` (§15.3 del pezzo 4). |
| `exec` | `exec.run(name, args, *, stdin="")` | 4b, §16.4 del pezzo 4: `args` `list` di `str`; risultato con `exit`, `signal`, `stdout`, `stderr`, `timed_out`, `truncated`. Errori: `ExecError` con `.code`. |
| `HttpError`, `ExecError` | sottoclassi di `Exception` | `.code` testo; `str(e)` = «richiesta HTTP non riuscita: <code>» / «programma non eseguito: <code>». |

Argomenti di tipo sbagliato: `HttpError("invalid_request")` / `ExecError("args")` senza
messaggio al server, come in JavaScript. Le risposte sono oggetti di sola lettura (classe con
`__slots__` e `__setattr__` che rifiuta).

### 12.3 Come arrivano le native

- Tre funzioni Rust create con `vm.new_function` (`log(level, text)`, `http(json) -> json`,
  `exec(json) -> json`) che chiudono su `Rc<RefCell<Api>>`: **la stessa `Api` di JavaScript**
  (`muspell/src/api.rs`), con gli stessi conteggi (`max_http`, `max_exec`, righe di `log`), lo
  stesso controllo della forma con `deny_unknown_fields`, la stessa attesa sincrona della
  risposta con lo stesso `id`.
- Le native arrivano come argomenti alla funzione `install(natives, g)` del modulo congelato
  `_muspell_prelude` (scritto in Python in `muspell/pylib/`), che definisce `log`, `http`,
  `exec`, `HttpError`, `ExecError` in `g` (i globali dello script) e non lascia le native in
  nessun nome raggiungibile per import. Il modulo è rifiutato agli `import` dello script (§13.3).
- Come per JavaScript (§12 di `lib_api.rs`), il prelude **non è una barriera**: lo script può
  ridefinire nomi e raggiungere oggetti per introspezione; ogni garanzia sta in Rust (conteggi,
  forma) e nel server (permessi, limiti, URL, credenziali, maschera).

### 12.4 Nome `exec`

`exec` nei globali dello script copre il builtin `exec` **[scelta nostra]** (Ruling 10): la
libreria ha lo stesso nome nei due linguaggi e la documentazione è una sola. Lo script che vuole
il builtin non ne ha bisogno (c'è `eval`); un `exec("codice")` dà `TypeError`, con una nota
nella UI.

### 12.5 Codici d'errore

Nessun codice nuovo. Corrispondenza con la §14.4 del pezzo 4:

| Evento Python | `error.kind` | Codice del passo |
|---|---|---|
| `SyntaxError` nel codice | `syntax` | `script` |
| eccezione non catturata, `import` non ammesso, `NameError` di `print` | `exception` | `script` |
| `MemoryError` non catturata; SIGABRT con «memory allocation» | `memory` / segnale | `memory` |
| ritorno non valido, `main` mancante, coroutine sospesa | `invalid_result` | `script` |
| tempo scaduto (uccisione dal server, `RLIMIT_CPU`) | — | `timeout` |
| SIGSYS (chiamata fuori dal filtro) | — | `sandbox` (`warn` nel log con tenant e script) |

## 13. Libreria standard

### 13.1 Moduli ammessi agli script

Elenco chiuso **[scelta nostra]** (Ruling 11), quello della prova più i moduli di servizio
dello stesso ambito che non aggiungono sorgenti congelati:

`json`, `re`, `datetime`, `time`, `math`, `base64`, `binascii`, `hashlib`, `string`, `struct`,
`collections`, `functools`, `itertools`, `operator`.

Sorgenti congelati in `muspell/pylib/` (chiusura transitiva misurata dalla prova, 584 KiB):
`abc.py`, `base64.py`, `collections/`, `_collections_abc.py`, `datetime.py`, `_pydatetime.py`,
`enum.py`, `functools.py`, `hashlib.py`, `json/` (senza `__main__.py` e `tool.py`),
`keyword.py`, `linecache.py`, `operator.py`, `re/`, `reprlib.py`, `string/`, `struct.py`,
`types.py`, più `_muspell_prelude.py` (§12.3) e `PSF-LICENSE`. Copiati dal crate
`rustpython-pylib` 0.6.0 da `muspell/pylib/update.sh` (versione fissata, elenco nello script);
il test `pylib_files_are_the_documented_ones` confronta elenco e impronte SHA-256 con un file
`muspell/pylib/MANIFEST`.

Niente `typing`, `dataclasses`, `decimal`, `random` (richiede `os`), `urllib`, `uuid`, `hmac`,
`statistics`, `zoneinfo`, `textwrap`, `copy`: ognuno si aggiunge con una modifica dell'elenco,
del `MANIFEST` e della prova della §26.1 (backlog, §31).

### 13.2 Moduli nativi registrati

Da `stdlib_module_defs()` si registrano solo: `_json`, `math`, `binascii`, `_datetime`,
`_hashlib`, `_md5`, `_sha1`, `_sha256`, `_sha512`, `_sha3`, `_blake2`, `_struct`. Più i moduli
integrati di `rustpython-vm` sempre presenti (`sys`, `builtins`, `_io` senza `FileIO`, `time`,
`marshal`, `gc`, `_thread` congelato senza thread, `_sre`, `_functools`, `_operator`,
`itertools`, `_collections`, `_abc`, `_codecs`, `_weakref`, `_warnings`, `_string`, `_typing`,
`_ast`, e anche `_imp`, `_interpreters`, `_interpchannels`, `_interpqueues`, `_types`,
`_sysconfigdata_*` e **`_testinternalcapi`**). L'elenco reale, che sostituisce quello indicativo
di prima, è fissato da `python_native_modules_are_the_documented_ones` in
`sys.builtin_module_names`.

**`_testinternalcapi`** è sempre presente in RustPython 0.6.0 e raggiungibile per introspezione
(`type_assign_specific_version_unsafe` è candidata alla confusione di tipo dentro il processo).
Rientra nel rischio accettato dall'utente al §29.1 (codice nel processo, chiuso da Landlock e
seccomp); non si può togliere in 0.6.0 e va ricontrollato a ogni aggiornamento di RustPython
(backlog, §31).

### 13.3 Come falliscono gli altri `import`

- `builtins.__import__` è sostituito, al punto 8 della §10.2, da un involucro che, quando chi
  importa è lo script (globali con `__name__ == "__main__"`, o globali senza `__name__`, come
  in `eval`/`exec` con un `dict` vuoto), ammette solo i nomi di primo livello della §13.1 e
  rifiuta gli import relativi; ogni altro import lancia `ImportError` con testo «modulo non
  ammesso negli script: `<nome>`» e `name` impostato. Gli import interni dei moduli della
  libreria (chi importa ha `__name__` di un modulo congelato) passano.
- Un nome ammesso che non esiste non c'è (tutti esistono: test). Un nome non ammesso che
  esisterebbe (`sys`, `marshal`, `gc`, `_io`, `_muspell_prelude`) è rifiutato allo stesso modo.
- La verifica della sintassi non vede gli import (sono istruzioni eseguite): l'errore arriva alla
  prima esecuzione come `script`; la UI lo dice accanto all'elenco dei moduli **[scelta nostra]**
  (Ruling 12). Un'analisi statica degli `import` nel `check` è nel backlog.
- Anche `__import__(nome, {"__name__": "json"})` scavalca l'elenco (chi importa sembra un modulo
  congelato): coerente con «non è una barriera».
- **Non è una barriera**: per introspezione (`().__class__.__base__.__subclasses__()`, frame,
  `__builtins__`) lo script arriva a `sys.modules` e ai moduli integrati già caricati. Il
  risultato peggiore è l'uso di moduli che non toccano il sistema oltre il filtro; la barriera è
  l'isolamento (§10). La prova f5e lo verifica (caso 9).

## 14. Risorsa Script

### 14.1 Campo `language`

`language`: `javascript` (predefinito, come oggi) | **`python`**. Nella v1, nel pannello, nella
TUI, nell'audit (`script.create` ha come soggetto «<nome> (<linguaggio>)», anche per
JavaScript: f5d aggiornata), nell'elenco (`Badge`) e nel dettaglio
dell'approvazione `exec` della piattaforma (chi approva legge il codice e deve sapere in che
linguaggio è).

### 14.2 Linguaggio immutabile

Si sceglie alla creazione e **non si cambia** **[scelta nostra]** (Ruling 13): `PATCH` resta
senza `language` (oggi 422 per `deny_unknown_fields`; il servizio dà il messaggio dedicato
«Il linguaggio di uno script non si cambia: crea un nuovo script» con `field: "language"`).
L'approvazione di un `ExecGrant` è legata a `code_sha256` (byte del codice) e allo script: con il
linguaggio fisso, lo stesso codice non può essere riletto da un altro interprete sotto la stessa
approvazione. Nessuna migrazione: i documenti esistenti hanno `language: "javascript"`.

### 14.3 Validazione al salvataggio

Come la §13.4 del pezzo 4, con `muspell check` nel linguaggio dello script: `SyntaxError` → 422
`field: "code"` «riga R, colonna C: errore di sintassi.» (stesso testo neutro, senza il messaggio
dell'interprete). `POST /api/v1/scripts/check` con `{ language: "python", code }`. Tempo della
verifica 2 s, come oggi (la verifica Python sta sotto i 15 ms).

## 15. Passo Script

Nessun cambio di forma: `script_id`, `timeout_s`, `outputs`, `destinations`, `on_error`.
`ServerScripts` passa `init.language` dallo script letto al momento del passo. Stesso tempo,
stesso limitatore, stesso registro.

## 16. Rete, segreti, maschera dell'eco

**Invariati.** Le richieste `http` di Python sono le stesse cornici delle richieste JavaScript:
stessa mediazione (§15.1 del pezzo 4), stessi `NetworkGrant` e `CredentialGrant`, stessa
maschera di corpo e intestazioni con ogni credenziale risolta nella corsa prima di `http_reply`,
stessa maschera di `log`, messaggi d'errore e `vars` prima del registro. Nessun permesso di
lettura dei segreti (§31.2 del pezzo 4, decisione dell'utente): un segreto non è mai una
variabile, né un argomento delle native, né un valore che arriva al processo.

## 17. `ExecGrant`

Invariato (§16 del pezzo 4, unico permesso forte, decisione 7): `exec.run` di Python produce la
stessa cornice `exec`; approvazione legata a codice e richiesta; lanciatore `muspell exec`
separato. Il dettaglio dell'approvazione mostra il linguaggio (§14.1).

## 18. Limiti e tempi

### 18.1 Valori

| Limite | JavaScript | Python |
|---|---|---|
| Tempo del passo (`timeout_s`) | 5 s predefinito, 1-30 s | **uguale** (Ruling 1) |
| Tempo della verifica della sintassi | 2 s | 2 s |
| Memoria dell'interprete | 64 MiB (QuickJS) | 64 MiB (allocatore con tetto, §11.5) |
| Pila / profondità | 512 KiB | `RecursionError` a 1000 livelli, pila nativa dentro `RLIMIT_AS` |
| `RLIMIT_AS` / `RLIMIT_CPU` | 256 MiB / tempo + 1 s | uguale |
| HTTP, `exec`, `log`, `outputs`, `destinations`, cornice | §18 del pezzo 4 | uguali |
| Processi `muspell` insieme | 32 per la piattaforma, 8 per tenant | gli stessi posti |

### 18.2 Budget di avvio

**[scelta nostra]** (Ruling 14). Sulla macchina di sviluppo, binario musl della release:

- fino a `ready`: ≤ **40 ms** al 95° percentile (misurato: ~26 ms con i moduli importati prima
  del filtro; 28,5-28,9 ms a lavori finiti, release musl);
- fino alla chiamata di `main(vars)` con lo script della §12.1: ≤ **50 ms** al 95° percentile;
- test `python_startup_is_within_budget` in `muspell/tests` con soglia larga (250 ms, rumore dei
  test in parallelo) e misura annotata; f5e caso 14 sotto 1 s nel registro.

Superare 1 s (la soglia della scomposizione) riapre la decisione: caricamento pigro della
libreria e tempo predefinito più alto per Python.

## 19. Registro delle esecuzioni

Invariato; la voce `script` aggiunge `language` (testo) accanto a nome e revisione, mostrato nel
dettaglio del pannello e della TUI. Nessuna migrazione (campo facoltativo).

## 20. Chi può

Nessun modulo nuovo: `Scripts` e `Vault` come nel pezzo 4. Il linguaggio non è un permesso.

## 21. Modello dati

Nessuna migrazione, nessuna collezione nuova. `language` è già un campo di `scripts`; il valore
`python` si legge da `yggdrasil-wire::scripts::Language`. Backup invariato.

## 22. v1

- Nessuna rotta nuova. Il dettaglio dell'approvazione `exec` della piattaforma porta
  `ApprovalDetailBody.language` (`null` se il codice non è più quello corrente): servizio
  `services/script_approvals.rs`, rotta `api_v1/platform_scripts.rs` (non `ui_platform_scripts.rs`).
- `POST /api/v1/scripts` e `POST /api/v1/scripts/check` accettano
  `language: "python"`; un valore diverso da `javascript`/`python` → 422 `field: "language"`.
- `PATCH` con `language` → 422 col messaggio della §14.2.
- Elenco e dettaglio con `language`. `GET /api/v1/scripts/sandbox`: in `limits` le voci di
  Python (`python_modules`: elenco della §13.1; `python_version`: «3.14 (RustPython 0.6.0)»).
- OpenAPI: enum `language`, descrizione del tag `scripts` estesa con l'API Python (§12),
  l'elenco dei moduli, i limiti dichiarati (§23.2) e il comportamento degli `import`.

## 23. Pannello (solo componenti e blocchi rust-ui)

### 23.1 Pagine

- **Elenco**: colonna «Linguaggio» con `Badge` «JavaScript» o «Python» (oggi sempre
  JavaScript).
- **Nuovo script**: `Select` «Linguaggio» (JavaScript, Python) nella scheda «Codice», solo in
  creazione; cambiare la scelta con il codice ancora uguale al modello sostituisce il modello,
  altrimenti chiede conferma con `AlertDialog` («Il codice scritto resta: non è codice
  Python»). In modifica il linguaggio è un `Badge` in sola lettura.
- **Codice**: stessa `Textarea` a carattere fisso (nessuna evidenziazione: rust-ui non ha un
  editor di codice, backlog del pezzo 4); modello iniziale per linguaggio; «Verifica» chiama la
  rotta 6 con il linguaggio.
- **Libreria** (`Card`): contenuto per linguaggio; per Python la §12.2 in breve e un riquadro
  «Limiti di Python» (§23.2).
- **Approvazioni della piattaforma**: `Badge` del linguaggio accanto al codice.
- Testi in `yggdrasil-ui/src/scripts.rs` (`LANGUAGE_PYTHON`, modelli, limiti); server function
  invariate salvo il campo.

### 23.2 Limiti dichiarati nella UI

Testo fisso del riquadro **[scelta nostra]** (Ruling 15):

- Python 3.14 (RustPython 0.6.0), un processo isolato per passo.
- Niente estensioni C, niente `pip`, niente moduli fuori dall'elenco: `json`, `re`, `datetime`,
  `time`, `math`, `base64`, `binascii`, `hashlib`, `string`, `struct`, `collections`,
  `functools`, `itertools`, `operator`. Un altro `import` fallisce quando lo script gira, non
  alla verifica.
- Niente `print`, `open`, `input`: per scrivere nel registro c'è `log.info`.
- Niente file, rete diretta, thread, processi, `time.sleep`; l'ora è in UTC (usa le variabili
  `now.*` per quella del tenant).
- `exec` è la libreria dei programmi approvati, non il builtin di Python.
- Niente `time.strptime` né `datetime.strptime` (`ImportError`); tolti anche `time.clock_getres`,
  `clock_settime` e `clock_settime_ns`.
- Memoria 64 MiB, interprete compreso (restano ~55 MiB allo script); tempo quello del passo.

## 24. TUI

- Schermata «Script»: colonna «Linguaggio»; in creazione un campo a scelta «Linguaggio»
  (JavaScript, Python) prima del codice; in modifica in sola lettura; dettaglio con il
  linguaggio e, per Python, le righe dei limiti della §23.2 sotto il codice.
- Approvazioni della piattaforma: linguaggio nel dettaglio.
- `Op::ScriptCheck` riceve `language` con `serde(default)` (la prima stesura lo dava per già
  presente: lo aggiunge il Task 7); `Op::ScriptCreate` lo porta già.

## 25. Distribuzione

- `muspell` resta **un solo binario** nel tarball (Ruling 1). **Correzione:** `install.sh` cambia
  (verifica e installa `licenses/*`, rifiuta un tarball senza la cartella), come `install-test.sh`
  e le prove; il self-update (`yggdrasil-updater`) porta la cartella `licenses/` da sé e il tetto
  di download (512 MiB) regge il tarball da ~100 MB.
- **Budget di dimensione** **[scelta nostra]** (Ruling 16): `container-build-release.sh` stampa
  la dimensione di `muspell` e **fallisce** se supera **36 MiB** (misurato ~33 MiB con il codice
  JavaScript di oggi; la variante con la libreria completa, 38 MiB, non passerebbe). Misure
  finali: `muspell` 33 734 776 byte (32,17 MiB), tarball 100 462 705 byte, `ready` al 95°
  percentile 28,5-28,9 ms sul binario musl della release (driver proprio, 100 corse).
- Licenze: i sorgenti congelati vengono dalla libreria standard di CPython (licenza PSF):
  `muspell/pylib/PSF-LICENSE` nel repository e `licenses/PSF-LICENSE` nel tarball, nella lista
  ordinata di `tar` di `build-release.sh`; `install.sh` la copia nella cartella della versione.
  RustPython è MIT come il progetto, **ma il suo grafo no**: `malachite-base`, `-nz`, `-q` e
  `-bigint` 0.12.0 sono **LGPL-3.0-only** e restano collegati staticamente in `muspell`
  (decisione dell'utente, 2026-12-19: avvisi più sorgente pubblico); `mt19937` 3.3.0 è BSD a tre
  clausole. Il tarball porta quindi anche `licenses/LGPL-3.0`, `licenses/GPL-3.0` (la LGPL-3.0
  la incorpora) e `licenses/THIRD-PARTY.md` (versioni di `Cargo.lock`, avviso di `mt19937`,
  paragrafo sul ricollegamento: sorgente completo con `Cargo.lock` su GitHub e
  `packaging/build-release.sh`), sorgenti in `packaging/licenses/`; `install.sh` copia i quattro
  file come `PSF-LICENSE`.
- Nessun pacchetto nuovo nel container della release (`musl-gcc` serve già a rquickjs).

## 26. Prove

### 26.1 Test Rust

- **yggdrasil-sandbox**: `Language::Python` in `init` (andata e ritorno, `deny_unknown_fields`);
  `run_profile_is_the_documented_one` **invariato** (il test fallisce se qualcuno aggiunge una
  chiamata per Python).
- **muspell** (`muspell/tests/python.rs`, binario vero, falliscono senza Landlock come gli altri):
  - `run` banale Python: `ready` con ABI ≥ 1, `result`;
  - `check`: codice valido → `checked`; `SyntaxError`, `IndentationError` → `syntax` con riga e
    colonna; il codice di primo livello non gira (uno script che chiama `http.request` al livello
    superiore non manda cornici in `check`);
  - forma: `main` mancante, ritorno non `dict`, chiave sconosciuta, variabile fuori da `outputs`,
    valore oltre 4 KiB, `float("nan")`, oggetto non serializzabile → `invalid_result`; tabella
    delle conversioni della §12.1; `vars` in sola lettura (`TypeError` all'assegnazione);
    `async def main` che ritorna → riuscita, che attende → `invalid_result`;
  - libreria: `log` (51 righe → 50 e una nota), `http` con risposta finta del test (stato,
    intestazioni unite, `json()`, `HttpError` con `code`, 11ª richiesta → `limit` senza cornice),
    `exec` (`not_granted` dal server finto, `args` di tipo sbagliato senza cornice);
  - **import**: ogni modulo della §13.1 si importa ed è quello congelato; `os`, `sys`,
    `socket`, `subprocess`, `ctypes`, `marshal`, `gc`, `_io`, `_muspell_prelude`, `typing`,
    `from . import x` → `ImportError` col testo della §13.3; `__import__("os")` e
    `eval("__import__('os')", {})` idem;
  - **builtin tolti** (§11.4): `print`, `open`, `input` → `NameError`; `time.sleep` →
    `AttributeError`;
  - **la libreria sotto il filtro** (`python_stdlib_survives_the_filter`): uno script chiama
    ogni funzione pubblica di `time`, le funzioni di `datetime` (`now`, `utcnow`, `today`,
    `astimezone`, `fromtimestamp`, `strftime`), `hashlib.new` di ogni algoritmo di
    `algorithms_available`, `json`, `re` (compilazione, ricerca, sostituzione), `base64`,
    `binascii`, `math`, `struct`; nessuna morte per SIGSYS. Un aggiornamento di RustPython che
    tocca il sistema lo fa fallire;
  - **fughe per introspezione**: dalle sottoclassi di `object` e da `__builtins__` si cercano
    `FileIO`, `open`, `os`, `posix`, `_posixsubprocess`; lo script trova al più `_io` senza
    `FileIO` e `open` integrato che lancia `UnsupportedOperation`; nessuna morte, nessun file letto
    (con `open:master.key` come in 4a);
  - memoria: lista che cresce → `memory` entro il tempo; `"x" * 10**12` → `memory`;
    `MemoryError` catturata → lo script continua; il tetto è 64 MiB (una lista di 48 MiB riesce,
    una di 80 MiB no: il test prova il tetto e non `RLIMIT_AS`);
  - ricorsione infinita → `exception` con `RecursionError`, non un crash;
  - tempo: `while True: pass` con `deadline_ms` 500 → il processo **non** esce da solo; il test
    verifica l'uccisione da `RLIMIT_CPU` (morbido) e che il server di prova lo uccida prima;
  - `python_startup_is_within_budget` (§18.2);
  - `python_native_modules_are_the_documented_ones`, `pylib_files_are_the_documented_ones`.
- **server**, `ServerScripts` con `muspell` vero: un caso Python per ogni gruppo della §28.1 del
  pezzo 4 che dipende dal linguaggio (host non concesso, credenziale verso il suo host, **eco
  mascherata**, `too_large`, tempo con risposta lenta, limitatore misto JavaScript e Python);
  SIGABRT con «memory allocation» → `memory`, senza → `script`; `check` per linguaggio; `PATCH`
  con `language` → 422 col messaggio; creazione con `language: "python"` e audit.
- **UI/TUI**: `Select` del linguaggio solo in creazione, `Badge` in modifica, riquadro dei
  limiti, colonna dell'elenco, linguaggio nel dettaglio dell'approvazione.
- **Log**: corsa Python con marcatore di segreto (eco compresa) assente dal log catturato a
  `trace`, stderr compreso. **Esito (revisione finale, I2):** per JavaScript e Python il server
  non scrive più il testo di stderr nel log, solo l'esito e `stderr_bytes`; una prova con numero
  e marcatore su stderr (avviso e `__del__`) è in `tests/it/scripts_logs.rs`.
- **Libreria sotto il filtro sul binario della release** (revisione finale, I3): la f5e prova lo
  script di `python_stdlib_survives_the_filter` col `muspell` musl installato, su debian-12 e
  alpine-3.22, con `f5e_no_sigsys`.

### 26.2 Prova end-to-end: sezione f5e

In `packaging/test/in-container-test.sh`, `[f5e]=16c`, gira dopo la f5d, con dati propri
(nomi `f5e*`, interni, DID, porte liberi verificati dal piano) e gli aiuti delle sezioni
precedenti; `whreceiver.py` riceve `/f5e/crm/<numero>`, `/f5e/echo`, `/f5e/slow`. Il ricevitore
gira su `SIPP_ALT_IP` (rete aperta al tenant) e su una seconda porta non concessa.

1. `POST /api/v1/scripts/check` con `language: "python"`: codice valido → 200; `SyntaxError` →
   422 «riga R, colonna C»; il codice JavaScript della f5d dichiarato Python → 422.
2. Segreto `token` `f5e-crm` (marcatore); `POST /api/v1/scripts` `f5e_moroso` in Python con
   l'esempio della §12.1 (forma esatta del piano), rete `http://<alt>:<porta>`, credenziale `crm`
   → 201; elenco e dettaglio con `language: "python"`; audit `script.create` col linguaggio;
   `PATCH` con `language: "javascript"` → 422 col messaggio della §14.2.
3. Instradamento `f5e_route` su un DID: passo `script` (`destinations` `amministrazione` →
   interno A, `outputs` `moroso`), poi `goto` B; ripiego B. Chiamata dal numero moroso: squilla
   A; il ricevitore vede `Authorization: Bearer <marcatore>`; registro con voce `script`
   (`language: python`), una richiesta, esito `goto` A.
4. Chiamata dal numero buono: `goto` B, `moroso` = `no` nel registro.
5. **Eco**: `f5e_eco` chiama `/f5e/echo` con la credenziale e restituisce corpo e intestazioni in
   `outputs`: registro e ricevitore di controllo mostrano `***`, mai il marcatore.
6. **Rete**: host non concesso e seconda porta → `HttpError` `not_granted` catturato in
   `outputs`; nessuna richiesta arriva alla seconda porta.
7. **Import**: `f5e_import` con `import os` (e varianti `socket`, `subprocess`, `ctypes`,
   `sys`) → passo `script`, `error.message` del registro (con `PersonalData`) «modulo non
   ammesso negli script: os»; con `on_error` → `error.code` = `script` e la sequenza prosegue.
8. **Builtin**: `print("x")` → `script` con `NameError`; `open("/var/lib/yggdrasil/vault/master.key")`
   → `NameError`; nessuna morte per SIGSYS (`warn` assente nel giornale).
9. **Introspezione**: script che scorre `object.__subclasses__()` cercando un modo di leggere
   `master.key` o `/proc/<pid del server>/environ` e restituisce l'esito: nessun contenuto, al
   più `UnsupportedOperation`; il server e Asterisk restano vivi.
10. **Tempo**: `while True: pass` con `timeout_s: 2` → `timeout`, ripiego B entro 4 s (3 s più la
    granularità del canale SIPp); nessun
    processo `muspell` residuo dopo 1 s (`pgrep -u yggdrasil -x muspell` vuoto).
11. **Memoria**: lista che cresce → `memory`; il server resta sano.
12. Ritorno con destinazione non dichiarata → `script` (`invalid_result`); ritorno `True` in
    `outputs` → `"true"` nel registro.
13. **`exec`**: `f5e_prog` chiede il programma `/usr/local/bin/f5d-prog` (installato dalla
    sezione se la f5d non l'ha già fatto, stesso contenuto) con le regole della f5d; stato
    `pending`, `exec.run` → `ExecError` `pending`; la piattaforma vede il linguaggio «Python»
    nel dettaglio e approva; corsa → stdout con `--varco 12`, prove interne negate come nella
    f5d caso 26.
14. **Avvio**: 10 corse in sequenza di uno script banale: durata del passo nel registro < 1 s
    ciascuna; il piano annota mediana e massimo.
15. Limitatore misto: 10 chiamate contemporanee su un DID con script Python da ~1 s e un
    attuatore JavaScript → tutte servite.
16. Il marcatore non compare: risposte v1 della sezione, giornale, audit, `mongoexport` di
    `scripts` e `flow_runs`.
17. Pulizia (script, instradamento, rotta, segreto, approvazioni con l'operazione
    `f5d-exec-pulizia` di `install-test.sh` estesa ai nomi `f5e*`).

### 26.3 Task 1: RustPython nel repository

Prima del codice di `muspell`: dipendenze e `Cargo.lock` allineato (§11.1), build musl nel
container della release, dimensione del binario e del tarball (contro il budget della §25),
avvio (contro la §18.2), `python_stdlib_survives_the_filter` e una corsa sotto il filtro su
debian-12 e alpine-3.22 (container `--privileged` sul kernel dell'host). Esito in
`docs/progress/tasks/2026-12-19-prova-python.md`; un'ipotesi smentita cambia la spec prima del
Task 2.

## 27. Review Focus

Input che più probabilmente fanno male:

- **Ordine**: nessuna riga dello script compilata o eseguita prima del filtro; interprete e
  moduli preparati dopo Landlock; `sys.path`, `path_hooks`, `meta_path` chiusi prima del filtro
  (un cercatore per percorso sotto il filtro fa `stat` → SIGSYS; prima del filtro leggerebbe
  metadati per conto dello script).
- **Filtro invariato**: nessuna voce aggiunta a `RUN_SYSCALLS`; nessuna feature di RustPython che
  porta thread (`threading`), file (`host_env`), stdout (`stdio`), JIT (`jit`, memoria
  eseguibile) o `mimalloc`.
- **stdout è il protocollo**: nessuna via con cui il codice Python scrive su fd 1 fuori dalle
  cornici (`print` tolto, `sys.stdout` `None`, `_io` senza `FileIO`; `os.write` non esiste).
- **Native**: le tre funzioni Rust non sono raggiungibili per `import`; ricevono solo testo JSON
  controllato con `deny_unknown_fields`; conteggi in Rust; la stessa `Api` di JavaScript senza
  rami per linguaggio nel server.
- **Segreti ed eco**: nessun cambio nel server; un test Python dell'eco per ogni forma già
  provata in JavaScript.
- Allocatore con tetto: conteggio corretto su `realloc` e `dealloc`, tetto attivo solo dopo
  `init` e solo nel modo Python, nessuna allocazione nel percorso di rifiuto; traduzione di
  SIGABRT in `memory` solo con il testo all'inizio di stderr e solo per Python.
- `import`: involucro di `__import__` non aggirabile per errore dagli import interni della
  libreria; elenco della §13.1 senza moduli che importano `os` in modo pigro.
- `Cargo.lock`: versioni del grafo di RustPython uguali a quelle pubblicate; `--locked` nella
  release; nessun `rustpython-ruff_*` 0.16.10.
- Linguaggio immutabile e mostrato a chi approva un `ExecGrant`.
- Budget: 36 MiB controllati dallo script di build, non solo annotati.

## 28. Ruling

1. Ruling: Python nello stesso binario `muspell`, tempo del passo uguale a JavaScript (5 s, 1-30)
   — avvio misurato 25-27 ms fino a `main`, tarball +12 %, lontano dalle soglie della scomposizione
   (1 s, raddoppio) — costo: +0,2 ms di caricamento anche per i passi JavaScript e un binario di
   ~33 MiB.
2. Ruling: `rustpython-vm` e `rustpython-stdlib` `=0.6.0` con `Cargo.lock` allineato a quello
   pubblicato di RustPython 0.6.0 — una risoluzione fresca non compila — costo: aggiornare
   RustPython chiede di riallineare a mano il grafo.
3. Ruling: profilo di sviluppo ottimizzato e senza `debug-assertions` per i crate di RustPython —
   test e prova usano lo stesso interprete della release (limite di ricorsione 1000) — costo:
   compilazione di sviluppo più lunga per quei crate.
4. Ruling: filtro seccomp `run` invariato; le funzioni che chiedono altre chiamate si tolgono —
   un profilo per due linguaggi, il più stretto — costo: niente `time.sleep` né
   `time.get_clock_info`.
5. Ruling: interprete e moduli ammessi preparati dopo Landlock e prima di seccomp — la
   costruzione e l'import di `time` toccano il file system — costo: ~18 ms per corsa anche quando
   lo script non importa nulla; `getpath` vede i metadati di qualche file (nessuna riga dello
   script è ancora codice).
6. Ruling: `print`, `input`, `open`, `help`, `breakpoint`, `exit`, `quit` tolti dai builtin —
   errori leggibili invece di `AttributeError` o morti — costo: chi copia codice con `print` lo
   deve cambiare in `log.info`.
7. Ruling: allocatore con tetto a `heap_mb` (64 MiB) nel modo Python, SIGABRT con «memory
   allocation» tradotto in `memory` — RustPython non ha un limite di heap — costo: un abort in un
   percorso non fallibile perde il messaggio dell'eccezione.
8. Ruling: nessuna interruzione dentro l'interprete Python; il tempo lo chiude il server
   (`timeout`) — nessun gancio sicuro nei segnali, niente thread — costo: il registro non ha
   `interrupted` per Python e la riga dello script dove il tempo è scaduto.
9. Ruling: conversione dei valori restituiti allineata a JavaScript (`true`/`false`, `None` → "",
   JSON compatto per contenitori, `repr` dei `float`) — stesso registro e stessi confronti nei
   passi `if` — costo: `1.0` resta «1.0» (JavaScript dà «1»).
10. Ruling: la libreria di Python usa gli stessi nomi globali di JavaScript, `exec` compreso,
    che copre il builtin — una documentazione, un esempio — costo: `exec("codice")` non è il
    builtin dentro uno script.
11. Ruling: elenco chiuso di 14 moduli ammessi, sorgenti congelati vendorizzati in
    `muspell/pylib/` con `MANIFEST` — dimensione (−7,5 MB) e superficie provata sotto il filtro —
    costo: niente `typing`, `dataclasses`, `decimal`, `random`, `urllib` finché non si aggiungono.
12. Ruling: gli `import` non ammessi falliscono all'esecuzione, non nella verifica — la verifica
    compila senza eseguire, come in JavaScript — costo: l'errore arriva alla prima chiamata.
13. Ruling: linguaggio scelto alla creazione e immutabile — l'approvazione `exec` è legata ai
    byte del codice — costo: per cambiare linguaggio si crea un nuovo script e si aggiornano i
    passi.
14. Ruling: budget di avvio 40 ms fino a `ready` e 50 ms fino a `main` al 95° percentile —
    misure con margine — costo: un aggiornamento di RustPython più lento va discusso.
15. Ruling: limiti di Python dichiarati in un riquadro fisso della UI e nell'OpenAPI — decisione
    della scomposizione («limiti dichiarati nella UI») — costo: testo da tenere allineato
    all'elenco dei moduli.
16. Ruling: la build della release fallisce se `muspell` supera 36 MiB; licenza PSF nel tarball
    — il budget non resta un'annotazione; i sorgenti congelati sono della libreria di CPython —
    costo: un file in più nel tarball e una soglia da alzare a mano per crescere.

## 29. Decisioni di sicurezza confermate dall'utente (2026-12-19)

L'utente ha confermato i tre punti con l'opzione raccomandata. Sono vincolanti per il piano e
entrano nell'addendum «Pezzo 5» di ADR-0008 (§8).

1. **Superficie del codice non fidato più grande, come per JavaScript**: RustPython (+31,8 MB al
   binario, +12,6 % al tarball) è scritto in Rust ma ha parti `unsafe` ed è meno provato di
   QuickJS; `marshal`, `compile` e gli oggetti codice permettono bytecode costruito a mano, che in
   un interprete con un errore di memoria darebbe codice nativo dentro il processo. **Accettato**:
   la barriera è Landlock più seccomp (nessun file, nessun socket, nessun `execve`, nessuna
   memoria eseguibile, `write` solo su 0-2) e le cornici sono validate dal server come da un
   nemico. Scartate: niente Python; togliere `marshal` e la costruzione di `CodeType` (riduce, non
   chiude). Rientra qui `_testinternalcapi` (§13.2): sempre presente, raggiungibile per
   introspezione, con `type_assign_specific_version_unsafe` candidata alla confusione di tipo
   dentro il processo; non si toglie in 0.6.0 e si ricontrolla a ogni aggiornamento.
2. **Interprete costruito dopo Landlock e prima del filtro seccomp** (§10.2, Ruling 5): `getpath`
   di RustPython fa `getcwd`, `stat` e `open` di file guida e `time` prova `/etc/localtime`
   mentre Landlock è già attivo (aperture negate, `stat` no; `muspell` imposta `TZ=UTC0`). **Accettato**: nessuna riga dello
   script è codice prima del filtro; l'ora degli script è UTC. Scartate: aggiungere `getcwd` e
   `newfstatat` al filtro (`newfstatat` fu tolto apposta nel pezzo 4a); modificare RustPython.
3. **L'elenco degli `import` è una comodità, non una barriera** (§13.3): per introspezione lo
   script arriva ai moduli integrati già caricati (`sys`, `marshal`, `gc`, `_io` senza `FileIO`),
   cioè solo a codice già nel binario, senza file né sistema. **Accettato**, come per il prelude
   di JavaScript; la prova f5e caso 9 lo verifica.

## 30. Lasciato a chi costruisce

- Nomi interni di `py.rs`, `py_api.rs`, `api.rs`, `alloc.rs`; forma esatta dei messaggi in
  italiano; esempio esatto della §12.1 (con la funzione d'appoggio per la codifica dell'URL).
- Elenco finale dei crate nel profilo di sviluppo (§11.1) e delle versioni allineate del
  `Cargo.lock`.
- Forma della classe delle risposte (`__slots__`, `__repr__`).
- Contenuto esatto degli script della f5e e dei percorsi del ricevitore.
- Posizione del campo «Linguaggio» nel modulo della TUI.

## 31. Backlog della Fase 11 (nato da questa spec)

- Altri moduli ammessi (`typing`, `dataclasses`, `decimal`, `random` senza `os`, `urllib.parse`,
  `hmac`, `textwrap`, `copy`, `statistics`, `zoneinfo` con i dati dei fusi congelati), ognuno con
  la prova sotto il filtro.
- Analisi statica degli `import` nella verifica della sintassi.
- Interruzione cooperativa di Python a scadenza (`interrupted` con riga), se RustPython offrirà un
  gancio pubblico sicuro.
- `time.sleep` mediato (attesa senza chiamate fuori dal filtro) se servirà una pausa negli script.
- Riduzione dei moduli nativi di `rustpython-stdlib` collegati (feature a monte o modulo per
  modulo), per scendere sotto i 25 MB.
- `strip` dei binari della release (−7,5 MB su `muspell`), insieme a `yggdrasil`, con i simboli
  tenuti a parte.
- Esecuzione di prova di uno script dal pannello con variabili finte (già nel backlog del pezzo
  4), per i due linguaggi.
- `_testinternalcapi` e gli altri moduli nativi sempre presenti, ricontrollati a ogni
  aggiornamento di RustPython; se a monte arriva un modo per escludere `builtin_module_defs`,
  toglierli.
- Eccezione in `__del__` che fa andare in panico `muspell` (`rustpython-vm` 0.6.0,
  `vm/mod.rs:1656`): il passo finisce in `script`/crash, sempre isolato.
- Impronta dell'approvazione `exec` su linguaggio + codice; stderr di `muspell` letto in parallelo
  alla conversazione (oltre 64 KiB lo script si blocca fino a `timeout`); test che lega
  `ALLOWED_MODULES`, `PYTHON_MODULES`, i testi della UI e `PYTHON_VERSION` a `sys.version`
  (`python_allowed_modules_match_heimdall`, P9); controllo in `container-build-release.sh` che la
  `libm.a` copiata sia vuota (`ar t`); avvisi di terze parti completi per tutti i crate del
  tarball (`cargo-about`); controllo visivo del dialogo del cambio di linguaggio con `run-demo.sh`.
- Un ripristino o un downgrade verso un binario senza Python non legge gli script `python`
  (nessuna migrazione inversa).
