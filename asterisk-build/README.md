# asterisk-build

Pipeline di build della distribuzione Asterisk 22 LTS custom (PJSIP + ARI), vedi ADR-0001
(`docs/progress/DECISIONS.md`). Spec: `docs/superpowers/specs/2026-10-04-asterisk-build-design.md`.
Installazione del servizio e build di release di `yggdrasil`: `packaging/README.md`.

## Cosa produce

`build.sh` compila Asterisk in un container Debian 12 e scrive in `asterisk-build/dist/`
`asterisk-<versione>-linux-x86_64.tar.gz`: tarball firmato (firma ed25519 in coda al flusso
gzip, verificabile con `yggdrasil-sign verify`). Il container lo scrive con il nome provvisorio
`…tar.gz.unsigned`: il nome finale compare solo dopo la firma riuscita.

Il tarball è autonomo: non richiede alcun pacchetto del sistema, nemmeno glibc. Layout alla
radice:

- `asterisk`: wrapper `sh` (sorgente: `asterisk-wrapper.sh`). È il file che il supervisor avvia.
  Esegue con `exec` il loader incluso
  (`lib/ld-linux-x86-64.so.2 --inhibit-cache --library-path lib --argv0 <wrapper> asterisk.bin …`)
  dopo aver tolto dall'ambiente le variabili `LD_*`. Stessi argomenti, stesso PID, segnali e
  codice di uscita invariati;
- `asterisk.bin`: il binario vero;
- `lib/`: tutte le librerie (125 file con la versione corrente): le `libasterisk*` costruite da
  Asterisk, ogni libreria di Debian 12 richiesta dal binario, dai moduli o da un'altra libreria
  (chiusura calcolata con `ldd`), glibc 2.36 e il suo loader, più i plugin aperti con `dlopen`
  che `ldd` non vede: i moduli NSS di glibc (`libnss_files`, `libnss_dns`, `libnss_compat`,
  `libnss_hesiod`) e i plugin di NSS di Mozilla usati da libsrtp2 (`libsoftokn3.so`,
  `libfreeblpriv3.so`, `libfreebl3.so`, `libnssdbm3.so`, `libnssckbi.so`, con i file `.chk`);
- `modules/`: moduli `.so`;
- `data/`: documentazione XML e definizioni REST di ARI, usate come `astdatadir`;
- `LIBRARIES.txt`: per ogni file di `lib/` non costruito da Asterisk, pacchetto Debian d'origine
  e versione.

Si estrae in qualunque directory. Con la versione corrente (22.11.0) pesa 129858525 byte
(279 MB estratto); prima di includere le librerie pesava 83006042 byte.

Il sorgente viene scaricato e verificato con SHA-256 dentro il container e non viene copiato
in `dist/`.

## Sistemi supportati

Solo x86_64. Lo smoke test è stato eseguito su Debian 12 slim, Alpine 3.22 (nessuna glibc nel
sistema) e AlmaLinux 8 (glibc 2.28, più vecchia di quella inclusa), con lo stesso elenco di
moduli caricati sui tre sistemi. Serve un kernel Linux che la glibc 2.36 inclusa accetti
(3.2 o successivo) e una shell POSIX in `/bin/sh` per il wrapper.

Conseguenze del wrapper per chi osserva il processo: `/proc/PID/comm` è `ld-linux-x86-64`
(non `asterisk`: `pgrep -x asterisk` non lo trova), `/proc/PID/exe` è
`lib/ld-linux-x86-64.so.2`, `/proc/PID/cmdline` è la riga di comando del loader e contiene
il percorso di `asterisk.bin`.

## Riproducibilità

La versione del sorgente (con il suo SHA-256) e le immagini dei container sono fissate in
`versions.env`. Non sono fissati i pacchetti apt installati da `install_prereq` né gli mtime
dei file nel tar: due build non sono identiche bit a bit.

## Prerequisiti per la build

