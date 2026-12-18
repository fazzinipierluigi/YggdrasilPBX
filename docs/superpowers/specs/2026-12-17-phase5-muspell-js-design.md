# `muspell`, isolamento e JavaScript (Fase 5, pezzo 4) — spec

Data: 2026-12-17. Scomposizione: `docs/superpowers/specs/2026-12-16-phase5-decomposition.md`,
«Decisioni dell'utente» (1, 4, 7), «Regole comuni», «Pezzo 4 — `muspell`, isolamento e
JavaScript» e «Lasciato alle spec dei pezzi». Pezzo 1: `2026-12-16-phase5-vault-design.md`
(§7.3 `resolve`, §9.2 chiave maestra in `/var/lib/yggdrasil/vault/master.key`, §13 controllo 18).
Pezzo 2: `2026-12-17-phase5-engine-actuators-design.md` (§8.4 errori, §9 variabili, §11 limiti,
§12 rete e segreti, §14 registro, §20 «Interfacce per i pezzi 3-6», Ruling 23). Pezzo 3:
`2026-12-17-phase5-dynamic-routes-design.md` (§9 riga 14, §10.2 uscite, §13
`FlowSecretReferences`). ADR-0002 (sandbox), ADR-0007 con il paragrafo del pezzo 3
(`docs/progress/DECISIONS.md`). Kickoff §6.2, catalogo §12.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta nostra]** e raccolte in fondo (§30) nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`. Le poche scelte che toccano la sicurezza
in modo irreversibile sono ripetute nella §31 perché l'utente le confermi.

**Il pezzo si divide in due** (§6): **4a** (`muspell`, isolamento, JavaScript, entità Script con
permessi di rete e di credenziale, passo Script, distribuzione, f5d casi 1-22) e **4b**
(`ExecGrant`: richiesta, approvazione della piattaforma, lanciatore isolato, f5d casi 23-34).
Questa spec dettaglia **completamente entrambi**; ognuno ha il suo piano, il suo branch e il suo
merge. Riepilogo:

| | 4a | 4b |
|---|---|---|
| Branch | `feat/phase5-muspell-js` | `feat/phase5-exec-grant` |
| ADR | **ADR-0008** nuova (§8) | aggiunta «Pezzo 4b» ad ADR-0008 |
| Migrazioni | `HEIMDALL_MIGRATIONS` **2** (`scripts`); seed ACL **18** | `SANDBOX_MIGRATIONS` **1** nel database di controllo (`script_exec_approvals`) |
| Moduli RBAC | `Scripts`: **28 moduli, 24 concedibili** | nessuno |
| `check-security` | controllo **19** «Isolamento degli script» | 19 esteso (programmi cambiati) |
| Rotte v1 | **7** del tenant | **5** della piattaforma |
| Prova | f5d casi 1-22 | f5d casi 23-34 |
| Task | ~11, il primo è la prova del kernel e di musl (§28.3) | ~7 |

## 1. Perché

I passi del pezzo 2 coprono il caso comune (una richiesta, una condizione, una destinazione), ma
un CRM vero restituisce strutture da trasformare: «moroso se ha più di due fatture scadute da 30
giorni, tranne i clienti premium». Scriverlo con `if` e `set` è impossibile o illeggibile. Il passo
Script lascia all'amministratore poche righe di JavaScript, **senza** che quelle righe possano
leggere i file del server, aprire reti a piacere, lanciare programmi o vedere le credenziali. Il
server gira come utente `yggdrasil`, che possiede `/var/lib/yggdrasil` (binari, chiave maestra del
portafoglio): uno script che sfugge all'isolamento legge i segreti di tutti i tenant o sostituisce
il binario. L'isolamento non è un'opzione.

## 2. Obiettivi

1. Binario `muspell` (una istanza per esecuzione) con Landlock, seccomp, `rlimit` e
   `no_new_privs`, applicati prima di toccare il codice dello script; verifica del kernel
   all'avvio e in `check-security` (controllo 19); comportamento dichiarato senza supporto (§10.6).
2. JavaScript con rquickjs (QuickJS-NG), senza moduli `std`/`os`, senza `import`, con limite di
   memoria e interruzione allo scadere del tempo.
3. Una libreria minima: variabili della chiamata in ingresso, ritorno di variabili o di una
   destinazione dichiarata, `log`, `http` **mediato dal server** (lista di host, protezione SSRF,
   reti interne aperte), credenziali del portafoglio **solo per riferimento**.
4. Entità **Script** del tenant (codice, permessi, revisione, impronta) e passo `script` nei due
   domini, con `on_error`, tempo del passo e destinazioni dichiarate (Ruling 23 del pezzo 2).
5. `ExecGrant` (4b): richiesta del tenant, approvazione o rifiuto della piattaforma, legata
   all'impronta del codice, della richiesta e del programma; il programma gira in un processo
   isolato separato dall'interprete.
6. `PbxApiGrant` e `FsGrant` esistono come tipi e sono sempre rifiutati (decisione 7).
7. Distribuzione di `muspell` nel tarball (statico, musl) e in `install.sh`, uguale su debian-12
   e alpine-3.22.
8. Modulo `Scripts`, v1, pannello, TUI, audit; pagina della piattaforma per le approvazioni (4b).
9. Prove di fuga (file, rete, `exec`, tempo, memoria, segreti) nella sezione f5d.

## 3. Non obiettivi (questo pezzo)

- Python (pezzo 5) e driver dei database (pezzo 6): il protocollo e l'entità li prevedono
  (`language`), il codice no.
- API del centralino per gli script (`PbxApiGrant`, Fase 6), accesso ai file (`FsGrant`).
- Rete per i programmi lanciati con `ExecGrant` (§16.6, §31).
- Istanze di `muspell` tenute pronte (pool): ADR-0002 e scomposizione, pezzo 5.
- Esecuzione di prova di uno script senza chiamata (backlog, come il pezzo 3): c'è solo la
  verifica della sintassi (§13.4).
- Storico delle versioni del codice: si tiene la revisione corrente e la sua impronta (§13.1).
- Supporto di architetture diverse da x86_64 (la release è solo x86_64).

## 4. Anti-obiettivi

- Uno script che, senza permesso, legge un file, apre una connessione, lancia un programma,
  manda un segnale a un altro processo o vede la memoria di un altro processo.
- Il valore di una credenziale leggibile dal codice dello script, anche passando da un server
  remoto che lo rimanda indietro.
- Uno script che gira **senza** isolamento perché il kernel non lo offre (nessun ripiego
  silenzioso, nessuna opzione per spegnerlo).
- Un `ExecGrant` approvato che resta valido dopo una modifica del codice o della richiesta (il
  file del programma può cambiare: decisione dell'utente, §16.6).
- Un'approvazione scritta dove il tenant può scrivere.
- Una chiamata ferma perché uno script è lento, in un ciclo infinito o esaurisce la memoria.
- Un comportamento diverso fra debian-12 e alpine-3.22.

## 5. Stato attuale

- `muspell/` (radice del repository, membro del workspace): `main.rs` di 3 righe, dipende da
  `yggdrasil-shared`.
- `crates/yggdrasil-sandbox`: `lib.rs` vuoto; è in `[workspace.dependencies]` ma nessun crate lo
  usa (avviso di clippy «consider removing the workspace dependency `yggdrasil-sandbox`»): il
  pezzo lo fa usare a `muspell` e al server e l'avviso sparisce.
- Motore `yggdrasil-heimdall`: `Step` in `yggdrasil-wire/src/flow.rs:23` (8 varianti,
  `deny_unknown_fields`, lettura tramite `StepIn`), `compile(&[Step], Mode)` (`compile.rs:120`),
  `CStep` (`compile.rs:62`), `run(RunInput, &dyn CallPort, &dyn HttpPort, &dyn SecretPort)`
  (`engine.rs:87`), `on_error` solo su `http` (`engine.rs:358`), porte in `ports.rs`, limiti in
  `limits.rs`, codici in `error.rs` (12 codici), maschera in `mask.rs` (valore, base64 di
  `basic`, percent-encoding), registro `flow_runs` con `HEIMDALL_MIGRATIONS` 1 (`runs.rs:481`).
- Server: `flows/http_port.rs` (`ServerHttp`, `VaultSecrets`), `flows/session.rs` (due tipi di
  flusso), `webhooks/net.rs` (`TenantResolver`, `check_addresses`, `send_step`, reti aperte del
  tenant), `FlowSecretReferences`.
- Servizio: `yggdrasil.service` con `User=yggdrasil`, `NoNewPrivileges=yes`,
  `ProtectSystem=strict`, `ReadWritePaths=/var/lib/yggdrasil …`; OpenRC con `supervise-daemon`
  come utente `yggdrasil` e `no_new_privs`. Nessun `SystemCallFilter`.
- Release: `packaging/container-build-release.sh` compila per `x86_64-unknown-linux-musl`
  (statici) in Debian 12 con `musl-tools`; il tarball contiene `VERSION`, `yggdrasil`, unit e
  script OpenRC.
- Controlli di sicurezza 1-18; moduli RBAC 27 (23 concedibili); seed ACL 17;
  `TELEPHONY_MIGRATIONS` 22; `HEIMDALL_MIGRATIONS` 1; prove end-to-end fino a f5c; i container di
  prova girano `--privileged` (nessun profilo seccomp di Docker; Landlock è quello del kernel
  dell'host).

## 6. Scomposizione: 4a e 4b

Il pezzo come scritto nella scomposizione contiene quattro sistemi nuovi (processo isolato,
interprete, entità con permessi, flusso di approvazione della piattaforma) più distribuzione e
prove di fuga: in un solo piano sarebbero ~18 task, oltre la misura dei pezzi precedenti (9-11).
**[scelta nostra]** (Ruling 1):

- **4a** — tutto tranne `ExecGrant`: `muspell` con i modi `probe`, `check` e `run`;
  `yggdrasil-sandbox` (protocollo, profili, client); controllo 19; entità Script con permessi di
  rete e di credenziale; passo `script`; registro; modulo `Scripts`; v1, pannello, TUI;
  distribuzione; f5d casi 1-22. Il tipo `ExecGrant` esiste già nel modello (`exec: []`) ma
  qualunque richiesta è 422 «disponibile con il pezzo 4b» fino al merge di 4b. Da solo dà il
  valore principale (uscita della fase, punto 4, senza `exec`).
- **4b** — `ExecGrant`: richiesta sul singolo script, raccolta della piattaforma
  (`script_exec_approvals`), controlli sul file del programma, approvazione, rifiuto, revoca,
  modo `exec` di `muspell` (lanciatore), profilo seccomp `exec`, regole Landlock di esecuzione,
  pagina e TUI della piattaforma, controllo 19 esteso, f5d casi 23-34.

4b dipende da 4a e non cambia nessuna sua interfaccia: aggiunge un messaggio al protocollo
(`exec`) già riservato in 4a (§9.3).

## 7. Dove sta il codice

| Crate | Contenuto |
|---|---|
| `yggdrasil-sandbox` | Protocollo (cornici, messaggi, versione) senza dipendenze pesanti; feature **`apply`** (Landlock, seccomp, `rlimit`, `prctl`: usata da `muspell`); feature **`client`** (tokio: avvio del processo, cornici asincrone, uccisione del gruppo, sonda; usata dal server). Profili `run` ed `exec` come dati puri, provati in unità. |
| `muspell` | Binario sincrono, un thread, senza tokio. Modi: `probe`, `check`, `run` (4a), `exec` (4b). Dipende da `yggdrasil-sandbox` (`apply`), `rquickjs`, `serde_json`; **non** più da `yggdrasil-shared`. |
| `yggdrasil-wire` | `flow.rs`: `Step::Script(ScriptStep)`; modulo nuovo `scripts.rs` con i tipi di vista e dei permessi (`NetworkGrant`, `CredentialGrant`, `ExecGrant`, `ArgRule`, `GrantStatus`; `PbxApiGrant` e `FsGrant` come varianti rifiutate). |
| `yggdrasil-heimdall` | `ScriptPort` in `ports.rs`; `CStep::Script` in `compile.rs`; passo nel motore; codici nuovi in `error.rs`; limiti in `limits.rs`; `scripts.rs` (collezione `scripts`, CRUD, migrazione 2); registro (§19). |
| `yggdrasil-telephony` | `config_gen_apps.rs`: exten `g…` anche per le destinazioni dei passi `script`; `references.rs`: destinazioni dello script nel grafo (giri e catene) e riferimento `Ref::Script` per il blocco della cancellazione. |
| `yggdrasil-server` | `flows/script_port.rs` (`ServerScripts`: avvio, mediazione HTTP e `exec`, maschere, limitatore dei processi); `services/scripts.rs`; `api_v1/scripts.rs`; `ui_scripts.rs`; `tui_channel/scripts.rs`; `security/check.rs` controllo 19; 4b: `services/script_approvals.rs`, `api_v1/platform_scripts.rs`, `ui_platform_scripts.rs`. |
| `yggdrasil-ui`, `yggdrasil-tui` | pagine e schermate Script; scheda del passo `script` nell'editor comune (`flow_steps.rs`); 4b: pagina e schermata delle approvazioni. |
| `yggdrasil-acl` | `Module::Scripts`, seed 18. |
| `packaging` | `muspell` nel tarball, in `install.sh`, nelle prove di installazione; sezione f5d. |

## 8. ADR-0008 — Sandbox degli script in Fase 5

Testo da aggiungere a `docs/progress/DECISIONS.md` nel primo task del piano 4a. Si costruisce su
ADR-0002 (che resta valida: linguaggi, primitive, permessi tipizzati, default-deny) e la precisa.

- **Stato**: DECISA (2026-12-17, Fase 5, pezzo 4; scelte del progettista, l'utente ha chiesto
  di procedere senza domande; punti da confermare nella §31 della spec).
- **Contesto**: ADR-0002 compone Landlock, seccomp e `rlimit` per ogni esecuzione e segnala due
  limiti: Landlock filtra la rete per porta e non per host (e solo da Linux 6.7), e `exec` va
  ammesso solo con un permesso. Il server gira come `yggdrasil`, proprietario della cartella dati
  (binari, chiave maestra del portafoglio): ogni processo figlio ha gli stessi diritti finché non
  li perde.
- **Decisione**:
  - **Un processo per esecuzione**: il server avvia `muspell run` per ogni passo `script`; nessun
    pool. Comunicazione su stdin/stdout con cornici JSON prefissate dalla lunghezza (§9).
  - **Nessuna rete nel processo dello script**: seccomp vieta `socket` del tutto; ogni richiesta
    HTTP passa al server come messaggio, e il server applica la lista di host dello script, la
    protezione SSRF dei webhook e le reti interne aperte. Il limite di Landlock sugli host non
    serve più.
  - **Nessun file nel processo dello script**: Landlock senza alcuna regola (ogni accesso al file
    system negato), applicato prima di leggere il codice.
  - **Credenziali solo nel server**: lo script nomina un permesso di credenziale; il server
    inserisce il valore nella richiesta e maschera ogni sua eco nella risposta prima di
    restituirla.
  - **`exec` fuori dall'interprete** (pezzo 4b): il processo che esegue JavaScript non ha mai
    `execve`. Lo script chiede al server di lanciare un programma approvato; il server avvia un
    **lanciatore** separato (`muspell exec`) che applica un profilo proprio (Landlock: esecuzione
    solo del programma e del suo interprete, lettura delle sole librerie di sistema; seccomp:
    niente rete né segnali ad altri processi) e fa `execve`.
  - **Senza supporto del kernel, niente script** (fail closed): se la sonda (`muspell probe`) non
    conferma Landlock (ABI ≥ 1), seccomp e `no_new_privs`, ogni passo `script` fallisce con
    `sandbox`, il controllo 19 lo segnala e pannello e TUI lo mostrano. Nessuna opzione per
    eseguire senza isolamento.
  - **Stesso utente, nessun namespace**: il servizio non ha privilegi per cambiare utente; non si
    usano user namespace (non garantiti sui kernel delle due distribuzioni con systemd e OpenRC).
    La separazione fra script dello stesso utente viene da Landlock (niente `/proc`) e seccomp
    (niente `ptrace`, `kill`, `process_vm_*`).
- **Conseguenze**: un processo in più per passo (pochi millisecondi con un binario statico);
  la rete degli script è lenta quanto quella del server (un salto in più); il programma di un
  `ExecGrant` non ha rete; i kernel senza Landlock (prima di 5.13 o con Landlock non attivo fra
  gli LSM) non eseguono script.
- **Scartate**: rete diretta con Landlock ABI 4 (solo porte, non su Debian 12 con 6.1); un
  proxy HTTP locale per gli script (un socket in più da proteggere); pool di processi (stato
  condiviso fra esecuzioni di tenant diversi); `execve` nel processo dell'interprete con seccomp
  (seccomp non legge il percorso: tutto il controllo resterebbe a Landlock nello stesso processo
  che esegue codice non fidato); esecuzione degradata con un avviso (il figlio leggerebbe
  `master.key`).

## 9. Modello di processo

### 9.1 Avvio

- Il server trova `muspell` accanto al proprio eseguibile (`/proc/self/exe` risolto, quindi
  `/var/lib/yggdrasil/versions/<ver>/muspell` dietro `current/`); `config.toml` `[scripts]
  muspell = "<percorso>"` lo sostituisce (sviluppo e prove). Se manca: sonda fallita, controllo
  19 in errore, script non eseguibili.
- `tokio::process::Command` con: ambiente vuoto (`env_clear`, solo `LANG=C.UTF-8`); cartella
  `/`; stdin, stdout e stderr in pipe; `process_group(0)` (un gruppo nuovo per processo);
  `kill_on_drop(true)`. Argomenti: solo il modo (`run`, `check`, `probe`, `exec`); nient'altro
  in `argv` (niente dati nei `ps`).
- Una guardia (`ScriptChild`) uccide **il gruppo** (`kill(-pgid, SIGKILL)`) alla caduta: fine del
  tempo del passo, del tempo complessivo, riaggancio del chiamante, errore di protocollo.
- `muspell` all'avvio: `prctl(PR_SET_PDEATHSIG, SIGKILL)` e controllo che `getppid()` non sia
  cambiato (server morto prima del `prctl`: esce); `PR_SET_DUMPABLE 0`; `close_range(3, ~0)`.

### 9.2 Cornici

- Ogni messaggio è una **cornice**: 4 byte di lunghezza (big-endian, `u32`) seguiti da JSON UTF-8.
- Lunghezza massima **1 MiB** in entrambe le direzioni; oltre, chi legge chiude: il server uccide
  il processo e il passo fallisce con `script` («messaggio troppo grande»).
- Ogni messaggio ha `"t"` (tipo) e `"v": 1` nel primo (`init`); una versione diversa è un errore
  di protocollo (`sandbox`).
- stderr: il server ne legge al più 16 KiB, li scrive nel log a livello `debug` dopo la maschera
  dei segreti della corsa, mai nel registro (porta solo i messaggi di panico di Rust).

### 9.3 Messaggi

Dal server a `muspell`:

| `t` | Campi | Quando |
|---|---|---|
| `init` | `v`, `mode` (`run`\|`check`\|`probe`\|`exec`), `language` (`javascript`), `code`, `vars` (oggetto piatto nome → testo), `deadline_ms` (millisecondi rimasti), `limits` (`heap_mb`, `stack_kb`, `max_http`, `max_exec`, `max_log_lines`), `outputs` (nomi), `destinations` (chiavi), `http_grants` (nomi dei permessi di credenziale, senza valori), `exec_grants` (nomi), `exec` (solo modo `exec`, §16.5) | primo messaggio, sempre |
| `http_reply` | `id`, `ok` { `status`, `headers` [[nome, valore]], `body` (testo) } oppure `err` { `code` } | risposta a `http` |
| `exec_reply` | `id`, `ok` { `exit`, `signal`, `stdout`, `stderr`, `timed_out` } oppure `err` { `code` } | risposta a `exec` (4b) |

Da `muspell` al server:

| `t` | Campi | Quando |
|---|---|---|
| `ready` | `landlock_abi`, `seccomp` (`true`), `no_new_privs` (`true`) | dopo l'isolamento, prima di leggere `code` come programma |
| `http` | `id`, `method`, `url`, `headers`, `body`, `credential` (nome o assente), `timeout_ms` | `http.request` |
| `exec` | `id`, `grant` (nome), `args`, `stdin` | `exec.run` (4b; in 4a il server risponde `err` `not_granted`) |
| `log` | `level` (`info`\|`warn`), `text` | `log.info`/`log.warn` |
| `result` | `vars` (oggetto nome → testo), `destination` (chiave o `null`) | fine riuscita |
| `error` | `kind` (`exception`\|`memory`\|`interrupted`\|`invalid_result`\|`syntax`), `message`, `line`, `column` | fine con errore |
| `checked` | — | modo `check` senza errori |

- Le richieste `http` ed `exec` sono **sincrone** per lo script: `muspell` scrive la cornice e
  resta in lettura fino alla risposta con lo stesso `id`. Un solo messaggio in volo.
- Il server non risponde a un `http`/`exec` dopo `max_http`/`max_exec`: `err` `limit`.
- Un messaggio fuori sequenza (secondo `ready`, `result` prima di `ready`, tipo sconosciuto) è un
  errore di protocollo: uccisione, codice `sandbox`, `warn` nel log.

### 9.4 Ciclo di una corsa

1. Il server acquisisce un permesso del limitatore dei processi (§18), avvia `muspell run` e
   scrive `init`.
2. `muspell` legge `init` (dati del server, fidati), applica l'isolamento (§10.2), manda
   `ready`. Il server controlla che `landlock_abi` ≥ 1 e i due `true`; altrimenti uccide (`sandbox`).
3. `muspell` compila ed esegue il codice, chiama `main(vars)` (§12.1), scambia `http`/`log`/`exec`,
   manda `result` o `error` ed esce con 0.
4. Il server attende l'uscita (al più 200 ms dopo il messaggio finale, poi uccide) e traduce
   l'esito (§14.4).

## 10. Isolamento

### 10.1 Livelli

| Livello | Modo `run`/`check`/`probe` | Modo `exec` (4b) |
|---|---|---|
| `no_new_privs` | ereditato dal servizio, riaffermato con `prctl` | idem |
| Utente | `yggdrasil` (nessun cambio) | idem |
| `rlimit` | §10.4 | §16.5 |
| Landlock | tutti i diritti sul file system gestiti, **nessuna regola**: niente lettura, scrittura, esecuzione, elenco | esecuzione del programma e del suo interprete; lettura di librerie e pochi file di `/etc`; lettura dei `read_paths` approvati; lettura e scrittura di `/dev/null`, lettura di `/dev/urandom` |
| Landlock, rete (ABI ≥ 4) | `bind`/`connect` TCP negati se disponibili (difesa in più; la vera è seccomp) | idem |
| Landlock, ambiti (ABI ≥ 6) | segnali e socket astratti limitati al dominio | idem |
| seccomp | lista ammessa stretta, azione predefinita `KILL_PROCESS` (§10.3) | lista negata (§16.5), azione `ERRNO(EPERM)` |

### 10.2 Ordine (modo `run`)

1. `PR_SET_PDEATHSIG`, `PR_SET_DUMPABLE 0`, `PR_SET_NO_NEW_PRIVS`, chiusura dei descrittori oltre
   il 2.
2. Lettura di `init` (prima di ogni isolamento: sono dati del server).
3. `setrlimit` (§10.4).
4. Landlock: `Ruleset` con `handle_access(AccessFs::from_all(ABI::V1))` come **requisito**
   (`CompatLevel::HardRequirement`), i diritti delle ABI successive e la rete in
   `BestEffort`; `restrict_self()`; stato `FullyEnforced` o `PartiallyEnforced` con ABI ≥ 1,
   altrimenti uscita con `error` `kind: sandbox` (il server traduce `sandbox`).
5. Creazione del runtime QuickJS (alloca la memoria prima del filtro, così il filtro non deve
   ammettere chiamate di inizializzazione).
6. seccomp: filtro `run` caricato con `seccompiler` (`SECCOMP_FILTER_FLAG_TSYNC` non serve: un
   solo thread).
7. `ready`, poi esecuzione.

`check` e `probe` usano lo stesso ordine e lo stesso profilo di `run`.

### 10.3 Filtro seccomp `run`

Lista ammessa **[scelta nostra]** (Ruling 5); tutto il resto `SECCOMP_RET_KILL_PROCESS`;
architettura controllata (`AUDIT_ARCH_X86_64`, chiamate x32 rifiutate):

- `read`, `write` (solo descrittori 0, 1, 2), `close`, `exit`, `exit_group`;
- `brk`, `mmap` e `mprotect` **senza `PROT_EXEC`**, `munmap`, `mremap`, `madvise`;
- `rt_sigreturn`, `rt_sigprocmask`, `rt_sigaction`, `sigaltstack`;
- `futex`, `clock_gettime`, `clock_nanosleep`, `gettimeofday`, `getrandom`;
- `getpid`, `gettid`, `tgkill` **solo verso il proprio pid** (costante nel filtro: `abort`);
- `fstat`/`newfstatat`/`statx` **solo sui descrittori 0-2** con percorso vuoto, `lseek`,
  `ioctl(TCGETS)` sui descrittori 0-2 (rifiuti silenziosi della libreria standard), `poll`/
  `ppoll`.

L'elenco esatto si fissa nel Task 1 con `strace -f` su `muspell run` di uno script che usa ogni
funzione della libreria (§28.3); ogni chiamata in più va motivata nel commento del profilo e nel
test `run_profile_is_the_documented_one`. Nessuna di queste apre file, socket o processi.

### 10.4 `rlimit` del modo `run`

| Risorsa | Valore |
|---|---|
| `RLIMIT_AS` | 256 MiB |
| `RLIMIT_CPU` | `timeout_s` + 1 s (morbido), + 2 s (rigido) |
| `RLIMIT_NOFILE` | 8 |
| `RLIMIT_FSIZE` | 0 |
| `RLIMIT_CORE` | 0 |
| `RLIMIT_MEMLOCK` | 0 |

`RLIMIT_NPROC` non si usa **[scelta nostra]** (Ruling 6): conta tutti i processi e i thread
dell'utente `yggdrasil` (Asterisk ne ha centinaia) e quindi non limita un figlio; `fork` e `clone`
sono già vietati da seccomp.

### 10.5 Sonda

`muspell probe` applica il profilo `run` e prova, in quest'ordine, operazioni che devono
fallire: `open` di un percorso passato in `init.code` (di norma `<data_dir>/vault/master.key`, poi
`/etc/passwd`) → atteso `EACCES` da Landlock; poi manda `ready` con l'esito; infine chiama
`socket(AF_INET, …)` → atteso **SIGSYS** (uccisione da seccomp). Il server accetta la sonda solo
con: `ready` ricevuto, entrambe le `open` rifiutate con `EACCES`, uscita per SIGSYS. Ogni altro
esito è «isolamento non disponibile» con il motivo (Landlock assente o non attivo, ABI, seccomp
assente, binario mancante, uscita inattesa).

La sonda gira all'avvio del server (in background, non blocca l'avvio), ogni 6 ore, a ogni
`check-security` e dopo un aggiornamento. Esito in memoria (`SandboxStatus { available, abi,
reason, checked_at }`) e nella v1 (§22).

### 10.6 Kernel senza Landlock o seccomp

**Fail closed** **[scelta nostra]** (Ruling 4, §31):

- ogni passo `script` fallisce subito con `sandbox` (senza avviare `muspell run`): nell'attuatore
  `on_error` o `err`, nell'instradamento dinamico `on_error` o ripiego;
- controllo 19 in **errore** se almeno un tenant ha uno script usato da un passo, in **avviso**
  altrimenti; il dettaglio dice cosa manca e come attivarlo (Landlock fra gli LSM: `lsm=…,landlock`
  nella riga di comando del kernel, kernel ≥ 5.13);
- pannello e TUI: `Alert` non chiudibile in cima a «Script» e sulla scheda dei passi `script`
  («Gli script non possono girare su questo server: …»); la v1 lo dice in `GET
  /api/v1/scripts/sandbox`;
- salvare uno script resta possibile; la verifica della sintassi (§13.4) è saltata e il dettaglio
  porta `problems: ["sandbox_unavailable"]`.

Nessuna chiave di configurazione permette di eseguire senza isolamento: con l'utente del servizio
proprietario di `master.key` e dei binari, un ripiego degradato equivale a nessun isolamento.

## 11. Runtime JavaScript

- **rquickjs** (QuickJS-NG), versione fissata nel Task 1 con `cargo info rquickjs` (attesa ≥
  0.9), `default-features = false`; nessuna feature `loader`, `futures`, `dyn-load`,
  `allocator` di sistema esterno. Nessun modulo `std`/`os` (rquickjs non include
  `quickjs-libc`): nel contesto ci sono solo gli oggetti di ECMAScript e la libreria della §12.
- Il codice si valuta come **script**, non come modulo: `import`/`export` sono errori di
  sintassi; `import()` dinamico rifiuta (nessun loader). `eval` e `Function` restano (stesso
  isolamento).
- **Memoria**: `Runtime::set_memory_limit(64 MiB)`; `set_max_stack_size(512 KiB)`;
  `set_gc_threshold(8 MiB)`. Superato il limite QuickJS lancia `out of memory`: `muspell` manda
  `error` `kind: memory`.
- **Tempo**: `set_interrupt_handler` controlla ogni ~10 000 operazioni (contatore interno di
  QuickJS) il `deadline_ms` ricevuto meno 100 ms; scaduto, interrompe (`kind: interrupted`).
  Durante un'attesa di `http`/`exec` vale il tempo del server. Ultima difesa: `RLIMIT_CPU` e
  l'uccisione del gruppo.
- **Promesse**: dopo `main` si eseguono i lavori in coda (`execute_pending_job`) finché ce ne
  sono; una `Promise` restituita da `main` si attende così. Non c'è un ciclo di eventi né timer
  (`setTimeout` non esiste).
- **Determinismo**: non richiesto. `Date` dà l'ora reale in UTC (nessuna `TZ`); `Math.random`
  usa `getrandom`. L'ora del tenant è nelle variabili `now.*`.
- **musl**: `rquickjs-sys` compila QuickJS-NG con `cc`; nel container della release serve
  `CC_x86_64_unknown_linux_musl=musl-gcc` (pacchetto `musl-tools`, già installato). Se le
  binding pregenerate di `rquickjs-sys` non coprono `x86_64-unknown-linux-musl`, il Task 1 attiva
  la feature `bindgen` e aggiunge `libclang-dev` al container (§25).

## 12. API dello script

### 12.1 Forma

```js
function main(vars) {
  const r = http.request({ url: "https://crm.example.com/clienti/" +
                                encodeURIComponent(vars["caller.number"]),
                           credential: "crm" });
  if (r.status !== 200) { log.warn("CRM: " + r.status); return; }
  const c = r.json();
  const scadute = c.fatture.filter(f => f.scaduta && f.giorni > 30).length;
  if (scadute > 2 && !c.premium) {
    return { vars: { moroso: "si" }, destination: "amministrazione" };
  }
  return { vars: { moroso: "no" } };
}
```

- Lo script deve definire una funzione globale `main`. Il codice di primo livello gira una volta
  (dichiarazioni, costanti), poi `muspell` chiama `main(vars)`. Senza `main`: `error`
  `invalid_result` («`main` non definita»).
- `vars`: oggetto **congelato**, piatto, con tutte le variabili della sequenza al momento del
  passo (predefinite col punto, `vars["caller.number"]`, e dell'utente), valori testo. Nessun
  segreto è mai una variabile (pezzo 2 §12).
- Ritorno: `undefined`/`null` (nessun effetto) oppure un oggetto con soli `vars` e
  `destination` (altre chiavi: `invalid_result`).
  - `vars`: chiavi fra gli `outputs` del passo (altre: `invalid_result`); valori `string`,
    `number`, `boolean`, `null` (→ `""`) convertiti in testo; oggetti e array con
    `JSON.stringify`. Un valore oltre 4 KiB è `invalid_result` (niente troncamento silenzioso).
  - `destination`: una delle chiavi dichiarate nel passo (§14.1) o `null`. Una chiave sconosciuta
    è `invalid_result`.
- Un'eccezione non catturata è `error` `kind: exception` con messaggio (al più 512 caratteri) e
  riga.

### 12.2 Oggetti globali

| Oggetto | Funzione | Comportamento |
|---|---|---|
| `log` | `info(text)`, `warn(text)` | Una riga nel registro (§19); al più 50 righe da 500 caratteri, oltre si ignorano con una nota. |
| `http` | `request({ method, url, headers, body, credential, timeout_ms })` | Sincrona. `method` predefinito `GET` (`GET`, `HEAD`, `POST`, `PUT`, `PATCH`, `DELETE`); `headers` oggetto nome → testo; `body` testo (al più 16 KiB) o oggetto (serializzato JSON con `Content-Type: application/json`); `credential` nome di un permesso di credenziale (§13.2); `timeout_ms` al più il tempo rimasto. Restituisce `{ status, headers, body, json() }` per **ogni** stato (anche 4xx/5xx: decide lo script). Errori: eccezione `HttpError` con `code` (§15.3). |
| `exec` | `run(nome, args, { stdin })` | 4b (§16.4). In 4a lancia `ExecError` `not_granted`. |

Nient'altro: niente `fetch`, `require`, `process`, `console`. Un `console.log` è un
`ReferenceError` a tempo di esecuzione (la verifica controlla solo la sintassi): la UI lo ricorda
accanto all'editor e indica `log.info`.

## 13. Risorsa Script

### 13.1 Campi

| Campo | Tipo | Note |
|---|---|---|
| `id` | ObjectId | identità per i passi, la v1, il registro e le approvazioni |
| `name` | identificatore | `validate_identifier` (1-64), unico nel tenant, **modificabile** (i passi citano l'`id`) |
| `description` | stringa 0-500 | |
| `language` | `javascript` | unico valore nel pezzo 4; `python` dal pezzo 5 |
| `code` | testo | 1 B - **64 KiB**, UTF-8, niente byte NUL |
| `code_sha256` | esadecimale | calcolato dal server su `code` (byte esatti) |
| `revision` | intero | +1 a ogni modifica di `code` |
| `network` | lista di `NetworkGrant` | §13.2, al più 10 |
| `credentials` | lista di `CredentialGrant` | §13.2, al più 10 |
| `exec` | lista di `ExecGrant` | §16, al più 4; in 4a sempre vuota (422 se non vuota) |
| `created_at`, `updated_at`, `updated_by` | | |
| `used_by` | lista | solo nel dettaglio: attuatori e instradamenti che lo usano |
| `problems` | lista | solo nel dettaglio: `sandbox_unavailable`, `secret_missing:<nome>`, `host_without_network:<nome>` |

Nessuno storico del codice **[scelta nostra]** (Ruling 9): l'audit registra che il codice è
cambiato (revisione e impronta corta), non il contenuto.

### 13.2 Permessi tipizzati (ADR-0002)

```json
{ "network": [ { "host": "crm.example.com", "scheme": "https", "port": 443 },
               { "host": "192.168.10.5", "scheme": "http", "port": 8080 } ],
  "credentials": [ { "name": "crm", "secret_id": "6760…", "mode": "bearer",
                     "hosts": ["crm.example.com"] } ],
  "exec": [] }
