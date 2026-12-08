# Installazione portabile — Implementation Plan

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Un solo `install.sh` e una sola coppia di tarball installano il centralino su Linux x86_64 con systemd oppure OpenRC, senza installare pacchetti; MongoDB è un prerequisito esterno, indicato con un URI e documentato.

**Architecture:** `yggdrasil` e `yggdrasil-sign` diventano binari statici (musl). Il tarball di Asterisk include tutte le librerie, glibc e il loader, e `asterisk` diventa un wrapper `sh` che avvia il binario vero con il loader incluso. `install.sh` perde ogni gestore di pacchetti e l'installazione di MongoDB, riconosce l'init e installa una unit systemd o uno script OpenRC. Il test di installazione gira su una matrice di quattordici sistemi letta da un solo file.

**Tech Stack:** Rust edition 2024 (target `x86_64-unknown-linux-musl`), Bash, `sh` POSIX (wrapper), Docker, systemd, OpenRC, GitHub Actions, `patchelf`, `actionlint`, shellcheck.

**Spec:** `docs/superpowers/specs/2026-10-06-portable-install-design.md`

## Global Constraints

- Zero `unwrap`/`expect`/`panic!` nei `src/` di produzione (nei test sono ammessi).
- Ogni modifica al codice di produzione ha un test nel proprio crate che fallisce senza la modifica.
- Tutti i comandi `cargo test` usano `--no-fail-fast`. Il comando della suite resta `cargo test --workspace -- --test-threads=1`.
- Nessun binario, tarball o chiave privata nel repository. Mai leggere `~/.config/yggdrasil-dev/asterisk-signing.priv`: solo passarne il percorso.
- Nessun valore inventato: versioni, digest, hash, nomi di immagini e di pacchetti vengono da comandi, riportati con il comando d'origine.
- Nulla viene installato sull'host: gestori di pacchetti, `useradd`, `adduser`, `systemctl`, `rc-service`, `install.sh` come root solo dentro container. `--privileged` solo per i container di test con un init.
- Modello di sicurezza di `install.sh` invariato: root non scrive mai sotto `/var/lib/yggdrasil`; ogni operazione lì gira come utente di servizio con ambiente vuoto, directory `/`, nuova sessione, nessun descrittore ≥3, output su file di root. Le prove di sicurezza esistenti (sezioni 19 e 20 di `packaging/test/in-container-test.sh`) restano, con le asserzioni invariate, e girano su ogni sistema.
- `install.sh` non installa nulla: nessuna chiamata a `apt`, `apt-get`, `dpkg`, `dnf`, `yum`, `rpm`, `pacman`, `apk`, `zypper`.
- `install.sh` resta in bash. Il wrapper di Asterisk è `sh` POSIX (Alpine non ha bash di serie).
- Script bash: `set -euo pipefail`, quoting, pulizia su EXIT/INT/TERM, nessun segreto su stdout/stderr né in argomenti visibili in `ps`.
- Nessun remote, push, tag, chiave di produzione, `packaging/release-signing.pub.b64`.
- Commit senza trailer `Co-Authored-By` e senza riferimenti AI.
- Output di build e test su file, poi `echo EXIT_CODE=$?`. Nessuna pipe nei comandi `cargo`. Log in `/home/gigi/Scrivania/Projects/YggdrasilPBX/.superpowers/sdd/2026-10-06-portable-install/logs/` (assoluto, repo principale). Temporanei sotto `packaging/dist/` o `asterisk-build/dist/`, mai `/tmp`.
- Ricerche strutturali: `codebase-memory-mcp` prima di `grep`. `grep` solo per letterali e file non di codice.
- Testi, commenti e messaggi in italiano. Identificatori nella forma originale.
- Container preesistenti `sad_carson`, `gifted_moore`, `eloquent_yalow`: non toccarli. Nessun container, rete o volume Docker tuo deve restare a fine task.

## Matrice

File `packaging/test/systems.txt`, una riga per sistema: `id immagine famiglia init`.

```
debian-13 debian:13 deb systemd
debian-12 debian:12 deb systemd
ubuntu-26.04 ubuntu:26.04 deb systemd
ubuntu-24.04 ubuntu:24.04 deb systemd
ubuntu-22.04 ubuntu:22.04 deb systemd
fedora-44 fedora:44 rpm systemd
fedora-43 fedora:43 rpm systemd
almalinux-10 almalinux:10 rpm systemd
almalinux-9 almalinux:9 rpm systemd
almalinux-8 almalinux:8 rpm systemd
alpine-3.24 alpine:3.24 apk openrc
alpine-3.23 alpine:3.23 apk openrc
alpine-3.22 alpine:3.22 apk openrc
arch archlinux:latest pacman systemd
```

Le versioni vengono da `https://endoflife.date/api/<distribuzione>.json` (2026-10-06; Debian 11 e Fedora 42 escluse perché a fine vita). I nomi delle immagini vanno confermati con `docker manifest inspect <immagine>` prima di scrivere il file (Task 4): un'immagine che non esiste non si sostituisce a occhio, si riporta.

## Review Focus

1. Una libreria o un plugin di glibc preso dal sistema invece che dal tarball (per esempio `libnss_*`, `libresolv`, `gconv`): su Alpine non esiste, su altre distribuzioni è di una versione diversa. Atteso: tutto si risolve dentro il tarball, verificato su un sistema senza glibc.
2. Il wrapper di Asterisk che non usa `exec`, cambia il PID o non inoltra i segnali: il supervisor perde il processo e allo stop Asterisk resta orfano. Atteso: stesso PID del wrapper, `SIGTERM` arriva ad Asterisk, nessun processo residuo.
3. `install.sh` su un sistema dove manca un comando richiesto: atteso un solo messaggio che li elenca tutti, uscita con errore prima di qualunque modifica al sistema (nessun utente creato, nessuna directory).
4. URI di MongoDB assente o vuoto: uscita con errore e rimando alla guida, prima di qualunque modifica. URI con caratteri speciali nella password: scritto intatto in `yggdrasil.env`, mai nei log.
5. Il sostituto di `runuser` su un sistema che non lo ha: non deve passare descrittori di root né ambiente di root. La sonda della sezione 20 deve girare anche lì con le stesse asserzioni.

