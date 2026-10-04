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

```bash
sudo ./install.sh \
    --tarball https://esempio.org/release/yggdrasil-0.1.0-linux-x86_64.tar.gz \
    --verify-tool https://esempio.org/release/yggdrasil-sign-linux-x86_64 \
    --verify-tool-sha256 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef \
    --public-key CHIAVE_PUBBLICA_DI_FIRMA_DELLA_RELEASE_IN_BASE64 \
    --asterisk-url https://esempio.org/release/asterisk-22.11.0-linux-x86_64.tar.gz \
    --asterisk-version 22.11.0 \
    --asterisk-public-key CHIAVE_PUBBLICA_DI_FIRMA_DI_ASTERISK_IN_BASE64 \
    --mongodb-uri mongodb://db.esempio.org:27017/
```

Parametri (`--help` li elenca): `--tarball`, `--verify-tool` (percorso locale o URL),
`--verify-tool-sha256` (64 cifre esadecimali), `--public-key`, `--asterisk-url`,
`--asterisk-version`, `--asterisk-public-key` (base64), `--mongodb-uri` (facoltativo). Un
parametro con default vuoto nello script è obbligatorio: oggi lo sono tutti tranne
`--mongodb-uri` (vedi "Limiti noti"). Senza `--mongodb-uri` lo script installa MongoDB
Community 8.0 in locale dal repository ufficiale e usa `mongodb://localhost:27017/`. Un
argomento è visibile in `ps`: l'URI di MongoDB con credenziali va passato sapendolo. Uscita: 0
successo, 1 errore, 2 uso errato.

Passi, nell'ordine:

1. controllo di piattaforma (root, Debian 12, x86_64);
2. download dello strumento di verifica e controllo del suo SHA-256;
3. download del tarball e verifica della firma con la chiave pubblica indicata: se fallisce,
   nulla è stato ancora installato;
4. estrazione in una directory temporanea (`--no-same-owner`: il proprietario scritto nel
   tarball non conta) e controllo che i quattro file siano regolari;
5. installazione dei pacchetti di `runtime-deps.txt` con apt;
6. MongoDB: se non è stato dato `--mongodb-uri` e `mongod` manca, installa `mongodb-org` 8.0 e
   avvia `mongod`; altrimenti nessuna installazione locale;
7. utente di sistema `yggdrasil` (shell `nologin`);
8. directory, binario in `versions/VERSIONE/` e symlink `current`;
9. `yggdrasil.env` (chiave di sessione casuale e URI di MongoDB) e `config.toml`, solo se non
   esistono già;
10. unit in `/etc/systemd/system`, `daemon-reload` e `enable` (non avvia il servizio).

File e directory creati:

| Percorso | Proprietario | Modo |
|---|---|---|
| `/var/lib/yggdrasil` | yggdrasil:yggdrasil | 0750 |
| `/var/lib/yggdrasil/versions`, `versions/VERSIONE` | root:root | 0755 |
| `/var/lib/yggdrasil/versions/VERSIONE/yggdrasil` | root:root | 0755 |
| `/var/lib/yggdrasil/current` | symlink a `versions/VERSIONE` | |
| `/var/lib/yggdrasil/asterisk` | yggdrasil:yggdrasil | 0750 |
| `/etc/yggdrasil` | root:yggdrasil | 0750 |
| `/etc/yggdrasil/asterisk` | yggdrasil:yggdrasil | 0700 |
| `/var/log/yggdrasil` | yggdrasil:yggdrasil | 0750 |
| `/etc/yggdrasil/yggdrasil.env` | root:yggdrasil | 0640 |
| `/etc/yggdrasil/config.toml` | root:yggdrasil | 0640 |
| `/etc/systemd/system/yggdrasil.service` | root:root | 0644 |
| keyring e `.list` del repository MongoDB (solo se installato) | root:root | 0644 |

Idempotenza: rieseguire lo script è sicuro. `yggdrasil.env` e `config.toml` esistenti non
vengono toccati (la chiave di sessione resta la stessa); il symlink `current` viene sostituito
in modo atomico con `mv -T`; utente e directory esistenti sono riusati. Il test di installazione
lo verifica con una seconda esecuzione (hash dei due file invariati, servizio di nuovo sano).
Il passaggio da una versione a un'altra non è stato provato (vedi "Limiti noti").

## Primo avvio

```bash
sudo systemctl start yggdrasil
# aprire http://127.0.0.1:8080/setup e completare il wizard (tre passi)
sudo systemctl restart yggdrasil
```

Dopo il terzo passo del wizard il servizio esce con codice 0 (`Restart=on-failure` non lo
riavvia), perciò il riavvio è manuale. Al secondo avvio `yggdrasil` scarica Asterisk
dall'URL configurato, ne verifica la firma, lo avvia e controlla ARI.

