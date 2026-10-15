# Packaging, pezzo 1 — build di Asterisk

Stato: bozza, in attesa di approvazione utente (brainstorming 2026-10-04).

## Contesto

Il backlog residuo è chiuso (`develop` a `a79a626`). Il packaging/deploy è diviso in pezzi; questo
è il primo, scelto dall'utente: è il prerequisito degli altri, perché senza un Asterisk reale
installabile non si può verificare l'uscita di Fase 0 (`systemctl start yggdrasil` su macchina
pulita → sistema in grado di effettuare una chiamata).

Stato di partenza, letto sul codice:
- `asterisk-build/` contiene solo un README.
- Il supervisor installa Asterisk tramite l'updater in `<data_dir>/versions/asterisk/<version>/`
  (`crates/yggdrasil-asterisk-supervisor/src/install.rs`) e avvia
  `<quella directory>/asterisk -C <config_dir>/asterisk.conf -f` (`supervisor.rs`).
- L'updater scarica un `.tar.gz`, ne verifica la firma zipsign (ed25519) e lo estrae.
- `generate_minimal_config` scrive `astmoddir => /usr/lib/asterisk/modules`
  (`asterisk_config.rs:17`): un Asterisk installato dall'updater non troverebbe i propri moduli.
- Le chiavi pubbliche stanno in `platform_config` come base64 (`platform_config.rs`).

Decisioni di riferimento: ADR-0001 (build da sorgente, Asterisk 22 LTS, `--with-jansson-bundled`,
pjproject bundled, `menuselect --enable`, solo Linux x86_64) e ADR-0004 (firma zipsign).

## Obiettivo

Uno script riproducibile produce il tarball di Asterisk 22 LTS (PJSIP + ARI), firmato, che
l'updater esistente installa e che il supervisor esistente avvia fino a rispondere su ARI.

## Vincoli

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione.
- Ogni modifica al codice di produzione ha un test nel proprio crate che fallisce senza la
  modifica.
- Nessun binario, tarball o chiave nel repository: gli artefatti vanno in directory
  git-ignored, le chiavi fuori dal repo.
- Il comando della suite completa resta `cargo test --workspace -- --test-threads=1`; la
  build di Asterisk e lo smoke test NON entrano nella suite (richiedono rete, Docker e
  10–20 minuti): sono script eseguiti a mano e, più avanti, dalla CI.

## Decisioni dell'utente

- Base di build: container `debian:12`, immagine fissata per digest. Il tarball gira su
  sistemi con glibc ≥ 2.36 (Debian 12 e successivi, Ubuntu 24.04 e successivi, Arch).
- Firma: chiave privata ed25519 in un file fuori dal repo, passata allo script; la build
  rifiuta di partire se manca.
- Verifica: smoke test automatico in un container pulito.
- Strumento di firma nel workspace, basato su `zipsign-api` (non il binario `zipsign` esterno).

## Componenti

**A — Strumento di firma** (`crates/yggdrasil-tools`, oggi vuoto)
- Binario `yggdrasil-sign` con due sottocomandi:
  - `gen-key <file-privata> <file-pubblica>`: genera una coppia ed25519, scrive i due file
    (privata con permessi `0600`, rifiuto se un file esiste già) e stampa la chiave pubblica
    in base64, nel formato accettato da `platform_config.public_keys`.
  - `sign <file-privata> <tarball>`: firma il `.tar.gz` sul posto nel formato zipsign per tar,
    lo stesso che `yggdrasil-updater` verifica con `verify_tar`.
- Usa `zipsign-api` alla stessa versione del workspace: il formato è compatibile per
  costruzione.
- Test: un tarball firmato dallo strumento è accettato dalla verifica dell'updater con la
  chiave pubblica corrispondente e rifiutato con un'altra; `gen-key` non sovrascrive file
  esistenti; la chiave pubblica stampata è quella che `platform_config` sa decodificare.

**B — Script di build** (`asterisk-build/`)
- `asterisk-build/versions.env`: versione di Asterisk 22, URL del sorgente ufficiale, SHA-256
  del sorgente, digest dell'immagine `debian:12`. Lo script rifiuta un sorgente il cui hash
  non coincide.
- `asterisk-build/build.sh`: compila dentro il container e produce
  `asterisk-build/dist/asterisk-<versione>-linux-x86_64.tar.gz` più
  `asterisk-build/dist/asterisk-<versione>-linux-x86_64.runtime-deps.txt`.
  - Opzioni di configurazione dall'ADR-0001: `--with-jansson-bundled`, pjproject bundled;
    prerequisiti di build con `contrib/scripts/install_prereq install`.
  - Moduli: selezione di default di menuselect, più abilitazione esplicita dei moduli
    necessari (`res_ari*`, `res_pjsip*`, `chan_pjsip`, `app_dial`, `app_queue`, `pbx_config`).
    Lo script fallisce se uno di questi non risulta compilato. La whitelist ristretta resta
    il punto aperto dell'ADR-0001: fuori scope.
  - Layout del tarball: `asterisk` (binario) alla radice, `lib/` con le librerie condivise
    proprie di Asterisk, `modules/` con i moduli.
  - Rilocabilità: binario e moduli trovano le librerie di `lib/` tramite `rpath` relativo
    (`$ORIGIN`), senza `LD_LIBRARY_PATH` e senza dipendere dal percorso di installazione.
  - `runtime-deps.txt`: librerie di sistema richieste a runtime, ricavate con `ldd` da
    binario e moduli, e i pacchetti Debian 12 che le forniscono.
  - Firma finale con `yggdrasil-sign sign`; lo script richiede la variabile
    `YGGDRASIL_SIGNING_KEY` (percorso della chiave privata) e fallisce subito se manca o se
    il file non esiste.
