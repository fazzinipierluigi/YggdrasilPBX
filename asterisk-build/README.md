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
  dopo aver tolto dall'ambiente ogni variabile `LD_*` e impostato `GCONV_PATH` a `lib/gconv`
  (l'unica variabile che aggiunge). Richiede `/bin/sh` e `dirname`; `env` e `sed` servono solo
  a togliere le variabili `LD_*` fuori dall'elenco noto e possono mancare. Stessi argomenti, stesso PID, segnali e
  codice di uscita invariati;
- `asterisk.bin`: il binario vero;
- `lib/`: tutte le librerie (387 file con la versione corrente, 132 in `lib/` e 255 in
  `lib/gconv/`): le `libasterisk*` costruite da Asterisk, ogni libreria di Debian 12 richiesta
  dal binario, dai moduli o da un'altra libreria (chiusura calcolata con `ldd`), il loader e le
  librerie del pacchetto `libc6` (glibc 2.36: `libc.so.6`, i moduli NSS `libnss_files`,
  `libnss_dns`, `libnss_compat`, `libnss_hesiod` e gli stub `libdl`, `librt`, `libutil`,
  `libanl`, `libpthread` e simili; escluse quelle di solo debug e profilazione), più i plugin di
  NSS di Mozilla che libsrtp2 apre con `dlopen` (`libsoftokn3.so`, `libfreeblpriv3.so`,
  `libfreebl3.so`, `libnssdbm3.so`, `libnssckbi.so`, con i file `.chk`);
- `lib/gconv/`: i moduli di conversione di glibc (`gconv-modules`, `gconv-modules.d/`, 253
  moduli e librerie ausiliarie come `libJIS.so`), che glibc cercherebbe in un percorso assoluto
  del sistema: il wrapper li indica con `GCONV_PATH`;
- `modules/`: moduli `.so`;
- `data/`: documentazione XML e definizioni REST di ARI, suoni di sistema in `data/sounds/it` e
  `data/sounds/en` e musica d'attesa in `data/moh` (vedi «Suoni di sistema e musica d'attesa»),
  usate come `astdatadir`;
- `LIBRARIES.txt`: per ogni file di `lib/` non costruito da Asterisk (anche quelli di
  `lib/gconv/`, come `gconv/FILE`), pacchetto Debian d'origine e versione, ricavati nella
  build con `dpkg -S` e `dpkg-query -W` (385 righe, 93 pacchetti, con la versione corrente).
  `runtime-deps.txt`, l'elenco dei pacchetti Debian da installare che esisteva fino al pezzo 3,
  non viene più prodotto né pubblicato.

La validità dei quattro `.chk` è stabilita per identità di byte con la coppia libreria-firma
del pacchetto Debian (controllo della build); la review del pezzo 4 ha verificato a parte, in
modo crittografico, le firme DSA dei quattro `.chk`. Le librerie incluse, tranne quelle
quattro, NON corrispondono per hash a quelle dei pacchetti Debian: la build le
modifica con `patchelf` 0.14.3, che imposta il flag ELF `DF_1_NODEFLIB` su ogni ELF tranne il
loader e ne riscrive il layout. Con quel flag il loader incluso non cerca nelle proprie
directory predefinite (`/lib/x86_64-linux-gnu`, `/usr/lib/x86_64-linux-gnu`, `/lib`,
`/usr/lib`), quindi un `dlopen` per nome non prende mai una libreria del sistema. Fanno
eccezione le quattro librerie di NSS firmate (`libsoftokn3.so`, `libfreeblpriv3.so`,
`libfreebl3.so`, `libnssdbm3.so`), che restano byte per byte quelle del pacchetto `libnss3`
insieme ai loro `.chk`: la build fallisce se non lo sono. Restano senza il flag; ciò che aprono
con `dlopen` sta in `lib/`.

