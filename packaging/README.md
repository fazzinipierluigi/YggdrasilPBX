# packaging

Build di release, installazione di Yggdrasil PBX come servizio systemd e pubblicazione delle
release. La build di Asterisk (il tarball che `yggdrasil` scarica al primo avvio) sta in
`asterisk-build/`, vedi `asterisk-build/README.md`. Spec:
`docs/superpowers/specs/2026-10-05-install-systemd-design.md` (installazione) e
`docs/superpowers/specs/2026-10-05-ci-release-design.md` (CI e release).

## Contenuto

| File | Cosa fa |
|---|---|
| `build-release.sh` | Sull'host: compila `yggdrasil` in un container Debian 12 e produce in `packaging/dist/` il tarball firmato, lo strumento di verifica e il suo SHA-256. |
| `container-build-release.sh` | Eseguito dentro il container di build (non si lancia a mano). |
| `versions.env` | Toolchain Rust della build di release (`RUST_TOOLCHAIN`). Le immagini Docker sono quelle di `asterisk-build/versions.env`. |
| `yggdrasil.service` | La unit systemd, copiata nel tarball. |
| `install.sh` | Installa il servizio su Debian 12 x86_64, da root. |
| `install-test.sh` | Test di installazione in un container Debian 12 con systemd. |
| `test/Dockerfile`, `test/in-container-test.sh` | Immagine e verifiche del test di installazione. |
| `check-release-tag.sh` | Controlla che un tag di release sia ammesso (forma, versione del crate, ramo). |
| `check-release-key.sh` | Controlla che la chiave privata di firma corrisponda alla pubblica committata. |
| `render-install.sh` | Genera l'`install.sh` di una release, con i sette default compilati. |
| `assemble-release.sh` | Raccoglie in una directory i file di una release, li verifica e scrive `SHA256SUMS`. |
| `release-signing.pub.b64` | Chiave pubblica di firma della release (una riga, base64). Non esiste ancora: la crea chi gestisce il progetto, vedi "Rilascio". |

## Build di release

Prerequisiti:

- Docker e accesso alla rete (immagine Debian, pacchetti apt, rustup, crates);
- la chiave privata di firma, fuori dal repository, mai committata né incollata in log o chat;
- i due artefatti di `asterisk-build/` (`asterisk-build/build.sh` li produce): serve
  `asterisk-build/dist/asterisk-VERSIONE-linux-x86_64.runtime-deps.txt`.

Comando:

```bash
YGGDRASIL_SIGNING_KEY=/percorso/chiave.priv packaging/build-release.sh
```

Artefatti in `packaging/dist/` (git-ignored):

