# Packaging, pezzo 4 — installazione portabile, MongoDB a carico dell'utente

Stato: bozza, in attesa di approvazione utente (brainstorming 2026-10-06).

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
