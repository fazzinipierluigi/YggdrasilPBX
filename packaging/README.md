# packaging

Build di release e installazione di Yggdrasil PBX come servizio systemd. La build di Asterisk
(il tarball che `yggdrasil` scarica al primo avvio) sta in `asterisk-build/`, vedi
`asterisk-build/README.md`. Spec: `docs/superpowers/specs/2026-10-05-install-systemd-design.md`.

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
  dell'ultimo commit) e gzip senza nome e data. Pesa circa 9,4 MB, il binario circa 28,7 MB;
- `yggdrasil-sign-linux-x86_64` e `yggdrasil-sign-linux-x86_64.sha256`: lo strumento che
  `install.sh` usa per verificare la firma, con il suo SHA-256;
- `cache/` (circa 1,7 GB): rustup, cargo e target della build, per le build successive.

Durata misurata: 107 s la prima volta (rustup e compilazione dell'intero workspace in release),
31 s con la cache calda. La versione `VERSIONE` è quella di `crates/yggdrasil-server/Cargo.toml`
(sezione `[package]`). Il tarball si può verificare a mano con
`yggdrasil-sign verify chiave.pub tarball`.

## Installazione

Sistema supportato: solo Debian 12, solo x86_64. Su altri sistemi lo script esce con errore.

Come si ottiene `install.sh`: oggi dal repository (`packaging/install.sh`). L'URL pubblico di
download e i default di release (URL, SHA-256, chiavi) arrivano con il pezzo 3 (workflow di
release). In ogni caso: scaricare lo script, leggerlo, poi eseguirlo. Non usare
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
parametro con default vuoto nello script è obbligatorio: oggi lo sono tutti tranne l'URI di
MongoDB (vedi "Limiti noti"). L'URI di MongoDB si passa con la variabile d'ambiente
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

Sequenza, 192 verifiche in tutto:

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
    del descrittore 7, a un terminale, a una pipe o a un socket;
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
- I default di release di `install.sh` (URL, SHA-256, chiavi) sono ancora vuoti: li compila il
  pezzo 3 (workflow di release). Finché sono vuoti, ogni parametro va passato.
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
- `install.sh` si ottiene oggi dal repository: URL pubblico e default di release arrivano con
  il pezzo 3.
- `install.sh`: il caso di un gruppo `yggdrasil` esistente senza utente non è gestito; la
  rimozione dei file parziali e i timeout di `curl` non sono stati provati con guasti indotti.
- Nessuna disinstallazione e nessun self-update; l'aggiornamento (sostituzione del symlink
  `current`) è provato solo rieseguendo lo script con la stessa versione, non da una versione
  a un'altra.
- Solo Debian 12 x86_64: niente ARM64 né altre distribuzioni.
- Backlog già noto del pezzo 1: tarball di Asterisk da circa 83 MB contro il timeout di
  download di 300 s dell'updater; `astcachedir` non impostato.
