# Prova preliminare del SIP su TLS e SRTP (Fase 3, pezzo 4, Task 1)

Data: 2026-12-05. Spec: `docs/superpowers/specs/2026-12-05-phase3-sip-tls-design.md` (§22).
Piano: `docs/superpowers/plans/2026-12-05-phase3-sip-tls.md`, Task 1 (cancello del piano).
Branch `feat/phase3-sip-tls`, partito da `3ba506e`.

Nessun telefono vero era disponibile. Le risposte su Asterisk vengono da una prova eseguita
sull'artefatto della release (`packaging/test/sipp/spike-tls/run.sh`, 37 controlli PASS, 0
FAIL); quelle sui produttori dai template di provisioning pubblici e mantenuti
(wazo-provd-plugins, commit `5d974ee` del 2026-12-04; FusionPBX `master`) e dalle guide dei
produttori dove raggiungibili: dove una fonte manca la risposta è **[ASSUNZIONE]**. I fixture in
`crates/yggdrasil-telephony/tests/fixtures/provisioning/tls/` sono **composti a mano**: il commento
in testa a ogni file lo dice e cita la fonte.

**Esito del cancello: si prosegue.** L'artefatto ha TLS e SRTP; nessuna build nuova di Asterisk.

## Deviazioni dalla spec e dal piano (da leggere per prime)

Ognuna ha la correzione e il task che la applica nei «Vincoli» in fondo (numero fra parentesi).

1. **Senza `method` pjproject parla solo TLS 1.0** (`default` = TLSv1, scritto anche nell'aiuto
   di Asterisk): né OpenSSL 3 né Python lo accettano. `tlsv1_2` esclude TLS 1.3. **`method =
   sslv23`** dà TLS 1.2 e 1.3; 1.0 e 1.1 li rifiuta il livello di sicurezza 1 di OpenSSL 3, non
   pjproject (V1).
2. **Togliere `[transport-tls]` con una ricarica non chiude 5061**: il listener resta, con il
   certificato vecchio, e accetta ancora REGISTER (200). Serve il riavvio di Asterisk. Aggiungere
   la sezione con una ricarica invece funziona, anche su un Asterisk partito senza (V3).
3. **`verify_server` non cambia con una ricarica** (in nessuna delle due direzioni): vale il
   valore della prima creazione del trasporto (V4).
4. **Ricarica del certificato confermata** (Ruling 3): nome nuovo dei file e ricarica → il
   certificato nuovo è presentato; chiamate UDP, TCP e TLS in corso non cadono; le connessioni
   TLS aperte e le registrazioni restano. L'**[ASSUNZIONE]** della §6.2 punto 3 è sbagliata a
   metà: con lo stesso nome dei file il certificato nuovo arriva lo stesso, purché `pjsip.conf`
   sia riscritto (Asterisk ricarica solo se il file ha una data nuova) (V2).
5. **Nessuna opzione nativa**: la guardia nel dialplan resta (§6.3 scelta 2). Pattern
   **`_[*#+0-9]!`**: `_X.` perde i numeri di una cifra (484), `*`, `#` e `+` (404) (V5).
6. **Una risposta in chiaro a un'offerta SRTP di Asterisk è accettata** anche con `sdes` non
   ottimistico: la chiamata verso un telefono «obbligatoria» resta su (3 s provati) se il
   telefono risponde `RTP/AVP` senza `a=crypto`. Il media non è stato misurato in quel caso
   (V7).
7. **Asterisk accetta SDES su UDP**: la regola «cifratura solo con TLS» è solo nostra
   (validazioni della §9.4, confermate) (V7).
8. **`;` in `pjsip.conf` apre un commento**: un `contact`/`server_uri` scritto
   `sip:h:5061;transport=tls` perde il parametro. Il trasporto lo impone `transport =
   transport-tls` (provato); se il parametro serve, va scritto `\;` (V8).
9. **SIPp 3.6.1 di Debian 12 non ha TLS né SRTP** (`To use a TLS transport you must compile SIPp
   with OpenSSL`): la prova usa il telefono python3 con `ssl` e `python3-pylibsrtp` 0.8.0-1, con
   **SRTP vero** (50 pacchetti cifrati verso `Echo()`, 50 tornati e decifrati con la chiave della
   risposta) (V12).
10. **Fanvil: TLS = 3**, non 2 (spec §10.2 «2 o 3»). **Poly: SRTP solo per telefono**
    (`sec.srtp.*`); le chiavi per linea `reg.N.srtp.*` non sono confermate. **Gigaset: SRTP per
    provider** (`SRTP_Enabled`, `AcceptNonSRTPCalls`). **Grandstream e Yealink non verificano il
    nome (Yealink) o il certificato (Grandstream) di fabbrica**: servono chiavi esplicite (V11).