- Docker, con accesso alla rete (immagine Debian, sorgenti di Asterisk, pacchetti apt).
- La toolchain Rust del workspace (lo script usa `yggdrasil-sign` dal workspace).
- Tempo: nella build di riferimento, prima di includere le librerie, la build completa è
  durata circa 160 secondi.
- Una coppia di chiavi di firma (sotto).

## Generare la coppia di chiavi

```bash
cargo run -p yggdrasil-tools --bin yggdrasil-sign -- gen-key /percorso/chiave.priv /percorso/chiave.pub
```

Scrive la chiave privata nel primo file (permessi 0600) e quella pubblica nel secondo, e
stampa la chiave pubblica in base64, nel formato accettato da `platform_config.public_keys`.
La chiave privata resta FUORI dal repository e non va mai committata né incollata in chat o log.

## Build

```bash
YGGDRASIL_SIGNING_KEY=/percorso/chiave.priv asterisk-build/build.sh
```

Le versioni e i digest sono fissati in `versions.env`. Il container di build è
`debian:12` fissato per digest. Lo script verifica l'SHA-256 del sorgente, compila con
PJSIP e jansson inclusi, abilita i moduli richiesti (`chan_pjsip`, `res_pjsip`,
`res_pjsip_session`, `res_pjsip_registrar`, `res_pjsip_outbound_registration`,
`res_pjsip_authenticator_digest`, `res_pjsip_endpoint_identifier_user`, `res_pjsip_sdp_rtp`,
`res_rtp_asterisk`, `res_ari`, `res_ari_asterisk`, `res_ari_channels`, `res_ari_bridges`,
`res_ari_endpoints`, `res_ari_applications`, `res_ari_events`, `res_http_websocket`,
`res_stasis`, `app_dial`, `app_queue`, `pbx_config`: la build fallisce se uno manca), imposta
l'rpath di ciò che Asterisk costruisce, copia in `lib/` il loader e la chiusura delle librerie
(`ldd` file per file, ripetuto finché non compaiono librerie nuove: un `ldd` fallito o una
dipendenza non risolta fermano la build con il nome del file), aggiunge i plugin aperti con
`dlopen`, scrive `LIBRARIES.txt` con `dpkg -S` e `dpkg-query -W`, poi verifica la chiusura con
`check-closure.sh`: ogni ELF del tarball, elencato con il loader INCLUSO
(`--library-path lib --list`), deve risolvere tutto dentro il tarball. Infine legge la versione
tramite il wrapper, impacchetta e firma. Se la firma fallisce non resta alcun file con il nome
finale del tarball.

## Smoke test

```bash
YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub asterisk-build/smoke-test.sh
ASTERISK_SMOKE_IMAGE=alpine:3.22 YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub asterisk-build/smoke-test.sh
ASTERISK_SMOKE_IMAGE=almalinux:8 YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub asterisk-build/smoke-test.sh
```

Richiede gli strumenti statici di `packaging/build-release.sh` in `packaging/dist/tools/`.
`ASTERISK_SMOKE_IMAGE` sceglie il sistema della prova (default: l'immagine Debian 12 slim di
`versions.env`). Nel container non viene installato alcun pacchetto per Asterisk: solo gli
strumenti della prova (`curl`, `socat`, `setpriv`; `bash` su Alpine), con `apt-get`, `dnf` o
`apk`. Verifica, in sequenza:

1. la firma del tarball con la chiave pubblica (con una chiave sbagliata fallisce prima di
   avviare qualunque container);
2. l'estrazione nella struttura `versions/asterisk/<versione>` usata dal supervisor (un errore
   di `tar` fa fallire il test; devono esserci `asterisk`, `asterisk.bin`, il loader in `lib/`,
   `LIBRARIES.txt`, `modules/` e `data/documentation/core-en_US.xml`);
