# Packaging, pezzo 4 — installazione portabile, MongoDB a carico dell'utente

Stato: approvata dall'utente il 2026-10-06 (brainstorming 2026-10-06); implementata sul branch
`feat/portable-install` (piano `docs/superpowers/plans/2026-10-06-portable-install.md`), con gli
scostamenti in fondo.

## Contesto

I pezzi 1–3 (`develop` a `e715bfc`) producono tarball firmati di Asterisk e di `yggdrasil`,
uno script `install.sh` provato su Debian 12 e i workflow di CI e di release. Due scelte di
allora vengono rovesciate dall'utente il 2026-10-06:

1. `install.sh` installa MongoDB 8.0 dal repository apt di MongoDB quando non riceve un URI.
   In un'installazione ad alta affidabilità MongoDB sta su un'altra macchina: installarlo è
   compito di chi amministra, lo script non deve farlo.
2. `install.sh` rifiuta tutto ciò che non è Debian 12. Il centralino deve potersi installare
   su qualsiasi distribuzione.

Fatti letti sul repository:
- `packaging/install.sh`: controllo `ID`/`VERSION_ID` di `/etc/os-release`; `apt-get` per
  `curl`, `ca-certificates`, i 93 pacchetti di `runtime-deps.txt` e MongoDB; `useradd`;
  `runuser`; solo systemd. È uno script bash.
- Tarball di Asterisk: contiene `asterisk`, `lib/` (solo `libasterisk*`), `modules/`, `data/`.
  Le altre librerie vengono dai pacchetti Debian 12. Compilato con glibc 2.36.
- `yggdrasil` e `yggdrasil-sign`: collegati dinamicamente a glibc (`libc.so.6`,
  `libgcc_s.so.1`), compilati in un container Debian 12. TLS con rustls (`aws-lc-sys` e
  `ring` in `Cargo.lock`), nessun OpenSSL.
- MongoDB nel codice: `Client::with_uri_str`, database `yggdrasil_control` più un database
  `tenant_<slug>` per tenant (ADR-0003), creati a runtime; indici creati con `create_index`.
  Nessuna transazione, nessun change stream.
- `packaging/yggdrasil.service`: `After=network-online.target mongod.service`.

## Obiettivo

Un solo `install.sh` e una sola coppia di tarball installano il centralino su Linux x86_64
con systemd oppure OpenRC, senza installare pacchetti. MongoDB è un prerequisito esterno,
indicato con un URI e documentato.

## Decisioni dell'utente

- `install.sh` non installa MongoDB. La documentazione rimanda a quella ufficiale di MongoDB
  per l'installazione e spiega come configurarlo per `yggdrasil`.
- Asterisk: tutte le librerie dentro il tarball.
- libc: binari autonomi. `yggdrasil` statico; il tarball di Asterisk include anche glibc e il
  loader.
- Alpine: servizio OpenRC.
- Regola per la matrice di prova: le ultime tre versioni stabili di ogni distribuzione (LTS
  per Ubuntu).
- Il pezzo 3 è stato mergiato prima di questo lavoro.

Decisioni del progettista, presentate e non contestate:
- `install.sh` resta in bash; su Alpine bash è un prerequisito.
- La regola delle tre versioni si applica alle sole versioni ancora supportate dal
  produttore alla data della prova.

## Matrice di prova

Da `https://endoflife.date/api/<distribuzione>.json`, letto il 2026-10-06:

| Distribuzione | Versioni provate | Escluse perché a fine vita |
|---|---|---|
| Debian | 13, 12 | 11 (fine vita 2026-08-31) |
| Ubuntu LTS | 26.04, 24.04, 22.04 | — |
| Fedora | 44, 43 | 42 (fine vita 2026-05-27) |
| AlmaLinux | 10, 9, 8 | — |
| Alpine | 3.24, 3.23, 3.22 | — |
| Arch Linux | corrente (rolling) | — |