Si estrae in qualunque directory il cui percorso non contenga `:` (il wrapper mette il
percorso in `GCONV_PATH`, un elenco separato da `:`: un `:` lo spezzerebbe). Il supervisor di
`yggdrasil` lo estrae in `DATA_DIR/versions/asterisk/VERSIONE`, dove `DATA_DIR` è il
`data_dir` di `platform_config`: il wizard scrive `/var/lib/yggdrasil/asterisk`
(`crates/yggdrasil-server/src/setup.rs`), quindi di norma
`/var/lib/yggdrasil/asterisk/versions/asterisk/VERSIONE`
(`crates/yggdrasil-asterisk-supervisor/src/install.rs`). Un `data_dir` cambiato a mano non deve
contenere `:`. Con la versione corrente (22.11.0) pesa 200430193 byte
(368 MB estratto, 3121 file); prima dei suoni di sistema pesava 133319292 byte (con i soli
suoni inglesi GSM e la musica WAV che `make install` scaricava da sé), prima di includere le
librerie 83006042 byte.

Il sorgente viene scaricato e verificato con SHA-256 dentro il container e non viene copiato
in `dist/`.

## Suoni di sistema e musica d'attesa

Il tarball include i pacchetti ufficiali di Asterisk, scaricati da
`https://downloads.asterisk.org/pub/telephony/sounds/releases/` nel container di build e
verificati con lo SHA-256 fissato in `versions.env` (lo SHA-1 dei file scaricati coincide con
il `.sha1` pubblicato accanto):

| Pacchetto | Cartella | SHA-256 |
| --- | --- | --- |
| `asterisk-core-sounds-it-wav-1.6.1` | `data/sounds/it` | `5dd007716a64f9599e47a9ce51ec6decb93221846d2d5b694120ae85f891ed13` |
| `asterisk-core-sounds-it-g722-1.6.1` | `data/sounds/it` | `44a7fd7b067ff7f71df7fec31f9a8c960e13d35ca30c31878913c4020bfc00b6` |
| `asterisk-core-sounds-en-wav-1.6.1` | `data/sounds/en` | `07ad543764567ea235d3a96dcd15ecce4521855efc295de6f5443299c331ec0b` |
| `asterisk-core-sounds-en-g722-1.6.1` | `data/sounds/en` | `59891033e764d9dffc5ccdd78e845a1c8ea6bed0b434128bb0199c63ef591770` |
| `asterisk-moh-opsound-wav-2.03` | `data/moh` | `449fb810d16502c3052fedf02f7e77b36206ac5a145f3dacf4177843a2fcb538` |
| `asterisk-moh-opsound-g722-2.03` | `data/moh` | `05d206cebfb3433e1bd7fddcf8886cc043e1b21b42ba80a762302e5cf90377ad` |

Sono le versioni che Asterisk 22.11.0 scaricherebbe da sé (`CORE_SOUNDS_VERSION` e
`MOH_VERSION` in `sounds/Makefile` del sorgente). `make install` non ne scarica più: la build
spegne in menuselect i pacchetti predefiniti (`CORE-SOUNDS-EN-GSM`, `MOH-OPSOUND-WAV`), che
Asterisk scaricherebbe senza verificarli, e si ferma se ne trova comunque. Con la lingua del
canale (`CHANNEL(language)`, `it` o `en`) `Playback()` prende il file da `sounds/<lingua>`.

Licenze, lette nei file dei pacchetti scaricati, che restano nel tarball accanto ai suoni
(`LICENSE-*` e `CREDITS-*`):

- core sounds italiani: voce di Carlo Flora, Copyright (C) 2012 Carlo Flora, testo tradotto da
  Silvia Petrin; licenza Creative Commons Attribution-ShareAlike 3.0 Unported (CC BY-SA 3.0)
  (`data/sounds/it/LICENSE-asterisk-core-it-1.6.1`, `CREDITS-asterisk-core-it-1.6.1`);
- core sounds inglesi: voce di Allison Smith, Copyright (C) 2003-2008 Allison Smith; licenza
  CC BY-SA 3.0 (`data/sounds/en/LICENSE-asterisk-core-en-1.6.1`);