11. **Nomi host nei trunk TLS non provati**: un contatto `sip:prov.example:5064` con
    `res_resolver_unbound` nella rete Docker interna non ha prodotto nessun INVITE né errore nel
    log. La verifica del nome è provata con IP contro SAN DNS (V8).

## Esito in breve

| Domanda (§22) | Risposta | Verdetto |
|---|---|---|
| 1. Asterisk e build | `res_srtp.so` Running, `PJ_HAS_SSL_SOCK 1`, libssl 3.0.22 e libsrtp2 2.5.0 nell'artefatto. `method = sslv23` → TLS 1.2 e 1.3. `verify_server = yes` controlla catena **e** nome (IP contro SAN) | **FUNZIONA**, `method` corretto (V1, V4) |
| 2. Ricarica | Nome nuovo e ricarica → certificato nuovo; nessuna caduta UDP/TCP/TLS; registrazioni TLS restano. Aggiunta con ricarica sì, rimozione no | **RICARICA** per rinnovo e accensione, **RIAVVIO** per lo spegnimento (V2, V3) |
| 3. Obbligo del trasporto | Nessuna opzione nativa. `CHANNEL(pjsip,secure)` 1 su TLS, 0 su UDP. Pattern `_[*#+0-9]!`. Un 185 registrato su UDP non riceve chiamate | **GUARDIA** (V5, V6) |
| 4. SRTP | Offerta senza crypto → 488 (TLS e UDP). SDES su UDP accettato. Ottimistico: RTP accettato in entrata, offerta `RTP/AVP` + `a=crypto` in uscita. Risposta in chiaro a un'offerta SAVP accettata | **FUNZIONA** con un limite (V7) |
| 5. ACL e rilevamento | `[ygg-firewall]` (blocco e «solo fidate») 403 su TLS; «Reti ammesse» 401 su TLS; `RemoteAddress="IPV4/TLS/…"`; handshake falliti non loggati | **FUNZIONA**, nessuna riga nuova (V9, V10) |
| 6. Telefoni | Chiavi dei sei produttori trovate; SRTP per linea su Yealink, Snom, Grandstream, Fanvil; per telefono su Poly e Gigaset | **CORREZIONI** (V11) |
| 7. Strumenti | SIPp senza TLS/SRTP; python3 `ssl` + pylibsrtp | **python3** (V12) |
| 8. Rust | `x509-parser` 0.18.1 del 2026-02-05, nessuna feature; `CertifiedKey::keys_match`; `reload_from_pem_file` c'è | **FUNZIONA** (V13) |

## Ambiente della prova

- `packaging/test/sipp/spike-tls/`: `Dockerfile` (Debian 12 di `DEBIAN_IMAGE`, python3, openssl
  3.0.22, iproute2, `sip-tester=1:3.6.1-1+b2`, `python3-pylibsrtp=0.8.0-1`), `inside.sh` (come la
  prova della sicurezza, Asterisk come utente `yggdrasil`, certificati in `/etc/ast/tls` `0700`,
  file `0600`), `pjsip.conf` (base **senza** TLS, interni 100, 200, 185-189, 300, quattro
  operatori TLS), `extensions.conf`, `logger.conf`, `certs.sh` (due CA e sei certificati, in
  `out/certs/`, ignorata da git), `spike.py` (UA con UDP/TCP/TLS, SDES, SRTP con pylibsrtp, UAS
  TLS), `run.sh` (prove `tools add help method reload samename removeadd verify guard toudp srtp
  acl seclog`).
- Rete interna `ygg-spike-tls-net` 10.1.3.0/24: Asterisk 10.1.3.10, telefoni c3/c4/c5 (.3, .4,
  .5; c5 anche operatore TLS). Container e rete rimossi alla fine.
- Artefatto: `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz` (quello che
  `packaging/assemble-release.sh` mette nella release), SHA-256
  `903aea12c6b3094da5c9ba01ffebfefbeff5492195165430dc93e98f918d6acd`; Asterisk risponde
  `Asterisk 22.11.0`.
- Esecuzione completa: `packaging/test/sipp/spike-tls/run.sh` → `FAIL: 0`.

## 1. Asterisk e build

```
$ asterisk -rx 'module show like srtp'
res_srtp.so                    Secure RTP (SRTP)                        0          Running              core
$ asterisk -rx 'pjproject show buildopts' | grep -E 'SSL|TLS'
PJSIP_TLS_TRANSPORT_DONT_CREATE_LISTENER           : 0
PJ_HAS_SSL_SOCK           : 1
PJ_SSL_SOCK_IMP           : 1
$ grep -E 'libssl|libcrypto|libsrtp' /opt/asterisk/LIBRARIES.txt
libcrypto.so.3	libssl3	3.0.22-1~deb12u2
libsrtp2.so.1	libsrtp2-1	2.5.0-3
libssl.so.3	libssl3	3.0.22-1~deb12u2
```