Quattordici sistemi. L'elenco vive in un solo file di `packaging/`, letto sia dal test locale
sia dal workflow; aggiornarlo è una modifica di una riga. L'esistenza delle immagini Docker
va verificata con un comando prima di scriverle nel file.

## Vincoli

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione.
- Ogni modifica al codice di produzione ha un test nel proprio crate che fallisce senza la
  modifica.
- Nessun binario, tarball o chiave privata nel repository.
- Nessun valore inventato: versioni, digest, hash, nomi di immagini vengono da comandi.
- Il comando della suite resta `cargo test --workspace -- --test-threads=1`.
- Nulla viene installato sull'host: gestori di pacchetti, `useradd`, `systemctl`,
  `rc-service`, `install.sh` come root solo dentro container. `--privileged` solo per i
  container di test con un init.
- Il modello di sicurezza di `install.sh` resta: root non scrive mai sotto
  `/var/lib/yggdrasil`; ogni operazione lì gira come utente di servizio, senza descrittori di
  root ereditati. Le prove di sicurezza esistenti (symlink, sonda dei descrittori) restano e
  girano su ogni sistema della matrice.
- Nessun remote, push, tag, chiave di produzione.

## Componenti

**A — `yggdrasil` e `yggdrasil-sign` statici** (`packaging/`)
- Target `x86_64-unknown-linux-musl`, collegamento statico. Verifica nella build: il binario
  non ha interprete né dipendenze dinamiche (`readelf`/`ldd`); altrimenti la build fallisce.
- Il container di build resta a digest fissato e contiene ciò che serve a compilare le
  dipendenze C di rustls per musl.
- I certificati CA restano quelli del sistema: il binario li legge a runtime.
- Costo dichiarato: l'allocatore di musl è più lento di quello di glibc sotto carico. Nessuna
  misura in questo lavoro; a backlog.

**B — Tarball di Asterisk autonomo** (`asterisk-build/`)
- Il tarball include tutte le librerie condivise richieste dal binario e dai moduli, glibc e
  il loader dinamico compresi, più i plugin che glibc carica a runtime per la risoluzione dei
  nomi.
- `asterisk` nella radice del tarball diventa un wrapper che avvia il binario vero tramite il
  loader incluso e il percorso delle librerie incluse. Stesso nome, stessi argomenti, stesso
  codice di uscita, stessi segnali: `yggdrasil-asterisk-supervisor` non cambia.
- La build verifica file per file che nessuna dipendenza si risolva fuori dal tarball.
- `runtime-deps.txt` non viene più prodotto né pubblicato.
- Licenze: le librerie incluse portano le proprie licenze; il tarball contiene un elenco delle
  librerie con pacchetto d'origine e versione, ricavato da un comando.
- Conseguenza dichiarata: le correzioni di sicurezza delle librerie incluse arrivano solo con
  una nuova release.

**C — Prova di fattibilità, prima di tutto il resto**
- Il primo task del piano costruisce A e B e li prova, senza `install.sh`, sui due casi più
  lontani dalla base di build: Alpine 3.22 (musl, nessuna glibc) e AlmaLinux 8 (glibc più
  vecchia). Prove: Asterisk parte; i moduli che oggi si caricano su Debian 12 si caricano
  tutti; ARI risponde al client reale; SIP in ascolto; risoluzione di un nome e di
  `localhost`; nessuna libreria presa dal sistema.
- Se la prova fallisce in modo non risolvibile dentro il task, il lavoro si ferma e l'esito
  torna all'utente. Ripiego noto: build su una base con glibc vecchia, Alpine esclusa.

**D — `install.sh` portabile** (`packaging/install.sh`)
- Rimossi: il controllo "serve Debian 12", ogni uso di `apt-get`/`dpkg`, l'installazione di
  MongoDB, l'installazione dei pacchetti di `runtime-deps.txt`, l'eccezione che installava
  `curl` e `ca-certificates`.
- Requisiti controllati all'inizio, tutti insieme, con un messaggio che elenca ciò che manca:
  architettura x86_64; kernel Linux; un init fra systemd e OpenRC; i comandi che lo script
  usa; un archivio di certificati CA. Lo script non installa nulla.