---

### Task 1: `yggdrasil` e `yggdrasil-sign` statici (componente A)

**Files:**
- Modify: `packaging/container-build-release.sh`, `packaging/build-release.sh`, `packaging/versions.env` (solo se serve un valore nuovo)
- Modify: `asterisk-build/build.sh`, `asterisk-build/smoke-test.sh` (solo dove compilano gli strumenti Rust che girano dentro i container)

**Interfaces:**
- Produces (usato dai Task 2–5): `packaging/dist/yggdrasil-<v>-linux-x86_64.tar.gz` con dentro `yggdrasil` statico; `packaging/dist/yggdrasil-sign-linux-x86_64` statico; stessi nomi di file di oggi. Il tarball di `yggdrasil` contiene ancora `runtime-deps.txt` (lo toglie il Task 3).

Leggere prima `packaging/build-release.sh`, `packaging/container-build-release.sh`, `packaging/README.md` (sezione sulla build), `asterisk-build/build.sh`, `asterisk-build/smoke-test.sh`.

- [x] **Step 1: Build statica**

In `container-build-release.sh`: `rustup target add x86_64-unknown-linux-musl`; pacchetti di build necessari a compilare le dipendenze C per musl (per esempio `musl-tools`, più ciò che `aws-lc-sys` e `ring` chiedono: ricavarlo dall'errore di build, non a memoria, e riportarlo); `cargo build --release --locked --target x86_64-unknown-linux-musl` per i due binari; copia da `target/x86_64-unknown-linux-musl/release/`. La cache esistente in `packaging/dist/cache/` resta utilizzabile.

Sostituire il controllo `ldd … not found` con un controllo che fallisce se il binario NON è statico, per entrambi i binari:

```bash
for binary in /out/yggdrasil /out/yggdrasil-sign-linux-x86_64; do
    if readelf -lW "$binary" | grep -q 'INTERP'; then
        echo "$binary ha un interprete dinamico: non è statico" >&2; exit 1
    fi
    if readelf -dW "$binary" | grep -q 'NEEDED'; then
        echo "$binary dipende da librerie condivise" >&2; exit 1
    fi
done
```

(`readelf` è in `binutils`, già presente con `build-essential`; verificare.) Se un binario `static-pie` risulta con `INTERP` assente ma `ldd` lo dichiara dinamico, vale `readelf`.

- [x] **Step 2: Strumenti usati dentro i container di Asterisk**

`asterisk-build/build.sh` e `smoke-test.sh` compilano sull'host `yggdrasil-sign`, `yggdrasil-asterisk-config`, `yggdrasil-ari-ping` e li eseguono in container Debian. Dal Task 2 gireranno anche in container Alpine e AlmaLinux 8: devono essere statici. Scegliere e riportare la via più semplice: compilarli con `--target x86_64-unknown-linux-musl` sull'host SOLO se il target è già installato (`rustup target list --installed`), altrimenti compilarli nel container di build del Task 1 e prenderli da `packaging/dist/`. NON installare target o pacchetti sull'host: se il target manca sull'host, vale la seconda via. Aggiungere `--locked` dove manca (voce di backlog).

- [x] **Step 3: Prove**

```bash
L=/home/gigi/Scrivania/Projects/YggdrasilPBX/.superpowers/sdd/2026-10-06-portable-install/logs; mkdir -p $L
YGGDRASIL_SIGNING_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.priv" packaging/build-release.sh > $L/t1-build.log 2>&1; echo EXIT_CODE=$?
```

Poi, ciascuna con log ed exit code:
- `file` e `readelf -lW`/`-dW` sui due binari prodotti: statici.
- Esecuzione in container senza glibc e con glibc vecchia, binari montati in sola lettura, `--rm --init --network none`: `alpine:3.22` e `almalinux:8` → `yggdrasil-sign` senza argomenti esce con 2 e stampa l'uso; `yggdrasil --help` (o l'opzione che il binario accetta davvero: leggerla dal codice) esce con il codice atteso. Immagini da scaricare: `alpine:3.22`, `almalinux:8` (previste dal piano).
- TLS con i certificati del sistema, dove un errore di collegamento statico si vede: in `alpine:3.22` con `ca-certificates` installato nel container, `yggdrasil-sign verify` non basta (non usa la rete); usare il test di installazione esistente come prova: `YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" packaging/install-test.sh` → `EXIT_CODE=0`, 192 verifiche (Debian 12, script ancora invariato): prova che il binario statico scarica Asterisk in HTTPS con la CA locale e parla con MongoDB.
- `cargo test --workspace --no-fail-fast -- --test-threads=1` NON serve qui (nessun `src/` toccato); `bash -n` e shellcheck (`koalaman/shellcheck:stable`, già locale) sugli script toccati.

- [x] **Step 4: Commit**

```bash
git add packaging asterisk-build
git commit -m "feat: yggdrasil e strumenti compilati statici (musl), nessuna dipendenza dal sistema"
```

---

### Task 2: Tarball di Asterisk autonomo e prova di fattibilità (componenti B e C)

**Files:**
- Modify: `asterisk-build/container-build.sh`, `asterisk-build/build.sh`, `asterisk-build/smoke-test.sh`, `asterisk-build/container-smoke.sh`, `asterisk-build/versions.env`
- Create: `asterisk-build/asterisk-wrapper.sh` (sorgente del wrapper copiato nel tarball come `asterisk`)

**Interfaces:**
- Consumes: strumenti statici del Task 1.
- Produces (usato dai Task 3–5): `asterisk-build/dist/asterisk-<av>-linux-x86_64.tar.gz` con layout: `asterisk` (wrapper `sh`, eseguibile), `asterisk.bin` (binario vero), `lib/` (tutte le librerie, glibc e loader `ld-linux-x86-64.so.2` compresi), `modules/`, `data/`, `LIBRARIES.txt` (libreria, pacchetto Debian d'origine, versione). `runtime-deps.txt` non viene più prodotto. `smoke-test.sh` accetta la variabile `ASTERISK_SMOKE_IMAGE` (default: l'immagine Debian 12 slim di `versions.env`) per scegliere il sistema della prova.