Dopo l'aggiunta della sezione: `pjsip show transports` → `transport-tls tls 0 0 0.0.0.0:5061`;
`ss -ltn 'sport = :5061'` → una riga; REGISTER TLS di 187 → 200.

### `method`

Aiuto di Asterisk (`config show help res_pjsip transport method`): «default - The default as
defined by PJSIP. This is currently TLSv1». Matrice (`openssl s_client -brief -tlsX`, con
`-cipher DEFAULT@SECLEVEL=0` per 1.0 e 1.1 dal lato client; colonna python3 = `ssl` di Python
3.11, quello del telefono della prova):

```
method     tls1     tls1_1   tls1_2   tls1_3   python3
(assente)  TLSv1    no       no       no       errore: [SSL] legacy sigalg disallowed or unsupported
default    TLSv1    no       no       no       errore: [SSL] legacy sigalg disallowed or unsupported
tlsv1      TLSv1    no       no       no       errore: [SSL] legacy sigalg disallowed or unsupported
tlsv1_1    no       TLSv1.1  no       no       errore: [SSL] legacy sigalg disallowed or unsupported
tlsv1_2    no       no       TLSv1.2  no       TLSv1.2
tlsv1_3    no       no       no       TLSv1.3  TLSv1.3
sslv23     no       no       TLSv1.2  TLSv1.3  TLSv1.3
```

Con `sslv23`, TLS 1.0/1.1 falliscono lato server con `error:0A000076:SSL routines::no suitable
signature algorithm`: è il livello di sicurezza 1 predefinito di OpenSSL 3.0 (in 3.0 TLS < 1.2
funziona solo al livello 0). Il libcrypto dell'artefatto ha `OPENSSLDIR: "/usr/lib/ssl"`;
l'`openssl.cnf` di Debian 12 non ha righe `MinProtocol`/`CipherString`/`system_default`. Un host
con un `/usr/lib/ssl/openssl.cnf` che abbassa `SECLEVEL` a 0 riaprirebbe TLS 1.0/1.1
**[ASSUNZIONE]**, nessun distro supportato lo fa.

### `verify_server`

Operatore TLS python (`spike.py uas`) su 10.1.3.5 con un certificato per porta; contatti `sip:
10.1.3.5:<porta>` con `transport = transport-tls` sull'endpoint; `channel originate`:

| Operatore | Certificato | `verify_server = yes` | `verify_server = no` (dopo un riavvio) |
|---|---|---|---|
| op-ip | CA della prova, SAN IP 10.1.3.5 | INVITE ricevuto, `… - OK` | INVITE ricevuto |
| op-name | CA della prova, SAN DNS other.example | nessun INVITE, `ERROR … The server identity does not match to any identities specified in the certificate` | INVITE ricevuto, lo stesso messaggio come `NOTICE` |
| op-otherca | un'altra CA, SAN IP 10.1.3.5 | nessun INVITE, `ERROR … The certificate is untrusted` | INVITE ricevuto, `NOTICE` |

`verify_server = yes` controlla catena e nome (un IP deve stare in una SAN IP). Cambiarlo con una
ricarica non ha effetto: `pjsip show transport transport-tls` continua a dire `verify_server :
Yes` dopo una ricarica con `no` (e `No` dopo una ricarica con `yes` su un trasporto creato con
`no`); il comportamento segue quello mostrato. op-dns (`sip:prov.example:5064`, alias DNS di
Docker per 10.1.3.5, certificato SAN DNS prov.example): nessun INVITE e nessuna riga nel log, né
con `--add-host` né con l'alias DNS di Docker; `res_resolver_unbound.so` è caricato. Non
indagato oltre (limite, V8).

## 2. Ricarica

Prova `reload` (tutto via `PUT /ari/asterisk/modules/res_pjsip.so`, 204):

- Prima: `serial=…779` (pbx-a). Sei canali su: 200→100 UDP, 200→187 TCP, 185→186 TLS con SRTP,
  e 188 registrato su TLS e in attesa.
- `cert_file`/`priv_key_file` da `pbx-a.*` a `pbx-b.*`, ricarica → `serial=…77A` (pbx-b); canali
  subito dopo: 6; REGISTER TLS nuova: 200.
- Tutte e tre le chiamate restano su 20 s e si chiudono col BYE del chiamante («rimasta su 20 s,
  BYE -> 200»), nessuna «CADUTA» né «CONNESSIONE CHIUSA» nei sei telefoni.
