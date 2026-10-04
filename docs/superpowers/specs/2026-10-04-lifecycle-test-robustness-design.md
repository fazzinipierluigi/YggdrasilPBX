# Backlog residuo, tema 1 — robustezza dei test `lifecycle`

Stato: bozza, in attesa di approvazione utente (brainstorming 2026-10-04).

## Contesto

Tema 1 di 3 del backlog residuo dopo la pulizia in 5 pezzi (temi 2 e 3: correttezza runtime,
file e persistenza; ciascuno con spec e piano propri). Triage fatto sul codice a HEAD `c377688`.
Scope scelto dall'utente: voci a, b, c, l.

Obiettivo: i test `lifecycle` di `yggdrasil-asterisk-supervisor` e `yggdrasil-server` passano
anche in parallelo e non dipendono da attese a tempo fisso.

Riproduzione su HEAD pulito, `cargo test -p <crate> --test lifecycle` senza `--test-threads=1`,
6 run per crate:
- supervisor: 6 falliti su 6. `fake_asterisk.rs:148` va in panic con `AddrInUse`. Causa:
  `FAKE_ASTERISK_PORT` è una variabile d'ambiente di processo (`tests/lifecycle.rs:49,94,149`).
  I processi figli ereditano il valore dell'ultimo `set_var`, quindi più fake fanno bind sulla
  stessa porta.
- server: 1 fallito su 6, a `tests/lifecycle.rs:96`. In questo binario un solo test tocca
  l'ambiente, quindi la causa è `free_port()` (`:19-25`): la porta rilasciata può essere
  riassegnata a un altro test prima del bind reale.

## Vincoli