```

- **`NetworkGrant`**: `host` (nome DNS in minuscolo senza punto finale, o IP letterale non in una
  classe vietata da `webhooks::net`), `scheme` (`https`\|`http`), `port` (predefinita 443/80).
  Corrispondenza **esatta** di schema, host e porta **[scelta nostra]** (Ruling 10): niente
  caratteri jolly. `http` si salva ma a tempo di esecuzione vale solo verso le reti interne aperte
  al tenant (`insecure` altrimenti), come il passo HTTP.
- **`CredentialGrant`**: `name` (identificatore dello script, unico), `secret_id`, `mode`
  (`bearer`, `basic`, `header` con `header_name`, `query` con `param`: stesse regole di
  compatibilità del pezzo 2 §12), `hosts` (1-10 host, ognuno presente in `network`). Il valore si
  inserisce **solo** in richieste verso quegli host: è il legame segreto-origini ammesse rimasto
  nel backlog del pezzo 2.
- **Nessun permesso di lettura dei segreti** **[scelta nostra]** (Ruling 11, §31): nel pezzo 4
  una credenziale si usa solo come intestazione, `basic` o parametro; `"mode": "read"` è 422 («le
  credenziali non sono leggibili dagli script»).
- **`ExecGrant`**: §16 (4b).
- **`PbxApiGrant`**, **`FsGrant`**: §17.

Il default è **nessun permesso**: senza `network` lo script non raggiunge nessun host; senza
`credentials` non usa segreti; senza `exec` non lancia programmi.

### 13.3 Chi cambia cosa

- `Scripts: Scrittura`: nome, descrizione, codice, `network`, richieste `exec`.
- `credentials` (aggiungere, togliere, cambiare `secret_id`, `mode` o `hosts`) **e** togliere un
  host di `network` citato da una credenziale: in più **`Vault: Scrittura`** (regola del pezzo 2
  §15: chi sceglie dove va un segreto deve già gestire i segreti). Senza: 403 in v1, pannello e
  TUI. Cambiare il **codice** non lo chiede: il codice non vede il valore e non sceglie l'host
  della credenziale.
- `Vault: Elenco` per elencare le credenziali nel selettore.

### 13.4 Validazione al salvataggio

- Campi e limiti della §13.1-§13.2 → 422 con `field` o `rows` (`network.1.host`).
- `secret_id` esistente nel portafoglio del tenant e compatibile con `mode` → 422 `field`.
- **Sintassi**: il server avvia `muspell check` (stesso isolamento, tempo 2 s, memoria 64 MiB):
  QuickJS compila senza eseguire (`JS_EVAL_FLAG_COMPILE_ONLY`). Errore di sintassi → 422 con
  `field: "code"` e messaggio «riga R, colonna C: …». Con l'isolamento non disponibile la verifica
  si salta (`problems`, §10.6). Con il limitatore pieno si attende al più 2 s, poi si salva senza
  verifica con `problems: ["not_checked"]`.
- `POST /api/v1/scripts/check` (§22) fa la stessa verifica su un codice non salvato.

## 14. Passo Script

### 14.1 Forma

```json
{ "type": "script", "script_id": "6761…", "timeout_s": 5,
  "outputs": ["moroso", "nota"],
  "destinations": [
    { "key": "amministrazione", "destination": { "kind": "extension", "number": "201" } } ],
  "on_error": [ { "type": "set", "var": "moroso", "value": "sconosciuto" } ] }
