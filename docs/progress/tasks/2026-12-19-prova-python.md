# Prova di RustPython in `muspell` (Fase 5, pezzo 5, Task 1)

Data: 2026-12-19. Spec: `docs/superpowers/specs/2026-12-19-phase5-python-design.md`
(§6, §11.1, §13, §25, §26.3). Piano: `docs/superpowers/plans/2026-12-19-phase5-python.md`,
Task 1, Ruling P1 e P2.

## Ricognizione (Step 1)

Fatta con `codebase-memory-mcp` (outline di `muspell/src/main.rs`, simboli di `js.rs`,
`lib_api.rs`, `proto.rs`).

- `main.rs::isolated(mode, attempt)`: `apply::prepare_process` → `read_init(mode)` →
  `Instant::now()` (inizio del passo) → `apply::set_run_rlimits(timeout_s(deadline_ms))` →
  `apply::landlock_deny_all()` (ABI) → `probe::run` oppure `js::run(init, abi, started)`.
  Il punto d'innesto del modo Python è questo `match`: dopo Landlock, prima del filtro.
- `main.rs::read_init(mode)`: accetta solo `init.language == Language::Javascript` (oltre a
  versione, modo ed `exec` coerente col modo); altrimenti `error` `sandbox` «messaggio iniziale
  non valido» e uscita 4. Il Task 2 lo apre a `Language::Python`.
- `main.rs::lock_down_and_ready(abi, probe)`: legge `no_new_privs` (`prctl` è fuori dal filtro),
  `apply::seccomp_run(pid)`, poi la cornice `ready`. Da qui ogni chiamata fuori lista uccide.
  Pubblica: la userà `py.rs` come `js.rs`.
- `js::new_runtime(&init)`: runtime QuickJS con `heap_mb`, `stack_kb`, `GC_THRESHOLD`, creato
  prima del filtro. `js::run`: runtime → gestore d'interruzione a `deadline − 100 ms` →
  `Context::full` → `lock_down_and_ready` → `check` (compilazione sola) oppure `execute`
  (`call_main` → `finish`) → `io::send` dell'esito → uscita 0 (4 se l'invio fallisce).
- `lib_api::Api`: contatori di `http`, `exec`, righe di log, `next_id`, `note_sent`,
  `deadline`; `Api::new(&init, deadline)`, metodi `log`, `http`, `exec` (scambi di cornici).
  `lib_api::install(ctx, api)`: `Rc<RefCell<Api>>`, tre `Function` native passate al prelude
  JavaScript (`PRELUDE`), che non le salva in globali raggiungibili. Il Task 3 estrae lo stato
  comune in `api.rs`.
- `proto::Language`: solo `Javascript` (`snake_case`). `proto::ChildLimits`: `heap_mb`,
  `stack_kb`, `max_http`, `max_exec`, `max_log_lines`. `proto::Init`: `v`, `mode`,
  `language`, `code`, `vars`, `deadline_ms`, `limits`, `outputs`, `destinations`,
  `http_grants`, `exec_grants`, `exec` (solo nel modo `exec`).
- `muspell/tests/it/main.rs`: unico binario dei test d'integrazione (moduli `escape`, `exec`,
  `js`); imbracatura `spawn(args)` del binario vero (`CARGO_BIN_EXE_muspell`, ambiente vuoto,
  cartella `/`, tre pipe), `Child::send`/`recv`/`read_raw`, struttura `Exit` (codice, segnale,
  stderr). Il modulo `python` si registra qui.

## Esito in breve

| Prova | Risultato |
|---|---|
| `Cargo.lock` allineato (P1) | cinque `rustpython-ruff_*` **0.16.5**, `malachite-{base,bigint,nz,q}` **0.12.0** (nessuna 0.15), `pymath` 0.2.0; nessun doppione di `malachite-*` né di `rustpython-*`; nessun pacchetto esistente cambiato (107 pacchetti aggiunti, 0 tolti) |
| Libreria congelata (P2) | 26 sorgenti + `_muspell_prelude.py`, 628 KiB su disco, uguali a quelli della prova della §6; `py_freeze!` li compila |
| Build musl nel container della release | **non riesce così com'è**: `pymath` chiede `-lm` e il linker prende la `libm.a` di **glibc** (sotto); riesce con una cartella che contiene solo la `libm.a` vuota di musl |
| Dimensione di `muspell` (musl, release, non ridotto) | **33 542 936 byte (31,99 MiB)**, budget 36 MiB rispettato |
| Tarball (gzip) | +10 443 806 byte, **+12,8 %** sul tarball con il `muspell` di oggi |
| Tempo di compilazione release (16 thread) | `muspell` di oggi 21 s; con RustPython 66-77 s da zero |
| Avvio (processo intero, interprete della §11.2, nessun filtro) | `pass` 8,0 ms di mediana (p95 9,2); i 14 moduli importati 28,3 ms (p95 29,3) |