- musica d'attesa opsound: brani di Paul Shuler (Macroform), Manolo Camp e Reno Project
  (`data/moh/CREDITS-asterisk-moh-opsound-wav`), distribuiti con licenza CC BY-SA 3.0 per
  permesso esplicito degli autori (`data/moh/LICENSE-asterisk-moh-opsound-wav`, stesso testo
  nel pacchetto `g722`).

CC BY-SA 3.0 permette la ridistribuzione, anche commerciale, a patto di citare gli autori e di
ridistribuire con la stessa licenza i suoni modificati: i file `LICENSE-*` e `CREDITS-*` vanno
lasciati nel tarball, e i suoni non si modificano.

## Aggiornamenti di sicurezza delle librerie

Le librerie incluse (glibc, OpenSSL, libcurl, libxml2 e le altre di `LIBRARIES.txt`) sono
quelle di Debian 12 al momento della build, e il processo di Asterisk non usa mai quelle del
sistema. Conseguenza: gli aggiornamenti di sicurezza del sistema su cui gira Yggdrasil NON
correggono Asterisk. Una correzione di sicurezza di una libreria inclusa arriva solo con una
nuova build del tarball (che prende i pacchetti di Debian 12 correnti) e una nuova release,
installata aggiornando `platform_config`. Chi pubblica le release deve seguire gli avvisi di
sicurezza di Debian per i 93 pacchetti di `LIBRARIES.txt`; nessun automatismo lo fa.

Licenze e ridistribuzione: le librerie incluse portano le proprie licenze, e
`LIBRARIES.txt` dice da quale pacchetto Debian viene ciascuna. Gli obblighi di
ridistribuzione (testi delle licenze, offerta dei sorgenti per le librerie con licenza che lo
richiede) per i 93 pacchetti non sono stati valutati: è una decisione aperta, da prendere
prima di pubblicare una release.

## Sistemi supportati

Solo x86_64. Lo smoke test è stato eseguito, con lo stesso elenco di moduli caricati, su cinque
sistemi (immagini fissate per digest in `versions.env`): Debian 12 slim, Alpine 3.22 (nessuna
glibc nel sistema), AlmaLinux 8 (glibc 2.28, più vecchia di quella inclusa), Debian 13 e
Ubuntu 24.04 (glibc più nuova). Serve un kernel Linux che la glibc 2.36 inclusa accetti
(3.2 o successivo) e una shell POSIX in `/bin/sh` per il wrapper.

In più, il test di installazione (`packaging/README.md`, "Matrice di prova") avvia questo
tarball, scaricato e installato da `yggdrasil`, sui quattordici sistemi della matrice (Debian
13 e 12, Ubuntu 26.04, 24.04 e 22.04, Fedora 44 e 43, AlmaLinux 10, 9 e 8, Alpine 3.24, 3.23 e
3.22, Arch): ARI risponde, `res_pjsip`, `pbx_config` e `app_queue` sono in esecuzione e
`/proc/PID/maps` non contiene alcuna `.so` fuori dal tarball. Le prove della tabella
seguente (TLS, gconv, localizzazione) girano solo nello smoke test, sui cinque sistemi.

Ciò che dipende dal sistema, per sistema (esiti dello smoke test):

| | Debian 12 | Alpine 3.22 | AlmaLinux 8 | Debian 13 | Ubuntu 24.04 |
|---|---|---|---|---|---|
| localizzazione `C.UTF-8` | file del sistema | assente: resta `C` (ASCII) | file del sistema | file del sistema | file del sistema |
| `ICONV()` nel processo (ISO-8859-1, EUC-JP) | riesce | riesce | riesce | riesce | riesce |
| `iconv` del sistema in un processo figlio, con `GCONV_PATH` ereditata | riesce | riesce (musl la ignora) | **fallisce** (`failed to start conversion processing`) | riesce | riesce |
| lo stesso, senza `GCONV_PATH` | riesce | riesce | ISO-8859-1 riesce, EUC-JP no (manca nel sistema) | riesce | riesce |
| HTTPS da `CURL()` con `CURLOPT(ssl_cainfo)` | riesce | riesce | riesce | riesce | riesce |
| HTTPS da `CURL()` senza CA esplicita | riesce se la CA è in `/etc/ssl/certs/ca-certificates.crt` | idem | fallisce sempre: il file non esiste | come Debian 12 | come Debian 12 |