```

- `Step::Script(ScriptStep)` in `yggdrasil-wire::flow`, letto anche da `StepIn`,
  `deny_unknown_fields`.
- `script_id`: script esistente del tenant (422 `field` altrimenti); nel salvataggio di un flusso
  non serve `Scripts: Lettura`, basta il permesso di scrittura del flusso; il selettore elenca gli
  script con `Scripts: Elenco`.
- `timeout_s`: 1-30, predefinito 5 (regola comune dei passi esterni).
- `outputs`: 0-16 nomi di variabile dell'utente (`[a-z][a-z0-9_]{0,31}`), distinti; contano come
  assegnati per i modelli dei passi successivi e per il tetto di 64 variabili.
- `destinations`: 0-10, `key` identificatore unico nel passo, `destination` statica con le
  regole dei `goto` (esistenza, classe esterna, `g…`, giri, catene).
- `on_error`: come `http` (pezzo 2 §8.4): se presente, un errore lo esegue con `error.code` e la
  sequenza prosegue; se assente, l'errore chiude la sequenza.

### 14.2 Compilazione e riferimenti

- `CStep::Script { script_id, timeout, outputs, destinations, on_error }`; profondità e numero
  dei passi come gli altri; `open_ends` (pezzo 3): un `script` non termina mai una lista (può non
  restituire una destinazione).
- Dialplan: un exten `g…` per ogni destinazione dei passi `script`, come per i `goto` (stesso
  `goto_exten`).
- `references.rs`: le destinazioni dello script sono passi automatici del grafo (giri e catene
  del pezzo 3); `Ref::Script(id)` blocca la cancellazione di uno script usato (409 `in_use` con
  `users`, per esempio `actuator 600 cancello`, `dynamic_route moroso`).
- `FlowSecretReferences` (pezzo 3 §13) legge anche le credenziali degli script: un segreto usato
  da uno script non si cancella (409 con `script <nome>`).

### 14.3 Esecuzione nel motore

- Porta nuova `ScriptPort` in `heimdall::ports`:
  `fn run(&self, request: ScriptRun, timeout: Duration) -> BoxFuture<'_, Result<ScriptOutcome,
  ScriptFailure>>`, con `ScriptRun { script_id, vars, outputs, destinations }` e
  `ScriptOutcome { vars, destination: Option<String>, record: ScriptRecord }`.
- Il motore applica `timeout_s` come per `http` (orologio del passo) e il tempo complessivo;
  cadendo il futuro la porta uccide il processo.
- Riuscita: assegna le `vars` restituite (con le regole del pezzo 2 §9.1); se c'è
  `destination`, termina come un `goto` (`RunEnd::Goto` col percorso del passo).
- `ScriptPort` del server (`ServerScripts`) legge lo script **al momento del passo** (codice e
  permessi correnti), risolve le credenziali solo quando lo script le usa, e media `http`/`exec`.

### 14.4 Codici d'errore

Tre codici nuovi in `StepErrorCode` **[scelta nostra]** (Ruling 12), più quelli esistenti:

| Codice | Quando |
|---|---|
| `timeout` (esistente) | tempo del passo scaduto (interruzione di QuickJS, uccisione del server, `RLIMIT_CPU`) |
| `script` (nuovo) | eccezione non catturata, `invalid_result`, `main` mancante, script cancellato, protocollo violato da uno script (messaggio troppo grande), uscita per un segnale diverso da SIGSYS |
| `memory` (nuovo) | limite di memoria di QuickJS o allocazione fallita sotto `RLIMIT_AS` |
| `sandbox` (nuovo) | isolamento non disponibile, `ready` mancante o incompleto, uscita per **SIGSYS** (violazione di seccomp: `warn` nel log con tenant e script), binario mancante |

Gli errori di `http.request` e `exec.run` sono **eccezioni nello script**, non errori del passo:
lo script li cattura o, se non lo fa, il passo fallisce con `script`.

## 15. Rete e segreti

### 15.1 Mediazione

Per ogni messaggio `http` il server, nell'ordine:

1. limiti (numero di richieste, dimensione del corpo, intestazioni al più 20, URL al più 2048);
2. analisi dell'URL: schema, host, porta; niente credenziali nell'URL; un `NetworkGrant` con
   schema, host e porta uguali, altrimenti `not_granted`;
3. `credential`: permesso esistente e host fra i suoi `hosts`, altrimenti `not_granted`;
   intestazione con lo stesso nome di quella della credenziale → `invalid_request`;
4. invio con il client del tenant di `webhooks::net` (risoluzione controllata di tutti gli
   indirizzi, niente rebinding, `blocked`, `insecure`, nessun redirect seguito, risposta al più
   256 KiB) e il tempo `min(timeout_ms, tempo rimasto)`;
5. maschera della risposta (§15.2) e `http_reply`.

### 15.2 Segreti mai leggibili

- Il valore si ottiene con `Vault::resolve` solo al punto 4, resta in `Zeroizing` e finisce solo
  nella richiesta (`PreparedRequest`, che si azzera alla caduta).
- **Eco**: corpo e valori delle intestazioni della risposta passano per `mask_secret` (valore,
  base64 di `basic`, percent-encoding) con **ogni** credenziale risolta nella corsa, prima di
  arrivare allo script. Un server che rimanda il valore trasformato in altro modo (rovesciato,
  cifrato) resta un rischio accettato: l'host lo sceglie chi ha `Vault: Scrittura` (§13.3).
- Righe di `log`, messaggi d'errore e `vars` restituite passano per la stessa maschera prima del
  registro.

### 15.3 Codici delle eccezioni

`HttpError.code`: `not_granted`, `invalid_request`, `limit`, `timeout`, `network`, `blocked`,
`insecure`, `tls`, `too_large`, `secret_unavailable`. Gli stessi testi del pezzo 2 dove
coincidono.

## 16. `ExecGrant` (pezzo 4b)

### 16.1 Richiesta

```json
{ "exec": [ { "name": "cancello", "path": "/usr/local/bin/apri-varco",
              "args": [ { "literal": "--varco" }, { "pattern": "[0-9]{1,3}" } ],
              "read_paths": ["/etc/apri-varco.conf"],
              "reason": "Apre il varco con il relè della centralina" } ] }