Nessuno stop per il budget. **Un'ipotesi della spec è smentita** (§6.1, §25: «nel container c'è già la
libm di musl, nessun pacchetto nuovo»): serve una modifica a `container-build-release.sh` prima che
la release compili `muspell` con l'interprete (sotto, «libm»). Da decidere nella spec.

## Dipendenze e `Cargo.lock` (Step 4)

`muspell/Cargo.toml`: `rustpython-vm = { version = "=0.6.0", default-features = false, features =
["compiler", "importlib"] }`, `rustpython-stdlib = { version = "=0.6.0", default-features = false,
features = ["compiler"] }`; in `dev-dependencies` `sha2` del workspace (impronte del `MANIFEST`).

Dopo `cargo fetch` la risoluzione fresca dava i cinque `rustpython-ruff_*` 0.16.10 e, accanto ai
`malachite-*` 0.12.0, `malachite-base`/`-bigint`/`-nz` 0.15.0 portati da `pymath` 0.2.0 (che chiede
`malachite-bigint = "0"`). Comandi (in quest'ordine: le dipendenze fra i `ruff_*` costringono a
partire dal parser):

```
cargo update --offline -p rustpython-ruff_python_parser@0.16.10 --precise 0.16.5
cargo update --offline -p rustpython-ruff_python_ast@0.16.10 --precise 0.16.5
cargo update --offline -p rustpython-ruff_python_trivia@0.16.10 --precise 0.16.5
cargo update --offline -p rustpython-ruff_source_file@0.16.10 --precise 0.16.5
cargo update --offline -p rustpython-ruff_text_size@0.16.10 --precise 0.16.5
cargo update --offline -p malachite-bigint@0.15.0 --precise 0.12.0   # toglie anche base e nz 0.15
```

Confronto con il `Cargo.lock` pubblicato in `rustpython-0.6.0` (registro di cargo): tutti i crate
`rustpython-*`, `malachite-*` e `pymath` del grafo hanno la versione pubblicata. Altri 78 crate
generici del grafo hanno una versione diversa ma compatibile (semver): 57 sono già nel workspace e
restano alla versione del workspace (`syn`, `icu_*`, `zerocopy`, `cc`, `psm` 0.1.24 contro 0.1.32, …);
20 sono nuovi e presi all'ultima compatibile (`icu_casemap` 2.3, `xml` 1.4, `which` 8.0.7, …).
Non li ho riportati alle versioni pubblicate: non serve alla compilazione (la build musl riesce) e
abbasserebbe crate condivisi col resto del workspace. Il vincolo che conta è quello del test
`rustpython_lock_is_pinned`.

`cargo tree -p muspell -d --depth 0` (doppioni, nessuno di `malachite-*` o `rustpython-*`):

```
bitflags v2.13.2 · block-buffer v0.10.4/v0.12.1 · constant_time_eq v0.4.2/v0.6.2 ·
cpufeatures v0.2.17/v0.3.1 · crypto-common v0.1.7/v0.2.2 · digest v0.10.7/v0.11.3 ·
getrandom v0.2.17/v0.4.3 · hashbrown v0.16.1/v0.17.1 · itertools v0.14.0/v0.15.0 · libc v0.2.189 ·
num-integer v0.1.47 · phf v0.11.3/v0.14.0 · phf_generator v0.11.3/v0.14.0 · phf_shared v0.11.3/v0.14.0 ·
rand v0.8.8/v0.10.3 · rand_core v0.6.4/v0.10.1 · sha2 v0.10.9/v0.11.0 · smallvec v1.16.1 ·
syn v2.0.119/v3.0.6 · unicode_names2 v1.3.0/v3.1.0 · unicode_names2_generator v1.3.0/v3.1.0 ·
zerocopy v0.8.57 · zlib-rs v0.6.8
```

(le voci con una sola versione compaiono due volte per feature o tipo di dipendenza diversi).