Sugli altri sistemi della matrice la prova HTTPS non è stata eseguita. Dalle immagini usate
nel test di installazione: `/etc/ssl/certs/ca-certificates.crt` manca anche su AlmaLinux 9 e
10 (come su AlmaLinux 8: famiglia RHEL, dove l'archivio è
`/etc/pki/tls/certs/ca-bundle.crt`), e c'è, come symlink all'archivio del sistema, su Fedora
43 e 44 e su Arch.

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
  durata circa 160 secondi; con le librerie incluse non è stata rimisurata.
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
`res_stasis`, `app_dial`, `app_queue`, `pbx_config`, e per le chiamate della Fase 1
`res_pjsip_endpoint_identifier_ip`, `res_pjsip_outbound_authenticator_digest`, `codec_alaw`,
`codec_ulaw`, `func_logic`, `func_callerid`, `func_strings` (`FILTER`), `app_verbose` (`Log`),
e per le applicazioni di chiamata della Fase 2 `app_playback`, `app_record`, `app_read`,
`app_stack`, `app_exec`, `res_musiconhold`, `format_wav`, `format_sln`, `format_pcm` (file `.g722`),
`codec_g722`, `func_db`, `res_stasis_playback`, `res_stasis_recording`, `res_ari_playbacks`,
`res_ari_recordings`, e per il telefono nel browser della Fase 4 `res_pjsip_transport_websocket`: la
build fallisce se uno manca), scarica e verifica i suoni di sistema,
imposta
l'rpath di ciò che Asterisk costruisce, copia in `lib/` il loader e la chiusura delle librerie
(`ldd` file per file, ripetuto finché non compaiono librerie nuove: un `ldd` fallito o una
dipendenza non risolta fermano la build con il nome del file), aggiunge i plugin aperti con
`dlopen` e i moduli gconv, imposta `DF_1_NODEFLIB` su ogni ELF tranne il loader e le quattro
librerie firmate di NSS, verifica che queste e i loro `.chk` siano identici ai file del
pacchetto Debian (SHA-256 e `md5sums` di `dpkg`), scrive `LIBRARIES.txt` con
`dpkg -S` e `dpkg-query -W`, poi verifica la chiusura con
`check-closure.sh`: ogni ELF del tarball, elencato con il loader INCLUSO
(`--library-path lib --list`), deve risolvere tutto dentro il tarball. Infine legge la versione
tramite il wrapper, impacchetta e firma. Se la firma fallisce non resta alcun file con il nome
finale del tarball.

## Smoke test

```bash
YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub asterisk-build/smoke-test.sh
ASTERISK_SMOKE_SYSTEM=alpine YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub asterisk-build/smoke-test.sh
```

Richiede gli strumenti statici di `packaging/build-release.sh` in `packaging/dist/tools/`.
`ASTERISK_SMOKE_SYSTEM` sceglie il sistema della prova tra le immagini fissate per digest in
`versions.env`: `debian12` (default), `alpine`, `almalinux8`, `debian13`, `ubuntu2404`.
`ASTERISK_SMOKE_IMAGE`, se impostata, indica direttamente un'immagine. Nel container non viene
installato alcun pacchetto per Asterisk: solo gli strumenti della prova (`curl`, `socat`,
`setpriv`, `openssl`; `bash` su Alpine), con `apt-get`, `dnf` o `apk`. Sulla famiglia Debian
vengono installati anche `libnss-systemd` e `libnss-myhostname`, nominati in
`/etc/nsswitch.conf` per `hosts`, `passwd` e `group`: stanno nelle directory predefinite del
loader e non devono entrare nel processo. Verifica, in sequenza:

1. la firma del tarball con la chiave pubblica (con una chiave sbagliata fallisce prima di
   avviare qualunque container);