```

- `name` identificatore unico nello script; `reason` 1-500 caratteri (per la piattaforma).
- `path` assoluto, normalizzato (niente `.`, `..`, `//`), sotto uno di **`/usr/bin`,
  `/usr/sbin`, `/usr/local/bin`, `/usr/local/sbin`, `/bin`, `/sbin`, `/opt`** **[scelta nostra]**
  (Ruling 14). Il tenant non riceve informazioni sul file (esistenza, proprietario): i controlli
  sul file li vede solo la piattaforma (§16.3).
- `args`: 0-16 regole, **arità esatta**; `literal` (testo fisso, al più 256 caratteri) o
  `pattern` (regex del crate `regex`, ancorata `^…$` dal server, al più 128 caratteri,
  `size_limit` 64 KiB). Nessun argomento libero.
- `read_paths`: 0-8 percorsi assoluti normalizzati da leggere (file o cartelle), mai sotto
  `/var/lib/yggdrasil`, `/etc/yggdrasil`, `/var/log/yggdrasil`, `/run`, `/proc`, `/sys`, `/dev`,
  `/home`, `/root`, `/tmp`, `/var/tmp` (422).
- `request_sha256` = SHA-256 del JSON canonico di `{path, args, read_paths}` (non di `reason`).
- Ogni salvataggio che cambia `code` o una richiesta crea, per ogni richiesta, un record
  `pending` nella raccolta della piattaforma per la coppia (`code_sha256`, `request_sha256`) se
  non esiste già; i record `pending` di coppie non più correnti diventano `superseded`.
  Togliere una richiesta segna `withdrawn`. Audit `script.exec_request` (soggetto `<script>
  <nome>`, senza codice).

