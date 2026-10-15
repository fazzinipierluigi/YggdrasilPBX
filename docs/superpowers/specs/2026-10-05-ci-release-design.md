# Packaging, pezzo 3 — CI e release

Stato: approvata dall'utente il 2026-10-05 (brainstorming 2026-10-05).

## Contesto

I pezzi 1 e 2 (`develop` a `f1d6b79`) producono in locale il tarball firmato di Asterisk, il
tarball firmato di `yggdrasil`, lo strumento di verifica, e uno script di installazione
provato in un container Debian 12 con systemd (192 verifiche). Manca l'automazione: nessun
gate su push, `release.yml` è un placeholder, i default di `install.sh` sono vuoti.

Fatti letti sul repository:
- Nessun remote git configurato; il repository GitHub non esiste ancora; `gh` non è
  installato. I workflow non sono eseguibili in questo lavoro.
- `.github/workflows/release.yml`: placeholder con i filtri di tag già corretti
  (`[0-9]+.[0-9]+.[0-9]+` e `[0-9]+.[0-9]+.[0-9]+-canary.*`). Nessun workflow di CI.
- ADR-0001 prescrive `actions/attest-build-provenance` come firma; ADR-0004 e tutto il
  codice (updater, `install.sh`, `yggdrasil-sign`) usano zipsign (ed25519). ADR-0004 dice
  "chiave pubblica compilata nel binario": nel codice la chiave pubblica di Asterisk sta in
  `platform_config`, quella di `yggdrasil` è un parametro di `install.sh`.
- Il gate dell'ADR-0001 cita `cargo test --workspace` senza `--test-threads=1`, che la suite
  richiede.
- `packaging/install.sh` ha in testa le variabili `DEFAULT_TARBALL`, `DEFAULT_VERIFY_TOOL`,
  `DEFAULT_VERIFY_TOOL_SHA256`, `DEFAULT_PUBLIC_KEY`, `DEFAULT_ASTERISK_URL`,
  `DEFAULT_ASTERISK_VERSION`, `DEFAULT_ASTERISK_PUBLIC_KEY`, tutte vuote.
- `packaging/build-release.sh` ricava la versione dal `Cargo.toml` di `yggdrasil-server`.
- Rami: `develop` e `master`. Tag: SEMVER senza prefisso `v`.

## Obiettivo

Un tag SEMVER pubblica una release GitHub con artefatti firmati e un `install.sh` che
installa senza parametri. Ogni push e pull request verso `develop` e `master` passa per un
gate di test.

## Vincoli

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione.
- Ogni modifica al codice di produzione ha un test nel proprio crate che fallisce senza la
  modifica.
- Nessun binario, tarball o chiave privata nel repository. La chiave privata non compare
  mai nei log, negli argomenti di comando, negli artefatti.
- Nessun valore inventato: commit SHA delle azioni, versioni, hash e digest vengono da
  comandi, riportati.
- Il comando della suite resta `cargo test --workspace -- --test-threads=1`.
- Unico sistema supportato: Debian 12 x86_64. Nulla viene installato sull'host.
- Nessun remote aggiunto, nessun push, nessuna creazione del repository GitHub, nessuna
  chiave di produzione generata: sono azioni dell'utente.

## Decisioni dell'utente

- Il repository GitHub non esiste ancora: owner e nome si ricavano a runtime nel workflow.
- Firma: zipsign resta l'unica prova di autenticità verificata dal codice; l'attestazione di
  provenienza GitHub è un'aggiunta informativa.
- Una sola chiave di release: privata come secret di un environment GitHub protetto,
  pubblica committata nel repository.

## Componenti