**Questo task è la prova di fattibilità della spec (componente C).** Se, dopo un tentativo serio, Asterisk non parte o non carica i moduli su Alpine 3.22 o AlmaLinux 8 per una causa che non si risolve dentro questo task: NON forzare, NON allentare le prove. Tornare con `BLOCKED`, la causa precisa, i log, e ciò che è stato tentato. Il lavoro si ferma lì e la decisione torna all'utente.

- [x] **Step 1: Raccolta delle librerie**

In `container-build.sh`, dopo la costruzione di `$pkg`:
- rinominare il binario in `$pkg/asterisk.bin`;
- dall'elenco `ldd` già calcolato, copiare in `$pkg/lib/` OGNI libreria risolta fuori da `$pkg` (seguendo i symlink, mantenendo il soname come nome del file), glibc compresa (`libc.so.6`, `libm.so.6`, `libresolv.so.2`, `libdl`, `libpthread`, `librt` e le altre che `ldd` elenca) e il loader (`/lib64/ld-linux-x86-64.so.2`);
- ripetere la chiusura finché non compaiono librerie nuove (le librerie copiate hanno dipendenze proprie);
- plugin caricati a runtime che `ldd` non vede: i moduli NSS di glibc (`libnss_files`, `libnss_dns`) se nella glibc dell'immagine di build sono file separati (verificare: da glibc 2.34 sono dentro `libc.so.6`; riportare cosa si trova con `ls`), e ogni altra libreria aperta con `dlopen` che emerge dalle prove dello Step 4 (riportare quali e come sono state trovate);
- `patchelf --set-rpath '$ORIGIN'` sulle librerie copiate che hanno un rpath o runpath assoluto; NON toccare il loader né `libc.so.6` con `patchelf` oltre lo stretto necessario (riportare ogni file modificato);
- `LIBRARIES.txt`: per ogni file di `lib/` non costruito da Asterisk, il pacchetto Debian d'origine e la versione (`dpkg -S`, `dpkg-query -W`), stessa robustezza dell'analisi attuale di `dpkg -S`;
- eliminare la produzione di `runtime-deps.txt` e la variabile `deps_file`; aggiornare `give_output_to_host_user`.

- [x] **Step 2: Wrapper**

`asterisk-build/asterisk-wrapper.sh`, `#!/bin/sh`, POSIX, senza bashismi (verificare con `shellcheck --shell=sh` e con `dash -n`):

```sh
#!/bin/sh
# Avvia Asterisk con il loader e le librerie del tarball: nessuna libreria
# del sistema viene usata, glibc compresa. `exec`: il processo resta lo
# stesso (stesso PID, segnali e codice di uscita arrivano direttamente).
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P) || exit 127
exec "$here/lib/ld-linux-x86-64.so.2" --library-path "$here/lib" --argv0 asterisk "$here/asterisk.bin" "$@"
```

Verificare che `--argv0` esista nel loader dell'immagine di build (`ld-linux-x86-64.so.2 --help`); se manca, toglierlo e riportarlo. `LD_LIBRARY_PATH`, `LD_PRELOAD` e le altre variabili `LD_*` ereditate vanno tolte dall'ambiente prima dell'`exec` (`unset`), perché farebbero entrare librerie del sistema. Conseguenza da verificare e riportare: il nome del processo (`/proc/PID/comm`) diventa quello del loader, non `asterisk`.

- [x] **Step 3: Verifica di chiusura nella build**

Sostituire la prova di rilocabilità: per ogni ELF di `$pkg` (binario, moduli, librerie), eseguire il loader INCLUSO in modalità elenco (`"$pkg/lib/ld-linux-x86-64.so.2" --library-path "$pkg/lib" --list <file>`) e fallire se una riga risolve fuori da `$pkg` o dice `not found`. La build fallisce con il nome del file.

- [x] **Step 4: Smoke test su tre sistemi**

Adattare `smoke-test.sh` e `container-smoke.sh`: nessun pacchetto di runtime installato per Asterisk (via `$RUNTIME_PACKAGES`); gli strumenti che la prova usa (`socat`, `curl`, `util-linux`) si installano con il gestore dell'immagine, scelto dentro `container-smoke.sh` in base a ciò che c'è (`apt-get`, `dnf`, `apk`); se `container-smoke.sh` usa bash, su Alpine bash si installa con `apk` prima (oppure lo script diventa `sh`: scegliere e riportare). Asterisk si avvia SEMPRE tramite il wrapper `asterisk`.

Prove in più dentro il container, oltre a quelle di oggi (ARI 200/401, client reale `AriClient::ping`):
- nessuna libreria presa dal sistema: `/proc/<pid>/maps` del processo Asterisk in esecuzione non contiene percorsi di file `.so` fuori dalla directory del tarball estratto (esclusi `[vdso]` e simili);
- su Alpine: `ls /lib/ld-linux-x86-64.so.2 /lib64/ld-linux-x86-64.so.2` fallisce (nessuna glibc nel sistema) e Asterisk parte comunque;
- l'elenco dei moduli caricati (`asterisk -rx 'module show'` tramite il wrapper, oppure dal log) è IDENTICO sui tre sistemi: salvarlo per sistema e confrontarlo con `diff`;
- risoluzione dei nomi con la glibc inclusa: `localhost` e un nome definito in `/etc/hosts` del container (aggiunto con `--add-host`) risolti da Asterisk — scegliere un comando di Asterisk che risolva un nome e ne mostri l'esito, e riportarlo; se non esiste un comando adatto, riportarlo come non provato, con il motivo;
- `SIGTERM` al PID del wrapper: Asterisk termina, nessun processo residuo, il PID osservato prima e dopo l'`exec` è lo stesso.

Esecuzione, ciascuna con log ed exit code (`$L/t2-*.log`):

