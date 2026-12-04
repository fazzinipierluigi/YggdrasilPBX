# Prova preliminare del provisioning (Fase 3, pezzo 1, Task 1)

Data: 2026-12-04. Spec: `docs/superpowers/specs/2026-12-04-phase3-provisioning-design.md`.
Piano: `docs/superpowers/plans/2026-12-04-phase3-provisioning.md`, Task 1 (cancello del piano).
Branch `feat/phase3-provisioning`, partito da `78bb256`.

Nessun telefono vero era disponibile. Le risposte su Yealink e Snom vengono dalla
documentazione pubblica dei produttori (support.yealink.com, service.snom.com). Dove la
documentazione tace, la risposta è marcata **[ASSUNZIONE]**. I fixture in
`crates/yggdrasil-telephony/tests/fixtures/provisioning/` sono **composti a mano** da quella
documentazione, non catturati da un telefono: il commento in testa a ogni file lo dice.

## Esito in breve

| Domanda | Risposta | Verdetto |
|---|---|---|
| 1. Nomi dei file e chiavi | Nomi confermati. Codici comuni Yealink di 12 cifre (`y000000000096.cfg`, `y000000000123.cfg`). **Le chiavi `auto_provision.*` di Yealink si chiamano `static.auto_provision.*`.** Snom chiede `snom<modello>.htm` e poi `snom<modello>-<MAC>.htm` (MAC maiuscolo) | **FUNZIONA CON CORREZIONI** |
| 2. Fusi e lingue | Yealink `+1` / `Italy(Rome)`, `lang.gui`/`lang.wui` = `Italian`/`English`. Snom `ITA+1`, `language` = `Italiano`/`English`. **Nessun valore «UTC» senza ora legale** in nessuno dei due | **FUNZIONA CON AVVERTENZA** |
| 3. 404, 403, 429 | Yealink: 3 tentativi per file, 5 s fra uno e l'altro, poi al giro successivo. Snom: non documentato. `Retry-After` non documentato da nessuno | **[ASSUNZIONE]**: nessuna tempesta, ma 429 = file perso fino al giro dopo |
| 4. Trasporto | Yealink `transport_type` 0 UDP, 1 TCP (2 TLS, 3 DNS-NAPTR). **Snom non documenta `;transport=` in `user_host`**: lo documenta in `user_outbound` | **CORREZIONE ALLA SPEC** |
| 5. User-Agent | Formati noti ma non documentati dai produttori | **[ASSUNZIONE]**, deduzione tollerante |
| 6. Instradamento | `/_prov/{token}/{file}` vince; `HEAD` 200 senza corpo; `POST` 405 | **FUNZIONA** (test) |
| 7. Schema in `direct_tls` | Confermato: HTTPS marcato `Http`; HTTP serve solo `redirect_router()` | **CONFERMATO**, vincolo per il Task 6 |
| 8. Python nel container SIPp | `import ssl, urllib.request` funziona; niente `curl` né `wget` | **FUNZIONA** |

## 6 e 7. Instradamento e schema — test

File: `crates/yggdrasil-server/tests/provisioning_routing.rs`. Il router unisce, nell'ordine
sfavorevole (provisioning per ultimo): `mount_with_tenant_prefix` con `/{x}/{y}` (quindi anche
`/{tenant}/{x}/{y}`), una rotta `/{tenant}/admin/{page}` al posto delle pagine Leptos, e
`/_prov/{token}/{file}`. `AppState` senza MongoDB: `MongoContext::connect("mongodb://127.0.0.1:1")`
non apre connessioni finché non si esegue un'operazione.

```
$ TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test provisioning_routing
running 5 tests
test http_listener_today_only_redirects ... ok
test tls_listener_scheme_today_is_http ... ok
test post_is_405 ... ok
test head_is_served_without_body ... ok
test prov_route_wins_over_tenant_routes ... ok

test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

- `prov_route_wins_over_tenant_routes`: `GET /_prov/AAAA…/805ec0aa1601.cfg` arriva al gestore
  del provisioning. Controprova: `/acme/x/y` e `/x/y` arrivano alla rotta del tenant,
  `/acme/admin/phones` alla pagina; `/_prov/admin/phones` resta del provisioning (il segmento
  statico `_prov` vince su `{tenant}` in `matchit` 0.8.4, axum 0.8.9).
- `head_is_served_without_body`: `HEAD` su una rotta `get` → 200, corpo vuoto.
- `post_is_405`: `POST` → 405.
- `tls_listener_scheme_today_is_http`: con `client_addr_layer` e lista dei proxy fidati vuota
  (è quella che `serve::run` passa in `direct_tls`, `serve.rs:28-32`), `ClientScheme` è `Http`
  anche con `X-Forwarded-Proto: https`. **Il Task 6 lo capovolge.**
- `http_listener_today_only_redirects`: il listener HTTP di `direct_tls` serve
  `redirect_router()` (`serve.rs:118`), che risponde 301 verso `https://<host>/_prov/…` e non
  passa da `client_addr_layer`. La spec (§9.2) vuole invece un 403 senza redirect.

