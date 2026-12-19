# packaging

Build di release, installazione di Yggdrasil PBX come servizio (systemd oppure OpenRC) e
pubblicazione delle release. La build di Asterisk (il tarball che `yggdrasil` scarica al
primo avvio) sta in `asterisk-build/`, vedi `asterisk-build/README.md`. MongoDB è un
prerequisito esterno: `docs/mongodb.md`. Spec:
`docs/superpowers/specs/2026-10-06-portable-install-design.md` (installazione portabile, pezzo
4, che supera le parti corrispondenti delle due seguenti),
`docs/superpowers/specs/2026-10-05-install-systemd-design.md` (installazione) e
`docs/superpowers/specs/2026-10-05-ci-release-design.md` (CI e release).

## Contenuto

| File | Cosa fa |
|---|---|
| `build-release.sh` | Sull'host: compila `yggdrasil` e `muspell` statici (musl) in un container Debian 12 e produce in `packaging/dist/` il tarball firmato, lo strumento di verifica e il suo SHA-256. |
| `container-build-release.sh` | Eseguito dentro il container di build (non si lancia a mano). |
| `versions.env` | Toolchain Rust della build di release (`RUST_TOOLCHAIN`) e versione di cargo-nextest della CI (`NEXTEST_VERSION`). Le immagini Docker sono quelle di `asterisk-build/versions.env`. |
| `yggdrasil.service` | La unit systemd, copiata nel tarball. |
| `yggdrasil.openrc` | Lo script di servizio OpenRC (`/etc/init.d/yggdrasil`), copiato nel tarball. |
| `yggdrasil-openrc-launcher.sh` | Il lanciatore che lo script OpenRC esegue come utente `yggdrasil` (vedi "OpenRC"), copiato nel tarball. |
| `install.sh` | Installa il servizio su Linux x86_64 con systemd oppure OpenRC, da root. Non installa pacchetti. |
| `install-test.sh` | Test di installazione in un container di un sistema della matrice, con il suo init. |
| `install-test-matrix.sh` | Esegue `install-test.sh` su tutta la matrice e stampa un riepilogo. |
| `test/systems.txt` | I sistemi della matrice, una riga ciascuno: letto dal test locale e dal workflow di release. |
| `test/Dockerfile.deb`, `.rpm`, `.apk`, `.pacman`, `test/in-container-test.sh` | Immagini (una per famiglia) e verifiche del test di installazione. |
| `check-release-tag.sh` | Controlla che un tag di release sia ammesso (forma, versione del crate, ramo). |
| `check-release-key.sh` | Controlla che la chiave privata di firma corrisponda alla pubblica committata. |
| `render-install.sh` | Genera l'`install.sh` di una release, con i sette default compilati. |
| `assemble-release.sh` | Raccoglie in una directory i file di una release, li verifica e scrive `SHA256SUMS`. |
| `ui/build-site.sh`, `ui/Dockerfile`, `ui/versions.env` | Costruiscono il sito della UI web (WASM, JS, CSS, font) in `target/site/`, in un container con gli strumenti della UI (vedi "UI web"). |
| `ui/rust-ui-add.sh` | Installa e verifica i componenti rust-ui dal registro Leptos, con il lock `crates/yggdrasil-ui/rust-ui.lock` (vedi "UI web"). |
| `release-signing.pub.b64` | Chiave pubblica di firma della release (una riga, base64). Non esiste ancora: la crea chi gestisce il progetto, vedi "Rilascio". |

## Build di release

Prerequisiti:

- Docker e accesso alla rete (immagine Debian, pacchetti apt, rustup, crates);
- la chiave privata di firma, fuori dal repository, mai committata né incollata in log o chat.

La build non legge più gli artefatti di `asterisk-build/` (fino al pezzo 3 copiava nel tarball
il `runtime-deps.txt` di Asterisk, che non esiste più). Nel container si installa in più
soltanto `musl-tools` e il target Rust `x86_64-unknown-linux-musl`.

Comando:

```bash
YGGDRASIL_SIGNING_KEY=/percorso/chiave.priv packaging/build-release.sh
```

Artefatti in `packaging/dist/` (git-ignored):

- `yggdrasil-VERSIONE-linux-x86_64.tar.gz`: tarball firmato (firma ed25519 in coda al flusso
  gzip). Contiene dieci file: `VERSION`, `licenses/PSF-LICENSE` (licenza PSF della libreria Python incorporata in `muspell`), `licenses/LGPL-3.0`, `licenses/GPL-3.0` e `licenses/THIRD-PARTY.md` (malachite, LGPL-3.0, collegata in `muspell`: testi, versioni, ricollegamento; tutti 0644), `muspell` (l'esecutore isolato degli script, ADR-0008,
  0755), `yggdrasil` (binario), `yggdrasil.service`, `yggdrasil.openrc` e
  `yggdrasil-openrc-launcher.sh`, con proprietario 0/0, ordine dei file e
  mtime fissi (`SOURCE_DATE_EPOCH`, altrimenti la data dell'ultimo commit) e gzip senza nome e
  data. Pesa circa 100,5 MB (100462705 byte il 2026-12-19; 22,2 MB nella build del 2026-10-24, con le pagine di
  gestione; 13,8 MB il 2026-10-16 con la sola UI di Fase 0), il binario circa 72,5 MB
  (72537744 byte; 38,9 MB il 2026-10-16, 27,7 MB prima della UI, che incorpora sito e font);
  `muspell` pesa circa 33,7 MB (33734776 byte il 2026-12-19, con RustPython; budget 36 MiB) e
  porta il tarball a circa 100,5 MB (100462705 byte);
- `yggdrasil-sign-linux-x86_64` e `yggdrasil-sign-linux-x86_64.sha256`: lo strumento che
  `install.sh` usa per verificare la firma, con il suo SHA-256;
- `tools/`: `yggdrasil-sign`, `yggdrasil-asterisk-config` e `yggdrasil-ari-ping`, statici, che
  `asterisk-build/smoke-test.sh` esegue (non fanno parte della release). Per questo lo smoke
  test di Asterisk richiede che `build-release.sh` sia già stato eseguito;
- `cache/` (circa 2,5 GB): rustup, cargo e target della build, per le build successive.

Tutti i binari (`yggdrasil`, `muspell`, `yggdrasil-sign` e i tre di `tools/`) sono collegati in modo
statico con musl (`x86_64-unknown-linux-musl`): nessun interprete dinamico e nessuna libreria
richiesta, quindi nessuna dipendenza dalla libc del sistema. La build lo verifica con
`readelf` (nessun `INTERP`, nessun `NEEDED`) su ogni binario prima di copiarlo, e fallisce
altrimenti. I certificati CA restano quelli del sistema, letti a runtime.

Variabile facoltativa `YGGDRASIL_RELEASE_VERSION`: se impostata, al posto della versione di
`Cargo.toml` dà il nome al tarball e il contenuto al file `VERSION` (così un tag canary
produce `yggdrasil-0.1.0-canary.1-linux-x86_64.tar.gz`). Ammessi lettere, cifre, `.`, `+` e
`-`, e non può iniziare con `.`; un valore diverso fa uscire lo script con 1 prima di
qualunque `docker run`. Il controllo è indipendente dalla lingua (`LC_ALL=C`).

Durata misurata prima del passaggio a musl: 107 s la prima volta (rustup e compilazione
dell'intero workspace in release), 31 s con la cache calda. Dopo il passaggio non è stata
rimisurata a freddo: una build con la cache calda per il target glibc ma con il target musl
nuovo ha richiesto 1 min 35 s. La versione `VERSIONE` è quella di `crates/yggdrasil-server/Cargo.toml`
(sezione `[package]`). Il tarball si può verificare a mano con
`yggdrasil-sign verify chiave.pub tarball`.

## UI web

La UI web (Leptos, SSR con idratazione) è servita dal binario `yggdrasil` stesso: il sito
costruito (`target/site/pkg/yggdrasil.{wasm,js,css}`, i font Inter in `target/site/fonts/` e gli script di
sonner `lazy_load_sonner.js` e `sonner.js` in `target/site/app_components/`, il logo
`yggdrasil.svg` in `target/site/brand/`) è incorporato a
compilazione (`rust-embed`) e servito su `/pkg/`, `/fonts/`, `/app_components/` e `/brand/`. Nessun file
della UI viene installato a parte e nessuna risorsa viene da CDN. Pagine: `/{tenant}/login`,
`/{tenant}/` (dashboard con lo stato e i conteggi), `/platform/login`, `/platform/` e il wizard
`/setup`; le pagine di gestione del tenant `/{tenant}/admin/{extensions,queues,trunks,
outbound-routes,inbound-routes}` (elenco, `/new` e dettaglio `/{id}`) e
`/{tenant}/admin/calls` (chiamate attive), `/{tenant}/admin/cdr` (registro chiamate) e
`/{tenant}/admin/settings` (impostazioni del tenant), ognuna con il permesso del suo modulo
(elenco `Elenco`, dettaglio `Lettura`, modifiche `Scrittura`: senza il permesso 403 "Accesso
negato");
per la piattaforma `/platform/admin/trunks` (approvazione dei trunk per IP) e
`/platform/admin/calls`. Le pagine di gestione sono renderizzate per intero dal server; le
modifiche (dialoghi, salvataggi) richiedono JavaScript.

Il sito si costruisce **solo in container**, con `packaging/ui/build-site.sh` (immagine
`yggdrasil-ui-build:<toolchain>-leptos-<versione>` da `packaging/ui/Dockerfile`, versioni
fissate in `packaging/ui/versions.env`): `cargo-leptos`, `wasm-bindgen`, `wasm-opt`, Tailwind e
il target `wasm32-unknown-unknown` non si installano mai sull'host. La cache del container sta
in `packaging/ui/cache/` (git-ignored).

Ordine obbligatorio sull'host:

```bash
packaging/ui/build-site.sh       # prima di ogni cargo build/test/clippy
cargo test --workspace -- --test-threads=1
```

`crates/yggdrasil-server/build.rs` ferma la compilazione se il sito manca, ma vede solo la sua
**assenza**, non se è vecchio: dopo ogni modifica di `crates/yggdrasil-ui/` (componenti, stile,
font) `build-site.sh` va rilanciato, altrimenti binario e test girano sugli asset della build
precedente. `build-release.sh` e la CI lo ricostruiscono sempre.

Componenti rust-ui: i sorgenti in `crates/yggdrasil-ui/src/components/` (e `src/utils/query.rs`,
richiesto da `use_pagination`) si installano e si verificano con `packaging/ui/rust-ui-add.sh`,
non con `ui-cli`: la 0.3.16 (anche il `main` su GitHub) scarica da
`https://www.rust-ui.com/registry`, che per i componenti Leptos risponde 404; il registro Leptos
è su `https://leptos.rust-ui.com/registry` (`tree.md`, `styles/default/<nome>.md`). Lo script
(`rust-ui-add.sh <nome>...`) segue le dipendenze del `tree.md`, estrae il primo blocco ` ```rust `
come `ui-cli`, aggiorna i `mod.rs` e il lock `crates/yggdrasil-ui/rust-ui.lock` (TSV: percorso,
URL, sha256 del file, sha256 del registro, nota). Un componente si modifica solo se
indispensabile, con un commento `// yggdrasil:` che dice perché; la modifica si dichiara con
`rust-ui-add.sh --declare <nome> "<nota>"` (lo sha256 del registro resta accanto a quello del
file) e lo script non la sovrascrive senza `--force`. `rust-ui-add.sh --check` riscarica il
registro e confronta registro, lock e file (esce con 1 se qualcosa diverge senza essere
dichiarato); con `--offline` confronta solo lock e file, come fa `tests/rust_ui_lock.rs`. Le
dipendenze cargo che il registro dichiara (per esempio `time` per `date_picker`) si aggiungono a
mano a `Cargo.toml`. Eccezione: il registro Leptos serve per `pagination` un file di costanti e
non il componente, che lo script prende dal commit di `rust-ui/ui` su GitHub con ancora il sito
Leptos (percorsi `crate::` riscritti); è dichiarato nel lock. Lo script si controlla con
shellcheck in Docker: `docker run --rm -v "$PWD:/mnt" koalaman/shellcheck -x
/mnt/packaging/ui/rust-ui-add.sh`.

Dimensioni (build del 2026-11-01, UI rifatta con i componenti rust-ui): WASM 4343615 byte
(1525187 con `gzip -9`), JS 28693, CSS 105095 (17372 con `gzip -9`; minificato da
lightningcss: il colore primario del tema `oklch(0.508 0.118 165.612)` compare come
`oklch(50.8% .118 165.612)`), binario di release 99961480 byte. Prima del rifacimento
(`develop` al 2026-10-30) erano WASM 3482226, CSS 58322, binario 85519896. Con la sola UI
di Fase 0 (2026-10-16) erano WASM 936502, JS 25344, CSS 37872, font 740216, e il binario di
release cresceva di circa 11 MB rispetto a prima della UI; con le pagine di gestione il binario
è passato da 38,9 a 72,5 MB (vedi "Build di release"). La riduzione (profilo, `wasm-opt`,
suddivisione del WASM) è rinviata alla Fase 11.

Tempi: in locale `build-release.sh` intero, con le immagini e le cache già presenti, ha
richiesto 76 s la prima volta (sito circa 10 s, binario musl 25 s, il resto firma e tarball)
e 57 s la seconda. La prima build
dell'immagine degli strumenti della UI richiede circa 6,5 min (`cargo install` di cargo-leptos,
ui-cli, wasm-bindgen-cli e wasm-opt). In CI, dove l'immagine non è in cache, il gate (`ci.yml`)
ha `timeout-minutes: 90` e il job `build` di `release.yml` 120: sono stime, la CI non è ancora
stata eseguita su GitHub.

**Registro chiamate** (`/{tenant}/admin/cdr`, voce "Registro chiamate"; permesso `Cdr:
Lettura`). Ogni chiamata conclusa di un tenant diventa un record nel suo database (collezione
`cdr`), scritto a fine chiamata fuori dal percorso della chiamata a partire dagli eventi ARI
(gruppo per `linkedid`, chiesto in `ari.conf` con `channelvars = CHANNEL(linkedid)`) e da
marcatori `UserEvent(YggStep,…)` del dialplan (rotta in entrata, rotta in uscita, coda). Lista
di 50 righe per pagina, più recenti in alto (inizio, da, a, Paese, durata di conversazione,
esito), ricerca per numero, date (fuso orario del server), direzione ed esito; la riga si
espande nel percorso della chiamata, come linea del tempo o tabella (preferenza dell'utente,
condivisa con la TUI). Un trasferimento è un passaggio dello stesso record. I numeri esterni
sono censurati (`+39 333 ••• •567`) per chi non ha `PersonalData: Lettura`, e solo con quel
permesso si cerca per numero esterno; nessun ruolo del seed lo ha insieme a `Cdr`, va assegnato
apposta. Se il servizio perde gli eventi (riavvio, ARI scollegato) il record lo dice ("percorso
incompleto", esito "Interrotta"). Impostazioni del tenant (`/{tenant}/admin/settings`, modifica
con `Cdr: Scrittura`): conservazione in mesi (1–60, predefinita 3, indice TTL sulla fine della
chiamata), censura del nome dei chiamanti esterni (predefinita accesa; anche spenta, un nome
che contiene il numero, con 7 o più cifre o le cifre del numero nazionale, resta censurato per
chi non ha `PersonalData: Lettura`), Paese predefinito dei numeri senza prefisso (predefinito
Italia). Nelle chiamate in uscita il chiamato è il numero mandato al trunk, dopo `strip` e
`prepend` della rotta.

**Dietro un proxy inverso l'header `Host` va conservato** (in nginx
`proxy_set_header Host $host;`, in Caddy è il comportamento predefinito). Ogni POST alle server
function (`/api/*`, `/setup/api/*`) e ai login passa da un controllo d'origine contro il login
CSRF: si rifiuta con 403 una richiesta con `Sec-Fetch-Site` diverso da `same-origin`/`none`
oppure con un `Origin` il cui host e porta non coincidono con `Host`. Un proxy che riscrive
`Host` (per esempio in `127.0.0.1:8080`) fa rifiutare tutti i login dal browser. Un client non
browser che non invia né `Origin` né `Sec-Fetch-Site` è ammesso. Lo schema (http/https) non è
confrontato.

## Installazione

### Requisiti

`install.sh` non installa nulla: né pacchetti del sistema, né MongoDB. Controlla tutto ciò che
gli serve all'inizio, prima di qualunque modifica, e se manca qualcosa elenca TUTTE le
mancanze in un solo messaggio (`errore: requisiti mancanti, nessuna modifica è stata fatta
al sistema:`, una riga per mancanza) ed esce con 1. Serve:

- root, kernel Linux (`uname -s`), architettura x86_64 (`uname -m`);
- bash (lo script è bash; su Alpine non c'è di serie);
- un init fra systemd (`/run/systemd/system` e `systemctl`) e OpenRC (`rc-service`,
  `rc-update` e `/run/openrc` oppure `/sbin/openrc`); altrimenti
  `init non supportato: servono systemd oppure OpenRC`;
- i comandi che root esegue, cercati nel `PATH` di chi lancia lo script: `base64 cat chmod
  chown cp curl env getent gzip head id install mkdir mktemp mv realpath rm sha256sum stat tar
  tr uname`;
- i comandi che l'utente di servizio esegue, cercati nel `PATH` fisso
  `/usr/sbin:/usr/bin:/sbin:/bin`: `setsid runuser sh install rm cat chmod mv ln`. `setsid` deve
  accettare `-w` (quello di util-linux; quello di BusyBox no: provato con una prova funzionale);
  `runuser` è di util-linux (su Alpine: pacchetti `runuser` e `util-linux`);
- solo se l'utente `yggdrasil` non esiste: `groupadd` e `useradd`, oppure `addgroup`, `adduser`
  e `delgroup` di BusyBox; una shell senza login fra `/usr/sbin/nologin`, `/sbin/nologin`,
  `/usr/bin/nologin`, `/bin/false`, `/usr/bin/false`. Un gruppo `yggdrasil` esistente senza
  l'utente è un errore;
- un archivio di certificati CA non vuoto fra `/etc/ssl/certs/ca-certificates.crt`,
  `/etc/pki/tls/certs/ca-bundle.crt`, `/etc/ssl/cert.pem`, `/etc/ssl/ca-bundle.pem` (serve a
  `curl` e, a runtime, a `yggdrasil` che scarica Asterisk in HTTPS);
- i fusi orari del sistema (`/usr/share/zoneinfo/Europe/Rome`, pacchetto `tzdata`): Asterisk
  valuta gli orari delle rotte con i file di `/usr/share/zoneinfo` e, se il fuso del tenant
  manca, usa UTC senza dirlo;
- un MongoDB raggiungibile dalla macchina, con autenticazione e un utente dedicato, indicato
  con un URI: `docs/mongodb.md`. Lo script non contatta MongoDB.

Se un comando manca dal `PATH` ma esiste in `/usr/local/sbin`, `/usr/sbin` o `/sbin`, il
messaggio aggiunge una nota (succede con `su` senza `-`): si riesegue da una shell di login di
root.

Lo stesso `install.sh` e la stessa coppia di tarball valgono per tutti i sistemi: `yggdrasil`
è statico, il tarball di Asterisk porta con sé glibc, il loader e tutte le librerie
(`asterisk-build/README.md`). Sistemi provati: "Matrice di prova", sotto.

### Come si ottiene ed esegue

Come si ottiene `install.sh`: dalla release (vedi "Rilascio"), dove è generato con i default
compilati, oppure dal repository (`packaging/install.sh`), dove i default sono vuoti e ogni
parametro va passato. In ogni caso: scaricare lo script, leggerlo, poi eseguirlo. Non usare
`curl ... | bash`: lo script gira da root e una pipe esegue ciò che arriva senza che nessuno
l'abbia visto, anche se il download si interrompe a metà.

L'URI di MongoDB è obbligatorio e si passa con la variabile d'ambiente `MONGODB_URI`, che non
compare in `ps`. Da una shell di root (`IFS= read -rs` legge l'URI senza mostrarlo e senza
togliere spazi iniziali e finali; provato con bash e con la `sh` di BusyBox). Se la password
contiene caratteri speciali, l'URI si costruisce senza stamparlo come in `docs/mongodb.md`,
"Passarlo a `install.sh`":

```bash
IFS= read -rs MONGODB_URI
export MONGODB_URI
./install.sh \
    --tarball https://esempio.org/release/yggdrasil-0.1.0-linux-x86_64.tar.gz \
    --verify-tool https://esempio.org/release/yggdrasil-sign-linux-x86_64 \
    --verify-tool-sha256 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef \
    --public-key CHIAVE_PUBBLICA_DI_FIRMA_DELLA_RELEASE_IN_BASE64 \
    --asterisk-url https://esempio.org/release/asterisk-22.11.0-linux-x86_64.tar.gz \
    --asterisk-version 22.11.0 \
    --asterisk-public-key CHIAVE_PUBBLICA_DI_FIRMA_DI_ASTERISK_IN_BASE64
unset MONGODB_URI
```

Forma dell'URI, utente e permessi: `docs/mongodb.md`.

Parametri (`--help` li elenca): `--tarball`, `--verify-tool` (percorso locale o URL),
`--verify-tool-sha256` (64 cifre esadecimali), `--public-key`, `--asterisk-url`,
`--asterisk-version`, `--asterisk-public-key` (base64), `--mongodb-uri`. Un parametro con
default vuoto nello script è obbligatorio: nello script del repository lo sono tutti; nello
script di una release i sette default sono compilati e si possono sempre sovrascrivere da riga
di comando. L'URI di MongoDB si passa con la variabile d'ambiente `MONGODB_URI` oppure con
`--mongodb-uri`; se ci sono entrambi vince l'argomento. Senza URI, o con un valore vuoto, lo
script esce con 2 prima di qualunque modifica e rimanda a `docs/mongodb.md`. Un argomento è
visibile in `ps`: per un URI con credenziali usare la variabile. Uscita: 0 successo, 1 errore,
2 uso errato.

Passi, nell'ordine:

1. parametri e URI di MongoDB (uscita 2 se mancano);
2. requisiti (vedi sopra) e controllo delle directory su cui root agisce (vedi "Symlink
   rifiutati"): nessuna modifica;
3. download dello strumento di verifica e controllo del suo SHA-256;
4. download del tarball e verifica della firma con la chiave pubblica indicata: se fallisce lo
   script esce con 1 e il sistema non è stato modificato; la directory temporanea viene
   rimossa;
5. estrazione in una directory temporanea (`--no-same-owner`: il proprietario scritto nel
   tarball non conta) e controllo che i sei file siano regolari;
6. utente di sistema `yggdrasil` (shell senza login), con `useradd` oppure con `adduser` di
   BusyBox, stessi attributi;
7. directory; `muspell` e poi il binario in `versions/VERSIONE/` e symlink `current`, creati
   come utente `yggdrasil` (vedi "Regola dei proprietari"): `muspell` è al suo posto prima che
   `current` passi alla versione; controllo, da root e in sola lettura, che
   `/var/lib/yggdrasil/current/yggdrasil` sia un file regolare eseguibile dentro `versions/` e
   che `muspell` accanto a lui sia un file regolare eseguibile;
8. `yggdrasil.env` (chiave di sessione casuale e URI di MongoDB) e `config.toml`, solo se non
   esistono già;
9. servizio: con systemd la unit in `/etc/systemd/system`, `daemon-reload` e `enable`; con
   OpenRC il lanciatore in `/etc/yggdrasil`, lo script in `/etc/init.d/yggdrasil` e
   `rc-update add yggdrasil default`. In nessun caso avvia o riavvia il servizio;
10. messaggio finale, con i comandi dell'init presente: i passi del primo avvio, oppure, su
    un sistema già configurato, la richiesta di riavvio (vedi "Aggiornamento"). Su OpenRC
    dice anche quale isolamento manca.

Cosa `install.sh` non fa più (fino al pezzo 3 lo faceva): controllare che il sistema sia
Debian 12; installare `curl` e `ca-certificates` con apt; installare i pacchetti di
`runtime-deps.txt` (file che non esiste più); installare MongoDB 8.0 dal repository di
MongoDB, senza autenticazione, quando non riceveva un URI. Nessuna chiamata a gestori di
pacchetti (`apt`, `apt-get`, `dpkg`, `dnf`, `yum`, `rpm`, `pacman`, `apk`, `zypper`) è nello
script (ricerca testuale), e il test confronta l'elenco dei pacchetti installati prima e dopo.

File e directory creati:

| Percorso | Proprietario | Modo |
|---|---|---|
| `/var/lib/yggdrasil` | yggdrasil:yggdrasil | 0750 |
| `/var/lib/yggdrasil/versions`, `versions/VERSIONE` | yggdrasil:yggdrasil | 0755 |
| `/var/lib/yggdrasil/versions/VERSIONE/yggdrasil` | yggdrasil:yggdrasil | 0755 |
| `/var/lib/yggdrasil/versions/VERSIONE/muspell` | yggdrasil:yggdrasil | 0755 |
| `/var/lib/yggdrasil/current` | symlink a `versions/VERSIONE`, di yggdrasil | |
| `/var/lib/yggdrasil/asterisk` | yggdrasil:yggdrasil | 0750 |
| `/etc/yggdrasil` | root:yggdrasil | 0750 |
| `/etc/yggdrasil/asterisk` | yggdrasil:yggdrasil | 0700 |
| `/var/log/yggdrasil` | yggdrasil:yggdrasil | 0750 |
| `/etc/yggdrasil/yggdrasil.env` | root:yggdrasil | 0640 |
| `/etc/yggdrasil/config.toml` | root:yggdrasil | 0640 |
| `/etc/systemd/system/yggdrasil.service` (solo systemd) | root:root | 0644 |
| `/etc/init.d/yggdrasil` (solo OpenRC) | root:root | 0755 |
| `/etc/yggdrasil/yggdrasil-openrc-launcher.sh` (solo OpenRC) | root:root | 0755 |
| `/var/log/yggdrasil/openrc.out.log`, `openrc.err.log` (solo OpenRC, creati da `supervise-daemon` all'avvio come utente `yggdrasil`) | yggdrasil:yggdrasil | modo non verificato dal test |

Regola dei proprietari: tutto ciò che sta sotto `/var/lib/yggdrasil` è dell'utente di
servizio, che lo può scrivere. È una decisione dell'utente (2026-10-05) per il self-update di
ADR-0004: il servizio prepara la versione nuova in `versions/` e ripunta `current` con un
rename, che avviene in `/var/lib/yggdrasil`; serve quindi la scrittura sulla directory
intera. Conseguenza accettata: un servizio compromesso (o l'Asterisk che avvia) può
sostituire il proprio binario e ripuntare `current`. Quel binario gira comunque come utente
`yggdrasil`, mai come root, e non può scrivere in `/etc/yggdrasil` (`config.toml`,
`yggdrasil.env`, il lanciatore di OpenRC), nella unit, nello script di init o nel resto del
sistema.

Root non scrive sotto `/var/lib/yggdrasil`. Una directory scrivibile dall'utente di servizio
è ostile per root: un controllo "non è un symlink" seguito da una scrittura è una race.
Perciò `install.sh`, che gira da root:

- sulla directory `/var/lib/yggdrasil` fa solo la creazione (se manca) oppure `chown` e
  `chmod` del suo inode (mai `chown -R`). È sicuro perché la voce sta in `/var/lib`, che è
  di root: lo script controlla che `/var/lib`, `/etc` e `/var/log` siano di root e non
  scrivibili dall'utente `yggdrasil` (bit di scrittura e gruppi; le ACL non sono
  considerate), altrimenti esce con 1;
- sotto `/var/lib/yggdrasil` non crea, non scrive, non cambia proprietario o modo e non
  rinomina nulla. `versions/`, `versions/VERSIONE/`, il binario, `current.new`, `current` e
  `asterisk/` sono creati come utente `yggdrasil` (`runuser -u yggdrasil`, con ambiente
  vuoto e directory corrente `/`). Un processo dell'utente `yggdrasil` può essere
  agganciato da un servizio compromesso con lo stesso utente (ptrace, `pidfd_getfd`),
  quindi non riceve nulla di root che possa usare: `setsid` gli toglie il terminale di
  controllo di root (non i descrittori aperti); i descrittori da 3 in su ereditati vengono
  chiusi; lo stdin è il binario verificato, aperto da root in sola lettura; stdout e stderr
  vanno su un file nella directory temporanea di root (0700), che root apre e passa già
  aperto, mai sul terminale, sul file o sulla pipe dove scrive root. A comando finito root
  ristampa quel file lasciando passare solo ASCII stampabile, tabulazioni e a-capo, fino a
  64 KiB (nessuna sequenza di escape verso il terminale di root). Se l'utente
  di servizio ha piazzato un symlink, l'operazione fallisce o agisce con i suoi soli
  privilegi: lo script esce con 1 e nomina la voce da controllare;
- alla fine controlla, in sola lettura, che `/var/lib/yggdrasil/current/yggdrasil` (il
  percorso che il servizio esegue) sia un file regolare eseguibile che risolve dentro
  `/var/lib/yggdrasil/versions/`.

Root scrive ancora in `/etc/yggdrasil` (`root:yggdrasil` 0750: il servizio legge, non
scrive) e crea o corregge le directory `/etc/yggdrasil/asterisk` e `/var/log/yggdrasil`, che
sono dell'utente di servizio: di queste tocca solo l'inode (`install -d`), mai il contenuto,
e i genitori (`/etc/yggdrasil`, `/var/log`) sono di root, quindi il servizio non può
sostituirle con altro.

Symlink rifiutati: prima di qualunque modifica, e di nuovo prima di creare le directory,
`install.sh` esce con 1 se `/var/lib/yggdrasil`, `/etc/yggdrasil`, `/etc/yggdrasil/asterisk`
o `/var/log/yggdrasil` esistono come symlink (o come qualcosa che non è una directory). Il
messaggio nomina il percorso: va controllato e rimosso a mano. Le voci dentro
`/var/lib/yggdrasil` non hanno un controllo preventivo, che non proteggerebbe nulla: lì
agisce l'utente di servizio, e se l'operazione fallisce lo script dice quale voce non è come
attesa.

Idempotenza: rieseguire lo script è sicuro. `yggdrasil.env` e `config.toml` esistenti non
vengono toccati (la chiave di sessione resta la stessa); il symlink `current` viene sostituito
in modo atomico con `mv -T` e il binario con un rename (quello in esecuzione non viene
aperto in scrittura); utente e directory esistenti sono riusati. Proprietario e modo della
directory `/var/lib/yggdrasil` vengono corretti se diversi. Il test di installazione lo
verifica con una seconda esecuzione (hash dei due file invariati, permessi corretti, servizio
di nuovo sano). Limite: se dentro `/var/lib/yggdrasil` ci sono voci non dell'utente
`yggdrasil` (per esempio `versions/` di root), lo script non le corregge, perché root lì non
agisce: esce con 1 e le nomina; vanno corrette a mano.

## Aggiornamento

Si riesegue `install.sh` con il tarball nuovo. Se `/etc/yggdrasil/config.toml` esisteva già
all'inizio, lo script aggiorna binario, symlink `current` e file del servizio (unit, oppure
script OpenRC e lanciatore), e alla fine dice che serve:

```bash
systemctl restart yggdrasil      # systemd
rc-service yggdrasil restart     # OpenRC
```

Il riavvio non è automatico: possono esserci chiamate in corso, e il riavvio le interrompe.
Finché non si riavvia, gira il binario vecchio. In questo caso i parametri `--asterisk-*`
sono ignorati (lo script lo dice): `config.toml` esiste già e dopo il setup vale
`platform_config`. Se il wizard non è ancora stato completato, la sezione `[asterisk]` di
`/etc/yggdrasil/config.toml` va corretta a mano. Anche l'URI di MongoDB non viene
applicato se `/etc/yggdrasil/yggdrasil.env` esiste già (lo script lo dice); se manca, viene
creato con l'URI indicato e una chiave di sessione nuova. Il passaggio da una versione a un'altra non è stato provato: il test
riesegue lo script con la stessa versione (vedi "Limiti noti").

Dalla Fase 2, pezzo 2 `install.sh` pretende i fusi orari del sistema (pacchetto `tzdata`, vedi
"Requisiti"): un aggiornamento su un sistema senza tzdata si ferma prima di toccare qualunque
cosa e dice che cosa installare.

Nuova release di Asterisk dopo il setup: oggi si ottiene solo modificando a mano
`download_url`, `version` e `public_keys` nel documento `_id: "asterisk"` della collezione
`platform_config` (database `yggdrasil_control`) e riavviando il servizio. Non c'è un comando
dedicato: è a backlog.

Installazioni fatte con lo script del pezzo 3: il tarball di Asterisk autonomo di questo pezzo
(con le librerie incluse) ha la stessa versione, `22.11.0`, di quello del pezzo 3, che usava
le librerie del sistema. Il supervisor non riscarica Asterisk se la directory della versione
esiste già: `ensure_installed` (`crates/yggdrasil-asterisk-supervisor/src/install.rs`) e
`install_from_url` (`crates/yggdrasil-updater/src/install.rs`) controllano solo che
`<data_dir>/versions/asterisk/22.11.0` sia una directory, non che cosa contiene. Con il
`data_dir` predefinito è `/var/lib/yggdrasil/asterisk/versions/asterisk/22.11.0`: se c'è, dopo
l'aggiornamento gira ancora l'Asterisk del pezzo 3, con le dipendenze del sistema. Rimedio a
mano: fermare il servizio, spostare quella directory fuori da `versions/asterisk` (o
rimuoverla) e riavviare il servizio; al primo avvio il supervisor scarica da `download_url`
il tarball nuovo, ne verifica la firma e ripunta `current`. Letto nel codice, non provato. A
backlog: un suffisso di revisione nella versione del tarball quando il contenuto cambia.

## Primo avvio

Con systemd:

```bash
systemctl start yggdrasil
# completare il wizard (tre passi) su http://127.0.0.1:8080/setup
systemctl restart yggdrasil
```

Con OpenRC i comandi sono `rc-service yggdrasil start` e `rc-service yggdrasil restart`.

Il wizard ascolta solo su `127.0.0.1:8080`. Da un server senza desktop si raggiunge con un
tunnel SSH, dal proprio computer:

```bash
ssh -L 8080:127.0.0.1:8080 utente@server
```

e poi si apre `http://127.0.0.1:8080/setup` nel proprio browser. Non cambiare `bind_addr` in
`/etc/yggdrasil/config.toml` prima di aver completato il wizard: il wizard è senza
autenticazione, e chiunque raggiunga la porta potrebbe creare l'amministratore.

Durante il setup si accede solo con un indirizzo IP (`127.0.0.1`, `[::1]`, `192.168.1.10`…)
o con `localhost`, con o senza porta: una richiesta il cui header `Host` è un altro nome DNS
(per esempio `pbx.azienda.it`, anche attraverso un reverse proxy che conserva `Host`) riceve
403 "Accesso negato". È la difesa dal DNS rebinding: una pagina di un altro sito che fa
risolvere il proprio nome verso il server non può usare il wizard dal browser di chi la apre.
Il nome DNS si usa dopo il setup.

Dopo il terzo passo del wizard il servizio esce con codice 0. Con systemd
(`Restart=on-failure`) non viene riavviato, perciò il riavvio è manuale; con OpenRC
`supervise-daemon` lo riavvia da solo, e il terzo comando serve solo se non è ripartito. Al secondo avvio `yggdrasil` scarica Asterisk
dall'URL configurato, ne verifica la firma, lo avvia e controlla ARI.

Log: il log di `yggdrasil` è in `/var/log/yggdrasil/yggdrasil.log` (percorso della sezione
`[logging]`); gli errori di avvio (per esempio MongoDB non raggiungibile) finiscono lì e non in
`journalctl -u yggdrasil` (OpenRC: `/var/log/yggdrasil/openrc.out.log` e `openrc.err.log`),
dove si vede solo l'uscita con codice 1. I messaggi di Asterisk vanno in
`/var/log/yggdrasil/asterisk.log` (stessa directory di `[logging] path`; `logger.conf` generato
con il percorso assoluto), tenuto entro due file da 10 MiB: oltre il limite il servizio lo copia
in `asterisk.log.1` e lo svuota sul posto (le righe scritte fra la copia e lo svuotamento si
perdono).

Il file di log non ha rotazione: `yggdrasil.log` cresce senza limite. Il servizio riapre il
file su SIGHUP, ma nessuna configurazione di logrotate è installata (vedi "Limiti noti"). Lo
stesso vale, su OpenRC, per `openrc.out.log` e `openrc.err.log`.

TLS: `install.sh` configura `direct_http` su `127.0.0.1:8080`. Certificati, `bind_addr` e
porta si cambiano a mano nella sezione `[server]` di `/etc/yggdrasil/config.toml` (non
scrivibile dal servizio), a wizard completato, poi si riavvia il servizio. Non esiste un reverse proxy
preconfigurato.

### Dietro un reverse proxy (`behind_proxy`)

Con `mode = "behind_proxy"` il servizio parla HTTP con un proxy che termina il TLS. L'IP del
client, usato dal firewall applicativo, dal rilevamento dei login falliti, dall'audit di
piattaforma e dal controllo anti-chiusura, si ricava così:

```toml
[server]
mode = "behind_proxy"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"
# Proxy di cui ci si fida (CIDR). Se manca: ["127.0.0.1/32", "::1/128"].
trusted_proxies = ["127.0.0.1/32", "::1/128"]
```

- `trusted_proxies` è ammessa solo in `behind_proxy`: negli altri modi il servizio non parte.
  Ogni voce è una rete in notazione CIDR, per esempio `10.0.0.0/8`, `192.0.2.7/32` o
  `::1/128`; una voce che non si legge come rete è un errore di configurazione.
- `X-Forwarded-For` si legge solo se il peer TCP è fra i `trusted_proxies`. Da un peer non
  fidato l'header si ignora e il client è il peer: chi si collega direttamente non può
  spostare un blocco scrivendo un IP qualunque (provato dalla sezione 16m del test di
  installazione).
- L'header si percorre da destra a sinistra, saltando i proxy fidati: il primo IP non fidato è
  il client. Con più proxy in catena, tutti devono essere in `trusted_proxies`.
- Il proxy deve scrivere **IP nudi**, senza porta né parentesi quadre: `203.0.113.7` e
  `2001:db8::7`, non `203.0.113.7:51234` né `[2001:db8::7]:443`. Una voce che non si legge come
  IP, se arriva da un proxy fidato, rende sconosciuto il client e la richiesta riceve **403**
  (si chiude per default: un proxy che manda valori rotti non deve aprire l'accesso). nginx con
  `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;` scrive IP nudi.
- Il proxy fidato **deve** sovrascrivere `X-Forwarded-For` o accodarvi l'IP del client (nginx:
  la riga qui sopra; HAProxy: `option forwardfor`). Un proxy che non scrive l'header fa vedere
  ogni client come il proxy stesso (con il proxy sul loopback, sempre fidato: niente blocchi
  dei login e «solo fidate» aggirato); uno che passa l'header del client così com'è lascia al
  client la scelta del proprio IP. Il servizio non lo può riconoscere da solo.
- Un proxy su un'altra macchina va aggiunto a `trusted_proxies`; con `bind_addr` non locale e
  `trusted_proxies` predefinito, `yggdrasil check-security` dà un avviso e il servizio lo scrive
  nel suo log a ogni avvio (`WARN controllo di sicurezza 1`).
- **Aggiornando da una versione senza `trusted_proxies`:** prima `behind_proxy` si fidava di
  `X-Forwarded-For` da qualunque peer. Ora, se il proxy è su un'altra macchina e non è in
  `trusted_proxies`, ogni client appare come l'IP del proxy: 10 login sbagliati di chiunque
  in 10 minuti bloccano il pannello e la REST a tutti per un'ora (resta la TUI, che sblocca).
  Prima di aggiornare aggiungi l'indirizzo del proxy a `trusted_proxies`, per esempio
  `trusted_proxies = ["192.0.2.7/32"]`, e riavvia il servizio.

## TUI di amministrazione

`yggdrasil tui` è l'interfaccia da terminale (SSH) dello stesso servizio: stesse pagine e stesse
regole della UI web (dashboard, interni, code, trunk, rotte, chiamate attive, registro chiamate
e impostazioni del tenant; per la
piattaforma trunk IP e chiamate di tutti i tenant), più i log in tempo reale e l'avvio e
l'arresto di Asterisk e del servizio. Funziona anche quando la UI web non è raggiungibile: parla
con il servizio attraverso un socket Unix locale, non HTTP. Terminale minimo 80×24.

Il binario installato non è nel `PATH` e la directory che lo contiene è `0750`: si lancia da root.

```bash
sudo /var/lib/yggdrasil/current/yggdrasil tui
```

Accesso:

- Il socket è `/run/yggdrasil/tui.sock` (`[tui] socket` in `config.toml`, facoltativo), di
  `yggdrasil:yggdrasil` `0660`, in `/run/yggdrasil` (`0750`), che crea l'init a ogni avvio
  (`RuntimeDirectory=` con systemd, `checkpath` con OpenRC). Il servizio non crea la
  directory: se manca, la TUI non è disponibile (un errore nel log) e il servizio continua.
  Il servizio accetta solo root e l'utente `yggdrasil` (controllo dell'UID del processo che si
  collega). Un altro utente riceve "Serve root o l'utente yggdrasil: sudo …" (codice 3),
  anche quando non può leggere `config.toml` e anche quando, membro del gruppo `yggdrasil`,
  apre il socket ma il servizio lo rifiuta. Il comando dopo `sudo` è quello lanciato, con il
  percorso del binario e gli argomenti così come sono stati scritti (quotati per la shell se
  serve): lanciando `/var/lib/yggdrasil/current/yggdrasil tui` il suggerimento è `sudo
  /var/lib/yggdrasil/current/yggdrasil tui`. Lo stesso vale per gli altri inviti a `sudo` della
  TUI (servizio fermo, log non leggibile).
- Dopo la connessione la TUI chiede Tenant, Utente e Password, gli stessi della UI web: Tenant
  vuoto è la piattaforma. Il log e l'arresto di Asterisk sono solo della piattaforma. Se il
  login non riesce (per esempio MongoDB irraggiungibile), Ctrl+L dal login apre i log letti
  dal disco, come a servizio fermo. Un login senza risposta entro 10 s chiude la connessione
  e la riapre.
- Avvio e arresto del servizio (`systemctl` oppure `rc-service`) li esegue la TUI solo da root;
  altrimenti mostra il comando da lanciare con `sudo`.
- A servizio fermo la TUI lo dice, riprova ogni 2 s e mostra i log letti dal disco (se il
  processo ha i permessi per leggerli): `/var/log/yggdrasil/yggdrasil.log`, su OpenRC anche
  `openrc.out.log` e `openrc.err.log`, e `asterisk.log`.

Registro chiamate (sezione "CDR", solo nei tenant: la piattaforma non ha registro): stessi
dati e stessa censura della web, filtri in un riquadro, `Invio` espande e chiude la riga, `v`
cambia la vista del percorso (linea del tempo o tabella, la stessa preferenza della web),
`PgSu`/`PgGiù` cambiano pagina. Le righe stanno in 80 colonne: Paese come codice di due lettere
e numeri lunghi troncati da sinistra (le ultime cifre restano visibili). Le impostazioni del
tenant sono nella sezione "Impostazioni", nel menu solo con `Cdr: Scrittura` come nella web.

Modalità non interattive, per gli script e per il test di installazione:

```bash
# ultime N righe di un log (50 se manca --lines), dal disco, senza servizio né login
sudo /var/lib/yggdrasil/current/yggdrasil tui --logs yggdrasil
sudo /var/lib/yggdrasil/current/yggdrasil tui --logs asterisk --lines 200
# protocollo del socket: righe JSON da stdin, risposte su stdout
sudo /var/lib/yggdrasil/current/yggdrasil tui --raw < richieste.jsonl
```

`--raw` fa l'handshake, stampa la riga `Hello` del servizio, poi manda una riga di stdin per
messaggio e stampa le righe del servizio; finisce a fine stdin quando sono arrivate tutte le
risposte attese (`Call` con il loro `id`, `Login`). Le password passano solo da stdin, mai negli
argomenti. Esempio (fermare Asterisk come piattaforma):

```
{"Login":{"tenant":null,"username":"root","password":"…"}}
{"Call":{"id":1,"op":{"op":"asterisk_stop"}}}
```

Codici d'uscita: 0 riuscito, 1 altri errori (anche `--logs` con il log assente), 2 servizio non
raggiungibile (socket assente o nessuno in ascolto), 3 permesso negato, 64 argomenti sbagliati.
`--config PERCORSO` sceglie un altro `config.toml` (predefinito
`/etc/yggdrasil/config.toml`): la TUI ne legge solo i percorsi del socket e dei log, non apre
MongoDB.

### Importare un audio dalla TUI

La sezione Audio della TUI importa un file WAV o MP3 per **nome**, solo dalla cartella del tenant
`/srv/yggdrasil-import/<tenant>/`. `install.sh` crea `/srv/yggdrasil-import` (`root:yggdrasil`,
`0750`); la cartella di ogni tenant la crea chi amministra il server:

```sh
install -d -o root -g yggdrasil -m 0750 /srv/yggdrasil-import/<tenant>
install -o root -g yggdrasil -m 0640 saluto.mp3 /srv/yggdrasil-import/<tenant>/
```

Vale allo stesso modo con systemd e con OpenRC. Il servizio non segue collegamenti, apre solo file
normali e dà un unico errore per un file mancante, illeggibile o non ammesso.

## Sezione `[asterisk]` del TOML

`install.sh` la scrive in `config.toml` con i tre valori passati da riga di comando:

```toml
[asterisk]
download_url = "https://esempio.org/release/asterisk-22.11.0-linux-x86_64.tar.gz"
version = "22.11.0"
public_keys = ["CHIAVE_PUBBLICA_DI_FIRMA_DI_ASTERISK_IN_BASE64"]
```

Serve solo al wizard: al passo 3 scrive questi valori in `platform_config` (MongoDB) e il
messaggio finale chiede un semplice riavvio. Dopo il setup vale `platform_config`: modificare la
sezione `[asterisk]` di un sistema già configurato non ha effetto. La sezione è facoltativa
(senza, il wizard chiede l'aggiornamento manuale di `platform_config`); se presente, i campi
sono tutti obbligatori, chiavi sconosciute sono rifiutate e ogni chiave pubblica è validata
con la stessa funzione del supervisor, con errore all'avvio.

## Telefonia: porte, trunk, reload

Porte da aprire verso telefoni e provider:

- SIP 5060, sia UDP sia TCP: Asterisk ascolta su `0.0.0.0:5060` con entrambi i trasporti
  (verificato con `ss` dal test di installazione, anche dopo un reload);
- RTP: nessun `rtp.conf` è generato, quindi vale l'intervallo predefinito di Asterisk, UDP
  5000-31000. Il media passa sempre da Asterisk (`direct_media = no` su interni e trunk):
  telefoni e provider non devono raggiungersi fra loro.

ARI (`127.0.0.1:8088`) e la UI (`127.0.0.1:8080`) restano locali.

Dal pezzo 7a della Fase 4 le rotte `/{tenant}/…` di interni, postazioni, trunk, rotte, classi,
orari e impostazioni citate in questa sezione e nelle seguenti sono tolte: le stesse operazioni
stanno in `/api/v1/…` («Configurazione del tenant (API v1)» nel README principale).

Trunk (API `/api/v1/trunks`, campo `auth_mode`):

- `registration` (il default): Asterisk si registra presso il provider con username e
  password. Le chiamate in entrata sono riconosciute dal parametro `line` del Contact
  registrato, non dall'indirizzo del provider: più tenant possono usare lo stesso provider.
- `ip`: niente registrazione né credenziali; il provider è riconosciuto dall'indirizzo da cui
  arrivano le sue richieste (sezione `identify` con `match = host`). L'host è un solo
  indirizzo IP (niente reti, niente elenchi, niente nomi DNS). Un trunk `ip` **funziona solo
  dopo l'approvazione della piattaforma** (vedi sotto). Se due trunk condividono comunque un
  host (dati precedenti), nessuno dei trunk `ip` su quell'host riceve la `identify`: le
  chiamate in entrata da quell'host non sono riconosciute da nessun trunk e vengono rifiutate
  (un `warn` nel log lo dice).

Approvazione dei trunk per IP. Un trunk `ip` accetta senza password tutto ciò che arriva dal
suo indirizzo: un tenant non deve poter prendere da solo l'indirizzo di un provider. Per
questo:

- **Cosa vede il tenant.** Il trunk `ip` nasce "in attesa di approvazione" (`approval:
  "pending"` nella lettura REST, avviso nelle pagine `/{tenant}/admin/trunks`). Finché non è
  approvato **non instrada**: non ha endpoint né `identify` in `pjsip.conf`, le chiamate in
  entrata dal suo indirizzo ricevono 401 o 403 come quelle di uno sconosciuto, e le rotte che
  lo usano si salvano ma sono saltate dalla generazione (la pagina della rotta lo dice). Se la
  piattaforma rifiuta, il tenant legge lo stato `rejected` e il motivo (se dato) nella pagina
  del trunk e può chiedere di nuovo l'approvazione. Cambiare host, porta o modo di
  autenticazione di un trunk approvato lo riporta in attesa; cambiare nome o CallerID no. Il
  campo `approval` di un form REST è ignorato: il tenant non si approva da solo.
- **Cosa fa la piattaforma.** La pagina `/platform/admin/trunks` (sessione di piattaforma)
  elenca le richieste in attesa, i trunk approvati e quelli rifiutati di tutti i tenant, con
  host, porta, data e i trunk che occupano già lo stesso host. Le azioni sono Approva,
  Rifiuta (motivo facoltativo, al massimo 500 caratteri) e Revoca (un trunk approvato torna
  rifiutato). Ogni azione porta host e porta che la pagina ha mostrato: se il tenant li ha
  cambiati nel frattempo non si applica ("ricaricare la pagina"). L'approvazione è rifiutata
  se l'host è già usato da un trunk attivo (un altro trunk `ip` approvato o un trunk con
  registrazione), e la pagina dice quale. Dopo ogni azione la configurazione è rigenerata e
  ricaricata via ARI.
- **Unicità dell'host** (sempre solo se uno dei due trunk è `ip`). Il tenant riceve 409 se
  crea o modifica un trunk sull'host di un altro suo trunk, in qualunque stato, oppure un
  trunk con registrazione sull'host di un trunk `ip` approvato di un altro tenant. Fra tenant
  diversi un trunk `ip` si crea anche su un host già usato: il conflitto lo vede la
  piattaforma all'approvazione, dove contano i trunk attivi (`ip` approvati e
  `registration`). Il messaggio verso il tenant non nomina altri tenant né trunk.
- **Aggiornamento.** I trunk `ip` creati prima di questa versione diventano approvati con la
  migrazione: continuano a funzionare come prima.

Una richiesta che non viene da un interno autenticato né da un trunk riconosciuto riceve 401
o 403 e non entra nel dialplan.

Reload: dopo ogni modifica di interni, trunk, code e rotte `yggdrasil` rigenera
`pjsip.conf`, `extensions.conf` e `queues.conf` e ricarica via ARI
`res_pjsip.so`, `pbx_config.so` e `app_queue.so`, in quest'ordine (al massimo 10 s
ciascuno); le chiamate in corso restano in piedi e il PID di Asterisk non cambia. Solo se un
reload fallisce o ARI non risponde `yggdrasil` riavvia Asterisk (e le chiamate cadono). La
dashboard di piattaforma mostra i reload (`reloads`, `last_reload`) accanto ai riavvii
(`restarts`). Il reload parte solo se un file generato è cambiato; lo stato riporta anche
l'ultima rigenerazione, `last_regeneration` (`at_unix`, `ok`, `reloaded`): registrata anche
senza file cambiati (`reloaded` falso), `ok` vero se i file sono scritti e l'eventuale reload è
riuscito; `null` finché l'ultima generazione aspetta il suo reload. I trasporti (porte,
protocolli) non si ricaricano a caldo: cambiarli
richiederebbe un riavvio, ma oggi non sono configurabili.

### Interni avanzati (Fase 2, pezzo 1)

Classi di servizio, più telefoni e cellulare, postazioni condivise. Il percorso delle chiamate
lo decide sempre il dialplan generato; `yggdrasil` osserva via ARI.

- **Classi di servizio** (`/{tenant}/classes-of-service`, permesso `Routes`): un interno con
  una classe usa il context `tenant-{slug}-cos_{classe}`, che include solo le rotte permesse;
  un numero di una rotta esclusa riceve 404 come un numero senza rotta. Senza classe, tutte le
  rotte (come prima).
- **Più telefoni** (`max_devices` 1-5, `max_contacts` dell'aor): per le chiamate dirette
  all'interno, comprese quelle da una rotta in entrata, squillano tutti i telefoni registrati.
  L'aor ha `remove_existing = yes`: un telefono che si registra con un Contact nuovo (dopo un
  riavvio) prende il posto del contatto più vecchio invece di essere rifiutato (con
  `max_contacts` > 1 Asterisk 22 toglie solo quello, verificato).
  Il dialplan legge i contatti con `PJSIP_AOR(…,contact)` e chiama
  `PJSIP/{slug}-{numero}/{uri}` per ciascuno (al massimo 5); senza contatti registrati resta
  `PJSIP/{slug}-{numero}`. `PJSIP/{slug}-{numero}` da solo chiamerebbe un solo contatto.
  L'URI del Contact lo sceglie il telefono: passa da un `FILTER` che tiene solo lettere,
  cifre e `-.:@_;=+[]` (toglie fra l'altro `&`, `,`, parentesi, `$`, `/`, `%`, `~`, `!`, `*`,
  `'` e virgolette), così non aggiunge destinazioni né opzioni al `Dial`
  (`PJSIP_DIAL_CONTACTS` non si usa per questo). **Le code chiamano un solo telefono per
  membro** (l'interfaccia del membro è `PJSIP/{slug}-{numero}`).
- **Cellulare**: squilla insieme ai telefoni o dopo 5-60 s, solo per le chiamate dirette
  all'interno (non dalle code); esce dalle rotte della classe dell'interno, con il suo
  CallerID.
- **Postazioni condivise (hot desking)**. Dal telefono della postazione: `*11`, poi il numero
  dell'interno e `#`, poi il PIN e `#` (cifre in DTMF; guida a toni, senza prompt vocali); `*12`
  per uscire. Mentre l'interno è dentro, le chiamate a lui squillano anche sulla postazione e
  quelle fatte dalla postazione escono come sue (CallerID e classe). Dopo 5 PIN sbagliati in
  15 minuti la postazione rifiuta gli accessi per 15 minuti, e lo stesso vale per l'interno
  (contato su qualunque postazione): un `WARNING` in `asterisk.log` lo dice ("postazione N
  bloccata…", "interno N bloccato…"). Dal pannello web e dalla TUI chi ha `Extensions:
  Scrittura` fa entrare e uscire senza PIN.
- **Stato in AstDB, via ARI, AMI spento.** L'occupazione sta in AstDB
  (`ygg/{slug}/hotdesk/{postazione}`, `ygg/{slug}/at/{interno}`), scritta dal dialplan; il
  pannello la legge e la scrive creando via ARI canali `Local` verso il context generato
  `ygg-astdb`, che usa `DB()` solo su chiavi sotto `ygg/` e risponde con un `UserEvent`.
  `manager.conf` è generato con `enabled = no`: AMI è spento (le sue azioni sul database
  richiedono permessi che concedono anche la lettura della configurazione con le password).
  `/asterisk/variable` di ARI non serve: non scrive `DB()` senza `live_dangerously`. MongoDB
  tiene uno specchio, riallineato da AstDB a ogni connessione ad ARI e ogni 5 minuti.
- **PIN.** In MongoDB e in `extensions.conf` c'è solo l'hash (`SHA1` di slug, interno e PIN).
  **Con la verbosità di Asterisk a 3 o più**, l'applicazione `Read` scrive nel log le cifre
  digitate (`User entered '…'`), quindi anche il PIN: non esiste un `Read` che non lo faccia
  (decisione dell'utente del 2026-11-08). Asterisk gira a verbosità 0; chi la alza dalla
  console (`core set verbose`) o con un canale di log `verbose` vede i PIN.

### Instradamento (Fase 2, pezzo 2)

Orari, regole delle rotte in entrata e in uscita, gruppi di trunk con failover e costo, listini
e limite di canali. Anche qui la decisione sta tutta nel dialplan generato: nessuna chiamata
dipende da `yggdrasil` acceso.

- **Orari** (`/{tenant}/schedules`, permesso `Routes`): regole di inclusione ed esclusione con
  fasce orarie, giorni della settimana (anche «secondo lunedì», «ultimo venerdì»), giorni del
  mese, mesi, intervalli di date, date singole, distanza dalla Pasqua e riferimento a un altro
  orario («ufficio, tranne festività»; i cicli sono rifiutati in scrittura).
  `POST /{tenant}/schedules/italian-holidays` crea le festività nazionali (4 ottobre compreso,
  dal 2026; Pasqua e Pasquetta calcolate). Ogni orario diventa la subroutine
  `tenant-{slug}-sch_{nome}`: fasce, giorni della settimana, del mese e mesi vanno in
  `GotoIfTime` così come sono (la fine di una fascia, che in `GotoIfTime` è inclusa, è scritta
  un minuto prima); tutto il resto è espanso in date concrete.
- **Fuso orario del tenant** (`PUT /{tenant}/settings/timezone`, nome IANA, default
  `Europe/Rome`, con l'ora legale): `GotoIfTime` lo riceve come argomento e Asterisk lo legge
  da `/usr/share/zoneinfo`. **Senza tzdata Asterisk usa UTC senza dirlo**: per questo
  `install.sh` pretende `/usr/share/zoneinfo/Europe/Rome` (vedi "Requisiti") e `yggdrasil`
  scrive un `warn` se manca il file del fuso di un tenant. `yggdrasil` porta il suo database
  dei fusi (jiff con tzdb incorporato): l'anteprima degli orari non dipende dal sistema.
- **Orizzonte e rigenerazione notturna.** Le date espanse coprono almeno 400 giorni. La
  configurazione si rigenera all'avvio, a ogni modifica e ogni notte alle 03:00 ora del server,
  che sposta l'orizzonte in avanti; la prima riga di `extensions.conf` ne riporta la fine. Con
  `yggdrasil` fermo gli orari restano giusti fino alla fine dell'orizzonte; dopo, un orario che
  usa date espanse (direttamente o tramite un orario richiamato) smette di corrispondere del
  tutto, anche nelle fasce native: «ufficio tranne festività» resta chiuso invece di riaprire
  nei giorni di festa (la chiamata passa alla regola successiva o ad
  «altrimenti», mai bloccata) e all'avvio un `warn` segnala l'orizzonte scaduto.
- **Rotte in entrata**: elenco ordinato di regole `orario → destinazione` (interno o coda), vince
  la prima che corrisponde; altrimenti la destinazione di sempre. Senza regole nulla cambia.
- **Rotte in uscita**: pattern, `strip`, `prepend` e CallerID come prima; regole ordinate con
  condizioni in AND (orario; chi chiama, cioè classi di servizio oppure interni; prefissi del
  numero composto) e un gruppo di trunk, più il gruppo «altrimenti» obbligatorio
  (`PUT /{tenant}/outbound-routes/{name}/fallback`). Una rotta esistente diventa una rotta senza
  regole con «altrimenti» = il suo trunk.
- **Failover**: si passa al trunk successivo del gruppo solo se il trunk non ha portato la
  chiamata (`DIALSTATUS` `CHANUNAVAIL` o `CONGESTION`, oppure limite di canali raggiunto); mai
  su occupato, nessuna risposta o chiamata annullata, e nemmeno su `CHANUNAVAIL` con
  `HANGUPCAUSE` 1, 3 o 28 (numero rifiutato dal trunk). Esauriti i trunk, la chiamata termina
  con l'esito dell'ultimo tentativo. Un trunk UDP che non risponde affatto passa al successivo
  solo dopo il Timer B di circa 32 s (`qualify` non è configurato: backlog).
- **Costo** (strategia `cost` del gruppo): listino del trunk a mano (`PUT
  /{tenant}/trunks/{name}/tariff`, permesso `Trunks`), righe prefisso → prezzo al minuto e
  scatto alla risposta, interi in decimillesimi della valuta (150 = 0,0150). Vale il prefisso
  più lungo sul numero come esce verso il trunk (dopo `strip`/`prepend`); senza listino o senza
  riga corrispondente il costo è 0; l'ordine è prezzo al minuto, poi scatto, poi ordine
  dell'elenco. L'ordine è calcolato in generazione, un ramo per prefisso.
- **Limite di canali** del trunk (`PUT /{tenant}/trunks/{name}/limit`, facoltativo): conta le
  chiamate in entrata e in uscita insieme con `GROUP`. In uscita un trunk pieno è saltato come
  non disponibile; in entrata la chiamata nuova è rifiutata come occupato (486). Il controllo
  non è atomico: con chiamate quasi simultanee il limite può essere superato di una.
- **Riferimenti spariti** (orario, trunk o destinazione cancellati, trunk IP non approvato): la
  regola o il trunk sono saltati con un `warn` in generazione; un gruppo «altrimenti» rimasto
  vuoto termina in congestione.
- **Registro chiamate**: passaggi `schedule` (orario, sì/no, destinazione; «altrimenti» con
  l'orario vuoto), `trunk_try` (trunk non disponibile, congestionato o pieno, e il trunk
  provato dopo) e `trunk_full` (rifiutata come occupato in entrata). Le code compaiono col
  numero («coda 600»).

### Applicazioni di chiamata (Fase 2, pezzo 3)

Audio, IVR, ring group, code complete e follow-me, dalla REST, dalla UI web e dalla TUI. Ogni
chiamata è decisa dal dialplan generato e dallo stato di Asterisk (AstDB): con `yggdrasil`
spento IVR, ring group, code, follow-me e i codici `*45`, `*46`, `*21` continuano a funzionare.
L'unica eccezione è la registrazione di un audio dal telefono (`*77`).

- **Audio** (`/{tenant}/sounds`, permesso `Sounds`): WAV (PCM 8, 16 o 24 bit, qualsiasi
  frequenza, mono o stereo) e MP3, al massimo 20 MB e 10 minuti. La conversione è in Rust, senza
  programmi esterni: restano `{nome}.wav` (8 kHz, 16 bit, mono) e `{nome}.sln16` (16 kHz) in
  `/var/lib/yggdrasil/asterisk/sounds/<tenant>/`; l'originale non si conserva. Dalla TUI si
  importa un file per nome dalla cartella `/srv/yggdrasil-import/<tenant>/` (vedi «Importare un
  audio dalla TUI»): la cartella del tenant non nasce da sola, e finché manca l'importazione
  risponde con l'errore unico «File non disponibile».
- **Suoni di sistema**: core sounds di Asterisk `it` ed `en` (formati `wav` e `g722`) e musica
  d'attesa, dentro il tarball firmato di Asterisk, con licenza CC BY-SA 3.0 (autori e file di
  licenza in `asterisk-build/README.md`; i file `LICENSE-*` e `CREDITS-*` restano nel tarball).
  La lingua è per tenant, `it` predefinita (`PUT /{tenant}/settings/language`).
- **IVR** (`/{tenant}/ivrs`, permesso `Ivr`): audio d'apertura, tasti `0`-`9`, `*`, `#` verso una
  destinazione, tempo e ripetizioni per «nessuna scelta», tentativi e destinazione per «non
  valida», composizione diretta di un interno, numero interno facoltativo.
- **Ring group** (`/{tenant}/ring-groups`, permesso `RingGroups`): `all`, `ordered` o `memory`;
  membri interni (squillano tutti i loro telefoni) o numeri esterni, destinazione se nessuno
  risponde, prefisso del nome, conferma «premi 1» sui membri esterni.
- **Code** (permesso `Queues`): strategie, musica, annunci, attesa massima, coda piena, nessun
  operatore, uscite verso una destinazione (non `external`: per uscire si passa da un ring
  group). Gli operatori autorizzati entrano ed escono con **`*45`+coda** (`*45` da solo: tutte
  le code autorizzate) e vanno in pausa o riprendono con **`*46`**. Entrate e pause sopravvivono
  a un riavvio di Asterisk; la copia in MongoDB segue AstDB entro 30 s.
- **Follow-me** (`/{tenant}/extensions/{n}/follow-me`, permesso `Extensions`): squillo iniziale e
  passi (interno, esterno, ring group o coda; questi ultimi due solo in fondo), conferma «premi
  1» sui passi esterni, così la segreteria del cellulare non prende la chiamata. **`*21`** lo
  attiva e lo spegne dal telefono.
- **`*77`+codice**: registra dal telefono l'audio con quel codice. Dopo il bip si parla, `#`
  chiude, durante il riascolto `1` o `9` salva e `2` ripete; al massimo 598 s. Vale solo per gli
  interni con «Può registrare audio», nelle opzioni dell'interno dalla pagina web, dalla TUI o
  dalla REST (`PUT /{tenant}/extensions/{n}/options`, `can_record_sounds=true|false`; se il
  campo manca il permesso resta com'è), con `Extensions: Scrittura`.
- **Classe per le uscite esterne**: IVR, ring group e rotta in entrata con un'uscita esterna
  devono avere una `external_class`, senza predefinito. Il follow-me usa la classe dell'interno
  (senza classe, le rotte che l'interno può già comporre). Un numero che la classe non permette
  chiude quel ramo con un passaggio nel registro, senza alcun tentativo sul trunk.
- **«Accetta numeri non miei»** (`accepts_foreign_cli` del trunk, predefinito no): con il sì sulle
  uscite esterne va il numero di chi chiama; con il no il numero dell'interno (follow-me) o il
  CallerID della rotta. Se non c'è nessuno dei due l'uscita è rifiutata, con un avviso nel
  pannello. Con il no l'endpoint del trunk ha `send_connected_line = no`, così Asterisk non
  manda aggiornamenti dell'identità dopo la risposta. La sezione 16i prova, su un trunk con
  registrazione, che l'opzione è caricata e che il `P-Asserted-Identity` dell'INVITE è l'interno
  (follow-me) o il CallerID della rotta (ring group); in quelle chiamate Asterisk non ha mandato
  altri messaggi con un'identità, quindi un aggiornamento dopo la risposta non è stato osservato.
- **Giri chiusi**: rifiutati in scrittura se fatti solo di passaggi automatici; il «torna al
  menu» con un tasto è ammesso. Limite di 20 salti per chiamata nel dialplan.

### Chiamate degli interni in Stasis (Fase 4, pezzo 4)

Ogni `Dial()` del dialplan di un tenant eseguito da un canale vero passa dall'applicazione Stasis
`yggdrasil-calls` del server (ADR-0005; flusso, ripiego e limiti nel README principale, «Flusso
di una chiamata»). Non c'è niente da configurare né da accendere: nessuna impostazione, nessuna
porta, nessun dato nel database; l'AMI resta spento (controllo 13 di `check-security`). Il
dialplan generato ha in ogni tenant due context in più, `tenant-{slug}-sys_dial` (la subroutine
che sostituisce ogni `Dial()`) e `tenant-{slug}-sys_dleg` (la gamba del server); `Dial(` compare
solo in questi due context. Per vedere una chiamata servita dal server, dalla console di
Asterisk:

```bash
asterisk -rx 'ari show apps'        # yggdrasil-calls accanto a yggdrasil-services e yggdrasil-record
asterisk -rx 'bridge show all'      # un bridge ygg-call-<uniqueid> di tipo mixing per chiamata
asterisk -rx 'core show channels'   # chi chiama, Local/<uniqueid>@tenant-<slug>-sys_dleg-…;1 e ;2, il chiamato
```

Con il servizio spento, in aggiornamento o fermo le chiamate continuano con il `Dial()` classico
(subito se l'applicazione non è connessa, dopo 3 s se è connessa ma non risponde); una chiamata
già nel bridge del server continua anche se il servizio si ferma, e alla riconnessione la
riconciliazione chiude le parti rimaste sole. Le code (`Queue()`) restano fuori. Nelle chiamate
attive della piattaforma compaiono anche le due gambe `ygg-leg-…`, senza tenant.

Prova su Asterisk reale (Task 1 del piano, resoconto in
`docs/progress/tasks/2026-12-10-prova-stasis-chiamate.md`):

```bash
packaging/test/sipp/spike-stasis-calls/run.sh            # tutte le prove
packaging/test/sipp/spike-stasis-calls/run.sh v7 fx      # solo alcune
```

Gira in un container senza rete (il `docker build` di `packaging/test/sipp/Dockerfile.spike`,
comune alle tre prove che generano fixture, scarica pacchetti Debian, oppure usa la cache) con
l'Asterisk di `asterisk-build/dist/`, telefoni e trunk come UA SIP minimi in Python (`spike.py`) e un driver
ARI che fa la parte di `yggdrasil-calls` con `sys_dial` e `sys_dleg` scritti a mano. Prove `v1`
… `v10` (bridge prima della risposta con 180, 183 e audio; guardia `T` con il WebSocket aperto;
`IMPORT` e `SHARED` per `uniqueid`; gamba con `originator`; `HANGUPCAUSE` non scrivibile da
ARI; musica d'attesa; quattro trasferimenti; tasto `*1`; variabili ereditate; codici SIP) e `fx`,
che registra le coppie di fixture del registro chiamate (stessa scena con le due strade) in
`out/fixtures/`. Ogni fatto stampa PASS o FAIL, l'uscita è 1 se c'è un FAIL; gli esiti vanno in
`packaging/test/sipp/spike-stasis-calls/out/` (ignorata da git). Le fixture usate dai test sono
in `crates/yggdrasil-server/tests/fixtures/cdr/stasis/<scena>-{stasis,dial}.jsonl`.

Prova su Asterisk reale dei comandi sulle chiamate (Fase 4, pezzo 5, Task 1 del piano,
resoconto in `docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`):

```bash
packaging/test/sipp/spike-call-commands/run.sh            # tutte le prove
packaging/test/sipp/spike-call-commands/run.sh v3 fx      # solo alcune
```

Stesso schema della prova precedente (container senza rete, stesso `Dockerfile`, telefoni e
trunk in Python, `spike.py` fa la parte di `yggdrasil-calls` con i context `sys_c2cring`,
`sys_cmd_`, `sys_cmdtr_` e `sys_cmdas_` scritti a mano). Prove `v1` … `v8` (originate della gamba
d'anello, tono verso un canale già risposto, spostamento fra il bridge principale e quello
d'attesa con la musica, evento utente `YggStep` da ARI, `BRIDGEPEER` del `;2`, consultazione con
completamento e annullamento, chiusura del `;1` della gamba, `DIALPLAN_EXISTS`) e `fx`, che
registra le dieci fixture in `out/fixtures/`. Le fixture usate dai test sono in
`crates/yggdrasil-server/tests/fixtures/cdr/commands/<scena>.jsonl`. Ultimo giro: 156 PASS.

Prova su Asterisk reale della presenza e del non disturbare (Fase 4, pezzo 6, Task 1 del piano,
resoconto in `docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`):

```bash
packaging/test/sipp/spike-presence-dnd/run.sh            # tutte le prove
packaging/test/sipp/spike-presence-dnd/run.sh v5 r1      # solo alcune
```

Stesso schema delle prove precedenti (container senza rete, stesso `Dockerfile`, telefoni e
trunk in Python). Il dialplan scritto a mano ha i controlli del non disturbare, i codici `*76`,
`*78`, `*79` e `*76{n}` con gli hint sulla spia, `sys_dnd`, `sys_dndset`, il control context
`ygg-dnd`, la postazione 190, il ring group 600 e le code `acme-500`..`acme-502`; `spike.py` fa
la parte di `yggdrasil-calls` e del server. SIPp manda lo scenario `subscribe-feature.xml`
(`as-feature-event`). Prove `v1` … `v8` (489 Bad Event per `as-feature-event`, spia `Custom:`
e riavvio di Asterisk, operazioni di `ygg-dnd`, chiamata in non disturbare verso casella,
occupato e follow-me, operatore di coda, membro di ring group, postazione, suoni), `r1` (il
device delle code `Custom:ygg-dndq-…` con un operatore non registrato) e `fx`, che registra le
sei fixture in `out/fixtures/`. Le fixture usate dai test sono in
`crates/yggdrasil-server/tests/fixtures/cdr/dnd/<scena>.jsonl`. Ultimo giro: 149 PASS.

## Backup e ripristino (Fase 2, pezzo 8)

Spec `docs/superpowers/specs/2026-12-02-phase2-backup-design.md`, piano
`docs/superpowers/plans/2026-12-02-phase2-backup.md`.

### Backup interni: opzionali e spenti di default

Yggdrasil sa fare i propri backup, ma non li fa se nessuno li chiede: l'impostazione
`pianificato` è spenta in una installazione nuova. Finché è spenta e nella cartella non c'è
nessun backup, il servizio non crea né la cartella né la chiave, la pagina «Backup» e la TUI
mostrano «Backup interni disattivati» e `yggdrasil check-security` dà `ok` per il controllo
13 (backup). Un «Esegui ora» manuale è sempre possibile: da quel momento cartella e chiave
esistono.

**Se hai già un sistema di backup esterno** (snapshot, `mongodump`, il backup del tuo
fornitore) puoi lasciare i backup interni spenti. Copia:

- il database MongoDB: `yggdrasil_control` e ogni `tenant_SLUG` (in pratica l'intera istanza,
  che deve essere dedicata a Yggdrasil; vedi `docs/mongodb.md`);
- i file che MongoDB non ha: gli audio caricati (`sounds/<slug>/`) e i messaggi delle
  segreterie (`asterisk-var/spool/voicemail/tenant-<slug>/`), entrambi sotto
  `/var/lib/yggdrasil/asterisk`;
- `/etc/yggdrasil/yggdrasil.env` (URI di MongoDB con la password e chiave di sessione) e
  `/etc/yggdrasil/config.toml`, in un luogo protetto: non stanno nei backup interni.

**Se li attivi** (pagina di piattaforma «Backup», scheda «Pianificazione», o API v1
`PATCH /api/v1/platform/backup/settings`) il servizio scrive ogni giorno alla `ora` impostata
(predefinita 02:30, ora locale del server) un backup in `/var/lib/yggdrasil/backups`
(cartella 0700, file 0600, dell'utente `yggdrasil`) e tiene gli ultimi `conserva` (7)
pianificati; i manuali e quelli «prima del ripristino» restano finché qualcuno non li cancella.
I file si chiamano `yggdrasil-AAAAMMGG-HHMMSS-<tipo>.yggbak` (ora UTC), con accanto un
riepilogo in chiaro `.yggbak.json` senza segreti.

### Cosa c'è e cosa no

Dentro il backup:

- le collezioni di `yggdrasil_control` (tenant, amministratori di piattaforma, trunk, reti e
  impostazioni di sicurezza, impostazioni dei backup) e di ogni tenant (utenti e ruoli,
  interni, rotte, code, IVR, ring group, audio, caselle vocali con i PIN, impostazioni), con
  le definizioni degli indici;
- gli audio caricati e, se l'impostazione «includi le segreterie» è attiva (predefinito sì),
  i messaggi delle segreterie;
- il portafoglio credenziali: le credenziali dei tenant (cifrate) e il file della chiave
  maestra `vault/master.key` della cartella dati (`/var/lib/yggdrasil/vault/master.key`), se
  esiste. Al ripristino di un tenant (o completo) una macchina senza chiave prende quella del
  backup; con la stessa chiave non cambia nulla; con una chiave diversa le credenziali
  ripristinate si ricifrano con quella della macchina, che non cambia. Le credenziali che la
  chiave dell'archivio non decifra restano come sono e il riepilogo del ripristino le conta.
  **Chi ha l'archivio e la chiave di recupero del backup ha anche i segreti**: conservali
  separati e con la stessa cura. Il controllo 18 di `yggdrasil check-security` avvisa se nessun
  backup riuscito è più recente della chiave.

Fuori dal backup:

- `yggdrasil.env` e `config.toml`: si salvano a parte;
- le registrazioni delle chiamate (file e metadati), il registro chiamate (CDR), l'audit, le
  sessioni, i blocchi temporanei di sicurezza e lo stato delle chiamate in corso;
- i binari, Asterisk, la sua configurazione generata (si rigenera da MongoDB) e la musica
  d'attesa.

Limiti: su un MongoDB senza replica set le collezioni non si leggono nello stesso istante,
quindi una modifica fatta durante il backup può comparire in una collezione e non in
un'altra; una collezione nuova che nessuno ha ancora classificato finisce nel backup con un
avviso nel log.

### La chiave di recupero

I backup sono cifrati con [age](https://age-encryption.org) (destinatario ibrido
post-quantistico: per aprirli con lo strumento esterno serve `age` 1.3 o più recente). La
chiave sta in `/var/lib/yggdrasil/backups/chiavi.age-identity` (0600): senza una copia della
chiave fuori dalla macchina, un backup copiato altrove non si apre, e se la macchina è persa
non si apre nemmeno quello. Si legge con

```sh
runuser -u yggdrasil -- /var/lib/yggdrasil/current/yggdrasil backup chiave
```

(su Alpine `su -s /bin/sh yggdrasil -c '/var/lib/yggdrasil/current/yggdrasil backup chiave'`)
o dalla pagina «Backup» con una conferma esplicita; ogni lettura dalla pagina scrive
`backup.key.view` nell'audit di piattaforma. La API v1 non la espone. Finché nessuno conferma di
averla salvata (pulsante «Ho salvato la chiave») la pagina avvisa e `check-security` dà un
avviso. Non c'è rotazione della chiave (backlog della Fase 11).

### Riga di comando

I tre comandi girano come proprietario della cartella dei backup, l'utente `yggdrasil`, e da
root rifiutano con il comando giusto da usare. Uscita 0 se riesce, 1 per un errore, 64 per
argomenti sbagliati.

- `yggdrasil backup [--config PERCORSO] [--uscita CARTELLA]`: backup manuale, a servizio
  acceso o spento; con `--uscita` copia il file anche in un'altra cartella.
- `yggdrasil backup chiave [--config PERCORSO]`: stampa la chiave di recupero.
- `yggdrasil restore FILE [--chiave FILE_IDENTITÀ] [--config PERCORSO] [--si]`: ripristino
  completo a freddo (vedi sotto). Rifiuta se il servizio risponde sul socket della TUI.

Il ripristino di un solo tenant, a caldo, si fa dalla pagina «Backup», dalla TUI o dalla API v1
`POST /api/v1/platform/backup/files/{name}/restore` con `{"tenant": "slug"}`: prima fa un backup
«prima del ripristino», poi scambia le collezioni del tenant; per pochi secondi il tenant
risponde 403 e le sue chiamate in corso possono cadere al reload di Asterisk. Gli altri tenant
non cambiano.

### Ripristino su una macchina nuova, passo per passo

Servono: il file `.yggbak`, la chiave di recupero e, se li avevi modificati, il vecchio
`config.toml` (e `yggdrasil.env`) da consultare.

1. Installa Yggdrasil sulla macchina nuova con l'`install.sh` standard (vedi "Installazione"),
   con un MongoDB vuoto e il suo URI. Non fare il wizard di primo avvio.
2. Ferma il servizio (`systemctl stop yggdrasil` oppure `rc-service yggdrasil stop`): il
   ripristino completo gira solo a servizio fermo.
3. `yggdrasil.env` della macchina nuova (l'URI del suo MongoDB, la sua chiave di sessione) è
   quello scritto da `install.sh`: tienilo, non copiare quello vecchio. Se il
   `config.toml` della vecchia macchina aveva modifiche (modo `behind_proxy`, `bind_addr`,
   `trusted_proxies`), riportale a mano nel file nuovo.
4. Crea la cartella dei backup, che il servizio non ha ancora creato (root non scrive sotto
   `/var/lib/yggdrasil`), e metti il file e la chiave in una cartella leggibile da `yggdrasil`:

   ```sh
   runuser -u yggdrasil -- install -d -m 0700 /var/lib/yggdrasil/backups
   install -d -o root -g yggdrasil -m 0750 /srv/yggdrasil-ripristino
   install -o root -g yggdrasil -m 0640 yggdrasil-20261202-023000-pianificato.yggbak \
       chiave-di-recupero.txt /srv/yggdrasil-ripristino/
   ```

5. Esegui il ripristino come utente `yggdrasil`:

   ```sh
   runuser -u yggdrasil -- /var/lib/yggdrasil/current/yggdrasil restore \
       /srv/yggdrasil-ripristino/yggdrasil-20261202-023000-pianificato.yggbak \
       --chiave /srv/yggdrasil-ripristino/chiave-di-recupero.txt
   ```

   (su Alpine `su -s /bin/sh yggdrasil -c '…'`). Il comando decifra e verifica tutto il file
   prima di toccare qualcosa, mostra data, versione, tenant e dimensioni e chiede di scrivere
   «sì» (con `--si` non chiede, per gli script). Se il backup è di una versione più nuova del
   programma installato rifiuta e nomina la migrazione sconosciuta: installa una versione più
   recente. Non cancella mai database: quelli di tenant che non sono nel backup restano e il
   comando li elenca in un avviso.
6. La chiave usata viene aggiunta in cima a `chiavi.age-identity`, così i backup successivi si
   cifrano con la stessa chiave che hai già salvato.
7. Avvia il servizio. All'avvio applica le migrazioni mancanti e rigenera la configurazione di
   Asterisk. Accedi con un amministratore del backup: i tenant, gli interni, le rotte, i
   trunk, gli audio e le segreterie ci sono; le sessioni web sono state invalidate e le
   registrazioni e il registro chiamate ripartono vuoti. I PIN delle segreterie tornano quelli
   del backup.
8. Verifica con `yggdrasil check-security --config /etc/yggdrasil/config.toml` e cancella
   `/srv/yggdrasil-ripristino` (contiene la chiave di recupero).

Il documento `asterisk` di `platform_config` (versione e percorsi di Asterisk, utente ARI)
torna quello del backup solo se la macchina nuova non ne ha uno; se ce l'ha resta il suo. Per
questo la macchina nuova va installata con `install.sh` standard.

## Provisioning dei telefoni (Fase 3, pezzo 1)

Spec `docs/superpowers/specs/2026-12-04-phase3-provisioning-design.md`, piano
`docs/superpowers/plans/2026-12-04-phase3-provisioning.md`.

I telefoni Yealink e Snom del catalogo (Yealink T31P, T31G, T33G, T43U, T44U, T46U, T48U, T53,
T53W, T54W, T57W; Snom D713, D717, D735, D785, D862, D865) scaricano la loro configurazione
(account SIP, server, risincronizzazione, fuso, lingua) da un URL del tenant. Il pezzo 2 aggiunge
Grandstream, Fanvil, Poly, Gigaset e le basi DECT Yealink, le linee in più e i tasti (vedi
«Catalogo dei modelli e tasti programmabili»):

```
https://pbx.azienda.it/_prov/<token>/
```

Il telefono va prima aggiunto all'elenco (pagina «Telefoni» del tenant, TUI o REST
`/{slug}/phones`) con MAC, modello e, se serve, l'interno. Quelli che chiedono la
configurazione senza esserci compaiono per 7 giorni nella scheda «Sconosciuti», da cui si
aggiungono con MAC e modello già compilati. Un telefono senza interno riceve un file senza
account: serve ad «adottarlo» prima di assegnarlo.

### Accenderlo

Il provisioning è **spento** finché la piattaforma non imposta l'URL pubblico e l'host SIP
(pagina di piattaforma «Provisioning», TUI o REST `PUT /platform/provisioning`):

- `public_url`: `https://host[:porta]` senza percorso, quello che i telefoni raggiungono e che
  compare nei file e nelle pagine;
- `sip_host`: nome DNS o IP che i telefoni usano come registrar (porta 5060); un tenant può
  avere il suo nelle impostazioni del provisioning.

Da spento ogni richiesta riceve 404 e le pagine del tenant dicono «Il provisioning non è
ancora configurato dalla piattaforma».

### Collegare i telefoni: opzione 66 del DHCP

L'URL del tenant è nella scheda «Impostazioni» della pagina «Telefoni» (solo chi ha
`Phones: Scrittura` lo vede intero; con `Lettura` il token è mascherato). Due strade:

- **opzione 66 del DHCP** (`tftp-server-name`) con l'URL completo, barra finale compresa: ogni
  telefono della rete lo trova da solo all'accensione. Con ISC dhcpd
  `option tftp-server-name "https://pbx.azienda.it/_prov/<token>/";`, con dnsmasq
  `dhcp-option=66,"https://pbx.azienda.it/_prov/<token>/"`;
- l'URL scritto a mano nella pagina di auto provisioning del telefono.

Il file punta di nuovo all'URL del tenant, con la risincronizzazione impostata (60 minuti di
default, da 15 a 1440): le modifiche (interno, password SIP rigenerata, host) arrivano al
telefono da sole.

**Token.** «Crea un URL nuovo…» (rotazione) crea un token nuovo; il vecchio resta valido 7 giorni e i
file serviti in quel periodo contengono già l'URL nuovo, così i telefoni migrano alla prima
risincronizzazione. Con «Disattiva subito il vecchio URL» il vecchio smette subito di
funzionare: è il caso di un token trapelato, e i telefoni vanno ripuntati con il DHCP o a mano.
Un tenant può limitare il suo provisioning ad alcune reti (`networks`, al massimo 20 CIDR):
una richiesta da fuori riceve 404, non conta come attacco e compare sulla pagina del telefono
come scaricamento rifiutato.

### HTTPS, HTTP in chiaro e certificato

Il file contiene la password SIP: si serve solo in HTTPS, cioè in `direct_tls` sulla porta
HTTPS oppure in `behind_proxy` con `X-Forwarded-Proto: https` da un proxy fidato. In
`direct_tls` il listener HTTP serve `/_prov/` solo per rispondere 403 «Provisioning solo in
HTTPS», senza reindirizzare (il token è già passato in chiaro: un reindirizzamento insegnerebbe
al telefono a riprovare). In `direct_http`, la configurazione di `install.sh`, il provisioning
in HTTPS non è possibile: `check-security` lo segnala appena un tenant ha telefoni.

L'eccezione `allow_plain_http` della piattaforma serve l'HTTP in chiaro **solo** agli IP delle
reti fidate della pagina «Sicurezza», per le LAN con telefoni vecchi che non validano i
certificati. Le password SIP viaggiano allora leggibili sulla rete: `check-security` dà un
avviso, e un errore se una rete fidata è più larga di `/8` (IPv4) o `/32` (IPv6).

I firmware recenti di Yealink e Snom rifiutano un certificato autofirmato, salvo disattivare il
controllo sul telefono: usa per il pannello un certificato di una CA pubblica (il provisioning
usa lo stesso). Questo pezzo non carica CA proprie sui telefoni.

### Firewall, blocchi e limiti

- Servizio `provisioning` nella pagina «Sicurezza», scheda dell'accesso per servizio:
  `tutti` di default. Con «solo fidate» i telefoni dei lavoratori remoti non scaricano più,
  mentre il pannello del tenant resta com'è (servizi separati). I blocchi con ambito `web` o
  `tutti` valgono anche per `/_prov/`.
- Regola `prov_scan` (scheda «Blocchi»; attiva, soglia 10 eventi in 10 minuti, ambito `web`):
  sono eventi un token inventato o scaduto, un token di forma non valida e, oltre 50 MAC
  sconosciuti distinti dallo stesso IP nella finestra, ogni MAC sconosciuto in più. Trenta
  telefoni nuovi dietro il NAT dell'ufficio non bloccano nessuno. Le reti fidate non si
  bloccano mai.
- Limite di frequenza: 60 risposte negative (404, 403) al minuto per IP, poi 429 con
  `Retry-After`, senza blocco. I file serviti a un token e a un MAC validi non sono limitati,
  così un ufficio che riaccende tutti i telefoni dopo un guasto della corrente non resta senza
  configurazione; gli IP fidati sono esenti.
- Token sconosciuto, tenant sospeso, provisioning spento, MAC sconosciuto e nome non
  riconosciuto rispondono tutti 404 con il corpo vuoto. Ogni risposta ha
  `Cache-Control: no-store` e `X-Content-Type-Options: nosniff`, nessun cookie.

### Log e reverse proxy

Il servizio non scrive mai il percorso completo: nei suoi log compare `/_prov/***/<file>`, e le
password SIP non compaiono in nessun log, evento o audit. Un reverse proxy davanti
(`behind_proxy`) scrive invece di solito l'URL intero, token compreso, nel suo log di accesso.
Escludi `/_prov/` dal log, per esempio:

- nginx:

  ```nginx
  location /_prov/ {
      access_log off;
      proxy_pass http://127.0.0.1:8080;
      proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
      proxy_set_header X-Forwarded-Proto $scheme;
  }
  ```

- Caddy: `log_skip /_prov/*` nel blocco del sito (Caddy 2.8 o più recente; prima
  `skip_log /_prov/*`);
- Apache httpd: `SetEnvIf Request_URI "^/_prov/" no_log` e
  `CustomLog logs/access_log combined env=!no_log`;
- HAProxy: `http-request set-log-level silent if { path_beg /_prov/ }`.

Gli scaricamenti non vanno nell'audit, troppo frequenti: l'ultimo (data, IP, file,
User-Agent, schema) è sulla pagina del telefono. Un telefono che scarica da un IP diverso
dall'ultimo scrive una riga `info` nel log del servizio (MAC, IP vecchio e nuovo). Nell'audit
del tenant: `phone.create`, `phone.update`, `phone.delete`, `provisioning.settings`,
`provisioning.token.rotate` (soggetto `grazia 7 giorni` o `immediata`, mai il token),
`provisioning.unknown.delete`; in quello di piattaforma `provisioning.settings.set` con i nomi
dei campi cambiati.

Il telefono nel browser (pezzo 12a) e gli eventi in tempo reale sono WebSocket: dietro un reverse
proxy vanno inoltrati `Upgrade` e `Connection` anche per `/api/v1/events`, `/{tenant}/cti/events` e
`/{tenant}/cti/sip`, altrimenti l'upgrade non arriva al servizio. Esempio per nginx, accanto a quello
di `/_prov/` (sopra):

```nginx
map $http_upgrade $connection_upgrade { default upgrade; '' close; }

location = /api/v1/events {
    proxy_pass http://127.0.0.1:8080;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection $connection_upgrade;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_read_timeout 1h;
}

location ~ ^/[^/]+/cti/(events|sip)$ {
    proxy_pass http://127.0.0.1:8080;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection $connection_upgrade;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_read_timeout 1h;
}
```

**Il proxy va dichiarato fidato.** `/{tenant}/cti/sip` apre solo in HTTPS o dal loopback (punto 7
dell'apertura). In `behind_proxy` il servizio sa che la richiesta è arrivata in TLS solo se il peer
TCP è fra i `trusted_proxies` e manda `X-Forwarded-Proto: https`. Un reverse proxy locale che parla
HTTP in chiaro e non è dichiarato fidato fa sembrare il client un client in loopback: il controllo
passa anche per un browser che sta su HTTP, e il telefono nel browser gira senza TLS. Metti quindi
l'indirizzo del proxy in `trusted_proxies`, tieni `mode = "behind_proxy"` e inoltra sempre
`X-Forwarded-Proto` e `X-Forwarded-For` come sopra.

### Backup

`phones` e `provisioning` (impostazioni e token in chiaro, come le password SIP) sono nel
backup cifrato; i telefoni sconosciuti no. Le impostazioni di piattaforma del provisioning si
ripristinano come quelle di sicurezza.

## Catalogo dei modelli e tasti programmabili (Fase 3, pezzo 2)

Spec `docs/superpowers/specs/2026-12-05-phase3-catalog-keys-design.md`, piano
`docs/superpowers/plans/2026-12-05-phase3-catalog-keys.md`, prove preliminari
`docs/progress/tasks/2026-12-05-prova-catalogo-tasti.md`.

### Produttori e nomi dei file

Il catalogo (`GET /{slug}/phones/models`, pagina «Telefoni», TUI) ha 47 modelli di sei
produttori, ognuno con le sue linee, i suoi tasti, le posizioni che accettano un tasto «linea» e
gli eventuali moduli di espansione:

| Produttore | Modelli | File del telefono | File comune |
|---|---|---|---|
| Yealink | T31P, T31G, T33G, T43U, T44U, T46U, T48U, T53, T53W, T54W, T57W; basi DECT W60B, W70B, W80B | `<mac>.cfg` | `y000000000<codice>.cfg` (W60B 077, W70B 146, W80B 103) |
| Snom | D713, D717, D735, D785, D862, D865 | `<mac>.xml` | `snom<modello>.htm` |
| Grandstream | GRP2602, GRP2612, GRP2613, GRP2614, GRP2615, GRP2616, GXP1628, GXP1630, GXP2135, GXP2160, GXP2170 | `cfg<mac>.xml` | `cfg<modello>.xml` |
| Fanvil | X3U, X4U, X5U, X6U, X210 | `<mac>.cfg` (XML `sysConf`) | `F0V0<modello>00000.cfg` (X210: `F0VX21000000.cfg`) |
| Poly | VVX150, VVX250, VVX350, VVX450, EdgeE220, EdgeE350, EdgeE450, EdgeE550 | `<mac>.cfg` (master) e `<mac>-yggdrasil.cfg` | `000000000000.cfg` (master con `[PHONE_MAC_ADDRESS]`) |
| Gigaset | basi DECT N610, N670, N870 | `<MAC>.xml` (anche in minuscolo) | nessuno (`provisioning.xml` riceve 404) |

Il MAC è minuscolo e senza separatori, salvo Gigaset. `<mac>.cfg` è un nome di tre produttori
(Yealink, Fanvil, Poly): decide il produttore del telefono registrato con quel MAC; un nome che
non è del suo produttore (per esempio `<mac>-yggdrasil.cfg` per un Yealink) riceve 404, come un
MAC sconosciuto, senza evento `prov_scan`. Solo i file con il MAC contengono password; i file
comuni e il master Poly no. Moduli di espansione: Yealink EXP43 ed EXP50, Snom D7,
Grandstream GBX20 (GRP2615) e GXP2200EXT (GXP2170), fino al massimo del modello.

### Linee e basi DECT

Un telefono ha l'interno sulla linea 1 e, se il modello lo permette, **linee in più**
(`extra_lines`, `{line, extension}`) verso altri interni; ogni linea conta nei «Telefoni
registrabili» del suo interno (409 con il testo del limite se è pieno). Una base DECT non ha
tasti: la linea N va al portatile N (Yealink `handset.N.*`; Gigaset `SipAccount.0000N.*`). Un
`PUT` del telefono senza `extra_lines`, `expansion_modules` o `overrides` tiene i valori
salvati. Un interno con un telefono su una linea qualunque non si cancella (409 che nomina i
telefoni).

**Gigaset.** I file Gigaset non scrivono lingua né provisioning periodico (nessun parametro
documentato), e la base va messa a mano nel ruolo «All-in-one» (di fabbrica è solo «base»):
pagina web della base, impostazioni del sistema DECT. I portatili si registrano sulla base
dalla sua pagina web (o dal portatile in modalità di registrazione); il file assegna poi gli
account ai portatili 1…N.

### Tasti

Un tasto è `{module, index, kind, label?}`: `module` 0 è il telefono, 1… i moduli; `index` parte
da 1; `label` al massimo 20 caratteri (vuota: il nome dell'interno o un testo predefinito).
Tipi di `kind`:

- `line` (`{"type": "line", "line": N}`): la linea N del telefono; Grandstream solo sulle
  posizioni fisse VPK (`line_keys` nel catalogo);
- `blf` (`{"type": "blf", "extension": "191"}`): stato e chiamata di un interno;
- `park` (`{"type": "park", "slot": 7161}`): uno slot di un lotto di parcheggio (BLF sullo slot);
- `speed_dial` (`{"type": "speed_dial", "number": "0612345678"}`);
- `service` (`{"type": "service", "code": …}`): `hotdesk_login` (`*11`), `hotdesk_logout`
  (`*12`), `queue_toggle` (`*45`), `queue_pause` (`*46`), `voicemail` (`*97`).

Ogni tenant ha al più un **modello dei tasti** per modello di telefono (scheda «Modelli dei
tasti» della pagina «Telefoni», REST `/{slug}/phone-templates/{vendor}/{model}`); un telefono
lo segue (`inherit`, il default) o ha tasti propri (`custom`, `PUT /{slug}/phones/{mac}/keys`).
Senza modello e senza tasti propri il file non scrive nessun tasto, come nel pezzo 1. Con tasti
gestiti il file scrive tutte le posizioni del telefono e dei moduli montati: quelle senza tasto
diventano «nessuna funzione». Il salvataggio rifiuta con 422 (con la posizione) un BLF verso
un interno che non c'è, uno slot fuori dai lotti, una posizione oltre i tasti del modello, una
linea oltre le linee del modello o fuori dalle posizioni di linea, qualsiasi tasto su una base
DECT. Un BLF verso un interno cancellato **dopo** non blocca niente: il tasto sparisce dal file
e la pagina del telefono mostra l'avviso `tasto_orfano`.

**BLF in Asterisk.** Ogni interno ha un `hint` nel context interno del tenant
(`tenant-<slug>-sys_internal`, accanto a quelli degli slot), e ogni endpoint degli interni ha
`subscribe_context = tenant-<slug>-sys_internal`: una sottoscrizione `Event: dialog` arriva
agli hint anche dalle postazioni condivise, il cui context non include nulla. Con le code,
gli hint degli interni restano anche nel context `sys_agent` degli operatori.

### Impostazioni del tenant e del telefono

Fuso (IANA), lingua (`it`, `en`), formato dell'ora (`h24`, `h12`) e suoneria (`default`,
`ring1`…`ring5`) si impostano per il tenant (scheda «Impostazioni») e si possono sovrascrivere
per telefono (`overrides`); un campo assente eredita dal tenant, e un valore non impostato non
si scrive nel file (il telefono tiene il suo). Non supportati, e la pagina lo dice: la suoneria
su Grandstream e sulle basi DECT, il fuso su Fanvil, la lingua su Gigaset.

### Audit, backup, permessi

Nell'audit del tenant: `phone.keys` (tasti del telefono), `phone_template.set` e
`phone_template.delete`; `phone.update` copre linee, moduli e override. `phone_key_templates`
è nel backup cifrato; la migrazione 14 della telefonia aggiunge l'indice delle linee in più (i
campi nuovi dei telefoni hanno un valore predefinito, nessun documento cambia). Tutte le rotte nuove sono nel
modulo `Phones` (lettura per vedere tasti e modelli, scrittura per cambiarli).

## File personalizzati e firmware (Fase 3, pezzo 3)

Spec `docs/superpowers/specs/2026-12-05-phase3-templates-firmware-design.md`, piano
`docs/superpowers/plans/2026-12-05-phase3-templates-firmware.md`, prove preliminari
`docs/progress/tasks/2026-12-05-prova-template-firmware.md` (i «Vincoli per i task successivi»
di quel documento prevalgono su spec e piano).

### File personalizzati

Un tenant può avere, per ogni modello di telefono, un **file personalizzato**: un template
[minijinja](https://docs.rs/minijinja) che cambia il file con il MAC che YggdrasilPBX genera
(per Poly `<mac>-yggdrasil.cfg`). Si scrive dalla scheda «File personalizzati» della pagina
«Telefoni» (editor `/{slug}/admin/phones/files/{vendor}/{model}`) o con la REST
`PUT /{slug}/phone-files/{vendor}/{model}` (`{"mode": …, "source": …}`). Due modi:

- **«Aggiunte»** (`extra`): l'uscita del template si inserisce nel file generato. Yealink: in
  fondo al file; Snom: prima di `</phone-settings>`; Grandstream: prima di `</config>`; Fanvil:
  prima di `</sysConf>`; Poly: prima di `</polycomConfig>`; Gigaset: prima di `</nvm>`.
  Ripetere una chiave già scritta funziona (vince l'ultima) per Yealink e, **[ASSUNZIONE]** da
  confermare su un telefono, per Snom, Grandstream e Gigaset; **Fanvil e Poly no**: per
  cambiare una chiave che il file generato scrive già serve il «File intero» (il salvataggio lo
  ricorda con un avviso).
- **«File intero»** (`replace`): l'uscita del template è il file. `{{ generated }}` è il file
  generato (senza escape): si parte da lì e si aggiunge o si toglie.

**Variabili** (in sola lettura):

| Variabile | Contenuto |
|---|---|
| `phone.mac`, `phone.mac_colon` | MAC in 12 cifre minuscole (`805ec0aa1601`) o con i due punti |
| `phone.vendor`, `phone.model`, `phone.family` | dal catalogo |
| `phone.label`, `phone.expansion_modules` | etichetta (o vuota) e moduli montati |
| `lines` | per linea: `line`, `number`, `display_name`, `username`, `password`, `transport` |
| `sip.host`, `sip.port` | registrar dei telefoni |
| `provisioning.url`, `provisioning.resync_min` | URL con il token, minuti fra due risincronizzazioni |
| `settings.language`, `settings.timezone`, `settings.time_format`, `settings.ringtone` | impostazioni effettive |
| `keys` | tasti risolti: `module`, `index`, `action` (`line`, `blf`, `speed_dial`), `value`, `label` |
| `firmware` | `none`, oppure `version`, `url`, `sha256`, `file_name` |
| `tenant.slug`, `tenant.name` | |
| `generated` | il file generato, come testo |

Esempio («Aggiunte» Yealink): `phone.label_extra = {{ lines[0].number }}-{{ phone.mac }}`.

**Escape.** Ogni `{{ … }}` passa dall'escape del formato: nei `.cfg` Yealink spariscono a capo e
caratteri di controllo (un valore non apre mai una riga nuova), negli XML anche `&`, `<`, `>`,
`"` e `'` diventano entità. Saltano l'escape solo `generated` e il filtro `|safe`: chi scrive
`|safe` sceglie di non averlo. I blocchi `{% autoescape %}` sono rifiutati.

**Sandbox e limiti.** Nessun `include`, `import`, `extends`, macro né `debug()`; una variabile
sconosciuta è un errore; sorgente 64 KiB, file reso 1 MiB, ricorsione 16, `fuel` 150 000 (un
template realistico di 298 righe ne usa l'8,3%). Il rendering gira in un processo figlio dello
stesso binario (`yggdrasil render-template`) che si limita da solo con `setrlimit`
(`RLIMIT_AS` = memoria virtuale all'avvio + 128 MiB, `RLIMIT_CPU` 2 s), con l'ambiente vuoto,
ucciso dopo 3 s, al massimo 4 insieme: un ciclo infinito o una stringa che raddoppia finiscono
in un errore «limiti di tempo o di memoria», il servizio resta in piedi (la 16q lo prova con il
PID e il tempo di risposta). Nessuna capability e nessun cambio alla unit. Se i 4 rendering
sono tutti occupati per più di 3 s (o il processo figlio non parte) non è un errore del
template: il telefono riceve 503 con `Retry-After: 5` e riprova, mai il file generato al posto
di quello personalizzato, e `last_error` non cambia; anteprima e salvataggio rispondono 503.

**Validazione al salvataggio.** Il template si rende con un profilo d'esempio del modello (due
linee, password `campione-1`/`campione-2`, un firmware d'esempio) e l'uscita si controlla:
nei `.cfg` ogni riga è un commento `#…` o `chiave = valore` (in «File intero» la prima riga è
`#!version:1.0.0.1`); negli XML il frammento è ben formato e il «File intero» ha la radice del
produttore (`settings`, `gs_provision`, `sysConf`, `polycomConfig`, `provisioning`). Un errore
è un 422 `{"errors": [{"line": 2, "message": "…"}]}`. Poi il template si rende con i telefoni
veri del modello (al massimo 50): se non funziona per uno (per esempio `lines[1]` su un
telefono con una linea) si salva lo stesso, con un avviso che nomina il MAC.

**Ripiego.** Se sul telefono il rendering fallisce, il telefono riceve il file generato (200),
il log scrive un `warn` con tenant, modello e MAC (mai sorgente né valori), il template salva
l'ultimo errore (con password e token sostituiti da `********`) e il dettaglio del telefono ha
l'avviso `file_personalizzato_non_valido`. L'avviso viene da quell'errore, scritto quando il
telefono scarica il file (il dettaglio non rende il template): compare dopo il primo
scaricamento fallito e sparisce al primo scaricamento riuscito dello stesso telefono o al
salvataggio successivo. L'errore tiene un solo MAC: con più telefoni che falliscono, l'avviso
è solo sull'ultimo. Cancellato il template, il telefono riceve di nuovo il file generato,
identico byte per byte a quello di prima.

**Anteprima e segreti.** L'anteprima (`POST …/preview`, per il profilo d'esempio o per un
telefono) rende con il profilo già mascherato: `{{ lines[0].password }}` mostra `********`, il
token `<token>`. La sorgente può contenere segreti scritti a mano (per esempio la password di
amministrazione del telefono): si legge solo con `Phones: Scrittura` (con `Lettura` solo
l'elenco), non va mai nei log né nell'audit, ed è nel backup cifrato (`phone_file_templates`).
Per lo stesso motivo l'anteprima del telefono (`GET /{slug}/phones/{mac}/preview`, la pagina e
la TUI) applica il template solo con `Phones: Scrittura`; con `Lettura` mostra il file generato
e la nota «File personalizzato attivo: l'anteprima con il template richiede il permesso
Scrittura sui telefoni».
La TUI mostra elenco, sorgente in sola lettura e anteprima, ma non modifica il testo.

### Firmware

L'amministratore di piattaforma tiene una **libreria dei firmware** (pagina «Firmware» di
piattaforma, `/platform/admin/firmware`, o REST `/platform/firmware`); i file stanno in
`/var/lib/yggdrasil/firmware` (`0700`, dell'utente di servizio), uno per SHA-256
(`<sha256>.bin`, `0600`). Limiti: 512 MiB per file, 8 GiB per la libreria, almeno 1 GiB libero
dopo il caricamento (altrimenti 507), un caricamento alla volta. Caricamento con `curl`, il
file come corpo grezzo e i dati nella query (`models` separati da virgola, `sha256` facoltativo
ma consigliato: se non corrisponde, 422 e niente resta sul disco):

```bash
curl --fail -X POST -H "Cookie: ygg_platform_session=…" \
  --http1.1 -H 'Content-Type: application/octet-stream' -H 'Expect: 100-continue' \
  --data-binary @T54W-96.86.0.70.rom \
  "https://pbx.example.org/platform/firmware?vendor=yealink&models=T54W,T57W&version=96.86.0.70&file_name=T54W-96.86.0.70.rom&sha256=$(sha256sum T54W-96.86.0.70.rom | cut -d' ' -f1)"
```

Il servizio rifiuta prima di leggere il corpo (parametri 422, oltre il limite 413, un altro
caricamento in corso 409, versione già presente 422, libreria piena 409, spazio 507) e non lo
scarica: in HTTP/1.1 con `Expect: 100-continue` curl aspetta la risposta prima di inviare il
file e mostra il codice; senza (o in HTTP/2, dove curl non aspetta il 100), la connessione o lo
stream si chiudono mentre curl sta ancora inviando e spesso si vede solo un errore di rete
(codice 000). Lo stesso controllo senza corpo è `POST
/platform/firmware/check?<stessa query>&size=<byte>` (204 o lo stesso codice e testo): la
pagina «Firmware» lo chiama prima di inviare il file, dopo aver controllato la dimensione.

Dietro un reverse proxy serve un limite del corpo adeguato sulla rotta `/platform/firmware`:
per nginx `client_max_body_size 600m;` (il default di 1 MiB rifiuta ogni firmware con 413),
per Caddy `request_body { max_size 600MB }`, per Apache `LimitRequestBody 629145600`. Il file
già presente è un 409; la stessa versione per lo stesso modello un 422.

**Quale firmware riceve un telefono.** La piattaforma sceglie un **predefinito** per modello
(`PUT /platform/firmware/defaults/{vendor}/{model}`); ogni tenant può seguirlo («Come la
piattaforma», `{"type": "platform"}`), spegnerlo per quel modello («Non gestire»,
`{"type": "off"}`) o scegliere un'altra versione della libreria
(`{"type": "version", "version": …}`), con la scheda «Firmware» della pagina «Telefoni» o
`PUT /{slug}/firmware/{vendor}/{model}`. Con un firmware effettivo il file del telefono porta
l'indirizzo `<public_url>/_prov/<token>/fw-<short_id>-<file_name>`:

| Produttore | Nel file |
|---|---|
| Yealink | `static.firmware.url` nel `<mac>.cfg` |
| Snom | `update_policy` `auto_update` e `firmware_status` verso `snom<modello>-firmware.htm` (che riceve 404 senza firmware effettivo) |
| Grandstream | `P192` (cartella), `P232` (`fw-<short_id>-`), `P233` vuoto, `P238` = 1, `P6767` = 2 in HTTPS; il telefono chiede `fw-<short_id>-<nome fisso del modello>` |
| Poly | `APP_FILE_PATH` relativo nel master `<mac>.cfg` (senza token) e `APP_FILE_PATH_<modello>` nel master comune |
| Gigaset | blocco `<firmware><file version=… url=…/></firmware>` nel `<MAC>.xml` (**[ASSUNZIONE]**) |
| Fanvil | nessuno: il formato `sysConf` non ha una chiave documentata; la libreria rifiuta i firmware Fanvil (422) e la pagina dice di aggiornarli dalla pagina web del telefono |

Il firmware si scarica solo con il token del tenant e solo se è effettivo per almeno un modello
di quel tenant (altrimenti 404 senza evento); un token inventato è un 404 con l'evento
`prov_scan`, come per i file. Sempre 200 con il corpo intero (`Range` ignorato, nessun 304),
`ETag` con lo SHA-256, al massimo 16 scaricamenti insieme (oltre, 503 con `Retry-After: 120`).
Yealink non ha una chiave di confronto: se il telefono riscaricasse il file a ogni controllo lo
riceverebbe intero ogni volta; con l'hardware non è stato provato (limite dichiarato).

**Stato.** Il dettaglio del telefono dice la versione desiderata e da dove viene (`platform`,
`tenant`, `off`), quella letta dallo User-Agent dell'ultimo scaricamento e lo stato
(`aggiornato`, `da_aggiornare`, `sconosciuto`); l'avviso `firmware_mancante` se la versione
desiderata non è più nella libreria. Lo User-Agent lo sceglie il client: è un'indicazione,
non una prova.

**Cancellazione.** Un firmware usato da un predefinito o dalla scelta di un tenant non si
cancella: 409 `{"in_use_by": ["piattaforma yealink/T54W", "tenant acme (yealink/T54W)"]}`.

**Backup.** La libreria non è nel backup: né la collezione `firmware` né la cartella (i file
sono grandi e si riscaricano dal produttore). Dopo un ripristino su una macchina nuova i
predefiniti e le scelte dei tenant restano, i firmware vanno ricaricati: finché mancano i
telefoni non ricevono l'indirizzo e la pagina mostra `firmware_mancante`.

### Audit, permessi, `check-security`

Audit del tenant: `phone_file.set`, `phone_file.delete`, `firmware.choice`; di piattaforma:
`firmware.upload`, `firmware.update`, `firmware.delete`, `firmware.default`; mai la sorgente di
un template. Tutto nel modulo `Phones` (seed invariato): `Lettura` vede elenco dei template,
firmware effettivo e anteprime dei telefoni; `Scrittura` legge e scrive la sorgente, fa
l'anteprima dei template e sceglie i firmware. La libreria è solo della piattaforma.
`check-security` ha il controllo 15 «Firmware», solo avvisi: cartella con un modo diverso da
`0700` o di un altro proprietario, voce senza file o file senza voce, libreria oltre l'80%.
Migrazioni: telefonia 15 (nessun indice), controllo `yggdrasil-firmware` v1 (indice unico
`short_id`, indice `vendor`).

## TFTP e guida DHCP (Fase 3, pezzo 5)

Per i telefoni che scaricano la configurazione solo con il TFTP, o che il DHCP indirizza a un
server TFTP, il servizio ha un **server TFTP integrato in sola lettura** (RFC 1350, con le
opzioni `blksize`, `tsize` e `timeout`; `netascii` si serve come `octet`: tftp-hpa lo chiede di
default e senza questa regola non scarica nulla). Serve gli stessi file e con le stesse regole
del provisioning in HTTPS: `<token>/<file>` (anche con un `/` iniziale, e la forma Snom
`<token>/snom<tipo>/snom<tipo>-firmware.htm`), file con MAC, file comuni e firmware.

### Accenderlo

È **spento di default**, sulla pagina «Provisioning» della piattaforma, scheda «TFTP» (o con
`PUT /platform/tftp` `{"enabled": true, "port": 6969}`, o dalla TUI): la porta è 6969 (da 1024 a
65535, mai 5060 e 5061) e il servizio non ha nessun privilegio. Una porta occupata non ferma il
servizio: lo stato mostra l'errore, il controllo 17 di `check-security` dà errore e il server
riprova ogni minuto. Il documento `tftp` sta in `platform_config` (migrazione 17) e il backup lo
contiene.

### La porta 69 e il firewall

I telefoni parlano alla 69, che il servizio non apre mai. Il reindirizzamento lo scrive
l'amministratore dell'host (il pannello mostra la stessa guida):

```sh
# nftables (tabella propria, la tabella nat di Docker è di iptables-nft)
nft add table inet ygg_tftp
nft add chain inet ygg_tftp prerouting '{ type nat hook prerouting priority dstnat; }'
nft add rule inet ygg_tftp prerouting udp dport 69 redirect to :6969
# iptables
iptables -t nat -A PREROUTING -p udp --dport 69 -j REDIRECT --to-ports 6969
```

Il server risponde da una porta effimera e i client la accettano: `nf_conntrack_tftp` non serve
(provato con tftp-hpa, curl, busybox e python3). Apri nel firewall dell'host la porta TFTP (e la
69 reindirizzata) **solo verso la LAN dei telefoni**.

### Limiti e sicurezza

- **Solo reti fidate** (pagina «Sicurezza»), sempre: da un IP non fidato un RRQ non riceve
  nessuna risposta e conta in `refused_untrusted`. Gli host dei trunk non contano come fidati.
  Dalle reti fidate un token o un MAC sconosciuti producono ERROR 1 e gli eventi `prov_scan`
  «ignorato perché fidato»; le «reti» del tenant valgono come per l'HTTPS.
- **Il token viaggia in chiaro nella LAN**, come nell'opzione 66 del DHCP. Un file con password
  si serve solo se il MAC è registrato. Chi non si fida della rete lascia il TFTP spento e usa
  l'HTTPS.
- **Nessuna configurazione cifrata in TFTP**: un interno con cifratura `preferita` o
  `obbligatoria` (e un telefono su TLS) riceve ERROR 2 «Access violation», il telefono mostra
  l'avviso `cifrato_rifiutato_in_chiaro` e il controllo 17 avvisa. Questi telefoni usano
  l'HTTPS.
- **Sola lettura**: WRQ riceve ERROR 2; un pacchetto da un altro TID riceve ERROR 5 senza
  toccare il trasferimento. Tetti: 64 trasferimenti insieme, 4 per IP (ERROR 0 oltre), il
  semaforo dei firmware (16) è condiviso con l'HTTP, 30 minuti per trasferimento, 1 MiB in
  memoria per un file (i firmware vanno in streaming dal disco).
- **Host con più indirizzi**: la risposta esce dall'indirizzo scelto dal routing; se è diverso
  da quello a cui il telefono ha scritto, il telefono la scarta. Limite dichiarato (la
  correzione con `IP_PKTINFO` è nel backlog).
- `last_fetch` del telefono porta `scheme = "tftp"` (all'ACK dell'ultimo blocco) e il log mostra
  il percorso come `***/<file>`; il token non compare mai in log, eventi, audit e backup.
- Audit di piattaforma `tftp.settings.set` (soggetto «acceso, porta N» o «spento»), mai il
  token. Nessun `Service` nuovo nell'accesso per servizio.

### Guida DHCP

Nella scheda «Impostazioni» della pagina «Telefoni» (Card «Rete locale», dati di
`GET /{slug}/provisioning`: `tftp_url` e `dhcp`) e nella TUI: i valori per ogni produttore, con
il token mascherato a chi ha solo `Phones: Lettura`. Le righe senza conferma della
documentazione del produttore portano il badge «Da verificare» (`assumption`).

| Opzione | Produttori | Valore |
|---|---|---|
| 66 | Snom | URL HTTPS del tenant (`https://…/_prov/<token>/`) |
| 66 | Yealink, Poly, Fanvil | URL HTTPS del tenant (`assumption`) |
| 66 (TFTP acceso) | Yealink, Snom, Poly, Fanvil | `tftp://host:porta/<token>/` (`assumption`) |
| 66 (TFTP acceso) | Grandstream | `host/<token>` (senza schema è TFTP), con la 69 reindirizzata |
| 160 | Poly (e Grandstream in alternativa) | URL HTTPS del tenant |
| 43 | — | solo un esempio della forma TLV (`codice(1) lunghezza(1) valore`) |

Una 66 dentro la 43 vince su quella diretta per Snom; per Poly la 160 vince sulla 66.

```sh
# ISC dhcpd
option tftp-server-name "https://pbx.azienda.it/_prov/<token>/";      # opzione 66
option option-160 code 160 = text;
option option-160 "https://pbx.azienda.it/_prov/<token>/";             # Poly
# Kea (dhcp4): in "option-data"
#   { "code": 66, "data": "https://pbx.azienda.it/_prov/<token>/" }
#   { "code": 160, "data": "https://pbx.azienda.it/_prov/<token>/" }
# dnsmasq
dhcp-option=66,"https://pbx.azienda.it/_prov/<token>/"
dhcp-option=160,"https://pbx.azienda.it/_prov/<token>/"
# MikroTik
/ip dhcp-server option add name=prov66 code=66 value="'https://pbx.azienda.it/_prov/<token>/'"
/ip dhcp-server option add name=prov160 code=160 value="'https://pbx.azienda.it/_prov/<token>/'"
/ip dhcp-server network set [find] dhcp-option=prov66,prov160
```

### Plug-and-Play (SIP multicast): rinviato alla Fase 11

Non è nel pezzo. Le prove preliminari (`docs/progress/tasks/2026-12-07-prova-tftp-pnp.md`, §2)
mostrano che Asterisk lega `0.0.0.0:5060` senza `SO_REUSEADDR` né `SO_REUSEPORT` e che
`res_pjsip` non ha un'opzione per attivarli: nessun altro processo può unirsi al gruppo
`224.0.1.75:5060`; inoltre Asterisk risponde 401 a ogni SUBSCRIBE `ua-profile`, con due eventi di
`security.log`. L'unica strada senza patch è legare Asterisk a un indirizzo unicast per interfaccia
(cambia `asterisk_config`). Fino ad allora: DHCP (opzioni 66 e 160) o l'URL scritto a mano.

## Contatti personali (Fase 3, pezzo 7)

Spec `docs/superpowers/specs/2026-12-07-phase3-personal-contacts-design.md`. Migrazione del
tenant 19 (indici di `personal_contacts` e indice unico parziale `user_id` su `extensions`); il
seed delle ACL resta alla versione 8 e `check-security` non cambia (17 controlli).

- **Chi li vede.** Ogni utente autenticato del tenant, anche senza ruoli, ha i propri contatti
  (stessi campi, ricerca e CSV della rubrica condivisa) nella pagina «I miei contatti»
  (`/{t}/admin/me/contacts`, gruppo «Personale» della barra) e nella v1 (`/api/v1/me/contacts…`
  e `/api/v1/me/settings`, solo con la sessione, dal pezzo 2 della Fase 4). Un utente senza `Stato: Lettura` atterra lì dopo il login. Il
  proprietario viene solo dalla sessione: nessun parametro, campo o colonna del CSV ne indica un
  altro, e un id altrui dà lo stesso 404 di un id inesistente. Nessun permesso apre i contatti
  altrui, nemmeno per `tenant-admin`, `privacy-admin` o il breakglass.
- **Cosa vede l'amministratore.** Né la rubrica condivisa (elenco, ricerca, esportazione,
  `lookup`), né il registro chiamate, né le chiamate attive, né la TUI mostrano contatti
  personali. L'audit ha solo azioni, id e conteggi (`personal_contact.create`, `.update`,
  `.delete`, `personal_contacts.delete`, `.delete_all`, `.import`, `.export`, `.purge`,
  `personal_settings.update`, `extension.user_link`, `extension.user_unlink`), mai nomi,
  numeri, email o note; anteprima e `lookup` non lo scrivono.
- **Legame con l'interno.** Lo imposta l'amministratore con `Extensions: Scrittura`
  (`PUT /{t}/extensions/{n}/user` con `{"user_id": "<id>" | null}`, elenco da
  `GET /{t}/extensions/linkable-users`, campo «Utente collegato» nel form dell'interno del
  pannello e della TUI). Uno a uno: utente già legato altrove o interno già legato a un altro
  utente danno 409 e il legame esistente resta; utente inesistente e postazione condivisa 422.
  L'utente non può legarsi da solo. Ogni legame e scollegamento rigenera la configurazione.
- **Ordine dei nomi.** Per una chiamata in entrata la cui destinazione è un interno legato: il
  contatto personale dell'utente (se la sua scelta «Usa i miei contatti per il nome del
  chiamante» è accesa), poi la rubrica condivisa, poi il nome del provider; l'opzione del tenant
  (sempre, se manca, mai) vale per entrambe le fonti. Il `Gosub` verso
  `tenant-{slug}-cnam` sta in ogni ramo di destinazione della rotta, dopo le regole d'orario:
  una sola `CURL()` per chiamata, con la destinazione vera. Il context esiste con almeno un
  contatto condiviso o un interno legato; i contatti personali non cambiano mai
  `extensions.conf`. Nel registro chiamate resta il nome condiviso o quello del provider.
- **Cancellazione e pulizia.** «Cancella tutti i miei contatti» per l'utente. I contatti, la
  scelta e il legame di un utente tolto da `users` si cancellano all'avvio del servizio e ogni
  notte (audit `personal_contacts.purge`, attore `sistema`); nel frattempo un legame orfano non
  dà nomi. Un interno cancellato porta via il legame, non i contatti.
- **Backup.** `personal_contacts` e `personal_settings` sono nel backup cifrato del tenant; il
  ripristino riporta contatti e legami allo stesso istante.
- **Limiti.** 2000 contatti per utente; importazione fino a 1 MiB (413) e 2000 righe (422). Il
  nome personale si cerca solo se la destinazione della rotta (o della regola d'orario) è un
  interno: ring group, code, IVR e le altre destinazioni usano la rubrica condivisa. Il nome
  segue la chiamata: arriva a tutti i telefoni che squillano per l'interno legato (cellulare,
  follow-me, filtro segretaria, trasferimenti), al `.txt` della segreteria e al `From` della
  gamba verso il cellulare. Chi gestisce il server, MongoDB o la chiave dei backup legge tutto.
  Gli utenti oltre al primo si creano ancora in MongoDB (la gestione utenti non esiste).

## Rubrica sui telefoni (Fase 3, pezzo 8)

Spec `docs/superpowers/specs/2026-12-07-phase3-phone-directory-design.md`, prove preliminari
sulla documentazione dei produttori `docs/progress/tasks/2026-12-07-prova-directory.md` (con gli
esempi in `crates/yggdrasil-telephony/tests/fixtures/directory/`). Migrazione del tenant 20 (`up`
senza scritture; `down` toglie `last_directory`, `last_personal`, le impostazioni, la scelta
personale e i tasti `directory`); il seed delle ACL resta alla versione 8, `check-security` non
cambia (17 controlli) e nessuna porta nuova.

I telefoni scaricano la rubrica dallo stesso server di provisioning, con lo stesso token e lo
stesso MAC della configurazione: tre elenchi, **interni** (per numero, postazioni comprese),
**rubrica** (la rubrica condivisa del pezzo 6) e **personali** (i contatti personali dell'utente
legato alla linea 1 del telefono, pezzo 7).

### Accenderla

Pagina «Provisioning», scheda «Impostazioni», card «Rubrica sui telefoni» (`Phones: Scrittura`),
oppure `PUT /{t}/provisioning/directory` (lettura con `GET`, `Phones: Lettura`; il token
nell'URL d'esempio `json_url_example` solo per `Scrittura`, altrimenti `<token>`), oppure la TUI
(schermata «Provisioning», operazioni `directory_settings_get` e `directory_settings_set`).
Documento `provisioning/_id: "directory"` del tenant, che un `PUT /{t}/provisioning` non azzera:

| Campo | Predefinito | Regole |
|---|---|---|
| `enabled` | `false` | directory servita e URL nei file generati |
| `extensions`, `shared`, `personal` | `true` | elenchi interni, rubrica e personali; accesa con tutti spenti: 422 «Scegli almeno un elenco» |
| `max_entries` | 1000 | da 50 a 5000 |
| `refresh_min` | 60 | da 15 a 1440: ogni quanti minuti i telefoni che lo permettono la riscaricano |
| `outside_prefix` | `""` | da 0 a 4 cifre davanti ai soli numeri esterni (per i centralini in cui si compone `0` per uscire) |

**Spenta di predefinito**: accenderla cambia i file di configurazione di tutti i telefoni dal
loro scaricamento successivo e, sugli Snom, sostituisce la rubrica locale del telefono con il
tbook (la card lo dice con un Alert). Con la directory spenta ogni file generato resta identico
byte per byte a prima. Audit `provisioning.directory.set` (attiva o spenta e i campi cambiati).

### URL e formati per produttore

Base `{public_url}/_prov/{token}` (l'URL di provisioning, quindi il token attuale e, durante la
grazia, il precedente); `{mac}` sono le 12 cifre esadecimali (maiuscole accettate); `{elenco}` è
`interni`, `rubrica` o `personali`. La card mostra la tabella dei formati con l'URL d'esempio.

| Produttore | URL | Contenuto | Nel file di configurazione |
|---|---|---|---|
| Yealink (fissi e DECT W) | `…/dir/{mac}/yealink-{elenco}.xml` | un elenco, `YealinkIPPhoneDirectory` con un `Telephone label="…"` per numero | `remote_phonebook.data.N.url` e `.name` per elenco acceso (indici consecutivi da 1, ordine interni, rubrica, «I miei contatti»), `features.remote_phonebook.enable = 0` (nessuna ricerca del nome a ogni chiamata), `features.remote_phonebook.flash_time = max(3600, refresh_min × 60)` |
| Snom (tbook) | `…/dir/{mac}/snom-tbook.xml` | i tre elenchi uniti, un `item` per numero (`number_type` `business`, `mobile`, `home`, `fax`) | `<setting-files>` con il file |
| Snom (minibrowser) | `…/dir/{mac}/snom-menu.xml`, `…/snom-dir-{elenco}.xml?q=&page=`, `…/snom-search-{elenco}.xml` | menu, un elenco a pagine di 20 con «Avanti», maschera di ricerca (`InputToken` `__X__`) | `dkey_directory` = `url …/snom-menu.xml` |
| Grandstream (GRP e GXP) | `…/dir/{mac}/phonebook.xml` (il nome lo aggiunge il telefono) | i tre elenchi uniti, `AddressBook` con un gruppo per elenco e numeri `Work`, `Mobile`, `Home`, `Fax`, `Other` | `P330` 3 (HTTPS) o 1 (HTTP), `P331` cartella senza schema, `P332` = `min(720, max(5, refresh_min))`, `P8462` 0 e `P333` 1 (sostituisci a ogni caricamento) |
| Fanvil (X-U) | `…/dir/{mac}/fanvil.xml` | i tre elenchi uniti, `FanvilIPPhoneDirectory` | **nessuna chiave**: l'URL si inserisce a mano in «Remote Phonebook» dalla pagina web del telefono (il file di configurazione non cambia) |
| Poly (VVX ed Edge E) | `…/_prov/{token}/{mac}-directory.xml` (nome chiesto dal telefono, accanto alla configurazione) | i tre elenchi uniti, `item_list` con un `item` per numero, mai due volte lo stesso numero | `feature.directory.enabled="1"`, `dir.local.readonly="1"`, `dir.local.contacts.maxNum="500"`; il telefono la riscarica alla risincronizzazione; un `PUT` riceve 405 |
| JSON (tutti i telefoni) | `…/dir/{mac}/directory.json?list=&q=&page=` | un elenco o `tutte` (predefinito), pagine di 200 | nessuna |

- Un formato si serve solo ai telefoni del suo produttore (il JSON a ogni telefono in
  inventario); nome sbagliato, produttore sbagliato, elenco spento, directory spenta: 404 senza
  evento, con lo stesso corpo. Nessuna directory senza MAC: `000000000000-directory.xml` è 404.
- Parametri: `q` fino a 100 caratteri (oltre: elenco vuoto, 200), `page` da 0 a 999 (oltre o
  malformato: 404), gli altri ignorati. Il server accetta `q` sia codificato sia grezzo.
- Gli Yealink non fanno ricerche remote (il `q` si ignora: cercano nell'elenco scaricato); la
  ricerca remota c'è nel minibrowser Snom e nel JSON. Semantica della rubrica condivisa: parole
  tutte presenti, confronto senza accenti né maiuscole, e per le parole con almeno 3 cifre anche
  sulle cifre dei numeri; al massimo 50 risultati per elenco.
- Gigaset non ha formato (nessuna rubrica remota dal centralino), né c'è un server LDAP.

Schema del JSON (`application/json; charset=utf-8`; `version` cresce solo con modifiche
incompatibili; nessun campo `email`, `notes` o id):

```json
{
  "version": 1,
  "list": "tutte",
  "page": 0,
  "page_size": 200,
  "total": 3,
  "truncated": false,
  "entries": [
    {"list": "interni", "name": "Mario Rossi", "first_name": "", "last_name": "", "company": "",
     "numbers": [{"type": "interno", "dial": "101"}]},
    {"list": "rubrica", "name": "Studio Bianchi", "first_name": "", "last_name": "Bianchi",
     "company": "Studio Bianchi",
     "numbers": [{"type": "ufficio", "dial": "027654321"}, {"type": "cellulare", "dial": "3331234567"}]}
  ]
}
```

`list` della voce: `interni`, `rubrica`, `personali`; `type` del numero: `interno`, `ufficio`,
`cellulare`, `casa`, `fax`, `altro`; `total` conta le voci dopo il limite e la ricerca,
`truncated` dice se il limite ha tagliato qualcosa. `name` ha al massimo 64 caratteri, senza
caratteri di controllo; una voce senza numeri componibili non esce.

**Numero da comporre** (`dial`): gli interni come sono; un numero del Paese del tenant in forma
nazionale, sole cifre (`+39 02 7654321` → `027654321`); un altro numero internazionale con `00`
(`+33 1 23456789` → `0033123456789`); un numero breve con le sue cifre; poi `outside_prefix`
davanti ai soli numeri esterni. Il motivo: i pattern delle rotte in uscita non ammettono `+`.

### Risposte, limiti e accesso registrato

- `Content-Type` del formato, `X-Content-Type-Options: nosniff`, `Cache-Control: private,
  no-cache`, `ETag` (16 cifre esadecimali del SHA-256 del corpo): con `If-None-Match` uguale 304
  senza corpo. Nessuna cache lato server: ogni scaricamento costruisce il corpo.
- **Limite di voci**: il minore fra `max_entries` e il tetto del produttore (Yealink, Snom tbook e
  Grandstream 1000, Fanvil e Poly 500); per elenco negli URL a un elenco, sul totale nei file
  uniti, riempito nell'ordine interni, personali, rubrica (la rubrica grande è la prima a perdere
  voci). Sugli Snom il tetto conta gli `item`, cioè i numeri.
- **Risorse**: al massimo 8 costruzioni contemporanee per processo (attesa fino a 3 s, poi 503
  `Retry-After: 5`) e 120 richieste al minuto per telefono (429): senza eventi né blocchi.
- Le risposte negative seguono le regole della configurazione: token sconosciuto con l'evento
  `prov_scan` e il limitatore, MAC non in inventario fra gli sconosciuti, reti del tenant con
  `last_refused`. Una richiesta in HTTP in chiaro passa solo dalle reti fidate con
  `allow_plain_http`; un telefono il cui profilo vuole il canale sicuro (pezzo 4) che chiede la
  directory in HTTP riceve 403 `SECURE_CONFIG_REFUSED`. Via TFTP la directory non esce mai
  (ERROR 1 «File not found», senza evento).
- **Accesso registrato**: `last_directory` sul telefono (`at`, `ip`, `format`, `scheme`,
  `entries` degli elenchi interni e rubrica, `truncated`, `search` senza il testo, `unchanged`
  per un 304), scritto al più una volta al minuto per telefono salvo IP o formato cambiati;
  `GET /{t}/phones/{mac}` lo mostra con `directory.formats` (URL con `<token>`) e la pagina del
  telefono nel riquadro «Rubrica» (Badge «Tagliata», «Ricerca», «Invariata»); `GET /{t}/phones`
  ha `last_directory_at`. Nessun audit per gli scaricamenti. Avvisi nuovi del telefono:
  `rubrica_tagliata` (l'ultimo scaricamento era tagliato) e `rubrica_mai_scaricata` (directory
  accesa, configurazione scaricata dopo l'accensione ma mai la directory: firmware senza quel
  formato o URL bloccato).
- **Log**: il percorso si scrive mascherato e senza query (`/_prov/***/dir/<mac>/<name>`); mai
  nomi, numeri, testo cercato o token.

### Contatti personali sul telefono

L'elenco «personali» di un telefono contiene i contatti dell'utente U solo se valgono tutte le
condizioni: il tenant li ammette (`personal: true`); la linea 1 del telefono è un interno che
non è una postazione condivisa; l'interno è legato a U (pezzo 7); U ha acceso «Mostra i miei
contatti sul telefono» nella pagina «I miei contatti» (`PATCH /api/v1/me/settings` con
`phone_directory`, spenta di predefinito; audit `personal_settings.update` senza contenuti); la
richiesta arriva in HTTPS. Senza la prima l'elenco non esiste (404 e nessuna riga nei file);
senza un'altra è vuoto, senza dire quale manca.

- La riga «I miei contatti» nei file (Yealink, menu Snom) c'è se l'interno della linea 1 è legato
  e il tenant ammette i personali, anche con la scelta spenta: accendere o spegnere la scelta non
  cambia il file di configurazione; con la scelta spenta l'elenco arriva vuoto.
- **Postazioni**: mai contatti personali, nemmeno con un occupante legato, perché il telefono
  tiene la rubrica in memoria fino al caricamento successivo e l'occupante seguente vedrebbe i
  contatti del precedente. Le linee 2…N di un telefono non portano mai contatti personali.
- **Solo HTTPS**: in HTTP in chiaro l'elenco è vuoto; con un `public_url` `http://` la card
  avvisa «I contatti personali arrivano solo in HTTPS».
- **Ultimo scaricamento visibile all'utente**: `GET /api/v1/me/settings` ha `phone_directory` e
  `phone_directory_last` (`{at, ip}` o `null`), che la pagina «I miei contatti» mostra sotto la
  scelta: l'utente vede se i suoi contatti sono stati scaricati da un IP che non conosce. Il
  dato (`last_personal`) non esce dalla v1, dalla REST e dalle pagine dei telefoni: chi amministra i
  telefoni vede che un telefono scarica la directory, non se porta contatti personali.
- **Limite dichiarato**: chi ha il token del tenant e il MAC di un telefono può chiedere quello
  che chiede il telefono, configurazione con la password SIP e directory con i personali
  concessi; fra questi c'è chi amministra i telefoni (`Phones: Scrittura` vede l'URL con il
  token) e chi è nella LAN fidata se il token passa in DHCP o TFTP. Difese: scelta spenta di
  predefinito, solo HTTPS, ultimo scaricamento visibile all'utente, rotazione del token.
  L'autenticazione per telefono (mTLS) è nel backlog della Fase 11.

### Tasto «Rubrica» e template

- Tipo di tasto `directory` (`{"type": "directory"}`, etichetta predefinita «Rubrica») nei tasti
  del telefono e nei modelli dei tasti: Yealink `linekey.N.type = 22` con `xml_phonebook` verso
  l'elenco «Rubrica», Snom `fkey` `url …/snom-menu.xml`. Su Grandstream, Fanvil e Poly il tasto
  si salta con l'avviso `tasto_orfano` («tasto non disponibile su questo modello»), e così con la
  directory spenta («rubrica per i telefoni spenta»).
- Variabili dei file personalizzati (pezzo 3): `directory` (`none` con la directory spenta),
  `directory.urls.interni`, `directory.urls.rubrica`, `directory.urls.personali` (URL per elenco
  dove il formato li prevede, `none` altrimenti), `directory.url` (formato unico del produttore o
  menu Snom), `directory.json_url`, `directory.refresh_min`; `keys[].action` può valere
  `directory`. L'anteprima mostra `<token>` in ogni URL della directory, mai il token.

### Backup e assunzioni

Impostazioni, `last_directory` e scelta personale stanno in collezioni già nel backup del tenant
(`provisioning`, `phones`, `personal_settings`): il ripristino le riporta insieme a telefoni e
legami. I formati vengono dalla sola documentazione dei produttori, senza hardware: le parti
**[ASSUNZIONE]** delle prove preliminari (fra cui `label` dei numeri Yealink e tasto 22,
caricamento del tbook Snom con `setting-files` e `dkey_directory`, P-value Grandstream sui GRP,
tetto e campi Poly) vanno confermate su un telefono fisico.

## La unit (systemd)

`After=network-online.target` (con `Wants=`); fino al pezzo 3 c'era anche `mongod.service`,
tolto perché MongoDB non è più locale per forza. Dove l'attesa della rete non si conclude, il
primo avvio aspetta il suo timeout: nell'immagine `archlinux:latest` della matrice
`systemd-networkd-wait-online` è abilitato e l'interfaccia del container non è gestita da
networkd, quindi `network-online.target` arriva dopo circa 120 s ("Timeout occurred while
waiting for network connectivity"), poi il servizio parte. Una macchina Arch con networkd
abilitato e nessun collegamento configurato aspetterebbe allo stesso modo.

Opzioni di hardening attive: `NoNewPrivileges=yes`, `ProtectSystem=strict` (filesystem in sola
lettura salvo le eccezioni sotto), `ProtectHome=yes`, `PrivateTmp=yes`. `KillMode=control-group`
fa terminare Asterisk, sottoprocesso del servizio, con il servizio. `Restart=on-failure` con
`RestartSec=2`; `TimeoutStopSec=30`. Il limite di avvii non è configurato, quindi valgono i
default di systemd (5 avvii in 10 s, poi la unit resta ferma in stato `failed`): un servizio
che esce subito dopo l'avvio viene fermato dopo cinque tentativi. Fa eccezione il caso di
MongoDB non raggiungibile: il servizio esce dopo 30 s di attesa, il ciclo è di circa 32 s e il
limite non scatta mai, quindi riprova all'infinito finché MongoDB torna.

Le uniche deroghe sono le tre directory scrivibili di `ReadWritePaths`, ciascuna con il suo
motivo:

- `/var/lib/yggdrasil`: versioni di `yggdrasil` (`versions/`) e symlink `current`, per il
  self-update di ADR-0004; in `asterisk/` il tarball di Asterisk scaricato, le versioni di
  Asterisk installate e i dati di Asterisk;
- `/etc/yggdrasil/asterisk`: configurazione di Asterisk generata dal servizio;
- `/var/log/yggdrasil`: file di log (anche `asterisk.log`).

In più `RuntimeDirectory=yggdrasil` (`RuntimeDirectoryMode=0750`): systemd crea
`/run/yggdrasil`, di `yggdrasil:yggdrasil`, a ogni avvio e la rimuove allo stop; contiene il
socket della TUI (vedi "TUI di amministrazione").

`/var/lib/yggdrasil` intera è una scelta dell'utente, con la conseguenza dichiarata in
"Regola dei proprietari": un servizio compromesso può sostituire il proprio binario, che
gira comunque come `yggdrasil`. Le tre directory devono esistere prima dell'avvio (con
`ProtectSystem=strict` un percorso mancante in `ReadWritePaths` fa fallire il namespace): le
crea `install.sh`. `config.toml` e `yggdrasil.env` restano in sola lettura per il servizio,
voluto. Il test lo verifica sotto systemd reale, entrando nel mount namespace del servizio:
da root la scrittura in `/usr`, in `/etc/yggdrasil`, in `config.toml`, in `yggdrasil.env` e
in `/var/lib` fallisce; con l'utente e il gruppo del servizio la creazione e la rimozione di
un file in `versions/` e il rename di `current` riescono. Nessuna opzione ha impedito il
funzionamento: non è stato necessario allentarne alcuna.

## OpenRC

Su OpenRC (provato su Alpine) `install.sh` installa `/etc/init.d/yggdrasil` (sorgente
`yggdrasil.openrc`), un servizio sorvegliato da `supervise-daemon`, e il lanciatore
`/etc/yggdrasil/yggdrasil-openrc-launcher.sh`. Differenze rispetto a systemd, da conoscere:

- Nessun hardening equivalente a `ProtectSystem`, `ProtectHome`, `PrivateTmp`,
  `ReadWritePaths`: il servizio vede l'intero filesystem con i soli permessi dell'utente
  `yggdrasil`. A proteggere `/etc/yggdrasil`, lo script di init e il lanciatore sono
  proprietari e modi dei file. `install.sh` lo dice a fine installazione. `NoNewPrivileges`
  c'è (`no_new_privs=yes`): il test verifica `NoNewPrivs: 1` nel processo su Alpine 3.22, 3.23
  e 3.24 (OpenRC 0.62.6, 0.63, 0.63.2); una versione di OpenRC che non conosce la variabile la
  ignora, senza errori.
- Utente e gruppo `yggdrasil:yggdrasil` (`command_user`); i gruppi di root non arrivano al
  servizio (provato).
- Riavvio: `respawn_delay=2`, `respawn_max=0` (nessun limite), come `RestartSec=2` della unit.
  `supervise-daemon` riavvia dopo OGNI uscita, anche con codice 0: al termine del wizard il
  servizio riparte da solo. Con MongoDB irraggiungibile riprova all'infinito.
- Stop: `retry="TERM/30/KILL/5"` (come `TimeoutStopSec=30`). `supervise-daemon` segnala solo
  il processo principale; ciò che resta (un Asterisk che `yggdrasil` non ha potuto fermare)
  lo termina `stop_post`: TERM, fino a 5 s, poi KILL, ai processi dell'utente `yggdrasil` nel
  gruppo di processi del servizio e ai processi del cgroup `/sys/fs/cgroup/openrc.yggdrasil`,
  se esiste. Senza cgroup v2 (o con una versione di OpenRC che dà al cgroup un altro nome) è
  raggiunto solo il gruppo di processi dell'ultimo avvio: un processo uscito dal gruppo non è
  trovato dallo stop (un Asterisk lo termina comunque il lanciatore all'avvio successivo). Il
  ramo del cgroup segnala, da root, i PID elencati nel cgroup del servizio senza controllarne
  l'UID. `rc_cgroup_cleanup=yes` di OpenRC non funziona in 0.62.6 (cerca
  `/sys/fs/cgroup/yggdrasil`, mentre il cgroup si chiama `openrc.yggdrasil`): per questo lo
  script non lo usa.
- Lanciatore. Se `yggdrasil` muore senza fermare Asterisk (SIGKILL, OOM), systemd termina
  tutto il cgroup prima di riavviare; `supervise-daemon` riavvia e basta, e l'Asterisk orfano
  continuerebbe a servire chiamate con una configurazione che nessuno aggiorna. Il `command`
  del servizio è quindi il lanciatore, che gira già come utente `yggdrasil`: termina gli
  Asterisk rimasti (processi dell'utente il cui eseguibile sta sotto
  `/var/lib/yggdrasil/asterisk/`, con i symlink del percorso risolti come in
  `/proc/PID/exe`: vale anche se `/var` o `/var/lib` sono un symlink, provato a mano su
  Alpine), TERM, fino a 5 s, KILL, fino a 5 s, e poi fa `exec` di
  `yggdrasil` (stesso PID, quello sorvegliato). Se dopo il KILL ne resta uno esce con 1, e
  `supervise-daemon` riprova. Se nel `PATH` del servizio mancano `id`, `readlink` o `sleep`
  esce con 1 e lo dice, invece di avviare `yggdrasil` accanto a un orfano. Il percorso
  `/var/lib/yggdrasil/asterisk/` è scritto nel lanciatore: è il `data_dir` che il wizard
  scrive in `platform_config` (`crates/yggdrasil-server/src/setup.rs`), ma non viene letto da
  lì; se `data_dir` venisse cambiato a mano in `platform_config`, il lanciatore non
  riconoscerebbe più gli Asterisk rimasti.
- Ambiente. `/etc/yggdrasil/yggdrasil.env` è letto dallo script di init come testo, riga per
  riga (mai eseguito come shell), e le variabili passano al servizio con l'ambiente di
  `supervise-daemon`, non con i suoi argomenti: `ps` non le mostra. Vale solo la forma che
  `install.sh` scrive: `NOME="valore"` (dentro le virgolette `\` e `"` preceduti da `\`), oppure
  `NOME=valore` preso alla lettera; righe vuote e righe che iniziano con `#` sono saltate.
  Altre forme accettate da `EnvironmentFile=` di systemd (virgolette semplici, righe
  continuate, commenti in fondo alla riga, spazi attorno a `=`) possono essere lette in modo
  diverso: un file modificato a mano va tenuto in quella forma. Nomi ammessi: maiuscole,
  cifre e `_`, non una cifra all'inizio. Rifiutati, con l'avvio bloccato e un messaggio che
  non stampa il valore: `PATH`, `IFS`, `ENV`, `HOME`, `LC_ALL` e i nomi che iniziano con
  `LD_`, `RC_`, `SSD_`; inoltre le variabili della glibc `GLIBC_TUNABLES`, `GCONV_PATH`,
  `LOCPATH`, `NLSPATH`, `HOSTALIASES`, `RES_OPTIONS` e i nomi che iniziano con `MALLOC_`,
  perché lo script gira da root dentro `openrc-run` e le esporterebbe anche ai processi di root
  che avvia da lì (provato nel test con `GLIBC_TUNABLES` e `MALLOC_ARENA_MAX` su Alpine).
  `LC_ALL` è rifiutato perché lo script la imposta a `C` mentre legge il
  file (i filtri sui nomi usano intervalli come `[A-Z]`, che valgono come in ASCII solo nel
  locale C): un `LC_ALL` scritto nel file andrebbe perso in silenzio, e un errore dichiarato è
  preferibile.
- Log: stdout e stderr del servizio vanno in `/var/log/yggdrasil/openrc.out.log` e
  `openrc.err.log`, aperti da `supervise-daemon` già come utente `yggdrasil`. Nessuna
  rotazione: è a carico di chi amministra il sistema.
- `need net`: il servizio parte dopo `net`.
- Socket della TUI: `start_pre` crea `/run/yggdrasil` con `checkpath -d -m 0750 -o
  yggdrasil:yggdrasil` (e ne corregge proprietario e modo se esiste già), come
  `RuntimeDirectory=` della unit. Allo stop la directory resta; il socket lo rimuove il
  servizio uscendo, e uno rimasto da un servizio ucciso non risponde (la TUI lo tratta come
  servizio fermo, il servizio lo sostituisce all'avvio).

Provato solo su Alpine (3.22, 3.23, 3.24), in container: OpenRC su altre distribuzioni, su
una macchina vera (avvio al boot, rete reale) e senza cgroup v2 non è provato, se non a mano
per lo stop senza cgroup.

## Test di installazione

Un sistema per esecuzione:

```bash
YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub packaging/install-test.sh debian-12
```

L'argomento è un `id` di `packaging/test/systems.txt` (default `debian-12`). Tutta la matrice,
un sistema dopo l'altro, con un log per esecuzione e un riepilogo (`id modalità esito
verifiche secondi`, anche in `riepilogo.txt`); non si ferma ai fallimenti ed esce con 0 solo
se tutto è verde:

```bash
YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub packaging/install-test-matrix.sh --mode both --logs /percorso/dei/log
```

(`--mode explicit`, `rendered` oppure `both`, il default.)

Prerequisiti: `build-release.sh` e `asterisk-build/build.sh` già eseguiti, Docker, rete (i
pacchetti delle immagini di test e l'immagine di MongoDB) e una CPU con AVX (richiesta da
MongoDB). Il container del sistema usa `--privileged` perché l'init gira come PID 1 (systemd
con `--cgroupns=host` e `/sys/fs/cgroup` in lettura e scrittura; OpenRC con
`--cgroupns=private`, perché OpenRC crea il cgroup del servizio direttamente sotto
`/sys/fs/cgroup`, e con il namespace dell'host lo creerebbe nella radice dei cgroup
dell'host). È l'unico container privilegiato, con nome univoco, rimosso a fine script, su
errore e su INT/TERM insieme al container di MongoDB, ai tre container SIPp (non
privilegiati), alla rete Docker e alle immagini di test (quella del sistema e quella di SIPp,
che si ricostruisce a ogni esecuzione); ogni comando `docker` ha un `timeout`. Non viene
toccato l'host.

Requisiti d'ambiente verificati sui giri completi: su alpine (musl) l'`age` dell'host collegato
a glibc non parte («cannot execute») e il caso 8 della 16n lo vuole: serve un `age` 1.3 o più
recente statico (`CGO_ENABLED=0 go build`), indicato con `YGGDRASIL_AGE_DIR`. In un worktree
git l'archivio `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz` (ignorato da git)
va collegato da quello del checkout principale (`ln -f`), altrimenti lo script esce subito con
«artefatto mancante». Due esecuzioni possono girare insieme: container, rete e immagini hanno
il PID nel nome e non pubblicano porte.

Dopo il test nel container, se è verde, `install-test.sh` controlla `muspell` (qualunque
`E2E_SECTIONS`): `/var/lib/yggdrasil/current/muspell` risolve dentro `versions/` in un file
regolare eseguibile `yggdrasil:yggdrasil 755`, e `muspell probe` eseguito come utente
`yggdrasil` (`runuser` e `env -i`, stdout in una pipe) riceve un `init` con
`/etc/passwd` da aprire, risponde `ready` con Landlock ABI ≥ 1, `seccomp` e `no_new_privs`,
`/etc/passwd` rifiutato con `EACCES`, e muore per SIGSYS (codice 159) al `socket()` finale.
Prova il kernel dell'host, che il container `--privileged` condivide; un kernel senza Landlock
fa fallire il test.

Variabili facoltative: `YGGDRASIL_INSTALL_TEST_MODE` (sotto); `YGGDRASIL_RELEASE_VERSION`
(quale tarball); `YGGDRASIL_ARTIFACTS_DIR`, una directory da cui prendere tarball, strumento e
`.sha256` invece di `packaging/dist/` e `asterisk-build/dist/` (per esempio i file di una
release assemblata: la usa il workflow); `YGGDRASIL_INSTALL_TEST_KEEP_IMAGE=1`, che conserva
l'immagine di test con un nome fisso per riusarla fra le due modalità (la usa
`install-test-matrix.sh`, che poi la rimuove).

`E2E_SECTIONS` (facoltativa) limita il test nel container ad alcune sezioni, perché
l'esecuzione completa dura circa 45 minuti per sistema e ogni ritentativo la ripete tutta:
`E2E_SECTIONS=16r YGGDRASIL_VERIFY_KEY=... packaging/install-test.sh debian-12`. Vale un
elenco di id separati da virgole (`16c`..`16v`, `f4a`, `f4b`, `f4c`, `f4d`, `f4e`, `f4f`, `f4g`, `f4h`, `f4i`, `f4j`, `f4k`, `f4l`, `f4m`, `f4n`, `17`, `18`, `19`, `19b`, `20`, `21`; `post`
sono le ultime sei), assente o `all` esegue tutto come prima. Con un elenco girano sempre
l'installazione e le sezioni 1-16b, poi le sezioni scelte e quelle da cui dipendono (ogni
`16d`..`16v`, la `f4a`, la `f4b`, la `f4c`, la `f4d`, la `f4e`, la `f4f`, la `f4g`, la `f4h`, la `f4i`, la `f4j`, la `f4k`, la `f4l`, la `f4m` e la `f4n` vogliono la 16c, la 16p, la 16r e la 16s la 16o, la 16q la 16p, la 16f la 16d, la 16g la 16f, la 16k la 16i e la 16j, la 16l la 16i, la 16j e la 16f, la 16n la 16k, la 19b la 17; «16p (seguito)»
e «16o (fine)» girano con la 16p e la 16o); le altre stampano `SALTATA <id> (E2E_SECTIONS)` e
non eseguono i loro controlli, ma lasciano definite le funzioni e le costanti che le sezioni
successive usano. Le sezioni 17-21 girano solo se scelte. La mappa delle dipendenze è in testa
a `packaging/test/in-container-test.sh`. La suite intera resta quella che vale a fine fase.
Le dipendenze della 16f, della 16g, della 16l e della 16n sono dichiarate dal pezzo 7a: prima un
elenco come `16g` o `16l` falliva per una preparazione fatta da una sezione non scelta. Il pezzo 7b
ha aggiunto la 16k (`16i 16j`: `/root/benvenuto.wav` della 16i, `/root/sv-cdr.py` e
`/root/sv-cut-ari.py` della 16j), la 16l (`16i 16j 16f`: anche `registro_cookie`, definito nella
16f e nella 16d) e la f4h (`16c`); la mappa accetta più dipendenze per sezione. Il pezzo 8a ha aggiunto la f4i
(`16c`): rifà da sé il provisioning di piattaforma che le serve e lo riporta com'era. Il pezzo 8b ha
aggiunto la f4j (`16c`): riporta com'erano accesso, regole, impostazioni dei backup e SIP TLS. Il pezzo 9 ha aggiunto la f4k (`16c`): riporta com'erano le reti dei webhook della piattaforma, il
destinatario di prova, `/etc/hosts`, la CA di prova, le applicazioni, gli utenti, il ruolo, la rotta e l'interno
che crea. Il pezzo 10 ha aggiunto la f4l (`16c`): riporta com'erano i legami
utente-interno, i telefoni, gli utenti, il ruolo e i token che crea. Il pezzo 11 ha aggiunto la f4m
(`16c`): riporta com'erano i legami degli interni, la directory dei telefoni, i telefoni, gli
utenti, i ruoli, i contatti, i messaggi, i token e i file `/root/f4m-*` e `/var/tmp/f4m` che crea.
**La f4m si prova con `E2E_SECTIONS=f4a,f4m`** (o con un elenco più lungo che la contiene): da sola,
subito dopo il riavvio dell'install-test, il ricaricamento dopo la creazione degli interni può
correre col riavvio e fallire. La f4m dipende dalla f4a solo per i controlli dei moduli (24); non
c'è un giro doppio della f4m di fila, perché `e2e_select` deduplica gli id.
Il pezzo 12a ha aggiunto la f4n (`16c`): riporta com'erano i legami degli interni, i telefoni, gli
utenti, i ruoli, il ring group, i campi `webrtc` e i file `/root/f4n-*` e `/var/tmp/f4n` che crea.
**La f4n si prova con `E2E_SECTIONS=f4a,f4n`** (o con un elenco più lungo che la contiene), per la
stessa ragione della f4m: da sola, subito dopo il riavvio dell'install-test, il ricaricamento dopo
gli interni può correre col riavvio. Anche la f4n non si rilancia di fila (id deduplicati).

Il pezzo 12b ha aggiunto alla f4n i casi **15-17**, che stanno **prima della pulizia del caso 14**
e preparano da sé il loro stato (numerazione fuori ordine nel file): il 15 prova `/webphone/`
(JsSIP con `text/javascript; charset=utf-8`, `nosniff` e SHA-256 uguale a quello di
`/artifacts/webphone-SHA256SUMS`, copia che `install-test.sh` fa da
`crates/yggdrasil-ui/assets/webphone/SHA256SUMS` e che è fra i file obbligatori; `webphone.js`;
con «solo fidate» da `$PBX_IP` gli asset si servono ma la pagina dà 403); il 16 prova
`ui_webrtc_config` (`Ok` con `ws_path`, `user`, `extension`, `register_expires`; nessuna password di
`/root/f4n-pw-*` né campo password o realm, con la password nuova diversa dalla precedente;
`NotEnabled` per anna, `NoExtension` per luca, `NotSecure` da `$PBX_IP`); il 17 prova la pagina
«Il mio telefono» di mario (`data-name="WebPhoneCard"` e `PhoneBar` nel markup, nessun `<audio`,
nessun `/webphone/` nel markup). «Solo fidate» e `NotSecure` si provano da `$PBX_IP` perché il
loopback è sempre fidato e sicuro.

Dal pezzo 7a della Fase 4 la configurazione del tenant (interni, postazioni, trunk, rotte,
classi, orari, impostazioni) si fa solo dalla v1. Le sezioni che la toccavano con la REST di
prima (il preambolo, 16c-16v salvo la 16f, f4a-f4f, e le funzioni dell'intestazione come
`skip_prepare`, `ca_phone`, `vk_smtp_test`, `pc_link`) chiamano ora `/api/v1/…` in JSON con la
sessione (aiuto `v1`, diagnostica con `v1_show` e i segreti oscurati); `api` resta solo per le
sei rotte interne del pannello (sotto). Regole della conversione: un `PUT …/options` diventa un `PATCH`
dell'interno con `class_of_service`, `max_devices`, `mobile_number` e `hot_desk` sempre
presenti (la REST li azzerava se assenti); il `PUT` di un interno o di una rotta in uscita
diventa un `PATCH` con i campi che il form toglieva scritti come `null` o predefiniti; i trunk si
modificano senza password; gli elenchi si leggono con `?limit=200` da `items`; i `DELETE`
vogliono 204, le validazioni 422, i conflitti d'uso 409 `in_use` con `error.users`. Nessuna
sezione ha perso `check`: dieci in più, dai cicli di pulizia divisi fra v1 e `api` nella 16i,
16j, 16k e 16l.

Dal pezzo 7b la stessa conversione vale per le applicazioni di chiamata e le code: 16d (nessuna
chiamata, solo pagine del pannello), 16f, 16i, 16j, 16k, 16l, 16n, 16p, 16u, f4d e f4f, più il
filtro dei prefissi del confronto esatto delle rotte in f4a (i nove prefissi di 7b) e in f4g
(escluse `/api/v1/extensions/*/voicemail` e `/api/v1/settings/recordings*`, che sono di 7b).
Regole: i form diventano JSON (le code con `members` come lista), ogni `PUT` che sostituiva
diventa un `PATCH` con tutti i campi che il corpo mandava, anche quelli che per assenza
prendevano il predefinito; il multipart dell'audio diventa `POST /api/v1/sounds` (aiuto
`ca_upload`) più `PUT …/file` con il file grezzo (aiuto `v1_file`); i messaggi vocali si
indicano per `id` (`vk_rows` ordina da sé per `(folder, received_at, id)`); gli elenchi hanno
`items` e `next_cursor` e le date sono RFC 3339 (aiuto `rfc3339_ms` per confrontare gli
`updated_at`); l'anteprima della conservazione delle registrazioni è
`GET …/retention-preview`; i comandi e i `DELETE` vogliono 204, `announce_sound: null` toglie
l'avviso. Restano sul pannello, con il cookie, solo le cinque chiamate della 16l che ascoltano e
scaricano registrazioni. Il conteggio dei `check` per sezione non cambia; alcuni controlli
sono più stretti (204 invece di «204 o 200»). La 16k e la 16l vogliono la 16j, e la 16l la 16f,
per preparazioni che le sezioni non dichiaravano.

Dal pezzo 8a la stessa conversione vale per telefoni, provisioning e firmware: 16o, 16p, 16q,
16r, 16s e 16v, più il filtro dei prefissi del confronto esatto delle rotte in f4a (i nove
prefissi di 8a: `/api/v1/phones`, `phone-models`, `phone-templates`, `phone-files`,
`provisioning`, `firmware`, `platform/provisioning`, `platform/tftp`, `platform/firmware`).
Regole: ogni `PUT` che sostituiva (telefono, impostazioni, directory, provisioning di
piattaforma, TFTP, voce della libreria) diventa un `PATCH` con i soli campi che il corpo
vecchio mandava (il telefono senza `mac`); il catalogo si legge da `/api/v1/phone-models`; gli
elenchi (`unknown`, `phone-files`, `phones`, libreria) hanno `?limit=200` e `items`; la libreria
ha anche `…/firmware-storage` per lo spazio e usa `id` al posto di `short_id`; i 422 dei tasti e
dei file portano `error.rows`, i 409 d'uso `error.users`; la versione già presente resta 422.
Aiuti nuovi: `pv_platform`, `pv_url`, `pv_phone`, `kp_keys`, `kp_phone`, `fq_choice`,
`fq_default`, `fq_put_template`, `ts_stato`, `ts_put`, `ts_phone`, `dv_put`, `dv_detail`,
`dv_networks`; `v1_show` oscura anche `url`, `tftp_url` e `value`. Restano sul pannello, con il
cookie, solo le `GET /admin/` e i caricamenti dei firmware (la 16q li fa con le rotte interne
`POST /platform/firmware` e `…/check`, che provano il servizio: Ruling T1-c). Il conteggio dei
`check` non cambia. La **16s**, convertita, non è provata sul codice di 8a: la macchina gira sul
kernel 7.3.5 con i moduli del 7.3.8 e `nft_redir` non si carica; le stesse rotte TFTP girano
comunque nella 16v e nella f4i (caso 10). Da rifare dopo un riavvio sul kernel dei moduli
installati.

Dal pezzo 8b la stessa conversione vale per sicurezza, backup e SIP TLS: 16m, 16n, 16o, 16p,
16q, 16r, 16s, 16t, 16u, 16v, f4a, f4b, f4c e f4i, più il filtro dei prefissi del confronto
esatto delle rotte in f4a (tre prefissi nuovi: `/api/v1/platform/security`,
`/api/v1/platform/backup`, `/api/v1/platform/sip-tls`). Regole: il `PUT` dell'accesso e delle
regole (`…/settings` → `…/rules`) diventa un `PATCH` con i campi che mandava; l'elenco dei
blocchi e delle reti ha `?limit=200` e `items`; i blocchi hanno `started_at`, `ends_at` (RFC
3339), `repeat_count` e `created_by` al posto di `start`, `end`, `recidive` e `by`; `esegui` →
`POST …/run` (`d["name"]`), il ripristino `POST …/files/{name}/restore` (`name`,
`safety_backup`), le impostazioni dei backup `PATCH` con `scheduled`, `time`, `keep`,
`include_voicemail`; lo spegnimento del SIP TLS è un `PATCH` con `confirm_restart`; la sessione
di un tenant sulla piattaforma dà 401 `unauthenticated` (prima «401 o 403»). Aiuti nuovi o
riscritti: `sec_events_fetch` (tutti gli eventi dell'anello, pagina per pagina col cursore
`seq`), `sec_ip_events_since` (confronta `at` RFC 3339 con `date -u -d`), `bk_get` (tre GET
uniti nello stato che i chiamanti leggono). Il conteggio dei `check` non cambia. La **16s**,
convertita, non è provata: kernel 7.3.5 con i moduli del 7.3.8 (`nft_redir` non si carica); le
rotte TLS e di sicurezza che usa girano comunque nella 16r, nella 16v e nella f4j. Da rifare
dopo un riavvio sul kernel dei moduli installati.

### Script di vendoring di JsSIP e controllo del contratto

`packaging/dev/vendor-jssip.sh <versione> <sha256 del bundle>` aggiorna il telefono nel browser
(`crates/yggdrasil-ui/assets/webphone/`, JsSIP 3.10.10 oggi). La **fonte è il tag git**
`<versione>` di `versatica/JsSIP` (`raw.githubusercontent.com`, solo HTTPS, in una cartella
temporanea vuota) e **non npm**: nessun tarball npm da 3.9.4 a 3.14.2 ha `dist/` con un bundle per
il browser, il 3.12.0 ne ha uno che dichiara 3.11.1, e il tag 3.10.10 è l'ultimo con un UMD già
costruito (nessun Node né bundler nella build). Lo script verifica lo SHA-256 del bundle **prima**
di copiare, controlla nell'intestazione `JsSIP v<versione>` e `License: MIT` e in `package.json`
nome, versione e licenza, non esegue nulla di quanto scarica, scrive `VERSION` e `SHA256SUMS` e
alla fine elenca gli host del bundle che `EXTERNAL_HOSTS` non ha: ognuno va letto e spiegato lì (o
il bundle respinto), e il test `jssip_vendored_files` deve restare verde. Un aggiornamento oltre la
3.10.10 chiede un bundle costruito da noi.

`node packaging/dev/webphone-check.mjs` verifica il contratto di `webphone.js` (config, eventi,
DTMF RFC 2833, nuovi tentativi del `REGISTER`, `disconnect_releases_session`, nessun metodo
vietato, nessuna password in `localStorage`, `JsSIP.debug.disable()` e nessun realm in console)
con JsSIP, `getUserMedia`, Web Locks e `BroadcastChannel` finti; stampa `OK 11/11`. **Node serve
solo in sviluppo**, a chi tocca `webphone.js` (come `ui-screenshots.mjs`), ed è fuori da `test.sh`:
il target `wasm32` non c'è e l'audio si prova solo a mano (prova visiva nel JOURNAL). Anche
`node --check crates/yggdrasil-ui/assets/webphone/webphone.js` va pulito.

### Script di vendoring di Scalar

`packaging/dev/vendor-scalar.sh <versione> <sha256 del tarball>` aggiorna il bundle della pagina
`/api/v1/docs` (`crates/yggdrasil-server/vendor/scalar/`, 1.88.0 oggi). Gira solo sulla
macchina di sviluppo ed è l'unico punto in cui il prodotto tocca la rete per Scalar: scarica
`https://registry.npmjs.org/@scalar/api-reference/-/api-reference-<versione>.tgz` in una
cartella temporanea vuota, **verifica lo SHA-256 prima di estrarre** (si ferma se diverso),
estrae solo i file previsti (rifiuta link e file non regolari, nessun `npm install`, nessuno
script del pacchetto), controlla in `package.json` nome, licenza `MIT` e versione, scrive
`VERSION` e `SHA256SUMS` e alla fine elenca gli host del bundle che `EXTERNAL_HOSTS` non ha
ancora. Dopo un aggiornamento: un host nuovo va letto e spiegato in `EXTERNAL_HOSTS` (o il
bundle respinto), e i test `api_v1_docs` (licenza, SHA-256, host del bundle, CSP) devono
restare verdi; la prova nel browser headless si rifà (nessuna richiesta fuori origine, nessuna
violazione della CSP, nessun header `Cookie` sulle richieste della pagina). `shellcheck` non è
installato sulla macchina di sviluppo: lo script, `install-test.sh` e
`in-container-test.sh` sono controllati solo con `bash -n`.

Anche la demo (`packaging/dev/demo-provision.sh`, usata da `packaging/dev/run-demo.sh seed`)
crea tutto con la v1 (aiuti `v1`, `seed_one_v1`, `seed_put_v1` e `seed_sound_v1`, che crea la
voce `benvenuto` e carica il file anche se la voce è ancora in attesa): oltre a quanto di 7a, la
coda 800 e il suo `PATCH`, l'audio, il ring group `commerciale`, l'IVR `menu`, il lotto
`principale`, il paging `tutti`, la sala 850 e la casella di 101. Gli aiuti `api`, `seed_one` e
`seed_put` non servivano più e sono tolti. Lo stato finale è lo stesso di prima, e un secondo
`seed` è idempotente (verificato su una demo usa e getta, non su `yggdrasil-demo`).

Immagini: una per famiglia (`test/Dockerfile.deb`, `.rpm`, `.apk`, `.pacman`), costruite
sull'immagine di base indicata in `systems.txt`. Contengono l'init, ciò che `install.sh`
pretende di trovare già (`bash`, `curl`, certificati CA, `runuser` e `setsid` di util-linux, `tzdata`)
e ciò che serve solo al test (`openssl`, `python3`, `procps`, `iproute2`; `findutils` su
Alpine; su AlmaLinux 8 `python3.11` con il nome `python3`, perché Python 3.6 non ha ciò che
il server degli artefatti usa). Sulla famiglia Debian c'è anche `libnss-systemd`, come in
un'installazione reale.

MongoDB: un container separato (`mongo:8`; nella matrice eseguita in locale il 2026-10-15
`db version v8.3.11`), con
autenticazione, sulla stessa rete Docker, raggiunto con il nome `mongodb`. Un utente
applicativo con `readWriteAnyDatabase` e una password con `@ : / ? # % & = + $ !` e spazio,
percent-encoded nell'URI, che `install.sh` riceve dall'ambiente: prova il caso "MongoDB su
un'altra macchina" e l'autenticazione (`docs/mongodb.md`). Il container del sistema non ha un
client MongoDB: le letture di `platform_config` e la creazione dell'utente senza `Stato`
(sezione 16b) le esegue `mongosh` nel container di MongoDB, con lo stesso URI, su richiesta
del test.

Immagini per tag mobile: le immagini dei sistemi (`test/systems.txt`, per esempio `debian:12`
o `archlinux:latest`) e `mongo:8` sono indicate per tag, non per digest, in locale come nel
job `install-test` del workflow di release. In CI un job può quindi provare un'immagine più
recente di quella provata qui, e un MongoDB 8 diverso dalla 8.3.11. Il log di ogni esecuzione
stampa la versione di `mongod` (riga `MongoDB pronto (db version v…)`), oltre alle
informazioni sul sistema.

Modalità, scelta con `YGGDRASIL_INSTALL_TEST_MODE`:

- `explicit` (default): l'installazione reale usa `packaging/install.sh` con tutti i parametri;
- `rendered`: l'installazione reale usa l'`install.sh` generato da `render-install.sh` con
  `--base-url https://localhost:18443`, eseguito senza alcun parametro, come farà chi scarica
  una release. Nove verifiche in più, in una sezione 5b, controllano che i sette default siano
  compilati e coerenti (il generato differisce dal sorgente solo nelle righe `DEFAULT_*`;
  tarball, strumento e relativo SHA-256, le due chiavi, versione e URL di Asterisk; le righe
  `version`, `download_url` e `public_keys` di `config.toml`). Le prove negative, la seconda
  esecuzione e le prove di sicurezza usano ancora `install.sh` con i parametri espliciti. Gli
  URL sono quelli del server locale, non quelli di GitHub.

Quale tarball: quello di `YGGDRASIL_RELEASE_VERSION` se impostata (in entrambe le modalità);
altrimenti in `explicit` quello della versione di `Cargo.toml`, in `rendered` l'unico
`yggdrasil-*-linux-x86_64.tar.gz` presente (con più di uno, errore).

### Matrice di prova

Le ultime tre versioni stabili di ogni distribuzione ancora supportate dal produttore (LTS per
Ubuntu), da `https://endoflife.date/api/DISTRIBUZIONE.json` letto il 2026-10-06; Debian 11 e
Fedora 42 escluse perché a fine vita. Le quattordici immagini sono state confermate con
`docker manifest inspect`. Aggiungere o togliere un sistema è una modifica di una riga di
`test/systems.txt` (nessun automatismo).

Esecuzione finale della matrice (commit `57a6378`, 28 esecuzioni su 28 verdi, uscita 0). Numero
di verifiche superate e durata in secondi; la durata della prima modalità di ogni sistema
comprende la costruzione dell'immagine:

| Sistema | Init | Versione dell'init | explicit | rendered | s (explicit / rendered) |
|---|---|---|---|---|---|
| debian-13 | systemd | 257 (257.13-1~deb13u1) | 350 | 359 | 73 / 58 |
| debian-12 | systemd | 252 (252.39-1~deb12u2) | 350 | 359 | 73 / 58 |
| ubuntu-26.04 | systemd | 259 (259.5-0ubuntu3.4) | 350 | 359 | 78 / 58 |
| ubuntu-24.04 | systemd | 255 (255.4-1ubuntu8.18) | 350 | 359 | 76 / 59 |
| ubuntu-22.04 | systemd | 249 (249.11-0ubuntu3.23) | 350 | 359 | 74 / 59 |
| fedora-44 | systemd | 259 (259.9-1.fc44) | 350 | 359 | 77 / 60 |
| fedora-43 | systemd | 258 (258.11-1.fc43) | 350 | 359 | 79 / 60 |
| almalinux-10 | systemd | 257 (257-23.el10_2.2.alma.1) | 350 | 359 | 81 / 61 |
| almalinux-9 | systemd | 252 (252-67.el9_8.6.alma.1) | 350 | 359 | 77 / 58 |
| almalinux-8 | systemd | 239 (239-82.el8_10.19) | 350 | 359 | 96 / 63 |
| alpine-3.24 | OpenRC | 0.63.2 | 340 | 349 | 73 / 67 |
| alpine-3.23 | OpenRC | 0.63 | 340 | 349 | 74 / 67 |
| alpine-3.22 | OpenRC | 0.62.6 | 340 | 349 | 71 / 64 |
| arch | systemd | 262 (262-1-arch) | 351 | 360 | 192 / 181 |

Versioni dalla riga `versione dell'init` di ogni log (`systemctl --version`, `openrc
--version`). Sistemi: AlmaLinux 10.2, 9.8, 8.10; Ubuntu 26.04.1, 24.04.5, 22.04.5.

Riprova dopo la fix-wave finale (2026-10-15, commit `0aaac5e`), solo su quattro sistemi in
entrambe le modalità, tutte verdi: debian-12 355 / 364 (87 / 60 s), fedora-44 355 / 364
(82 / 60 s), alpine-3.22 356 / 365 (72 / 65 s), arch 359 / 368 (201 / 181 s). Le verifiche
in più sono i valori di `HOME`, `USER` e `LOGNAME` (e di `XDG_SESSION_ID` dove c'è, cioè su
Arch) nella sezione 20 e, su OpenRC, i nomi della glibc rifiutati in `yggdrasil.env`. Gli
altri dieci sistemi non sono stati riprovati dopo la fix-wave: hanno i numeri della tabella.

Con la UI web (2026-10-16, branch `feat/phase0-ui`, sezione 16b con 23 verifiche, asserzioni
delle altre sezioni invariate), solo debian-12 e alpine-3.22 in entrambe le modalità, tutte
verdi: debian-12 378 / 387 (79 / 69 s), alpine-3.22 379 / 388 (76 / 69 s). La prima
esecuzione `explicit` su debian-12 è fallita nella sezione 20 (sonda dei descrittori vuota,
`install.sh` riuscito) con l'host occupato da una compilazione di cargo; ripetuta a host
scarico, verde. Gli altri dodici sistemi non sono stati provati con la UI (matrice completa
rinviata alla Fase 11).

Con le pagine di gestione e l'approvazione dei trunk per IP (2026-10-24, branch
`feat/phase1-ui-pages`, sezione 16c con 121 verifiche, 17 in più del pezzo 1, e sezione 16d
con 82), solo debian-12 e alpine-3.22 in entrambe le modalità, tutte verdi: debian-12 581 /
590, alpine-3.22 582 / 591.

Con la TUI (2026-10-29, branch `feat/phase1-tui`, sezione 16e con 27 verifiche, 2 in più in 17
e 5 in 18), solo debian-12 e alpine-3.22 in entrambe le modalità, tutte verdi: debian-12 615 /
624, alpine-3.22 616 / 625.

Con il registro chiamate (2026-10-30, branch `feat/phase1-cdr`, sezione 16f con 60 verifiche),
solo debian-12 e alpine-3.22 in entrambe le modalità, tutte verdi: debian-12 677 / 686,
alpine-3.22 678 / 687.

Perché i numeri differiscono: su OpenRC le verifiche dell'hardening di systemd non girano, al
loro posto quelle di ciò che OpenRC garantisce; alcune verifiche esistono solo su un init
(per esempio `NRestarts=0` su systemd, il lanciatore su OpenRC); Arch ha una verifica in più
(i valori delle variabili della sessione PAM, presenti solo lì, vedi sotto); `rendered` =
`explicit` + 9 ovunque. Ogni verifica condizionata ha il motivo scritto nel test.

Differenze fra i sistemi emerse e gestite nel test (non in `install.sh`, salvo dove detto):

- Arch: `runuser` passa per la pila PAM `system-login` (`pam_loginuid`, `pam_motd`, `pam_mail`,
  `pam_systemd`, `pam_env`); il comando dell'utente di servizio riceve, oltre a `PATH HOME
  LOGNAME SHELL USER`, variabili calcolate da PAM per l'utente `yggdrasil` (`MAIL`,
  `MOTD_SHOWN`, `XDG_RUNTIME_DIR`, `XDG_SESSION_CLASS`, `XDG_SESSION_ID`, `XDG_SESSION_TYPE`).
  Nessun valore dell'ambiente di root arriva al processo. L'elenco ammesso dal test è ricavato
  dalla pila PAM reale di `runuser` del sistema, e i valori sono verificati. Vedi "Limiti
  noti" per il costo.
- Ubuntu 26.04: `install` è quello di uutils (`install (uutils coreutils) 0.10.0`), con un testo
  d'errore diverso da GNU; nessun'altra differenza emersa.
- Fedora 44 e Arch: `/usr/sbin` è un symlink a `bin`; la nota di `install.sh` sui comandi
  "fuori dal PATH" nomina solo comandi che nel `PATH` mancano davvero (corretto in
  `install.sh`).
- Fedora, AlmaLinux, Arch: gli archivi CA sono symlink; su AlmaLinux 8, 9 e 10
  `/etc/ssl/certs/ca-certificates.crt` non esiste (su Fedora 43 e 44 e su Arch sì). `yggdrasil` (statico) trova l'archivio
  ovunque: cerca nell'ordine `/etc/ssl/certs/ca-certificates.crt`,
  `/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem`, `/etc/pki/tls/certs/ca-bundle.crt` e
  altri (`openssl-probe` 0.2.1); il download HTTPS di Asterisk è verde su tutte le famiglie.
  Per Asterisk vedi "Limiti noti".
- Alpine: `runuser` è un pacchetto a parte, `setsid` di BusyBox non ha `-w` (serve quello di
  util-linux), utente e gruppo si creano con `addgroup`/`adduser` di BusyBox, `realpath` di
  BusyBox non conosce `-e` né `--` (corretto in `install.sh`).
- AlmaLinux 8: systemd 239 parte come PID 1 su un host con cgroup v2 puro, con gli stessi
  argomenti degli altri.
- Arch: il primo avvio aspetta circa 120 s la rete (vedi "La unit"), quindi circa 180 s per
  esecuzione contro circa 60.

Sequenza delle verifiche (sezioni del log; il test gira identico su ogni sistema, con le
differenze dell'init isolate nelle funzioni `svc_*`):

1. server HTTP locale per gli artefatti; stato iniziale del sistema (elenco dei pacchetti
   installati, con le versioni) e una directory-trappola in testa al `PATH` di ogni
   `install.sh`, con i nomi di dodici gestori di pacchetti: un'invocazione per nome viene
   registrata e fallisce;
2. prova negativa con una chiave pubblica diversa (32 byte casuali): uscita 1, messaggio
   `verifica della firma del tarball fallita`; nessun utente, nessuna directory, nessun file
   del servizio, nessun file temporaneo rimasto, pacchetti invariati;
3. prova negativa con la chiave giusta e una copia del tarball con un byte alterato: stesso
   rifiuto, stesso stato. È questo il caso "tarball manomesso"; il caso 2 da solo non lo
   prova, perché una chiave casuale può essere rifiutata già alla decodifica;
3b. prove negative sui requisiti, ognuna con uscita, testo esatto e sistema intatto: URI di
   MongoDB assente (uscita 2) o vuoto; `PATH` senza `curl` e `sha256sum` (li nomina entrambi, e
   solo loro); init non riconosciuto; `runuser` assente; `setsid` senza `-w`; archivio CA
   assente; fusi orari assenti (`/usr/share/zoneinfo` spostata); la nota sui comandi presenti in una directory `sbin` ma non nel `PATH`, attesa
   esatta ricavata dal filesystem del sistema; con systemd, `systemctl` nel `PATH` e
   `/run/systemd/system` nascosta;
4. HTTPS: una CA locale generata con `openssl` viene aggiunta allo store di sistema
   (`update-ca-certificates` su Debian, Ubuntu e Alpine, `update-ca-trust` su Fedora,
   AlmaLinux e Arch) e gli artefatti sono serviti su `https://localhost:18443`; prima
   dell'aggiunta `curl` rifiuta il certificato (codice 60), dopo lo accetta;
5. installazione reale con tutti gli URL in HTTPS, `umask 077` e `PATH` ridotto a una
   directory con i soli comandi che `install.sh` dichiara (un comando non dichiarato farebbe
   fallire l'installazione); log senza chiave di sessione né URI; messaggio finale con i
   comandi dell'init, tunnel SSH e avviso su `bind_addr` (su OpenRC anche l'isolamento che
   manca); pacchetti invariati;
6. proprietari e modi della tabella; tutto sotto `/var/lib/yggdrasil` è di
   `yggdrasil:yggdrasil`; il binario installato è identico a quello del tarball; `/var/lib`,
   `/etc` e `/var/log` sono `root:root` 0755; attributi di utente e gruppo; l'URI in
   `yggdrasil.env` byte per byte; servizio abilitato e non avviato; su OpenRC il lanciatore
   `root:root` 0755 identico a quello del tarball;
7. l'utente `yggdrasil` (prove con `runuser`) scrive in `versions/` ed esegue la sequenza
   del self-update (staging, rename, `current` ripuntato, rollback); non può scrivere in
   `/etc/yggdrasil`, in `config.toml`, in `yggdrasil.env`, nei file del servizio, né
   rinominare `/etc/yggdrasil/asterisk`, `/var/lib/yggdrasil` e `/var/log/yggdrasil`;
8. primo avvio e `/healthz`; UID e GID del processo, `exe`, `MONGODB_URI` nel suo ambiente
   identico a quello passato, password e `mongodb://` assenti dagli argomenti di ogni processo;
9. con systemd, hardening effettivo dentro il mount namespace del servizio (`nsenter`): da
   root la scrittura in `/usr`, in `/etc/yggdrasil`, in `config.toml`, in `yggdrasil.env` e in
   `/var/lib` fallisce; con utente e gruppo del servizio la creazione e la rimozione di un file
   in `versions/` e il rename di `current` riescono; `ProtectSystem`, `NoNewPrivileges` e
   `ReadWritePaths` riportati da `systemctl show`, `NoNewPrivs: 1` nel processo. Con OpenRC:
   gruppi del processo, `NoNewPrivs: 1`, scritture negate al servizio (`config.toml`,
   `yggdrasil.env`, `/etc/init.d/yggdrasil`, lanciatore), log aperti come `yggdrasil`, padre
   `supervise-daemon`, SIGKILL seguito da riavvio;
10. wizard in tre POST; l'ultimo risponde "Riavvia il servizio" e il processo termina (con
    systemd: inattivo, codice 0, non `failed`; con OpenRC riparte da solo);
11. secondo avvio;
12. Asterisk 22.11.0 scaricato da `https://localhost` (il log del server HTTPS registra il
    GET, quello HTTP no), installato e avviato come utente `yggdrasil`: il processo ha come
    `exe` il loader del tarball installato e come argomento `asterisk.bin`, gli stessi primi
    argomenti del wrapper installato, è figlio del processo principale ed è l'unico Asterisk;
    nessuna `.so` mappata fuori dal tarball (con `libnss-systemd` nel sistema sulla famiglia
    Debian);
13. credenziali ARI da `platform_config`, `GET /asterisk/info` a 200 e `system.version`
    uguale alla versione attesa;
14. PID principale invariato dopo 35 s (e `NRestarts=0` con systemd);
15. `pbx_config`, `app_queue` e `res_pjsip` in esecuzione; `pjsip.conf`, `extensions.conf` e
    `queues.conf` presenti, con il contesto `[tenant-acme]` del tenant creato dal wizard;
16. UDP 5060 in ascolto, del processo di Asterisk;
16b. UI web servita dal binario installato: `GET /acme/login` 200 con il link a
    `/pkg/yggdrasil.css`; il CSS contiene il colore primario del tema
    (`oklch(50.8% .118 165.612)`, forma minificata); `GET /pkg/yggdrasil.wasm` 200 con
    `Content-Type: application/wasm`; `GET /acme/` senza cookie 303 verso `/acme/login`; un
    login con `Origin: https://evil.example` riceve 403 senza `Set-Cookie`; login di `mrossi`
    come lo fa il browser (POST form-urlencoded a `/api/tenant_login`, `Accept: text/html`,
    `Origin` uguale all'host, `Sec-Fetch-Site: same-origin`) 303 verso `/acme/` con il cookie
    `ygg_session`; con quel cookie `GET /acme/` 200 con "Asterisk" e "In esecuzione", poi 30
    `GET /acme/` di fila, ognuna intera (curl con codice 0) e con "In esecuzione" (la pagina
    arriva in streaming: un panic sul server la interrompeva prima dello stato). Poi un
    utente senza il modulo `Stato`, creato direttamente in MongoDB (ruolo `senza-stato` con
    le grant di `tenant-admin` tranne `Stato`, utente `senzastato` con lo stesso hash di
    password di `mrossi`; lo scrive `mongosh` nel container di MongoDB, su richiesta del test,
    come le letture di `platform_config`): login senza `Origin` né `Sec-Fetch-Site` 303, poi
    `GET /acme/` 403 con la pagina "Accesso negato" e senza lo stato di Asterisk;
16c. chiamate reali con SIPp (pacchetto Debian `sip-tester` 1:3.6.1-1+b2, immagine di
    `packaging/test/sipp/Dockerfile` costruita e rimossa dal test) contro l'Asterisk
    installato. Due container SIPp sulla rete del test: `prov` (provider finto del trunk per
    IP) e `tel` (telefoni); il test nel container li comanda attraverso `/relay`
    (`packaging/test/sipp/run.sh`, scenari XML nella stessa directory). Prima: i moduli
    `res_pjsip_endpoint_identifier_ip`, `codec_alaw`, `codec_ulaw` e
    `res_pjsip_outbound_registration` sono nel tarball e in esecuzione; il tenant `beta` è
    creato in MongoDB (via `mongosh`, come l'utente senza Stato) e il servizio riavviato per
    le migrazioni; UDP e TCP 5060 in ascolto, del processo di Asterisk. Poi, con le API REST
    (form, sessione `ygg_session`): in `acme` gli interni 100 (CallerID in uscita
    `0612345600`) e 101, il trunk `prov` (`auth_mode=ip`, host = IP del container `prov`), la
    rotta in uscita `_0X.` (strip 1, prepend `39`), la rotta in entrata DID `0612345678` →
    100; in `beta` l'interno 100. Dopo i CRUD: reload via ARI riuscito, PID di Asterisk e
    `restarts` invariati, UDP e TCP 5060 ancora in ascolto; il trunk `prov` è in attesa
    (`approval: "pending"`), senza `match` in `pjsip.conf` e senza endpoint `acme-prov` in
    ARI. Verifiche:
    1. REGISTER di 100 e 101 con le credenziali restituite dalla creazione → 200;
    1b. trunk in attesa: il provider chiama il DID `0612345678` senza credenziali e riceve 401
       o 403 (qualunque altra risposta finale fa fallire lo scenario), 100 registrato non
       riceve nessun INVITE; `/platform/admin/trunks` mostra la richiesta con la conferma
       "Approvare il trunk prov di acme?" e senza "Revoca approvazione". Poi la piattaforma
       approva con la server function della pagina (`POST /api/platform_trunk_approve`,
       sessione di piattaforma, `Origin` uguale all'host, tenant, nome, host e porta mostrati)
       → 200; `approval: "approved"`, reload riuscito, `match` in `pjsip.conf`, endpoint
       `acme-prov` in ARI, la pagina offre "Revoca approvazione". Le verifiche successive che
       usano `prov` (uscita, entrata dal DID, negativi di frode, `&` nel numero composto)
       passano con il trunk approvato come nel pezzo 1. Mutazione eseguita a mano: con il trunk
       approvato prima della prova "non riconosciuto" il test fallisce su quella prova;
    2. 100 chiama 101: durante la chiamata `GET /api/v1/calls/active` con la sessione di acme
       ha 2 canali (`available: true`, voci in `items`), `GET /api/v1/platform/calls/active` 2
       canali del tenant `acme` e le due gambe del server (`ygg-leg-…`, senza tenant: la
       chiamata passa dal bridge di `yggdrasil-calls`, Fase 4, pezzo 4),
       `GET /api/v1/calls/active` con la sessione di beta nessuno; dopo il BYE 0;
    3. durante una chiamata di 20 s `PUT /acme/extensions/101`: reload via ARI riuscito, la
       chiamata finisce con il BYE dello scenario, PID di Asterisk e `restarts` invariati;
    4. 100 chiama `0123456`: il provider riceve `INVITE sip:39123456@…` con il From
       `0612345600`;
    5. il provider chiama `0612345678` (senza autenticazione, riconosciuto per IP): risponde
       100;
    6. `beta-100` chiama `101`: risposta di rifiuto (404), l'UAS di `acme` 101 non riceve
       nessun INVITE;
    7. INVITE senza credenziali dal container dei telefoni (From di `acme-100` e From
       sconosciuto) → 401 o 403;
    8. il provider (trunk per IP, senza autenticazione, dalla porta 5062) chiama un numero
       esterno e l'interno 100, che non ha un DID: 404 dal ramo finale, il provider in
       ascolto sulla 5060 e 100 non ricevono nessun INVITE;
    9. 100 compone `01&PJSIP/beta-100&PJSIP/x`: `FILTER` lascia `01100`, il provider riceve
       solo `INVITE sip:391100@…` e risponde, `beta-100` non riceve nessun INVITE;
    10. trunk `reg` con registrazione verso un registrar SIPp (container `tel`, porta 5080) e
       rotta in entrata `any` → 101: Asterisk si registra, il provider chiama il Contact
       registrato (con `;line=`), senza autenticazione, e 101 risponde.

    Alla fine nessun canale rimasto (API del tenant, della piattaforma e `GET /ari/channels`)
    e PID di Asterisk invariato. Solo segnalazione SIP su UDP: niente RTP (SIPp non manda
    media), niente chiamate su TCP, niente NAT;
16d. pagine di gestione: un utente `solostato` con il solo modulo `Stato` (ruolo
    `solo-stato`, creato in MongoDB via `mongosh` come `senzastato`) entra e vede la dashboard
    (200) senza i collegamenti alla gestione. Per ognuna di `/acme/admin/{extensions,queues,
    trunks,outbound-routes,inbound-routes}`, delle loro pagine `/new`, dei dettagli
    `extensions/100`, `trunks/prov`, `outbound-routes/nazionali`, `inbound-routes/reception` e
    di `/acme/admin/calls`: con `mrossi` 200 con il titolo nell'`<h1>` e il foglio di stile
    del tema, con `solostato` 403 "Accesso negato" senza il titolo. L'elenco degli interni
    mostra i nomi creati in 16c, il dettaglio di `prov` dice che è approvato.
    `/platform/admin/trunks` e `/platform/admin/calls`: 200 con tema e navigazione della
    piattaforma con la sessione di piattaforma, 303 verso `/platform/login` con quella di un
    tenant. Creazione con la server function della pagina "Nuovo interno"
    (`POST /api/extension_create`, form urlencoded): 403 con `Origin: https://evil.example`,
    403 per `solostato`, e dopo i due rifiuti l'interno 102 non esiste; con `mrossi` e
    `Origin` uguale all'host 200 con utente SIP `acme-102` e password, riletto con
    `GET /acme/extensions/102` (nome uguale) e nella pagina del dettaglio, endpoint
    `acme-102` caricato in ARI;
16e. TUI, con `yggdrasil tui --raw` e `--logs` (le password solo su stdin): `/run/yggdrasil`
    `yggdrasil:yggdrasil` 750 e `tui.sock` 660; da root la prima riga è l'`Hello` del servizio
    (modo `Normal`), login di piattaforma e `PlatformSystemStatus` (Asterisk `Running`,
    MongoDB raggiungibile); `asterisk_stop`: nessun processo Asterisk entro 35 s, stato
    `StoppedByOperator` nella TUI e nella dashboard web, servizio attivo e `/healthz` 200,
    Asterisk non rilanciato dopo 10 s; `asterisk_start`: `Running` entro 120 s, nuovo PID, ARI
    200; login nel tenant `acme` ed `extension_create` 103: utente SIP `acme-103` e password,
    interno riletto con la REST, endpoint caricato in ARI. Come `nobody` (con una copia del
    binario, perché `/var/lib/yggdrasil` è 0750): codice 3 e l'invito a usare `sudo` con il
    `config.toml` di sistema (non leggibile), codice 3 e "Permesso negato sul socket" con una
    copia leggibile della configurazione, nessuna riga dal servizio. `asterisk.log` presente e
    non vuoto, `--logs asterisk --lines 5` stampa 5 righe; la password di login non compare nei
    log del servizio. La rotazione di `asterisk.log` non è provata qui (solo test unitari);
16f. registro chiamate (Asterisk riavviato in 16e: i telefoni si registrano di nuovo; 102 è
    quello creato in 16d): `ari.conf` con `channelvars = CHANNEL(linkedid)`; coda `200` di `acme`
    (membro 101) creata con la REST, 100 la chiama e 101 risponde; trasferimento cieco: 100
    chiama 101, l'UAS di 101 (`sipp/uas-refer.xml`) risponde, manda `REFER` verso 102 e, dopo la
    NOTIFY finale, chiude con il BYE (Asterisk non lo manda), 102 risponde (il chiamante,
    `sipp/call-reinvite.xml`, accetta i re-INVITE e gli UPDATE); 100 chiama 101 e annulla mentre
    squilla (`sipp/call-cancel.xml` e `sipp/uas-ring.xml`); 100 chiama la coda 200 e annulla mentre
    101 squilla. Entro 10 s i record sono nel registro: con l'amministratore del seed
    (`POST /api/cdr_search`) la chiamata interna "Risposta" (101), quella in entrata dal DID
    0612345678 con `inbound_trunk` `prov` e `inbound_route` `reception` prima dello squillo e
    chiusura "16 Normal Clearing", quella in uscita con la rotta `nazionali`, la coda con
    `queue_enter` → squillo di 101 risposto → `queue_leave` "risposta", il trasferimento come un
    solo record con `transfer` da 101 a 102 cieco e gli squilli di 101 e 102, la chiamata
    annullata "Non risposta" chiusa dal chiamante, la coda abbandonata "Persa in coda"; numeri
    esterni con `•` e numeri completi (0699887766, 39123456, 391100) assenti dal corpo. Un ruolo
    creato con mongosh (`Cdr: Lettura`, `PersonalData: Lettura`) assegnato all'utente `registro`
    vede gli stessi record con i numeri completi (`+39 0699887766`); `yggdrasil tui --raw` con
    `cdr_search` restituisce per `mrossi` le stesse righe della web; nessun numero esterno
    completo nel log del servizio, neanche nella forma E.164 (il log deve esistere e non essere
    vuoto, e un errore di `grep` è un fallimento). Su un fallimento la sezione stampa le righe ricevute;
16g. interni avanzati con SIPp: rotta `cellulari` (`_3XXXXXXXXX`, prepend 39), classe `base`
    (solo `nazionali`) assegnata a 100, 101 con `max_devices=2`, postazione 300, PIN di 8 cifre a
    102 (tutto con la REST). 100 chiama 3331234567: 404 e il provider non riceve nulla; 101
    (senza classe) lo chiama ed esce come `393331234567`; 100 chiama 0123456 ed esce. Il secondo
    telefono di 101 registra il Contact sulla porta 5075 con `;transport=udp;ob`, come i telefoni
    veri (`sipp/register-params.xml`): 100 chiama 101, il primo risponde e il secondo riceve
    INVITE e CANCEL. Dalla postazione `*11`, `102#` e `PIN#` in DTMF RFC 2833
    (`sipp/call-desk-login.xml`, `play_dtmf` di SIPp con `telephone-event` sul payload 96): lo
    specchio (`GET /{tenant}/hot-desks`) mostra 102 dentro la 300; 100 chiama 102, risponde la
    postazione e il telefono di 102 riceve il CANCEL; `*12` (`sipp/call-closed-by-pbx.xml`): la
    postazione è libera e la chiamata seguente a 102 non le arriva. Cinque PIN sbagliati: i due
    `WARNING` di blocco in `asterisk.log` e il `*11` seguente chiuso da Asterisk entro 10 s
    senza leggere cifre. Il registro ha la chiamata risposta dalla postazione con
    `answered_by` 102; il PIN non compare in `asterisk.log`, nel log del servizio né in quelli
    dell'init;
16h. instradamento con SIPp. Un terzo container SIPp, `alt`, fa da secondo provider con un
    indirizzo suo (due trunk dello stesso tenant non possono condividere l'host). Orario
    `finestra` di 3 ore che comincia all'ora intera corrente di Tokyo, regola `finestra → 102`
    sulla rotta `reception` (altrimenti 100). Con il fuso del tenant `Asia/Tokyo` la chiamata
    del provider al DID va a 102, con `Pacific/Honolulu` a 100: in UTC l'istante è fuori dalla
    fascia, quindi senza tzdata la prima prova fallirebbe. Limite di 1 canale su `prov`: con una
    chiamata in entrata in corso la seconda riceve 486 (`sipp/call-noauth-busy.xml`). Trunk
    `alt` approvato dalla piattaforma, listini (`prov` 72 a 500 e 729 a 50, `alt` 72 a 100) e
    rotta `instradamento` `_7XXXXX` con tre regole: `71 → [alt, prov]` in ordine, con `alt` che
    risponde 503 (`sipp/uas-congested.xml`), esce da `prov`; `72 → [prov, alt]` per costo:
    721234 esce da `alt`, 729123 (prefisso più lungo) da `prov`; `74 → [prov, alt]`: con `prov`
    occupato da una chiamata la seconda esce da `alt`. Ogni chiamata ha il suo record nel
    registro (letto con numeri completi): passaggi `schedule` sì/no e «altrimenti»,
    `trunk_full`, `trunk_try` congestionato o pieno con il trunk provato dopo, `outbound_trunk`
    usato. Poi limite tolto, rotta e trunk cancellati, fuso `Europe/Rome`; PID di Asterisk
    invariato in tutta la sezione;
16i. applicazioni di chiamata con SIPp, con un canale di log di Asterisk a verbosità 3 per
    vedere che cosa esegue il dialplan. Suoni di sistema `it` ed `en`; audio WAV e MP3 caricati
    dalla REST, con la riga `Playing` del file nel log e nessun errore su quel file; IVR con
    DTMF RFC 2833 (tasto → coda, nessuna scelta, composizione diretta, tasto non valido →
    audio); ring group `ordered`; coda con `*45`, `*46` → nessun operatore, tempo massimo;
    follow-me con la conferma «1» vera dal lato del trunk (`sipp/uas-confirm.xml`, pcap con
    payload 101); identità su un trunk con registrazione (`send_connected_line = no` caricato):
    il numero di chi chiama non compare nei messaggi ricevuti dal trunk, per il follow-me con e
    senza conferma e per un membro esterno di ring group, e una prova di controllo con il
    consenso del trunk mostra che lo stesso conteggio lo vede; uscita esterna fuori classe
    chiusa senza INVITE; `*21`; device `Custom:` da `*11`/`*12` e da `ygg-astdb`; riavvio di
    Asterisk con operatori e pausa conservati; `*77` da PJSIP con salvataggio con `1` e `9`,
    con il permesso concesso dalla REST; `sync_tenant`; limite di salti (**verificato in
    parte**: il canale arriva a 20 salti con un originate ARI e l'esito si legge solo nel log;
    per `no_input` e composizione diretta il registro è controllato su IVR e su chi ha
    risposto, non sul testo del passaggio); importazione dalla TUI, anche prima che la cartella
    del tenant esista; salvataggi veri nel canale di ring group, coda, follow-me e azioni sugli
    operatori. Registro chiamate controllato su ogni scenario. La registrazione al limite di
    598 s **non è nella sezione ed è verificata in parte**: una prova a mano su debian-12 ha
    salvato 598,8 s, ma il log non mostra che cosa l'ha chiusa (il `#` dello scenario partiva
    dopo circa 608 s, oltre quella durata);
16j. servizi di chiamata (parcheggio, paging, filtro segretaria) con SIPp, con un canale di log
    di Asterisk a verbosità 3. Interni 120-126, lotti `auto` (750, slot 751-752, 120 s) e
    `rapido` (760, slot 761-762, 30 s) con ritorno a chi ha parcheggiato e riserva 125, gruppi
    di paging `tutti` (780) e `solo` (781), filtro su 126 con segretaria 125. Parcheggio con
    trasferimento cieco al lotto (`sipp/uas-refer.xml`): vista dal vivo con chi ha parcheggiato
    (`YGG_PARKER` da `CUT(BLINDTRANSFER)`), BLF `Custom:ygg-{slug}-park-{slot}` INUSE e hint
    `InUse` (scritti con `DEVICE_STATE` via ARI), `TIMEOUT(absolute)` del canale in Stasis a
    timeout + 300 s e azzerato alla ripresa; ripresa da un altro interno nel bridge
    `ygg-park-…`; lotto pieno → riserva; seconda ripresa dello stesso slot e slot vuoto →
    `pbx-invalidpark` e chiusura; chiamata diretta al lotto (consultazione) con l'annuncio delle
    cifre e lo slot di nuovo libero quando si riaggancia; trasferimento assistito con il telefono
    `sipp/attended.py` (due dialoghi, `REFER` con `Replaces`: SIPp non lo sa fare; `run.sh
    pystart`, python3 nell'immagine SIPp); timeout con ritorno a chi ha parcheggiato. Connessione
    ARI interrotta (le connessioni TCP di `yggdrasil` verso la porta 8088 chiuse con
    `pidfd_getfd` e `shutdown`) con una conversazione ripresa e due chiamate parcheggiate:
    riconciliazione con `resumed: 2, connected: 1`, la conversazione resta, una parcheggiata si
    riprende e il timeout dell'altra scatta ancora. Rigenerazione della configurazione (un
    interno nuovo) con una chiamata parcheggiata e un paging in corso: nessuno dei due si
    interrompe. Paging `one_way`: gli INVITE ai telefoni hanno `Call-Info: answer-after=0` e
    `Alert-Info: auto answer` (**provato sulle intestazioni ricevute dagli UAS, non su telefoni
    fisici**; il silenzio dei membri in `one_way` non è osservato), il membro occupato non riceve
    INVITE, chiusura alla durata massima; un telefono che rifiuta → 486 subito, uno che non
    risponde mai → chiusura al tempo dello squillo; paging chiuso per tutti alla caduta di ARI.
    Filtro: la segretaria risponde e passa la chiamata con `*48`, numero che passa, nessuna
    risposta (`ring_target`), `*48` da chi non è segretaria segue il filtro, `*47`.
    Applicazione non connessa (`yggdrasil` fermato con SIGSTOP e connessioni ARI chiuse):
    parcheggio → riserva del lotto, ripresa e paging → 486, filtro con le eccezioni del dialplan
    (segretaria, interno che passa, numero che passa); sei avvisi `Stasis app
    'yggdrasil-services' doesn't exist`. Dal trunk slot, lotto, gruppo e `*48` sono rifiutati
    senza entrare nell'applicazione. Isolamento: lo stesso lotto in `beta` non vede la chiamata
    parcheggiata in `acme`, e `beta` non raggiunge il gruppo di `acme`. Registro chiamate
    controllato su ogni scenario (passaggi `parked`, `retrieved`, `park_timeout`, `paging`,
    `screened`, `passed_by_secretary`). Con questa sezione il test nel container dura circa 20
    minuti su debian-12: `install-test.sh` gli concede un'ora (prima 30 minuti);
16k. voicemail e conferenze con telefoni veri, con un canale di log di Asterisk a verbosità 3.
    I telefoni degli interni 130-135 (e di `beta`-130) sono `sipp/vmphone.py`, un UA SIP in
    Python che resta acceso per tutta la sezione e riceve i comandi uno alla volta da `run.sh
    ctl`: registrazione con la MWI fuori dialogo, RTP continuo (tono o silenzio), DTMF RFC 4733
    a tempo sullo stesso flusso. SIPp non sa fare queste tre cose insieme. Anche il provider
    che lascia i messaggi è `vmphone.py`, nel container del provider. Senza audio in arrivo
    `app_voicemail` chiude la registrazione dopo 4 s, per questo SIPp senza RTP non basta. Il
    server SMTP finto è Python con la sola libreria standard (`asyncio`), in questo container.
    Casi provati:
    - Caselle 130 e 131: `voicemail.conf` `yggdrasil:yggdrasil 640` nella cartella `700`, letto
      da Asterisk che gira come `yggdrasil`. MWI `no` alla registrazione.
    - Nessuna risposta: 130 squilla 20 s (`VOICEMAIL_RING_S`), poi `vm-isunavail` e il bip.
      Il messaggio va nell'INBOX, poi MWI `yes`, REST, e il registro con «messaggio lasciato»
      (da `VMSTATUS`).
    - Occupato: `vm-isonphone`.
    - Riaggancio prima del bip: «nessun messaggio» nel registro.
    - Email: con SMTP giù l'avviso si ritenta («tentativo 1») e il messaggio resta. Al nuovo
      tentativo l'avviso arriva al server finto con il WAV allegato, e l'indirizzo non compare
      nel log. L'email di prova funziona.
    - STARTTLS con un certificato autofirmato: il server finto vede il comando, il client
      interrompe la negoziazione e non spedisce. L'esito della prova lo chiama «connessione al
      server non riuscita», non errore TLS. `starttls` verso un server che non lo offre: nessun
      invio in chiaro.
    - `*97`: PIN, ascolto, messaggio in `Old`, MWI `no`. Cancellazione dalla REST: MWI `no`
      entro 25 s (`pollmailboxes`).
    - Cambio del PIN dal telefono: `app_voicemail`, non root, riscrive il file sul posto
      (stesso inode, `640`, `;!`). L'osservatore lo riporta nel database e la rigenerazione
      lo conserva. Il PIN non compare nei log e l'accesso funziona con il PIN nuovo.
    - Destinazioni `voicemail` da IVR (`s`), ring group (`b`), filtro segretaria e rotta in
      entrata (`u`). `voicemail_main` da rotta (`vm-login`).
    - `*98` con casella e PIN.
    - Spool: una cancellazione e uno spostamento dalla REST mentre il provider registra un
      messaggio nuovo e la casella è aperta in `VoiceMailMain`. Nessun messaggio perso,
      numerazione contigua, nessun `.lock` rimasto e conteggi uguali in Asterisk e REST.
    - Sala 850 (PIN 1111, moderatore 9999, massimo 3, attendi il moderatore):
      - tre PIN sbagliati e chiusura;
      - attesa con la musica nel bridge `ygg-confwait-…`;
      - ingresso del moderatore, tutti nel bridge `mixing` `ygg-conf-…` e audio fra i
        presenti;
      - sala piena (`conf-full`);
      - tasti `1` (silenzia e riattiva), `*` (blocca solo il moderatore) e `#`;
      - dalla REST: silenzia, riattiva, espelli, blocca (`conf-locked` per chi entra),
        sblocca e chiudi;
      - annuncio `conf-thereare`, `number:1`, `conf-otherinparty`, con tutti e tre i suoni;
      - connessione ARI interrotta con la sala viva: il bridge resta e la sala ricostruita
        risponde ai tasti.
    - Isolamento: in `beta` la stessa sala 850 è un altro bridge. Il PIN di `acme` non apre la
      casella 130 di `beta`, e la REST di `beta` vede solo la sua casella vuota.
    - Dal trunk `*97`, `*98` e la sala sono rifiutati senza `VoiceMailMain` né l'applicazione.
      Una rotta verso una sala non raggiungibile da trunk è rifiutata in scrittura.
    - Pulizia: la casella dell'interno cancellato va in `deleted/`.

    La sezione ha trovato due difetti, corretti con un test:
    - senza tempo massimo il `Dial` dell'interno squillava per sempre e la casella non
      prendeva mai le chiamate senza risposta. Ora sono 20 s (`VOICEMAIL_RING_S`);
    - con più audio, ARI riceveva un parametro `media` ripetuto e Asterisk teneva solo
      l'ultimo. Ora le voci vanno in un solo parametro, separate da virgole.

    Limiti:
    - Un invio riuscito con STARTTLS non è provato. `lettre` usa le radici `webpki-roots` e non
      accetta un certificato di prova senza codice di produzione nuovo.
    - Il silenziato è verificato sulla vista dal vivo e non sull'audio, perché in un bridge
      `mixing` a tre non si separano le sorgenti;
16l. registrazioni con telefoni veri (`sipp/vmphone.py`), con un canale di log di Asterisk a
    verbosità 3. Interni 140-145: 142 registra tutte le sue chiamate, 143 può registrare a
    richiesta, 145 registra quelle che riceve. Code 640 e 641 registrate, 642 no; ring group
    651; rotte in entrata `recin1` e `recin2` registrate; rotta in uscita `recusc` registrata;
    sala 860 registrata. Nel container del provider tre telefoni `vmphone.py`: uno chiama i
    DID, uno ha il numero `+390699887711` e il nome `=SOMMA(1;2)`, uno risponde alle chiamate
    in uscita del trunk sulla porta 5060. `vmphone.py` ha ora `--display` (nome nel `From`) e
    il comando `refer` (trasferimento cieco). Un canale del relay (`rec-richiesta`) crea in
    MongoDB gli utenti `privacy` (ruolo `privacy-admin`, in `acme` e in `beta`) e `ascolto`
    (solo `CallRecordings: Lettura`), legge l'audit e invecchia una registrazione. Bip e
    avviso si vedono nel log di Asterisk, sul canale di chi li sente. Casi provati:
    - Rotta in entrata registrata senza audio del tenant: il bip al posto dell'avviso, un file
      `<linkedid>-<epoch>-r.wav` nella cartella del giorno UTC, senza numeri nel nome.
    - Audio dell'avviso del tenant: `PUT /settings/recordings` (403 senza Scrittura).
    - Coda registrata: l'avviso a chi chiama prima di `Queue`, il file con la conversazione.
    - Rotta registrata, coda registrata e membro con la regola «tutte»: un solo file, un solo
      passo, origine la rotta, un solo avviso (Review Focus 1).
    - Rotta in uscita: l'avviso al chiamato con `A()` di `Dial`, il bip al chiamante.
    - Regola dell'interno fra interni, sulle chiamate ricevute e su quelle fatte
      (`YGG_REC_OUT`): il chiamato sente l'avviso, il chiamante il bip; con la regola attiva il
      `*1` dà `beeperr` e non apre tratti.
    - Tasto del chiamante (`X`): avvio, arresto, secondo tratto, bip a tutte e due le parti a
      ogni avvio e arresto; a chiamata chiusa i tratti lasciano `spool/monitor`, due
      registrazioni e due passi `recording` sulla stessa chiamata.
    - Tasto del chiamato (`x`): l'hangup handler del lato chiamato scrive il passo.
    - `U()` annidata: chiamante con il tasto verso una coda, poi verso un ring group, il cui
      membro registra le chiamate ricevute. L'avviso va al membro, il `*1` del chiamante dà
      `beeperr` (`MASTER_CHANNEL`), nessun tratto in `spool/monitor`, un solo passo.
    - Tratto a richiesta aperto, poi trasferimento cieco (`REFER`) verso la coda registrata: la
      regola della coda apre il suo file e il tratto a richiesta resta aperto accanto (cresce),
      con un solo tratto in `spool/monitor`; a fine chiamata il tratto si chiude; due
      registrazioni e due passi sulla stessa chiamata (Review Focus 2). Dalla Fase 4, pezzo 4
      il tratto non si chiude più al trasferimento e il `*1` del chiamato dopo il trasferimento
      non si prova: differenza accettata (spec delle chiamate in Stasis, §9; README, «Flusso di
      una chiamata»).
    - Con la chiamata nel bridge del server il `Dial` gira sulla gamba
      `Local/<uid>@tenant-<slug>-sys_dleg-…;2`: i bip e il `beeperr` del lato di chi chiama si
      cercano nel log sul suo canale o su quello della gamba (`ca_heard_caller`).
    - Sala 860: l'avviso della libreria (`sound:` con il percorso assoluto) a chi entra e non a
      chi è respinto; nessuna registrazione con la sola attesa del moderatore; la registrazione
      parte con il primo nel bridge della sala; dopo una riconnessione ARI è la stessa, viva;
      la sala si svuota con un partecipante in attesa e il file si raccoglie subito
      (`RecordingFinished`); al rientro una registrazione nuova; `POST
      /recordings/live/{nome}/stop` con il nome codificato (`%2F`) risponde 204 e il file si
      raccoglie a sala aperta. Durata e dimensione dei metadati uguali al WAV vero, interni e
      `linkedid` nei metadati, passo `recording` solo per chi è ammesso.
    - Ascolto e download: 403 senza `CallRecordings`, 200 con `audio/wav` e la dimensione dei
      metadati, download con `Content-Disposition`; numero esterno mascherato senza
      `PersonalData`; audit con utente e id, senza numeri; 404 per l'id di `acme` da `beta`.
    - Cancellazione: 403 con la sola Lettura, 204 con Scrittura, file e metadati via, il passo
      del registro resta, audit.
    - Esportazione CSV: BOM, 13 colonne, numero e nome censurati senza `PersonalData`,
      `'+39 0699887711` e `'=SOMMA(1;2)` con l'apostrofo con `PersonalData`, colonna
      «Registrata», audit con righe e filtri.
    - Scadenza: anteprima a 1 giorno (una registrazione), 422 a 0 giorni; dopo il riavvio il
      primo giro della pulizia cancella file e metadati scaduti e un file orfano vecchio, le
      altre restano.

    La sezione ha trovato tre difetti, corretti con un test:
    - due tratti del tasto davano un solo passo `recording`: ora uno per tratto;
    - il tasto del chiamante negato da una regola lasciava un passo «tasto» senza file;
    - i metadati di una registrazione di regola potevano avere la dimensione e la durata di un
      file non ancora chiuso da `MixMonitor`: ora si leggono quando il file smette di
      crescere.

    Limiti:
    - lo stop della registrazione che `yggdrasil` fa quando la sala si svuota dipende da una
      gara: all'uscita dell'ultimo Asterisk la chiude da sé. Lo stop con il nome codificato è
      provato con ARI, non dal codice di `yggdrasil`;
    - `RecordingFinished` contro la guardia di 10 s si distingue solo dal tempo di raccolta
      (0 s nelle esecuzioni);
    - il trasferimento cieco lo chiude il telefono dopo il 202, come un UA reale.
16m. sicurezza con SIPp (firewall applicativo, rilevamento delle intrusioni, controllo
    dell'hardening). IP dei container: telefoni (`SIPP_PHONE_IP`, l'IP da bloccare), secondo
    IP pulito (`SIPP_ALT_IP`) e provider (`SIPP_PROVIDER_IP`, host del trunk `prov`, zona
    implicita fidata). Il trunk `reg` della 16c, che ha l'host dei telefoni, si cancella prima:
    altrimenti quell'IP sarebbe fidato. Interni 170-172, rotta DID `0612000070` -> 171. Tre
    scenari SIPp nuovi: `register-badpass.xml` (rifiutata dopo la sfida, 401 o 403),
    `register-unknown.xml` (account inesistente) e `register-blocked.xml` (403 subito, ACL). La
    API v1 `/api/v1/platform/security/...` si usa da 127.0.0.1; un'operazione nuova del relay
    (`rec-richiesta`, `sicurezza`) legge `security_bans` e `platform_audit`. Casi provati:
    - 10 login web sbagliati da `$PBX_IP` con un `X-Forwarded-For` falsificato: blocco
      `web_login` dell'IP vero, 403 «Accesso non consentito da questa rete» anche con le
      credenziali giuste, `/healthz` raggiungibile; dal proxy fidato (127.0.0.1)
      l'`X-Forwarded-For` vale. Per avere un client di rete il servizio gira per pochi minuti
      in `behind_proxy` su 0.0.0.0 con `trusted_proxies` loopback, poi torna a `direct_http`
      su 127.0.0.1 (due riavvii);
    - 5 password errate: blocco `sip_password` (1 ora, ambito `sip`), REGISTER rifiutata con
      403 senza sfida, un altro IP si registra; sblocco via REST e registrazione di nuovo
      riuscita; lo storico tiene il blocco tolto;
    - con l'IP fra le reti fidate 10 password errate non bloccano (eventi «ignorato_fidato»);
    - 3 account inesistenti: blocco `sip_scan` (recidiva 1, 2 ore) mentre una chiamata fra il
      provider e `SIPP_ALT_IP` è in corso: il reload dell'ACL non la fa cadere;
    - «Reti ammesse»: l'interno si registra dalla rete ammessa ed è rifiutato (401) da
      un'altra anche con la password giusta; i due `FailedACL` contano per `sip_password`;
    - «solo fidate» per SIP: `deny = 0.0.0.0/0` con il `permit` del trunk; un IP non fidato
      riceve 403, aggiunto alle fidate si registra;
    - durata base di 1 minuto: il blocco scade da solo e la registrazione torna a funzionare;
    - `security.log` gonfiato oltre 10 MiB: il supervisore lo ruota (`security.log.1`, 0600) e
      il conteggio della scansione attraversa la rotazione (un account prima, due dopo);
    - `yggdrasil check-security --config /etc/yggdrasil/config.toml` esce con 0, 15 controlli
      (il 14, provisioning, è `ok` a provisioning spento), nessun errore e nessun avviso
      (l'elenco degli avvisi attesi nello script è vuoto); la REST `/check` dà lo stesso;
    - privacy: utenti SIP, account inesistenti, password errata e password SIP assenti dal log
      del servizio, da `security_bans` e da `platform_audit`; l'audit ha le cinque azioni con
      l'IP del client.
16n. backup e ripristino (Fase 2, pezzo 8). Interni 180 (telefono SIPp, porta 5095, PIN della
    segreteria) e 181, rotta DID `0612000090` -> 180 e audio `provabackup`. Tre operazioni
    nuove del relay (`rec-richiesta`: `impronta`, `indici`, `elimina`) leggono l'impronta e
    gli indici di un database e ne cancellano le collezioni. I comandi da riga di comando
    girano con `runuser -u yggdrasil --` (su Alpine `su -s /bin/sh yggdrasil -c`). Casi
    provati:
    - backup interni disattivati di default: nessuna cartella e nessuna chiave dopo l'avvio e
      dopo aver letto lo stato, `check-security` dà `ok` per il controllo 13 con la nota
      «Backup interni disattivati»;
    - backup manuale da REST (202): cartella 0700, file e chiavi 0600, nessuna password SIP,
      nessun PIN e nessuna identità age leggibili nel file; `yggdrasil backup --uscita`,
      `backup chiave` e i rifiuti da root (uscita 1) e per argomenti sbagliati (64);
    - modifica di un interno (altra password SIP), di una rotta, di un audio e del PIN di una
      segreteria; ripristino del tenant da REST: tutto torna com'era, il telefono si registra
      con la password del backup, il PIN torna quello del backup, gli indici sono uguali e un
      secondo interno con lo stesso numero è rifiutato;
    - il secondo tenant ha la stessa impronta prima e dopo; il backup «prima del ripristino»
      c'è ed è leggibile;
    - backup pianificato: attivato con l'ora a un minuto avanti, il file compare entro 3
      minuti;
    - ripristino completo a freddo: con il servizio acceso rifiutato; poi servizio fermo e
      collezioni del tenant cancellate (indici compresi), da root rifiutato, come `yggdrasil`
      riesce; riparte il servizio e interni, indici, registrazione SIP e PIN sono a posto
      (la fotografia di `tenant_beta` si prende prima dei login, perché dalla Fase 4 il login
      scrive `last_login_at`);
    - file con un byte cambiato: rifiutato senza toccare nulla (il DB resta vuoto);
    - backup con una migrazione inventata nel manifesto (decifrato con `age`, cambiato in
      Python e ricifrato con l'identità della macchina, tutto nello script del test): rifiutato
      con il nome della migrazione; richiede `age` e `age-keygen` 1.3 o più recenti in
      `/relay/age` (`install-test.sh` li copia da `YGGDRASIL_AGE_DIR` o dal PATH dell'host);
    - `check-security`: nessun errore e un avviso per la chiave di recupero non salvata;
    - privacy: identità age, password SIP e PIN assenti dal log del servizio e da
      `platform_audit`, che ha le azioni `backup.run`, `backup.settings`,
      `backup.restore.tenant` e `backup.restore.full`. La sezione 21 controlla i permessi di
      cartella, chiavi e file dei backup.
    Limiti: l'ora del caso pianificato è quella del fuso del container; il caso 8 non gira
    senza `age`.
16o. provisioning dei telefoni (Fase 3, pezzo 1). Per pochi minuti il servizio gira in
    `direct_tls` su 0.0.0.0 (HTTPS 8443, HTTP 8080) con un certificato firmato dalla CA della
    sezione 4 (IP del container fra i nomi alternativi); i container SIPp ricevono la CA con
    `run.sh prov-ca` e la verificano senza `-k`; alla fine `config.toml` torna identico e il
    servizio riparte in `direct_http`. Interni 190 e 191 (acme) e 290 (beta), telefoni Yealink
    T54W `80:5E:C0:AA:16:01` -> 190, Snom D785 `00:04:13:AA:16:02` -> 191 e Yealink T31P di
    beta. Le richieste partono dai container dei telefoni e alt con `run.sh prov-get` (una
    richiesta con `python3`, senza seguire i reindirizzamenti) e `prov-burst` (N richieste di
    fila). Tre operazioni nuove del relay (`telefoni-ruoli`, `stato-tenant`, `prov-registri`).
    Casi provati:
    - provisioning spento: 404; acceso dalla piattaforma: il file Yealink in HTTPS è 200 con
      `Cache-Control: no-store`, l'account di 190 e l'URL del token; lo scaricamento è annotato
      sul telefono;
    - 190 si registra con utente e password **letti dal file scaricato** e chiama 191, che si è
      registrato con le credenziali del file Snom (XML ben formato); il file comune
      `snomD785.htm` non ha password;
    - isolamento: token di un tenant con il MAC dell'altro e nome Snom per un MAC Yealink: 404;
    - telefono sconosciuto: 404, compare fra gli sconosciuti con User-Agent e suggerimenti,
      adottato riceve un file senza account;
    - `prov_scan`: 10 token inventati bloccano l'IP con ambito `web`, il token giusto riceve 403,
      lo sblocco REST rimette 200; 30 MAC sconosciuti dallo stesso IP non bloccano;
    - HTTP in chiaro: 403 «Provisioning solo in HTTPS» senza `Location`; permesso ma da un IP
      non fidato 403; con l'IP fra le reti fidate 200 e l'avviso 14 di `check-security`;
    - servizio `provisioning` «solo fidate»: `/_prov/` 403, il login del tenant dallo stesso IP
      200; reti del tenant: 404 senza evento e scaricamento rifiutato sulla pagina del telefono;
    - rotazione con grazia (il vecchio token serve un file con l'URL nuovo) e immediata (vecchi
      token 404); password rigenerata nel file successivo;
    - limite di frequenza: 61 richieste negative, almeno un 429 con `Retry-After`, nessun
      blocco, un file comune subito dopo è 200;
    - limite per interno e riferimenti: 409 con il testo del limite (anche abbassando i
      «Telefoni registrabili»), 409 alla cancellazione dell'interno con il telefono, telefono
      cancellato e file 404;
    - pannello: pagina «Telefoni» 200 con il tema, 403 senza `Phones`; pagina del telefono e
      anteprima senza password né token; URL mascherato con `Phones: Lettura`; TUI `--raw`
      con `phones_list`;
    - segreti: password (vecchia e nuova) e token assenti da `yggdrasil.log`, dai log dell'init,
      da `asterisk.log`, da `audit_log` e da `platform_audit`, che hanno le azioni attese;
    - tenant sospeso: 404, riattivato: 200.
    Limiti: nessun telefono fisico (SIPp e `python3`); il caso 14 usa un nome non riconosciuto,
    perché un file comune servito non conta per il limitatore.
16p. catalogo dei modelli e tasti programmabili (Fase 3, pezzo 2). Gira dentro la 16o, prima
    della sua pulizia: riusa `direct_tls`, la CA nei container SIPp, `prov-get` e l'URL del
    token. Interni 192-196 (e 197, creato e cancellato), lotto `p16p` (7160, slot 7161-7163),
    telefoni Grandstream GRP2614 -> 192, Fanvil X4U -> 193, Poly VVX450 ed EdgeE450 -> 194,
    Yealink W70B -> 195 con la linea 2 -> 196, Gigaset N870 -> 196 con la linea 2 -> 192; il
    «telefono di 190» è il T54W `80:5E:C0:AA:16:09` della 16o. Un sottocomando nuovo,
    `run.sh sipp-subscribe`, con lo scenario `subscribe.xml` (`SUBSCRIBE` con `Event: dialog`,
    digest, attesa del `NOTIFY`, poi `Expires: 0`). Casi provati:
    - catalogo con i sei produttori, linee, tasti e posizioni di linea; le basi DECT con 0 tasti;
    - pezzo 1 intatto: senza modelli né impostazioni nuove il file Snom non ha `fkey`,
      `time_24_format`, `user_ringer` e quello Yealink non ha `linekey`;
    - Grandstream, Fanvil, Poly (VVX ed Edge E) e Gigaset: file del telefono XML ben formati
      (`xml.etree`) con utente e password giusti, file comuni e master Poly senza password;
      192, 193 e 196 (linea 2 del W70B) si registrano con le credenziali **lette dai file**;
    - nomi ambigui: un nome Poly per il MAC Yealink e `<mac>.cfg` per il MAC Gigaset: 404, senza
      `prov_scan`;
    - W70B con `account.1` di 195, `account.2` di 196 e `handset.2.incoming_lines = 2`;
    - modello dei tasti del T54W (BLF 191, parcheggio 7161, chiamata rapida, segreteria, linea 1):
      il file ha i cinque tasti e 22 posizioni «nessuna funzione»; tasti propri con un solo BLF,
      poi il ritorno al modello;
    - BLF su Asterisk: hint di 191 e 7161 nel context `sys_internal` (acme ha anche le code,
      quindi gli hint degli interni stanno anche in `sys_agent`), `subscribe_context` sugli
      endpoint; `SUBSCRIBE` di 190 e della postazione 193 (context `desk_193`) per 191 e 7161:
      200 e un `NOTIFY` `dialog-info` con l'entità giusta;
    - validazione: 422 per BLF a un interno inesistente, slot fuori dai lotti, tasto 30 su un
      T54W, linea 3 su un T31G, tasti su un W70B; 409 per una linea in più verso un interno pieno;
    - orfani: 192 non si cancella (Grandstream e linea 2 del Gigaset); il BLF verso 197 cancellato
      sparisce dal file con l'avviso `tasto_orfano`;
    - impostazioni: `h12` e `ring2` nel tenant cambiano Yealink, Grandstream, Poly e Fanvil e non
      le basi DECT; l'override `h24` riporta solo il Grandstream a 24 ore; `PUT` senza
      `extra_lines` tiene la linea 2 del W70B;
    - pannello: scheda «Modelli dei tasti» 200, 403 senza `Phones`, `PUT .../keys` 403 con
      `Phones: Lettura`, pagina del W70B senza password; TUI `--raw` con `phone_keys_get`;
    - segreti e audit: password di 192-196 assenti dai log e dagli audit; `phone.keys`,
      `phone_template.set`, `phone_template.delete` presenti.
    Limiti: nessun telefono fisico (SIPp e `python3`): i nomi delle chiavi e i tasti sono
    provati sui file, non su un firmware.
16q. file personalizzati e firmware (Fase 3, pezzo 3). Gira dentro la 16o e prima della pulizia
    della 16p (che segue la 16q): riusa `direct_tls`, la CA nei container SIPp, l'URL del token
    e i telefoni T54W di 190 (`80:5E:C0:AA:16:09`), Snom D785 di 191, GRP2614 di 192 e VVX450
    di 194; il secondo tenant è beta. Un sottocomando nuovo, `run.sh prov-sum <nome> <GET|HEAD>
    <url> [user-agent] [intestazione]`, stampa intestazioni, dimensione e SHA-256 del corpo
    (un firmware non passa dal relay). Quattro firmware finti (5, 3, 2 e 1 MiB da
    `/dev/urandom`). Casi provati:
    - caricamento: 201 con lo SHA-256 di `sha256sum`, `<sha256>.bin` 0600 in una cartella 0700
      dell'utente di servizio, nessun `.upload-*` rimasto; lo stesso file con un'altra versione
      409, la stessa versione per lo stesso modello 422, SHA-256 sbagliato 422 senza file nuovo,
      versione con `/` 422, Fanvil 422; il controllo preventivo senza corpo
      (`POST /platform/firmware/check`) dà 204, 413 oltre i 512 MiB, 422 e 409 con un
      caricamento lento in corso; in HTTP/1.1 con `Expect: 100-continue` curl riceve il 422 anche con 3 MiB
      di corpo;
    - predefinito per il T54W: `static.firmware.url` nel file di 190; GET 200 con lo stesso
      SHA-256, `ETag`, `no-store`, nessun `Accept-Ranges`; `HEAD` con `Content-Length`; `Range` e
      `If-None-Match` ricevono 200 col corpo intero;
    - scelte del tenant (`off` toglie l'indirizzo e l'URL dà 404, `platform` lo rimette);
      isolamento con il token di beta; token inventato 404 con `prov_scan`, `short_id` inventato
      404 senza evento;
    - Grandstream (`P192`, `P232`, `P238`, `P6767`, il nome fisso `grp2600fw.bin`), Poly
      (`APP_FILE_PATH` senza token, `APP_FILE_PATH_VVX450` nel master comune), Snom
      (`snomD785-firmware.htm` 404 e poi 200, `update_policy` `auto_update`, nessuna chiave
      `firmware`); firmware scaricati con lo SHA-256 giusto;
    - stato dallo User-Agent (`da_aggiornare`, poi `aggiornato`); cancellazione in uso 409 con
      `in_use_by`, poi 204 e il file sparisce;
    - file personalizzati: «Aggiunte» Yealink in fondo al file, anteprima con `********`, la
      password vera solo nel file scaricato, editor senza password; nomi ostili (a capo, `<`,
      `&`, `"`) su una riga nel `.cfg` e XML Snom ben formato; 422 per sintassi (con la riga),
      `include`, `debug()`, variabile sconosciuta, cicli annidati, raddoppio di stringhe (in meno
      di 5 s, PID del servizio invariato), radice Snom sbagliata, frammento XML malformato, riga
      Yealink senza `=`; «File intero» Snom con `{{ generated }}`; ripiego Grandstream con
      `lines[1]` e l'avviso `file_personalizzato_non_valido` solo dopo lo scaricamento del
      telefono, tolto dal primo scaricamento riuscito; con `Phones: Lettura` l'anteprima del
      telefono e la sua pagina sono senza il template, con la nota; il sottocomando
      `render-template` del binario di release risponde in JSON;
    - backup: `phone_file_templates` dentro, collezione `firmware` e cartella fuori;
    - ritorno al predefinito: cancellati i template e tolte le scelte, gli SHA-256 dei file dei
      quattro telefoni sono quelli di prima;
    - permessi (`Phones: Lettura` vede l'elenco, 403 su sorgente, `PUT`, anteprima e scelta),
      pannello (schede e pagina di piattaforma 200, senza password), TUI `--raw` con
      `phone_files_list` e `firmware_library`, `check-security` (15 ok, avviso con la cartella
      0755, di nuovo ok), segreti e audit.
    Limiti: nessun telefono fisico e nessun firmware vero (file casuali); se un Yealink
    riscarica lo stesso firmware a ogni controllo si sa solo con l'hardware.
16r. SIP cifrato (Fase 3, pezzo 4). Gira dentro la 16o, dopo la pulizia della 16q: riusa
    `direct_tls`, la CA locale e il certificato di `$pv_dir` (fonte «panel»). Interni 185
    (obbligatoria), 186 (preferita), 187 (nessuna) e 188 (chiuso a TLS spento); telefoni Yealink
    T54W, Snom D785 e Grandstream GRP2614. SIPp 3.6.1 non ha il TLS: i telefoni sono
    `packaging/test/sipp/tlsphone.py` (python3 con `ssl` e `pylibsrtp`, lanciato con
    `run.sh py` e `run.sh pystart`; `run.sh put-file` porta i file nel container), che registra,
    chiama, risponde, trasferisce (REFER) e rimanda i pacchetti cifrati per provare l'SRTP vero.
    Due operazioni nuove di `mongo_rec`: `ruolo-interni-lettura` e `cifratura-forza`. Casi
    provati: accensione con impronta uguale a `openssl`, `tls/` 0700 e chiave 0600 letta da
    Asterisk; handshake con TLS 1.1 rifiutato e 1.2 e 1.3 accettati; validazioni a TLS spento;
    i tre interni con RTP o SRTP e 488 senza crypto dalla guardia `sys_secure`; trasferimento cieco da un interno
    obbligatoria; file dei telefoni (e Grandstream invariato); niente file cifrato in HTTP in
    chiaro; blocco e «Reti ammesse» su TLS; rilevamento `sip_password`; rinnovo con la
    chiamata UDP che non cade; rinnovo rotto (chiave sbagliata, scaduto); trunk TLS verso un
    operatore python che non scende su UDP e rifiuta un'altra CA; permessi; pannello e TUI;
    controllo 16 di `check-security` (ok, errore, avviso a 10 giorni); backup senza `tls/` né
    chiavi; spegnimento con riavvio di Asterisk (PID e istante d'avvio cambiati); interno chiuso;
    segreti assenti da log, audit e backup. Scostamenti dalla spec: caso 9 e interno chiuso
    accettano 401 o 403 (Asterisk sfida con 401 un endpoint senza auth), caso 13 usa il
    container `alt`, con TLS 1.3 l'handshake con la CA sbagliata finisce prima della chiusura
    di Asterisk. Il controllo 16 della 16m passa da 15 a 16 controlli.
16s. TFTP integrato e guida DHCP (Fase 3, pezzo 5). Gira dentro la 16o, dopo la 16r: riusa
    `direct_tls`, la CA locale e il provisioning di piattaforma. Interni 198 (nessuna cifratura),
    189 (poi obbligatoria) e 178; telefoni Yealink T54W, Snom D785 e Poly VVX450; due firmware
    finti (3 e 1 MiB). Client: tftp-hpa, curl e il tftp di busybox nel container SIPp
    (`run.sh tftp-get`) e `packaging/test/sipp/tftpclient.py` (`run.sh py`: opzioni a piacere,
    WRQ, TID sbagliato); la tabella nftables `inet ygg_tftp` si prova nel container del sistema,
    che gira già `--privileged` (le immagini di test hanno `nftables`). Casi provati: spento di
    default; accensione con `CapEff` a zero e unità e `pjsip.conf` invariati; file del telefono
    uguale all'HTTPS con i quattro client, OACK con le sole opzioni ricevute (`blksize` al
    massimo 1428, `tsize`, `timeout`), nome con `/` iniziale, modo `mail` rifiutato; file comune
    e Poly; rete non fidata (silenzio, `refused_untrusted`, nessun evento); token e nomi (`..`,
    `/etc/passwd`, `.boot`, MAC sconosciuto, forma Snom con il segmento in più); configurazione
    cifrata (ERROR 2 per `obbligatoria` e `preferita`, servita di nuovo con `nessuna`, avviso del
    controllo 17); WRQ e TID sbagliato (ERROR 5); firmware di 3 MiB con blksize 512 e 1428 e 17
    scaricamenti insieme (almeno uno riceve ERROR 0); reti del tenant; porta 6970, 69 e 5060 a
    422, reindirizzamento della 69; permessi; pannello e TUI; controllo 17 (errore con la 6970
    occupata, dalla REST); backup; segreti, audit e spegnimento. Scostamenti dalla spec:
    busybox è quello di Debian nel container SIPp (non quello di Alpine), il semaforo dei
    firmware si prova dal container del sistema con sorgenti 127.0.0.1-5 (il tetto è di 4 per
    IP), il Poly ha un interno suo (un interno ha un solo telefono registrabile) e il caso 8
    gira per ultimo perché spegne il TLS riavviando Asterisk. Limiti: nessun telefono fisico, i
    valori DHCP con `assumption` restano da confermare su hardware. I controlli di
    `check-security` della 16m passano da 16 a 17.
16t. Rubrica condivisa e nome del chiamante (Fase 3, pezzo 6). Gira dopo la «16o (fine)» e vuole solo
    la 16c (tenant acme e beta, trunk `prov`, sessioni, telefoni SIPp): indipendente da TLS e
    provisioning. Interni 176 e 177 (porte 5176 e 5177), rotte `ct16t` (DID 0612000176 a 176),
    `ct16t2` (DID 0612000177 a 177) e `ct16tu` (uscita `_3331234567`, prefisso 39). Strumenti
    nuovi: scenario `packaging/test/sipp/contacts16t/call-from.xml` (il provider chiama con
    numero e nome del `From` a scelta), `run.sh invite-from` e `run.sh invite-time` (il telefono
    SIPp legge il nome e l'istante dell'INVITE), operazioni `rubrica-ruoli` e `rubrica-seed` di
    `install-test.sh`, un piccolo inoltratore python3 che mostra la richiesta del listener. Casi
    provati: seed (Contacts Scrittura a `tenant-admin`, Nessuno a `privacy-admin`, seed 8,
    migrazione 18, indici); CRUD con rifiuti 422; permessi (Elenco: nessuna email né note, dettaglio
    403; senza modulo: 403); ricerca (accenti, AND, cifre, metacaratteri letterali, limiti);
    CSV (anteprima con errori di riga e colonna, Windows-1252 con 120 contatti, aggiornamento per
    ID, pagine da 50, esportazione con formule protette, «sostituisci» identico byte per byte,
    «sostituisci» con 10 righe, 413 e 422); nome in entrata (forme nazionale e internazionale,
    meno di 1 s, regola d'orario con una sola richiesta `d=extension:177` e una sola intestazione
    `X-Ygg-Key`, opzioni sempre, se_manca e mai, risposta 404 con corpo che non diventa il nome,
    numero sconosciuto, duplicati, UTF-8 e nome ostile ripulito senza che giri un comando,
    guasto del listener con chiamata entro 2 s e ripresa alla riscrittura); listener solo su
    127.0.0.1 con 403 a corpo vuoto senza chiave o con la chiave sbagliata; registro chiamate
    (nome e contatto in entrata e in uscita, censura senza `PersonalData`, CSV); Paese del tenant
    (CH e IT); isolamento fra tenant; pannello e TUI; backup e ripristino del tenant; riservatezza
    (nomi, numeri, email e chiave assenti dai log e da audit); `extensions.conf` identico a prima
    del primo contatto una volta tolti tutti i contatti. Misure: l'INVITE arriva al telefono 7 ms
    dopo quello al PBX con il nome trovato e 6 ms con il listener irraggiungibile. Scostamenti
    dalla spec (§19): ordine dei casi; nel caso 9 un inoltratore fa da listener per una sola
    chiamata (il vero non mostra le richieste); la risposta 404 con corpo viene da un ascoltatore
    di prova; il caso 20 non chiama via SIP un DID di beta (beta non ha trunk) e prova
    l'isolamento con le ricerche e con richieste dirette a `/cnam/<slug>`; il guasto del caso 15
    si rifà fino a 3 volte perché il servizio riscrive `YGG_LOOKUP` ogni 30 s; il registro si
    legge senza filtro sul numero. L'esportazione della rubrica dalla TUI
    (`contacts_export_path`) scrive in `/var/lib/yggdrasil/exports/<tenant>/` (cartelle
    `yggdrasil:yggdrasil` 0700 create dal servizio, file 0600, scrivibili con systemd e con
    OpenRC; la cartella di importazione resta in sola lettura per il servizio): la prova controlla
    percorso, proprietario e modo, intestazione e una riga per contatto, poi toglie il file; la
    sezione 21 controlla che tutto in `/var/lib/yggdrasil/exports` sia solo dell'utente di
    servizio. Limiti: nessun telefono fisico; vCard, Google e Outlook nel
    backlog; il nome si cerca solo in entrata; la verbosità di Asterisk non va alzata a 3 o più in
    produzione perché mostra la chiave del listener. La 16m non cambia (17 controlli).
16u. Contatti personali e legame utente-interno (Fase 3, pezzo 7). Gira subito dopo la 16t e,
    come lei, vuole solo la 16c (tenant acme e beta, trunk `prov`, sessioni, telefoni SIPp); usa
    gli aiuti della 16t (`ct_call`, `ct_json`, `ct_tui`…), che una 16t saltata lascia definiti.
    Interni 178 (porta 5178) e 179 (porta 5179), 180 (postazione senza telefono) e 181 (senza
    rotte, creato e cancellato nel caso 18); ring group `rg16u` (178 e 179 insieme); orario
    `pc16usempre`; rotte `ct16u` (DID 0612000178 a 178), `ct16u2` (DID 0612000179 a 179, con la
    regola d'orario verso 178 accesa e spenta) e `ct16u3` (DID 0612000180 a `rg16u`). Utenti
    `pc178` e `pc179` senza ruoli e `pc16u-registro` (Cdr, PersonalData, ActiveCalls e Contacts:
    Lettura), creati con mongosh dall'operazione `personali-utenti` di `install-test.sh`; gli
    script python3 e i CSV sono generati dentro la sezione. Casi provati (spec §18):
    preparazione con lo SHA-256 di `extensions.conf` prima del primo legame; migrazione 19 con
    gli indici e il seed ancora alla versione 8; accesso senza moduli (atterraggio su «I miei
    contatti», `/me` senza interno, 403 su rubrica e interni, 401 senza sessione); legame (409
    per utente o interno già legati, 422 per postazione e utente inesistente, 403 senza
    Extensions, nome e opzioni dell'interno che non toccano il legame); CRUD personale con
    rifiuti 422 e `extensions.conf` invariato; isolamento fra utenti (stesso 404 per l'id altrui
    e per quello inesistente, cancellazione multipla a 0); l'amministratore non legge (né `/me`
    né rubrica condivisa, `owner` nel corpo o nella query ignorato); nome personale prima di
    quello condiviso, solo personale, scelta spenta e riaccesa; ring group (nome condiviso a
    entrambi); regola d'orario (nome di 178 quando la regola porta a 178, una sola ricerca per
    chiamata dai contatori); opzioni del tenant `se_manca` e `mai`; registro e chiamate attive
    senza nome né id personali; configurazione invariata (scollegato 178 e senza contatti
    condivisi lo SHA-256 torna quello di prima); limiti (413, 422 per le righe e per i 2000
    contatti, nulla scritto); CSV con BOM, `;` e `'+39…` reimportato in «sostituisci» con
    `dry_run` senza differenze; «cancella tutti»; interno cancellato con i contatti che restano;
    utente rimosso da `users` con legame orfano senza nomi e pulizia al riavvio; backup e
    ripristino del tenant con contatti, legame e nome personale che tornano; pannello (gruppo
    «Personale», «Utente collegato») e TUI (`extension_linkable_users`, `extension_link_set`,
    nessuna operazione sui contatti personali); isolamento fra tenant; riservatezza (nomi,
    numeri, email e note assenti dal log del servizio, da `audit_log` e dal log di Asterisk,
    azioni di audit presenti, comprese `personal_contacts.import` e `personal_contacts.delete`
    da un'importazione e una cancellazione multipla vere). Scostamenti dalla spec (§18): ordine
    1-12, 14, 13, 15-23 (il caso 13 vuole zero contatti condivisi); il caso 14 legge le chiamate
    attive durante una chiamata di 8 s come quella del caso 7; nel caso 19 i telefoni di 178 e
    179 si registrano di nuovo dopo il riavvio; il caso 22 non chiama via SIP un DID di beta
    (beta non ha trunk) e prova l'isolamento con richieste dirette a `/cnam/beta` con la chiave
    vera letta via ARI. Il ruolo di `pc16u-registro` ha anche Contacts: Lettura perché senza il
    registro nasconde l'id del contatto (spec del pezzo 6, §11); prima del confronto finale di
    `extensions.conf` la sezione rimette nome e opzioni di 178 (il nome è nel dialplan con
    `CALLERID(name)`, `max_devices` nei passi di `YGG_DIAL`); il contatto personale nel backup si
    cerca per nome, cognome ed email, campi separati del BSON. Limiti: nessun telefono fisico;
    nome personale solo quando la destinazione della rotta è un interno; il nome segue la
    chiamata; chi gestisce server, database e backup legge tutto; gli utenti si creano in
    MongoDB. La 16m non cambia (17 controlli).
16v. Directory per i telefoni (Fase 3, pezzo 8). Gira dopo la 16u e prima dei controlli finali e
    vuole solo la 16c (tenant acme e beta, sessioni, telefoni SIPp). La «16o (fine)» rimette
    `direct_http`, quindi la 16v rifà da sé quello che la 16o prepara: certificato per l'IP del
    container e 127.0.0.1 firmato dalla CA della sezione 4, la CA ai container SIPp, `direct_tls`
    su 0.0.0.0 (HTTPS 8443) e il provisioning di piattaforma; alla fine rimette `config.toml` e
    `direct_http`. Usa gli aiuti delle 16e, 16m, 16n, 16o, 16p, 16q, 16s, 16t e 16u, che una
    sezione saltata lascia definiti. Risorse: interni 161 (Paola Diretti, legato a `pd161`), 162
    (nome ostile: virgolette, `<`, `&`, Unicode) e 163 (postazione, registrata dalla porta
    5163); utenti `pd161` senza ruoli e `dv16v-tecnico` (ruolo `dv16v-lettura`, Phones:
    Lettura), creati con mongosh dall'operazione `directory-utenti` di `install-test.sh`;
    telefoni Yealink T54W e Snom D785 su 161, Grandstream GRP2614, Fanvil X4U e Poly VVX 450 su
    162, Yealink T46U sulla postazione 163, MAC con il prefisso `aa:19` e un MAC sconosciuto;
    rubrica con «Centralino Bianchi» (02 7654321), «Bureau Dupont» (+33 1 23456789) e, dal caso
    8, 60 contatti «Prova16v NN»; contatto personale «Studio Verdi» di `pd161`. Numeri, MAC,
    nomi e utenti verificati liberi nell'intero script. I file XML e JSON si validano nel
    container SIPp che li ha scaricati con `packaging/test/sipp/directory16v.py` (XML ben formato
    e struttura degli esempi del Task 1, copiati in `packaging/test/sipp/directory16v/`). Casi
    provati (spec §19): migrazione 20 con il seed ancora 8, predefiniti, URL d'esempio con il
    token solo per `Scrittura`, 422 fuori dai limiti; directory salvata spenta con i sei file
    allo SHA-256 di prima e `dir/` a 404 senza evento; accensione con audit e le chiavi di
    Yealink (`remote_phonebook.data.1..2`, `flash_time` 3600), Snom (`setting-files`,
    `dkey_directory`), Grandstream (`P330`-`P332`) e Poly, Fanvil invariato; interni Yealink con
    il nome ostile e l'escape giusto; rubrica e numero da comporre (`027654321`, `0033…`,
    `outside_prefix` 0 solo sugli esterni); ricerca per nome e per cifre sul minibrowser Snom e
    sul JSON, `q` vuoto e di 101 caratteri; personali con il consenso (riga «I miei contatti»
    dopo il legame, elenco vuoto con la scelta spenta, «Studio Verdi» con la scelta accesa, file
    di configurazione invariato fra le due); limite di 50 voci con il taglio, `truncated` e
    `rubrica_tagliata`, tbook Snom con prima interni e personali; tbook, menu, pagine di 20 voci
    con «Avanti» e maschera di ricerca Snom; Grandstream, Fanvil e Poly (`000000000000-directory.xml`
    404, `PUT` 405); JSON con lo schema, `list`, `page` e `q`, senza email né note; produttore
    sbagliato e nome inventato 404 senza evento; token sconosciuto con `prov_scan`, MAC fuori
    inventario fra gli sconosciuti, token di beta con il MAC di acme; postazione occupata da 161
    con `*11` senza personali e senza la riga; HTTP in chiaro dalla rete fidata con i personali
    vuoti e `scheme` `http`, 403 da un IP non fidato; canale sicuro (403
    `SECURE_CONFIG_REFUSED` in HTTP con `last_refused`, 200 in HTTPS); TFTP (ERROR 1 senza
    evento, configurazione servita con gli stessi byte dell'HTTPS); elenchi del tenant spenti;
    `ETag`, 304 con `unchanged` e `ETag` nuovo dopo una modifica; tasto «Rubrica» (Yealink
    `linekey.3`, Snom `fkey`, Poly `tasto_orfano`, orfano con la directory spenta) e
    `{{ directory.json_url }}` nelle «Aggiunte» con l'anteprima a `<token>`; accesso registrato
    (dettaglio e pagina del telefono senza campi personali, `phone_directory_last` di `pd161`,
    `null` per l'amministratore); 121ª richiesta in un minuto a 429 senza evento e reti del
    tenant con `last_refused`; pannello (card, riquadro, Switch) e TUI (`directory_settings_get`,
    `directory_settings_set`, negata senza Phones: Scrittura); backup e ripristino del tenant con
    impostazioni, legame e scelta; spegnimento con i sei file di nuovo allo SHA-256 dell'inizio e
    `dir/` a 404; riservatezza (nomi e numeri dei personali, `bianchi`, `7654321` e il token
    assenti dal log del servizio e da `audit_log`, nessun audit degli scaricamenti). Scostamenti
    dalla spec (§19), annotati in testa alla sezione: nel caso 2 non c'è un binario del pezzo 7
    da confrontare, lo SHA-256 si prende senza il documento delle impostazioni e si confronta
    con la directory salvata spenta e nel caso 27; nel caso 3 il Fanvil non ha chiavi della
    rubrica (vincolo 13 del Task 1) e il suo file resta uguale; nel caso 6 Yealink non fa
    ricerche remote (vincolo 1) e la ricerca si prova sul minibrowser Snom e sul JSON; nel caso 9
    la maschera Snom ha `InputToken` `__X__` nell'URL, non `QueryStringParam`; ordine 1-14, 18
    (prima del riavvio di Asterisk del caso 16), 15, 16, 17, 19-23, 25-27 e per ultimo il 24, che
    cerca nel log tutto quello che la sezione ha fatto. `last_directory` si scrive al più una
    volta al minuto con IP e formato uguali: dove un caso lo legge, una richiesta dal container
    alt precede quella dal container dei telefoni (così anche lo scaricamento del Fanvil dopo
    l'accensione); `phone_directory` assente in `GET /api/v1/me/settings` vale spenta (il servizio non scrive la
    scelta spenta). Limiti: nessun telefono fisico, la prova legge i file come il telefono e li
    confronta con gli esempi del Task 1; le parti **[ASSUNZIONE]** dei formati (prove
    preliminari) restano da confermare su hardware; nessun telefono manda `If-None-Match` secondo
    la documentazione, il 304 si prova con `curl`. La 16m non cambia (17 controlli).
f4a. Utenti e ruoli (Fase 4, pezzo 1). Gira dopo la 16v e prima dei controlli finali e vuole
    solo la 16c (tenant acme e beta, amministratore della piattaforma); fa login propri di
    `mrossi` e della piattaforma, perché le sezioni precedenti possono averne chiuso le sessioni.
    Tutto passa dall'API v1 (`/api/v1`, cookie `ygg_session` = `<slug>.<token>` del login) salvo
    interni e contatti personali (REST di oggi), la TUI (`yggdrasil tui --raw`) e due letture in
    MongoDB dalle operazioni `f4a-stato` e `f4a-audit` di `install-test.sh`. Risorse: interno
    147, utenti `operatore` (ruolo `centralinista`: Extensions Lettura, Contacts Scrittura),
    `legato-f4a` (legato al 147, con un contatto personale e la scelta del nome personale) e
    `riserbo-f4a` (creato dalla piattaforma, poi `privacy-admin`), verificati liberi nell'intero
    script; nessuna password né cookie nel log del test (le password generate sono oscurate nei
    corpi stampati). Casi provati (spec §17): OpenAPI 3.1 pubblica con la versione del pacchetto
    e esattamente le 20 rotte; 401 `unauthenticated` senza sessione, 403 `tenant_mismatch` con
    `Yggdrasil-Tenant: beta`, 404 e 405 in JSON; ruolo «Centralinista» creato e modificato, nome
    doppio 409 `duplicate`, ruolo con `PersonalData: Lettura` 403 e non creato, ruolo di sistema
    non modificabile, catalogo dei 19 moduli; `operatore` con la password generata (20
    caratteri dell'alfabeto leggibile) e il cambio obbligatorio: la sessione limitata legge solo
    `GET /api/v1/me`, riceve 403 `password_change_required` dalla v1, 403 dalla REST, il
    reindirizzamento a `/acme/password` dal pannello e il rifiuto dalla TUI; dopo il cambio la
    stessa sessione legge gli interni e non li scrive (403); paginazione con `limit=1` che
    attraversa tutti gli utenti senza ripetizioni, `limit=201` e cursore illeggibile 400;
    disattivazione con la sessione aperta a 401 subito (v1 e REST), login rifiutato con la
    stessa risposta della password sbagliata, riattivazione; `mrossi` non disattiva, non
    cancella e non cambia i ruoli di se stesso (403); 409 `last_user_manager` quando la
    piattaforma toglie i ruoli all'unico gestore di beta; la piattaforma crea `riserbo-f4a` e gli
    assegna `privacy-admin`, `mrossi` non lo modifica, non ne reimposta la password e non gli
    toglie il ruolo (403); la piattaforma reimposta la password di `mrossi`, la sua sessione cade
    (401), la vecchia password non entra e la nuova apre la sessione limitata, che `mrossi`
    libera rimettendo `password123`; cancellazione di `legato-f4a`: 204, 404, sessione a 401,
    interno senza utente, `extensions.conf` di nuovo allo SHA-256 di prima del legame, in MongoDB
    nessun utente, ruolo, sessione, contatto, scelta né legame; TUI di `mrossi` con le azioni
    permesse uguali alla v1 (`riserbo-f4a` senza modifica, reimpostazione né ruoli), TUI di
    `operatore` rifiutata; pulizia con 409 `in_use` sul ruolo assegnato; audit del tenant e della
    piattaforma con tutte le azioni (`user.*`, `role.*`, `tenant_user.*`, attore
    `piattaforma:<id>`), nessun hash e nessuna password della sezione nell'audit né nel log del
    servizio. Scostamenti dalla spec (§17), annotati in testa alla sezione: nel caso 7 chi agisce
    con `Users: Scrittura` propria è lui stesso un gestore e su di sé riceve 403, quindi il 409 si
    prova con la piattaforma (§6.5 vale anche per lei) sul tenant beta; nel caso 8 la password
    reimpostata di `mrossi` è scelta e poi rimessa a `password123`, che usano la TUI e le sezioni
    successive; ordine 1-9, 11, pulizia e per ultimo il 10.
    Sintomo se due ruoli scritti a mano nel tenant hanno lo stesso nome: la migrazione 9 non crea
    l'indice unico `name_1` sui ruoli (errore `E11000 duplicate key` con `index: name_1` nel log
    all'avvio o alla migrazione del tenant); si rinominano i ruoli doppi e si riavvia.
f4b. Applicazioni, token e prime risorse della v1 (Fase 4, pezzo 2). Gira dopo la f4a e prima
    dei controlli finali e vuole solo la 16c (`[f4b]=16c`); fa login propri di `mrossi` di acme
    e di beta e della piattaforma. Tutto con `curl` sulla v1, salvo le pagine e le server
    function del pannello, la TUI (`yggdrasil tui --raw`) e l'operazione `f4b-registri` di
    `install-test.sh`, che legge da MongoDB le voci d'audit `application.*` e quelle con attore
    `applicazione:<id>` e i documenti di `app_tokens`. Risorse: applicazioni `f4b-gestionale`,
    `f4b-privata` e `f4b-utenti` (le ultime due rifiutate), utente `f4b-utente` con il ruolo
    `f4b-ruolo` (solo `Contacts: Elenco`), interno 148 (porta 5098) e DID `0612000148`,
    verificati liberi nell'intero script. Un token non passa mai sulla riga di comando: va a
    `curl` da un file d'intestazioni (`-H @file`, modo 600); `f4b_show` oscura `value`, le
    password e ogni token intero nei corpi stampati, e la risposta di creazione si cancella
    appena letto il valore; su un 429 inatteso la richiesta riprova dopo `Retry-After` e lo
    scrive nel log. Casi (spec §18): applicazione con `Contacts: Scrittura`, `Cdr: Lettura`,
    `ActiveCalls: Elenco` creata e modificata, `PersonalData` oltre i propri livelli 403,
    `Users` 422 su `grants`; token con `value` nella sola risposta di creazione (forma
    `yggt_acme_<16 esadecimali>_<43 alfanumerici>`) e dettaglio con prefisso e stato `active`,
    senza valore né hash; col token `GET /api/v1/credential`, un contatto scritto, letto,
    cercato e cancellato, import CSV in prova e vero, export, bulk-delete; chiamata SIPp dal
    provider all'interno 148 con 2 canali durante e 0 dopo, numero esterno mascherato per il
    token e completo per la piattaforma; storico col cursore (`limit=1`), dettaglio con il
    record mascherato ed export CSV mascherato; 403 `forbidden` su utenti e applicazioni, 403
    `user_required` su `/me` e `/me/contacts`, 401 sulle rotte della piattaforma e sulle cinque
    rotte interne del pannello; `Yggdrasil-Tenant: beta` 403 `tenant_mismatch` e nessun dato di
    beta; rotazione (il token revocato dà subito 401 `token_revoked` con
    `WWW-Authenticate: Bearer`, la seconda revoca 204 senza audit), scadenza a 8 s (`token_expired`),
    scadenza nel passato 422, sospensione (`application_disabled`) e riattivazione; raffica di 150
    richieste su 30 thread con solo 200 e 429, almeno 60 di 200 e `Retry-After` ≥ 1; v1, server
    function della pagina e TUI con lo stesso elenco e gli stessi esiti di permessi, `f4b-utente`
    rifiutato su tutte e tre; blocco dei token sbagliati da `$PBX_IP` (non fidato, con
    `behind_proxy` acceso per breve tempo come nella 16m): 12 token scaduti non bloccano e non
    fanno eventi, 10 token sbagliati (malformato, segreto sbagliato, sconosciuto, tenant
    inesistente) danno 401 e il blocco `web_login`, dopo il quale anche il token giusto ha 403;
    gli eventi con sorgente `api` si leggono dalla server function della pagina «Sicurezza»;
    sblocco e ripristino della configurazione; in `app_tokens` solo lo SHA-256 del segreto, nel
    backup manuale `applications.bson` e `app_tokens.bson` con id e hash e nessun segreto;
    cancellazione dell'applicazione (token 401, applicazione 404); audit con tutte le azioni
    `application.*` (una sola `token_revoke`) e le scritture del token con attore
    `applicazione:<id>`; nessun segreto né token in audit, log del servizio e dell'init e log
    della prova. Ordine: 0-7, 9, 8, 10a, pulizia, 10 (il backup prima della cancellazione,
    audit e log per ultimi); il caso 7 aspetta 7 s perché il secchiello sia pieno. Due riavvii
    del servizio in più (caso 8). Esito: 187 verifiche su debian-12 e alpine-3.22.
    Sezioni convertite alla v1 nel pezzo 2, con gli stessi controlli di prima: 16c, 16r e 16u
    (chiamate attive, `items` invece di `calls`), 16t (rubrica: `PATCH`, `bulk-delete`, errori
    in `error.field` e `error.rows`, pagine col cursore; il confronto byte per byte dell'export
    usa la v1 contro la rotta interna), 16u e 16v (contatti personali e scelte su
    `/api/v1/me/contacts` e `/api/v1/me/settings`), f4a (contatto personale e scelta personale;
    il confronto dell'OpenAPI esclude le rotte del pezzo 2; catalogo di 20 moduli). Le rotte
    interne del pannello restano provate dove già lo erano: export dello storico nella 16l e
    nella 16t, export e import della rubrica nella 16t, export e import dei personali nella
    16u. Il seed delle ACL finisce alla versione 10 (16t, 16u e 16v).
f4c. Eventi in tempo reale (Fase 4, pezzo 3). Gira dopo la f4b e prima dei controlli finali e
    vuole solo la 16c (`[f4c]=16c`); fa login propri di `mrossi` di acme e di beta e della
    piattaforma. Client: `/root/f4c-ws.py`, scritto dalla sezione con la sola libreria standard
    di python3 (nessun pacchetto nuovo nelle immagini: `curl` 7.88 di debian non ha
    WebSocket, `websocat` non è in debian-12). Apre `ws://` o `wss://` (certificato non
    verificato), manda l'intestazione, il cookie o il messaggio `auth`, sottoscrive, risponde ai
    ping, scrive ogni messaggio ricevuto in `/root/f4c-<nome>.jsonl` (`{"ping": true}` per i
    ping del server) e la chiusura in `/root/f4c-<nome>.close.json` (`code`, `reason`, `by`,
    `at`; per un'apertura rifiutata `http_status`, `body` e `www_authenticate`). Il token si
    legge da un file (modo 600) e non compare mai sulla riga di comando né nell'output
    (`f4c_show` oscura ogni token intero). Scenario SIPp nuovo `sipp/uas-hold.xml`: il telefono
    risponde, dopo 2 s manda un re-INVITE `sendonly` (attesa), dopo altri 2 s uno `sendrecv`
    (ripresa), poi aspetta il BYE di chi ha chiamato. Risorse: applicazioni `f4c-eventi`
    (`ActiveCalls: Elenco`, `Extensions: Elenco`), `f4c-chiamate` (solo `ActiveCalls`) e
    `f4c-interni` (solo `Extensions`), utente `f4c-privacy` (`tenant-admin` e `privacy-admin`
    dalla piattaforma: `privacy-admin` da solo non ha `ActiveCalls`), interni 149 e 151 (porte
    5099 e 5100), DID `0612000149`, chiamante esterno `0699887766`, verificati liberi
    nell'intero script. Casi (spec §15): catalogo dei tipi (nove dal pezzo 6: `presence.changed` non
    permesso senza `Presence`, e rifiutato in `denied` dal `subscribe ["*"]`) con `allowed` per credenziale e
    le due rotte degli eventi nell'OpenAPI; primo messaggio `auth`, `subscribe ["*"]`,
    `authenticated`, `subscribed` e istantanea con 149 `offline` (la sezione aspetta, con
    client brevi e al più 75 s, che l'istantanea abbia 149: l'elenco degli interni si rilegge
    ogni 60 s); registrazione di 149 (`extension.state` `registered`, `idle`); chiamata dal
    provider al DID con `call.started`, `call.ringing`, `call.answered`, `call.ended`
    (`answered`) e `extension.state` `ringing`, `busy`, `idle`, controllando l'ordine di
    ciascuna delle due sequenze (vengono da due fonti), il chiamante mascherato in ogni evento e
    `call.ended` uguale a `GET /api/v1/cdr/{id}`; lo stesso flusso col cookie di `f4c-privacy`
    con il numero completo, e 403 con l'`Origin` di un altro sito; trasferimento cieco
    (`uas-refer.xml`) con `call.transferred` `blind`, un solo `call.answered` e nessun
    `call.held` né `call.resumed`; attesa e ripresa con `party` 149; isolamento (una chiamata di
    beta-100 verso se stesso non arriva ad acme, `Yggdrasil-Tenant: beta` 403
    `tenant_mismatch`, `call.*` col token senza `ActiveCalls` in `denied`); ripresa con
    `resume_after` senza buchi né doppioni e, con un id inventato, `resumed: false` e
    istantanea; revoca del token (4401 `token_revoked` entro 2 s) e sospensione
    dell'applicazione (4401 `application_disabled`); ingresso (token nella query ignorato, 4408
    `auth_timeout`, token sbagliato nel primo messaggio con 4401 e un evento `api` nel
    rilevamento, che da 127.0.0.1 ha esito `ignorato_fidato`, `ping`/`pong`, un ping del server
    entro 35 s); nessun token nel log del servizio né nei file del client, nessun numero
    esterno nelle righe del modulo degli eventi. La f4a esclude le due rotte degli eventi
    (`GET /api/v1/events` e `/api/v1/events/types`) dal confronto dell'OpenAPI, come quelle del
    pezzo 2. Esito: 117 verifiche su debian-12 e su alpine-3.22.
f4d. Chiamate degli interni in Stasis (Fase 4, pezzo 4). Gira dopo la f4c e prima dei
    controlli finali e vuole solo la 16c (`[f4d]=16c`); fa login propri di `mrossi` e della
    piattaforma e riscrive il client degli eventi della f4c (`/root/f4c-ws.py`) se la f4c è
    saltata. Il bridge del server si legge da Asterisk (`ygg-call-…` `mixing` con chi chiama e la
    gamba `Local/…@tenant-acme-sys_dleg`); la strada del `Dial()` classico (il ripiego) si ottiene
    fermando il server con `kill -STOP` del PID di `yggdrasil`: Asterisk è un processo figlio e
    resta acceso, il WebSocket resta aperto e scade la guardia di 3 s. Il `kill -CONT` sta in
    `restore_on_exit`, così un controllo fallito non lascia il server fermo. Telefoni: 152
    (porta 5111) è un `vmphone.py` (chiama, trasferisce con `REFER`, riaggancia, dà il codice
    finale); 153 (5112) e 154 (5113) sono UAS di SIPp, e 153 occupato è un `vmphone.py` sulla
    stessa porta. Il provider chiama da un `vmphone.py` (`0699887755`); il trunk `prov` risponde
    con lo scenario nuovo `sipp/uas-early.xml` (183 Session Progress con SDP e l'audio di
    `g711a.pcap` per 2 s, poi 200, ACK, attesa del BYE; il From dell'INVITE ricevuto si legge
    con `run.sh invite-from`) o con un `vmphone.py` occupato. Risorse: applicazione `f4d-eventi`
    (`ActiveCalls: Elenco`, `Extensions: Elenco`), interni 152, 153 e 154, DID `0612000152`
    verso 152, numeri in uscita `0155500152` e `0155500154` (cellulare di 154), verificati liberi
    nell'intero script. Casi (spec §18): (1) preparazione; (2) `sys_dial` e `sys_dleg` nel
    dialplan, nessun `Dial(` fuori, `yggdrasil-calls` in `ari show apps`, hint di 152; (3)
    interna risposta 152 → 153 con bridge `ygg-call-` e gamba, hint `InUse`, CallerID, storico
    `answered` con `talk_ms` > 0, eventi `call.*` una volta ciascuno e nessuno con un `Local`;
    (4) dal provider al DID di 152 con il numero mascherato negli eventi, 152 verso l'esterno con
    183 e audio prima del 200 attraverso il bridge, CallerID in uscita, cellulare di 154 via
    Stasis; (5) codici sulle due strade (V10): 153 occupato 486, 154 non registrato, trunk
    occupato 486, nessuna risposta con la voicemail (200 e `outcome` della voicemail), gli stessi
    con il server fermo; (6) attesa con `uas-hold.xml` (`call.held` e `call.resumed` con `party`
    153); (7) trasferimento cieco del chiamato (il `;2` è il trasferito, `call.transferred`
    `blind`, la conversazione resta nel bridge del server) e di chi chiama (`StasisStart` con
    `replace_channel`, il canale di chi ha trasferito chiuso); (8) server fermo: chiamata
    collegata dal `Dial()` classico senza bridge `ygg-call-`, stesso CallerID in uscita, record
    dello storico con `callee` 153, ripresa con `kill -CONT`, chiamata successiva di nuovo nel
    bridge, riconnessione di ARI mentre squilla; (9) nessun numero esterno nelle righe del modulo
    `calls` del log. Scostamenti in testa alla sezione: «non registrato» è 154, che si registra
    solo al caso 7; i codici della strada classica si misurano nella stessa prova con il server
    fermo. Esito: 169 verifiche su debian-12 e su alpine-3.22.
f4e. Comandi sulle chiamate (Fase 4, pezzo 5). Gira dopo la f4d e prima dei controlli finali e
    vuole solo la 16c (`[f4e]=16c`); fa un login proprio di `mrossi` e riscrive il client degli
    eventi della f4c (`/root/f4e-ws.py`). I comandi partono dalla v1 col token
    dell'applicazione `f4e-crm` (`CallControl: Scrittura`, `ActiveCalls: Elenco`, `Cdr:
    Lettura`), letto da un file d'intestazioni; `f4e-lettore` (solo `ActiveCalls: Elenco`) serve
    al 403. Telefoni: 156 (porta 5115), 157 (5116) e 158 (5117) sono `vmphone.py`, con il comando
    nuovo `answer` per rispondere a una chiamata che squilla nel modo `ring`; il trunk `prov`
    risponde con un `vmphone.py` del provider. Il tono del server (ripiego di V2) e la musica
    d'attesa si contano dai pacchetti RTP che arrivano al telefono o al provider. Risorse,
    verificate libere nell'intero script: interni 156, 157 e 158, numero esterno `0699887756`,
    CallerID in uscita di 156 `0612000156`, numero senza strada `5999156`, interno inesistente
    `1569`. Casi (spec §18): (1) preparazione; (2) `CallControl` nei moduli, le nove rotte
    nell'OpenAPI, 401, 403, 422 su `to` e su `extension`, 404 per un `id` inventato; (3)
    click-to-call di 156 verso `0699887756`: squillo col CallerID del numero, tono dopo la
    risposta, INVITE al provider col CallerID in uscita di 156, bridge `ygg-call-ygg-c2c-…`,
    `talking` e `click_to_call`, `call.started`/`ringing`/`answered` con lo stesso `id`; (4)
    attesa con `ygg-hold-…` e musica verso il provider, `call.held`, ripresa, 409 `not_held`;
    (5) cieco a 157 con BYE a 156 e `call.transferred` `blind`; (6) riaggancio, BYE, storico con
    i passi `click_to_call` e `transfer`, nessun `ygg-` rimasto; (7) assistito di 158 verso 156
    su una chiamata 157 → 158 dal telefono, `complete`, `call.resumed` e `call.transferred`
    `attended`; (8) annullamento automatico con 156 che rifiuta (486); (9) click-to-call senza
    strada (156 non squilla, `failed`) e senza risposta (`no_answer` dopo 30 s); (10) chiamata
    servita dal ripiego con il server fermo (`kill -STOP`, `kill -CONT` in `restore_on_exit`):
    409 `call_not_controllable`; (11) nessun numero esterno né CallerID nelle righe dei moduli
    `calls` e `call_control` né nell'intero log del servizio, voci `calls.*` dell'audit senza
    `0699887756`. Le attese sui bridge usano `wait_for` invece di pause fisse. Esito: 166
    verifiche della sezione su debian-12 e su alpine-3.22 nei giri completi.
f4f. Presenza e non disturbare (Fase 4, pezzo 6). Gira dopo la f4e e prima dei controlli finali
    e vuole solo la 16c (`[f4f]=16c`); fa login propri di `mrossi` in `acme` e in `beta` e della
    piattaforma e riscrive il client degli eventi della f4c (`/root/f4f-ws.py`). Le richieste
    partono dalla v1 col token dell'applicazione `f4f-crm` (`Presence: Scrittura`, `Extensions:
    Elenco`, `Cdr: Lettura`), letto da un file d'intestazioni; `f4f-lettore` (solo `Extensions:
    Elenco`) serve al 403. Lo stesso token apre il client degli eventi sottoscritto a
    `presence.*` ed `extension.state`; gli `id` delle chiamate li legge un secondo client con la
    sessione di `mrossi` (`call.*`). Telefoni `vmphone.py`: 166 (porta 5118, con la casella e
    «casella se non risponde»), 167 (5119, con il PIN della postazione) e la postazione 169
    (5121) registrati; 168 (5120) chiama ma non si registra mai (l'operatore non registrato delle
    code). Le spie si leggono con una sottoscrizione breve (`subscribe.xml`): lo stato del primo
    NOTIFY è quello del device. Un canale di log verboso della sezione
    (`/var/log/yggdrasil/asterisk-f4f.log`) conta suoni, marcatori `YggStep`, `Dial` verso i
    telefoni e ingressi in Stasis. Risorse, verificate libere nell'intero script: interni 166,
    167, 168, postazione 169, interno inesistente 999, ring group `f4fgruppo` (1660), code 1661
    (solo 168) e 1662 (solo 167), PIN 73916716. Casi (spec §18): (1) preparazione; (2)
    `Presence` nei moduli, le tre rotte nell'OpenAPI, 401, 403, 422 su `status` e sul corpo
    vuoto, 404 per 999 e per la postazione; (3) `*78` da 166: suono, `presence.changed` con
    `source: phone`, `extension.state` con `dnd: true`, copia e chiave; (4) spia `*76166`
    `confirmed`, `terminated` dopo `*79`; (5) 167 chiama 166 in non disturbare: nessun `Dial`
    verso 166, nessun ingresso in Stasis, casella con il saluto «non disponibile», passo `dnd`
    nello storico, stesso `id` negli eventi; (6) 168 senza casella in non disturbare dall'API
    (`source: api`, audit `presence.dnd`): 486; (7) ring group con 166 in non disturbare: squilla
    solo 167; (7b) tutti i membri in non disturbare: 486 subito; code: operatore registrato in non
    disturbare, uscita a tempo (`TIMEOUT`, dopo più di 6 s); operatore non registrato in non
    disturbare, device `Custom:ygg-dndq-acme-168` `INUSE` e uscita a tempo; spento, `JOINEMPTY`
    subito; (8) `PATCH {"dnd": false}`: spia `terminated` e 166 squilla di nuovo; (9) `*76166` da
    167 rifiutato; (10) 167 alla postazione con `*11`: `desk: "169"`, `*76` dalla postazione,
    spia `*76169` accesa, nessuno squillo né su 167 né sulla postazione, `*12` spegne solo la
    spia della postazione; (11) stato manuale `meeting` con `changed: ["status"]`, instradamento
    invariato; (11b) `*78` dal telefono e subito un `PATCH` off: alla fine copia, chiave e spia
    spente; (12) riavvio del servizio e di Asterisk: copia, chiave e spia invariate; (13) un
    client di `beta` non riceve gli eventi di `acme`, audit `presence.*` solo per i cambi
    dell'API, nessun PIN nei log del servizio. Esito: 180 verifiche della sezione su
    debian-12 e 180 su alpine-3.22 nei giri completi.
f4g. Configurazione del tenant nella v1 (Fase 4, pezzo 7a). Gira dopo la f4f e prima dei
    controlli finali e vuole solo la 16c (`[f4g]=16c`), di cui usa il trunk `prov` approvato.
    Le richieste partono dal token dell'applicazione `f4g-config` (`Extensions`, `Trunks` e
    `Routes`: Scrittura; `Cdr`: Lettura), letto da un file d'intestazioni; `f4g-lettore` (solo
    `Extensions: Elenco`) serve al 403. Diagnostica `f4g_show` (cioè `v1_show` con i token
    oscurati) prima di ogni `check`. Risorse, verificate libere nell'intero script: interni 173
    e 174, postazione 175 (porte 5122-5124), trunk `f4gtrunk`, rotte `f4gout` (`_0173X.`,
    priorità 173, trunk `prov`) e `f4gin` (DID `0612000173`), classe `f4gclasse`, orario
    `f4gorario`, file con il prefisso `f4g_`. Casi (spec §24): (1) contratto: confronto
    **esatto** delle 66 rotte dell'OpenAPI con i prefissi del pezzo 7a, 200 ed elenco con
    `f4g-lettore`, 403 `forbidden` sul `POST`, 401 senza credenziale, 404 HTML (non JSON) sulle
    otto rotte vecchie; (2) 173, 174 e 175 creati dal token, `sip_password` salvata in file
    0600 e assente dal dettaglio, 173 registrato con `register.xml`, dopo `POST …/sip-password`
    la vecchia rifiutata (`register-badpass.xml`) e la nuova accettata; (3) `PATCH` di nome e
    classe su 174 (200, `reload_ok_since`, context `cos_f4gclasse` in `pjsip.conf`), poi
    `max_devices` 9 con un nome nuovo: 422 su `max_devices` e dettaglio invariato; (4)
    `f4gclasse` senza rotte: 174 verso 0173000174 riceve 404 e l'operatore nessun INVITE; con
    `allowed_routes: ["f4gout"]` l'operatore riceve `INVITE sip:0173000174@`; (5) `f4gin` con
    la regola «`f4gorario` → hangup»: chiamata chiusa (`call-noauth-closed.xml`) e nessun INVITE
    a 173; con `rules: []` risponde 173; (6) `f4gtrunk` con registrazione, `PATCH` di
    `max_channels` e `accepts_foreign_cli` senza password: 200, la riga della password resta in
    `pjsip.conf` (`grep -c`, mai stampata), `PUT …/tariff` 200, `DELETE` 204 e riga sparita;
    (7) 175 postazione, occupata da 173 e liberata (204), follow-me di 173 con `PUT` e `PATCH
    {"active":true}`, chiave AstDB `1`; (8) con la sessione dell'amministratore: `PATCH` del
    fuso a Europe/Berlin e ritorno con un reload ciascuno, SMTP con password e `password_set:
    true` senza password; il token, con `Cdr: Lettura`, riceve 403; (9) legame di 173 col token
    403 `user_required`, con la sessione legato a `mrossi` e slegato con `null`; (10)
    `Yggdrasil-Tenant: beta` col token 403 `tenant_mismatch`, con la sessione di beta 173 è 404;
    (11) audit `extension.create`, `extension.sip_password`, `outbound_route.create`,
    `class_of_service.update`, `trunk.update` con attore `applicazione:<id>` e `settings.smtp`
    con l'utente (operazione `f4g-audit` di `mongo_rec`); le password SIP vecchia e nuova, quelle
    di 174 e 175, del trunk e dell'SMTP e il token mancano dall'audit e dai log del servizio e
    dell'init. Pulizia: SMTP com'era (cancellato se mancava), poi `f4gin`, interni, classe,
    `f4gout`, orario e applicazioni, reload e nessun canale aperto. Esito: 129 verifiche della
    sezione su debian-12 e 129 su alpine-3.22 nei giri completi.
f4h. Applicazioni di chiamata e code nella v1 (Fase 4, pezzo 7b). Gira dopo la f4g e prima dei
    controlli finali e vuole solo la 16c (`[f4h]=16c`), di cui usa il trunk `prov` approvato e
    l'operatore SIPp. Le richieste partono dal token dell'applicazione `f4h-app` (`Sounds`, `Ivr`,
    `RingGroups`, `Paging`, `Parking`, `Conferences`, `Queues`, `Voicemail`, `Extensions` e
    `Routes`: Scrittura; `CallRecordings` e `PersonalData`: Lettura), letto da un file
    d'intestazioni; `f4h-lettore` (solo `Queues` e `Voicemail`: Elenco) serve ai 403. Chi concede
    `CallRecordings` e `PersonalData` a un'applicazione deve averli, e `mrossi` no: l'operazione
    `f4h-ruolo` di `mongo_rec` crea in acme il ruolo `f4h-privacy` (le grant di `tenant-admin` con
    `CallRecordings: Scrittura` e `PersonalData: Lettura`) e l'utente `f4h-admin`, con la cui
    sessione si creano le applicazioni, si cancella la registrazione (il token ha solo Lettura)
    e si provano le rotte del pannello. Diagnostica `f4h_show` (cioè `v1_show` con i token e i
    PIN oscurati) prima di ogni `check`. Risorse, verificate libere nell'intero script: interni
    182 (telefono sulla porta 5125) e 184, provider sulla 5127, DID `0612000182`, ring group
    `f4hrg` (731), IVR `f4hivr` (732), paging `f4hpage` (733), lotto `f4hlotto` (735, slot
    736-737), coda 831, sala 862, audio `f4hbenvenuto`, rotta in entrata `f4hin`. Casi (spec §26):
    (1) contratto: confronto **esatto** delle 64 rotte dell'OpenAPI, 200 ed elenco con
    `f4h-lettore`, 403 sul `POST`, 401 senza credenziale, e una rotta vecchia per famiglia che non
    dà più un 2xx né JSON; (2) audio dal token: `POST` 201 in attesa, `PUT …/file` con un WAV
    200 con `duration_ms`, `GET …/file` un WAV, un file di testo 422 su `file` senza testo di
    libreria nella risposta, un corpo oltre il limite 413; (3) coda 831 con 182 e 184, `PATCH`
    con audio e attese in una richiesta (200, `reload_ok_since`), un `PATCH` con una
    destinazione inesistente 422 e coda invariata, `pause` e `resume` 204 con 184 in pausa in
    `…/live`; (4) ring group, IVR (tasti verso coda, ring group e 182) e `f4hin`: una chiamata
    dell'operatore sul DID con DTMF 1 arriva a 182; (5) lotto con `slot_count` 2 e `…/live`
    vuoto, paging con `members` ridotti a 182 (nel dialplan il `Goto` di 733); (6) sala 862 con
    PIN: `user_pin_set` vero e mai il valore, `null` lo toglie, `lock` senza nessuno in sala; (7)
    casella di 182 con `PATCH` di `enabled`, `pin` ed `email`, un messaggio lasciato con 182
    occupato, numero del chiamante censurato per `f4h-lettore` e completo per `f4h-app`, audio
    403 per `f4h-lettore` e 200 per `f4h-app` con la voce `voicemail.download`, poi cartella
    e `DELETE`; (8) registrazioni della coda 831 a cursore (`started_at` RFC 3339, `limit`),
    `Range` 206, anteprima della conservazione, `DELETE` 204 con la sessione di `f4h-admin`
    (voce `recording.delete`) e `recording.download` nell'audit; (9) con la sessione di acme il
    download di una registrazione e il lettore di un messaggio (rotte del pannello) rispondono
    come prima, col token le stesse rotte danno 401; (10) `Yggdrasil-Tenant: beta` col token
    403 `tenant_mismatch`, con la sessione di beta la coda 831 è 404; (11) audit `sound.upload`,
    `queue.update`, `queue.agent_pause`, `ivr.create`, `conference_room.update`,
    `voicemail_box.update`, `voicemail.message_delete` con attore `applicazione:<id>`; PIN,
    numero del chiamante e testo delle librerie assenti dall'audit e dalla risposta (il testo
    della libreria può stare nel log del servizio, a livello `info`: Ruling 14 del pezzo 7b); (12)
    pulizia in ordine inverso alle dipendenze, ognuna con il suo `check` di 204. Una sezione
    rilanciata dopo un `FALLITO` può ripartire con 409 per le risorse rimaste (backlog).
    Esito: 148 verifiche della sezione su debian-12 e 148 su alpine-3.22 nei giri completi.
f4i. Telefoni e provisioning nella v1 (Fase 4, pezzo 8a). Gira dopo la f4h e prima dei controlli
    finali e vuole solo la 16c (`[f4i]=16c`). Le richieste partono dal token dell'applicazione
    `f4i-app` (`Phones` e `Extensions`: Scrittura) o da `f4i-lettore` (`Phones: Lettura`),
    letti da file d'intestazioni; la piattaforma con `$platform_cookie`. La sezione rifà da sé il
    provisioning di piattaforma che le serve e lo riporta com'era alla fine (trappola
    `f4i_restore`: TFTP, piattaforma, reti fidate). I download dei telefoni sono in HTTP in
    chiaro da `127.0.0.1` (rete fidata della piattaforma per la durata della sezione), senza
    riavviare il servizio; il TFTP va dal container dei telefoni sulla porta 6971. Risorse:
    interni 155 e 160, MAC `805ec0aaf401` (Yealink T54W), `805ec0aaf402` (Grandstream),
    `805ec0aaf499` (lo sconosciuto) e `805ec0aaf403` (il telefono di beta), firmware
    `96.86.0.150` (caricato dalla v1) e `96.86.0.151` (dal pannello). Diagnostica `f4i_show`
    (`v1_show` con token, parole di 32 caratteri e sorgenti oscurati) prima di ogni `check`.
    Casi (spec §27): (1) contratto: confronto **esatto** delle 40 rotte dell'OpenAPI, 200 ed
    elenco con `f4i-lettore`, 403 sul `POST`, 401 senza credenziale, una rotta vecchia per
    famiglia che non dà più un 2xx né JSON; (2) le rotte della piattaforma col token o con la
    sessione di un tenant 401, col cookie della piattaforma 200; (3) telefoni: `POST` 201,
    `PATCH` di `label` e `overrides` con gli altri campi invariati, `extension: null`, `mac` o
    `{}` 422, doppione nello stesso tenant 409 e lo stesso MAC in beta 201 (inventario per
    tenant, Ruling T1-a); (4) modelli e tasti: sei produttori, BLF ereditato in `effective`, un
    tasto non valido 422 con `rows`; (5) impostazioni e token: `url_masked` per il lettore,
    `PATCH` con `time_format` e `ringtone` senza toccare il resto, il file scaricato lo mostra,
    rotazione con `previous_until`, token assente da log e audit; (6) directory: `PATCH`
    parziale, `max_entries: 0` 422, il telefono scarica la rubrica; (7) sconosciuti: compare,
    `DELETE` 204, poi 404; (8) file personalizzato: errore di sintassi 422 con la riga, anteprima
    solo con Scrittura, sorgente assente da log e audit; (9) firmware: controllo preventivo 204,
    caricamento 201, spazio, `PATCH`, predefinito, `DELETE` 409 `in_use`, rotta interna del
    pannello 201 col cookie e 401 col token; (10) provisioning di piattaforma e TFTP: `PATCH`
    parziale, `port` 5060 422, TFTP acceso sulla 6971 e file scaricato dal container; (11)
    tenant: `tenant_mismatch` e 404 con la sessione di beta; (12) audit con attore
    `applicazione:<id>` e riservatezza; (13) pulizia in ordine inverso. Il controllo preventivo da
    600 MiB dà 413 su `file`; «versione già presente» (422) è provata dai test Rust. Una sezione
    rilanciata dopo un `FALLITO` nello stesso container può trovare stato sporco (backlog).
    Esito: 155 verifiche della sezione su debian-12 e su alpine-3.22.
f4j. Sicurezza, backup, SIP TLS e documentazione nella v1 (Fase 4, pezzo 8b). Gira dopo la
    f4i e prima dei controlli finali e vuole solo la 16c (`[f4j]=16c`). Le richieste della
    piattaforma partono dalla sessione della piattaforma (`f4j_plat`: `v1` col
    `$platform_cookie`); il token dell'applicazione `f4j-app` (`Extensions: Lettura`: `Users`
    non si concede a un'applicazione) serve solo a provare che la piattaforma lo rifiuta, ed è
    in un file d'intestazioni root 600. Accesso, regole, impostazioni dei backup e SIP TLS si
    leggono all'inizio e si riportano com'erano alla fine (trappola `f4j_restore`, anche su
    `FALLITO`). Reti `192.0.2.0/24` (fidata) e `198.51.100.0/24` (bloccata), IP da bloccare
    `203.0.113.77`. Il container dei telefoni non raggiunge il pannello: la richiesta non fidata
    del caso 12 parte da `$PBX_IP` con `curl --interface`, come la 16m e la f4b. Casi (spec §25):
    (1) contratto: confronto **esatto** delle 26 rotte dell'OpenAPI, le 20 rotte vecchie mai un
    2xx né JSON (404 HTML, 405 per il `DELETE` del file), la rotta del pannello con la sessione
    200 e con un Bearer 401; (2) solo la sessione della piattaforma (token, sessione di un
    tenant e Origin esterna rifiutati); (3) reti: 201, elenco con le implicite, lettura per
    CIDR con `%2F`, 409 `duplicate`, 422 sulle zone, `DELETE` 204 e poi 404, una zona implicita
    404; (4) accesso: `PATCH` parziale, `{}` 422, valori riportati; (5) blocchi: date RFC 3339,
    durata, `history`, IP fidato 422 su `ip`, storico `active: false`; (6) eventi: tre login
    sbagliati, pagine da 2 con `seq` decrescenti e cursore, filtro `outcome`; (7) regole:
    `PATCH` di `ban_base_s`, 422 su `sip_scan.threshold`; (8) controllo; (9) backup:
    impostazioni, `run` 202 con `Location`, secondo `run` 409, download con `Content-Length`,
    `Content-Disposition` e `no-store`, nome non valido 422, stato senza altro che
    `recovery_key_saved` sulla chiave; (10) ripristino: tenant assente 422, di `beta` 200 con
    `safety_backup`, `DELETE` 204 e 404 per entrambi i file; (11) SIP TLS e pagina docs: `{}`
    422, ricarica 422 senza fonte, la CSP esatta, i tre file con tipo e cache, nessun URL
    esterno, SHA-256 del bundle servito uguale a `SHA256SUMS` (che `install-test.sh` copia in
    `/artifacts/scalar-SHA256SUMS`), 404 JSON per un nome sconosciuto; (12) firewall:
    `web_piattaforma: solo_fidate` chiude `/api/v1/platform/…` a un IP non fidato e lascia
    aperto `/api/v1/docs`; (13) audit con attore e IP per tutte le azioni e riservatezza (chiave
    di recupero, PEM, testi di MongoDB e di age assenti da ogni risposta tenuta con `f4j_keep`
    e dai log; nei download e nel bundle si tengono solo le intestazioni); (14) pulizia con un
    `check` per passo. La sezione si può rilanciare di fila nello stesso container.
    Esito: 168 verifiche della sezione su debian-12 e su alpine-3.22.
f4k. Webhook nella v1 (Fase 4, pezzo 9). Gira dopo la f4j e prima dei controlli finali (la 17) e
    vuole solo la 16c (`[f4k]=16c`). Il destinatario è `packaging/test/sipp/whreceiver.py`
    (solo libreria standard, HTTP sulla 18100 e HTTPS sulla 18101 con un certificato di
    prova): scrive nello standard output una riga JSON per richiesta (intestazioni, corpo,
    `json`, `sig` con i numeri di riga dei segreti per cui ogni firma è valida, `ts_skew`,
    `status`, il percorso senza query e `has_query`), che la sezione legge con `run.sh pyout
    f4k-rx`; non scrive mai un segreto. Rilegge a ogni richiesta il file dei segreti
    (`/work/f4k-secrets.txt`, una riga `whsec_…` ciascuno) e quello dei comandi, che dicono
    cosa risponde: `ok` (200), `fail <n> <stato>` (le prossime `n` richieste con quello stato,
    poi 200) e `fail-all <stato>`; un comando con un contenuto o una data di modifica diversi
    riparte da zero. Interno 201 (porta 5128, DID 0612000201, chiamante 0699887766), nomi
    `f4k-ricevitore.test` e `f4k-interno.test` messi in `/etc/hosts`, applicazioni `f4k-app` e
    `f4k-full` (con `PersonalData: Lettura`), utenti `f4k-privacy` e `f4k-elenco` (ruolo con
    `Applications: Elenco`). Il token di `f4k-app` si crea nella preparazione. La CA di prova
    entra nell'archivio del sistema con `update-ca-certificates` (identico su Debian e Alpine) e
    il servizio si riavvia, perché il client legge le radici alla costruzione. Tutto si riporta
    com'era alla fine, anche su `FALLITO` (`f4k_restore`: reti della piattaforma, destinatario,
    `/etc/hosts`, CA, applicazioni, utenti, ruolo, rotta, interno). Casi (spec §25): (1)
    preparazione; (2) OpenAPI con esattamente le 12 rotte nuove; (3) reti della piattaforma:
    vuote, 401 senza sessione, `127.0.0.0/8` e `8.8.8.0/24` rifiutate con 422, tenant
    sconosciuto 422, un `/32` interno aperto per `acme` con 200; (4) creazione: 201 con
    `Location` e segreto, lettura senza segreto, eventi e cinque URL non validi 422, un secondo
    webhook con `/full` 201; (5) prova: `webhook-id`, `webhook-timestamp`, firma, `user-agent`
    e busta `webhook.ping`; (6) eventi con una chiamata vera (le quattro `call.*` e
    `extension.state`): vista mascherata contro completa, firme, `webhook-id` uguale all'`id`
    del registro, `event_id` e `view` nel registro; (7) un 503 seguito da un 200 con i due
    tentativi a 9-30 s; (8) sempre 500 fino al fallimento, nuovo tentativo a mano (202, poi
    `delivered`) e secondo nuovo tentativo 409; (9) TLS: `failed` con `tls` finché la CA non è
    nell'archivio, poi `delivered`; (10) `blocked_address` con `https://` e con `http://` verso
    una rete interna non aperta (Ruling 8 del piano: prima l'indirizzo, poi lo schema); (11)
    rotazione: due firme con il segreto precedente, una sola dopo `keep_previous: false`; (12)
    webhook spento e applicazione sospesa: nessuna consegna; (13) isolamento (una chiamata di
    `beta` non arriva) e permessi (il token di un'applicazione 403, `Applications: Elenco`
    403, corpo nascosto o visibile secondo `PersonalData`); (14) audit (`webhook.*` e
    `webhooks.networks.set`) e riservatezza: segreti e `f4kquery` assenti da log, audit,
    risposte tenute (con `f4k_keep` e `f4k_show`) e log della prova, salvo il campo `url` delle
    risposte che portano il webhook (è la risorsa) e il campo `secret` della creazione e della
    rotazione; (15) pulizia in ordine inverso con un `check` per passo. Scostamenti dalla
    spec, scritti nella testata della sezione: la cancellazione di `/full` precede la lettura
    dell'audit (serve `webhook.delete`) e dopo la pulizia il servizio si riavvia ancora, perché
    non ricordi la CA di prova e la sezione si possa ripetere nello stesso container. La
    sezione si può rilanciare di fila: la seconda esecuzione è verde. Esito: 197 verifiche della
    sezione su debian-12 e su alpine-3.22. Il filtro dei prefissi della f4a ha un prefisso in
    più (`/api/v1/platform/webhook-networks`), perché la f4a confronta l'OpenAPI esatto.
f4l. Token personali nella v1 (Fase 4, pezzo 10). Gira dopo la f4k e prima dei controlli finali (la
    17) e vuole solo la 16c (`[f4l]=16c`). Dati con il prefisso `f4l`: interni 210 (porta 5129,
    telefono `f4l-210`) e 211 (porta 5130, `f4l-211`), ruolo `f4l-scrivania` (`PersonalTokens`,
    `CallControl` e `Presence` in `Scrittura`, `Contacts` e `ActiveCalls` in `Elenco`, `Cdr` in
    `Lettura`), utenti `f4l-mario` (legato al 210), `f4l-anna` (al 211), `f4l-privacy`
    (`tenant-admin` e `privacy-admin`, dati dalla piattaforma) e `f4l-ex` (cancellato nel caso 13).
    Il valore di un token si scrive solo in `/root/f4l-token-*.hdr` (riga `Authorization: Bearer
    …`, root 600, mai stampata) e il segreto in `/var/tmp/f4l/segreti.txt`, da cui il caso 14 li
    cerca con `grep -cF`; la risposta 201 si tiene senza il campo `value`. Casi (spec §24): (1)
    preparazione, con il login di `f4l-mario` e il cambio della password iniziale; (2) OpenAPI
    con esattamente le 7 rotte nuove (la f4a ha i due prefissi in più); (3) creazione: «crm» a
    90 giorni con tutti i permessi (201, `Location`, `value` `yggp_acme_…`), lettura senza
    valore, `expires_at` assente, passata o a 400 giorni 422, `grants` con `Users` 422, sopra i
    propri livelli 422, `grants: []` con `me_access: false` 422, dieci token attivi e l'undicesimo
    409 `limit_reached`, poi i nove in più revocati (204); (4) uso: `GET /api/v1/credential`
    (`kind: personal`, interno, permessi), `me`, un contatto personale creato, letto e cancellato,
    `GET /api/v1/contacts`, `session_required` su `me/password` e `me/tokens`, `forbidden` su
    utenti e `personal-tokens`, 401 su piattaforma e rotte interne, `tenant_mismatch`; (5)
    sottoinsieme «lettore» (`Contacts: Elenco`, `me_access: false`): contatti 200, scrittura e
    storico 403, `me/contacts` 403; (6) proprio interno: click-to-call senza `extension` verso
    l'altro interno (202, squilla e risponde), `GET /api/v1/calls` con la sola chiamata
    dell'interno, `extension` altrui 403 `extension_not_allowed`, riaggancio, presenza 200 sul
    proprio e 404 sull'altro, `GET /api/v1/presence` con entrambi, legame tolto e 403
    `extension_required`, legame rimesso; (7) eventi: WebSocket con il primo messaggio `auth` e
    «crm» (`kind: personal`) e gli eventi `call.*` di una chiamata dell'interno; (8) permessi che
    seguono l'utente: `Cdr` tolto al ruolo e 403 alla richiesta dopo, `PersonalTokens` tolto e 401
    `token_not_allowed` con chiusura 4401 del WebSocket, ruolo ripristinato e 200; (9) utente
    disattivato 401 `user_disabled`, riattivato 200, password reimpostata 401 `token_revoked` e
    voce `personal_token.revoke_all`; (10) amministratore: nuovo login con il cambio password
    imposto, nuovo token, elenco filtrato senza valore, `DELETE` 204 e 401 `token_revoked`; il
    token di `f4l-privacy` non si revoca con l'amministratore di acme (403, proprietario più
    forte) ma `f4l-privacy` lo revoca da sé; (11) scadenza: il token «breve» (70 secondi) si crea
    all'inizio del caso 10 e il suo 200 si prova subito, l'attesa e il 401 `token_expired` sono
    qui; (12) pannello e TUI: le due pagine rispondono 200 e senza valori, il prefisso in elenco
    si legge con le server function `ui_my_tokens` e `ui_personal_tokens` (le pagine caricano
    l'elenco dal client) e con le operazioni `my_tokens_list` e `personal_tokens_list` della TUI;
    (13) utente con un token attivo cancellato: 401 `unauthenticated` e nessun token
    nell'elenco dell'amministratore; (14) audit (`personal_token.create`, `revoke`, `revoke_all`,
    scritture con attore `personale:…`) e riservatezza: segreti e valori assenti da log, audit,
    backup del tenant e risposte salvo il 201; (15) pulizia in ordine inverso con un `check` per
    passo (`f4l_restore` riporta almeno i legami degli interni anche su `FALLITO`). Scostamenti
    dalla spec, scritti nella testata della sezione: il caso 3 usa «crm» senza `grants`, il 11
    anticipa la creazione del token breve e il 12 prova il prefisso con le server function. I
    controlli di altre sezioni che contano i moduli o il seed (le espressioni `…,12,13`, i «23
    moduli» della f4a, della f4e e della f4f) sono aggiornati. **La sezione non si può rilanciare
    di fila nello stesso container**: `e2e_select` tiene `e2e_on` in una mappa e deduplica gli id,
    quindi un id ripetuto in `E2E_SECTIONS` gira una volta sola. Esito: 197 verifiche della
    sezione su debian-12 e su alpine-3.22.
f4m. Web CTI dell'utente (Fase 4, pezzo 11). Gira dopo la f4l e prima dei controlli finali (la 17)
    e vuole solo la 16c (`[f4m]=16c`); usa il client WebSocket della f4c (copia `/root/f4m-ws.py`,
    estratta dal testo dello script come nelle sezioni f4d-f4l, con `--cookie-file` e
    `--origin`). Dati con il prefisso `f4m`: interni 212 (A, porta 5131, telefono `f4m-212`),
    213 (B, 5132) e 214 (C, 5133), ruoli `f4m-scrivania` (`WebCti: Scrittura`), `f4m-chiave`
    (`WebCti` e `PersonalTokens`) e `f4m-contatti` (`Contacts: Elenco`), utenti `f4m-mario`
    (legato ad A), `f4m-anna` (a B), `f4m-luca` (senza interno) e `f4m-nessuno`, contatti
    `f4m-fornitore`, `f4m-mio` e `f4m-altrui`, file `/root/f4m-*` (cookie, token, segreti, stato
    della directory) e `/var/tmp/f4m`. Le server function sono `/api/ui_cti_*` (POST con cookie e
    `Origin`). Casi: (1) preparazione e primo login; (2) il modulo `WebCti` nel catalogo (non
    concedibile alle applicazioni, concedibile ai token personali) e nel seed 14; (3) la pagina
    «Il mio telefono» e l'atterraggio dopo il login; (4) panoramica; (5) presenza e non disturbare;
    (6) WebSocket: `hello`, `changed` solo per il proprio interno, 401 senza cookie o con un
    `Authorization`, 403 con un'origine estranea o senza permesso, 429 alla sesta, nessun numero
    altrui nei messaggi; (7) click-to-call, attesa, ripresa e trasferimento cieco, dopo cui la
    chiamata sparisce per chi ha trasferito; (8) ambito: chi ha trasferito non comanda più la
    chiamata (`not_a_party`), chi l'ha ricevuta la vede con l'altra parte giusta; (9) contatti
    (rubrica con `Contacts` o con la directory accesa, personali); (10) storico personale e dal
    legame; (11) segreteria: ascolto con `no-store`, 403 con l'origine estranea, 404 per un
    altro utente, segna letto, cancella; (12) utente senza interno e legame fatto durante la
    connessione; (13) token personale con `WebCti` sul proprio interno; (14) permesso tolto:
    chiusura 4403; (15) sessione chiusa: 4401; (16) audit e riservatezza; (17) pulizia in ordine
    inverso con un `check` per passo (`f4m_restore` riporta almeno legami, directory e `/root/f4m-*`
    anche su `FALLITO`). Le sezioni 16t, 16u e 16v aspettano ora il seed `…,13,14`, e la f4a, la
    f4e e la f4f i 24 moduli. **Non si può rilanciare di fila nello stesso container** (id
    deduplicati). Esito: 218 verifiche della sezione su debian-12 e su alpine-3.22.
f4n. Telefono nel browser lato centralino (Fase 4, pezzo 12a). Gira dopo la f4m e prima della 17,
    vuole solo la 16c (`[f4n]=16c`) e **va lanciata con la f4a** (`E2E_SECTIONS=f4a,f4n`). Il client
    è `/root/f4n-sip.py` (sola libreria standard; WebSocket `ws://127.0.0.1:<porta>/acme/cti/sip`
    in `direct_http` da loopback, SIP minimo con SDP WebRTC finto: nessun media, DTLS e audio non
    si provano in container). Dati con il prefisso `f4n`: interni 215 (A, porta 5134, telefono
    `f4n-215`), 216 (B, 5135) e 217 (C, 5136), 218 e il ring group `f4nrg` (219), ruoli
    `f4n-scrivania` (`WebCti: Scrittura`) e `f4n-contatti`, utenti `f4n-mario` (legato ad A),
    `f4n-anna` (a B, senza browser), `f4n-luca` (senza interno) e `f4n-nessuno`, file `/root/f4n-*`
    e `/var/tmp/f4n`. Casi: (1) preparazione; (2) configurazione (`PATCH webrtc`, sezione
    `[acme-215.web]` in `pjsip.conf` 0600 con `permit` solo loopback, hint, 422 su una postazione);
    (3) apertura rifiutata (401, 403, 400, 404); (4) registrazione, `devices.browser` e `registered`
    nell'evento; (5) identità e metodi vietati: 1008 e 1009; (6) chiamata in entrata e SDP; (7)
    chiamata in uscita; (8) non disturbare; (9) ring group; (10) presa in carico: 4409; (11)
    rotazione della password; (12) chiusure 4410, 4403 e 4401, con `contacts == 0` e la vecchia
    password non più in `pjsip.conf`; (13) riservatezza (password e cookie in nessun log, audit,
    risposta o JSONL); (14) pulizia (`f4n_restore` idempotente). **Non si può rilanciare di fila
    nello stesso container** (id deduplicati). Esito: 204 verifiche della sezione su debian-12 e
    204 su alpine-3.22.
17. seconda `install.sh` con `/var/lib/yggdrasil` lasciata `root:root` 0755: file invariati,
    proprietario e modo corretti, messaggio di aggiornamento (riavvio richiesto, parametri
    `--asterisk-*` ignorati, URI non applicato), servizio non riavviato dallo script; poi
    riavvio e servizio sano, `/run/yggdrasil` e il socket ricreati con proprietario e modo, la
    TUI legge di nuovo lo stato; pacchetti invariati;
18. SIGKILL del processo principale con Asterisk in esecuzione: il vecchio Asterisk non esiste
    più entro 35 s, un nuovo Asterisk entro 120 s, unico, figlio del nuovo processo principale,
    ARI 200; dopo lo stop nessun Asterisk e nessun processo dell'utente `yggdrasil`. Stesse
    asserzioni sui due init (su OpenRC è il lanciatore a terminare l'orfano). A servizio fermo
    il socket non esiste (con systemd nemmeno `/run/yggdrasil`; con OpenRC la directory resta,
    750), `--raw` esce con 2 ("Servizio non raggiungibile") e `--logs yggdrasil` da root
    stampa righe (al più 50);
19. prova di sicurezza: una directory di root (`/opt/bersaglio`, 0700, con un file
    sentinella) è il bersaglio. Come utente `yggdrasil` il test sostituisce con un symlink
    al bersaglio, un caso alla volta, `versions`, `versions/VERSIONE` e `asterisk`; ogni
    volta esegue `install.sh` da root e verifica che il bersaglio sia intatto (proprietario,
    modo, mtime, elenco dei file, contenuto della sentinella). Lo script esce con 1, nomina
    la voce e ristampa l'errore del comando eseguito come `yggdrasil` (il testo dipende da
    `install`: GNU, uutils o BusyBox). Sono questi tre casi a provare il modello dei
    privilegi. Un quarto caso punta `current` e `current.new` al bersaglio: `install.sh`
    riesce e ripunta `current`; prova solo che `ln -sfnT` e `mv -fT` sostituiscono un symlink
    senza seguirlo, e passerebbe anche se a eseguirli fosse root. In più, un symlink al posto
    di `/etc/yggdrasil/asterisk` (piazzato da root: il servizio non può) è rifiutato con
    uscita 1. Stato ripristinato e servizio di nuovo sano;
19b. l'avviso "URI non applicato" dipende da `yggdrasil.env` e non da `config.toml`: con solo
    `yggdrasil.env` presente compare nel messaggio di prima installazione; con solo
    `config.toml` il messaggio di aggiornamento dice che il file è stato creato, con l'URI byte
    per byte e `root:yggdrasil` 0640;
20. descrittori: `install.sh` gira con stdout e stderr su un file di root e con un
    descrittore in più (7) aperto in scrittura su un altro file di root; una sonda legge
    `/proc/PID/fd` dello script eseguito come `yggdrasil`. Ogni descrittore punta al binario
    estratto o al file di output nella directory temporanea di root (0700), oppure al file
    che lo script stesso apre sotto `/var/lib/yggdrasil`; nessuno al log di root, al file
    del descrittore 7, a un terminale, a una pipe o a un socket. La fotografia di
    `/proc/PID/fd` è una sola lettura (elenco e destinazioni nello stesso processo),
    accettata solo se una seconda lettura la conferma. Resta una finestra teorica
    dichiarata: due letture identiche ma entrambe prese in uno stato transitorio (la prova
    fallirebbe comunque, non passerebbe a torto). La stessa sonda legge prima
    `/proc/PID/environ`: solo le variabili che `runuser` imposta per l'utente (più quelle di
    PAM su Arch), nessun valore di root;
21. `yggdrasil.env` a 0640; chiave di sessione, password ARI e password di MongoDB assenti da
    tutti i log, compresi `asterisk.log` e le uscite di `yggdrasil tui` (un log mancante è un
    fallimento), `mongodb://` assente dai log di `install.sh`; trappola dei gestori di
    pacchetti mai scattata; pacchetti finali invariati.

Mutazioni di controllo eseguite a mano (ognuna fa fallire il test), dai pezzi 2 e 4: firma
non verificata per un tarball locale; `install.sh` che esegue da root, senza `runuser`, le
operazioni sotto `/var/lib/yggdrasil` (fallisce la prova di sicurezza nei casi `versions`,
`versions/VERSIONE` e `asterisk`); `install.sh` che lascia ereditare i propri descrittori al
comando dell'utente di servizio (fallisce la sezione 20); URI assente accettato; un binario
dinamico fra quelli che la build controlla; lanciatore OpenRC senza terminazione degli
Asterisk rimasti (fallisce la sezione 18); senza la correzione della nota sul `PATH`
(Fedora 44), senza il controllo dei comandi in testa al lanciatore (Alpine 3.22, `PATH` senza
`readlink`), con l'avviso sull'URI legato a `config.toml` (Alpine 3.22).

Prove a mano fuori dal test automatico, del pezzo 2 (Debian 12, systemd, con il vecchio
`install.sh`): con MongoDB fermo il servizio esce con 1 dopo 30 s e systemd lo riavvia ogni
32 s, tornando sano appena MongoDB riparte; dopo `kill -9` di Asterisk il supervisor lo
riavvia senza che la unit si riavvii; dopo un riavvio del container il servizio riparte da
solo. Del pezzo 4, su OpenRC (Alpine 3.22): valori ostili in `yggdrasil.env` (`$`, backtick,
`$(…)`, `;`, `#`) passati intatti e mai eseguiti; righe malformate e nomi rifiutati che
bloccano l'avvio senza stampare il valore; stop senza cgroup (solo gruppo di processi) e con
un processo che ignora TERM (KILL dopo 31 s); orfano che ignora TERM terminato dal
lanciatore con KILL.

Non provato dal test: il ramo `exit 1` del lanciatore (un Asterisk che sopravvive al KILL);
il lanciatore con un `PATH` senza `id` o `sleep` (è provato solo senza `readlink`, stessa riga
di codice); il ramo `groupadd`/`useradd` della nota sui comandi fuori dal `PATH` (nessuna
prova di mutazione); il caso reale di `su` senza `-`.

## Rilascio

Pezzi 3 e 4 del packaging: due workflow GitHub in `.github/workflows/` e gli script che
chiamano. La decisione è in ADR-0001 (con le correzioni del 2026-10-05 e del 2026-10-06) e in
ADR-0004, in `docs/progress/DECISIONS.md`. Il supporto dichiarato è Linux x86_64 con systemd
oppure OpenRC.

### I workflow

`ci.yml` parte su push e pull request verso `develop` e `master`, e può essere richiamato da
altri workflow. Ha un solo job, `gate`, su `ubuntu-24.04` (timeout 60 minuti, permesso
`contents: read`): checkout, installazione della toolchain Rust fissata in
`packaging/versions.env`, cache di `~/.cargo` (registro e sorgenti git) e di `target/` con
`actions/cache` (chiave: toolchain e `Cargo.lock`), poi `cargo fmt --all --check`, `cargo clippy
--workspace --all-targets --locked -- -D warnings`, cargo-nextest alla versione
`NEXTEST_VERSION` di `packaging/versions.env` e `packaging/dev/test.sh --all --locked --profile
ci`.
Un'esecuzione più nuova sullo stesso ramo cancella quella in corso.

`release.yml` parte su push di un tag `MAJOR.MINOR.PATCH` o `MAJOR.MINOR.PATCH-canary.*`. Ha
sei job, e nessun permesso a livello di workflow. Presuppone runner effimeri ospitati da
GitHub (vedi "Presupposti e limiti"):

1. `gate`: richiama `ci.yml`. Se fallisce, nulla viene costruito.
2. `preflight` (timeout 10 minuti, solo `contents: read`), senza environment e in parallelo a
   `gate`: non ha bisogno dell'approvazione del revisore, quindi un tag sbagliato o un file
   pubblico mancante falliscono subito. Checkout con storia completa (`fetch-depth: 0`) e
   senza credenziali salvate, poi, in ordine: elenco a log dei riferimenti remoti
   (`git for-each-ref --format='%(refname)' refs/remotes/origin`, utile a diagnosticare il
   primo rilascio); `packaging/check-release-tag.sh` sul tag; controllo che
   `packaging/release-signing.pub.b64` esista nel commit taggato, con un errore che rimanda a
   questa guida.
3. `build` (timeout 120 minuti, solo `contents: read`), nell'environment `release`, dopo
   `gate` e `preflight`. Checkout con storia completa e senza credenziali salvate, poi, in
   ordine:
   - `packaging/check-release-tag.sh` sul tag (di nuovo: difesa in profondità, costa un
     secondo);
   - toolchain Rust;
   - scrittura della chiave privata, dal secret `YGGDRASIL_SIGNING_KEY_B64`, in
     `RUNNER_TEMP` (fuori dal workspace e dai file caricati), con `umask 077`, e controllo che
     siano 32 byte;
   - `packaging/check-release-key.sh` sulla chiave scritta;
   - decodifica di `packaging/release-signing.pub.b64` in un file della chiave pubblica;
   - `asterisk-build/build.sh`;
   - `packaging/build-release.sh` con `YGGDRASIL_RELEASE_VERSION` uguale al tag (produce anche
     gli strumenti statici che lo smoke test usa);
   - rimozione della chiave privata (sempre, anche dopo un errore): è l'ultimo uso della
     chiave, e i passi successivi avviano container;
   - `asterisk-build/smoke-test.sh` (sistema di default, Debian 12 slim);
   - `packaging/assemble-release.sh` con `--base-url` sull'indirizzo dei download della
     release del repository;
   - caricamento della directory assemblata come artefatto `release-assets`, conservato 7
     giorni.
4. `matrix-setup` (timeout 5 minuti, solo `contents: read`, senza environment): uno script
   `python3` legge gli id di `packaging/test/systems.txt` (righe non vuote e non commentate,
   primo campo), rifiuta id fuori da `[0-9A-Za-z._-]` e un elenco vuoto, e li dà in output
   come lista JSON.
5. `install-test` (timeout 30 minuti, solo `contents: read`, senza environment né secret),
   dopo `build` e `matrix-setup`: un job per sistema della matrice (quattordici), con
   `fail-fast: false`. Scarica `release-assets`, decodifica la chiave pubblica e lancia
   `packaging/install-test.sh` sul sistema, in modalità `rendered`, con
   `YGGDRASIL_ARTIFACTS_DIR` sulla directory scaricata: prova i file della release così come
   verranno pubblicati, con l'`install.sh` generato senza parametri. Il container privilegiato
   gira in un job che non ha mai visto la chiave. Il timeout tiene conto di Arch (circa 3
   minuti per esecuzione in locale, contro 1-1,5 degli altri).
6. `publish` (timeout 15 minuti; `contents: write`, `id-token: write`, `attestations: write`),
   dopo `build` e `install-test` (quindi solo se tutti i sistemi sono verdi): scarica
   l'artefatto, verifica `SHA256SUMS`, attesta la provenienza dei due tarball, dello
   strumento di verifica, di `install.sh` e di `SHA256SUMS` con
   `actions/attest-build-provenance` e crea la release con `softprops/action-gh-release` (con
   note generate; `prerelease` se il tag contiene `-canary.`). È l'unico job che scrive, e non
   vede la chiave di firma. `install.sh` è attestato perché è l'unico file che l'utente
   esegue come root e contiene la chiave pubblica e lo SHA-256 dello strumento.

Tutte le azioni di terze parti sono fissate per SHA di commit, con il tag nel commento. I
valori dei contesti (`github.ref_name` e simili) entrano nei comandi solo attraverso variabili
d'ambiente, mai dentro il testo di `run:`. Le release dello stesso tag non si
sovrappongono (`cancel-in-progress: false`: una in corso non viene cancellata).

### Gli script

- `check-release-tag.sh TAG`: tre regole. Il tag deve essere `MAJOR.MINOR.PATCH` (stabile) o
  `MAJOR.MINOR.PATCH-canary.N` (canary), con `N` numerico; `MAJOR.MINOR.PATCH` deve essere la
  versione di `yggdrasil-server` nel commit `HEAD` (non nell'albero di lavoro); `HEAD` deve
  essere raggiungibile da `refs/remotes/origin/master` per un tag stabile e da
  `refs/remotes/origin/develop` per un canary. Uscita 0 ammesso, 1 rifiutato (con il motivo), 2
  uso errato. Le variabili `RELEASE_STABLE_BRANCH` e `RELEASE_CANARY_BRANCH` sostituiscono i
  due rami (servono ai test) e devono essere riferimenti completi che iniziano con `refs/`:
  un nome breve come `origin/master` viene risolto da git prima fra i tag, e un tag con quel
  nome sostituiva il ramo nel controllo (riprodotto, corretto). Uno `git merge-base` fallito
  per altro motivo (storia incompleta) è un errore a sé, non un "non raggiungibile".
- `check-release-key.sh FILE-PRIVATA`: la chiave pubblica derivata dalla privata (con
  `yggdrasil-sign public-key`) deve coincidere con `packaging/release-signing.pub.b64`, che
  deve essere una sola riga, base64 di 32 byte. La variabile `RELEASE_PUBLIC_KEY_FILE`
  indica un altro file (test). Non stampa nessuna delle due chiavi. Se non coincidono dice
  che il secret di firma e la chiave committata non sono la stessa coppia.
- `render-install.sh`: copia `install.sh` compilando i sette default (`DEFAULT_TARBALL`,
  `DEFAULT_VERIFY_TOOL`, `DEFAULT_VERIFY_TOOL_SHA256`, `DEFAULT_PUBLIC_KEY`,
  `DEFAULT_ASTERISK_URL`, `DEFAULT_ASTERISK_VERSION`, `DEFAULT_ASTERISK_PUBLIC_KEY`). Sono
  obbligatori `--base-url`, `--version`, `--verify-tool-sha256`, `--public-key`,
  `--asterisk-version` e `--output`; ogni valore è validato prima di essere scritto (un valore
  con caratteri non ammessi dà uscita 2 e nessun file). La chiave pubblica è la stessa per
  `yggdrasil` e Asterisk. Il file generato supera `bash -n` ed è marcato eseguibile. La
  variabile `INSTALL_SOURCE` indica un altro sorgente al posto di `packaging/install.sh`
  (test).
- `assemble-release.sh --tag TAG --base-url URL --public-key-file FILE --output DIR`: copia in
  `DIR` (nuova o vuota) il tarball di `yggdrasil`, quello di Asterisk, lo strumento di
  verifica con il suo `.sha256`, genera `install.sh` e scrive `SHA256SUMS` (cinque voci, senza
  percorsi: non contiene sé stesso). Prima di generare `install.sh` verifica la
  release con sé stessa: le firme dei due tarball con lo strumento e la chiave pubblica che
  vengono pubblicati, e il file `VERSION` del tarball di `yggdrasil` contro il tag. In caso
  di errore non lascia una release a metà.
- Tutti gli script di validazione fissano `LC_ALL=C`: prima un intervallo come `[A-Za-z]`
  accettava lettere accentate con una lingua come `it_IT.UTF-8`.

### Cosa contiene una release

Sei file: `yggdrasil-VERSIONE-linux-x86_64.tar.gz`, `asterisk-22.11.0-linux-x86_64.tar.gz`,
`yggdrasil-sign-linux-x86_64`, `yggdrasil-sign-linux-x86_64.sha256`, `install.sh` e
`SHA256SUMS`. `runtime-deps.txt` non esiste più: il tarball di Asterisk porta con sé tutte le
librerie. L'unica firma verificata
dal codice è quella zipsign (ed25519) dei due tarball: `install.sh` la controlla prima di
modificare il sistema, e l'updater di `yggdrasil` quella di Asterisk. `SHA256SUMS` è un
controllo di trasporto; l'attestazione di provenienza è un'informazione in più che nessun
codice del progetto verifica.

### Regole dei tag

- Stabili: `0.1.0`, da un commit di `master`. Canary: `0.1.0-canary.1`, da un commit di
  `develop`. Niente prefisso `v`. Il commit taggato deve contenere i workflow, gli script di
  `packaging/` e `packaging/release-signing.pub.b64`: `master` non li ha finché `develop`
  non vi viene portato (vedi "Primo rilascio").
- La parte `MAJOR.MINOR.PATCH` del tag è la versione di `crates/yggdrasil-server/Cargo.toml`
  nel commit taggato: per rilasciare `0.2.0` si porta prima il crate a `0.2.0` e lo si
  committa, poi si tagga. Un tag canary ha la stessa versione del crate (`0.1.0-canary.1`
  con il crate a `0.1.0`).
- Il filtro del workflow per i canary è `[0-9]+.[0-9]+.[0-9]+-canary.*`, più largo della regola
  dello script (`-canary.` e cifre): un tag come `0.1.0-canary.x` avvia il workflow, che
  fallisce nel controllo del tag, prima di costruire.

### Come si installa una release

Dalla pagina della release si scarica `install.sh`, lo si legge, e lo si esegue da una shell
di root senza parametri (i sette default sono compilati nello script), con il solo URI di
MongoDB nell'ambiente (`docs/mongodb.md`):

```bash
IFS= read -rs MONGODB_URI
export MONGODB_URI
./install.sh
unset MONGODB_URI
```

I passaggi successivi sono quelli di "Installazione" e "Primo avvio". Come controlli in più
si può confrontare `install.sh` e gli altri file con `SHA256SUMS`
(`sha256sum -c SHA256SUMS` nella directory dei file scaricati) e controllare l'attestazione
con `gh attestation verify install.sh --repo proprietario/yggdrasil-pbx` (nomi d'esempio):
`install.sh` è il file eseguito come root e la radice di fiducia dell'utente, quindi è quello
da verificare per primo, non il tarball. Si confronta anche il valore di `DEFAULT_PUBLIC_KEY`
nello script scaricato con il contenuto di `packaging/release-signing.pub.b64` del repository
al tag della release. Il comando `gh attestation verify`, come il resto dell'attestazione, è
citato come possibilità: non è stato provato. Non si usa `curl ... | bash`.

### Primo rilascio

Procedura per chi gestisce il progetto. Il repository GitHub non esiste ancora, e nessuno dei
passi seguenti è stato eseguito. Il file `packaging/release-signing.pub.b64` deve esistere nel
commit taggato: se manca, il job `preflight` fallisce subito, in parallelo al gate e prima
dell'approvazione dell'environment `release`. Il job `build` ha comunque il proprio controllo
della chiave, che fallisce anche se i due file non sono la stessa coppia.

Lo stato dei rami oggi: `master` è indietro rispetto a `develop` (239 commit, da
`git rev-list --count master..develop`) e non contiene né i workflow, né gli script di
`packaging/`, né il file della chiave pubblica. Un tag stabile da `master` ha senso solo dopo
averlo portato a `develop` (passo 5).

1. Creare il repository GitHub, pubblico, e creare l'environment `release` (passo 4) PRIMA
   del primo push di un tag. Se manca, il secret non c'è e il passo "Chiave di firma"
   fallisce con "secret YGGDRASIL_SIGNING_KEY_B64 assente nell'environment release" (il
   messaggio è quello di `release.yml`; il comportamento di GitHub non è provato). Si
   suppone inoltre che GitHub crei da solo, al primo riferimento, un environment mancante,
   senza revisori né regole: una supposizione non verificata, ma è un motivo in più per
   crearlo e configurarlo prima.
2. Generare la coppia di chiavi di release su una macchina fidata, con lo strumento del
   progetto. Il comando va lanciato dalla radice del repository, con una toolchain Rust
   installata; la directory di destinazione deve esistere già (il comando non la crea) e
   nessuno dei due file deve esistere (`gen-key` rifiuta di sovrascrivere). Esempio, con
   percorsi d'esempio:

   ```bash
   cargo run --locked -p yggdrasil-tools --bin yggdrasil-sign -- gen-key /percorso/sicuro/release-signing.priv /percorso/sicuro/release-signing.pub
   ```

   La chiave privata (32 byte, modo 0600) va custodita fuori dal repository e non va mai
   incollata in log o chat. Il comando stampa la chiave pubblica come una riga base64.
3. Scrivere la chiave pubblica in `packaging/release-signing.pub.b64` senza copiare e
   incollare a mano, derivandola dalla privata, e controllare la coppia:

   ```bash
   cargo run --locked -q -p yggdrasil-tools --bin yggdrasil-sign -- public-key /percorso/sicuro/release-signing.priv > packaging/release-signing.pub.b64
   packaging/check-release-key.sh /percorso/sicuro/release-signing.priv
   ```

   Il file è una sola riga di 44 caratteri; la chiave pubblica non è un segreto. Committarlo
   su `develop`.
4. Su GitHub, creare l'environment `release` e, al suo interno, il secret
   `YGGDRASIL_SIGNING_KEY_B64`, con il risultato di:

   ```bash
   base64 -w0 /percorso/sicuro/release-signing.priv
   ```

   Il comando stampa la chiave privata (codificata) sul terminale, perché va incollata nel
   secret: eseguirlo sulla macchina fidata, in un terminale senza registrazione, e pulire poi
   la cronologia dello scorrimento.

   Configurare l'environment con revisori obbligatori e con una regola di deployment limitata
   ai tag, in Settings, Environments, `release`, "Deployment branches and tags" (una regola
   "solo rami protetti" bloccherebbe ogni esecuzione da tag). È questa la protezione reale
   della chiave: `check-release-tag.sh` e i workflow sono letti dal commit taggato, quindi
   proteggono dagli errori, non da chi ha il permesso di push e modifica gli script o i
   workflow nel commit che tagga.
5. Per un tag stabile, portare `develop` in `master` (per esempio con un merge in
   fast-forward, se `master` è un antenato di `develop`, come risulta da
   `git rev-list --count develop..master` uguale a 0): il commit taggato deve contenere i
   workflow e il file della chiave pubblica. Poi aggiungere il remote al repository locale e
   fare il push di `master` e di `develop`. Entrambi i rami devono esistere sul remote prima
   di un tag: il controllo del tag li legge.
6. Decisione sulle licenze delle librerie incluse presa prima del primo tag. Il tarball di
   Asterisk contiene solo `LIBRARIES.txt` (file, pacchetto Debian d'origine e versione), non i
   testi delle licenze né indicazioni sui sorgenti: se e come includerli, per i pacchetti
   elencati, lo decide chi gestisce il progetto, prima di pubblicare.
7. Creare il tag e farne il push: `0.1.0` dal commit di `master` che contiene tutto, oppure
   `0.1.0-canary.1` da `develop`. Il workflow parte dal push del tag.

Al primo rilascio vanno controllati i punti elencati in "Cosa non è stato provato", qui sotto.

### Una release pubblicata non si riesegue

Le build non sono riproducibili bit a bit: rilanciare il workflow su un tag già pubblicato,
o ripubblicarlo spostandolo, sostituirebbe i file della release con altri dallo stesso nome e
con hash diversi. Un `install.sh` già scaricato fallirebbe sullo SHA-256 dello strumento,
che porta compilato. Un errore nella release si corregge con un tag nuovo (per esempio
`0.1.1`, o `0.1.0-canary.2`), mai riusando il vecchio.

Si raccomanda di configurare su GitHub una regola sui tag (chi può crearli; nessuno
spostamento né cancellazione) e, se disponibili per il repository, le release immutabili.
Nessuna delle due è stata provata né configurata. Un errore a metà del caricamento dei file
lascia una release pubblica incompleta: il passo di pubblicazione non è atomico, e va
trattata come sbagliata (si corregge con un tag nuovo, e si segna la release incompleta).

### Chiave non corrispondente

Se `check-release-key.sh` dice che il secret di firma e la chiave committata non sono la
stessa coppia, o `YGGDRASIL_SIGNING_KEY_B64` è sbagliato, o `packaging/release-signing.pub.b64`
lo è. Si corregge l'uno o l'altra: il secret con `base64 -w0` del file della privata giusta,
oppure il file pubblico con la riga stampata da `gen-key` (o da `yggdrasil-sign public-key`
sul file della privata). Se la privata è già andata persa, vale la rotazione qui sotto.

### Rotazione o compromissione della chiave

Si genera una nuova coppia, si committa il nuovo `release-signing.pub.b64` e si sostituisce il
secret `YGGDRASIL_SIGNING_KEY_B64`. Le installazioni esistenti hanno la vecchia chiave
pubblica in `platform_config` (quella di Asterisk) e nel proprio `install.sh` (quella di
`yggdrasil`), e non accettano ciò che firma la chiave nuova. La procedura per passare le
installazioni esistenti alla chiave nuova è manuale e non è scritta né provata: è un limite
dichiarato. Se la chiave è compromessa, vale lo stesso: chi ha la vecchia chiave pubblica
continua a fidarsi di ciò che la vecchia privata firma, finché non viene aggiornato a mano.

### Presupposti e limiti

- I workflow presuppongono runner effimeri ospitati da GitHub. Su un runner self-hosted la
  rimozione della chiave con `if: always()` non è garantita in caso di timeout del job.
- Il confronto dei rami usa lo stato al momento del fetch del checkout.
- La chiave privata resta in `RUNNER_TEMP` dal passo "Chiave di firma" al passo "Rimozione
  della chiave", subito dopo la build di `yggdrasil`: nessuno dei passi successivi la usa
  (verificato con `grep` negli script di `packaging/`).

### Cosa non è stato provato

I workflow non sono mai stati eseguiti su GitHub. Le prove sono state fatte in locale: gli
script sui loro casi, una simulazione del job `build` con un tag fittizio (pezzo 3), lo script
di `matrix-setup` estratto dal workflow ed eseguito (quattordici id, nell'ordine del file;
file vuoto, solo commenti o un id non ammesso: uscita 1) e il job `install-test` simulato su
`debian-12` e `alpine-3.22` con i file di una release assemblata, tutti a 0644 come dopo
`download-artifact` (pezzo 4). Nello specifico non è provato:

- `actionlint` 1.7.12 (immagine `rhysd/actionlint@sha256:b1934ee5f1c509618f2508e6eb47ee0d3520686341fec936f3b79331f9315667`)
  esce con 0 senza output, ma controlla la sintassi e gli input noti, non la
  semantica delle azioni di terze parti né la risoluzione degli SHA;
- accettazione dei file da parte di GitHub, permessi dei job, environment `release`, secret e
  regole di approvazione;
- l'esistenza di `refs/remotes/origin/master` e `refs/remotes/origin/develop` dopo
  `actions/checkout` con `fetch-depth: 0` su un push di tag: si presume di sì, ma non è
  verificato. Se manca un ramo, `check-release-tag.sh` fallisce con "il ramo ... non esiste"
  (nessun tag accettato per errore);
- `git merge-base` su un clone reale di GitHub (provato solo su repository locali e con un
  oggetto rimosso a mano);
- lo strumento di verifica eseguito su un runner CI;
- la semantica degli input delle azioni alle versioni fissate (`actions/checkout` v7.0.1,
  `actions/cache` v6.1.0,
  `actions/upload-artifact` v7.0.1, `actions/download-artifact` v8.0.1,
  `actions/attest-build-provenance` v4.2.2, `softprops/action-gh-release` v3.0.3);
- `rustup` e la toolchain di `packaging/versions.env` sul runner `ubuntu-24.04`;
- i quattordici job di `install-test`: `fromJSON` nella matrice, i container `--privileged`
  con systemd o OpenRC sui runner `ubuntu-24.04`, la CPU con AVX per MongoDB, i permessi dei
  file dopo `download-artifact`, i tempi (i timeout sono 60, 120 e 30 minuti, quest'ultimo
  stimato dai tempi locali), lo spazio su disco e i limiti di Docker Hub ai download anonimi
  (in locale due immagini su nove hanno dato `429 Too Many Requests` al primo tentativo);
- `mkdir -p` di `packaging/dist/` in `install-test.sh` su un checkout pulito;
- `cargo test --workspace` del gate su un runner pulito (compresi i test che avviano MongoDB
  con Docker), `rustup` preinstallato sul runner;
- l'attestazione di provenienza (su un repository privato può fallire per il piano), la creazione della release, il flag `prerelease`, le note
  generate, e `gh attestation verify`;
- la modalità `rendered` del test di installazione usa URL locali (`https://localhost:18443`),
  non quelli di GitHub: gli URL reali nello script generato dal workflow non sono stati
  provati;
- la rotazione della chiave e la migrazione delle installazioni esistenti;
- ARM64; i sistemi fuori dalla matrice;
- `LC_ALL=C` in `build-release.sh` vale anche per docker, cargo e tar che lo script avvia:
  provato con una sola build;
- la sonda dei descrittori, che nel pezzo 2 falliva a caso prima della correzione, è stata
  verde in 10 esecuzioni consecutive su Debian 12 (pezzo 2), in tre esecuzioni `explicit` per
  sistema su Debian 12 e Alpine 3.22 (pezzo 4) e in una per modalità su ciascuno dei
  quattordici sistemi: non è stata ripetuta oltre;
- il redirect di GitHub dall'indirizzo di download della release verso l'host degli asset,
  seguito dall'updater (`reqwest`), e il timeout di 300 s dell'updater per un download di
  circa 133 MB (il tarball di Asterisk, 133319292 byte, da 83 MB prima del pezzo 4: serve
  almeno circa 0,45 MB/s);
- il comportamento di `softprops/action-gh-release` su una release già esistente per lo
  stesso tag (sostituzione, errore o altro);
- l'attestazione di `install.sh` e `SHA256SUMS` e `gh attestation verify install.sh`.

Da controllare al primo rilascio: che il gate passi su un runner pulito; che l'elenco dei
riferimenti remoti di `preflight` mostri `refs/remotes/origin/master` e
`refs/remotes/origin/develop` e che il passo "Controllo del tag" li trovi; che `check-release-key.sh` confermi la coppia; che la build di
Asterisk e quella di `yggdrasil` stiano nel tempo e nello spazio disponibili; che i
quattordici job di `install-test` partano e passino; che i file della release siano sei e
`SHA256SUMS` (cinque voci) torni; che l'attestazione sia creata; che `install.sh` scaricato
dalla release si installi senza parametri su un sistema pulito della matrice.

## Sicurezza

- `yggdrasil.env` contiene la chiave di sessione e l'URI di MongoDB: `root:yggdrasil`, 0640,
  scritto con rename atomico da un temporaneo con umask 027; il valore è tra virgolette doppie
  con escape di `\` e `"`. Caratteri di controllo e, nei valori del TOML, virgolette e backslash
  sono rifiutati per impedire l'iniezione di altre chiavi.
- La verifica della firma avviene prima di ogni modifica al sistema, senza eccezioni: lo
  script non installa più nulla prima (fino al pezzo 3 installava `curl` e `ca-certificates`).
  Se la verifica fallisce lo script esce con 1, la directory temporanea è rimossa e il sistema
  è com'era. La chiave pubblica e lo SHA-256 dello strumento di verifica sono parametri; lo
  strumento ha un SHA-256 controllato prima di essere eseguito.
- `/var/lib/yggdrasil` è scrivibile dal servizio (decisione dell'utente per il self-update):
  un servizio compromesso può sostituire il proprio binario, che gira come `yggdrasil`, mai
  come root. Root non scrive sotto `/var/lib/yggdrasil`: lì `install.sh` opera come utente
  di servizio, e rifiuta i symlink al posto delle directory su cui root agisce (vedi
  "Installazione").
- MongoDB: chi può scrivere in `platform_config` può riscrivere `download_url` e
  `public_keys`, cioè far scaricare ed eseguire al servizio un Asterisk a sua scelta al
  riavvio successivo. Per questo `docs/mongodb.md` prescrive autenticazione, un utente
  dedicato e un'istanza dedicata. Il test di installazione usa MongoDB con autenticazione. Con
  un MongoDB senza autenticazione il rischio resta, ed è a carico di chi lo amministra.
- Su OpenRC il servizio non ha l'isolamento della unit systemd (vedi "OpenRC").
- Firewall applicativo e rilevamento delle intrusioni (Fase 2, pezzo 7): reti fidate e
  bloccate e accesso per servizio si gestiscono dalla pagina di piattaforma «Sicurezza», dalla
  TUI o dalla API v1 `/api/v1/platform/security/...`. L'ACL SIP generata (`[ygg-firewall]` in
  `pjsip.conf`) respinge con 403, senza sfida, gli IP bloccati; il pannello risponde 403
  «Accesso non consentito da questa rete». Asterisk scrive gli eventi di sicurezza in
  `/var/log/yggdrasil/security.log` (0600, ruotato come `asterisk.log`), che il servizio legge
  in coda. `yggdrasil check-security --config /etc/yggdrasil/config.toml` stampa la
  checklist dell'hardening ed esce con 1 se c'è un errore; sull'installazione di prova esce
  con 0 e nessun avviso (sezione 16m). Dietro un proxy vedi «Dietro un reverse proxy».
- Backup interni (Fase 2, pezzo 8), opzionali e spenti di default: cartella
  `/var/lib/yggdrasil/backups` 0700, file 0600, tutto dell'utente `yggdrasil`, cifrati con age;
  l'identità di recupero non compare nei log, nell'audit né nei file (sezione 16n e 21 del
  test). Vedi "Backup e ripristino".
- Provisioning dei telefoni (Fase 3, pezzo 1): `/_prov/<token>/<file>` è l'unica rotta senza
  sessione oltre a `/healthz`; i file con la password SIP si servono solo in HTTPS (l'HTTP in
  chiaro solo alle reti fidate, se la piattaforma lo permette), con il servizio `provisioning`
  del firewall, la regola `prov_scan` e un limite di frequenza; token e password non compaiono
  nei log del servizio né nell'audit (sezione 16o del test). Un reverse proxy davanti va
  istruito a non scrivere `/_prov/` nel suo log. Vedi "Provisioning dei telefoni".
- `curl` ha `--connect-timeout 30` e `--max-time 600`.
- I default di release di `install.sh` (URL, SHA-256, chiavi) sono vuoti nel repository: li
  compila `render-install.sh` quando si assembla una release (vedi "Rilascio"). Con lo script
  del repository ogni parametro va passato.

## Limiti noti

- La build di release non è riproducibile bit a bit: rustup-init è scaricato da sh.rustup.rs
  senza versione né hash fissati, i pacchetti apt non sono fissati. La toolchain Rust è fissata.
- Asterisk: la directory `keys` non è generata (un WARNING a ogni avvio, non fatale);
  `logger.conf` sì, dalla Fase 1 pezzo 3 (log in `/var/log/yggdrasil/asterisk.log`); 36 moduli non si caricano per configurazione assente (fra gli
  altri `res_parking`, `app_confbridge`, `res_pjsip_notify`; `app_page` è scartato per
  dipendenza).
- Limiti del tarball di Asterisk autonomo, descritti in `asterisk-build/README.md`: HTTPS di
  Asterisk (`CURL()`) senza CA esplicita fallisce dove `/etc/ssl/certs/ca-certificates.crt`
  non esiste: provato su AlmaLinux 8, e il file manca anche nelle immagini di AlmaLinux 9 e 10
  (famiglia RHEL); nelle immagini di Fedora 43 e 44 e di Arch il file c'è (symlink
  all'archivio del sistema), quindi lì dovrebbe funzionare, ma non è provato; su Alpine
  Asterisk gira nella localizzazione `C`; i processi lanciati da Asterisk ereditano
  `GCONV_PATH` (rimedio: `unset GCONV_PATH` o `env -u GCONV_PATH`); moduli NSS del sistema
  (`systemd`, `sss`, `ldap`, `myhostname`) mai usati da Asterisk; FIPS non supportato; le
  correzioni di sicurezza delle librerie incluse arrivano solo con una nuova release del
  tarball, non con gli aggiornamenti del sistema.
- Il tarball di Asterisk pesa circa 133 MB contro il timeout di download di 300 s
  dell'updater (circa 0,45 MB/s di banda minima); `astcachedir` non impostato.
- Il test end-to-end (sezione 16c) prova la segnalazione SIP su UDP fra container della
  stessa rete Docker: non l'audio (nessun RTP), non le chiamate su TCP (solo la porta in
  ascolto), non telefoni o provider dietro NAT, non le code. Il provider con registrazione è
  un registrar SIPp senza challenge.
- Instradamento: il test di installazione prova il failover solo con un provider che risponde
  503 (non con un trunk irraggiungibile, che passa al successivo dopo circa 32 s), il limite di
  canali con due chiamate in sequenza (non simultanee: il controllo non è atomico), gli orari
  solo con fasce e fuso (le date espanse, la Pasqua e il cambio d'ora sono provati
  dall'interprete del dialplan nei test di `config_gen`, confrontato con il valutatore).
- Interni avanzati: le code chiamano un solo telefono per membro anche con `max_devices` > 1;
  il test di installazione prova il DTMF solo in RFC 2833 (non SIP INFO né in banda) e il
  cellulare solo con i test del registro chiamate (sequenze registrate su Asterisk 22), non con
  SIPp; il riallineamento delle postazioni si ferma (con `reason: size` nel log) per un tenant
  con più di circa 800 chiavi sotto una famiglia di AstDB. Backlog della Fase 11.
- Con MongoDB non raggiungibile il servizio riprova all'infinito: con systemd il ciclo è di
  circa 32 s e il limite di avvii di default (5 in 10 s) non scatta; con OpenRC
  `respawn_max=0`. Per gli altri errori di avvio, con systemd quel limite vale e ferma la
  unit; con OpenRC il servizio viene riavviato senza limite.
- Rotazione dei log assente: `yggdrasil.log` (e, su OpenRC, `openrc.out.log` e
  `openrc.err.log`) cresce senza limite. Il servizio riapre `yggdrasil.log` su SIGHUP, ma manca
  la configurazione di logrotate. Backlog.
- TUI: la rotazione di `asterisk.log` (copia
  e svuotamento a 10 MiB) è provata solo dai test unitari del supervisore, non con l'Asterisk
  reale del test di installazione; le righe scritte fra copia e svuotamento si perdono. Il
  test di installazione usa le modalità non interattive (`--raw`, `--logs`): l'interfaccia a
  schermo è provata solo con il backend di prova di `ratatui`.
- Sicurezza: le richieste respinte dall'ACL SIP globale non scrivono eventi (Asterisk 22 non
  ne produce), quindi non compaiono nella pagina «Eventi»; le righe di `security.log` scritte
  fra la copia e lo svuotamento della rotazione si perdono; `behind_proxy` è provato nel test
  di installazione con richieste da 127.0.0.1 e l'header scritto a mano, non con un proxy vero.
- Nuova release di Asterisk dopo il setup: solo modificando `platform_config` a mano. Backlog.
- Il self-update di ADR-0004 non esiste ancora: i permessi lo consentono (il servizio scrive
  in `/var/lib/yggdrasil`), ma oggi un binario nuovo lo installa solo `install.sh`.
- Un Asterisk orfano (rimasto da un `yggdrasil` ucciso) è terminato dal cgroup con systemd e dal
  lanciatore con OpenRC: il supervisor di `yggdrasil` non controlla nulla prima di avviare
  Asterisk. Un controllo nel supervisor, indipendente dall'init, è a backlog.
- Arch Linux: `runuser` passa per la pila PAM `system-login`, quindi ogni comando che
  `install.sh` esegue come utente `yggdrasil` apre una sessione: `pam_loginuid` imposta il
  `loginuid` del processo, `pam_systemd` registra una sessione logind transitoria (classe
  `background-light`, con `user-runtime-dir@UID.service` ma senza `user@UID.service`),
  `pam_lastlog2` aggiorna il registro degli accessi, `pam_motd` può scrivere il messaggio del
  giorno nell'output che `install.sh` ristampa. Misurato: circa 30 ms per chiamata nel
  container. Non misurato: un'eventuale attesa su D-Bus dove logind manca o non risponde. Su
  sistemi con una pila PAM che impone moduli più invasivi (`pam_mount`, limiti) `runuser` ne
  subisce gli effetti. Nessun valore dell'ambiente di root arriva al processo (provato). Una
  scelta futura possibile è `setpriv --reuid --regid --init-groups` (util-linux), che non passa
  da PAM: provato a mano, non adottato per non cambiare `as_service_user`, già rivisto.
- SELinux (Fedora, AlmaLinux) non è provato: i container non lo applicano, e su una macchina
  vera può impedire l'esecuzione di `yggdrasil` e del loader di Asterisk sotto
  `/var/lib/yggdrasil` o le loro connessioni. Per accorgersene: `getenforce` (`Enforcing`
  significa attivo) e `ausearch -m avc` (rifiuti registrati). Politica SELinux fuori scope.
- Container contro macchine vere: tutte le prove girano in container (init, cgroup, rete e
  logind del container; kernel dell'host). Avvio al boot, NetworkManager o networkd reali,
  OpenRC fuori da Alpine e sistemi senza cgroup v2 non sono provati.
- L'allocatore di memoria di musl, usato da `yggdrasil` statico, è più lento di quello di
  glibc sotto carico: nessuna misura fatta. Backlog.
- `install.sh` non corregge voci non dell'utente `yggdrasil` dentro `/var/lib/yggdrasil`
  (root lì non agisce): esce con 1 e le nomina. Il controllo finale di `current` da root è
  provato a mano, non dal test automatico. Le ACL non sono considerate nel controllo dei
  genitori di root.
- La prova di sicurezza del test è statica: i symlink sono piazzati prima di `install.sh`.
  Non sono provate sostituzioni concorrenti durante l'esecuzione né hardlink; contro questi
  casi vale la regola (root non scrive sotto `/var/lib/yggdrasil`), non una verifica. Il
  filtro e il limite dell'output ristampato e la chiusura dei descrittori da 3 in su sono
  provati anche a mano in un container, con sequenze di escape, 200 kB di output e un
  processo superstite. Un processo dell'utente di servizio può comunque rallentare o
  bloccare `install.sh` (per esempio fermando il comando con un segnale): è un disservizio,
  non una scrittura di root.
- Provisioning dei telefoni: provato con SIPp e richieste `python3` (sezione 16o), non con un
  Yealink o uno Snom veri: i nomi delle chiavi vengono dalla documentazione dei produttori, e
  il comportamento di un firmware davanti a 404, 403 e 429 o a un certificato di una CA locale
  non è provato. Il token si conserva in chiaro in MongoDB (serve a mostrare l'URL) ed è nel
  backup cifrato; dopo un ripristino che cambia il token l'indice in memoria si aggiorna entro
  60 s. Nessuna CA propria caricata sui telefoni.
- Catalogo e tasti (sezione 16p): provati sui file generati, con SIPp per registrazioni e BLF,
  non su telefoni veri. Le parti marcate **[ASSUNZIONE]** in
  `docs/progress/tasks/2026-12-05-prova-catalogo-tasti.md` vanno confermate su hardware: le
  chiavi Fanvil (dai template FusionPBX), i parametri Gigaset (dal template wazo, firmware 2.48,
  e il MAC maiuscolo da un solo esempio), il file comune del W80B (`y000000000103.cfg`) e
  `handset.X.*` nel file con il MAC, gli indici delle lingue Poly, le linee delle basi Gigaset
  e del W80B. Non sono provati il comportamento dei tasti su un firmware, il BLF che si accende
  davvero e la registrazione dei portatili DECT.
- File personalizzati e firmware (sezione 16q): provati sui file generati e con firmware
  casuali, non su telefoni veri. Da confermare su hardware le parti **[ASSUNZIONE]** di
  `docs/progress/tasks/2026-12-05-prova-template-firmware.md`: il blocco firmware Gigaset, gli
  `APP_FILE_PATH_<modello>` del master Poly comune, le «Aggiunte» che ripetono una chiave su
  Snom, Grandstream e Gigaset, e se un Yealink riscarica lo stesso firmware a ogni controllo
  (il server risponde sempre 200 col corpo intero). Un caricamento rifiutato prima della
  lettura del corpo (parametri sbagliati) con un corpo di molti MiB può arrivare al client
  come errore di rete invece che come 422.
- HTTPS nel test: provato con una CA locale aggiunta allo store di sistema e un server
  `python3` su `localhost`; non contro un server pubblico con una catena reale.
- `install.sh` con i default compilati esiste solo in una release: nessuna è stata ancora
  pubblicata (vedi "Rilascio", "Cosa non è stato provato").
- `install.sh`: la rimozione dei file parziali e i timeout di `curl` non sono stati provati
  con guasti indotti; non è provato `install.sh` lanciato da un utente non root, né il ramo
  `delgroup` dopo un `adduser` fallito, né le shell di ripiego `/bin/false`.
- Nessuna disinstallazione e nessun self-update; l'aggiornamento (sostituzione del symlink
  `current`) è provato solo rieseguendo lo script con la stessa versione, non da una versione
  a un'altra. Non è provato l'aggiornamento di un'installazione fatta con lo script del pezzo
  3 (unit con `After=mongod.service`, MongoDB locale senza autenticazione): il nuovo script
  sostituisce la unit e non tocca MongoDB né `yggdrasil.env`.
- Solo x86_64: niente ARM64.