- 188, registrato su TLS **prima** della ricarica: la chiamata dopo la ricarica arriva sulla
  stessa connessione («INVITE ricevuto su TLS»).

Prova `samename` (file con lo stesso nome `sip-same.*`):

```
pjsip.conf identico, reload: seriale …C4BF (pbx-b)        # file riscritto, data nuova
pjsip.conf cambiato fuori dalla sezione, reload: …C4BF
sezione TLS cambiata, reload: …C4BF
-- pjsip.conf non riscritto (stessa data), file del certificato cambiati, reload
pjsip.conf intatto, reload: seriale …C4BE (il certificato in memoria, non quello sul disco)
pjsip.conf intatto, module reload da CLI: …C4BE
```

Asterisk tiene il certificato in memoria (sovrascrivere i file senza ricarica non cambia nulla,
provato a mano) e lo rilegge a ogni ricarica che rielabora `pjsip.conf`; rielabora solo se il
file ha una data nuova.

Prova `removeadd`:

```
PASS reload via ARI (sezione tolta) (204)
Transport:  transport-tcp …   Transport:  transport-udp …     # transport-tls non c'è più
5061 in ascolto dopo la rimozione: 1
handshake dopo la rimozione: seriale …C4BE                     # il certificato vecchio
REGISTER su TLS dopo la rimozione: 200
PASS handshake dopo la nuova aggiunta: pbx-b
PASS 5061 chiusa dopo rimozione e riavvio (0)
PASS 5061 riaperta con una ricarica dopo il riavvio (1)
```

## 3. Obbligo del trasporto

`config show help res_pjsip endpoint` (tutte le opzioni, in `out/help-endpoint.txt`): le opzioni
che parlano di trasporto o cifratura sono `transport` («This will *force* the endpoint to use the
specified transport configuration to send SIP messages»), `media_use_received_transport`,
`media_encryption`, `media_encryption_optimistic`, `dtls_*`, `srtp_tag_32`. **Nessuna** rifiuta
REGISTER o INVITE arrivati fuori da TLS.

Guardia della spec §9.3 (`GotoIf($["${CHANNEL(pjsip,secure)}" = "1"]?ok)`, `Hangup(58)`,
`Goto(${YGG_SECURE_CTX},${EXTEN},1)`), 185 con crypto su TLS e su UDP; codice finale e righe
`Log` (`ARRIVATO` = context di sempre):

| Numero | `_X.` TLS | `_X.` UDP | `_[*#+0-9]!` TLS | `_[*#+0-9]!` UDP |
|---|---|---|---|---|
| 42 | passa, arrivato | 488, `secure=0` | passa, arrivato | 488, `secure=0` |
| 5 | 484 | 484 | passa, arrivato | 488 |
| `*97`, `*` | 404 / 484 | 404 / 484 | passa, arrivato | 488 |
| `%23`, `%2321%23`, `#21#` | 404 | 404 | passa, `exten=#`, `exten=#21#` | 488 |
| `+390612345678` | 404 | 404 | passa, arrivato | 488 |
| 600 (Echo) | 200 | 488 | 200 | 488 |

- `#` arriva decodificato sia da `%23` sia scritto così.
- `Hangup(58)` → **488** al telefono.
- Le varianti con le lettere (`_[*#+0-9a-zA-Z].` + `_[*#+0-9a-zA-Z]`, `_[*#+0-9a-zA-Z]!`) coprono
  gli stessi numeri ma prendono anche l'estensione `h` («GUARDIA rifiuta exten=h»): da evitare.
- Verso 185 (`transport = transport-tls`) registrato su UDP: il telefono non riceve nulla
  («nessuna chiamata arrivata»), il chiamante 404 dal `Hangup()` dopo il `Dial` fallito.
  Registrato su TLS: «INVITE ricevuto su TLS: offerta m=RTP/SAVP crypto=AES_CM_128_HMAC_SHA1_80».

## 4. SRTP

| Caso | Risultato |
|---|---|
| 185 (`sdes`) su TLS con crypto → 600 | 200, `m=RTP/SAVP crypto=AES_CM_128_HMAC_SHA1_80`, media: 50 mandati, 50 tornati, **50 decifrati SRTP** |
| 185 su TLS senza crypto | **488** |
| 189 (`sdes`, nessun trasporto, nessuna guardia) su UDP con crypto | 200, `RTP/SAVP`, 50/50 decifrati |
| 189 su UDP senza crypto | 488 |
| 186 (`sdes` ottimistico) su TLS e su UDP senza crypto | 200, `m=RTP/AVP crypto=no` |
| 186 su TLS con crypto | 200, `RTP/SAVP`, 50/50 decifrati |
| 187 (nessuna) su TLS senza crypto (controllo) | 200, `RTP/AVP`, 50 RTP in chiaro, 0 SRTP |
| verso 186: offerta di Asterisk | `m=RTP/AVP` **con** `a=crypto`; risposta con crypto o in chiaro: su 3 s |
| verso 185: offerta di Asterisk | `m=RTP/SAVP` con `a=crypto`; risposta con crypto: su 3 s; **risposta `RTP/AVP` senza crypto: su 3 s** |