### 16.2 Dove sta l'approvazione

Collezione **`script_exec_approvals`** nel **database di controllo** **[scelta nostra]**
(Ruling 13): il tenant non ha nessuna via di scrittura su quel database, quindi non può
fabbricare un'approvazione. Documento:

```
{ _id, tenant, script_id, script_name, exec_name, revision,
  code_sha256, request_sha256, request: { path, args, read_paths, reason },
  status: pending | approved | refused | revoked | superseded | withdrawn,
  program: { canonical_path, sha256, size, owner_uid, mode, interpreter: { path, sha256 } | null },
  requested_at, requested_by, decided_at, decided_by, note }
```

Indice unico su (`tenant`, `script_id`, `exec_name`, `code_sha256`, `request_sha256`); indice su
`status`. Un ritorno a un codice già approvato ritrova il suo record `approved`.

### 16.3 Approvazione della piattaforma

- Lista dei `pending` (v1 della piattaforma, pannello, TUI) con tenant, script, nome, percorso,
  motivo, data. Il dettaglio mostra **il codice completo** dello script alla revisione richiesta
  (letto dal tenant e confrontato con `code_sha256`: se è già cambiato, il record è `superseded`
  e non si approva), la richiesta e i **controlli sul file**, calcolati all'apertura:
  - `realpath` dentro le cartelle ammesse (§16.1) (un collegamento verso fuori è rifiutato);
  - file regolare, proprietario root, nessuna scrittura per gruppo o altri; ogni cartella
    antenata di root e non scrivibile da altri;
  - formato: ELF (`PT_INTERP` letto per l'interprete dinamico) oppure script con `#!` verso un
    interprete assoluto (non `/usr/bin/env`, non un altro script): l'interprete passa gli stessi
    controlli ed entra nel record;
  - SHA-256 e dimensione del programma e dell'interprete.
  Un controllo fallito rende impossibile l'approvazione (bottone spento, v1 409 `program_invalid`
  con il motivo).
- `approve` (con nota facoltativa) scrive `program` e `approved`; `refuse` (nota obbligatoria)
  scrive `refused`; `revoke` porta un `approved` a `revoked`. Audit di piattaforma
  `platform.script_exec.approve`/`refuse`/`revoke` (soggetto `<tenant> <script> <nome>`).
- Il tenant vede per ogni richiesta lo stato (`pending`, `approved`, `refused`, `revoked`) e la
  nota; un rifiuto resta tale finché la richiesta o il codice non cambiano.

### 16.4 Uso dallo script

```js
const r = exec.run("cancello", ["--varco", "12"], { stdin: "" });
// r = { exit: 0, signal: null, stdout: "ok\n", stderr: "", timed_out: false }
```

Il server, per ogni messaggio `exec`: limiti (al più 3 per corsa, `stdin` al più 16 KiB);
richiesta `name` presente nello script **corrente**; record `approved` per (tenant, script,
nome, `code_sha256` corrente, `request_sha256` corrente); argomenti conformi alle regole;
programma presente ed eseguibile (l'impronta attuale **non** si confronta con quella approvata:
§16.6). Eccezioni `ExecError.code`: `not_granted`, `pending`, `refused`, `revoked`, `args`,
`exec_missing` (file del programma sparito o non eseguibile: anche `warn` nel log e controllo
19), `limit`, `timeout`, `sandbox`.

### 16.5 Lanciatore `muspell exec`

Il server avvia un secondo processo `muspell exec` (stesso binario, gruppo di processi nuovo,
stesso limitatore) con `init.exec = { path, args, env, stdin, read_paths, interpreter }`:

1. `rlimit`: `RLIMIT_AS` 1 GiB, `RLIMIT_CPU` tempo rimasto + 1 s, `RLIMIT_NOFILE` 64,
   `RLIMIT_FSIZE` 0, `RLIMIT_CORE` 0.
2. Landlock (ABI ≥ 1 obbligatoria): `Execute` + `ReadFile` sul programma e sull'interprete;
   `ReadFile` + `ReadDir` su `/usr/lib`, `/lib`, `/lib64`, `/usr/lib64` (se esistono);
   `ReadFile` su `/etc/ld.so.cache`, `/etc/localtime`, `/etc/passwd`, `/etc/group`,
   `/etc/nsswitch.conf`, `/usr/share/zoneinfo`; `ReadFile`/`ReadDir` sui `read_paths`;
   `ReadFile` + `WriteFile` su `/dev/null`; `ReadFile` su `/dev/urandom`. Nient'altro: niente
   `/proc`, niente `/var/lib/yggdrasil`, niente `/etc/yggdrasil`.
3. seccomp profilo `exec`: azione predefinita **ammessa**, con `EPERM` per: `socket`,
   `connect`, `bind`, `listen`, `accept*`, `sendto`/`sendmsg`/`recvfrom`/`recvmsg` su socket
   (`socketpair` di `AF_UNIX` ammesso), `ptrace`, `process_vm_readv`/`writev`, `bpf`,
   `perf_event_open`, `keyctl`, `add_key`, `request_key`, `mount`, `umount2`, `pivot_root`,
   `chroot`, `unshare`, `setns`, `clone` con flag `CLONE_NEW*`, `clone3` (→ `ENOSYS`, la libc
   ripiega su `clone`), `io_uring_*`, `userfaultfd`, `kexec_*`, `*_module`, `setsid`, `setpgid`,
   `kill`/`tkill`/`tgkill`/`pidfd_send_signal`/`rt_*sigqueueinfo` verso un pid diverso dal proprio
   o dai figli del programma — **[scelta nostra]** (Ruling 15): seccomp non sa chi sono i figli,
   quindi si ammette solo il proprio pid (noto al lanciatore, che diventa il programma con
   `execve`) e `0`; `prlimit64`, `setpriority`, `sched_setaffinity` solo su pid `0`.
4. Ambiente: `PATH=/usr/bin:/bin`, `LANG=C.UTF-8`, `HOME=/nonexistent`, `TZ=<fuso del tenant>`;
   cartella `/`; stdin dal messaggio; stdout (al più 64 KiB) e stderr (al più 16 KiB) al server,
   oltre si tronca con `truncated: true`.
5. `execve` del programma (o dell'interprete con lo script).

Il server uccide il gruppo allo scadere del tempo rimasto del passo (`timed_out: true`). Il
programma **non ha rete né file scrivibili** in Fase 5 (§31).

### 16.6 Revoca automatica

**Decisione dell'utente (2026-12-18): niente blocco sull'impronta del file.** L'approvazione vale
per percorso assoluto, argomenti ammessi, codice e richiesta; un aggiornamento del pacchetto del
programma (SHA-256 cambiato) **non** la ferma. L'impronta del file si registra all'approvazione
solo come informazione (`program.sha256_at_approval`), mostrata nel dettaglio accanto a quella
attuale. Un file **sparito** o non più eseguibile fa fallire la corsa con `exec_missing` (nessuno
stato `changed`). Il controllo 19 elenca come avviso i record approvati il cui file è sparito.

## 17. `PbxApiGrant` e `FsGrant`

Esistono nel modello (`yggdrasil-wire::scripts::Grant` ha le varianti) per la Fase 6, ma
**qualunque** scrittura che li contenga è 422 `field` con «Le API del centralino per gli script
arrivano con gli agenti (Fase 6)» e «L'accesso ai file non è disponibile per gli script». Nessun
campo della risorsa li accetta: la v1 ha `network`, `credentials`, `exec`; un campo `pbx_api` o
`fs` è 422 per `deny_unknown_fields`, con un messaggio dedicato provato da un test.

## 18. Limiti e tempi

| Limite | Valore |
|---|---|
| Codice | 64 KiB |
| Script per tenant | 200 (`MAX_SCRIPTS_PER_TENANT`) |
| Permessi di rete / di credenziale / `exec` per script | 10 / 10 / 4 |
| Host di una credenziale | 10 |
| Regole degli argomenti / `read_paths` | 16 / 8 |
| Tempo del passo (`timeout_s`) | predefinito 5 s, 1-30 s (comprende avvio, rete ed `exec`) |
| Tempo della verifica della sintassi | 2 s |
| Memoria di QuickJS / pila | 64 MiB / 512 KiB |
| `RLIMIT_AS` `run` / `exec` | 256 MiB / 1 GiB |
| Richieste HTTP per corsa | 10 |
| Corpo della richiesta / risposta | 16 KiB / 256 KiB |
| `exec` per corsa; stdin / stdout / stderr | 3; 16 KiB / 64 KiB / 16 KiB |
| Righe di `log` | 50 da 500 caratteri |
| `outputs` / `destinations` | 16 / 10 |
| Cornice | 1 MiB |
| Processi `muspell` insieme | **32 per la piattaforma, 8 per tenant** |

**Limitatore dei processi** **[scelta nostra]** (Ruling 8): un passo `script` attende un posto
**dentro** il proprio `timeout_s` (niente errore immediato: un'ondata di chiamate su un
instradamento con script rallenta invece di fallire); scaduto il tempo, `timeout`. Il lanciatore
`exec` usa un posto suo dello stesso limitatore. 32 processi da 256 MiB di spazio virtuale stanno
in ~600 MB reali nel caso peggiore (QuickJS a 64 MiB ciascuno). Costanti in `heimdall::limits`
con il test `script_limits_are_the_documented_ones`.

## 19. Registro delle esecuzioni

Voce di passo `type: "script"` in `flow_runs` (nessuna migrazione: campo nuovo facoltativo):

```
script: { id, name, revision, sha: "<12 esadecimali>",
          http: [ { method, url /* senza query né frammento */, status | error, bytes, duration_ms,
                    credential /* nome */ } ],
          exec: [ { name, exit, signal, timed_out, stdout_bytes, duration_ms } ],   // 4b
          logs: [ { level, text } ], error: { kind, message, line } }
```

- Al più 10 voci `http`, 3 `exec`, 50 `logs`.
- **Visibilità** come i corpi del pezzo 2: `url`, `logs`, `error.message` e i valori delle
  `vars` solo con `PersonalData: Lettura` (possono contenere numeri e dati del CRM); senza, `null`.
  `stdout`/`stderr` di `exec` **mai** nel registro (solo i byte).
- Maschera dei segreti (§15.2) su ogni testo prima della scrittura.
- Pannello e TUI: nel dettaglio di un'esecuzione, la voce `script` mostra nome e revisione (con
  collegamento allo script), richieste, righe di log ed errore.

