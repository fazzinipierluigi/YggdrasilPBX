# Prova del kernel e di musl per `muspell` (Fase 5, pezzo 4a, Task 1)

Data: 2026-12-18. Spec: `docs/superpowers/specs/2026-12-17-phase5-muspell-js-design.md`
(§10, §11, §25, §28.3, §31). Piano: `docs/superpowers/plans/2026-12-17-phase5-muspell-js.md`,
Task 1, Ruling P1.

## Esito in breve

| Prova | Risultato | P1 |
|---|---|---|
| rquickjs su musl statico | **riuscita**: binding pregenerate per `x86_64-unknown-linux-musl` presenti, niente `bindgen` né `libclang-dev` | (a) non scatta |
| Landlock sul kernel di sviluppo | **attivo**, ABI 11 | (b) non scatta |
| Landlock e seccomp nei container debian-12 e alpine-3.22 (`--privileged`, utente non root) | **stesso esito dell'host** | (b) non scatta |
| Kernel di serie (debian-12 6.1, alpine-3.22 6.12) | Landlock compilato **e primo** in `CONFIG_LSM` su entrambi | (c) non scatta |
| Lista del filtro (`strace`) | dopo il filtro solo `mmap`, `munmap`, `mremap`, `write(1)`, `exit_group`: tutte nel §10.3 | (d) non scatta |
| Tempo d'avvio | mediana **1,0-1,2 ms**, 95° percentile **1,5-1,6 ms** (avvio → SIGSYS, JavaScript compreso) | (e) non scatta |
| Dimensione | binario 2 107 224 byte (2,0 MiB, non ridotto), +952 616 byte compresso | (f) sotto i 3 MB |

Nessuno stop di P1: il Task 2 può partire.

## Versioni fissate (Step 1)

| Crate | Versione | Note |
|---|---|---|
| `rquickjs` | `=0.15.0`, `default-features = false` | QuickJS-NG; `rust-version` 1.87 (la release usa 1.99.0) |
| `rquickjs-core`, `rquickjs-sys` | 0.15.0 (indirette) | nessuna feature attiva; dipendenze: `hashbrown`, `cc` |
| `landlock` | `=0.4.8` | conosce le ABI fino alla V10 (Linux 7.2) |
| `seccompiler` | `=0.5.0` | senza la feature `json` |
| `libc` | 0.2.189 | già nel `Cargo.lock` |
| `serde_json` | del workspace | |

`cargo tree -e features -i rquickjs-core`: nessuna feature (né `std`, né `loader`, `futures`,
`dyn-load`, `allocator`). `quickjs-libc` non esiste in `rquickjs-sys`: niente moduli `std`/`os`.
`Context::full` aggiunge solo gli intrinseci di ECMAScript (`Date`, `JSON`, `Promise`, `eval`…).
`yggdrasil-shared` è tolto da `muspell` (Global Constraints: «non dipende più»): cargo ora segnala
la dipendenza del workspace come inutilizzata (avviso del manifesto, non di clippy).

## Build musl (Step 2)

- **Host** (Arch, senza `musl-tools`): `cargo build --release --target x86_64-unknown-linux-musl
  -p muspell` si ferma in `rquickjs-sys`: `cc` cerca `x86_64-linux-musl-gcc`, che non c'è. Serve
  `musl-gcc`, come dice il §11; sull'host di sviluppo la build musl si fa nel container.
- **Container** (`DEBIAN_IMAGE` di `asterisk-build/versions.env`, `RUST_TOOLCHAIN=1.99.0`,
  `musl-tools`): gli stessi passi di `packaging/container-build-release.sh` ristretti a
  `-p muspell --bin muspell` con `CC_x86_64_unknown_linux_musl=musl-gcc`: **riuscita**, con le
  binding pregenerate (`rquickjs-sys/src/bindings/x86_64-unknown-linux-musl.rs`).
- `file`: `ELF 64-bit LSB pie executable, x86-64, … static-pie linked` — **non** «statically
  linked» alla lettera. `readelf -lW`: nessun `INTERP`; `readelf -dW`: nessun `NEEDED`. Il
  controllo `check_static` esistente passa; un controllo con `file` (§25, Task 8) deve accettare
  «static-pie linked».
- Dimensione: 2 107 224 byte (simboli non tolti); `gzip -9`: 952 616 byte, cioè circa **0,9 MiB
  in più nel tarball** (la spec ne attendeva 2-3).
- `packaging/container-build-release.sh`: `-p muspell --bin muspell` nella stessa `cargo build`,
  `CC_x86_64_unknown_linux_musl=musl-gcc` davanti, `muspell` nella lista di `check_static`. La
  copia in `/out/muspell` e il tarball restano al Task 8. Lo script intero (che compila anche il
  server e vuole il sito e la chiave di firma) non è stato rilanciato in questo task.