L'ultima riga: Asterisk non chiude la chiamata quando il telefono rifiuta l'SRTP nella risposta.
Che cosa passi sul media in quel caso non è stato misurato.

## 5. ACL e rilevamento su 5061

```
PASS blocco: REGISTER TLS da 10.1.3.3, prima risposta (403)
PASS blocco: INVITE TLS da 10.1.3.3, prima risposta (403)
PASS blocco: REGISTER TLS da 10.1.3.4 (sfida) (401)
PASS solo fidate: REGISTER TLS da 10.1.3.3 (non fidato) (403)
PASS solo fidate: REGISTER TLS da 10.1.3.4 (fidato) (200)
PASS Reti ammesse: 300 su TLS da 10.1.3.4 (fuori) (401)
PASS Reti ammesse: 300 su TLS da 10.1.3.5 (dentro) (200)
PASS righe nuove in security.log dopo handshake falliti (0)
```

«Solo fidate» = `deny = 0.0.0.0/0`, `deny = ::/0`, `permit = 10.1.3.4/32` (forma di
`config_gen_security.rs`). Gli eventi su TLS hanno `LocalAddress="IPV4/TLS/10.1.3.10/5061"` e
`RemoteAddress="IPV4/TLS/<ip>/<porta>"`; `FailedACL` con `ACLName="not_match_endpoint_acl"` come
su UDP. Un INVITE in chiaro su 5061 e un `s_client` con la CA sbagliata non scrivono nulla.

Riga vera (password sbagliata su TLS, formato `[json]`), per il test del Task 6:

```
{"hostname":"","timestamp":"2026-12-05 20:42:46.405","identifiers":{"lwp":82,"callid":""},"logmsg":{"location":{"filename":"res_security_log.c","function":"security_event_stasis_cb","line":114},"level":"SECURITY","message":"SecurityEvent=\"ChallengeResponseFailed\",EventTV=\"2026-12-05T20:42:46.405+0000\",Severity=\"Error\",Service=\"PJSIP\",EventVersion=\"1\",AccountID=\"187\",SessionID=\"48a9l2caarq006sh\",LocalAddress=\"IPV4/TLS/10.1.3.10/5061\",RemoteAddress=\"IPV4/TLS/10.1.3.4/55118\",Challenge=\"1796503366/1222c6ba7ed087ba44cbfb74142fb2bc\",Response=\"fa71e5f24af3bedbc49b756112179851\",ExpectedResponse=\"\"\n"}}
```

## 6. Telefoni

Fonti: wazo-provd-plugins (`wazo_yealink/v87`, `wazo_snom/common_v10`, `wazo_grandstream/common`,
`wazo_fanvil/common`, `wazo_polycom/common_v3`, `wazo_gigaset/Nx70_83_v2_65_0` e i loro
`common.py`), FusionPBX (`grandstream/grp2614` per firmware 1.0.9.103, `fanvil/x4u`,
`polycom/6.x`, `yealink/t54w`), esempio XML della guida Grandstream GRP261x per Zoom, guida
Yealink T58A (manualslib, «Common Name Validation», predefinito 0).

| Produttore | TLS | Porta | SRTP (spento/facoltativo/obbligatorio) | Dove | Verifica del server |
|---|---|---|---|---|---|
| Yealink | `account.N.sip_server.1.transport_type = 2` | `account.N.sip_server.1.port` | `account.N.srtp_encryption` 0/1/2 | per linea | catena: `static.security.trust_certificates` = 1 di fabbrica; nome: `static.security.cn_validation` = **0** di fabbrica → scrivere 1 |
| Snom | `;transport=tls` in `user_outbound` (e porta in `user_host`/`user_outbound`) | nel valore | `user_srtp` off/on/on + `user_savp` off/optional/mandatory | per linea (`idx`) | `tls_server_authentication`, predefinito **[ASSUNZIONE]** spento → scrivere `on` |
| Grandstream | `P130` = 2 («TLS/TCP») | `P47` `host:5061` | `P183` 0 / 1 («Enabled but not forced») / 2 («Enabled and forced») | per account (account 2-6: `P443`, `P543`, `P643`, `P1743`, `P1843` **[ASSUNZIONE]**) | `P2311` «Check Domain Certificates» e `P2367` «Validate Certification Chain», **No** di fabbrica → scrivere 1 (account 2-6 `P24xx`…`P28xx` **[ASSUNZIONE]**) |
| Fanvil | `<Transport>3</Transport>` | `<RegisterPort>` | `<MediaCrypto>` 0/1/2 **[ASSUNZIONE]** sui valori | per linea | nessuna chiave nota **[ASSUNZIONE]** |
| Poly | `reg.N.server.1.transport = TLS` | `reg.N.server.1.port` | `sec.srtp.enable/offer/require` 0,0,0 / 1,1,0 / 1,1,1 | **per telefono** (`reg.N.srtp.*` non confermato) | `sec.TLS.SIP.strictCertCommonNameValidation`, predefinito **[ASSUNZIONE]** 1 → scrivere 1 |
| Gigaset | `SipProvider.0.TransportProtocol = 3` | `ProxyServerPort`/`RegServerPort` 5061 | `SRTP_Enabled` 0/1/1 + `AcceptNonSRTPCalls` -/1/0 **[ASSUNZIONE]** | **per provider** (= per base) | nessuna chiave nota **[ASSUNZIONE]** |

