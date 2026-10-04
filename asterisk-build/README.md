# asterisk-build

Pipeline di build della distribuzione Asterisk 22 LTS custom (PJSIP + ARI), vedi ADR-0001
(`docs/progress/DECISIONS.md`). Spec: `docs/superpowers/specs/2026-10-04-asterisk-build-design.md`.
Installazione del servizio e build di release di `yggdrasil`: `packaging/README.md`.

## Cosa produce

`build.sh` compila Asterisk in un container Debian 12 e scrive in `asterisk-build/dist/`:

- `asterisk-<versione>-linux-x86_64.tar.gz`: tarball firmato (firma ed25519 in coda al flusso
  gzip, verificabile con `yggdrasil-sign verify`). Layout alla radice: `asterisk` (binario),
  `lib/` (librerie `libasterisk*`), `modules/` (moduli `.so`), `data/` (documentazione XML e
  definizioni REST di ARI, usate come `astdatadir`). Il tarball è rilocabile: `asterisk`, le
  librerie e i moduli usano un rpath relativo (`$ORIGIN`), quindi si estrae in qualunque
  directory senza `LD_LIBRARY_PATH`. Con la versione corrente (22.11.0) pesa 83013376 byte.
  Il container lo scrive con il nome provvisorio `…tar.gz.unsigned`: il nome finale compare
  solo dopo la firma riuscita.
- `asterisk-<versione>-linux-x86_64.runtime-deps.txt`: pacchetti Debian necessari a runtime
  (elenco in fondo).

Il sorgente viene scaricato e verificato con SHA-256 dentro il container e non viene copiato
in `dist/`.

## Sistemi supportati

Provato solo su Debian 12 (è il sistema dello smoke test). Solo x86_64.

Il binario è compilato su Debian 12 (glibc 2.36). Su altre distribuzioni con glibc 2.36 o
successiva il requisito di glibc è soddisfatto, ma i soname delle librerie di sistema
differiscono: su Arch, per esempio, mancano `libxml2.so.2`, `libcrypt.so.1`, `libedit.so.2` e
`liburiparser.so.1`. Queste distribuzioni oggi non sono supportate.

## Riproducibilità

La versione del sorgente (con il suo SHA-256) e le immagini dei container sono fissate in
`versions.env`. Non sono fissati i pacchetti apt installati da `install_prereq` né gli mtime
dei file nel tar: due build non sono identiche bit a bit.

## Prerequisiti per la build

- Docker, con accesso alla rete (immagine Debian, sorgenti di Asterisk, pacchetti apt).
- La toolchain Rust del workspace (lo script usa `yggdrasil-sign` dal workspace).
- Tempo: nella build di riferimento la build completa è durata circa 160 secondi.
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
l'rpath, esegue `ldd` file per file (un `ldd` fallito o una dipendenza non risolta fermano la
build con il nome del file), ricava i pacchetti di runtime con `dpkg -S`, impacchetta e
firma. Se la firma fallisce non resta alcun file con il nome finale del tarball.

## Smoke test

```bash
YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub asterisk-build/smoke-test.sh
```

Verifica, in sequenza:

1. la firma del tarball con la chiave pubblica (con una chiave sbagliata fallisce prima di
   avviare qualunque container);
2. l'estrazione nella struttura `versions/asterisk/<versione>` usata dal supervisor (un errore
   di `tar` fa fallire il test; devono esserci `asterisk`, `modules/` e
   `data/documentation/core-en_US.xml`);
3. la generazione della configurazione minima con il codice reale del supervisor
   (`yggdrasil-asterisk-config`);
4. in un container `debian:12-slim` pulito, con i soli pacchetti di `runtime-deps.txt`,
   l'avvio di Asterisk come utente non root con lo stesso comando del supervisor;
5. ARI risponde 200 a `GET /ari/asterisk/info` con le credenziali configurate e 401 con
   credenziali sbagliate;
6. il client ARI reale legge la risposta: `yggdrasil-ari-ping` (bin di `yggdrasil-tools`)
   chiama `AriClient::ping`, lo stesso codice dell'health check del supervisor, e deve
   restituire la versione di `versions.env`. Il bin gira sull'host, perché è linkato alla
   glibc dell'host (più recente di quella di Debian 12): ARI ascolta solo sul loopback del
   container, quindi un relay TCP (`socat`, installato solo nel container di prova) lo espone
   su una porta pubblicata su `127.0.0.1` dell'host, scelta libera da Docker.

Il container ha un nome univoco e viene rimosso, insieme alla directory di lavoro
`dist/smoke.*`, anche su errore o interruzione (INT, TERM). `docker run` ha un timeout di 600
secondi.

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

## Pacchetti di runtime

Pacchetti Debian 12 richiesti a runtime (93), da `runtime-deps.txt`:

```
libasound2 libassuan0 libblkid1 libbrotli1 libbsd0 libc6 libcap2 libcodec2-1.0 libcom-err2 libcrypt1 libcurl4 libdb5.3 libdeflate0 libedit2 libevent-2.1-7 libffi8 libgcc-s1 libglib2.0-0 libgmime-3.0-0 libgmp10 libgnutls30 libgpg-error0 libgpgme11 libgsm1 libgssapi-krb5-2 libhogweed6 libical3 libicu72 libidn2-0 libiksemel3 libjack-jackd2-0 libjbig0 libjpeg62-turbo libk5crypto3 libkeyutils1 libkrb5-3 libkrb5support0 libldap-2.5-0 liblerc4 libltdl7 liblua5.2-0 liblzma5 libmd0 libmount1 libneon27 libnettle8 libnghttp2-14 libnsl2 libnspr4 libnss3 libodbc2 libogg0 libp11-kit0 libpci3 libpcre2-8-0 libperl5.36 libportaudio2 libpq5 libpsl5 libradcli4 libresample1 librtmp1 libsasl2-2 libselinux1 libsensors5 libsnmp40 libspandsp2 libspeex1 libspeexdsp1 libsqlite3-0 libsrtp2-1 libssh2-1 libssl3 libstdc++6 libsybdb5 libtasn1-6 libtiff6 libtinfo6 libtirpc3 libudev1 libunbound8 libunistring2 liburiparser1 libuuid1 libvorbis0a libvorbisenc2 libvorbisfile3 libwebp7 libwrap0 libxml2 libxslt1.1 libzstd1 zlib1g
```

## Limiti noti

- Whitelist dei moduli non ristretta: `install_prereq` abilita molti moduli opzionali, per
  questo i pacchetti di runtime sono 93. Si riduce con la whitelist (punto aperto di
  ADR-0001).
- Solo x86_64; ARM64 non coperto.
- Nello smoke test 38 moduli non si caricano per configurazione assente (non fatale, ARI
  risponde), tra cui `pbx_config` e `app_queue`, che pure sono compilati e nel tarball.
  La configurazione minima non include `pjsip.conf` né `logger.conf`. In produzione
  `pjsip.conf`, `extensions.conf` e `queues.conf` sono generati da telephony nella stessa
  directory: la combinazione con zero interni, zero code e zero trunk è stata avviata dal test
  di installazione (`packaging/README.md`); con entità reali non è ancora stata provata.
- `res_crypto` segnala l'assenza della directory delle chiavi di Asterisk (warning).
- Supportato solo Debian 12 (vedi "Sistemi supportati").
- La chiamata SIP end-to-end con un Asterisk reale non è ancora verificata: lo smoke test
  arriva fino ad ARI.