3. su Alpine, che nel sistema non ci sia alcun loader glibc;
4. la chiusura con `check-closure.sh`, sul sistema di prova;
5. la generazione della configurazione minima con il codice reale del supervisor
   (`yggdrasil-asterisk-config`, eseguito nel container);
6. l'avvio di Asterisk come utente non root, tramite il wrapper, con lo stesso comando del
   supervisor e con `LD_LIBRARY_PATH` puntata alle librerie del sistema;
7. ARI risponde 200 a `GET /ari/asterisk/info` con le credenziali configurate e 401 con
   credenziali sbagliate;
8. il PID scritto prima di `exec` è quello del processo Asterisk, il cui eseguibile è il
   loader incluso e il cui ambiente non ha variabili `LD_*`;
9. l'elenco dei moduli caricati (`module show` tramite il wrapper), salvato in
   `dist/smoke-modules/<SHA-256 del tarball>/<immagine>.txt` e confrontato con `diff` con
   quelli degli altri sistemi già provati con lo stesso tarball: deve essere identico;
10. la risoluzione dei nomi con la glibc inclusa: la funzione `CURL` del dialplan
    (`dialplan eval function CURL(http://…@nome:porta/ari/asterisk/info)`) legge ARI passando
    per `localhost` e per un nome definito solo in `/etc/hosts` del container; un nome
    inesistente non deve dare la risposta;
11. nessuna libreria del sistema: `/proc/PID/maps` non contiene file `.so` fuori dal tarball
    estratto, e contiene il loader, la glibc, `res_curl.so`, `libcurl.so.4` e `libnghttp2.so.14`
    del tarball (la libreria di un modulo e una sua dipendenza: `--library-path` vale anche
    per i `dlopen`). Gli altri file mappati fuori dal tarball vengono stampati;
12. `core restart now`: Asterisk si riavvia ripassando dal wrapper, con lo stesso PID, e ARI
    risponde di nuovo 200;
13. il client ARI reale legge la risposta: `yggdrasil-ari-ping` (bin di `yggdrasil-tools`)
    chiama `AriClient::ping`, lo stesso codice dell'health check del supervisor, e deve
    restituire la versione di `versions.env`. Il bin gira sull'host: ARI ascolta solo sul
    loopback del container, quindi un relay TCP (`socat`) lo espone su una porta pubblicata su
    `127.0.0.1` dell'host, scelta libera da Docker;
14. `SIGTERM` al PID avviato: Asterisk termina con codice 0 e non resta alcun processo del
    tarball.

Il container ha un nome univoco e viene rimosso, insieme alla directory di lavoro
`dist/smoke.*`, anche su errore o interruzione (INT, TERM). `docker run` ha un timeout di 600
secondi. La directory di lavoro è montata nel container in `/smoke`: il socket di controllo di
Asterisk (`astrundir/asterisk.ctl`, usato da `asterisk -rx`) non funziona oltre i 107 caratteri
di percorso.

`yggdrasil-ari-ping` si usa anche a mano:

```bash
cargo run -p yggdrasil-tools --bin yggdrasil-ari-ping -- \
    --url http://127.0.0.1:8088/ari --username utente --password password
```

Esce con 0 e stampa la versione di Asterisk se il ping riesce, con 1 su errore, con 2 su uso
errato. La password non viene mai stampata.

## Aggiornare la versione

In `versions.env` vanno aggiornati insieme i cinque valori:

- `ASTERISK_VERSION`: la versione 22.x.y non rc elencata in
  `https://downloads.asterisk.org/pub/telephony/asterisk/`
  (`curl -s https://downloads.asterisk.org/pub/telephony/asterisk/ | grep -o 'asterisk-22\.[0-9]*\.[0-9]*\.tar\.gz'`).
- `ASTERISK_SOURCE_URL`: normalmente invariato (usa `ASTERISK_VERSION`).
- `ASTERISK_SOURCE_SHA256`: il valore in
  `https://downloads.asterisk.org/pub/telephony/asterisk/asterisk-<versione>.sha256`.