- Grandstream con P130 = 2: il telefono prova TLS e ricade su TCP solo se il server non lo offre
  («TLS/TCP»), **[ASSUNZIONE]** sul ripiego.
- **Modelli senza TLS o SRTP**: nessuno nel catalogo. Tutti i telefoni fissi (Yealink T3x/T4x/T5x,
  Snom D7xx/D8xx, Grandstream GRP/GXP, Fanvil X, Poly VVX/Edge E) e le basi DECT (Yealink
  W60B/W70B/W80B, Gigaset N610/N670/N870) hanno TLS e SRTP nelle schede dei produttori e nei
  template citati; per le basi DECT **[ASSUNZIONE]**. `secure_sip = true` ovunque.
- Chiavi che **disattivano** la verifica, che i generatori non devono mai scrivere
  (`never_disables_certificate_check`): Yealink `static.security.trust_certificates = 0` e
  `static.security.cn_validation = 0`; Snom `tls_server_authentication` off; Grandstream
  `P2311`/`P2367` (e degli altri account) = 0; Poly `sec.TLS.SIP.strictCertCommonNameValidation =
  0`.

## 7. Strumenti della prova

```
$ dpkg-query -W sip-tester python3-pylibsrtp openssl
openssl	3.0.22-1~deb12u2
python3-pylibsrtp	0.8.0-1
sip-tester	1:3.6.1-1+b2
$ sipp -v
 SIPp v3.6.1-SCTP-PCAP-RTPSTREAM.
$ sipp -t l1 -sn uac 10.1.3.10:5061 -m 1 -timeout 2s
… To use a TLS transport you must compile SIPp with OpenSSL
$ sipp -h | grep -ci srtp
0
```

Il telefono python3 (`spike.py`) con `ssl` (verifica con la CA della prova, `server_hostname` =
IP) registra e chiama su TLS 1.3; con `pylibsrtp` cifra e decifra SRTP veri (`Policy(key=…,
ssrc_type=SSRC_ANY_OUTBOUND/INBOUND)`, profilo predefinito `AES128_CM_SHA1_80`). Il modulo `ssl`
di Python rifiuta i `method` predefiniti di pjproject («legacy sigalg disallowed»): con `method =
sslv23` funziona.

## 8. Rust

- `x509-parser` 0.18.1: pubblicata il **2026-02-05** (API di crates.io, `created_at
  2026-02-05T09:30:31Z`), MSRV 1.67.1, MIT o Apache-2.0. Feature: `default = []`, `validate`,
  `verify` (ring), `verify-aws` (aws-lc-rs): **nessuna** serve (solo parsing). Oggi nel
  `Cargo.lock` come dipendenza di `rcgen` (dev-dependency). API usate: `pem::Pem::iter_from_buffer`,
  `Pem::parse_x509`, `X509Certificate::{subject, issuer, validity, subject_alternative_name,
  public_key, raw_serial_as_string, is_valid_at}`.
- Chiave contro certificato: `rustls` 0.23.45 ha `CertifiedKey::keys_match()` (confronta la SPKI
  della chiave con quella del foglio). `CertifiedKey::from_der(chain, key, provider)` lo chiama già
  ma **accetta** `InconsistentKeys::Unknown` (chiave che non sa dare la sua SPKI). Il provider in
  uso (`aws_lc_rs::default_provider()`, `crates/yggdrasil-server/src/tls.rs`) implementa
  `public_key()` per RSA, ECDSA ed Ed25519, quindi `Unknown` non capita con chiavi PKCS#8 normali.