Nota: la produzione monta le pagine Leptos dentro `ui::build_router` con un `.fallback(...)`
proprio (`ui.rs:141`). Il test non lo riproduce; la rotta `/_prov/` va comunque unita con
`merge` prima o dopo `ui::router` senza problemi, perché `merge` di due router con fallback
personalizzato fallisce solo se **entrambi** ne hanno uno: il router del provisioning non deve
averne.

## 1. Nomi dei file e chiavi

### Yealink (firmware 86 e successivi)

**File con MAC.** Fonte: Yealink, «Edit Common CFG File / MAC-Oriented CFG File»,
<https://support.yealink.com/document-detail/e7d6920d48bc4e37afa1512528f32296>. Il file «uses
the 12-digit MAC address of the IP phone as the file name», esempio `00156574b150.cfg
(case-sensitive)`. Prima riga obbligatoria: `#!version:1.0.0.1` («It must be placed in the
first line»).

**Ordine delle richieste** (Yealink Auto Provisioning Guide, copie su manualslib:
<https://www.manualslib.com/manual/1599211/Yealink-Vp59.html?page=21>): prima `<mac>.boot`,
poi `y000000000000.boot`; se nessuno dei due esiste, il file comune `y0000000000xx.cfg` e poi
`<mac>.cfg`. Quindi ogni accensione produce **due 404 normali** sui `.boot`. Con
`static.auto_provision.custom.sync` attivo chiede anche `<mac>-local.cfg` (spento di fabbrica).

**File comuni del catalogo** (stessa pagina Yealink, tabella «Product Name / Common CFG File»):

| Modello | File comune |
|---|---|
| SIP-T31P, SIP-T31G | `y000000000123.cfg` (riga «SIP-T31P/T31G/T31») |
| SIP-T33G | `y000000000124.cfg` (riga «SIP-T33P/T33G») |
| SIP-T43U | `y000000000107.cfg` |
| SIP-T44U | `y000000000173.cfg` |
| SIP-T46U | `y000000000108.cfg` |
| SIP-T48U | `y000000000109.cfg` |
| SIP-T53, SIP-T53W | `y000000000095.cfg` (riga «SIP-T53W/T53/T53C») |
| SIP-T54W | `y000000000096.cfg` |
| SIP-T57W | `y000000000097.cfg` |

Il nome è **`y` + codice su 12 cifre con zeri a sinistra** (`y{code:012}.cfg`): i codici a tre
cifre (107, 123, 173…) hanno 9 zeri, non 10. Il modello `y0000000000<xx>` della spec e
`y00000000000<xx>` del piano sono sbagliati per questi modelli. Più modelli condividono un
file: `y000000000123.cfg` → T31P o T31G, `y000000000095.cfg` → T53 o T53W.

**Chiavi** (nomi esatti):

| Chiave | Valori | Fonte |
|---|---|---|
| `account.1.enable` | `0`/`1` | Admin Guide T2/T3/T4/T5 V86 [ASSUNZIONE sul nome esatto: non ho potuto aprire la guida V86 (PDF > 10 MB, CDN 403); nome stabile da V7x, copie su manualslib] |
| `account.1.label`, `account.1.display_name`, `account.1.auth_name`, `account.1.user_name`, `account.1.password` | stringhe | idem; `auth_name` = «user name for register authentication» (Yealink, «Using Server Redundancy on Yealink IP Phones») |
| `account.1.sip_server.1.address`, `.port`, `.transport_type` | `transport_type`: «0-UDP 1-TCP 2-TLS 3-DNS-NAPTR», default 0 | Admin Guide W60P su manualslib, <https://www.manualslib.com/manual/1473550/Yealink-W60p.html?page=201> |
| `static.auto_provision.server.url` | URL fino a 511 caratteri | Yealink «Phone Provisioning Parameter», <https://support.yealink.com/document-detail/23ffe1e47d9a49e398bc6edabda5b939> |
| `static.auto_provision.power_on` | `0`/`1`, default 1 | idem |
| `static.auto_provision.repeat.enable` | `0`/`1`, default 0 | idem |
| `static.auto_provision.repeat.minutes` | 1–43200, default 1440 | idem |
| `static.auto_provision.attempt_before_failed` | 1–10, default 3 | idem |
| `static.auto_provision.retry_delay_after_file_transfer_failed` | 0–300 s, default 5 | idem |
| `static.auto_provision.user_agent_mac.enable` | `0`/`1`, default 1: aggiunge il MAC allo User-Agent | idem |
| `local_time.time_zone`, `local_time.time_zone_name`, `local_time.summer_time` | vedi domanda 2 | manualslib, Admin Guide T2/T4/T5 |
| `lang.gui`, `lang.wui` | vedi domanda 2 | Yealink «Language», <https://support.yealink.com/document-detail/c8f3b5eec987476cb7560050bb446175> |

**Le chiavi del provisioning hanno il prefisso `static.`** nella documentazione Yealink
corrente: la spec (§8.1) e il piano (Task 4, `provisioning_url_and_resync_are_in_every_file`)
scrivono `auto_provision.*`. Vedi i vincoli.

### Snom (firmware 10.x)

**Nomi richiesti.** Fonte: Snom Service Hub, «DHCP options»,
<https://service.snom.com/spaces/wiki/pages/234339846/DHCP+options>. Con la sola opzione 66,
«the phone will try to "guess" the configuration file name by creating this from its phone
type and MAC address. The first file it tries to fetch is phoneType.htm, where phoneType is the
same string as the vendor identifier». Esempio della pagina (Snom 715, MAC 0004137501E6):

```
http://192.168.137.1/snom715.htm
http://192.168.137.1/snom715-0004137501E6.htm
http://192.168.137.1/snom715/snom715-firmware.htm
http://192.168.137.1/snom715-firmware.htm
```

Identificatori della tabella dell'opzione 60: `snomD717`, `snomD735`, `snomD785`. D713, D862 e
D865 **non sono nella tabella**: per analogia `snomD713`, `snomD862`, `snomD865`
**[ASSUNZIONE]**.

**Decisione (§8.2, riga 2): sì, servire `snom<modello>-<MAC>.htm`.** È il secondo file della
sequenza documentata, il MAC vi compare **maiuscolo** (`0004137501E6`). Servirlo col file
completo del telefono vuol dire che il telefono si configura al primo giro, senza aspettare
che il `setting_server` scritto da `snom<modello>.htm` entri in uso. Il parser deve accettare
il MAC in maiuscolo e minuscolo. Gli ultimi due nomi (`-firmware.htm`) ricevono 404: sono
richieste normali di ogni accensione.

**Rimando con `{mac}`.** Fonte: Snom Service Hub, `setting_server`,
<https://service.snom.com/display/wiki/setting_server>. Il valore predefinito di fabbrica è
`http://provisioning.snom.com/snomXXX/snomXXX.php?mac={mac}`, firmware «V8 / V10»: il
segnaposto `{mac}` in `setting_server` è quindi supportato dal firmware. `snom<modello>.htm`
scrive `setting_server` = `https://<host>/_prov/<token>/{mac}.xml`. Il caso del MAC sostituito
non è documentato **[ASSUNZIONE: maiuscolo come nel nome dell'opzione 66]**: il server accetta
entrambi.

Il contenuto dei `.htm` è XML (`<settings><phone-settings>…`) **[ASSUNZIONE]**: la pagina di
`setting_server` usa `snomXXX.htm` come nome del file di impostazioni, senza fissarne il
formato; il formato XML con `<phone-settings>` è quello documentato dalle pagine delle singole
impostazioni (sintassi `<user_name idx="INDEX" perm="PERMISSIONFLAG">VALIDVALUE</user_name>`).

**Impostazioni** (Snom Service Hub, `https://service.snom.com/display/wiki/<nome>`):

| Impostazione | Sintassi / valori | Firmware |
|---|---|---|
| `user_realname` | `<user_realname idx="INDEX" perm=…>`; «Only the first 50 characters are used» | V8 V10 |
| `user_name` | `<user_name idx="INDEX" perm=…>`, account di registrazione | V8 V10 |
| `user_pass` | `<user_pass idx="INDEX" perm=…>` | V8 V10 |
| `user_host` | `<user_host idx="INDEX" perm=…>`; «for <sip:abc@company.de> the user_host would be <company.de>»; nessun parametro di trasporto documentato | V8 V10 |
| `user_outbound` | «format: addr:port;transport=», «udp, tcp and tls are supported for transport=», esempio `172.16.0.1:5060;transport=udp` | da 6.x |
| `setting_server` | URL, `{mac}` ammesso (vedi sopra) | V8 / V10 |
| `update_policy` | `auto_update`, `ask_for_update`, `settings_only` (predefinito), `never_update` | — |
| `settings_refresh_timer` | secondi, predefinito 0 (spento) | da 7.x |
| `timezone` | vedi domanda 2 | V6–V10 |
| `language` | vedi domanda 2 | — |

`update_policy` = `settings_only`: carica le impostazioni senza aggiornare il firmware.

### Fixture

`crates/yggdrasil-telephony/tests/fixtures/provisioning/`:
- `yealink-t54w.cfg`: `<mac>.cfg` di un T54W con account, TCP, Roma, italiano;
- `yealink-common.cfg`: `y000000000096.cfg`, senza account;
- `snom-d785.xml`: `<mac>.xml` (stesso contenuto per `snomD785-<MAC>.htm`), con TCP in
  `user_outbound`;
- `snom-d785.htm`: `snomD785.htm`, rimando con `{mac}`.

## 2. Fusi e lingue

### Yealink

`local_time.time_zone` è lo scarto (`+1`, `0`, `+2`); `local_time.time_zone_name` sceglie le
regole dell'ora legale fra i nomi di quello scarto, e vale solo con
`local_time.summer_time = 2` (automatico, predefinito) — Admin Guide T46G su manualslib,
<https://www.manualslib.com/manual/1227156/Yealink-T46g.html?page=117>. Le righe +2 e +3 della
tabella dei fusi (Admin Guide T2/T4/T5, manualslib
<https://www.manualslib.com/manual/1476384/Yealink-T54s.html?page=144>) confermano il formato
`Paese(Città)`. Le righe 0 e +1 non si leggono sulla copia online; le prendo dall'elenco di
Bicom Systems, <https://support.bicomsystems.com/support/solutions/articles/67000674168-uad-howto-yealink-timezone-setup>
(non del produttore) **[ASSUNZIONE parziale]**:

| Fuso IANA | `time_zone` | `time_zone_name` |
|---|---|---|
| Europe/Rome | `+1` | `Italy(Rome)` |
| Europe/Vienna | `+1` | `Austria(Vienna)` |
| Europe/Brussels | `+1` | `Belgium(Brussels)` |
| Europe/Madrid | `+1` | `Spain(Madrid)` |
| Europe/Zagreb | `+1` | `Croatia(Zagreb)` |
| Europe/Prague | `+1` | `Czech Republic(Prague)` |
| Europe/Copenhagen | `+1` | `Denmark(Kopenhagen)` |
| Europe/Paris | `+1` | `France(Paris)` |
| Europe/Berlin | `+1` | `Germany(Berlin)` |
| Europe/Budapest | `+1` | `Hungary(Budapest)` |
| Europe/Luxembourg | `+1` | `Luxembourg(Luxembourg)` |
| Europe/Amsterdam | `+1` | `Netherlands(Amsterdam)` |
| Europe/Tirane | `+1` | `Albania(Tirane)` |
| Europe/Skopje | `+1` | `Macedonia(Skopje)` |
| Europe/London | `0` | `United Kingdom(London)` |
| Europe/Dublin | `0` | `Ireland(Dublin)` |
| Europe/Lisbon | `0` | `Portugal(Lisboa,Porto,Funchal)` |
| Europe/Athens | `+2` | `Greece(Athens)` |
| Europe/Helsinki | `+2` | `Finland(Helsinki)` |
| Europe/Tallinn | `+2` | `Estonia(Tallinn)` |
| Europe/Riga | `+2` | `Latvia(Riga)` |
| Europe/Vilnius | `+2` | `Lithuania(Vilnius)` |
| Europe/Sofia | `+2` | `Bulgaria(Sofia)` |
| Europe/Bucharest | `+2` | `Romania(Bucharest)` |
| Europe/Kiev, Europe/Kyiv | `+2` | `Ukraine(Kyiv, Odessa)` (manualslib; Bicom scrive `Ukraine(Kyiv,Odessa)`) |
| Europe/Moscow | `+3` | `Russia(Moscow)` |

Mancano nell'elenco +1 di Bicom: Oslo, Stoccolma, Varsavia, Zurigo, Bratislava, Lubiana,
Belgrado, Malta. **UTC non ha un nome**: per `UTC` scrivere `local_time.time_zone = 0`,
`local_time.summer_time = 0` (ora legale spenta) e nessun `time_zone_name`. Lo stesso per i
fusi europei senza nome: scarto fisso, `summer_time = 2` senza nome **[ASSUNZIONE: senza nome
il telefono sceglie il primo nome dello scarto]**.

**Lingue** (Yealink «Language», <https://support.yealink.com/document-detail/c8f3b5eec987476cb7560050bb446175>,
e Admin Guide SIP-T5 su manualslib): `lang.gui` e `lang.wui`, valori `English`, `Italian`
(la pagina Teams scrive `English (United States)`; la guida SIP-T5 elenca `English`). Italiano:
`lang.gui = Italian`, `lang.wui = Italian`; inglese: `English` per entrambi.

### Snom

Fonte: Snom Service Hub, `timezone`, <https://service.snom.com/display/wiki/timezone>,
firmware «V6 - V10», predefinito vuoto.

| Fuso IANA | `timezone` |
|---|---|
| Europe/Rome | `ITA+1` |
| Europe/Vienna, Brussels, Zagreb, Prague, Copenhagen, Paris, Berlin, Budapest, Luxembourg, Amsterdam, Oslo, Warsaw, Bratislava, Madrid, Stockholm, Zurich, Gibraltar, Tirane, Skopje, Belgrade | `AUT+1`, `BEL+1`, `HRV+1`, `CZE+1`, `DNK+1`, `FRA+1`, `GER+1`, `HUN+1`, `LUX+1`, `NLD+1`, `NOR+1`, `POL+1`, `SVK+1`, `ESP+1`, `SWE+1`, `CHE+1`, `GIB+1`, `ALB+1`, `MAK+1`, `YUG+1` |
| Europe/London, Dublin, Lisbon, Atlantic/Canary, Atlantic/Faroe | `GBR-0`, `IRL-0`, `PRT-0`, `ESP-0`, `FRO-0` |
| Europe/Minsk, Sofia, Nicosia, Tallinn, Helsinki, Athens, Riga, Chisinau, Kaliningrad, Bucharest, Istanbul, Kyiv | `BLR+2`, `BGR+2`, `CYP+2`, `EST+2`, `FIN+2`, `GRC+2`, `LVA+2`, `MDA+2`, `RUS+2`, `ROU+2`, `TUR+2`, `UKR+2` |
| Europe/Moscow | `RUS+3` |

(Minsk e Istanbul oggi sono +3 tutto l'anno: i codici Snom restano quelli della tabella.)
**Nessun valore UTC senza ora legale**: le voci «no DST» sono solo americane. Per `UTC` non
scrivere `timezone` **[ASSUNZIONE: il telefono resta sul predefinito; `GBR-0` sarebbe sbagliato
d'estate]**. Lituania non compare nella tabella Snom.

**Lingue** (`language`, <https://service.snom.com/display/wiki/language>): `Italiano`,
`English` (predefinito). Non c'è un'impostazione documentata per la lingua del web.

## 3. Comportamento davanti a 404, 403 e 429

**Yealink** (Yealink «Phone Provisioning Parameter», link sopra):
`static.auto_provision.attempt_before_failed` = 3 tentativi per file (1–10),
`static.auto_provision.retry_delay_after_file_transfer_failed` = 5 s fra un tentativo e
l'altro (0–300), `static.auto_provision.attempt_expired_time` = 20 s di timeout. Dopo il
fallimento il telefono riprova al giro successivo (`repeat.minutes`, o all'accensione).
- Quanti tentativi su un 404 contro un errore di rete non è scritto **[ASSUNZIONE: anche un
  404 conta come trasferimento fallito, quindi fino a 3 richieste per file]**.
- `Retry-After` non è citato in nessuna pagina Yealink **[ASSUNZIONE: ignorato]**.
- Stima per accensione di un telefono: `<mac>.boot` e `y000000000000.boot` (404) + comune +
  MAC = 4 file, fino a 3 richieste ciascuno sui 404 → al più ~8 richieste in ~15 s.

**Snom**: la documentazione non descrive ripetizioni dopo un errore HTTP. Il telefono scarica
all'accensione (la sequenza di 4 nomi dell'opzione 66) e ogni `settings_refresh_timer`
secondi. Un utente Vodia riferisce che con il server spento il telefono mostra a ripetizione
«provisioning failed» e continua a funzionare
(<https://forum.vodia.com/topic/6759-what-happens-if-provisioning-server-if-offline/>, non del
produttore) **[ASSUNZIONE: nessuna ripetizione ravvicinata, nessun `Retry-After`]**.

**Conseguenze.** Nessuno dei due genera tempeste. Ma un 429 non viene «aspettato»: il file
semplicemente manca fino al giro successivo (60 min con la risincronizzazione del piano). Dietro
un NAT, 30 Yealink che si accendono insieme fanno ~120–240 richieste in un minuto dallo stesso
IP: oltre il limite di 60 se l'IP non è fidato. Vedi i vincoli.

## 4. Trasporto

- **Yealink**: `account.1.sip_server.1.transport_type` = `0` UDP, `1` TCP (`2` TLS, `3`
  DNS-NAPTR), predefinito 0. Con porta 0 il telefono sceglie la porta secondo il trasporto.
  Fonte: Admin Guide W60P su manualslib, link sopra.
- **Snom**: la pagina di `user_host` non menziona parametri di trasporto («for
  <sip:abc@company.de> the user_host would be <company.de>»). La pagina di `user_outbound`
  documenta invece «format: addr:port;transport=», con «udp, tcp and tls». Anche la FAQ Snom
  sul TCP (wiki.snom.com, «How can I setup snom3xx phones for TCP support») indica
  «Outbound Proxy: FQDN_or_IP_of_server;transport=tcp». **Proposta**: `user_host` =
  `host:porta` sempre, e con TCP in più `user_outbound` = `host:porta;transport=tcp`. Se
  `;transport=tcp` dentro `user_host` funzioni sul firmware 10 non è verificabile senza
  telefono.

## 5. User-Agent

Nessuno dei due produttori documenta il formato dell'intestazione HTTP. Yealink documenta solo
`static.auto_provision.user_agent_mac.enable` (predefinito 1: «Adds MAC to User-Agent»).
Formati osservati nella pratica **[ASSUNZIONE]**:
- Yealink: `Yealink SIP-T54W 96.86.0.100 80:5e:c0:aa:16:01` (produttore, `SIP-<modello>`,
  firmware, MAC con i due punti).
- Snom: `Mozilla/4.0 (compatible; snomD785-SIP 10.1.73.16 …)` (stringa `snom<modello>-SIP`
  seguita dal firmware).

Deduzione proposta, tollerante: Yealink se lo User-Agent contiene `Yealink` (senza
distinzione di maiuscole) e un token `SIP-<modello>` o `<modello>` che compare nel catalogo;
Snom se contiene `snom<modello>` con il modello del catalogo. Altrimenti nessun modello. Il
modello dedotto resta un suggerimento (§9.8).

## 8. Python nel container SIPp

Immagine costruita da `packaging/test/sipp/Dockerfile` con la `BASE` di
`asterisk-build/versions.env` (`DEBIAN_IMAGE=debian@sha256:f37a335e…`), poi rimossa:

```
$ docker build -q --force-rm -t yggdrasil-task1-sipp-probe:latest \
    --build-arg BASE=debian@sha256:f37a335e82bca302e955fa39f9dfe28f1be618f016f8a2b56318e5a5111afc26 \
    -f packaging/test/sipp/Dockerfile packaging/test/sipp
sha256:7339711de664…
$ docker run --rm yggdrasil-task1-sipp-probe:latest python3 -c \
    'import ssl, urllib.request, sys; print(sys.version.split()[0], ssl.OPENSSL_VERSION, urllib.request.__name__)'
3.11.2 OpenSSL 3.0.22 25 Aug 2026 urllib.request
$ docker run --rm yggdrasil-task1-sipp-probe:latest sh -c 'command -v curl wget || echo "curl/wget assenti"'
curl/wget assenti
$ docker image rm yggdrasil-task1-sipp-probe:latest
```

L'immagine non installa `ca-certificates`: `prov-get` deve passare il certificato del test
con `ssl.create_default_context(cafile=…)` o, solo nel test, un contesto senza verifica.

## Vincoli per i task successivi

1. **Nomi comuni Yealink (Task 2).** Il nome è `y` + codice su 12 cifre: `y000000000096.cfg`,
   `y000000000123.cfg`. Correggere `y0000000000<xx>` della spec (§8.2) e `y00000000000<xx>`
   del piano (Task 2, `ModelInfo.common_file`). Codici: T31P/T31G 123, T33G 124, T43U 107,
   T44U 173, T46U 108, T48U 109, T53/T53W 95, T54W 96, T57W 97. Due nomi sono condivisi:
   `find` dal nome comune deve tornare un modello qualunque della famiglia (il file comune non
   dipende dal modello esatto).
2. **Prefisso `static.` (Task 4).** Scrivere `static.auto_provision.server.url`,
   `static.auto_provision.power_on`, `static.auto_provision.repeat.enable`,
   `static.auto_provision.repeat.minutes`. Aggiornare la spec §8.1 e il test
   `provisioning_url_and_resync_are_in_every_file` del piano.
3. **Trasporto Snom (Task 4).** Non `user_host` con `;transport=tcp`: `user_host` =
   `host:porta`, e con TCP `user_outbound` = `host:porta;transport=tcp` (documentato da Snom).
   Correggere §8.1 della spec e il test `transport_values` del piano.
4. **Snom `snom<modello>-<MAC>.htm` (Task 2).** Confermato: è un file con MAC (stesso
   contenuto di `<mac>.xml`), MAC in maiuscolo nel nome; il parser accetta entrambi i casi.
   `snom<modello>.htm` scrive `setting_server` = `…/_prov/<token>/{mac}.xml`.
5. **UTC e fusi senza nome (Task 4).** Yealink: `UTC` → `time_zone = 0`, `summer_time = 0`,
   nessun `time_zone_name`. Snom: nessun valore UTC, non scrivere `timezone`. La tabella IANA →
   valori del produttore va nel codice con le righe di questo documento; un fuso assente
   scrive solo lo scarto (Yealink) o niente (Snom).
6. **Lingue (Task 4).** Yealink `lang.gui`/`lang.wui` = `Italian` | `English`; Snom
   `language` = `Italiano` | `English`.
7. **Schema in `direct_tls` (Task 6).** Oggi il listener HTTPS marca `ClientScheme::Http`
   (lista fidati vuota) e il listener HTTP serve solo `redirect_router()` senza
   `client_addr_layer` né `ConnectInfo`. Il Task 6 deve: marcare `Https` sul listener TLS
   (strato dedicato o parametro di `client_addr_layer`), e montare sul listener HTTP la rotta
   `/_prov/` con `client_addr_layer` e `ConnectInfo` (`into_make_service_with_connect_info`),
   lasciando il redirect come fallback. Capovolgere `tls_listener_scheme_today_is_http` e
   `http_listener_today_only_redirects` in `provisioning_routing.rs`.
8. **Router del provisioning senza fallback (Task 6).** Va unito con `merge` al router dell'app
   che ha già un fallback (`ui.rs:141`); `merge` rifiuta due fallback personalizzati.
9. **Limite di frequenza (Task 6/7).** I telefoni non rispettano `Retry-After` (assunzione) e
   perdono il file fino al giro dopo. 60/min per IP basta per un telefono (~8 richieste per
   accensione) ma non per un ufficio dietro NAT con più di ~7 telefoni che ripartono insieme
   da un IP non fidato. Proposta: documentare che l'IP pubblico dell'ufficio va nella zona
   fidata, oppure contare nel secchiello solo le richieste con token non valido. Decisione al
   controllore del piano.
10. **404 normali (Task 6).** Ogni accensione chiede `<mac>.boot`, `y000000000000.boot`
    (Yealink) e `snom<modello>-firmware.htm`, `snom<modello>/snom<modello>-firmware.htm`
    (Snom): restano 404 e non sono eventi `prov_scan` (coerente con §9.4: nome non
    riconosciuto con token valido non è un evento).
11. **`prov-get` (Task 11).** `python3` + `urllib.request` + `ssl` disponibili; niente
    `ca-certificates`: passare `cafile` del certificato del test.
12. **User-Agent (Task 2).** Formati non documentati: `model_from_user_agent` cerca
    `Yealink` + `SIP-<modello>` oppure `snom<modello>`, senza distinzione di maiuscole, e
    torna `None` in ogni altro caso.