- `asterisk-build/dist/` è git-ignored.

**C — Configurazione minima per un Asterisk reale**
(`crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs`)
- `astmoddir` punta alla directory `modules` dell'installazione della versione configurata
  (`<data_dir>/versions/asterisk/<version>/modules`), non più a `/usr/lib/asterisk/modules`.
- `modules.conf` con `autoload = yes`: senza questo file Asterisk non carica alcun modulo.
- Creazione delle directory di lavoro dichiarate in `asterisk.conf` che Asterisk richiede già
  esistenti all'avvio.
- Elenco esatto di file e directory: lo stabilisce lo smoke test (vedi "Incertezza
  dichiarata"). Ogni aggiunta ha un test nel crate.
- I permessi restano quelli attuali: directory di configurazione `0700`, `ari.conf` `0600`.

**D — Smoke test** (`asterisk-build/smoke-test.sh`)
- Container `debian:12-slim` pulito, con i soli pacchetti elencati in `runtime-deps.txt`.
- Estrae il tarball in una directory con lo stesso layout usato dall'updater.
- Genera la configurazione con il codice reale del supervisor (un piccolo binario o esempio
  del crate che chiama `generate_minimal_config`), non con una copia scritta a mano.
- Avvia `asterisk -C <config>/asterisk.conf -f` come utente non root e interroga
  `GET /ari/asterisk/info` con le credenziali configurate.
- Esito: codice di uscita 0 solo se ARI risponde 200 entro un tempo limite; in caso
  contrario stampa il log di Asterisk.
- Verifica anche che il tarball firmato sia accettato dalla verifica dell'updater con la
  chiave pubblica della coppia usata.

## Incertezza dichiarata

Questo Asterisk non è mai stato compilato né avviato in questo ambiente. Non sono noti a
priori: l'elenco completo dei file di configurazione e delle directory necessari per arrivare
ad ARI, l'elenco delle librerie di runtime, eventuali moduli da disabilitare perché
richiedono configurazione assente. Il piano prevede un ciclo "avvia, leggi l'errore,
correggi" dentro il task dello smoke test, con ogni scoperta riportata e tradotta in una
modifica testata del componente C o dello script B.

## Fuori scope

- Unit systemd, utente di servizio, layout di installazione di `yggdrasil` (pezzo 2).
- Workflow di release in CI e pubblicazione degli artefatti (pezzo 3).
- Riconciliazione tra ADR-0001 (`attest-build-provenance`) e ADR-0004 (zipsign): qui si usa
  zipsign, come il codice; la correzione dell'ADR va fatta con il pezzo 3.
- Whitelist ristretta dei moduli; ARM64; self-update; chiamata SIP end-to-end.

## Documentazione

- `asterisk-build/README.md`: come generare le chiavi, eseguire build e smoke test,
  prerequisiti (Docker, rete), dove finiscono gli artefatti, come caricare `download_url`,
  `public_keys` e `version` in `platform_config`.
- `docs/progress/STATE.md` e `JOURNAL.md`: voce di completamento, con le scoperte dello
  smoke test.

## Verifica

- `asterisk-build/build.sh` termina con codice 0 e produce tarball firmato e
  `runtime-deps.txt`.
- `asterisk-build/smoke-test.sh` termina con codice 0.
- `cargo test --workspace -- --test-threads=1`: tutti i test passano; il totale sale
  rispetto a 322 e va riportato.
- `cargo clippy --workspace --all-targets -- -D warnings` e `cargo fmt --all --check` puliti.
- Output di build e test su file, con `echo EXIT_CODE=$?`.

## Superato dal pezzo 4 (2026-10-06)

La spec `docs/superpowers/specs/2026-10-06-portable-install-design.md` (installazione
portabile) supera questi punti:

- `runtime-deps.txt` non viene più prodotto né pubblicato: il tarball include tutte le
  librerie richieste da binario e moduli, glibc 2.36, il loader, i moduli NSS e gconv di glibc
  e i plugin aperti con `dlopen`, con `LIBRARIES.txt` (pacchetto Debian d'origine e versione).
- `asterisk` nella radice del tarball è un wrapper `sh`; il binario vero è `asterisk.bin`,
  avviato con il loader incluso. Il nome del processo diventa `ld-linux-x86-64`.
- Il tarball non richiede più "sistemi con glibc ≥ 2.36": gira anche senza glibc nel sistema
  (Alpine) e con una glibc più vecchia (AlmaLinux 8).
- Lo smoke test non installa i pacchetti di `runtime-deps.txt`: gira su cinque sistemi senza
  alcun pacchetto per Asterisk, e confronta gli elenchi dei moduli caricati.

Stato attuale e limiti: `asterisk-build/README.md`.