Log: il log di `yggdrasil` è in `/var/log/yggdrasil/yggdrasil.log` (percorso della sezione
`[logging]`); gli errori di avvio (per esempio MongoDB non raggiungibile) finiscono lì e non in
`journalctl -u yggdrasil`, dove si vede solo l'uscita con codice 1. I messaggi di Asterisk vanno
nel journal della unit (nessun `logger.conf` è generato).

TLS: `install.sh` configura `direct_http` su `127.0.0.1:8080`. Certificati, `bind_addr` e
porta si cambiano a mano nella sezione `[server]` di `/etc/yggdrasil/config.toml` (non
scrivibile dal servizio), poi `systemctl restart yggdrasil`. Non esiste un reverse proxy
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
`RestartSec=2`; `TimeoutStopSec=30`.

Le uniche deroghe sono le tre directory scrivibili di `ReadWritePaths`, ciascuna con il suo
motivo:

- `/var/lib/yggdrasil`: tarball di Asterisk scaricato, versioni installate e `current`;
- `/etc/yggdrasil/asterisk`: configurazione di Asterisk generata dal servizio;
- `/var/log/yggdrasil`: file di log.

Le tre directory devono esistere prima dell'avvio (con `ProtectSystem=strict` un percorso
mancante in `ReadWritePaths` fa fallire il namespace): le crea `install.sh`. `config.toml` e
`yggdrasil.env` restano in sola lettura per il servizio, voluto. Nel test sotto systemd reale
nessuna opzione ha impedito qualcosa: non è stato necessario allentare alcun'opzione.

## Test di installazione

```bash
YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub packaging/install-test.sh
```

Prerequisiti: `build-release.sh` e `asterisk-build/build.sh` già eseguiti, Docker, rete (apt,
repository di MongoDB) e una CPU con AVX (richiesta da MongoDB). Il container usa `--privileged`
(con cgroup v2, `--cgroupns=host`, `/sys/fs/cgroup` in lettura e scrittura) perché systemd gira
come PID 1; lo è solo quel container, con nome univoco, rimosso a fine script, su errore e su
INT/TERM. Non viene toccato l'host. Durata nell'esecuzione di riferimento: 81 s (immagine in
cache).

Sequenza, 57 verifiche in tutto: server HTTP locale per gli artefatti; installazione con
tarball manomesso rifiutata (nessun utente, nessuna directory, nessun `current`); installazione
reale con MongoDB locale (log senza chiave di sessione né URI); proprietari e modi della
tabella; avvio e `/healthz`; wizard in tre POST, servizio terminato con codice 0 e senza il
messaggio di aggiornamento manuale; secondo avvio che scarica e avvia Asterisk 22.11.0 come
utente `yggdrasil`; credenziali ARI da `platform_config` e `GET /asterisk/info` a 200; PID
invariato dopo 35 s e `NRestarts=0`; `pbx_config`, `app_queue` e `res_pjsip` in esecuzione con
i file generati da telephony e UDP 5060 in ascolto; seconda `install.sh` che lascia i file
invariati; stop senza processi `asterisk`; `yggdrasil.env` a 0640.

Prove a mano nello stesso container, fuori dal test automatico: con MongoDB fermo il servizio
esce con 1 dopo 30 s e systemd lo riavvia ogni 32 s, tornando sano appena `mongod` riparte;
dopo `kill -9` di Asterisk il supervisor lo riavvia senza che la unit si riavvii; dopo un
riavvio del container `mongod` e `yggdrasil` ripartono da soli.

## Sicurezza

- `yggdrasil.env` contiene la chiave di sessione e l'URI di MongoDB: `root:yggdrasil`, 0640,
  scritto con rename atomico da un temporaneo con umask 027; il valore è tra virgolette doppie
  con escape di `\` e `"`. Caratteri di controllo e, nei valori del TOML, virgolette e backslash
  sono rifiutati per impedire l'iniezione di altre chiavi.
- La verifica della firma avviene prima di qualunque modifica al sistema: se fallisce, lo script
  esce con 1 e non resta nulla. La chiave pubblica e lo SHA-256 dello strumento di verifica
  sono parametri; lo strumento ha un SHA-256 controllato prima di essere eseguito.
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
- Con MongoDB non raggiungibile il servizio riprova all'infinito (`RestartSec=2`, nessun
  `StartLimit`).
- `install.sh`: il caso di un gruppo `yggdrasil` esistente senza utente non è gestito; la
  rimozione dei file parziali e i timeout di `curl` non sono stati provati con guasti indotti.
- Nessuna disinstallazione e nessun self-update; l'aggiornamento (sostituzione del symlink
  `current`) non è stato provato da una versione a un'altra.
- Solo Debian 12 x86_64: niente ARM64 né altre distribuzioni.
- Backlog già noto del pezzo 1: tarball di Asterisk da circa 83 MB contro il timeout di
  download di 300 s dell'updater; `astcachedir` non impostato.