- `axum-server` 0.8.0: `RustlsConfig::reload_from_pem_file(cert, key)` c'è (`ArcSwap`, le
  connessioni nuove vedono la configurazione nuova); usa `with_single_cert` (chiave sbagliata →
  `io::Error`) e gli stessi ALPN `h2`, `http/1.1` di `from_pem_file`, che `tls.rs` usa oggi.

## Fixture

In `crates/yggdrasil-telephony/tests/fixtures/provisioning/tls/`, composti a mano dagli esempi dei
pezzi 1 e 2 (token `AAAA…`, `pbx.example`), ben formati (`xml.dom.minidom` sugli XML):

| File | Base | Cifratura | Differenza |
|---|---|---|---|
| `yealink-t54w-tls.cfg` | `yealink-t54w.cfg` | obbligatoria | porta 5061, `transport_type = 2`, `srtp_encryption = 2`, `trust_certificates = 1`, `cn_validation = 1` |
| `snom-d785-tls.xml` | `snom-d785.xml` | preferita | `:5061`, `;transport=tls`, `user_srtp on`, `user_savp optional`, `tls_server_authentication on` |
| `grandstream-grp2614-tls.xml` | `grandstream-grp2614.xml` senza tasti | obbligatoria | `P47 :5061`, `P130 2`, `P183 2`, `P2311 1`, `P2367 1` |
| `fanvil-x4u-tls.xml` | `fanvil-x4u.cfg` senza tasti (servito come `.cfg`) | preferita | `RegisterPort 5061`, `Transport 3`, `MediaCrypto 1` |
| `poly-vvx450-tls.cfg` | `poly-vvx450.cfg` senza tasti | obbligatoria | porta 5061, `TLS`, `<sec>` con SRTP 1,1,1 e `strictCertCommonNameValidation 1` |
| `gigaset-n870-tls.xml` | `gigaset-n870.xml`, un portatile | preferita | porte 5061, `TransportProtocol 3`, `SRTP_Enabled 1`, `AcceptNonSRTPCalls 1` |

La posizione delle righe nuove è una proposta: il Task 4 può spostarle, purché
`matches_task1_examples` confronti chiavi e valori.

## Vincoli per i task successivi

1. **`method` (Task 3; spec §8.5, piano tabella dei valori).** `method = sslv23` nella sezione
   `[transport-tls]`, sempre. Mai `default`/assente (solo TLS 1.0) né `tlsv1_2` (niente 1.3).
   Correggere il segnaposto della §8.5. La 16r (caso 2, Task 10) prova `-tls1_1` rifiutato e
   `-tls1_2`/`-tls1_3` accettati.