- `yggdrasil-VERSIONE-linux-x86_64.tar.gz`: tarball firmato (firma ed25519 in coda al flusso
  gzip). Contiene `VERSION`, `runtime-deps.txt`, `yggdrasil` (binario) e `yggdrasil.service`,
  con proprietario 0/0, ordine dei file e mtime fissi (`SOURCE_DATE_EPOCH`, altrimenti la data
  dell'ultimo commit) e gzip senza nome e data. Pesa circa 9,8 MB, il binario circa 27,7 MB. Il binario è statico (musl), senza dipendenze dalla libc del sistema;
- `yggdrasil-sign-linux-x86_64` e `yggdrasil-sign-linux-x86_64.sha256`: lo strumento che
  `install.sh` usa per verificare la firma, con il suo SHA-256;
- `tools/`: `yggdrasil-sign`, `yggdrasil-asterisk-config` e `yggdrasil-ari-ping`, statici, che
  `asterisk-build/smoke-test.sh` esegue (non fanno parte della release);
- `cache/` (circa 2,5 GB): rustup, cargo e target della build, per le build successive.

Variabile facoltativa `YGGDRASIL_RELEASE_VERSION`: se impostata, al posto della versione di
`Cargo.toml` dà il nome al tarball e il contenuto al file `VERSION` (così un tag canary
produce `yggdrasil-0.1.0-canary.1-linux-x86_64.tar.gz`). Ammessi lettere, cifre, `.`, `+` e
`-`, e non può iniziare con `.`; un valore diverso fa uscire lo script con 1 prima di
qualunque `docker run`. Il controllo è indipendente dalla lingua (`LC_ALL=C`).

Durata misurata: 107 s la prima volta (rustup e compilazione dell'intero workspace in release),
31 s con la cache calda. La versione `VERSIONE` è quella di `crates/yggdrasil-server/Cargo.toml`
(sezione `[package]`). Il tarball si può verificare a mano con
`yggdrasil-sign verify chiave.pub tarball`.

## Installazione

Sistema supportato: solo Debian 12, solo x86_64. Su altri sistemi lo script esce con errore.

Come si ottiene `install.sh`: dalla release (vedi "Rilascio"), dove è generato con i default
compilati, oppure dal repository (`packaging/install.sh`), dove i default sono vuoti e ogni
parametro va passato. In ogni caso: scaricare lo script, leggerlo, poi eseguirlo. Non usare
`curl ... | bash`: lo script gira da root e una pipe esegue ciò che arriva senza che nessuno
l'abbia visto, anche se il download si interrompe a metà.

```bash
sudo ./install.sh \
    --tarball https://esempio.org/release/yggdrasil-0.1.0-linux-x86_64.tar.gz \
    --verify-tool https://esempio.org/release/yggdrasil-sign-linux-x86_64 \
    --verify-tool-sha256 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef \
    --public-key CHIAVE_PUBBLICA_DI_FIRMA_DELLA_RELEASE_IN_BASE64 \
    --asterisk-url https://esempio.org/release/asterisk-22.11.0-linux-x86_64.tar.gz \
    --asterisk-version 22.11.0 \
    --asterisk-public-key CHIAVE_PUBBLICA_DI_FIRMA_DI_ASTERISK_IN_BASE64
```

Con un MongoDB esistente, l'URI si passa nella variabile d'ambiente `MONGODB_URI` (preferita:
non compare in `ps`), da una shell di root:

```bash
export MONGODB_URI='mongodb://db.esempio.org:27017/'
./install.sh --tarball /percorso/yggdrasil-0.1.0-linux-x86_64.tar.gz
```

Seguono gli stessi parametri dell'esempio precedente.

Parametri (`--help` li elenca): `--tarball`, `--verify-tool` (percorso locale o URL),
`--verify-tool-sha256` (64 cifre esadecimali), `--public-key`, `--asterisk-url`,
`--asterisk-version`, `--asterisk-public-key` (base64), `--mongodb-uri` (facoltativo). Un
parametro con default vuoto nello script è obbligatorio: nello script del repository lo sono
tutti tranne l'URI di MongoDB; nello script di una release i sette default sono compilati e
si possono sempre sovrascrivere da riga di comando. L'URI di MongoDB si passa con la variabile d'ambiente
`MONGODB_URI` oppure con `--mongodb-uri`; se ci sono entrambi vince l'argomento, e un valore
vuoto è rifiutato in entrambi i casi (uscita 2). Un argomento è visibile in `ps`: per un URI
con credenziali usare la variabile. Senza URI lo script installa MongoDB Community 8.0 in
locale dal repository ufficiale e usa `mongodb://localhost:27017/`. Uscita: 0 successo, 1
errore, 2 uso errato.

Passi, nell'ordine:

1. controllo di piattaforma (root, Debian 12, x86_64) e delle directory su cui root agisce
   (vedi "Symlink rifiutati"): nessuna modifica;
2. `curl` e `ca-certificates`: se mancano, vengono installati con apt (che aggiorna anche i
   propri indici con `apt-get update`). È l'unica modifica al sistema fatta prima della
   verifica della firma, annunciata con una riga `==>`. Senza `curl`
   nulla è scaricabile; `ca-certificates` serve ai download HTTPS e anche a runtime, perché
   `yggdrasil` scarica Asterisk in HTTPS con le radici di sistema. Sono pacchetti Debian,
   firmati da apt;
3. download dello strumento di verifica e controllo del suo SHA-256;
4. download del tarball e verifica della firma con la chiave pubblica indicata: se fallisce lo
   script esce con 1 e, oltre ai due pacchetti del passo 2 (con le loro dipendenze), il sistema
   non è stato modificato; la directory temporanea viene rimossa;
5. estrazione in una directory temporanea (`--no-same-owner`: il proprietario scritto nel
   tarball non conta) e controllo che i quattro file siano regolari;
6. installazione dei pacchetti di `runtime-deps.txt` con apt;
7. MongoDB: se non è stato dato un URI e `mongod` manca, installa `mongodb-org` 8.0 e avvia
   `mongod`; altrimenti nessuna installazione locale;
8. utente di sistema `yggdrasil` (shell `nologin`);
9. directory; binario in `versions/VERSIONE/` e symlink `current`, creati come utente
   `yggdrasil` (vedi "Regola dei proprietari"); controllo, da root e in sola lettura, che
   `/var/lib/yggdrasil/current/yggdrasil` sia un file regolare eseguibile dentro `versions/`;
10. `yggdrasil.env` (chiave di sessione casuale e URI di MongoDB) e `config.toml`, solo se non
    esistono già;
11. unit in `/etc/systemd/system`, `daemon-reload` e `enable` (non avvia né riavvia il
    servizio);
12. messaggio finale: i passi del primo avvio, oppure, su un sistema già configurato, la
    richiesta di riavvio (vedi "Aggiornamento").

File e directory creati:

| Percorso | Proprietario | Modo |
|---|---|---|
| `/var/lib/yggdrasil` | yggdrasil:yggdrasil | 0750 |
| `/var/lib/yggdrasil/versions`, `versions/VERSIONE` | yggdrasil:yggdrasil | 0755 |
| `/var/lib/yggdrasil/versions/VERSIONE/yggdrasil` | yggdrasil:yggdrasil | 0755 |
| `/var/lib/yggdrasil/current` | symlink a `versions/VERSIONE`, di yggdrasil | |
| `/var/lib/yggdrasil/asterisk` | yggdrasil:yggdrasil | 0750 |
| `/etc/yggdrasil` | root:yggdrasil | 0750 |
| `/etc/yggdrasil/asterisk` | yggdrasil:yggdrasil | 0700 |
| `/var/log/yggdrasil` | yggdrasil:yggdrasil | 0750 |
| `/etc/yggdrasil/yggdrasil.env` | root:yggdrasil | 0640 |
| `/etc/yggdrasil/config.toml` | root:yggdrasil | 0640 |
| `/etc/systemd/system/yggdrasil.service` | root:root | 0644 |
| keyring e `.list` del repository MongoDB (solo se installato) | root:root | 0644 |

Regola dei proprietari: tutto ciò che sta sotto `/var/lib/yggdrasil` è dell'utente di
servizio, che lo può scrivere. È una decisione dell'utente (2026-10-05) per il self-update di
ADR-0004: il servizio prepara la versione nuova in `versions/` e ripunta `current` con un
rename, che avviene in `/var/lib/yggdrasil`; serve quindi la scrittura sulla directory
intera. Conseguenza accettata: un servizio compromesso (o l'Asterisk che avvia) può
sostituire il proprio binario e ripuntare `current`. Quel binario gira comunque come utente
`yggdrasil`, mai come root, e non può scrivere in `/etc/yggdrasil` (`config.toml`,
`yggdrasil.env`), nella unit o nel resto del sistema.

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
  percorso che systemd esegue) sia un file regolare eseguibile che risolve dentro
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
all'inizio, lo script aggiorna binario, symlink `current` e unit, e alla fine dice che serve:

```bash
sudo systemctl restart yggdrasil
```

Il riavvio non è automatico: possono esserci chiamate in corso, e il riavvio le interrompe.
Finché non si riavvia, gira il binario vecchio. In questo caso i parametri `--asterisk-*`
sono ignorati (lo script lo dice): `config.toml` esiste già e dopo il setup vale
`platform_config`. Se il wizard non è ancora stato completato, la sezione `[asterisk]` di
`/etc/yggdrasil/config.toml` va corretta a mano. Il passaggio da una versione a un'altra non è stato provato: il test
riesegue lo script con la stessa versione (vedi "Limiti noti").

Nuova release di Asterisk dopo il setup: oggi si ottiene solo modificando a mano
`download_url`, `version` e `public_keys` nel documento `_id: "asterisk"` della collezione
`platform_config` (database `yggdrasil_control`) e riavviando il servizio. Non c'è un comando
dedicato: è a backlog.

## Primo avvio

```bash
sudo systemctl start yggdrasil
# completare il wizard (tre passi) su http://127.0.0.1:8080/setup
sudo systemctl restart yggdrasil
```

Il wizard ascolta solo su `127.0.0.1:8080`. Da un server senza desktop si raggiunge con un
tunnel SSH, dal proprio computer:

```bash
ssh -L 8080:127.0.0.1:8080 utente@server
```

e poi si apre `http://127.0.0.1:8080/setup` nel proprio browser. Non cambiare `bind_addr` in
`/etc/yggdrasil/config.toml` prima di aver completato il wizard: il wizard è senza
autenticazione, e chiunque raggiunga la porta potrebbe creare l'amministratore.

Dopo il terzo passo del wizard il servizio esce con codice 0 (`Restart=on-failure` non lo
riavvia), perciò il riavvio è manuale. Al secondo avvio `yggdrasil` scarica Asterisk
dall'URL configurato, ne verifica la firma, lo avvia e controlla ARI.

Log: il log di `yggdrasil` è in `/var/log/yggdrasil/yggdrasil.log` (percorso della sezione
`[logging]`); gli errori di avvio (per esempio MongoDB non raggiungibile) finiscono lì e non in
`journalctl -u yggdrasil`, dove si vede solo l'uscita con codice 1. I messaggi di Asterisk vanno
nel journal della unit (nessun `logger.conf` è generato).

Il file di log non ha rotazione: `yggdrasil.log` cresce senza limite. Il servizio riapre il
file su SIGHUP, ma nessuna configurazione di logrotate è installata (vedi "Limiti noti").

TLS: `install.sh` configura `direct_http` su `127.0.0.1:8080`. Certificati, `bind_addr` e
porta si cambiano a mano nella sezione `[server]` di `/etc/yggdrasil/config.toml` (non
scrivibile dal servizio), a wizard completato, poi `systemctl restart yggdrasil`. Non esiste un reverse proxy
preconfigurato.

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

## La unit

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
- `/var/log/yggdrasil`: file di log.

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

## Test di installazione

```bash
YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub packaging/install-test.sh
```

Prerequisiti: `build-release.sh` e `asterisk-build/build.sh` già eseguiti, Docker, rete (apt,
repository di MongoDB) e una CPU con AVX (richiesta da MongoDB). Il container usa `--privileged`
(con cgroup v2, `--cgroupns=host`, `/sys/fs/cgroup` in lettura e scrittura) perché systemd gira
come PID 1; lo è solo quel container, con nome univoco, rimosso a fine script, su errore e su
INT/TERM; ogni comando `docker` ha un `timeout`. Non viene toccato l'host. Durata
nell'esecuzione di riferimento: 94 s (immagine in cache).

L'immagine di test non contiene `curl` né `ca-certificates`: li installa `install.sh`, ed è
quel ramo a essere eseguito. Contiene `openssl` e `python3`, che servono solo al test.

Modalità, scelta con `YGGDRASIL_INSTALL_TEST_MODE`:

- `explicit` (default): l'installazione reale usa `packaging/install.sh` con tutti i parametri.
  192 verifiche;
- `rendered`: l'installazione reale usa l'`install.sh` generato da `render-install.sh` con
  `--base-url https://localhost:18443`, eseguito senza alcun parametro, come farà chi scarica
  una release. 201 verifiche: le 192 più 9 di una sezione 5b, che controlla che i sette
  default siano compilati e coerenti (il generato differisce dal sorgente solo nelle righe
  `DEFAULT_*`; tarball, strumento e relativo SHA-256, le due chiavi, versione e URL di
  Asterisk; le righe `version`, `download_url` e `public_keys` di `config.toml`). Le prove
  negative, la seconda esecuzione e le prove di sicurezza usano ancora `install.sh` con i
  parametri espliciti. Gli URL sono quelli del server locale, non quelli di GitHub.

Quale tarball: quello di `YGGDRASIL_RELEASE_VERSION` se impostata (in entrambe le modalità);
altrimenti in `explicit` quello della versione di `Cargo.toml`, in `rendered` l'unico
`yggdrasil-*-linux-x86_64.tar.gz` presente in `packaging/dist/` (con più di uno, errore).

Sequenza (192 verifiche in `explicit`, 201 in `rendered`):

1. server HTTP locale per gli artefatti (`python3`);
2. prova negativa con una chiave pubblica diversa (32 byte casuali): uscita 1, messaggio
   `verifica della firma del tarball fallita`; nessun utente, nessuna directory, nessuna
   unit, niente MongoDB, nessun file temporaneo rimasto. Unica modifica: `curl`,
   `ca-certificates` e le loro dipendenze (l'elenco dei pacchetti aggiunti è confrontato con
   quello atteso);
3. prova negativa con la chiave giusta e una copia del tarball con un byte alterato: stesso
   rifiuto, stesso stato. È questo il caso "tarball manomesso"; il caso 2 da solo non lo
   prova, perché una chiave casuale può essere rifiutata già alla decodifica;
4. HTTPS: una CA locale generata con `openssl` viene aggiunta allo store di sistema
   (`update-ca-certificates`) e gli artefatti sono serviti su `https://localhost:18443`;
   prima dell'aggiunta `curl` rifiuta il certificato (codice 60), dopo lo accetta;
5. installazione reale con tutti gli URL in HTTPS, MongoDB locale e `umask 077` (log senza
   chiave di sessione né URI; messaggio finale con tunnel SSH e avviso su `bind_addr`);
6. proprietari e modi della tabella; tutto sotto `/var/lib/yggdrasil` è di
   `yggdrasil:yggdrasil`; il binario installato è identico a quello del tarball; `/var/lib`,
   `/etc` e `/var/log` sono `root:root` 0755;
7. l'utente `yggdrasil` (prove con `runuser`) scrive in `versions/` ed esegue la sequenza
   del self-update (staging, rename, `current` ripuntato, rollback); non può scrivere in
   `/etc/yggdrasil`, in `config.toml`, in `yggdrasil.env`, nella unit, né rinominare
   `/etc/yggdrasil/asterisk`, `/var/lib/yggdrasil` e `/var/log/yggdrasil`;
8. primo avvio e `/healthz`;
9. hardening effettivo, dentro il mount namespace del servizio (`nsenter`): da root la
   scrittura in `/usr`, in `/etc/yggdrasil`, in `config.toml`, in `yggdrasil.env` e in
   `/var/lib` fallisce; con utente e gruppo del servizio la creazione e la rimozione di un
   file in `versions/` e il rename di `current` riescono; `ProtectSystem`,
   `NoNewPrivileges` e `ReadWritePaths` riportati da `systemctl show`, `NoNewPrivs: 1` nel
   processo;
10. wizard in tre POST; l'ultimo risponde "Riavvia il servizio" e il servizio termina con
    codice 0;
11. secondo avvio;
12. Asterisk 22.11.0 scaricato da `https://localhost` (il log del server HTTPS registra il
    GET, quello HTTP no), installato e avviato come utente `yggdrasil`; il processo esegue
    proprio il binario scaricato (`/proc/PID/exe`);
13. credenziali ARI da `platform_config`, `GET /asterisk/info` a 200 e `system.version`
    uguale alla versione attesa;
14. PID invariato dopo 35 s e `NRestarts=0`;
15. `pbx_config`, `app_queue` e `res_pjsip` in esecuzione; `pjsip.conf`, `extensions.conf` e
    `queues.conf` presenti, con il contesto `[tenant-acme]` del tenant creato dal wizard;
16. UDP 5060 in ascolto, del processo `asterisk`;
17. seconda `install.sh` con `/var/lib/yggdrasil` lasciata `root:root` 0755: file invariati,
    proprietario e modo corretti, messaggio di aggiornamento (riavvio richiesto, parametri
    `--asterisk-*` ignorati), servizio non riavviato dallo script; poi riavvio e servizio
    sano;
18. stop senza processi `asterisk`;
19. prova di sicurezza: una directory di root (`/opt/bersaglio`, 0700, con un file
    sentinella) è il bersaglio. Come utente `yggdrasil` il test sostituisce con un symlink
    al bersaglio, un caso alla volta, `versions`, `versions/VERSIONE` e `asterisk`; ogni
    volta esegue `install.sh` da root e verifica che il bersaglio sia intatto (proprietario,
    modo, mtime, elenco dei file, contenuto della sentinella). Lo script esce con 1, nomina
    la voce e ristampa l'errore del comando eseguito come `yggdrasil`. Sono questi tre casi
    a provare il modello dei privilegi. Un quarto caso punta `current` e `current.new` al
    bersaglio: `install.sh` riesce e ripunta `current`; prova solo che `ln -sfnT` e `mv -fT`
    sostituiscono un symlink senza seguirlo, e passerebbe anche se a eseguirli fosse root.
    In più, un symlink al posto di `/etc/yggdrasil/asterisk` (piazzato da root: il servizio
    non può) è rifiutato con uscita 1. Stato ripristinato e servizio di nuovo sano;
20. descrittori: `install.sh` gira con stdout e stderr su un file di root e con un
    descrittore in più (7) aperto in scrittura su un altro file di root; una sonda legge
    `/proc/PID/fd` dello script eseguito come `yggdrasil`. Ogni descrittore punta al binario
    estratto o al file di output nella directory temporanea di root (0700), oppure al file
    che lo script stesso apre sotto `/var/lib/yggdrasil`; nessuno al log di root, al file
    del descrittore 7, a un terminale, a una pipe o a un socket. La fotografia di
    `/proc/PID/fd` è una sola lettura (elenco e destinazioni nello stesso processo),
    accettata solo se una seconda lettura la conferma: prima si espandeva il glob e si
    leggevano i link uno alla volta, e la sonda poteva fotografare a cavallo della
    redirezione di dash, fallendo a caso (2 esecuzioni su 5). Le asserzioni non sono
    cambiate; dopo la correzione 10 esecuzioni su 10 sono verdi. Resta una finestra teorica
    dichiarata: due letture identiche ma entrambe prese in uno stato transitorio (la prova
    fallirebbe comunque, non passerebbe a torto);
21. `yggdrasil.env` a 0640; chiave di sessione e password ARI assenti da tutti i log (un log
    mancante è un fallimento).

Mutazioni di controllo eseguite una volta, a mano (ognuna fa fallire il test): firma non
verificata per un tarball locale; `install.sh` che esegue da root, senza `runuser`, le
operazioni sotto `/var/lib/yggdrasil` (fallisce la prova di sicurezza, verificato
separatamente per i casi `versions`, `versions/VERSIONE` e `asterisk`: il bersaglio di root
cambia modo e, nel primo caso, riceve una directory); `install.sh` che lascia ereditare i
propri descrittori al comando dell'utente di servizio (fallisce la verifica 20: il log di
root e il file del descrittore 7 compaiono fra i descrittori del processo).

Prove a mano in un container uguale, fuori dal test automatico: `MONGODB_URI` dall'ambiente
finisce in `yggdrasil.env` senza installare MongoDB e senza comparire nel log, e con anche
`--mongodb-uri` vince l'argomento; con MongoDB fermo il servizio
esce con 1 dopo 30 s e systemd lo riavvia ogni 32 s, tornando sano appena `mongod` riparte;
dopo `kill -9` di Asterisk il supervisor lo riavvia senza che la unit si riavvii; dopo un
riavvio del container `mongod` e `yggdrasil` ripartono da soli.

## Rilascio

Pezzo 3 del packaging: due workflow GitHub in `.github/workflows/` (descritti qui come sono nel
commit che li introduce) e gli script che chiamano. La decisione è in ADR-0001 (con la
correzione del 2026-10-05) e in ADR-0004, in `docs/progress/DECISIONS.md`. Il supporto
dichiarato è Debian 12 x86_64.

### I workflow

`ci.yml` parte su push e pull request verso `develop` e `master`, e può essere richiamato da
altri workflow. Ha un solo job, `gate`, su `ubuntu-24.04` (timeout 60 minuti, permesso
`contents: read`): checkout, installazione della toolchain Rust fissata in
`packaging/versions.env`, poi `cargo fmt --all --check`, `cargo clippy --workspace
--all-targets --locked -- -D warnings` e `cargo test --workspace --locked -- --test-threads=1`.
Un'esecuzione più nuova sullo stesso ramo cancella quella in corso.

`release.yml` parte su push di un tag `MAJOR.MINOR.PATCH` o `MAJOR.MINOR.PATCH-canary.*`. Ha
quattro job, e nessun permesso a livello di workflow. Presuppone runner effimeri ospitati da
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
   - `asterisk-build/build.sh` e `asterisk-build/smoke-test.sh`;
   - `packaging/build-release.sh` con `YGGDRASIL_RELEASE_VERSION` uguale al tag;
   - rimozione della chiave privata (sempre, anche dopo un errore): è l'ultimo uso della
     chiave, e il passo successivo avvia un container privilegiato che scarica pacchetti
     dalla rete;
   - `packaging/install-test.sh` in modalità `rendered`, con la stessa variabile;
   - `packaging/assemble-release.sh` con `--base-url` sull'indirizzo dei download della
     release del repository;
   - caricamento della directory assemblata come artefatto `release-assets`, conservato 7
     giorni.
4. `publish` (timeout 15 minuti; `contents: write`, `id-token: write`, `attestations: write`):
   scarica l'artefatto, verifica `SHA256SUMS`, attesta la provenienza dei due tarball, dello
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
  `DIR` (nuova o vuota) il tarball di `yggdrasil`, quello di Asterisk con il suo
  `runtime-deps.txt`, lo strumento di verifica con il suo `.sha256`, genera `install.sh` e
  scrive `SHA256SUMS` (sei voci, senza percorsi). Prima di generare `install.sh` verifica la
  release con sé stessa: le firme dei due tarball con lo strumento e la chiave pubblica che
  vengono pubblicati, e il file `VERSION` del tarball di `yggdrasil` contro il tag. In caso
  di errore non lascia una release a metà.
- Tutti gli script di validazione fissano `LC_ALL=C`: prima un intervallo come `[A-Za-z]`
  accettava lettere accentate con una lingua come `it_IT.UTF-8`.

### Cosa contiene una release

Sette file: `yggdrasil-VERSIONE-linux-x86_64.tar.gz`, `asterisk-22.11.0-linux-x86_64.tar.gz`,
`asterisk-22.11.0-linux-x86_64.runtime-deps.txt`, `yggdrasil-sign-linux-x86_64`,
`yggdrasil-sign-linux-x86_64.sha256`, `install.sh` e `SHA256SUMS`. L'unica firma verificata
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

Dalla pagina della release si scarica `install.sh`, lo si legge, e lo si esegue come root,
senza parametri (i sette default sono compilati nello script):

```bash
sudo ./install.sh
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
6. Creare il tag e farne il push: `0.1.0` dal commit di `master` che contiene tutto, oppure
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
script sui loro casi, e una simulazione del job `build` con un tag fittizio. Nello specifico:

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
  `actions/upload-artifact` v7.0.1, `actions/download-artifact` v8.0.1,
  `actions/attest-build-provenance` v4.2.2, `softprops/action-gh-release` v3.0.3);
- `rustup` e la toolchain di `packaging/versions.env` sul runner `ubuntu-24.04`;
- il container `--privileged --cgroupns=host` con systemd sui runner `ubuntu-24.04`, la CPU con AVX per
  MongoDB, i tempi (i timeout sono 60 e 120 minuti) e lo spazio su disco;
- `cargo test --workspace` del gate su un runner pulito (compresi i test che avviano MongoDB
  con Docker), `rustup` preinstallato sul runner;
- l'attestazione di provenienza (su un repository privato può fallire per il piano), la creazione della release, il flag `prerelease`, le note
  generate, e `gh attestation verify`;
- la modalità `rendered` del test di installazione usa URL locali (`https://localhost:18443`),
  non quelli di GitHub: gli URL reali nello script generato dal workflow non sono stati
  provati;
- la rotazione della chiave e la migrazione delle installazioni esistenti;
- ARM64 e le distribuzioni diverse da Debian 12;
- `LC_ALL=C` in `build-release.sh` vale anche per docker, cargo e tar che lo script avvia:
  provato con una sola build;
- le 10 esecuzioni consecutive della sonda dei descrittori precedono le ultime modifiche di
  `install-test.sh`: dopo c'è una esecuzione per modalità (`explicit` e `rendered`);
- il redirect di GitHub dall'indirizzo di download della release verso l'host degli asset,
  seguito dall'updater (`reqwest`), e il timeout di 300 s dell'updater per un download di
  circa 83 MB (il tarball di Asterisk);
- il comportamento di `softprops/action-gh-release` su una release già esistente per lo
  stesso tag (sostituzione, errore o altro);
- l'attestazione di `install.sh` e `SHA256SUMS` e `gh attestation verify install.sh`.

Da controllare al primo rilascio: che il gate passi su un runner pulito; che l'elenco dei
riferimenti remoti di `preflight` mostri `refs/remotes/origin/master` e
`refs/remotes/origin/develop` e che il passo "Controllo del tag" li trovi; che `check-release-key.sh` confermi la coppia; che la build di
Asterisk e quella di `yggdrasil` stiano nel tempo e nello spazio disponibili; che il container
con systemd parta; che i file della release siano sette e `SHA256SUMS` torni; che l'attestazione
sia creata; che `install.sh` scaricato dalla release si installi senza parametri su una Debian
12 pulita.

## Sicurezza

- `yggdrasil.env` contiene la chiave di sessione e l'URI di MongoDB: `root:yggdrasil`, 0640,
  scritto con rename atomico da un temporaneo con umask 027; il valore è tra virgolette doppie
  con escape di `\` e `"`. Caratteri di controllo e, nei valori del TOML, virgolette e backslash
  sono rifiutati per impedire l'iniezione di altre chiavi.
- La verifica della firma avviene prima di ogni modifica al sistema, con una sola eccezione
  dichiarata: i pacchetti Debian `curl` e `ca-certificates`, installati con apt se mancano
  (con le loro dipendenze). Se la verifica fallisce lo script esce con 1, la directory
  temporanea è rimossa e, oltre a quei pacchetti, il sistema è com'era. La chiave pubblica e
  lo SHA-256 dello strumento di verifica sono parametri; lo strumento ha un SHA-256
  controllato prima di essere eseguito.
- `/var/lib/yggdrasil` è scrivibile dal servizio (decisione dell'utente per il self-update):
  un servizio compromesso può sostituire il proprio binario, che gira come `yggdrasil`, mai
  come root. Root non scrive sotto `/var/lib/yggdrasil`: lì `install.sh` opera come utente
  di servizio, e rifiuta i symlink al posto delle directory su cui root agisce (vedi
  "Installazione").
- MongoDB locale è installato senza autenticazione e ascolta su `localhost`: chi ha accesso
  locale alla macchina (qualunque utente o processo) può riscrivere `download_url` e
  `public_keys` in `platform_config`, cioè far scaricare ed eseguire al servizio un Asterisk
  a sua scelta al riavvio successivo. Limite dichiarato, a backlog (autenticazione di MongoDB
  o dati della release fuori dal database).
- `curl` ha `--connect-timeout 30` e `--max-time 600`.
- I default di release di `install.sh` (URL, SHA-256, chiavi) sono vuoti nel repository: li
  compila `render-install.sh` quando si assembla una release (vedi "Rilascio"). Con lo script
  del repository ogni parametro va passato.
- La chiave del repository MongoDB è scaricata via HTTPS ma non verificata per fingerprint.

## Limiti noti

- La build di release non è riproducibile bit a bit: rustup-init è scaricato da sh.rustup.rs
  senza versione né hash fissati, i pacchetti apt non sono fissati. La toolchain Rust è fissata.
- Asterisk: `logger.conf` e la directory `keys` non sono generati (un ERROR di Asterisk a ogni
  avvio e un WARNING per le chiavi, entrambi non fatali; il log di Asterisk è solo nel
  journal); 36 moduli non si caricano per configurazione assente (fra gli altri
  `res_parking`, `app_confbridge`, `res_pjsip_notify`; `app_page` è scartato per dipendenza).
- Il test copre zero interni, zero code e zero trunk: un `pjsip.conf` con entità reali non è
  stato provato contro un Asterisk reale, e nessuna chiamata SIP end-to-end.
- Con MongoDB non raggiungibile il servizio riprova all'infinito: il ciclo è di circa 32 s e
  il limite di avvii di default di systemd (5 in 10 s) non scatta. Per gli altri errori di
  avvio quel limite vale e ferma la unit.
- Rotazione dei log assente: `yggdrasil.log` cresce senza limite. Il servizio riapre il file
  su SIGHUP, ma manca la configurazione di logrotate. Backlog.
- MongoDB locale senza autenticazione: chi ha accesso locale può riscrivere `download_url` e
  `public_keys` in `platform_config` (vedi "Sicurezza"). Backlog.
- Nuova release di Asterisk dopo il setup: solo modificando `platform_config` a mano. Backlog.
- Il self-update di ADR-0004 non esiste ancora: i permessi lo consentono (il servizio scrive
  in `/var/lib/yggdrasil`), ma oggi un binario nuovo lo installa solo `install.sh`.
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
- HTTPS nel test: provato con una CA locale aggiunta allo store di sistema e un server
  `python3` su `localhost`; non contro un server pubblico con una catena reale.
- `install.sh` con i default compilati esiste solo in una release: nessuna è stata ancora
  pubblicata (vedi "Rilascio", "Cosa non è stato provato").
- `install.sh`: il caso di un gruppo `yggdrasil` esistente senza utente non è gestito; la
  rimozione dei file parziali e i timeout di `curl` non sono stati provati con guasti indotti.
- Nessuna disinstallazione e nessun self-update; l'aggiornamento (sostituzione del symlink
  `current`) è provato solo rieseguendo lo script con la stessa versione, non da una versione
  a un'altra.
- Solo Debian 12 x86_64: niente ARM64 né altre distribuzioni.
- Backlog già noto del pezzo 1: tarball di Asterisk da circa 83 MB contro il timeout di
  download di 300 s dell'updater; `astcachedir` non impostato.