```bash
YGGDRASIL_SIGNING_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.priv" asterisk-build/build.sh > $L/t2-build.log 2>&1; echo EXIT_CODE=$?
YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" asterisk-build/smoke-test.sh > $L/t2-smoke-debian12.log 2>&1; echo EXIT_CODE=$?
ASTERISK_SMOKE_IMAGE=alpine:3.22 YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" asterisk-build/smoke-test.sh > $L/t2-smoke-alpine322.log 2>&1; echo EXIT_CODE=$?
ASTERISK_SMOKE_IMAGE=almalinux:8 YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" asterisk-build/smoke-test.sh > $L/t2-smoke-alma8.log 2>&1; echo EXIT_CODE=$?
```

Expected: tutti `0`. Riportare dimensione del tarball prima e dopo, numero di file in `lib/`, numero di moduli caricati.

Mutazione di controllo: togliere una libreria da `lib/` di un tarball estratto (copia sotto `asterisk-build/dist/`) → la verifica di chiusura o lo smoke test fallisce; log.

- [x] **Step 5: Conseguenze sul resto**

- `packaging/build-release.sh` oggi copia `runtime-deps.txt` nel tarball di `yggdrasil` e fallirebbe senza: in questo task va fatto il minimo perché `packaging/build-release.sh` continui a funzionare (il file esce dal tarball; `install.sh` oggi lo pretende a `install.sh:397` e lo usa in `install_packages`). Scelta obbligata: in questo task NON toccare `install.sh`; lasciare che `build-release.sh` continui a includere un `runtime-deps.txt` VUOTO di soli commenti non è ammesso (`install.sh` rifiuta un elenco vuoto? verificarlo). Se `install.sh` attuale non può funzionare con il tarball nuovo, dichiararlo: il test di installazione resta rosso fino al Task 3, e NON va eseguito qui. Riportare lo stato esatto.
- `packaging/test/in-container-test.sh:198,216` usa `pgrep -x asterisk`: con il wrapper il nome del processo cambia. NON toccarlo qui: riportare nel report il nome osservato, serve al Task 3.

- [x] **Step 6: Commit**

```bash
git add asterisk-build
git commit -m "feat: tarball di Asterisk autonomo, librerie, glibc e loader inclusi, avvio tramite wrapper"
```

---

### Task 3: `install.sh` portabile, MongoDB esterno, OpenRC (componente D e base di E)

**Files:**
- Modify: `packaging/install.sh`, `packaging/yggdrasil.service`, `packaging/build-release.sh`, `packaging/install-test.sh`, `packaging/test/in-container-test.sh`
- Create: `packaging/yggdrasil.openrc`, `packaging/test/systems.txt` (solo le righe `debian-12` e `alpine-3.22`: il Task 4 lo completa), `packaging/test/Dockerfile.deb`, `packaging/test/Dockerfile.apk`
- Delete: `packaging/test/Dockerfile`

**Interfaces:**
- Consumes: tarball del Task 2, binari del Task 1.
- Produces (usato dai Task 4–6):
  - tarball di `yggdrasil` con: `VERSION`, `yggdrasil`, `yggdrasil.service`, `yggdrasil.openrc`; niente `runtime-deps.txt`;
  - `install.sh`: `--mongodb-uri` o `MONGODB_URI` obbligatorio; nessun gestore di pacchetti; init systemd oppure OpenRC;
  - `packaging/install-test.sh <id-sistema>` (default `debian-12`): legge la riga da `packaging/test/systems.txt` (`id immagine famiglia init`), costruisce l'immagine da `packaging/test/Dockerfile.<famiglia>` con `--build-arg BASE=<immagine>`, avvia un container MongoDB separato con autenticazione su una rete Docker propria, esegue le verifiche, rimuove container, rete e immagini temporanee. Variabili esistenti invariate (`YGGDRASIL_VERIFY_KEY`, `YGGDRASIL_INSTALL_TEST_MODE`, `YGGDRASIL_RELEASE_VERSION`);
  - in `in-container-test.sh`: funzioni `svc_start`, `svc_stop`, `svc_is_active`, `svc_logs`, `svc_pid` che nascondono systemd/OpenRC; ogni verifica comune le usa.

Leggere per intero `packaging/install.sh`, `packaging/install-test.sh`, `packaging/test/in-container-test.sh`, `packaging/README.md` (modello di sicurezza), e il report del Task 2 (nome del processo, layout del tarball).

- [x] **Step 1: `install.sh`, ciò che esce**

Rimuovere: `check_platform` nella forma attuale, `apt_install`, `package_installed`, `install_download_tools`, `install_packages`, `install_mongodb`, `MONGODB_SERIES`, `MONGODB_KEY_URL`, il requisito di `runtime-deps.txt` in `extract_release`, ogni testo che parla di Debian 12, di pacchetti o di MongoDB installato dallo script (uso, messaggi finali). Il messaggio di aggiornamento non deve contenere `systemctl start yggdrasil`, `wizard`, `ssh -L` (verifica esistente del test).

- [x] **Step 2: `install.sh`, requisiti**

`check_requirements`, PRIMA di qualunque modifica al sistema e subito dopo `parse_args`: raccoglie tutte le mancanze e, se ce ne sono, le stampa in un solo messaggio ed esce con 1. Controlli: `uname -s` = `Linux`; `uname -m` = `x86_64`; init riconosciuto — systemd se esiste `/run/systemd/system` e c'è `systemctl`, OpenRC se c'è `rc-service` e (`/run/openrc` esiste oppure `/sbin/openrc` esiste), altrimenti errore "init non supportato: servono systemd oppure OpenRC"; comandi usati dallo script (elenco ricavato dallo script stesso, non a memoria: `curl`, `tar`, `sha256sum`, `install`, `mktemp`, `setsid`, lo strumento per cambiare utente, quelli per creare utente e gruppo, e gli altri che emergono); archivio di certificati CA presente (uno fra i percorsi usuali: `/etc/ssl/certs/ca-certificates.crt`, `/etc/pki/tls/certs/ca-bundle.crt`, `/etc/ssl/cert.pem`, `/etc/ssl/ca-bundle.pem`; se nessuno esiste, errore che dice di installare i certificati CA). Il messaggio nomina il comando mancante, non il pacchetto.