- `DEBIAN_IMAGE`: `docker pull debian:12 && docker inspect --format '{{index .RepoDigests 0}}' debian:12`.
- `DEBIAN_SLIM_IMAGE`: `docker pull debian:12-slim && docker inspect --format '{{index .RepoDigests 0}}' debian:12-slim`.

Poi rieseguire build e smoke test.

## Usare l'artefatto

1. Pubblicare il tarball firmato a un URL raggiungibile dal server Yggdrasil.
2. Nel documento `platform_config` con `_id: "asterisk"` impostare:
   - `download_url`: l'URL del tarball;
   - `version`: uguale ad `ASTERISK_VERSION` (oggi `22.11.0`);
   - `public_keys`: la lista con la riga base64 stampata da `gen-key` per la chiave pubblica.

## Limiti noti

- Whitelist dei moduli non ristretta: `install_prereq` abilita molti moduli opzionali, per
  questo le librerie incluse vengono da 93 pacchetti Debian e il tarball pesa 130 MB. Si riduce
  con la whitelist (punto aperto di ADR-0001).
- Solo x86_64; ARM64 non coperto.
- Il loader incluso cerca comunque, dopo `lib/`, nelle directory predefinite della glibc di
  Debian (`/lib/x86_64-linux-gnu`, `/usr/lib/x86_64-linux-gnu`, `/lib`, `/usr/lib`): non c'è
  un'opzione per escluderle. Una libreria chiesta con `dlopen` e assente da `lib/` può quindi
  essere presa dal sistema, se lì esiste con lo stesso nome: per esempio un modulo NSS nominato
  in `/etc/nsswitch.conf` (`libnss_systemd`, `libnss_sss`, `libnss_myhostname`) su un sistema
  Debian o Ubuntu. Sui tre sistemi dello smoke test non succede. `/etc/ld.so.cache` non viene
  consultata (`--inhibit-cache`).
- Plugin aperti con `dlopen` da percorsi assoluti di Debian e NON inclusi, perché nessuna prova
  li ha richiesti: moduli `gconv` di glibc (conversioni `iconv` diverse da UTF-8, UCS e ASCII,
  per esempio ISO-8859-1), plugin SASL e Kerberos, driver ODBC, plugin ALSA, moduli PKCS#11
  di p11-kit, provider `legacy` ed engine di OpenSSL, moduli Perl di Net-SNMP. Le funzioni di
  Asterisk che ne dipendono non sono provate fuori da Debian.
- Dati letti da percorsi del sistema: la glibc inclusa carica i file di localizzazione
  `C.UTF-8` da `/usr/lib/locale` se esistono (osservato su Debian 12 e AlmaLinux 8, dove sono
  quelli della glibc del sistema; su Alpine non esistono e usa quelli interni); la OpenSSL
  inclusa cerca configurazione e certificati in `/usr/lib/ssl` (`openssl.cnf`, `certs/`), e
  libcurl il file `/etc/ssl/certs/ca-certificates.crt`: dove mancano (AlmaLinux, Alpine) la
  verifica dei certificati TLS con le autorità predefinite non ha un archivio da cui leggere.
  TLS non è provato dallo smoke test.
- Nello smoke test 38 moduli non si caricano per configurazione assente (non fatale, ARI
  risponde), tra cui `pbx_config` e `app_queue`, che pure sono compilati e nel tarball.
  La configurazione minima non include `pjsip.conf` né `logger.conf`. In produzione
  `pjsip.conf`, `extensions.conf` e `queues.conf` sono generati da telephony nella stessa
  directory; con entità reali non è ancora stata provata.
- `res_crypto` segnala l'assenza della directory delle chiavi di Asterisk (warning).
- La chiamata SIP end-to-end con un Asterisk reale non è ancora verificata: lo smoke test
  arriva fino ad ARI.