- Utente e gruppo di servizio: creati con lo strumento presente (`useradd`/`groupadd` oppure
  `adduser`/`addgroup` di BusyBox). Stessi attributi di oggi: utente di sistema, nessuna
  shell di login, home `/var/lib/yggdrasil`.
- Esecuzione come utente di servizio: stesse garanzie di oggi (ambiente vuoto, directory `/`,
  nuova sessione, nessun descrittore ≥3, output su file di root). Se su un sistema della
  matrice manca lo strumento usato oggi, si usa un equivalente con le stesse garanzie,
  provato dalla stessa sonda; nessuna garanzia viene allentata.
- Init:
  - systemd: unit attuale, hardening invariato, senza `mongod.service` in `After=`;
  - OpenRC: script `/etc/init.d/yggdrasil` con utente di servizio, file d'ambiente, riavvio
    automatico in caso di uscita anomala, arresto che termina anche Asterisk. Nessun
    equivalente di `ProtectSystem`, `ProtectHome`, `PrivateTmp`, `NoNewPrivileges`,
    `ReadWritePaths`: su OpenRC il servizio è confinato solo dai permessi dell'utente. Lo
    script lo dice a fine installazione e il README lo dichiara.
- MongoDB: `--mongodb-uri` oppure `MONGODB_URI` obbligatorio. Assente → uscita con errore e
  rimando alla guida. Lo script non contatta MongoDB: la raggiungibilità si vede all'avvio
  del servizio, e il messaggio finale dice dove guardare.
- Idempotenza, aggiornamento, permessi di `/etc/yggdrasil`, messaggi di prima installazione e
  di aggiornamento: invariati.
- `render-install.sh` e i sette `DEFAULT_*`: invariati.

**E — Test di installazione su matrice** (`packaging/install-test.sh`, `packaging/test/`)
- Un sistema per esecuzione, scelto da un parametro; un comando esegue tutta la matrice e
  stampa un riepilogo per sistema. Default locale: un solo sistema.
- MongoDB del test: un container separato sulla stessa rete Docker, con autenticazione
  attiva; l'URI passa a `install.sh` da ambiente. Questo prova il caso "MongoDB su un'altra
  macchina" e l'autenticazione.
- Le verifiche di oggi valgono su ogni sistema, con le differenze dell'init isolate in poche
  funzioni (avvio, arresto, stato, log). Le verifiche di hardening di systemd girano solo
  dove c'è systemd; su OpenRC si verifica ciò che OpenRC garantisce (utente, riavvio,
  arresto di Asterisk).
- Prove negative nuove: URI assente; comando richiesto assente; init non riconosciuto.
- Entrambe le modalità (`explicit`, `rendered`) restano.

**F — Workflow di release** (`.github/workflows/release.yml`)
- Il test di installazione diventa una matrice parallela sui quattordici sistemi, alimentata
  dallo stesso file dell'elenco; la pubblicazione richiede che tutti passino.
- I job della matrice non ricevono la chiave privata: ricevono i tarball già firmati come
  artefatto. La regola "chiave rimossa prima di qualunque container privilegiato" resta.
- `runtime-deps.txt` esce dai file della release, da `assemble-release.sh`, da `SHA256SUMS`.

**G — Guida MongoDB** (`docs/`)
- Installazione: solo rimandi alla documentazione ufficiale di MongoDB, per sistema.
- Configurazione per `yggdrasil`, con comandi reali:
  - versione provata (quella dei test);
  - autenticazione attiva e un utente dedicato. Poiché ogni tenant ha un proprio database
    creato a runtime, l'utente deve poter leggere e scrivere su database qualunque: ruolo
    `readWriteAnyDatabase`; la guida spiega il motivo e la conseguenza;
  - forma dell'URI, con `authSource`, e come passarlo a `install.sh` senza farlo comparire in
    `ps`;
  - MongoDB su un'altra macchina: indirizzo di ascolto, firewall, TLS;
  - replica set: non richiesto (nessuna transazione nel codice), supportato tramite l'URI;
  - cosa non è stato provato (replica set, TLS verso MongoDB, versioni diverse da quella dei
    test).