MongoDB: URI assente → `usage_error` con il testo: `manca l'URI di MongoDB: indicarlo con la variabile d'ambiente MONGODB_URI oppure con --mongodb-uri. MongoDB va installato e configurato a parte: vedi docs/mongodb.md`. Le validazioni esistenti dell'URI (vuoto, caratteri di controllo) restano. Lo script non contatta MongoDB.

- [x] **Step 3: `install.sh`, utente e cambio di utente**

`create_user`: `groupadd`/`useradd` se presenti, altrimenti `addgroup`/`adduser` di BusyBox, con gli stessi attributi (sistema, nessuna shell di login, home `/var/lib/yggdrasil` non creata dallo strumento, gruppo omonimo). Idempotente come oggi.

`as_service_user`: oggi usa `runuser` con `env -i`, `cd /`, `setsid`, chiusura dei descrittori ≥3, output su file. Se `runuser` manca su un sistema della matrice (verificarlo in `alpine:3.22` con `command -v runuser`; BusyBox ha `su`, e `runuser` sta in un pacchetto di util-linux), scegliere UNA delle due vie e motivarla: (a) `runuser` resta un comando richiesto ovunque (l'utente lo installa: sul sistema di test lo installa il Dockerfile); (b) un sostituto con le stesse garanzie. Preferire (a) se evita un secondo percorso di codice da rivedere per la sicurezza. In entrambi i casi la sezione 20 del test gira anche su Alpine con le stesse asserzioni.

- [x] **Step 4: Init**

`packaging/yggdrasil.service`: togliere `mongod.service` da `After=`. Nient'altro.

`packaging/yggdrasil.openrc` (installato in `/etc/init.d/yggdrasil`, modo 0755, root): `#!/sbin/openrc-run`; `supervisor=supervise-daemon`; `command=/var/lib/yggdrasil/current/yggdrasil`; `command_args="--config /etc/yggdrasil/config.toml"`; `command_user="yggdrasil:yggdrasil"`; variabili d'ambiente da `/etc/yggdrasil/yggdrasil.env` (stesso file della unit: verificare il formato che `write_env` produce e che il modo scelto per caricarlo lo legga senza eseguirne il contenuto come shell se evitabile; se va per forza letto come shell, dichiararlo e verificare che il file resti `root:yggdrasil 0640` non scrivibile dal servizio); riavvio automatico (`respawn_delay=2`, `respawn_max` adeguato); log su `/var/log/yggdrasil/` (`output_log`/`error_log`), directory creata da `install.sh` con proprietario dell'utente di servizio come già avviene; `depend() { need net; }`; allo stop termina tutto il gruppo di processi (Asterisk compreso): verificare con `supervise-daemon` e riportare come è ottenuto. Commento di testa: nessun equivalente di `ProtectSystem`, `ProtectHome`, `PrivateTmp`, `NoNewPrivileges`, `ReadWritePaths`.

`install_unit` → `install_service`: systemd come oggi (`daemon-reload`, `enable`); OpenRC: copia dello script, `rc-update add yggdrasil default`. `final_message`: comandi di avvio, stato e log giusti per l'init rilevato; su OpenRC una riga in più che dichiara l'assenza dell'hardening di systemd. Riavvio in caso di aggiornamento: come oggi, con il comando dell'init rilevato.

`build-release.sh`: tarball con `VERSION yggdrasil yggdrasil.service yggdrasil.openrc`; niente `runtime-deps.txt`, niente dipendenza da `asterisk-build/dist/*.runtime-deps.txt`. `extract_release` in `install.sh` pretende i quattro file.

- [x] **Step 5: Test, impalcatura**

`packaging/test/Dockerfile.deb` (da quello attuale): systemd più gli strumenti che ORA sono prerequisiti dell'utente (`curl`, `ca-certificates`, `util-linux` per `runuser`/`setsid`, `bash`) e quelli del test (`openssl`, `python3`, `procps`, `iproute2`). `packaging/test/Dockerfile.apk`: `openrc`, `bash`, `curl`, `ca-certificates`, `util-linux` (e il pacchetto che fornisce `runuser`, se scelta la via (a)), `shadow` SOLO se serve davvero (preferire `adduser` di BusyBox: è il caso reale), `openssl`, `python3`, `procps`, `iproute2`, e ciò che serve perché OpenRC parta come PID 1 in un container (`CMD ["/sbin/init"]`; riportare gli accorgimenti necessari, per esempio servizi da disattivare). I nomi dei pacchetti si verificano con il gestore dell'immagine, non a memoria.

`install-test.sh`: argomento `<id-sistema>`; rete Docker propria (`yggdrasil-test-<pid>`); container MongoDB con autenticazione (`MONGO_INITDB_ROOT_USERNAME`/`PASSWORD` generati a caso a ogni esecuzione, password con caratteri speciali che richiedono percent-encoding nell'URI: è la prova del Review Focus 4), stessa versione maggiore che usa la suite (ricavarla da `testcontainers-modules` in `Cargo.lock`/sorgente del modulo e riportarla; se l'immagine non è locale, il `docker pull` è previsto), un utente applicativo creato con `mongosh` nel container con ruolo `readWriteAnyDatabase` su `admin` (è ciò che la guida prescriverà); URI passato a `install.sh` da ambiente, mai da argomento. `trap` di pulizia che rimuove container, rete, immagine temporanea anche su errore o segnale. I container con init usano `--privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw` come oggi; il container MongoDB NON è privilegiato.

`in-container-test.sh`: funzioni `svc_*` per l'init; `asterisk_pid` e `no_asterisk_process` adattati al nome reale del processo (dal report del Task 2) senza perdere precisione (devono trovare SOLO il processo Asterisk dell'utente di servizio: per esempio confronto su `/proc/PID/cmdline` o `exe`); CA locale installata nello store di sistema con il comando della famiglia (`update-ca-certificates` su deb e apk — verificare; il Task 4 aggiunge rpm e pacman).

- [x] **Step 6: Test, verifiche**