## 20. Chi può: modulo `Scripts`

- `Module::Scripts` («Script»: «Codice JavaScript eseguito in isolamento dai passi Script di
  attuatori e instradamenti dinamici, con permessi di rete, credenziali e programmi»), ultimo in
  `Module::ALL`. `Elenco`: nomi, linguaggio, stato dei permessi; `Lettura`: codice, permessi,
  stati delle richieste `exec`, `used_by`; `Scrittura`: crea, modifica, cancella, chiede `exec`.
- **Seed 18**: `Scripts: Scrittura` a `tenant-admin`.
- **Concedibile** ad applicazioni e token personali come `Actuators` **[scelta nostra]**
  (Ruling 16): **28 moduli, 24 concedibili** (test di `module.rs`, `grants.rs`, f4b, conteggio
  della pagina dei ruoli). Un `ExecGrant` chiesto da un token resta comunque nelle mani della
  piattaforma.
- Approvazioni (4b): solo la sessione della piattaforma (`V1Platform`), come le reti dei webhook.

## 21. Modello dati e migrazioni

- Collezione del tenant **`scripts`** (proprietario heimdall):
  `{ _id, name, description, language, code, code_sha256, revision, network, credentials, exec,
  created_at, updated_at, updated_by }`. `HEIMDALL_MIGRATIONS` versione **2**: indice unico su
  `name`; `down` lo toglie. Nessuna migrazione di `flow_runs`.
- Seed ACL **18** (§20).
- (4b) Database di controllo: `SANDBOX_MIGRATIONS` (proprietario `yggdrasil-sandbox`, applicata
  in `main.rs` accanto a `SECURITY_MIGRATIONS`) versione **1**: indici della §16.2.
- **Backup**: `scripts` in `TENANT_INCLUDED`; `script_exec_approvals` in `CONTROL_INCLUDED`
  (`backup/catalog.rs`). Dopo un ripristino su un'altra macchina un'approvazione resta valida se il
  percorso esiste (§16.6, scelta dell'utente); se manca, `exec_missing`.

## 22. Rotte v1

Tenant (4a):

| # | Metodo | Percorso | Permesso | Audit |
|---|---|---|---|---|
| 1 | GET | `/api/v1/scripts` | Scripts: Elenco | — |
| 2 | POST | `/api/v1/scripts` | Scripts: Scrittura (+ Vault: Scrittura con `credentials`) | `script.create` |
| 3 | GET | `/api/v1/scripts/{id}` | Scripts: Lettura | — |
| 4 | PATCH | `/api/v1/scripts/{id}` | Scripts: Scrittura (+ Vault: Scrittura §13.3) | `script.update` (+ `script.exec_request` in 4b) |
| 5 | DELETE | `/api/v1/scripts/{id}` | Scripts: Scrittura | `script.delete` |
| 6 | POST | `/api/v1/scripts/check` | Scripts: Scrittura | — |
| 7 | GET | `/api/v1/scripts/sandbox` | Scripts: Elenco | — |

- Elenco a cursore, filtro `q`; senza `code`. Dettaglio con `code`, permessi, `exec[].status` e
  `note` (4b), `used_by`, `problems`.
- `PATCH`: `name`, `description`, `code`, `network`, `credentials`, `exec` (liste intere).
- `check`: corpo `{ language, code }`, risposta `{ ok: true }` o 422 `field: "code"`; 503
  `sandbox_unavailable` se l'isolamento manca.
- `sandbox`: `{ available, landlock_abi, reason, checked_at, limits: { … §18 } }`.
- Risposte: 200, 201 (`Location`), 204, 400, 401, 403, 404, 409 (`conflict` sul nome,
  `in_use`, `limit_reached`), 413, 422, 429, 503.
- OpenAPI: tag `scripts` con la descrizione dell'isolamento, della libreria (§12), dei permessi
  e del comportamento senza kernel adatto; schema `ScriptStep` nel tag `actuators`.

Piattaforma (4b):

| # | Metodo | Percorso | Audit |
|---|---|---|---|
| 8 | GET | `/api/v1/platform/script-approvals` (filtro `status`, predefinito `pending`) | — |
| 9 | GET | `/api/v1/platform/script-approvals/{id}` (codice, richiesta, controlli sul file) | — |
| 10 | POST | `/api/v1/platform/script-approvals/{id}/approve` `{ note? }` | `platform.script_exec.approve` |
| 11 | POST | `/api/v1/platform/script-approvals/{id}/refuse` `{ note }` | `platform.script_exec.refuse` |
| 12 | POST | `/api/v1/platform/script-approvals/{id}/revoke` `{ note? }` | `platform.script_exec.revoke` |

409 `program_invalid`, `superseded`, `not_pending`; dichiarate con `platform!(…)`.

## 23. Pannello (solo componenti e blocchi rust-ui)

- Gruppo «Automazioni»: voce **«Script»** (`/:tenant/admin/scripts`) con `Scripts: Elenco`,
  dopo «Instradamenti dinamici».
- **Elenco**: `PageHeader` con «Nuovo script», `ListGrid` (nome, linguaggio `Badge`, permessi in
  `Badge` «Rete N», «Credenziali N», «Programmi N» con lo stato peggiore, «Usato da N»), azioni a
  icone, `AlertDialog` di cancellazione con `in_use`, `Empty`; `Alert` dell'isolamento (§10.6) se
  manca.
- **Pagina** (`/:tenant/admin/scripts/:id`, anche `new`): `Tabs`
  - «Codice»: `Textarea` a carattere fisso, alta, con il conteggio dei byte; bottone «Verifica»
    (rotta 6, esito in `Alert`); riquadro `Card` «Libreria» con la §12 in breve;
  - «Permessi»: tre `Card` — Rete (righe con `Select` schema, `Input` host, `Input` porta),
    Credenziali (nome, selettore del portafoglio, modalità, `Checkbox` degli host della rete;
    in sola lettura senza `Vault: Scrittura` con una nota), Programmi (4b: righe con percorso,
    regole degli argomenti, `read_paths`, motivo, `Badge` di stato e nota della piattaforma);
    nessun controllo per API del centralino o file, solo un testo «Non disponibile in Fase 5»;
  - «Uso»: attuatori e instradamenti che lo usano, con collegamenti.
- **Passo `script` nell'editor comune** (`pages/flow_steps.rs`): `Select` dello script (elenco
  con `Scripts: Elenco`, altrimenti `Input` dell'id), `timeout_s`, `outputs` (righe di `Input`),
  `destinations` (chiave + selettore di destinazione condiviso), `on_error` come `http`.
- (4b) Piattaforma: voce **«Approvazioni degli script»** con `Badge` del numero in attesa;
  `ListGrid` per stato (`Tabs` «In attesa», «Approvate», «Rifiutate»); dettaglio in `Sheet` con
  il codice in una `Textarea` in sola lettura, la richiesta, i controlli sul file (`Badge`
  verde/rosso per ciascuno), `Textarea` della nota, bottoni «Approva» (spento se un controllo
  fallisce), «Rifiuta», «Revoca», con `AlertDialog` di conferma che ripete percorso e argomenti.
- Testi in `yggdrasil-ui/src/scripts.rs` (e `platform_scripts.rs`); server function in
  `ui_scripts.rs` (e `ui_platform_scripts.rs`), dichiarate come le altre.

## 24. TUI

- Schermata **«Script»** accanto a «Instradamenti dinamici»: elenco; dettaglio (codice in sola
  lettura con scorrimento, permessi, stati, `used_by`, `problems`); creazione e modifica con un
  campo multilinea per il codice (se `form.rs` non ne ha uno, il piano lo aggiunge sopra i
  componenti di ratatui esistenti), verifica, permessi come righe; cancellazione con conferma.
- Passo `script` nell'editor ad albero comune.
- Operazioni nuove in `protocol.rs`: `ScriptsList`, `ScriptGet`, `ScriptCreate`,
  `ScriptUpdate`, `ScriptDelete`, `ScriptCheck`, `ScriptSandbox` (+7 nel conteggio di
  `op_name_is_the_wire_tag_for_every_variant`); 4b: `ScriptApprovalsList`, `ScriptApprovalGet`,
  `ScriptApprovalApprove`, `ScriptApprovalRefuse`, `ScriptApprovalRevoke` (+5), solo per la
  sessione della piattaforma.

## 25. Distribuzione

- `container-build-release.sh`: `-p muspell` nella stessa `cargo build --release --locked
  --target x86_64-unknown-linux-musl`, con `CC_x86_64_unknown_linux_musl=musl-gcc`; copia in
  `/out/muspell`. Controllo nel container: `file` dice «statically linked» (altrimenti la build
  fallisce).
- `build-release.sh`: `muspell` (0755) nel tarball accanto a `yggdrasil`, nella lista ordinata
  di `tar`.
- `install.sh`: verifica che il tarball contenga `muspell`; lo installa nella cartella della
  versione (`versions/<ver>/muspell`, stesso proprietario e modo di `yggdrasil`); il self-update
  (ADR-0004) porta i due binari insieme perché stanno nella stessa versione.
- Prove di installazione (`install-test.sh`): presenza ed eseguibilità di
  `current/muspell` su debian-12 e alpine-3.22; `muspell probe` eseguito come `yggdrasil` riesce
  (kernel dell'host).
- Dimensione attesa: ~2-3 MB in più nel tarball (misurata nel Task 1 e annotata).

## 26. Controllo 19 di `check-security`: «Isolamento degli script»

- `ok`: sonda riuscita (dettaglio: ABI di Landlock), oppure sonda fallita senza nessuno script
  in nessun tenant.
- `avviso`: sonda fallita e script presenti ma non usati da nessun passo; (4b) record
  `approved` con il file del programma sparito (elenco «tenant script nome»). Un'ABI di
  Landlock < 3 (niente controllo di `truncate`, coperto da seccomp) resta `ok` e lo dice nel
  dettaglio.
- `errore`: sonda fallita con almeno uno script usato da un passo; `muspell` mancante o non
  eseguibile.
- Nei dettagli solo slug, nomi e motivi; mai codice.

## 27. Log, audit, sicurezza

- Log: a fine passo `info` con tenant, script (id, revisione), esito, durata, numero di richieste
  ed `exec`; `warn` per SIGSYS, protocollo violato, programma cambiato; mai codice, variabili,
  corpi, URL oltre l'origine, valori. stderr di `muspell` solo a `debug`, mascherato.
- Audit: `script.create` (soggetto `<nome>`), `script.update` (campi cambiati; `code` come
  «codice, revisione N»; mai il contenuto), `script.delete`, `script.exec_request`; piattaforma
  come §16.3. Le corse non vanno nell'audit.
- Tipi con un valore di segreto: nessun tipo nuovo (si riusano `PreparedRequest` e
  `SecretValue`); `ScriptRun` e i messaggi del protocollo hanno `Debug` scritto a mano senza
  `code` né `vars`.

## 28. Prove

### 28.1 Test Rust

- **yggdrasil-sandbox** (unità): cornici (lunghezza, 1 MiB, cornice tronca, JSON non valido);
  ogni messaggio della §9.3 con `deny_unknown_fields`; profili come dati
  (`run_profile_is_the_documented_one`, `exec_profile_denies_the_documented_calls`); calcolo dei
  percorsi Landlock di `exec` (interprete, `read_paths`, cartelle facoltative).
- **muspell** (`muspell/tests/escape.rs`, binario vero con `CARGO_BIN_EXE_muspell`; falliscono,
  non si saltano, su un kernel senza Landlock):
  - `probe` riesce sul kernel di sviluppo; uscita per SIGSYS dopo `ready`;
  - modo `run` con uno script banale: `ready` con ABI ≥ 1, `result`;
  - **fughe dall'interno del processo isolato**: `muspell probe --attempt <…>` (§28.2, caso 2;
    stesso profilo `run`, nessun JavaScript) tenta `open(master.key)` (EACCES), `open("/proc/1/environ")` (EACCES), `socket` (SIGSYS),
    `fork` (SIGSYS), `execve("/bin/true")` (SIGSYS), `kill(getppid(), 0)` (SIGSYS),
    `mprotect(PROT_EXEC)` (SIGSYS), `ptrace` (SIGSYS); una corsa per tentativo;
  - JavaScript: `typeof require/process/std/os/fetch/setTimeout` = `undefined`; `import("x")`
    rifiutato; `import x from "y"` errore di sintassi in `check`; ciclo infinito → `interrupted`
    entro `deadline + 200 ms`; `new Array(1e9).fill(1)` e stringhe crescenti → `memory`;
    ricorsione profonda → eccezione di pila, non crash; `main` mancante, ritorno con chiave
    sconosciuta, variabile fuori da `outputs`, valore oltre 4 KiB → `invalid_result`; `Promise`
    restituita da `main` risolta; `vars` congelato; 51 righe di log → 50 e una nota.
- **heimdall**: `compile` del passo (script inesistente segnato dal servizio, `outputs` contati
  come assegnati, nomi duplicati, 17 `outputs`, 11 destinazioni, chiavi doppie, `timeout_s` 0 e
  31); motore con `FakeScripts`: riuscita con variabili, destinazione → `Goto` col percorso,
  `on_error` con `error.code` per `script`/`memory`/`sandbox`/`timeout`, errore senza `on_error`
  → `Failed`; tempo del passo e complessivo che annullano la porta (futuro caduto); riaggancio;
  `open_ends` con un `script` in fondo; codici nuovi in `codes_have_stable_names`; limiti.
- **telephony**: exten `g…` per le destinazioni di uno script; giro attraverso la destinazione
  di uno script; catena di instradamenti attraverso uno script; `Ref::Script` e `in_use`.
- **server, servizio e v1** (Mongo del pool): le 7 rotte (4a) e le 5 (4b); 403 senza modulo;
  403 per `credentials` senza `Vault: Scrittura` e 200 per un cambio del solo `code` senza;
  422 per host jolly, `mode: read`, `pbx_api`, `fs`, `exec` in 4a, percorso fuori dalle cartelle
  ammesse, regola non valida, 65 KiB di codice, errore di sintassi con riga e colonna; 409 di
  cancellazione con `users`; 409 del portafoglio con `script <nome>`; inventari (28 moduli, 24
  concedibili, seed 18); OpenAPI.
- **server, `ServerScripts`** con `muspell` vero (percorso da `YGGDRASIL_TEST_MUSPELL`,
  impostato da `packaging/dev/test.sh` dopo `cargo build -p muspell`; senza, i test falliscono)
  e un server HTTP di prova locale con `DestinationPolicy` di prova:
  - host non concesso → `not_granted`; porta o schema diversi → `not_granted`;
  - credenziale verso un host non suo → `not_granted`; verso il suo → intestazione presente nel
    server di prova;
  - **eco**: il server di prova rimanda l'intestazione `Authorization` nel corpo e in
    un'intestazione: lo script vede `***` (asserzione sul `result` e sul registro);
  - redirect non seguito; risposta oltre 256 KiB → `too_large`; 11ª richiesta → `limit`;
  - tempo: script che aspetta una risposta lenta → `timeout` del passo entro `timeout_s` + 0,5 s
    e processo morto (nessun pid residuo del gruppo);
  - limitatore: 9 corse dello stesso tenant, la nona attende e parte quando una finisce;
  - isolamento non disponibile (sonda finta): `sandbox` senza avviare processi; salvataggio con
    `problems`.
  - (4b) `exec` con `/bin/echo` e `/bin/sleep` del sistema di sviluppo (i controlli di
    proprietà e cartelle valgono già: sono di root); il lanciatore vero con Landlock e seccomp
    `exec` (`cat` di un file fuori dai `read_paths` → `EACCES`, segnale al pid del test →
    `EPERM`); stati `pending`/`refused`/`revoked`/`exec_missing`, argomenti fuori regola, impronta del codice
    cambiata → `pending`, record nel database di controllo non scrivibile dalle rotte del tenant.
- **UI/TUI**: rendering dell'`Alert` dell'isolamento; permessi in sola lettura senza `Vault:
  Scrittura`; passo `script` nell'editor; (4b) bottone «Approva» spento con un controllo fallito.
- **Log**: corsa con marcatore di segreto (eco compresa) e numero di prova assenti dal log
  catturato a livello `trace` (assert positivo sulla cattura), stderr di `muspell` compreso.
- **Backup**: `scripts` e `script_exec_approvals` inclusi.

### 28.2 Prova end-to-end: sezione f5d

In `packaging/test/in-container-test.sh`, dipendenze come la f5c (`[f5d]=16c`, gira dopo la
f5c, aiuti di f4a, f5a, f5b, f5c). Dati liberi verificati dal piano (nomi `f5d*`, interni, DID,
porte). `whreceiver.py` riceve `/f5d/crm/<numero>` (JSON con fatture), `/f5d/echo` (rimanda
intestazioni e corpo), `/f5d/slow` (10 s), `/f5d/big` (300 KiB). Il ricevitore gira su
`SIPP_ALT_IP` (rete aperta al tenant) e su una seconda porta **non** concessa.

Pezzo 4a:

1. `muspell` presente in `current/` e statico; `muspell probe` come `yggdrasil` (`runuser`)
   riesce; `GET /api/v1/scripts/sandbox` → `available: true`, ABI ≥ 1; controllo 19 `ok`.
2. Fughe con il binario installato: il piano aggiunge a `muspell probe` un argomento di sola
   sonda `--attempt <open:percorso|socket|fork|exec|kill|proc>` (stesso profilo `run`, nessun
   codice JavaScript) e la f5d prova come `yggdrasil`: `open:/var/lib/yggdrasil/vault/master.key`
   → `EACCES`; `open:/etc/yggdrasil/config.toml` → `EACCES`; `proc` (`/proc/<pid del server>/environ`)
   → `EACCES`; `socket`, `fork`, `exec`, `kill` (verso il pid del server) → morte per SIGSYS; il
   server e Asterisk restano vivi.
3. Segreto `token` `f5d-crm` (marcatore); `POST /api/v1/scripts` `f5d_moroso` con il codice della
   §12.1, rete `http://<alt>:<porta>`, credenziale `crm` verso quell'host → 201.
4. 422: errore di sintassi (riga e colonna); `import`; `credentials` con `mode: read`;
   `pbx_api`; `fs`; `exec` non vuoto (4a); host `*.example.com`; credenziale verso un host non
   in `network`. 403: `credentials` con un utente senza `Vault: Scrittura`; 200 lo stesso utente
   che cambia solo `code`.
5. Instradamento `f5d_route` su un DID: passo `script` (`destinations` `amministrazione` →
   interno A, `outputs` `moroso`), poi `goto` interno B; ripiego interno B. Attuatore `f5d_att`
   con lo stesso script seguito da `if moroso eq no` → audio e riaggancio (prova del secondo
   dominio).
6. Chiamata dal numero moroso al DID: squilla A; il ricevitore vede `Authorization: Bearer
   <marcatore>`; registro con voce `script`, una richiesta, esito `goto` verso A.
7. Chiamata dal numero buono: lo script non sceglie, la sequenza prosegue col `goto` B
   (`fallback: false`); `moroso` = `no` nel registro. Chiamata all'attuatore: audio e riaggancio.
8. **Nessuna rete senza permesso**: script `f5d_net` che chiama la seconda porta del ricevitore e
   `https://example.com` → `HttpError` `not_granted` (catturato e messo in `outputs`); nessuna
   richiesta arriva alla seconda porta.
9. **Solo l'host concesso**: con il permesso per `<alt>:<porta>` la richiesta arriva; con
   `<alt>:<porta2>` no.
10. **SSRF**: permesso verso `127.0.0.1` e verso l'IP del Mongo → 422 al salvataggio (classe
    vietata) o `blocked` a tempo di esecuzione per un nome che risolve lì.