2. l'estrazione nella struttura `versions/asterisk/<versione>` usata dal supervisor (un errore
   di `tar` fa fallire il test; devono esserci `asterisk`, `asterisk.bin`, il loader in `lib/`,
   `LIBRARIES.txt`, `modules/`, `data/documentation/core-en_US.xml` e i suoni di sistema
   `hello-world` in `it` ed `en`, `wav` e `g722`);
3. su Alpine, che nel sistema non ci sia alcun loader glibc;
4. la chiusura con `check-closure.sh`, sul sistema di prova;
5. la generazione della configurazione minima con il codice reale del supervisor
   (`yggdrasil-asterisk-config`, eseguito nel container);
6. l'avvio di Asterisk come utente non root, tramite il wrapper, con lo stesso comando del
   supervisor e con `LD_LIBRARY_PATH` puntata alle librerie del sistema, `LD_PRELOAD` verso un
   file inesistente e una variabile `LD_*` di nome qualunque;
7. ARI risponde 200 a `GET /ari/asterisk/info` con le credenziali configurate e 401 con
   credenziali sbagliate;
8. il PID scritto prima di `exec` è quello del processo Asterisk, il cui eseguibile è il
   loader incluso e il cui ambiente non ha alcuna variabile `LD_*`;
9. l'elenco dei moduli caricati (`module show` tramite il wrapper), salvato in
   `dist/smoke-modules/<SHA-256 del tarball>/<immagine>.txt` e confrontato con `diff` con
   quelli degli altri sistemi già provati con lo stesso tarball: deve essere identico (la
   directory serve a questo confronto tra esecuzioni distinte; quelle di altri tarball vengono
   rimosse);
10. nessuna libreria del sistema: `/proc/PID/maps` non contiene file `.so` fuori dal tarball
    estratto, e contiene il loader, la glibc, `res_curl.so`, `libcurl.so.4` e `libnghttp2.so.14`
    del tarball (la libreria di un modulo e una sua dipendenza: `--library-path` vale anche
    per i `dlopen`). È vietato anche ogni file gconv del sistema (moduli e
    `gconv-modules.cache`). Lo stesso controllo gira dopo l'avvio, dopo le prove dei nomi e di
    TLS, e dopo le conversioni. Gli altri file mappati fuori dal tarball (i file di
    localizzazione del sistema) vengono stampati;
11. la risoluzione dei nomi con la glibc inclusa, con la funzione `CURL` del dialplan
    (`dialplan eval function CURL(http://…@nome:porta/ari/asterisk/info)`): un nome definito
    solo in `/etc/hosts` del container (modulo NSS `files`); un alias risolto solo dal DNS
    interno di Docker, su una rete creata per la prova e rimossa alla fine (modulo NSS `dns`);
    un nome inesistente, che attraversa tutta la catena di `nsswitch.conf` e non deve dare la
    risposta;
12. TLS in loopback: due terminatori TLS (`socat`) davanti ad ARI, con due certificati
    autofirmati generati nel container. Da Asterisk, con `CURL(https://…)`: il certificato mai
    messo in un archivio deve essere rifiutato; con `CURLOPT(ssl_cainfo)` la richiesta deve
    riuscire, e con quella sola CA l'altro certificato deve essere rifiutato; la richiesta
    senza CA esplicita verso il certificato aggiunto all'archivio del sistema viene solo
    registrata (riuscita o fallita);
13. gconv: `ICONV()` da ISO-8859-1 (`caffè`) e da EUC-JP (`日本`, che usa la libreria ausiliaria
    `libJIS.so`) verso UTF-8, con byte non ASCII in ingresso: il risultato si confronta byte per
    byte e i moduli usati devono risultare mappati da `lib/gconv` del tarball. Poi, come dato
    da registrare, un processo figlio lanciato da Asterisk con `System()` (un dialplan minimo
    caricato solo a quel punto) esegue l'`iconv` del sistema con `GCONV_PATH` ereditata e
    senza: fa fallire la prova solo la caduta di Asterisk;