2. **Rinnovo con la ricarica (Task 3 e Task 6; spec §6.2, Ruling 3).** Confermata la scelta 2:
   file con l'impronta nel nome e `regenerate_and_reload`; nessun riavvio per il rinnovo, nessuna
   attesa notturna. La rigenerazione deve **riscrivere** `pjsip.conf` (data nuova) quando cambia
   la coppia; con l'impronta nel nome il testo cambia sempre. Correggere l'[ASSUNZIONE] del punto
   3 della §6.2 (lo stesso nome funziona se il file è riscritto, ma la regola resta l'impronta).
3. **Spegnimento con riavvio (Task 6, 7, 8, 10; spec §8.4).** Accensione: ricarica, senza
   `restart`. Spegnimento: la ricarica toglie `[transport-tls]` dalla configurazione ma 5061 resta
   aperta col certificato vecchio e accetta REGISTER: lo spegnimento **richiede il riavvio** di
   Asterisk. `PUT /platform/sip-tls {"enabled": false}` senza `"restart": true` → 409 «Serve il
   riavvio di Asterisk: le chiamate in corso cadono»; il pannello e la TUI chiedono la conferma
   (AlertDialog, `CONFIRM_RESTART`). Caso 14 della 16r: spegnimento con `restart: true`, poi 5061
   chiusa.
4. **`verify_server` fisso (Task 3).** Il generatore scrive `verify_server = yes` sempre, anche
   alla prima accensione: una ricarica non lo cambierebbe più. Nessun interruttore.
5. **Guardia (Task 3; spec §6.3 scelta 2, §9.3, §23).** Nessuna opzione nativa. Context
   `tenant-{slug}-secure` con **una riga** di pattern `_[*#+0-9]!` (non `_X.`, che perde una cifra,
   `*`, `#`, `+`; non classi con lettere, che prendono `h`):
   ```
   exten => _[*#+0-9]!,1,GotoIf($["${CHANNEL(pjsip,secure)}" = "1"]?ok)
    same => n,Hangup(58)
    same => n(ok),Goto(${YGG_SECURE_CTX},${EXTEN},1)
   ```
   Il telefono riceve 488. La REGISTER in chiaro di un interno «obbligatoria» riesce (attesa,
   Ruling 10); il caso 4 della 16r si aspetta REGISTER UDP 200, INVITE UDP 488, chiamata verso
   185 registrato su UDP non consegnata.
6. **`transport = transport-tls` sull'endpoint «obbligatoria» (Task 3).** Confermato: un
   telefono registrato su UDP non riceve le chiamate.
7. **SRTP (Task 3, Task 8, Task 10; spec §6.3, §9.2, §21 caso 4).** `sdes` non ottimistico → 488
   senza crypto (confermata l'[ASSUNZIONE] della §6.3); ottimistico come la §9.2. Asterisk accetta
   SDES su UDP: le regole 422 della §9.4 restano l'unico freno. **Limite da dichiarare** (README,
   pannello, documento della 16r): una risposta senza SRTP di un telefono «obbligatoria» a una
   chiamata entrante non è rifiutata da Asterisk; la protezione è la configurazione del telefono
   (SRTP obbligatorio nei sei generatori). La 16r non prova quel caso come «rifiutato».
8. **Trunk TLS (Task 3, Task 10; spec §12).** Le righe `server_uri`, `client_uri`, `contact` di
   `pjsip_trunk` non scrivono `;transport=tls` (in `pjsip.conf` `;` apre un commento): il
   trasporto viene da `transport = transport-tls` sull'endpoint e sulla registrazione; se il
   parametro serve, si scrive `\;transport=tls`. Il caso 13 della 16r usa l'IP del provider
   (`SIPP_PROVIDER_IP`) con un certificato SAN IP: un nome host per il trunk TLS non è provato
   (DNS della rete Docker interna), limite nel README.
9. **Rilevamento (Task 6).** La riga JSON della §5 diventa il test di `parse_security_line`
   (`IPV4/TLS/10.1.3.4/55118` → IP 10.1.3.4); nessuna modifica a `seclog.rs` attesa. ACL: nessuna
   riga nuova in `config_gen_security.rs` (`acl_lines_unchanged_for_tls` del Task 3 confermato).
10. **Handshake falliti (Task 8, README).** Non arrivano nel `security.log`: confermato il limite
    del Ruling 27.
11. **Produttori (Task 4; spec §10.2, piano Task 4).** Tabella della §6 di questo documento al
    posto di quella della spec. In particolare: Fanvil `<Transport>3`; Grandstream `P130 2`, `P183`
    (0/1/2) e gli altri account per analogia; Poly SRTP con `sec.srtp.*` per telefono (vale la
    linea più stretta, come Gigaset: correggere la §10.1 «Poly se il Task 1 lo conferma» → sì);
    Gigaset SRTP per provider. Chiavi della verifica scritte solo sulle linee/file con TLS
    [scelta mia]: Yealink `static.security.trust_certificates = 1` e `static.security.cn_validation
    = 1`; Snom `tls_server_authentication = on`; Grandstream `P2311 = 1`, `P2367 = 1` (e degli
    altri account); Poly `sec.TLS.SIP.strictCertCommonNameValidation = 1`; Fanvil e Gigaset nulla.
    `never_disables_certificate_check` verifica l'assenza dei valori 0/off di quelle chiavi.
    `secure_sip = true` su tutti i modelli del catalogo (`secure_sip_models` lo fissa).
12. **Strumenti della 16r (Task 10).** SIPp non serve per TLS/SRTP: il telefono è python3 (da
    `packaging/test/sipp/spike-tls/spike.py`, comandi `register`, `invite`, `call --media`,
    `answer`, `uas`), con `ssl` e `pylibsrtp`. `packaging/test/sipp/Dockerfile` aggiunge
    `python3-pylibsrtp=0.8.0-1`. L'SRTP si prova davvero (pacchetti cifrati verso `Echo()` e
    decifrati con la chiave della risposta), non solo nell'SDP. Il caso 13 (operatore TLS) usa
    `spike.py uas` al posto di un UAS SIPp.
13. **Rust (Task 6).** `x509-parser = { version = "0.18.1", default-features = false }` diretta nel
    server. Confronto chiave-certificato: `CertifiedKey::new(chain, provider.key_provider
    .load_private_key(key)?)` e poi `keys_match()`, trattando **anche**
    `InconsistentKeys::Unknown` come errore («La chiave non corrisponde al certificato») —
    `from_der` da solo lo lascerebbe passare. HTTPS di `direct_tls`: tenere il `RustlsConfig`
    creato in `tls.rs` in `SipTlsShared.https` e chiamare `reload_from_pem_file` sui file
    installati.
14. **Build (Task 6).** `res_srtp` in `REQUIRED_MODULES` di `asterisk-build/container-build.sh`
    come guardia; l'artefatto attuale lo ha già, nessuna build nuova.