Restano tutte le sezioni 1–21, con queste differenze:
- sezione 1 e seguenti: tolte le verifiche "curl non è nell'immagine", "curl è ora installato", "pacchetti nuovi"; al loro posto: elenco dei pacchetti installati (comando della famiglia) IDENTICO prima e dopo `install.sh`, e nessun processo di un gestore di pacchetti avviato;
- sezione 6: niente `mongod` locale; `yggdrasil.env` contiene l'URI passato, byte per byte; l'URI non compare nei log né in `ps`;
- sezione 9 (hardening nel mount namespace del servizio): solo se init = systemd. Su OpenRC, al suo posto: il processo gira come `yggdrasil:yggdrasil`; non può scrivere in `/etc/yggdrasil/config.toml`, `/etc/yggdrasil/yggdrasil.env`, `/etc/init.d/yggdrasil`; ucciso con `SIGKILL` viene riavviato da `supervise-daemon`; `rc-service yggdrasil stop` termina anche Asterisk;
- sezione 18 (stop): nessun processo Asterisk residuo, su entrambi gli init;
- sezioni 19 e 20: asserzioni invariate, su entrambi i sistemi;
- prove negative nuove, PRIMA dell'installazione, ciascuna con verifica che il sistema sia intatto (`system_untouched`): URI assente (né variabile né argomento) → uscita ≠ 0, messaggio con `docs/mongodb.md`; `MONGODB_URI` vuota → come oggi; un comando richiesto reso irreperibile (`PATH` ristretto a una directory con symlink a tutti i comandi tranne `curl` e `sha256sum`) → uscita ≠ 0, il messaggio li nomina ENTRAMBI; init non riconosciuto (simulato in un modo che non rompa il container, per esempio variabile di test NON ammessa: usare invece un `PATH` senza `systemctl`/`rc-service`; scegliere e riportare) → uscita ≠ 0.

Entrambe le modalità `explicit` e `rendered`.

- [x] **Step 7: Esecuzione**

Rifare prima la build (`packaging/build-release.sh`, log `$L/t3-build.log`). Poi, ciascuna con log ed exit code:

```bash
K="$HOME/.config/yggdrasil-dev/asterisk-signing.pub"
YGGDRASIL_VERIFY_KEY="$K" packaging/install-test.sh debian-12 > $L/t3-debian12-explicit.log 2>&1; echo EXIT_CODE=$?
YGGDRASIL_INSTALL_TEST_MODE=rendered YGGDRASIL_VERIFY_KEY="$K" packaging/install-test.sh debian-12 > $L/t3-debian12-rendered.log 2>&1; echo EXIT_CODE=$?
YGGDRASIL_VERIFY_KEY="$K" packaging/install-test.sh alpine-3.22 > $L/t3-alpine322-explicit.log 2>&1; echo EXIT_CODE=$?
YGGDRASIL_INSTALL_TEST_MODE=rendered YGGDRASIL_VERIFY_KEY="$K" packaging/install-test.sh alpine-3.22 > $L/t3-alpine322-rendered.log 2>&1; echo EXIT_CODE=$?
docker ps -a --format '{{.Names}} {{.Status}}'; docker network ls --format '{{.Name}}'
```

Expected: tutti `0`; numero di verifiche per esecuzione riportato; nessun container né rete tuoi. Ogni esecuzione ripetuta 3 volte per sistema in modalità `explicit` (la sonda della sezione 20 ha una storia di instabilità: tre verdi su tre, altrimenti riportare il log del fallimento senza ritentare fino al verde). Controlli statici: `bash -n`, shellcheck sugli script bash, `shellcheck --shell=sh` sul file OpenRC se applicabile (altrimenti riportare perché no); `grep -nE '\b(apt|apt-get|dpkg|dnf|yum|rpm|pacman|apk|zypper)\b' packaging/install.sh` senza occorrenze eseguibili (commenti ammessi solo se necessari: meglio nessuna). Mutazione: `install.sh` che non esce sull'URI assente → la prova negativa fallisce; log.

- [x] **Step 8: Commit**

```bash
git add -A packaging
git commit -m "feat: install.sh portabile, nessun pacchetto installato, MongoDB esterno obbligatorio, servizio OpenRC"
```

---

### Task 4: Matrice completa (componente E)

**Files:**
- Modify: `packaging/test/systems.txt`, `packaging/install-test.sh`, `packaging/test/in-container-test.sh`, `packaging/install.sh` (solo le correzioni che la matrice fa emergere), `packaging/yggdrasil.openrc` (idem)
- Create: `packaging/test/Dockerfile.rpm`, `packaging/test/Dockerfile.pacman`, `packaging/install-test-matrix.sh`

**Interfaces:**
- Consumes: tutto il Task 3.
- Produces (usato dal Task 5): `packaging/test/systems.txt` con le quattordici righe della sezione "Matrice"; `packaging/install-test-matrix.sh [--mode explicit|rendered|both]`: esegue `install-test.sh` per ogni riga, in sequenza, un log per sistema e modalità in una directory indicata da `--logs <dir>` (obbligatoria), riepilogo finale `id modalità esito verifiche secondi`, uscita 0 solo se tutte verdi; non si ferma al primo fallimento.

- [x] **Step 1: Immagini**

Per ogni riga della sezione "Matrice": `docker manifest inspect <immagine>` (log `$L/t4-manifest.log`, exit code per immagine). Immagine inesistente → riportarla, NON sostituirla; la riga resta fuori da `systems.txt` con la motivazione nel report. Il `docker pull` delle immagini esistenti è previsto dal piano.

- [x] **Step 2: Dockerfile per famiglia**