11. **Segreti non leggibili**: script che chiama `/f5d/echo` con la credenziale e restituisce
    corpo e intestazioni in `outputs`: il registro e il ricevitore di controllo mostrano `***`
    e mai il marcatore; `vars` non contiene il marcatore; nessuna API dà il valore.
12. **Tempo**: script `while(true){}` con `timeout_s: 2` → `timeout`, ripiego B entro 3 s
    dall'ingresso; nessun processo `muspell` residuo (`pgrep -u yggdrasil -x muspell` vuoto
    dopo 1 s).
13. Risposta lenta (`/f5d/slow`, `timeout_s: 3`) → `timeout` entro 3,5 s.
14. **Memoria**: `let a=[]; while(true) a.push("x".repeat(1e6))` → `memory`; il server resta
    sano.
15. Eccezione non catturata → `script`; con `on_error` → `error.code` = `script` e la sequenza
    prosegue.
16. Ritorno di una destinazione non dichiarata → `script` (`invalid_result`).
17. Riaggancio del chiamante durante uno script lento: processo ucciso, `caller_hangup`.
18. Limitatore: 10 chiamate contemporanee sul DID con uno script da 1 s → tutte servite
    (code di attesa del limitatore entro il tempo del passo).
19. Cancellazione: `DELETE` dello script usato → 409 con `actuator …` e `dynamic_route …`;
    `DELETE` del segreto → 409 con `script f5d_moroso`.
20. Permessi: senza `Scripts` 403 e voce di menu assente; registro senza `PersonalData` con
    `logs`, `url`, `error.message` a `null`.
21. Il marcatore non compare: risposte v1 della sezione, giornale del servizio, audit,
    `mongoexport` di `scripts` e `flow_runs`.
22. Backup e ripristino: `scripts` presente; chiamata dal numero moroso dopo il ripristino → A.

Pezzo 4b (casi aggiunti alla stessa sezione):

23. Programma di prova `/usr/local/bin/f5d-prog` (root, 0755, script `#!/bin/sh` che stampa gli
    argomenti, prova `cat /var/lib/yggdrasil/vault/master.key`, `cat /proc/1/environ`, una
    connessione con `/dev/tcp` di `sh` se disponibile e `exec /bin/ls`) installato dalla sezione;
    `PATCH` di `f5d_moroso` con `exec` `prog` (`literal` `--varco`, `pattern` `[0-9]{1,3}`).
24. Stato `pending`; lo script chiama `exec.run("prog", ["--varco","12"])` → `ExecError`
    `pending`; il programma non parte (nessun file di traccia).
25. Piattaforma: lista in attesa contiene la richiesta; dettaglio con codice, interprete
    `/bin/sh` (o `/usr/bin/dash` risolto) e controlli tutti verdi; `approve` → audit.