- Differenza di tipo fra glibc e musl incontrata: `libc::TCGETS` è `u64` in glibc e `i32` in musl.

## Kernel di sviluppo (Step 3)

- `uname -r`: `7.3.8-arch1-1`; `/sys/kernel/security/lsm`: `capability,landlock,lockdown,yama,bpf`.
- `landlock_create_ruleset(NULL, 0, LANDLOCK_CREATE_RULESET_VERSION)`: **11**. `restrict_self`
  riuscito (stato diverso da `NotEnforced`; il crate arriva alla V10), `no_new_privs: true`.
- `open` di `/etc/passwd` e di `/proc/self/status` dopo Landlock: `errno 13` (`EACCES`).
- Dopo il filtro, ogni tentativo uccide il processo con SIGSYS, `$?` **159**: `socket`
  (predefinito), `open:/etc/hostname`, `fork`, `exec` (`execve /bin/true`), `kill(1, 0)`, `proc`
  (`open /proc/self/maps`).
- `--attempt loop`: `error` `interrupted` a ~900 ms (scadenza della sonda 1 s meno 100 ms), poi
  SIGSYS. `--attempt memory`: `error` `memory` («out of memory» di QuickJS a 64 MiB) in ~90 ms,
  poi SIGSYS. Questi due tentativi esistono solo nel prototipo, per lo Step 6.
- **`RLIMIT_FSIZE` 0 e stdout su file**: con stdout rediretto su un file regolare il primo
  `write` uccide il processo con SIGXFSZ (`$?` 153). Su una pipe (come fa il server) non succede:
  i test del Task 5 devono leggere stdout da una pipe.

## Container di prova (Step 4)