**A — Gate di CI** (`.github/workflows/ci.yml`)
- Eventi: push e pull request verso `develop` e `master`.
- Passi: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace -- --test-threads=1` (Docker disponibile sul runner per
  testcontainers).
- Toolchain: quella di `packaging/versions.env` (`RUST_TOOLCHAIN`).
- Permessi minimi (`contents: read`). Definito come workflow riusabile (`workflow_call`),
  richiamato da `release.yml`.

**B — Workflow di release** (`.github/workflows/release.yml`)
- Evento: push di un tag che rispetta i due filtri esistenti.
- Job, ciascuno dipendente dal precedente:
  1. *gate*: il workflow del componente A.
  2. *controllo del tag*: tag stabile solo se il commit è raggiungibile da `master`; tag
     canary solo se raggiungibile da `develop`; la parte `MAJOR.MINOR.PATCH` del tag coincide
     con la versione del crate `yggdrasil-server`. Altrimenti il workflow fallisce con un
     messaggio che dice quale regola è violata.
  3. *chiave*: environment `release`. Il secret con la chiave privata (base64 di 32 byte)
     viene scritto in un file temporaneo `0600` fuori dall'area di lavoro; la chiave
     pubblica derivata deve coincidere con `packaging/release-signing.pub.b64`. File assente
     o chiavi non corrispondenti: fallimento prima di qualunque build. Il file temporaneo
     viene rimosso alla fine del job, anche in caso di errore.
  4. *Asterisk*: `asterisk-build/build.sh` poi `asterisk-build/smoke-test.sh`.
  5. *yggdrasil*: `packaging/build-release.sh` con la versione del tag.
  6. *installazione*: `packaging/render-install.sh` poi `packaging/install-test.sh` nella
     modalità che usa lo script generato senza parametri (componente D).
  7. *pubblicazione*: `SHA256SUMS` di tutti gli artefatti; `actions/attest-build-provenance`
     sui due tarball e sullo strumento di verifica; release GitHub con: i due tarball, lo
     strumento di verifica e il suo `.sha256`, `runtime-deps.txt`, `install.sh` generato,
     `SHA256SUMS`. `prerelease: true` per i tag canary.
- I job che firmano girano nello stesso job o si passano gli artefatti con
  upload/download: la chiave privata non viene mai caricata come artefatto.
- Permessi dichiarati per job, minimi: `contents: write` solo nel job di pubblicazione,
  `id-token: write` e `attestations: write` solo dove serve l'attestazione.
- Azioni di terze parti fissate per commit SHA, con il tag corrispondente in commento.

**C — Sottocomando `public-key`** (`crates/yggdrasil-tools`)
- `yggdrasil-sign public-key <file-privata>` stampa su stdout la chiave pubblica in base64
  standard, senza toccare alcun file. Serve al controllo di corrispondenza del job *chiave*.
- Funzione di libreria corrispondente, con test: la pubblica derivata coincide con quella
  scritta da `gen-key`; chiave privata di lunghezza sbagliata rifiutata.

**D — Script di installazione della release** (`packaging/render-install.sh`)
- Legge `packaging/install.sh` e produce su un file di destinazione lo stesso script con le
  sette variabili `DEFAULT_*` compilate dai parametri: URL base degli artefatti, versione di
  `yggdrasil`, SHA-256 dello strumento di verifica, chiave pubblica, versione di Asterisk.
  Con una sola chiave di release, `DEFAULT_PUBLIC_KEY` e `DEFAULT_ASTERISK_PUBLIC_KEY`
  coincidono.
- Rifiuta valori che romperebbero lo script (apici, a-capo, caratteri di controllo); fallisce
  se una delle sette variabili non viene trovata esattamente una volta in `install.sh`.
- `packaging/install.sh` nel repository resta con i default vuoti: è il sorgente.
- `packaging/install-test.sh` guadagna una modalità che genera lo script con URL che puntano
  al server HTTPS locale del test e lo esegue SENZA parametri; le verifiche successive sono
  le stesse. La modalità esistente (parametri espliciti) resta.

**E — Versione di release** (`packaging/build-release.sh`)
- Variabile opzionale `YGGDRASIL_RELEASE_VERSION`: se presente sostituisce la versione
  ricavata da `Cargo.toml` nel nome del tarball e nel file `VERSION`. Validata con la stessa
  espressione che `install.sh` applica a `VERSION`. Così `0.1.0-canary.3` e `0.1.0` finiscono
  in directory `versions/` distinte.

**F — ADR** (`docs/progress/DECISIONS.md`)
- ADR-0001: firma = zipsign (ed25519), obbligatoria e verificata dal codice; attestazione di
  provenienza GitHub come informazione supplementare, che nessun codice verifica;
  `SHA256SUMS` come controllo di trasporto; gate con `--test-threads=1`; supporto dichiarato
  Debian 12 x86_64. La correzione è datata e motivata, il testo originale resta leggibile.
- ADR-0004: nota datata che allinea il testo al codice (chiave pubblica di Asterisk in
  `platform_config`, quella di `yggdrasil` nei default di `install.sh`; "compilata nel
  binario" resta un'opzione per il self-update, non realizzato).

**G — Documentazione**
- `packaging/README.md`: procedura di primo rilascio, passo per passo, per l'utente: creare
  il repository, generare la coppia di chiavi di release con `yggdrasil-sign gen-key` su una
  macchina fidata, committare `packaging/release-signing.pub.b64`, creare l'environment
  `release` con il secret, aggiungere il remote, fare il push, creare il tag; cosa pubblica
  la release; come installare dalla release (scarica, leggi, esegui); rotazione della chiave;
  cosa NON è stato provato.
- `docs/progress/STATE.md` e `JOURNAL.md`: voce di completamento.

## Incertezza dichiarata

I workflow non vengono mai eseguiti in questo lavoro. Sono verificati con: analisi statica
(`actionlint`, in container), esecuzione locale di ogni script che chiamano, test completo
dello script di installazione generato. Restano non provati finché il repository non esiste:
accettazione dei file da parte di GitHub, permessi ed environment, comportamento dei
container `--privileged` con systemd sui runner, tempi e spazio su disco, attestazione,
pubblicazione della release, regole sui rami dei tag. Il README lo dichiara, con l'elenco di
ciò che va controllato al primo rilascio.

## Fuori scope

- Creazione del repository GitHub, remote, push, tag reali, protezione dei rami.
- Generazione e custodia della chiave di produzione.
- ARM64; distribuzioni diverse da Debian 12.
- Self-update, `sd-notify`, rollback.
- Rotazione dei log, autenticazione di MongoDB, `logger.conf`, whitelist dei moduli.
- I minori di sicurezza di `install.sh` a backlog dal pezzo 2.

## Verifica

- `actionlint` senza errori sui due workflow.
- `yggdrasil-sign public-key`: test verdi, con evidenza del rosso.
- `packaging/render-install.sh`: lo script generato supera `bash -n` e shellcheck; un valore
  con apice o a-capo è rifiutato.
- `packaging/install-test.sh` nella modalità "script generato senza parametri": codice 0; la
  modalità esistente resta a codice 0.
- `packaging/build-release.sh` con `YGGDRASIL_RELEASE_VERSION=0.1.0-canary.1`: tarball con
  quel nome e quel `VERSION`; valore non valido rifiutato.
- Simulazione locale del job *chiave*: chiave pubblica corrispondente accettata; file
  assente e chiave diversa rifiutati.
- `cargo test --workspace -- --test-threads=1`: tutti i test passano; il totale sale rispetto
  a 350 e va riportato. `clippy` e `fmt` puliti.
- Output di build e test su file, con `echo EXIT_CODE=$?`.

## Scostamenti decisi in esecuzione

Decisi durante l'esecuzione del piano e dopo la review finale del branch; il resto della spec
è lasciato com'era.

- **Quattro job, non sette (componente B).** I sette passi elencati come job sono diventati
  quattro job: `gate`, `preflight`, `build` e `publish`. Controllo del tag, chiave, build di
  Asterisk e di `yggdrasil`, test di installazione e assemblaggio stanno in un solo job
  (`build`), perché la chiave privata non passa fra job e non viene mai caricata come
  artefatto. `publish` è l'unico con permessi di scrittura. `preflight`, senza environment
  e in parallelo a `gate`, anticipa il controllo del tag e quello del file della chiave
  pubblica, che altrimenti emergerebbero dopo l'approvazione del revisore dell'environment.
  `build` ripete il controllo del tag (difesa in profondità).
- **Logica in script di `packaging/`.** I controlli e l'assemblaggio sono script
  (`check-release-tag.sh`, `check-release-key.sh`, `render-install.sh`,
  `assemble-release.sh`), provabili in locale; il workflow li chiama.
- **Riferimenti completi in `check-release-tag.sh`.** Il confronto usa
  `refs/remotes/origin/master` e `refs/remotes/origin/develop`, non `origin/master`: git
  risolve un nome breve prima fra i tag, e un tag con quel nome aggirava il controllo del
  ramo (riprodotto, corretto).
- **Attestazione estesa.** Oltre ai due tarball e allo strumento di verifica, l'attestazione
  copre `install.sh` e `SHA256SUMS`: `install.sh` è il file eseguito come root e contiene la
  chiave pubblica e lo SHA-256 dello strumento. La chiave privata è rimossa subito dopo
  l'ultimo uso, prima del test di installazione.
- **Sonda dei descrittori del test di installazione (preesistente).** La verifica 20 del
  test (pezzo 2) fotografava `/proc/PID/fd` in modo non atomico e falliva a caso, 2
  esecuzioni su 5. Corretta: una fotografia è una sola lettura (un solo `find`), accettata se
  due letture consecutive coincidono; asserzioni invariate.

## Superato dal pezzo 4 (2026-10-06)

La spec `docs/superpowers/specs/2026-10-06-portable-install-design.md` (installazione
portabile) supera questi punti:

- "Unico sistema supportato: Debian 12 x86_64": il supporto è Linux x86_64 con systemd oppure
  OpenRC.
- I file della release sono sei: `runtime-deps.txt` non esiste più, e `SHA256SUMS` ha cinque
  voci.
- Il test di installazione esce dal job `build`: un job `matrix-setup` legge
  `packaging/test/systems.txt` e un job `install-test` per sistema (quattordici, senza
  environment né secret) prova i file della release assemblata; `publish` dipende da tutti.
  La chiave privata è rimossa subito dopo la build di `yggdrasil`, prima dello smoke test di
  Asterisk.
- "Autenticazione di MongoDB" fuori scope: `install.sh` non installa più MongoDB, e la guida
  `docs/mongodb.md` prescrive l'autenticazione.

Stato attuale: `packaging/README.md`, sezione "Rilascio".