Profilo di sviluppo in `Cargo.toml`: `[profile.dev.package.<crate>] opt-level = 2,
debug-assertions = false` per `rustpython-vm`, `-stdlib`, `-codegen`, `-compiler`,
`-compiler-core`, `-sre_engine`, `-common`, `-derive-impl`. Prima compilazione di sviluppo di
`muspell` con RustPython: 1 min 9 s.

Nota: `rustpython-host_env` è una dipendenza **non facoltativa** di `rustpython-vm` 0.6.0 (la
feature `host_env` ne accende solo l'uso); il crate entra comunque nel grafo, spento.

## Libreria congelata (Step 5)

`muspell/pylib/update.sh <Lib>` copia l'elenco della §13.1 da
`~/.cargo/registry/src/index.crates.io-*/rustpython-pylib-0.6.0/Lib` (dove sta anche
`PSF-LICENSE`), toglie `__pycache__` e rigenera `MANIFEST` (`sha256  percorso`, `LC_ALL=C sort`);
`update.sh --manifest` rigenera solo il `MANIFEST` (dopo le modifiche al prelude dei Task 4-5).
Lo script riporta come commento i passi di P1 per chi aggiorna RustPython.

- I file copiati sono identici a quelli della prova della §6 (`diff -r`: solo `MANIFEST`,
  `PSF-LICENSE`, `update.sh`, `_muspell_prelude.py` in più).
- `python3 -m py_compile` su ogni `.py`: tutti compilano; `bash -n update.sh`: pulito
  (`shellcheck` non è installato).
- `py.rs`: `ALLOWED_MODULES` (14), `NATIVE_MODULES` (12), `frozen()`. **Il percorso di
  `py_freeze!` è relativo al file sorgente** (`rustpython-derive-impl` usa `local_file()` dello
  span), quindi da `muspell/src/py.rs` è `dir = "../pylib"`, non `"pylib"` come nel piano.
- `py_freeze!` non dichiara a cargo i file che legge: una modifica del prelude non ricompilerebbe
  `muspell`. `py.rs` include con `include_bytes!` `MANIFEST` e `_muspell_prelude.py` (costante
  `_TRACKED`): ogni modifica del prelude, o del `MANIFEST` dopo `update.sh`, ricompila.
- `mod py` è registrato con `#[expect(dead_code)]` fino al Task 4 (fallirà appena usato, così
  l'attributo non resta).

## Prova nel container della release (Step 7)

`build-release.sh` intero non serve (e ricompilerebbe sito e server): stessa immagine
(`DEBIAN_IMAGE` di `asterisk-build/versions.env`), stessa toolchain (1.99.0), stessi pacchetti e
stessa riga di `cargo build --release --locked --target x86_64-unknown-linux-musl` di
`container-build-release.sh`, ma con il solo `-p muspell --bin muspell`, cache in una cartella di
lavoro. Due sorgenti: `muspell` alla base (f5f9e69f, solo JavaScript) e questo branch con in più
una funzione di prova **non nel repository** che costruisce l'interprete della §11.2 (nativi della
§13.2 filtrati per nome, `frozen()`) ed esegue codice: senza un uso, il linker toglie RustPython
e il binario resta di 2,5 MB (misurato: 2 548 096 byte).

### libm

Primo tentativo, con la riga di oggi:

```
/usr/bin/ld: /usr/lib/x86_64-linux-gnu/libm-2.36.a(e_hypot.o): in function `__hypot':
(.text+0x24d): undefined reference to `errno'
... undefined reference to `_dl_x86_cpu_features'
```

`pymath` 0.2.0 dichiara `#[link(name = "m")]`; per il target musl rustc collega con `cc` e la
`libc.a` di musl inclusa nella toolchain (`self-contained`), ma `-lm` si cerca nei percorsi di
sistema e trova la `libm.a` di **glibc**. Il pacchetto `musl-dev` (da `musl-tools`) ha una
`libm.a` vuota (8 byte: in musl la libm sta in `libc.a`) in `/usr/lib/x86_64-linux-musl/`, che
però il linker non guarda.

- `-L native=/usr/lib/x86_64-linux-musl` collega, ma la mappa del linker (`-Wl,-Map`) mostra che
  anche `libc.a` arriva da lì (musl 1.2.3 di Debian, non quella della toolchain): **scartato**.
- Una cartella con la sola `libm.a` di musl, `mkdir -p /tmp/musl-libm && cp
  /usr/lib/x86_64-linux-musl/libm.a /tmp/musl-libm/` e
  `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="-L native=/tmp/musl-libm"`: la mappa mostra
  `libc.a` della toolchain (`.../self-contained/libc.a`) e la `libm.a` vuota; binario statico
  (`static-pie`, né `INTERP` né `NEEDED`), `math.hypot`, `math.erfc`, `math.cbrt`, `hashlib.sha3_256`,
  `blake2b`, `json` giusti. **Questa è la modifica che serve a `container-build-release.sh`**
  (nessun pacchetto nuovo; è il ripiego che la §6.1 diceva di non portare, ma con la `libm.a` di
  musl e non una fatta a mano). Le misure sotto sono di questa build.

### Misure (tabella della §6.2)

| Variante | Binario | Compresso (gzip -9) | Ridotto con `strip` | Ridotto e compresso |
|---|---|---|---|---|
| base (`muspell` di oggi, JavaScript) | 2 546 528 B (2,43 MiB) | 1 107 318 B | 2 167 960 B | 1 026 024 B |
| **con RustPython, libreria ridotta** | **33 542 936 B (31,99 MiB)** | **11 474 949 B** | 26 383 360 B | 10 216 209 B |
| delta | +30 996 408 B (+29,56 MiB) | +10 367 631 B | | |

Budget 36 MiB (37 748 736 B): margine 4 205 800 B (4,0 MiB).

Tarball, stesso comando `tar … | gzip -n` di `build-release.sh`, con il contenuto del tarball di
`packaging/dist/` del 2026-12-16 (che non aveva ancora `muspell`) più `muspell`:

| Tarball | Byte |
|---|---|
| 2026-12-16, senza `muspell` | 80 413 687 |
| con il `muspell` di oggi (prima) | 81 516 276 |
| con `muspell` e RustPython (dopo) | 91 960 082 |
| delta | **+10 443 806 (+12,8 %)** |

Tempo di compilazione release nel container (16 thread, cache di cargo calda, `target` vuoto):
`muspell` di oggi 21 s; con RustPython 77 s alla prima build, 66-70 s alle successive (ogni cambio
di `RUSTFLAGS` ricompila tutto).

Avvio sull'host (binario musl, processo intero dall'avvio all'uscita, 30 corse, senza
isolamento né protocollo: misura dell'interprete, il budget della §18.2 si prova nel Task 4):

| Script | Mediana | p95 | Massimo |
|---|---|---|---|
| `pass` | 8,0 ms | 9,2 ms | 10,1 ms |
| `import` dei 14 moduli ammessi | 28,3 ms | 29,3 ms | 29,6 ms |

Non provato in questo task (lo dice la §26.3, ma richiede l'interprete in `muspell`, che arriva
nel Task 4): una corsa sotto il filtro `run` su debian-12 e alpine-3.22 e
`python_stdlib_survives_the_filter`.

## Task 9: budget di muspell e licenza PSF nel tarball

- `container-build-release.sh`: stampa la dimensione di `muspell` e esce con errore oltre
  37 748 736 byte («muspell supera il budget di 36 MiB»), prima di copiare in `/out`.
  `build-release.sh`: `licenses/PSF-LICENSE` (da `muspell/pylib/PSF-LICENSE`) nella lista ordinata
  di `tar`. `install.sh`: verifica `licenses/PSF-LICENSE` nel tarball e la copia, come utente di
  servizio, in `versions/<ver>/licenses/PSF-LICENSE` (0644). `install-test.sh` non controlla
  l'elenco dei file del tarball: invariato. `bash -n` sui tre script: ok; `shellcheck` non
  installato.
- Build release nel worktree B (`build-site.sh`, poi `build-release.sh`): `muspell` 33 734 776 byte
  (32,17 MiB, margine 4 013 960 B sul budget); tarball 100 462 705 byte; contenuto: VERSION,
  licenses/PSF-LICENSE, muspell, yggdrasil, openrc launcher, openrc, service.
- Prova negativa: stesso blocco del controllo con soglia 33 000 000 in una copia locale (fuori dal
  commit): stampa «muspell supera il budget di 36 MiB (33734776 > 33000000 byte)», uscita 1.
- Avvio fino a `ready` (release musl, `init` Python `run` inviato sullo stdin, 100 corse per
  serie, cwd `/`, filtro attivo): serie 1 mediana 27,7 ms, p95 28,9 ms; serie 2 mediana 27,2 ms,
  p95 28,5 ms (budget 40 ms). Misura con un driver Python ad hoc (non il binario di prova del
  Task 1): tempo dall'avvio del processo alla cornice `ready`.