14. suoni di sistema e musica d'attesa: nello stesso dialplan minimo, `Playback()` con la
    lingua del canale `it` riesce per `hello-world` e per `vm-nuovi` (che c'è solo in
    italiano); con `en` riesce `hello-world` e `vm-nuovi` no. `moh show files` elenca la
    classe `default` di `musiconhold.conf` (scritto dal supervisor) con i cinque brani di
    `data/moh`;
15. `core restart now`: Asterisk si riavvia ripassando dal wrapper, con lo stesso PID, e ARI
    risponde di nuovo 200;
16. il client ARI reale legge la risposta: `yggdrasil-ari-ping` (bin di `yggdrasil-tools`)
    chiama `AriClient::ping`, lo stesso codice dell'health check del supervisor, e deve
    restituire la versione di `versions.env`. Il bin gira sull'host: ARI ascolta solo sul
    loopback del container, quindi un relay TCP (`socat`) lo espone su una porta pubblicata su
    `127.0.0.1` dell'host, scelta libera da Docker;
17. `SIGTERM` al PID avviato: Asterisk termina con codice 0 e non resta alcun processo del
    tarball.

Il container ha un nome univoco e viene rimosso, insieme alla rete Docker e alla directory di
lavoro `dist/smoke.*`, anche su errore o interruzione (INT, TERM). `docker run` ha un timeout
di 600 secondi. La directory di lavoro è montata nel container in `/smoke`: il socket di
controllo di Asterisk (`astrundir/asterisk.ctl`, usato da `asterisk -rx`) non funziona oltre i
107 caratteri di percorso.

`yggdrasil-ari-ping` si usa anche a mano:

```bash
cargo run -p yggdrasil-tools --bin yggdrasil-ari-ping -- \
    --url http://127.0.0.1:8088/ari --username utente --password password
```

Esce con 0 e stampa la versione di Asterisk se il ping riesce, con 1 su errore, con 2 su uso
errato. La password non viene mai stampata.

## Aggiornare la versione

In `versions.env` vanno aggiornati insieme i cinque valori di Asterisk e quelli dei suoni (le immagini degli altri sistemi
dello smoke test, `ALPINE_IMAGE`, `ALMALINUX_IMAGE`, `DEBIAN13_IMAGE` e `UBUNTU_IMAGE`, si
aggiornano allo stesso modo di `DEBIAN_IMAGE`):

- `ASTERISK_VERSION`: la versione 22.x.y non rc elencata in
  `https://downloads.asterisk.org/pub/telephony/asterisk/`
  (`curl -s https://downloads.asterisk.org/pub/telephony/asterisk/ | grep -o 'asterisk-22\.[0-9]*\.[0-9]*\.tar\.gz'`).
- `ASTERISK_SOURCE_URL`: normalmente invariato (usa `ASTERISK_VERSION`). Una versione superata
  passa da `…/asterisk/` a `…/asterisk/old-releases/` (è successo a 22.11.0): l'URL punta lì,
  dove il file resta identico; per una versione corrente va tolto `old-releases/`.
- `ASTERISK_SOURCE_SHA256`: il valore in
  `https://downloads.asterisk.org/pub/telephony/asterisk/asterisk-<versione>.sha256`.
- `DEBIAN_IMAGE`: `docker pull debian:12 && docker inspect --format '{{index .RepoDigests 0}}' debian:12`.
- `DEBIAN_SLIM_IMAGE`: `docker pull debian:12-slim && docker inspect --format '{{index .RepoDigests 0}}' debian:12-slim`.

I suoni (`CORE_SOUNDS_VERSION`, `MOH_VERSION` e i sei SHA-256) seguono `CORE_SOUNDS_VERSION` e
`MOH_VERSION` di `sounds/Makefile` del sorgente nuovo; lo SHA-256 si calcola sul file
scaricato dopo averne controllato il `.sha1` pubblicato, e la licenza va riletta nel pacchetto.

Poi rieseguire build e smoke test.

## Usare l'artefatto