`Dockerfile.rpm` (Fedora, AlmaLinux 8/9/10: `dnf`; systemd già presente o da installare; prerequisiti dell'utente e strumenti del test; `update-ca-trust` per la CA locale) e `Dockerfile.pacman` (Arch). Nomi dei pacchetti verificati con il gestore. Dove una versione ha un nome di pacchetto diverso (per esempio AlmaLinux 8), gestirlo nel Dockerfile con una condizione, non con un Dockerfile in più. `Dockerfile.deb` deve reggere Debian 12/13 e Ubuntu 22.04/24.04/26.04.

- [x] **Step 3: Girare la matrice e correggere**

Un sistema alla volta, modalità `explicit`, poi `rendered`. Ogni fallimento si diagnostica dal log (causa, non sintomo) e si corregge nel punto giusto: Dockerfile (prerequisito mancante nell'immagine), `in-container-test.sh` (differenza del sistema che il test non prevedeva), `install.sh` (difetto reale di portabilità). VIETATO: allentare un'asserzione, saltare una sezione su un sistema senza una ragione tecnica scritta nel test e nel report, ritentare fino al verde. Una correzione a `install.sh` va riprovata su `debian-12` e `alpine-3.22`.

Se un sistema NON può far girare il proprio init in un container Docker su questo host (per esempio systemd vecchio su cgroup v2): non forzare; riportare la causa con il log, lasciare la riga in `systems.txt` commentata con il motivo, e dichiararlo. È una limitazione della prova, non del prodotto, e va distinta nel report.

- [x] **Step 4: Esecuzione finale**

```bash
YGGDRASIL_VERIFY_KEY="$HOME/.config/yggdrasil-dev/asterisk-signing.pub" packaging/install-test-matrix.sh --mode both --logs $L/t4-matrix > $L/t4-matrix.log 2>&1; echo EXIT_CODE=$?
docker ps -a --format '{{.Names}} {{.Status}}'; docker network ls --format '{{.Name}}'
```

Expected: `0`, riepilogo con 28 righe verdi (o meno, con le esclusioni motivate). Tabella nel report: sistema, init, verifiche `explicit`, verifiche `rendered`, secondi. Spazio su disco usato dalle immagini (`docker system df`) prima e dopo, riportato. Host intatto: `id yggdrasil` fallisce, `/etc/yggdrasil` e `/var/lib/yggdrasil` assenti. `bash -n` e shellcheck sugli script toccati.

- [x] **Step 5: Commit**

```bash
git add -A packaging
git commit -m "feat: test di installazione su matrice di distribuzioni (systemd e OpenRC)"
```

---

### Task 5: Release senza `runtime-deps`, matrice nel workflow (componente F)

**Files:**
- Modify: `packaging/assemble-release.sh`, `packaging/install-test.sh` (solo la sorgente degli artefatti), `.github/workflows/release.yml`

**Interfaces:**
- Consumes: Task 1–4.
- Produces: file della release: `yggdrasil-<v>-linux-x86_64.tar.gz`, `asterisk-<av>-linux-x86_64.tar.gz`, `yggdrasil-sign-linux-x86_64`, `yggdrasil-sign-linux-x86_64.sha256`, `install.sh`, `SHA256SUMS` (sei file); `YGGDRASIL_ARTIFACTS_DIR=<dir>` per `install-test.sh`: prende i due tarball e lo strumento da quella directory invece che da `packaging/dist/` e `asterisk-build/dist/`.

- [x] **Step 1: `assemble-release.sh`**

Togliere `runtime-deps.txt` (controllo di esistenza, copia, `SHA256SUMS`). Rieseguire le prove del pezzo 3 che esistono ancora come comandi documentati nel README di packaging (assemblaggio valido, chiave pubblica diversa → 1, tag diverso da `VERSION` → 1), log `$L/t5-assemble*.log`.

- [x] **Step 2: `release.yml`**

Struttura nuova, permessi minimi per job, nessun `${{ }}` dentro `run:`, azioni agli SHA già fissati (nessuna azione nuova):
- `gate`, `preflight`: invariati;
- `build` (environment `release`): checkout, controllo del tag, toolchain, chiave, controllo della chiave, chiave pubblica su file, build di Asterisk, build di `yggdrasil`, **rimozione della chiave (`if: always()`) subito dopo l'ultima firma, prima di ogni smoke test**, smoke test di Asterisk, assemblaggio, upload dell'artefatto `release-assets`. Nessun test di installazione in questo job;
- `matrix-setup` (senza environment, `contents: read`): legge `packaging/test/systems.txt` (righe non commentate) e produce in output la lista degli id in JSON, con uno script che non interpola nulla;
- `install-test` (`needs: [build, matrix-setup]`, senza environment, senza secret, `contents: read`, `strategy.fail-fast: false`, `matrix.system: ${{ fromJSON(needs.matrix-setup.outputs.systems) }}`): checkout, download di `release-assets`, chiave pubblica decodificata da `packaging/release-signing.pub.b64`, `YGGDRASIL_ARTIFACTS_DIR` e `YGGDRASIL_INSTALL_TEST_MODE=rendered`, `packaging/install-test.sh "$SYSTEM"` con `SYSTEM` da `env:`;
- `publish`: `needs: [build, install-test]`; soggetti dell'attestazione senza `runtime-deps`.

Commento di testa aggiornato (sei job). Il valore di `matrix.system` viene dal repository (file tracciato), ma passa comunque da `env:`.

- [x] **Step 3: Verifiche**

`actionlint` (immagine `rhysd/actionlint:latest`, già locale) → exit 0, nessun output. Controlli a mano riportati: nessun `${{` dentro `run:`; il job `install-test` non ha `environment` né `secrets`; nessun passo dopo la rimozione usa la chiave privata; `publish` dipende da `install-test`. Simulazione locale di `matrix-setup` (lo stesso comando, output JSON valido: verificato con `python3 -c 'import json,sys; json.load(sys.stdin)'`). Simulazione locale di `install-test` con `YGGDRASIL_ARTIFACTS_DIR` che punta a una directory assemblata, su `debian-12` e `alpine-3.22`, modalità `rendered` → `0`. shellcheck e `bash -n`.

- [x] **Step 4: Commit**

```bash
git add packaging .github/workflows/release.yml
git commit -m "feat: release senza runtime-deps, test di installazione su matrice nel workflow, chiave rimossa dopo l'ultima firma"
```

---

### Task 6: Guida MongoDB, documenti, verifica finale (componenti G e H)

**Files:**
- Create: `docs/mongodb.md`
- Modify: `packaging/README.md`, `asterisk-build/README.md`, `docs/progress/DECISIONS.md`, `docs/progress/STATE.md`, `docs/progress/JOURNAL.md`, `docs/superpowers/specs/2026-10-05-install-systemd-design.md`, `docs/superpowers/specs/2026-10-05-ci-release-design.md`, la spec del pezzo 1 (build di Asterisk: trovarla in `docs/superpowers/specs/`), `docs/superpowers/specs/2026-10-06-portable-install-design.md` (riga di stato e scostamenti)

**Interfaces:**
- Consumes: commit e report dei Task 1–5 in `/home/gigi/Scrivania/Projects/YggdrasilPBX/.superpowers/sdd/2026-10-06-portable-install/`.

- [x] **Step 1: Suite completa**

```bash
cargo test --workspace --no-fail-fast -- --test-threads=1 > $L/t6-suite.log 2>&1; echo EXIT_CODE=$?
cargo clippy --workspace --all-targets -- -D warnings > $L/t6-clippy.log 2>&1; echo EXIT_CODE=$?
cargo fmt --all --check > $L/t6-fmt.log 2>&1; echo EXIT_CODE=$?
```

Expected: tutti `0`; totale = somma dei `N passed`, atteso 354 se nessun `src/` è cambiato; numero esatto nel report. Fallimento → `BLOCKED`, senza toccare i documenti.

- [x] **Step 2: `docs/mongodb.md`**

In italiano, con comandi reali e provati dove possibile (quelli usati dal test di installazione per creare l'utente sono provati: citarli da lì):
- perché MongoDB non è installato dallo script;
- installazione: SOLO rimandi alla documentazione ufficiale, `https://www.mongodb.com/docs/manual/installation/` e, per il container, `https://www.mongodb.com/docs/manual/tutorial/install-mongodb-community-with-docker/`; gli URL vanno verificati con `curl -fsSI` (rete ammessa per questo solo scopo) e, se uno non risponde 200 dopo i redirect, sostituito con la pagina indice verificata;
- versione provata: quella del test di installazione e della suite, con il comando d'origine;
- autenticazione: abilitarla (rimando a `https://www.mongodb.com/docs/manual/tutorial/configure-scram-client-authentication/`, verificato), creare un utente dedicato con `readWriteAnyDatabase`; spiegare perché (un database `yggdrasil_control` più un database `tenant_<slug>` per tenant, creati a runtime: ADR-0003) e la conseguenza (l'utente legge e scrive ogni database dell'istanza: usare un'istanza dedicata a `yggdrasil`);
- URI: forma, `authSource=admin`, percent-encoding dei caratteri speciali della password, come passarlo a `install.sh` con la variabile d'ambiente perché non compaia in `ps`, dove finisce (`/etc/yggdrasil/yggdrasil.env`, `root:yggdrasil 0640`), come cambiarlo dopo l'installazione e riavviare il servizio (comandi per systemd e per OpenRC);
- MongoDB su un'altra macchina: `bindIp`, firewall, TLS con le opzioni dell'URI; rimandi verificati;
- replica set: non richiesto (nessuna transazione né change stream nel codice), si usa indicando i membri nell'URI;
- backup: a carico di chi amministra MongoDB, con rimando verificato;
- non provato: replica set, TLS verso MongoDB, versioni diverse da quella provata, MongoDB Atlas.

- [x] **Step 3: README, ADR, spec**

- `packaging/README.md`: requisiti (Linux x86_64, systemd oppure OpenRC, bash, comandi richiesti con l'elenco reale di `check_requirements`, certificati CA, MongoDB raggiungibile); matrice con la tabella dei risultati reali del Task 4; differenze su OpenRC (nessun hardening); cosa `install.sh` non fa più; test su matrice e come lanciarlo; workflow aggiornato; "non provato" aggiornato: SELinux su Fedora e AlmaLinux (i container non lo applicano; come accorgersene: `getenforce`, `ausearch -m avc`), macchine vere contro container, allocatore di musl, workflow mai eseguiti con quattordici job. Togliere ogni affermazione superata ("solo Debian 12", MongoDB installato dallo script, `runtime-deps.txt`, 192/201 verifiche se cambiate).
- `asterisk-build/README.md`: layout nuovo del tarball, wrapper, `LIBRARIES.txt`, sistemi dello smoke test, conseguenza sugli aggiornamenti di sicurezza delle librerie, nome del processo.
- `docs/progress/DECISIONS.md`: ADR-0001, blocco `- **Correzione 2026-10-06** (packaging, pezzo 4):` supporto = Linux x86_64 con systemd oppure OpenRC; binari autonomi (musl statico; Asterisk con glibc e loader inclusi); MongoDB prerequisito esterno; motivo (decisione dell'utente: alta affidabilità, qualsiasi distribuzione). Il testo precedente resta.
- Spec dei pezzi 1, 2, 3: in fondo, nota datata "Superato dal pezzo 4 (2026-10-06)" con i punti superati e il rimando alla spec nuova. Spec del pezzo 4: riga di stato "approvata dall'utente il 2026-10-06", sezione "Scostamenti decisi in esecuzione" con ciò che i report dichiarano.

- [x] **Step 4: `STATE.md` e `JOURNAL.md`**

`STATE.md`: riga `Aggiornato:`; voce `- **Installazione portabile** (packaging, pezzo 4; branch `feat/portable-install`): …` prima di `## PROSSIMA AZIONE CONCRETA`; in quella sezione: pezzo 4 completato sul branch, merge NON eseguito (solo dopo conferma dell'utente, nessun push); backlog chiuso (MongoDB locale senza autenticazione; `--locked` in `asterisk-build`; supporto solo Debian 12); backlog nuovo (SELinux, prestazioni di musl, aggiornamenti di sicurezza delle librerie incluse, sistemi eventualmente non provabili in container, automatismo di aggiornamento della matrice).
`JOURNAL.md`: voce `## 2026-10-06 — Packaging, pezzo 4: installazione portabile` con spec, piano, decisioni dell'utente, componenti, scoperte dei task, tabella della matrice, numeri reali, non provato.

Nessun percorso della home, nessun materiale di chiave, nessuna parentesi angolare nei comandi.

- [x] **Step 5: Commit**

```bash
git add docs packaging/README.md asterisk-build/README.md
git commit -m "docs: installazione portabile, guida MongoDB, ADR e spec aggiornati (packaging, pezzo 4)"
```