Container `--privileged` (kernel dell'host, nessun profilo seccomp di Docker) da `DEBIAN_IMAGE` e
`ALPINE_IMAGE` di `asterisk-build/versions.env`; binario musl copiato in `/usr/local/bin`; utente
`prova` (uid 1000) creato al volo, comandi con `su prova -c`. Su **entrambi**: ABI 11,
`no_new_privs: true`, le due `open` con `EACCES`, ogni tentativo (predefinito, `socket`, `open`,
`fork`, `exec`, `kill`, `proc`, `loop`, `memory`) con `$?` 159. Nei container
`/sys/kernel/security` non è montato: il server non deve dedurre la disponibilità da quel file,
solo dalla sonda (come già dice il §10.5).

## Kernel di serie (Step 5)

| Distribuzione | Pacchetto | `CONFIG_SECURITY_LANDLOCK` | `CONFIG_SECCOMP_FILTER` | `CONFIG_LSM` | ABI attesa |
|---|---|---|---|---|---|
| debian-12 | `linux-image-amd64` 6.1.195-1 → `linux-image-6.1.0-59-amd64` | `y` | `y` | `landlock,lockdown,yama,loadpin,safesetid,integrity,apparmor,selinux,smack,tomoyo,bpf` | 2 (Linux 6.1): niente rete né ambiti in Landlock |
| alpine-3.22 | `linux-lts` 6.12.122-r0 | `y` | `y` | `landlock,lockdown,yama,loadpin,safesetid,integrity` | 6 (Linux 6.12): rete e ambiti |

Landlock è fra gli LSM predefiniti di entrambi: gli script girano su un'installazione di serie.
Resta spento solo se la riga di comando del kernel ha un `lsm=` senza `landlock`; il rimedio del
controllo 19 resta quello del §10.6 (aggiungere `landlock` all'elenco `lsm=…`, kernel ≥ 5.13).
Su debian-12 (ABI 2) il divieto di rete viene solo da seccomp, come già previsto dal §10.1.

## Lista del filtro (Step 6)

Variante locale non committata: il filtro non si carica e al suo posto c'è un `getppid()` come
segnaposto; Landlock applicato. `strace -f -o` e `strace -f -c` nel container debian-12
(`--privileged`), tre corse: lo script fisso della sonda (`log.info`, `log.warn`,
`http.request` finta, `r.json()`, `JSON.parse`/`stringify`, `Date`, `Math.random`, `Promise`
restituita da `main`, eccezione catturata, `filter`), `--attempt loop` (ciclo fino
all'interruzione), `--attempt memory` (memoria fino al limite).

Chiamate **dopo** il segnaposto (cioè sotto il filtro), escluso il tentativo finale:

| Chiamata | Argomenti osservati | Predefinita / loop / memoria |
|---|---|---|
| `mmap` | `NULL, n, PROT_READ\|PROT_WRITE, MAP_PRIVATE\|MAP_ANONYMOUS, -1, 0` (mai `PROT_EXEC`) | 12 / 9 / 472 |
| `munmap` | — | 38 / 35 / 498 |
| `mremap` | `MREMAP_MAYMOVE` | 0 / 0 / 227 |
| `write` | solo descrittore 1 | 6 / 3 / 3 |
| `exit_group` | — | 1 / 1 / 1 |
| `socket` | il tentativo finale (`AF_INET, SOCK_STREAM`), che il filtro vero uccide | 1 / 1 / 1 |

Nessuna `brk`, `futex`, `clock_gettime` (vDSO), `getrandom` o `mprotect` sotto il filtro:
QuickJS-NG semina `Math.random` alla creazione del contesto (le due `getrandom` cadono prima del
filtro). Prima del filtro: `execve`, `arch_prctl`, `set_tid_address`, `poll`, `rt_sigaction`,
`sigaltstack`, `mmap`, `mprotect`, `rt_sigprocmask`, `brk`, `prctl` ×4, `close_range`,
`prlimit64` ×6, `landlock_create_ruleset` ×3, `landlock_restrict_self`, `close`, `open` ×2
(`EACCES`), `getrandom` ×2, `munmap`.

Confronto con il §10.3: tutte le chiamate osservate sono già nella lista; **nessuna aggiunta**.
Restano nella lista, non osservate ma motivate: `read` sui descrittori 0-2 (risposte `http_reply`
del Task 5, non presenti nel prototipo), `write` su 2 (messaggi di panico), `clock_gettime`/
`gettimeofday` (ripiego quando il vDSO non serve la sorgente dell'orologio), `getrandom`,
`futex`, `rt_sig*`, `tgkill` verso il proprio pid (`abort`), `fstat`/`ioctl(TCGETS)` sui
descrittori 0-2. Il Task 3 può partire dalla lista del §10.3 così com'è.

Altri due fatti per i Task 3 e 5:

- musl su x86_64 apre i file con la chiamata **`open`** (non `openat`): il test
  `run_profile_never_allows_open_socket_or_process` deve escludere `open`, `openat`, `openat2`.
- Nel modo `probe` le `open` di prova stanno **dopo Landlock e prima del filtro** (con il filtro
  `open` ucciderebbe il processo invece di restituire `EACCES`); `ready` arriva dopo il filtro e il
  `socket` dopo `ready`, come nel §10.5.
- Con Landlock ABI ≥ 4 la creazione del socket riesce (fd 3 nella variante senza filtro): Landlock
  nega solo `bind`/`connect`. La difesa vera contro la rete è seccomp, come dice il §10.1.

## Tempo d'avvio (Step 7)

100 esecuzioni di `muspell probe` (binario musl, filtro vero) da Python con `subprocess.run`,
stdout in pipe, ambiente `LANG=C.UTF-8`, cartella `/`; due serie sull'host (carico ~1,2):

| Misura | Serie 1 | Serie 2 |
|---|---|---|
| Avvio → morte per SIGSYS, JavaScript compreso: mediana / p95 / massimo | 1,01 / 1,53 / 1,83 ms | 1,15 / 1,57 / 2,17 ms |
| Dentro il processo, fino a `ready`: mediana / p95 / massimo | 0,38 / 0,80 / 1,03 ms | 0,56 / 0,83 / 0,94 ms |

Ben sotto i 20 ms attesi: il pool di processi resta fuori dal pezzo (§3) senza costo.

## Ipotesi confermate e smentite (Step 8)

- **§11** (runtime): **confermata**. rquickjs 0.15.0 senza feature compila per musl con le binding
  pregenerate e `CC_x86_64_unknown_linux_musl=musl-gcc`; niente `bindgen`, niente `libclang-dev`.
  Limiti di memoria (64 MiB → `out of memory`) e interruzione funzionano. Precisazione:
  `Math.random` non chiama `getrandom` a ogni uso, solo alla creazione del contesto.
- **§10.3** (filtro): **confermata**. Le chiamate osservate sono un sottoinsieme della lista;
  nessuna aggiunta, nessuna chiamata che apra file, socket o processi né `PROT_EXEC`.
- **§25** (distribuzione): **confermata con due precisazioni**. `file` dice «static-pie linked»
  (il controllo deve accettarlo); l'aumento del tarball è ~0,9 MiB, non 2-3 MB.
- **§31.1** (fail closed senza Landlock): **confermata**. Landlock compilato e attivo per
  impostazione predefinita sui kernel di serie di debian-12 (6.1) e alpine-3.22 (6.12): il fail
  closed scatta solo con un `lsm=` personalizzato o un kernel diverso.