- Nessuna modifica al comportamento di produzione. Si toccano solo i due binari fake (dietro
  la feature `test-fixtures`), i due file `tests/lifecycle.rs` e il modulo di test di
  `yggdrasil-updater/src/install.rs`.
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`.
- Nessuna rinomina e nessun refactor dei test non elencati qui.

## Voci incluse

**A1 — Fake senza variabili d'ambiente**
(`crates/yggdrasil-asterisk-supervisor/src/bin/fake_asterisk.rs`,
`crates/yggdrasil-server/src/bin/fake_asterisk_lifecycle_test.rs`)
- Oggi: porta e credenziali da `FAKE_ASTERISK_PORT`, `FAKE_ASTERISK_ARI_USER`,
  `FAKE_ASTERISK_ARI_PASS`; crash simulato da `FAKE_ASTERISK_EXIT_AFTER_MS`.
- Fix: il fake ricava la directory di configurazione dal file passato con `-C` (già fatto per
  i marker, `fake_asterisk.rs:46-74`) e legge:
  - la porta dalla riga `bindport = N` di `http.conf`;
  - l'utente dalla prima sezione di `ari.conf` diversa da `[general]`, la password dalla riga
    `password = ...` di quella sezione.
  I due file sono già scritti da `generate_minimal_config` (`asterisk_config.rs:29-56`), che i
  test chiamano prima di avviare il supervisor.
- Crash simulato (solo fake del supervisor): file `.fake_asterisk_exit_after_ms` nella
  directory di configurazione, contenuto in millisecondi. Il marker one-shot
  `.fake_asterisk_crash_triggered` resta invariato.
- File o riga mancante: `expect` con messaggio esplicito, come oggi per la variabile assente
  (è un binario di test).
- Il parser è duplicato nei due binari. La duplicazione tra i due fake è una scelta già
  dichiarata (`fake_asterisk_lifecycle_test.rs:3-5`): un `[[bin]]` di test vive nel crate che
  lo consuma.
- I doc comment in testa ai due fake vanno riscritti: descrivono le variabili d'ambiente.

**A2 — Test senza `set_var`** (`tests/lifecycle.rs` dei due crate)
- Rimossi tutti i `set_var`/`remove_var`, i blocchi `unsafe` e i commenti SAFETY.
- Rimossa la nota in testa a `crates/yggdrasil-server/tests/lifecycle.rs:1-10`.
- `run_restarts_the_process_after_a_crash` scrive `.fake_asterisk_exit_after_ms` con `300`
  nella directory di configurazione al posto di `set_var("FAKE_ASTERISK_EXIT_AFTER_MS")`.

**A3 — `free_port()` senza duplicati nello stesso binario** (`tests/lifecycle.rs` dei due crate)
- Registro statico `Mutex<HashSet<u16>>` locale al file: `free_port()` ripete il
  bind-then-release finché ottiene una porta mai consegnata in quel processo di test.
- Copre il caso osservato (due test dello stesso binario con la stessa porta). Non copre un
  processo esterno che occupa la porta tra rilascio e bind: rischio accettato.

**A4 — Polling al posto delle attese fisse** (`crates/yggdrasil-asterisk-supervisor/tests/lifecycle.rs`)
In parallelo il carico cresce e le attese fisse diventano fragili. Tre punti, ciascuno con
scadenza di 5 s e intervallo di 50–100 ms:
- `reload_signal_restarts_immediately_without_backoff`, `:172`: attesa che il marker
  `.fake_asterisk_starts` abbia una riga, al posto di `sleep(300 ms)`. L'asserzione
  `starts_before_reload == 1` resta.
- stesso test, `:190`: attesa che il marker abbia almeno 2 righe e che la porta accetti
  connessioni, al posto di `sleep(2 s)`. La scadenza di 5 s resta sotto il backoff di 30 s,
  quindi il test continua a dimostrare che il reload non applica il backoff.
- `run_restarts_the_process_after_a_crash`, `:120`: attesa di almeno 2 righe nel marker, poi
  `ari.ping()` ritentato fino a `Ok`, al posto di `sleep(1500 ms)`.
`run_starts_the_process_and_stops_on_shutdown` (`:71`) e `shutdown_interrupts_restart_backoff`
restano invariati: non hanno asserzioni che dipendono dal tempo di avvio.

**B — Probe HTTP `/ping` con retry e timeout** (`crates/yggdrasil-server/tests/lifecycle.rs:141-156`)
- Oggi: `sleep(300 ms)` poi `reqwest::get` senza timeout né retry.
- Fix: `reqwest::Client` con timeout di 1 s per richiesta, retry ogni 100 ms fino a 5 s. Le
  asserzioni su status 200 e body `pong` restano. Lo `sleep` fisso sparisce.

**C — Messaggio ARI con l'ultimo errore** (`crates/yggdrasil-server/tests/lifecycle.rs:161-183`)
- Oggi: il ciclo scarta l'errore di `send()`. L'`assert_eq!` mostra `None` oppure
  `Some(401)`, ma non il motivo della connessione fallita.
- Fix: il ciclo conserva l'ultimo errore e l'assert lo include nel messaggio. Stesso client
  con timeout di 1 s della voce B.

**L — Minor updater** (`crates/yggdrasil-updater/src/install.rs`, modulo `tests`)
- `:159`: rimosso `use futures::StreamExt`, già importato da `use super::*`.
- `:250`: timeout di `download_body_stall_hits_timeout` da 300 ms a 1 s. Lo stallo del server
  resta 3 s, quindi il test continua a scadere sul body.

## Fuori scope

- Boilerplate ripetuto in `tests/extensions.rs` e `tests/trunks.rs` (estetico, scartato).
- Cambio del comando della suite completa.
- Temi 2 e 3 del backlog residuo.

## Documentazione

- `docs/progress/STATE.md:71-73`: la nota "vanno eseguiti con `--test-threads=1`" sui test
  `lifecycle` del supervisor viene aggiornata: non è più richiesto per quei file.
- Voce di chiusura in `docs/progress/JOURNAL.md`.

## Verifica

- 10 run consecutivi di `cargo test -p yggdrasil-asterisk-supervisor --test lifecycle` e 10 di
  `cargo test -p yggdrasil-server --test lifecycle`, senza `--test-threads=1`: tutti verdi.
- Nessuna occorrenza di `FAKE_ASTERISK_` né di `set_var` nei due crate.
- `cargo test --workspace -- --test-threads=1`: 298 test passati, 0 falliti (nessun test
  aggiunto o rimosso).
- `cargo clippy --workspace --all-targets -- -D warnings` e `cargo fmt --all --check` puliti.
- Output di build e test su file, con `echo EXIT_CODE=$?`.