1. Pubblicare il tarball firmato a un URL raggiungibile dal server Yggdrasil.
2. Nel documento `platform_config` con `_id: "asterisk"` impostare:
   - `download_url`: l'URL del tarball;
   - `version`: uguale ad `ASTERISK_VERSION` (oggi `22.11.0`);
   - `public_keys`: la lista con la riga base64 stampata da `gen-key` per la chiave pubblica.

## Limiti noti

- Whitelist dei moduli non ristretta: `install_prereq` abilita molti moduli opzionali, per
  questo le librerie incluse vengono da 93 pacchetti Debian e il tarball pesa 200 MB (di cui circa 84 MB di suoni compressi). Si riduce
  con la whitelist (punto aperto di ADR-0001).
- Solo x86_64; ARM64 non coperto.
- Dimensione: 200430193 byte, scaricati dall'updater di `yggdrasil` con un timeout di 300 s
  (servono almeno circa 0,67 MB/s). Prima dei suoni di sistema erano 133 MB, prima del pezzo 4
  83 MB. La whitelist dei moduli li
  ridurrebbe.
- Moduli NSS del sistema mai usati. Con `DF_1_NODEFLIB` e `--inhibit-cache` la glibc inclusa
  carica solo i moduli NSS del tarball (`files`, `dns`, `compat`, `hesiod`). Un modulo nominato
  in `/etc/nsswitch.conf` e presente solo nel sistema (`systemd`, `sss`, `myhostname`, `ldap`,
  `mdns`) viene saltato: Asterisk non vede gli utenti e i nomi che solo quel modulo fornisce.
  Nello smoke test la catena di `hosts` è attraversata davvero; quella di `passwd` e `group`
  no (Asterisk, avviato come utente non root, non fa ricerche che la percorrano).
- gconv e processi figli. `GCONV_PATH` passa ai processi che Asterisk lancia (`System()`, AGI,
  script), che usano la libc del sistema. Misurato con l'`iconv` del sistema: su AlmaLinux 8
  (glibc 2.28) con la variabile ereditata le conversioni provate (ISO-8859-1, EUC-JP) falliscono in
  modo pulito (`iconv: failed to start conversion processing`, codice 1), mentre senza la
  variabile ISO-8859-1 funziona; su Debian 12, Debian 13 e Ubuntu 24.04 funziona in entrambi i
  casi; su Alpine musl ignora la variabile. Nessun crash osservato. Il costo riguarda,
  verosimilmente, ogni sistema con una glibc più vecchia della 2.36 inclusa (misurato solo
  sulla 2.28 di AlmaLinux 8); su una glibc 2.36 o più nuova il figlio probabilmente usa i
  moduli gconv 2.36 del tarball (non provato). Rimedio: uno script lanciato da Asterisk che
  usa `iconv` toglie la variabile (`unset GCONV_PATH` in uno script di shell); un programma
  lanciato senza shell si avvia con `env -u GCONV_PATH PROGRAMMA ...`.
- gconv, configurazione del sistema. Con `GCONV_PATH` impostata glibc aggiunge comunque in coda
  il proprio percorso predefinito: su Debian e Ubuntu la glibc inclusa legge anche
  `/usr/lib/x86_64-linux-gnu/gconv/gconv-modules` e `gconv-modules.d/` del sistema (file di
  testo; `gconv-modules.cache` non viene più letta e nessun modulo del sistema viene aperto
  nelle conversioni provate). Un set di caratteri definito solo dalla configurazione del
  sistema potrebbe ancora risolversi in un modulo del sistema: non provato.
- Librerie modificate da `patchelf` 0.14.3. Oltre al flag, `patchelf` sposta la sezione
  `.dynamic`: in 639 ELF su 725 finisce fuori dal segmento `GNU_RELRO` (non è più resa di sola
  lettura dopo il caricamento), e in 267 ELF (14 librerie di glibc e i 253 moduli gconv) il
  segmento `PT_GNU_PROPERTY` non punta più alla sezione `.note.gnu.property`. Nelle prove non
  ha avuto effetti; su un sistema con CET attivo il comportamento non è provato. A backlog:
  una versione più recente di `patchelf`.