- Il backup dei dati è dichiarato a carico di chi amministra MongoDB.

**H — Documenti**
- `packaging/README.md`, `asterisk-build/README.md`: requisiti nuovi, matrice, limiti.
- `docs/progress/DECISIONS.md`: ADR-0001, nota datata: supporto = Linux x86_64 con systemd o
  OpenRC, binari autonomi; MongoDB prerequisito esterno. Il testo precedente resta leggibile.
- Spec dei pezzi 1, 2 e 3: nota datata di superamento per "solo Debian 12", "lo script
  installa MongoDB", `runtime-deps.txt`.
- `docs/progress/STATE.md`, `JOURNAL.md`. Voci di backlog chiuse: MongoDB locale senza
  autenticazione.

## Incertezza dichiarata

- **Fattibilità di B**: Asterisk con glibc inclusa non è mai stato provato. È il motivo del
  componente C.
- **SELinux**: Fedora e AlmaLinux lo applicano; può impedire a systemd di eseguire un binario
  sotto `/var/lib/yggdrasil`. Nei container Docker non è applicato, quindi la matrice non lo
  vede. Resta non provato finché non si prova su una macchina vera; README e guida lo dicono,
  con il comando per accorgersene.
- **Container contro macchine vere**: init, cgroup e kernel dei container non sono quelli di
  un'installazione reale.
- **Workflow**: mai eseguiti su GitHub, come nel pezzo 3. Quattordici container con un init
  sui runner sono un'incognita in più.
- **Fedora 45** e le versioni future: entrano nella matrice aggiornando il file dell'elenco;
  nessun automatismo.

## Fuori scope

- ARM64. Alta affidabilità di `yggdrasil` stesso (più istanze, failover).
- Installazione o configurazione automatica di MongoDB. Politica SELinux. Init diversi da
  systemd e OpenRC.
- Self-update, rollback, rotazione dei log, `logger.conf`, whitelist dei moduli.
- Riscrittura di `install.sh` in `sh` POSIX.
- Misure di prestazioni dell'allocatore.

## Verifica

- Build: `yggdrasil` e `yggdrasil-sign` senza dipendenze dinamiche; nessuna libreria del
  tarball di Asterisk si risolve fuori dal tarball. Entrambe verificate da un comando nella
  build.
- Prova di fattibilità (C) su Alpine 3.22 e AlmaLinux 8, con l'elenco dei moduli caricati
  confrontato con quello di Debian 12.
- Test di installazione, modalità `explicit` e `rendered`, su tutti i quattordici sistemi:
  codice 0, numero di verifiche riportato per sistema. Prove di sicurezza comprese.
- Prove negative: URI assente, comando assente, init non riconosciuto.
- Evidenza che lo script non installa nulla: nessuna chiamata a gestori di pacchetti nello
  script (ricerca testuale) e, nel test, elenco dei pacchetti installati uguale prima e dopo.
- shellcheck e `bash -n` sugli script toccati; `actionlint` sui workflow.
- `cargo test --workspace -- --test-threads=1`: tutti i test passano, totale riportato;
  `clippy` e `fmt` puliti.
- Host intatto dopo le prove: nessun utente `yggdrasil`, nessuna `/etc/yggdrasil`, nessuna
  `/var/lib/yggdrasil`, nessun container residuo.

## Scostamenti decisi in esecuzione

Dai report dei sei task e dalle decisioni prese durante le review (2026-10-06 – 2026-10-15).

**A — binari statici**
- Gli strumenti usati dallo smoke test di Asterisk (`yggdrasil-sign`,
  `yggdrasil-asterisk-config`, `yggdrasil-ari-ping`) sono compilati statici nello stesso
  container della release e finiscono in `packaging/dist/tools/` (l'host non ha il target
  musl): lo smoke test richiede `packaging/build-release.sh` già eseguito. Per musl serve solo
  `musl-tools` in più. Il controllo di staticità usa `readelf` (nessun `INTERP`, nessun
  `NEEDED`) e precede ogni copia.