26. Corsa: stdout con `--varco 12`; le prove interne di `f5d-prog` stampano «Permission denied»
    per `master.key` e `/proc/1/environ`, falliscono la connessione e `exec /bin/ls`; uscita 0.
27. Argomenti fuori regola (`["--varco","x"]`, `["--altro","1"]`, tre argomenti) → `args`.
28. Modifica del codice → `pending` di nuovo, corsa → `pending`; ritorno al codice di prima →
    di nuovo `approved` senza nuova approvazione.
29. Modifica del file del programma (una riga in più) → la corsa resta `approved` e il programma
    gira; il dettaglio mostra l'impronta cambiata. File rimosso → `exec_missing`, controllo 19 in
    avviso con il nome.
30. `refuse` con nota → `refused`, la nota è visibile al tenant; `revoke` di un approvato →
    `revoked`.
31. Percorso `/var/lib/yggdrasil/current/yggdrasil` o `/tmp/x` → 422 alla richiesta; un
    collegamento in `/usr/local/bin` verso `/tmp` → controllo rosso e `approve` 409
    `program_invalid`.
32. Tempo: programma `sleep 30` approvato con `timeout_s: 3` → `timed_out: true` entro 3,5 s,
    nessun processo residuo.
33. Il tenant non può scrivere approvazioni: nessuna rotta del tenant le cambia (403/404 sulle
    rotte della piattaforma con un token del tenant).
34. Pulizia (script, attuatore, instradamento, rotta, segreto, programma, record).

### 28.3 Task 1 di 4a: prova del kernel e di musl

Prima del codice del motore, come la prova ARI del pezzo 2: build di `muspell` minimale per
musl con rquickjs (versione, feature, binding, dimensione); Landlock e seccomp in debian-12 e
alpine-3.22 (container `--privileged` sul kernel dell'host, e annotazione dei kernel di serie
delle due distribuzioni: Landlock fra gli LSM attivi?); `strace` della lista del filtro `run`;
tempo d'avvio di `muspell run` (atteso < 20 ms). Esito in
`docs/progress/tasks/2026-12-17-prova-muspell.md`; un'ipotesi smentita cambia la spec prima del
Task 2.

## 29. Review Focus

Input che più probabilmente fanno male:

- **Ordine dell'isolamento**: nessuna valutazione di codice prima di `restrict_self` e del filtro;
  `ready` controllato dal server (ABI e due `true`) prima di scrivere qualunque risposta; un
  `muspell` vecchio o sostituito che non manda `ready` non esegue nulla.
- Filtro `run`: `write` solo su 0-2, `mmap`/`mprotect` senza `PROT_EXEC`, `tgkill` solo sul
  proprio pid, nessuna chiamata che apre file, socket o processi; azione `KILL_PROCESS` (non
  `KILL_THREAD`).
- **Echo dei segreti**: maschera applicata a corpo **e** intestazioni prima di `http_reply`, con
  tutte le credenziali risolte nella corsa, non solo quella della richiesta.
- Corrispondenza esatta di schema, host e porta; host della credenziale controllato **dopo** la
  normalizzazione dell'URL (maiuscole, punto finale, IDN, `user@host`, porta implicita).
- Uccisione del **gruppo** su ogni via d'uscita (tempo, riaggancio, errore, panico del task);
  nessun processo orfano; `PDEATHSIG` contro la morte del server.
- `Vault: Scrittura` chiesta per ogni cambio di `credentials` e per la rimozione di un host
  citato; non chiesta per il solo codice.
- (4b) Approvazione valida solo per la terna (codice, richiesta, file); record nel database di
  controllo; `realpath` e controlli sugli antenati; interprete dello `#!` controllato come il
  programma; segnali e `prlimit` verso altri pid negati nel profilo `exec`; Landlock `exec` senza
  `/proc`, `/var/lib/yggdrasil`, `/etc/yggdrasil`.
- Fail closed: nessun percorso di codice che avvia `muspell run` con `SandboxStatus.available`
  falso; la sonda non si fida di un `ready` senza la morte per SIGSYS.
- `outputs` e `destinations` nel compilatore: variabili contate, `g…` generati, giri e catene.

## 30. Ruling

1. Ruling: il pezzo si divide in 4a (sandbox, JS, script, passo) e 4b (`ExecGrant` e
   approvazione) — due piani di misura normale e un valore usabile già dopo 4a — costo: due
   merge e il tipo `exec` che in 4a esiste ma è sempre 422.
2. Ruling: un processo `muspell` per passo, stdin/stdout con cornici JSON da 4 byte di
   lunghezza e 1 MiB al massimo — ADR-0002 e scomposizione (niente pool), un formato leggibile e
   provabile — costo: pochi millisecondi d'avvio per passo e JSON da serializzare.
3. Ruling: nessuna rete nel processo dello script; HTTP mediato dal server con lista esatta di
   host e protezione SSRF dei webhook — chiude il limite di Landlock sugli host e vale anche sul
   kernel 6.1 di Debian 12 — costo: niente WebSocket né protocolli diversi da HTTP negli script.
4. Ruling: senza Landlock (ABI ≥ 1), seccomp o `no_new_privs` gli script non girano (errore
   `sandbox`, controllo 19, `Alert`), senza opzione per eseguirli comunque — l'utente del servizio
   possiede `master.key` e i binari — costo: su un kernel senza Landlock fra gli LSM gli script
   restano spenti finché l'amministratore non lo attiva.
5. Ruling: filtro seccomp `run` a lista ammessa con `KILL_PROCESS`, elenco fissato dal Task 1 —
   il processo fa solo calcolo e I/O sui tre descrittori — costo: un aggiornamento di rquickjs o
   della libc che usa una chiamata nuova uccide gli script finché il filtro non la ammette (la
   sonda e la f5d lo scoprono).
6. Ruling: niente `RLIMIT_NPROC`; `fork` vietato da seccomp — il limite è per utente e Asterisk
   lo esaurirebbe — costo: nessuno.
7. Ruling: stesso utente `yggdrasil`, nessun user namespace — il servizio non ha privilegi e i
   namespace non sono garantiti con le unit attuali — costo: la separazione fra script si regge
   su Landlock e seccomp.
8. Ruling: limitatore di 32 processi per la piattaforma e 8 per tenant, con attesa dentro il
   tempo del passo — un'ondata rallenta invece di fallire, memoria limitata — costo: oltre la
   soglia, script in coda che possono scadere (`timeout`).
9. Ruling: entità Script del tenant citata per `id` dai passi, con revisione e impronta, senza
   storico — l'`ExecGrant` si lega a un'impronta, lo stesso script serve più flussi e la Fase 6
   (Tool Script) — costo: niente ripristino di una versione vecchia dal pannello.
10. Ruling: permessi di rete per schema, host e porta esatti, senza caratteri jolly — semplici da
    leggere e da approvare — costo: un servizio con molti sottodomini chiede più righe (al più 10).
11. Ruling: credenziali solo per riferimento (intestazione, `basic`, parametro) e legate a una
    lista di host; nessun permesso di lettura — anti-obiettivo della scomposizione — costo: uno
    script non può firmare un messaggio con una chiave (HMAC) né passare una password a un
    programma.
12. Ruling: tre codici nuovi (`script`, `memory`, `sandbox`); errori di `http`/`exec` come
    eccezioni catturabili — lo script decide cosa fare di un 404 o di un host lento — costo: uno
    script che non cattura nulla fallisce con un generico `script` (il messaggio è nel registro).
13. Ruling: approvazioni `exec` nel database di controllo, legate a codice, richiesta e file —
    il tenant non le può scrivere e nessuna modifica eredita un'approvazione — costo: una
    collezione e una migrazione di controllo in più.
14. Ruling: programmi solo sotto `/usr/bin`, `/usr/sbin`, `/usr/local/bin`, `/usr/local/sbin`,
    `/bin`, `/sbin`, `/opt`, di root e non scrivibili da altri; controlli sul file visibili solo
    alla piattaforma — nessun binario scrivibile dal servizio, nessuna sonda del file system per il
    tenant — costo: un programma in una cartella diversa va spostato.
15. Ruling: lanciatore separato `muspell exec` con seccomp a lista negata (`EPERM`) e Landlock
    di sola esecuzione del programma — l'interprete JavaScript non ha mai `execve` e il
    programma non ha rete, `/proc` né segnali verso altri processi — costo: programmi che
    servono rete, dispositivi o scrittura non funzionano in Fase 5.
16. Ruling: `Scripts` concedibile ad applicazioni e token — come `Actuators` — costo: un token
    con `Scripts: Scrittura` cambia codice che usa credenziali verso host già concessi.

## 31. Decisioni di sicurezza confermate dall'utente (2026-12-18)

Confermate i punti 1, 2, 3 e 5; il punto 4 è **cambiato**: niente blocco sull'impronta (§16.6).

1. **Fail closed senza Landlock** (Ruling 4): alternativa scartata, eseguire con il solo
   seccomp e un avviso. Sui kernel di serie di debian-12 (6.1) e alpine-3.22 (6.12) Landlock è
   compilato; se non è fra gli LSM attivi, gli script restano spenti. Il Task 1 annota la
   situazione dei kernel di serie.
2. **Nessuna credenziale leggibile** dallo script (Ruling 11): esclude firme HMAC e password
   passate a programmi. Un permesso «leggi» con approvazione della piattaforma sarebbe la via, se
   servirà.
3. **Programmi `exec` senza rete né scrittura** (Ruling 15): il caso «apro il cancello con
   `curl`» non funziona con `exec` (si fa con `http`). Dare rete al programma significherebbe
   aggirare la protezione SSRF (MongoDB, ARI e AMI in locale).
4. ~~Approvazione legata all'impronta del file~~ → **l'approvazione non dipende dall'impronta del
   file** (scelta dell'utente): un aggiornamento del pacchetto non ferma lo script; l'impronta
   resta visibile come informazione.
5. **Il codice dello script è visibile all'amministratore della piattaforma** nell'approvazione
   (necessario per decidere) e a chi ha `Scripts: Lettura` nel tenant.

## 32. Lasciato a chi costruisce

- Nomi interni dei tipi del protocollo, della porta e dei profili; forma esatta dei messaggi
  d'errore in italiano.
- Elenco finale delle chiamate del filtro `run` (dal Task 1, con il test che lo fissa).
- Campo multilinea della TUI (se manca in `form.rs`).
- Posizione delle voci nel menu della TUI e ordine delle colonne.
- Contenuto esatto del programma di prova `f5d-prog` e dei percorsi del ricevitore.

## 33. Backlog della Fase 11 (nato da questa spec)

- Esecuzione di prova di uno script con variabili finte dal pannello (senza chiamata).
- Storico delle revisioni del codice con confronto e ripristino.
- Caratteri jolly negli host (`*.example.com`) con regole di corrispondenza dichiarate.
- Permesso di lettura di una credenziale con approvazione della piattaforma (§31.2).
- Rete per i programmi `exec` attraverso la stessa mediazione del server (§31.3).
- User namespace o utente dedicato agli script, se il servizio avrà i privilegi per crearli.
- Corpi binari (base64) nell'API `http`.
- Riepilogo di piattaforma degli script per tenant (numero, permessi, ultime violazioni SIGSYS).
- Editor di codice con evidenziazione della sintassi, se rust-ui ne offrirà uno.