- FIPS non supportato. I `.chk` di NSS sono quelli del pacchetto Debian, accanto alle librerie
  non modificate, ma la modalità FIPS non è mai stata esercitata e i provider di OpenSSL non
  sono inclusi.
- Localizzazione. Asterisk chiede `C.UTF-8`; la glibc 2.36 non lo ha interno e lo legge da
  `/usr/lib/locale`. Dove i file esistono (Debian, Ubuntu, AlmaLinux: sono i 12 file `LC_*` di
  `C.utf8` della glibc del sistema, mappati nel processo) la richiesta riesce; su Alpine non
  esistono, la richiesta fallisce e il processo resta nella localizzazione `C` (codifica
  ASCII). Quali funzioni di Asterisk cambiano comportamento fra `C` e `C.UTF-8` non è stato
  verificato. Impedire la lettura dei file del sistema richiederebbe `LOCPATH`, che passerebbe
  ai processi figli come `GCONV_PATH`: non usata.
- Controllo di `/proc/PID/maps` nello smoke test: vieta ogni `.so` e ogni file gconv fuori dal
  tarball, ma gli altri file del sistema mappati (oggi i file `LC_*`) sono solo stampati, non
  confrontati con un elenco chiuso; il controllo non viene ripetuto dopo `System()` e dopo
  `core restart now`.
- TLS. Percorsi predefiniti, compilati nelle librerie di Debian incluse: OpenSSL usa
  `/usr/lib/ssl` (`openssl.cnf`, `cert.pem`, `certs/`; engine e provider in
  `/usr/lib/x86_64-linux-gnu/engines-3` e `ossl-modules`, non inclusi); libcurl e GnuTLS usano
  il file `/etc/ssl/certs/ca-certificates.crt` (libcurl anche la directory `/etc/ssl/certs`).
  Su Debian, Ubuntu e Alpine il file esiste e una CA lì presente viene accettata. Su AlmaLinux
  8 non esiste (l'archivio è `/etc/pki/tls/certs/ca-bundle.crt`): ogni richiesta HTTPS di
  `CURL()` senza CA esplicita fallisce con `error setting certificate file`. Il file manca
  anche nelle immagini di AlmaLinux 9 e 10, quindi vale per la famiglia RHEL; c'è nelle
  immagini di Fedora 43 e 44 e di Arch (non provato lì). Su quei sistemi si indica la CA
  (`CURLOPT(ssl_cainfo)`, per esempio `/etc/pki/tls/certs/ca-bundle.crt`). Il wrapper non
  imposta `SSL_CERT_FILE`, che passerebbe ai processi figli. `yggdrasil` stesso, statico, trova
  l'archivio su tutti i sistemi della matrice. Con la CA indicata
  esplicitamente (`CURLOPT(ssl_cainfo)`) funziona su tutti i sistemi. GnuTLS e il TLS di PJSIP
  e del server HTTP di Asterisk non sono provati.
- Altri plugin e file a percorso assoluto di Debian NON inclusi né provati: provider ed engine
  di OpenSSL (`/usr/lib/x86_64-linux-gnu/ossl-modules`, `engines-3`) e
  `/usr/lib/ssl/openssl.cnf`, plugin SASL e Kerberos, moduli PKCS#11 di p11-kit, driver ODBC,
  plugin ALSA, moduli Perl di Net-SNMP. Le funzioni di Asterisk che ne dipendono possono
  mancare o, su Debian e Ubuntu, usare file del sistema.
- Nello smoke test 38 moduli non si caricano per configurazione assente (non fatale, ARI
  risponde), tra cui `pbx_config` e `app_queue`, che pure sono compilati e nel tarball.
  La configurazione minima non include `pjsip.conf` né `logger.conf`. In produzione
  `pjsip.conf`, `extensions.conf` e `queues.conf` sono generati da telephony nella stessa
  directory; con entità reali non è ancora stata provata.
- `res_crypto` segnala l'assenza della directory delle chiavi di Asterisk (warning).
- La chiamata SIP end-to-end con un Asterisk reale non è ancora verificata: lo smoke test
  arriva fino ad ARI.