**B, C — tarball di Asterisk**
- Wrapper: `--argv0` con il percorso del wrapper e non `asterisk` (con `asterisk`
  `core restart now` uccideva il processo, che cercava `asterisk` nel `PATH`); `--inhibit-cache`
  (senza, il loader incluso apriva librerie del sistema tramite `/etc/ld.so.cache`); toglie
  ogni variabile `LD_*`.
- `patchelf --no-default-lib` (`DF_1_NODEFLIB`) su ogni ELF tranne il loader, `libc.so.6`
  compresa, oltre il "non toccare libc" del piano: è l'unico modo trovato perché nessun modulo
  NSS del sistema entri nel processo. Conseguenza: i moduli NSS presenti solo nel sistema
  (`systemd`, `sss`, `ldap`, `myhostname`) non sono mai usati da Asterisk.
- Le quattro librerie di NSS di Mozilla firmate (`.chk`) restano escluse da `patchelf`, byte
  per byte quelle del pacchetto Debian, con un controllo in build; FIPS dichiarato non
  supportato.
- gconv: prima escluso, poi incluso (`lib/gconv`, 255 file) con `GCONV_PATH` impostata dal
  wrapper, perché senza inclusione codice gconv del sistema entrava nel processo sulla
  famiglia Debian e le conversioni fallivano altrove. Costo misurato: un processo figlio di
  Asterisk che usa l'`iconv` di una glibc più vecchia (AlmaLinux 8) fallisce, in modo pulito;
  rimedio documentato (`unset GCONV_PATH`, `env -u GCONV_PATH`). Restano letti la
  configurazione gconv del sistema sulla famiglia Debian e i file di localizzazione `C.utf8`
  del sistema (impedirli richiederebbe di ricompilare glibc o `LOCPATH`).
- Inclusi in più: i plugin di NSS di Mozilla che libsrtp2 apre con `dlopen` (senza, Asterisk
  non partiva), tutte le librerie del pacchetto `libc6` tranne quelle di debug.
- Verifica di chiusura in un file separato (`check-closure.sh`), usata anche sui sistemi di
  prova; smoke test con la configurazione generata nel container (limite di 107 caratteri del
  socket di controllo) e su cinque sistemi invece di tre (aggiunti Debian 13 e Ubuntu 24.04),
  con prove di DNS, TLS in loopback, gconv e riavvio.
- Il "Review Focus 1" del piano (nessun plugin di glibc dal sistema) vale per librerie e
  moduli; non per i file di dati della configurazione gconv e della localizzazione, che restano
  letti dal sistema (limite dichiarato).
- Tarball: 133319292 byte (prima 83006042), 1347 file.
- Licenze: la componente B chiedeva che le librerie incluse portassero le proprie licenze. Il
  tarball contiene solo `LIBRARIES.txt` (file, pacchetto Debian d'origine e versione: 93
  pacchetti distinti), non i testi delle licenze né indicazioni sui sorgenti corrispondenti.
  Gli obblighi di ridistribuzione restano da valutare: è una decisione dell'utente, da
  prendere prima del primo tag (punto della checklist "Primo rilascio" in
  `packaging/README.md`).

**D — `install.sh`**
- OpenRC: il `command` del servizio è un lanciatore (`yggdrasil-openrc-launcher.sh`, quinto
  file del tarball di `yggdrasil`) che termina gli Asterisk rimasti da un `yggdrasil` ucciso
  prima di avviarlo; il controllo equivalente nel supervisor va a backlog.
- OpenRC: `no_new_privs=yes` (la spec diceva "nessun equivalente di NoNewPrivileges", ma
  `supervise-daemon` lo ha); `respawn_max=0` e `retry="TERM/30/KILL/5"`, allineati alla unit;
  `stop_post` termina ciò che resta del servizio (gruppo di processi, cgroup).
- `yggdrasil.env` su OpenRC: letto come testo, nomi ammessi solo in maiuscolo; rifiutati
  `PATH`, `IFS`, `ENV`, `HOME`, `LC_ALL`, `LD_*`, `RC_*`, `SSD_*` e (fix-wave finale) le
  variabili della glibc `GLIBC_TUNABLES`, `GCONV_PATH`, `LOCPATH`, `MALLOC_*`, `NLSPATH`,
  `HOSTALIASES`, `RES_OPTIONS`, che lo script esporterebbe anche ai processi di root avviati da
  `openrc-run`. `LC_ALL` è rifiutato perché lo script la imposta a `C` durante la lettura e un
  valore scritto nel file andrebbe perso.
- `runuser` richiesto ovunque (su Alpine è un pacchetto a parte); `setsid` deve accettare `-w`
  (prova funzionale); `delgroup` richiesto con BusyBox; un gruppo `yggdrasil` senza utente è un
  errore dichiarato.
- La nota sui comandi presenti in una directory `sbin` ma fuori dal `PATH` nomina solo i
  comandi che nel `PATH` mancano davvero (Fedora 44 e Arch hanno `/usr/sbin` uguale a `bin`).
- L'avviso "URI non applicato" dipende dall'esistenza di `yggdrasil.env`, non di
  `config.toml`.

**E — test di installazione**
- MongoDB del test: `mongo:8` (8.3.11 nella matrice finale), non la 5 della suite, che è fuori
  supporto. Le letture di `platform_config` sono fatte con `mongosh` nel container di MongoDB
  (relay), perché non esiste un client comune ai quattordici sistemi.
- Container OpenRC con `--cgroupns=private` (con quello dell'host OpenRC creerebbe il cgroup
  del servizio nella radice dei cgroup dell'host).
- Installazione reale con il `PATH` ridotto ai comandi dichiarati da `install.sh`;
  directory-trappola per i gestori di pacchetti.
- Arch: l'elenco delle variabili ammesse nell'ambiente dei comandi dell'utente di servizio è
  ricavato dalla pila PAM di `runuser` del sistema (su Arch `system-login` aggiunge variabili
  di sessione); `setpriv` considerato e non adottato.
- Archivi CA: il test sposta anche i symlink; store CA con `update-ca-trust` su rpm e Arch;
  `python3.11` su AlmaLinux 8; testo d'errore di `install` per GNU, BusyBox e uutils (Ubuntu
  26.04).
- `install-test-matrix.sh` per l'intera matrice; `YGGDRASIL_INSTALL_TEST_KEEP_IMAGE` per
  riusare l'immagine fra le modalità; `YGGDRASIL_ARTIFACTS_DIR` per provare i file di una
  release.
- Esito: 28 esecuzioni su 28 verdi (350/359 verifiche sui sistemi systemd, 340/349 su OpenRC,
  351/360 su Arch). Nessun sistema escluso. Dopo la fix-wave finale riprovati solo debian-12,
  fedora-44, alpine-3.22 e arch (355/364, 355/364, 356/365, 359/368), tutti verdi.

**F — workflow**
- Sei job: il test di installazione esce da `build` e diventa `install-test` (un job per
  sistema, senza environment né secret, `timeout-minutes: 30`), alimentato da `matrix-setup`
  (script `python3`, non `jq`); `publish` dipende da `install-test`.
- La chiave privata è rimossa subito dopo la build di `yggdrasil`, prima dello smoke test di
  Asterisk.
- `install-test.sh` crea `packaging/dist/` se manca (checkout pulito del job).
- Il workflow non è mai stato eseguito su GitHub.

**G — guida MongoDB**
- Oltre a quanto previsto: con TLS il driver (`mongodb` 3.9.1, rustls) usa le autorità
  pubbliche incluse nel binario e non l'archivio del sistema; una CA privata va indicata con
  `tlsCAFile` (letto nel codice, non provato).

Limiti e "non provato" aggiornati: `packaging/README.md`, `asterisk-build/README.md`,
`docs/mongodb.md`.
